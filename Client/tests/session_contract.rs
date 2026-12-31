//! Public session contract for output, failure, and cancellation.
//!
//! Each case speaks the real client session to a loopback peer. Nothing here
//! dials an external service, reads credentials, or changes process environment.
//! Every accept, read, and session call is bounded so a stuck peer fails the
//! case instead of hanging the run.

use forcecraft_client::charset::Charset;
use forcecraft_client::net::{CancelToken, ServerAddr, TicketStoreMode};
use forcecraft_client::output::{Format, OutputOptions};
use forcecraft_client::protocol::{decode, encode, Message};
use forcecraft_client::session::{Config, PrintRange, RunFailure, Session};
use forcecraft_client::ui::Ui;
use forcecraft_client::utils::IgnoreRules;
use serde_json::{Map, Value};
use std::io::{ErrorKind, Write};
use std::net::{TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const SERVER_BOUND: Duration = Duration::from_secs(2);
const CLIENT_BOUND: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
struct Capture {
    info: Vec<String>,
    warnings: Vec<String>,
    errors: Vec<String>,
    text_chunks: Vec<Vec<u8>>,
    error_text: Vec<u8>,
    debug: Vec<String>,
}

impl Ui for Capture {
    fn line(&mut self, text: &str, error: bool) {
        if error {
            self.errors.push(text.to_string());
        } else {
            self.info.push(text.to_string());
        }
    }

    fn text(&mut self, data: &[u8]) {
        self.text_chunks.push(data.to_vec());
    }

    fn error_text(&mut self, data: &[u8]) {
        self.error_text.extend_from_slice(data);
    }

    fn warning(&mut self, text: &str) {
        self.warnings.push(text.to_string());
    }

    fn debug(&mut self, text: &str) {
        self.debug.push(text.to_string());
    }

    fn password(&mut self, prompt: &str) -> Result<String, String> {
        Err(format!("unexpected password prompt: {prompt}"))
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fcc-session-contract-{}-{label}-{n}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn config(port: u16, root: &Path) -> Config {
    Config {
        addr: ServerAddr::parse(&format!("127.0.0.1:{port}")).unwrap(),
        user: "tester".to_string(),
        client: "test-client".to_string(),
        cwd: root.to_string_lossy().into_owned(),
        host: "test-host".to_string(),
        insecure: false,
        ca_file: None,
        password: None,
        input_spec: None,
        verbose: false,
        tickets: root.join("tickets"),
        ticket_store: TicketStoreMode::File,
        trust: root.join("trust"),
        print_output: None,
        print_range: None,
        ignore_rules: IgnoreRules::empty(root),
        charset: Charset::Utf8,
    }
}

fn human(progress: bool) -> OutputOptions {
    OutputOptions {
        format: Format::Human,
        message_tags: false,
        progress,
    }
}

fn machine(format: Format) -> OutputOptions {
    OutputOptions {
        format,
        message_tags: false,
        progress: false,
    }
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn server_message(code: &str, fmt: &str, fields: &[(&str, &str)]) -> Message {
    let mut message = Message::new();
    message.put("code0", code).put("fmt0", fmt);
    for (name, value) in fields {
        message.put(*name, *value);
    }
    message.put("func", "client-Message");
    message
}

fn payload(func: &str, data: &[u8]) -> Message {
    let mut message = Message::new();
    message.put("data", data).put("func", func);
    message
}

fn spec_frame(text: &str) -> Message {
    let mut message = Message::new();
    message.put("data", text).put("func", "client-OutputData");
    message
}

enum Script {
    Talk(Vec<Message>),
    DropAfterCommand,
    DropAfterGreeting,
    Hold,
    /// Publish one sync file, leave the next body in a part, then wait.
    PartialSync {
        first_path: String,
        first_body: Vec<u8>,
        second_path: String,
        second_body: Vec<u8>,
    },
}

struct Loopback {
    port: u16,
    ready: Option<Receiver<()>>,
    done: Receiver<Result<(), String>>,
}

impl Loopback {
    fn ready(&self) {
        self.ready
            .as_ref()
            .expect("this peer signals readiness")
            .recv_timeout(CLIENT_BOUND)
            .expect("loopback peer did not become ready within the bound");
    }

    fn finish(self) {
        match self.done.recv_timeout(CLIENT_BOUND) {
            Ok(Ok(())) => {}
            Ok(Err(message)) => panic!("loopback peer failed: {message}"),
            Err(_) => panic!("loopback peer exceeded {CLIENT_BOUND:?}"),
        }
    }
}

fn spawn(
    root: &Path,
    func: &'static str,
    command_args: &'static [&'static str],
    script: Script,
) -> Loopback {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let cwd = root.to_string_lossy().into_owned();
    let (ready_tx, ready_rx) = mpsc::channel();
    let ready = matches!(script, Script::Hold | Script::PartialSync { .. }).then_some(ready_rx);
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let result = peer(listener, &cwd, func, command_args, script, ready_tx);
        let _ = done_tx.send(result);
    });
    Loopback {
        port,
        ready,
        done: done_rx,
    }
}

fn peer(
    listener: TcpListener,
    cwd: &str,
    func: &str,
    command_args: &[&str],
    script: Script,
    ready: mpsc::Sender<()>,
) -> Result<(), String> {
    let mut stream = accept_within(listener)?;
    let hello = recv(&mut stream)?;
    if hello.func() != Some("protocol") {
        return Err(format!(
            "expected a protocol greeting, got {:?}",
            hello.func()
        ));
    }
    if matches!(script, Script::DropAfterGreeting) {
        return Ok(());
    }
    let mut reply = Message::new();
    reply.put("func", "protocol");
    send(&mut stream, &reply)?;
    let command = recv(&mut stream)?;
    if command.func() != Some(func) {
        return Err(format!("expected {func}, got {:?}", command.func()));
    }
    if command.get_str("user") != Some("tester")
        || command.get_str("client") != Some("test-client")
        || command.get_str("host") != Some("test-host")
        || command.get_str("cwd") != Some(cwd)
    {
        return Err(format!(
            "command identity user={:?} client={:?} host={:?} cwd={:?}",
            command.get_str("user"),
            command.get_str("client"),
            command.get_str("host"),
            command.get_str("cwd")
        ));
    }
    let actual = command
        .args()
        .iter()
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect::<Vec<_>>();
    let expected = command_args
        .iter()
        .map(|arg| (*arg).to_string())
        .collect::<Vec<_>>();
    if actual != expected {
        return Err(format!("args {actual:?} != {expected:?}"));
    }
    match script {
        Script::Talk(frames) => {
            for frame in &frames {
                send(&mut stream, frame)?;
            }
            let mut release = Message::new();
            release.put("func", "release");
            send(&mut stream, &release)?;
            match decode(&mut stream) {
                Ok(Some(message)) if message.func() == Some("release2") => Ok(()),
                Ok(Some(message)) => Err(format!("expected release2, got {:?}", message.func())),
                Ok(None) => Err("client closed before release2".to_string()),
                Err(error) => Err(format!("reading release2: {error}")),
            }
        }
        Script::DropAfterCommand => Ok(()),
        Script::DropAfterGreeting => unreachable!("greeting drop returned above"),
        Script::Hold => {
            ready
                .send(())
                .map_err(|_| "ready listener dropped".to_string())?;
            wait_until_closed(&mut stream)
        }
        Script::PartialSync {
            first_path,
            first_body,
            second_path,
            second_body,
        } => {
            let first_digest = forcecraft_client::session::md5_hex(&first_body);
            let second_digest = forcecraft_client::session::md5_hex(&second_body);
            send(
                &mut stream,
                &sync_open(&first_path, first_body.len() as u64, &first_digest),
            )?;
            send(&mut stream, &sync_write(&first_body))?;
            send(&mut stream, &sync_close())?;
            send(
                &mut stream,
                &sync_open(&second_path, second_body.len() as u64, &second_digest),
            )?;
            send(&mut stream, &sync_write(&second_body))?;
            let mut flush = Message::new();
            flush
                .put("himark", "0")
                .put("fseq", "1")
                .put("func", "flush1");
            send(&mut stream, &flush)?;
            let answer = recv(&mut stream)?;
            if answer.func() != Some("flush2") {
                return Err(format!("expected flush2, got {:?}", answer.func()));
            }
            ready
                .send(())
                .map_err(|_| "ready listener dropped".to_string())?;
            wait_until_closed(&mut stream)
        }
    }
}

fn accept_within(listener: TcpListener) -> Result<TcpStream, String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let started = Instant::now();
    let (stream, _) = loop {
        match listener.accept() {
            Ok(pair) => break pair,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if started.elapsed() > SERVER_BOUND {
                    return Err("no session connected within the bound".to_string());
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    stream
        .set_nonblocking(false)
        .map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(SERVER_BOUND))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(SERVER_BOUND))
        .map_err(|error| error.to_string())?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

fn wait_until_closed(stream: &mut TcpStream) -> Result<(), String> {
    match decode(stream) {
        Ok(None) => Ok(()),
        Ok(Some(message)) => Err(format!(
            "held peer received an unexpected frame {:?}",
            message.func()
        )),
        Err(error)
            if error.kind() == ErrorKind::TimedOut || error.kind() == ErrorKind::WouldBlock =>
        {
            Err("client stayed connected until the bound".to_string())
        }
        Err(_) => Ok(()),
    }
}

fn recv(stream: &mut TcpStream) -> Result<Message, String> {
    match decode(stream) {
        Ok(Some(message)) => Ok(message),
        Ok(None) => Err("peer closed the connection".to_string()),
        Err(error) => Err(error.to_string()),
    }
}

fn send(stream: &mut TcpStream, message: &Message) -> Result<(), String> {
    stream
        .write_all(&encode(message))
        .map_err(|error| error.to_string())?;
    stream.flush().map_err(|error| error.to_string())
}

fn within<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(work));
        let _ = tx.send(result);
    });
    match rx.recv_timeout(CLIENT_BOUND) {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => panic!("session call panicked"),
        Err(_) => panic!("session call exceeded {CLIENT_BOUND:?}"),
    }
}

