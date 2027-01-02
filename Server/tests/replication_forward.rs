//! Two-server loopback integration test for bounded replica forwarding.
//!
//! A commit server and a read replica are started as separate processes. The
//! replica pulls the commit snapshot, then forwards one metadata write and one
//! lock decision, refuses an out-of-subset command, and fails closed when the
//! commit server is gone. The test inspects state through protocol reads on
//! both servers rather than reaching into either process.

use forcecraft::protocol::{decode, encode, Message};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SECRET: &str = "replica-forward-integration-secret";

struct Server {
    child: Child,
    addr: String,
    root: PathBuf,
}

impl Server {
    fn start(env: &[(&str, &str)], tag: &str) -> Self {
        Self::start_with_root(temp_root(tag), env)
    }

    fn start_with_root(root: PathBuf, env: &[(&str, &str)]) -> Self {
        let port = free_port();
        let child = spawn_server(&root, port, env);
        let addr = format!("127.0.0.1:{port}");
        wait_ready(&addr);
        Self { child, addr, root }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Stop this process and start a new one against the same root, on a fresh
    /// port. The store, including the persisted forwarding counters, is the
    /// only thing that carries across.
    fn restart(&mut self, env: &[(&str, &str)]) {
        self.stop();
        let port = free_port();
        self.child = spawn_server(&self.root, port, env);
        self.addr = format!("127.0.0.1:{port}");
        wait_ready(&self.addr);
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(&self.addr).expect("connect to server");
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        stream
    }
}

fn spawn_server(root: &std::path::Path, port: u16, env: &[(&str, &str)]) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_forcecraft"));
    command
        .env("FORCECRAFT_BIND", "127.0.0.1")
        .env("FORCECRAFT_PORT", port.to_string())
        .env("FORCECRAFT_ROOT", root)
        .env("FORCECRAFT_SUPERUSER", "alice")
        .env("FORCECRAFT_REPL_SECRET", SECRET)
        .env("FORCECRAFT_ALLOW_PLAIN_REPLICATION", "1")
        .env_remove("FORCECRAFT_REPLICA")
        .env_remove("FORCECRAFT_READ_ONLY")
        .env_remove("FORCECRAFT_SERVER_NAME")
        .env_remove("FORCECRAFT_TOPOLOGY_STALE_SECONDS")
        .env_remove("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS")
        .env_remove("FORCECRAFT_MASTER")
        .env_remove("FORCECRAFT_COMMIT_SERVER")
        .env_remove("FORCECRAFT_FORWARD_USERS")
        .env_remove("FORCECRAFT_JOURNAL_ID")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (name, value) in env {
        command.env(name, value);
    }
    let _one = STARTING.lock().unwrap_or_else(|held| held.into_inner());
    command.spawn().expect("start forcecraft server")
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Held while a port is tried out and while a server starts. A process started by
/// another test inherits every open socket until its program runs, so the port
/// would still be taken, and seem to answer, after it was let go here.
static STARTING: Mutex<()> = Mutex::new(());

fn free_port() -> u16 {
    let _one = STARTING.lock().unwrap_or_else(|held| held.into_inner());
    // Never the same one twice, and below those the system gives to outgoing
    // connections: nothing may take it before the server does.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let port = 10_000 + (std::process::id().wrapping_mul(97).wrapping_add(next) % 20_000) as u16;
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

fn temp_root(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "forcecraft-464-{tag}-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("create test root");
    path
}

fn wait_ready(addr: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if TcpStream::connect(addr).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("server on {addr} did not start listening");
}

fn command_in(func: &str, args: &[&str], user: &str, client: &str, cwd: &str) -> Message {
    let mut message = Message::new();
    for arg in args {
        message.put("", *arg);
    }
    message
        .put("func", func)
        .put("user", user)
        .put("client", client)
        .put("cwd", cwd)
        .put("host", "loopback-test");
    message
}

fn command_as_client(func: &str, args: &[&str], user: &str, client: &str) -> Message {
    command_in(func, args, user, client, "/ws")
}

fn command_as(func: &str, args: &[&str], user: &str) -> Message {
    command_as_client(func, args, user, "ws1")
}

fn command(func: &str, args: &[&str]) -> Message {
    command_as(func, args, "alice")
}

fn send(stream: &mut TcpStream, message: &Message) {
    stream.write_all(&encode(message)).expect("write frame");
    stream.flush().expect("flush frame");
}

fn read_frame(stream: &mut TcpStream) -> Message {
    decode(stream)
        .expect("read frame")
        .expect("server closed before the expected frame")
}

fn read_until_release(stream: &mut TcpStream) -> Vec<Message> {
    let mut frames = Vec::new();
    loop {
        let frame = read_frame(stream);
        let done = matches!(frame.func(), Some("release") | Some("release2"));
        frames.push(frame);
        if done {
            return frames;
        }
    }
}

fn render(message: &Message) -> String {
    let mut text = message.get_str("fmt0").unwrap_or("").to_string();
    for (key, value) in &message.fields {
        let Ok(key) = std::str::from_utf8(key) else {
            continue;
        };
        if key.starts_with("code") || key == "fmt0" || key == "func" {
            continue;
        }
        if let Ok(value) = std::str::from_utf8(value) {
            text = text.replace(&format!("%{key}%"), value);
        }
    }
    text
}

fn message_text(frames: &[Message]) -> String {
    frames
        .iter()
        .filter(|frame| frame.func() == Some("client-Message"))
        .map(render)
        .collect::<Vec<_>>()
        .join("\n")
}

fn request(server: &Server, message: &Message) -> Vec<Message> {
    let mut stream = server.connect();
    send(&mut stream, message);
    read_until_release(&mut stream)
}

/// Build the exact signed envelope a replica sends, so a test can capture one
/// and replay the identical frame.
fn signed_forward_frame(replica: &str, seq: u64, inner: &Message, secret: &str) -> Message {
    let payload: String = encode(inner)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let (timestamp, mac) =
        forcecraft::repl::sign_forward_frame(secret, replica, seq, &payload);
    let mut outer = Message::new();
    outer
        .put("func", "fc-forward")
        .put("data", payload)
        .put("replica", replica)
        .put("seq", seq.to_string())
        .put("ts", timestamp.to_string())
        .put("mac", mac);
    outer
}

/// `MD5(challenge + ticket)` as the reference client derives it (the older
/// unbound form the server also accepts).
fn ticket_response(challenge: &str, ticket: &str) -> String {
    format!("{:X}", md5::compute(format!("{challenge}{ticket}")))
}

/// Complete the password/ticket handshake on a fresh connection.
fn login_stream(server: &Server, user: &str, password: &str) -> TcpStream {
    let mut stream = server.connect();
    let mut hello = command_as_client("protocol", &[], user, "ws1");
    hello.put("mfa", "1");
    send(&mut stream, &hello);
    // The protocol reply is a single frame with no release.
    let _ = read_frame(&mut stream);

    send(&mut stream, &command_as_client("user-login", &[], user, "ws1"));
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("client-Prompt") {
            break;
        }
    }

    let mut login = command_as_client("dm-Login", &[], user, "ws1");
    login.put("data", password);
    send(&mut stream, &login);
    let mut ticket = None;
    let mut challenge = None;
    loop {
        let frame = read_frame(&mut stream);
        match frame.func() {
            Some("client-SetPassword") => {
                ticket = frame.get_str("data").map(str::to_string);
            }
            Some("client-Crypto") => {
                challenge = frame.get_str("token").map(str::to_string);
            }
            Some("flush1") if ticket.is_some() && challenge.is_some() => break,
            Some("release") | Some("release2") => {
                panic!("login failed before issuing a ticket")
            }
            _ => {}
        }
    }
    let ticket = ticket.expect("login issued a ticket");
    let challenge = challenge.expect("login issued a challenge");
    let mut crypto = command_as_client("crypto", &[], user, "ws1");
    crypto.put("token", ticket_response(&challenge, &ticket));
    send(&mut stream, &crypto);
    let frames = read_until_release(&mut stream);
    let text = message_text(&frames);
    assert!(
        text.contains("logged in"),
        "the ticket proof was not accepted: {text:?}"
    );
    stream
}

fn authenticated_request(
    server: &Server,
    user: &str,
    password: &str,
    message: &Message,
) -> Vec<Message> {
    let mut stream = login_stream(server, user, password);
    send(&mut stream, message);
    read_until_release(&mut stream)
}

fn set_password(server: &Server, user: &str, password: &str) {
    let mut stream = server.connect();
    send(&mut stream, &command_as_client("user-passwd", &[], user, "ws1"));
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("client-Prompt") {
            break;
        }
    }
    let mut first = command_as_client("dm-Passwd", &[], user, "ws1");
    first.put("data", password);
    send(&mut stream, &first);
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("client-Prompt") {
            break;
        }
    }
    let mut second = command_as_client("dm-Passwd", &[], user, "ws1");
    second.put("data", password);
    send(&mut stream, &second);
    let frames = read_until_release(&mut stream);
    assert!(
        message_text(&frames).contains("Password updated"),
        "password bootstrap failed: {:?}",
        message_text(&frames)
    );
}

fn enable_security(server: &Server) {
    let frames = request(
        server,
        &command_as_client("user-configure", &["set", "security=2"], "alice", "ws1"),
    );
    assert!(
        message_text(&frames).contains("security"),
        "security was not enabled: {:?}",
        message_text(&frames)
    );
}

fn seed_submitted_file(commit: &Server, path: &str, body: &str) {
    let mut stream = commit.connect();
    send(&mut stream, &command("user-add", &[path]));
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("client-CheckFile") {
            break;
        }
    }
    let mut submit = command("user-submit", &["-d", "sync seed"]);
    submit.put("", path);
    send(&mut stream, &submit);
    let mut started = Vec::new();
    let mut local = None;
    loop {
        let frame = read_frame(&mut stream);
        let done = frame.func() == Some("release");
        let send_file = frame.func() == Some("client-SendFile");
        if send_file {
            local = frame.get_str("path").map(str::to_string);
        }
        started.push(frame);
        if done || send_file {
            break;
        }
    }
    let local = local.unwrap_or_else(|| {
        panic!(
            "submit did not ask for file content: {:?}",
            message_text(&started)
        )
    });
    let mut open = command("dm-LbrOpen", &[]);
    open.put("path", local.as_str())
        .put("user", "alice")
        .put("client", "ws1");
    let mut write = command("lbr-WriteFile", &[]);
    write.put("handle", "submit").put("data", body);
    let mut submitted = command("dm-SubmitFile", &[]);
    submitted.put("handle", "submit");
    send(&mut stream, &open);
    send(&mut stream, &write);
    send(&mut stream, &submitted);
    send(&mut stream, &command("dm-CommitSubmit", &[]));
    // The commit handler acknowledges with the submitted message and a flush;
    // the terminal release belongs to the client's next request.
    let mut frames = Vec::new();
    loop {
        let frame = read_frame(&mut stream);
        let done = frame.func() == Some("flush1")
            && message_text(&frames).contains("submitted");
        frames.push(frame);
        if done {
            break;
        }
    }
    assert!(
        message_text(&frames).contains("submitted"),
        "sync seed submit failed: {:?}",
        message_text(&frames)
    );
}

fn seed_open_and_change(commit: &Server) {
    // Add an open record. The handler inserts it before asking the client for
    // content, so closing after that prompt leaves the open in server state.
    let mut stream = commit.connect();
    send(
        &mut stream,
        &command("user-add", &["//depot/a.txt"]),
    );
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("client-CheckFile") {
            break;
        }
    }
    drop(stream);

    // Create one pending changelist through the normal input-data exchange.
    let mut stream = commit.connect();
    send(&mut stream, &command("user-change", &["-i"]));
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("client-InputData") {
            break;
        }
    }
    let mut update = command("dm-UpdateChangeSpec", &[]);
    update.put("data", "Change:\tnew\n\nDescription:\n\tforwarding seed\n");
    send(&mut stream, &update);
    let frames = read_until_release(&mut stream);
    let text = message_text(&frames);
    assert!(
        text.contains("Change 1") && text.contains("created"),
        "seed changelist was not created: {text:?}"
    );
}

fn opened_text(server: &Server) -> String {
    let frames = request(server, &command("user-opened", &[]));
    message_text(&frames)
}

fn changes_text(server: &Server) -> String {
    let frames = request(server, &command("user-changes", &["-s", "pending"]));
    message_text(&frames)
}

