//! Command-line option forwarding and structured-output contracts.
//!
//! Each case runs the real `fcc` binary against a loopback peer that speaks the
//! same frames a server does. The peer records the greeting and command frames,
//! so the test checks what leaves the client rather than only its rendering.

use forcecraft_client::protocol::{decode, encode, Message};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::mpsc::{self, Receiver};
use std::thread;

const BIN: &str = env!("CARGO_BIN_EXE_fcc");

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "fcc-cli-parity-{}-{label}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn send(stream: &mut TcpStream, message: &Message) {
    let _ = stream.write_all(&encode(message));
    let _ = stream.flush();
}

fn reply(stream: &mut TcpStream, fields: &[(&str, &str)]) {
    let mut message = Message::new();
    for (name, value) in fields {
        message.put(*name, *value);
    }
    message.put("func", "client-Message");
    send(stream, &message);
}

fn send_fields(
    stream: &mut TcpStream,
    func: &str,
    fields: &[(&str, &str)],
) {
    let mut message = Message::new();
    for (name, value) in fields {
        message.put(*name, *value);
    }
    message.put("func", func);
    send(stream, &message);
}

fn fields_reply(stream: &mut TcpStream, fields: &[(&str, &str)]) {
    send_fields(stream, "client-FstatInfo", fields);
}

fn release(stream: &mut TcpStream) {
    let mut message = Message::new();
    message.put("func", "release");
    send(stream, &message);
}

struct Peer {
    port: u16,
    hello: Receiver<Message>,
    command: Receiver<Message>,
}

fn spawn_peer(reply_with: impl FnOnce(&mut TcpStream) + Send + 'static) -> Peer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (hello_tx, hello_rx) = mpsc::channel();
    let (command_tx, command_rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let hello = decode(&mut stream).unwrap().unwrap();
        let _ = hello_tx.send(hello);
        let mut greeting = Message::new();
        greeting.put("func", "protocol");
        send(&mut stream, &greeting);
        let command = decode(&mut stream).unwrap().unwrap();
        let _ = command_tx.send(command);
        let mut stream = stream;
        reply_with(&mut stream);
        let _ = decode(&mut stream);
    });
    Peer {
        port,
        hello: hello_rx,
        command: command_rx,
    }
}

fn run_cli(scratch: &Scratch, port: u16, args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .current_dir(&scratch.0)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &scratch.0)
        .env("TMPDIR", &scratch.0)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("P4PORT", format!("127.0.0.1:{port}"))
        .env("P4USER", "tester")
        .env("P4CLIENT", "test-client")
        .env("P4TICKETS", scratch.0.join("tickets"))
        .env("P4ENVIRO", scratch.0.join("enviro"))
        .env("P4CONFIG", ".no-config")
        .output()
        .expect("run fcc")
}

