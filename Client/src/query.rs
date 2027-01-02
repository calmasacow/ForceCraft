//! Bounded, read-only list queries for desktop views.

use crate::net::{self, CancelToken, ProxyConfig};
use crate::output::{Format, OutputOptions};
use crate::session::{Config, Outcome, RunFailure, Session};
use crate::ui::Ui;
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::BTreeMap;

const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_WORKSPACES: usize = 200;
/// Open files kept of one workspace.
pub const MAX_OPEN: usize = 5_000;
pub const MAX_CHANGES: usize = 200;
/// Folders kept of one level.
pub const MAX_FOLDERS: usize = 5_000;
const LOGIN_FIRST: &str = "the server asked for a password; run `fcc login`, then try again";
/// The same bound the server puts on a workspace name.
const MAX_NAME: usize = 256;

#[derive(Debug, Default)]
pub struct Summary {
    /// The server had more to send than the caller keeps.
    pub truncated: bool,
    /// First warning or error the server reported.
    pub notice: Option<String>,
}

struct Sink<'a> {
    summary: Summary,
    /// Every record has one of these fields, `|` between them; others are not rows.
    key: &'a str,
    row: &'a mut dyn FnMut(&Value),
    rows: usize,
    max: usize,
    bytes: usize,
    cancel: CancelToken,
}

impl Sink<'_> {
    fn notice(&mut self, text: &str) {
        self.summary.notice.get_or_insert_with(|| display(text));
    }
}

impl Ui for Sink<'_> {
    fn line(&mut self, text: &str, error: bool) {
        if error {
            self.notice(text);
        }
    }

    fn text(&mut self, data: &[u8]) {
        let Ok(record) = serde_json::from_slice::<Value>(data) else {
            return;
        };
        if self.key.split('|').all(|key| record[key].is_null()) || self.summary.truncated {
            return;
        }
        self.bytes += data.len();
        if self.rows == self.max || self.bytes > MAX_BYTES {
            self.summary.truncated = true;
            // A server that ignores `-m` must not keep the worker busy.
            self.cancel.cancel();
            return;
        }
        self.rows += 1;
        (self.row)(&record);
    }

    fn error_text(&mut self, data: &[u8]) {
        let record: Value = serde_json::from_slice(data).unwrap_or_default();
        if let Some(text) = record["error"].as_str().or(record["warning"].as_str()) {
            self.notice(text);
        }
    }

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, _prompt: &str) -> Result<String, String> {
        Err(LOGIN_FIRST.into())
    }
}

/// The first line of the description in `record`, without the quotes around it.
pub fn description(record: &Value) -> String {
    let text = record["description"].as_str().unwrap_or_default().trim();
    let text = text.strip_prefix('\'').unwrap_or(text);
    let text = text.strip_suffix('\'').unwrap_or(text);
    let first = text.lines().find(|line| !line.trim().is_empty());
    display(first.unwrap_or_default().trim())
}

/// Server text is shown on single lines; make control characters visible.
pub fn display(text: &str) -> String {
    text.trim_end().replace(char::is_control, "\u{fffd}")
}

/// Runs `func args…` and hands each record holding `key` to `row`, at most `max`
/// of them. Where the command has `-m`, ask for one more than `max`: that tells a
/// full answer apart from a cut one. Give it a read-only config, see
/// [`crate::connection::ResolvedConnection::into_read_only_config_with_proxy`].
///
/// Blocks on the network. Routes through `proxy` when configured, with no
/// direct fallback. A cancelled query returns [`net::CANCELLED`]. `cancel` is
/// also cancelled when the server sends more than `max` rows.
#[allow(clippy::too_many_arguments)]
pub fn records(
    cfg: &Config,
    func: &str,
    args: &[&str],
    key: &str,
    max: usize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
    row: &mut dyn FnMut(&Value),
) -> Result<Summary, String> {
    let mut sink = Sink {
        summary: Summary::default(),
        key,
        row,
        rows: 0,
        max,
        bytes: 0,
        cancel: cancel.clone(),
    };
    let all: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let result =
        Session::open_with_proxy_and_cancel_report(cfg, &mut sink, Some(cancel.clone()), proxy)
            .and_then(|session| {
                session
                    .with_output(OutputOptions {
                        format: Format::Json,
                        legacy: true,
                        ..Default::default()
                    })
                    .run_cancellable(func, &all)
            });
    let summary = sink.summary;
    if summary.truncated {
        return Ok(summary);
    }
    finish(result, cancel, summary.notice.as_deref())?;
    Ok(summary)
}

