//! Workspace forms: saved under the name they carry, and workspaces that take
//! their view from a stream.

use super::pick::Refusal;
use super::*;

const ERROR: &str = "822220069";
const SPEC_ERROR: Refusal = (ERROR, "Error in client specification.", Vec::new());
const USAGE: &str = "Usage: client [ -d -f -i -o -s ] [ -t template | -S stream ] [ clientname ]";

fn no_stream(name: &str) -> Refusal {
    ("838998050", "%type% '%name%' doesn't exist.", vec![("type", "Stream".into()), ("name", name.into())])
}

fn files_opened(client: &str) -> Refusal {
    (ERROR, "Client '%client%' has files opened; use -f to force switch.", vec![("client", client.into())])
}

/// What the stream maps into the workspace, and what it leaves out.
pub(super) fn stream_rules(
    streams: &HashMap<String, StreamRecord>,
    stream: &str,
    client: &str,
) -> (Vec<ViewRule>, Vec<String>) {
    let (mut rules, mut excludes) = (Vec::new(), Vec::new());
    let Some(known) = stored_key(streams, stream) else {
        return (rules, excludes);
    };
    let (stream, record) = (&known, &streams[&known]);
    for line in record.paths.lines() {
        let mut parts = line.split_whitespace();
        let kind = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        let sub = path.trim_matches('.').trim_matches('/');
        let below = |base: String, sub: &str| match sub.is_empty() {
            true => format!("{base}/..."),
            false => format!("{base}/{sub}/..."),
        };
        let home = format!("//{client}");
        match kind {
            "share" => rules.push(ViewRule { depot: below(stream.clone(), sub), client: below(home, sub) }),
            "import" => {
                let source = if path == "..." || path.is_empty() {
                    match record.parent.as_str() {
                        "" | "none" => format!("{stream}/..."),
                        parent => format!("{parent}/..."),
                    }
                } else {
                    path.to_string()
                };
                let sub = if !target.is_empty() {
                    target.trim_matches('.').trim_matches('/').to_string()
                } else if let Some(after) = source.strip_prefix("//") {
                    // The part after the depot name.
                    after
                        .split_once('/')
                        .map(|(_, rest)| rest.trim_end_matches("...").trim_matches('/').to_string())
                        .unwrap_or_default()
                } else {
                    source.trim_matches('.').trim_matches('/').to_string()
                };
                rules.push(ViewRule { depot: source, client: below(home, &sub) });
            }
            "exclude" => excludes.push(below(stream.clone(), sub)),
            _ => {}
        }
    }
    (rules, excludes)
}