fn clients_text(server: &Server) -> String {
    let frames = request(server, &command("user-clients", &[]));
    message_text(&frames)
}

fn property_text(server: &Server, name: &str) -> String {
    let frames = request(server, &command("user-property", &["-l", "-n", name]));
    message_text(&frames)
}

fn main_test() {
    let commit = Server::start(
        &[("FORCECRAFT_FORWARD_USERS", "alice,bob")],
        "commit",
    );
    let replica = Server::start(
        &[
            ("FORCECRAFT_REPLICA", "1"),
            ("FORCECRAFT_MASTER", &commit.addr),
            ("FORCECRAFT_COMMIT_SERVER", &commit.addr),
        ],
        "replica",
    );

    seed_open_and_change(&commit);

    // Populate the replica through the existing signed snapshot path.
    let frames = request(&replica, &command("user-pull", &[]));
    let text = message_text(&frames);
    assert!(
        text.contains("Pulled change"),
        "replica did not pull the commit snapshot: {text:?}"
    );
    let opened = opened_text(&replica);
    assert!(
        opened.contains("//depot/a.txt") && !opened.contains("*locked*"),
        "expected an unlocked replicated open: {opened:?}"
    );

    // 1. Forwarded lock decision.
    let frames = request(&replica, &command("user-lock", &["a.txt"]));
    let text = message_text(&frames);
    assert!(
        text.contains("//depot/a.txt - locking"),
        "replica did not relay the commit lock reply: {text:?}"
    );
    let commit_opened = opened_text(&commit);
    assert!(
        commit_opened.contains("*locked*"),
        "the commit server did not record the forwarded lock: {commit_opened:?}"
    );
    let replica_opened = opened_text(&replica);
    assert!(
        !replica_opened.contains("*locked*"),
        "the replica must not decide the lock locally: {replica_opened:?}"
    );

    // 2. Forwarded metadata write.
    let frames = request(
        &replica,
        &command(
            "user-property",
            &["-a", "-n", "replica.test", "-v", "7"],
        ),
    );
    let text = message_text(&frames);
    assert!(
        text.contains("Property replica.test added."),
        "replica did not relay the property write reply: {text:?}"
    );
    let commit_property = property_text(&commit, "replica.test");
    assert!(
        commit_property.contains("replica.test = 7"),
        "the commit server did not record the forwarded property: {commit_property:?}"
    );
    let replica_property = property_text(&replica, "replica.test");
    assert!(
        !replica_property.contains("replica.test"),
        "the replica must not apply the forwarded write locally: {replica_property:?}"
    );

    // A user on the forwarding allowlist is still subject to the commit
    // server's own admin/protection checks. Bob is not an administrator.
    let frames = request(
        &replica,
        &command_as_client(
            "user-property",
            &["-a", "-n", "bob.test", "-v", "1"],
            "bob",
            "bob-ws",
        ),
    );
    let text = message_text(&frames);
    assert!(
        text.contains("You don't have permission for this operation."),
        "the commit server did not enforce its admin check on a forwarded write: {text:?}"
    );
    let commit_property = property_text(&commit, "bob.test");
    assert!(
        !commit_property.contains("bob.test"),
        "a denied forwarded write created a commit property row: {commit_property:?}"
    );
    // The replica must not register the forwarded command's user/client before
    // it forwards (or rejects) the request.
    let replica_clients = clients_text(&replica);
    assert!(
        !replica_clients.contains("bob-ws"),
        "a forwarded command registered its client on the replica: {replica_clients:?}"
    );

    // 3. Forwarded changelist delete, then verify the replica snapshot is
    // unchanged while the commit server owns the result.
    let frames = request(&replica, &command("user-change", &["-d", "1"]));
    let text = message_text(&frames);
    assert!(
        text.contains("Change 1 deleted."),
        "replica did not relay the change delete reply: {text:?}"
    );
    let commit_changes = changes_text(&commit);
    assert!(
        !commit_changes.contains("Change 1"),
        "the commit server still lists the deleted change: {commit_changes:?}"
    );
    let replica_changes = changes_text(&replica);
    assert!(
        replica_changes.contains("Change 1"),
        "the replica snapshot must remain unchanged: {replica_changes:?}"
    );

    // 4. Out-of-subset command: explicit routing error, no local open change.
    let frames = request(&replica, &command("user-edit", &["a.txt"]));
    let text = message_text(&frames);
    assert!(
        text.contains("not in the forwarded write/lock subset"),
        "out-of-subset command did not report a routing error: {text:?}"
    );
    let replica_opened = opened_text(&replica);
    assert!(
        !replica_opened.contains(" edit "),
        "the refused command mutated the replica open: {replica_opened:?}"
    );

    // 5. Unreachable commit server: precise failure and no local state change.
    let mut commit = commit;
    commit.stop();
    let frames = request(
        &replica,
        &command(
            "user-property",
            &["-a", "-n", "replica.unreachable", "-v", "1"],
        ),
    );
    let text = message_text(&frames);
    assert!(
        text.contains("is unreachable"),
        "unreachable commit did not produce a precise error: {text:?}"
    );
    let replica_property = property_text(&replica, "replica.unreachable");
    assert!(
        !replica_property.contains("replica.unreachable"),
        "a failed forward must not create a local property row: {replica_property:?}"
    );
    assert!(
        changes_text(&replica).contains("Change 1"),
        "a failed forward must not change the replica snapshot"
    );
}

#[test]
fn replication_forwarding_relays_a_write_and_lock_and_fails_closed() {
    main_test();
}

#[test]
fn replication_forward_replay_is_refused_without_state_change() {
    let commit = Server::start(
        &[("FORCECRAFT_FORWARD_USERS", "alice")],
        "replay-commit",
    );
    let replica = "replay-replica";

    // First write sets one value. Capturing the outer frame is enough to replay
    // it later: it is exactly what the replica put on the wire.
    let first = signed_forward_frame(
        replica,
        1,
        &command(
            "user-property",
            &["-a", "-n", "replay.test", "-v", "1"],
        ),
        SECRET,
    );
    let text = message_text(&request(&commit, &first));
    assert!(
        text.contains("Property replay.test added."),
        "the initial forwarded write was refused: {text:?}"
    );
    assert!(
        property_text(&commit, "replay.test").contains("replay.test = 1"),
        "the initial forwarded write did not reach the commit store"
    );

    // A later legitimate write advances the value and the replica counter.
    let second = signed_forward_frame(
        replica,
        2,
        &command(
            "user-property",
            &["-a", "-n", "replay.test", "-v", "2"],
        ),
        SECRET,
    );
    let text = message_text(&request(&commit, &second));
    assert!(
        text.contains("Property replay.test set."),
        "the second forwarded write was refused: {text:?}"
    );
    assert!(property_text(&commit, "replay.test").contains("replay.test = 2"));

    // Replaying the captured first frame must not roll the value back.
    let text = message_text(&request(&commit, &first));
    assert!(
        text.contains("replay rejected"),
        "the captured frame was not refused as a replay: {text:?}"
    );
    assert!(
        property_text(&commit, "replay.test").contains("replay.test = 2"),
        "a replayed frame changed commit state"
    );

    // Replaying the newest frame is also a duplicate, not an idempotent retry.
    let text = message_text(&request(&commit, &second));
    assert!(
        text.contains("replay rejected"),
        "a duplicate counter was not refused: {text:?}"
    );
    assert!(property_text(&commit, "replay.test").contains("replay.test = 2"));
}

#[test]
fn replication_forward_counter_survives_a_commit_server_restart() {
    let env: &[(&str, &str)] = &[("FORCECRAFT_FORWARD_USERS", "alice")];
    let mut commit = Server::start(env, "restart-commit");
    let replica = "restart-replica";

    let first = signed_forward_frame(
        replica,
        7,
        &command(
            "user-property",
            &["-a", "-n", "restart.test", "-v", "7"],
        ),
        SECRET,
    );
    let text = message_text(&request(&commit, &first));
    assert!(
        text.contains("Property restart.test added."),
        "the pre-restart write was refused: {text:?}"
    );

    commit.restart(env);

    // With no in-process memory of the counter, the persisted value must still
    // reject the captured frame. A server that only kept it in memory would
    // happily apply this replay.
    let text = message_text(&request(&commit, &first));
    assert!(
        text.contains("replay rejected"),
        "a counter was not persisted across restart: {text:?}"
    );
    assert!(
        property_text(&commit, "restart.test").contains("restart.test = 7"),
        "the replayed frame changed state after the restart"
    );

    // A fresh counter after the restart is accepted, so legitimate forwarding
    // resumes rather than staying stuck.
    let next = signed_forward_frame(
        replica,
        8,
        &command(
            "user-property",
            &["-a", "-n", "restart.test", "-v", "8"],
        ),
        SECRET,
    );
    let text = message_text(&request(&commit, &next));
    assert!(
        text.contains("Property restart.test set."),
        "forwarding did not resume after the restart: {text:?}"
    );
    assert!(property_text(&commit, "restart.test").contains("restart.test = 8"));
}

#[test]
fn replication_forward_frame_outside_the_window_is_refused() {
    let commit = Server::start(
        &[("FORCECRAFT_FORWARD_USERS", "alice")],
        "window-commit",
    );
    let inner = command(
        "user-property",
        &["-a", "-n", "window.test", "-v", "1"],
    );
    let payload: String = encode(&inner)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let timestamp = forcecraft::repl::now_unix().saturating_sub(900);
    let mac = forcecraft::repl::compute_forward_mac(
        SECRET,
        "window-replica",
        1,
        timestamp,
        &payload,
    );
    let mut frame = Message::new();
    frame
        .put("func", "fc-forward")
        .put("data", payload)
        .put("replica", "window-replica")
        .put("seq", "1")
        .put("ts", timestamp.to_string())
        .put("mac", mac);
    let text = message_text(&request(&commit, &frame));
    assert!(
        text.contains("window"),
        "an out-of-window frame was not refused: {text:?}"
    );
    assert!(
        !property_text(&commit, "window.test").contains("window.test"),
        "an out-of-window frame changed commit state"
    );
}

#[test]
fn replication_forward_plaintext_requires_explicit_opt_in() {
    let commit = Server::start(
        &[
            ("FORCECRAFT_FORWARD_USERS", "alice"),
            ("FORCECRAFT_ALLOW_PLAIN_REPLICATION", ""),
        ],
        "plain-commit",
    );
    let frame = signed_forward_frame(
        "plain-replica",
        1,
        &command(
            "user-property",
            &["-a", "-n", "plain.test", "-v", "1"],
        ),
        SECRET,
    );
    let text = message_text(&request(&commit, &frame));
    assert!(
        text.contains("forwarding requires TLS"),
        "plaintext forwarding was not refused: {text:?}"
    );
    assert!(
        !property_text(&commit, "plain.test").contains("plain.test"),
        "a refused plaintext frame changed commit state"
    );
}

