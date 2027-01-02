//! `sync`: brings a workspace to the revisions its arguments pick.

use super::*;
use crate::pick::{refuse, Pick};

/// Who asks, and from where.
pub(super) struct Asker<'a> {
    pub client: &'a str,
    pub user: &'a str,
    pub cwd: &'a str,
    pub prog: &'a str,
    pub root: &'a str,
    pub charset: Charset,
    pub resume: bool,
}

/// What was sent and has no answer yet.
pub(super) struct Flight<'a> {
    pub pending: &'a mut usize,
    pub sent: &'a mut VecDeque<SentFile>,
    pub deletes: &'a mut HashMap<String, SyncDelete>,
}

/// One file to change.
struct Step {
    depot: String,
    local: String,
    record: FileRecord,
    /// The picked revision; `None` takes the file away.
    want: Option<u32>,
    gone: bool,
    had: Option<u32>,
    /// What the file is open for. Without `want` or `gone` it is in the way of
    /// another file.
    open: Option<String>,
    /// The file that was at `local` until now, and its revision.
    over: Option<(String, u32)>,
    /// Only the note that the workspace has it goes: another file is there.
    forget: bool,
    /// A read-denied open file: its refusal is still shown under `-q`.
    read_denied: bool,
}

/// A local path to compare with others; Windows clients send both slashes.
fn place(path: &str) -> String {
    path.replace('\\', "/")
}

/// Which files the workspace has at each local path.
type Places = HashMap<String, Vec<String>>;

fn places(st: &State, client: &str) -> Places {
    let mut found = Places::new();
    let prefix = have_key(client, "");
    for (key, local) in &st.have {
        if let Some(depot) = key.strip_prefix(&prefix) {
            found.entry(place(local)).or_default().push(depot.to_string());
        }
    }
    found
}

/// Where the workspace has a file that its view now puts elsewhere, or nowhere.
// ponytail: a file outside the present root is left alone, since only the root
// may have changed; a view that changes just the case of a name moves nothing.
fn left_behind(held: &str, mapped: Option<&str>) -> bool {
    let root = VIEW_CTX.with(|view| place(&view.borrow().root)) + "/";
    let inside = place(held).get(..root.len()).is_some_and(|start| start.eq_ignore_ascii_case(&root));
    inside && !mapped.is_some_and(|mapped| place(mapped).eq_ignore_ascii_case(&place(held)))
}

const UP_TO_DATE: &str = "[%argc% - file(s)|File(s)] up-to-date.";

