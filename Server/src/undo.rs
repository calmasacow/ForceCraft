//! `undo`: opens files so that a submit takes back what one or more of their
//! revisions did.
//!
//! The workspace gets the text from before the first of those revisions, but
//! counts as holding the last of them. What was submitted later is then
//! outdated and is merged in as for any other open file.

use super::*;
use integrate::{Body, Credit, Job, Opening};
use pick::{refuse, Pick, Refusal};

const USAGE: (&str, &str) = ("805379944", "Usage: %'undo [ -n ] [ -K ] [ -c change ] file[revisions]'%");
const OPENED: &str = "%depotFile%%workRev% - opened for %action%";

#[derive(Default, Debug)]
struct Asked {
    preview: bool,
    change: Option<String>,
    file: String,
}

/// The files are written without expanding keywords, so `-K` changes nothing.
fn asked(args: &[String]) -> Result<Asked, Refusal> {
    let mut asked = Asked::default();
    let mut rest = args.iter();
    while let Some(options) = rest.as_slice().first().and_then(|arg| arg.strip_prefix('-')).filter(|o| !o.is_empty()) {
        rest.next();
        for (at, option) in options.char_indices() {
            let named = || vec![("option", option.to_string())];
            match option {
                'n' => asked.preview = true,
                'K' => {}
                'c' => {
                    let own = options[at + 1..].to_string();
                    let value = if own.is_empty() { rest.next().cloned() } else { Some(own) };
                    let missing = || ("822150149", "Option: -%option% needs argument.", named());
                    asked.change = Some(value.ok_or_else(missing)?);
                    break;
                }
                _ => return Err(("822150148", "Invalid option: -%option%.", named())),
            }
        }
    }
    match rest.as_slice() {
        [file] if !file.is_empty() => asked.file = file.clone(),
        _ => return Err(("805372935", "Missing/wrong number of arguments.", Vec::new())),
    }
    Ok(asked)
}

/// Revisions `start` to `end` of one file, which are taken back.
#[derive(Clone, Debug, PartialEq)]
struct Span {
    start: u32,
    end: u32,
    /// Whether the file was there before the first and after the last.
    before: bool,
    after: bool,
    /// Whether it is there now.
    now: bool,
    /// Whether nothing was submitted after the last.
    newest: bool,
    /// Depot path and revision of the other half when a move is taken back.
    moved: Option<(String, u32)>,
}

fn span(st: &State, depot: &str, file: &FileRecord, start: u32, end: u32) -> Span {
    let all = integrate::revisions(file);
    let there = |rev: u32| all.iter().any(|known| known.0 == rev && !deletes_file(known.1));
    let action = |rev: u32, action: &str| all.iter().any(|known| known.0 == rev && known.1 == action);
    let (before, after) = (there(start.saturating_sub(1)), there(end));
    let mut moves = st.credits.get(depot).into_iter().flatten().filter(|credit| credit.how == "moved");
    let moved = match (before, after) {
        (true, false) if action(end, "move/delete") => moves.find(|credit| credit.into && credit.end + 1 == end),
        (false, true) if action(start, "move/add") => moves.find(|credit| !credit.into && credit.end == start),
        _ => None,
    };
    // The deletion follows the last revision that was moved.
    let moved = moved.map(|credit| (credit.file.clone(), credit.file_end + u32::from(!credit.into)));
    Span { start, end, before, after, now: there(file.head_rev), newest: end == file.head_rev, moved }
}

/// What is done to one file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Plan {
    depot: String,
    action: &'static str,
    span: Span,
    /// The file it had been moved to, which goes away.
    from: Option<(String, Span)>,
}

/// What to do, or everything that stands in the way.
fn plan(spans: &BTreeMap<String, Span>) -> Result<Vec<Plan>, Vec<Refusal>> {
    let (mut plans, mut refused) = (Vec::new(), Vec::new());
    for (depot, span) in spans {
        let mut from = None;
        if let Some((other, rev)) = &span.moved {
            let half = spans.get(other).filter(|half| *rev == if span.before { half.start } else { half.end });
            let Some(half) = half else {
                let direction = if span.before { "to" } else { "from" };
                let text = "%depotFile% - needs %direction%file %movedFile%";
                let values = vec![("depotFile", depot.clone()), ("direction", direction.into()), ("movedFile", other.clone())];
                refused.push(("318773739", text, values));
                continue;
            };
            match (span.before, half.before != half.after) {
                (true, true) if !half.newest => {
                    let text = "%depotFile% - was changed again since it was moved; undo that first.";
                    refused.push(("805379477", text, vec![("depotFile", other.clone())]));
                    continue;
                }
                (true, true) => from = Some((other.clone(), half.clone())),
                // Done together with the other half.
                (false, true) => continue,
                _ => {}
            }
        }
        let action = match (span.before, span.after) {
            (true, true) if span.now => "integrate",
            (true, false) if !span.now && from.is_some() => "move/add",
            (true, false) if !span.now => "branch",
            (false, true) if span.now => "delete",
            (true, _) => {
                let text = match span.now {
                    true => "%depotFile% - was added again since; delete it first to bring the old one back.",
                    false => "%depotFile% - was deleted since; undo that first.",
                };
                refused.push(("805379477", text, vec![("depotFile", depot.clone())]));
                continue;
            }
            // Not there before, and not now either.
            _ => continue,
        };
        plans.push(Plan { depot: depot.clone(), action, span: span.clone(), from });
    }
    if refused.is_empty() { Ok(plans) } else { Err(refused) }
}

