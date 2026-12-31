//! Public `Session::open_with_proxy` contract.
//!
//! Each case speaks to bounded loopback peers on 127.0.0.1. A peer that
//! stalls hits its socket deadline and closes, so a stuck handshake fails the
//! case instead of hanging the run. Nothing dials off-host or reads ambient
//! credentials.
//!
//! Cancelling a stalled HTTP CONNECT or SOCKS5 negotiation is a cancellation
//! report from `Session::open_with_proxy_and_cancel_report`. That open does
//! not dial the server directly and does not put session secrets on the proxy
//! handshake. A proxy that rejects the tunnel stays a transport failure.
//!
//! The same public open classifies the step after a successful CONNECT. A
//! stalled TLS handshake is a cancellation. Bytes that are not a TLS
//! handshake stay a transport failure. Neither path dials the server directly
//! or puts session secrets on the CONNECT request or the client TLS flight.

use forcecraft_client::charset::Charset;
use forcecraft_client::net::{CancelToken, ProxyConfig, ProxyKind, ServerAddr, TicketStoreMode};
use forcecraft_client::protocol::{decode, encode, Message};
use forcecraft_client::session::{ticket_response, CancelReport, Config, RunFailure, Session};
use forcecraft_client::ui::Ui;
use forcecraft_client::utils::IgnoreRules;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const SERVER_BOUND: Duration = Duration::from_secs(4);
const CLIENT_BOUND: Duration = Duration::from_secs(8);
const PASSWORD: &str = "session-secret";
const TICKET: &str = "ticket-secret";
const CHALLENGE: &str = "challenge-token";

#[derive(Debug, Default)]
struct Capture {
    info: Vec<String>,
    prompts: Vec<String>,
}