/// Everything `pick` changes in the workspace, removals first. The error is what
/// to say when there is nothing.
fn plan(
    st: &State,
    pick: &Pick,
    asker: &Asker,
    force: bool,
    coming: &HashMap<String, Option<u32>>,
    known: &mut Option<Places>,
    denied: &mut Vec<String>,
    hidden_denied: &mut Vec<String>,
) -> Result<Vec<Step>, pick::Refusal> {
    let client = asker.client;
    let mine = st.opened.values().filter(|open| open.client == client);
    let opens: HashMap<&str, &str> = mine.map(|open| (open.depot_file.as_str(), open.action.as_str())).collect();
    let (mut steps, mut found, mut held) = (Vec::new(), false, false);
    let (mut hidden_matched, mut denied_matched, mut readable_seen) = (false, false, false);
    let files = pick.files(st);
    for (depot, file) in &files {
        if !has_list_access(st, asker.user, depot) {
            hidden_matched = true;
            continue;
        }
        if !has_read_access(st, asker.user, depot) {
            if let Some(action) = opens.get(depot.as_str()).copied() {
                let key = have_key(client, depot);
                let local = VIEW_CTX.with(|view| view.borrow().depot_to_local(depot));
                if let Some(local) = local {
                    let had = st
                        .have_rev
                        .get(&key)
                        .copied()
                        .or_else(|| st.have.contains_key(&key).then_some(1));
                    steps.push(Step {
                        depot: depot.to_string(),
                        local,
                        record: file.without_content(),
                        want: None,
                        gone: true,
                        had,
                        open: Some(action.to_string()),
                        over: None,
                        forget: false,
                        read_denied: true,
                    });
                    continue;
                }
            }
            let key = have_key(client, depot);
            let held_rev = coming.get(*depot).copied().unwrap_or_else(|| {
                st.have
                    .contains_key(&key)
                    .then(|| st.have_rev.get(&key).copied().unwrap_or(1))
            });
            if let Some(rev) = held_rev {
                let local = VIEW_CTX.with(|view| view.borrow().depot_to_local(depot));
                if let Some(local) = local {
                    steps.push(Step {
                        depot: depot.to_string(),
                        local,
                        record: file.without_content(),
                        want: None,
                        gone: true,
                        had: Some(rev),
                        open: None,
                        over: None,
                        forget: false,
                        read_denied: false,
                    });
                    continue;
                }
            }
            denied_matched = true;
            continue;
        }
        readable_seen = true;
        let key = have_key(client, depot);
        let mut had = coming.get(*depot).copied().unwrap_or_else(|| {
            st.have.contains_key(&key).then(|| st.have_rev.get(&key).copied().unwrap_or(1))
        });
        held |= had.is_some();
        let want = pick.revisions(st, depot, file, false).first().copied();
        found |= want.is_some();
        let mapped = VIEW_CTX.with(|view| view.borrow().depot_to_local(depot));
        let open = opens.get(depot.as_str()).copied();
        let at = st.have.get(&key).filter(|_| had.is_some() && !(open.is_some() && mapped.is_some()));
        if let Some(at) = at.filter(|at| !pick.ranged() && left_behind(at, mapped.as_deref())) {
            steps.push(Step {
                depot: depot.to_string(),
                local: at.clone(),
                record: file.without_content(),
                want: None,
                gone: true,
                had: had.take(),
                open: open.map(str::to_string),
                over: None,
                forget: false,
                read_denied: false,
            });
        }
        if want.is_none() && pick.ranged() {
            continue;
        }
        let gone = want.is_none_or(|(_, action, _)| deletes_file(action));
        let nothing_to_do = match gone {
            true => had.is_none() && !(force && want.is_some() && is_foreign(asker.prog)),
            false => had == want.map(|want| want.0) && (!force || open.is_some()),
        };
        if nothing_to_do {
            continue;
        }
        let Some(local) = mapped else { continue };
        steps.push(Step {
            depot: depot.to_string(),
            local,
            record: file.without_content(),
            want: want.map(|want| want.0),
            gone,
            had,
            open: open.map(str::to_string),
            over: None,
            forget: false,
            read_denied: false,
        });
    }
    if !readable_seen && steps.is_empty() {
        if denied_matched {
            denied.push(pick.typed.clone());
        } else if hidden_matched {
            hidden_denied.push(pick.typed.clone());
        }
    }
    settle_places(st, client, &mut steps, coming, known);
    if steps.is_empty() && denied.is_empty() && hidden_denied.is_empty() && !found && (!held || pick.ranged()) {
        let known_visible = files
            .iter()
            .any(|(depot, _)| has_list_access(st, asker.user, depot));
        let refusal = pick.nothing(st, client, known_visible);
        if !pick.none() || pick.ranged() || refusal.0 == "838998116" {
            return Err(refusal);
        }
    }
    steps.sort_by_key(|step| !(step.gone && step.open.is_none()));
    Ok(steps)
}

