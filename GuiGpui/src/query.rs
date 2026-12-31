//! One bounded, read-only `files` query over the shared client session.

use forcecraft_client::connection::ResolvedConnection;
use forcecraft_client::net::{CancelToken, ProxyConfig};
use forcecraft_client::query::{self, display};
use forcecraft_client::session::Config;
use std::collections::BTreeMap;

pub const MAX_ROWS: usize = 5_000;
/// One more, which tells a full answer apart from a cut one.
const MOST: &str = "5001";
/// Of a line that was searched for.
const MAX_SHOWN: usize = 300;

/// In the place of a depot path, which always starts with `//`: the streams.
pub const STREAMS: &str = "streams";
/// Likewise the labels.
pub const LABELS: &str = "labels";

/// Likewise the jobs that fit `find`. With a changelist other than 0, those it
/// fixes are marked.
pub fn jobs_path(change: u32, find: &str) -> String {
    format!("jobs\t{change}\t{find}")
}

/// The changelist and what to find, if `path` stands for jobs.
pub fn jobs_of(path: &str) -> Option<(u32, &str)> {
    let (change, find) = path.strip_prefix("jobs\t")?.split_once('\t')?;
    Some((change.parse().ok()?, find))
}

/// Likewise the files below `scope`, a folder with `...` at its end and perhaps a
/// revision, with `text` in their names or in their lines.
pub fn search_path(names: bool, scope: &str, text: &str) -> String {
    let what = if names { "names" } else { "text" };
    format!("search\t{what}\t{scope}\t{text}")
}

/// Whether names are searched, where, and for what.
pub fn search_of(path: &str) -> Option<(bool, &str, &str)> {
    let (what, rest) = path.strip_prefix("search\t")?.split_once('\t')?;
    let (scope, text) = rest.split_once('\t')?;
    Some((what == "names", scope, text))
}

/// Likewise the submitted changelists that touched the files of `scope`, of one
/// user or, if that is empty, of all.
pub fn changes_path(user: &str, scope: &str) -> String {
    format!("changes\t{user}\t{scope}")
}

pub fn changes_of(path: &str) -> Option<(&str, &str)> {
    path.strip_prefix("changes\t")?.split_once('\t')
}

/// The files of one submitted changelist, as a depot path.
pub fn change_path(number: &str) -> String {
    format!("//...@={number}")
}

pub fn change_of(path: &str) -> Option<&str> {
    path.strip_prefix("//...@=")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// A submitted revision. With a note it is a line that was searched for: the
    /// note is its text, the file type its number.
    #[default]
    Depot,
    /// Open in the workspace; the revision is the one the workspace has. A note
    /// says that it has to be resolved.
    Open,
    /// Heads the open files of one changelist. The action is their number, the
    /// file type is `shelved` if the server keeps copies for the changelist.
    Change,
    /// One revision in the history of a file. The note says who made it and why,
    /// the file type is the date.
    Past,
    /// A stream. The action is its kind, the file type its parent, and the change
    /// says so if the workspace uses it.
    Stream,
    /// A label. The note is its description, the file type its date.
    Label,
    /// A job. The note is its description, the action its status, the change its
    /// user, the file type its date, and the revision says so if the changelist
    /// fixes it.
    Job,
    /// A submitted changelist. The path is its number, the note starts its
    /// description, the change is its user and the file type its date.
    Submitted,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub kind: Kind,
    pub path: String,
    pub rev: String,
    pub action: String,
    pub change: String,
    pub filetype: String,
    pub note: String,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub rows: Vec<Row>,
    /// The server had more to send than this window keeps.
    pub truncated: bool,
    /// First warning or error the server reported.
    pub notice: Option<String>,
}