/// The form with these lines as its view.
fn with_view(spec: &str, view: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in spec.lines() {
        if !line.starts_with(['\t', ' ']) && !line.trim().is_empty() {
            inside = line.starts_with("View:");
        }
        if !inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    format!("{}\n\nView:\n{view}", out.trim_end())
}

/// The form as it is now: the stream decides the view, if there is one.
pub(super) fn shown(streams: &HashMap<String, StreamRecord>, client: &str, spec: &str) -> String {
    let stream = spec_field(spec, "Stream").unwrap_or_default();
    let (rules, excludes) = stream_rules(streams, &stream, client);
    if rules.is_empty() {
        return spec.to_string();
    }
    let base = stored_key(streams, &stream).unwrap_or(stream);
    let mut view = String::new();
    for rule in &rules {
        view.push_str(&format!("\t{} {}\n", rule.depot, rule.client));
    }
    for depot in &excludes {
        let rest = depot.strip_prefix(&base).unwrap_or("/...");
        view.push_str(&format!("\t-{depot} //{client}{rest}\n"));
    }
    with_view(spec, &view)
}

fn check_name(name: &str) -> Option<Refusal> {
    let text = if name.is_empty() {
        return Some((ERROR, "Missing required field 'Client'.", Vec::new()));
    } else if name.contains(char::is_whitespace) {
        "Wrong number of words for field 'Client'."
    } else if name.contains(['@', '#']) {
        "Revision chars (@, #) not allowed in '%name%'."
    } else if name.contains('*') || name.contains("...") || name.contains("%%") {
        "Wildcards (*, %%%%x, ...) not allowed in '%name%'."
    } else if name.contains('/') {
        "Slashes (/) not allowed in '%name%'."
    } else if name.contains(',') {
        "Commas (,) not allowed in '%name%'."
    } else if name.starts_with('-') {
        "Initial dash character not allowed in '%name%'."
    } else if name.bytes().all(|byte| byte.is_ascii_digit()) {
        "Purely numeric name not allowed - '%name%'."
    } else {
        return None;
    };
    Some((ERROR, text, vec![("name", name.into())]))
}

fn may_change(st: &State, user: &str, spec: &str) -> bool {
    spec_field(spec, "Owner").is_some_and(|owner| owner == user) || is_super_user(st, user)
}

fn denied() -> Refusal {
    ("805705769", "You don't have permission for this operation.", Vec::new())
}

/// Stores a form under the name in it, which is returned.
pub(super) fn save(st: &mut State, user: &str, form: &str) -> Result<String, Vec<Refusal>> {
    let wrong = |why: Refusal| Err(vec![SPEC_ERROR, why]);
    let typed = spec_field(form, "Client").unwrap_or_default();
    if let Some(why) = check_name(&typed) {
        return wrong(why);
    }
    if spec_field(form, "Root").unwrap_or_default().is_empty() {
        return wrong((ERROR, "Missing required field 'Root'.", Vec::new()));
    }
    let name = stored_key(&st.clients, &typed).unwrap_or(typed);
    let stream = spec_field(form, "Stream").unwrap_or_default();
    if !stream.is_empty() && stored_key(&st.streams, &stream).is_none() {
        return wrong(no_stream(&stream));
    }
    if let Some(old) = st.clients.get(&name) {
        if !may_change(st, user, old) {
            return Err(vec![denied()]);
        }
        let before = spec_field(old, "Stream").unwrap_or_default();
        if !names_equal(&before, &stream) && client_has_open_files(st, &name) {
            return Err(vec![files_opened(&name)]);
        }
    }
    let mut spec = form.to_string();
    // Only a super user may hand a workspace to another owner.
    if !is_super_user(st, user) {
        spec = set_spec_field(&spec, "Owner", user);
    }
    let now = fmt_date_time(unix_now());
    spec = insert_spec_field_after(&spec, "Client", "Update", &now);
    spec = insert_spec_field_after(&spec, "Update", "Access", &now);
    let options = spec_field(&spec, "Options").unwrap_or_default();
    if !options.split_whitespace().any(|option| option == "altsync" || option == "noaltsync") {
        let options = match options.as_str() {
            "" => "noallwrite noclobber nocompress unlocked nomodtime normdir noaltsync".to_string(),
            options => format!("{options} noaltsync"),
        };
        spec = set_spec_field(&spec, "Options", &options);
    }
    for (after, field, value) in [("Options", "SubmitOptions", "submitunchanged"), ("SubmitOptions", "LineEnd", "local")] {
        if spec_field(&spec, field).unwrap_or_default().is_empty() {
            spec = insert_spec_field_after(&spec, after, field, value);
        }
    }
    if stream.is_empty() && spec_field(&spec, "View").unwrap_or_default().is_empty() {
        spec = with_view(&spec, &format!("\t//depot/... //{name}/...\n"));
    }
    let spec = shown(&st.streams, &name, &spec);
    st.clients.insert(name.clone(), spec);
    Ok(name)
}

/// What a `client` command names, besides its single letters.
#[derive(Default)]
struct Words {
    name: Option<String>,
    stream: Option<String>,
    template: Option<String>,
}

fn words(args: &[&[u8]]) -> Result<Words, Vec<Refusal>> {
    let mut found = Words::default();
    let mut rest = args.iter().map(|arg| String::from_utf8_lossy(arg).into_owned());
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-S" => found.stream = rest.next(),
            "-t" => found.template = rest.next(),
            flag if flag.starts_with('-') => {}
            _ => found.name = Some(arg),
        }
    }
    if found.stream.is_some() && found.template.is_some() {
        return Err(vec![(ERROR, USAGE, Vec::new())]);
    }
    Ok(found)
}

fn template_of<'a>(st: &'a State, name: &str) -> Result<(String, &'a String), Vec<Refusal>> {
    let unknown = "Client '%name%' unknown - use 'client' command to create it.";
    stored_key(&st.clients, name)
        .and_then(|known| st.clients.get(&known).map(|spec| (known, spec)))
        .ok_or_else(|| vec![(ERROR, unknown, vec![("name", name.to_string())])])
}