fn say(stream: &mut impl Write, plan: &Plan) -> std::io::Result<()> {
    let end = format!("#{}", plan.span.end);
    let from = match (&plan.from, plan.action) {
        (_, "delete") => None,
        (Some((from, span)), _) => Some(("moved from/undid", from, integrate::span(span.start, span.end))),
        (None, "branch") => Some(("branch from", &plan.depot, format!("#{}", plan.span.start - 1))),
        _ => Some(("undid", &plan.depot, integrate::span(plan.span.start, plan.span.end))),
    };
    if tagged::on() {
        let place = VIEW_CTX.with(|view| view.borrow().depot_to_client(&plan.depot)).unwrap_or_default();
        let mut fields = vec![
            ("depotFile", plan.depot.clone()),
            ("clientFile", place),
            ("workRev", plan.span.end.to_string()),
            ("action", plan.action.to_string()),
        ];
        if let Some((how, file, range)) = from {
            let (before, last) = tagged::ends(&range);
            fields.extend([("how0", how.to_string()), ("file0", file.clone())]);
            fields.extend([("srev0", format!("#{before}")), ("erev0", format!("#{last}"))]);
        }
        let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
        return tagged::record(stream, &fields);
    }
    let values = [("depotFile", plan.depot.as_str()), ("workRev", &end), ("action", plan.action)];
    send_message_line(stream, "318773544", OPENED, &values)?;
    let Some((how, file, range)) = from else { return Ok(()) };
    let values = [("how", how), ("fromFile", file), ("fromRev", &range)];
    send_message_line(stream, "318839552", "%how% %fromFile%%fromRev%", &values)
}

/// The files `pick` means, or what is said instead.
fn choose(st: &State, user: &str, client: &str, mut pick: Pick) -> Result<Vec<Plan>, Vec<Refusal>> {
    let every = pick.ranged() || !pick.marked;
    // A changelist or a date alone stands for just that.
    pick.exactly();
    let (mut spans, mut known) = (BTreeMap::new(), false);
    for (depot, file) in pick.files(st) {
        if !has_list_access(st, user, depot) {
            continue;
        }
        known = true;
        let revs = pick.revisions(st, depot, file, every);
        if let (Some(last), Some(first)) = (revs.first(), revs.last()) {
            spans.insert(depot.clone(), span(st, depot, file, first.0, last.0));
        }
    }
    if spans.is_empty() {
        return Err(vec![pick.nothing(st, client, known)]);
    }
    let plans = plan(&spans)?;
    if plans.is_empty() {
        return Err(vec![("554768772", "[%argc% - file(s)|File(s)] up-to-date.", vec![("argc", pick.typed)])]);
    }
    // All of it or nothing: half a changelist taken back is worse than none.
    let mut refused = Vec::new();
    let open: HashSet<&str> =
        st.opened.values().filter(|open| open.client == client).map(|open| open.depot_file.as_str()).collect();
    for plan in &plans {
        let named = |depot: &str| vec![("depotFile", depot.to_string())];
        let halves = [(&plan.depot, plan.action)].into_iter();
        for (depot, action) in halves.chain(plan.from.iter().map(|(from, _)| (from, "move/delete"))) {
            if !has_open_access(st, user, depot) {
                return Err(vec![("805705769", "You don't have permission for this operation.", Vec::new())]);
            }
            if !VIEW_CTX.with(|v| v.borrow().in_view(depot)) {
                refused.push(("822220069", "%depotFile% - file(s) not in client view.", named(depot)));
            } else if open.contains(depot.as_str()) {
                let mut values = named(depot);
                values.push(("action", action.to_string()));
                refused.push(("301996316", "%depotFile% - can't %action% (already opened on this client)", values));
            } else if let Some((owner, other)) = exclusive_open_conflict(st, client, depot) {
                let mut values = named(depot);
                values.extend([("user", owner), ("client", other)]);
                refused.push(("805379477", "%depotFile% - exclusive file already opened by %user%@%client%", values));
            }
        }
        let text = |file: &FileRecord| content_ref_at_revision(file, plan.span.start - 1).is_some();
        if plan.action != "delete" && !st.files.get(&plan.depot).is_some_and(text) {
            refused.push(("805379477", "%depotFile% - the text from before is no longer kept.", named(&plan.depot)));
        }
    }
    if refused.is_empty() { Ok(plans) } else { Err(refused) }
}

