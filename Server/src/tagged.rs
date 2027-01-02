//! Structured answers. A client that sends `tag` (`-ztag`, `-G` and the script
//! libraries) gets named fields in place of lines made for reading.
//!
//! Most answers are translated on their way out by `RULES`: the text messages
//! already carry their values by name. Values that the text does not show come
//! along as names with a leading `+`, which no other client ever sees.

use super::*;
use std::cell::Cell;

thread_local! {
    /// Every command of this connection is answered with fields.
    static ALWAYS: Cell<bool> = const { Cell::new(false) };
    /// The present command is.
    static ON: Cell<bool> = const { Cell::new(false) };
    /// The client wants to know the fields a form can have.
    static FORMS: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn on() -> bool {
    ON.get()
}

/// Whether the request carried a specification definition (marshalled forms
/// and `-G`/`-Mj` replies do, `-ztag` does not).
pub(super) fn forms() -> bool {
    FORMS.get()
}

/// A new connection asks for nothing yet.
pub(super) fn start() {
    ALWAYS.set(false);
    ON.set(false);
    FORMS.set(false);
}

/// Notes what `msg` asks for. Answers to our own questions change nothing.
pub(super) fn heard(msg: &Message) {
    let func = msg.func().unwrap_or("");
    let tag = msg.get(b"tag").is_some();
    if func == "protocol" {
        ALWAYS.set(tag);
        FORMS.set(msg.get(b"specstring").is_some());
    }
    if func == "protocol" || func.starts_with("user-") {
        ON.set(tag || ALWAYS.get());
    }
}

/// By message number: the fields to send, each `name` or `name=source`. A
/// source is the name of a value, `'text`, or one of
/// `@word` the last word of the text,
/// `@local:value` and `@client:value` where the workspace has a depot file,
/// `<value` and `>value` the ends of a revision range (`#<`, `#>` with a mark).
/// No fields at all: the message is not sent.
const RULES: &[(&str, &str)] = &[
    (
        "352327915",
        "depotFile rev=depotRev change action type time=+time fileSize=+fileSize dataSize=+fileSize",
    ),
    ("352327982 352327984", OPENED),
    ("318773495", "depotFile clientFile=@client:depotFile path=lp haveRev syncTime=+syncTime"),
    ("335550828", "depotFile clientFile path=localPath"),
    ("285219025", "dir=dirName"),
    ("335550918", "depotFile rev=depotRev fileSize"),
    ("335550910", "path fileSize fileCount"),
    ("301996240", "key=+key counter=counterName value=counterValue"),
    ("285219942", "key=+key counter=+counter value=counterValue"),
    ("285220467", "key=counterName value=+value"),
    (
        "352327945",
        "toFile fromFile startToRev=#<toRev endToRev=#>toRev startFromRev=#<fromRev endFromRev=#>fromRev how change=+change",
    ),
    ("335550683", "depotFile clientFile=localPath rev=depotRev type=+type"),
    ("369105118", "status=@word depotFile rev=depotRev type depotFile2 rev2=depotRev2 type2"),
    (
        "301996253",
        "status=+status depotFile2=depotFile rev2=depotRev type2=+type2",
    ),
    (
        "301996252",
        "status=+status depotFile rev=depotRev type=+type",
    ),
    ("318773544", "depotFile clientFile=@local:depotFile workRev action type=+type"),
    ("335551148", "depotFile clientFile=@local:depotFile localFile=localfile workRev action type=+type"),
    (
        "318773563 318773564 318773565",
        "depotFile clientFile=@local:depotFile haveRev oldAction=action action=@word",
    ),
    ("352328002 352328003", "depotFile workRev type change"),
    ("352327886", "change time=+time user client desc=+desc"),
    ("285219940", "counter=counterName value='"),
    ("285219092 285219096", "depotFile"),
    (
        "335550951",
        "clientFile=@client:toFile depotFile=toFile path=@local:toFile action='move/add fromFile",
    ),
    ("318773588 318773589 318773593 318773594", SYNCED),
    ("352327942 402659755", TAKEN),
    (
        "402659752",
        "depotFile clientFile=@local:depotFile workRev action fromFile startFromRev=<fromRev endFromRev=>fromRev",
    ),
    ("352393926", ""),
    (
        "318773573 318773575",
        "clientFile=localPath fromFile startFromRev=<fromRev endFromRev=>fromRev resolveType=+resolveType resolveFlag=+resolveFlag contentResolveType=+contentResolveType",
    ),
    ("318774401", "toFile how fromFile"),
    ("285219968 285220241 285220252", ""),
    ("285219965", "change=+change locked=unlockedCount"),
    ("318773583", "change=+change depotFile rev=depotRev action"),
    ("301996368", "refreshFile=depotFile refreshRev=depotRev"),
    ("285219966", "submittedChange=change"),
    ("318773759", "depotFile=+depotFile rev=+rev action=+action"),
    ("285219268", "permMax=perm"),
    (
        "369105336",
        "isgroup=@flag:+isgroup unmap=@flag:+unmap line=+line perm user host=ipaddr depotFile=+path",
    ),
    ("301996304 301996305 301996307", "depotFile rev=haveRev action=@word"),
    ("318773484", "job change status action='fixed"),
    ("301996270", "job change action='unfixed"),
    ("369105135", "Job=job Change=change Date=+time User=user Client=client Status=status"),
    (
        "385882474",
        "depotFile rev=depotRev action change type digest fileSize expectedDigest expectedFileSize status",
    ),
    ("335550793", "change user email name=fullName"),
    (
        "335550995",
        "depotFile rev=depotRev type=+type matchedLine=linecontent matchBegin0=+matchBegin0 matchEnd0=+matchEnd0",
    ),
    (
        "369105429",
        "depotFile rev=depotRev line=linenumber type=+type matchedLine=linecontent matchBegin0=+matchBegin0 matchEnd0=+matchEnd0",
    ),
    ("301996564", "depotFile rev=depotRev"),
    ("419436950", "id status=runstate user time=elapsed command=function args"),
    ("318774598", "User=user TicketExpiration=+expires"),
];

const OPENED: &str = "depotFile clientFile=+clientFile movedFile=+movedFile rev=workRev haveRev=+haveRev \
    action change type user=+user client=+client ourLock=+ourLock";
const SYNCED: &str = "depotFile clientFile=localPath rev=depotRev rev=haveRev action=+action \
    fileSize=+fileSize totalFileSize=+totalFileSize totalFileCount=+totalFileCount change=+change";
const TAKEN: &str = "depotFile clientFile=@local:depotFile workRev action otherAction='sync fromFile \
    startFromRev=<fromRev endFromRev=>fromRev";

/// The ends of `#2,#5` as they are counted here: after 1, up to 5.
pub(super) fn ends(range: &str) -> (String, String) {
    let mut revs = range.split(',').map(|rev| rev.trim_start_matches('#'));
    let first = revs.next().unwrap_or_default();
    let last = revs.next().unwrap_or(first);
    let before = first.parse::<u32>().unwrap_or(1).saturating_sub(1);
    (if before == 0 { "none".to_string() } else { before.to_string() }, last.to_string())
}

/// Numbers come without the words and marks around them.
fn plain(name: &str, value: &str) -> String {
    let number = ["rev", "refreshRev", "rev2", "haveRev", "workRev", "change", "Change", "submittedChange"].contains(&name);
    let value = value.strip_prefix('#').filter(|_| number).unwrap_or(value);
    match value.split_once(' ') {
        Some(("change" | "Change", rest)) if number => rest.to_string(),
        Some((first, "change")) if number => first.to_string(),
        _ => value.to_string(),
    }
}

/// What goes out in place of `msg`: `None` for the message itself, an empty one
/// for nothing.
pub(super) fn instead(msg: &Message) -> Option<Message> {
    match msg.func() {
        Some("client-InputData") if FORMS.get() => {
            let kind = msg.get_str("confirm")?.strip_prefix("dm-Update")?.strip_suffix("Spec")?;
            let mut m = Message::new();
            m.put("specdef", definition(&kind.to_lowercase())?);
            m.fields.extend(msg.fields.iter().cloned());
            Some(m)
        }
        Some("client-OutputData") if on() => {
            let form = msg.get_str("data")?;
            let kind = kind_of(form)?;
            let mut m = Message::new();
            if let Some(definition) = definition(&kind).filter(|_| FORMS.get()) {
                m.put("specdef", definition);
            }
            let mut parsed = fields(form);
            let defaults: &[(&str, &str)] = match kind.as_str() {
                "client" => &[("Type", "writeable"), ("Backup", "enable")],
                "user" => &[("Type", "standard"), ("AuthMethod", "perforce")],
                _ => &[],
            };
            for (name, fallback) in defaults {
                let value = parsed
                    .iter()
                    .find(|(field, _)| field == name)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_else(|| (*fallback).to_string());
                parsed.retain(|(field, _)| field != name);
                parsed.push(((*name).to_string(), value));
            }
            for (name, value) in parsed {
                m.put(name, value);
            }
            m.put("specFormatted", "").put("func", "client-FstatInfo");
            Some(m)
        }
        Some("client-Message") if on() => translate(msg),
        _ => None,
    }
}

fn translate(msg: &Message) -> Option<Message> {
    let code = msg.get_str("code0")?;
    let (_, rule) = RULES.iter().find(|(codes, _)| codes.split(' ').any(|known| known == code))?;
    let mut m = Message::new();
    if rule.is_empty() {
        return Some(m);
    }
    for (at, field) in rule.split_whitespace().enumerate() {
        let (name, source) = field.split_once('=').unwrap_or((field, field));
        let value = value(msg, source).filter(|value| !value.is_empty() || source == "'" || source.starts_with("@flag:"));
        match value {
            Some(value) => {
                m.put(name, plain(name, &value));
            }
            // Some numbers are also used for sentences of another kind.
            None if at == 0 && !source.starts_with(['+', '@']) => return None,
            None => {}
        }
    }
    if m.fields.is_empty() {
        return None;
    }
    m.put("func", "client-FstatInfo");
    Some(m)
}

fn value(msg: &Message, source: &str) -> Option<String> {
    let place = |name: &str, find: fn(&ViewCtx, &str) -> Option<String>| {
        let depot = msg.get_str(name)?;
        VIEW_CTX.with(|view| find(&view.borrow(), depot))
    };
    if let Some(text) = source.strip_prefix('\'') {
        return Some(text.to_string());
    }
    if let Some(name) = source.strip_prefix("@flag:") {
        return msg.get_str(name).filter(|set| !set.is_empty()).map(|_| String::new());
    }
    if source == "@word" {
        return msg.get_str("fmt0")?.split_whitespace().last().map(str::to_string);
    }
    if let Some(name) = source.strip_prefix("@local:") {
        return place(name, |view, depot| view.depot_to_local(depot));
    }
    if let Some(name) = source.strip_prefix("@client:") {
        return place(name, |view, depot| view.depot_to_client(depot));
    }
    let (mark, range) = source.strip_prefix('#').map_or(("", source), |range| ("#", range));
    if let Some(name) = range.strip_prefix(['<', '>']) {
        let (before, last) = ends(msg.get_str(name)?);
        return Some(format!("{mark}{}", if range.starts_with('<') { before } else { last }));
    }
    msg.get(source.as_bytes()).map(|value| String::from_utf8_lossy(value).into_owned())
}

/// Sends one record.
pub(super) fn record(stream: &mut impl Write, fields: &[(&str, &str)]) -> std::io::Result<()> {
    let mut m = Message::new();
    for (name, value) in fields {
        m.put(*name, *value);
    }
    m.put("func", "client-FstatInfo");
    send(stream, &m)
}

/// Fields that `spec_fields` has no table for.
fn table(kind: &str) -> &'static str {
    match kind {
        "change" => {
            "201 Change word 10 key\n202 Date date 20 always\n203 Client word 32 always\n204 User word 32 always\n\
             205 Status word 10 always\n206 Description text 128 required\n211 Type select 10 optional\n\
             207 JobStatus select 10 optional\n208 Jobs wlist 32 optional\n210 Files llist 64 optional\n"
        }
        "trigger" | "triggers" => "551 Triggers wlist 64 empty\n",
        "typemap" => "601 TypeMap wlist 64 empty\n",
        "protections" => spec_fields("protect"),
        _ => spec_fields(kind),
    }
}