fn json_records(bytes: &[u8]) -> Vec<Map<String, Value>> {
    let text = std::str::from_utf8(bytes).expect("machine output is UTF-8");
    if text.is_empty() {
        return Vec::new();
    }
    assert!(
        text.ends_with('\n'),
        "machine records are newline terminated: {text:?}"
    );
    text.lines()
        .map(|line| {
            let value: Value = serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("invalid JSON line {line:?}: {error}"));
            match value {
                Value::Object(map) => map,
                other => panic!("JSON record is not an object: {other}"),
            }
        })
        .collect()
}

fn json_field<'a>(record: &'a Map<String, Value>, key: &str) -> &'a str {
    record
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("missing string field {key} in {record:?}"))
}

fn must_err<T, E>(result: Result<T, E>, what: &str) -> E {
    match result {
        Err(error) => error,
        Ok(_) => panic!("{what}"),
    }
}

fn transport_message(failure: RunFailure) -> String {
    match failure {
        RunFailure::Transport(message) => message,
        RunFailure::Cancelled(report) => {
            panic!("a transport failure was reported as a cancel: {report:?}")
        }
    }
}

#[test]
fn human_messages_keep_warnings_off_the_error_flag() {
    let scratch = Scratch::new("human-warn");
    let peer = spawn(
        scratch.path(),
        "user-info",
        &["//depot/readme.txt"],
        Script::Talk(vec![
            server_message("285219960", "User %user% logged in.", &[("user", "tester")]),
            server_message("285219960", "", &[]),
            server_message("554768749", "%file% is locked.", &[("file", "readme.txt")]),
        ]),
    );
    let cfg = config(peer.port, scratch.path());
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&cfg, &mut ui)
            .map(|session| session.with_output(human(false)))
            .and_then(|session| session.run("user-info", &args(&["//depot/readme.txt"])));
        (result, ui)
    });
    peer.finish();
    let outcome = result.expect("a warning still completes the session");
    assert!(!outcome.error);
    assert!(outcome.spec.is_none());
    assert!(outcome.dvcs.is_none());
    assert_eq!(ui.info, vec!["User tester logged in.".to_string()]);
    assert_eq!(ui.warnings, vec!["readme.txt is locked.".to_string()]);
    assert!(ui.errors.is_empty());
    assert!(ui.text_chunks.is_empty());
    assert!(ui.error_text.is_empty());
    assert!(ui.debug.is_empty());
}