/// Two files can want one local path after the view changed: one takes the place
/// of the other, unless that one is open.
fn settle_places(
    st: &State,
    client: &str,
    steps: &mut Vec<Step>,
    coming: &HashMap<String, Option<u32>>,
    known: &mut Option<Places>,
) {
    let arrives = |step: &Step| !step.gone && step.had.is_none() && step.open.is_none();
    let leaves = |step: &Step| step.gone && step.want.is_none() && step.open.is_none();
    if !steps.iter().any(|step| arrives(step) || leaves(step)) {
        return;
    }
    let mine = st.opened.values().filter(|open| open.client == client);
    let opens: HashMap<String, &OpenedFile> = mine.map(|open| (place(&open.local_file), open)).collect();
    let known = known.get_or_insert_with(|| places(st, client));
    let others = |step: &Step| -> Vec<String> {
        let there = known.get(&place(&step.local)).into_iter().flatten();
        let held = |depot: &&String| {
            **depot != step.depot && coming.get(*depot) != Some(&None) && st.have.contains_key(&have_key(client, depot))
        };
        there.filter(held).cloned().collect()
    };
    let mut replaced = HashSet::new();
    for step in steps.iter_mut() {
        if arrives(step) {
            if let Some(open) = opens.get(&place(&step.local)).filter(|open| open.depot_file != step.depot) {
                step.depot = open.depot_file.clone();
                step.had = Some(st.have_rev.get(&have_key(client, &step.depot)).copied().unwrap_or(1));
                (step.want, step.open) = (None, Some(open.action.clone()));
                replaced.insert(step.depot.clone());
            } else if let Some(old) = others(step).into_iter().next() {
                let rev = st.have_rev.get(&have_key(client, &old)).copied().unwrap_or(1);
                replaced.insert(old.clone());
                step.over = Some((old, rev));
            }
        } else if leaves(step) {
            let here = |depot: &String| {
                let mapped = VIEW_CTX.with(|view| view.borrow().depot_to_local(depot));
                mapped.is_some_and(|mapped| place(&mapped) == place(&step.local))
            };
            step.forget = others(step).iter().any(here);
        }
    }
    steps.retain(|step| !(step.gone && replaced.contains(&step.depot)));
}

/// What is sent for `step`, in bytes.
fn size_of(step: &Step) -> u64 {
    let sent = step.record.revisions.iter().find(|rev| Some(rev.rev) == step.want && !step.gone);
    sent.map_or(0, |rev| stored_size_digest(&rev.content, rev.content_size, &rev.content_digest).0)
}