impl Ui for Capture {
    fn line(&mut self, text: &str, _error: bool) {
        self.info.push(text.to_string());
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, prompt: &str) -> Result<String, String> {
        self.prompts.push(prompt.to_string());
        Err(format!("unexpected password prompt: {prompt}"))
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fcc-proxy-contract-{}-{label}-{n}",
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

struct Expect {
    port: u16,
    cwd: String,
    user: String,
    client: String,
    host: String,
    func: String,
    args: Vec<String>,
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

fn expect_for(cfg: &Config, func: &str, args: &[&str]) -> Expect {
    Expect {
        port: cfg.addr.port,
        cwd: cfg.cwd.clone(),
        user: cfg.user.clone(),
        client: cfg.client.clone(),
        host: cfg.host.clone(),
        func: func.to_string(),
        args: args.iter().map(|arg| (*arg).to_string()).collect(),
    }
}

fn tls_config(port: u16, root: &Path) -> Config {
    let mut cfg = config(port, root);
    cfg.addr = ServerAddr::parse(&format!("ssl:127.0.0.1:{port}")).unwrap();
    cfg
}

fn http_proxy(port: u16) -> ProxyConfig {
    ProxyConfig {
        kind: ProxyKind::HttpConnect,
        host: "127.0.0.1".to_string(),
        port,
    }
}

fn socks_proxy(port: u16) -> ProxyConfig {
    ProxyConfig {
        kind: ProxyKind::Socks5,
        host: "127.0.0.1".to_string(),
        port,
    }
}

fn listen() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

fn arm(stream: &TcpStream) -> Result<(), String> {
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
    Ok(())
}

fn accept_within(listener: &TcpListener) -> Result<TcpStream, String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let started = Instant::now();
    let (stream, _) = loop {
        match listener.accept() {
            Ok(pair) => break pair,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if started.elapsed() > SERVER_BOUND {
                    return Err("no connection within the bound".to_string());
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    arm(&stream)?;
    Ok(stream)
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

fn read_http_head(stream: &mut TcpStream) -> Result<Vec<u8>, String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let read = stream.read(&mut byte).map_err(|error| error.to_string())?;
        if read == 0 {
            return Err("proxy closed before the request header ended".to_string());
        }
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            return Ok(head);
        }
        if head.len() > 8 * 1024 {
            return Err("proxy request header is too large".to_string());
        }
    }
}

fn copy_until(from: &mut TcpStream, to: &mut TcpStream, deadline: Instant) {
    let _ = from.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = to.set_write_timeout(Some(SERVER_BOUND));
    let mut buf = [0u8; 8192];
    while Instant::now() < deadline {
        match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if to.write_all(&buf[..n]).is_err() {
                    break;
                }
                let _ = to.flush();
            }
            Err(error)
                if error.kind() == ErrorKind::TimedOut || error.kind() == ErrorKind::WouldBlock =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
    let _ = to.shutdown(Shutdown::Write);
}

fn relay(mut client: TcpStream, mut server: TcpStream) {
    let deadline = Instant::now() + SERVER_BOUND;
    let (mut client_read, mut server_write) = match (client.try_clone(), server.try_clone()) {
        (Ok(client_read), Ok(server_write)) => (client_read, server_write),
        _ => return,
    };
    let up = thread::spawn(move || copy_until(&mut client_read, &mut server_write, deadline));
    copy_until(&mut server, &mut client, deadline);
    let _ = up.join();
}

fn spawn_peer<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Receiver<Result<T, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx
}

fn finish<T>(done: Receiver<Result<T, String>>, what: &str) -> T {
    match done.recv_timeout(CLIENT_BOUND) {
        Ok(Ok(value)) => value,
        Ok(Err(message)) => panic!("{what} failed: {message}"),
        Err(_) => panic!("{what} exceeded {CLIENT_BOUND:?}"),
    }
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

fn info_message(fmt: &str) -> Message {
    let mut message = Message::new();
    message
        .put("code0", "285219960")
        .put("fmt0", fmt)
        .put("user", "tester")
        .put("func", "client-Message");
    message
}

fn greet(stream: &mut TcpStream, expect: &Expect) -> Result<(), String> {
    let hello = recv(stream)?;
    if hello.func() != Some("protocol") {
        return Err(format!(
            "expected a protocol greeting, got {:?}",
            hello.func()
        ));
    }
    let target = format!("127.0.0.1:{}", expect.port);
    if hello.get_str("port") != Some(target.as_str()) {
        return Err(format!(
            "greeting port {:?} != {target} (the configured server, not the proxy)",
            hello.get_str("port")
        ));
    }
    let mut reply = Message::new();
    reply.put("func", "protocol");
    send(stream, &reply)?;
    let command = recv(stream)?;
    if command.func() != Some(expect.func.as_str()) {
        return Err(format!(
            "expected {}, got {:?}",
            expect.func,
            command.func()
        ));
    }
    if command.get_str("user") != Some(expect.user.as_str())
        || command.get_str("client") != Some(expect.client.as_str())
        || command.get_str("host") != Some(expect.host.as_str())
        || command.get_str("cwd") != Some(expect.cwd.as_str())
    {
        return Err(format!(
            "command identity user={:?} client={:?} host={:?} cwd={:?}",
            command.get_str("user"),
            command.get_str("client"),
            command.get_str("host"),
            command.get_str("cwd")
        ));
    }
    let actual: Vec<String> = command
        .args()
        .iter()
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect();
    if actual != expect.args {
        return Err(format!("args {actual:?} != {:?}", expect.args));
    }
    Ok(())
}

fn finish_release(stream: &mut TcpStream) -> Result<(), String> {
    let mut release = Message::new();
    release.put("func", "release");
    send(stream, &release)?;
    let reply = recv(stream)?;
    if reply.func() != Some("release2") {
        return Err(format!("expected release2, got {:?}", reply.func()));
    }
    Ok(())
}

fn serve_info(listener: TcpListener, expect: Expect, fmt: &str) -> Result<(), String> {
    let mut stream = accept_within(&listener)?;
    greet(&mut stream, &expect)?;
    send(&mut stream, &info_message(fmt))?;
    finish_release(&mut stream)
}

fn http_tunnel(
    listener: TcpListener,
    server_port: u16,
    sessions: usize,
) -> Result<Vec<String>, String> {
    let mut requests = Vec::with_capacity(sessions);
    let mut relays = Vec::with_capacity(sessions);
    for _ in 0..sessions {
        let mut client = accept_within(&listener)?;
        let head = read_http_head(&mut client)?;
        let text = String::from_utf8(head).map_err(|error| error.to_string())?;
        client
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .map_err(|error| error.to_string())?;
        client.flush().map_err(|error| error.to_string())?;
        let upstream = TcpStream::connect(("127.0.0.1", server_port))
            .map_err(|error| format!("proxy upstream: {error}"))?;
        arm(&upstream)?;
        relays.push(thread::spawn(move || relay(client, upstream)));
        requests.push(text);
    }
    for relay in relays {
        relay
            .join()
            .map_err(|_| "proxy relay panicked".to_string())?;
    }
    Ok(requests)
}

fn assert_connect_target(head: &str, server_port: u16) {
    let expected = format!("CONNECT 127.0.0.1:{server_port} HTTP/1.1");
    assert_eq!(head.lines().next(), Some(expected.as_str()), "{head:?}");
    assert!(
        head.contains(&format!("Host: 127.0.0.1:{server_port}\r\n")),
        "Host header must name the server: {head:?}"
    );
    assert!(
        !head.to_ascii_lowercase().contains("proxy-authorization"),
        "the CONNECT handshake carried proxy credentials: {head:?}"
    );
}

fn assert_secrets_absent(text: &str, where_: &str) {
    assert!(
        !text.contains(PASSWORD),
        "{where_} echoed the session password: {text}"
    );
    assert!(
        !text.contains(TICKET),
        "{where_} echoed the session ticket: {text}"
    );
}

fn open_info(cfg: Config, proxy: Option<ProxyConfig>) -> (Result<(), String>, Capture) {
    within(move || {
        let mut ui = Capture::default();
        let result = Session::open_with_proxy(&cfg, &mut ui, proxy.as_ref())
            .and_then(|session| session.run("user-info", &[]))
            .map(|outcome| {
                assert!(!outcome.error, "user-info completed with the error flag");
            });
        (result, ui)
    })
}

enum OpenStop {
    Failed(RunFailure),
    Opened,
}

fn plant_secrets(cfg: &mut Config) {
    cfg.password = Some(PASSWORD.to_string());
    std::fs::write(
        &cfg.tickets,
        format!("{}=tester:{TICKET}\n", cfg.addr.key()),
    )
    .unwrap();
}

fn open_stop(cfg: Config, proxy: ProxyConfig, token: CancelToken) -> OpenStop {
    within(move || {
        let mut ui = Capture::default();
        match Session::open_with_proxy_and_cancel_report(&cfg, &mut ui, Some(token), Some(&proxy))
        {
            Ok(_) => OpenStop::Opened,
            Err(failure) => OpenStop::Failed(failure),
        }
    })
}

fn hold_until_peer_closes(stream: &mut TcpStream) -> Result<(), String> {
    stream
        .set_read_timeout(Some(SERVER_BOUND))
        .map_err(|error| error.to_string())?;
    let mut buf = [0u8; 64];
    match stream.read(&mut buf) {
        Ok(0) => Ok(()),
        Ok(n) => Err(format!(
            "stalled proxy received {n} unexpected byte(s) after the handshake"
        )),
        Err(error)
            if error.kind() == ErrorKind::TimedOut || error.kind() == ErrorKind::WouldBlock =>
        {
            Ok(())
        }
        Err(_) => Ok(()),
    }
}

/// Complete CONNECT, then return the tunnel socket without dialing upstream.
fn establish_connect(listener: &TcpListener) -> Result<(TcpStream, String), String> {
    let mut client = accept_within(listener)?;
    let head = read_http_head(&mut client)?;
    client
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .map_err(|error| error.to_string())?;
    client.flush().map_err(|error| error.to_string())?;
    let text = String::from_utf8(head).map_err(|error| error.to_string())?;
    Ok((client, text))
}

/// The first bytes after CONNECT must be a TLS handshake record (ClientHello).
fn read_tls_client_prefix(stream: &mut TcpStream) -> Result<Vec<u8>, String> {
    stream
        .set_read_timeout(Some(SERVER_BOUND))
        .map_err(|error| error.to_string())?;
    let mut prefix = Vec::with_capacity(5);
    let mut byte = [0u8; 1];
    while prefix.len() < 5 {
        let read = stream.read(&mut byte).map_err(|error| error.to_string())?;
        if read == 0 {
            return Err("client closed before the TLS ClientHello".to_string());
        }
        prefix.push(byte[0]);
    }
    if prefix[0] != 0x16 {
        return Err(format!(
            "expected a TLS handshake record after CONNECT, got {prefix:?}"
        ));
    }
    Ok(prefix)
}

/// Read the rest of the client TLS flight until the peer closes or goes quiet.
/// Extra bytes are the ClientHello, not a protocol error.
fn drain_tls_flight(stream: &mut TcpStream) -> Result<Vec<u8>, String> {
    stream
        .set_read_timeout(Some(SERVER_BOUND))
        .map_err(|error| error.to_string())?;
    let mut flight = Vec::new();
    let mut buf = [0u8; 256];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => return Ok(flight),
            Ok(n) => {
                flight.extend_from_slice(&buf[..n]);
                if flight.len() > 16 * 1024 {
                    return Err("TLS client flight is unexpectedly large".to_string());
                }
            }
            Err(error)
                if error.kind() == ErrorKind::TimedOut || error.kind() == ErrorKind::WouldBlock =>
            {
                return Ok(flight);
            }
            Err(_) => return Ok(flight),
        }
    }
}

fn assert_flight_has_no_secrets(bytes: &[u8], where_: &str) {
    let text = String::from_utf8_lossy(bytes);
    assert_secrets_absent(&text, where_);
}

fn cancel_when_stalled(token: CancelToken, ready: Receiver<()>) -> Result<(), String> {
    ready
        .recv_timeout(SERVER_BOUND)
        .map_err(|_| "handshake did not reach the stall".to_string())?;
    thread::sleep(Duration::from_millis(50));
    token.cancel();
    Ok(())
}

fn assert_no_direct_dial(listener: &TcpListener) {
    match listener.accept() {
        Err(error) if error.kind() == ErrorKind::WouldBlock => {}
        Ok(_) => panic!("server accepted a connection while the proxy handshake failed"),
        Err(error) => panic!("server accept failed: {error}"),
    }
}

fn assert_cancelled_open(stop: OpenStop) {
    match stop {
        OpenStop::Failed(RunFailure::Cancelled(report)) => {
            assert_eq!(
                report,
                CancelReport::default(),
                "a handshake cancel happens before any command"
            );
        }
        OpenStop::Failed(RunFailure::Transport(message)) => {
            panic!("a cancelled stalled handshake is not a transport failure: {message}");
        }
        OpenStop::Opened => panic!("a stalled handshake must not open a session"),
    }
}

fn assert_transport_rejection(stop: OpenStop, marker: &str) {
    match stop {
        OpenStop::Failed(RunFailure::Transport(message)) => {
            assert!(message.contains(marker), "{message}");
            assert_secrets_absent(&message, "rejection error");
        }
        OpenStop::Failed(RunFailure::Cancelled(report)) => {
            panic!("a proxy rejection must stay a transport failure: {report:?}");
        }
        OpenStop::Opened => panic!("a rejected proxy must not open a session"),
    }
}

#[test]
fn open_without_a_proxy_dials_the_server_directly() {
    let scratch = Scratch::new("direct");
    let (listener, port) = listen();
    let cfg = config(port, scratch.path());
    let expect = expect_for(&cfg, "user-info", &[]);
    let server = spawn_peer(move || serve_info(listener, expect, "User %user% logged in."));
    let (result, ui) = open_info(cfg, None);
    finish(server, "server");
    result.expect("direct open reaches the server");
    assert_eq!(ui.info, vec!["User tester logged in.".to_string()]);
    assert!(ui.prompts.is_empty());
}

#[test]
fn http_connect_open_targets_the_configured_server() {
    let scratch = Scratch::new("http");
    let (server_listener, server_port) = listen();
    let (proxy_listener, proxy_port) = listen();
    let cfg = config(server_port, scratch.path());
    let expect = expect_for(&cfg, "user-info", &[]);
    let server = spawn_peer(move || serve_info(server_listener, expect, "User %user% logged in."));
    let proxy = spawn_peer(move || http_tunnel(proxy_listener, server_port, 1));
    let (result, ui) = open_info(cfg, Some(http_proxy(proxy_port)));
    finish(server, "server");
    let requests = finish(proxy, "proxy");
    result.expect("HTTP CONNECT open reaches the server");
    assert_eq!(requests.len(), 1);
    assert_connect_target(&requests[0], server_port);
    assert_eq!(ui.info, vec!["User tester logged in.".to_string()]);
}

#[test]
fn socks5_open_targets_the_configured_server_without_proxy_auth() {
    let scratch = Scratch::new("socks");
    let (server_listener, server_port) = listen();
    let (proxy_listener, proxy_port) = listen();
    let cfg = config(server_port, scratch.path());
    let expect = expect_for(&cfg, "user-info", &[]);
    let server = spawn_peer(move || serve_info(server_listener, expect, "User %user% logged in."));
    let proxy = spawn_peer(move || {
        let mut client = accept_within(&proxy_listener)?;
        let mut greeting = [0u8; 3];
        client
            .read_exact(&mut greeting)
            .map_err(|error| error.to_string())?;
        if greeting != [0x05, 0x01, 0x00] {
            return Err(format!(
                "SOCKS5 greeting {greeting:?} is not a single no-authentication method"
            ));
        }
        client
            .write_all(&[0x05, 0x00])
            .map_err(|error| error.to_string())?;
        let mut request = [0u8; 4];
        client
            .read_exact(&mut request)
            .map_err(|error| error.to_string())?;
        if request != [0x05, 0x01, 0x00, 0x01] {
            return Err(format!(
                "SOCKS5 connect request {request:?} is not IPv4 CONNECT"
            ));
        }
        let mut address = [0u8; 6];
        client
            .read_exact(&mut address)
            .map_err(|error| error.to_string())?;
        if address[..4] != [127, 0, 0, 1]
            || u16::from_be_bytes([address[4], address[5]]) != server_port
        {
            return Err(format!(
                "SOCKS5 target {address:?} is not 127.0.0.1:{server_port}"
            ));
        }
        client
            .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
            .map_err(|error| error.to_string())?;
        let upstream = TcpStream::connect(("127.0.0.1", server_port))
            .map_err(|error| format!("proxy upstream: {error}"))?;
        arm(&upstream)?;
        relay(client, upstream);
        Ok(())
    });
    let (result, ui) = open_info(cfg, Some(socks_proxy(proxy_port)));
    finish(server, "server");
    finish(proxy, "proxy");
    result.expect("SOCKS5 open reaches the server");
    assert_eq!(ui.info, vec!["User tester logged in.".to_string()]);
}

#[test]
fn rejected_and_refused_proxies_do_not_dial_the_server() {
    let scratch = Scratch::new("isolate");
    let (server_listener, server_port) = listen();
    let (reject_listener, reject_port) = listen();
    let refused_port = {
        let (listener, port) = listen();
        drop(listener);
        port
    };
    let mut cfg = config(server_port, scratch.path());
    cfg.password = Some(PASSWORD.to_string());
    std::fs::write(
        &cfg.tickets,
        format!("127.0.0.1:{server_port}=tester:{TICKET}\n"),
    )
    .unwrap();
    let ticket_before = std::fs::read(&cfg.tickets).unwrap();
    let expect = expect_for(&cfg, "user-info", &[]);
    let (stop_tx, stop_rx) = mpsc::channel();
    let (clear_tx, clear_rx) = mpsc::channel();
    let server = spawn_peer(move || {
        server_listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let started = Instant::now();
        let mut stray = 0usize;
        loop {
            match server_listener.accept() {
                Ok(_) => stray += 1,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => return Err(error.to_string()),
            }
            match stop_rx.try_recv() {
                Ok(()) => break,
                Err(mpsc::TryRecvError::Empty) => {
                    if started.elapsed() > CLIENT_BOUND {
                        return Err("failure window closed before the client reported".to_string());
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("client dropped the failure window".to_string());
                }
            }
        }
        if stray != 0 {
            let message =
                format!("server accepted {stray} connection(s) while the proxy was failing");
            let _ = clear_tx.send(Err(message.clone()));
            return Err(message);
        }
        clear_tx
            .send(Ok(()))
            .map_err(|_| "client left before the server was clear".to_string())?;
        serve_info(server_listener, expect, "User %user% logged in.")
    });
    let reject = spawn_peer(move || {
        let mut client = accept_within(&reject_listener)?;
        let head = read_http_head(&mut client)?;
        client
            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
            .map_err(|error| error.to_string())?;
        client.flush().map_err(|error| error.to_string())?;
        String::from_utf8(head).map_err(|error| error.to_string())
    });

    let (rejected, _) = open_info(cfg.clone(), Some(http_proxy(reject_port)));
    let rejected = rejected.expect_err("a 407 tunnel is an open failure");
    assert!(rejected.contains("HTTP CONNECT"), "{rejected}");
    assert!(rejected.contains("407"), "{rejected}");
    assert_secrets_absent(&rejected, "407 error");
    let handshake = finish(reject, "rejecting proxy");
    assert_connect_target(&handshake, server_port);
    assert_secrets_absent(&handshake, "CONNECT request");

    let (refused, _) = open_info(cfg.clone(), Some(http_proxy(refused_port)));
    let refused = refused.expect_err("a refused proxy is an open failure");
    assert!(
        refused.contains(&format!("connect proxy 127.0.0.1:{refused_port}")),
        "{refused}"
    );
    assert_secrets_absent(&refused, "connect error");

    stop_tx.send(()).unwrap();
    match clear_rx.recv_timeout(SERVER_BOUND) {
        Ok(Ok(())) => {}
        Ok(Err(message)) => panic!("{message}"),
        Err(_) => panic!("server did not finish the failure window"),
    }

    let (good_listener, good_port) = listen();
    let proxy = spawn_peer(move || http_tunnel(good_listener, server_port, 1));
    let (result, ui) = open_info(cfg.clone(), Some(http_proxy(good_port)));
    finish(server, "server");
    let requests = finish(proxy, "proxy");
    result.expect("a later proxied open still reaches the server");
    assert_eq!(requests.len(), 1);
    assert_connect_target(&requests[0], server_port);
    assert_eq!(ui.info, vec!["User tester logged in.".to_string()]);
    assert_eq!(std::fs::read(&cfg.tickets).unwrap(), ticket_before);
}

#[test]
fn session_secrets_cross_the_tunnel_and_stay_out_of_the_handshake() {
    let scratch = Scratch::new("secrets");
    let (server_listener, server_port) = listen();
    let (proxy_listener, proxy_port) = listen();
    let mut cfg = config(server_port, scratch.path());
    cfg.password = Some(PASSWORD.to_string());
    std::fs::write(
        &cfg.tickets,
        format!("127.0.0.1:{server_port}=tester:{TICKET}\n"),
    )
    .unwrap();
    let server_key = format!("127.0.0.1:{server_port}");
    let expect = expect_for(&cfg, "user-login", &[]);
    let server = spawn_peer(move || {
        let mut stream = accept_within(&server_listener)?;
        greet(&mut stream, &expect)?;
        let mut prompt = Message::new();
        prompt
            .put("confirm", "dm-Login")
            .put("fmt0", "Password: ")
            .put("user", "tester")
            .put("func", "client-Prompt");
        send(&mut stream, &prompt)?;
        let login = recv(&mut stream)?;
        if login.func() != Some("dm-Login") || login.get_str("data") != Some(PASSWORD) {
            return Err("password reply did not match the configured secret".to_string());
        }
        if login.get_str("user") != Some("tester") {
            return Err("password reply was not bound to the session user".to_string());
        }
        let mut crypto = Message::new();
        crypto.put("token", CHALLENGE).put("func", "client-Crypto");
        send(&mut stream, &crypto)?;
        let answer = recv(&mut stream)?;
        let expected = ticket_response(TICKET, CHALLENGE, &server_key);
        if answer.func() != Some("crypto") || answer.get_str("token") != Some(expected.as_str()) {
            return Err("ticket response did not match the stored ticket".to_string());
        }
        if answer.get_str("daddr") != Some(server_key.as_str()) {
            return Err(format!(
                "ticket response daddr {:?} is not the configured server",
                answer.get_str("daddr")
            ));
        }
        send(&mut stream, &info_message("User %user% logged in."))?;
        finish_release(&mut stream)
    });
    let proxy = spawn_peer(move || http_tunnel(proxy_listener, server_port, 1));
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open_with_proxy(&cfg, &mut ui, Some(&http_proxy(proxy_port)))
            .and_then(|session| session.run("user-login", &[]))
            .map(|outcome| {
                assert!(!outcome.error, "login completed with the error flag");
            });
        (result, ui)
    });
    finish(server, "server");
    let requests = finish(proxy, "proxy");
    result.expect("login through the proxy completes");
    assert_eq!(requests.len(), 1);
    assert_connect_target(&requests[0], server_port);
    assert_secrets_absent(&requests[0], "CONNECT request");
    assert!(
        ui.prompts.is_empty(),
        "saved password must not prompt: {:?}",
        ui.prompts
    );
    assert_eq!(ui.info, vec!["User tester logged in.".to_string()]);
    assert_secrets_absent(&ui.info.join("\n"), "session output");
}

