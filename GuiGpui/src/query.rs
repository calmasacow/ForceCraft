//! One bounded, read-only `files` query over the shared client session.

use forcecraft_client::connection::ResolvedConnection;
use forcecraft_client::net::{self, CancelToken};
use forcecraft_client::output::{Format, OutputOptions};
use forcecraft_client::session::{Config, Session};
use forcecraft_client::ui::Ui;
use std::collections::BTreeMap;

pub const MAX_ROWS: usize = 5_000;
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub rev: String,
    pub action: String,
    pub change: String,
    pub filetype: String,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub rows: Vec<Row>,
    /// The server had more to send than this window keeps.
    pub truncated: bool,
    /// First warning or error the server reported.
    pub notice: Option<String>,
}

/// Connection settings with the same names and precedence as `fcc`.
///
/// Certificates are checked against the existing pin store or CA file only;
/// nothing here can accept an unknown one. The saved password is never loaded:
/// sign in with `fcc login` and this window uses that ticket.
pub fn connection(settings: &BTreeMap<String, String>) -> Result<Config, String> {
    let resolved = ResolvedConnection::resolve_ticket_only(settings)?;
    // ponytail: keep the preview's explicit proxy refusal until the GPUI query
    // path routes sessions through `open_with_proxy_and_cancel_report`.
    if resolved.proxy.is_some() {
        return Err("FORCECRAFT_PROXY is set, but this preview cannot use a proxy yet".into());
    }
    resolved.into_read_only_config()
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

struct Sink {
    listing: Listing,
    bytes: usize,
    cancel: CancelToken,
}

impl Sink {
    fn notice(&mut self, text: &str) {
        self.listing.notice.get_or_insert_with(|| display(text));
    }
}

impl Ui for Sink {
    fn line(&mut self, text: &str, error: bool) {
        if error {
            self.notice(text);
        }
    }

    fn text(&mut self, data: &[u8]) {
        let Ok(record) = serde_json::from_slice::<serde_json::Value>(data) else {
            return;
        };
        let field = |name: &str| display(record[name].as_str().unwrap_or_default());
        if record["depotFile"].is_null() || self.listing.truncated {
            return;
        }
        self.bytes += data.len();
        if self.listing.rows.len() == MAX_ROWS || self.bytes > MAX_BYTES {
            self.listing.truncated = true;
            // A server that ignores `-m` must not keep the worker busy.
            self.cancel.cancel();
            return;
        }
        self.listing.rows.push(Row {
            path: field("depotFile"),
            rev: field("depotRev"),
            action: field("action"),
            change: field("change"),
            filetype: field("type"),
        });
    }

    fn error_text(&mut self, data: &[u8]) {
        let record: serde_json::Value = serde_json::from_slice(data).unwrap_or_default();
        if let Some(text) = record["error"].as_str().or(record["warning"].as_str()) {
            self.notice(text);
        }
    }

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, _prompt: &str) -> Result<String, String> {
        Err("the server asked for a password; run `fcc login`, then load again".into())
    }
}

/// Server text is shown on single-line rows; make control characters visible.
fn display(text: &str) -> String {
    text.trim_end().replace(char::is_control, "\u{fffd}")
}