/// `client -s`: gives a workspace another stream, or the view of another
/// workspace. Files change with the next sync.
pub(super) fn switch(st: &mut State, user: &str, client: &str, args: &[&[u8]]) -> Result<Refusal, Vec<Refusal>> {
    let words = words(args)?;
    let force = args.contains(&b"-f".as_slice());
    let name = words.name.unwrap_or_else(|| client.to_string());
    let (stream, view) = match (&words.stream, &words.template) {
        (Some(stream), _) => {
            let known = stored_key(&st.streams, stream).ok_or_else(|| vec![no_stream(stream)])?;
            (known, None)
        }
        (None, Some(template)) => {
            let (known, spec) = template_of(st, template)?;
            let view = spec_field(spec, "View").unwrap_or_default();
            let view: String = view.lines().map(|line| format!("\t{line}\n")).collect();
            let view = rewrite_client_view(&format!("View:\n{view}"), &known, &name);
            let view = view.strip_prefix("View:\n").unwrap_or_default().to_string();
            (spec_field(spec, "Stream").unwrap_or_default(), Some(view))
        }
        (None, None) => {
            let usage = "Usage: client -s [ -f ] -t template | -S stream [ clientname ]";
            return Err(vec![(ERROR, usage, Vec::new())]);
        }
    };
    let Some(name) = stored_key(&st.clients, &name) else {
        let text = "Client '%name%' doesn't exist.";
        return Err(vec![(ERROR, text, vec![("name", name)])]);
    };
    let old = st.clients[&name].clone();
    if !may_change(st, user, &old) {
        return Err(vec![denied()]);
    }
    let before = spec_field(&old, "Stream").unwrap_or_default();
    let said = |text| Ok(("301996258", text, vec![("name", name.clone())]));
    if !stream.is_empty() && names_equal(&before, &stream) && words.template.is_none() {
        return said("Client %name% not changed.");
    }
    if before.is_empty() && !stream.is_empty() && !force && words.stream.is_some() {
        let text = "Client '%name%' has a static view that will be overwritten; use -f to force switch.";
        return Err(vec![(ERROR, text, vec![("name", name)])]);
    }
    if !force && client_has_open_files(st, &name) {
        return Err(vec![files_opened(&name)]);
    }
    let mut spec = match (before.is_empty(), stream.is_empty()) {
        (true, true) => old,
        (_, true) => old.lines().filter(|line| !line.starts_with("Stream:")).map(|line| format!("{line}\n")).collect(),
        _ => insert_spec_field_after(&old, "Root", "Stream", &stream),
    };
    if let Some(view) = view {
        spec = with_view(&spec, &view);
    }
    let spec = set_spec_field(&spec, "Update", &fmt_date_time(unix_now()));
    let spec = shown(&st.streams, &name, &spec);
    st.clients.insert(name.clone(), spec);
    said("Client %name% switched.")
}