#[test]
fn follow_up_open_reuses_the_proxy_for_the_same_server() {
    let scratch = Scratch::new("follow-up");
    let (server_listener, server_port) = listen();
    let (proxy_listener, proxy_port) = listen();
    let mut cfg = config(server_port, scratch.path());
    cfg.client = "ws".to_string();
    cfg.input_spec = Some(
        "# A ForceCraft Client Specification.\n#\n\n\
         Client:\tws\n\nOwner:\talice\n\nRoot:\t/tmp/ws\n\n\
         Options:\tnoallwrite noclobber nocompress unlocked nomodtime normdir noaltsync\n\n\
         SubmitOptions:\tsubmitunchanged\n\n\
         View:\n\t//depot/... //ws/...\n\n\
         Stream:\t//depot/main\n"
            .to_string(),
    );
    let save_expect = expect_for(&cfg, "user-client", &["-i"]);
    let mut stream_expect = expect_for(&cfg, "user-stream", &["-o", "//depot/main"]);
    stream_expect.cwd = cfg.cwd.clone();
    let server = spawn_peer(move || {
        let mut save = accept_within(&server_listener)?;
        greet(&mut save, &save_expect)?;
        let mut input = Message::new();
        input
            .put("confirm", "dm-UpdateClientSpec")
            .put("func2", "token")
            .put("func", "client-InputData");
        send(&mut save, &input)?;

        let mut stream = accept_within(&server_listener)?;
        greet(&mut stream, &stream_expect)?;
        let mut spec = Message::new();
        spec.put(
            "data",
            "Stream:\t//depot/main\n\n\
             Update:\t2026/12/06 12:00:00\n\n\
             Parent:\tnone\n\n\
             Paths:\n\tshare ...\n",
        )
        .put("func", "client-OutputData");
        send(&mut stream, &spec)?;
        finish_release(&mut stream)?;

        let reply = recv(&mut save)?;
        if reply.func() != Some("dm-UpdateClientSpec") {
            return Err(format!(
                "expected the rewritten workspace, got {:?}",
                reply.func()
            ));
        }
        let saved = reply.get_str("data").unwrap_or("");
        if !saved.contains("Stream:\t//depot/main\n")
            || !saved.contains("View:\n\t//depot/main/... //ws/...\n")
        {
            return Err("workspace save did not keep the stream view".to_string());
        }
        send(&mut save, &info_message("Client ws saved."))?;
        finish_release(&mut save)
    });
    let proxy = spawn_peer(move || http_tunnel(proxy_listener, server_port, 2));
    let (result, ui) = within(move || {
        let mut ui = Capture::default();
        let result = Session::open_with_proxy(&cfg, &mut ui, Some(&http_proxy(proxy_port)))
            .and_then(|session| session.run("user-client", &[String::from("-i")]))
            .map(|outcome| {
                assert!(
                    !outcome.error,
                    "workspace save completed with the error flag"
                );
            });
        (result, ui)
    });
    finish(server, "server");
    let requests = finish(proxy, "proxy");
    result.expect("the follow-up stream open completes through the proxy");
    assert_eq!(
        requests.len(),
        2,
        "the saved proxy must carry the second open"
    );
    for request in &requests {
        assert_connect_target(request, server_port);
    }
    assert_eq!(ui.info, vec!["Client ws saved.".to_string()]);
}

