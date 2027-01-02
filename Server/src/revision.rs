//! Revision-specifier syntax shared by every command that accepts file
//! patterns: date forms, comparison operators, selector splitting and the
//! refusals used where revisions are not allowed.

/// A comparison written before a revision, changelist or date value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Compare {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

impl Compare {
    pub(super) fn matches(self, value: i64, bound: i64) -> bool {
        match self {
            Compare::Lt => value < bound,
            Compare::Le => value <= bound,
            Compare::Gt => value > bound,
            Compare::Ge => value >= bound,
            Compare::Eq => value == bound,
        }
    }
}

/// Split a leading `>=`, `<=`, `>`, `<` or `=` from a selector part.
pub(super) fn split_compare(text: &str) -> (Option<Compare>, &str) {
    if let Some(rest) = text.strip_prefix(">=") {
        (Some(Compare::Ge), rest)
    } else if let Some(rest) = text.strip_prefix("<=") {
        (Some(Compare::Le), rest)
    } else if let Some(rest) = text.strip_prefix('>') {
        (Some(Compare::Gt), rest)
    } else if let Some(rest) = text.strip_prefix('<') {
        (Some(Compare::Lt), rest)
    } else if let Some(rest) = text.strip_prefix('=') {
        (Some(Compare::Eq), rest)
    } else {
        (None, text)
    }
}

/// Whether a selector has a range/comparison shape that a single-revision
/// command such as `diff2` refuses.
pub(super) fn selector_is_range(selector: &str) -> bool {
    selector.contains(',') || split_compare(selector).0.is_some()
}

/// Whether two wildcard tokens (`*` or `...`) touch with nothing between them.
pub(super) fn adjacent_wildcards(text: &str) -> bool {
    let bytes = text.as_bytes();
    let wildcard_at = |at: usize| -> Option<usize> {
        if bytes.get(at) == Some(&b'*') {
            Some(1)
        } else if bytes[at..].starts_with(b"...") {
            Some(3)
        } else {
            None
        }
    };
    let mut at = 0;
    while at < bytes.len() {
        if let Some(len) = wildcard_at(at) {
            if wildcard_at(at + len).is_some() {
                return true;
            }
            at += len;
        } else {
            at += 1;
        }
    }
    false
}

/// How a selector after its mark is classified for archive verification
/// warnings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SelectorKind {
    Rev,
    Change,
    Time,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SelectorShape {
    pub kind: SelectorKind,
    pub op: Option<Compare>,
    pub range: bool,
    /// A comma range whose parts are all the same number.
    pub equal_range: bool,
}

/// Classify a selector including its leading `#` or `@`.
pub(super) fn selector_shape(selector: &str) -> Option<SelectorShape> {
    let (mark, body) = selector.split_at_checked(1)?;
    let (op, rest) = split_compare(body);
    let range = rest.contains(',');
    let parts: Vec<&str> = rest.split(',').collect();
    let equal_range = range && parts.len() > 1 && parts.iter().all(|part| *part == parts[0]);
    match mark {
        "#" => Some(SelectorShape {
            kind: SelectorKind::Rev,
            op,
            range: body.contains(','),
            equal_range: false,
        }),
        "@" => {
            let first = parts.first().copied().unwrap_or(rest);
            let first_time = first.is_empty()
                || first == "0"
                || first == "now"
                || selector_date_seconds(first).is_some();
            Some(SelectorShape {
                kind: if first_time { SelectorKind::Time } else { SelectorKind::Change },
                op,
                range,
                equal_range,
            })
        }
        _ => None,
    }
}

/// The first revision mark in a typed operand, if any.
pub(super) fn find_mark(typed: &str) -> Option<(usize, char)> {
    typed.char_indices().find(|(_, ch)| matches!(ch, '#' | '@'))
}

/// Split a typed operand at its first `#` or `@`.
pub(super) fn split_mark(typed: &str) -> Option<(&str, char, &str)> {
    let (at, kind) = find_mark(typed)?;
    Some((&typed[..at], kind, &typed[at + kind.len_utf8()..]))
}

pub(super) const REVISION_SPEC_CODE: &str = "805378145";
pub(super) const REVISION_SPEC_TEXT: &str = "A revision specification (# or @) cannot be used here.";
pub(super) const REVISION_RANGE_CODE: &str = "805378146";
pub(super) const REVISION_RANGE_TEXT: &str = "A revision range cannot be used here.";

/// Seconds since 1970 of `2026/12/31`, with `:12:30:00` or ` 12:30:00` after it.
pub(super) fn date_seconds(text: &str) -> Option<i64> {
    date_seconds_in(text, None)
}

pub(super) fn date_seconds_in(text: &str, tz: Option<&str>) -> Option<i64> {
    date_seconds_in_at(text, tz, crate::datetime::current_epoch())
}

