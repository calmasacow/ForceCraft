//! `changes`: lists changelists, those that touched some files if any are named.

use super::pick::{refuse, Pick, Refusal};
use super::*;

/// Bytes of the description that the plain and the `-L` form show.
const SHORT: usize = 31;
const MEDIUM: usize = 250;
const USAGE: (&str, &str) = (
    "805379285",
    "Usage: %'changes [ -t ] [ -l | -L ] [ -r ] [ -m count ] [ -e changelist# ] [ -s status ] [ -c client ] [ -u user ] [ -E ] [ files ... ]'%",
);

#[derive(Default)]
struct Asked {
    time: bool,
    long: bool,
    medium: bool,
    reverse: bool,
    inherited: bool,
    fold: bool,
    me: bool,
    stream: Option<bool>,
    most: Option<usize>,
    from: Option<usize>,
    status: Option<String>,
    client: Option<String>,
    user: Option<String>,
    files: Vec<String>,
}

/// Reads the options. The first of several values counts. What is wrong comes
/// back as a message and whether the usage belongs to it.
fn asked(args: &[String]) -> Result<Asked, (Refusal, bool)> {
    let mut asked = Asked::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.as_slice().first() {
        let Some(options) = arg.strip_prefix('-').filter(|text| !text.is_empty()) else { break };
        rest.next();
        let mut options = options.to_string();
        if let Some(word) = options.strip_prefix('-') {
            let (word, value) = word.split_once('=').map_or((word, ""), |(word, value)| (word, value));
            match word {
                "me" => {
                    asked.me = true;
                    continue;
                }
                "stream" | "nostream" => {
                    if !value.is_empty() {
                        return Err((("805372934", "Unexpected arguments.", Vec::new()), true));
                    }
                    let wanted = word == "stream";
                    if asked.stream.is_some_and(|known| known != wanted) {
                        return Err(((USAGE.0, USAGE.1, Vec::new()), false));
                    }
                    asked.stream = Some(wanted);
                    continue;
                }
                "ignore-changeview" => {
                    if !value.is_empty() {
                        return Err((("805372934", "Unexpected arguments.", Vec::new()), true));
                    }
                    continue;
                }
                _ => {}
            }
            let short = match word {
                "long" => "l",
                "force" => "f",
                "inherited" => "i",
                "max" => "m",
                "status" => "s",
                "client" => "c",
                "user" => "u",
                _ => "-",
            };
            // An unknown word is named whole.
            options = if short == "-" { options } else { format!("{short}{value}") };
        }
        for (at, option) in options.char_indices() {
            match option {
                't' => asked.time = true,
                'l' => asked.long = true,
                'L' => asked.medium = true,
                'r' => asked.reverse = true,
                'i' => asked.inherited = true,
                'E' => asked.fold = true,
                // Restricted changelists are not known here, so there is
                // nothing more to show.
                'f' => {}
                'm' | 'e' | 's' | 'c' | 'u' => {
                    let own = &options[at + 1..];
                    let value = if own.is_empty() { rest.next().cloned() } else { Some(own.to_string()) };
                    let named = vec![("option", option.to_string())];
                    let Some(value) = value else {
                        return Err((("822150149", "Option: -%option% needs argument.", named), true));
                    };
                    if matches!(option, 'm' | 'e') {
                        let Ok(count) = value.parse() else {
                            let text = "Option: -%option% needs a non-negative integer argument.";
                            return Err((("822150177", text, named), true));
                        };
                        if option == 'm' { &mut asked.most } else { &mut asked.from }.get_or_insert(count);
                    } else {
                        match option {
                            's' => &mut asked.status,
                            'c' => &mut asked.client,
                            _ => &mut asked.user,
                        }
                        .get_or_insert(value);
                    }
                    break;
                }
                _ => {
                    let name = if option == '-' { options.clone() } else { option.to_string() };
                    return Err((("822150148", "Invalid option: -%option%.", vec![("option", name)]), true));
                }
            }
        }
    }
    asked.files = rest.cloned().collect();
    if asked.fold && asked.client.is_none() && asked.user.is_none() {
        return Err(((USAGE.0, USAGE.1, Vec::new()), false));
    }
    if let Some(status) = asked.status.as_ref().filter(|s| !["pending", "shelved", "submitted"].contains(&s.as_str())) {
        let values = vec![("type", "status".to_string()), ("arg", status.clone())];
        return Err((("838932482", "Invalid %type% '%arg%'.", values), false));
    }
    if asked.files.iter().any(String::is_empty) {
        return Err((("805378144", "An empty string is not allowed as a file name.", Vec::new()), false));
    }
    Ok(asked)
}

