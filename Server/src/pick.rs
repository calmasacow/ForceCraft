//! Which revision of which file an argument means: `a#3`, `a#head`, `a#have`,
//! `a#none`, `a@12`, `a@label`, `a@workspace`, `a@2026/12/31` and ranges such
//! as `a@5,@7` or `a@=7`.

use super::revision::{self, Compare};
use super::*;

#[allow(unused_imports)]
pub(super) use super::revision::{
    date_seconds, date_seconds_in, date_seconds_in_at, selector_date_seconds,
};

#[derive(Clone, Debug, PartialEq)]
enum Mark {
    Head,
    None,
    /// `#=none`: an exact revision that never exists.
    ExactNone,
    /// `#=head`: only the head revision, even with `-a`.
    ExactHead,
    /// `#=have`: only the workspace revision, even with `-a`.
    ExactHeld(HashMap<String, u32>),
    Rev(u32),
    RevOp(Compare, u32),
    Change(u32),
    ChangeOp(Compare, u32),
    Time(i64),
    TimeOp(Compare, i64),
    Label(HashMap<String, u32>),
    /// What a workspace has.
    Held(HashMap<String, u32>),
}

/// One argument, read.
pub(super) struct Pick {
    pub typed: String,
    /// Depot path, perhaps with wildcards.
    pub pattern: String,
    low: Option<Mark>,
    high: Mark,
    /// Extra ANDed bounds from a mixed comma range.
    filters: Vec<(bool, Mark)>,
    /// The selector carries an explicit comparison or exact bound.
    bounded: bool,
    /// A no-revision answer chosen by a mixed `#` selector.
    empty_warning: Option<(&'static str, &'static str)>,
    /// Upper bound for `#=head,N` / `#=have,N` (and the bare forms):
    /// select head/have when N is at least that revision, below otherwise.
    hash_bound: Option<u32>,
    /// Whether the argument said more than a path.
    pub marked: bool,
    /// Also matches a file of this name in any folder.
    pub anywhere: bool,
}