#[test]
fn an_error_message_sets_the_flag_without_failing_the_session() {
    let scratch = Scratch::new("human-error");
    let peer = spawn(
        scratch.path(),
        "user-info",
        &[],
        Script::Talk(vec![
            server_message("285219960", "ticket expires in 12 hours", &[]),
            server_message("805306368", "Access denied.", &[]),
        ]),
    );
    let cfg = config(peer.port, scratch.path());
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&cfg, &mut ui).and_then(|session| session.run("user-info", &[]));
        (result, ui)
    });
    peer.finish();
    let outcome = result.expect("a server error record is an outcome, not a transport failure");
    assert!(outcome.error);
    assert_eq!(ui.info, vec!["ticket expires in 12 hours".to_string()]);
    assert_eq!(ui.errors, vec!["Access denied.".to_string()]);
    assert!(ui.warnings.is_empty());
}

#[test]
fn json_warning_is_stderr_and_the_command_succeeds() {
    let scratch = Scratch::new("json-warn");
    let peer = spawn(
        scratch.path(),
        "user-fstat",
        &["//depot/readme.txt"],
        Script::Talk(vec![server_message(
            "554768749",
            "%file% is locked.",
            &[("file", "readme.txt")],
        )]),
    );
    let cfg = config(peer.port, scratch.path());
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&cfg, &mut ui)
            .map(|session| session.with_output(machine(Format::Json)))
            .and_then(|session| session.run("user-fstat", &args(&["//depot/readme.txt"])));
        (result, ui)
    });
    peer.finish();
    let outcome = result.expect("json warning completes");
    assert!(!outcome.error);
    assert!(ui.text_chunks.is_empty());
    let stderr = json_records(&ui.error_text);
    assert_eq!(stderr.len(), 1);
    assert_eq!(json_field(&stderr[0], "recordType"), "warning");
    assert_eq!(json_field(&stderr[0], "severity"), "warning");
    assert_eq!(json_field(&stderr[0], "warning"), "readme.txt is locked.");
    assert_eq!(json_field(&stderr[0], "serverCode"), "554768749");
    assert_eq!(json_field(&stderr[0], "file"), "readme.txt");
    assert!(!stderr[0].contains_key("message"));
}

