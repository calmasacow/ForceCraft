//! Golden records for the machine-readable client output formats.
//!
//! Each case runs a real session against a small loopback server that sends the
//! same record shapes the ForceCraft server produces. The expected bytes live in
//! `tests/golden/`; JSON cases are also parsed line by line so a malformed
//! record fails even if the byte comparison is updated carelessly.

use forcecraft_client::net::{ServerAddr, TicketStoreMode};
use forcecraft_client::output::{Format, OutputOptions};
use forcecraft_client::protocol::{decode, encode, Message};
use forcecraft_client::session::{Config, PrintRange, Session};
use forcecraft_client::ui::Ui;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

struct CaptureUi {
    out: Vec<u8>,
    err: Vec<u8>,
}

impl Ui for CaptureUi {
    fn line(&mut self, text: &str, error: bool) {
        let target = if error { &mut self.err } else { &mut self.out };
        let _ = writeln!(target, "{text}");
    }

    fn text(&mut self, data: &[u8]) {
        self.out.extend_from_slice(data);
    }

    fn error_text(&mut self, data: &[u8]) {
        self.err.extend_from_slice(data);
    }

    fn debug(&mut self, text: &str) {
        let _ = writeln!(self.err, "{text}");
    }

    fn password(&mut self, _prompt: &str) -> Result<String, String> {
        Ok(String::new())
    }
}

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(name)
}

fn send(stream: &mut TcpStream, message: &Message) {
    stream.write_all(&encode(message)).unwrap();
    stream.flush().unwrap();
}

fn record(code: &str, format: &str, fields: &[(&str, &str)]) -> Message {
    let mut message = Message::new();
    message.put("code0", code).put("fmt0", format);
    for (name, value) in fields {
        message.put(*name, *value);
    }
    message.put("func", "client-Message");
    message
}

fn fstat(fields: &[(&str, &str)]) -> Message {
    let mut message = Message::new();
    for (name, value) in fields {
        message.put(*name, *value);
    }
    message.put("func", "client-FstatInfo");
    message
}

fn output(data: &[u8]) -> Message {
    let mut message = Message::new();
    message
        .put("data", data)
        .put("commit", "")
        .put("func", "client-OutputText");
    message
}

fn release() -> Message {
    let mut message = Message::new();
    message.put("func", "release");
    message
}

fn unique_suffix() -> String {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    format!("{}-{nonce}", std::process::id())
}

fn run_case(
    func: &str,
    args: &[&str],
    format: Format,
    messages: Vec<Message>,
) -> (Vec<u8>, Vec<u8>, bool) {
    run_case_range(func, args, format, false, messages, None)
}

fn run_case_range(
    func: &str,
    args: &[&str],
    format: Format,
    tag: bool,
    messages: Vec<Message>,
    print_range: Option<PrintRange>,
) -> (Vec<u8>, Vec<u8>, bool) {
    let output = OutputOptions {
        format,
        message_tags: false,
        progress: false,
        tag,
        ..OutputOptions::default()
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let expected = func.to_string();
    let (want_tag, want_spec) = output.greeting_fields();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let hello = decode(&mut stream).unwrap().unwrap();
        assert_eq!(hello.func(), Some("protocol"));
        assert_eq!(hello.get(b"tag").is_some(), want_tag, "tag request");
        assert_eq!(
            hello.get(b"specstring").is_some(),
            want_spec,
            "specstring request"
        );
        let mut greeting = Message::new();
        greeting.put("func", "protocol");
        send(&mut stream, &greeting);

        let command = decode(&mut stream).unwrap().unwrap();
        assert_eq!(command.func(), Some(expected.as_str()));
        for message in messages {
            send(&mut stream, &message);
        }
        send(&mut stream, &release());
        // Drain release2 so the test does not race the client's last write.
        let _ = decode(&mut stream);
    });

    let suffix = unique_suffix();
    let temporary = std::env::temp_dir().join(format!("fcc-golden-{suffix}"));
    let _ = std::fs::create_dir_all(&temporary);
    let cfg = Config {
        addr: ServerAddr::parse(&format!("127.0.0.1:{port}")).unwrap(),
        user: "tester".to_string(),
        client: "test-client".to_string(),
        cwd: temporary.to_string_lossy().into_owned(),
        host: "test-host".to_string(),
        insecure: false,
        ca_file: None,
        password: None,
        input_spec: None,
        verbose: false,
        tickets: temporary.join("tickets"),
        ticket_store: TicketStoreMode::File,
        trust: temporary.join("trust"),
        print_output: None,
        print_range,
        ignore_rules: forcecraft_client::utils::IgnoreRules::empty(&temporary),
        charset: forcecraft_client::charset::Charset::Utf8,
    };
    let mut ui = CaptureUi {
        out: Vec::new(),
        err: Vec::new(),
    };
    let outcome = {
        let session = Session::open_with_output(&cfg, &mut ui, output).unwrap();
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        session.run(func, &args).unwrap()
    };
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&temporary);
    (ui.out, ui.err, outcome.error)
}