#[test]
fn replica_forwarding_requires_end_user_authentication_at_security_two() {
    let commit = Server::start(
        &[("FORCECRAFT_FORWARD_USERS", "alice,bob")],
        "auth-commit",
    );
    let replica = Server::start(
        &[
            ("FORCECRAFT_REPLICA", "1"),
            ("FORCECRAFT_MASTER", &commit.addr),
            ("FORCECRAFT_COMMIT_SERVER", &commit.addr),
        ],
        "auth-replica",
    );

    // Build the open/change fixture while the commit server still allows the
    // unauthenticated bootstrap used by the other integration test, then add a
    // password and turn authentication on.
    seed_open_and_change(&commit);
    set_password(&commit, "alice", "alice-password-1");
    enable_security(&commit);

    let frames = request(&replica, &command("user-pull", &[]));
    let text = message_text(&frames);
    assert!(
        text.contains("Pulled change"),
        "replica did not pull the authenticated commit snapshot: {text:?}"
    );

    // An unauthenticated replica connection is challenged and a failed proof
    // must not relay the deferred lock to the commit server.
    let mut stream = replica.connect();
    send(&mut stream, &command("user-lock", &["a.txt"]));
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("client-Crypto") {
            break;
        }
    }
    let mut bogus = command("crypto", &[]);
    bogus.put("token", "deadbeef");
    send(&mut stream, &bogus);
    let frames = read_until_release(&mut stream);
    let refused = message_text(&frames);
    assert!(
        refused.contains("session has expired"),
        "an unauthenticated command was not refused: {refused:?}"
    );
    assert!(
        !refused.contains("locking"),
        "an unauthenticated command reached the lock handler: {refused:?}"
    );

    let commit_opened = message_text(&authenticated_request(
        &commit,
        "alice",
        "alice-password-1",
        &command("user-opened", &[]),
    ));
    assert!(
        !commit_opened.contains("*locked*"),
        "an unauthenticated replica command reached the commit server: {commit_opened:?}"
    );

    // The same command on an authenticated replica connection is forwarded.
    let mut stream = login_stream(&replica, "alice", "alice-password-1");
    send(&mut stream, &command("user-lock", &["a.txt"]));
    let frames = read_until_release(&mut stream);
    let forwarded = message_text(&frames);
    assert!(
        forwarded.contains("//depot/a.txt - locking"),
        "an authenticated command was not forwarded: {forwarded:?}"
    );

    let commit_opened = message_text(&authenticated_request(
        &commit,
        "alice",
        "alice-password-1",
        &command("user-opened", &[]),
    ));
    assert!(
        commit_opened.contains("*locked*"),
        "the commit server did not record the authenticated forward: {commit_opened:?}"
    );
    let replica_opened = message_text(&authenticated_request(
        &replica,
        "alice",
        "alice-password-1",
        &command("user-opened", &[]),
    ));
    assert!(
        !replica_opened.contains("*locked*"),
        "the replica must not decide the forwarded lock locally: {replica_opened:?}"
    );
}

#[test]
fn replica_serves_sync_from_its_local_snapshot() {
    let commit = Server::start(&[("FORCECRAFT_FORWARD_USERS", "alice")], "sync-commit");
    seed_submitted_file(&commit, "//depot/sync.txt", "sync-body");
    let replica = Server::start(
        &[
            ("FORCECRAFT_REPLICA", "1"),
            ("FORCECRAFT_MASTER", &commit.addr),
            ("FORCECRAFT_COMMIT_SERVER", &commit.addr),
        ],
        "sync-replica",
    );
    let frames = request(&replica, &command("user-pull", &[]));
    assert!(
        message_text(&frames).contains("Pulled change"),
        "replica did not pull the submitted file: {:?}",
        message_text(&frames)
    );

    let mut stream = replica.connect();
    send(&mut stream, &command("user-sync", &["-f", "sync.txt"]));
    let mut frames = Vec::new();
    let mut acknowledged = 0usize;
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("client-Ack") && frame.get_str("handle") == Some("sync") {
            acknowledged += 1;
            let mut took = command("dm-TookFile", &[]);
            took.put("handle", "sync");
            send(&mut stream, &took);
        }
        let done = frame.func() == Some("release")
            || (frame.func() == Some("release2"));
        frames.push(frame);
        if done {
            break;
        }
    }
    let text = message_text(&frames);
    assert!(
        !text.contains("not in the forwarded write/lock subset"),
        "replica sync was still rejected: {text:?}"
    );
    assert!(
        acknowledged >= 1,
        "replica sync did not ask for a file acknowledgement: {frames:?}"
    );
    assert!(
        frames.iter().any(|frame| {
            frame.func() == Some("client-OpenFile")
                && frame
                    .get_str("path")
                    .is_some_and(|path| path.ends_with("sync.txt"))
        }),
        "replica sync did not stream the snapshot file: {frames:?}"
    );

    let replica_opened = message_text(&request(&replica, &command("user-opened", &[])));
    assert!(
        !replica_opened.contains("*locked*"),
        "sync must not create a local lock: {replica_opened:?}"
    );
    let commit_opened = message_text(&request(&commit, &command("user-opened", &[])));
    assert!(
        commit_opened.is_empty() || !commit_opened.contains("*locked*"),
        "sync must not change commit locks: {commit_opened:?}"
    );
}

/// One forwarded connection is held open by a stand-in commit peer until the
/// test releases it. With a cap of one, a second client must be refused before
/// a second connection is opened, and a command sent after the first reply must
/// forward normally again.
#[test]
fn replication_forwarding_caps_concurrent_connections_and_refuses_excess() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind stand-in commit");
    let addr = listener.local_addr().unwrap().to_string();
    let (held_tx, held_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();

    let commit_peer = std::thread::spawn(move || {
        for index in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept forwarded connection");
            let request = decode(&mut stream)
                .expect("read forwarded request")
                .expect("forwarded request frame");
            assert_eq!(request.func(), Some("fc-forward"));
            if index == 0 {
                held_tx.send(()).expect("signal the held request");
                release_rx
                    .recv_timeout(Duration::from_secs(20))
                    .expect("release the held request");
            }
            let mut reply = Message::new();
            reply
                .put("func", "client-Message")
                .put("fmt0", "Property %name% added.")
                .put("name", if index == 0 { "held" } else { "released" });
            stream.write_all(&encode(&reply)).expect("write reply");
            let mut release = Message::new();
            release.put("func", "release");
            stream.write_all(&encode(&release)).expect("write release");
            stream.flush().expect("flush reply");
        }
    });

    let replica = Server::start(
        &[
            ("FORCECRAFT_REPLICA", "1"),
            ("FORCECRAFT_MASTER", &addr),
            ("FORCECRAFT_COMMIT_SERVER", &addr),
            ("FORCECRAFT_FORWARD_MAX_INFLIGHT", "1"),
            ("FORCECRAFT_FORWARD_MAX_INFLIGHT_PER_USER", "1"),
        ],
        "cap-replica",
    );

    // First client holds the only permitted forwarded connection.
    let mut held = replica.connect();
    send(
        &mut held,
        &command("user-property", &["-a", "-n", "held", "-v", "1"]),
    );
    held_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the first forwarded request did not reach the commit peer");

    // A second client must be refused immediately rather than opening a second
    // connection to the commit server.
    let refused = message_text(&request(
        &replica,
        &command("user-property", &["-a", "-n", "excess", "-v", "1"]),
    ));
    assert!(
        refused.contains("forwarding capacity exceeded"),
        "the over-cap request was not refused: {refused:?}"
    );
    assert!(
        !refused.contains("Property excess added"),
        "the over-cap request reached the commit peer: {refused:?}"
    );

    // Release the first request: its real reply is relayed and the slot returns.
    release_tx.send(()).expect("release the commit peer");
    let held_reply = message_text(&read_until_release(&mut held));
    assert!(
        held_reply.contains("Property held added."),
        "the permitted forwarded command did not relay its reply: {held_reply:?}"
    );

    // A later command proves the permit was released after the reply.
    let next = message_text(&request(
        &replica,
        &command("user-property", &["-a", "-n", "next", "-v", "1"]),
    ));
    assert!(
        next.contains("Property released added."),
        "forwarding did not resume after the held request finished: {next:?}"
    );

    commit_peer.join().expect("stand-in commit peer panicked");
}

/// A signed snapshot body captured from a master, or rebuilt with a chosen
/// timestamp. The test knows the shared secret, so it can model both a real
/// capture and a second snapshot made in the same wall-clock second.
#[derive(Clone)]
struct CapturedSnapshot {
    data: String,
    ts: String,
    mac: String,
}

fn capture_snapshot(server: &Server) -> CapturedSnapshot {
    let mut stream = server.connect();
    let mut hello = Message::new();
    hello.put("func", "protocol");
    send(&mut stream, &hello);
    let _ = read_frame(&mut stream);
    send(&mut stream, &forcecraft::repl::dump_request(SECRET, false));
    loop {
        let frame = read_frame(&mut stream);
        if frame.func() == Some("fc-state") {
            return CapturedSnapshot {
                data: frame
                    .get_str("data")
                    .expect("snapshot data")
                    .to_string(),
                ts: frame.get_str("ts").expect("snapshot timestamp").to_string(),
                mac: frame.get_str("mac").expect("snapshot mac").to_string(),
            };
        }
        assert_ne!(
            frame.func(),
            Some("release"),
            "master did not return a snapshot"
        );
    }
}

fn signed_snapshot(data: &str, timestamp: u64) -> CapturedSnapshot {
    CapturedSnapshot {
        data: data.to_string(),
        ts: timestamp.to_string(),
        mac: forcecraft::repl::compute_mac(SECRET, timestamp, data),
    }
}

fn push_snapshot(server: &Server, snapshot: &CapturedSnapshot, master: &str) -> Vec<Message> {
    let mut request_frame = Message::new();
    request_frame
        .put("func", "fc-loadstate")
        .put("data", snapshot.data.as_str())
        .put("ts", snapshot.ts.as_str())
        .put("mac", snapshot.mac.as_str())
        .put("masterAddr", master);
    request(server, &request_frame)
}

fn applied_stamp(server: &Server) -> u64 {
    let path = server.root.join("replication.stamp");
    let text = std::fs::read_to_string(path).expect("replica stamp file");
    text.split_whitespace()
        .next()
        .expect("stamp timestamp")
        .parse()
        .expect("numeric stamp timestamp")
}

fn has_error(frames: &[Message]) -> bool {
    frames.iter().any(|frame| frame.func() == Some("client-Message"))
}

/// One bounded content-write command. `source` and `body` are present only on
/// the replica-side staging request: the signed descriptor carries neither.
fn content_frame(
    action: &str,
    depot: &str,
    body: &[u8],
    source: Option<&str>,
    include_body: bool,
) -> Message {
    let digest = Sha256::digest(body);
    let id: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut msg = command_as_client(
        "user-contentwrite",
        &[action, depot, &id, &body.len().to_string()],
        "alice",
        "ws1",
    );
    msg.put("desc", "forwarded content");
    if let Some(source) = source {
        msg.put("sourceAddr", source);
    }
    if include_body {
        msg.put("data", body);
    }
    msg
}

fn depot_files(server: &Server) -> String {
    message_text(&request(server, &command("user-files", &["//depot/..."])))
}

fn all_changes(server: &Server) -> String {
    message_text(&request(server, &command("user-changes", &[])))
}

fn archive_file(server: &Server, depot: &str) -> PathBuf {
    server.root.join("archive").join(depot.trim_start_matches('/'))
}

fn content_replica_pair(tag: &str) -> (Server, Server) {
    let commit = Server::start(&[("FORCECRAFT_FORWARD_USERS", "alice")], tag);
    let replica = Server::start(
        &[
            ("FORCECRAFT_REPLICA", "1"),
            ("FORCECRAFT_MASTER", &commit.addr),
            ("FORCECRAFT_COMMIT_SERVER", &commit.addr),
        ],
        &format!("{tag}-replica"),
    );
    (commit, replica)
}

fn edge_files(server: &Server) -> String {
    message_text(&request(
        server,
        &command("user-files", &["//depot/..."]),
    ))
}

/// A commit server whose content-save failure can be switched on with a file.
/// The server-side hook is test-only and fires after verification, so the
/// counter and permission checks still run normally on every attempt.
fn content_fault_pair(tag: &str) -> (Server, Server, PathBuf) {
    let root = temp_root(tag);
    let flag = root.join("fail-content-save");
    let flag_text = flag.to_string_lossy().into_owned();
    let commit = Server::start_with_root(
        root,
        &[
            ("FORCECRAFT_FORWARD_USERS", "alice"),
            ("FORCECRAFT_TEST_FAIL_CONTENT_SAVE", &flag_text),
        ],
    );
    let replica = Server::start(
        &[
            ("FORCECRAFT_REPLICA", "1"),
            ("FORCECRAFT_MASTER", &commit.addr),
            ("FORCECRAFT_COMMIT_SERVER", &commit.addr),
        ],
        &format!("{tag}-replica"),
    );
    (commit, replica, flag)
}

fn arm_content_fault(flag: &std::path::Path) {
    std::fs::write(flag, "fail").expect("arm the content save fault");
}

fn disarm_content_fault(flag: &std::path::Path) {
    std::fs::remove_file(flag).expect("disarm the content save fault");
}