#[test]
fn json_error_and_payloads_keep_each_stream_parsable() {
    let scratch = Scratch::new("json-mix");
    let binary = [0xff, 0x00, 0x01];
    let peer = spawn(
        scratch.path(),
        "user-print",
        &["//depot/a.txt"],
        Script::Talk(vec![
            server_message("285219960", "User %user% logged in.", &[("user", "tester")]),
            server_message("554768749", "%file% is locked.", &[("file", "readme.txt")]),
            server_message("805306368", "Access denied.", &[]),
            payload("client-OutputText", b"left\nright"),
            payload("client-OutputBinary", &binary),
        ]),
    );
    let cfg = config(peer.port, scratch.path());
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&cfg, &mut ui)
            .map(|session| session.with_output(machine(Format::Json)))
            .and_then(|session| session.run("user-print", &args(&["//depot/a.txt"])));
        (result, ui)
    });
    peer.finish();
    let outcome = result.expect("mixed json records complete the session");
    assert!(outcome.error);
    assert!(ui.info.is_empty());
    assert!(ui.warnings.is_empty());
    assert!(ui.errors.is_empty());

    let stdout = json_records(&ui.text_chunks.concat());
    assert_eq!(stdout.len(), 3, "stdout records: {stdout:?}");
    assert_eq!(json_field(&stdout[0], "recordType"), "message");
    assert_eq!(json_field(&stdout[0], "serverCode"), "285219960");
    assert_eq!(json_field(&stdout[0], "user"), "tester");
    assert_eq!(json_field(&stdout[0], "message"), "User tester logged in.");
    assert_eq!(json_field(&stdout[1], "recordType"), "data");
    assert_eq!(json_field(&stdout[1], "encoding"), "utf8");
    assert_eq!(json_field(&stdout[1], "data"), "left\nright");
    assert_eq!(json_field(&stdout[2], "recordType"), "data");
    assert_eq!(json_field(&stdout[2], "encoding"), "base64");
    assert_eq!(json_field(&stdout[2], "data"), "/wAB");

    let stderr = json_records(&ui.error_text);
    assert_eq!(stderr.len(), 2, "stderr records: {stderr:?}");
    assert_eq!(json_field(&stderr[0], "recordType"), "warning");
    assert_eq!(json_field(&stderr[0], "warning"), "readme.txt is locked.");
    assert_eq!(json_field(&stderr[1], "recordType"), "error");
    assert_eq!(json_field(&stderr[1], "severity"), "error");
    assert_eq!(json_field(&stderr[1], "error"), "Access denied.");
    assert_eq!(json_field(&stderr[1], "serverCode"), "805306368");
    assert!(!stderr[1].contains_key("message"));
}