#[test]
fn cancelled_http_connect_stall_reports_cancellation_without_a_direct_dial() {
    let scratch = Scratch::new("http-stall");
    let (server_listener, server_port) = listen();
    server_listener.set_nonblocking(true).unwrap();
    let (proxy_listener, proxy_port) = listen();
    let mut cfg = config(server_port, scratch.path());
    plant_secrets(&mut cfg);
    let (ready_tx, ready_rx) = mpsc::channel();
    let proxy = spawn_peer(move || {
        let mut client = accept_within(&proxy_listener)?;
        let head = read_http_head(&mut client)?;
        ready_tx
            .send(())
            .map_err(|_| "cancelled open left before the handshake stalled".to_string())?;
        hold_until_peer_closes(&mut client)?;
        String::from_utf8(head).map_err(|error| error.to_string())
    });
    let token = CancelToken::new();
    let canceller = spawn_peer({
        let token = token.clone();
        move || cancel_when_stalled(token, ready_rx)
    });
    let stop = open_stop(cfg, http_proxy(proxy_port), token.clone());
    assert!(
        token.is_cancelled(),
        "the stall must be cancelled through the public token"
    );
    assert_no_direct_dial(&server_listener);
    finish(canceller, "canceller");
    let head = finish(proxy, "stalled proxy");
    assert_connect_target(&head, server_port);
    assert_secrets_absent(&head, "CONNECT request");
    assert_cancelled_open(stop);
}

