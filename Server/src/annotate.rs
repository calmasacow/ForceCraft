//! `annotate`: which revision or changelist each line of a file came with.

use super::pick::{refuse, Pick, Refusal};
use super::*;
use std::borrow::Cow;

const USAGE: (&str, &str) = (
    "805379361",
    "Usage: %'annotate [ -a ] [ -c | -i ] [ -q ] [ -t ] [ -u ] [ -db | -dl | -dw ] files ...'%",
);

#[derive(Default)]
struct Asked {
    /// Lines that are gone as well.
    all: bool,
    /// Number the lines by changelist.
    changes: bool,
    /// Follow a file to where it was branched or moved from.
    follow: bool,
    quiet: bool,
    binary: bool,
    users: bool,
    /// `b`, `l` or `w`: what does not count when lines are compared.
    ignore: Option<char>,
    files: Vec<String>,
}

fn asked(args: &[String]) -> Result<Asked, (Refusal, bool)> {
    let mut asked = Asked::default();
    let mut rest = args.iter();
    while let Some(options) = rest.as_slice().first().and_then(|arg| arg.strip_prefix('-')).filter(|o| !o.is_empty()) {
        rest.next();
        for (at, option) in options.char_indices() {
            let named = |name: char| vec![("option", name.to_string())];
            match option {
                'a' => asked.all = true,
                'c' => asked.changes = true,
                'i' => asked.follow = true,
                'q' => asked.quiet = true,
                't' => asked.binary = true,
                'u' => asked.users = true,
                'd' => {
                    let own = &options[at + 1..];
                    let value = if own.is_empty() { rest.next().map(String::as_str) } else { Some(own) };
                    let Some(value) = value else {
                        return Err((("822150149", "Option: -%option% needs argument.", named(option)), true));
                    };
                    asked.ignore = value.chars().find(|flag| matches!(flag, 'b' | 'l' | 'w'));
                    break;
                }
                'I' | 'T' => {
                    return Err((("822220069", "Option -%option% is not supported here.", named(option)), false));
                }
                _ => return Err((("822150148", "Invalid option: -%option%.", named(option)), true)),
            }
        }
    }
    asked.files = rest.cloned().collect();
    if asked.files.is_empty() {
        return Err((("805372935", "Missing/wrong number of arguments.", Vec::new()), true));
    }
    if asked.files.iter().any(String::is_empty) {
        return Err((("805378144", "An empty string is not allowed as a file name.", Vec::new()), false));
    }
    Ok(asked)
}

/// One revision whose text is read.
struct Step {
    depot: String,
    rev: u32,
    change: u32,
}

struct Line {
    text: String,
    first: u32,
    last: u32,
    gone: bool,
}

fn key(line: &str, ignore: Option<char>) -> Cow<'_, str> {
    match ignore {
        Some('w') => line.split_whitespace().collect::<String>().into(),
        // Leading blanks count as one, those at the end as none.
        Some('b') => {
            let lead = if line.starts_with([' ', '\t']) { " " } else { "" };
            format!("{lead}{}", line.split_whitespace().collect::<Vec<_>>().join(" ")).into()
        }
        Some(_) => line.trim_end_matches(['\r', '\n']).into(),
        None => line.into(),
    }
}

/// Puts the next text into `lines`. New lines go after the ones they replace and
/// before those that went earlier.
fn advance(lines: Vec<Line>, text: &str, number: u32, ignore: Option<char>) -> Vec<Line> {
    let new: Vec<&str> = text.split_inclusive('\n').collect();
    let pairs = {
        let old: Vec<_> = lines.iter().filter(|line| !line.gone).map(|line| key(&line.text, ignore)).collect();
        let new: Vec<_> = new.iter().map(|line| key(line, ignore)).collect();
        linediff::matches(&old, &new)
    };
    let mut pairs = pairs.into_iter().peekable();
    let fresh = |text: &&str| Line { text: text.to_string(), first: number, last: number, gone: false };
    let mut out: Vec<Line> = Vec::with_capacity(lines.len() + new.len());
    // Where the next new line goes, how many new and how many living old ones
    // are done.
    let (mut at, mut done, mut living) = (0, 0, 0);
    for mut line in lines {
        if line.gone {
            out.push(line);
            continue;
        }
        match pairs.next_if(|(old, _)| *old == living) {
            Some((_, same)) => {
                out.splice(at..at, new[done..same].iter().map(fresh));
                done = same + 1;
                line.last = number;
            }
            None => line.gone = true,
        }
        living += 1;
        out.push(line);
        at = out.len();
    }
    out.splice(at..at, new[done..].iter().map(fresh));
    out
}

