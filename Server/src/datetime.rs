//! Server date/time rendering, parsing and timezone handling.
//!
//! Stored timestamps remain Unix seconds. Display times follow the server
//! process timezone: the `TZ` value when set (a named zone, an absolute path or
//! a POSIX rule), otherwise `/etc/localtime`. Supported named zones and POSIX
//! rules include daylight-saving transitions and the zone abbreviation used in
//! timezone suffixes. Tests can pass a zone explicitly or install a per-thread
//! override with [`with_timezone`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const ZONEINFO_DIR: &str = "/usr/share/zoneinfo";
const LOCALTIME_PATH: &str = "/etc/localtime";

#[cfg(test)]
use std::cell::RefCell;

#[cfg(test)]
thread_local! {
    static TEST_TZ: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Run `f` with date formatting and parsing pinned to `tz` on this thread.
#[cfg(test)]
pub fn with_timezone<T>(tz: &str, f: impl FnOnce() -> T) -> T {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_TZ.with(|cell| {
                cell.borrow_mut().pop();
            });
        }
    }
    TEST_TZ.with(|cell| cell.borrow_mut().push(tz.to_string()));
    let _restore = Restore;
    f()
}

fn env_tz() -> Option<String> {
    #[cfg(test)]
    {
        if let Some(tz) = TEST_TZ.with(|cell| cell.borrow().last().cloned()) {
            return Some(tz);
        }
    }
    std::env::var_os("TZ").map(|value| value.to_string_lossy().into_owned())
}

static ZONE_CACHE: OnceLock<Mutex<HashMap<Option<String>, Arc<Zone>>>> = OnceLock::new();

fn zone_for(tz: Option<&str>) -> Arc<Zone> {
    let key = match tz {
        Some(value) => Some(value.to_string()),
        None => env_tz(),
    };
    let cache = ZONE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(zone) = guard.get(&key) {
        return Arc::clone(zone);
    }
    let zone = Arc::new(load_zone(key.as_deref()));
    guard.insert(key, Arc::clone(&zone));
    zone
}

#[derive(Clone, Debug)]
struct ZoneType {
    offset: i32,
    dst: bool,
    abbr: String,
}

#[derive(Clone, Debug)]
struct Zone {
    transitions: Vec<i64>,
    indices: Vec<u8>,
    types: Vec<ZoneType>,
    default_type: usize,
    posix: Option<PosixTz>,
}

impl Zone {
    fn fixed(offset: i32, abbr: &str) -> Self {
        Zone {
            transitions: Vec::new(),
            indices: Vec::new(),
            types: vec![ZoneType { offset, dst: false, abbr: abbr.to_string() }],
            default_type: 0,
            posix: None,
        }
    }

    fn info_at(&self, secs: i64) -> (i32, &str) {
        if let Some(posix) = &self.posix {
            if self.transitions.last().is_none_or(|last| secs > *last) {
                return posix.info_at(secs);
            }
        }
        let index = match self.transitions.partition_point(|&at| at <= secs) {
            0 => self.default_type,
            count => self.indices.get(count - 1).map_or(self.default_type, |index| *index as usize),
        };
        let record = self.types.get(index).unwrap_or(&self.types[0]);
        (record.offset, record.abbr.as_str())
    }

    fn local_to_epoch(&self, wall: i64, now: i64) -> i64 {
        let mut offsets = Vec::new();
        for probe in [wall, wall - 86_400, wall + 86_400, wall - 172_800, wall + 172_800] {
            let offset = i64::from(self.info_at(probe).0);
            if !offsets.contains(&offset) {
                offsets.push(offset);
            }
        }
        let mut candidates: Vec<(i64, i64)> = offsets
            .iter()
            .filter_map(|&offset| {
                let epoch = wall - offset;
                (i64::from(self.info_at(epoch).0) == offset).then_some((epoch, offset))
            })
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        if !candidates.is_empty() {
            let current = i64::from(self.info_at(now).0);
            if let Some(&(epoch, _)) = candidates.iter().find(|(_, offset)| *offset == current) {
                return epoch;
            }
            return candidates[0].0;
        }
        // A local time skipped by a forward transition is normalized to the
        // later side, like a calendar conversion does.
        offsets.iter().map(|&offset| wall - offset).max().unwrap_or(wall)
    }
}

