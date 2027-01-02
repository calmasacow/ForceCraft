//! Integration between depot paths: which revisions one file still has to take
//! from another, and the record of what it took.
//!
//! Each integration is kept as a pair of credits, one at either file, so both
//! the history of the source and that of the target can name the other.

use super::*;

/// One recorded integration, seen from the file it is stored under.
#[derive(Clone, Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
pub(super) struct Credit {
    /// `branch`, `copy`, `merge`, `edit`, `delete`, `ignored`, `moved` or
    /// `undid`.
    pub how: String,
    /// The stored file is the source; otherwise it is the target.
    #[serde(default)]
    pub into: bool,
    /// Revisions of the file this is stored under.
    pub start: u32,
    pub end: u32,
    /// The other file and its revisions.
    pub file: String,
    pub file_start: u32,
    pub file_end: u32,
}

impl Credit {
    /// What the target takes when all revisions up to `end` are now in it.
    fn whole(&self) -> bool {
        matches!(self.how.as_str(), "branch" | "copy" | "delete")
    }

    pub fn text(&self) -> String {
        match (self.how.as_str(), self.into) {
            ("ignored", true) => "ignored by".to_string(),
            ("ignored", false) => "ignored".to_string(),
            ("undid", true) => "undone by".to_string(),
            ("undid", false) => "undid".to_string(),
            (how, true) => format!("{how} into"),
            (how, false) => format!("{how} from"),
        }
    }
}

/// `#3`, or `#2,#3`.
pub(super) fn span(start: u32, end: u32) -> String {
    if start > 0 && start < end { format!("#{start},#{end}") } else { format!("#{end}") }
}

/// Stores both sides of what `to`#`rev` took from `took.file`.
pub(super) fn record(st: &mut State, to: &str, rev: u32, took: Credit) {
    let back = Credit {
        into: true,
        start: took.file_start,
        end: took.file_end,
        file: to.to_string(),
        file_start: rev,
        file_end: rev,
        how: took.how.clone(),
    };
    st.credits.entry(took.file.clone()).or_default().push(back);
    let took = Credit { into: false, start: rev, end: rev, ..took };
    st.credits.entry(to.to_string()).or_default().push(took);
}

/// Stores that `to`#`rev` is what `from` was before change `change`.
pub(super) fn record_move(st: &mut State, from: &str, to: &str, rev: u32, change: u32) {
    let Some(file) = st.files.get(from) else { return };
    let mut revs = revisions(file).into_iter().rev().skip_while(|(_, action, at)| *at >= change || deletes_file(action));
    let Some((end, ..)) = revs.next() else { return };
    let start = revs.take_while(|(_, action, _)| !deletes_file(action)).last().map_or(end, |rev| rev.0);
    let took = Credit { how: "moved".into(), file: from.into(), file_start: start, file_end: end, ..Default::default() };
    record(st, to, rev, took);
}

/// The revisions of `file` that were moved as one run before `change`.
fn moved_span(file: &FileRecord, change: u32) -> Option<(u32, u32)> {
    let revs = revisions(file);
    let before: Vec<(u32, &str, u32)> = revs
        .into_iter()
        .rev()
        .skip_while(|(_, action, at)| *at >= change || deletes_file(action))
        .collect();
    let (end, ..) = *before.first()?;
    let start = before
        .iter()
        .skip(1)
        .take_while(|(_, action, _)| !deletes_file(action))
        .last()
        .map_or(end, |rev| rev.0);
    Some((start, end))
}

fn revision_content_matches(left: &FileRecord, left_rev: u32, right: &FileRecord, right_rev: u32) -> Option<bool> {
    let left_body = content_ref_at_revision(left, left_rev)?;
    let right_body = content_ref_at_revision(right, right_rev)?;
    Some(content_refs_equal(
        &left_body,
        content_digest_at_revision(left, left_rev),
        &right_body,
        content_digest_at_revision(right, right_rev),
    ))
}

/// The legacy move endpoints of one file: move/add revision to change, and
/// moved old revision to (start, change) for each move/delete before it.
#[derive(Default)]
struct LegacyEndpoints {
    moved_add: HashMap<u32, u32>,
    moved_into: HashMap<u32, Vec<(u32, u32)>>,
}

fn legacy_endpoints(file: &FileRecord) -> LegacyEndpoints {
    let mut endpoints = LegacyEndpoints::default();
    for known in &file.revisions {
        match known.action.as_str() {
            "move/add" => {
                endpoints.moved_add.insert(known.rev, known.change);
            }
            "move/delete" => {
                if let Some((start, end)) = moved_span(file, known.change) {
                    endpoints
                        .moved_into
                        .entry(end)
                        .or_default()
                        .push((start, known.change));
                }
            }
            _ => {}
        }
    }
    endpoints
}

struct LegacyFiles {
    files: Vec<(String, FileRecord)>,
    deleted: HashMap<u32, Vec<(usize, u32, u32)>>,
    added: HashMap<u32, Vec<(usize, u32)>>,
}

fn legacy_source_files(st: &State, root: &str) -> Vec<(String, FileRecord)> {
    let has_store = !root.is_empty() && metadata::exists(root);
    if metadata_store_reads() && has_store {
        if let Ok(store) = metadata::MetadataStore::open_read(root) {
            if let Ok(records) = store.files_in("//") {
                return records
                    .into_iter()
                    .map(|(depot, record)| (depot, record.without_content()))
                    .collect();
            }
        }
    }
    if !st.files_loaded && has_store {
        if let Ok(records) = metadata::load_files(root) {
            return records
                .into_iter()
                .map(|(depot, record)| (depot, record.without_content()))
                .collect();
        }
    }
    st.files
        .iter()
        .map(|(depot, record)| (depot.clone(), record.without_content()))
        .collect()
}

/// Caches pre-credit move lookup for one command or filelog request. The
/// cross-file scan happens at most once and only when an endpoint revision
/// without kept credits is actually read.
#[derive(Default)]
pub(super) struct MoveHistory {
    legacy: Option<LegacyFiles>,
}