#[test]
fn tagged_error_keeps_field_order_on_stderr() {
    let scratch = Scratch::new("tagged-error");
    let peer = spawn(
        scratch.path(),
        "user-info",
        &[],
        Script::Talk(vec![server_message("805306368", "Access denied.", &[])]),
    );
    let cfg = config(peer.port, scratch.path());
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&cfg, &mut ui)
            .map(|session| session.with_output(machine(Format::Tagged)))
            .and_then(|session| session.run("user-info", &[]));
        (result, ui)
    });
    peer.finish();
    let outcome = result.expect("tagged error completes");
    assert!(outcome.error);
    assert!(ui.text_chunks.is_empty());
    assert_eq!(
        std::str::from_utf8(&ui.error_text).unwrap(),
        "recordType error\nseverity error\nerror Access denied.\nserverCode 805306368\n\n"
    );
}

#[test]
fn text_and_spec_stay_on_their_own_channels() {
    let scratch = Scratch::new("spec");
    let spec = "Client:\ttest-client\n\nRoot:\t/work\n\n";
    let peer = spawn(
        scratch.path(),
        "user-client",
        &["-o"],
        Script::Talk(vec![
            payload("client-OutputText", b"raw-bytes\n"),
            spec_frame(spec),
        ]),
    );
    let cfg = config(peer.port, scratch.path());
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&cfg, &mut ui)
            .and_then(|session| session.run("user-client", &args(&["-o"])));
        (result, ui)
    });
    peer.finish();
    let outcome = result.expect("spec output completes");
    assert!(!outcome.error);
    assert_eq!(outcome.spec.as_deref(), Some(spec));
    assert_eq!(ui.text_chunks, vec![b"raw-bytes\n".to_vec()]);
    assert!(ui.info.is_empty());
    assert!(ui.warnings.is_empty());
    assert!(ui.errors.is_empty());
    assert!(ui.error_text.is_empty());
}

#[test]
fn print_window_trims_each_body_and_keeps_status_lines() {
    let scratch = Scratch::new("print-window");
    let peer = spawn(
        scratch.path(),
        "user-print",
        &["//depot/a.txt"],
        Script::Talk(vec![
            server_message("352327915", "//depot/a.txt#1", &[]),
            payload("client-OutputText", b"abcdefghij"),
            payload("client-OutputText", b"ZZZZ"),
            payload("client-OutputText", b""),
            payload("client-OutputText", b"0123456789"),
            server_message("352327915", "//depot/b.txt#1", &[]),
            payload("client-OutputText", b"abcdefghij"),
        ]),
    );
    let mut cfg = config(peer.port, scratch.path());
    cfg.print_range = Some(PrintRange {
        offset: 2,
        size: Some(3),
    });
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&cfg, &mut ui)
            .and_then(|session| session.run("user-print", &args(&["//depot/a.txt"])));
        (result, ui)
    });
    peer.finish();
    let outcome = result.expect("windowed print completes");
    assert!(!outcome.error);
    assert_eq!(
        ui.info,
        vec!["//depot/a.txt#1".to_string(), "//depot/b.txt#1".to_string()]
    );
    assert_eq!(
        ui.text_chunks,
        vec![b"cde".to_vec(), b"234".to_vec(), b"cde".to_vec()]
    );
}