/// Starts `undo`. The answer is released unless files were sent, which the
/// client answers for [`Job::proceed`].
pub(super) fn start(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    root: &str,
    (client, user, cwd): (&str, &str, &str),
    msg: &Message,
    charset: Charset,
    fseq: &mut u32,
) -> std::io::Result<Job> {
    let args: Vec<String> = msg.args().iter().map(|arg| String::from_utf8_lossy(arg).into_owned()).collect();
    let asked = match asked(&args) {
        Ok(asked) => asked,
        Err((code, text, values)) => {
            let mut m = Message::new();
            m.put("code0", code).put("fmt0", text).put("code1", USAGE.0).put("fmt1", USAGE.1);
            for (name, value) in values {
                m.put(name, value);
            }
            m.put("func", "client-Message");
            send(stream, &m)?;
            send_release(stream)?;
            return Ok(Job::default());
        }
    };
    let mut change = 0;
    if let Some(number) = &asked.change {
        match open_change(&state.read_ok(), &[b"-c", number.as_bytes()], user, client) {
            Ok(open) => change = open.unwrap_or(0),
            Err(number) => {
                refuse_change(stream, &number, user)?;
                return Ok(Job::default());
            }
        }
    }
    ensure_snapshot_files(state, root);
    let pick = Pick::parse(&state.read_ok(), client, cwd, &asked.file);
    let plans = pick.map_err(|refusal| vec![refusal]).and_then(|pick| {
        pick.load(state, root, true);
        choose(&state.read_ok(), user, client, pick)
    });
    let mut job = Job::for_undo(client, change);
    match plans {
        Err(refused) => refused.iter().try_for_each(|refusal| refuse(stream, refusal))?,
        Ok(plans) if asked.preview => plans.iter().try_for_each(|plan| say(stream, plan))?,
        Ok(plans) => job.undos = plans.into(),
    }
    job.proceed(stream, state, root, charset, fseq)?;
    Ok(job)
}

