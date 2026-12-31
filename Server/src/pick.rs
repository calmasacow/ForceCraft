//! Which revision of which file an argument means: `a#3`, `a#head`, `a#have`,
//! `a#none`, `a@12`, `a@label`, `a@workspace`, `a@2026/12/31` and ranges such
//! as `a@5,@7` or `a@=7`.

use super::*;

#[derive(Clone, Debug, PartialEq)]
enum Mark {
    Head,
    None,
    Rev(u32),
    Change(u32),
    Time(i64),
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

/// Seconds since 1970 of `2026/12/31`, with `:12:30:00` or ` 12:30:00` after it.
pub(super) fn date_seconds(text: &str) -> Option<i64> {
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
    // Counting from March puts the leap day last.
    let (year, month) = if *month > 2 { (*year, month - 3) } else { (year - 1, month + 9) };
    let days = year * 365 + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400)
        + (month * 153 + 2) / 5
        + day
        - 719_469;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

fn mark(st: &State, client: &str, kind: char, text: &str) -> Result<Mark, Refusal> {
    if text.is_empty() || (kind == '@' && text.contains(['@', '#'])) {
        let words = "Unintelligible revision specification '%arg%'.";
        return Err(("822155366", words, vec![("arg", text.to_string())]));
    }
    if kind == '#' {
        return match text {
            "head" => Ok(Mark::Head),
            "none" | "0" => Ok(Mark::None),
            "have" => Ok(Mark::Held(held_rows(st, client))),
            _ => text.parse().map(Mark::Rev).map_err(|_| {
                ("822155281", "Invalid revision number '%rev%'.", vec![("rev", text.to_string())])
            }),
        };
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
    date_seconds(text).map(Mark::Time).ok_or_else(|| {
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

impl Pick {
    pub fn parse(st: &State, client: &str, cwd: &str, typed: &str) -> Result<Pick, Refusal> {
        let (path, marks) = split(st, cwd, typed);
        let (mut low, mut high) = (None, Mark::Head);
        if let Some(kind) = marks.chars().next() {
            let text = &marks[1..];
            if let Some(one) = text.strip_prefix('=').filter(|_| kind == '@') {
                high = mark(st, client, kind, one)?;
                low = Some(high.clone());
            } else if let Some((from, to)) = text.split_once(',') {
                low = Some(mark(st, client, kind, from)?);
                let (to_kind, to) = match to.strip_prefix(['#', '@']) {
                    Some(rest) => (to.chars().next().unwrap_or(kind), rest),
                    None => (kind, to),
                };
                high = mark(st, client, to_kind, to)?;
            } else {
                high = mark(st, client, kind, text)?;
            }
        }
        let pattern = if path.is_empty() { "//...".to_string() } else { depot_for(cwd, path) };
        Ok(Pick {
            typed: typed.to_string(),
            pattern,
            low,
            high,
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

    /// Whether changelists alone decide what is meant, see [`Pick::takes`].
    pub fn by_change(&self) -> bool {
        matches!(self.high, Mark::Head | Mark::None | Mark::Change(_) | Mark::Time(_))
            && matches!(self.low, None | Some(Mark::None | Mark::Change(_) | Mark::Time(_)))
    }

    /// Whether what `change` did to a file is meant.
    pub fn takes(&self, change: &ChangeRecord) -> bool {
        let below = match self.high {
            Mark::None => false,
            Mark::Change(max) => change.number <= max,
            Mark::Time(max) => change.time <= max,
            _ => true,
        };
        below
            && match self.low {
                Some(Mark::Change(min)) => change.number >= min,
                Some(Mark::Time(min)) => change.time >= min,
                _ => true,
            }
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
        if self.high == Mark::Head && self.low.is_none() && !every {
            return;
        }
        let lazy: Vec<String> = {
            let st = state.read_ok();
            let files = self.files(&st).into_iter().filter(|(_, file)| file.history_lazy);
            files.map(|(depot, _)| depot.clone()).collect()
        };
        hydrate_histories(state, root, &lazy);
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
        if self.high == Mark::Head && self.low.is_none() && !every {
            return vec![(file.head_rev, file.head_action.as_str(), file.head_change)];
        }
        let time = |rev: &(u32, &str, u32)| {
            let stored = file.revisions.iter().find(|known| known.rev == rev.0).map_or(0, |known| known.time);
            if stored > 0 { stored } else { st.changes.get(&rev.2).map_or(0, |change| change.time) }
        };
        let exact = self.low.is_none() && !every;
        let below = |rev: &(u32, &str, u32)| match &self.high {
            Mark::Head => true,
            Mark::None => false,
            Mark::Rev(max) => rev.0 <= *max && (!exact || rev.0 == *max),
            Mark::Change(max) => rev.2 <= *max,
            Mark::Time(max) => time(rev) <= *max,
            Mark::Label(rows) | Mark::Held(rows) => rows.get(depot).is_some_and(|max| rev.0 <= *max),
        };
        let above = |rev: &(u32, &str, u32)| match &self.low {
            None | Some(Mark::None) => true,
            Some(Mark::Head) => rev.0 >= file.head_rev,
            Some(Mark::Rev(min)) => rev.0 >= *min,
            Some(Mark::Change(min)) => rev.2 >= *min,
            Some(Mark::Time(min)) => time(rev) >= *min,
            Some(Mark::Label(rows) | Mark::Held(rows)) => rows.get(depot).is_some_and(|min| rev.0 >= *min),
        };
        let found = integrate::revisions(file).into_iter().rev().filter(|rev| below(rev) && above(rev));
        found.take(if every { usize::MAX } else { 1 }).collect()
    }

    /// What to say when no revision was found. `known` is whether the path
    /// itself names a file.
    pub fn nothing(&self, st: &State, client: &str, known: bool) -> Refusal {
        let depot = self.pattern.trim_start_matches('/').split('/').next().unwrap_or_default();
        let real = depot == "depot" || depot.contains(['.', '*']) || stored_key(&st.depots, depot).is_some();
        if !known && !real {
            let words = "%path% - must refer to client '%client%' or a depot.";
            let end = self.typed.find(['#', '@']).unwrap_or(self.typed.len());
            let path = if self.typed.starts_with("//") { &self.typed[..end] } else { self.pattern.as_str() };
            return ("838998116", words, vec![("path", path.to_string()), ("client", client.to_string())]);
        }
        let backwards = matches!(
            (&self.low, &self.high),
            (Some(Mark::Rev(low)), Mark::Rev(high)) if low > high
        ) || (self.ranged() && self.none());
        let (code, text) = match &self.high {
            _ if !known => ("554768759", "[%argc% - no|No] such file(s)."),
            _ if backwards => ("554768788", "[%argc% - no|No] revision(s) below that revision."),
            _ if self.ranged() => ("554768759", "[%argc% - no|No] such file(s)."),
            Mark::Head | Mark::None | Mark::Rev(_) => ("554768782", "[%argc% - no|No] file(s) at that revision."),
            Mark::Change(_) => ("554768778", "[%argc% - no|No] file(s) at that changelist number."),
            Mark::Time(_) => ("554768779", "[%argc% - no|No] file(s) as of that date."),
            Mark::Label(_) => ("554768759", "[%argc% - no|No] such file(s)."),
            Mark::Held(_) => ("554768760", "[%argc% - file(s)|File(s)] not on client."),
        };
        (nothing_code(code), text, vec![("argc", self.typed.clone())])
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
    let mut left = flag_value(args, "-m").and_then(|max| max.parse().ok()).unwrap_or(usize::MAX);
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
            let mut named = pick.files(&st);
            named.retain(|(depot, _)| {
                // A label alone stays inside the workspace view.
                let seen = !typed.starts_with(['#', '@']) || VIEW_CTX.with(|view| view.borrow().in_view(depot));
                seen && has_list_access(&st, user, depot)
            });
            let mut found = false;
            for (depot, file) in &named {
                for (rev, action, change) in pick.revisions(&st, depot, file, every) {
                    found = true;
                    if rows.len() < left && !(living && deletes_file(action)) {
                        let time = file.revisions.iter().find(|known| known.rev == rev).map_or(file.head_time, |known| known.time);
                        let kind = file.head_type.clone();
                        rows.push((depot.to_string(), rev, action.to_string(), change, kind, time.to_string()));
                    }
                }
            }
            (!found).then(|| pick.nothing(&st, client, !named.is_empty()))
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
        let mut denied = Vec::new();
        let refusal = {
            let st = state.read_ok();
            let files = pick.files(&st);
            let mut found = false;
            for (depot, file) in &files {
                let revs = pick.revisions(&st, depot, file, has("-a"));
                found |= !revs.is_empty();
                if revs.is_empty() {
                    continue;
                }
                if !has_read_access(&st, user, depot) {
                    denied.push(depot.to_string());
                } else if left > 0 {
                    left -= 1;
                    let revs = revs.into_iter().map(|rev| rev.0).collect();
                    chosen.push((depot.to_string(), file.without_content(), revs));
                }
            }
            (!found).then(|| pick.nothing(&st, client, !files.is_empty()))
        };
        for depot in denied {
            let text = "[%argc% - no|No] permission for operation on file(s).";
            send_message_line(stream, "554768753", text, &[("argc", &depot)])?;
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
        for seconds in [0, 86_399, 951_782_400, 951_868_800, 1_735_689_599, 1_798_675_200, 4_107_542_400] {
            assert_eq!(date_seconds(&fmt_date_time(seconds)), Some(seconds), "{}", fmt_date_time(seconds));
            assert_eq!(date_seconds(&fmt_date(seconds)), Some(seconds - seconds.rem_euclid(86_400)));
        }
        assert_eq!(date_seconds("1970/01/02:00:00:01"), Some(86_401));
        for bad in ["2026", "2026/13/01", "2026/01/00", "x", "", "2026/01/01:25:00:00"] {
            assert_eq!(date_seconds(bad), None, "{bad}");
        }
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
}