/// The changelists `describe` is asked about, as typed.
pub(super) fn to_describe(stream: &mut impl Write, msg: &Message) -> std::io::Result<Vec<String>> {
    const USAGE: (&str, &str) = ("805379297", "Usage: %'describe [ -d<flags> -m max -s -S ] changelist# ...'%");
    let args: Vec<String> = msg.args().iter().map(|arg| String::from_utf8_lossy(arg).into_owned()).collect();
    let mut rest = args.iter();
    while let Some(options) = rest.as_slice().first().and_then(|arg| arg.strip_prefix('-')) {
        rest.next();
        match options.find(|option| !"asSfOIA".contains(option)).map(|at| options.split_at(at).1) {
            None => {}
            Some("m") => drop(rest.next()),
            Some(own) if own.starts_with(['m', 'd']) => {}
            Some(own) => {
                let option = own.chars().take(1).collect();
                let refusal = ("822150148", "Invalid option: -%option%.", vec![("option", option)]);
                protects::say(stream, &refusal, &[USAGE], &[])?;
                return Ok(Vec::new());
            }
        }
    }
    if rest.as_slice().is_empty() {
        let refusal = ("805372935", "Missing/wrong number of arguments.", Vec::new());
        protects::say(stream, &refusal, &[USAGE], &[])?;
    }
    Ok(rest.cloned().collect())
}

fn submitted(change: &ChangeRecord) -> bool {
    matches!(change.status.as_str(), "" | "submitted")
}

/// Whether a changelist carries a stream specification. New records keep
/// their stream row pointing at the change; older records are recognised by
/// their stream-save wording.
fn has_stream_spec(st: &State, change: &ChangeRecord) -> bool {
    if !change.shelf_specs.is_empty() {
        return true;
    }
    if st.streams.values().any(|stream| stream.change == change.number) {
        return true;
    }
    if st.archived_streams.values().any(|archived| archived.record.change == change.number) {
        return true;
    }
    if !change.files.is_empty() {
        return false;
    }
    let text = change.description.trim_end_matches('\n');
    text.starts_with("Stream ") && (text.ends_with(" saved.") || text.ends_with(" deleted."))
}

/// Whether `change` is listed, apart from the files it touched.
fn wanted(st: &State, user: &str, asked: &Asked, change: &ChangeRecord) -> bool {
    let shelf = !submitted(change) && (change.status == "shelved" || !change.shelved.is_empty());
    // Private shelves stay with their owner.
    if shelf && !shelf_visible_to(st, user, change) {
        return false;
    }
    let same = |asked_name: &Option<String>, name: &str| {
        asked_name.as_ref().is_none_or(|asked_name| {
            names_equal(asked_name, name) || (asked.fold && asked_name.to_lowercase() == name.to_lowercase())
        })
    };
    let status = match asked.status.as_deref() {
        Some("submitted") => submitted(change),
        Some("shelved") => shelf,
        Some(_) => !submitted(change),
        None => asked.files.is_empty() || submitted(change),
    };
    status
        && asked.stream.is_none_or(|wanted| has_stream_spec(st, change) == wanted)
        && asked.from.is_none_or(|from| change.number as usize >= from)
        && same(&asked.client, &change.client)
        && same(&asked.user, &change.user)
        && (!asked.me || names_equal(user, &change.user))
}