/// The file and revision that `step` was branched or moved from.
fn source(st: &State, user: &str, step: &Step) -> Option<(String, u32)> {
    let credits = st.credits.get(&step.depot).into_iter().flatten();
    let from = credits
        .filter(|credit| {
            !credit.into
                && credit.end == step.rev
                && matches!(credit.how.as_str(), "branch" | "moved")
                && has_read_access(st, user, &credit.file)
        })
        .next();
    if let Some(from) = from {
        return Some((from.file.clone(), from.file_end));
    }
    let from = integrate::move_from_credit(st, &step.depot, step.rev)
        .filter(|credit| !credit.into && credit.how == "moved")?;
    has_read_access(st, user, &from.file).then(|| (from.file, from.file_end))
}

/// Puts the history of the file that these revisions came from before them.
fn follow(state: &Arc<RwLock<State>>, root: &str, user: &str, mut steps: Vec<Step>) -> Vec<Step> {
    let mut newer = Vec::new();
    loop {
        let st = state.read_ok();
        let found = steps.iter().enumerate().rev().find_map(|(at, step)| Some((at, source(&st, user, step)?)));
        let Some((at, (depot, end))) = found else { break };
        drop(st);
        newer.splice(0..0, steps.drain(at..));
        hydrate_histories(state, root, std::slice::from_ref(&depot));
        let st = state.read_ok();
        let Some(file) = st.files.get(&depot) else { break };
        // Only what is older, so that this always comes to an end.
        let before = newer[0].change;
        let revs = integrate::revisions(file).into_iter();
        let revs = revs.filter(|(rev, action, change)| *rev <= end && *change < before && !deletes_file(action));
        steps = revs.map(|(rev, _, change)| Step { depot: depot.clone(), rev, change }).collect();
    }
    steps.append(&mut newer);
    steps
}