/// A message instead of an answer: code, text and its values.
pub(super) type Refusal = (&'static str, &'static str, Vec<(&'static str, String)>);

pub(super) fn refuse(stream: &mut impl Write, (code, text, values): &Refusal) -> std::io::Result<()> {
    let values: Vec<(&str, &str)> = values.iter().map(|(name, value)| (*name, value.as_str())).collect();
    send_message_line(stream, code, text, &values)
}

/// Our own clients end with an error when nothing was found.
fn nothing_code(code: &'static str) -> &'static str {
    FOREIGN.with(|foreign| foreign.get()).then_some(code).unwrap_or("822220069")
}

/// The files of a label with their revisions; `None` if there is no such label.
fn label_rows(st: &State, name: &str) -> Option<HashMap<String, u32>> {
    let known = stored_key(&st.label_revs, name)
        .or_else(|| stored_key(&st.labels, name))
        .or_else(|| stored_key(&st.label_specs, name))?;
    if let Some(rows) = st.label_revs.get(&known) {
        return Some(rows.clone());
    }
    // Old labels only list their files.
    let files = st.labels.get(&known).into_iter().flatten();
    Some(files.map(|file| (file.clone(), st.files.get(file).map_or(1, |rec| rec.head_rev))).collect())
}

fn held_rows(st: &State, client: &str) -> HashMap<String, u32> {
    let prefix = have_key(client, "");
    let held = st.have.keys().filter_map(|key| Some((key, key.strip_prefix(&prefix)?)));
    held.map(|(key, depot)| (depot.to_string(), st.have_rev.get(key).copied().unwrap_or(1))).collect()
}

fn mark(st: &State, client: &str, kind: char, text: &str) -> Result<Mark, Refusal> {
    if text.is_empty()
        || (kind == '@' && text.contains(['@', '#']))
        || (kind == '#' && text.contains('#'))
    {
        let words = "Unintelligible revision specification '%arg%'.";
        let shown = if text.starts_with('#') { "" } else { text };
        return Err(("822155366", words, vec![("arg", shown.to_string())]));
    }
    let (comparison, rest) = revision::split_compare(text);
    if kind == '#' {
        if let Some(comparison) = comparison {
            if comparison == Compare::Eq {
                match rest {
                    "head" => return Ok(Mark::ExactHead),
                    "none" => return Ok(Mark::ExactNone),
                    "have" => return Ok(Mark::ExactHeld(held_rows(st, client))),
                    _ => {}
                }
            }
            let number = if rest.is_empty() {
                Some(0)
            } else {
                rest.parse::<u32>().ok()
            };
            return match number {
                Some(number) => Ok(Mark::RevOp(comparison, number)),
                None => Err((
                    "822155281",
                    "Invalid revision number '%rev%'.",
                    vec![("rev", text.to_string())],
                )),
            };
        }
        return match text {
            "head" => Ok(Mark::Head),
            "none" | "0" => Ok(Mark::None),
            "have" => Ok(Mark::Held(held_rows(st, client))),
            _ => text.parse().map(Mark::Rev).map_err(|_| {
                ("822155281", "Invalid revision number '%rev%'.", vec![("rev", text.to_string())])
            }),
        };
    }
    if let Some(comparison) = comparison {
        if rest.is_empty() || rest.bytes().all(|byte| byte.is_ascii_digit()) {
            let number = if rest.is_empty() {
                0
            } else {
                rest.parse::<u32>().unwrap_or(u32::MAX)
            };
            return Ok(Mark::ChangeOp(comparison, number));
        }
        if rest == "now" {
            return Ok(Mark::TimeOp(comparison, i64::MAX));
        }
        if let Some(seconds) = selector_date_seconds(rest) {
            return Ok(Mark::TimeOp(comparison, seconds));
        }
        let words = "Invalid changelist/client/label/date '@%arg%'.";
        return Err(("822351973", words, vec![("arg", text.to_string())]));
    }
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok(Mark::Change(text.parse().unwrap_or(u32::MAX)));
    }
    if let Some(rows) = label_rows(st, text) {
        return Ok(Mark::Label(rows));
    }
    if let Some(other) = stored_key(&st.clients, text) {
        return Ok(Mark::Held(held_rows(st, &other)));
    }
    if text == "now" {
        return Ok(Mark::Time(i64::MAX));
    }
    selector_date_seconds(text).map(Mark::Time).ok_or_else(|| {
        let words = "Invalid changelist/client/label/date '@%arg%'.";
        ("822351973", words, vec![("arg", text.to_string())])
    })
}

/// Splits off everything from the first `#` or `@`. A stored file with such a
/// character in its name, as our own clients can add, is still found.
fn split<'t>(st: &State, cwd: &str, typed: &'t str) -> (&'t str, &'t str) {
    let known = |path: &str| stored_key(&st.files, &depot_for(cwd, path)).is_some();
    let ends: Vec<usize> = typed.match_indices(['#', '@']).map(|(at, _)| at).collect();
    if ends.is_empty() || (ends[0] > 0 && known(typed)) {
        return (typed, "");
    }
    let end = ends.iter().rev().find(|end| **end > 0 && known(&typed[..**end]));
    typed.split_at(*end.unwrap_or(&ends[0]))
}

/// A revision specification cannot be used by a command that only names whole
/// files. A raw legacy file name that contains one of those characters stays
/// addressable when the whole spelling is a known depot path.
pub(super) fn refuses_revision_spec(st: &State, cwd: &str, typed: &str) -> Option<Refusal> {
    if revision::find_mark(typed).is_none() {
        return None;
    }
    if stored_key(&st.files, &depot_for(cwd, typed)).is_some() {
        return None;
    }
    Some((
        revision::REVISION_SPEC_CODE,
        revision::REVISION_SPEC_TEXT,
        Vec::new(),
    ))
}

/// Adjacent wildcard tokens have no meaning in a depot pattern.
pub(super) fn wildcard_juxtaposition(typed: &str) -> Option<Refusal> {
    let path = revision::split_mark(typed).map_or(typed, |(path, _, _)| path);
    if revision::adjacent_wildcards(path) {
        return Some((
            "824643658",
            "Senseless juxtaposition of wildcards in '%arg%'.",
            vec![("arg", path.to_string())],
        ));
    }
    None
}

/// The shared operand checks for commands that take whole files only.
pub(super) fn refuses_operand(st: &State, cwd: &str, typed: &str) -> Option<Refusal> {
    wildcard_juxtaposition(typed).or_else(|| refuses_revision_spec(st, cwd, typed))
}

impl Pick {
    pub fn parse(st: &State, client: &str, cwd: &str, typed: &str) -> Result<Pick, Refusal> {
        if let Some(refusal) = wildcard_juxtaposition(typed) {
            return Err(refusal);
        }
        let (path, marks) = split(st, cwd, typed);
        let (mut low, mut high) = (None, Mark::Head);
        let mut filters: Vec<(bool, Mark)> = Vec::new();
        let mut bounded = false;
        let mut empty_warning: Option<(&'static str, &'static str)> = None;
        let mut hash_bound: Option<u32> = None;
        if let Some(kind) = marks.chars().next() {
            let text = &marks[1..];
            let mut changes = None;
            if kind == '@' && text.contains(',') {
                let mut parts: Vec<(bool, u32)> = Vec::new();
                let mut numeric = true;
                for part in text.split(',') {
                    let part = part.strip_prefix('@').unwrap_or(part);
                    let exact = part.starts_with('=');
                    let digits = part.strip_prefix('=').unwrap_or(part);
                    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                        numeric = false;
                        break;
                    }
                    parts.push((exact, digits.parse::<u32>().unwrap_or(u32::MAX)));
                }
                if numeric && parts.len() >= 2 {
                    changes = Some(parts);
                }
            }
            let has_comparison = |parts: &[&str]| {
                parts.iter().any(|part| {
                    let part = part.strip_prefix(['@', '#']).unwrap_or(part);
                    revision::split_compare(part).0.is_some()
                })
            };
            if let Some(parts) = changes {
                let (first_exact, first) = parts[0];
                let mut lower = first;
                let mut upper = first_exact.then_some(first);
                for &(exact, value) in &parts[1..] {
                    if exact {
                        lower = lower.max(value);
                    }
                    upper = Some(upper.map_or(value, |bound| bound.min(value)));
                }
                low = Some(Mark::Change(lower));
                high = Mark::Change(upper.expect("at least one later change part"));
            } else if (kind == '@' || kind == '#') && text.contains(',') {
                bounded = true;
                let parts: Vec<&str> = text.split(',').collect();
                let normalized: Vec<&str> = parts
                    .iter()
                    .map(|part| part.strip_prefix(['#', '@']).unwrap_or(part))
                    .collect();
                let below = (
                    "554768788",
                    "[%argc% - no|No] revision(s) below that revision.",
                );
                if kind == '#' && normalized[0].starts_with('=') {
                    let exact = normalized[0].strip_prefix('=').unwrap_or(normalized[0]);
                    let later = &normalized[1..];
                    let all_later_exact = later.iter().all(|part| part.starts_with('='));
                    match exact {
                        "head" | "have" => {
                            let exact_mark = if exact == "head" {
                                Mark::ExactHead
                            } else {
                                Mark::ExactHeld(held_rows(st, client))
                            };
                            if all_later_exact {
                                high = exact_mark;
                                for part in later {
                                    let value = part.strip_prefix('=').unwrap_or(part);
                                    if value == exact || value == "head" || value == "have" {
                                        continue;
                                    }
                                    if let Ok(number) = value.parse::<u32>() {
                                        filters.push((false, Mark::RevOp(Compare::Eq, number)));
                                    } else {
                                        high = Mark::ExactNone;
                                    }
                                }
                            } else if later.len() == 1 {
                                let bound = later[0];
                                if bound == exact || bound == "head" || bound == "have" {
                                    high = exact_mark;
                                } else if bound == "none" || bound == "0" {
                                    high = exact_mark;
                                    hash_bound = Some(0);
                                } else if let Ok(number) = bound.parse::<u32>() {
                                    high = exact_mark;
                                    hash_bound = Some(number);
                                } else {
                                    high = exact_mark;
                                }
                            } else {
                                high = exact_mark;
                            }
                        }
                        "none" | "0" => {
                            high = Mark::ExactNone;
                        }
                        _ => {
                            if let Ok(number) = exact.parse::<u32>() {
                                if number == 0 {
                                    high = Mark::ExactNone;
                                } else if all_later_exact {
                                    let same = later.iter().all(|part| {
                                        part.strip_prefix('=').unwrap_or(part) == exact
                                    });
                                    high = if same {
                                        Mark::RevOp(Compare::Eq, number)
                                    } else {
                                        Mark::ExactNone
                                    };
                                } else if later.len() == 1 && !later[0].starts_with(['<', '>', '=']) {
                                    let bound = later[0];
                                    if let Ok(upper) = bound.parse::<u32>() {
                                        if number <= upper {
                                            high = Mark::RevOp(Compare::Eq, number);
                                        } else {
                                            high = Mark::ExactNone;
                                            empty_warning = Some(below);
                                        }
                                    } else if bound == "none" || bound == "0" {
                                        high = Mark::ExactNone;
                                        empty_warning = Some(below);
                                    } else {
                                        high = Mark::RevOp(Compare::Eq, number);
                                    }
                                } else {
                                    high = Mark::RevOp(Compare::Eq, number);
                                }
                            } else {
                                high = mark(st, client, '#', normalized[0])?;
                            }
                        }
                    }
                } else if kind == '#'
                    && normalized.iter().any(|part| part.starts_with('='))
                {
                    let exact_index = normalized
                        .iter()
                        .position(|part| part.starts_with('='))
                        .expect("exact part");
                    let first_mark = if exact_index > 0 {
                        mark(st, client, '#', normalized[0])?
                    } else {
                        Mark::Head
                    };
                    let exact = normalized[exact_index]
                        .strip_prefix('=')
                        .unwrap_or(normalized[exact_index]);
                    if exact == "none" || exact == "0" {
                        high = Mark::ExactNone;
                    } else if exact == "head" {
                        high = Mark::ExactHead;
                        if exact_index > 0 && matches!(first_mark, Mark::Rev(_) | Mark::None) {
                            low = Some(first_mark);
                        }
                    } else if exact == "have" {
                        high = Mark::ExactHeld(held_rows(st, client));
                    } else if let Ok(number) = exact.parse::<u32>() {
                        high = Mark::RevOp(Compare::Eq, number);
                        if exact_index > 0 && matches!(first_mark, Mark::Rev(_) | Mark::None) {
                            low = Some(first_mark);
                        }
                    } else {
                        high = mark(st, client, '#', normalized[exact_index])?;
                    }
                } else if parts.len() == 2 && !has_comparison(&parts) {
                    let to = parts[1];
                    let (to_kind, to) = match to.strip_prefix(['#', '@']) {
                        Some(rest) => (to.chars().next().unwrap_or(kind), rest),
                        None => (kind, to),
                    };
                    let first = parts[0].strip_prefix(['#', '@']).unwrap_or(parts[0]);
                    let bound = if to == "none" || to == "0" {
                        Some(0)
                    } else {
                        to.parse::<u32>().ok()
                    };
                    if kind == '#' && (first == "head" || first == "have") && bound.is_some() {
                        high = if first == "head" {
                            Mark::ExactHead
                        } else {
                            Mark::ExactHeld(held_rows(st, client))
                        };
                        hash_bound = bound;
                    } else {
                        low = Some(mark(st, client, kind, parts[0])?);
                        high = mark(st, client, to_kind, to)?;
                    }
                } else {
                    for (index, raw) in parts.iter().enumerate() {
                        if raw.is_empty() {
                            let words = "Unintelligible revision specification '%arg%'.";
                            let arg = if index == 0 { "" } else { parts[0] };
                            return Err(("822155366", words, vec![("arg", arg.to_string())]));
                        }
                        let (part_kind, part_text) = if index == 0 {
                            (kind, *raw)
                        } else {
                            match raw.strip_prefix(['#', '@']) {
                                Some(rest) => (raw.chars().next().unwrap_or(kind), rest),
                                None => (kind, *raw),
                            }
                        };
                        let value = mark(st, client, part_kind, part_text)?;
                        filters.push((index > 0, value));
                    }
                    bounded = true;
                    if kind == '#' {
                        if let (Some(op), _) = revision::split_compare(normalized[0]) {
                            match op {
                                Compare::Lt | Compare::Le => empty_warning = Some(below),
                                Compare::Gt | Compare::Ge => empty_warning = Some((
                                    "554768777",
                                    "[%argc% - no|No] revision(s) above that revision.",
                                )),
                                Compare::Eq => {}
                            }
                        }
                    }
                }
            } else if let Some(one) = text.strip_prefix('=').filter(|_| kind == '@') {
                let mark_text = if one.is_empty() { "0" } else { one };
                match mark(st, client, kind, mark_text) {
                    Ok(value) => {
                        high = value;
                        low = Some(high.clone());
                    }
                    Err((code, words, mut values)) => {
                        if code == "822351973" {
                            for (name, value) in &mut values {
                                if *name == "arg" {
                                    *value = text.to_string();
                                }
                            }
                        }
                        return Err((code, words, values));
                    }
                }
            } else {
                let has_compare = revision::split_compare(text).0.is_some();
                if (kind == '@' || kind == '#') && has_compare {
                    let value = mark(st, client, kind, text)?;
                    bounded = true;
                    let lower_or_upper = matches!(
                        value,
                        Mark::RevOp(Compare::Gt | Compare::Ge, _)
                            | Mark::ChangeOp(Compare::Gt | Compare::Ge, _)
                            | Mark::TimeOp(Compare::Gt | Compare::Ge, _)
                    );
                    if lower_or_upper {
                        low = Some(value);
                        high = Mark::Head;
                    } else {
                        high = value;
                    }
                } else {
                    high = mark(st, client, kind, text)?;
                }
            }
        }
        let pattern = if path.is_empty() { "//...".to_string() } else { depot_for(cwd, path) };
        Ok(Pick {
            typed: typed.to_string(),
            pattern,
            low,
            high,
            filters,
            bounded,
            empty_warning,
            hash_bound,
            marked: !marks.is_empty(),
            anywhere: false,
        })
    }

    /// Means what this workspace has, when the argument was only a path.
    fn held_by_default(mut self, st: &State, client: &str) -> Pick {
        if !self.marked {
            self.high = Mark::Held(held_rows(st, client));
        }
        self
    }

    /// Makes a changelist or date alone mean only what was submitted with it,
    /// not the newest up to it.
    pub fn exactly(&mut self) {
        if self.low.is_none() && matches!(self.high, Mark::Change(_) | Mark::Time(_)) {
            self.low = Some(self.high.clone());
        }
    }

    pub fn ranged(&self) -> bool {
        self.low.is_some()
            || self.bounded
            || !self.filters.is_empty()
            || self.empty_warning.is_some()
            || self.hash_bound.is_some()
    }

    /// Whether no revision at all is asked for.
    pub fn none(&self) -> bool {
        self.high == Mark::None
    }

    /// The changelist of `@=7`.
    pub fn one_change(&self) -> Option<u32> {
        match (&self.low, &self.high) {
            (Some(Mark::Change(low)), Mark::Change(high)) if low == high => Some(*low),
            _ => None,
        }
    }

    fn change_bound(mark: &Mark) -> bool {
        matches!(
            mark,
            Mark::Head
                | Mark::None
                | Mark::Change(_)
                | Mark::ChangeOp(_, _)
                | Mark::Time(_)
                | Mark::TimeOp(_, _)
        )
    }

    /// Whether changelists alone decide what is meant, see [`Pick::takes`].
    pub fn by_change(&self) -> bool {
        Self::change_bound(&self.high)
            && self.low.as_ref().is_none_or(Self::change_bound)
            && self
                .filters
                .iter()
                .all(|(_, mark)| matches!(mark, Mark::Head | Mark::None | Mark::Change(_) | Mark::ChangeOp(_, _) | Mark::Time(_) | Mark::TimeOp(_, _)))
    }

    /// Whether what `change` did to a file is meant.
    pub fn takes(&self, change: &ChangeRecord) -> bool {
        let number = i64::from(change.number);
        let below = match &self.high {
            Mark::None | Mark::ExactNone => false,
            Mark::Change(max) => change.number <= *max,
            Mark::ChangeOp(op, bound) => op.matches(number, i64::from(*bound)),
            Mark::Time(max) => change.time <= *max,
            Mark::TimeOp(op, bound) => op.matches(change.time, *bound),
            _ => true,
        };
        below
            && match &self.low {
                Some(Mark::Change(min)) => change.number >= *min,
                Some(Mark::ChangeOp(op, bound)) => op.matches(number, i64::from(*bound)),
                Some(Mark::Time(min)) => change.time >= *min,
                Some(Mark::TimeOp(op, bound)) => op.matches(change.time, *bound),
                _ => true,
            }
            && self.filters.iter().all(|(upper, mark)| {
                let matches = match mark {
                    Mark::Head | Mark::ExactHead | Mark::ExactHeld(_) => true,
                    Mark::None => !upper,
                    Mark::ExactNone => false,
                    Mark::Change(bound) => {
                        if *upper {
                            change.number <= *bound
                        } else {
                            change.number >= *bound
                        }
                    }
                    Mark::ChangeOp(op, bound) => op.matches(number, i64::from(*bound)),
                    Mark::Time(bound) => {
                        if *upper {
                            change.time <= *bound
                        } else {
                            change.time >= *bound
                        }
                    }
                    Mark::TimeOp(op, bound) => op.matches(change.time, *bound),
                    _ => false,
                };
                matches
            })
    }

    pub fn matches(&self, depot: &str) -> bool {
        depot_matches(&self.pattern, depot) || (self.anywhere && basename_eq(&self.pattern, depot))
    }

    /// The files the path names.
    pub fn files<'s>(&self, st: &'s State) -> Vec<(&'s String, &'s FileRecord)> {
        if !is_pattern(&self.pattern) && !self.anywhere {
            let key = stored_key(&st.files, &self.pattern);
            return key.and_then(|key| st.files.get_key_value(&key)).into_iter().collect();
        }
        // The files of one changelist are known without looking at all others.
        let one = self.one_change().and_then(|number| st.changes.get(&number));
        if let Some(change) = one {
            let named: BTreeSet<&String> = change.files.iter().filter(|depot| self.matches(depot)).collect();
            if !named.is_empty() {
                return named.into_iter().filter_map(|depot| st.files.get_key_value(depot)).collect();
            }
        }
        let mut found: Vec<_> = st.files.iter().filter(|(depot, _)| self.matches(depot)).collect();
        found.sort_unstable_by_key(|(depot, _)| *depot);
        found
    }

    /// Reads the histories this argument needs.
    pub fn load(&self, state: &Arc<RwLock<State>>, root: &str, every: bool) {
        if self.high == Mark::Head && self.low.is_none() && self.filters.is_empty() && !every {
            return;
        }
        let lazy: Vec<String> = {
            let st = state.read_ok();
            let files = self.files(&st).into_iter().filter(|(_, file)| file.history_lazy);
            files.map(|(depot, _)| depot.clone()).collect()
        };
        hydrate_histories(state, root, &lazy);
    }

    fn filter_matches(
        mark: &Mark,
        upper: bool,
        rev: &(u32, &str, u32),
        time: i64,
        depot: &str,
        head_rev: u32,
    ) -> bool {
        match mark {
            Mark::Head => true,
            Mark::None => !upper,
            Mark::ExactNone => false,
            Mark::ExactHead => rev.0 == head_rev,
            Mark::ExactHeld(rows) => rows.get(depot).is_some_and(|bound| rev.0 == *bound),
            Mark::Rev(bound) => {
                if upper {
                    rev.0 <= *bound
                } else {
                    rev.0 >= *bound
                }
            }
            Mark::RevOp(op, bound) => op.matches(i64::from(rev.0), i64::from(*bound)),
            Mark::Change(bound) => {
                if upper {
                    rev.2 <= *bound
                } else {
                    rev.2 >= *bound
                }
            }
            Mark::ChangeOp(op, bound) => op.matches(i64::from(rev.2), i64::from(*bound)),
            Mark::Time(bound) => {
                if upper {
                    time <= *bound
                } else {
                    time >= *bound
                }
            }
            Mark::TimeOp(op, bound) => op.matches(time, *bound),
            Mark::Label(rows) | Mark::Held(rows) => rows.get(depot).is_some_and(|bound| {
                if upper {
                    rev.0 <= *bound
                } else {
                    rev.0 >= *bound
                }
            }),
        }
    }

    /// The revisions of one file that are meant, newest first: number, action
    /// and change. Only the newest one, unless `every`.
    pub fn revisions<'f>(
        &self,
        st: &State,
        depot: &str,
        file: &'f FileRecord,
        every: bool,
    ) -> Vec<(u32, &'f str, u32)> {
        if self.high == Mark::Head && self.low.is_none() && self.filters.is_empty() && !every {
            return vec![(file.head_rev, file.head_action.as_str(), file.head_change)];
        }
        let time = |rev: &(u32, &str, u32)| {
            let stored = file.revisions.iter().find(|known| known.rev == rev.0).map_or(0, |known| known.time);
            if stored > 0 { stored } else { st.changes.get(&rev.2).map_or(0, |change| change.time) }
        };
        let exact = self.low.is_none() && !every && self.filters.is_empty();
        let below = |rev: &(u32, &str, u32)| match &self.high {
            Mark::Head => true,
            Mark::None | Mark::ExactNone => false,
            Mark::ExactHead => {
                rev.0 == file.head_rev
                    && self.hash_bound.is_none_or(|upper| file.head_rev <= upper)
            }
            Mark::ExactHeld(rows) => rows.get(depot).is_some_and(|bound| {
                rev.0 == *bound && self.hash_bound.is_none_or(|upper| *bound <= upper)
            }),
            Mark::Rev(max) => rev.0 <= *max && (!exact || rev.0 == *max),
            Mark::RevOp(op, bound) => op.matches(i64::from(rev.0), i64::from(*bound)),
            Mark::Change(max) => rev.2 <= *max,
            Mark::ChangeOp(op, bound) => op.matches(i64::from(rev.2), i64::from(*bound)),
            Mark::Time(max) => time(rev) <= *max,
            Mark::TimeOp(op, bound) => op.matches(time(rev), *bound),
            Mark::Label(rows) | Mark::Held(rows) => rows.get(depot).is_some_and(|max| rev.0 <= *max),
        };
        let above = |rev: &(u32, &str, u32)| match &self.low {
            None | Some(Mark::None) => true,
            Some(Mark::ExactNone) => false,
            Some(Mark::ExactHead) => rev.0 >= file.head_rev,
            Some(Mark::ExactHeld(rows)) => rows.get(depot).is_some_and(|bound| rev.0 >= *bound),
            Some(Mark::Head) => rev.0 >= file.head_rev,
            Some(Mark::Rev(min)) => rev.0 >= *min,
            Some(Mark::RevOp(op, bound)) => op.matches(i64::from(rev.0), i64::from(*bound)),
            Some(Mark::Change(min)) => rev.2 >= *min,
            Some(Mark::ChangeOp(op, bound)) => op.matches(i64::from(rev.2), i64::from(*bound)),
            Some(Mark::Time(min)) => time(rev) >= *min,
            Some(Mark::TimeOp(op, bound)) => op.matches(time(rev), *bound),
            Some(Mark::Label(rows) | Mark::Held(rows)) => rows.get(depot).is_some_and(|min| rev.0 >= *min),
        };
        let found = integrate::revisions(file).into_iter().rev().filter(|rev| {
            below(rev)
                && above(rev)
                && self
                    .filters
                    .iter()
                    .all(|(upper, mark)| {
                        Self::filter_matches(mark, *upper, rev, time(rev), depot, file.head_rev)
                    })
        });
        found.take(if every { usize::MAX } else { 1 }).collect()
    }

    /// What to say when no revision was found. `known` is whether the path
    /// itself names a file.
    pub fn nothing(&self, st: &State, client: &str, known: bool) -> Refusal {
        self.nothing_every(st, client, known, false)
    }

    /// As [`Pick::nothing`], with whether every revision was asked for as well
    /// as the newest one.
    pub fn nothing_every(&self, st: &State, client: &str, known: bool, every: bool) -> Refusal {
        let depot = self.pattern.trim_start_matches('/').split('/').next().unwrap_or_default();
        let real = depot == "depot" || depot.contains(['.', '*']) || stored_key(&st.depots, depot).is_some();
        if !known && !real {
            let words = "%path% - must refer to client '%client%' or a depot.";
            let end = revision::find_mark(&self.typed).map_or(self.typed.len(), |(at, _)| at);
            let path = if self.typed.starts_with("//") { &self.typed[..end] } else { self.pattern.as_str() };
            return ("838998116", words, vec![("path", path.to_string()), ("client", client.to_string())]);
        }
        if known {
            let below_text = "[%argc% - no|No] revision(s) below that revision.";
            if let Some(upper) = self.hash_bound {
                match &self.high {
                    Mark::ExactHead => {
                        let head = stored_key(&st.files, &self.pattern)
                            .and_then(|key| st.files.get(&key))
                            .map(|file| file.head_rev);
                        if head.is_some_and(|head| upper < head) {
                            return (
                                nothing_code("554768788"),
                                below_text,
                                vec![("argc", self.typed.clone())],
                            );
                        }
                    }
                    Mark::ExactHeld(rows) => {
                        let key = have_key(client, &self.pattern);
                        let Some(stored_have) = stored_key(&st.have, &key) else {
                            return (
                                nothing_code("554768760"),
                                "[%argc% - file(s)|File(s)] not on client.",
                                vec![("argc", self.typed.clone())],
                            );
                        };
                        let have_rev = st
                            .have_rev
                            .get(&stored_have)
                            .copied()
                            .or_else(|| rows.get(&self.pattern).copied())
                            .or_else(|| {
                                rows.iter()
                                    .find(|(depot, _)| depot.eq_ignore_ascii_case(&self.pattern))
                                    .map(|(_, rev)| *rev)
                            });
                        if have_rev.is_some_and(|have| upper < have) {
                            return (
                                nothing_code("554768788"),
                                below_text,
                                vec![("argc", self.typed.clone())],
                            );
                        }
                    }
                    _ => {}
                }
            }
            if let Some((code, text)) = self.empty_warning {
                return (
                    nothing_code(code),
                    text,
                    vec![("argc", self.typed.clone())],
                );
            }
        }
        let zero_change = matches!(self.high, Mark::Change(0));
        let backwards = matches!(
            (&self.low, &self.high),
            (Some(Mark::Rev(low)), Mark::Rev(high)) if low > high
        ) || matches!(
            (&self.low, &self.high),
            (Some(Mark::Head), Mark::Rev(_))
        ) || (self.ranged() && self.none());
        let single = self.low.is_none() && self.filters.is_empty();
        let (code, text) = if !known {
            ("554768759", "[%argc% - no|No] such file(s).")
        } else if zero_change {
            ("554768779", "[%argc% - no|No] file(s) as of that date.")
        } else if backwards {
            ("554768788", "[%argc% - no|No] revision(s) below that revision.")
        } else if matches!(self.high, Mark::ExactNone) {
            ("554768782", "[%argc% - no|No] file(s) at that revision.")
        } else if matches!(self.high, Mark::ExactHeld(_)) {
            ("554768760", "[%argc% - file(s)|File(s)] not on client.")
        } else if matches!(self.high, Mark::ExactHead) {
            ("554768782", "[%argc% - no|No] file(s) at that revision.")
        } else if matches!(self.high, Mark::None) {
            if every {
                ("554768788", "[%argc% - no|No] revision(s) below that revision.")
            } else {
                ("554768782", "[%argc% - no|No] file(s) at that revision.")
            }
        } else if matches!(self.high, Mark::RevOp(Compare::Lt | Compare::Le, _)) {
            ("554768788", "[%argc% - no|No] revision(s) below that revision.")
        } else if matches!(self.high, Mark::RevOp(Compare::Gt | Compare::Ge, _)) {
            ("554768777", "[%argc% - no|No] revision(s) above that revision.")
        } else if matches!(self.high, Mark::RevOp(Compare::Eq, _)) {
            ("554768782", "[%argc% - no|No] file(s) at that revision.")
        } else if single {
            match &self.high {
                Mark::ChangeOp(Compare::Lt, 0) => {
                    ("554768785", "[%argc% - no|No] revision(s) before that date.")
                }
                Mark::ChangeOp(Compare::Lt, _) => {
                    ("554768784", "[%argc% - no|No] revision(s) below those at that changelist number.")
                }
                Mark::ChangeOp(Compare::Le, 0) => {
                    ("554768779", "[%argc% - no|No] file(s) as of that date.")
                }
                Mark::ChangeOp(Compare::Le, _) => {
                    ("554768778", "[%argc% - no|No] file(s) at that changelist number.")
                }
                Mark::TimeOp(Compare::Lt, _) => {
                    ("554768785", "[%argc% - no|No] revision(s) before that date.")
                }
                Mark::TimeOp(Compare::Le | Compare::Eq, _) => {
                    ("554768779", "[%argc% - no|No] file(s) as of that date.")
                }
                Mark::TimeOp(Compare::Gt | Compare::Ge, _) => {
                    ("554768774", "[%argc% - no|No] revision(s) after that date.")
                }
                _ => self.nothing_rest(st, depot, every),
            }
        } else if matches!(self.high, Mark::Time(_)) {
            ("554768779", "[%argc% - no|No] file(s) as of that date.")
        } else if matches!(self.high, Mark::TimeOp(Compare::Lt, _)) {
            ("554768785", "[%argc% - no|No] revision(s) before that date.")
        } else if matches!(self.high, Mark::TimeOp(Compare::Le | Compare::Eq, _)) {
            ("554768779", "[%argc% - no|No] file(s) as of that date.")
        } else if matches!(self.high, Mark::TimeOp(Compare::Gt | Compare::Ge, _)) {
            ("554768774", "[%argc% - no|No] revision(s) after that date.")
        } else {
            let (code, text) = self.nothing_rest(st, depot, every);
            (code, text)
        };
        (nothing_code(code), text, vec![("argc", self.typed.clone())])
    }

    fn nothing_rest(&self, _st: &State, _depot: &str, every: bool) -> (&'static str, &'static str) {
        if matches!(self.high, Mark::Head) {
            if matches!(self.low, Some(Mark::RevOp(Compare::Gt | Compare::Ge, _))) {
                return ("554768777", "[%argc% - no|No] revision(s) above that revision.");
            }
            if matches!(self.low, Some(Mark::TimeOp(Compare::Gt | Compare::Ge, _))) {
                return ("554768774", "[%argc% - no|No] revision(s) after that date.");
            }
        }
        if self.ranged() {
            return ("554768759", "[%argc% - no|No] such file(s).");
        }
        match &self.high {
            Mark::Head | Mark::ExactHead | Mark::ExactNone | Mark::Rev(_) => {
                ("554768782", "[%argc% - no|No] file(s) at that revision.")
            }
            Mark::Change(_) => ("554768778", "[%argc% - no|No] file(s) at that changelist number."),
            Mark::Time(_) => ("554768779", "[%argc% - no|No] file(s) as of that date."),
            Mark::Label(_) => ("554768759", "[%argc% - no|No] such file(s)."),
            Mark::Held(_) | Mark::ExactHeld(_) => {
                ("554768760", "[%argc% - file(s)|File(s)] not on client.")
            }
            Mark::None if every => ("554768788", "[%argc% - no|No] revision(s) below that revision."),
            Mark::None => ("554768782", "[%argc% - no|No] file(s) at that revision."),
            _ => ("554768759", "[%argc% - no|No] such file(s)."),
        }
    }
}