/// How the client may turn the fields of a form into text and back.
fn definition(kind: &str) -> Option<String> {
    let mut out = String::new();
    for (row, at) in table(kind).lines().zip(1..) {
        let words: Vec<&str> = row.split_whitespace().collect();
        let [code, name, form, length, needs] = words[..] else { continue };
        let needs = match needs {
            "key" => "rq;ro;",
            "required" => "rq;",
            "always" => "ro;",
            _ => "",
        };
        let form = match form {
            "word" => String::new(),
            // ponytail: rows of several words go through as whole lines, so the
            // server alone decides where the words end.
            "wlist" => "type:llist;".to_string(),
            form => format!("type:{form};"),
        };
        out.push_str(&format!("{name};code:{code};{form}{needs}seq:{at};len:{length};;"));
    }
    (!out.is_empty()).then_some(out)
}

fn kind_of(form: &str) -> Option<String> {
    if form.starts_with("# ForceCraft file type mapping") {
        return Some("typemap".to_string());
    }
    Some(form.strip_prefix("# A ForceCraft ")?.split(' ').next()?.to_lowercase())
}

/// The fields of a form, lists with a number per line.
fn fields(form: &str) -> Vec<(String, String)> {
    let table = table(&kind_of(form).unwrap_or_default());
    let listed = |name: &str| {
        let mut rows = table.lines().map(|row| row.split_whitespace().skip(1).take(2).collect::<Vec<_>>());
        rows.any(|row| row.first() == Some(&name) && row.get(1).is_some_and(|form| form.ends_with("list")))
    };
    let mut found: Vec<(String, Vec<String>)> = Vec::new();
    for line in form.lines().filter(|line| !line.starts_with('#')) {
        match line.split_once(':').filter(|_| !line.starts_with([' ', '\t'])) {
            Some((name, value)) => {
                let value = value.trim();
                found.push((name.to_string(), Vec::from_iter((!value.is_empty()).then(|| value.to_string()))));
            }
            None => {
                if let Some((_, lines)) = found.last_mut() {
                    let line = line.strip_prefix('\t').unwrap_or(line.trim_start());
                    lines.push(line.to_string());
                }
            }
        }
    }
    let mut out = Vec::new();
    for (name, mut lines) in found {
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        if listed(&name) {
            let lines = lines.iter().map(|line| line.split("\t#").next().unwrap_or("").trim());
            let lines = lines.filter(|line| !line.is_empty()).enumerate();
            out.extend(lines.map(|(at, line)| (format!("{name}{at}"), line.to_string())));
        } else if table.contains(&format!(" {name} text ")) {
            out.push((name, if lines.is_empty() { String::new() } else { lines.join("\n") + "\n" }));
        } else {
            let value = lines.join("\n");
            if value.is_empty() && matches!(name.as_str(), "Date" | "Update" | "Access") {
                continue;
            }
            out.push((name, value));
        }
    }
    out
}