pub(super) fn sync(
    stream: &mut (impl Read + Write),
    deferred: &mut Vec<Message>,
    state: &Arc<RwLock<State>>,
    asker: &Asker,
    args: &[&[u8]],
    flight: &mut Flight,
    fseq: &mut u32,
) -> std::io::Result<()> {
    let has = |flag: &str| args.iter().any(|arg| *arg == flag.as_bytes());
    let (force, keep, preview, quiet) = (has("-f"), has("-k"), has("-n"), has("-q"));
    let mut left = flag_value(args, "-m").and_then(|max| max.parse().ok()).unwrap_or(usize::MAX);
    let foreign = is_foreign(asker.prog);
    let clobber = force || {
        let st = state.read_ok();
        let options = st.clients.get(asker.client).and_then(|spec| spec_field(spec, "Options"));
        options.is_some_and(|options| options.split_whitespace().any(|option| option == "clobber"))
    };
    let mut named = file_operands(args, &["-m"]);
    if named.is_empty() {
        named.push(String::new());
    }
    // Files this command already sent: the client has not confirmed them yet.
    let mut coming: HashMap<String, Option<u32>> = HashMap::new();
    let mut known = None;
    for typed in named {
        let parsed = Pick::parse(&state.read_ok(), asker.client, asker.cwd, &typed);
        let mut pick = match parsed {
            Ok(pick) => pick,
            Err(refusal) => {
                refuse(stream, &refusal)?;
                continue;
            }
        };
        // Our own clients may name a folder, or a file without its folder.
        if !is_pattern(&pick.pattern) {
            let st = state.read_ok();
            if stored_key(&st.files, &pick.pattern).is_none() {
                let folder = format!("{}/", pick.pattern.trim_end_matches('/'));
                match st.files.keys().any(|depot| depot.starts_with(&folder)) {
                    true => pick.pattern = folder + "...",
                    false => pick.anywhere = !foreign && !typed.contains('/'),
                }
            }
        }
        pick.load(state, asker.root, false);
        let mut denied = Vec::new();
        let mut hidden_denied = Vec::new();
        let steps = plan(
            &state.read_ok(),
            &pick,
            asker,
            force,
            &coming,
            &mut known,
            &mut denied,
            &mut hidden_denied,
        );
        denied.sort();
        hidden_denied.sort();
        for depot in &hidden_denied {
            send_message_line(
                stream,
                "554768754",
                "%argc% - protected namespace - access denied.",
                &[("argc", depot)],
            )?;
        }
        for depot in &denied {
            let text = "[%argc% - no|No] permission for operation on file(s).";
            send_message_line(stream, "554768753", text, &[("argc", depot)])?;
        }
        let mut steps = match steps {
            Ok(steps) => steps,
            Err(refusal) => {
                refuse(stream, &refusal)?;
                continue;
            }
        };
        if steps.is_empty() && denied.is_empty() && hidden_denied.is_empty() && !quiet {
            send_message_line(stream, "554768772", UP_TO_DATE, &[("argc", &typed)])?;
        }
        steps.truncate(left);
        left -= steps.len();
        // The first record tells how much is coming.
        let moving = || steps.iter().filter(|step| !step.forget && step.open.is_none());
        let mut totals = tagged::on().then(|| {
            let newest = moving().filter(|step| !step.gone).flat_map(|step| step.record.revisions.iter().filter(|rev| Some(rev.rev) == step.want));
            let newest = newest.map(|rev| rev.change).max().unwrap_or(0);
            [moving().map(size_of).sum::<u64>(), moving().count() as u64, newest as u64].map(|number| number.to_string())
        });
        for step in steps {
            let have = have_key(asker.client, &step.depot);
            if step.forget {
                if !preview {
                    forget_at(&mut state.write_ok(), asker.client, &step.depot, &step.local);
                }
                continue;
            }
            if step.open.is_some() {
                sync_open_file(stream, state, asker, &step, preview, quiet)?;
                continue;
            }
            let shown = format!("#{}", if step.gone { step.had.or(step.want) } else { step.want }.unwrap_or(1));
            // Our own clients check the copy first, and hear of it afterwards.
            let checked = step.gone && !foreign && !preview && !keep;
            if !quiet && !checked {
                let (code, verb) = match (step.gone, sync_verb(step.had, &shown)) {
                    (true, _) => ("318773589", "deleted as"),
                    _ if step.over.is_some() => ("318773593", "replacing"),
                    (_, verb @ "added as") => ("318773588", verb),
                    (_, verb @ "updating") => ("318773593", verb),
                    (_, verb) => ("318773594", verb),
                };
                let (name, text) = match step.gone {
                    true => ("haveRev", format!("%depotFile%%haveRev% - {verb} %localPath%")),
                    false => ("depotRev", format!("%depotFile%%depotRev% - {verb} %localPath%")),
                };
                let action = match (step.gone, step.over.is_some(), verb) {
                    (true, ..) => "deleted",
                    (_, true, _) => "replaced",
                    (_, _, "added as") => "added",
                    (_, _, "updating") => "updated",
                    _ => "refreshed",
                };
                let [bytes, count, newest] = totals.take().unwrap_or_default();
                let values = [
                    ("depotFile", step.depot.as_str()),
                    (name, &shown),
                    ("localPath", &step.local),
                    ("+action", action),
                    ("+fileSize", &size_of(&step).to_string()),
                    ("+totalFileSize", &bytes),
                    ("+totalFileCount", &count),
                    ("+change", &newest),
                ];
                send_message_line(stream, code, &text, &values)?;
            }
            if preview {
                continue;
            }
            coming.insert(step.depot.clone(), step.want.filter(|_| !step.gone));
            if let Some((old, _)) = &step.over {
                coming.entry(old.clone()).or_insert(None);
            }
            if keep {
                let mut st = state.write_ok();
                if let Some((old, _)) = &step.over {
                    forget_at(&mut st, asker.client, old, &step.local);
                }
                match step.want.filter(|_| !step.gone) {
                    Some(rev) => {
                        remember_have(&mut st, have, step.local, rev);
                    }
                    None => {
                        forget_have(&mut st, &have);
                    }
                }
                continue;
            }
            match step.gone {
                true => remove_file(stream, state, asker, step, clobber, quiet, flight)?,
                false => {
                    if !send_file(stream, deferred, state, asker, &step, clobber)? {
                        return send_release(stream);
                    }
                    let rev = step.want.unwrap_or(step.record.head_rev);
                    ask_arrived(stream, asker, (step.depot, step.local, rev, step.over.map(|(old, _)| old)), flight)?;
                }
            }
            take_answers(deferred, state, asker, flight);
        }
    }
    *fseq += 1;
    let mut flush = Message::new();
    flush.put("himark", "0").put("fseq", fseq.to_string()).put("func", "flush1");
    send(stream, &flush)?;
    if *flight.pending == 0 {
        send_release(stream)?;
    }
    Ok(())
}