#[test]
fn replication_snapshot_replay_is_refused_between_two_servers() {
    let master = Server::start(&[], "snapshot-master");
    seed_submitted_file(&master, "//depot/a.txt", "first body");
    // The receiver is an edge/mainline server, not a read-only replica: the
    // signed push path accepts `fc-loadstate` only where snapshots are allowed
    // to change local state.
    let edge = Server::start(
        &[("FORCECRAFT_MASTER", &master.addr)],
        "snapshot-edge",
    );

    let pulled = message_text(&request(&edge, &command("user-pull", &[])));
    assert!(
        pulled.contains("Pulled change"),
        "edge did not pull the first snapshot: {pulled:?}"
    );
    assert!(
        edge_files(&edge).contains("a.txt"),
        "the pulled snapshot is missing the first file"
    );

    // Install a captured first snapshot at a known timestamp. The edge
    // already has a stamp from the pull, so the chosen value is strictly newer.
    let captured_v1 = capture_snapshot(&master);
    let ts1 = forcecraft::repl::now_unix().max(applied_stamp(&edge) + 1);
    let v1 = signed_snapshot(&captured_v1.data, ts1);
    let output = push_snapshot(&edge, &v1, &master.addr);
    assert!(!has_error(&output), "first snapshot was refused: {output:?}");
    assert_eq!(applied_stamp(&edge), ts1);

    // The identical signed body is an idempotent re-send: accepted without an
    // error, without moving the stamp and without changing any file row.
    let output = push_snapshot(&edge, &v1, &master.addr);
    assert!(!has_error(&output), "an identical re-send was refused: {output:?}");
    assert_eq!(applied_stamp(&edge), ts1);
    assert!(edge_files(&edge).contains("a.txt"));
    assert!(!edge_files(&edge).contains("b.txt"));

    // A second file produces a newer snapshot. Its timestamp is chosen under
    // test control so the equal-timestamp case below cannot pass accidentally.
    seed_submitted_file(&master, "//depot/b.txt", "second body");
    let captured_v2 = capture_snapshot(&master);
    let ts2 = ts1 + 1;
    let v2 = signed_snapshot(&captured_v2.data, ts2);
    let output = push_snapshot(&edge, &v2, &master.addr);
    assert!(!has_error(&output), "newer snapshot was refused: {output:?}");
    assert_eq!(applied_stamp(&edge), ts2);
    let files = edge_files(&edge);
    assert!(files.contains("a.txt") && files.contains("b.txt"), "{files:?}");

    // Replaying the captured older body is refused, even though its signature
    // is still inside the accepted clock window.
    let output = push_snapshot(&edge, &v1, &master.addr);
    let text = message_text(&output);
    assert!(
        text.contains("older than the state already applied"),
        "the older captured snapshot was not refused: {text:?}"
    );
    assert_eq!(applied_stamp(&edge), ts2);
    let files = edge_files(&edge);
    assert!(files.contains("a.txt") && files.contains("b.txt"), "{files:?}");

    // The rollback attempt that matters for equal timestamps: the old body
    // presented with the newest signed second. It must not win over the state
    // already accepted at that second.
    let equal_ts = signed_snapshot(&captured_v1.data, ts2);
    let output = push_snapshot(&edge, &equal_ts, &master.addr);
    let text = message_text(&output);
    assert!(
        text.contains("already applied here"),
        "an equal-timestamp replacement was not refused: {text:?}"
    );
    assert_eq!(applied_stamp(&edge), ts2);
    let files = edge_files(&edge);
    assert!(files.contains("a.txt") && files.contains("b.txt"), "{files:?}");

    // The exact newest body remains idempotent after the rejected attempts.
    let output = push_snapshot(&edge, &v2, &master.addr);
    assert!(!has_error(&output), "the newest re-send was refused: {output:?}");
    assert_eq!(applied_stamp(&edge), ts2);
    let files = edge_files(&edge);
    assert!(files.contains("a.txt") && files.contains("b.txt"), "{files:?}");
}

/// One supported content write is applied only on the commit server. The
/// replica shows the new file only after the next `p4 pull`.
#[test]
fn replication_forwards_one_content_write_and_refreshes_only_on_pull() {
    let (commit, replica) = content_replica_pair("content-commit");

    let pulled = message_text(&request(&replica, &command("user-pull", &[])));
    assert!(
        pulled.contains("Pulled change"),
        "replica did not pull the empty snapshot: {pulled:?}"
    );
    assert!(!depot_files(&replica).contains("fwd.txt"));

    let body = b"forwarded body";
    let reply = message_text(&request(
        &replica,
        &content_frame("add", "//depot/fwd.txt", body, None, true),
    ));
    assert!(
        reply.contains("fwd.txt - added in change"),
        "the content write was not relayed: {reply:?}"
    );
    assert!(
        reply.contains("refreshes only on its next pull"),
        "the success reply did not announce the pull-only refresh: {reply:?}"
    );

    // The commit server owns the write; the replica snapshot is untouched.
    assert!(depot_files(&commit).contains("fwd.txt"));
    assert_eq!(
        std::fs::read(archive_file(&commit, "//depot/fwd.txt")).expect("commit archive"),
        body
    );
    assert!(!depot_files(&replica).contains("fwd.txt"));
    assert!(!archive_file(&replica, "//depot/fwd.txt").exists());

    // Refresh happens only on pull. A master signing two different snapshots
    // inside one second would make the second one an equal-timestamp replay,
    // so cross the second boundary before pulling again.
    std::thread::sleep(Duration::from_millis(1_100));
    let pulled = message_text(&request(&replica, &command("user-pull", &[])));
    assert!(
        pulled.contains("Pulled change"),
        "the second pull was refused: {pulled:?}"
    );
    assert!(depot_files(&replica).contains("fwd.txt"));
    assert_eq!(
        std::fs::read(archive_file(&replica, "//depot/fwd.txt")).expect("replica archive"),
        body
    );
}

/// The bounded subset refuses an oversized body, an unsupported action and a
/// body whose SHA-256 does not match its declared id. None of them changes
/// either server's depot state.
#[test]
fn replication_content_write_refuses_oversized_and_unsupported_without_state_change() {
    let (commit, replica) = content_replica_pair("content-refuse");

    let oversized = vec![7u8; 65_537];
    let reply = message_text(&request(
        &replica,
        &content_frame("add", "//depot/big.txt", &oversized, None, true),
    ));
    assert!(
        reply.contains("exceeds the 65536-byte forwarded subset limit"),
        "oversized content was not refused: {reply:?}"
    );

    let reply = message_text(&request(
        &replica,
        &content_frame("replace", "//depot/bad.txt", b"body", None, true),
    ));
    assert!(
        reply.contains("not in the forwarded subset"),
        "unsupported action was not refused: {reply:?}"
    );

    let mut mismatched = content_frame("add", "//depot/bad.txt", b"correct", None, true);
    mismatched.put("data", b"tamperd".as_slice());
    let reply = message_text(&request(&replica, &mismatched));
    assert!(
        reply.contains("sha256 does not match"),
        "a mismatched body was staged: {reply:?}"
    );

    // The same command sent straight to the commit server has no signed
    // envelope, so it is refused even though the body is well formed.
    let direct = message_text(&request(
        &commit,
        &content_frame("add", "//depot/direct.txt", b"body", None, true),
    ));
    assert!(
        direct.contains("only through the signed forwarding channel"),
        "an unsigned content write reached the commit handler: {direct:?}"
    );

    for path in ["big.txt", "bad.txt", "direct.txt"] {
        assert!(!depot_files(&commit).contains(path));
        assert!(!depot_files(&replica).contains(path));
        let depot = format!("//depot/{path}");
        assert!(!archive_file(&commit, &depot).exists());
        assert!(!archive_file(&replica, &depot).exists());
    }
}

/// Replaying a captured content write is refused by the signed counter, and a
/// commit server that is gone produces an explicit error with no local write.
#[test]
fn replication_content_write_replay_and_transport_failure_leave_no_state_change() {
    let (mut commit, replica) = content_replica_pair("content-replay");
    let body = b"replay body";

    // Stage the body once through the supported path, then send the same
    // staged object to a different path under a test-controlled replica id.
    let staged = message_text(&request(
        &replica,
        &content_frame("add", "//depot/staged.txt", body, None, true),
    ));
    assert!(
        staged.contains("staged.txt - added in change"),
        "staging write was refused: {staged:?}"
    );

    let descriptor = content_frame(
        "add",
        "//depot/replay.txt",
        body,
        Some(&replica.addr),
        false,
    );
    let signed = signed_forward_frame("content-replay-replica", 1, &descriptor, SECRET);
    let first = message_text(&request(&commit, &signed));
    assert!(
        first.contains("replay.txt - added in change"),
        "the first signed content write was refused: {first:?}"
    );
    let changes = all_changes(&commit);

    let replay = message_text(&request(&commit, &signed));
    assert!(
        replay.contains("replay rejected"),
        "the captured content frame was not refused: {replay:?}"
    );
    assert_eq!(all_changes(&commit), changes, "a replay changed commit state");
    assert_eq!(
        std::fs::read(archive_file(&commit, "//depot/replay.txt")).expect("replay archive"),
        body
    );

    // A missing commit server is reported precisely and never applied here.
    commit.stop();
    let failed = message_text(&request(
        &replica,
        &content_frame("add", "//depot/failed.txt", b"failed body", None, true),
    ));
    assert!(
        failed.contains("is unreachable"),
        "an unreachable commit was not reported: {failed:?}"
    );
    assert!(!depot_files(&replica).contains("failed.txt"));
    assert!(!archive_file(&replica, "//depot/failed.txt").exists());

    commit.restart(&[("FORCECRAFT_FORWARD_USERS", "alice")]);
    assert!(!depot_files(&commit).contains("failed.txt"));
    assert!(!archive_file(&commit, "//depot/failed.txt").exists());
}

/// A save failure after verification must undo the in-memory file, change and
/// counters as well as the archive mirror. A later successful retry gets the
/// same change number, so no partial row from the failed attempt survives.
#[test]
fn replication_content_write_save_failure_rolls_back_without_partial_state() {
    let (commit, replica, flag) = content_fault_pair("content-rollback-add");
    arm_content_fault(&flag);

    let failed = message_text(&request(
        &replica,
        &content_frame("add", "//depot/rollback.txt", b"failed body", None, true),
    ));
    assert!(
        failed.contains("could not persist the change"),
        "the save failure was not reported: {failed:?}"
    );
    assert!(
        !failed.contains("added in change"),
        "a failed save was reported as a success: {failed:?}"
    );
    assert!(
        !failed.contains("refreshes only on its next pull"),
        "the refresh notice was sent for a failed write: {failed:?}"
    );

    // The commit process is still serving. Its in-memory state must show
    // nothing from the failed command even though verification succeeded.
    assert!(
        !depot_files(&commit).contains("rollback.txt"),
        "a failed write left a file row in memory"
    );
    assert!(
        !all_changes(&commit).contains("Change 1"),
        "a failed write left a change row in memory"
    );
    assert!(!archive_file(&commit, "//depot/rollback.txt").exists());
    assert!(
        !depot_files(&replica).contains("rollback.txt"),
        "the replica applied a forwarded write locally"
    );

    disarm_content_fault(&flag);
    // The next command proves next_change and the counters were restored: the
    // retry takes change 1, not the number reserved by the failed attempt.
    let retry = message_text(&request(
        &replica,
        &content_frame("add", "//depot/rollback.txt", b"retry body", None, true),
    ));
    assert!(
        retry.contains("rollback.txt - added in change 1"),
        "the retry did not reuse the rolled-back change: {retry:?}"
    );
    assert!(retry.contains("refreshes only on its next pull"));
    assert_eq!(
        std::fs::read(archive_file(&commit, "//depot/rollback.txt"))
            .expect("retried archive"),
        b"retry body"
    );
    assert!(
        !depot_files(&replica).contains("rollback.txt"),
        "the replica view changed without a pull"
    );
}