#[test]
fn transfer_progress_stays_on_the_debug_sink() {
    let scratch = Scratch::new("progress");
    let body = b"progress-body\n";
    let path = scratch.path().join("note.txt");
    let path_text = path.to_string_lossy().into_owned();
    let digest = forcecraft_client::session::md5_hex(body);
    let size = body.len() as u64;
    let frames = || {
        vec![
            sync_open(&path_text, size, &digest),
            sync_write(body),
            sync_close(),
        ]
    };

    let loud = spawn(
        scratch.path(),
        "user-sync",
        &["//depot/note.txt"],
        Script::Talk(frames()),
    );
    let loud_cfg = config(loud.port, scratch.path());
    let (loud_result, loud_ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&loud_cfg, &mut ui)
            .map(|session| session.with_output(human(true)))
            .and_then(|session| session.run("user-sync", &args(&["//depot/note.txt"])));
        (result, ui)
    });
    loud.finish();
    let loud_outcome = loud_result.expect("progress sync completes");
    assert!(!loud_outcome.error);
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert!(loud_ui.text_chunks.is_empty());
    assert!(loud_ui.info.is_empty());
    assert!(loud_ui.errors.is_empty());
    assert_eq!(
        loud_ui.debug,
        vec![
            format!("progress: {path_text}: downloading ({size} bytes)"),
            format!("progress: {path_text}: {size}/{size} bytes"),
            format!("progress: {path_text}: complete ({size} bytes)"),
        ]
    );

    let quiet = spawn(
        scratch.path(),
        "user-sync",
        &["//depot/note.txt"],
        Script::Talk(frames()),
    );
    let quiet_cfg = config(quiet.port, scratch.path());
    let (quiet_result, quiet_ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open(&quiet_cfg, &mut ui)
            .and_then(|session| session.run("user-sync", &args(&["//depot/note.txt"])));
        (result, ui)
    });
    quiet.finish();
    let quiet_outcome = quiet_result.expect("quiet sync completes");
    assert!(!quiet_outcome.error);
    assert_eq!(std::fs::read(&path).unwrap(), body);
    assert!(quiet_ui.debug.is_empty());
    assert!(quiet_ui.text_chunks.is_empty());
}

fn sync_open(path: &str, size: u64, digest: &str) -> Message {
    let mut message = Message::new();
    message
        .put("path", path)
        .put("fileType", "text")
        .put("perms", "rw")
        .put("fileSize", size.to_string())
        .put("digest", digest)
        .put("handle", "sync")
        .put("func", "client-OpenFile");
    message
}

fn sync_write(data: &[u8]) -> Message {
    let mut message = Message::new();
    message
        .put("data", data)
        .put("handle", "sync")
        .put("func", "client-WriteFile");
    message
}

fn sync_close() -> Message {
    let mut message = Message::new();
    message
        .put("handle", "sync")
        .put("func", "client-CloseFile");
    message
}

#[test]
fn a_dropped_peer_stays_a_transport_failure_with_a_live_token() {
    let scratch = Scratch::new("drop-run");
    let report_peer = spawn(scratch.path(), "user-info", &[], Script::DropAfterCommand);
    let report_cfg = config(report_peer.port, scratch.path());
    let report_token = CancelToken::new();
    let (report, _) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open_with_cancel_report(&report_cfg, &mut ui, Some(report_token))
            .and_then(|session| session.run_cancellable("user-info", &[]));
        (result, ui)
    });
    report_peer.finish();
    let failure = must_err(report, "a dropped peer fails the session");
    assert_eq!(transport_message(failure), "server closed the connection");

    let run_peer = spawn(scratch.path(), "user-info", &[], Script::DropAfterCommand);
    let run_cfg = config(run_peer.port, scratch.path());
    let run_token = CancelToken::new();
    assert!(!run_token.is_cancelled());
    let (run, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open_with_cancel(&run_cfg, &mut ui, Some(run_token))
            .and_then(|session| session.run("user-info", &[]));
        (result, ui)
    });
    run_peer.finish();
    let message = must_err(run, "a dropped peer fails the session");
    assert_eq!(message, "server closed the connection");
    assert_ne!(message, forcecraft_client::net::CANCELLED);
    assert!(ui.info.is_empty());
    assert!(ui.errors.is_empty());
}