pub(super) fn date_seconds_in_at(text: &str, tz: Option<&str>, now: i64) -> Option<i64> {
    let (day, clock) = text.split_once([':', ' ']).unwrap_or((text, "0:0:0"));
    let numbers = |text: &str, mark| -> Option<Vec<i64>> {
        text.split(mark).map(|part| part.parse::<u32>().ok().map(i64::from)).collect()
    };
    let (day, clock) = (numbers(day, '/')?, numbers(clock, ':')?);
    let ([year, month @ 1..=12, day @ 1..=31], [hour @ 0..=23, minute @ 0..=59, second @ 0..=60]) =
        (day.as_slice(), clock.as_slice())
    else {
        return None;
    };
    Some(crate::datetime::local_epoch_at_in(
        tz,
        now,
        *year,
        *month as u32,
        *day as u32,
        *hour,
        *minute,
        *second,
    ))
}

fn date_parts(text: &str, mark: char) -> Option<Vec<i64>> {
    text.split(mark)
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let raw: u64 = part.parse().ok()?;
            Some(i64::from((raw as u32) as i32))
        })
        .collect()
}

fn civil_days(year: i64, month: i64, day: i64) -> Option<i64> {
    let year = year.checked_sub(i64::from(month <= 2))?;
    let era = year.div_euclid(400);
    let year_of_era = year.checked_sub(era.checked_mul(400)?)?;
    let month_prime = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era
        .checked_mul(365)?
        .checked_add(year_of_era / 4)?
        .checked_sub(year_of_era / 100)?
        .checked_add(day_of_year)?;
    era.checked_mul(146_097)?
        .checked_add(day_of_era)?
        .checked_sub(719_468)
}

fn civil_from_days(days: i64) -> Option<(i64, u32, u32)> {
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let year = year_of_era.checked_add(era.checked_mul(400)?)?;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        (month_prime + 3) as u32
    } else {
        (month_prime - 9) as u32
    };
    Some((if month <= 2 { year + 1 } else { year }, month, day))
}

/// Reference date selectors parse fields into signed 32-bit values and
/// normalise the date in constant time; dates at or before the epoch and
/// conversions that overflow are invalid, and a day past 31 has no upper date.
fn normalized_date_seconds_in_at(text: &str, tz: Option<&str>, now: i64) -> Option<i64> {
    let (day, clock) = text.split_once([':', ' ']).unwrap_or((text, "0:0:0"));
    let day = date_parts(day, '/')?;
    let clock = date_parts(clock, ':')?;
    let ([year, month, day_of_month], [hour, minute, second]) =
        (day.as_slice(), clock.as_slice())
    else {
        return None;
    };
    if *day_of_month > 31 {
        return Some(i64::MAX);
    }
    let month_minus_one = (*month as i32).wrapping_sub(1);
    let mut year = year.checked_add(i64::from(month_minus_one / 12))?;
    let mut month = i64::from(month_minus_one % 12 + 1);
    if month < 1 {
        month += 12;
        year = year.checked_sub(1)?;
    }
    if year <= 0 {
        return None;
    }
    let total = hour
        .checked_mul(3_600)?
        .checked_add(minute.checked_mul(60)?)?
        .checked_add(*second)?;
    let extra_days = total.div_euclid(86_400);
    let time = total.rem_euclid(86_400);
    let days = civil_days(year, month, *day_of_month)?.checked_add(extra_days)?;
    let (year, month, day) = civil_from_days(days)?;
    if year <= 0 {
        return None;
    }
    let epoch = crate::datetime::local_epoch_at_in(
        tz,
        now,
        year,
        month,
        day,
        time / 3_600,
        (time % 3_600) / 60,
        time % 60,
    );
    (epoch >= 0).then_some(epoch)
}

/// Seconds for a date selector, including reference-normalised out-of-range
/// date fields such as `2026/13/01`.
pub(super) fn selector_date_seconds(text: &str) -> Option<i64> {
    normalized_date_seconds_in_at(text, None, crate::datetime::current_epoch())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_operators_split_longest_first() {
        assert_eq!(split_compare(">=2"), (Some(Compare::Ge), "2"));
        assert_eq!(split_compare("<=2"), (Some(Compare::Le), "2"));
        assert_eq!(split_compare(">2"), (Some(Compare::Gt), "2"));
        assert_eq!(split_compare("<2"), (Some(Compare::Lt), "2"));
        assert_eq!(split_compare("=2"), (Some(Compare::Eq), "2"));
        assert_eq!(split_compare("2"), (None, "2"));
        assert_eq!(split_compare("=>2"), (Some(Compare::Eq), ">2"));
        assert!(Compare::Gt.matches(3, 1));
        assert!(!Compare::Gt.matches(1, 1));
        assert!(Compare::Le.matches(1, 1));
    }
}