/// A failed edit must leave the previous revision and its archive bytes in
/// place. The rollback restores the published mirror as well as the row.
#[test]
fn replication_content_write_save_failure_restores_the_previous_revision() {
    let (commit, replica, flag) = content_fault_pair("content-rollback-edit");
    let depot = "//depot/keep.txt";

    let first = message_text(&request(
        &replica,
        &content_frame("add", depot, b"first body", None, true),
    ));
    assert!(
        first.contains("keep.txt - added in change 1"),
        "the seed write failed: {first:?}"
    );
    let before_changes = all_changes(&commit);
    let before_archive = std::fs::read(archive_file(&commit, depot)).expect("seed archive");

    arm_content_fault(&flag);
    let failed = message_text(&request(
        &replica,
        &content_frame("edit", depot, b"second body", None, true),
    ));
    assert!(
        failed.contains("could not persist the change"),
        "the edit save failure was not reported: {failed:?}"
    );
    assert_eq!(
        all_changes(&commit), before_changes,
        "a failed edit left a change row in memory"
    );
    assert_eq!(
        std::fs::read(archive_file(&commit, depot)).expect("restored archive"),
        before_archive,
        "a failed edit replaced the published mirror"
    );

    disarm_content_fault(&flag);
    let retry = message_text(&request(
        &replica,
        &content_frame("edit", depot, b"second body", None, true),
    ));
    assert!(
        retry.contains("keep.txt - edited in change 2"),
        "the retried edit did not reuse the rolled-back change: {retry:?}"
    );
    assert_eq!(
        std::fs::read(archive_file(&commit, depot)).expect("edited archive"),
        b"second body"
    );
    assert!(
        !depot_files(&replica).contains("keep.txt"),
        "the replica must still wait for a pull"
    );

    std::thread::sleep(Duration::from_millis(1_100));
    let pulled = message_text(&request(&replica, &command("user-pull", &[])));
    assert!(
        pulled.contains("Pulled change"),
        "the refresh pull failed: {pulled:?}"
    );
    assert!(depot_files(&replica).contains("keep.txt"));
}

/// Two servers only: the source commits two bounded writes from its own CAS,
/// and a follower consumes the signed journal without a staging third server.
fn journal_pair(tag: &str) -> (Server, Server) {
    let source = Server::start(
        &[
            ("FORCECRAFT_JOURNAL_ID", "journal-source"),
            ("FORCECRAFT_FORWARD_USERS", "alice"),
        ],
        tag,
    );
    let follower = Server::start(
        &[("FORCECRAFT_MASTER", &source.addr)],
        &format!("{tag}-follower"),
    );
    (source, follower)
}

/// Commit one bounded edit directly through the signed envelope. The body is
/// already in the source CAS from the seed submit, so the source can fetch it
/// from its own listener and publish a journal record for the new change.
fn journal_commit(source: &Server, depot: &str, body: &[u8], seq: u64) -> String {
    let descriptor = content_frame("edit", depot, body, Some(&source.addr), false);
    let signed = signed_forward_frame("journal-writer", seq, &descriptor, SECRET);
    let text = message_text(&request(source, &signed));
    assert!(
        text.contains("edited in change"),
        "the journaled commit was refused: {text:?}"
    );
    assert!(
        std::fs::read_to_string(source.root.join("replication-journal.jsonl"))
            .expect("source journal")
            .lines()
            .count()
            >= seq as usize,
        "the source did not append journal record {seq}"
    );
    text
}

fn journal_follow(follower: &Server) -> String {
    message_text(&request(follower, &command("user-journalfollow", &[])))
}

fn journal_cursor_path(server: &Server) -> PathBuf {
    server.root.join("replication-journal.cursor")
}

/// A supported multi-commit flow: two signed journal records are applied in
/// sequence, an identical retry is a no-op, and no open or lock is created on
/// the follower. The source keeps authority for every change.
#[test]
fn replication_journal_follows_two_commits_in_order_without_local_locks() {
    let (source, follower) = journal_pair("journal-order");
    let first = b"first journal body".to_vec();
    let second = b"second journal body".to_vec();
    seed_submitted_file(&source, "//depot/j1.txt", &String::from_utf8_lossy(&first));
    seed_submitted_file(&source, "//depot/j2.txt", &String::from_utf8_lossy(&second));

    journal_commit(&source, "//depot/j1.txt", &first, 1);
    journal_commit(&source, "//depot/j2.txt", &second, 2);
    assert!(!depot_files(&follower).contains("j1.txt"));
    assert!(!depot_files(&follower).contains("j2.txt"));

    let followed = journal_follow(&follower);
    assert!(
        followed.contains("Followed 2 journal change(s); cursor is 2"),
        "the follower did not apply both records in order: {followed:?}"
    );
    let files = depot_files(&follower);
    assert!(
        files.contains("j1.txt") && files.contains("j2.txt"),
        "the journaled files are missing locally: {files:?}"
    );
    assert_eq!(
        std::fs::read(archive_file(&follower, "//depot/j1.txt")).expect("first archive"),
        first
    );
    assert_eq!(
        std::fs::read(archive_file(&follower, "//depot/j2.txt")).expect("second archive"),
        second
    );
    assert_eq!(
        journal_cursor_path(&follower)
            .exists()
            .then(|| std::fs::read_to_string(journal_cursor_path(&follower)).unwrap()),
        Some(format!("journal-source 2 {}\n", {
            let text = std::fs::read_to_string(source.root.join("replication-journal.jsonl"))
                .expect("source journal");
            let line = text.lines().nth(1).expect("second journal record");
            forcecraft::repl::payload_digest(line)
        }))
    );

    // Journal records carry submitted changes only. The follower must not own
    // an open or a lock for either path.
    let opened = message_text(&request(&follower, &command("user-opened", &[])));
    assert!(
        !opened.contains("*locked*"),
        "journal following created a local lock: {opened:?}"
    );

    // The durable cursor makes the same batch an explicit no-op retry.
    let retry = journal_follow(&follower);
    assert!(
        retry.contains("Followed 0 journal change(s); cursor is 2"),
        "an up-to-date follower changed state: {retry:?}"
    );
    assert!(depot_files(&follower).contains("j2.txt"));
}

/// A deterministic save fault at the follower's stamped save boundary must
/// leave no partial file, change, archive or cursor. The disarmed retry then
/// applies the same signed record, and a forged cursor head is refused without
/// touching state.
#[test]
fn replication_journal_follow_rolls_back_a_failed_save_and_refuses_a_broken_chain() {
    let source = Server::start(
        &[
            ("FORCECRAFT_JOURNAL_ID", "journal-source"),
            ("FORCECRAFT_FORWARD_USERS", "alice"),
        ],
        "journal-rollback",
    );
    let follower_root = temp_root("journal-rollback-follower");
    let flag = follower_root.join("fail-journal-save");
    let flag_text = flag.to_string_lossy().into_owned();
    let follower = Server::start_with_root(
        follower_root,
        &[
            ("FORCECRAFT_MASTER", &source.addr),
            ("FORCECRAFT_TEST_FAIL_JOURNAL_SAVE", &flag_text),
        ],
    );
    let body = b"rollback journal body".to_vec();
    seed_submitted_file(&source, "//depot/jrb.txt", &String::from_utf8_lossy(&body));
    journal_commit(&source, "//depot/jrb.txt", &body, 1);

    arm_content_fault(&flag);
    let failed = journal_follow(&follower);
    assert!(
        failed.contains("journal state could not be saved")
            && failed.contains("injected replication save failure"),
        "the save fault was not reported: {failed:?}"
    );
    assert!(
        !failed.contains("Followed"),
        "a failed save was reported as success: {failed:?}"
    );
    assert!(!depot_files(&follower).contains("jrb.txt"));
    assert!(!archive_file(&follower, "//depot/jrb.txt").exists());
    assert!(!journal_cursor_path(&follower).exists());

    disarm_content_fault(&flag);
    let retried = journal_follow(&follower);
    assert!(
        retried.contains("Followed 1 journal change(s); cursor is 1"),
        "the disarmed retry did not apply the record: {retried:?}"
    );
    assert_eq!(
        std::fs::read(archive_file(&follower, "//depot/jrb.txt")).expect("retried archive"),
        body
    );

    // A cursor pointing at a different chain head must be refused by the
    // source before any entry is sent, leaving follower state untouched.
    let forged = format!("journal-source 1 {}\n", "0".repeat(64));
    std::fs::write(journal_cursor_path(&follower), forged).expect("forge the cursor head");
    let refused = journal_follow(&follower);
    assert!(
        refused.contains("journal chain digest does not match"),
        "a broken chain was not refused: {refused:?}"
    );
    assert_eq!(
        std::fs::read(archive_file(&follower, "//depot/jrb.txt")).expect("preserved archive"),
        body
    );

    // A request whose counter is stale is refused at the source as well. The
    // follower's own replay counter and snapshot guard are unchanged.
    let mut stale = Message::new();
    stale
        .put("func", "fc-journal")
        .put("journal", "journal-source")
        .put("replica", "journal-follower")
        .put("cursor", "0")
        .put("head", "")
        .put("ts", forcecraft::repl::now_unix().to_string())
        .put("mac", "00".repeat(32));
    let text = message_text(&request(&source, &stale));
    assert!(
        text.contains("journal refused"),
        "a forged journal request was not refused: {text:?}"
    );
}

fn topology_text(server: &Server) -> String {
    message_text(&request(server, &command("user-topology", &[])))
}

fn wait_for_topology<F: Fn(&str) -> bool>(
    server: &Server,
    predicate: F,
    timeout: Duration,
) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let text = topology_text(server);
        if predicate(&text) {
            return text;
        }
        if Instant::now() >= deadline {
            panic!("topology did not reach the expected state: {text}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A standby registers with the commit server, reports its journal cursor and
/// lag, goes stale with an explicit reason when stopped, and both the commit
/// identity and the stale registry survive a commit-server restart. A forged
/// registration is refused and never creates an invented node.
#[test]
fn replication_topology_registers_refreshes_marks_stale_and_survives_restart() {
    let commit_env: &[(&str, &str)] = &[
        ("FORCECRAFT_SERVER_NAME", "commit-node"),
        ("FORCECRAFT_JOURNAL_ID", "journal-source"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
        ("FORCECRAFT_TOPOLOGY_STALE_SECONDS", "2"),
        ("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS", "1"),
    ];
    let mut commit = Server::start(commit_env, "topology-commit");
    let standby_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "standby-node"),
        ("FORCECRAFT_MASTER", commit.addr.as_str()),
        ("FORCECRAFT_COMMIT_SERVER", commit.addr.as_str()),
        ("FORCECRAFT_TOPOLOGY_STALE_SECONDS", "2"),
        ("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS", "1"),
    ];
    let mut standby = Server::start(&standby_env, "topology-standby");

    let text = wait_for_topology(
        &commit,
        |text| text.contains("name=standby-node") && text.contains("health=live"),
        Duration::from_secs(10),
    );
    assert!(
        text.contains(&format!(
            "Server: name=commit-node role=commit address={} epoch=0 cursor=0 lag=0 health=live",
            commit.addr
        )),
        "commit identity was not reported from the persisted record: {text}"
    );
    let standby_line = text
        .lines()
        .find(|line| line.contains("name=standby-node"))
        .unwrap_or_else(|| panic!("standby row missing: {text}"));
    assert!(
        standby_line.contains("role=standby")
            && standby_line.contains(&format!("address={}", standby.addr))
            && standby_line.contains("cursor=0 lag=0 health=live"),
        "standby role, address, cursor or lag were not reported: {text}"
    );

    // A journal record advances the commit head; the standby's reported cursor
    // still sits at zero, so lag is visible before it follows the journal.
    let body = b"topology journal body".to_vec();
    seed_submitted_file(
        &commit,
        "//depot/topo.txt",
        &String::from_utf8_lossy(&body),
    );
    journal_commit(&commit, "//depot/topo.txt", &body, 1);
    let text = wait_for_topology(
        &commit,
        |text| text.contains("name=standby-node") && text.contains("cursor=0 lag=1"),
        Duration::from_secs(6),
    );
    assert!(
        text.contains(&format!(
            "Server: name=commit-node role=commit address={} epoch=0 cursor=1 lag=0 health=live",
            commit.addr
        )),
        "commit journal cursor did not advance: {text}"
    );

    // Following the journal advances the standby cursor; its next registration
    // refreshes the registry and clears the lag.
    let followed = journal_follow(&standby);
    assert!(
        followed.contains("Followed 1 journal change(s); cursor is 1"),
        "standby did not follow the journal: {followed:?}"
    );
    let text = wait_for_topology(
        &commit,
        |text| text.contains("name=standby-node") && text.contains("cursor=1 lag=0"),
        Duration::from_secs(8),
    );
    assert!(
        text.contains("name=standby-node role=standby")
            && text.contains("health=live"),
        "refreshed standby was not live: {text}"
    );

    // Stopping the standby leaves the persisted entry visible with an explicit
    // stale reason after the configured timeout.
    standby.stop();
    std::thread::sleep(Duration::from_millis(3_300));
    let text = topology_text(&commit);
    assert!(
        text.contains("Server: name=standby-node role=standby")
            && text.contains("health=stale")
            && text.contains("reason=no heartbeat for")
            && text.contains("stale after 2s"),
        "stopped standby was not marked stale with a reason: {text}"
    );

    // An unauthenticated registration frame is refused and contributes no node.
    let mut forged = Message::new();
    forged
        .put("func", "fc-register")
        .put("name", "ghost-node")
        .put("address", "127.0.0.1:45999")
        .put("role", "standby")
        .put("epoch", "0")
        .put("cursor", "0")
        .put("ts", forcecraft::repl::now_unix().to_string())
        .put("mac", "00".repeat(32));
    let refused = message_text(&request(&commit, &forged));
    assert!(
        refused.contains("Registration refused"),
        "a forged registration was not refused: {refused:?}"
    );
    assert!(
        !topology_text(&commit).contains("ghost-node"),
        "a forged registration invented a topology node"
    );

    // Restarting the commit server keeps its persisted identity and the stale
    // standby entry from the registry, while the address follows the new port.
    commit.restart(commit_env);
    let text = topology_text(&commit);
    assert!(
        text.contains("Server: name=commit-node role=commit")
            && text.contains(&format!("address={} ", commit.addr))
            && text.contains("epoch=0"),
        "commit identity did not survive restart: {text}"
    );
    assert!(
        text.contains("Server: name=standby-node role=standby")
            && text.contains("health=stale")
            && text.contains("reason=no heartbeat for"),
        "stale registry entry did not survive restart: {text}"
    );

    // Restarting the standby keeps its persisted name; it re-registers against
    // the new commit address and becomes live again with a new address.
    let new_commit_addr = commit.addr.clone();
    let restart_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "standby-node"),
        ("FORCECRAFT_MASTER", new_commit_addr.as_str()),
        ("FORCECRAFT_COMMIT_SERVER", new_commit_addr.as_str()),
        ("FORCECRAFT_TOPOLOGY_STALE_SECONDS", "2"),
        ("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS", "1"),
    ];
    standby.restart(&restart_env);
    let standby_addr = standby.addr.clone();
    let text = wait_for_topology(
        &commit,
        |text| {
            text.contains("name=standby-node")
                && text.contains(&format!("address={standby_addr}"))
                && text.contains("health=live")
        },
        Duration::from_secs(10),
    );
    assert!(
        text.contains("name=standby-node role=standby")
            && text.contains("cursor=1 lag=0"),
        "restarted standby did not refresh its registry row: {text}"
    );
}