/// Drops the note that the workspace has this file at `local`.
pub(super) fn forget_at(st: &mut State, client: &str, depot: &str, local: &str) {
    let have = have_key(client, depot);
    if st.have.get(&have).is_some_and(|held| place(held) == place(local)) {
        forget_have(st, &have);
    }
}

/// An open file stays as it is. A newer revision waits for `resolve`.
// ponytail: an older revision leaves the row alone, so `revert` brings back the
// revision that was edited. The reference server goes back to the older one; that
// needs the edited revision kept with the open file.
fn sync_open_file(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    asker: &Asker,
    step: &Step,
    preview: bool,
    quiet: bool,
) -> std::io::Result<()> {
    let depot = step.depot.as_str();
    let (had, want) = (step.had.unwrap_or(0), step.want.unwrap_or(0));
    let work = format!("#{had}");
    let key = resolve_key(asker.client, depot);
    // An earlier failed submit already recorded this exact revision to resolve.
    let covered = state.read_ok().resolves.get(&key).is_some_and(|record| {
        !record.resolved
            && record.source_rev == want
            && (record.source_depot.is_empty() || record.source_depot == depot)
    });
    if step.gone || want < had {
        if quiet && !step.read_denied {
            return Ok(());
        }
        let action = step.open.as_deref().unwrap_or_default();
        let (code, text) = match step.gone {
            true => ("318773591", "%depotFile%%workRev% - is opened for %action% and can't be deleted"),
            false if step.want.is_none() => {
                ("318773591", "%depotFile%%workRev% - is opened for %action% and can't be replaced")
            }
            false => ("301996381", "%depotFile%%workRev% - is opened at a later revision - not changed"),
        };
        let values = [("depotFile", depot), ("workRev", work.as_str()), ("action", action)];
        return send_message_line(stream, code, text, &values[..if step.gone || step.want.is_none() { 3 } else { 2 }]);
    }
    let mut range = format!("#{want}");
    if !preview {
        let mut st = state.write_ok();
        sync_keeps_opened_file(&mut st, asker.client, &step.local, depot, want, had);
        let have = have_key(asker.client, depot);
        remember_have(&mut st, have, step.local.clone(), want);
        if let Some(waiting) = st.resolves.get(&resolve_key(asker.client, depot)) {
            range = resolve_range(&st, waiting);
        }
    }
    if quiet {
        return Ok(());
    }
    let text = "%depotFile%%workRev% - is opened and not being changed";
    let shown = format!("#{want}");
    send_message_line(stream, "301996379", text, &[("depotFile", depot), ("workRev", &shown)])?;
    if covered {
        return Ok(());
    }
    let (code, text) = match is_foreign(asker.prog) {
        true => ("302061919", "%depotFile% - must %'resolve'% %revRange% before submitting"),
        false => ("352327942", "... %depotFile% - must resolve %revRange% before submitting"),
    };
    send_message_line(stream, code, text, &[("depotFile", depot), ("revRange", &range)])
}

fn remove_file(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    asker: &Asker,
    step: Step,
    clobber: bool,
    quiet: bool,
    flight: &mut Flight,
) -> std::io::Result<()> {
    let Step { depot, local, record, want, had, .. } = step;
    *flight.pending += 1;
    let kind = record.head_type.clone();
    if is_foreign(asker.prog) {
        send_guarded_delete(stream, "sync", &local, &kind, !clobber)?;
        send(stream, &took_ack(asker.client, &depot, &local, had.unwrap_or(0), "delete"))?;
        flight.sent.push_back((depot, local, 0, None));
        return Ok(());
    }
    let base = had.unwrap_or(0);
    let digest = synced_digest(state, asker.root, &record, &depot, base, asker.charset);
    send_copy_check(stream, "sync", &local, &kind, &digest)?;
    let deleted = |rev: u32, action: &str| rev == base && deletes_file(action);
    let stale = record.revisions.iter().any(|rev| deleted(rev.rev, &rev.action))
        || deleted(record.head_rev, &record.head_action);
    let rev = had.or(want).unwrap_or(1);
    let held = state.read_ok().have.get(&have_key(asker.client, &depot)).cloned();
    let gone = SyncDelete { held, depot, rev, digest, kind, force: clobber, stale, asked: false, quiet };
    flight.deletes.insert(local, gone);
    Ok(())
}

