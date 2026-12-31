//! `fccload` — connection-storm benchmark for the ForceCraft client crate.
//!
//! Opens many concurrent protocol connections from one process (instead of
//! forking a client per command), runs a read command on each, and reports
//! latency percentiles and error counts. Used to validate the server's
//! simultaneous-session behaviour.

use forcecraft_client::net::{self, ServerAddr};
use forcecraft_client::protocol::{decode, encode, Message};
use forcecraft_client::session::{Config, Session};
use forcecraft_client::ui::Ui;
use std::path::PathBuf;
use std::sync::{Arc, Barrier, Mutex};
use std::time::Instant;

#[derive(Default)]
struct SilentUi {
    errors: usize,
}

impl Ui for SilentUi {
    fn line(&mut self, text: &str, error: bool) {
        if error {
            self.errors += 1;
            if std::env::var("FCCLOAD_DEBUG").is_ok() {
                eprintln!("{text}");
            }
        }
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, _prompt: &str) -> Result<String, String> {
        Err("fccload has no password source".to_string())
    }
}

fn percentile(values: &[f64], fraction: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut ordered = values.to_vec();
    ordered.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let index = ((ordered.len() - 1) as f64 * fraction).round() as usize;
    ordered[index.min(ordered.len() - 1)]
}

fn persistent_command(
    func: &str,
    args: &[String],
    user: &str,
    client: &str,
    cwd: &str,
    host: &str,
) -> Message {
    let mut cmd = Message::new();
    for arg in args {
        cmd.put("", arg.as_str());
    }
    cmd.put("version", "2026.1/FCC/LINUX26X86_64/1")
        .put("prog", "fccload")
        .put("client", client)
        .put("cwd", cwd)
        .put("host", host)
        .put("os", "UNIX")
        .put("locale", "C")
        .put("user", user)
        .put("charset", "1")
        .put("utf8bom", "1")
        .put("clientCase", "0")
        .put("func", func);
    cmd
}

fn persistent_send(conn: &mut net::Conn, msg: &Message) -> Result<(), String> {
    use std::io::Write as _;
    conn.write_all(&encode(msg))
        .map_err(|error| format!("send to server: {error}"))?;
    conn.flush()
        .map_err(|error| format!("flush to server: {error}"))
}