#[test]
fn cancelled_socks5_stall_reports_cancellation_without_a_direct_dial() {
    let scratch = Scratch::new("socks-stall");
    let (server_listener, server_port) = listen();
    server_listener.set_nonblocking(true).unwrap();
    let (proxy_listener, proxy_port) = listen();
    let mut cfg = config(server_port, scratch.path());
    plant_secrets(&mut cfg);
    let (ready_tx, ready_rx) = mpsc::channel();
    let proxy = spawn_peer(move || {
        let mut client = accept_within(&proxy_listener)?;
        let mut greeting = [0u8; 3];
        client
            .read_exact(&mut greeting)
            .map_err(|error| error.to_string())?;
        if greeting != [0x05, 0x01, 0x00] {
            return Err(format!(
                "SOCKS5 greeting {greeting:?} is not a single no-authentication method"
            ));
        }
        client
            .write_all(&[0x05, 0x00])
            .map_err(|error| error.to_string())?;
        let mut request = [0u8; 4];
        client
            .read_exact(&mut request)
            .map_err(|error| error.to_string())?;
        if request != [0x05, 0x01, 0x00, 0x01] {
            return Err(format!(
                "SOCKS5 connect request {request:?} is not IPv4 CONNECT"
            ));
        }
        let mut address = [0u8; 6];
        client
            .read_exact(&mut address)
            .map_err(|error| error.to_string())?;
        if address[..4] != [127, 0, 0, 1]
            || u16::from_be_bytes([address[4], address[5]]) != server_port
        {
            return Err(format!(
                "SOCKS5 target {address:?} is not 127.0.0.1:{server_port}"
            ));
        }
        let exchanged = [greeting.as_slice(), request.as_slice(), address.as_slice()].concat();
        let exchanged = String::from_utf8_lossy(&exchanged);
        if exchanged.contains(PASSWORD) || exchanged.contains(TICKET) {
            return Err(format!("SOCKS5 negotiation carried a session secret: {exchanged}"));
        }
        ready_tx
            .send(())
            .map_err(|_| "cancelled open left before the handshake stalled".to_string())?;
        hold_until_peer_closes(&mut client)
    });
    let token = CancelToken::new();
    let canceller = spawn_peer({
        let token = token.clone();
        move || cancel_when_stalled(token, ready_rx)
    });
    let stop = open_stop(cfg, socks_proxy(proxy_port), token.clone());
    assert!(
        token.is_cancelled(),
        "the stall must be cancelled through the public token"
    );
    assert_no_direct_dial(&server_listener);
    finish(canceller, "canceller");
    finish(proxy, "stalled proxy");
    assert_cancelled_open(stop);
}