impl MoveHistory {
    fn legacy_files(&mut self, st: &State, root: &str) -> &LegacyFiles {
        if self.legacy.is_none() {
            let mut files = legacy_source_files(st, root);
            files.sort_by(|a, b| a.0.cmp(&b.0));
            files.dedup_by(|a, b| a.0 == b.0);
            let mut deleted: HashMap<u32, Vec<(usize, u32, u32)>> = HashMap::new();
            let mut added: HashMap<u32, Vec<(usize, u32)>> = HashMap::new();
            for (position, (_, record)) in files.iter().enumerate() {
                for known in &record.revisions {
                    match known.action.as_str() {
                        "move/add" => added
                            .entry(known.change)
                            .or_default()
                            .push((position, known.rev)),
                        "move/delete" => {
                            if let Some((start, end)) = moved_span(record, known.change) {
                                deleted
                                    .entry(known.change)
                                    .or_default()
                                    .push((position, start, end));
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.legacy = Some(LegacyFiles { files, deleted, added });
        }
        self.legacy.as_ref().expect("legacy files loaded")
    }

    fn legacy_move_from(
        &mut self,
        st: &State,
        root: &str,
        depot: &str,
        file: &FileRecord,
        rev: u32,
        change: u32,
    ) -> Option<Credit> {
        let index = self.legacy_files(st, root);
        let candidates: Vec<(usize, u32, u32)> = index
            .deleted
            .get(&change)?
            .iter()
            .copied()
            .filter(|(position, _, _)| index.files[*position].0 != depot)
            .collect();
        let chosen = candidates
            .iter()
            .copied()
            .find(|(position, _, end)| {
                revision_content_matches(&index.files[*position].1, *end, file, rev) == Some(true)
            })
            .or_else(|| candidates.first().copied())?;
        Some(Credit {
            how: "moved".into(),
            into: false,
            start: rev,
            end: rev,
            file: index.files[chosen.0].0.clone(),
            file_start: chosen.1,
            file_end: chosen.2,
        })
    }

    fn legacy_move_into(
        &mut self,
        st: &State,
        root: &str,
        depot: &str,
        file: &FileRecord,
        end: u32,
        entries: &[(u32, u32)],
    ) -> Vec<Credit> {
        let index = self.legacy_files(st, root);
        let mut out = Vec::new();
        for &(start, change) in entries {
            let Some(list) = index.added.get(&change) else { continue };
            let candidates: Vec<(usize, u32)> = list
                .iter()
                .copied()
                .filter(|(position, _)| index.files[*position].0 != depot)
                .collect();
            let chosen = candidates
                .iter()
                .copied()
                .find(|(position, new_rev)| {
                    revision_content_matches(file, end, &index.files[*position].1, *new_rev)
                        == Some(true)
                })
                .or_else(|| candidates.first().copied());
            if let Some((position, new_rev)) = chosen {
                out.push(Credit {
                    how: "moved".into(),
                    into: true,
                    start,
                    end,
                    file: index.files[position].0.clone(),
                    file_start: new_rev,
                    file_end: new_rev,
                });
            }
        }
        out
    }

    /// Where `depot`#`rev` came from when it was moved there.
    pub(super) fn move_from_record(
        &mut self,
        st: &State,
        root: &str,
        depot: &str,
        file: &FileRecord,
        rev: u32,
        change: u32,
    ) -> Option<Credit> {
        if let Some(found) = st
            .credits
            .get(depot)
            .into_iter()
            .flatten()
            .find(|credit| !credit.into && credit.how == "moved" && credit.end == rev)
        {
            return Some(found.clone());
        }
        self.legacy_move_from(st, root, depot, file, rev, change)
    }

    /// Credits for every displayed revision of one file section, with legacy
    /// move links resolved only at their move/add or move/delete endpoints.
    pub(super) fn history_credits_for(
        &mut self,
        st: &State,
        root: &str,
        user: &str,
        depot: &str,
        file: &FileRecord,
        revisions: &[Revision],
    ) -> Vec<Vec<Credit>> {
        let endpoints = legacy_endpoints(file);
        let mut all = Vec::with_capacity(revisions.len());
        for rev in revisions {
            let mut credits = existing_history_credits(st, user, depot, rev.rev);
            if !credits.iter().any(|credit| !credit.into && credit.how == "moved") {
                if let Some(change) = endpoints.moved_add.get(&rev.rev).copied() {
                    if let Some(credit) = self.legacy_move_from(st, root, depot, file, rev.rev, change) {
                        add_legacy_credit(st, user, &mut credits, credit);
                    }
                }
            }
            if !credits.iter().any(|credit| credit.into && credit.how == "moved") {
                if let Some(entries) = endpoints.moved_into.get(&rev.rev).cloned() {
                    for credit in self.legacy_move_into(st, root, depot, file, rev.rev, &entries) {
                        add_legacy_credit(st, user, &mut credits, credit);
                    }
                }
            }
            sort_credits(&mut credits);
            all.push(credits);
        }
        all
    }

    #[cfg(test)]
    fn history_credits_at(
        &mut self,
        st: &State,
        root: &str,
        user: &str,
        depot: &str,
        file: Option<&FileRecord>,
        rev: u32,
    ) -> Vec<Credit> {
        let mut credits = existing_history_credits(st, user, depot, rev);
        let Some(file) = file else {
            sort_credits(&mut credits);
            return credits;
        };
        let endpoints = legacy_endpoints(file);
        if !credits.iter().any(|credit| !credit.into && credit.how == "moved") {
            if let Some(change) = endpoints.moved_add.get(&rev).copied() {
                if let Some(credit) = self.legacy_move_from(st, root, depot, file, rev, change) {
                    add_legacy_credit(st, user, &mut credits, credit);
                }
            }
        }
        if !credits.iter().any(|credit| credit.into && credit.how == "moved") {
            if let Some(entries) = endpoints.moved_into.get(&rev).cloned() {
                for credit in self.legacy_move_into(st, root, depot, file, rev, &entries) {
                    add_legacy_credit(st, user, &mut credits, credit);
                }
            }
        }
        sort_credits(&mut credits);
        credits
    }
}

fn existing_history_credits(st: &State, user: &str, depot: &str, rev: u32) -> Vec<Credit> {
    st.credits
        .get(depot)
        .into_iter()
        .flatten()
        .filter(|credit| credit.end == rev && has_list_access(st, user, &credit.file))
        .cloned()
        .collect()
}

fn add_legacy_credit(st: &State, user: &str, credits: &mut Vec<Credit>, credit: Credit) {
    if !has_list_access(st, user, &credit.file) {
        return;
    }
    let known = credits.iter().any(|have| {
        have.into == credit.into
            && have.how == credit.how
            && have.file == credit.file
            && have.file_start == credit.file_start
            && have.file_end == credit.file_end
    });
    if !known {
        credits.push(credit);
    }
}

fn sort_credits(credits: &mut [Credit]) {
    credits.sort_by_key(|credit| {
        (
            credit.file.clone(),
            std::cmp::Reverse(credit.file_end),
            credit.into,
            credit.start,
        )
    });
}

/// Where `depot`#`rev` came from when it was moved there (snapshot form).
pub(super) fn move_from_credit(st: &State, depot: &str, rev: u32) -> Option<Credit> {
    if let Some(found) = st
        .credits
        .get(depot)
        .into_iter()
        .flatten()
        .find(|credit| !credit.into && credit.how == "moved" && credit.end == rev)
    {
        return Some(found.clone());
    }
    let file = stored_get(&st.files, depot)?;
    let change = file
        .revisions
        .iter()
        .find(|known| known.rev == rev && known.action == "move/add")?
        .change;
    let mut history = MoveHistory::default();
    history.legacy_move_from(st, "", depot, &file, rev, change)
}

/// Credits shown after revision `rev` of `depot`, including move links from
/// records written before credits were kept (snapshot form, tests only).
#[cfg(test)]
pub(super) fn history_credits(st: &State, user: &str, depot: &str, rev: u32) -> Vec<Credit> {
    let file = stored_get(&st.files, depot);
    let mut history = MoveHistory::default();
    history.history_credits_at(st, "", user, depot, file, rev)
}

/// Whether `from` is a new name moved from `to` (so `to` is its old name), or
/// the pair exists in legacy move/add and move/delete revision actions.
pub(super) fn linked_move_pair(st: &State, from: &str, to: &str) -> bool {
    if st
        .credits
        .get(from)
        .is_some_and(|credits| credits.iter().any(|credit| !credit.into && credit.how == "moved" && credit.file == to))
    {
        return true;
    }
    let (Some(from_file), Some(to_file)) = (stored_get(&st.files, from), stored_get(&st.files, to)) else {
        return false;
    };
    to_file
        .revisions
        .iter()
        .filter(|known| known.action == "move/delete")
        .any(|gone| {
            from_file
                .revisions
                .iter()
                .any(|known| known.action == "move/add" && known.change == gone.change)
        })
}

/// Forgets the integrations of `depot`, or of its revision `rev` alone.
pub(super) fn forget(st: &mut State, depot: &str, rev: Option<u32>) {
    let gone = |credit: &Credit| rev.is_none_or(|rev| credit.end == rev);
    let Some(list) = st.credits.remove(depot) else { return };
    let (dropped, kept): (Vec<Credit>, Vec<Credit>) = list.into_iter().partition(gone);
    if !kept.is_empty() {
        st.credits.insert(depot.to_string(), kept);
    }
    for credit in dropped {
        let Some(mut other) = st.credits.remove(&credit.file) else { continue };
        other.retain(|back| {
            back.file != depot
                || back.into == credit.into
                || (back.file_start, back.file_end) != (credit.start, credit.end)
                || (back.start, back.end) != (credit.file_start, credit.file_end)
        });
        if !other.is_empty() {
            st.credits.insert(credit.file, other);
        }
    }
}

// ---------------------------------------------------------------------------
// Naming the files
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Limit {
    Rev(u32),
    Change(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Limits {
    low: Option<Limit>,
    high: Option<Limit>,
}

/// Splits `path#2`, `path#2,#4`, `path@7` and `path@5,@7`. Anything else after
/// the mark is part of the name.
fn split_limits(arg: &str) -> (&str, Limits) {
    let limit = |text: &str| {
        let (mark, number) = text.split_at_checked(1)?;
        match (mark, number) {
            ("#", "head") => Some(Limit::Rev(u32::MAX)),
            ("#", number) => number.parse().ok().map(Limit::Rev),
            ("@", number) => number.parse().ok().map(Limit::Change),
            _ => None,
        }
    };
    let Some(at) = arg.find(['#', '@']) else { return (arg, Limits::default()) };
    let (path, tail) = arg.split_at(at);
    let (low, high) = match tail.split_once(',') {
        // `@5,7` is the same as `@5,@7`.
        Some((low, high)) if !high.starts_with(['#', '@']) => {
            (Some(limit(low)), limit(&format!("{}{high}", &tail[..1])))
        }
        Some((low, high)) => (Some(limit(low)), limit(high)),
        None => (None, limit(tail)),
    };
    match (low, high) {
        (Some(None), _) | (_, None) => (arg, Limits::default()),
        (low, high) => (path, Limits { low: low.flatten(), high }),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Part<'a> {
    Text(&'a str),
    /// The wildcard and which one of its kind it is.
    Wild(&'static str, u32),
}

fn parts(pattern: &str) -> Vec<Part<'_>> {
    let (mut out, mut rest, mut from) = (Vec::new(), pattern, 0);
    let (mut dots, mut stars) = (0, 0);
    while from < rest.len() {
        let tail = &rest[from..];
        let (part, size) = if tail.starts_with("...") {
            dots += 1;
            (Part::Wild("...", dots), 3)
        } else if tail.starts_with('*') {
            stars += 1;
            (Part::Wild("*", stars), 1)
        } else if let Some(number) = tail.strip_prefix("%%").and_then(|tail| tail.chars().next()?.to_digit(10)) {
            (Part::Wild("%%", number), 3)
        } else {
            from += tail.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        if from > 0 {
            out.push(Part::Text(&rest[..from]));
        }
        out.push(part);
        rest = &rest[from + size..];
        from = 0;
    }
    if !rest.is_empty() {
        out.push(Part::Text(rest));
    }
    out
}

fn same_wildcards(left: &str, right: &str) -> bool {
    let wild = |pattern: &str| -> BTreeSet<(&'static str, u32)> {
        let wild = parts(pattern).into_iter();
        wild.filter_map(|part| if let Part::Wild(kind, n) = part { Some((kind, n)) } else { None }).collect()
    };
    wild(left) == wild(right)
}

/// What each wildcard of `pattern` stands for in `path`, if it matches.
fn capture<'p>(pattern: &[Part<'_>], path: &'p str) -> Option<Vec<&'p str>> {
    match pattern.split_first() {
        None => path.is_empty().then(Vec::new),
        Some((Part::Text(text), rest)) => {
            let head = path.get(..text.len()).filter(|head| names_equal(head, text))?;
            capture(rest, &path[head.len()..])
        }
        Some((Part::Wild(kind, _), rest)) => {
            // A last `...` takes everything; otherwise the shortest text that fits.
            let ends = path.char_indices().map(|(at, _)| at).chain([path.len()]);
            let ends = ends.take_while(|end| *kind == "..." || !path[..*end].contains('/'));
            let ends: Vec<usize> = if rest.is_empty() { ends.last().into_iter().collect() } else { ends.collect() };
            ends.into_iter().find_map(|end| {
                let mut found = capture(rest, &path[end..])?;
                found.insert(0, &path[..end]);
                Some(found)
            })
        }
    }
}

/// `path` moved from the left to the right side of a mapping.
fn map_path(left: &str, right: &str, path: &str) -> Option<String> {
    let left = parts(left);
    let found = capture(&left, path)?;
    let wild = left.iter().filter(|part| matches!(part, Part::Wild(..)));
    let found: Vec<_> = wild.zip(found).collect();
    let mut out = String::new();
    for part in parts(right) {
        match part {
            Part::Text(text) => out.push_str(text),
            wild => out.push_str(found.iter().find(|(name, _)| **name == wild)?.1),
        }
    }
    Some(out)
}

/// One line of a mapping.
#[derive(Clone, Debug)]
pub(super) struct Mapping {
    exclude: bool,
    from: String,
    to: String,
}

fn view_words(line: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted) = (Vec::new(), String::new(), false);
    for c in line.chars().chain([' ']) {
        if c == '"' {
            quoted = !quoted;
        } else if quoted || !c.is_whitespace() {
            word.push(c);
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    out
}

fn branch_mapping(view: &str, reverse: bool) -> Vec<Mapping> {
    let lines = view.lines().filter_map(|line| {
        let mut words = view_words(line).into_iter();
        let (from, to) = (words.next()?, words.next()?);
        let exclude = from.starts_with('-');
        let from = from.trim_start_matches(['-', '+']).to_string();
        let (from, to) = if reverse { (to, from) } else { (from, to) };
        Some(Mapping { exclude, from, to })
    });
    lines.collect()
}

/// The files a command is about: a source and a target path each.
pub(super) struct Request {
    /// The source as it was typed; empty for a branch.
    pub name: String,
    pub limits: Limits,
    map: Vec<Mapping>,
    /// Only these sources and targets, when there are any.
    sources: Vec<String>,
    targets: Vec<String>,
    /// Target operands as typed, for diagnostics that name the operand.
    target_names: Vec<String>,
    /// Whether the command named an exact source rather than expanding a
    /// wildcard or a branch view.
    explicit_source: bool,
    /// Whether the paths came from a branch mapping (`-b`) rather than being
    /// named directly.
    from_branch: bool,
    /// Whether the mapping came from a stream (`-S`).
    from_stream: bool,
}

fn stream_branch_mappings(
    child: &StreamRecord,
    parent: &StreamRecord,
    reverse: bool,
) -> Vec<Mapping> {
    let mut out = Vec::new();
    let child_root = child.name.as_str();
    let parent_root = parent.name.as_str();
    for line in child.paths.lines() {
        let mut words = line.split_whitespace();
        let kind = words.next().unwrap_or_default();
        let path = words.next().unwrap_or("...");
        if matches!(kind, "exclude") || matches!(kind, "import" | "import+") {
            continue;
        }
        let path = path.trim_start_matches("./").trim_matches('/');
        let rel = path.trim_end_matches("...").trim_matches('/');
        let (from_root, to_root) = if reverse {
            (parent_root, child_root)
        } else {
            (child_root, parent_root)
        };
        let join = |root: &str| match rel.is_empty() {
            true => format!("{root}/..."),
            false => format!("{root}/{rel}/..."),
        };
        out.push(Mapping {
            exclude: false,
            from: join(from_root),
            to: join(to_root),
        });
    }
    if out.is_empty() {
        let (from_root, to_root) = if reverse {
            (parent_root, child_root)
        } else {
            (child_root, parent_root)
        };
        out.push(Mapping {
            exclude: false,
            from: format!("{from_root}/..."),
            to: format!("{to_root}/..."),
        });
    }
    out
}

/// A copy or merge whose view is generated from a stream and its parent.
fn request_stream(
    st: &State,
    cwd: &str,
    args: &[&[u8]],
    verb: Verb,
) -> Result<Request, (&'static str, String)> {
    let raw_stream = flag_value(args, "-S").unwrap_or_default();
    let Some(stream_key) = stored_key(&st.streams, &raw_stream) else {
        return Err((
            "855775267",
            format!("Stream '{raw_stream}' unknown - use 'stream' command to create it."),
        ));
    };
    let stream = st.streams[&stream_key].clone();
    let raw_parent = flag_value(args, "-P");
    let parent_key = match &raw_parent {
        Some(name) => match stored_key(&st.streams, name) {
            Some(key) => Some(key),
            None => {
                return Err((
                    "855775267",
                    format!("Stream '{name}' unknown - use 'stream' command to create it."),
                ))
            }
        },
        None => {
            let parent = stream.parent.as_str();
            if parent.is_empty() || parent == "none" {
                None
            } else {
                stored_key(&st.streams, parent)
            }
        }
    };
    let Some(parent_key) = parent_key else {
        return Err((
            "822220069",
            format!("Stream '{}' has no parent, therefore (command not allowed).", stream.name),
        ));
    };
    let parent = st.streams[&parent_key].clone();
    let reverse = args.iter().any(|arg| *arg == b"-r");
    let forced = args.iter().any(|arg| *arg == b"-F");
    let options: Vec<&str> = stream.options.split_whitespace().collect();
    let to_parent = !reverse;
    if !forced {
        let allowed = if to_parent {
            options.contains(&"toparent")
        } else {
            options.contains(&"fromparent")
        };
        if !allowed {
            return Err((
                "822220069",
                format!(
                    "Stream {} not configured to 'copy' or 'merge' changes in this direction.",
                    stream.name
                ),
            ));
        }
        let expected = if to_parent {
            match stream.kind.as_str() {
                "release" | "sparserel" => "merge",
                _ => "copy",
            }
        } else {
            match stream.kind.as_str() {
                "release" | "sparserel" => "copy",
                _ => "merge",
            }
        };
        let actual = if verb == Verb::Copy { "copy" } else { "merge" };
        if actual != expected {
            return Err((
                "822220069",
                format!(
                    "Stream {} needs '{expected}' not '{actual}' in this direction.",
                    stream.name
                ),
            ));
        }
        if to_parent && verb == Verb::Copy && options.contains(&"fromparent") {
            let child_maps = stream_branch_mappings(&stream, &parent, false);
            let outstanding = child_maps.iter().any(|mapping| {
                st.files.keys().any(|parent_file| {
                    let Some(child_file) = map_path(&mapping.to, &mapping.from, parent_file) else {
                        return false;
                    };
                    if st.files.get(parent_file).is_none() {
                        return false;
                    }
                    match st.files.get(&child_file) {
                        None => true,
                        Some(_) => {
                            let links = links(st, "", parent_file, &child_file);
                            missing(st, &links, parent_file, Limits::default(), false)
                                .is_some_and(|(left, _, _)| !left.is_empty())
                        }
                    }
                })
            });
            if outstanding {
                return Err((
                    "822220069",
                    format!("Stream {} cannot 'copy' over outstanding 'merge' changes.", stream.name),
                ));
            }
        }
    }
    let mappings = stream_branch_mappings(&stream, &parent, reverse);
    let named = file_operands(args, VALUE_FLAGS);
    let depot = |arg: &str| match VIEW_CTX.with(|v| v.borrow().allows_local(arg, cwd)) {
        true => Ok(depot_for(cwd, arg)),
        false => {
            let root = VIEW_CTX.with(|v| v.borrow().root.clone());
            Err(("839061543", format!("Path '{arg}' is not under client's root '{root}'.")))
        }
    };
    let mut limits = Limits::default();
    let mut targets = Vec::new();
    let mut target_names = Vec::new();
    for name in named {
        let (path, asked) = split_limits(&name);
        if asked != Limits::default() {
            limits = asked;
        }
        targets.push(depot(path)?);
        target_names.push(name);
    }
    Ok(Request {
        name: String::new(),
        limits,
        map: mappings,
        sources: Vec::new(),
        targets,
        target_names,
        explicit_source: false,
        from_branch: true,
        from_stream: true,
    })
}

/// Reads the paths of an integration command. The error is its answer.
pub(super) fn request(
    st: &State,
    cwd: &str,
    args: &[&[u8]],
    value_flags: &[&str],
) -> Result<Request, (&'static str, String)> {
    let named = file_operands(args, value_flags);
    let reverse = args.iter().any(|arg| *arg == b"-r");
    let depot = |arg: &str| match VIEW_CTX.with(|v| v.borrow().allows_local(arg, cwd)) {
        true => Ok(depot_for(cwd, arg)),
        false => {
            let root = VIEW_CTX.with(|v| v.borrow().root.clone());
            Err(("839061543", format!("Path '{arg}' is not under client's root '{root}'.")))
        }
    };
    if flag_value(args, "-S").is_some() {
        return Err(("805379477", "Streams cannot be integrated with -S here; name both paths.".into()));
    }
    let Some(branch) = flag_value(args, "-b") else {
        let [from, to] = named.as_slice() else {
            return Err(("805372935", "Missing/wrong number of arguments.".into()));
        };
        let (path, limits) = split_limits(from);
        let map = Mapping { exclude: false, from: depot(path)?, to: depot(to)? };
        if !same_wildcards(&map.from, &map.to) {
            let text = format!("Incompatible wildcards '{}' <-> '{}'.", map.from, map.to);
            return Err(("838994433", text));
        }
        let (sources, targets) = (Vec::new(), Vec::new());
        let explicit_source = !is_pattern(path);
        return Ok(Request {
            name: path.to_string(),
            limits,
            map: vec![map],
            sources,
            targets,
            target_names: Vec::new(),
            explicit_source,
            from_branch: false,
            from_stream: false,
        });
    };
    let Some(spec) = stored_get(&st.branches, &branch) else {
        let text = format!("Branch '{branch}' unknown - use 'branch' command to create it.");
        return Err(("822220069", text));
    };
    let mut limits = Limits::default();
    let mut paths = |args: Vec<String>| {
        let paths = args.iter().map(|arg| {
            let (path, asked) = split_limits(arg);
            if asked != Limits::default() {
                limits = asked;
            }
            depot(path)
        });
        paths.collect::<Result<Vec<String>, _>>()
    };
    let sources = paths(flag_value(args, "-s").into_iter().collect())?;
    let targets = paths(named.clone())?;
    let map = branch_mapping(&spec.view, reverse);
    let name = named.first().map(|name| split_limits(name).0.to_string()).unwrap_or_default();
    let explicit_source = if sources.is_empty() {
        map.iter().any(|line| !line.exclude && !is_pattern(&line.from))
    } else {
        sources.iter().any(|source| !is_pattern(source))
    };
    Ok(Request {
        name,
        limits,
        map,
        sources,
        targets,
        target_names: Vec::new(),
        explicit_source,
        from_branch: true,
        from_stream: false,
    })
}

/// Whether the workspace can hold a file below the fixed start of `pattern`.
fn to_is_mapped(pattern: &str) -> bool {
    let fixed = match parts(pattern).first() {
        Some(Part::Text(text)) => text.to_string(),
        _ => return true,
    };
    VIEW_CTX.with(|v| {
        let view = v.borrow();
        view.rules.is_empty()
            || view.rules.iter().any(|rule| {
                let rule = rule.depot.split(['*', '%']).next().unwrap_or_default();
                let rule = rule.split("...").next().unwrap_or_default();
                rule.starts_with(&fixed) || fixed.starts_with(rule)
            })
    })
}

impl Request {
    /// The existing sources with their targets, in the order of the targets.
    pub fn pairs(&self, st: &State) -> Vec<(String, String)> {
        let wanted = |paths: &[String], path: &str| {
            paths.is_empty() || paths.iter().any(|pattern| depot_matches(pattern, path))
        };
        let pair = |from: &String| {
            let to = self.map.iter().rev().find_map(|line| {
                map_path(&line.from, &line.to, from).map(|to| (!line.exclude).then_some(to))
            })??;
            let to = stored_key(&st.files, &to).unwrap_or(to);
            (wanted(&self.sources, from) && wanted(&self.targets, &to)).then(|| (from.clone(), to))
        };
        let mut pairs: Vec<(String, String)> = match self.map.as_slice() {
            [one] if parts(&one.from).len() == 1 => {
                stored_key(&st.files, &one.from).iter().filter_map(pair).collect()
            }
            _ => st.files.keys().filter_map(pair).collect(),
        };
        pairs.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
        pairs
    }
}

// ---------------------------------------------------------------------------
// Deciding what is left to do
// ---------------------------------------------------------------------------

/// All revisions, oldest first: number, action and change.
pub(super) fn revisions(file: &FileRecord) -> Vec<(u32, &str, u32)> {
    let mut all: Vec<_> =
        file.revisions.iter().map(|rev| (rev.rev, rev.action.as_str(), rev.change)).collect();
    if !all.iter().any(|(rev, ..)| *rev == file.head_rev) {
        all.push((file.head_rev, file.head_action.as_str(), file.head_change));
    }
    all.sort_unstable_by_key(|(rev, ..)| *rev);
    all
}

/// Integrations between two files, whichever way they went.
struct Link {
    /// Change of the revision that took; pending ones are the newest.
    change: u32,
    credit: Credit,
    /// The source took from the target.
    back: bool,
    /// That revision holds more than what it took.
    edited: bool,
    pending: bool,
}

fn links(st: &State, client: &str, from: &str, to: &str) -> Vec<Link> {
    let mut out = Vec::new();
    for (taker, other, back) in [(to, from, false), (from, to, true)] {
        let file = st.files.get(taker);
        for credit in st.credits.get(taker).into_iter().flatten() {
            // A move is no integration: the one file took the place of the other.
            if credit.into || credit.file != other || credit.how == "moved" {
                continue;
            }
            let taken = file.and_then(|file| revisions(file).into_iter().find(|rev| rev.0 == credit.end));
            let (action, change) = taken.map_or(("", 0), |(_, action, change)| (action, change));
            // A client can also change a file it only took over.
            let same = !matches!(credit.how.as_str(), "branch" | "copy")
                || same_text(st, (taker, credit.end), (other, credit.file_end));
            let edited = matches!(action, "edit" | "add") || !same;
            out.push(Link { change, credit: credit.clone(), back, edited, pending: false });
        }
    }
    let waiting = st.resolves.get(&resolve_key(client, to)).into_iter().flat_map(ResolveRecord::credits);
    for credit in waiting.filter(|credit| credit.file == from) {
        out.push(Link { change: u32::MAX, credit, back: false, edited: false, pending: true });
    }
    out
}

impl Link {
    /// Whether revision `rev` of the source needs no integration any more.
    fn covers(&self, rev: u32) -> bool {
        let credit = &self.credit;
        match self.back {
            false if credit.whole() => rev <= credit.file_end,
            false => (credit.file_start..=credit.file_end).contains(&rev),
            true if self.edited || credit.how == "edit" => false,
            true if credit.whole() => rev <= credit.end,
            true => rev == credit.end,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verb {
    Integrate,
    Merge,
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Plan {
    pub from: String,
    pub to: String,
    pub start: u32,
    pub end: u32,
    /// The text both sides started from, when known.
    base: Option<(String, u32)>,
    /// What the target is opened for: `branch`, `integrate` or `delete`.
    pub action: &'static str,
    /// What is recorded without asking; empty when it has to be resolved.
    pub how: &'static str,
    /// `delete` or `branch` when that has to be decided instead of the text.
    pub kind: &'static str,
}

pub(super) enum Step {
    Nothing { pending: bool },
    Do(Plan),
    /// A named source is being moved away and its other half is not part of
    /// the command; the reference refuses this as an incomplete move.
    MovedAway,
}

/// The revisions of `from` that `to` has not taken, with the first and last of
/// the whole span.
fn missing(
    st: &State,
    links: &[Link],
    from: &str,
    limits: Limits,
    force: bool,
) -> Option<(Vec<u32>, u32, u32)> {
    let revs = revisions(st.files.get(from)?);
    let last = match limits.high {
        None => revs.last()?.0,
        Some(Limit::Rev(max)) => revs.iter().rev().find(|rev| rev.0 <= max)?.0,
        Some(Limit::Change(max)) => revs.iter().rev().find(|rev| rev.2 <= max)?.0,
    };
    let after = |rev: &(u32, &str, u32)| match limits.low {
        None => true,
        Some(Limit::Rev(min)) => rev.0 >= min,
        Some(Limit::Change(min)) => rev.2 >= min,
    };
    // What was there before a deletion is another file.
    let born = revs.iter().filter(|rev| rev.0 < last && deletes_file(rev.1)).map(|rev| rev.0 + 1).max();
    let left: Vec<u32> = revs
        .iter()
        .filter(|rev| rev.0 <= last && rev.0 >= born.unwrap_or(0) && after(rev))
        .map(|rev| rev.0)
        .filter(|rev| force || !links.iter().any(|link| link.covers(*rev)))
        .collect();
    let first = left.first().copied().unwrap_or(last);
    Some((left, first, last))
}

/// The newest text that both files are known to hold.
fn common_base(links: &[Link], from: &str, to: &str, start: u32, limited: bool) -> Option<(String, u32)> {
    if limited && start > 1 {
        return Some((from.to_string(), start - 1));
    }
    let newest = links.iter().filter(|link| !(link.back && link.credit.how == "ignored"));
    let newest = newest.max_by_key(|link| (link.change, link.credit.end))?;
    let credit = &newest.credit;
    Some(match newest.back {
        false if credit.whole() || credit.file_end < start || newest.pending => (from.to_string(), credit.file_end),
        // One revision out of the middle was taken: the result of that.
        false => (to.to_string(), credit.end),
        true if credit.whole() && !newest.edited => (from.to_string(), credit.end),
        true => (to.to_string(), credit.file_end),
    })
}

fn same_text(st: &State, left: (&str, u32), right: (&str, u32)) -> bool {
    let text = |(depot, rev): (&str, u32)| {
        let file = st.files.get(depot)?;
        Some((content_ref_at_revision(file, rev)?, content_digest_at_revision(file, rev)))
    };
    match (text(left), text(right)) {
        (Some(left), Some(right)) => content_refs_equal(&left.0, left.1, &right.0, right.1),
        _ => false,
    }
}

pub(super) fn plan(
    st: &State,
    client: &str,
    (from, to): (&str, &str),
    limits: Limits,
    verb: Verb,
    force: bool,
    open: bool,
) -> Step {
    let links = links(st, client, from, to);
    let nothing = Step::Nothing { pending: links.iter().any(|link| link.pending) };
    let Some((left, start, end)) = missing(st, &links, from, limits, force) else {
        return nothing;
    };
    let Some(source_file) = st.files.get(from) else { return nothing };
    let source_revs = revisions(source_file);
    let moved_away = left.iter().any(|rev| {
        source_revs
            .iter()
            .any(|(number, action, _)| number == rev && *action == "move/delete")
    });
    if moved_away && verb != Verb::Copy && from != to {
        return Step::MovedAway;
    }
    let target = st.files.get(to);
    let gone = source_revs.iter().any(|rev| rev.0 == end && deletes_file(rev.1));
    let dead = target.is_some_and(|file| deletes_file(&file.head_action));
    let mut plan = Plan {
        from: from.to_string(),
        to: to.to_string(),
        start,
        end,
        base: None,
        action: "integrate",
        how: "",
        kind: "",
    };
    let old_name_of_source = linked_move_pair(st, from, to);
    if !open
        && (target.is_none()
            || (dead
                && (verb == Verb::Copy
                    || (links.is_empty() && (!old_name_of_source || force)))))
    {
        if gone || from == to {
            return nothing;
        }
        (plan.action, plan.how) = ("branch", "branch");
        return Step::Do(plan);
    }
    let head = target.map_or(0, |file| file.head_rev);
    if verb == Verb::Copy {
        if from == to || (gone && dead) || (!gone && !force && same_text(st, (from, end), (to, head))) {
            return nothing;
        }
        (plan.action, plan.how) = if gone { ("delete", "delete") } else { ("integrate", "copy") };
        return Step::Do(plan);
    }
    if left.is_empty() || from == to || (gone && (dead || links.is_empty())) {
        return nothing;
    }
    plan.base = common_base(&links, from, to, start, limits.low.is_some());
    if force && plan.base.as_ref().is_some_and(|(file, rev)| file == from && *rev > start) {
        plan.base = Some((from.to_string(), start.saturating_sub(1).max(1)));
    }
    if dead && !open {
        (plan.action, plan.kind) = ("delete", "branch");
    } else if gone {
        let untouched = !open
            && plan.base.as_ref().is_some_and(|(file, rev)| same_text(st, (file, *rev), (to, head)));
        match untouched && verb == Verb::Integrate {
            true => (plan.action, plan.how) = ("delete", "delete"),
            false => plan.kind = "delete",
        }
    }
    Step::Do(plan)
}

/// Whether taking the deletion would lose nothing that was done at the target.
pub(super) fn target_is_base(st: &State, rec: &ResolveRecord) -> bool {
    let head = st.files.get(&rec.depot).map_or(0, |file| file.head_rev);
    rec.target_rev == head
        && !rec.base_depot.is_empty()
        && same_text(st, (&rec.base_depot, rec.base_rev), (&rec.depot, head))
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// What happens once the client has the file it needs.
pub(super) struct Opening {
    /// Each with the revision the client has from now on, if that changes.
    pub opens: Vec<(OpenedFile, Option<u32>)>,
    pub merge: Option<ResolveRecord>,
}

/// The text of one revision, or where it is kept.
pub(super) struct Body {
    content: Vec<u8>,
    content_id: String,
    size: u64,
    digest: String,
    mod_time: i64,
}

impl Body {
    pub fn of(file: &FileRecord, rev: u32) -> Option<Self> {
        let digest = content_digest_at_revision(file, rev).unwrap_or_default().to_string();
        let body = content_ref_at_revision(file, rev)?;
        let (content, content_id) = (body.content.to_vec(), body.content_id.to_string());
        Some(Self { content, content_id, size: body.content_size, digest, mod_time: file.head_mod_time })
    }
}

impl Opening {
    fn settle(self, st: &mut State) {
        for (open, have) in self.opens {
            if let Some(rev) = have {
                let key = have_key(&open.client, &open.depot_file);
                remember_have(st, key, open.local_file.clone(), rev);
            }
            if !st.opened.contains_key(&open.key()) {
                st.opened.insert(open.key(), open);
            }
        }
        if let Some(merge) = self.merge {
            upsert_resolve(st, merge);
        }
    }
}

/// An integrate, merge, copy or undo under way.
#[derive(Default)]
pub(super) struct Job {
    plans: VecDeque<Plan>,
    pub undos: VecDeque<undo::Plan>,
    /// Sent to the client, which answers in the same order.
    sent: VecDeque<Opening>,
    merge: bool,
    pub client: String,
    pub change: u32,
    /// What the workspace had open before.
    open: HashSet<String>,
}

/// Files sent before the client has to answer, so that neither side ends up
/// waiting for the other to read.
const BATCH: usize = 50;

const TAKES: &str = "%depotFile%%workRev% - %action% from %fromFile%%fromRev%[ using base %baseFile%][%baseRev%][ (remapped from %remappedFrom%)]";
const SYNCS: &str = "%depotFile%%workRev% - %'sync'%/%action% from %fromFile%%fromRev%[ using base %baseFile%][%baseRev%][ (remapped from %remappedFrom%)]";
const STARTS: &str = "%depotFile%%workRev% - %action%/%'sync'% from %fromFile%%fromRev%";
pub(super) const VALUE_FLAGS: &[&str] = &["-b", "-c", "-m", "-s", "-S", "-P"];

/// Our clients end with an error when the files they name do not exist.
fn missing_code() -> &'static str {
    if FOREIGN.with(|foreign| foreign.get()) { "554768759" } else { "822220069" }
}

const ALL_DONE: &str = "[%argc% - all|All] revision(s) already integrated.";

fn say_nothing_left(stream: &mut impl Write, verb: Verb, pending: bool, name: &str) -> std::io::Result<()> {
    let (code, text) = match pending {
        _ if verb == Verb::Copy => ("554768772", "File(s) up-to-date."),
        true => ("554768755", "[%argc% - all|All] revision(s) already integrated in pending changelist."),
        false => ("554768756", ALL_DONE),
    };
    send_message_line(stream, code, text, &[("argc", name)])
}

/// Starts `integrate`, `merge` or `copy`. The answer is released unless files
/// were sent, which the client answers for `proceed`.
#[allow(clippy::too_many_arguments)]
pub(super) fn start(
    stream: &mut impl Write,
    state: &RwLock<State>,
    root: &str,
    user: &str,
    client: &str,
    cwd: &str,
    msg: &Message,
    change: Option<u32>,
    charset: Charset,
    fseq: &mut u32,
) -> std::io::Result<Job> {
    let args = msg.args();
    let has = |flag: &str| args.iter().any(|arg| *arg == flag.as_bytes());
    let verb = match msg.func() {
        Some("user-copy") => Verb::Copy,
        Some("user-merge") => Verb::Merge,
        _ => Verb::Integrate,
    };
    let word = ["integrate", "merge", "copy"][verb as usize];
    let max = flag_value(&args, "-m").and_then(|max| max.parse().ok()).unwrap_or(usize::MAX);
    if verb != Verb::Integrate {
        let usage_code = if verb == Verb::Copy { "805379522" } else { "805379595" };
        let usage = format!(
            "Usage: %'{word} [ -n ] [ -f ] [ -c change ] [ -m max ] [ -b branch ] [ -S stream [ -P parent ] ] [ -r ] [ file ... ]'%"
        );
        for option in ["-S", "-P"] {
            if args.iter().any(|arg| *arg == option.as_bytes()) && flag_value(&args, option).is_none() {
                let mut failure = Message::new();
                failure
                    .put("code0", "822150149")
                    .put("fmt0", "Option: -%option% needs argument.")
                    .put("code1", usage_code)
                    .put("fmt1", usage.as_str())
                    .put("option", &option[1..])
                    .put("func", "client-Message");
                send(stream, &failure)?;
                send_release(stream)?;
                return Ok(Job::default());
            }
        }
        if has("-P") && !has("-S") {
            send_message_line(stream, usage_code, &usage, &[])?;
            send_release(stream)?;
            return Ok(Job::default());
        }
    }
    let request = if flag_value(&args, "-S").is_some() && verb != Verb::Integrate {
        request_stream(&state.read_ok(), cwd, &args, verb)
    } else {
        request(&state.read_ok(), cwd, &args, VALUE_FLAGS)
    };
    let request = match request {
        Ok(request) => request,
        Err((code, text)) => {
            if code == "805372935" {
                let usage = format!("Usage: {word} [-n] [-f] [-c change] [-m max] {{ from to | -b branch [-r] [to ...] }}");
                send_message_line(stream, "805379416", &usage, &[])?;
            }
            send_message_line(stream, code, "%message%", &[("message", &text)])?;
            send_release(stream)?;
            return Ok(Job::default());
        }
    };
    if !request.from_stream {
        if let [Mapping { to, .. }] = request.map.as_slice() {
            if !to_is_mapped(to) {
                let to = file_operands(&args, VALUE_FLAGS).pop().unwrap_or_default();
                let text = "%path% - must refer to client '%client%' or a depot.";
                send_message_line(stream, "838994444", text, &[("path", &to), ("client", client)])?;
                send_release(stream)?;
                return Ok(Job::default());
            }
        }
    }
    let mut pairs = request.pairs(&state.read_ok());
    let found = pairs.len();
    pairs.retain(|(_, to)| VIEW_CTX.with(|v| v.borrow().in_view(to)));
    if pairs.is_empty() {
        if request.from_stream {
            let branch_target_in_view = request
                .map
                .iter()
                .any(|mapping| !mapping.exclude && to_is_mapped(&mapping.to));
            if request.target_names.is_empty() {
                if found == 0 && branch_target_in_view {
                    send_message_line(stream, missing_code(), "No such file(s).", &[])?;
                } else {
                    send_message_line(
                        stream,
                        "571545968",
                        "[%argc% - no|No] target file(s) in both client and branch view.",
                        &[("argc", "")],
                    )?;
                }
            } else {
                let mapped = request.targets.first().map(String::as_str).unwrap_or("");
                let in_client = to_is_mapped(mapped);
                let in_branch = request
                    .map
                    .iter()
                    .any(|mapping| !mapping.exclude && depot_matches(&mapping.to, mapped));
                let (code, text) = if !in_client {
                    (
                        "571546077",
                        "[%argc% - file(s)|File(s)] not in client view.",
                    )
                } else if !in_branch {
                    (
                        "571546079",
                        "[%argc% - no|No] target file(s) in branch view.",
                    )
                } else {
                    send_message_line(stream, missing_code(), "No such file(s).", &[])?;
                    send_release(stream)?;
                    return Ok(Job::default());
                };
                let argc = if verb == Verb::Copy {
                    ""
                } else {
                    request.target_names.first().map(String::as_str).unwrap_or("")
                };
                send_message_line(stream, code, text, &[("argc", argc)])?;
            }
        } else {
            let (code, text) = match found {
                0 => (missing_code(), "[%argc% - no|No] such file(s)."),
                _ => ("805379477", "%argc% - its target is not in the view of this workspace."),
            };
            send_message_line(stream, code, text, &[("argc", &request.name)])?;
        }
        send_release(stream)?;
        return Ok(Job::default());
    }
    {
        let st = state.read_ok();
        pairs.retain(|(from, to)| {
            has_read_access(&st, user, from)
                && has_open_access(&st, user, to)
                && !right_denied(&st, user, from, "branch")
        });
    }
    if pairs.is_empty() {
        deny_permission(stream)?;
        send_release(stream)?;
        return Ok(Job::default());
    }
    load_histories(state, root, &pairs);
    let mut job = Job { client: client.to_string(), merge: verb == Verb::Merge, change: change.unwrap_or(0), ..Default::default() };
    let (mut plans, mut moved_away, mut refused, mut waiting, mut pending) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), false);
    {
        let st = state.read_ok();
        let opens: HashMap<&str, &OpenedFile> = st
            .opened
            .values()
            .filter(|open| open.client == client)
            .map(|open| (open.depot_file.as_str(), open))
            .collect();
        job.open = opens.keys().map(|depot| depot.to_string()).collect();
        for (from, to) in &pairs {
            let open = opens.get(to.as_str());
            match plan(&st, client, (from, to), request.limits, verb, has("-f"), open.is_some()) {
                Step::Nothing { pending: waits } => pending |= waits,
                Step::MovedAway if !request.explicit_source => {}
                Step::MovedAway => moved_away.push(request.source_display(from)),
                Step::Do(_) if verb == Verb::Copy && open.is_some() => {
                    drop(st);
                    let text = "Can't copy to target path with files already open.";
                    send_message_line(stream, "805575225", text, &[])?;
                    send_release(stream)?;
                    return Ok(Job::default());
                }
                Step::Do(plan) => {
                    if let Some(open) = open.filter(|open| deletes_file(&open.action)) {
                        refused.push((to.clone(), open.action.clone(), None));
                    } else if let Some(first) = unsettled(&st, client, to) {
                        waiting.push((to.clone(), first));
                    } else if let Some(other) = exclusive_open_conflict(&st, client, to) {
                        refused.push((to.clone(), String::new(), Some(other)));
                    } else {
                        plans.push(plan);
                    }
                }
            }
        }
    }
    for from in &moved_away {
        if request.from_branch {
            send_message_line(
                stream,
                "554768756",
                "Move/delete(s) must be integrated along with matching move/add(s).",
                &[],
            )?;
        } else {
            send_message_line(
                stream,
                "554768756",
                "%depotFile% - move/delete(s) must be integrated along with matching move/add(s).",
                &[("depotFile", from)],
            )?;
        }
    }
    for (to, action, other) in &refused {
        if let Some((owner, other)) = other {
            let text = format!("%depotFile% - can't {word} exclusive file already opened");
            send_message_line(stream, "805379477", &text, &[("depotFile", to)])?;
            let text = "... %depotFile% - also opened by %user%@%client%";
            send_message_line(stream, "805379478", text, &[("depotFile", to), ("user", owner), ("client", other)])?;
            continue;
        }
        let text = "%depotFile% - can't %action% (already opened for %badAction%)";
        send_message_line(
            stream,
            "335550719",
            text,
            &[("depotFile", to), ("action", "integrate"), ("badAction", action)],
        )?;
    }
    for (to, first) in &waiting {
        let text = "%depotFile% - resolve what comes from %fromFile% first";
        send_message_line(stream, "805379477", text, &[("depotFile", to), ("fromFile", first)])?;
    }
    if plans.is_empty() && moved_away.is_empty() && refused.is_empty() && waiting.is_empty() {
        say_nothing_left(stream, verb, pending, &request.name)?;
    }
    plans.sort_by_key(|plan| plan.how != "delete" || job.needs_target(&state.read_ok(), plan));
    plans.truncate(max);
    if has("-n") {
        for plan in &plans {
            job.tell(stream, &state.read_ok(), plan)?;
        }
    } else {
        job.plans = plans.into();
    }
    job.proceed(stream, state, root, charset, fseq)?;
    Ok(job)
}

/// The source of what still has to be resolved at `to`.
///
/// ponytail: a file keeps one open question at a time. Asking about several
/// sources at once needs a list of resolve records for each file.
fn unsettled(st: &State, client: &str, to: &str) -> Option<String> {
    let merge = st.resolves.get(&resolve_key(client, to))?;
    (!merge.resolved).then(|| merge.source_depot.clone())
}

fn load_histories(state: &RwLock<State>, root: &str, pairs: &[(String, String)]) {
    let lazy: Vec<&String> = {
        let st = state.read_ok();
        let files = pairs.iter().flat_map(|(from, to)| [from, to]);
        files.filter(|depot| st.files.get(*depot).is_some_and(|file| file.history_lazy)).collect()
    };
    if !lazy.is_empty() {
        let mut st = state.write_ok();
        for depot in lazy {
            ensure_history_for_write(&mut st, root, depot);
        }
    }
}

impl Job {
    pub fn for_undo(client: &str, change: u32) -> Self {
        Self { client: client.to_string(), change, ..Default::default() }
    }

    /// Whether the workspace copy of the target is not its newest revision.
    fn needs_target(&self, st: &State, plan: &Plan) -> bool {
        let head = st.files.get(&plan.to).map(|file| file.head_rev);
        !self.open.contains(&plan.to) && st.have_rev.get(&have_key(&self.client, &plan.to)).copied() != head
    }

    fn tell(&self, stream: &mut impl Write, st: &State, plan: &Plan) -> std::io::Result<()> {
        let span = span(plan.start, plan.end);
        let head = st.files.get(&plan.to).map_or(1, |file| file.head_rev);
        let resolves = plan.how.is_empty();
        let (code, text) = match plan.action {
            "branch" => ("352327942", STARTS),
            "delete" if resolves => ("402659755", SYNCS),
            _ if self.needs_target(st, plan) || plan.how == "copy" => ("402659755", SYNCS),
            _ => ("402659752", TAKES),
        };
        let work = format!("#{head}");
        send_message_line(
            stream,
            code,
            text,
            &[
                ("depotFile", &plan.to),
                ("workRev", &work),
                ("action", plan.action),
                ("fromFile", &plan.from),
                ("fromRev", &span),
                ("baseFile", ""),
                ("baseRev", ""),
                ("remappedFrom", ""),
            ],
        )?;
        if !self.merge || !resolves {
            return Ok(());
        }
        send_message_line(
            stream,
            "352393926",
            "must resolve %resolveType% from %fromFile%%fromRev%[ using base %baseFile%][%baseRev%]",
            &[
                ("resolveType", if plan.kind.is_empty() { "content" } else { plan.kind }),
                ("fromFile", &plan.from),
                ("fromRev", &span),
                ("baseFile", ""),
                ("baseRev", ""),
            ],
        )
    }

    /// The client's answer for the file sent first.
    pub fn answered(&mut self, state: &RwLock<State>, done: bool) {
        if let Some(opening) = self.sent.pop_front().filter(|_| done) {
            opening.settle(&mut state.write_ok());
        }
    }

    /// Sends the next files, or ends the command when there are none.
    pub fn proceed(
        &mut self,
        stream: &mut impl Write,
        state: &RwLock<State>,
        root: &str,
        charset: Charset,
        fseq: &mut u32,
    ) -> std::io::Result<()> {
        if !self.sent.is_empty() {
            return Ok(());
        }
        while self.sent.len() < BATCH {
            if let Some(plan) = self.undos.pop_front() {
                undo::deliver(self, stream, state, root, charset, &plan)?;
                continue;
            }
            let Some(plan) = self.plans.pop_front() else { break };
            self.send(stream, state, root, charset, &plan)?;
        }
        if self.sent.is_empty() {
            return send_release(stream);
        }
        *fseq += 1;
        let mut flush = Message::new();
        flush.put("himark", "0").put("fseq", fseq.to_string()).put("func", "flush1");
        send(stream, &flush)
    }

    fn send(
        &mut self,
        stream: &mut impl Write,
        state: &RwLock<State>,
        root: &str,
        charset: Charset,
        plan: &Plan,
    ) -> std::io::Result<()> {
        let st = state.read_ok();
        let local = VIEW_CTX.with(|v| v.borrow().depot_to_local(&plan.to)).unwrap_or_else(|| {
            let root = VIEW_CTX.with(|v| v.borrow().root.clone());
            local_for(&root, &plan.to)
        });
        if !remote_workspace_local_allowed(&st, &self.client, &local) {
            let text = "Path '%path%' is not under client's root.";
            return send_message_line(stream, "839061543", text, &[("path", &local)]);
        }
        let (source, target) = (st.files.get(&plan.from), st.files.get(&plan.to));
        let head = target.map_or(0, |file| file.head_rev);
        let held = st.have_rev.contains_key(&have_key(&self.client, &plan.to));
        // A file that is open already was the user's before this.
        let was_open = st.opened.contains_key(&open_key(&self.client, &local));
        // A new file has the source's type; an existing one keeps its own.
        let kind = target.filter(|_| plan.action != "branch").or(source).map(|file| file.head_type.clone());
        let kind = kind.filter(|kind| !kind.is_empty()).unwrap_or_else(|| "text".to_string());
        let needs_target = plan.action == "integrate" && plan.how.is_empty() && self.needs_target(&st, plan);
        let body = match plan.how {
            "branch" | "copy" => source.map(|file| (file, plan.end)),
            _ if needs_target => target.map(|file| (file, head)),
            _ => None,
        };
        let body = body.and_then(|(file, rev)| Body::of(file, rev));
        let (base_depot, base_rev) = plan.base.clone().unwrap_or_default();
        let open = OpenedFile {
            depot_file: plan.to.clone(),
            action: plan.action.to_string(),
            local_file: local.clone(),
            change: self.change,
            locked: filetype_is_exclusive(&kind),
            client: self.client.clone(),
            file_type: kind.clone(),
            epoch: server_epoch(root),
            moved: String::new(),
        };
        // The target revision the client is sent.
        let have = (plan.action == "integrate" && head > 0 && (needs_target || plan.how == "copy")).then_some(head);
        let opening = Opening {
            opens: vec![(open, have)],
            merge: Some(ResolveRecord {
                depot: plan.to.clone(),
                client: self.client.clone(),
                local: local.clone(),
                action: if self.merge { "merge" } else { "integrate" }.to_string(),
                source_depot: plan.from.clone(),
                source_start: plan.start,
                source_rev: plan.end,
                target_rev: head,
                base_depot,
                base_rev,
                kind: plan.kind.to_string(),
                resolved: !plan.how.is_empty(),
                accepted: plan.how.to_string(),
                lacked: !held && !was_open,
                created: unix_now(),
                ..Default::default()
            }),
        };
        drop(st);
        let erases = plan.action == "delete" && plan.kind.is_empty() && held;
        if body.is_none() && !erases {
            self.tell(stream, &state.read_ok(), plan)?;
            opening.settle(&mut state.write_ok());
            return Ok(());
        }
        let erase = if body.is_none() { vec![(local, kind)] } else { Vec::new() };
        match self.send_files(stream, state, root, charset, opening, body, erase)? {
            true => self.tell(stream, &state.read_ok(), plan),
            false => Ok(()),
        }
    }

    /// Removes the files in `erase` and writes `body` to the first one opened.
    /// Whether that was possible.
    #[allow(clippy::too_many_arguments)]
    pub fn send_files(
        &mut self,
        stream: &mut impl Write,
        state: &RwLock<State>,
        root: &str,
        charset: Charset,
        opening: Opening,
        body: Option<Body>,
        erase: Vec<(String, String)>,
    ) -> std::io::Result<bool> {
        if body.is_none() && erase.is_empty() {
            opening.settle(&mut state.write_ok());
            return Ok(true);
        }
        let OpenedFile { local_file: local, file_type: kind, depot_file: depot, .. } = opening.opens[0].0.clone();
        let binary = wire_binary_type(&kind);
        if let Some(body) = body.as_ref().filter(|_| !binary) {
            if let Err(error) = check_text_body_encodable(charset, root, &body.content, &body.content_id) {
                send_message_line(stream, "822220069", "%message%", &[("message", &error)])?;
                return Ok(false);
            }
        }
        for (local, kind) in &erase {
            send_guarded_delete(stream, "integ", local, kind, true)?;
        }
        if let Some(Body { content, content_id, size, digest, mod_time }) = body {
            let (size, digest) = stored_size_digest(&content, size, &digest);
            let mut file = Message::new();
            file.put("path", local.as_str())
                .put("perms", filetype_download_perms(&kind))
                .put("fileType", kind.as_str())
                .put("mtime", mod_time.to_string())
                .put("type", wire_file_type(&kind))
                .put("serverSize", size.to_string())
                .put("fileSize", size.to_string())
                .put("digest", digest.as_str())
                .put("noclobber", "true")
                .put("handle", "integ")
                .put("func", "client-OpenFile");
            prepare_open_for_wire(&mut file, charset, &kind);
            send(stream, &file)?;
            send_content_file_chunks_wire(stream, "integ", root, &content, &content_id, charset, binary)?;
            let mut close = Message::new();
            close.put("data", "").put("commit", "").put("handle", "integ").put("func", "client-CloseFile");
            send(stream, &close)?;
        }
        let mut ack = Message::new();
        ack.put("func2", new_token())
            .put("handle", "integ")
            .put("integRec", depot.as_str())
            .put("confirm", "dm-IntegFile")
            .put("decline", "dm-IntegFileFailed")
            .put("func", "client-Ack");
        send(stream, &ack)?;
        self.sent.push_back(opening);
        Ok(true)
    }
}

/// The changelist that made this credit: the one of its target's revision.
fn change_of(st: &State, file: &str, credit: &Credit) -> String {
    let (target, rev) = if credit.into { (credit.file.as_str(), credit.file_end) } else { (file, credit.end) };
    let revisions = st.files.get(target).map(|file| file.revisions.iter()).into_iter().flatten();
    let found = revisions.filter(|revision| revision.rev == rev).map(|revision| revision.change.to_string()).next();
    found.unwrap_or_default()
}

/// Answers `integrated`.
pub(super) fn integrated(
    stream: &mut impl Write,
    state: &RwLock<State>,
    user: &str,
    cwd: &str,
    msg: &Message,
) -> std::io::Result<()> {
    let args = msg.args();
    let named = file_operands(&args, &["-b", "-s"]);
    for name in &named {
        if let Some(refusal) = pick::refuses_operand(&state.read_ok(), cwd, name) {
            return pick::refuse(stream, &refusal);
        }
    }
    let st = state.read_ok();
    let pairs = match flag_value(&args, "-b").map(|_| request(&st, cwd, &args, VALUE_FLAGS)) {
        Some(Err((code, text))) => {
            drop(st);
            return send_message_line(stream, code, "%message%", &[("message", &text)]);
        }
        Some(Ok(request)) => Some(request.pairs(&st).into_iter().collect::<HashSet<_>>()),
        None => None,
    };
    for name in if named.is_empty() { vec![String::new()] } else { named } {
        let pattern = if name.is_empty() { "//...".to_string() } else { depot_for(cwd, &name) };
        let files = st.credits.iter().filter(|(file, _)| depot_matches(&pattern, file));
        let mut found: Vec<(&String, &Credit)> = files
            .filter(|(file, _)| has_list_access(&st, user, file))
            .flat_map(|(file, credits)| credits.iter().map(move |credit| (file, credit)))
            .filter(|(_, credit)| has_list_access(&st, user, &credit.file))
            .filter(|(file, credit)| {
                pairs.as_ref().is_none_or(|pairs| pairs.contains(&(credit.file.clone(), file.to_string())))
            })
            .collect();
        found.sort_by_key(|(file, credit)| (*file, &credit.file, credit.file_start, credit.start));
        if found.is_empty() {
            let text = "[%argc% - no|No] file(s) integrated.";
            send_message_line(stream, "554768761", text, &[("argc", &name)])?;
        }
        for (file, credit) in found {
            send_message_line(
                stream,
                "352327945",
                "%toFile%%toRev% - %how% %fromFile%%fromRev%",
                &[
                    ("toFile", file),
                    ("toRev", &span(credit.start, credit.end)),
                    ("how", &credit.text()),
                    ("fromFile", &credit.file),
                    ("fromRev", &span(credit.file_start, credit.file_end)),
                    ("+change", &change_of(&st, file, credit)),
                ],
            )?;
        }
    }
    Ok(())
}

/// Answers `interchanges`.
pub(super) fn interchanges(
    stream: &mut impl Write,
    state: &RwLock<State>,
    root: &str,
    user: &str,
    cwd: &str,
    msg: &Message,
) -> std::io::Result<()> {
    let request = match request(&state.read_ok(), cwd, &msg.args(), VALUE_FLAGS) {
        Ok(request) => request,
        Err((code, text)) => return send_message_line(stream, code, "%message%", &[("message", &text)]),
    };
    let mut pairs = request.pairs(&state.read_ok());
    {
        let st = state.read_ok();
        pairs.retain(|(from, to)| has_list_access(&st, user, from) && has_list_access(&st, user, to));
    }
    if pairs.is_empty() {
        return send_message_line(stream, missing_code(), "[%argc% - no|No] such file(s).", &[("argc", &request.name)]);
    }
    load_histories(state, root, &pairs);
    let st = state.read_ok();
    let mut numbers = BTreeSet::new();
    for (from, to) in &pairs {
        if !matches!(
            plan(&st, "", (from, to), request.limits, Verb::Integrate, false, false),
            Step::Do(_)
        ) {
            continue;
        }
        let (left, ..) = missing(&st, &links(&st, "", from, to), from, request.limits, false).unwrap_or_default();
        let revs = revisions(&st.files[from]).into_iter();
        numbers.extend(revs.filter(|rev| left.contains(&rev.0)).map(|rev| rev.2));
    }
    if numbers.is_empty() {
        return say_nothing_left(stream, Verb::Integrate, false, &request.name);
    }
    for change in numbers.iter().filter_map(|number| st.changes.get(number)) {
        let text = change.description.lines().next().unwrap_or_default();
        let text = if text.is_empty() { String::new() } else { format!(" '{text}'") };
        send_message_line(
            stream,
            "352327886",
            "%change% on %date% by %user%@%client%%description%",
            &[
                ("change", &format!("Change {}", change.number)),
                ("date", &fmt_date(change.time)),
                ("user", &change.user),
                ("client", &change.client),
                ("description", &text),
                ("+time", &change.time.to_string()),
                ("+desc", &change.description),
            ],
        )?;
    }
    Ok(())
}

impl Request {
    /// Everything below one folder, for a stream.
    pub fn tree(from: &str, to: &str) -> Self {
        let map = Mapping { exclude: false, from: format!("{from}/..."), to: format!("{to}/...") };
        Self {
            name: map.from.clone(),
            limits: Limits::default(),
            map: vec![map],
            sources: vec![],
            targets: vec![],
            target_names: Vec::new(),
            explicit_source: false,
            from_branch: true,
            from_stream: false,
        }
    }

    /// The source path as the error names it, with the asked revision range.
    fn source_display(&self, from: &str) -> String {
        let mark = |limit: Option<Limit>| match limit {
            Some(Limit::Rev(rev)) => Some(format!("#{rev}")),
            Some(Limit::Change(change)) => Some(format!("@{change}")),
            None => None,
        };
        match (mark(self.limits.low), mark(self.limits.high)) {
            (None, None) => from.to_string(),
            (Some(low), Some(high)) => format!("{from}{low},{high}"),
            (None, Some(high)) => format!("{from}{high}"),
            (Some(low), None) => format!("{from}{low}"),
        }
    }
}

/// The source revision `populate` copies, with the first one it stands for.
/// None when nothing is there to copy.
pub(super) fn whole_span(st: &State, from: &str, limits: Limits) -> Option<(u32, u32)> {
    let (_, start, end) = missing(st, &[], from, Limits { low: None, ..limits }, true)?;
    let kept = |rev: &(u32, &str, u32)| rev.0 == end && !deletes_file(rev.1);
    revisions(st.files.get(from)?).iter().any(kept).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_is_remembered_but_not_integrated() {
        let mut st = default_state();
        for (depot, revs) in [("//d/a", [(1, "edit"), (2, "move/delete")]), ("//d/b", [(2, "move/add"), (3, "edit")])] {
            let revision =
                |((change, action), rev)| Revision { rev, change, action: String::from(action), ..Default::default() };
            let revisions: Vec<Revision> = revs.into_iter().zip(1..).map(revision).collect();
            st.files.insert(depot.into(), FileRecord { head_rev: 2, revisions, ..Default::default() });
        }
        record_move(&mut st, "//d/a", "//d/b", 1, 2);
        let credit = &st.credits.get("//d/b").unwrap()[0];
        assert_eq!((credit.text().as_str(), &*credit.file, credit.file_end), ("moved from", "//d/a", 1));
        assert!(links(&st, "ws", "//d/a", "//d/b").is_empty());
    }

    #[test]
    fn paths_and_revisions_are_told_apart() {
        let at = |low, high| Limits { low, high: Some(high) };
        assert_eq!(split_limits("m/a"), ("m/a", Limits::default()));
        assert_eq!(split_limits("m/...#3"), ("m/...", at(None, Limit::Rev(3))));
        assert_eq!(split_limits("m/a#2,#4"), ("m/a", at(Some(Limit::Rev(2)), Limit::Rev(4))));
        assert_eq!(split_limits("m/a@5,7"), ("m/a", at(Some(Limit::Change(5)), Limit::Change(7))));
        assert_eq!(split_limits("m/a@home"), ("m/a@home", Limits::default()));

        for (left, right, path, there) in [
            ("//d/m/...", "//d/r/...", "//d/m/x/y", Some("//d/r/x/y")),
            ("//d/m/...c", "//d/z/...c", "//d/m/x.c/y.c", Some("//d/z/x.c/y.c")),
            ("//d/m/...c", "//d/z/...c", "//d/m/x.h", None),
            ("//d/m/*.*", "//d/r/*-*", "//d/m/a.b.c", Some("//d/r/a-b.c")),
            ("//d/m/*", "//d/r/*", "//d/m/x/y", None),
            ("//d/%%1/%%2", "//d/%%2/%%1", "//d/a/b", Some("//d/b/a")),
            ("//d/a", "//d/b", "//d/a", Some("//d/b")),
            ("//d/a", "//d/b", "//d/ab", None),
        ] {
            assert_eq!(map_path(left, right, path).as_deref(), there, "{left} {path}");
        }
        assert!(same_wildcards("a/*/...", "b/.../*") && !same_wildcards("a/*", "b/..."));
        let map = branch_mapping("\"//d/m x/...\" //d/r/...\n-//d/m x/no //d/r/no", true);
        assert_eq!((map.len(), map[0].to.as_str(), map[1].exclude), (2, "//d/m x/...", true));
    }

    fn file(actions: &[&str]) -> FileRecord {
        let revisions: Vec<Revision> = actions
            .iter()
            .zip(1..)
            .map(|(action, rev)| {
                let (action, text) = action.split_once(' ').unwrap();
                let content = text.as_bytes().to_vec();
                let content_digest = md5_hex(&content);
                Revision { rev, action: action.into(), change: rev * 10, content, content_digest, ..Default::default() }
            })
            .collect();
        let head = revisions.last().unwrap().clone();
        FileRecord {
            head_rev: head.rev,
            head_action: head.action,
            head_change: head.change,
            head_type: "text".into(),
            content: head.content,
            content_digest: head.content_digest,
            revisions,
            ..Default::default()
        }
    }

    fn took(how: &str, start: u32, end: u32, file: &str) -> Credit {
        Credit { how: how.into(), file: file.into(), file_start: start, file_end: end, ..Default::default() }
    }

    #[test]
    fn stream_copy_and_merge_directions_and_mappings_match_reference() {
        let stream = |name: &str, kind: &str, parent: &str, options: &str| StreamRecord {
            name: name.into(),
            kind: kind.into(),
            parent: parent.into(),
            options: options.into(),
            paths: "share ...".into(),
            parent_view: "inherit".into(),
            ..Default::default()
        };
        let mut st = default_state();
        st.streams.insert(
            "//streams/main".into(),
            stream("//streams/main", "mainline", "none", "allsubmit unlocked notoparent nofromparent mergedown"),
        );
        st.streams.insert(
            "//streams/dev".into(),
            stream("//streams/dev", "development", "//streams/main", "allsubmit unlocked toparent fromparent mergedown"),
        );
        st.streams.insert(
            "//streams/blocked".into(),
            stream("//streams/blocked", "development", "//streams/main", "allsubmit unlocked notoparent nofromparent mergedown"),
        );
        st.streams.insert(
            "//streams/rel".into(),
            stream("//streams/rel", "release", "//streams/main", "allsubmit unlocked toparent fromparent mergedown"),
        );
        st.files.insert("//streams/main/s.txt".into(), file(&["add 1"]));
        let message = |st: &State, verb: Verb, items: &[&str]| {
            let owned: Vec<Vec<u8>> = items.iter().map(|item| item.as_bytes().to_vec()).collect();
            let args: Vec<&[u8]> = owned.iter().map(Vec::as_slice).collect();
            match request_stream(st, "/ws", &args, verb) {
                Ok(request) => format!("ok {} {}", request.map[0].from, request.map[0].to),
                Err((_, text)) => text,
            }
        };
        let targeted: [&[u8]; 4] = [
            b"-S".as_slice(),
            b"//streams/dev".as_slice(),
            b"-r".as_slice(),
            b"//streams/dev/d.txt#1".as_slice(),
        ];
        let limited = request_stream(&st, "/ws", &targeted, Verb::Merge).expect("limited request");
        assert_eq!(limited.limits, split_limits("x#1").1);
        assert_eq!(limited.targets, ["//streams/dev/d.txt"]);
        assert_eq!(limited.target_names, ["//streams/dev/d.txt#1"]);
        let targeted: [&[u8]; 4] = [
            b"-S".as_slice(),
            b"//streams/dev".as_slice(),
            b"-r".as_slice(),
            b"//streams/dev/d.txt@13".as_slice(),
        ];
        let limited = request_stream(&st, "/ws", &targeted, Verb::Merge).expect("change-limited request");
        assert_eq!(limited.limits, split_limits("x@13").1);
        assert_eq!(limited.targets, ["//streams/dev/d.txt"]);
        assert_eq!(limited.target_names, ["//streams/dev/d.txt@13"]);
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/dev"]),
            "Stream //streams/dev cannot 'copy' over outstanding 'merge' changes."
        );
        // A child that already has every parent revision is not an
        // outstanding merge; a parent file without a child copy still is.
        st.files.insert("//streams/dev/s.txt".into(), file(&["branch 1"]));
        record(&mut st, "//streams/dev/s.txt", 1, took("branch", 1, 1, "//streams/main/s.txt"));
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/dev"]),
            "ok //streams/dev/... //streams/main/..."
        );
        st.files.insert("//streams/main/t.txt".into(), file(&["add 1"]));
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/dev"]),
            "Stream //streams/dev cannot 'copy' over outstanding 'merge' changes."
        );
        st.files.remove("//streams/main/t.txt");
        assert_eq!(
            message(&st, Verb::Merge, &["-S", "//streams/dev"]),
            "Stream //streams/dev needs 'copy' not 'merge' in this direction."
        );
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/dev", "-r"]),
            "Stream //streams/dev needs 'merge' not 'copy' in this direction."
        );
        assert_eq!(
            message(&st, Verb::Merge, &["-S", "//streams/dev", "-r"]),
            "ok //streams/main/... //streams/dev/..."
        );
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/blocked"]),
            "Stream //streams/blocked not configured to 'copy' or 'merge' changes in this direction."
        );
        assert_eq!(
            message(&st, Verb::Merge, &["-S", "//streams/main"]),
            "Stream '//streams/main' has no parent, therefore (command not allowed)."
        );
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/none"]),
            "Stream '//streams/none' unknown - use 'stream' command to create it."
        );
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/dev", "-P", "//streams/none"]),
            "Stream '//streams/none' unknown - use 'stream' command to create it."
        );
        assert_eq!(
            message(&st, Verb::Merge, &["-S", "//streams/rel"]),
            "ok //streams/rel/... //streams/main/..."
        );
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/rel", "-r"]),
            "ok //streams/main/... //streams/rel/..."
        );
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/rel"]),
            "Stream //streams/rel needs 'merge' not 'copy' in this direction."
        );
        st.files.remove("//streams/main/s.txt");
        assert_eq!(
            message(&st, Verb::Copy, &["-S", "//streams/dev"]),
            "ok //streams/dev/... //streams/main/..."
        );
    }

    #[test]
    fn only_what_is_missing_is_integrated() {
        let now = |st: &State, from: &str, to: &str, limits: &str, verb| {
            let limits = split_limits(&format!("x{limits}")).1;
            match plan(st, "c", (from, to), limits, verb, false, false) {
                Step::Nothing { .. } => String::new(),
                Step::MovedAway => "moved-away".to_string(),
                Step::Do(plan) => {
                    let base = plan.base.map_or(String::new(), |(file, rev)| format!(" {file}#{rev}"));
                    format!("{}{} {}{}{base}", plan.action, span(plan.start, plan.end), plan.how, plan.kind)
                }
            }
        };
        let mut st = default_state();
        st.files.insert("m".into(), file(&["add 1", "edit 2", "edit 3", "edit 4"]));
        assert_eq!(now(&st, "m", "r", "", Verb::Integrate), "branch#1,#4 branch");
        assert_eq!(now(&st, "m", "r", "#1", Verb::Integrate), "branch#1 branch");
        assert_eq!(now(&st, "m", "r", "@25", Verb::Integrate), "branch#1,#2 branch");

        st.files.insert("r".into(), file(&["branch 1"]));
        record(&mut st, "r", 1, took("branch", 1, 1, "m"));
        assert_eq!(now(&st, "m", "r", "", Verb::Integrate), "integrate#2,#4  m#1");
        assert_eq!(now(&st, "m", "r", "#3,#3", Verb::Integrate), "integrate#3  m#2");
        assert_eq!(now(&st, "m", "r", "", Verb::Copy), "integrate#2,#4 copy");
        assert_eq!(now(&st, "r", "m", "", Verb::Integrate), "");

        // One from the middle leaves the ones around it.
        st.files.insert("r".into(), file(&["branch 1", "integrate x"]));
        record(&mut st, "r", 2, took("merge", 3, 3, "m"));
        assert_eq!(now(&st, "m", "r", "", Verb::Integrate), "integrate#2,#4  r#2");
        assert_eq!(now(&st, "r", "m", "", Verb::Integrate), "");
        // Taking the text as a whole settles both directions.
        st.files.insert("r".into(), file(&["branch 1", "integrate x", "integrate 4"]));
        record(&mut st, "r", 3, took("copy", 2, 4, "m"));
        assert_eq!(now(&st, "m", "r", "", Verb::Integrate), "");
        assert_eq!(now(&st, "r", "m", "", Verb::Integrate), "");
        // Not when it was edited before the submit.
        st.files.insert("r".into(), file(&["branch 1", "integrate x", "edit 4+"]));
        assert_eq!(now(&st, "r", "m", "", Verb::Integrate), "integrate#3  m#4");

        // The unsubmitted revision never was.
        forget(&mut st, "r", Some(3));
        assert_eq!(st.credits["m"].len(), 2);
        assert_eq!(now(&st, "m", "r", "#4", Verb::Integrate), "integrate#2,#4  r#2");
        forget(&mut st, "m", None);
        assert!(st.credits.is_empty());
    }

    #[test]
    fn a_deletion_is_only_taken_without_asking_when_nothing_is_lost() {
        let action = |target: &[&str], verb| {
            let mut st = default_state();
            st.files.insert("m".into(), file(&["add 1", "delete 1"]));
            st.files.insert("r".into(), file(target));
            record(&mut st, "r", 1, took("branch", 1, 1, "m"));
            match plan(&st, "c", ("m", "r"), Limits::default(), verb, false, false) {
                Step::Nothing { .. } => ("", "", ""),
                Step::MovedAway => ("moved-away", "", ""),
                Step::Do(plan) => (plan.action, plan.how, plan.kind),
            }
        };
        assert_eq!(action(&["branch 1"], Verb::Integrate), ("delete", "delete", ""));
        assert_eq!(action(&["branch 1"], Verb::Merge), ("integrate", "", "delete"));
        assert_eq!(action(&["branch 1", "edit 2"], Verb::Integrate), ("integrate", "", "delete"));
        assert_eq!(action(&["branch 1", "edit 2"], Verb::Copy), ("delete", "delete", ""));
        assert_eq!(action(&["branch 1", "delete 1"], Verb::Integrate), ("", "", ""));

        // And a file deleted at the target does not come back by itself.
        let mut st = default_state();
        st.files.insert("m".into(), file(&["add 1", "edit 2"]));
        st.files.insert("r".into(), file(&["branch 1", "delete 1"]));
        record(&mut st, "r", 1, took("branch", 1, 1, "m"));
        let Step::Do(plan) = plan(&st, "c", ("m", "r"), Limits::default(), Verb::Integrate, false, false) else {
            panic!("nothing to do");
        };
        assert_eq!((plan.action, plan.how, plan.kind), ("delete", "", "branch"));
    }

    #[test]
    fn moved_away_source_needs_both_halves_and_the_old_name_is_a_delete() {
        let mut st = default_state();
        st.files.insert("//d/old".into(), file(&["add one", "edit two", "move/delete three"]));
        let mut new = file(&["move/add three", "edit four"]);
        new.revisions[0].change = 30;
        st.files.insert("//d/new".into(), new);
        st.files.insert("//d/other".into(), file(&["add other"]));
        record_move(&mut st, "//d/old", "//d/new", 1, 30);

        for verb in [Verb::Integrate, Verb::Merge] {
            assert!(matches!(
                plan(&st, "c", ("//d/old", "//d/other"), Limits::default(), verb, false, false),
                Step::MovedAway
            ));
            assert!(matches!(
                plan(&st, "c", ("//d/old", "//d/new"), Limits::default(), verb, false, false),
                Step::MovedAway
            ));
        }
        // Copy still copies a deletion over a live target, and has nothing to
        // do when there is no target file yet.
        assert!(matches!(
            plan(&st, "c", ("//d/old", "//d/other"), Limits::default(), Verb::Copy, false, false),
            Step::Do(Plan { action: "delete", how: "delete", .. })
        ));
        assert!(matches!(
            plan(&st, "c", ("//d/old", "//d/missing"), Limits::default(), Verb::Copy, false, false),
            Step::Nothing { .. }
        ));
        // An explicit range before the move/delete is not the moved-away file.
        let before = Limits {
            low: None,
            high: Some(Limit::Rev(1)),
        };
        assert!(matches!(
            plan(&st, "c", ("//d/old", "//d/missing"), before, Verb::Integrate, false, false),
            Step::Do(Plan { action: "branch", .. })
        ));
        let rev2 = Limits {
            low: None,
            high: Some(Limit::Rev(2)),
        };
        assert!(matches!(
            plan(&st, "c", ("//d/old", "//d/missing"), rev2, Verb::Integrate, false, false),
            Step::Do(Plan { action: "branch", .. })
        ));
        let gone = Limits {
            low: None,
            high: Some(Limit::Rev(3)),
        };
        assert!(matches!(
            plan(&st, "c", ("//d/old", "//d/missing"), gone, Verb::Integrate, false, false),
            Step::MovedAway
        ));

        // Integrating the new name back to the old one takes the deletion as
        // one action, not a branch; forcing asks for the branch decision.
        let Step::Do(delete_plan) =
            plan(&st, "c", ("//d/new", "//d/old"), Limits::default(), Verb::Integrate, false, false)
        else {
            panic!("integration back to the old name planned nothing");
        };
        assert_eq!(
            (delete_plan.action, delete_plan.how, delete_plan.kind),
            ("delete", "", "branch")
        );
        let Step::Do(forced) =
            plan(&st, "c", ("//d/new", "//d/old"), Limits::default(), Verb::Integrate, true, false)
        else {
            panic!("forced integration planned nothing");
        };
        assert_eq!((forced.action, forced.how, forced.kind), ("branch", "branch", ""));
        let Step::Do(copy) =
            plan(&st, "c", ("//d/new", "//d/old"), Limits::default(), Verb::Copy, false, false)
        else {
            panic!("copy planned nothing");
        };
        assert_eq!((copy.action, copy.how, copy.kind), ("branch", "branch", ""));
        // An unrelated source into the deleted old name still branches.
        let Step::Do(other) =
            plan(&st, "c", ("//d/other", "//d/old"), Limits::default(), Verb::Integrate, false, false)
        else {
            panic!("unrelated integration planned nothing");
        };
        assert_eq!((other.action, other.how, other.kind), ("branch", "branch", ""));
    }

    #[test]
    fn legacy_moves_are_found_by_revision_action_and_change() {
        let mut st = default_state();
        st.files.insert("//d/old".into(), file(&["add one", "edit two", "move/delete three"]));
        let mut new = file(&["move/add three", "edit four"]);
        new.revisions[0].change = 30;
        new.head_change = 40;
        st.files.insert("//d/new".into(), new);

        assert!(linked_move_pair(&st, "//d/new", "//d/old"));
        let from = move_from_credit(&st, "//d/new", 1).expect("legacy move origin");
        assert_eq!((from.file.as_str(), from.file_start, from.file_end), ("//d/old", 1, 2));
        assert_eq!(from.how, "moved");
        assert!(!from.into);
        let old_credits = history_credits(&st, "alice", "//d/old", 2);
        assert_eq!(old_credits.len(), 1, "{old_credits:?}");
        assert!(old_credits[0].into);
        assert_eq!(old_credits[0].file, "//d/new");
        assert_eq!((old_credits[0].file_start, old_credits[0].file_end), (1, 1));
        let new_credits = history_credits(&st, "alice", "//d/new", 1);
        assert_eq!(new_credits.len(), 1, "{new_credits:?}");
        assert_eq!(new_credits[0].text(), "moved from");
        assert_eq!((new_credits[0].file.as_str(), new_credits[0].file_end), ("//d/old", 2));
    }

    #[test]
    fn move_integration_rules_cover_binary_executable_empty_and_renamed_paths() {
        for (kind, content) in [
            ("binary", vec![0u8, 255, 1]),
            ("text+x", b"#!/bin/sh\n".to_vec()),
            ("text", Vec::new()),
        ] {
            let old = "//d/old/name.dat";
            let new = "//d/renamed/name2.dat";
            let mut st = default_state();
            let mut old_record = file(&["add a", "edit b", "move/delete c"]);
            old_record.head_type = kind.into();
            old_record.content = content.clone();
            old_record.revisions.last_mut().unwrap().content = content.clone();
            let mut new_record = file(&["move/add c", "edit d"]);
            new_record.head_type = kind.into();
            new_record.content = content.clone();
            new_record.revisions[0].change = 30;
            new_record.revisions[0].content = content.clone();
            st.files.insert(old.into(), old_record);
            st.files.insert(new.into(), new_record);
            record_move(&mut st, old, new, 1, 30);

            assert!(matches!(
                plan(&st, "c", (old, "//d/other"), Limits::default(), Verb::Integrate, false, false),
                Step::MovedAway
            ));
            let Step::Do(back) =
                plan(&st, "c", (new, old), Limits::default(), Verb::Integrate, false, false)
            else {
                panic!("{kind}: old-name integration planned nothing");
            };
            assert_eq!((back.action, back.how, back.kind), ("delete", "", "branch"), "{kind}");
        }
    }
}