fn revision_change(st: &State, depot: &str, rev: u32) -> Option<u32> {
    let file = st.files.get(depot)?;
    file.revisions
        .iter()
        .find(|known| known.rev == rev)
        .map(|known| known.change)
        .or_else(|| (file.head_rev == rev).then_some(file.head_change))
}

/// The numbers of the changelists that touched the files of `pick`.
fn touching(
    state: &Arc<RwLock<State>>,
    root: &str,
    user: &str,
    pick: &Pick,
    open: bool,
    inherited: bool,
) -> HashSet<u32> {
    let seen = |st: &State, depot: &str| pick.matches(depot) && has_list_access(st, user, depot);
    if open {
        // Open files have no revision yet, so none is asked for.
        let st = state.read_ok();
        let files = st.opened.values().filter(|file| seen(&st, &file.depot_file)).map(|file| file.change);
        let kept = st.changes.values().filter(|change| !submitted(change));
        let kept = kept.filter(|change| change.shelved.iter().any(|file| seen(&st, &file.depot_file)));
        return files.chain(kept.map(|change| change.number)).collect();
    }
    if !inherited && pick.by_change() {
        let st = state.read_ok();
        let changes = st.changes.values().filter(|change| submitted(change) && pick.takes(change));
        return changes.filter(|c| c.files.iter().any(|depot| seen(&st, depot))).map(|c| c.number).collect();
    }
    ensure_snapshot_files(state, root);
    pick.load(state, root, true);
    let mut changes = HashSet::new();
    let mut pending: Vec<(String, u32)> = Vec::new();
    {
        let st = state.read_ok();
        let files = pick.files(&st).into_iter().filter(|(depot, _)| has_list_access(&st, user, depot));
        for (depot, file) in files {
            for (rev, _, change) in pick.revisions(&st, depot, file, true) {
                changes.insert(change);
                if inherited {
                    pending.push((depot.clone(), rev));
                }
            }
        }
    }
    if !inherited {
        return changes;
    }
    let mut seen_revs: HashSet<(String, u32)> = HashSet::new();
    while let Some((depot, rev)) = pending.pop() {
        if !seen_revs.insert((depot.clone(), rev)) {
            continue;
        }
        let credits: Vec<integrate::Credit> = {
            let st = state.read_ok();
            st.credits.get(&depot).cloned().unwrap_or_default()
        };
        let sources: Vec<String> = credits
            .iter()
            .filter(|credit| !credit.into && credit.start <= rev && rev <= credit.end)
            .map(|credit| credit.file.clone())
            .collect();
        let lazy: Vec<String> = {
            let st = state.read_ok();
            sources
                .iter()
                .filter(|file| st.files.get(*file).is_some_and(|record| record.history_lazy))
                .cloned()
                .collect()
        };
        if !lazy.is_empty() {
            hydrate_histories(state, root, &lazy);
        }
        let st = state.read_ok();
        for credit in credits
            .iter()
            .filter(|credit| !credit.into && credit.start <= rev && rev <= credit.end)
        {
            if !has_list_access(&st, user, &credit.file) {
                continue;
            }
            let Some(source) = st.files.get(&credit.file) else { continue };
            for (source_rev, _, _) in integrate::revisions(source) {
                if source_rev >= credit.file_start && source_rev <= credit.file_end {
                    if let Some(change) = revision_change(&st, &credit.file, source_rev) {
                        changes.insert(change);
                    }
                    pending.push((credit.file.clone(), source_rev));
                }
            }
        }
    }
    changes
}

pub(super) fn short(text: &str) -> &str {
    start(text, SHORT)
}

/// At most `most` bytes of `text`, without half a character at the end.
fn start(text: &str, most: usize) -> &str {
    let end = (0..=most.min(text.len())).rev().find(|end| text.is_char_boundary(*end));
    &text[..end.unwrap_or(0)]
}

fn description(asked: &Asked, text: &str) -> String {
    if !asked.long && !asked.medium {
        return if text.is_empty() { String::new() } else { format!(" '{}'", one_line(start(text, SHORT))) };
    }
    let text = if asked.medium { start(text, MEDIUM) } else { text };
    let lines: Vec<String> = text.lines().map(|line| format!("\t{line}")).collect();
    format!("\n\n{}\n", lines.join("\n"))
}