/// Blocks on the network. Call it from a background thread. A cancelled query
/// returns [`net::CANCELLED`].
pub fn list(cfg: &Config, path: &str, cancel: &CancelToken) -> Result<Listing, String> {
    let mut sink = Sink {
        listing: Listing::default(),
        bytes: 0,
        cancel: cancel.clone(),
    };
    // One extra row tells a full window apart from a cut one.
    let args = ["-m".into(), (MAX_ROWS + 1).to_string(), path.into()];
    let result = Session::open_with_cancel(cfg, &mut sink, Some(cancel.clone())).and_then(|s| {
        s.with_output(OutputOptions {
            format: Format::Json,
            ..Default::default()
        })
        .run("user-files", &args)
    });
    let listing = sink.listing;
    if listing.truncated {
        return Ok(listing);
    }
    if cancel.is_cancelled() {
        return Err(net::cancelled_message());
    }
    if result?.error {
        return Err(listing
            .notice
            .unwrap_or_else(|| "the server refused the request".into()));
    }
    Ok(listing)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use forcecraft_client::net::{ServerAddr, TicketStoreMode};
    use forcecraft_client::protocol::{decode, encode, Message};
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::thread::JoinHandle;

    pub fn test_config(port: u16) -> Config {
        let missing = PathBuf::from("/nonexistent/forcecraft-gpui-test");
        Config {
            addr: ServerAddr::parse(&format!("127.0.0.1:{port}")).unwrap(),
            tickets: missing.clone(),
            trust: missing,
            ticket_store: TicketStoreMode::File,
            ca_file: None,
            ..connection(&BTreeMap::new()).unwrap()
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

    /// Accept one session, hand its command to `reply`, then release it.
    pub fn serve(
        reply: impl FnOnce(&Message, &mut TcpStream) + Send + 'static,
    ) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            decode(&mut stream).unwrap().unwrap();
            send(&mut stream, &message(&[("func", "protocol")]));
            let command = decode(&mut stream).unwrap().unwrap();
            reply(&command, &mut stream);
            send(&mut stream, &message(&[("func", "release")]));
            let _ = decode(&mut stream);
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
        let listing = list(&test_config(port), "//depot/...", &CancelToken::new()).unwrap();
        server.join().unwrap();
        assert!(!listing.truncated);
        assert_eq!(
            listing.rows,
            [Row {
                path: "//depot/7.txt".into(),
                rev: "#3".into(),
                action: "edit".into(),
                change: "change 12".into(),
                filetype: "text".into(),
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
        let listing = list(&test_config(port), "//...", &CancelToken::new()).unwrap();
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
        let error = list(&test_config(port), "//...", &cancel).unwrap_err();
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
        let error = list(&test_config(port), "//...", &CancelToken::new()).unwrap_err();
        assert_eq!(error, "No access.\u{fffd}[31m");
        server.join().unwrap();

        let (port, server) = serve(|_, stream| {
            send(stream, &message(&[("func", "client-Prompt")]));
        });
        let error = list(&test_config(port), "//...", &CancelToken::new()).unwrap_err();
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
        let result = list(&test_config(port), "//...", &CancelToken::new());
        server.join().unwrap();
        let kept = std::fs::read_to_string(&victim);
        std::fs::remove_file(&victim).unwrap();
        assert_eq!(kept.unwrap(), "keep");
        assert!(result.is_err());
    }

    #[test]
    fn connection_stays_safe_and_paths_are_depot_only() {
        let settings = |name: &str, value: &str| BTreeMap::from([(name.into(), value.into())]);
        let cfg = connection(&settings("P4PASSWD", "secret")).unwrap();
        assert!(!cfg.insecure && cfg.password.is_none() && cfg.cwd.is_empty());
        let cfg = connection(&settings("FCCPASSWD", "secret")).unwrap();
        assert!(!cfg.insecure && cfg.password.is_none() && cfg.cwd.is_empty());

        let http_err = connection(&settings("FORCECRAFT_PROXY", "http://127.0.0.1:1"))
            .err()
            .expect("HTTP proxy must be refused");
        assert!(http_err.contains("FORCECRAFT_PROXY"), "{http_err}");
        let socks_err = connection(&settings("FORCECRAFT_PROXY", "socks5://127.0.0.1:1080"))
            .err()
            .expect("SOCKS5 proxy must be refused");
        assert!(socks_err.contains("FORCECRAFT_PROXY"), "{socks_err}");
        assert!(connection(&settings("FORCECRAFT_PROXY", "none")).is_ok());
        assert!(connection(&settings("FORCECRAFT_PROXY", "off")).is_ok());
        assert!(connection(&settings("P4HOST", "bad host")).is_err());
        assert!(connection(&settings("P4CHARSET", "cp1252")).is_err());

        assert!(depot_path("//depot/main/...").is_ok());
        for bad in ["-e", "", "/etc/passwd", "main/...", "//depot/\n"] {
            assert!(depot_path(bad).is_err(), "{bad:?}");
        }
    }
}