/// Whether `files` or `print` is answered here, with its arguments as typed.
pub(super) fn answers(msg: &Message) -> bool {
    let args = msg.args();
    let foreign = FOREIGN.with(|foreign| foreign.get()) || tagged::on();
    match msg.func() {
        Some("user-files") => {
            foreign || args.contains(&b"-a".as_slice()) || may_be_marked(&file_operands(&args, &["-m"]))
        }
        Some("user-print") => foreign || may_be_marked(&file_operands(&args, PRINT_VALUES)),
        _ => false,
    }
}

const PRINT_VALUES: &[&str] = &["-m", "-T", "-o"];

fn too_few_arguments(stream: &mut impl Write) -> std::io::Result<()> {
    send_message_line(stream, "805372935", "Missing/wrong number of arguments.", &[])?;
    send_release(stream)
}

/// Whether an argument may say more than a path.
fn may_be_marked(args: &[String]) -> bool {
    args.iter().any(|arg| arg.contains(['#', '@']))
}

/// Answers `files` for arguments with a revision, or with `-a`.
pub(super) fn files(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    root: &str,
    (client, user, cwd): (&str, &str, &str),
    args: &[&[u8]],
) -> std::io::Result<()> {
    let has = |flag: &str| args.iter().any(|arg| *arg == flag.as_bytes());
    let (every, living) = (has("-a"), has("-e"));
    let mut left = flag_value(args, "-m")
        .and_then(|max| max.parse().ok())
        .map_or(usize::MAX, |max: usize| if max == 0 { usize::MAX } else { max });
    let mut named = file_operands(args, &["-m"]);
    if named.is_empty() {
        if FOREIGN.with(|foreign| foreign.get()) {
            return too_few_arguments(stream);
        }
        named.push(String::new());
    }
    ensure_snapshot_files(state, root);
    for typed in named {
        let parsed = Pick::parse(&state.read_ok(), client, cwd, &typed);
        let pick = match parsed {
            Ok(pick) => pick,
            Err(refusal) => {
                refuse(stream, &refusal)?;
                continue;
            }
        };
        pick.load(state, root, every);
        let mut rows = Vec::new();
        let refusal = {
            let st = state.read_ok();
            let mut hidden_matched = false;
            let mut visible_matched = false;
            let mut named = pick.files(&st);
            named.retain(|(depot, _)| {
                // A label alone stays inside the workspace view.
                let seen = !typed.starts_with(['#', '@']) || VIEW_CTX.with(|view| view.borrow().in_view(depot));
                if seen && !has_list_access(&st, user, depot) {
                    hidden_matched = true;
                }
                let listed = seen && has_list_access(&st, user, depot);
                if listed {
                    visible_matched = true;
                }
                listed
            });
            let mut found = false;
            let mut skipped_deleted = false;
            for (depot, file) in &named {
                for (rev, action, change) in pick.revisions(&st, depot, file, every) {
                    if living && deletes_file(action) {
                        skipped_deleted = true;
                        continue;
                    }
                    found = true;
                    if rows.len() < left {
                        let time = file.revisions.iter().find(|known| known.rev == rev).map_or(file.head_time, |known| known.time);
                        let kind = file.head_type.clone();
                        rows.push((depot.to_string(), rev, action.to_string(), change, kind, time.to_string()));
                    }
                }
            }
            if found {
                None
            } else if hidden_matched && !visible_matched {
                Some(hidden_refusal(&typed))
            } else {
                Some(pick.nothing_every(&st, client, !named.is_empty() && !skipped_deleted, every))
            }
        };
        if let Some(refusal) = refusal {
            refuse(stream, &refusal)?;
        }
        left -= rows.len();
        for (depot, rev, action, change, kind, time) in rows {
            let (rev, change) = (format!("#{rev}"), format!("change {change}"));
            send_message_line(
                stream,
                "352327915",
                "%depotFile%%depotRev% - %action% %change% (%type%)",
                &[
                    ("depotFile", &depot),
                    ("depotRev", &rev),
                    ("action", &action),
                    ("change", &change),
                    ("type", &kind),
                    ("+time", &time),
                ],
            )?;
        }
    }
    send_release(stream)
}