/// Connection settings and optional proxy with the same names and precedence
/// as `fcc`.
///
/// Certificates are checked against the existing pin store or CA file only;
/// nothing here can accept an unknown one. The saved password is never loaded:
/// sign in with `fcc login` and this window uses that ticket.
pub fn connection(
    settings: &BTreeMap<String, String>,
) -> Result<(Config, Option<ProxyConfig>), String> {
    ResolvedConnection::resolve_ticket_only(settings)?.into_read_only_config_with_proxy()
}

/// Only depot syntax is accepted: it cannot be read as an option, and it does
/// not need a local directory to resolve.
pub fn depot_path(path: &str) -> Result<String, String> {
    if path.starts_with("//") && !path.contains(char::is_control) {
        Ok(path.to_string())
    } else {
        Err(format!("'{path}' is not a depot path such as //depot/..."))
    }
}

/// Blocks on the network. Call it from a background thread. Routes through
/// `proxy` when configured with no direct fallback. A cancelled query returns
/// [`forcecraft_client::net::CANCELLED`].
pub fn list(
    cfg: &Config,
    path: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Listing, String> {
    if path == STREAMS {
        return streams(cfg, cancel, proxy);
    }
    if path == LABELS {
        return labels(cfg, cancel, proxy);
    }
    if let Some((change, find)) = jobs_of(path) {
        return jobs(cfg, change, find, cancel, proxy);
    }
    if let Some((user, scope)) = changes_of(path) {
        return changes(cfg, user, scope, cancel, proxy);
    }
    let mut name = None;
    let named;
    let mut path = path;
    if let Some((names, scope, text)) = search_of(path) {
        if !names {
            return lines(cfg, scope, text, cancel, proxy);
        }
        let (folder, rev) = scope.split_once("...").unwrap_or((scope, ""));
        named = format!("{folder}...{text}*{rev}");
        path = &named;
        name = text.rsplit('*').next().map(str::to_lowercase);
    }
    let mut args = vec!["-m", MOST];
    if name.is_some() {
        args.insert(0, "-e");
    }
    args.push(path);
    let mut rows = Vec::new();
    // In a `files` pattern the server lets `*` run on into deeper folders. Those
    // rows still count towards the limit, so a big folder may come out cut.
    let folder = path.strip_suffix('*').filter(|dir| dir.ends_with('/'));
    let summary = query::records(
        cfg,
        "user-files",
        &args,
        "depotFile",
        MAX_ROWS,
        cancel,
        proxy,
        &mut |record| {
            let field = |name: &str| display(record[name].as_str().unwrap_or_default());
            let file = record["depotFile"].as_str().unwrap_or_default();
            let inside = folder.and_then(|dir| file.strip_prefix(dir));
            let within = name.as_ref().and_then(|name| {
                let file = file.to_lowercase();
                file.rfind(name.as_str()).map(|at| file[at..].contains('/'))
            });
            if within == Some(true) || inside.is_some_and(|rest| rest.contains('/')) {
                return;
            }
            rows.push(Row {
                kind: Kind::Depot,
                path: field("depotFile"),
                rev: field("depotRev"),
                action: field("action"),
                change: field("change"),
                filetype: field("type"),
                note: String::new(),
            });
        },
    )?;
    Ok(Listing {
        rows,
        truncated: summary.truncated,
        notice: summary.notice,
    })
}

/// The lines with `text` in the files of `scope`. Upper and lower case are the
/// same.
fn lines(
    cfg: &Config,
    scope: &str,
    text: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Listing, String> {
    let mut rows = Vec::new();
    let summary = query::records(
        cfg,
        "user-grep",
        &["-F", "-i", "-n", "-e", text, scope],
        "linecontent",
        MAX_ROWS,
        cancel,
        proxy,
        &mut |record| {
            let field = |name: &str| display(record[name].as_str().unwrap_or_default());
            let line = record["linecontent"].as_str().unwrap_or_default();
            let line: String = line.trim().chars().take(MAX_SHOWN).collect();
            rows.push(Row {
                path: field("depotFile"),
                rev: field("depotRev"),
                filetype: field("linenumber"),
                // Never empty, or it would pass for a file.
                note: format!("{} ", display(&line.replace('\t', " "))),
                ..Row::default()
            });
        },
    )?;
    Ok(Listing {
        rows,
        truncated: summary.truncated,
        notice: summary.notice,
    })
}

fn changes(
    cfg: &Config,
    user: &str,
    scope: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Listing, String> {
    let mut rows = Vec::new();
    let mut args = vec!["-s", "submitted", "-L", "-m", MOST];
    if !user.is_empty() {
        args.extend(["-u", user]);
    }
    args.push(scope);
    let summary = query::records(
        cfg,
        "user-changes",
        &args,
        "change",
        MAX_ROWS,
        cancel,
        proxy,
        &mut |record| {
            let field = |name: &str| display(record[name].as_str().unwrap_or_default());
            let number = field("change");
            rows.push(Row {
                kind: Kind::Submitted,
                path: number.rsplit(' ').next().unwrap_or_default().into(),
                note: query::description(record),
                change: field("user"),
                filetype: field("date"),
                ..Row::default()
            });
        },
    )?;
    Ok(Listing {
        rows,
        truncated: summary.truncated,
        notice: summary.notice,
    })
}

fn jobs(
    cfg: &Config,
    change: u32,
    find: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Listing, String> {
    let mut fixed = std::collections::HashSet::new();
    if change > 0 {
        let args = ["-c", &change.to_string()];
        query::records(
            cfg,
            "user-fixes",
            &args,
            "job",
            MAX_ROWS,
            cancel,
            proxy,
            &mut |fix| {
                fixed.insert(fix["job"].as_str().unwrap_or_default().to_string());
            },
        )?;
    }
    let mut args = vec!["-m", MOST];
    if !find.is_empty() {
        args.extend(["-e", find]);
    }
    let mut rows = Vec::new();
    let summary = query::records(
        cfg,
        "user-jobs",
        &args,
        "job",
        MAX_ROWS,
        cancel,
        proxy,
        &mut |record| {
            let field = |name: &str| display(record[name].as_str().unwrap_or_default());
            let note = field("description");
            let note = note.trim();
            let note = note.strip_prefix('\'').unwrap_or(note);
            let here = fixed.contains(record["job"].as_str().unwrap_or_default());
            rows.push(Row {
                kind: Kind::Job,
                path: field("job"),
                rev: if here { "yes".into() } else { String::new() },
                action: field("status"),
                change: field("user"),
                filetype: field("date"),
                note: note.strip_suffix('\'').unwrap_or(note).trim().into(),
            });
        },
    )?;
    Ok(Listing {
        rows,
        truncated: summary.truncated,
        notice: summary.notice,
    })
}

fn labels(
    cfg: &Config,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Listing, String> {
    let mut rows = Vec::new();
    let summary = query::records(
        cfg,
        "user-labels",
        &["-m", MOST],
        "domainName",
        MAX_ROWS,
        cancel,
        proxy,
        &mut |record| {
            let field = |name: &str| display(record[name].as_str().unwrap_or_default());
            rows.push(Row {
                kind: Kind::Label,
                path: field("domainName"),
                note: field("description"),
                filetype: field("updateDate"),
                ..Row::default()
            });
        },
    )?;
    Ok(Listing {
        rows,
        truncated: summary.truncated,
        notice: summary.notice,
    })
}

fn streams(
    cfg: &Config,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Listing, String> {
    let used = forcecraft_client::workspace::read(cfg, cancel, proxy)?.stream;
    let mut rows = Vec::new();
    let summary = query::records(
        cfg,
        "user-streams",
        &["-m", MOST],
        "stream",
        MAX_ROWS,
        cancel,
        proxy,
        &mut |record| {
            let field = |name: &str| display(record[name].as_str().unwrap_or_default());
            let path = field("stream");
            rows.push(Row {
                kind: Kind::Stream,
                change: if path == used { "in use" } else { "" }.into(),
                path,
                action: field("type"),
                filetype: field("parent"),
                ..Row::default()
            });
        },
    )?;
    Ok(Listing {
        rows,
        truncated: summary.truncated,
        notice: summary.notice,
    })
}

/// The revisions of one file, the newest first. Blocks on the network, like
/// [`list`].
pub fn history(
    cfg: &Config,
    path: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Listing, String> {
    let (revisions, summary) = query::history(cfg, path, MAX_ROWS, cancel, proxy)?;
    if revisions.is_empty() {
        let reason = summary.notice;
        return Err(reason.unwrap_or_else(|| format!("{path} has no history")));
    }
    let newest = revisions[0].path.clone();
    let row = |past: query::Revision| {
        let mut note = format!("{}@{}", past.user, past.workspace);
        if !past.description.is_empty() {
            note = format!("{note}: {}", past.description);
        }
        if past.path != newest {
            note = format!("{}: {note}", past.path);
        }
        Row {
            kind: Kind::Past,
            path: past.path,
            rev: past.rev,
            action: past.action,
            change: past.change,
            filetype: past.date,
            note,
        }
    };
    Ok(Listing {
        rows: revisions.into_iter().map(row).collect(),
        truncated: summary.truncated,
        notice: summary.notice,
    })
}

/// The open files of the workspace, each changelist under a row of its own.
/// Blocks on the network, like [`list`].
pub fn open_files(
    cfg: &Config,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Listing, String> {
    let (changes, summary) = query::pending(cfg, cancel, proxy)?;
    let mut rows = Vec::new();
    for query::Pending {
        number,
        description,
        shelved,
        files,
    } in changes
    {
        let name = match (number, description.as_str()) {
            (0, _) => "Default changelist".into(),
            (n, "") => format!("Changelist {n}"),
            (n, text) => format!("Changelist {n}: {text}"),
        };
        let change = match number {
            0 => "default".into(),
            n => format!("change {n}"),
        };
        let count = match files.len() {
            1 => "1 file".into(),
            n => format!("{n} files"),
        };
        rows.push(Row {
            kind: Kind::Change,
            path: name,
            action: count,
            change: change.clone(),
            filetype: if shelved { "shelved" } else { "" }.into(),
            ..Row::default()
        });
        rows.extend(files.into_iter().map(|file| Row {
            kind: Kind::Open,
            path: file.path,
            rev: file.rev,
            action: file.action,
            change: change.clone(),
            filetype: file.filetype,
            note: if file.unresolved { "resolve" } else { "" }.into(),
        }));
    }
    Ok(Listing {
        rows,
        truncated: summary.truncated,
        notice: summary.notice,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use forcecraft_client::net::{self, ProxyKind, ServerAddr, TicketStoreMode};
    use forcecraft_client::protocol::{decode, encode, Message};
    use std::io::{self, ErrorKind, Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::thread::JoinHandle;
    use std::time::Duration;

    pub fn test_config(port: u16) -> Config {
        let missing = PathBuf::from("/nonexistent/forcecraft-gpui-test");
        Config {
            addr: ServerAddr::parse(&format!("127.0.0.1:{port}")).unwrap(),
            tickets: missing.clone(),
            trust: missing,
            ticket_store: TicketStoreMode::File,
            ca_file: None,
            ..connection(&BTreeMap::new()).unwrap().0
        }
    }

    pub fn message(fields: &[(&str, &str)]) -> Message {
        let mut msg = Message::new();
        for (key, value) in fields {
            msg.put(*key, *value);
        }
        msg
    }

    pub fn file(ix: usize) -> Message {
        message(&[
            ("code0", "352327915"),
            ("fmt0", "%depotFile%%depotRev% - %action% %change% (%type%)"),
            ("depotFile", &format!("//depot/{ix}.txt")),
            ("depotRev", "#3"),
            ("action", "edit"),
            ("change", "change 12"),
            ("type", "text"),
            ("func", "client-Message"),
        ])
    }

    pub type Reply = Box<dyn FnOnce(&Message, &mut TcpStream) + Send>;

    /// Accept one session, hand its command to `reply`, then release it.
    pub fn serve(
        reply: impl FnOnce(&Message, &mut TcpStream) + Send + 'static,
    ) -> (u16, JoinHandle<()>) {
        serve_all(vec![Box::new(reply)])
    }

    /// The same for one session per reply. `resolve -n`, asked after a list of
    /// open files, takes no reply: nothing is to be resolved.
    pub fn serve_all(replies: Vec<Reply>) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let release = |stream: &mut TcpStream| {
            send(stream, &message(&[("func", "release")]));
            let _ = decode(stream);
        };
        // The next command that is not `resolve -n`.
        let next = move |listener: &TcpListener| loop {
            let (mut stream, _) = listener.accept().unwrap();
            decode(&mut stream).unwrap().unwrap();
            send(&mut stream, &message(&[("func", "protocol")]));
            let command = decode(&mut stream).unwrap().unwrap();
            if command.func() != Some("user-resolve") || command.args() != [b"-n"] {
                return (command, stream);
            }
            release(&mut stream);
        };
        let server = std::thread::spawn(move || {
            for reply in replies {
                let (command, mut stream) = next(&listener);
                reply(&command, &mut stream);
                release(&mut stream);
            }
            // One can still follow the last reply.
            std::thread::spawn(move || drop(next(&listener)));
        });
        (port, server)
    }

    /// The client may already have hung up, which is what some tests want.
    pub fn send(stream: &mut TcpStream, msg: &Message) {
        let _ = stream.write_all(&encode(msg));
    }

    #[test]
    fn lists_rows_with_a_bounded_read_only_command() {
        let (port, server) = serve(|command, stream| {
            assert_eq!(command.func(), Some("user-files"));
            assert_eq!(command.args(), [&b"-m"[..], b"5001", b"//depot/..."]);
            send(stream, &file(7));
        });
        let listing = list(&test_config(port), "//depot/...", &CancelToken::new(), None).unwrap();
        server.join().unwrap();
        assert!(!listing.truncated);
        assert_eq!(
            listing.rows,
            [Row {
                kind: Kind::Depot,
                path: "//depot/7.txt".into(),
                rev: "#3".into(),
                action: "edit".into(),
                change: "change 12".into(),
                filetype: "text".into(),
                note: String::new(),
            }]
        );
    }

    #[test]
    fn stops_at_the_row_limit_when_the_server_ignores_it() {
        let (port, server) = serve(|_, stream| {
            for ix in 0..MAX_ROWS + 50 {
                send(stream, &file(ix));
            }
        });
        let listing = list(&test_config(port), "//...", &CancelToken::new(), None).unwrap();
        server.join().unwrap();
        assert!(listing.truncated);
        assert_eq!(listing.rows.len(), MAX_ROWS);
    }

    #[test]
    fn cancel_interrupts_a_silent_server() {
        let cancel = CancelToken::new();
        let from_server = cancel.clone();
        // The server never answers: it cancels, then waits for the hang-up.
        let (port, server) = serve(move |_, stream| {
            from_server.cancel();
            assert!(!matches!(decode(stream), Ok(Some(_))));
        });
        let error = list(&test_config(port), "//...", &cancel, None).unwrap_err();
        assert_eq!(error, net::CANCELLED);
        server.join().unwrap();
    }

    #[test]
    fn server_errors_and_password_prompts_are_reported() {
        let (port, server) = serve(|_, stream| {
            send(
                stream,
                &message(&[
                    ("code0", "805306368"),
                    ("fmt0", "No access.\u{1b}[31m"),
                    ("func", "client-Message"),
                ]),
            );
        });
        let error = list(&test_config(port), "//...", &CancelToken::new(), None).unwrap_err();
        assert_eq!(error, "No access.\u{fffd}[31m");
        server.join().unwrap();

        let (port, server) = serve(|_, stream| {
            send(stream, &message(&[("func", "client-Prompt")]));
        });
        let error = list(&test_config(port), "//...", &CancelToken::new(), None).unwrap_err();
        assert!(error.contains("fcc login"), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn a_hostile_server_cannot_touch_local_files() {
        let victim = std::env::temp_dir().join(format!("fc-gpui-victim-{}", std::process::id()));
        std::fs::write(&victim, "keep").unwrap();
        let path = victim.to_str().unwrap().to_string();
        let (port, server) = serve(move |_, stream| {
            send(
                stream,
                &message(&[("path", &path), ("func", "client-DeleteFile")]),
            );
            send(
                stream,
                &message(&[
                    ("path", &path),
                    ("handle", "h"),
                    ("func", "client-OpenFile"),
                ]),
            );
            send(
                stream,
                &message(&[
                    ("handle", "h"),
                    ("data", "bad"),
                    ("func", "client-WriteFile"),
                ]),
            );
            send(
                stream,
                &message(&[("handle", "h"), ("func", "client-CloseFile")]),
            );
        });
        let result = list(&test_config(port), "//...", &CancelToken::new(), None);
        server.join().unwrap();
        let kept = std::fs::read_to_string(&victim);
        std::fs::remove_file(&victim).unwrap();
        assert_eq!(kept.unwrap(), "keep");
        assert!(result.is_err());
    }

    #[test]
    fn connection_stays_safe_and_paths_are_depot_only() {
        let settings = |name: &str, value: &str| BTreeMap::from([(name.into(), value.into())]);
        let (cfg, _) = connection(&settings("P4PASSWD", "secret")).unwrap();
        assert!(!cfg.insecure && cfg.password.is_none() && cfg.cwd.is_empty());
        let (cfg, _) = connection(&settings("FCCPASSWD", "secret")).unwrap();
        assert!(!cfg.insecure && cfg.password.is_none() && cfg.cwd.is_empty());

        assert!(connection(&settings("P4HOST", "bad host")).is_err());
        assert!(connection(&settings("P4CHARSET", "cp1252")).is_err());

        assert!(depot_path("//depot/main/...").is_ok());
        for bad in ["-e", "", "/etc/passwd", "main/...", "//depot/\n"] {
            assert!(depot_path(bad).is_err(), "{bad:?}");
        }
    }

    fn read_http_head(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            let read = stream.read(&mut byte)?;
            if read == 0 {
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "proxy closed before request header ended",
                ));
            }
            head.push(byte[0]);
            if head.ends_with(b"\r\n\r\n") {
                return Ok(head);
            }
            assert!(head.len() <= 8 * 1024, "oversized CONNECT request");
        }
    }

    fn relay(client: TcpStream, server: TcpStream) {
        let mut client_read = client.try_clone().unwrap();
        let mut server_write = server.try_clone().unwrap();
        let up = std::thread::spawn(move || {
            let _ = io::copy(&mut client_read, &mut server_write);
            let _ = server_write.shutdown(Shutdown::Write);
        });
        let mut server_read = server;
        let mut client_write = client;
        let _ = io::copy(&mut server_read, &mut client_write);
        let _ = client_write.shutdown(Shutdown::Write);
        let _ = up.join();
    }

    #[test]
    fn connection_with_proxy_resolves_proxy_without_passwords_or_insecure() {
        let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };

        let (cfg, proxy) = connection(&map(&[
            ("P4PORT", "ssl:depot.example:1666"),
            ("P4PASSWD", "secret"),
            ("FCCPASSWD", "fcc-secret"),
            ("FORCECRAFT_PROXY", "http://127.0.0.1:8080"),
        ]))
        .unwrap();
        assert!(!cfg.insecure && cfg.password.is_none() && cfg.cwd.is_empty());
        assert!(cfg.addr.tls);
        assert_eq!(
            proxy,
            Some(ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".into(),
                port: 8080,
            })
        );

        let (_, proxy) =
            connection(&map(&[("FORCECRAFT_PROXY", "socks5://127.0.0.1:1080")])).unwrap();
        assert_eq!(
            proxy,
            Some(ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "127.0.0.1".into(),
                port: 1080,
            })
        );

        let (_, proxy) = connection(&map(&[("FORCECRAFT_PROXY", "none")])).unwrap();
        assert_eq!(proxy, None);
        let (_, proxy) = connection(&map(&[("FORCECRAFT_PROXY", "off")])).unwrap();
        assert_eq!(proxy, None);
        assert!(connection(&map(&[("FORCECRAFT_PROXY", "https://127.0.0.1:8443")])).is_err());
    }

    #[test]
    fn list_with_proxy_routes_through_http_connect_and_socks5_loopback() {
        // HTTP CONNECT loopback proxy.
        let (target_port, server) = serve(|command, stream| {
            assert_eq!(command.func(), Some("user-files"));
            assert_eq!(command.args(), [&b"-m"[..], b"5001", b"//depot/..."]);
            send(stream, &file(7));
        });
        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
            let head = read_http_head(&mut stream).unwrap();
            let text = String::from_utf8_lossy(&head);
            let expected = format!("CONNECT 127.0.0.1:{target_port} HTTP/1.1");
            assert_eq!(text.lines().next(), Some(expected.as_str()));
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();
            let target = TcpStream::connect(("127.0.0.1", target_port)).unwrap();
            target.set_read_timeout(Some(Duration::from_secs(5))).ok();
            target.set_write_timeout(Some(Duration::from_secs(5))).ok();
            relay(stream, target);
        });
        let proxy = ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".into(),
            port: proxy_port,
        };
        let listing = list(
            &test_config(target_port),
            "//depot/...",
            &CancelToken::new(),
            Some(&proxy),
        )
        .unwrap();
        server.join().unwrap();
        proxy_thread.join().unwrap();
        assert_eq!(listing.rows.len(), 1);
        assert_eq!(listing.rows[0].path, "//depot/7.txt");

        // SOCKS5 loopback proxy.
        let (target_port, server) = serve(|command, stream| {
            assert_eq!(command.func(), Some("user-files"));
            send(stream, &file(9));
        });
        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            assert_eq!(greeting, [0x05, 0x01, 0x00]);
            stream.write_all(&[0x05, 0x00]).unwrap();
            let mut req = [0u8; 10];
            stream.read_exact(&mut req).unwrap();
            assert_eq!(&req[..4], &[0x05, 0x01, 0x00, 0x01]);
            assert_eq!(&req[4..8], &[127, 0, 0, 1]);
            assert_eq!(u16::from_be_bytes([req[8], req[9]]), target_port);
            stream
                .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                .unwrap();
            let target = TcpStream::connect(("127.0.0.1", target_port)).unwrap();
            target.set_read_timeout(Some(Duration::from_secs(5))).ok();
            target.set_write_timeout(Some(Duration::from_secs(5))).ok();
            relay(stream, target);
        });
        let proxy = ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".into(),
            port: proxy_port,
        };
        let listing = list(
            &test_config(target_port),
            "//depot/...",
            &CancelToken::new(),
            Some(&proxy),
        )
        .unwrap();
        server.join().unwrap();
        proxy_thread.join().unwrap();
        assert_eq!(listing.rows.len(), 1);
        assert_eq!(listing.rows[0].path, "//depot/9.txt");
    }

    #[test]
    fn list_with_proxy_refuses_rejection_without_direct_fallback() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let target_port = target.local_addr().unwrap().port();

        // HTTP CONNECT 407 rejection.
        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let _ = read_http_head(&mut stream).unwrap();
            stream
                .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .unwrap();
        });
        let proxy = ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".into(),
            port: proxy_port,
        };
        let error = list(
            &test_config(target_port),
            "//...",
            &CancelToken::new(),
            Some(&proxy),
        )
        .unwrap_err();
        assert_ne!(error, net::CANCELLED);
        assert!(
            error.contains("HTTP CONNECT") && error.contains("407"),
            "{error}"
        );
        assert_eq!(
            target.accept().unwrap_err().kind(),
            ErrorKind::WouldBlock,
            "rejected HTTP proxy must not fall back to direct connect"
        );
        proxy_thread.join().unwrap();

        // SOCKS5 rejection.
        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            stream.write_all(&[0x05, 0x00]).unwrap();
            let mut req = [0u8; 10];
            stream.read_exact(&mut req).unwrap();
            stream
                .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .unwrap();
        });
        let proxy = ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".into(),
            port: proxy_port,
        };
        let error = list(
            &test_config(target_port),
            "//...",
            &CancelToken::new(),
            Some(&proxy),
        )
        .unwrap_err();
        assert_ne!(error, net::CANCELLED);
        assert!(
            error.contains("SOCKS5") && error.contains("rejected"),
            "{error}"
        );
        assert_eq!(
            target.accept().unwrap_err().kind(),
            ErrorKind::WouldBlock,
            "rejected SOCKS5 proxy must not fall back to direct connect"
        );
        proxy_thread.join().unwrap();
    }

    #[test]
    fn list_with_proxy_cancels_stalled_proxy_and_tls_handshake_and_keeps_tls_errors() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let target_port = target.local_addr().unwrap().port();

        // 1. Stalled HTTP CONNECT cancelled -> net::CANCELLED, no direct fallback.
        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let _ = read_http_head(&mut stream).unwrap();
            tx.send(()).unwrap();
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert!(read.is_err() || read.unwrap() == 0);
        });
        let cancel = CancelToken::new();
        let worker_cancel = cancel.clone();
        let worker = std::thread::spawn(move || {
            let proxy = ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".into(),
                port: proxy_port,
            };
            list(
                &test_config(target_port),
                "//...",
                &worker_cancel,
                Some(&proxy),
            )
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        cancel.cancel();
        assert_eq!(worker.join().unwrap().unwrap_err(), net::CANCELLED);
        assert_eq!(target.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        proxy_thread.join().unwrap();

        // 2. Stalled TLS handshake after HTTP CONNECT 200 cancelled -> net::CANCELLED.
        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let _ = read_http_head(&mut stream).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();
            let mut record = [0u8; 1];
            stream.read_exact(&mut record).unwrap();
            assert_eq!(record[0], 0x16);
            tx.send(()).unwrap();
            let mut buf = [0u8; 64];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        });
        let cancel = CancelToken::new();
        let worker_cancel = cancel.clone();
        let worker = std::thread::spawn(move || {
            let mut cfg = test_config(target_port);
            cfg.addr.tls = true;
            let proxy = ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".into(),
                port: proxy_port,
            };
            list(&cfg, "//...", &worker_cancel, Some(&proxy))
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        cancel.cancel();
        assert_eq!(worker.join().unwrap().unwrap_err(), net::CANCELLED);
        assert_eq!(target.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        proxy_thread.join().unwrap();

        // 3. Real TLS handshake alert after HTTP CONNECT 200 -> TLS error, not CANCELLED.
        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let _ = read_http_head(&mut stream).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();
            let mut byte = [0u8; 1];
            let _ = stream.read_exact(&mut byte);
            let _ = stream.write_all(&[0x15, 0x03, 0x03, 0x00, 0x02, 0x02, 0x28]);
            let _ = stream.flush();
        });
        let mut cfg = test_config(target_port);
        cfg.addr.tls = true;
        let proxy = ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".into(),
            port: proxy_port,
        };
        let error = list(&cfg, "//...", &CancelToken::new(), Some(&proxy)).unwrap_err();
        assert_ne!(error, net::CANCELLED);
        assert!(error.contains("TLS handshake"), "{error}");
        assert_eq!(target.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        proxy_thread.join().unwrap();
    }
}