/// The folder that holds all of `files`: `/*` when none is in a folder below.
fn folder(files: &[String]) -> Option<String> {
    let parent = |file: &str| file.rsplit_once('/').map_or(String::new(), |(folder, _)| folder.to_string());
    let mut common = parent(files.first()?);
    let mut deep = false;
    for file in files {
        while !file.strip_prefix(common.as_str()).is_some_and(|rest| rest.starts_with('/')) {
            common = parent(&common);
            deep = true;
            if common.len() < 2 {
                return Some("//...".to_string());
            }
        }
        deep |= parent(file) != common;
    }
    Some(format!("{common}/{}", if deep { "..." } else { "*" }))
}

/// Who, when and why, for `changes` and `describe`. `describe` has the time
/// after the client.
pub(super) fn change(st: &State, user: &str, change: &ChangeRecord, text: &str, first: bool) -> Vec<(String, String)> {
    let submitted = matches!(change.status.as_str(), "" | "submitted");
    let seen: Vec<String> = change.files.iter().filter(|file| has_list_access(st, user, file)).cloned().collect();
    let mut out = vec![("change", change.number.to_string())];
    let time = ("time", change.time.to_string());
    if first {
        out.push(time.clone());
    }
    out.extend([("user", change.user.clone()), ("client", change.client.clone())]);
    if !first {
        out.extend([time, ("desc", text.to_string())]);
    }
    out.push(("status", if submitted { "submitted" } else { "pending" }.to_string()));
    out.push(("changeType", "public".to_string()));
    if !submitted && !change.shelved.is_empty() {
        out.push(("shelved", String::new()));
    }
    if let Some(folder) = folder(&seen).filter(|_| submitted) {
        out.push(("path", folder));
    }
    if first {
        out.push(("desc", text.to_string()));
    }
    out.into_iter().map(|(name, value)| (name.to_string(), value)).collect()
}