fn command_args(message: &Message) -> Vec<String> {
    message
        .args()
        .iter()
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

fn marshal_string(out: &mut Vec<u8>, value: &[u8]) {
    out.push(b's');
    out.extend_from_slice(&(value.len() as i32).to_le_bytes());
    out.extend_from_slice(value);
}

fn marshal_int(out: &mut Vec<u8>, value: u32) {
    out.push(b'i');
    out.extend_from_slice(&(value as i32).to_le_bytes());
}

fn marshal_info(level: u32, text: &str) -> Vec<u8> {
    let mut out = vec![b'{'];
    marshal_string(&mut out, b"code");
    marshal_string(&mut out, b"info");
    marshal_string(&mut out, b"level");
    marshal_int(&mut out, level);
    marshal_string(&mut out, b"data");
    marshal_string(&mut out, text.as_bytes());
    out.push(b'0');
    out
}

#[test]
fn structured_output_requests_fields_and_matches_reference_shapes() {
    let scratch = Scratch::new("structured");
    let fields = [
        ("depotFile", "//depot/a.txt"),
        ("rev", "1"),
        ("func", "client-FstatInfo"),
        ("specFormatted", ""),
        ("specdef", "ignored"),
        ("otherOpen", "1"),
    ];

    // -ztag: tag only, three-dot fields, other* gets the second level and a
    // blank line closes the record.
    let peer = spawn_peer(move |stream| {
        fields_reply(stream, &fields);
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-ztag", "files", "//depot/..."]);
    let hello = peer.hello.recv().unwrap();
    let command = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(hello.get(b"tag").is_some());
    assert!(hello.get(b"specstring").is_none());
    assert_eq!(command.func(), Some("user-files"));
    assert_eq!(command_args(&command), ["//depot/..."]);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "... depotFile //depot/a.txt\n... rev 1\n... ... otherOpen 1\n\n"
    );
    assert!(output.stderr.is_empty());

    // -Mj with -ztag: both protocol variables, sorted JSON strings, markers
    // left out.
    let peer = spawn_peer(move |stream| {
        fields_reply(stream, &fields);
        release(stream);
    });
    let output = run_cli(
        &scratch,
        peer.port,
        &["-Mj", "-ztag", "files", "//depot/..."],
    );
    let hello = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(hello.get(b"tag").is_some());
    assert!(hello.get(b"specstring").is_some());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "{\"depotFile\":\"//depot/a.txt\",\"otherOpen\":\"1\",\"rev\":\"1\"}\n"
    );
    assert!(output.stderr.is_empty());

    // -Mj without -ztag asks for specstring only and renders plain messages as
    // data/level objects.
    let peer = spawn_peer(|stream| {
        reply(
            stream,
            &[
                ("code0", "352327915"),
                ("fmt0", "%depotFile%%rev%"),
                ("depotFile", "//depot/a.txt"),
                ("rev", "#1"),
            ],
        );
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-Mj", "files", "//depot/..."]);
    let hello = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(hello.get(b"tag").is_none());
    assert!(hello.get(b"specstring").is_some());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "{\"data\":\"//depot/a.txt#1\",\"level\":0}\n"
    );

    // -G asks for both and writes marshal dictionaries with the stat marker.
    let peer = spawn_peer(move |stream| {
        fields_reply(stream, &fields);
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-G", "files", "//depot/..."]);
    let hello = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(hello.get(b"tag").is_some());
    assert!(hello.get(b"specstring").is_some());
    let mut expected = vec![b'{'];
    for (name, value) in [
        ("code", "stat"),
        ("depotFile", "//depot/a.txt"),
        ("rev", "1"),
        ("otherOpen", "1"),
    ] {
        marshal_string(&mut expected, name.as_bytes());
        marshal_string(&mut expected, value.as_bytes());
    }
    expected.push(b'0');
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.is_empty());
}

#[test]
fn marshalled_framing_without_tag_does_not_request_fields() {
    let scratch = Scratch::new("mg");
    let peer = spawn_peer(|stream| {
        reply(
            stream,
            &[
                ("code0", "285219960"),
                ("fmt0", "User %user% logged in."),
                ("user", "tester"),
            ],
        );
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-Mg", "files", "//depot/..."]);
    let hello = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(hello.get(b"tag").is_none());
    assert!(hello.get(b"specstring").is_some());
    let mut expected = vec![b'{'];
    marshal_string(&mut expected, b"code");
    marshal_string(&mut expected, b"info");
    marshal_string(&mut expected, b"level");
    marshal_int(&mut expected, 0);
    marshal_string(&mut expected, b"data");
    marshal_string(&mut expected, b"User tester logged in.");
    expected.push(b'0');
    assert_eq!(output.stdout, expected);
}

fn send_partial_record(stream: &mut TcpStream) {
    send_fields(
        stream,
        "client-FstatPartial",
        &[
            ("change", "1"),
            ("user", "alessio"),
            ("depotFile0", "//depot/a.txt"),
        ],
    );
    send_fields(
        stream,
        "client-FstatPartial",
        &[("action0", "add"), ("depotFile1", "//depot/b.txt")],
    );
    fields_reply(stream, &[]);
    release(stream);
}

#[test]
fn marshal_spec_forms_without_tag_are_info_records() {
    let scratch = Scratch::new("mg-spec");
    let spec = "Client:\ttest-client\n\nRoot:\t/work\n\n";
    let peer = spawn_peer(move |stream| {
        let mut message = Message::new();
        message
            .put("data", spec)
            .put("func", "client-OutputData");
        send(stream, &message);
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-Mg", "client", "-o"]);
    let hello = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(hello.get(b"tag").is_none());
    assert!(hello.get(b"specstring").is_some());
    assert_eq!(output.stdout, marshal_info(0, spec));
    assert!(output.stderr.is_empty());

    // With -ztag the server answers the form with fields; marshal stays stat.
    let peer = spawn_peer(|stream| {
        fields_reply(
            stream,
            &[("Client", "test-client"), ("View0", "//depot/... //test-client/...")],
        );
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-Mg", "-ztag", "client", "-o"]);
    let hello = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(hello.get(b"tag").is_some());
    assert!(hello.get(b"specstring").is_some());
    let mut expected = vec![b'{'];
    for (name, value) in [
        ("code", "stat"),
        ("Client", "test-client"),
        ("View0", "//depot/... //test-client/..."),
    ] {
        marshal_string(&mut expected, name.as_bytes());
        marshal_string(&mut expected, value.as_bytes());
    }
    expected.push(b'0');
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.is_empty());
}

#[test]
fn human_fstat_sanitizes_controls_while_tagged_keeps_raw_values() {
    let scratch = Scratch::new("fstat-controls");
    let value = "safe\x1b]0;owned\x07tail";
    let peer = spawn_peer(move |stream| {
        fields_reply(
            stream,
            &[("depotFile", "//depot/a.txt"), ("description", value)],
        );
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["fstat", "//depot/a.txt"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    let human = String::from_utf8_lossy(&output.stdout);
    assert!(!output.stdout.contains(&0x1b), "{output:?}");
    assert!(!output.stdout.contains(&0x07), "{output:?}");
    assert!(
        human.contains("... description safe\\x1b]0;owned\\x07tail"),
        "{human}"
    );

    let peer = spawn_peer(move |stream| {
        fields_reply(
            stream,
            &[("depotFile", "//depot/a.txt"), ("description", value)],
        );
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-ztag", "fstat", "//depot/a.txt"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    let mut expected = Vec::new();
    expected.extend_from_slice(b"... depotFile //depot/a.txt\n... description ");
    expected.extend_from_slice(value.as_bytes());
    expected.extend_from_slice(b"\n\n");
    assert_eq!(output.stdout, expected);
}

#[test]
fn human_and_tagged_multi_entry_messages_use_one_prefix() {
    let scratch = Scratch::new("multi-prefix");
    let peer_frames = || {
        let mut message = Message::new();
        message
            .put("code0", "402725097")
            .put("fmt0", "line one")
            .put("code1", "335694874")
            .put("fmt1", "line two")
            .put("func", "client-Message");
        message
    };
    // Human and tagged output share the first emitted entry's prefix once.
    for args in [&["changes"][..], &["-ztag", "changes"][..]] {
        let message = peer_frames();
        let peer = spawn_peer(move |stream| {
            send(stream, &message);
            release(stream);
        });
        let output = run_cli(&scratch, peer.port, args);
        let _ = peer.hello.recv().unwrap();
        let _ = peer.command.recv().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "... ... line two\nline one\n",
            "{args:?}"
        );
        assert!(output.stderr.is_empty(), "{args:?}");
    }
    // Structured forms keep the same order and the first emitted level.
    let message = peer_frames();
    let peer = spawn_peer(move |stream| {
        send(stream, &message);
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-Mj", "changes"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "{\"data\":\"line two\\nline one\",\"level\":2}\n"
    );
    let message = peer_frames();
    let peer = spawn_peer(move |stream| {
        send(stream, &message);
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-Mg", "changes"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, marshal_info(2, "line two\nline one"));
}

#[test]
fn partial_field_frames_join_into_one_record() {
    let scratch = Scratch::new("partial");
    let mut marshal_expected = vec![b'{'];
    marshal_string(&mut marshal_expected, b"code");
    marshal_string(&mut marshal_expected, b"stat");
    for (name, value) in [
        ("change", "1"),
        ("user", "alessio"),
        ("depotFile0", "//depot/a.txt"),
        ("action0", "add"),
        ("depotFile1", "//depot/b.txt"),
    ] {
        marshal_string(&mut marshal_expected, name.as_bytes());
        marshal_string(&mut marshal_expected, value.as_bytes());
    }
    marshal_expected.push(b'0');
    let tagged = "... change 1\n... user alessio\n... depotFile0 //depot/a.txt\n\
                  ... action0 add\n... depotFile1 //depot/b.txt\n\n";
    let json = "{\"action0\":\"add\",\"change\":\"1\",\"depotFile0\":\"//depot/a.txt\",\
                \"depotFile1\":\"//depot/b.txt\",\"user\":\"alessio\"}\n";
    let cases: &[(&[&str], &[u8])] = &[
        (&["-ztag", "describe", "-s", "1"], tagged.as_bytes()),
        (&["-ztag", "filelog", "//depot/file.txt"], tagged.as_bytes()),
        (&["-Mj", "-ztag", "describe", "-s", "1"], json.as_bytes()),
        (&["-Mj", "-ztag", "filelog", "//depot/file.txt"], json.as_bytes()),
        (&["-G", "-ztag", "describe", "-s", "1"], &marshal_expected),
        (&["-G", "-ztag", "filelog", "//depot/file.txt"], &marshal_expected),
    ];
    for (args, expected) in cases {
        let peer = spawn_peer(send_partial_record);
        let output = run_cli(&scratch, peer.port, args);
        let _ = peer.hello.recv().unwrap();
        let _ = peer.command.recv().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert_eq!(output.stdout, *expected, "{args:?}");
        assert!(output.stderr.is_empty(), "{args:?}");
    }
}

#[test]
fn diff_bodies_use_reference_data_frames() {
    let scratch = Scratch::new("diff");
    let local_path = scratch.0.join("file.txt");
    std::fs::write(&local_path, "alpha\nBETA\n").unwrap();
    let local = local_path.to_string_lossy().into_owned();
    let responses = move |flags: &'static str| {
        let local = local.clone();
        move |stream: &mut TcpStream| {
            let mut open = Message::new();
            open.put("handle", "diff")
                .put("path", local.as_str())
                .put("diffFlags", flags)
                .put("func", "client-OpenDiff");
            send(stream, &open);
            let mut write = Message::new();
            write
                .put("handle", "diff")
                .put("data", b"alpha\nbeta\n" as &[u8])
                .put("func", "client-WriteDiff");
            send(stream, &write);
            let mut close = Message::new();
            close.put("handle", "diff").put("func", "client-CloseDiff");
            send(stream, &close);
            release(stream);
        }
    };
    let normal = "2c2\n< beta\n---\n> BETA\n";
    let unified = "@@ -1,2 +1,2 @@\n alpha\n-beta\n+BETA\n";
    let json_normal = "{\"data\":\"2c2\\n< beta\\n---\\n> BETA\\n\"}\n";
    let json_unified =
        "{\"data\":\"@@ -1,2 +1,2 @@\\n alpha\\n-beta\\n+BETA\\n\"}\n";
    let cases: &[(&[&str], &str)] = &[
        (&["-Mj", "diff"], json_normal),
        (&["-Mj", "diff", "-du"], json_unified),
        (&["-ztag", "diff"], normal),
        (&["-ztag", "diff", "-du"], unified),
        (&["-Mj", "-ztag", "diff"], json_normal),
    ];
    for (args, expected) in cases {
        let flags = if args.iter().any(|arg| arg.contains('u')) {
            "u"
        } else {
            ""
        };
        let peer = spawn_peer(responses(flags));
        let output = run_cli(&scratch, peer.port, args);
        let _ = peer.hello.recv().unwrap();
        let _ = peer.command.recv().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            *expected,
            "{args:?}"
        );
        assert!(output.stderr.is_empty(), "{args:?}");
    }
    let marshal_normal = {
        let mut expected = vec![b'{'];
        marshal_string(&mut expected, b"code");
        marshal_string(&mut expected, b"text");
        marshal_string(&mut expected, b"data");
        marshal_string(&mut expected, normal.as_bytes());
        expected.push(b'0');
        expected
    };
    let peer = spawn_peer(responses(""));
    let output = run_cli(&scratch, peer.port, &["-G", "diff"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, marshal_normal);
    assert!(output.stderr.is_empty());
}

fn send_nested_levels(stream: &mut TcpStream) {
    for (code, fmt) in [("318839001", "affected one"), ("318904554", "affected two")] {
        let mut message = Message::new();
        message
            .put("code0", code)
            .put("fmt0", fmt)
            .put("func", "client-Message");
        send(stream, &message);
    }
    let mut nested = Message::new();
    nested
        .put("code0", "318839001")
        .put("fmt0", "level one %a%")
        .put("a", "A")
        .put("code1", "318904554")
        .put("fmt1", "level two %b%")
        .put("b", "B")
        .put("func", "client-Message");
    send(stream, &nested);
    release(stream);
}

#[test]
fn nested_information_levels_and_message_order_match_reference() {
    let scratch = Scratch::new("levels");
    let peer = spawn_peer(send_nested_levels);
    let output = run_cli(&scratch, peer.port, &["-Mj", "describe", "-s", "1"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "{\"data\":\"affected one\",\"level\":1}\n\
         {\"data\":\"affected two\",\"level\":2}\n\
         {\"data\":\"level two B\\nlevel one A\",\"level\":2}\n"
    );

    // -Mg renders the same levels as marshal integer fields.
    let peer = spawn_peer(send_nested_levels);
    let output = run_cli(&scratch, peer.port, &["-Mg", "describe", "-s", "1"]);
    let hello = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(hello.get(b"tag").is_none());
    let mut expected = Vec::new();
    expected.extend(marshal_info(1, "affected one"));
    expected.extend(marshal_info(2, "affected two"));
    expected.extend(marshal_info(2, "level two B\nlevel one A"));
    assert_eq!(output.stdout, expected);
}

fn send_multi_entry(stream: &mut TcpStream) {
    let mut message = Message::new();
    message
        .put("code0", "554768759")
        .put("fmt0", "warn %a%")
        .put("a", "A")
        .put("code1", "805306368")
        .put("fmt1", "err %b%")
        .put("b", "B")
        .put("func", "client-Message");
    send(stream, &message);
    release(stream);
}

#[test]
fn multi_entry_message_kinds_and_data_match_reference() {
    let scratch = Scratch::new("multi");
    let peer = spawn_peer(send_multi_entry);
    let output = run_cli(&scratch, peer.port, &["-Mj", "print", "//depot/x"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "{\"code0\":554768759,\"code1\":805306368,\"data\":\"err B\\nwarn A\\n\",\
         \"fmt0\":\"warn %a%\",\"fmt1\":\"err %b%\",\"generic\":0,\"severity\":3,\
         \"severityformat\":\"error\"}\n"
    );
}

#[test]
fn structured_errors_and_warnings_keep_exit_and_stream_rules() {
    let scratch = Scratch::new("structured-errors");
    // A warning stays on stderr as a sentence under -ztag and exits zero.
    let peer = spawn_peer(|stream| {
        reply(
            stream,
            &[
                ("code0", "554768759"),
                ("fmt0", "%path% - no such file(s)."),
                ("path", "//depot/missing"),
            ],
        );
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-ztag", "print", "//depot/missing"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "//depot/missing - no such file(s).\n"
    );

    // An error exits one and becomes a message object on stdout under -Mj.
    let peer = spawn_peer(|stream| {
        reply(
            stream,
            &[
                ("code0", "822220069"),
                ("fmt0", "%path% - no such file(s)."),
                ("path", "//depot/missing"),
            ],
        );
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-Mj", "print", "//depot/missing"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "{\"code0\":822220069,\"data\":\"//depot/missing - no such file(s).\\n\",\"fmt0\":\"%path% - no such file(s).\",\"generic\":2,\"severity\":3,\"severityformat\":\"error\"}\n"
    );
}

#[test]
fn listed_options_are_forwarded_unchanged() {
    let scratch = Scratch::new("forward");
    let cases: &[(&[&str], &str, &[&str])] = &[
        (
            &["sync", "-m", "2", "//depot/..."],
            "user-sync",
            &["-m", "2", "//depot/..."],
        ),
        (
            &["sync", "-m2", "//depot/..."],
            "user-sync",
            &["-m2", "//depot/..."],
        ),
        (
            &["annotate", "-I", "-T", "--tab=4", "-u", "-q", "//depot/a.txt"],
            "user-annotate",
            &["-I", "-T", "--tab=4", "-u", "-q", "//depot/a.txt"],
        ),
        (
            &[
                "changes", "-i", "--stream", "--nostream", "-E", "-L", "-e", "0", "-r", "-t", "-u",
                "alice", "-lm1", "//depot/a.txt",
            ],
            "user-changes",
            &[
                "-i", "--stream", "--nostream", "-E", "-L", "-e", "0", "-r", "-t", "-u", "alice",
                "-lm1", "//depot/a.txt",
            ],
        ),
    ];
    for (args, func, expected) in cases {
        let peer = spawn_peer(|stream| release(stream));
        let output = run_cli(&scratch, peer.port, args);
        let hello = peer.hello.recv().unwrap();
        let command = peer.command.recv().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert!(hello.get(b"tag").is_none(), "{args:?}");
        assert!(hello.get(b"specstring").is_none(), "{args:?}");
        assert_eq!(command.func(), Some(*func), "{args:?}");
        assert_eq!(command_args(&command), *expected, "{args:?}");
    }
}

#[test]
fn refusals_keep_original_prose_and_exit_one() {
    let scratch = Scratch::new("refusals");
    for (args, expected) in [
        (
            &["changes", "-f", "//depot/..."][..],
            "changes -f is not supported: the server has no restricted changelists that it could show; remove -f (#514)",
        ),
        (
            &["sync", "--sync-time", "//depot/..."][..],
            "sync --sync-time is not supported: the server records its own sync time; the request has no client-supplied time field (#514)",
        ),
    ] {
        let output = run_cli(&scratch, 1, args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
}

#[test]
fn server_output_follows_utf8_and_replacement_rules() {
    let scratch = Scratch::new("utf8");
    let peer = spawn_peer(|stream| {
        let mut message = Message::new();
        message
            .put("data", b"caf\xc3\xa9 \xff" as &[u8])
            .put("func", "client-OutputText");
        send(stream, &message);
        release(stream);
    });
    let output = run_cli(&scratch, peer.port, &["-Mj", "print", "//depot/a.txt"]);
    let _ = peer.hello.recv().unwrap();
    let _ = peer.command.recv().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "{\"data\":\"caf\u{e9} \u{fffd}\"}\n"
    );
}