/// Open a tracked file through the multi-frame open exchange. The open record
/// is inserted before the flush; dropping the connection completes the test
/// setup without waiting for the later `dm-OpenFile` release.
fn open_file_as(server: &Server, user: &str, client: &str, path: &str) -> String {
    let mut stream = server.connect();
    let cwd = if client == "ws1" { "/ws" } else { "/ws-bob" };
    send(
        &mut stream,
        &command_in("user-edit", &[path], user, client, cwd),
    );
    let mut frames = Vec::new();
    loop {
        let frame = read_frame(&mut stream);
        let done = frame.func() == Some("flush1");
        frames.push(frame);
        if done {
            break;
        }
    }
    message_text(&frames)
}

fn failover_text(server: &Server, args: &[&str]) -> String {
    message_text(&request(server, &command("user-failover", args)))
}

/// Fencing raises the epoch once, keeps reads available, refuses writes and
/// lock decisions with an explicit stale-master reason, and survives restart.
#[test]
fn replication_fencing_raises_epoch_refuses_writes_and_survives_restart() {
    let env: &[(&str, &str)] = &[
        ("FORCECRAFT_SERVER_NAME", "old-master"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
    ];
    let mut master = Server::start(env, "fencing-master");
    seed_open_and_change(&master);
    let before_files = depot_files(&master);
    let before_opened = opened_text(&master);

    let fenced = failover_text(&master, &["fence"]);
    assert!(
        fenced.contains("Fenced old-master at epoch 1")
            && fenced.contains("writes and lock decisions are now refused")
            && fenced.contains("reads remain available"),
        "fence did not report the epoch and explicit refusal scope: {fenced:?}"
    );
    let status = failover_text(&master, &["status"]);
    assert!(
        status.contains("role=fenced epoch=1 fenced=true promoted=false")
            && status.contains("stale master")
            && status.contains("Reconnect clients and brokers to the promoted commit server"),
        "fenced status did not name the role, epoch and reconnect guidance: {status:?}"
    );

    // Reads still work while writes and lock decisions refuse with the reason.
    assert_eq!(depot_files(&master), before_files);
    assert_eq!(opened_text(&master), before_opened);
    let write = message_text(&request(
        &master,
        &command("user-property", &["-a", "-n", "fenced.write", "-v", "1"]),
    ));
    assert!(
        write.contains("Server is fenced at epoch 1")
            && write.contains("writes and lock decisions are refused")
            && write.contains("stale master")
            && write.contains("Reconnect clients and brokers"),
        "fenced write was not refused with explicit guidance: {write:?}"
    );
    assert!(!property_text(&master, "fenced.write").contains("fenced.write"));
    let lock = message_text(&request(&master, &command("user-lock", &["a.txt"])));
    assert!(
        lock.contains("Server is fenced at epoch 1") && lock.contains("lock decisions are refused"),
        "fenced lock decision was not refused with the reason: {lock:?}"
    );

    // Fencing again does not silently advance the epoch.
    let second = failover_text(&master, &["fence"]);
    assert!(
        second.contains("already fenced at epoch 1") && second.contains("no epoch change"),
        "a repeated fence changed the epoch: {second:?}"
    );

    master.restart(env);
    let status = failover_text(&master, &["status"]);
    assert!(
        status.contains("role=fenced epoch=1 fenced=true")
            && status.contains("Reconnect clients and brokers"),
        "fencing did not survive restart: {status:?}"
    );
    assert_eq!(depot_files(&master), before_files);
    let write = message_text(&request(
        &master,
        &command("user-property", &["-a", "-n", "fenced.after", "-v", "1"]),
    ));
    assert!(
        write.contains("Server is fenced at epoch 1")
            && write.contains("writes and lock decisions are refused"),
        "restarted fenced master accepted a write: {write:?}"
    );
    assert!(!property_text(&master, "fenced.after").contains("fenced.after"));
}

/// Two-server failover: catch-up requires a fenced source, promotion advances
/// the epoch, transfers opens and locks, refuses a second promotion without an
/// epoch change, notifies the old master, and survives restarts at each step.
#[test]
fn replication_failover_promotion_transfers_opens_and_refuses_second_promotion() {
    let master_env: &[(&str, &str)] = &[
        ("FORCECRAFT_SERVER_NAME", "old-master"),
        ("FORCECRAFT_JOURNAL_ID", "failover-journal"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
    ];
    let mut master = Server::start(master_env, "failover-master");
    seed_open_and_change(&master);
    seed_submitted_file(&master, "//depot/lock.txt", "contention body");
    let locked = message_text(&request(&master, &command("user-lock", &["a.txt"])));
    assert!(locked.contains("locking"), "seed lock failed: {locked:?}");
    assert!(
        opened_text(&master).contains("*locked*"),
        "seed open was not locked: {:?}",
        opened_text(&master)
    );
    let master_addr = master.addr.clone();

    let standby_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "new-master"),
        ("FORCECRAFT_REPLICA", "1"),
        ("FORCECRAFT_MASTER", master_addr.as_str()),
        ("FORCECRAFT_COMMIT_SERVER", master_addr.as_str()),
    ];
    let mut standby = Server::start(&standby_env, "failover-standby");

    // Catch-up and promotion are both refused before the old master is fenced.
    let early = failover_text(&standby, &["catchup"]);
    assert!(
        early.contains("not fenced") && early.contains("fence the old master"),
        "catch-up ran before the freeze: {early:?}"
    );
    let early_promote = failover_text(&standby, &["promote"]);
    assert!(
        early_promote.contains("no verified final catch-up"),
        "promotion ran without catch-up: {early_promote:?}"
    );

    let fenced = failover_text(&master, &["fence"]);
    assert!(fenced.contains("Fenced old-master at epoch 1"), "{fenced:?}");

    // A write or lock forwarded through the replica is refused by the fenced
    // old master with the stale-master text and leaves the replica snapshot
    // unchanged.
    let forwarded_lock = message_text(&request(&standby, &command("user-lock", &["a.txt"])));
    assert!(
        forwarded_lock.contains("Server is fenced at epoch 1")
            && forwarded_lock.contains("writes and lock decisions are refused")
            && forwarded_lock.contains("Reconnect clients and brokers"),
        "forwarded lock did not report the fenced master: {forwarded_lock:?}"
    );
    assert!(
        !opened_text(&standby).contains("a.txt"),
        "a refused forwarded lock changed the standby snapshot"
    );

    let catchup = failover_text(&standby, &["catchup"]);
    assert!(
        catchup.contains("Final catch-up verified from old-master at fenced epoch 1")
            && catchup.contains("1 open(s) and 1 lock(s) are ready for transfer"),
        "final catch-up did not verify the signed snapshot and locks: {catchup:?}"
    );
    let status = failover_text(&standby, &["status"]);
    assert!(
        status.contains("role=standby epoch=0")
            && status.contains("Catch-up: source=old-master")
            && status.contains("fence_epoch=1"),
        "catch-up was not recorded durably: {status:?}"
    );

    // Restart the standby after catch-up: it stays a standby and keeps the
    // verified catch-up record, then promotes.
    standby.restart(&standby_env);
    let status = failover_text(&standby, &["status"]);
    assert!(
        status.contains("role=standby epoch=0")
            && status.contains("Catch-up: source=old-master"),
        "standby did not remain a standby with its catch-up after restart: {status:?}"
    );
    let promoted = failover_text(&standby, &["promote"]);
    assert!(
        promoted.contains("Promoted new-master to commit server at new epoch 2")
            && promoted.contains("Reconnect: clients and brokers must reconnect to")
            && promoted.contains("old master old-master is fenced at epoch 1")
            && promoted.contains("Transferred 1 open(s) and 1 lock(s) under epoch 2")
            && promoted.contains("Old master at "),
        "promotion did not report epoch, reconnect guidance, transfer and notice: {promoted:?}"
    );

    // A second promotion without an epoch change is refused.
    let second = failover_text(&standby, &["promote"]);
    assert!(
        second.contains("already promoted at epoch 2")
            && second.contains("second promotion without an epoch change is refused"),
        "a second promotion without an epoch change was not refused: {second:?}"
    );

    // The transferred open and lock are now under the new epoch: unlock and
    // lock decisions succeed instead of reporting a stale open epoch.
    let unlocked = message_text(&request(&standby, &command("user-unlock", &["a.txt"])));
    assert!(unlocked.contains("unlocking"), "transferred unlock failed: {unlocked:?}");
    let relocked = message_text(&request(&standby, &command("user-lock", &["a.txt"])));
    assert!(relocked.contains("locking"), "transferred re-lock failed: {relocked:?}");
    let write = message_text(&request(
        &standby,
        &command("user-property", &["-a", "-n", "promoted.write", "-v", "7"]),
    ));
    assert!(
        write.contains("Property promoted.write added."),
        "promoted commit refused a write: {write:?}"
    );
    let pull = message_text(&request(&standby, &command("user-pull", &[])));
    assert!(
        pull.contains("does not pull from the old master"),
        "promoted commit was allowed to pull the old snapshot: {pull:?}"
    );

    // Lock contention on the promoted commit: two opens, one lock wins and the
    // other is refused with the owner and epoch.
    let alice_edit = open_file_as(&standby, "alice", "ws1", "lock.txt");
    assert!(alice_edit.contains("opened for edit"), "{alice_edit:?}");
    let bob_edit = open_file_as(&standby, "bob", "bob-ws", "lock.txt");
    assert!(bob_edit.contains("opened for edit"), "{bob_edit:?}");
    let after_opens = opened_text(&standby);
    assert!(
        after_opens.contains("lock.txt"),
        "open was not recorded before lock: {after_opens:?}"
    );
    let alice_lock = message_text(&request(
        &standby,
        &command("user-lock", &["lock.txt"]),
    ));
    assert!(alice_lock.contains("locking"), "{alice_lock:?} opened={after_opens:?}");
    let bob_lock = message_text(&request(
        &standby,
        &command_in("user-lock", &["lock.txt"], "bob", "bob-ws", "/ws-bob"),
    ));
    assert!(
        bob_lock.contains("exclusive lock refused")
            && bob_lock.contains("already held by alice@ws1")
            && bob_lock.contains("epoch 2"),
        "second exclusive lock was not refused with owner and epoch: {bob_lock:?}"
    );

    // The old master was told to reconnect clients and brokers and shows the
    // new roles and epoch in the registry; it still refuses the same lock.
    let master_status = failover_text(&master, &["status"]);
    assert!(
        master_status.contains("role=fenced epoch=1")
            && master_status.contains("Reconnect clients and brokers to the promoted commit server at")
            && master_status.contains("(epoch 2)"),
        "old master did not receive reconnect guidance: {master_status:?}"
    );
    let old_lock = message_text(&request(&master, &command("user-lock", &["lock.txt"])));
    assert!(
        old_lock.contains("Server is fenced at epoch 1")
            && old_lock.contains("writes and lock decisions are refused"),
        "fenced old master granted a lock: {old_lock:?}"
    );
    let master_topology = topology_text(&master);
    assert!(
        master_topology.contains("name=old-master role=fenced")
            && master_topology.contains("epoch=1")
            && master_topology.contains("name=new-master role=commit")
            && master_topology.contains("epoch=2"),
        "old master registry did not show new roles and epoch: {master_topology}"
    );
    let new_topology = topology_text(&standby);
    assert!(
        new_topology.contains("name=new-master role=commit")
            && new_topology.contains("epoch=2")
            && new_topology.contains("name=old-master role=fenced")
            && new_topology.contains("epoch=1"),
        "promoted registry did not show new roles and epoch: {new_topology}"
    );

    // Restart the promoted commit: it stays commit at epoch 2, keeps the
    // transferred opens/locks and keeps refusing pull from the old master.
    standby.restart(&standby_env);
    let status = failover_text(&standby, &["status"]);
    assert!(
        status.contains("role=commit epoch=2 fenced=false promoted=true")
            && status.contains("Transfer: epoch=2 source=old-master source_epoch=1 opens=1 locks=1 refused=0"),
        "promotion did not survive restart: {status:?}"
    );
    let write = message_text(&request(
        &standby,
        &command("user-property", &["-a", "-n", "promoted.afterrestart", "-v", "8"]),
    ));
    assert!(
        write.contains("Property promoted.afterrestart added."),
        "restarted promoted commit refused a write: {write:?}"
    );
    let relocked = message_text(&request(&standby, &command("user-unlock", &["a.txt"])));
    assert!(relocked.contains("unlocking"), "transferred open was lost on restart: {relocked:?}");
    let pull = message_text(&request(&standby, &command("user-pull", &[])));
    assert!(
        pull.contains("does not pull from the old master"),
        "restarted promoted commit pulled the old snapshot: {pull:?}"
    );

    // Restart the fenced old master: it stays fenced with the same guidance.
    master.restart(master_env);
    let status = failover_text(&master, &["status"]);
    assert!(
        status.contains("role=fenced epoch=1")
            && status.contains("Reconnect clients and brokers to the promoted commit server at")
            && status.contains("(epoch 2)"),
        "fenced old master lost its guidance on restart: {status:?}"
    );
    let old_write = message_text(&request(
        &master,
        &command("user-property", &["-a", "-n", "old.afterrestart", "-v", "1"]),
    ));
    assert!(
        old_write.contains("Server is fenced at epoch 1")
            && !property_text(&master, "old.afterrestart").contains("old.afterrestart"),
        "restarted fenced old master accepted a write: {old_write:?}"
    );
}