pub(super) fn whole(stream: &mut impl Write, fields: Vec<(String, String)>) -> std::io::Result<()> {
    let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    record(stream, &fields)
}

/// `describe`: one record with a number after the names that belong to a file.
pub(super) fn describe(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    root: &str,
    user: &str,
    rec: &ChangeRecord,
    shelf: bool,
    use_store: bool,
) -> std::io::Result<()> {
    let mut files = rec.files.clone();
    files.sort();
    let stored = records_for_paths(state, root, &files, use_store);
    let mut out;
    {
        let st = state.read_ok();
        out = change(&st, user, rec, &rec.description, false);
        let mut rows: Vec<(String, String, String, u32, u64, String)> = Vec::new();
        if shelf {
            for file in &rec.shelved {
                let (size, digest) = stored_size_digest(&file.content, file.content_size, &file.content_digest);
                let head = st.files.get(&file.depot_file);
                let kind = match file.file_type.is_empty() {
                    true => head.map_or("text", |head| head.head_type.as_str()).to_string(),
                    false => file.file_type.clone(),
                };
                let rev = if file.base_rev > 0 { file.base_rev } else { head.map_or(1, |head| head.head_rev) };
                rows.push((file.depot_file.clone(), file.action.clone(), kind, rev, size, digest));
            }
            rows.sort();
        } else {
            for depot in &files {
                let Some(file) = stored.get(depot) else { continue };
                let Some(rev) = file.revisions.iter().find(|rev| rev.change == rec.number) else { continue };
                let (size, digest) = stored_size_digest(&rev.content, rev.content_size, &rev.content_digest);
                rows.push((depot.clone(), rev.action.clone(), file.head_type.clone(), rev.rev, size, digest));
            }
        }
        rows.retain(|row| has_list_access(&st, user, &row.0));
        for (at, (depot, action, kind, rev, size, digest)) in rows.into_iter().enumerate() {
            let gone = deletes_file(&action);
            out.push((format!("depotFile{at}"), depot));
            out.push((format!("action{at}"), action));
            out.push((format!("type{at}"), kind));
            out.push((format!("rev{at}"), rev.to_string()));
            if !gone {
                out.push((format!("fileSize{at}"), size.to_string()));
                out.push((format!("digest{at}"), digest));
            }
        }
        for (at, job) in jobs::of_change(&st, rec.number).into_iter().enumerate() {
            let status = st.jobs.get(&job).map(|job| job.status.clone()).unwrap_or_default();
            out.push((format!("job{at}"), job));
            out.push((format!("jobstat{at}"), status));
        }
    }
    whole(stream, out)
}