/// The text of one revision, or why there is none.
fn text(state: &Arc<RwLock<State>>, root: &str, step: &Step) -> Result<String, String> {
    let (revision, kind) = {
        let st = state.read_ok();
        let file = st.files.get(&step.depot);
        let stored = |file: &FileRecord| file.revisions.iter().find(|known| known.rev == step.rev).cloned();
        let found = file.map(|file| (stored(file).unwrap_or_else(|| file.head_revision()), file.head_type.clone()));
        found.ok_or("its history is gone")?
    };
    if revision.content_size > max_text_materialize() {
        return Err("it is too large".into());
    }
    let mut bytes = Vec::new();
    let read = grep::open(root, &revision, &kind).and_then(|mut body| body.read_to_end(&mut bytes));
    read.map_err(|error| {
        eprintln!("forcecraft: cannot read {}#{}: {error}", step.depot, step.rev);
        "its content cannot be read".to_string()
    })?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The lines of one file as they are sent.
fn file(
    state: &Arc<RwLock<State>>,
    root: &str,
    user: &str,
    asked: &Asked,
    steps: Vec<Step>,
) -> Result<(Vec<Line>, HashMap<u32, (String, String, i64)>), String> {
    let steps = if asked.follow { follow(state, root, user, steps) } else { steps };
    let by_change = asked.changes || asked.follow;
    let mut lines = Vec::new();
    let mut authors: HashMap<u32, (String, String, i64)> = HashMap::new();
    for step in &steps {
        let number = if by_change { step.change } else { step.rev };
        if asked.users {
            let st = state.read_ok();
            let author = st.changes.get(&step.change).map(|c| (c.user.clone(), c.client.clone(), c.time));
            authors.insert(number, author.unwrap_or_default());
        }
        lines = advance(lines, &text(state, root, step)?, number, asked.ignore);
    }
    lines.retain(|line| asked.all || !line.gone);
    Ok((lines, authors))
}

fn plain(asked: &Asked, lines: &[Line], authors: &HashMap<u32, (String, String, i64)>) -> String {
    let mut out = String::new();
    for line in lines {
        out.push_str(&line.first.to_string());
        if asked.all {
            out.push_str(&format!("-{}", line.last));
        }
        out.push_str(": ");
        if let Some((user, _, time)) = authors.get(&line.first).filter(|author| !author.0.is_empty()) {
            out.push_str(&format!("{user} {} ", fmt_date(*time)));
        }
        out.push_str(&line.text);
    }
    out
}

/// One record a line for clients that ask for fields.
fn records(
    stream: &mut impl Write,
    lines: &[Line],
    authors: &HashMap<u32, (String, String, i64)>,
    charset: Charset,
) -> std::io::Result<()> {
    for line in lines {
        let mut m = Message::new();
        m.put("upper", line.last.to_string()).put("lower", line.first.to_string());
        if let Some((user, client, time)) = authors.get(&line.first) {
            m.put("user", user.as_str()).put("time", fmt_date_time(*time)).put("client", client.as_str());
        }
        let data = match charset.is_utf8() {
            true => line.text.clone().into_bytes(),
            false => match charset.encode_utf8(line.text.as_bytes()) {
                Ok(data) => data,
                Err(error) => {
                    let reason = error.to_string();
                    return send_message_line(stream, "822220069", "%message%", &[("message", &reason)]);
                }
            },
        };
        m.put("data", data).put("func", "client-FstatInfo");
        send(stream, &m)?;
    }
    Ok(())
}

/// Answers `annotate`.
pub(super) fn answer(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    root: &str,
    (client, user, cwd): (&str, &str, &str),
    charset: Charset,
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
    ensure_snapshot_files(state, root);
    for typed in &asked.files {
        let parsed = Pick::parse(&state.read_ok(), client, cwd, typed);
        let pick = match parsed {
            Ok(pick) => pick,
            Err(refusal) => {
                refuse(stream, &refusal)?;
                continue;
            }
        };
        pick.load(state, root, true);
        let mut chosen = Vec::new();
        let refusal = {
            let st = state.read_ok();
            let (mut known, mut found) = (false, false);
            for (depot, file) in pick.files(&st) {
                if !has_read_access(&st, user, depot) {
                    continue;
                }
                known = true;
                let mut revs = pick.revisions(&st, depot, file, true);
                let Some((rev, action, change)) = revs.first().copied() else { continue };
                found = true;
                if deletes_file(action) && !asked.all {
                    continue;
                }
                let values = [
                    ("depotFile", depot.clone()),
                    ("depotRev", format!("#{rev}")),
                    ("action", action.to_string()),
                    ("change", format!("change {change}")),
                    ("type", file.head_type.clone()),
                    ("+time", file.revisions.iter().find(|known| known.rev == rev).map_or(0, |known| known.time).to_string()),
                ];
                revs.retain(|(_, action, _)| !deletes_file(action));
                let step = |(rev, _, change)| Step { depot: depot.clone(), rev, change };
                chosen.push((values, revs.into_iter().rev().map(step).collect::<Vec<_>>()));
            }
            (!found).then(|| pick.nothing_every(&st, client, known, true))
        };
        if let Some(refusal) = refusal {
            refuse(stream, &refusal)?;
        }
        for (values, steps) in chosen {
            let raw = ["binary", "apple", "resource"].iter().any(|raw| values[4].1.starts_with(raw));
            if !asked.quiet {
                let values = values.each_ref().map(|(name, value)| (*name, value.as_str()));
                let text = "%depotFile%%depotRev% - %action% %change% (%type%)";
                send_message_line(stream, "352327915", text, &values)?;
            }
            if raw && !asked.binary {
                send_message_line(stream, "268442731", "(... files differ ...)", &[])?;
                continue;
            }
            let found = file(state, root, user, &asked, steps);
            if let (true, Ok((lines, authors))) = (tagged::on(), &found) {
                records(stream, lines, authors, charset)?;
                continue;
            }
            let text = found.map(|(lines, authors)| plain(&asked, &lines, &authors));
            let encoded = text.and_then(|text| match charset.is_utf8() {
                true => Ok((text, Vec::new())),
                false => charset.encode_utf8(text.as_bytes()).map(|bytes| (text, bytes)).map_err(|e| e.to_string()),
            });
            match encoded {
                Ok((text, _)) if text.is_empty() => {}
                Ok((text, _)) if charset.is_utf8() => send_output_text(stream, &text)?,
                Ok((_, bytes)) => send_output_text_bytes(stream, &bytes)?,
                Err(reason) => {
                    let named = [("path", values[0].1.as_str()), ("reason", reason.as_str())];
                    send_message_line(stream, "822220069", "%path% cannot be annotated: %reason%.", &named)?;
                }
            }
        }
    }
    send_release(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(texts: &[&str], ignore: Option<char>) -> String {
        let numbered = texts.iter().zip(1..);
        let lines = numbered.fold(Vec::new(), |lines, (text, number)| advance(lines, text, number, ignore));
        let lines = lines.iter().map(|line| format!("{}-{} {:?}", line.first, line.last, line.text));
        lines.collect::<Vec<_>>().join(", ").replace('"', "").replace("\\n", "")
    }

    #[test]
    fn lines_keep_the_number_they_came_with() {
        let texts = ["1\n2\n3\n4\n", "1\n4\n", "1\nn\n4\n", "1\nm\n4\n", "1\n4\n", "1\nr\ns\n4\n", "0\n1\nr\n4\n9\n"];
        let want = "7-7 0, 1-7 1, 6-7 r, 6-6 s, 3-3 n, 4-4 m, 1-1 2, 1-1 3, 1-7 4, 7-7 9";
        assert_eq!(shown(&texts, None), want);
        // The end of the last line is part of it.
        assert_eq!(shown(&["x", "x\ny"], None), "1-1 x, 2-2 x, 2-2 y");
        let blanks = ["a  b\nc d\nx\n", "a b\ncd\nx \n"];
        assert_eq!(shown(&blanks, Some('w')), "1-2 a  b, 1-2 c d, 1-2 x");
        assert_eq!(shown(&blanks, Some('b')), "1-2 a  b, 1-1 c d, 2-2 cd, 1-2 x");
    }

    #[test]
    fn lines_are_followed_through_moves_the_user_may_read() {
        let mut st = default_state();
        for (depot, revs) in [
            ("//depot/old", vec![(1, 1, "add", "a\nb\n"), (2, 2, "edit", "a\nB\n"), (3, 3, "move/delete", "")]),
            ("//depot/new", vec![(1, 3, "move/add", "a\nB\n"), (2, 4, "edit", "a\nB\nc\n")]),
        ] {
            let revision = |(rev, change, action, text): (u32, u32, &str, &str)| Revision {
                rev,
                change,
                action: action.into(),
                content: text.into(),
                ..Default::default()
            };
            let revisions: Vec<Revision> = revs.into_iter().map(revision).collect();
            let last = revisions.last().unwrap().clone();
            let record = FileRecord {
                head_rev: last.rev,
                head_action: last.action,
                head_change: last.change,
                head_type: "text".into(),
                revisions,
                ..Default::default()
            };
            st.files.insert(depot.into(), record);
        }
        integrate::record_move(&mut st, "//depot/old", "//depot/new", 1, 3);
        let state = Arc::new(RwLock::new(st));
        let said = |args: &str| {
            let mut msg = Message::new();
            args.split_whitespace().for_each(|arg| drop(msg.put("", arg)));
            let mut out = Vec::new();
            answer(&mut out, &state, "/nonexistent", ("ws", "ann", "/ws"), Charset::Utf8, &msg).unwrap();
            let mut rest = &out[..];
            let mut said = String::new();
            while let Some(message) = decode(&mut rest).unwrap() {
                let text = message.get_str("data").or(message.get_str("code0")).unwrap_or_default();
                said.push_str(&text.replace('\n', ","));
            }
            said
        };
        for (args, want) in [
            ("-q //depot/new", "1: a,1: B,2: c,"),
            ("-qc //depot/new", "3: a,3: B,4: c,"),
            ("-q -i //depot/new", "1: a,2: B,4: c,"),
            ("-qi //depot/new#2,2", "4: a,4: B,4: c,"),
            ("-qia //depot/new#1", "1-3: a,1-1: b,2-3: B,"),
            ("-q //depot/old", ""),
            ("-q //depot/old#1", "1: a,1: b,"),
            ("-qa //depot/old", "1-2: a,1-1: b,2-2: B,"),
            ("//depot/new#1", "3523279151: a,1: B,"),
            ("//depot/none", "822220069"),
            ("-x //depot/new", "822150148"),
            ("", "805372935"),
        ] {
            assert_eq!(said(args), want, "{args}");
        }
    }

    #[test]
    fn branches_and_move_chains_attribute_lines_and_legacy_moves_too() {
        for legacy in [false, true] {
            let mut st = default_state();
            for (depot, revs) in [
                (
                    "//depot/old",
                    vec![
                        (1, 1, "add", "one\ntwo\n"),
                        (2, 2, "edit", "one\nTWO\n"),
                        (3, 3, "move/delete", ""),
                    ],
                ),
                (
                    "//depot/new",
                    vec![
                        (1, 3, "move/add", "one\nTWO\n"),
                        (2, 4, "edit", "one\nTWO\nthree\n"),
                    ],
                ),
                ("//depot/br", vec![(1, 5, "branch", "one\nTWO\nthree\n")]),
            ] {
                let revisions: Vec<Revision> = revs
                    .into_iter()
                    .map(|(rev, change, action, text)| {
                        let content = text.as_bytes().to_vec();
                        let digest = md5_hex(&content);
                        Revision {
                            rev,
                            change,
                            action: action.into(),
                            content: content.clone(),
                            content_size: content.len() as u64,
                            content_digest: digest,
                            ..Default::default()
                        }
                    })
                    .collect();
                let last = revisions.last().unwrap().clone();
                st.files.insert(
                    depot.into(),
                    FileRecord {
                        head_rev: last.rev,
                        head_action: last.action,
                        head_change: last.change,
                        head_type: "text".into(),
                        content: last.content,
                        content_digest: last.content_digest,
                        revisions,
                        ..Default::default()
                    },
                );
            }
            if !legacy {
                integrate::record_move(&mut st, "//depot/old", "//depot/new", 1, 3);
            }
            integrate::record(
                &mut st,
                "//depot/br",
                1,
                integrate::Credit {
                    how: "branch".into(),
                    file: "//depot/new".into(),
                    file_start: 2,
                    file_end: 2,
                    ..Default::default()
                },
            );
            let state = Arc::new(RwLock::new(st));
            let said = |args: &str| {
                let mut msg = Message::new();
                args.split_whitespace().for_each(|arg| {
                    msg.put("", arg);
                });
                let mut out = Vec::new();
                answer(&mut out, &state, "/nonexistent", ("ws", "ann", "/ws"), Charset::Utf8, &msg).unwrap();
                let mut rest = &out[..];
                let mut said = String::new();
                while let Some(message) = decode(&mut rest).unwrap() {
                    let text = message.get_str("data").or(message.get_str("code0")).unwrap_or_default();
                    said.push_str(&text.replace('\n', ","));
                }
                said
            };
            for (args, want) in [
                ("-qi //depot/new", "1: one,2: TWO,4: three,"),
                ("-qi //depot/new#1", "1: one,2: TWO,"),
                ("-qi //depot/br", "1: one,2: TWO,4: three,"),
            ] {
                assert_eq!(said(args), want, "legacy={legacy} {args}");
            }
        }
    }

    #[test]
    fn an_unreadable_first_credit_does_not_hide_a_readable_later_one() {
        let mut st = default_state();
        st.protects =
            "read user ann * //...\nlist user ann * //...\nread user ann * -//depot/secret\n".into();
        for (depot, revs) in [
            ("//depot/secret", vec![(1, 1, "add", "from secret\n")]),
            ("//depot/readable", vec![(1, 2, "branch", "from readable\n")]),
            ("//depot/br", vec![(1, 3, "branch", "from readable\n")]),
        ] {
            let revisions: Vec<Revision> = revs
                .into_iter()
                .map(|(rev, change, action, text)| {
                    let content = text.as_bytes().to_vec();
                    let digest = md5_hex(&content);
                    Revision {
                        rev,
                        change,
                        action: action.into(),
                        content: content.clone(),
                        content_size: content.len() as u64,
                        content_digest: digest,
                        ..Default::default()
                    }
                })
                .collect();
            let last = revisions.last().unwrap().clone();
            st.files.insert(
                depot.into(),
                FileRecord {
                    head_rev: last.rev,
                    head_action: last.action,
                    head_change: last.change,
                    head_type: "text".into(),
                    content: last.content,
                    content_digest: last.content_digest,
                    revisions,
                    ..Default::default()
                },
            );
        }
        st.credits.entry("//depot/br".into()).or_default().extend([
            integrate::Credit {
                how: "branch".into(),
                into: false,
                start: 1,
                end: 1,
                file: "//depot/secret".into(),
                file_start: 1,
                file_end: 1,
            },
            integrate::Credit {
                how: "branch".into(),
                into: false,
                start: 1,
                end: 1,
                file: "//depot/readable".into(),
                file_start: 1,
                file_end: 1,
            },
        ]);
        let state = Arc::new(RwLock::new(st));
        let mut msg = Message::new();
        msg.put("", "-qi").put("", "//depot/br");
        let mut out = Vec::new();
        answer(&mut out, &state, "/nonexistent", ("ws", "ann", "/ws"), Charset::Utf8, &msg).unwrap();
        let mut rest = &out[..];
        let mut said = String::new();
        while let Some(message) = decode(&mut rest).unwrap() {
            let text = message.get_str("data").or(message.get_str("code0")).unwrap_or_default();
            said.push_str(&text.replace('\n', ","));
        }
        assert_eq!(said, "2: from readable,");
    }
}