/// Asks the client to say that a file arrived or is gone.
fn took_ack(client: &str, depot: &str, local: &str, rev: u32, action: &str) -> Message {
    let mut row = format!("//{client}/{}\0{depot}\0", basename(local)).into_bytes();
    row.extend_from_slice(&rev.to_le_bytes());
    row.extend_from_slice(&[0u8; 8]);
    let mut ack = Message::new();
    ack.put("haveRec", row)
        .put("action", action)
        .put("func2ext", "haveRec,action")
        .put("func2", new_token())
        .put("confirm", "dm-TookFile")
        .put("decline", "dm-SkippedFile")
        .put("depotFile", depot)
        .put("handle", "sync")
        .put("func", "client-Ack");
    ack
}

/// Sends revision `rev` again over whatever is at `local`, writable when the
/// file is `open`. False when it cannot be told in the client's character set.
pub(super) fn send_again(
    stream: &mut (impl Read + Write),
    deferred: &mut Vec<Message>,
    state: &Arc<RwLock<State>>,
    asker: &Asker,
    (depot, local, rev): (&str, &str, u32),
    open: bool,
) -> std::io::Result<bool> {
    let Some(record) = state.read_ok().files.get(depot).cloned() else { return Ok(true) };
    let step = Step {
        depot: depot.to_string(),
        local: local.to_string(),
        record,
        want: Some(rev),
        gone: false,
        had: Some(rev),
        open: open.then(String::new),
        over: None,
        forget: false,
        read_denied: false,
    };
    send_file(stream, deferred, state, asker, &step, true)
}

/// Counts answers that came while a file was being sent.
pub(super) fn take_answers(deferred: &mut Vec<Message>, state: &Arc<RwLock<State>>, asker: &Asker, flight: &mut Flight) {
    deferred.retain(|reply| {
        let done = matches!(reply.func(), Some("dm-TookFile" | "dm-SkippedFile"));
        if done {
            confirm_synced(state, asker.client, flight.sent, reply);
            *flight.pending -= 1;
        }
        !done
    });
}

/// Sends one file. False when its text cannot be told in the client's character
/// set, which ends the command.
fn send_file(
    stream: &mut (impl Read + Write),
    deferred: &mut Vec<Message>,
    state: &Arc<RwLock<State>>,
    asker: &Asker,
    step: &Step,
    clobber: bool,
) -> std::io::Result<bool> {
    let Step { depot, local, record, want, had, over, .. } = step;
    let want = want.unwrap_or(record.head_rev);
    let stored = record.revisions.iter().find(|rev| rev.rev == want).cloned();
    let revision = stored.unwrap_or_else(|| record.head_revision());
    let kind = record.head_type.as_str();
    if !wire_binary_type(kind) && !asker.charset.is_utf8() {
        let fits = check_text_body_encodable(asker.charset, asker.root, &revision.content, &revision.content_id);
        if let Err(error) = fits {
            send_message_line(stream, "822220069", "%message%", &[("message", &error)])?;
            return Ok(false);
        }
    }
    let (size, digest) = stored_size_digest(&revision.content, revision.content_size, &revision.content_digest);
    let perms = filetype_download_perms(kind);
    let perms = if step.open.is_some() { perms.replace("ro", "rw") } else { perms.to_string() };
    let mut open = Message::new();
    open.put("path", local.as_str())
        .put("perms", perms)
        .put("fileType", kind)
        .put("mtime", record.head_mod_time.to_string())
        .put("type", wire_file_type(kind))
        .put("serverSize", size.to_string())
        .put("fileSize", size.to_string())
        .put("digest", digest.as_str())
        .put("handle", "sync")
        .put("func", "client-OpenFile");
    if !clobber {
        let other = over.as_ref().and_then(|(old, rev)| {
            let record = state.read_ok().files.get(old)?.without_content();
            Some((record, old.as_str(), *rev))
        });
        let had = match &other {
            Some((record, old, rev)) => synced_digest(state, asker.root, record, old, *rev, asker.charset),
            None => synced_digest(state, asker.root, record, depot, had.unwrap_or(0), asker.charset),
        };
        open.put("haveDigest", had);
        guard_local_copy(&mut open, asker.prog);
    }
    send_open_file_download(
        stream,
        deferred,
        open,
        "sync",
        asker.root,
        &revision.content,
        &revision.content_id,
        size,
        &digest,
        asker.resume,
        asker.charset,
    )?;
    Ok(true)
}