/// Drive one command to its release on an already-open connection. Output
/// frames are discarded: this harness measures round-trip time and server lock
/// behaviour, not command text. The final `release2` acknowledgement is not
/// sent so the next command can reuse the same connection; the server only
/// uses `release2` to close it.
fn persistent_drive(conn: &mut net::Conn, cwd: &str) -> Result<(), String> {
    loop {
        let msg = decode(conn)
            .map_err(|error| format!("read from server: {error}"))?
            .ok_or_else(|| "server closed the connection".to_string())?;
        if std::env::var("FCCLOAD_DEBUG").is_ok() {
            eprintln!("fccload: <- {}", msg.func().unwrap_or("(none)"));
        }
        match msg.func().unwrap_or("") {
            "release" | "release2" => return Ok(()),
            "flush1" => {
                let mut reply = Message::new();
                reply
                    .put("himark", msg.get_str("himark").unwrap_or("0"))
                    .put("fseq", msg.get_str("fseq").unwrap_or("0"))
                    .put("func", "flush2");
                persistent_send(conn, &reply)?;
            }
            "client-CheckFile" => {
                let confirm = msg.get_str("confirm").unwrap_or("dm-OpenFile");
                let path = msg.get_str("path").unwrap_or("");
                let meta = std::fs::metadata(std::path::Path::new(cwd).join(path)).ok();
                let status = if meta.is_some() { "exists" } else { "missing" };
                let size = meta.map(|m| m.len()).unwrap_or(0);
                let mut reply = Message::new();
                reply
                    .put("path", path)
                    .put("type", msg.get_str("type").unwrap_or("text"))
                    .put("fileSize", size.to_string())
                    .put("status", status)
                    .put("func2", msg.get_str("func2").unwrap_or(""))
                    .put("workRec", msg.get_str("workRec").unwrap_or(""))
                    .put("sendFileSize", "")
                    .put("ignore", "")
                    .put("diffFlags", msg.get_str("diffFlags").unwrap_or(""))
                    .put("confirm", confirm)
                    .put("func", confirm);
                persistent_send(conn, &reply)?;
            }
            "client-Prompt" | "client-InputData" => {
                return Err(format!(
                    "unexpected interactive frame {}",
                    msg.func().unwrap_or("(none)")
                ));
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_persistent_session(
    addr: &ServerAddr,
    user: &str,
    client: &str,
    cwd: &str,
    host: &str,
    iterations: usize,
    command: &str,
    command_args: &[String],
    mixed: bool,
    write_every: usize,
    index: usize,
    connected: &Barrier,
    finished: &Barrier,
) -> (Vec<f64>, Vec<String>) {
    let mut latencies = Vec::with_capacity(iterations);
    let mut errors = Vec::new();
    let policy = net::trust_policy(None, None, true);
    let mut link = match net::connect(addr, policy) {
        Ok(link) => link,
        Err(error) => {
            connected.wait();
            finished.wait();
            return (latencies, vec![format!("connect: {error}")]);
        }
    };
    if let Err(error) = net::greet(&mut link.conn, addr, host) {
        connected.wait();
        finished.wait();
        return (latencies, vec![format!("greet: {error}")]);
    }
    connected.wait();
    for iteration in 0..iterations {
        let write_session = if write_every > 0 {
            iteration % write_every == 0
        } else {
            mixed && index % 2 == 1
        };
        let (func, args) = if write_session {
            let name = format!("storm-{index}-{iteration}.txt");
            let path = std::path::Path::new(cwd).join(&name);
            let _ = std::fs::write(&path, b"persistent storm file\n");
            ("user-add".to_string(), vec![name])
        } else {
            (command.to_string(), command_args.to_vec())
        };
        let message = persistent_command(&func, &args, user, client, cwd, host);
        if std::env::var("FCCLOAD_DEBUG").is_ok() {
            eprintln!("fccload: -> {func} iteration={iteration}");
        }
        let started = Instant::now();
        if let Err(error) = persistent_send(&mut link.conn, &message) {
            errors.push(format!("{func}: {error}"));
            break;
        }
        match persistent_drive(&mut link.conn, cwd) {
            Ok(()) => latencies.push(started.elapsed().as_secs_f64()),
            Err(error) => {
                errors.push(format!("{func}: {error}"));
                break;
            }
        }
    }
    finished.wait();
    (latencies, errors)
}

struct Args {
    server: String,
    user: String,
    client_prefix: String,
    client: Option<String>,
    cwd: String,
    sessions: usize,
    iterations: usize,
    command: String,
    command_args: Vec<String>,
    mixed: bool,
    write_every: usize,
    persistent: bool,
    out: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        server: std::env::var("P4PORT").unwrap_or_else(|_| "127.0.0.1:1666".to_string()),
        user: std::env::var("P4USER").unwrap_or_else(|_| "load".to_string()),
        client_prefix: "storm".to_string(),
        client: None,
        cwd: std::env::temp_dir().to_string_lossy().into_owned(),
        sessions: 100,
        iterations: 1,
        command: "user-files".to_string(),
        command_args: vec!["//depot/...".to_string()],
        mixed: false,
        write_every: 0,
        persistent: false,
        out: None,
    };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < argv.len() {
        let flag = argv[index].as_str();
        let mut value = || -> Result<String, String> {
            index += 1;
            argv.get(index)
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag {
            "--server" => args.server = value()?,
            "--user" => args.user = value()?,
            "--client-prefix" => args.client_prefix = value()?,
            "--client" => args.client = Some(value()?),
            "--cwd" => args.cwd = value()?,
            "--sessions" => args.sessions = value()?.parse().map_err(|_| "bad --sessions")?,
            "--iterations" => args.iterations = value()?.parse().map_err(|_| "bad --iterations")?,
            "--command" => args.command = value()?,
            "--arg" => args.command_args.push(value()?),
            "--mixed" => args.mixed = true,
            "--write-every" => {
                args.write_every = value()?
                    .parse()
                    .map_err(|_| "bad --write-every".to_string())?
            }
            "--persistent" => args.persistent = true,
            "--out" => args.out = Some(PathBuf::from(value()?)),
            "-h" | "--help" => {
                println!(
                    "usage: fccload [--server HOST:PORT] [--user U] [--sessions N]\n\
                     \t[--iterations N] [--client-prefix P] [--cwd DIR]\n\
                     \t[--command FUNC] [--arg VALUE]... [--mixed]\n\
                     \t[--write-every N] [--persistent] [--out FILE]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
        index += 1;
    }
    if args.sessions == 0 {
        return Err("--sessions must be positive".to_string());
    }
    Ok(args)
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("fccload: {error}");
            std::process::exit(2);
        }
    };
    let addr = match ServerAddr::parse(&args.server) {
        Ok(addr) => addr,
        Err(error) => {
            eprintln!("fccload: {error}");
            std::process::exit(2);
        }
    };
    let tickets = net::tickets_path();
    let trust = net::trust_path();
    let host = net::hostname();
    let latencies = Arc::new(Mutex::new(Vec::<f64>::with_capacity(
        args.sessions * args.iterations,
    )));
    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let barrier = Arc::new(Barrier::new(args.sessions));
    let connected = Arc::new(Barrier::new(args.sessions));
    let finished = Arc::new(Barrier::new(args.sessions));
    let started = Instant::now();
    let sessions = args.sessions;
    let iterations = args.iterations;
    let command = args.command.clone();
    let command_args = args.command_args.clone();
    let user = args.user.clone();
    let cwd = args.cwd.clone();
    let prefix = args.client_prefix.clone();
    let fixed_client = args.client.clone();
    let mixed = args.mixed;
    let write_every = args.write_every;
    let persistent = args.persistent;
    let cwd_for_writes = args.cwd.clone();
    let addr = addr.clone();
    let tickets = tickets.clone();
    let trust = trust.clone();
    let host = host.clone();
    std::thread::scope(|scope| {
        for index in 0..sessions {
            let latencies = Arc::clone(&latencies);
            let errors = Arc::clone(&errors);
            let barrier = Arc::clone(&barrier);
            let connected = Arc::clone(&connected);
            let finished = Arc::clone(&finished);
            let command = command.clone();
            let command_args = command_args.clone();
            let cwd_for_writes = cwd_for_writes.clone();
            let cfg = Config {
                addr: addr.clone(),
                user: user.clone(),
                client: fixed_client
                    .clone()
                    .unwrap_or_else(|| format!("{prefix}{index}")),
                cwd: cwd.clone(),
                host: host.clone(),
                insecure: true,
                ca_file: None,
                password: None,
                input_spec: None,
                verbose: false,
                tickets: tickets.clone(),
                ticket_store: net::TicketStoreMode::File,
                trust: trust.clone(),
                print_output: None,
                print_range: None,
                ignore_rules: forcecraft_client::utils::IgnoreRules::empty(&cwd),
                charset: forcecraft_client::charset::Charset::Utf8,
            };
            let _ = std::thread::Builder::new()
                .name(format!("fccload-{index}"))
                .stack_size(1024 * 1024)
                .spawn_scoped(scope, move || {
                    if persistent {
                        let (round_trips, failures) = run_persistent_session(
                            &cfg.addr,
                            &cfg.user,
                            &cfg.client,
                            &cfg.cwd,
                            &cfg.host,
                            iterations,
                            &command,
                            &command_args,
                            mixed,
                            write_every,
                            index,
                            &connected,
                            &finished,
                        );
                        latencies.lock().unwrap().extend(round_trips);
                        errors.lock().unwrap().extend(failures);
                        return;
                    }
                    let mut ui = SilentUi::default();
                    barrier.wait();
                    for iteration in 0..iterations {
                        let write_session = if write_every > 0 {
                            iteration % write_every == 0
                        } else {
                            mixed && iteration == 0 && index % 2 == 1
                        };
                        let command = if write_session {
                            "user-add".to_string()
                        } else {
                            command.clone()
                        };
                        let command_args = if write_session {
                            let name = if write_every > 0 {
                                format!("storm-{index}-{iteration}.txt")
                            } else {
                                format!("storm-{index}.txt")
                            };
                            let path = std::path::Path::new(&cwd_for_writes).join(&name);
                            let _ = std::fs::write(&path, b"mixed storm file\n");
                            vec![name]
                        } else {
                            command_args.clone()
                        };
                        let opened = Session::open(&cfg, &mut ui);
                        // Hold every successful connection open until all peers
                        // have connected, so the server sees the full storm at
                        // once instead of a client-scheduling-limited trickle.
                        if iteration == 0 {
                            connected.wait();
                        }
                        // Measure the command round-trip, not connect/barrier.
                        let start = Instant::now();
                        match opened {
                            Ok(session) => match session.run(&command, &command_args) {
                                Ok(outcome) if !outcome.error && ui.errors == 0 => {
                                    latencies.lock().unwrap().push(start.elapsed().as_secs_f64());
                                }
                                Ok(_) => errors
                                    .lock()
                                    .unwrap()
                                    .push(format!("{command}: server error record")),
                                Err(error) => errors
                                    .lock()
                                    .unwrap()
                                    .push(format!("{command}: {error}")),
                            },
                            Err(error) => errors
                                .lock()
                                .unwrap()
                                .push(format!("connect: {error}")),
                        }
                        ui.errors = 0;
                    }
                });
        }
    });
    let elapsed = started.elapsed().as_secs_f64();
    let latencies = latencies.lock().unwrap().clone();
    let errors = errors.lock().unwrap().clone();
    let count = sessions * iterations;
    let report = serde_json::json!({
        "sessions": sessions,
        "iterations": iterations,
        "count": count,
        "ok": latencies.len(),
        "errors": errors.len(),
        "error_rate": if count == 0 { 0.0 } else { errors.len() as f64 / count as f64 },
        "elapsed_s": (elapsed * 1000.0).round() / 1000.0,
        "throughput_per_s": if elapsed > 0.0 { (count as f64 / elapsed * 100.0).round() / 100.0 } else { 0.0 },
        "p50_ms": percentile(&latencies, 0.50) * 1000.0,
        "p95_ms": percentile(&latencies, 0.95) * 1000.0,
        "p99_ms": percentile(&latencies, 0.99) * 1000.0,
        "max_ms": latencies.iter().copied().fold(0.0, f64::max) * 1000.0,
        "sample_errors": errors.iter().take(10).collect::<Vec<_>>(),
    });
    let text = serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string());
    if let Some(path) = &args.out {
        let _ = std::fs::write(path, format!("{text}\n"));
    }
    println!("{text}");
}