fn finish(
    result: Result<Outcome, RunFailure>,
    cancel: &CancelToken,
    notice: Option<&str>,
) -> Result<(), String> {
    match result {
        Ok(_) if cancel.is_cancelled() => Err(net::cancelled_message()),
        Ok(outcome) if outcome.error => {
            Err(notice.unwrap_or("the server refused the request").into())
        }
        Ok(_) => Ok(()),
        Err(RunFailure::Cancelled(_)) => Err(net::cancelled_message()),
        Err(RunFailure::Transport(error)) => Err(error),
    }
}

/// The start of one file.
#[derive(Debug, Default)]
pub struct Body {
    pub bytes: Vec<u8>,
    /// The file is longer than the caller keeps.
    pub truncated: bool,
}

struct BodySink {
    body: Body,
    notice: Option<String>,
    max: usize,
    cancel: CancelToken,
}

impl Ui for BodySink {
    fn line(&mut self, text: &str, error: bool) {
        if error {
            self.notice.get_or_insert_with(|| display(text));
        }
    }

    fn text(&mut self, data: &[u8]) {
        let room = self.max - self.body.bytes.len();
        self.body.bytes.extend(&data[..data.len().min(room)]);
        if data.len() > room {
            self.body.truncated = true;
            // The rest is not wanted, however long it is.
            self.cancel.cancel();
        }
    }

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, _prompt: &str) -> Result<String, String> {
        Err(LOGIN_FIRST.into())
    }
}