#[derive(Clone, Debug)]
struct PosixType {
    offset: i32,
    abbr: String,
}

#[derive(Clone, Debug)]
struct PosixTz {
    std: PosixType,
    dst: Option<PosixType>,
    rules: Option<(PosixRule, PosixRule)>,
}

#[derive(Clone, Debug)]
struct PosixRule {
    date: RuleDate,
    time: i64,
}

#[derive(Clone, Debug)]
enum RuleDate {
    MonthWeekDay { month: u32, week: u32, weekday: u32 },
    Julian(u32),
    DayOfYear(u32),
}

impl PosixTz {
    fn info_at(&self, secs: i64) -> (i32, &str) {
        match (&self.dst, &self.rules) {
            (Some(dst), Some((start, end))) => {
                if self.is_dst(secs, dst, start, end) {
                    (dst.offset, dst.abbr.as_str())
                } else {
                    (self.std.offset, self.std.abbr.as_str())
                }
            }
            _ => (self.std.offset, self.std.abbr.as_str()),
        }
    }

    fn is_dst(&self, secs: i64, dst: &PosixType, start: &PosixRule, end: &PosixRule) -> bool {
        let year = civil_from_days((secs + i64::from(self.std.offset)).div_euclid(86_400)).0;
        let mut latest: Option<(i64, bool)> = None;
        for at_year in year - 2..=year + 1 {
            for (when, enters) in [
                (rule_epoch(start, at_year, self.std.offset), true),
                (rule_epoch(end, at_year, dst.offset), false),
            ] {
                if when <= secs && latest.is_none_or(|(last, _)| when >= last) {
                    latest = Some((when, enters));
                }
            }
        }
        latest.is_some_and(|(_, enters)| enters)
    }
}

fn rule_epoch(rule: &PosixRule, year: i64, before: i32) -> i64 {
    let days = match rule.date {
        RuleDate::MonthWeekDay { month, week, weekday } => {
            let first = days_from_civil(year, month, 1);
            let first_weekday = (first + 4).rem_euclid(7);
            let mut day = 1 + (i64::from(weekday) - first_weekday).rem_euclid(7) + i64::from(week - 1) * 7;
            let month_days = i64::from(days_in_month(year, month));
            if day > month_days {
                day -= 7;
            }
            first + day - 1
        }
        RuleDate::Julian(day) => {
            let mut offset = i64::from(day) - 1;
            if is_leap_year(year) && day >= 60 {
                offset += 1;
            }
            days_from_civil(year, 1, 1) + offset
        }
        RuleDate::DayOfYear(day) => days_from_civil(year, 1, 1) + i64::from(day),
    };
    days * 86_400 + rule.time - i64::from(before)
}