fn copy_tree(source: &Path, destination: &Path) {
    std::fs::create_dir_all(destination).expect("create copied root");
    for entry in std::fs::read_dir(source).expect("read copied root") {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if entry.file_type().expect("entry type").is_dir() {
            copy_tree(&path, &target);
        } else {
            std::fs::copy(&path, &target).expect("copy root file");
        }
    }
}

fn quarantine_id_for(list: &str, marker: &str) -> String {
    let line = list
        .lines()
        .find(|line| line.contains(marker))
        .unwrap_or_else(|| panic!("quarantine line with {marker} missing: {list}"));
    let id = line
        .split("id=")
        .nth(1)
        .expect("quarantine id field")
        .split_whitespace()
        .next()
        .expect("quarantine id value");
    id.to_string()
}

fn quarantine_bodies(server: &Server, id: &str) -> Vec<Vec<u8>> {
    let directory = server.root.join("quarantine").join(id).join("blobs");
    let Ok(read) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    read.filter_map(|entry| entry.ok())
        .map(|entry| std::fs::read(entry.path()).expect("read quarantine body"))
        .collect()
}

/// A promoted commit's fenced old master rejoins cleanly as a standby after
/// promotion, survives restart, pulls new state and follows the promoted
/// journal, and registers its role, cursor and lag in the topology registry.
#[test]
fn replication_rejoin_after_promotion_becomes_standby_and_follows() {
    let master_env: &[(&str, &str)] = &[
        ("FORCECRAFT_SERVER_NAME", "old-master"),
        ("FORCECRAFT_JOURNAL_ID", "resync-old-journal"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
        ("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS", "1"),
        ("FORCECRAFT_TOPOLOGY_STALE_SECONDS", "5"),
    ];
    let mut master = Server::start(master_env, "resync-clean-master");
    seed_submitted_file(&master, "//depot/base.txt", "base resync body");
    let master_addr = master.addr.clone();

    let standby_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "new-master"),
        ("FORCECRAFT_JOURNAL_ID", "resync-new-journal"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
        ("FORCECRAFT_REPLICA", "1"),
        ("FORCECRAFT_MASTER", master_addr.as_str()),
        ("FORCECRAFT_COMMIT_SERVER", master_addr.as_str()),
        ("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS", "1"),
        ("FORCECRAFT_TOPOLOGY_STALE_SECONDS", "5"),
    ];
    let mut standby = Server::start(&standby_env, "resync-clean-standby");
    let fenced = failover_text(&master, &["fence"]);
    assert!(fenced.contains("Fenced old-master at epoch 1"), "{fenced:?}");
    let catchup = failover_text(&standby, &["catchup"]);
    assert!(
        catchup.contains("Final catch-up verified from old-master at fenced epoch 1"),
        "{catchup:?}"
    );
    let promoted = failover_text(&standby, &["promote"]);
    assert!(
        promoted.contains("Promoted new-master to commit server at new epoch 2"),
        "{promoted:?}"
    );

    let rejoined = failover_text(&master, &["rejoin"]);
    assert!(
        rejoined.contains("Rejoin complete: old-master is now a standby of new-master at epoch 2")
            && rejoined.contains("Installed verified snapshot")
            && rejoined.contains("divergent commits kept=0 discarded=0")
            && rejoined.contains("refuses client writes and lock decisions as a standby"),
        "clean rejoin did not report standby demotion: {rejoined:?}"
    );
    let status = failover_text(&master, &["status"]);
    assert!(
        status.contains("role=standby epoch=2 fenced=false promoted=false")
            && status.contains("Standby at epoch 2")
            && status.contains("Quarantine: pending=0 kept=0 discarded=0"),
        "old master did not become a standby at the promoted epoch: {status:?}"
    );
    assert!(
        depot_files(&master).contains("base.txt"),
        "rejoined standby lost the reconciled state"
    );
    let refused = message_text(&request(
        &master,
        &command("user-property", &["-a", "-n", "standby.write", "-v", "1"]),
    ));
    assert!(
        refused.contains("This server is a standby at epoch 2")
            && refused.contains("writes and lock decisions are refused"),
        "rejoined standby accepted a write: {refused:?}"
    );

    // A promoted write lands after rejoin and is pulled by the standby using
    // the promoted commit target learned during reconciliation.
    seed_submitted_file(&standby, "//depot/after.txt", "after rejoin body");
    assert!(!depot_files(&master).contains("after.txt"));
    std::thread::sleep(Duration::from_millis(1_100));
    let pulled = message_text(&request(&master, &command("user-pull", &[])));
    assert!(
        pulled.contains("Pulled change"),
        "rejoined standby did not pull from the promoted commit: {pulled:?}"
    );
    assert!(depot_files(&master).contains("after.txt"));

    // A new signed journal commit on the promoted server advances the old
    // master's cursor after it follows the journal like any other standby.
    seed_submitted_file(&standby, "//depot/jsource.txt", "journal payload body");
    std::thread::sleep(Duration::from_millis(1_100));
    journal_commit(&standby, "//depot/base.txt", b"journal payload body", 1);
    let followed = journal_follow(&master);
    assert!(
        followed.contains("Followed 1 journal change(s); cursor is 1"),
        "rejoined standby did not follow the promoted journal: {followed:?}"
    );
    assert_eq!(
        std::fs::read(archive_file(&master, "//depot/base.txt")).expect("followed archive"),
        b"journal payload body"
    );

    // The topologies show the three-way role picture on the promoted commit:
    // itself as commit epoch 2 and the returned old master as standby cursor 1.
    let topo = wait_for_topology(
        &standby,
        |text| {
            text.contains("name=old-master")
                && text.contains("role=standby")
                && text.contains("epoch=2")
                && text.contains("cursor=1")
                && text.contains("lag=0")
        },
        Duration::from_secs(10),
    );
    assert!(
        topo.contains("name=new-master role=commit")
            && topo.contains("name=old-master role=standby"),
        "promoted topology did not show commit and rejoined standby: {topo}"
    );

    // Restart the rejoined old master: the standby role, epoch and target
    // persist even though its environment still names the old commit server.
    master.restart(master_env);
    let status = failover_text(&master, &["status"]);
    assert!(
        status.contains("role=standby epoch=2 fenced=false promoted=false")
            && status.contains("Standby at epoch 2"),
        "rejoined standby role did not survive restart: {status:?}"
    );
    seed_submitted_file(&standby, "//depot/restart.txt", "after standby restart");
    std::thread::sleep(Duration::from_millis(1_100));
    let pulled = message_text(&request(&master, &command("user-pull", &[])));
    assert!(
        pulled.contains("Pulled change") && depot_files(&master).contains("restart.txt"),
        "restarted rejoined standby lost its promoted commit target: {pulled:?}"
    );

    // Restart the promoted commit and confirm it remains the epoch-2 commit.
    standby.restart(&standby_env);
    let status = failover_text(&standby, &["status"]);
    assert!(
        status.contains("role=commit epoch=2 fenced=false promoted=true"),
        "promoted commit role did not survive restart: {status:?}"
    );
}