#[test]
fn a_closed_handshake_stays_a_transport_failure_with_a_live_token() {
    // The greeting is answered together with the first command, so the command
    // is what fails.
    let scratch = Scratch::new("handshake");
    let peer = spawn(scratch.path(), "user-info", &[], Script::DropAfterGreeting);
    let cfg = config(peer.port, scratch.path());
    let result = within(move || {
        let mut ui = Capture::default();
        Session::open_with_cancel_report(&cfg, &mut ui, Some(CancelToken::new()))
            .and_then(|session| session.run_cancellable("user-info", &[]))
            .map(|_| ())
    });
    peer.finish();
    let message = transport_message(must_err(result, "a closed handshake fails the command"));
    assert_ne!(message, forcecraft_client::net::CANCELLED);
}

#[test]
fn a_pre_cancelled_token_reports_an_empty_cancel_and_does_not_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let scratch = Scratch::new("pre-cancel");
    let cfg = config(port, scratch.path());
    let token = CancelToken::new();
    token.cancel();

    let mut ui = Capture::default();
    match Session::open_with_cancel_report(&cfg, &mut ui, Some(token.clone())) {
        Err(RunFailure::Cancelled(report)) => {
            assert_eq!(report.command, "");
            assert!(report.transferred.is_empty());
            assert_eq!(report.transferred_bytes, 0);
            assert_eq!(report.partial_bytes, 0);
            assert!(report.uploaded.is_empty());
            assert_eq!(report.uploaded_bytes, 0);
            assert!(report.commit_requested.is_none());
            assert!(!report.may_have_committed());
        }
        Err(RunFailure::Transport(message)) => {
            panic!("a pre-cancelled open is not a transport failure: {message}")
        }
        Ok(_) => panic!("a pre-cancelled open must fail"),
    }

    let mut ui = Capture::default();
    let message = must_err(
        Session::open_with_cancel(&cfg, &mut ui, Some(token)),
        "collapsed open reports the cancel",
    );
    assert_eq!(message, forcecraft_client::net::CANCELLED);
    match listener.accept() {
        Err(error) if error.kind() == ErrorKind::WouldBlock => {}
        other => panic!("a cancelled open must not connect: {other:?}"),
    }
}

#[test]
fn a_cancel_while_waiting_reports_nothing_applied() {
    let scratch = Scratch::new("cancel-report");
    let peer = spawn(scratch.path(), "user-info", &[], Script::Hold);
    let cfg = config(peer.port, scratch.path());
    let token = CancelToken::new();
    let worker = token.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut ui = Capture::default();
            let result = Session::open_with_cancel_report(&cfg, &mut ui, Some(worker))
                .and_then(|session| session.run_cancellable("user-info", &[]));
            (result, ui)
        }));
        let _ = tx.send(result);
    });
    peer.ready();
    token.cancel();
    let (result, ui) = match rx.recv_timeout(CLIENT_BOUND) {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => panic!("cancelled session panicked"),
        Err(_) => panic!("cancelled session exceeded {CLIENT_BOUND:?}"),
    };
    peer.finish();
    match result {
        Err(RunFailure::Cancelled(report)) => {
            assert_eq!(report.command, "user-info");
            assert!(report.transferred.is_empty());
            assert_eq!(report.transferred_bytes, 0);
            assert_eq!(report.partial_bytes, 0);
            assert!(report.uploaded.is_empty());
            assert_eq!(report.uploaded_bytes, 0);
            assert!(report.commit_requested.is_none());
            assert!(!report.may_have_committed());
        }
        Err(RunFailure::Transport(message)) => {
            panic!("a deliberate stop is not a transport failure: {message}")
        }
        Ok(_) => panic!("a cancelled command must fail"),
    }
    assert!(ui.info.is_empty());
    assert!(ui.warnings.is_empty());
    assert!(ui.errors.is_empty());
    assert!(ui.text_chunks.is_empty());
}