/// `filelog`: one record for each file section.
pub(super) fn history(
    stream: &mut impl Write,
    state: &Arc<RwLock<State>>,
    depot: &str,
    head_type: &str,
    revisions: &[Revision],
    credits: &[Vec<integrate::Credit>],
    text: impl Fn(&str) -> String,
) -> std::io::Result<()> {
    let mut out = vec![("depotFile".to_string(), depot.to_string())];
    {
        let st = state.read_ok();
        for (at, rev) in revisions.iter().enumerate() {
            let mut put = |name: &str, value: String| out.push((format!("{name}{at}"), value));
            put("rev", rev.rev.to_string());
            put("change", rev.change.to_string());
            put("action", rev.action.clone());
            put("type", head_type.to_string());
            put("time", rev.time.to_string());
            let change = st.changes.get(&rev.change);
            put("user", change.map(|change| change.user.clone()).unwrap_or_default());
            put("client", change.map(|change| change.client.clone()).unwrap_or_default());
            if !deletes_file(&rev.action) {
                let (size, digest) = stored_size_digest(&rev.content, rev.content_size, &rev.content_digest);
                put("fileSize", size.to_string());
                put("digest", digest);
            }
            put("desc", change.map(|change| text(&change.description)).unwrap_or_default());
            for (nth, credit) in credits.get(at).into_iter().flatten().enumerate() {
                let (before, last) = ends(&integrate::span(credit.file_start, credit.file_end));
                out.push((format!("how{at},{nth}"), credit.text()));
                out.push((format!("file{at},{nth}"), credit.file.clone()));
                out.push((format!("srev{at},{nth}"), format!("#{before}")));
                out.push((format!("erev{at},{nth}"), format!("#{last}")));
            }
        }
    }
    whole(stream, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(msg: &Message) -> String {
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        msg.fields.iter().map(|(name, value)| format!("{}={}", text(name), text(value))).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn forms_become_fields() {
        let form = "# A ForceCraft Change Specification.\n#\n#  Change: x\n\nChange:\tnew\n\nDescription:\n\tone\n\n\ttwo: 2\n\n\
                    Jobs:\n\nFiles:\n\t//depot/a b\t# edit\n\t//depot/c\t# add\n";
        let want = [("Change", "new"), ("Description", "one\n\ntwo: 2\n"), ("Files0", "//depot/a b"), ("Files1", "//depot/c")];
        let want = want.map(|(name, value)| (name.to_string(), value.to_string()));
        assert_eq!(fields(form), want);
        let label = definition("label").unwrap();
        assert!(label.starts_with("Label;code:301;rq;ro;seq:1;len:32;;Update;code:302;type:date;ro;"), "{label}");
        assert_eq!(definition("nothing"), None);
    }

    #[test]
    fn messages_become_records() {
        start();
        let line = |code: &str, text: &str, values: &[(&str, &str)]| {
            let mut m = Message::new();
            m.put("code0", code).put("fmt0", text);
            for (name, value) in values {
                m.put(*name, *value);
            }
            m.put("func", "client-Message");
            m
        };
        let file = line(
            "352327915",
            "%depotFile%%depotRev%",
            &[("depotFile", "//depot/a"), ("depotRev", "#3"), ("change", "change 7"), ("+time", "9")],
        );
        assert!(instead(&file).is_none(), "nobody asked");
        let mut asks = Message::new();
        asks.put("tag", "").put("func", "user-files");
        heard(&asks);
        assert_eq!(
            shown(&instead(&file).unwrap()),
            "depotFile=//depot/a|rev=3|change=7|time=9|func=client-FstatInfo"
        );
        // A number that is also used for another sentence, and an error.
        assert!(instead(&line("318773565", "%line%", &[("line", "x")])).is_none());
        assert!(instead(&line("554768759", "[%argc% - no|No] such file(s).", &[("argc", "x")])).is_none());
        assert!(instead(&line("285219968", "Submitting", &[("change", "1")])).unwrap().fields.is_empty());
        // The next command does not ask, unless the connection did.
        let mut next = Message::new();
        next.put("func", "user-files");
        heard(&next);
        assert!(!on());
        let mut always = Message::new();
        always.put("tag", "").put("func", "protocol");
        heard(&always);
        heard(&next);
        assert!(on());
        start();
        assert_eq!(ends("#2,#5"), ("1".to_string(), "5".to_string()));
        assert_eq!(ends("#1"), ("none".to_string(), "1".to_string()));
        let files = |names: &[&str]| folder(&names.iter().map(|name| name.to_string()).collect::<Vec<_>>());
        assert_eq!(files(&["//depot/a/x", "//depot/a/y"]).unwrap(), "//depot/a/*");
        assert_eq!(files(&["//depot/a/x", "//depot/ab/y"]).unwrap(), "//depot/...");
        assert_eq!(files(&["//depot/x", "//depot/ab/y"]).unwrap(), "//depot/...");
        assert_eq!(files(&["//depot/x", "//other/y"]).unwrap(), "//...");
        assert_eq!(files(&[]), None);
    }
}