/// Answers `print` for arguments with a revision.
#[allow(clippy::too_many_arguments)]
pub(super) fn print(
    stream: &mut (impl Read + Write),
    deferred: &mut Vec<Message>,
    state: &Arc<RwLock<State>>,
    root: &str,
    (client, user, cwd): (&str, &str, &str),
    msg: &Message,
    resume: bool,
    charset: Charset,
) -> std::io::Result<()> {
    let args = msg.args();
    let has = |flag: &str| args.iter().any(|arg| *arg == flag.as_bytes());
    let mut left = flag_value(&args, "-m").and_then(|max| max.parse().ok()).unwrap_or(usize::MAX);
    let feature = flag_value(&args, "-T").unwrap_or_default();
    let foreign = FOREIGN.with(|foreign| foreign.get());
    let named = file_operands(&args, PRINT_VALUES);
    if named.is_empty() && foreign {
        return too_few_arguments(stream);
    }
    ensure_snapshot_files(state, root);
    let mut chosen: Vec<(String, FileRecord, Vec<u32>)> = Vec::new();
    for typed in named {
        let parsed = Pick::parse(&state.read_ok(), client, cwd, &typed);
        let mut pick = match parsed {
            Ok(pick) => pick,
            Err(refusal) => {
                refuse(stream, &refusal)?;
                continue;
            }
        };
        pick.anywhere = !foreign && !typed.contains('/');
        pick.load(state, root, has("-a"));
        let mut hidden = Vec::new();
        let mut denied = Vec::new();
        let refusal = {
            let st = state.read_ok();
            let files = pick.files(&st);
            let mut found = false;
            let mut hidden_matched = false;
            let mut denied_matched = false;
            for (depot, file) in &files {
                if !has_list_access(&st, user, depot) {
                    hidden_matched = true;
                    continue;
                }
                let revs = pick.revisions(&st, depot, file, has("-a"));
                if revs.is_empty() {
                    continue;
                }
                if !has_read_access(&st, user, depot) {
                    denied_matched = true;
                    continue;
                }
                found = true;
                if left > 0 {
                    left -= 1;
                    let revs = revs.into_iter().map(|rev| rev.0).collect();
                    chosen.push((depot.to_string(), file.without_content(), revs));
                }
            }
            if found {
                None
            } else if denied_matched {
                denied.push(typed.clone());
                None
            } else if hidden_matched {
                hidden.push(typed.clone());
                None
            } else {
                Some(pick.nothing_every(&st, client, !files.is_empty(), has("-a")))
            }
        };
        for depot in hidden {
            send_hidden_path(stream, &depot)?;
        }
        for depot in denied {
            send_file_permission_denied(stream, &depot)?;
        }
        if let Some(refusal) = refusal {
            refuse(stream, &refusal)?;
        }
    }
    let (archives, attributes) = {
        let st = state.read_ok();
        (st.archives.clone(), st.attributes.clone())
    };
    // Another client's `-o` takes the first file only.
    let output = flag_value(&args, "-o").filter(|_| foreign);
    if output.is_some() {
        chosen.truncate(1);
        chosen.iter_mut().for_each(|(_, _, revs)| revs.truncate(1));
    }
    // Only one file can go straight into the place the client named.
    let single = chosen.len() == 1 && chosen[0].2.len() == 1;
    let place = msg.get_str("printPath").filter(|path| !path.is_empty());
    let place = place.filter(|_| single && resume && msg.get_str("printResume") == Some("1")).map(str::to_string);
    let place = output.or(place);
    for (depot, file, revs) in &chosen {
        for rev in revs {
            let stored = file.revisions.iter().find(|known| known.rev == *rev).cloned();
            let revision = stored.unwrap_or_else(|| file.head_revision());
            if !send_print_revision(
                stream,
                deferred,
                depot,
                file,
                &revision,
                has("-q"),
                &feature,
                &attributes,
                &archives,
                place.as_deref(),
                revs.len() == 1,
                root,
                charset,
            )? {
                return Ok(());
            }
        }
    }
    send_release(stream)
}