#[test]
fn a_mid_sync_cancel_keeps_the_published_file_and_drops_the_part() {
    let scratch = Scratch::new("cancel-sync");
    let first = scratch.path().join("first.txt");
    let second = scratch.path().join("second.txt");
    let first_body = b"the first file is complete\n".to_vec();
    let second_body = b"the second file stops midway\n".to_vec();
    let peer = spawn(
        scratch.path(),
        "user-sync",
        &["//depot/..."],
        Script::PartialSync {
            first_path: first.to_string_lossy().into_owned(),
            first_body: first_body.clone(),
            second_path: second.to_string_lossy().into_owned(),
            second_body: second_body.clone(),
        },
    );
    let cfg = config(peer.port, scratch.path());
    let token = CancelToken::new();
    let worker = token.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut ui = Capture::default();
            let result = Session::open_with_cancel_report(&cfg, &mut ui, Some(worker))
                .and_then(|session| session.run_cancellable("user-sync", &args(&["//depot/..."])));
            (result, ui)
        }));
        let _ = tx.send(result);
    });
    peer.ready();
    token.cancel();
    let (result, ui) = match rx.recv_timeout(CLIENT_BOUND) {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => panic!("mid-sync cancel panicked"),
        Err(_) => panic!("mid-sync cancel exceeded {CLIENT_BOUND:?}"),
    };
    peer.finish();
    let failure = must_err(result, "the sync must stop");
    match failure {
        RunFailure::Cancelled(report) => {
            assert_eq!(report.command, "user-sync");
            assert_eq!(
                report.transferred,
                vec![first.to_string_lossy().into_owned()]
            );
            assert_eq!(report.transferred_bytes, first_body.len() as u64);
            assert_eq!(report.partial_bytes, second_body.len() as u64);
            assert!(report.uploaded.is_empty());
            assert_eq!(report.uploaded_bytes, 0);
            assert!(report.commit_requested.is_none());
            assert!(!report.may_have_committed());
        }
        RunFailure::Transport(message) => {
            panic!("a deliberate mid-sync stop is not a transport failure: {message}")
        }
    }
    assert_eq!(std::fs::read(&first).unwrap(), first_body);
    assert!(!second.exists(), "an incomplete file is not published");
    let leftovers: Vec<_> = std::fs::read_dir(scratch.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".forcecraft-dl-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "the non-resumable part is removed: {leftovers:?}"
    );
    assert!(ui.text_chunks.is_empty());
}

#[test]
fn run_collapses_that_cancel_to_the_stable_message() {
    let scratch = Scratch::new("cancel-run");
    let peer = spawn(scratch.path(), "user-files", &["//depot/..."], Script::Hold);
    let cfg = config(peer.port, scratch.path());
    let token = CancelToken::new();
    let worker = token.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let mut ui = Capture::default();
            let result = Session::open_with_cancel(&cfg, &mut ui, Some(worker))
                .and_then(|session| session.run("user-files", &args(&["//depot/..."])));
            (result, ui)
        }));
        let _ = tx.send(result);
    });
    peer.ready();
    token.cancel();
    let (result, ui) = match rx.recv_timeout(CLIENT_BOUND) {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => panic!("cancelled run panicked"),
        Err(_) => panic!("cancelled run exceeded {CLIENT_BOUND:?}"),
    };
    peer.finish();
    let message = must_err(result, "run reports the cancel as a string");
    assert_eq!(message, forcecraft_client::net::CANCELLED);
    assert_ne!(message, "server closed the connection");
    assert!(ui.text_chunks.is_empty());
    assert!(ui.errors.is_empty());
}
