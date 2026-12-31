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
    /// What the file is open for.
    open: Option<String>,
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
    denied: &mut Vec<String>,
) -> Result<Vec<Step>, pick::Refusal> {
    let client = asker.client;
    let mine = st.opened.values().filter(|open| open.client == client);
    let opens: HashMap<&str, &str> = mine.map(|open| (open.depot_file.as_str(), open.action.as_str())).collect();
    let (mut steps, mut found, mut held) = (Vec::new(), false, false);
    let files = pick.files(st);
    for (depot, file) in &files {
        if !has_read_access(st, asker.user, depot) {
            denied.push(depot.to_string());
            continue;
        }
        let key = have_key(client, depot);
        let had = coming.get(*depot).copied().unwrap_or_else(|| {
            st.have.contains_key(&key).then(|| st.have_rev.get(&key).copied().unwrap_or(1))
        });
        held |= had.is_some();
        let want = pick.revisions(st, depot, file, false).first().copied();
        found |= want.is_some();
        if want.is_none() && pick.ranged() {
            continue;
        }
        let open = opens.get(depot.as_str()).copied();
        let gone = want.is_none_or(|(_, action, _)| deletes_file(action));
        let nothing_to_do = match gone {
            true => had.is_none() && !(force && want.is_some() && is_foreign(asker.prog)),
            false => had == want.map(|want| want.0) && (!force || open.is_some()),
        };
        if nothing_to_do {
            continue;
        }
        let Some(local) = VIEW_CTX.with(|view| view.borrow().depot_to_local(depot)) else { continue };
        steps.push(Step {
            depot: depot.to_string(),
            local,
            record: file.without_content(),
            want: want.map(|want| want.0),
            gone,
            had,
            open: open.map(str::to_string),
        });
    }
    if steps.is_empty() && denied.is_empty() && !found && (!held || pick.ranged()) {
        let refusal = pick.nothing(st, client, !files.is_empty());
        if !pick.none() || pick.ranged() || refusal.0 == "838998116" {
            return Err(refusal);
        }
    }
    steps.sort_by_key(|step| !(step.gone && step.open.is_none()));
    Ok(steps)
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
        let steps = plan(&state.read_ok(), &pick, asker, force, &coming, &mut denied);
        denied.sort();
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
        if steps.is_empty() && denied.is_empty() && !quiet {
            send_message_line(stream, "554768772", UP_TO_DATE, &[("argc", &typed)])?;
        }
        steps.truncate(left);
        left -= steps.len();
        for step in steps {
            let have = have_key(asker.client, &step.depot);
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
                    (_, verb @ "added as") => ("318773588", verb),
                    (_, verb @ "updating") => ("318773593", verb),
                    (_, verb) => ("318773594", verb),
                };
                let (name, text) = match step.gone {
                    true => ("haveRev", format!("%depotFile%%haveRev% - {verb} %localPath%")),
                    false => ("depotRev", format!("%depotFile%%depotRev% - {verb} %localPath%")),
                };
                let values = [("depotFile", step.depot.as_str()), (name, &shown), ("localPath", &step.local)];
                send_message_line(stream, code, &text, &values)?;
            }
            if preview {
                continue;
            }
            coming.insert(step.depot.clone(), step.want.filter(|_| !step.gone));
            if keep {
                let mut st = state.write_ok();
                match step.want.filter(|_| !step.gone) {
                    Some(rev) => {
                        st.have.insert(have.clone(), step.local);
                        st.have_rev.insert(have, rev);
                    }
                    None => {
                        st.have.remove(&have);
                        st.have_rev.remove(&have);
                    }
                }
                continue;
            }
            match step.gone {
                true => remove_file(stream, state, asker, step, clobber, quiet, flight)?,
                false => {
                    if !send_file(stream, deferred, state, asker, step, clobber, flight)? {
                        return send_release(stream);
                    }
                }
            }
            deferred.retain(|reply| {
                let done = matches!(reply.func(), Some("dm-TookFile" | "dm-SkippedFile"));
                if done {
                    confirm_synced(state, asker.client, flight.sent, reply);
                    *flight.pending -= 1;
                }
                !done
            });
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
    if step.gone || want < had {
        if quiet {
            return Ok(());
        }
        let action = step.open.as_deref().unwrap_or_default();
        let (code, text) = match step.gone {
            true => ("318773591", "%depotFile%%workRev% - is opened for %action% and can't be deleted"),
            false => ("301996381", "%depotFile%%workRev% - is opened at a later revision - not changed"),
        };
        let values = [("depotFile", depot), ("workRev", work.as_str()), ("action", action)];
        return send_message_line(stream, code, text, &values[..if step.gone { 3 } else { 2 }]);
    }
    let mut range = format!("#{want}");
    if !preview {
        let mut st = state.write_ok();
        sync_keeps_opened_file(&mut st, asker.client, &step.local, depot, want, had);
        let have = have_key(asker.client, depot);
        st.have.insert(have.clone(), step.local.clone());
        st.have_rev.insert(have, want);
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
        flight.sent.push_back((depot, local, 0));
        return Ok(());
    }
    let base = had.unwrap_or(0);
    let digest = synced_digest(state, asker.root, &record, &depot, base, asker.charset);
    send_copy_check(stream, "sync", &local, &kind, &digest)?;
    let deleted = |rev: u32, action: &str| rev == base && deletes_file(action);
    let stale = record.revisions.iter().any(|rev| deleted(rev.rev, &rev.action))
        || deleted(record.head_rev, &record.head_action);
    let rev = had.or(want).unwrap_or(1);
    let gone = SyncDelete { depot, rev, digest, kind, force: clobber, stale, asked: false, quiet };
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

/// Sends one file. False when its text cannot be told in the client's character
/// set, which ends the command.
fn send_file(
    stream: &mut (impl Read + Write),
    deferred: &mut Vec<Message>,
    state: &Arc<RwLock<State>>,
    asker: &Asker,
    step: Step,
    clobber: bool,
    flight: &mut Flight,
) -> std::io::Result<bool> {
    let Step { depot, local, record, want, had, .. } = step;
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
    let mut open = Message::new();
    open.put("path", local.as_str())
        .put("perms", filetype_download_perms(kind))
        .put("fileType", kind)
        .put("mtime", record.head_mod_time.to_string())
        .put("type", wire_file_type(kind))
        .put("serverSize", size.to_string())
        .put("fileSize", size.to_string())
        .put("digest", digest.as_str())
        .put("handle", "sync")
        .put("func", "client-OpenFile");
    if !clobber {
        let had = synced_digest(state, asker.root, &record, &depot, had.unwrap_or(0), asker.charset);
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
    send(stream, &took_ack(asker.client, &depot, &local, want, &revision.action))?;
    flight.sent.push_back((depot, local, want));
    *flight.pending += 1;
    Ok(true)
}