const NOT_IN_LABEL: &str = "[%argc% - file(s)|File(s)] not in label.";

/// Answers `tag` and `labelsync`: puts file revisions into a label.
pub(super) fn label_files(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    root: &str,
    (client, user, cwd): (&str, &str, &str),
    msg: &Message,
) -> std::io::Result<()> {
    let args = msg.args();
    let has = |flag: &str| args.iter().any(|arg| *arg == flag.as_bytes());
    let sync = msg.func() == Some("user-labelsync");
    let (preview, delete, quiet) = (has("-n"), has("-d"), has("-q"));
    let label = flag_value(&args, "-l").unwrap_or_default();
    let known: &[&[u8]] = &[b"-n", b"-d", b"-q", b"-a", b"-l"];
    let unknown = args.iter().find(|arg| arg.starts_with(b"-") && !known.contains(*arg));
    if let Some(unknown) = unknown {
        let option = String::from_utf8_lossy(&unknown[1..]).into_owned();
        send_message_line(stream, "822150148", "Invalid option: -%option%.", &[("option", &option)])?;
        return send_release(stream);
    }
    let mut named = file_operands(&args, &["-l"]);
    if label.is_empty() || (named.is_empty() && !sync) {
        let (code, usage) = match sync {
            true => ("805379331", "Usage: labelsync [-a] [-d] [-n] [-q] -l label [files ...]"),
            false => ("805379400", "Usage: tag [-d] [-n] -l label files ..."),
        };
        send_message_line(stream, code, usage, &[])?;
        return send_release(stream);
    }
    if named.is_empty() {
        named.push(String::new());
    }
    ensure_snapshot_files(state, root);
    let (key, known, owned, spec) = {
        let st = state.read_ok();
        let key = stored_key(&st.label_specs, &label)
            .or_else(|| stored_key(&st.labels, &label))
            .or_else(|| stored_key(&st.label_revs, &label));
        let spec = stored_get(&st.label_specs, &label).cloned();
        let owner = spec.as_ref().is_some_and(|spec| spec.owner == user) || is_super_user(&st, user);
        (key.clone().unwrap_or_else(|| label.clone()), key.is_some(), owner, spec)
    };
    if known && !owned {
        deny_permission(stream)?;
        return send_release(stream);
    }
    if !known && (sync || delete) {
        send_message_line(
            stream,
            "855775267",
            "%type% '%name%' unknown - use '%command%' command to create it.",
            &[("type", "Label"), ("name", &label), ("command", "label")],
        )?;
        return send_release(stream);
    }
    let refusal = labels::bad_name(&state.read_ok(), &label).or_else(|| spec.as_ref().and_then(labels::locked));
    if let Some(refusal) = refusal {
        refuse(stream, &refusal)?;
        return send_release(stream);
    }
    let view = spec.map_or_else(|| labels::whole_view(&state.read_ok()), |spec| spec.view);
    let rows = label_rows(&state.read_ok(), &key).unwrap_or_default();
    // The new revision of each file that changes; none leaves the label.
    let mut changes: BTreeMap<String, Option<u32>> = BTreeMap::new();
    let mut in_sync = Vec::new();
    for typed in named {
        let parsed = Pick::parse(&state.read_ok(), client, cwd, &typed);
        let pick = match parsed {
            Ok(pick) if sync => pick.held_by_default(&state.read_ok(), client),
            Ok(pick) => pick,
            Err(refusal) => {
                refuse(stream, &refusal)?;
                continue;
            }
        };
        if delete && !sync {
            let gone: Vec<&String> = rows.keys().filter(|depot| pick.matches(depot)).collect();
            if gone.is_empty() {
                send_message_line(stream, "554768762", NOT_IN_LABEL, &[("argc", &typed)])?;
            }
            changes.extend(gone.into_iter().map(|depot| (depot.clone(), None)));
            continue;
        }
        pick.load(state, root, false);
        let st = state.read_ok();
        let mut files = pick.files(&st);
        files.retain(|(depot, _)| has_list_access(&st, user, depot));
        let any = !files.is_empty();
        files.retain(|(depot, _)| labels::in_view(&view, depot));
        if any && files.is_empty() && !(sync && rows.keys().any(|depot| pick.matches(depot))) {
            drop(st);
            send_message_line(stream, "554768762", NOT_IN_LABEL, &[("argc", &typed)])?;
            continue;
        }
        let picked: HashMap<&String, u32> = files
            .iter()
            .filter_map(|(depot, file)| Some((*depot, pick.revisions(&st, depot, file, false).first()?.0)))
            .collect();
        // Known files the workspace lacks leave the label.
        let lacking = sync && !pick.marked && any;
        if picked.is_empty() && !lacking {
            // Without files a label sync only looks at what the workspace has.
            let refusal = pick.nothing(&st, client, !files.is_empty() || sync);
            drop(st);
            refuse(stream, &refusal)?;
            continue;
        }
        let before = changes.len();
        for (depot, rev) in &picked {
            match rows.get(*depot) {
                Some(_) if delete => drop(changes.insert(depot.to_string(), None)),
                None if delete => {}
                Some(old) if old == rev => {}
                _ => drop(changes.insert(depot.to_string(), Some(*rev))),
            }
        }
        if sync && !delete && !has("-a") {
            let gone = rows.keys().filter(|depot| pick.matches(depot) && !picked.contains_key(depot));
            changes.extend(gone.map(|depot| (depot.clone(), None)));
        }
        if changes.len() == before {
            in_sync.push(typed);
        }
    }
    if !preview && !changes.is_empty() {
        let mut st = state.write_ok();
        if !known {
            let spec = LabelRecord {
                name: key.clone(),
                owner: user.to_string(),
                time: unix_now(),
                description: format!("Created by {user}."),
                options: "unlocked noautoreload".to_string(),
                view,
            };
            st.label_specs.insert(key.clone(), spec);
        }
        let mut rows = rows.clone();
        for (depot, rev) in &changes {
            match rev {
                Some(rev) => drop(rows.insert(depot.clone(), *rev)),
                None => drop(rows.remove(depot)),
            }
        }
        let mut list: Vec<String> = rows.keys().cloned().collect();
        list.sort();
        st.labels.insert(key.clone(), list);
        st.label_revs.insert(key, rows);
    }
    for (depot, rev) in changes.iter().filter(|_| !quiet) {
        let old = rows.get(depot).copied();
        let (code, text) = match (old, rev) {
            (_, None) => ("301996305", "%depotFile%%haveRev% - deleted"),
            (None, _) => ("301996304", "%depotFile%%haveRev% - added"),
            _ => ("301996307", "%depotFile%%haveRev% - updated"),
        };
        let rev = format!("#{}", rev.or(old).unwrap_or(1));
        send_message_line(stream, code, text, &[("depotFile", depot), ("haveRev", &rev)])?;
    }
    for typed in in_sync.iter().filter(|_| !quiet) {
        send_message_line(stream, "554768763", "[%argc% - label|Label] in sync.", &[("argc", typed)])?;
    }
    send_release(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_counted_like_the_calendar() {
        crate::datetime::with_timezone("UTC", || {
            for seconds in [0, 86_399, 951_782_400, 951_868_800, 1_735_689_599, 1_798_675_200, 4_107_542_400] {
                assert_eq!(date_seconds(&fmt_date_time(seconds)), Some(seconds), "{}", fmt_date_time(seconds));
                assert_eq!(date_seconds(&fmt_date(seconds)), Some(seconds - seconds.rem_euclid(86_400)));
            }
            assert_eq!(date_seconds("1970/01/02:00:00:01"), Some(86_401));
            for bad in ["2026", "2026/13/01", "2026/01/00", "x", "", "2026/01/01:25:00:00"] {
                assert_eq!(date_seconds(bad), None, "{bad}");
            }
        });
    }

    #[test]
    fn out_of_range_dates_and_multipart_changes_match_reference() {
        crate::datetime::with_timezone("UTC", || {
            assert_eq!(selector_date_seconds("2026/13/01"), date_seconds("2027/01/01"));
            assert_eq!(selector_date_seconds("2026/00/01"), date_seconds("2025/12/01"));
            assert_eq!(selector_date_seconds("2026/02/30"), date_seconds("2026/03/02"));
            assert_eq!(
                selector_date_seconds("2026/13/01:25:00:00"),
                date_seconds("2027/01/02:01:00:00")
            );
            assert_eq!(selector_date_seconds("2026/01/32"), Some(i64::MAX));
            assert_eq!(selector_date_seconds("2026/01/32:00:00:00"), Some(i64::MAX));
            assert_eq!(selector_date_seconds("not/date"), None);
        });
        let st = default_state();
        let changes = |typed: &str| {
            let pick = Pick::parse(&st, "ws", "/ws", typed).unwrap();
            (pick.low.clone(), pick.high.clone())
        };
        assert_eq!(changes("//depot/file@=1,2"), (Some(Mark::Change(1)), Mark::Change(1)));
        assert_eq!(changes("//depot/file@=1,=2"), (Some(Mark::Change(2)), Mark::Change(1)));
        assert_eq!(changes("//depot/file@1,2,3"), (Some(Mark::Change(1)), Mark::Change(2)));
        assert_eq!(changes("//depot/file@1,3,2"), (Some(Mark::Change(1)), Mark::Change(2)));
        assert_eq!(changes("//depot/file@=2,2,1"), (Some(Mark::Change(2)), Mark::Change(1)));
        assert_eq!(changes("//depot/file@1,=2,3"), (Some(Mark::Change(2)), Mark::Change(2)));
        let pick = Pick::parse(&st, "ws", "/ws", "//depot/file@2026/13/01").unwrap();
        assert!(matches!(pick.high, Mark::Time(_)));
    }

    #[test]
    fn out_of_range_dates_bounds_match_reference_and_do_not_spin() {
        crate::datetime::with_timezone("UTC", || {
            let start = std::time::Instant::now();
            for value in [
                "2026/01/01:1000000:00:00",
                "2026/01/01:1000000000:00:00",
                "2026/01/01:00:1000000000:00",
                "2026/01/01:00:00:1000000000",
                "2026/01/01:2147483647:00:00",
                "2147483647/01/01",
                "2026/01/2147483647",
                "2026/2147483647/01",
                "2026/2147483648/01",
                "2026/01/01:00:00:1000000000000",
                "2026/01/01:4294967295:00:00",
                "2026/01/01:4294967296:00:00",
            ] {
                assert!(selector_date_seconds(value).is_some(), "{value}");
            }
            assert_eq!(selector_date_seconds("2026/01/2147483647"), Some(i64::MAX));
            assert_eq!(selector_date_seconds("1970/01/01"), Some(0));
            assert_eq!(selector_date_seconds("1970/01/01:00:00:00"), Some(0));
            assert_eq!(selector_date_seconds("1970/01/01:00:00:01"), Some(1));
            assert_eq!(selector_date_seconds("1970/01/01:01:00:00"), Some(3_600));
            assert_eq!(selector_date_seconds("1970/01/32"), Some(i64::MAX));
            assert_eq!(selector_date_seconds("1969/12/32"), Some(i64::MAX));
            for value in [
                "2026/01/01:1000000000000:00:00",
                "2026/01/01:00:1000000000000:00",
                "2026/01/01:2147483648:00:00",
                "2026/01/01:00:2147483648:00",
                "2026/01/01:00:00:2147483648",
                "2147483648/01/01",
                "2026/01/2147483648",
                "1969/12/31",
                "1969/12/31:23:59:59",
            ] {
                assert_eq!(selector_date_seconds(value), None, "{value}");
            }
            for _ in 0..200 {
                assert!(selector_date_seconds("2026/01/01:2147483647:00:00").is_some());
                assert!(selector_date_seconds("2026/01/01:1000000000000:00:00").is_none());
                assert!(selector_date_seconds("2026/01/01:00:1000000000000:00").is_none());
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(2),
                "bounded date parsing took {:?}",
                start.elapsed()
            );
        });
        if Path::new("/usr/share/zoneinfo/Europe/London").is_file() {
            crate::datetime::with_timezone("Europe/London", || {
                assert_eq!(selector_date_seconds("1970/01/01:00:00:00"), None);
                assert_eq!(selector_date_seconds("1970/01/01:00:00:01"), None);
                assert_eq!(selector_date_seconds("1970/01/01:00:59:59"), None);
                assert_eq!(selector_date_seconds("1970/01/01:01:00:00"), Some(0));
                assert_eq!(selector_date_seconds("1970/01/01:01:00:01"), Some(1));
                assert_eq!(selector_date_seconds("1969/12/31:23:59:59"), None);
                assert_eq!(selector_date_seconds("1970/01/32"), Some(i64::MAX));
                assert_eq!(selector_date_seconds("1969/12/32"), Some(i64::MAX));
            });
        }
        if Path::new("/usr/share/zoneinfo/America/New_York").is_file() {
            crate::datetime::with_timezone("America/New_York", || {
                assert_eq!(selector_date_seconds("1969/12/31:18:59:59"), None);
                assert_eq!(selector_date_seconds("1969/12/31:19:00:00"), Some(0));
                assert_eq!(selector_date_seconds("1969/12/31:19:00:01"), Some(1));
                assert_eq!(selector_date_seconds("1970/01/01:00:00:00"), Some(18_000));
                assert_eq!(selector_date_seconds("1970/01/32"), Some(i64::MAX));
                assert_eq!(selector_date_seconds("1969/12/32"), Some(i64::MAX));
            });
        }
    }

    #[test]
    fn date_specs_use_the_server_timezone() {
        let seconds = 1_798_827_203; // 2027/01/01 18:13:23 UTC
        assert_eq!(date_seconds_in("2027/01/01 18:13:23", Some("UTC")), Some(seconds));
        if Path::new("/usr/share/zoneinfo/America/New_York").is_file() {
            assert_eq!(
                date_seconds_in("2027/01/01 13:13:23", Some("America/New_York")),
                Some(seconds)
            );
            assert_eq!(
                date_seconds_in("2027/01/01", Some("America/New_York")),
                Some(seconds - 13 * 3600 - 13 * 60 - 23)
            );
        }
        if Path::new("/usr/share/zoneinfo/Australia/Sydney").is_file() {
            assert_eq!(
                date_seconds_in("2027/01/02 05:13:23", Some("Australia/Sydney")),
                Some(seconds)
            );
        }
        assert_eq!(date_seconds_in("1970/01/02:00:00:01", Some("UTC")), Some(86_401));
    }

    #[test]
    fn ambiguous_date_specs_prefer_the_current_offset() {
        let summer = 1_814_443_200; // 2027/07/01 12:00 UTC
        let winter = 1_798_827_203; // 2027/01/01 18:13:23 UTC
        if Path::new("/usr/share/zoneinfo/America/New_York").is_file() {
            assert_eq!(
                date_seconds_in_at("2024/11/03:01:30:00", Some("America/New_York"), summer),
                Some(1_730_611_800)
            );
            assert_eq!(
                date_seconds_in_at("2024/11/03:01:30:00", Some("America/New_York"), winter),
                Some(1_730_615_400)
            );
        }
        if Path::new("/usr/share/zoneinfo/Australia/Sydney").is_file() {
            assert_eq!(
                date_seconds_in_at("2024/04/07:02:30:00", Some("Australia/Sydney"), winter),
                Some(1_712_417_400)
            );
            assert_eq!(
                date_seconds_in_at("2024/04/07:02:30:00", Some("Australia/Sydney"), summer),
                Some(1_712_421_000)
            );
        }
        if Path::new("/usr/share/zoneinfo/Europe/Dublin").is_file() {
            assert_eq!(
                date_seconds_in_at("2024/10/27:01:30:00", Some("Europe/Dublin"), winter),
                Some(1_729_992_600)
            );
            assert_eq!(
                date_seconds_in_at("2024/10/27:01:30:00", Some("Europe/Dublin"), summer),
                Some(1_729_989_000)
            );
        }
        let tz = Some("EST5EDT,M3.2.0,M11.1.0");
        assert_eq!(date_seconds_in_at("2024/11/03:01:00:00", tz, summer), Some(1_730_610_000));
        assert_eq!(date_seconds_in_at("2024/11/03:01:00:00", tz, winter), Some(1_730_613_600));
        assert_eq!(date_seconds_in_at("2024/03/10:02:30:00", tz, summer), Some(1_710_055_800));
        assert_eq!(date_seconds_in_at("2024/03/10:02:30:00", tz, winter), Some(1_710_055_800));
    }

    #[test]
    fn an_attached_maximum_is_split() {
        let mut msg = Message::new();
        for arg in ["-m5", "-d", "-m6", "-mx", "a"] {
            msg.put("", arg);
        }
        split_max(&mut msg);
        assert_eq!(msg.args(), [&b"-m"[..], b"5", b"-d", b"-m6", b"-mx", b"a"]);
    }

    #[test]
    fn an_argument_picks_revisions() {
        let mut st = default_state();
        let file = |changes: &[(u32, &str)]| {
            let revisions: Vec<Revision> = changes
                .iter()
                .zip(1..)
                .map(|((change, action), rev)| Revision {
                    rev,
                    change: *change,
                    action: action.to_string(),
                    time: *change as i64 * 86_400,
                    ..Default::default()
                })
                .collect();
            let last = revisions.last().unwrap().clone();
            FileRecord {
                head_rev: last.rev,
                head_action: last.action,
                head_change: last.change,
                revisions,
                ..Default::default()
            }
        };
        st.files.insert("//depot/m/a".into(), file(&[(1, "add"), (3, "edit"), (5, "edit")]));
        st.files.insert("//depot/m/b".into(), file(&[(1, "add"), (3, "delete")]));
        st.files.insert("//depot/m/icon@2x".into(), file(&[(5, "add")]));
        st.label_revs.insert("rel".into(), HashMap::from([("//depot/m/a".to_string(), 2)]));
        st.have.insert(have_key("ws", "//depot/m/b"), "/ws/m/b".into());
        st.have_rev.insert(have_key("ws", "//depot/m/b"), 1);
        st.clients.insert("ws".into(), String::new());
        let picked = |arg: &str, every: bool| -> Result<String, &str> {
            let pick = Pick::parse(&st, "ws", "/ws", arg).map_err(|refusal| refusal.0)?;
            let files = pick.files(&st);
            let mut out = Vec::new();
            for (depot, file) in &files {
                for (rev, ..) in pick.revisions(&st, depot, file, every) {
                    out.push(format!("{}#{rev}", basename(depot)));
                }
            }
            if out.is_empty() { Err(pick.nothing(&st, "ws", !files.is_empty()).1) } else { Ok(out.join(" ")) }
        };
        for (arg, want) in [
            ("//depot/m/...", "a#3 b#2 icon@2x#1"),
            ("//depot/m/...#1", "a#1 b#1 icon@2x#1"),
            ("//depot/m/...#3", "a#3"),
            ("//depot/m/...@1", "a#1 b#1"),
            ("//depot/m/...@4", "a#2 b#2"),
            ("//depot/m/...@2,@4", "a#2 b#2"),
            ("//depot/m/...@=5", "a#3 icon@2x#1"),
            ("//depot/m/...#1,2", "a#2 b#2 icon@2x#1"),
            ("//depot/m/...@rel", "a#2"),
            ("@rel", "a#2"),
            ("//depot/m/...@ws", "b#1"),
            ("//depot/m/...#have", "b#1"),
            ("//depot/m/...@1970/01/03", "a#1 b#1"),
            ("//depot/m/...@now", "a#3 b#2 icon@2x#1"),
            ("//depot/m/icon@2x", "icon@2x#1"),
            ("//depot/m/icon@2x#1", "icon@2x#1"),
        ] {
            assert_eq!(picked(arg, false).as_deref(), Ok(want), "{arg}");
        }
        assert_eq!(picked("//depot/m/a", true).as_deref(), Ok("a#3 a#2 a#1"));
        assert_eq!(picked("//depot/m/a@4", true).as_deref(), Ok("a#2 a#1"));
        for (arg, want) in [
            ("//depot/m/...@nope", "822351973"),
            ("//depot/m/a#x", "822155281"),
            ("//depot/m/a@", "822155366"),
            ("//depot/m/a@1@2", "822155366"),
            ("//depot/m/zz#1", "[%argc% - no|No] such file(s)."),
            ("//depot/m/a#9", "[%argc% - no|No] file(s) at that revision."),
            ("//depot/m/a#2,#1", "[%argc% - no|No] revision(s) below that revision."),
            ("//depot/m/icon@2x@4", "[%argc% - no|No] file(s) at that changelist number."),
            ("//nowhere/...", "%path% - must refer to client '%client%' or a depot."),
        ] {
            assert_eq!(picked(arg, false), Err(want), "{arg}");
        }
    }

    #[test]
    fn comparison_operators_and_exact_hash_selectors_match_reference() {
        crate::datetime::with_timezone("UTC", || {
            let mut st = default_state();
            let revisions: Vec<Revision> = [(1, 1, "add"), (2, 2, "edit"), (3, 3, "edit")]
                .into_iter()
                .map(|(rev, change, action)| Revision {
                    rev,
                    change,
                    action: action.into(),
                    time: change as i64 * 86_400,
                    ..Default::default()
                })
                .collect();
            st.files.insert(
                "//depot/a".into(),
                FileRecord {
                    head_rev: 3,
                    head_action: "edit".into(),
                    head_change: 3,
                    revisions,
                    ..Default::default()
                },
            );
            let picked = |arg: &str, every: bool| -> Result<String, String> {
                let pick = Pick::parse(&st, "ws", "/ws", arg).map_err(|refusal| refusal.1.to_string())?;
                let files = pick.files(&st);
                let mut out = Vec::new();
                for (depot, file) in &files {
                    for (rev, ..) in pick.revisions(&st, depot, file, every) {
                        out.push(format!("#{rev}"));
                    }
                }
                if out.is_empty() {
                    Err(pick.nothing_every(&st, "ws", !files.is_empty(), every).1.to_string())
                } else {
                    Ok(out.join(" "))
                }
            };
            for (arg, every, want) in [
                ("//depot/a@>1", false, "#3"),
                ("//depot/a@>1", true, "#3 #2"),
                ("//depot/a@>=2", true, "#3 #2"),
                ("//depot/a@<3", false, "#2"),
                ("//depot/a@<3", true, "#2 #1"),
                ("//depot/a@<=2", true, "#2 #1"),
                ("//depot/a@2,3", false, "#3"),
                ("//depot/a@>1,3", false, "#3"),
                ("//depot/a@1,>2", false, "#3"),
                ("//depot/a@>1,2,3", false, "#2"),
                ("//depot/a@<3,2", true, "#2 #1"),
                ("//depot/a@>1,=2", false, "#2"),
                ("//depot/a@=2,>1", false, "#2"),
                ("//depot/a#=2", false, "#2"),
                ("//depot/a#>1", false, "#3"),
                ("//depot/a#>1", true, "#3 #2"),
                ("//depot/a#<3", true, "#2 #1"),
                ("//depot/a#>=2", true, "#3 #2"),
                ("//depot/a#<=2", true, "#2 #1"),
                ("//depot/a#>", false, "#3"),
                ("//depot/a@>", false, "#3"),
                ("//depot/a@>1", false, "#3"),
            ] {
                assert_eq!(picked(arg, every).as_deref(), Ok(want), "{arg} every={every}");
            }
            for (arg, every, want) in [
                ("//depot/a@>3", false, "[%argc% - no|No] such file(s)."),
                ("//depot/a@=99", false, "[%argc% - no|No] such file(s)."),
                ("//depot/a@<1", false, "[%argc% - no|No] revision(s) below those at that changelist number."),
                ("//depot/a@<0", false, "[%argc% - no|No] revision(s) before that date."),
                ("//depot/a@<=0", false, "[%argc% - no|No] file(s) as of that date."),
                ("//depot/a@>now", false, "[%argc% - no|No] revision(s) after that date."),
                ("//depot/a#>3", false, "[%argc% - no|No] revision(s) above that revision."),
                ("//depot/a#<1", false, "[%argc% - no|No] revision(s) below that revision."),
                ("//depot/a#=99", false, "[%argc% - no|No] file(s) at that revision."),
                ("//depot/a#0", false, "[%argc% - no|No] file(s) at that revision."),
                ("//depot/a#0", true, "[%argc% - no|No] revision(s) below that revision."),
                ("//depot/a#none", true, "[%argc% - no|No] revision(s) below that revision."),
                ("//depot/a@=now", false, "[%argc% - no|No] file(s) as of that date."),
                ("//depot/a@=2026/01/01", false, "[%argc% - no|No] file(s) as of that date."),
            ] {
                assert_eq!(picked(arg, every), Err(want.to_string()), "{arg} every={every}");
            }
        });
    }

    #[test]
    fn wildcard_hidden_and_denied_operands_warn_with_the_typed_operand() {
        let mut st = default_state();
        st.protects = "super user root * //...\n\
write user plain * //...\n\
list user plain * -//depot/hidden/...\n\
list user plain * -//depot/bothh/...\n\
write user plain * //depot/noread/...\n\
=read user plain * -//depot/noread/...\n\
write user plain * //depot/bothr/...\n\
=read user plain * -//depot/bothr/...\n"
            .to_string();
        let record = || FileRecord {
            head_rev: 1,
            head_action: "add".into(),
            head_change: 1,
            ..Default::default()
        };
        for depot in [
            "//depot/hidden/hid.txt",
            "//depot/noread/no.txt",
            "//depot/public/ok.txt",
            "//depot/bothh/a.txt",
            "//depot/bothr/a.txt",
        ] {
            st.files.insert(depot.into(), record());
        }
        VIEW_CTX.with(|view| {
            *view.borrow_mut() = ViewCtx {
                client: "ws".into(),
                root: "/w".into(),
                rules: vec![ViewRule {
                    depot: "//depot/...".into(),
                    client: "//ws/...".into(),
                }],
                ..Default::default()
            }
        });
        let state = Arc::new(RwLock::new(st));
        let files_out = |arg: &str| -> String {
            let mut msg = Message::new();
            msg.put("", arg);
            let args = msg.args();
            let mut out = Vec::new();
            files(&mut out, &state, "", ("ws", "plain", "/w"), &args).unwrap();
            String::from_utf8_lossy(&out).into_owned()
        };
        let print_out = |arg: &str| -> String {
            let mut msg = Message::new();
            msg.put("", arg);
            let mut out = std::io::Cursor::new(Vec::new());
            let mut deferred = Vec::new();
            print(
                &mut out,
                &mut deferred,
                &state,
                "",
                ("ws", "plain", "/w"),
                &msg,
                false,
                Charset::Utf8,
            )
            .unwrap();
            String::from_utf8_lossy(out.get_ref()).into_owned()
        };
        for arg in ["hidden/hid.txt", "hidden/hid.txt#1", "//depot/hidden/..."] {
            let out = files_out(arg);
            assert!(out.contains("554768754") && out.contains(arg), "{arg}: {out}");
        }
        let out = files_out("//depot/...");
        assert!(!out.contains("554768754") && out.contains("//depot/public/ok.txt"), "{out}");
        for arg in ["//depot/noread/...", "noread/no.txt#1"] {
            let out = print_out(arg);
            assert!(out.contains("554768753") && out.contains(arg), "{arg}: {out}");
        }
        let out = print_out("//depot/hidden/...");
        assert!(out.contains("554768754") && out.contains("//depot/hidden/..."), "{out}");
        let out = print_out("//depot/both*/...");
        assert!(out.contains("554768753") && out.contains("//depot/both*/...") && !out.contains("554768754"), "{out}");
    }
}