fn load_zone(tz: Option<&str>) -> Zone {
    let Some(value) = tz else {
        return std::fs::read(LOCALTIME_PATH)
            .ok()
            .and_then(|bytes| parse_tzif(&bytes))
            .unwrap_or_else(|| Zone::fixed(0, "UTC"));
    };
    if value.is_empty() {
        return Zone::fixed(0, "UTC");
    }
    let value = value.strip_prefix(':').unwrap_or(value);
    if value.is_empty() {
        return Zone::fixed(0, "UTC");
    }
    let bytes = if value.starts_with('/') {
        std::fs::read(Path::new(value)).ok()
    } else {
        let directory = std::env::var_os("TZDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(ZONEINFO_DIR));
        std::fs::read(directory.join(value)).ok()
    };
    if let Some(zone) = bytes.as_deref().and_then(parse_tzif) {
        return zone;
    }
    if value.starts_with('/') {
        return Zone::fixed(0, "");
    }
    if let Some(posix) = parse_posix_tz(value) {
        return Zone {
            transitions: Vec::new(),
            indices: Vec::new(),
            types: vec![ZoneType { offset: posix.std.offset, dst: false, abbr: posix.std.abbr.clone() }],
            default_type: 0,
            posix: Some(posix),
        };
    }
    Zone::fixed(0, &fallback_tz_abbr(value))
}

/// Conservative abbreviation extraction for TZ values that name no readable
/// zone file and do not form a complete POSIX rule. This matches the observed
/// platform behaviour for name-only values, unknown zone paths and invalid
/// absolute paths while leaving partial rules untouched as UTC.
fn fallback_tz_abbr(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.first() == Some(&b'<') {
        let Some(end) = bytes.iter().skip(1).position(|byte| *byte == b'>') else {
            return String::new();
        };
        return String::from_utf8_lossy(&bytes[1..1 + end]).into_owned();
    }
    let end = bytes.iter().take_while(|byte| byte.is_ascii_alphabetic()).count();
    if end == 0 {
        return String::new();
    }
    if bytes.get(end).is_some_and(|byte| byte.is_ascii_digit()) && value[end..].contains('/') {
        return String::new();
    }
    value[..end].to_string()
}

fn parse_tzif(data: &[u8]) -> Option<Zone> {
    if data.len() < 44 || &data[..4] != b"TZif" {
        return None;
    }
    let version = data[4];
    let mut header = 0usize;
    if matches!(version, b'2' | b'3' | b'4') {
        let counts = header_counts(data, 20)?;
        let first_len = block_len(counts, 4)?;
        header = 44usize.checked_add(first_len)?;
        if header.checked_add(44)? > data.len() || &data[header..header + 4] != b"TZif" {
            return None;
        }
    }
    let counts = header_counts(data, header + 20)?;
    let (ttisgmtcnt, ttisstdcnt, leapcnt, timecnt, typecnt, charcnt) = counts;
    let wide = header != 0;
    let time_size = if wide { 8 } else { 4 };
    let start = header + 44;
    let end = start.checked_add(block_len(counts, time_size)?)?;
    if end > data.len() || typecnt == 0 || timecnt > 100_000 || typecnt > 10_000 || charcnt > 1_000_000 {
        return None;
    }
    let mut pos = start;
    let mut transitions = Vec::with_capacity(timecnt);
    for _ in 0..timecnt {
        let value = if wide { read_i64(data, pos)? } else { i64::from(read_i32(data, pos)?) };
        transitions.push(value);
        pos += time_size;
    }
    let indices = data.get(pos..pos + timecnt)?.to_vec();
    pos += timecnt;
    let mut records = Vec::with_capacity(typecnt);
    for _ in 0..typecnt {
        let offset = read_i32(data, pos)?;
        let dst = *data.get(pos + 4)? != 0;
        let abbr_index = usize::from(*data.get(pos + 5)?);
        records.push((offset, dst, abbr_index));
        pos += 6;
    }
    let chars = data.get(pos..pos + charcnt)?;
    pos += charcnt;
    pos += leapcnt.checked_mul(time_size + 4)?;
    pos += ttisstdcnt;
    pos += ttisgmtcnt;
    if indices.iter().any(|index| usize::from(*index) >= records.len()) {
        return None;
    }
    let types: Vec<ZoneType> = records
        .into_iter()
        .map(|(offset, dst, abbr_index)| {
            let tail = chars.get(abbr_index..).unwrap_or_default();
            let length = tail.iter().position(|byte| *byte == 0).unwrap_or(tail.len());
            ZoneType {
                offset,
                dst,
                abbr: String::from_utf8_lossy(&tail[..length]).into_owned(),
            }
        })
        .collect();
    let default_type = types.iter().position(|record| !record.dst).unwrap_or(0);
    let mut posix = None;
    if wide && data.get(pos) == Some(&b'\n') {
        let footer = &data[pos + 1..];
        if let Some(length) = footer.iter().position(|byte| *byte == b'\n') {
            let text = String::from_utf8_lossy(&footer[..length]);
            if !text.is_empty() {
                posix = parse_posix_tz(&text);
            }
        }
    }
    Some(Zone { transitions, indices, types, default_type, posix })
}

fn header_counts(data: &[u8], at: usize) -> Option<(usize, usize, usize, usize, usize, usize)> {
    let mut values = [0usize; 6];
    for (index, value) in values.iter_mut().enumerate() {
        let pos = at.checked_add(index.checked_mul(4)?)?;
        *value = read_u32(data, pos)? as usize;
    }
    Some((values[0], values[1], values[2], values[3], values[4], values[5]))
}

fn block_len(counts: (usize, usize, usize, usize, usize, usize), time_size: usize) -> Option<usize> {
    let (ttisgmtcnt, ttisstdcnt, leapcnt, timecnt, typecnt, charcnt) = counts;
    let mut total = timecnt.checked_mul(time_size)?;
    total = total.checked_add(timecnt)?;
    total = total.checked_add(typecnt.checked_mul(6)?)?;
    total = total.checked_add(charcnt)?;
    total = total.checked_add(leapcnt.checked_mul(time_size + 4)?)?;
    total = total.checked_add(ttisstdcnt)?;
    total.checked_add(ttisgmtcnt)
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

fn read_i32(data: &[u8], at: usize) -> Option<i32> {
    read_u32(data, at).map(|value| value as i32)
}

fn read_i64(data: &[u8], at: usize) -> Option<i64> {
    let bytes: [u8; 8] = data.get(at..at + 8)?.try_into().ok()?;
    Some(i64::from_be_bytes(bytes))
}

fn parse_posix_tz(text: &str) -> Option<PosixTz> {
    let mut parser = PosixParser { bytes: text.as_bytes(), at: 0 };
    let standard_abbr = parser.name()?;
    let standard_offset = parser.offset()?;
    let standard = PosixType { offset: standard_offset, abbr: standard_abbr };
    if parser.at == parser.bytes.len() {
        return Some(PosixTz { std: standard, dst: None, rules: None });
    }
    let dst_abbr = parser.name()?;
    let dst_offset = match parser.peek() {
        Some(b'+' | b'-' | b'0'..=b'9') => parser.offset()?,
        _ => standard.offset.saturating_add(3_600),
    };
    let dst = PosixType { offset: dst_offset, abbr: dst_abbr };
    let rules = if parser.peek() == Some(b',') {
        parser.at += 1;
        let start = parser.rule()?;
        if parser.peek() != Some(b',') {
            return None;
        }
        parser.at += 1;
        let end = parser.rule()?;
        (start, end)
    } else {
        (
            PosixRule { date: RuleDate::MonthWeekDay { month: 3, week: 2, weekday: 0 }, time: 7_200 },
            PosixRule { date: RuleDate::MonthWeekDay { month: 11, week: 1, weekday: 0 }, time: 7_200 },
        )
    };
    if !parser.rest().is_empty() {
        return None;
    }
    Some(PosixTz { std: standard, dst: Some(dst), rules: Some(rules) })
}

struct PosixParser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl PosixParser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn rest(&self) -> &[u8] {
        self.bytes.get(self.at..).unwrap_or_default()
    }

    fn consume(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn name(&mut self) -> Option<String> {
        if self.consume(b'<') {
            let start = self.at;
            while let Some(byte) = self.peek() {
                if byte == b'>' {
                    let text = String::from_utf8_lossy(self.bytes.get(start..self.at)?.as_ref()).into_owned();
                    self.at += 1;
                    return (!text.is_empty()).then_some(text);
                }
                self.at += 1;
            }
            return None;
        }
        let start = self.at;
        while matches!(self.peek(), Some(byte) if byte.is_ascii_alphabetic()) {
            self.at += 1;
        }
        (self.at > start).then(|| String::from_utf8_lossy(self.bytes.get(start..self.at).unwrap_or_default()).into_owned())
    }

    fn digits(&mut self) -> Option<u32> {
        let start = self.at;
        let mut value = 0u32;
        while let Some(byte @ b'0'..=b'9') = self.peek() {
            value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
            self.at += 1;
        }
        (self.at > start).then_some(value)
    }

    fn offset(&mut self) -> Option<i32> {
        let sign = if self.consume(b'-') {
            -1i64
        } else {
            self.consume(b'+');
            1i64
        };
        let hours = i64::from(self.digits()?);
        let mut minutes = 0i64;
        let mut seconds = 0i64;
        if self.consume(b':') {
            minutes = i64::from(self.digits()?);
            if self.consume(b':') {
                seconds = i64::from(self.digits()?);
            }
        }
        if minutes > 59 || seconds > 59 || hours > 167 {
            return None;
        }
        let west = sign * (hours * 3_600 + minutes * 60 + seconds);
        Some((-west).clamp(i32::MIN as i64, i32::MAX as i64) as i32)
    }

    fn rule_time(&mut self) -> Option<i64> {
        let sign = if self.consume(b'-') {
            -1i64
        } else {
            self.consume(b'+');
            1i64
        };
        let hours = i64::from(self.digits()?);
        let mut minutes = 0i64;
        let mut seconds = 0i64;
        if self.consume(b':') {
            minutes = i64::from(self.digits()?);
            if self.consume(b':') {
                seconds = i64::from(self.digits()?);
            }
        }
        if minutes > 59 || seconds > 59 {
            return None;
        }
        Some(sign * (hours * 3_600 + minutes * 60 + seconds))
    }

    fn rule(&mut self) -> Option<PosixRule> {
        let date = match self.peek()? {
            b'M' => {
                self.at += 1;
                let month = self.digits()?;
                if !self.consume(b'.') {
                    return None;
                }
                let week = self.digits()?;
                if !self.consume(b'.') {
                    return None;
                }
                let weekday = self.digits()?;
                if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
                    return None;
                }
                RuleDate::MonthWeekDay { month, week, weekday }
            }
            b'J' => {
                self.at += 1;
                let day = self.digits()?;
                if !(1..=365).contains(&day) {
                    return None;
                }
                RuleDate::Julian(day)
            }
            _ => {
                let day = self.digits()?;
                if day > 365 {
                    return None;
                }
                RuleDate::DayOfYear(day)
            }
        };
        let time = if self.consume(b'/') { self.rule_time()? } else { 7_200 };
        Some(PosixRule { date, time })
    }
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = if month > 2 { i64::from(month) - 3 } else { i64::from(month) + 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn format_date(secs: i64) -> String {
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    format!("{year:04}/{month:02}/{day:02}")
}

fn format_date_time(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let (hour, minute, second) = (rem / 3_600, (rem % 3_600) / 60, rem % 60);
    format!("{year:04}/{month:02}/{day:02} {hour:02}:{minute:02}:{second:02}")
}

fn format_offset(offset: i32, plus_sign: bool) -> String {
    let total_minutes = i64::from(offset) / 60;
    let abs = total_minutes.unsigned_abs();
    let (hour, minute) = (abs / 60, abs % 60);
    if total_minutes < 0 {
        format!("-{hour:02}{minute:02}")
    } else if plus_sign {
        format!("+{hour:02}{minute:02}")
    } else {
        format!("{hour:02}{minute:02}")
    }
}

/// Current Unix time in seconds.
pub fn current_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Current server wall-clock time as `(full, date-only)`.
pub fn local_now() -> (String, String) {
    let secs = current_epoch();
    (fmt_date_time(secs), fmt_date(secs))
}

/// Date-only form of a Unix timestamp in the server timezone: `YYYY/MM/DD`.
pub fn fmt_date(secs: i64) -> String {
    fmt_date_in(secs, None)
}

/// Full form of a Unix timestamp in the server timezone.
pub fn fmt_date_time(secs: i64) -> String {
    fmt_date_time_in(secs, None)
}

/// Date-only form in an explicit timezone (`None` uses the process timezone).
pub fn fmt_date_in(secs: i64, tz: Option<&str>) -> String {
    let (offset, _) = zone_for(tz).info_at(secs);
    format_date(secs + i64::from(offset))
}

/// Full form in an explicit timezone (`None` uses the process timezone).
pub fn fmt_date_time_in(secs: i64, tz: Option<&str>) -> String {
    let (offset, _) = zone_for(tz).info_at(secs);
    format_date_time(secs + i64::from(offset))
}

/// Date-only form in UTC.
pub fn fmt_date_utc(secs: i64) -> String {
    format_date(secs)
}

/// Full form in UTC.
pub fn fmt_date_time_utc(secs: i64) -> String {
    format_date_time(secs)
}

/// Offset and abbreviation suffix, such as `-0500 EST` or `+0000 UTC`.
pub fn timezone_suffix(secs: i64) -> String {
    timezone_suffix_in(secs, None)
}

/// Offset and abbreviation suffix in an explicit timezone.
pub fn timezone_suffix_in(secs: i64, tz: Option<&str>) -> String {
    let zone = zone_for(tz);
    let (offset, abbr) = zone.info_at(secs);
    let offset_text = format_offset(offset, true);
    if abbr.is_ascii() {
        format!("{offset_text} {abbr}")
    } else {
        offset_text
    }
}

/// Offset from UTC in seconds east at a timestamp.
pub fn tz_offset_at(secs: i64) -> i32 {
    tz_offset_at_in(secs, None)
}

/// Offset from UTC in seconds east at a timestamp in an explicit timezone.
pub fn tz_offset_at_in(secs: i64, tz: Option<&str>) -> i32 {
    zone_for(tz).info_at(secs).0
}

/// Current offset from UTC in seconds east.
pub fn tz_offset_now() -> i32 {
    tz_offset_at(current_epoch())
}

/// Unified-diff header timestamp: UTC date/time with the local offset digits.
pub fn fmt_diff_date(secs: i64) -> String {
    fmt_diff_date_in(secs, None)
}

/// Unified-diff header timestamp for an explicit timezone.
pub fn fmt_diff_date_in(secs: i64, tz: Option<&str>) -> String {
    let offset = zone_for(tz).info_at(secs).0;
    format!("{}.000000000 {}", format_date_time(secs).replace('/', "-"), format_offset(offset, false))
}

/// Convert a local wall-clock date and time to Unix seconds in an explicit
/// timezone, using an explicit "now" epoch to disambiguate a fall-back hour.
pub fn local_epoch_at_in(
    tz: Option<&str>,
    now: i64,
    year: i64,
    month: u32,
    day: u32,
    hour: i64,
    minute: i64,
    second: i64,
) -> i64 {
    let wall = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    zone_for(tz).local_to_epoch(wall, now)
}

/// The time a form has as `2026/12/31 12:00:00`; 0 when it is something else.
pub fn spec_time(text: &str) -> i64 {
    spec_time_in(text, None)
}

/// Parse a form timestamp in an explicit timezone.
pub fn spec_time_in(text: &str, tz: Option<&str>) -> i64 {
    spec_time_in_at(text, tz, current_epoch())
}

/// Parse a form timestamp with an explicit "now" epoch.
pub fn spec_time_in_at(text: &str, tz: Option<&str>, now: i64) -> i64 {
    let parts: Vec<i64> = text.split(['/', ' ', ':']).map_while(|part| part.parse().ok()).collect();
    let [year, month @ 1..=12, day @ 1..=31, ref clock @ ..] = parts[..] else { return 0 };
    let at = |place: usize| clock.get(place).copied().unwrap_or(0);
    local_epoch_at_in(tz, now, year, month as u32, day as u32, at(0), at(1), at(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone_available(name: &str) -> bool {
        Path::new(ZONEINFO_DIR).join(name).is_file()
    }

    #[test]
    fn formatting_matches_reference_under_utc_and_named_zones() {
        let winter = 1_798_827_203; // 2027/01/01 18:13:23 UTC
        assert_eq!(fmt_date_in(winter, Some("UTC")), "2027/01/01");
        assert_eq!(fmt_date_time_in(winter, Some("UTC")), "2027/01/01 18:13:23");
        assert_eq!(timezone_suffix_in(winter, Some("UTC")), "+0000 UTC");
        assert_eq!(fmt_diff_date_in(winter, Some("UTC")), "2027-01-01 18:13:23.000000000 0000");
        assert_eq!(fmt_date_utc(winter), "2027/01/01");
        assert_eq!(fmt_date_time_utc(winter), "2027/01/01 18:13:23");

        if zone_available("America/New_York") {
            assert_eq!(fmt_date_in(winter, Some("America/New_York")), "2027/01/01");
            assert_eq!(fmt_date_time_in(winter, Some("America/New_York")), "2027/01/01 13:13:23");
            assert_eq!(timezone_suffix_in(winter, Some("America/New_York")), "-0500 EST");
            assert_eq!(fmt_diff_date_in(winter, Some("America/New_York")), "2027-01-01 18:13:23.000000000 -0500");
            assert_eq!(tz_offset_at_in(winter, Some("America/New_York")), -18_000);
            let summer = 1_688_212_800; // 2023/07/01 12:00:00 UTC
            assert_eq!(fmt_date_time_in(summer, Some("America/New_York")), "2023/07/01 08:00:00");
            assert_eq!(timezone_suffix_in(summer, Some("America/New_York")), "-0400 EDT");
        }
        if zone_available("Australia/Sydney") {
            assert_eq!(fmt_date_in(winter, Some("Australia/Sydney")), "2027/01/02");
            assert_eq!(fmt_date_time_in(winter, Some("Australia/Sydney")), "2027/01/02 05:13:23");
            assert_eq!(timezone_suffix_in(winter, Some("Australia/Sydney")), "+1100 AEDT");
        }
        if zone_available("Europe/Rome") {
            assert_eq!(fmt_date_time_in(winter, Some("Europe/Rome")), "2027/01/01 19:13:23");
            assert_eq!(timezone_suffix_in(winter, Some("Europe/Rome")), "+0100 CET");
            assert_eq!(fmt_diff_date_in(winter, Some("Europe/Rome")), "2027-01-01 18:13:23.000000000 0100");
            let summer = 1_688_212_800; // 2023/07/01 12:00:00 UTC
            assert_eq!(fmt_date_time_in(summer, Some("Europe/Rome")), "2023/07/01 14:00:00");
            assert_eq!(timezone_suffix_in(summer, Some("Europe/Rome")), "+0200 CEST");
        }
    }

    #[test]
    fn posix_rules_handle_dst_without_zoneinfo() {
        let tz = Some("EST5EDT,M3.2.0,M11.1.0");
        let winter = 1_798_827_203;
        assert_eq!(fmt_date_time_in(winter, tz), "2027/01/01 13:13:23");
        assert_eq!(timezone_suffix_in(winter, tz), "-0500 EST");
        let summer = 1_688_212_800;
        assert_eq!(fmt_date_time_in(summer, tz), "2023/07/01 08:00:00");
        assert_eq!(timezone_suffix_in(summer, tz), "-0400 EDT");
        // 2024-03-10 06:59:59 UTC is 01:59:59 EST; one second later is 03:00:00 EDT.
        assert_eq!(fmt_date_time_in(1_710_053_999, tz), "2024/03/10 01:59:59");
        assert_eq!(fmt_date_time_in(1_710_054_000, tz), "2024/03/10 03:00:00");
        assert_eq!(timezone_suffix_in(1_710_053_999, tz), "-0500 EST");
        assert_eq!(timezone_suffix_in(1_710_054_000, tz), "-0400 EDT");
        // 2024-11-03 05:59:59 UTC is 01:59:59 EDT; one second later is 01:00:00 EST.
        assert_eq!(fmt_date_time_in(1_730_613_599, tz), "2024/11/03 01:59:59");
        assert_eq!(fmt_date_time_in(1_730_613_600, tz), "2024/11/03 01:00:00");
        assert_eq!(timezone_suffix_in(1_730_613_599, tz), "-0400 EDT");
        assert_eq!(timezone_suffix_in(1_730_613_600, tz), "-0500 EST");
    }

    #[test]
    fn local_parsing_round_trips_forms_across_zones() {
        let seconds = 1_798_827_203;
        let summer_now = 1_814_443_200; // 2027/07/01 12:00:00 UTC
        assert_eq!(spec_time_in("2027/01/01 18:13:23", Some("UTC")), seconds);
        if zone_available("America/New_York") {
            assert_eq!(spec_time_in("2027/01/01 13:13:23", Some("America/New_York")), seconds);
            let summer = 1_688_212_800;
            assert_eq!(spec_time_in("2023/07/01 08:00:00", Some("America/New_York")), summer);
        }
        if zone_available("Australia/Sydney") {
            assert_eq!(spec_time_in("2027/01/02 05:13:23", Some("Australia/Sydney")), seconds);
        }
        let tz = Some("EST5EDT,M3.2.0,M11.1.0");
        assert_eq!(spec_time_in_at("2024/03/10 03:00:00", tz, summer_now), 1_710_054_000);
        assert_eq!(spec_time_in_at("2024/11/03 01:00:00", tz, summer_now), 1_730_610_000);
        assert_eq!(spec_time_in_at("2024/11/03 01:00:00", tz, seconds), 1_730_613_600);
        assert_eq!(spec_time_in_at("2024/03/10 02:30:00", tz, summer_now), 1_710_055_800);
        assert_eq!(spec_time_in_at("2024/03/10 02:30:00", tz, seconds), 1_710_055_800);
    }

    #[test]
    fn ambiguous_fall_back_prefers_the_current_offset() {
        let northern_summer = 1_814_443_200; // 2027/07/01 12:00 UTC
        let northern_winter = 1_798_827_203; // 2027/01/01 18:13:23 UTC
        if zone_available("America/New_York") {
            assert_eq!(
                local_epoch_at_in(Some("America/New_York"), northern_summer, 2024, 11, 3, 1, 30, 0),
                1_730_611_800
            );
            assert_eq!(
                local_epoch_at_in(Some("America/New_York"), northern_winter, 2024, 11, 3, 1, 30, 0),
                1_730_615_400
            );
        }
        if zone_available("Australia/Sydney") {
            assert_eq!(
                local_epoch_at_in(Some("Australia/Sydney"), northern_winter, 2024, 4, 7, 2, 30, 0),
                1_712_417_400
            );
            assert_eq!(
                local_epoch_at_in(Some("Australia/Sydney"), northern_summer, 2024, 4, 7, 2, 30, 0),
                1_712_421_000
            );
        }
        if zone_available("Europe/Dublin") {
            assert_eq!(
                local_epoch_at_in(Some("Europe/Dublin"), northern_winter, 2024, 10, 27, 1, 30, 0),
                1_729_992_600
            );
            assert_eq!(
                local_epoch_at_in(Some("Europe/Dublin"), northern_summer, 2024, 10, 27, 1, 30, 0),
                1_729_989_000
            );
        }
        let tz = Some("EST5EDT,M3.2.0,M11.1.0");
        assert_eq!(
            local_epoch_at_in(tz, northern_summer, 2024, 11, 3, 1, 0, 0),
            1_730_610_000
        );
        assert_eq!(
            local_epoch_at_in(tz, northern_winter, 2024, 11, 3, 1, 0, 0),
            1_730_613_600
        );
        assert_eq!(
            local_epoch_at_in(tz, northern_summer, 2024, 3, 10, 2, 30, 0),
            1_710_055_800
        );
        assert_eq!(
            local_epoch_at_in(tz, northern_winter, 2024, 3, 10, 2, 30, 0),
            1_710_055_800
        );
    }

    #[test]
    fn invalid_tz_values_keep_reference_timezone_labels() {
        let secs = 1_798_827_203;
        assert_eq!(fmt_date_time_in(secs, Some("garbage")), "2027/01/01 18:13:23");
        assert_eq!(timezone_suffix_in(secs, Some("garbage")), "+0000 garbage");
        assert_eq!(timezone_suffix_in(secs, Some(":garbage")), "+0000 garbage");
        if !zone_available("utc") {
            assert_eq!(timezone_suffix_in(secs, Some("utc")), "+0000 utc");
        }
        if !zone_available("America/NoSuchZone") {
            assert_eq!(timezone_suffix_in(secs, Some("America/NoSuchZone")), "+0000 America");
            assert_eq!(timezone_suffix_in(secs, Some(":America/NoSuchZone")), "+0000 America");
        }
        assert_eq!(timezone_suffix_in(secs, Some("America")), "+0000 America");
        assert_eq!(timezone_suffix_in(secs, Some("NoSuch/Zone/Name")), "+0000 NoSuch");
        assert_eq!(timezone_suffix_in(secs, Some("Foo/Bar=Baz")), "+0000 Foo");
        assert_eq!(timezone_suffix_in(secs, Some("/nonexistent/zone")), "+0000 ");
        assert_eq!(timezone_suffix_in(secs, Some("/etc/passwd")), "+0000 ");
        assert_eq!(timezone_suffix_in(secs, Some("+05:30")), "+0000 ");
        assert_eq!(timezone_suffix_in(secs, Some("_foo")), "+0000 ");
        assert_eq!(timezone_suffix_in(secs, Some("Foo5/Bar")), "+0000 ");
        assert_eq!(timezone_suffix_in(secs, Some("")), "+0000 UTC");
        assert_eq!(timezone_suffix_in(secs, Some(":")), "+0000 UTC");
        assert_eq!(timezone_suffix_in(secs, Some("GMT+5")), "-0500 GMT");
        assert_eq!(timezone_suffix_in(secs, Some("UTC0")), "+0000 UTC");
    }
}