#[test]
fn rejected_http_connect_stays_a_transport_failure() {
    let scratch = Scratch::new("http-reject");
    let (server_listener, server_port) = listen();
    server_listener.set_nonblocking(true).unwrap();
    let (proxy_listener, proxy_port) = listen();
    let mut cfg = config(server_port, scratch.path());
    plant_secrets(&mut cfg);
    let proxy = spawn_peer(move || {
        let mut client = accept_within(&proxy_listener)?;
        let head = read_http_head(&mut client)?;
        client
            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
            .map_err(|error| error.to_string())?;
        client.flush().map_err(|error| error.to_string())?;
        String::from_utf8(head).map_err(|error| error.to_string())
    });
    let token = CancelToken::new();
    let stop = open_stop(cfg, http_proxy(proxy_port), token.clone());
    assert!(
        !token.is_cancelled(),
        "a rejection must not cancel the caller's token"
    );
    assert_no_direct_dial(&server_listener);
    let head = finish(proxy, "rejecting proxy");
    assert_connect_target(&head, server_port);
    assert_secrets_absent(&head, "CONNECT request");
    assert_transport_rejection(stop, "407");
}

#[test]
fn rejected_socks5_method_stays_a_transport_failure() {
    let scratch = Scratch::new("socks-reject");
    let (server_listener, server_port) = listen();
    server_listener.set_nonblocking(true).unwrap();
    let (proxy_listener, proxy_port) = listen();
    let mut cfg = config(server_port, scratch.path());
    plant_secrets(&mut cfg);
    let proxy = spawn_peer(move || {
        let mut client = accept_within(&proxy_listener)?;
        let mut greeting = [0u8; 3];
        client
            .read_exact(&mut greeting)
            .map_err(|error| error.to_string())?;
        if greeting != [0x05, 0x01, 0x00] {
            return Err(format!(
                "SOCKS5 greeting {greeting:?} is not a single no-authentication method"
            ));
        }
        client
            .write_all(&[0x05, 0xff])
            .map_err(|error| error.to_string())?;
        client.flush().map_err(|error| error.to_string())?;
        hold_until_peer_closes(&mut client)
    });
    let token = CancelToken::new();
    let stop = open_stop(cfg, socks_proxy(proxy_port), token.clone());
    assert!(
        !token.is_cancelled(),
        "a rejection must not cancel the caller's token"
    );
    assert_no_direct_dial(&server_listener);
    finish(proxy, "rejecting proxy");
    assert_transport_rejection(stop, "no acceptable authentication method");
}