/// Sends what one file needs.
pub(super) fn deliver(
    job: &mut Job,
    stream: &mut impl Write,
    state: &RwLock<State>,
    root: &str,
    charset: Charset,
    plan: &Plan,
) -> std::io::Result<()> {
    let st = state.read_ok();
    let local = |depot: &str| {
        VIEW_CTX.with(|v| {
            let view = v.borrow();
            view.depot_to_local(depot).unwrap_or_else(|| local_for(&view.root, depot))
        })
    };
    let record = |depot: &str, action: &str, moved: String| {
        let kind = st.files.get(depot).map(|file| file.head_type.clone()).filter(|kind| !kind.is_empty());
        let kind = kind.unwrap_or_else(|| "text".into());
        OpenedFile {
            depot_file: depot.into(),
            action: action.into(),
            local_file: local(depot),
            change: job.change,
            locked: filetype_is_exclusive(&kind),
            client: job.client.clone(),
            file_type: kind,
            epoch: server_epoch(root),
            moved,
        }
    };
    let held = |depot: &str| st.have_rev.contains_key(&have_key(&job.client, depot));
    let mut opens = vec![(record(&plan.depot, plan.action, String::new()), None)];
    if matches!(plan.action, "integrate" | "delete") {
        opens[0].1 = Some(plan.span.end);
    }
    if let Some((from, span)) = &plan.from {
        opens[0].0.moved = from.clone();
        opens.push((record(from, "move/delete", plan.depot.clone()), Some(span.end)));
    }
    if let Some((open, _)) = opens.iter().find(|(open, _)| !remote_workspace_local_allowed(&st, &job.client, &open.local_file)) {
        let path = [("path", open.local_file.as_str())];
        return send_message_line(stream, "839061543", "Path '%path%' is not under client's root.", &path);
    }
    let gone = opens.iter().filter(|(open, _)| deletes_file(&open.action) && held(&open.depot_file));
    let erase = gone.map(|(open, _)| (open.local_file.clone(), open.file_type.clone())).collect();
    let (body, merge) = if plan.action == "delete" {
        (None, None)
    } else {
        let took = |how: &str, file: &str, start, end| Credit {
            how: how.into(),
            file: file.into(),
            file_start: start,
            file_end: end,
            ..Default::default()
        };
        let earlier = plan.span.start - 1;
        let took = match &plan.from {
            Some((from, span)) => took("undid", from, span.start, span.end),
            None if plan.action == "branch" => took("branch", &plan.depot, earlier, earlier),
            None => took("undid", &plan.depot, plan.span.start, plan.span.end),
        };
        let merge = ResolveRecord {
            depot: plan.depot.clone(),
            client: job.client.clone(),
            local: opens[0].0.local_file.clone(),
            action: "integrate".into(),
            source_depot: took.file,
            source_start: took.file_start,
            source_rev: took.file_end,
            target_rev: plan.span.end,
            resolved: true,
            accepted: took.how,
            created: unix_now(),
            ..Default::default()
        };
        (st.files.get(&plan.depot).and_then(|file| Body::of(file, earlier)), Some(merge))
    };
    drop(st);
    say(stream, plan)?;
    job.send_files(stream, state, root, charset, Opening { opens, merge }, body, erase)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files with one action for each revision, and one move.
    fn state(files: &[(&str, &[&str])], moved: Option<(&str, &str, u32, u32)>) -> State {
        let mut st = default_state();
        for (depot, actions) in files {
            let revision = |(action, rev): (&&str, u32)| {
                let content = format!("{depot}#{rev}").into_bytes();
                Revision { rev, action: action.to_string(), change: rev, content, ..Default::default() }
            };
            let revisions: Vec<Revision> = actions.iter().zip(1..).map(revision).collect();
            let head = revisions.last().unwrap().clone();
            let (head_rev, head_action, head_change) = (head.rev, head.action, head.change);
            let file = FileRecord { head_rev, head_action, head_change, revisions, ..Default::default() };
            st.files.insert(depot.to_string(), file);
        }
        if let Some((from, to, rev, change)) = moved {
            integrate::record_move(&mut st, from, to, rev, change);
        }
        st
    }

    fn said(st: &State, what: &str) -> Vec<String> {
        let pick = Pick::parse(st, "ws", "/ws", what).unwrap_or_else(|_| panic!("{what}"));
        match choose(st, "ann", "ws", pick) {
            Ok(plans) => plans.iter().map(|p| format!("{} {} {}-{}", p.depot, p.action, p.span.start, p.span.end)).collect(),
            Err(refused) => refused.into_iter().map(|(_, text, _)| format!("! {text}")).collect(),
        }
    }

    #[test]
    fn revisions_are_taken_back_by_what_was_there_before() {
        let st = state(&[("//d/a", &["add", "edit", "edit"]), ("//d/b", &["add", "delete"]), ("//d/n", &["archive", "add"])], None);
        assert_eq!(said(&st, "//d/a#2"), ["//d/a integrate 2-2"]);
        assert_eq!(said(&st, "//d/a#2,#3"), ["//d/a integrate 2-3"]);
        assert_eq!(said(&st, "//d/a"), ["//d/a delete 1-3"]);
        assert_eq!(said(&st, "//d/b#2"), ["//d/b branch 2-2"]);
        // A changelist alone is that one, not all up to it.
        assert_eq!(said(&st, "//d/a@2"), ["//d/a integrate 2-2"]);
        // Changed since: the submit asks for a resolve first.
        assert_eq!(said(&st, "//d/a#1"), ["//d/a delete 1-1"]);
        assert!(said(&st, "//d/a@4")[0].starts_with("! "));
        assert!(said(&st, "//d/b")[0].contains("up-to-date"));
        // Somebody added it again: the old one must not go on top.
        let st = state(&[("//d/b", &["add", "delete", "add"])], None);
        assert!(said(&st, "//d/b#2")[0].contains("added again"));
    }

    #[test]
    fn both_halves_of_a_move_go_back_together() {
        let (moved, b) = (Some(("//d/a", "//d/b", 1, 2)), "//d/b".to_string());
        let halves: [(&str, &[&str]); 2] = [("//d/a", &["add", "move/delete"]), ("//d/b", &["move/add"])];
        let mut st = state(&halves, moved);
        st.files.get_mut(&b).unwrap().revisions[0].change = 2;
        st.files.get_mut(&b).unwrap().head_change = 2;
        assert_eq!(said(&st, "//d/...@=2"), ["//d/a move/add 2-2"]);
        assert!(said(&st, "//d/b#1")[0].contains("needs"));
        let edited: [(&str, &[&str]); 2] = [("//d/a", &["add", "move/delete"]), ("//d/b", &["move/add", "edit"])];
        let mut st = state(&edited, moved);
        for (rev, change) in [(0, 2), (1, 3)] {
            st.files.get_mut(&b).unwrap().revisions[rev].change = change;
        }
        assert!(said(&st, "//d/...@=2")[0].contains("changed again"));
        assert_eq!(said(&st, "//d/...@2,3"), ["//d/a move/add 2-2"]);
    }
}