/// Asks whether the file sent last arrived, and counts on an answer.
pub(super) fn ask_arrived(
    stream: &mut impl Write,
    asker: &Asker,
    (depot, local, rev, over): SentFile,
    flight: &mut Flight,
) -> std::io::Result<()> {
    send(stream, &took_ack(asker.client, &depot, &local, rev, "edit"))?;
    flight.sent.push_back((depot, local, rev, over));
    *flight.pending += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `sync` would do in a workspace at `/w` whose view is now `rules`.
    fn planned(st: &State, rules: &[(&str, &str)]) -> Vec<(String, String, &'static str)> {
        let rule = |(depot, client): &(&str, &str)| ViewRule { depot: depot.to_string(), client: client.to_string() };
        VIEW_CTX.with(|view| {
            *view.borrow_mut() = ViewCtx {
                client: "c".into(),
                root: "/w".into(),
                rules: rules.iter().map(rule).collect(),
                ..Default::default()
            }
        });
        let asker =
            Asker { client: "c", user: "u", cwd: "/w", prog: "", root: "", charset: Charset::Utf8, resume: false };
        let pick = Pick::parse(st, "c", "/w", "").ok().unwrap();
        let steps = plan(
            st,
            &pick,
            &asker,
            false,
            &HashMap::new(),
            &mut None,
            &mut Vec::new(),
            &mut Vec::new(),
        )
        .ok()
        .unwrap();
        let verb = |step: &Step| match step {
            Step { forget: true, .. } => "forget",
            Step { open: Some(_), .. } => "open",
            Step { gone: true, .. } => "delete",
            Step { over: Some(_), .. } => "replace",
            _ => "add",
        };
        let mut all: Vec<_> = steps.iter().map(|step| (step.depot.clone(), step.local.clone(), verb(step))).collect();
        all.sort();
        all
    }

    #[test]
    fn files_follow_a_changed_view() {
        let mut st = default_state();
        for depot in ["//s/a/one", "//s/a/two", "//s/a/open", "//s/b/one", "//s/b/open", "//s/b/new"] {
            let file = FileRecord { head_rev: 1, head_action: "add".into(), ..Default::default() };
            st.files.insert(depot.into(), file);
            if let Some(name) = depot.strip_prefix("//s/a/") {
                st.have.insert(have_key("c", depot), format!("/w/{name}"));
                st.have_rev.insert(have_key("c", depot), 1);
            }
        }
        let open = OpenedFile {
            client: "c".into(),
            depot_file: "//s/a/open".into(),
            local_file: "/w/open".into(),
            action: "edit".into(),
            ..Default::default()
        };
        st.opened.insert(open_key("c", "/w/open"), open);
        let rows = |rows: &[(&str, &str, &'static str)]| -> Vec<_> {
            rows.iter().map(|(depot, local, verb)| (depot.to_string(), local.to_string(), *verb)).collect()
        };

        assert_eq!(planned(&st, &[("//s/a/...", "//c/...")]), rows(&[]));
        // One file takes the place of another, and an open one is not touched.
        let other = rows(&[
            ("//s/a/open", "/w/open", "open"),
            ("//s/a/two", "/w/two", "delete"),
            ("//s/b/new", "/w/new", "add"),
            ("//s/b/one", "/w/one", "replace"),
        ]);
        assert_eq!(planned(&st, &[("//s/b/...", "//c/...")]), other);
        // The same file under another name.
        let moved = rows(&[
            ("//s/a/one", "/w/m/one", "add"),
            ("//s/a/one", "/w/one", "delete"),
            ("//s/a/two", "/w/m/two", "add"),
            ("//s/a/two", "/w/two", "delete"),
        ]);
        assert_eq!(planned(&st, &[("//s/a/...", "//c/m/...")]), moved);
        // Another file is at the old place already: only the note goes.
        st.have.insert(have_key("c", "//s/b/one"), "/w/one".into());
        st.have_rev.insert(have_key("c", "//s/b/one"), 1);
        assert!(planned(&st, &[("//s/b/...", "//c/...")]).contains(&("//s/a/one".into(), "/w/one".into(), "forget")));
    }

    #[test]
    fn wildcard_warnings_and_quiet_open_read_denial() {
        let mut st = default_state();
        st.protects = "super user root * //...\n\
write user u * //...\n\
list user u * -//depot/hidden/...\n\
write user u * //depot/noread/...\n\
=read user u * -//depot/noread/...\n"
            .to_string();
        let record = || FileRecord {
            head_rev: 1,
            head_action: "add".into(),
            ..Default::default()
        };
        for depot in [
            "//depot/hidden/h.txt",
            "//depot/noread/n.txt",
            "//depot/public/p.txt",
        ] {
            st.files.insert(depot.into(), record());
        }
        VIEW_CTX.with(|view| {
            *view.borrow_mut() = ViewCtx {
                client: "c".into(),
                root: "/w".into(),
                rules: vec![ViewRule {
                    depot: "//depot/...".into(),
                    client: "//c/...".into(),
                }],
                ..Default::default()
            }
        });
        let asker = Asker {
            client: "c",
            user: "u",
            cwd: "/w",
            prog: "",
            root: "",
            charset: Charset::Utf8,
            resume: false,
        };
        let plan_for = |st: &State, pattern: &str| {
            let pick = Pick::parse(st, "c", "/w", pattern).ok().unwrap();
            let mut denied = Vec::new();
            let mut hidden = Vec::new();
            let steps = plan(
                st,
                &pick,
                &asker,
                false,
                &HashMap::new(),
                &mut None,
                &mut denied,
                &mut hidden,
            )
            .ok()
            .unwrap();
            (steps, denied, hidden)
        };
        let (_, denied, hidden) = plan_for(&st, "//depot/hidden/...");
        assert!(denied.is_empty());
        assert_eq!(hidden, ["//depot/hidden/..."]);
        let (_, denied, hidden) = plan_for(&st, "//depot/noread/...");
        assert_eq!(denied, ["//depot/noread/..."]);
        assert!(hidden.is_empty());
        let (_, denied, hidden) = plan_for(&st, "//depot/...");
        assert!(denied.is_empty() && hidden.is_empty());

        // A held read-denied file is removed like the reference server's
        // "deleted as" rows; not an operand permission warning.
        let held_depot = "//depot/noread/held.txt";
        st.files.insert(held_depot.into(), record());
        let held_local = "/w/noread/held.txt";
        st.have.insert(have_key("c", held_depot), held_local.into());
        st.have_rev.insert(have_key("c", held_depot), 1);
        let (steps, denied, hidden) = plan_for(&st, held_depot);
        assert!(denied.is_empty() && hidden.is_empty());
        assert_eq!(steps.len(), 1);
        assert!(steps[0].gone && !steps[0].read_denied && steps[0].open.is_none());
        assert_eq!(steps[0].had, Some(1));
        assert_eq!(steps[0].local, held_local);

        // An open file whose read right is denied is refused even under -q.
        let local = "/w/noread/n.txt";
        let open = OpenedFile {
            client: "c".into(),
            depot_file: "//depot/noread/n.txt".into(),
            local_file: local.into(),
            action: "edit".into(),
            ..Default::default()
        };
        st.opened.insert(open_key("c", local), open);
        let (steps, denied, hidden) = plan_for(&st, "//depot/noread/n.txt");
        assert!(denied.is_empty() && hidden.is_empty());
        assert_eq!(steps.len(), 1);
        assert!(steps[0].read_denied && steps[0].gone);
        let state = Arc::new(RwLock::new(st));
        let mut out = Vec::new();
        sync_open_file(&mut out, &state, &asker, &steps[0], false, true).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("318773591")
                && text.contains("is opened for %action% and can't be deleted"),
            "{text}"
        );
    }
}