#[test]
fn cancelled_tls_handshake_after_http_connect_reports_cancellation_without_a_direct_dial() {
    let scratch = Scratch::new("tls-stall");
    let (server_listener, server_port) = listen();
    server_listener.set_nonblocking(true).unwrap();
    let (proxy_listener, proxy_port) = listen();
    let mut cfg = tls_config(server_port, scratch.path());
    plant_secrets(&mut cfg);
    let (ready_tx, ready_rx) = mpsc::channel();
    let proxy = spawn_peer(move || {
        let (mut client, head) = establish_connect(&proxy_listener)?;
        let mut flight = read_tls_client_prefix(&mut client)?;
        ready_tx
            .send(())
            .map_err(|_| "cancelled open left before the TLS handshake stalled".to_string())?;
        flight.extend(drain_tls_flight(&mut client)?);
        Ok((head, flight))
    });
    let token = CancelToken::new();
    let canceller = spawn_peer({
        let token = token.clone();
        move || cancel_when_stalled(token, ready_rx)
    });
    let stop = open_stop(cfg, http_proxy(proxy_port), token.clone());
    assert!(
        token.is_cancelled(),
        "the stall must be cancelled through the public token"
    );
    assert_no_direct_dial(&server_listener);
    finish(canceller, "canceller");
    let (head, flight) = finish(proxy, "stalled proxy");
    assert_connect_target(&head, server_port);
    assert_secrets_absent(&head, "CONNECT request");
    assert_flight_has_no_secrets(&flight, "TLS client flight");
    assert_cancelled_open(stop);
}