/// The content of `spec`, a depot path with its revision such as
/// `//depot/a.txt#3`, up to `max` bytes. Give it a read-only config.
///
/// Blocks on the network, with the same rules as [`records`]. `cancel` is also
/// cancelled when the file is longer than `max`.
pub fn file(
    cfg: &Config,
    spec: &str,
    max: usize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Body, String> {
    text(cfg, "user-print", &["-q", spec], max, cancel, proxy)
}

/// The lines of `spec`, as in [`file`], each behind the changelist that brought
/// it, with its user and date. Lines are followed to where they came from.
pub fn authors(
    cfg: &Config,
    spec: &str,
    max: usize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Body, String> {
    let args = ["-q", "-i", "-u", spec];
    let mut body = text(cfg, "user-annotate", &args, max, cancel, proxy)?;
    body.bytes = in_columns(&String::from_utf8_lossy(&body.bytes)).into();
    Ok(body)
}

/// Lines up `change: user date text`.
fn in_columns(text: &str) -> String {
    let split = |line: &str| {
        let (change, rest) = line.split_once(": ")?;
        let (user, rest) = rest.split_once(' ')?;
        let (date, text) = rest.split_once(' ').unwrap_or((rest, ""));
        Some([change, user, date, text].map(String::from))
    };
    let rows: Vec<_> = text.lines().map(|line| split(line).ok_or(line)).collect();
    let widest = |ix: usize| {
        let cells = rows.iter().flatten().map(|row| row[ix].chars().count());
        cells.max().unwrap_or(0)
    };
    let (a, b) = (widest(0), widest(1));
    let shown = rows.iter().map(|row| match row {
        Ok([change, user, date, text]) => format!("{change:>a$}  {user:<b$}  {date}  {text}\n"),
        Err(line) => format!("{line}\n"),
    });
    shown.collect()
}

fn text(
    cfg: &Config,
    func: &str,
    args: &[&str],
    max: usize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Body, String> {
    let mut sink = BodySink {
        body: Body::default(),
        notice: None,
        max,
        cancel: cancel.clone(),
    };
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let result =
        Session::open_with_proxy_and_cancel_report(cfg, &mut sink, Some(cancel.clone()), proxy)
            .and_then(|session| session.run_cancellable(func, &args));
    if sink.body.truncated {
        return Ok(sink.body);
    }
    finish(result, cancel, sink.notice.as_deref())?;
    // A refusal sent as a plain warning must not look like an empty file.
    match sink.notice {
        Some(notice) => Err(notice),
        None => Ok(sink.body),
    }
}

/// Longest file that is compared.
pub const MAX_COMPARE: usize = 1024 * 1024;

/// What changed from `old` to `new`, both as in [`file`], in unified form without
/// file names. `None` stands for a file that is not there. Give it a read-only
/// config.
pub fn differences(
    cfg: &Config,
    old: Option<&str>,
    new: Option<&str>,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    let read = |spec: Option<&str>| match spec {
        Some(spec) => file(cfg, spec, MAX_COMPARE, cancel, proxy),
        None => Ok(Body::default()),
    };
    let old = read(old)?;
    // Reading less than all of it has cancelled the token.
    if old.truncated {
        return Err(TOO_LONG.into());
    }
    compare(&old, &read(new)?)
}

const TOO_LONG: &str = "Only files up to 1 MiB are compared here; use fcc diff or fcc diff2";

/// Line ends do not count: a workspace may keep them in another form.
pub(crate) fn compare(old: &Body, new: &Body) -> Result<String, String> {
    if old.truncated || new.truncated {
        return Err(TOO_LONG.into());
    }
    let text = |body: &Body| match std::str::from_utf8(&body.bytes) {
        Ok(text) if !text.contains('\0') => Ok(text.replace("\r\n", "\n")),
        _ => Err("This file is not text, so it cannot be compared here"),
    };
    Ok(crate::linediff::diff_text(&text(old)?, &text(new)?, true))
}

/// Names of the workspaces `cfg.user` owns, at most [`MAX_WORKSPACES`].
pub fn workspaces(
    cfg: &Config,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<(Vec<String>, Summary), String> {
    let mut names = Vec::new();
    let summary = records(
        cfg,
        "user-clients",
        &["-m", &(MAX_WORKSPACES + 1).to_string(), "-u", &cfg.user],
        "domainName",
        MAX_WORKSPACES,
        cancel,
        proxy,
        &mut |record| {
            // A name is used as an identity later: skip what cannot be one
            // instead of showing an altered spelling.
            let name = record["domainName"].as_str().unwrap_or_default();
            if !name.is_empty() && name.len() <= MAX_NAME && !name.contains(char::is_control) {
                names.push(name.to_string());
            }
        },
    )?;
    Ok((names, summary))
}

/// One submitted revision of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Revision {
    /// Another than asked for if the file was moved.
    pub path: String,
    /// Such as `#3`.
    pub rev: String,
    pub action: String,
    /// Such as `change 12`.
    pub change: String,
    pub date: String,
    pub user: String,
    pub workspace: String,
    pub description: String,
}

/// The revisions of `path`, one depot path without wildcards, the newest first
/// and at most `max`. The file type is left out: the server gives that of the
/// newest revision for all of them.
pub fn history(
    cfg: &Config,
    path: &str,
    max: usize,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<(Vec<Revision>, Summary), String> {
    let mut revisions = Vec::new();
    let (mut name, mut over) = (display(path), false);
    // The name of a file comes before its revisions, so twice as many at most.
    let mut summary = records(
        cfg,
        "user-filelog",
        &["-m", &(max + 1).to_string(), path],
        "depotRev|depotFile",
        2 * max + 2,
        cancel,
        proxy,
        &mut |record| {
            let field = |name: &str| display(record[name].as_str().unwrap_or_default());
            if record["depotRev"].is_null() {
                return name = field("depotFile");
            }
            over |= revisions.len() == max;
            if over {
                return;
            }
            revisions.push(Revision {
                path: name.clone(),
                rev: field("depotRev"),
                action: field("action"),
                change: field("change"),
                date: field("date"),
                user: field("user"),
                workspace: field("client"),
                description: description(record),
            });
        },
    )?;
    summary.truncated |= over;
    Ok((revisions, summary))
}

/// One file open in the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenFile {
    pub path: String,
    pub rev: String,
    pub action: String,
    pub filetype: String,
    /// Someone submitted it meanwhile, and both versions have to be settled.
    pub unresolved: bool,
}

/// A changelist that is not submitted, with its open files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    /// 0 is the default changelist.
    pub number: u32,
    pub description: String,
    /// The server keeps copies of files for it.
    pub shelved: bool,
    pub files: Vec<OpenFile>,
}

/// The open files of the workspace `cfg.client` by changelist, always the
/// default one first, then the newest. At most [`MAX_OPEN`] files and [`MAX_CHANGES`]
/// changelists of each kind; empty changelists are included.
pub fn pending(
    cfg: &Config,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<(Vec<Pending>, Summary), String> {
    let (mut changes, mut summary) = changelists(cfg, cancel, proxy)?;
    let mut files = changes.iter().flat_map(|change| &change.files).peekable();
    if !summary.truncated && files.peek().is_some() && !files.any(|file| file.unresolved) {
        summary.truncated = mark_unresolved(cfg, &mut changes, cancel, proxy)?;
    }
    Ok((changes, summary))
}

/// As [`pending`], but `unresolved` is set only where the list says it.
pub(crate) fn changelists(
    cfg: &Config,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<(Vec<Pending>, Summary), String> {
    let mut changes: BTreeMap<Reverse<u32>, Pending> = BTreeMap::new();
    // `change 7`, `Change 7` or `default change`.
    let number = |record: &Value| {
        let text = record["change"].as_str().unwrap_or_default();
        text.rsplit(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0)
    };
    // Files can be put there also while it is empty.
    changes.entry(Reverse(0)).or_default();
    let mut many = false;
    // A changelist with shelved files is no longer listed as pending.
    for status in ["pending", "shelved"] {
        let mut seen = 0;
        // Cutting an answer short cancels the token, which the next request
        // still needs. So ask for the limit itself, not for one more.
        let summary = records(
            cfg,
            "user-changes",
            &["-s", status, "-c", &cfg.client, "-m", &MAX_CHANGES.to_string(), "-L"],
            "change",
            MAX_CHANGES,
            cancel,
            proxy,
            &mut |record| {
                seen += 1;
                let number = number(record);
                if number > 0 {
                    let change = changes.entry(Reverse(number)).or_default();
                    change.description = description(record);
                    change.shelved |= status == "shelved";
                }
            },
        )?;
        if summary.truncated {
            return Err("the server sent more changelists than asked for".into());
        }
        many |= seen == MAX_CHANGES;
    }
    let mut open = 0;
    let mut summary = records(
        cfg,
        "user-opened",
        &["-m", &(MAX_OPEN + 1).to_string()],
        "depotFile",
        MAX_OPEN,
        cancel,
        proxy,
        &mut |record| {
            open += 1;
            let field = |name: &str| display(record[name].as_str().unwrap_or_default());
            let file = OpenFile {
                path: field("depotFile"),
                rev: field("workRev"),
                action: field("action"),
                filetype: field("type"),
                unresolved: record["unresolved"].is_string(),
            };
            changes.entry(Reverse(number(record))).or_default().files.push(file);
        },
    )?;
    summary.truncated |= many;
    // "Nothing is open" arrives as a warning; the empty answer says as much.
    summary.notice = summary.notice.filter(|_| open > 0);
    let mut out: Vec<Pending> = changes
        .into_iter()
        .map(|(Reverse(number), change)| Pending { number, ..change })
        .collect();
    out.rotate_right(1);
    Ok((out, summary))
}

/// The reference server does not say in its list of open files which ones have to
/// be resolved. Returns whether there are too many to tell.
fn mark_unresolved(
    cfg: &Config,
    changes: &mut [Pending],
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<bool, String> {
    let ask = |func: &str, args: &[&str], key: &str, row: &mut dyn FnMut(&Value)| {
        records(cfg, func, args, key, MAX_OPEN, cancel, proxy, row)
    };
    // Short when there are none, and without `fromFile` where the list says it.
    let mut some = false;
    let summary = ask("user-resolve", &["-n"], "fromFile", &mut |_| some = true)?;
    if summary.truncated || !some {
        return Ok(summary.truncated);
    }
    let all = format!("//{}/...", cfg.client);
    let args = ["-Ru", "-T", "depotFile,unresolved", &all];
    let summary = ask("user-fstat", &args, "unresolved", &mut |record| {
        let path = display(record["depotFile"].as_str().unwrap_or_default());
        let files = changes.iter_mut().flat_map(|change| &mut change.files);
        files.filter(|file| file.path == path).for_each(|file| file.unresolved = true);
    })?;
    Ok(summary.truncated)
}

/// Names of the folders directly inside one, sorted.
pub type Folders = (Vec<String>, Summary);

/// The folders directly inside `parent`, a depot path without a slash at the
/// end, or `//` for the depots. At most [`MAX_FOLDERS`]; `dirs` has no limit of
/// its own, so a longer answer is cut off here.
pub fn folders(
    cfg: &Config,
    parent: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Folders, String> {
    let prefix = match parent {
        "//" => "//".to_string(),
        _ => format!("{parent}/"),
    };
    let mut names = Vec::new();
    let summary = records(
        cfg,
        "user-dirs",
        &[&format!("{prefix}*")],
        "dirName",
        MAX_FOLDERS,
        cancel,
        proxy,
        &mut |record| {
            // The name becomes part of the next request: take direct children
            // only, and nothing that would read as a pattern.
            let path = record["dirName"].as_str().unwrap_or_default();
            let name = path.strip_prefix(&prefix).unwrap_or_default();
            let odd = |c: char| c.is_control() || matches!(c, '/' | '*');
            if !name.is_empty() && !name.contains(odd) && !name.contains("...") {
                names.push(name.to_string());
            }
        },
    )?;
    names.sort();
    names.dedup();
    Ok((names, summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::ResolvedConnection;
    use crate::net::{ServerAddr, TicketStoreMode};
    use crate::protocol::{decode, encode, Message};
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::thread::JoinHandle;

    fn config(port: u16) -> Config {
        let missing = std::path::PathBuf::from("/nonexistent/forcecraft-query-test");
        Config {
            addr: ServerAddr::parse(&format!("127.0.0.1:{port}")).unwrap(),
            user: "ann".into(),
            tickets: missing.clone(),
            trust: missing,
            ticket_store: TicketStoreMode::File,
            ca_file: None,
            ..ResolvedConnection::resolve_ticket_only(&BTreeMap::new())
                .unwrap()
                .into_read_only_config()
                .unwrap()
        }
    }

    fn send(stream: &mut TcpStream, fields: &[(&str, &str)]) {
        let mut msg = Message::new();
        for (key, value) in fields {
            msg.put(*key, *value);
        }
        // The client may already have hung up.
        let _ = stream.write_all(&encode(&msg));
    }

    fn workspace(stream: &mut TcpStream, name: &str) {
        send(
            stream,
            &[
                ("code0", "352327909"),
                ("fmt0", "%domainType% %domainName%"),
                ("domainType", "Client"),
                ("domainName", name),
                ("func", "client-Message"),
            ],
        );
    }

    fn serve(reply: impl FnOnce(&mut TcpStream) + Send + 'static) -> (u16, JoinHandle<()>) {
        serve_command("user-clients", &["-m", "201", "-u", "ann"], reply)
    }

    fn serve_command(
        func: &'static str,
        args: &'static [&'static str],
        reply: impl FnOnce(&mut TcpStream) + Send + 'static,
    ) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            decode(&mut stream).unwrap().unwrap();
            send(&mut stream, &[("func", "protocol")]);
            let command = decode(&mut stream).unwrap().unwrap();
            assert_eq!(command.func(), Some(func));
            let args: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
            assert_eq!(command.args(), args);
            reply(&mut stream);
            send(&mut stream, &[("func", "release")]);
            let _ = decode(&mut stream);
        });
        (port, server)
    }

    #[test]
    fn lists_only_usable_workspace_names_of_the_user() {
        let (port, server) = serve(|stream| {
            for name in ["ann-dev", "bad\nname", "", &"x".repeat(257), "ann-rel"] {
                workspace(stream, name);
            }
        });
        let (names, summary) = workspaces(&config(port), &CancelToken::new(), None).unwrap();
        server.join().unwrap();
        assert_eq!(names, ["ann-dev", "ann-rel"]);
        assert!(!summary.truncated && summary.notice.is_none());
    }

    #[test]
    fn workspace_rows_are_bounded_when_the_server_ignores_the_limit() {
        let (port, server) = serve(|stream| {
            (0..MAX_WORKSPACES + 50).for_each(|ix| workspace(stream, &format!("ws-{ix}")));
        });
        let (names, summary) = workspaces(&config(port), &CancelToken::new(), None).unwrap();
        server.join().unwrap();
        assert!(summary.truncated);
        assert_eq!(names.len(), MAX_WORKSPACES);
    }

    fn folder(stream: &mut TcpStream, path: &str) {
        send(
            stream,
            &[
                ("code0", "285219025"),
                ("fmt0", "%dirName%"),
                ("dirName", path),
                ("func", "client-Message"),
            ],
        );
    }

    #[test]
    fn folders_are_direct_children_and_bounded() {
        let (port, server) = serve_command("user-dirs", &["//depot/a b/*"], |stream| {
            for path in [
                "//depot/a b/z",
                "//depot/a b/c d",
                "//depot/a b/z",
                "//depot/a b/x/y",
                "//depot/other",
                "//depot/a b/",
                "//depot/a b/...",
                "//depot/a b/*",
                "//depot/a b/n\nl",
            ] {
                folder(stream, path);
            }
        });
        let (names, summary) =
            folders(&config(port), "//depot/a b", &CancelToken::new(), None).unwrap();
        server.join().unwrap();
        assert_eq!(names, ["c d", "z"]);
        assert!(!summary.truncated);

        let (port, server) = serve_command("user-dirs", &["//*"], |stream| {
            (0..MAX_FOLDERS + 50).for_each(|ix| folder(stream, &format!("//d{ix}")));
        });
        let (names, summary) = folders(&config(port), "//", &CancelToken::new(), None).unwrap();
        server.join().unwrap();
        assert!(summary.truncated);
        assert_eq!(names.len(), MAX_FOLDERS);
    }

    #[test]
    fn only_whole_texts_are_compared() {
        let body = |text: &str| Body {
            bytes: text.into(),
            truncated: false,
        };
        let said = compare(&body("a\r\nb\r\n"), &body("a\nc\n")).unwrap();
        assert_eq!(said, "@@ -1,2 +1,2 @@\n a\n-b\n+c\n");
        assert_eq!(compare(&body("a\r\n"), &body("a\n")).unwrap(), "");
        let part = Body {
            truncated: true,
            ..body("a\n")
        };
        assert!(compare(&part, &body("")).is_err() && compare(&body(""), &part).is_err());
        assert!(compare(&body("a\0"), &body("")).is_err());
        let latin = Body {
            bytes: vec![0xe9],
            truncated: false,
        };
        assert!(compare(&body(""), &latin).is_err());
    }

    #[test]
    fn a_history_has_one_line_per_revision_and_is_bounded() {
        let revision = |stream: &mut TcpStream, rev: &str, description: &str| {
            let fields = [
                ("code0", "402725097"),
                ("fmt0", "%depotRev% %change%%description%"),
                ("depotRev", rev),
                ("change", "change 12"),
                ("action", "edit"),
                ("date", "2026/12/31"),
                ("user", "ann"),
                ("client", "ws"),
                ("type", "text"),
                ("description", description),
                ("func", "client-Message"),
            ];
            send(stream, &fields);
        };
        let args = &["-m", "3", "//depot/a b"];
        let ask = |port| history(&config(port), "//depot/a b", 2, &CancelToken::new(), None);
        let (port, server) = serve_command("user-filelog", args, move |stream| {
            let head = [
                ("code0", "285219047"),
                ("fmt0", "%depotFile%"),
                ("depotFile", "//depot/a b"),
                ("func", "client-Message"),
            ];
            send(stream, &head);
            revision(stream, "#2", " 'it's\ttwo'");
            // It had another name before.
            let head = [
                ("code0", "285219047"),
                ("fmt0", "%depotFile%"),
                ("depotFile", "//depot/old"),
                ("func", "client-Message"),
            ];
            send(stream, &head);
            // Its workspace and changelist may be gone.
            revision(stream, "#1", "");
        });
        let (rows, summary) = ask(port).unwrap();
        server.join().unwrap();
        assert!(!summary.truncated && summary.notice.is_none());
        let two = Revision {
            path: "//depot/a b".into(),
            rev: "#2".into(),
            action: "edit".into(),
            change: "change 12".into(),
            date: "2026/12/31".into(),
            user: "ann".into(),
            workspace: "ws".into(),
            description: "it's\u{fffd}two".into(),
        };
        let one = Revision {
            path: "//depot/old".into(),
            rev: "#1".into(),
            description: String::new(),
            ..two.clone()
        };
        assert_eq!(rows, [two, one]);

        let (port, server) = serve_command("user-filelog", args, move |stream| {
            (0..9).for_each(|_| revision(stream, "#9", " '\n\n first \nsecond'"));
        });
        let (rows, summary) = ask(port).unwrap();
        server.join().unwrap();
        assert!(summary.truncated && rows.len() == 2 && rows[0].description == "first");
    }

    #[test]
    fn open_files_are_grouped_by_changelist() {
        grouped_by_changelist(true);
        grouped_by_changelist(false);
    }

    /// `told`: the list says which files are to be resolved.
    fn grouped_by_changelist(told: bool) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let change = |text: &'static str, description: &'static str| {
            vec![
                ("code0", "352327887"),
                ("fmt0", "%change%%description%"),
                ("change", text),
                ("description", description),
                ("func", "client-Message"),
            ]
        };
        let open = |path: &'static str, text: &'static str| {
            vec![
                ("code0", "352327982"),
                ("fmt0", "%depotFile%%workRev%"),
                ("depotFile", path),
                ("workRev", "#4"),
                ("action", "edit"),
                ("change", text),
                ("type", "text"),
                ("func", "client-Message"),
            ]
        };
        let mut answers = vec![
            ("pending", vec![change("Change 9", ""), change("Change 7", " '\nfix the\nthing'")]),
            ("shelved", vec![change("Change 8", " 'it's'")]),
            (
                "5001",
                vec![
                    open("//depot/a", "change 7"),
                    open("//depot/b", "default change"),
                    [
                        open("//depot/c", "change 7"),
                        vec![("unresolved", "1"); told.into()],
                    ]
                    .concat(),
                ],
            ),
        ];
        if !told {
            let merging = vec![
                ("code0", "318773575"),
                ("fmt0", "%localPath% - merging %fromFile%%fromRev%"),
                ("localPath", "/ws/c"),
                ("fromFile", "//depot/c"),
                ("fromRev", "#5"),
                ("func", "client-Message"),
            ];
            let state = |path: &'static str| {
                let row = [("depotFile", path), ("func", "client-FstatInfo")];
                row.to_vec()
            };
            let c = [state("//depot/c"), vec![("unresolved", "")]].concat();
            answers.push(("-n", vec![merging]));
            answers.push(("-Ru", vec![state("//depot/a"), c]));
        }
        let server = std::thread::spawn(move || {
            for (word, records) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                decode(&mut stream).unwrap().unwrap();
                send(&mut stream, &[("func", "protocol")]);
                let command = decode(&mut stream).unwrap().unwrap();
                assert!(command.args().contains(&word.as_bytes()), "{word}");
                records.iter().for_each(|record| send(&mut stream, record));
                send(&mut stream, &[("func", "release")]);
                let _ = decode(&mut stream);
            }
        });
        let (changes, summary) = pending(&config(port), &CancelToken::new(), None).unwrap();
        server.join().unwrap();
        assert!(!summary.truncated && summary.notice.is_none());
        let shown: Vec<_> = changes
            .iter()
            .map(|c| {
                let files: Vec<_> = c.files.iter().map(|f| f.path.as_str()).collect();
                assert_eq!(c.shelved, c.number == 8);
                assert!(c.files.iter().all(|f| f.unresolved == (f.path == "//depot/c")));
                (c.number, c.description.as_str(), files)
            })
            .collect();
        assert_eq!(
            shown,
            [
                (0, "", vec!["//depot/b"]),
                (9, "", vec![]),
                (8, "it's", vec![]),
                (7, "fix the", vec!["//depot/a", "//depot/c"]),
            ]
        );
    }

    #[test]
    fn authors_stand_in_columns() {
        let text = "9: ann 2026/12/31 a: b c\n10: bo 2026/12/30 \ncut";
        let shown = " 9  ann  2026/12/31  a: b c\n10  bo   2026/12/30  \ncut\n";
        assert_eq!(super::in_columns(text), shown);
    }

    #[test]
    fn a_file_is_read_up_to_the_limit() {
        let part = |stream: &mut TcpStream, data: &str| {
            send(stream, &[("data", data), ("func", "client-OutputText")]);
        };
        let ask: &[&str] = &["-q", "//depot/a#2"];
        let read = |port| file(&config(port), "//depot/a#2", 8, &CancelToken::new(), None);

        let (port, server) = serve_command("user-print", ask, move |stream| {
            part(stream, "1234");
            part(stream, "5678");
        });
        let body = read(port).unwrap();
        server.join().unwrap();
        assert!(body.bytes == b"12345678" && !body.truncated);

        let (port, server) = serve_command("user-print", ask, move |stream| {
            (0..100).for_each(|_| part(stream, "12345"));
        });
        let body = read(port).unwrap();
        server.join().unwrap();
        assert!(body.bytes == b"12345123" && body.truncated);

        // Refused, whether the server calls it an error or a warning.
        for code in ["805306368", "554768759"] {
            let (port, server) = serve_command("user-print", ask, move |stream| {
                let text = [("code0", code), ("fmt0", "No."), ("func", "client-Message")];
                send(stream, &text);
            });
            assert_eq!(read(port).unwrap_err(), "No.");
            server.join().unwrap();
        }
    }

    #[test]
    fn workspace_errors_and_cancellation_are_reported() {
        let (port, server) = serve(|stream| {
            send(
                stream,
                &[
                    ("code0", "805306368"),
                    ("fmt0", "No access."),
                    ("func", "client-Message"),
                ],
            );
        });
        let error = workspaces(&config(port), &CancelToken::new(), None).unwrap_err();
        server.join().unwrap();
        assert_eq!(error, "No access.");

        let cancel = CancelToken::new();
        let from_server = cancel.clone();
        let (port, server) = serve(move |stream| {
            from_server.cancel();
            assert!(!matches!(decode(stream), Ok(Some(_))));
        });
        let error = workspaces(&config(port), &cancel, None).unwrap_err();
        server.join().unwrap();
        assert_eq!(error, net::CANCELLED);
    }
}