fn assert_jsonl(bytes: &[u8]) {
    let text = std::str::from_utf8(bytes).expect("JSON records are UTF-8");
    assert!(!text.is_empty(), "JSON output is empty");
    for line in text.lines() {
        let value: serde_json::Value = serde_json::from_str(line).expect("valid JSON line");
        assert!(value.is_object(), "record is not an object: {line}");
    }
}

fn assert_golden(name: &str, actual: &[u8]) {
    let expected = std::fs::read(golden(name)).unwrap();
    assert_eq!(
        String::from_utf8_lossy(actual),
        String::from_utf8_lossy(&expected),
        "golden mismatch for {name}"
    );
}

#[test]
fn files_json_matches_golden() {
    let (out, err, error) = run_case(
        "user-files",
        &["//depot/..."],
        Format::Json,
        vec![record(
            "352327915",
            "%depotFile%%depotRev% - %action% %change% (%type%)",
            &[
                ("depotFile", "//depot/a.txt"),
                ("depotRev", "#1"),
                ("action", "add"),
                ("change", "change 1"),
                ("type", "text"),
            ],
        )],
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_jsonl(&out);
    assert_golden("files.mj.jsonl", &out);
}

#[test]
fn fstat_json_matches_golden() {
    let (out, err, error) = run_case(
        "user-fstat",
        &["//depot/a.txt"],
        Format::Json,
        vec![fstat(&[
            ("depotFile", "//depot/a.txt"),
            ("clientFile", "/ws/a.txt"),
            ("isMapped", ""),
            ("headAction", "add"),
            ("headType", "text"),
            ("headTime", "1700000000"),
            ("headRev", "1"),
            ("headChange", "1"),
            ("headModTime", "1700000000"),
            ("haveRev", "1"),
        ])],
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_jsonl(&out);
    assert_golden("fstat.mj.jsonl", &out);
}

#[test]
fn changes_json_matches_golden() {
    let (out, err, error) = run_case(
        "user-changes",
        &[],
        Format::Json,
        vec![record(
            "352327886",
            "%change% on %date% by %user%@%client%%description%",
            &[
                ("change", "Change 1"),
                ("date", "2026/12/08 12:00:00"),
                ("user", "tester"),
                ("client", "test-client"),
                ("description", " 'seed'"),
            ],
        )],
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_jsonl(&out);
    assert_golden("changes.mj.jsonl", &out);
}

#[test]
fn opened_json_matches_golden() {
    let (out, err, error) = run_case(
        "user-opened",
        &[],
        Format::Json,
        vec![record(
            "352327982",
            "%depotFile%%workRev% - %action% %change% (%type%)",
            &[
                ("depotFile", "//depot/a.txt"),
                ("workRev", "#1"),
                ("action", "edit"),
                ("change", "change 1"),
                ("type", "text"),
            ],
        )],
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_jsonl(&out);
    assert_golden("opened.mj.jsonl", &out);
}

#[test]
fn print_json_keeps_the_header_and_the_payload_records() {
    let (out, err, error) = run_case(
        "user-print",
        &["//depot/a.txt"],
        Format::Json,
        vec![
            record(
                "352327915",
                "%depotFile%%depotRev% - %action% %change% (%type%)",
                &[
                    ("depotFile", "//depot/a.txt"),
                    ("depotRev", "#1"),
                    ("action", "add"),
                    ("change", "change 1"),
                    ("type", "text"),
                ],
            ),
            output(b"hello\n"),
        ],
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_jsonl(&out);
    assert_golden("print.mj.jsonl", &out);
}

#[test]
fn print_offset_and_size_window_each_body() {
    let (out, err, error) = run_case_range(
        "user-print",
        &["--offset", "2", "--size", "4", "//depot/a.txt", "//depot/b.txt"],
        Format::Human,
        false,
        vec![
            output(b"0123456789"),
            // An empty text chunk separates two print bodies and rolls the
            // window back to its starting offset.
            output(b""),
            output(b"abcdefghij"),
        ],
        Some(PrintRange {
            offset: 2,
            size: Some(4),
        }),
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_eq!(String::from_utf8_lossy(&out), "2345cdef");
}

#[test]
fn topology_cli_prints_registered_servers_and_stale_reason() {
    let (out, err, error) = run_case(
        "user-topology",
        &[],
        Format::Human,
        vec![
            record(
                "301998022",
                "%line%",
                &[(
                    "line",
                    "Topology: 2 server(s) registered; metadata only (no promotion, fencing or lock movement).",
                )],
            ),
            record(
                "301998022",
                "%line%",
                &[(
                    "line",
                    "Server: name=commit-a role=commit address=127.0.0.1:1666 epoch=0 cursor=2 lag=0 health=live last_seen=100",
                )],
            ),
            record(
                "301998022",
                "%line%",
                &[(
                    "line",
                    "Server: name=standby-b role=standby address=127.0.0.1:1667 epoch=0 cursor=1 lag=1 health=stale last_seen=40 reason=no heartbeat for 60s (stale after 30s)",
                )],
            ),
        ],
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Topology: 2 server(s) registered"), "{text}");
    assert!(
        text.contains(
            "Server: name=commit-a role=commit address=127.0.0.1:1666 epoch=0 cursor=2 lag=0 health=live"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "Server: name=standby-b role=standby address=127.0.0.1:1667 epoch=0 cursor=1 lag=1 health=stale"
        ),
        "{text}"
    );
    assert!(
        text.contains("reason=no heartbeat for 60s (stale after 30s)"),
        "{text}"
    );
}

#[test]
fn tagged_output_matches_golden() {
    let (out, err, error) = run_case(
        "user-files",
        &["//depot/..."],
        Format::Tagged,
        vec![fstat(&[
            ("depotFile", "//depot/a.txt"),
            ("rev", "1"),
            ("change", "1"),
            ("action", "add"),
            ("type", "text"),
            ("time", "1700000000"),
            ("otherOpen", "1"),
        ])],
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_golden("files.ztag.txt", &out);
}

fn run_case_tagged(
    func: &str,
    args: &[&str],
    format: Format,
    messages: Vec<Message>,
) -> (Vec<u8>, Vec<u8>, bool) {
    run_case_range(func, args, format, true, messages, None)
}

#[test]
fn tagged_fields_are_sorted_json_without_markers() {
    let (out, err, error) = run_case_tagged(
        "user-files",
        &["//depot/..."],
        Format::Json,
        vec![fstat(&[
            ("depotFile", "//depot/a.txt"),
            ("rev", "1"),
            ("specFormatted", ""),
            ("specdef", "ignored"),
            ("func", "client-FstatInfo"),
        ])],
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_jsonl(&out);
    assert_eq!(
        String::from_utf8_lossy(&out),
        "{\"depotFile\":\"//depot/a.txt\",\"rev\":\"1\"}\n"
    );
}

#[test]
fn error_records_match_golden_and_follow_stream_rules() {
    let (out, err, error) = run_case(
        "user-files",
        &["//depot/missing"],
        Format::Json,
        vec![record("805306368", "Access denied.", &[])],
    );
    assert!(error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    assert_jsonl(&out);
    assert_golden("error.mj.jsonl", &out);

    let (out, err, error) = run_case(
        "user-files",
        &["//depot/missing"],
        Format::Tagged,
        vec![record("805306368", "Access denied.", &[])],
    );
    assert!(error);
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
    assert_golden("error.ztag.txt", &err);
}

#[test]
fn marshalled_files_match_the_python_compatibility_golden() {
    let (out, err, error) = run_case_range(
        "user-files",
        &["//depot/..."],
        Format::Marshalled,
        true,
        vec![fstat(&[
            ("depotFile", "//depot/a.txt"),
            ("rev", "1"),
            ("change", "1"),
            ("action", "add"),
            ("type", "text"),
            ("time", "1700000000"),
        ])],
        None,
    );
    assert!(!error);
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    let expected = std::fs::read(golden("files.gm.bin")).unwrap();
    assert_eq!(out, expected, "marshal golden mismatch");
}