#[test]
fn invalid_tls_after_http_connect_stays_a_transport_failure() {
    // Fatal handshake_failure alert: a real TLS rejection, not a stall.
    const INVALID_TLS_ALERT: &[u8] = &[0x15, 0x03, 0x03, 0x00, 0x02, 0x02, 0x28];
    let scratch = Scratch::new("tls-invalid");
    let (server_listener, server_port) = listen();
    server_listener.set_nonblocking(true).unwrap();
    let (proxy_listener, proxy_port) = listen();
    let mut cfg = tls_config(server_port, scratch.path());
    plant_secrets(&mut cfg);
    let proxy = spawn_peer(move || {
        let (mut client, head) = establish_connect(&proxy_listener)?;
        let mut flight = read_tls_client_prefix(&mut client)?;
        client
            .write_all(INVALID_TLS_ALERT)
            .map_err(|error| error.to_string())?;
        client.flush().map_err(|error| error.to_string())?;
        let _ = client.shutdown(Shutdown::Write);
        flight.extend(drain_tls_flight(&mut client)?);
        Ok((head, flight))
    });
    let token = CancelToken::new();
    let stop = open_stop(cfg, http_proxy(proxy_port), token.clone());
    assert!(
        !token.is_cancelled(),
        "an invalid TLS handshake must not cancel the caller's token"
    );
    assert_no_direct_dial(&server_listener);
    let (head, flight) = finish(proxy, "invalid TLS peer");
    assert_connect_target(&head, server_port);
    assert_secrets_absent(&head, "CONNECT request");
    assert_flight_has_no_secrets(&flight, "TLS client flight");
    assert_transport_rejection(stop, "TLS handshake");
}