/// Answers `changes`.
pub(super) fn answer(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    root: &str,
    (client, user, cwd): (&str, &str, &str),
    msg: &Message,
) -> std::io::Result<()> {
    let args: Vec<String> = msg.args().iter().map(|arg| String::from_utf8_lossy(arg).into_owned()).collect();
    let asked = match asked(&args) {
        Ok(asked) => asked,
        Err(((code, text, values), usage)) => {
            let mut m = Message::new();
            m.put("code0", code).put("fmt0", text);
            if usage {
                m.put("code1", USAGE.0).put("fmt1", USAGE.1);
            }
            for (name, value) in values {
                m.put(name, value);
            }
            m.put("func", "client-Message");
            send(stream, &m)?;
            return send_release(stream);
        }
    };
    let open = asked.status.as_ref().is_some_and(|status| status != "submitted");
    let most = asked.most.filter(|most| *most > 0).unwrap_or(usize::MAX);
    let every = asked.files.is_empty().then_some(None);
    // Each argument is answered on its own.
    for typed in every.into_iter().chain(asked.files.iter().map(Some)) {
        let mut touched = None;
        if let Some(typed) = typed {
            let parsed = Pick::parse(&state.read_ok(), client, cwd, typed);
            let mut pick = match parsed {
                Ok(pick) => pick,
                Err(refusal) => {
                    refuse(stream, &refusal)?;
                    continue;
                }
            };
            pick.anywhere = !FOREIGN.get() && !typed.contains('/') && !typed.starts_with(['#', '@']);
            let refusal = {
                let st = state.read_ok();
                let pending = |number| st.changes.get(&number).is_some_and(|change| !submitted(change));
                if pick.one_change().is_some_and(pending) {
                    Some(("805378474", "Can't use a pending changelist number for this command.", Vec::new()))
                } else {
                    // Only a depot that does not exist is worth a message.
                    Some(pick.nothing(&st, client, false)).filter(|refusal| refusal.0 == "838998116")
                }
            };
            if let Some(refusal) = refusal {
                refuse(stream, &refusal)?;
                continue;
            }
            touched = Some(touching(state, root, user, &pick, open, asked.inherited));
        }
        let mut records = Vec::new();
        let rows: Vec<(u32, i64, String, String, String, bool)> = {
            let st = state.read_ok();
            let listed = |change: &&ChangeRecord| {
                touched.as_ref().is_none_or(|touched| touched.contains(&change.number))
                    && wanted(&st, user, &asked, change)
            };
            let mut list: Vec<&ChangeRecord> = st.changes.values().filter(listed).collect();
            list.sort_unstable_by_key(|change| std::cmp::Reverse(change.number));
            if asked.reverse {
                list.reverse();
            }
            list.truncate(most);
            if tagged::on() {
                let text = |text| start(text, if asked.long { usize::MAX } else if asked.medium { MEDIUM } else { SHORT });
                let list = std::mem::take(&mut list);
                records.extend(list.into_iter().map(|c| tagged::change(&st, user, c, text(&c.description), true)));
            }
            let row = |c: &ChangeRecord| {
                let text = description(&asked, &c.description);
                (c.number, c.time, c.user.clone(), c.client.clone(), text, submitted(c))
            };
            list.into_iter().map(row).collect()
        };
        for fields in records {
            tagged::whole(stream, fields)?;
        }
        for (number, time, user, client, description, submitted) in rows {
            let (code, text) = match submitted {
                true => ("352327886", "%change% on %date% by %user%@%client%%description%"),
                false => ("352327887", "%change% on %date% by %user%@%client% *pending*%description%"),
            };
            let date = if asked.time { fmt_date_time(time) } else { fmt_date(time) };
            let values = [
                ("change", format!("Change {number}")),
                ("date", date),
                ("user", user),
                ("client", client),
                ("description", description),
            ];
            let values: Vec<(&str, &str)> = values.iter().map(|(name, value)| (*name, value.as_str())).collect();
            send_message_line(stream, code, text, &values)?;
        }
    }
    send_release(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_chosen_by_files_revisions_and_options() {
        crate::datetime::with_timezone("UTC", || changes_are_chosen_by_files_revisions_and_options_in_utc());
    }

    fn changes_are_chosen_by_files_revisions_and_options_in_utc() {
        let mut st = default_state();
        let record = |number: u32, status: &str, user: &str, text: &str, files: &[&str]| ChangeRecord {
            number,
            user: user.into(),
            client: "ws".into(),
            time: number as i64 * 86_400,
            description: text.into(),
            files: files.iter().map(|file| file.to_string()).collect(),
            status: status.into(),
            shelved: Vec::new(),
            shelf_specs: Vec::new(),
            global: false,
            unsubmitted: false,
        };
        let long = "thirty characters are too few äö for it";
        for change in [
            record(1, "", "ann", "one", &["//depot/m/a", "//depot/n/b"]),
            record(2, "submitted", "bob", long, &["//depot/m/a"]),
            record(3, "submitted", "ann", "three\nlines\n", &["//depot/n/b"]),
            record(4, "pending", "bob", "four", &[]),
        ] {
            st.changes.insert(change.number, change);
        }
        for (depot, changes) in [("//depot/m/a", [1, 2]), ("//depot/n/b", [1, 3])] {
            let revisions = changes.iter().zip(1..).map(|(change, rev)| Revision {
                rev,
                change: *change,
                action: "edit".into(),
                ..Default::default()
            });
            let file = FileRecord {
                head_rev: 2,
                head_change: changes[1],
                head_action: "edit".into(),
                revisions: revisions.collect(),
                ..Default::default()
            };
            st.files.insert(depot.into(), file);
        }
        let state = Arc::new(RwLock::new(st));
        let said = |args: &str| {
            let mut msg = Message::new();
            args.split_whitespace().for_each(|arg| drop(msg.put("", arg)));
            let mut out = Vec::new();
            answer(&mut out, &state, "/nonexistent", ("ws", "ann", "/ws"), &msg).unwrap();
            let mut rest = &out[..];
            let mut said = Vec::new();
            while let Some(message) = decode(&mut rest).unwrap() {
                if let Some(change) = message.get_str("change") {
                    said.push(change.trim_start_matches("Change ").to_string());
                } else if let Some(code) = message.get_str("code0") {
                    said.push(code.to_string());
                }
            }
            said.join(" ")
        };
        for (args, want) in [
            ("", "4 3 2 1"),
            ("-s submitted", "3 2 1"),
            ("-s pending", "4"),
            ("-s shelved", ""),
            ("-r -m2", "1 2"),
            ("-m 0 -e 3", "4 3"),
            ("-u bob -u ann", "4 2"),
            ("-u BOB", ""),
            ("-Eu BOB", "4 2"),
            ("--me", "3 1"),
            ("--status=submitted --max 1", "3"),
            ("//depot/m/...", "2 1"),
            ("//depot/...@2", "2 1"),
            ("//depot/...@2,3", "3 2"),
            ("//depot/...@=1", "1"),
            ("//depot/...@1970/01/03", "2 1"),
            ("//depot/m/a#1", "1"),
            ("//depot/m/a#2,2", "2"),
            ("-m 1 //depot/m/a //depot/n/b", "2 3"),
            ("//depot/zz", ""),
            ("//depot/...@=4", "805378474"),
            ("//nowhere/...", "838998116"),
            ("-s other", "838932482"),
            ("-m x", "822150177"),
            ("-u", "822150149"),
            ("-q", "822150148"),
            ("--other", "822150148"),
            ("-E", "805379285"),
        ] {
            assert_eq!(said(args), want, "{args}");
        }
        let with = |long, medium| Asked { long, medium, ..Default::default() };
        assert_eq!(description(&with(false, false), long), " 'thirty characters are too few '");
        assert_eq!(description(&with(false, false), "numbered\n"), " 'numbered '");
        assert_eq!(
            description(
                &with(false, false),
                &format!("{}ä{}", "A".repeat(29), "B".repeat(10)),
            ),
            format!(" '{}ä'", "A".repeat(29))
        );
        assert_eq!(
            description(
                &with(false, false),
                &format!("{}ä{}", "A".repeat(30), "B".repeat(10)),
            ),
            format!(" '{}'", "A".repeat(30))
        );
        assert_eq!(description(&with(true, false), "a\n\n\tb\n"), "\n\n\ta\n\t\n\t\tb\n");
        assert_eq!(description(&with(true, true), &"x".repeat(300)), format!("\n\n\t{}\n", "x".repeat(250)));
    }

    #[test]
    fn stream_and_inherited_filters_match_reference() {
        let mut st = default_state();
        let change = |number: u32, description: &str, files: &[&str]| ChangeRecord {
            number,
            user: "ann".into(),
            client: "ws".into(),
            time: number as i64 * 86_400,
            description: description.into(),
            files: files.iter().map(|file| file.to_string()).collect(),
            status: "submitted".into(),
            shelved: Vec::new(),
            shelf_specs: Vec::new(),
            global: false,
            unsubmitted: false,
        };
        for record in [
            change(1, "one", &["//depot/a"]),
            change(2, "two", &["//depot/b"]),
            change(3, "Stream //streams/dev saved.", &[]),
            change(4, "copy", &["//depot/dev/copy"]),
            change(5, "copy again", &["//depot/dev/copyb"]),
        ] {
            st.changes.insert(record.number, record);
        }
        st.streams.insert(
            "//streams/dev".into(),
            StreamRecord { name: "//streams/dev".into(), change: 3, ..Default::default() },
        );
        for (depot, change) in [
            ("//depot/a", 1),
            ("//depot/b", 2),
            ("//depot/dev/copy", 4),
            ("//depot/dev/copyb", 5),
        ] {
            st.files.insert(
                depot.into(),
                FileRecord {
                    head_rev: 1,
                    head_change: change,
                    head_action: "add".into(),
                    revisions: vec![Revision {
                        rev: 1,
                        change,
                        action: "add".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
        }
        integrate::record(
            &mut st,
            "//depot/dev/copy",
            1,
            integrate::Credit {
                how: "branch".into(),
                file: "//depot/a".into(),
                file_start: 1,
                file_end: 1,
                ..Default::default()
            },
        );
        integrate::record(
            &mut st,
            "//depot/dev/copyb",
            1,
            integrate::Credit {
                how: "branch".into(),
                file: "//depot/dev/copy".into(),
                file_start: 1,
                file_end: 1,
                ..Default::default()
            },
        );
        let state = Arc::new(RwLock::new(st));
        let said = |args: &str| {
            let mut msg = Message::new();
            args.split_whitespace().for_each(|arg| drop(msg.put("", arg)));
            let mut out = Vec::new();
            answer(&mut out, &state, "/nonexistent", ("ws", "ann", "/ws"), &msg).unwrap();
            let mut rest = &out[..];
            let mut said = Vec::new();
            while let Some(message) = decode(&mut rest).unwrap() {
                if let Some(change) = message.get_str("change") {
                    said.push(change.trim_start_matches("Change ").to_string());
                } else if let Some(code) = message.get_str("code0") {
                    said.push(code.to_string());
                }
            }
            said.join(" ")
        };
        for (args, want) in [
            ("--stream", "3"),
            ("--nostream", "5 4 2 1"),
            ("--stream --nostream", "805379285"),
            ("--stream=1", "805372934"),
            ("--ignore-changeview", "5 4 3 2 1"),
            ("-i //depot/dev/copyb", "5 4 1"),
            ("-i //depot/dev/copyb@=5", "5 4 1"),
            ("//depot/dev/copyb", "5"),
            ("-i -s submitted //depot/dev/copy", "4 1"),
            ("-i --stream //depot/dev/copyb", ""),
        ] {
            assert_eq!(said(args), want, "{args}");
        }
    }
}