/// The name `client -o` asks for, and its form if there is one. A form for a new
/// workspace can start from a stream or another workspace; `blank` makes an
/// empty one.
pub(super) fn read(
    st: &State,
    client: &str,
    args: &[&[u8]],
    blank: impl Fn(&str) -> String,
) -> Result<(String, Option<String>), Vec<Refusal>> {
    let words = words(args)?;
    let asked = words.name.unwrap_or_else(|| client.to_string());
    let name = stored_key(&st.clients, &asked).unwrap_or(asked);
    let existing = st.clients.get(&name);
    if existing.is_some() && words.stream.is_some() {
        let text = "Client '%name%' already exists; use a new client or -s without -o to switch to different stream.";
        return Err(vec![(ERROR, text, vec![("name", name)])]);
    }
    let spec = match (existing, words.stream, words.template) {
        (Some(spec), ..) => spec.clone(),
        (None, Some(stream), _) => {
            let known = stored_key(&st.streams, &stream).ok_or_else(|| vec![no_stream(&stream)])?;
            insert_spec_field_after(&blank(&name), "LineEnd", "Stream", &known)
        }
        (None, None, Some(template)) => {
            let (known, spec) = template_of(st, &template)?;
            let new = blank(&name);
            let mut spec = set_spec_field(&rewrite_client_view(spec, &known, &name), "Client", &name);
            for field in ["Owner", "Host", "Root"] {
                spec = set_spec_field(&spec, field, &spec_field(&new, field).unwrap_or_default());
            }
            let kept = |line: &&str| !line.starts_with("Update:") && !line.starts_with("Access:");
            spec.lines().filter(kept).map(|line| format!("{line}\n")).collect()
        }
        (None, None, None) => return Ok((name, None)),
    };
    let spec = shown(&st.streams, &name, &spec);
    Ok((name, Some(spec)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn streams() -> State {
        let mut st = default_state();
        for name in ["//st/main", "//st/dev"] {
            let record = StreamRecord { paths: "share ...\nexclude tmp/...".into(), ..Default::default() };
            st.streams.insert(name.into(), record);
        }
        st
    }

    fn form(name: &str, stream: &str) -> String {
        format!("Client:\t{name}\n\nOwner:\tann\n\nRoot:\t/w\n\nStream:\t{stream}\n\nView:\n\t//depot/... //{name}/...\n")
    }

    fn why(refused: Vec<Refusal>) -> &'static str {
        refused.last().unwrap().1
    }

    #[test]
    fn a_form_is_saved_under_its_own_name() {
        let mut st = streams();
        assert_eq!(save(&mut st, "ann", &form("home", "")).unwrap(), "home");
        assert_eq!(save(&mut st, "ann", &form("other", "//st/dev")).unwrap(), "other");
        assert_eq!(spec_field(&st.clients["home"], "View").unwrap().trim(), "//depot/... //home/...");
        assert_eq!(spec_field(&st.clients["home"], "LineEnd").unwrap(), "local");
        let view = spec_field(&st.clients["other"], "View").unwrap();
        assert!(view.contains("//st/dev/... //other/..."), "{view}");
        assert!(view.contains("-//st/dev/tmp/... //other/tmp/..."), "{view}");
        assert!(!view.contains("//depot"), "{view}");

        for name in ["", "a b", "a@1", "a/b", "a*", "a...", "12", "-x", "a,b"] {
            assert!(save(&mut st, "ann", &form(name, "")).is_err(), "{name}");
        }
        assert!(why(save(&mut st, "ann", "Client: z\n").unwrap_err()).contains("'Root'"));
        assert!(why(save(&mut st, "ann", &form("z", "//st/no")).unwrap_err()).contains("doesn't exist"));
        assert!(why(save(&mut st, "bob", &form("home", "")).unwrap_err()).contains("permission"));
        assert_eq!(st.clients.len(), 2);
    }

    #[test]
    fn a_workspace_changes_its_stream() {
        let mut st = streams();
        save(&mut st, "ann", &form("home", "//st/main")).unwrap();
        save(&mut st, "ann", &form("plain", "")).unwrap();
        let go = |st: &mut State, args: &[&str]| {
            let args: Vec<&[u8]> = args.iter().map(|arg| arg.as_bytes()).collect();
            switch(st, "ann", "home", &args).map(|said| said.1).map_err(why)
        };
        let stream = |st: &State, name: &str| spec_field(&st.clients[name], "Stream").unwrap_or_default();
        assert!(go(&mut st, &["-s"]).unwrap_err().starts_with("Usage"));
        assert!(go(&mut st, &["-s", "-S", "//st/main"]).unwrap().contains("not changed"));
        assert!(go(&mut st, &["-s", "-S", "//st/no"]).unwrap_err().contains("doesn't exist"));

        let open = OpenedFile { client: "home".into(), depot_file: "//st/main/a".into(), ..Default::default() };
        st.opened.insert("a".into(), open);
        assert!(go(&mut st, &["-s", "-S", "//st/dev"]).unwrap_err().contains("opened"));
        assert!(save(&mut st, "ann", &form("home", "//st/dev")).is_err());
        assert_eq!(stream(&st, "home"), "//st/main");
        assert!(go(&mut st, &["-s", "-f", "-S", "//st/dev"]).unwrap().contains("switched"));
        assert_eq!(stream(&st, "home"), "//st/dev");
        assert!(spec_field(&st.clients["home"], "View").unwrap().contains("//st/dev/... //home/..."));

        assert!(go(&mut st, &["-s", "-S", "//st/dev", "plain"]).unwrap_err().contains("static view"));
        assert!(go(&mut st, &["-s", "-t", "home", "plain"]).unwrap().contains("switched"));
        assert_eq!(stream(&st, "plain"), "//st/dev");
    }
}