/// A divergent local commit on the returning old master is quarantined for an
/// explicit keep/discard decision, never merged or silently dropped; after the
/// decisions the old master rejoins as standby with only promoted history.
#[test]
fn replication_rejoin_quarantines_divergent_local_commits_for_operator_decision() {
    let master_env: &[(&str, &str)] = &[
        ("FORCECRAFT_SERVER_NAME", "old-master"),
        ("FORCECRAFT_JOURNAL_ID", "old-journal"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
    ];
    let mut master = Server::start(master_env, "resync-divergent-master");
    seed_submitted_file(&master, "//depot/base.txt", "base divergent body");
    master.stop();
    let divergent_root = temp_root("resync-divergent-old");
    copy_tree(&master.root, &divergent_root);
    master.restart(master_env);
    let master_addr = master.addr.clone();

    let standby_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "new-master"),
        ("FORCECRAFT_JOURNAL_ID", "new-journal"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
        ("FORCECRAFT_REPLICA", "1"),
        ("FORCECRAFT_MASTER", master_addr.as_str()),
        ("FORCECRAFT_COMMIT_SERVER", master_addr.as_str()),
    ];
    let standby = Server::start(&standby_env, "resync-divergent-standby");
    assert!(failover_text(&master, &["fence"]).contains("Fenced old-master at epoch 1"));
    assert!(failover_text(&standby, &["catchup"])
        .contains("Final catch-up verified from old-master at fenced epoch 1"));
    assert!(failover_text(&standby, &["promote"])
        .contains("Promoted new-master to commit server at new epoch 2"));
    master.stop();

    // The restored old-master root accepted two commits while it still
    // believed it was the commit server, then was fenced at epoch 1.
    let divergent_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "old-master"),
        ("FORCECRAFT_JOURNAL_ID", "old-journal"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
    ];
    let mut divergent = Server::start_with_root(divergent_root, &divergent_env);
    seed_submitted_file(&divergent, "//depot/keep.txt", "divergent keep body");
    seed_submitted_file(&divergent, "//depot/drop.txt", "divergent drop body");
    assert!(failover_text(&divergent, &["fence"]).contains("Fenced old-master at epoch 1"));
    divergent.stop();
    let promoted_addr = standby.addr.clone();
    let mut divergent_env_rejoin = divergent_env.clone();
    divergent_env_rejoin.push(("FORCECRAFT_COMMIT_SERVER", promoted_addr.as_str()));
    divergent.restart(&divergent_env_rejoin);

    let refused = failover_text(&divergent, &["rejoin"]);
    assert!(
        refused.contains("Rejoin refused:")
            && refused.contains("2 divergent local commit(s) are quarantined")
            && refused.contains("require an explicit operator decision")
            && refused.contains("this server remains fenced")
            && refused.contains("Pending quarantine entry(ies):"),
        "divergent rejoin did not quarantine and refuse: {refused:?}"
    );
    let status = failover_text(&divergent, &["status"]);
    assert!(
        status.contains("role=fenced epoch=1 fenced=true")
            && status.contains("Quarantine: pending=2 kept=0 discarded=0"),
        "old master did not remain fenced with two pending quarantines: {status:?}"
    );
    assert!(
        depot_files(&divergent).contains("keep.txt")
            && depot_files(&divergent).contains("drop.txt"),
        "refused rejoin changed the old master's active state"
    );

    let list = failover_text(&divergent, &["quarantine", "list"]);
    assert!(
        list.contains("Quarantine: 2 entry(ies)")
            && list.contains("files=//depot/keep.txt")
            && list.contains("files=//depot/drop.txt")
            && list.contains("status=pending")
            && list.contains("divergent local commit is not present on the promoted commit server"),
        "quarantine list did not expose both divergent commits: {list:?}"
    );
    let keep_id = quarantine_id_for(&list, "files=//depot/keep.txt");
    let drop_id = quarantine_id_for(&list, "files=//depot/drop.txt");
    assert_eq!(quarantine_bodies(&divergent, &keep_id), vec![b"divergent keep body".to_vec()]);
    assert_eq!(quarantine_bodies(&divergent, &drop_id), vec![b"divergent drop body".to_vec()]);

    let kept = failover_text(&divergent, &["quarantine", "keep", &keep_id]);
    assert!(
        kept.contains("kept")
            && kept.contains("retained")
            && kept.contains("never merged automatically"),
        "keep action did not retain the quarantined data: {kept:?}"
    );
    assert_eq!(quarantine_bodies(&divergent, &keep_id), vec![b"divergent keep body".to_vec()]);
    let discarded = failover_text(&divergent, &["quarantine", "discard", &drop_id]);
    assert!(
        discarded.contains("discarded")
            && discarded.contains("stored bodies were removed")
            && discarded.contains("never merged"),
        "discard action did not remove the quarantined body: {discarded:?}"
    );
    assert!(quarantine_bodies(&divergent, &drop_id).is_empty());
    let list = failover_text(&divergent, &["quarantine", "list"]);
    assert!(
        list.contains(&format!("id={keep_id} status=kept"))
            && list.contains(&format!("id={drop_id} status=discarded")),
        "quarantine decisions were not recorded: {list:?}"
    );

    // With an explicit decision for every quarantine entry the old master
    // rejoins as standby; neither divergent commit appears in active history.
    let rejoined = failover_text(&divergent, &["rejoin"]);
    assert!(
        rejoined.contains("Rejoin complete: old-master is now a standby of new-master at epoch 2")
            && rejoined.contains("kept=1 discarded=1"),
        "decided quarantine did not allow rejoin: {rejoined:?}"
    );
    let files = depot_files(&divergent);
    assert!(files.contains("base.txt"), "rejoined standby lost promoted history: {files}");
    assert!(
        !files.contains("keep.txt") && !files.contains("drop.txt"),
        "divergent local commits leaked into active history: {files}"
    );
    assert!(
        quarantine_bodies(&divergent, &keep_id) == vec![b"divergent keep body".to_vec()]
            && quarantine_bodies(&divergent, &drop_id).is_empty(),
        "quarantine data changed during rejoin"
    );
    let status = failover_text(&divergent, &["status"]);
    assert!(
        status.contains("role=standby epoch=2") && status.contains("kept=1 discarded=1"),
        "status did not report standby and quarantine counts: {status:?}"
    );
}

/// A stale old master that misses promoted commits rejoins by installing the
/// promoted snapshot and aligning its journal cursor; it then follows only the
/// new target journal records.
#[test]
fn replication_rejoin_with_stale_cursor_catches_up_and_aligns_journal() {
    let master_env: &[(&str, &str)] = &[
        ("FORCECRAFT_SERVER_NAME", "old-master"),
        ("FORCECRAFT_JOURNAL_ID", "old-journal"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
    ];
    let master = Server::start(master_env, "resync-stale-master");
    seed_submitted_file(&master, "//depot/base.txt", "base stale body");
    journal_commit(&master, "//depot/base.txt", b"base stale body", 1);
    assert_eq!(
        std::fs::read_to_string(master.root.join("replication-journal.jsonl"))
            .expect("old master journal")
            .lines()
            .count(),
        1
    );
    let master_addr = master.addr.clone();

    let standby_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "new-master"),
        ("FORCECRAFT_JOURNAL_ID", "new-journal"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
        ("FORCECRAFT_REPLICA", "1"),
        ("FORCECRAFT_MASTER", master_addr.as_str()),
        ("FORCECRAFT_COMMIT_SERVER", master_addr.as_str()),
    ];
    let standby = Server::start(&standby_env, "resync-stale-standby");
    assert!(failover_text(&master, &["fence"]).contains("Fenced old-master at epoch 1"));
    assert!(failover_text(&standby, &["catchup"])
        .contains("Final catch-up verified from old-master at fenced epoch 1"));
    assert!(failover_text(&standby, &["promote"])
        .contains("Promoted new-master to commit server at new epoch 2"));

    // The promoted commit accepts writes the old master never saw.
    seed_submitted_file(&standby, "//depot/new1.txt", "new promoted state");
    journal_commit(&standby, "//depot/base.txt", b"base stale body", 1);
    assert!(!depot_files(&master).contains("new1.txt"));

    let rejoined = failover_text(&master, &["rejoin"]);
    assert!(
        rejoined.contains("Rejoin complete: old-master is now a standby of new-master at epoch 2")
            && rejoined.contains("journal cursor=1")
            && rejoined.contains("old-master-journal-e1"),
        "stale old master did not reconcile its cursor: {rejoined:?}"
    );
    let aligned = std::fs::read_to_string(journal_cursor_path(&master)).expect("aligned cursor");
    assert!(
        aligned.starts_with("new-journal 1 "),
        "rejoin did not align the cursor to the promoted journal: {aligned:?}"
    );
    assert!(
        depot_files(&master).contains("new1.txt"),
        "rejoin did not install the promoted snapshot for a stale old master"
    );

    // A subsequent promoted journal record is the only one fetched and the
    // cursor advances from the aligned target position.
    std::thread::sleep(Duration::from_millis(1_100));
    journal_commit(&standby, "//depot/base.txt", b"base stale body", 2);
    // Use a distinct body already staged on the promoted commit.
    seed_submitted_file(&standby, "//depot/js2.txt", "second journal body");
    std::thread::sleep(Duration::from_millis(1_100));
    journal_commit(&standby, "//depot/base.txt", b"second journal body", 3);
    let followed = journal_follow(&master);
    assert!(
        followed.contains("Followed 2 journal change(s); cursor is 3"),
        "rejoined stale standby did not follow new target journal records: {followed:?}"
    );
    assert_eq!(
        std::fs::read(archive_file(&master, "//depot/base.txt")).expect("followed body"),
        b"second journal body"
    );
}

/// Three-node topology: promoted commit, returned old master as standby and a
/// third standby all appear together with roles, epochs, cursors and lag.
#[test]
fn replication_rejoin_three_node_topology_reports_cursor_and_lag() {
    let master_env: &[(&str, &str)] = &[
        ("FORCECRAFT_SERVER_NAME", "node-a"),
        ("FORCECRAFT_JOURNAL_ID", "three-node-old"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
        ("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS", "1"),
        ("FORCECRAFT_TOPOLOGY_STALE_SECONDS", "5"),
    ];
    let master = Server::start(master_env, "resync-three-master");
    seed_submitted_file(&master, "//depot/base.txt", "three node base");
    let master_addr = master.addr.clone();
    let standby_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "node-b"),
        ("FORCECRAFT_JOURNAL_ID", "three-node-new"),
        ("FORCECRAFT_FORWARD_USERS", "alice"),
        ("FORCECRAFT_REPLICA", "1"),
        ("FORCECRAFT_MASTER", master_addr.as_str()),
        ("FORCECRAFT_COMMIT_SERVER", master_addr.as_str()),
        ("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS", "1"),
        ("FORCECRAFT_TOPOLOGY_STALE_SECONDS", "5"),
    ];
    let promoted = Server::start(&standby_env, "resync-three-promoted");
    assert!(failover_text(&master, &["fence"]).contains("Fenced node-a at epoch 1"));
    assert!(failover_text(&promoted, &["catchup"])
        .contains("Final catch-up verified from node-a at fenced epoch 1"));
    assert!(failover_text(&promoted, &["promote"])
        .contains("Promoted node-b to commit server at new epoch 2"));

    let promoted_addr = promoted.addr.clone();
    let third_env: Vec<(&str, &str)> = vec![
        ("FORCECRAFT_SERVER_NAME", "node-c"),
        ("FORCECRAFT_REPLICA", "1"),
        ("FORCECRAFT_MASTER", promoted_addr.as_str()),
        ("FORCECRAFT_COMMIT_SERVER", promoted_addr.as_str()),
        ("FORCECRAFT_REGISTRATION_INTERVAL_SECONDS", "1"),
        ("FORCECRAFT_TOPOLOGY_STALE_SECONDS", "5"),
    ];
    let _third = Server::start(&third_env, "resync-three-third");
    let rejoined = failover_text(&master, &["rejoin"]);
    assert!(
        rejoined.contains("Rejoin complete: node-a is now a standby of node-b at epoch 2"),
        "{rejoined:?}"
    );

    let topo = wait_for_topology(
        &promoted,
        |text| {
            text.contains("name=node-a role=standby")
                && text.contains("name=node-b role=commit")
                && text.contains("name=node-c role=standby")
                && text.contains("health=live")
        },
        Duration::from_secs(10),
    );
    assert!(
        topo.contains("Topology: 3 server(s) registered")
            && topo.contains("name=node-a") && topo.contains("epoch=2")
            && topo.contains("name=node-b role=commit") && topo.contains("epoch=2")
            && topo.contains("name=node-c role=standby"),
        "three-node topology did not list all roles: {topo}"
    );

    seed_submitted_file(&promoted, "//depot/three-body.txt", "three node journal body");
    std::thread::sleep(Duration::from_millis(1_100));
    journal_commit(&promoted, "//depot/base.txt", b"three node journal body", 1);
    let topo = wait_for_topology(
        &promoted,
        |text| {
            text.lines().any(|line| {
                line.contains("name=node-a")
                    && line.contains("role=standby")
                    && line.contains("cursor=0")
                    && line.contains("lag=1")
            }) && text.lines().any(|line| {
                line.contains("name=node-c")
                    && line.contains("role=standby")
                    && line.contains("cursor=0")
                    && line.contains("lag=1")
            })
        },
        Duration::from_secs(10),
    );
    assert!(topo.contains("name=node-b role=commit"), "{topo}");
    let followed = journal_follow(&master);
    assert!(
        followed.contains("Followed 1 journal change(s); cursor is 1"),
        "returned old master did not follow in three-node topology: {followed:?}"
    );
    let topo = wait_for_topology(
        &promoted,
        |text| {
            text.lines().any(|line| {
                line.contains("name=node-a")
                    && line.contains("role=standby")
                    && line.contains("cursor=1")
                    && line.contains("lag=0")
            })
        },
        Duration::from_secs(10),
    );
    assert!(topo.contains("name=node-c role=standby"), "{topo}");
}
