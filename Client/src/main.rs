//! `fcc` — the ForceCraft clean-room command-line client.
//!
//! It speaks the p4 binary wire protocol directly (no libp4, no vendor code),
//! supports plain TCP and TLS with trust-on-first-use, and covers the common
//! workspace and administration commands implemented by the ForceCraft server.

use forcecraft_client::charset::Charset;
use forcecraft_client::config;
use forcecraft_client::connection::{self, ConnectionOverrides, ResolvedConnection};
use forcecraft_client::dvcs_client;
use forcecraft_client::net::{self, ProxyConfig, ServerAddr, TrustStore};
use forcecraft_client::output::{self, Format, OutputOptions, Record};
use forcecraft_client::session::{Config, PrintRange, Session};
use forcecraft_client::ui::Ui;
use forcecraft_client::utils;
use forcecraft_client::workspace;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Printed when a read returns no Message of the Day. The server returns an
/// empty payload so a GUI can distinguish "unset" from a real empty line; the
/// CLI supplies the human-readable sentence locally.
const MOTD_EMPTY_NOTE: &str = "No Message of the Day is set.";

/// Observed default of the `-b` batch size in the shipped compatibility
/// surface. An explicit `-b N` still wins; only `-x` without `-b` uses this
/// value.
const DEFAULT_BATCH_SIZE: usize = 128;

/// Terminal implementation of the session output sink. The writers are
/// injected so command-level tests can assert which stream received each kind
/// of output instead of inspecting the process by eye.
struct CliUi<O: Write, E: Write> {
    out: O,
    err: E,
    /// `-s`: prefix line-oriented output with `info`/`error`, and raw text
    /// lines with `data`.
    message_tags: bool,
}

impl<O: Write, E: Write> CliUi<O, E> {
    fn new(out: O, err: E, message_tags: bool) -> Self {
        Self {
            out,
            err,
            message_tags,
        }
    }
}

fn write_prefixed_lines(writer: &mut impl Write, tag: &str, text: &str) {
    for line in text.split_inclusive('\n') {
        let (body, newline) = match line.strip_suffix('\n') {
            Some(body) => (body, true),
            None => (line, false),
        };
        if body.is_empty() {
            if newline {
                let _ = writer.write_all(b"\n");
            }
        } else {
            let _ = writeln!(writer, "{tag}: {}", output::sanitize_terminal(body));
        }
    }
}

impl<O: Write, E: Write> Ui for CliUi<O, E> {
    fn line(&mut self, text: &str, error: bool) {
        let writer: &mut dyn Write = if error {
            &mut self.err
        } else {
            &mut self.out
        };
        if self.message_tags && !text.is_empty() {
            let tag = if error { "error" } else { "info" };
            let _ = writeln!(writer, "{tag}: {}", output::sanitize_terminal(text));
        } else {
            let _ = writeln!(writer, "{}", output::sanitize_terminal(text));
        }
        let _ = writer.flush();
    }

    fn text(&mut self, data: &[u8]) {
        if self.message_tags {
            if let Ok(text) = std::str::from_utf8(data) {
                write_prefixed_lines(&mut self.out, "data", text);
                let _ = self.out.flush();
                return;
            }
        }
        let _ = self.out.write_all(data);
        let _ = self.out.flush();
    }

    fn error_text(&mut self, data: &[u8]) {
        match std::str::from_utf8(data) {
            Ok(text) => {
                let _ = self.err.write_all(output::sanitize_terminal(text).as_bytes());
            }
            Err(_) => {
                let _ = self.err.write_all(data);
            }
        }
        let _ = self.err.flush();
    }

    fn warning(&mut self, text: &str) {
        if self.message_tags && !text.is_empty() {
            let _ = writeln!(self.err, "warning: {}", output::sanitize_terminal(text));
        } else {
            let _ = writeln!(self.err, "{}", output::sanitize_terminal(text));
        }
        let _ = self.err.flush();
    }

    fn debug(&mut self, text: &str) {
        let _ = writeln!(self.err, "{}", output::sanitize_terminal(text));
        let _ = self.err.flush();
    }

    fn password(&mut self, prompt: &str) -> Result<String, String> {
        match rpassword::prompt_password(prompt) {
            Ok(password) => Ok(password),
            Err(error) => {
                // No terminal (piped stdin): read one line like p4 does.
                use std::io::BufRead;
                let mut line = String::new();
                std::io::stdin()
                    .lock()
                    .read_line(&mut line)
                    .map_err(|_| format!("read password: {error}"))?;
                let value = line.trim_end_matches(['\r', '\n']).to_string();
                if value.is_empty() {
                    Err(format!("read password: {error}"))
                } else {
                    Ok(value)
                }
            }
        }
    }

    fn edit(&mut self, form: &str) -> Result<String, String> {
        if !std::io::stdin().is_terminal() {
            return Err("no terminal to edit the form; give the description with -d".to_string());
        }
        let set = |name| std::env::var(name).ok().filter(|value| !value.trim().is_empty());
        let editor = set("P4EDITOR").or_else(|| set("VISUAL")).or_else(|| set("EDITOR"));
        let usual = if cfg!(windows) { "notepad" } else { "vi" };
        forcecraft_client::ui::edit_in(editor.as_deref().unwrap_or(usual), form)
    }
}

fn main() -> ExitCode {
    #[cfg(unix)]
    unsafe {
        // Restore default SIGPIPE so `fcc ... | head` exits quietly instead of
        // panicking on a broken stdout.
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    ExitCode::from(run_and_report(&argv, &mut out, &mut err))
}

/// Run one command line, reporting any failure on stderr. Keeping the failure
/// path here makes stream routing testable without a real terminal.
fn run_and_report(argv: &[String], out: &mut impl Write, err: &mut impl Write) -> u8 {
    let parsed = parse_args(argv);
    let (opts, command, cmd_args) = match parsed {
        Ok(parts) => parts,
        Err(error) => {
            // Parsing may fail before the options are available. Recover the
            // requested representation from the leading global flags so even
            // this error is a well-formed machine record.
            report_error(detect_output_options(argv), err, &error);
            return 1;
        }
    };
    let output = opts.output;
    match real_main(opts, command, cmd_args, out, err) {
        Ok(code) => code,
        Err(error) => {
            report_error(output, err, &error);
            1
        }
    }
}

/// Best-effort output selection used only when argument parsing itself fails.
fn detect_output_options(argv: &[String]) -> OutputOptions {
    let mut output = OutputOptions::default();
    for arg in argv {
        if arg == "--" || !arg.starts_with('-') {
            break;
        }
        match arg.as_str() {
            "-Mj" | "--json" => output.format = Format::Json,
            "-G" | "--marshalled" => output.format = Format::Marshalled,
            "-ztag" | "-z" | "--tagged" | "--tag" => {
                output.format = Format::Tagged;
                output.tag = true;
            }
            "-s" | "--message-tags" => output.message_tags = true,
            "-I" | "--progress" => output.progress = true,
            other if other.starts_with("-M") && other.ends_with('j') => {
                output.format = Format::Json;
            }
            _ => {}
        }
    }
    output
}

fn report_error(output: OutputOptions, err: &mut impl Write, message: &str) {
    if output.is_machine() {
        let record = Record::error(message);
        let _ = err.write_all(&output::render(output.format, &record));
    } else if output.message_tags {
        let _ = writeln!(err, "error: fcc: {}", output::sanitize_terminal(message));
    } else {
        let _ = writeln!(err, "fcc: {}", output::sanitize_terminal(message));
    }
    let _ = err.flush();
}

fn report_warning(output: OutputOptions, err: &mut impl Write, message: &str) {
    if output.is_machine() {
        let record = Record::warning(message);
        let _ = err.write_all(&output::render(output.format, &record));
    } else if output.message_tags {
        let _ = writeln!(err, "warning: fcc: {}", output::sanitize_terminal(message));
    } else {
        let _ = writeln!(err, "fcc: {}", output::sanitize_terminal(message));
    }
    let _ = err.flush();
}

fn real_main(
    opts: Options,
    command: Option<String>,
    cmd_args: Vec<String>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    if opts.help {
        // The global help flag stands alone; a following word is a command,
        // not a help topic.
        validate_local_output_options(&opts, "help")?;
        print_help(None, out);
        return Ok(0);
    }

    let cwd = match &opts.cwd {
        Some(c) => c.clone(),
        None => std::env::current_dir()
            .map_err(|e| format!("current directory: {e}"))?
            .to_string_lossy()
            .into_owned(),
    };
    let settings = config::load_settings(Path::new(&cwd));

    // A user alias replaces the command word before dispatch and may carry its
    // own arguments. The commands that manage the local stores keep their names
    // so the alias list stays reachable even when a file defines the same word.
    let (command, cmd_args) = match command {
        Some(name) if !is_local_utility(&name) => {
            let table = utils::AliasTable::load(&settings, Path::new(&cwd));
            let requested = name.clone();
            let (name, args) = table.expand(&name, &cmd_args)?;
            if alias_may_change_local_state(&name) {
                return Err(format!(
                    "alias '{requested}' expands to the local utility '{name}'; run '{name}' \
                     directly so an alias cannot change local settings, tickets or trust"
                ));
            }
            (Some(name), args)
        }
        other => (other, cmd_args),
    };

    if command.as_deref() == Some("help") {
        validate_local_output_options(&opts, "help")?;
        let topic = cmd_args.first().map(String::as_str);
        if let Some(topic) = topic {
            if command_func(topic).is_none()
                && !is_help_only_topic(topic)
                && !matches!(
                    topic,
                    "help"
                        | "version"
                        | "trust"
                        | "aliases"
                        | "ignores"
                        | "set"
                        | "tickets"
                        | "remote"
                        | "remotes"
                        | "zip"
                        | "unzip"
                )
            {
                return Err(format!(
                    "no help for '{topic}'; run `fcc help` for the command list"
                ));
            }
        }
        print_help(topic, out);
        return Ok(0);
    }
    if opts.version || command.as_deref() == Some("version") {
        validate_local_output_options(&opts, "version")?;
        write_line(out, &format!("fcc {VERSION}"));
        return Ok(0);
    }

    // Precedence: command line, environment, P4CONFIG/P4ENVIRO, defaults.
    // Both FCC* and P4* spellings are accepted; FCC wins when both are set.
    if let Some(value) = config::resolve("P4LANGUAGE", &settings) {
        validate_language_value("P4LANGUAGE", &value)?;
    }

    let resolved = ResolvedConnection::resolve_cli(
        &settings,
        &ConnectionOverrides {
            port: opts.port_cli.then(|| opts.port.clone()),
            user: opts.user.clone(),
            client: opts.client.clone(),
            host: opts.host.clone(),
            password: opts.password.clone(),
            insecure: opts.insecure,
            ca_file: opts.ca_file.clone(),
            proxy: opts.proxy.clone(),
            ticket_store: opts.ticket_store.clone(),
            charset: opts.charset,
            command_charset: opts.command_charset,
        },
    )?;

    if command.as_deref() == Some("trust") {
        if opts.output.is_machine() {
            return Err("machine output is not supported for trust".to_string());
        }
        if opts.xargs.is_some() {
            return Err("-x is not supported for trust".to_string());
        }
        if opts.batch_size.is_some() {
            return Err("option -b needs an argument file: -x FILE -b N".to_string());
        }
        return cmd_trust(
            &resolved.port,
            &resolved.trust,
            &cmd_args,
            resolved.proxy.as_ref(),
            out,
        );
    }

    if let Some(local) = command.as_deref() {
        if is_local_utility(local) {
            validate_local_output_options(&opts, local)?;
        }
        match local {
            "aliases" => return cmd_aliases(&opts, &settings, &cwd, out, err),
            "ignores" => return cmd_ignores(&opts, &settings, &cwd, out, err),
            "remote" => {
                let mut stdin = std::io::stdin();
                return cmd_remote(&opts, &cwd, &cmd_args, &mut stdin, out);
            }
            "remotes" => return cmd_remotes(&opts, &cwd, &cmd_args, out),
            "zip" => return cmd_zip(&opts, &cwd, &cmd_args, out),
            "unzip" => {
                return cmd_unzip(
                    &opts,
                    &cwd,
                    &resolved.user,
                    &resolved.client,
                    &cmd_args,
                    out,
                )
            }
            "set" => return cmd_set(&opts, &settings, &cwd, &cmd_args, out, err),
            "tickets" => {
                return cmd_tickets(
                    &opts,
                    &resolved.user,
                    &resolved.tickets,
                    resolved.ticket_store,
                    &cmd_args,
                    out,
                    err,
                )
            }
            _ => {}
        }
    }

    let Some(command) = command else {
        print_help(None, out);
        return Ok(2);
    };
    let Some(func) = command_func(&command) else {
        return Err(format!(
            "unknown command '{command}'; run `fcc help` for the command list"
        ));
    };
    validate_output_options(&opts, &command)?;
    validate_command_options(&command, &cmd_args)?;

    // `-x` supplies arguments from a file. Without `-b`, the observed
    // compatibility default groups arguments into batches of 128; an explicit
    // `-b N` still sets the group size.
    let batches: Vec<Vec<String>> = if let Some(file) = &opts.xargs {
        let arguments = read_argument_file(file)?;
        if arguments.is_empty() {
            return Err(format!("argument file '{file}' has no arguments"));
        }
        if cmd_args.iter().any(|arg| arg == "-i")
            || arguments.iter().any(|arg| arg == "-i")
        {
            return Err("-x cannot be combined with a spec read from stdin (-i)".to_string());
        }
        batch_arguments(&arguments, effective_batch_size(&opts))
    } else {
        vec![Vec::new()]
    };

    let needs_spec = is_spec_command(&command) && cmd_args.iter().any(|a| a == "-i");
    let input_spec = if needs_spec {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| format!("read spec from stdin: {e}"))?;
        Some(text)
    } else {
        None
    };

    let proxy = resolved.proxy.clone();
    let ignore_rules = utils::IgnoreRules::load(&settings, Path::new(&cwd));
    let base = resolved.into_session_config(cwd, opts.verbose, ignore_rules)?;

    let mut exit = 0;
    for batch in batches {
        let mut args = cmd_args.clone();
        args.extend(batch);
        let code = run_one(
            &opts,
            &command,
            func,
            &args,
            &base,
            proxy.as_ref(),
            input_spec.clone(),
            out,
            err,
        )?;
        if code != 0 {
            exit = code;
        }
    }
    Ok(exit)
}

/// Help and version write fixed plain text. They do not build output records
/// and do not consume an argument batch, so every output control is refused
/// rather than silently ignored. The local listing commands accept the normal
/// record formats but no argument file.
fn validate_local_output_options(opts: &Options, command: &str) -> Result<(), String> {
    if matches!(command, "help" | "version")
        && (opts.output.is_machine() || opts.output.message_tags)
    {
        return Err(format!(
            "-Mj, -z, -G and -s are not supported for '{command}'; this command always writes \
             plain text"
        ));
    }
    validate_output_options(opts, command)?;
    if opts.xargs.is_some() {
        return Err(format!("-x is not supported for '{command}'"));
    }
    Ok(())
}

fn validate_output_options(opts: &Options, command: &str) -> Result<(), String> {
    let _ = command;
    if opts.output.message_tags && opts.output.is_machine() {
        return Err("-s cannot be combined with -Mj, -G or -z".to_string());
    }
    if opts.batch_size.is_some() && opts.xargs.is_none() {
        return Err("option -b needs an argument file: -x FILE -b N".to_string());
    }
    Ok(())
}

/// One documented per-command option and whether this client honors or refuses
/// it. `value` marks an option that consumes the following argument, so a value
/// that starts with `-` is never mistaken for another option.
struct CommandOptionSpec {
    flag: &'static str,
    value: bool,
    refused: bool,
}

use self::CommandOptionSpec as Opt;

const fn pass(flag: &'static str, value: bool) -> Opt {
    Opt {
        flag,
        value,
        refused: false,
    }
}

const fn refuse(flag: &'static str, value: bool) -> Opt {
    Opt {
        flag,
        value,
        refused: true,
    }
}

const PRINT_OPTIONS: &[Opt] = &[
    pass("-q", false),
    pass("-a", false),
    pass("-o", true),
    pass("-T", true),
    pass("--offset", true),
    pass("--size", true),
    refuse("-A", false),
    refuse("-K", false),
    refuse("-U", false),
    refuse("-m", false),
];

const FSTAT_OPTIONS: &[Opt] = &[
    pass("-T", true),
    pass("-O", true),
    refuse("-F", false),
    refuse("-L", false),
    refuse("-c", false),
    refuse("-e", false),
    refuse("-m", false),
    refuse("-r", false),
];

const SYNC_OPTIONS: &[Opt] = &[
    pass("-f", false),
    pass("-k", false),
    pass("-m", true),
    pass("-n", false),
    pass("-q", false),
    refuse("-p", false),
    refuse("-L", false),
    refuse("-N", false),
    refuse("-E", false),
    refuse("--sync-time", true),
];

const ANNOTATE_OPTIONS: &[Opt] = &[
    pass("-a", false),
    pass("-c", false),
    pass("-i", false),
    pass("-I", false),
    pass("-q", false),
    pass("-t", false),
    pass("-T", false),
    pass("-u", false),
    pass("-d", true),
    pass("--tab", true),
];

const SUBMIT_OPTIONS: &[Opt] = &[
    pass("-c", true),
    pass("-r", false),
    pass("-d", true),
    refuse("-f", false),
    refuse("-e", false),
    refuse("-K", false),
    refuse("-So", false),
    refuse("-Sx", false),
    refuse("--noretransfer", false),
];

const CHANGES_OPTIONS: &[Opt] = &[
    pass("-c", true),
    pass("-E", false),
    pass("-i", false),
    pass("-l", false),
    pass("-m", true),
    pass("-s", true),
    pass("-u", true),
    pass("-L", false),
    pass("-e", true),
    pass("-r", false),
    pass("-t", false),
    pass("--stream", false),
    pass("--nostream", false),
    pass("--ignore-changeview", false),
    pass("--me", false),
    refuse("-f", false),
];

const DESCRIBE_OPTIONS: &[Opt] = &[
    pass("-d", false),
    pass("-ds", false),
    pass("-s", false),
    refuse("-O", true),
    refuse("-S", false),
    refuse("-a", false),
    refuse("-m", false),
];

const TRUST_OPTIONS: &[Opt] = &[
    pass("-y", false),
    pass("--yes", false),
    pass("-l", false),
    pass("--list", false),
    pass("-d", false),
    pass("--delete", false),
    refuse("-i", false),
    refuse("-n", false),
    refuse("-r", false),
    refuse("-f", false),
];

const PASSWD_OPTIONS: &[Opt] = &[refuse("-O", true), refuse("-P", true)];

const RECONCILE_OPTIONS: &[Opt] = &[
    pass("-n", false),
    refuse("-w", false),
    pass("-e", false),
    pass("-d", false),
    refuse("-l", false),
    refuse("-m", false),
    refuse("-k", false),
    pass("-c", true),
    refuse("-t", false),
    refuse("-I", false),
    refuse("-K", false),
    refuse("-M", false),
    pass("-a", false),
    refuse("-f", false),
];

const SHELVE_OPTIONS: &[Opt] = &[
    pass("-c", true),
    pass("-d", false),
    pass("-g", false),
    pass("--global", false),
    pass("-S", true),
    pass("--stream", true),
    refuse("-p", false),
    refuse("-r", false),
    refuse("-s", false),
    refuse("-Af", false),
    refuse("-As", false),
];

const UNSHELVE_OPTIONS: &[Opt] = &[
    pass("-c", true),
    pass("-s", true),
    pass("-S", true),
    pass("--stream", true),
    refuse("-p", false),
    refuse("-r", false),
    refuse("-Af", false),
    refuse("-As", false),
    pass("-f", false),
];

const RESHELVE_OPTIONS: &[Opt] = &[
    pass("-c", true),
    pass("-s", true),
    refuse("-p", false),
];

const STREAM_OPTIONS: &[Opt] = &[
    pass("-o", false),
    pass("-i", false),
    pass("-d", false),
    pass("-t", true),
    pass("-P", true),
    refuse("--obliterate", false),
    refuse("--source-comments", false),
    refuse("-a", false),
    refuse("-c", true),
    refuse("-f", false),
    refuse("-n", false),
    refuse("-q", false),
    refuse("-v", false),
    refuse("-y", false),
];

const DIRS_OPTIONS: &[Opt] = &[refuse("--streamviews", false)];
const FILES_OPTIONS: &[Opt] = &[refuse("--streamviews", false)];
const HAVE_OPTIONS: &[Opt] = &[refuse("--graph-only", false)];

fn command_option_specs(command: &str) -> Option<&'static [Opt]> {
    match command {
        "print" => Some(PRINT_OPTIONS),
        "fstat" => Some(FSTAT_OPTIONS),
        "annotate" | "blame" => Some(ANNOTATE_OPTIONS),
        "sync" | "update" => Some(SYNC_OPTIONS),
        "submit" => Some(SUBMIT_OPTIONS),
        "changes" | "changelists" => Some(CHANGES_OPTIONS),
        "describe" => Some(DESCRIBE_OPTIONS),
        "trust" => Some(TRUST_OPTIONS),
        "passwd" => Some(PASSWD_OPTIONS),
        "reconcile" | "rec" => Some(RECONCILE_OPTIONS),
        "shelve" => Some(SHELVE_OPTIONS),
        "unshelve" => Some(UNSHELVE_OPTIONS),
        "reshelve" => Some(RESHELVE_OPTIONS),
        "stream" => Some(STREAM_OPTIONS),
        "dirs" => Some(DIRS_OPTIONS),
        "files" => Some(FILES_OPTIONS),
        "have" => Some(HAVE_OPTIONS),
        _ => None,
    }
}

/// Match one argument against an option spec. A long value option accepts `=`,
/// and both forms accept a separate value. A short option with an attached
/// value is matched only so validation can refuse it with a precise message;
/// the server parses a value from the next argument.
fn match_option<'a>(specs: &'a [Opt], arg: &str) -> Option<(&'a Opt, bool)> {
    for spec in specs {
        if arg == spec.flag {
            return Some((spec, false));
        }
        if !spec.value {
            continue;
        }
        if spec.flag.starts_with("--") {
            if let Some(rest) = arg.strip_prefix(spec.flag).and_then(|r| r.strip_prefix('=')) {
                if !rest.is_empty() {
                    return Some((spec, true));
                }
            }
        } else if arg.len() > spec.flag.len() && arg.starts_with(spec.flag) {
            return Some((spec, true));
        }
    }
    None
}

/// A refused boolean short option may appear inside a cluster such as `-qA`.
/// Only refused flags take part, so implemented clusters keep working.
fn clustered_refusal(specs: &[Opt], arg: &str) -> Option<&'static str> {
    if !arg.starts_with('-') || arg.starts_with("--") || arg.len() < 2 {
        return None;
    }
    for spec in specs.iter().filter(|spec| spec.refused && !spec.value) {
        if !spec.flag.starts_with('-') || spec.flag.starts_with("--") {
            continue;
        }
        let letter = spec.flag.trim_start_matches('-');
        if letter.len() == 1 && arg[1..].contains(letter) {
            return Some(spec.flag);
        }
    }
    None
}

/// Refuse every documented option this client does not honor before a session
/// is opened. Each sentence names the missing behavior and a supported route.
fn refusal_reason(command: &str, flag: &str) -> String {
    let canonical = canonical_command(command);
    let reason = match (canonical, flag) {
        ("print", "-A") => {
            "the print reply has no field for an alternate revision set; use -a for every \
             revision or name a revision with #rev"
        }
        ("print", "-K") => {
            "print bodies are streamed and the protocol has no keep-a-local-copy action; \
             use -o FILE to write the body"
        }
        ("print", "-U") => {
            "this client writes the stored bytes unchanged and has no line-ending conversion \
             step; remove -U"
        }
        ("print", "-m") => {
            "the print reply cannot switch its multi-file framing; selected files are already \
             concatenated in path order"
        }
        ("fstat", "-F") => {
            "the fstat reply has no filetype filter; request headType with -T and filter the \
             result"
        }
        ("fstat", "-L") => {
            "the fstat reply does not accept a local-path selection field; pass a workspace \
             path as the operand instead"
        }
        ("fstat", "-c") => {
            "the fstat reply has no changelist restriction field; use changes -c and describe \
             the changelist"
        }
        ("fstat", "-e") => {
            "the fstat reply describes the head only; use filelog to read other revisions"
        }
        ("fstat", "-m") => {
            "the server does not accept a result-count limit for fstat; the client cannot \
             enforce one before the reply is complete"
        }
        ("fstat", "-r") => {
            "the fstat reply is ordered by depot path; the protocol has no reverse-order field"
        }
        ("sync", "-p") => {
            "the sync protocol is one ordered request stream; this client has no bounded \
             parallel worker pool and will not start unsynchronized sessions"
        }
        ("sync", "-L") => {
            "the sync request has no local-only selector; name workspace paths or use the \
             workspace view as the operand"
        }
        ("sync", "-N") => {
            "the sync request has no field for suppressing the have-record update; use -n to \
             preview without writing"
        }
        ("sync", "-E") => {
            "the sync request has no field for the alternate comparison this option names; \
             use -f to refresh the named files"
        }
        ("sync", "--sync-time") => {
            "the server records its own sync time; the request has no client-supplied time field"
        }
        ("submit", "-f") => {
            "the submit request has no submit-unchanged selector; the server decides from the \
             open file actions"
        }
        ("submit", "-e") => {
            "this client does not open an editor for the submit description; pass -d TEXT"
        }
        ("submit", "-K") => {
            "the submit protocol releases the submitted files and has no retain-lock field"
        }
        ("submit", "-So") | ("submit", "-Sx") => {
            "the submit request has no per-command submit-option override; the workspace \
             submit options are already fixed for the session"
        }
        ("submit", "--noretransfer") => {
            "the submit protocol has no retransfer-suppression field; the client sends the \
             selected file bodies"
        }
        ("changes", "-f") => {
            "the server has no restricted changelists that it could show; remove -f"
        }
        ("describe", "-O") => {
            "this client has no output-file redirection for describe; redirect standard output"
        }
        ("describe", "-S") => {
            "the describe reply is ordered by depot path and has no sort selector"
        }
        ("describe", "-a") => {
            "the describe reply has no alternate-content selector; use -d for differences"
        }
        ("describe", "-m") => {
            "the describe reply has no affected-file count limit field"
        }
        ("trust", "-i") => {
            "this client learns a fingerprint only from a live TLS handshake; there is no \
             import source. Review the fingerprint and use -y to pin it"
        }
        ("trust", "-n") => {
            "there is no explicit do-not-trust action; leaving out -y never adds a pin"
        }
        ("trust", "-r") => {
            "this client has one removal mode; use -d to remove the pin"
        }
        ("trust", "-f") => {
            "this client does not read a fingerprint from a file; pin the live certificate \
             with -y"
        }
        ("passwd", "-O") => {
            "the server prompts for the new password and the request has no old-password \
             field; passing secrets on the command line is refused"
        }
        ("passwd", "-P") => {
            "the server prompts for the new password; passing it as an argument would expose \
             it in process listings"
        }
        ("reconcile", "-w") => {
            "the reconcile reply has no preview-only-adds mode; use -n to preview every action"
        }
        ("reconcile", "-l") => {
            "the reconcile reply has no local-file listing mode"
        }
        ("reconcile", "-m") => {
            "the reconcile request has no modification-time tolerance field"
        }
        ("reconcile", "-k") => {
            "the reconcile request has no keep-open selector"
        }
        ("reconcile", "-t") => {
            "the reconcile request has no test mode; use -n to preview"
        }
        ("reconcile", "-I") => {
            "the reconcile request has no ignore-case selector"
        }
        ("reconcile", "-K") => {
            "the reconcile request has no keep-local selector"
        }
        ("reconcile", "-M") => {
            "the reconcile request has no mod-time comparison selector"
        }
        ("reconcile", "-f") => {
            "the reconcile request has no force mode; use -n to review the proposed actions"
        }
        ("shelve", "-p") => {
            "the shelve request has no separate promote mode; -c selects the changelist and \
             -g promotes an existing shelf globally"
        }
        ("shelve", "-r") => {
            "the shelve request has no replace mode; shelving the same changelist replaces its \
             shelf contents"
        }
        ("shelve", "-s") => {
            "the shelve request has no single-file replacement mode; name the files as operands"
        }
        ("shelve", "-Af") => {
            "the shelve request has no archive-force mode"
        }
        ("shelve", "-As") => {
            "the shelve request has no archive-submit mode"
        }
        ("unshelve", "-p") => {
            "the unshelve request has no preview mode; the shelf content is copied into the \
             workspace"
        }
        ("unshelve", "-r") => {
            "the unshelve request has no replace-shelf mode"
        }
        ("unshelve", "-Af") => {
            "the unshelve request has no archive-force mode"
        }
        ("unshelve", "-As") => {
            "the unshelve request has no archive-submit mode"
        }
        ("reshelve", "-p") => {
            "the reshelve request has no preview mode; -s names the source and -c the target"
        }
        ("stream", "--obliterate") => {
            "this client has no purge protocol and will not remove stream history; -d deletes a \
             stream through the normal permission and child checks"
        }
        ("stream", "--source-comments") => {
            "the stream specification has no source-comment import field"
        }
        ("stream", "-a") => {
            "the stream reply has no all-streams mode; use streams to list stream names"
        }
        ("stream", "-c") => {
            "the stream specification has no change field"
        }
        ("stream", "-f") => {
            "the stream request has no force mode"
        }
        ("stream", "-n") => {
            "the stream reply has no preview mode; omit -d to read the specification"
        }
        ("stream", "-q") => {
            "the stream reply has no quiet mode"
        }
        ("stream", "-v") => {
            "the stream reply has no per-command verbose mode; use the global -v"
        }
        ("stream", "-y") => {
            "the stream request has no automatic-confirmation mode; deletion follows the \
             existing permission rules"
        }
        ("dirs", "--streamviews") => {
            "the dirs reply returns depot directories only and has no stream-view row type"
        }
        ("files", "--streamviews") => {
            "the files reply returns depot files only and has no stream-view row type"
        }
        ("have", "--graph-only") => {
            "the have reply has no graph-only content field; use graph for graph history"
        }
        _ => "the request has no field for this option",
    };
    format!("{command} {flag} is not supported: {reason} (#514)")
}

/// Inline short values this client and its server understand in place.
fn short_inline_value_supported(command: &str, flag: &str) -> bool {
    matches!(
        (command, flag),
        ("fstat", "-O")
            | ("annotate" | "blame", "-d")
            | ("changes" | "changelists", "-c" | "-e" | "-m" | "-s" | "-u")
            | ("sync" | "update", "-m")
    )
}

fn validate_command_options(command: &str, args: &[String]) -> Result<(), String> {
    let Some(specs) = command_option_specs(command) else {
        return Ok(());
    };
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            break;
        }
        if let Some((spec, inline)) = match_option(specs, arg) {
            if spec.refused {
                return Err(refusal_reason(command, spec.flag));
            }
            // The server parses a value option from the next argument. An
            // attached short value such as `-c5` would be forwarded as one
            // unknown token, so refuse it here instead of dropping the value.
            // `fstat -O...` is the documented exception: its letters are a
            // field selector that the server reads in place.
            if spec.value
                && inline
                && !spec.flag.starts_with("--")
                && !short_inline_value_supported(command, spec.flag)
            {
                return Err(format!(
                    "option {} takes a separate value: write {} VALUE instead of {arg}",
                    spec.flag, spec.flag
                ));
            }
            if spec.value && !inline {
                index += 1;
            }
            index += 1;
            continue;
        }
        if let Some(flag) = clustered_refusal(specs, arg) {
            return Err(refusal_reason(command, flag));
        }
        index += 1;
    }
    Ok(())
}

fn read_argument_file(path: &str) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("read argument file '{path}': {error}"))?;
    let arguments: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    Ok(arguments)
}

fn batch_arguments(arguments: &[String], size: usize) -> Vec<Vec<String>> {
    arguments.chunks(size).map(|chunk| chunk.to_vec()).collect()
}

/// One explicit `-b N` overrides the observed default. Keeping the choice in
/// one helper makes the batching rule testable without a server connection.
fn effective_batch_size(opts: &Options) -> usize {
    opts.batch_size.unwrap_or(DEFAULT_BATCH_SIZE)
}

/// Print a Message of the Day read. The server payload has no trailing
/// newline; the terminal form adds one so the next shell prompt starts on its
/// own line. Machine and `-s` forms keep the normal payload record.
fn write_motd(out: &mut impl Write, output: OutputOptions, data: &str) {
    if output.is_machine() || output.message_tags {
        write_outcome(out, output, "user-motd", data);
    } else {
        let _ = writeln!(out, "{}", output::sanitize_terminal(data.trim_end_matches('\n')));
        let _ = out.flush();
    }
}

/// Write a specification or raw payload after the session ends. Machine
/// formats wrap the payload in one record; the default path is unchanged.
fn write_outcome(
    out: &mut impl Write,
    output: OutputOptions,
    func: &str,
    data: &str,
) {
    if output.is_machine() && !output.legacy {
        let bytes = match output.format {
            Format::Json => {
                if emits_spec(func) {
                    output::reference_json_info(data, 0)
                } else {
                    output::reference_json_data(data.as_bytes())
                }
            }
            Format::Marshalled => {
                if emits_spec(func) && !output.tag {
                    output::reference_marshal_info(data, 0)
                } else {
                    output::reference_marshal_text(data.as_bytes())
                }
            }
            _ => {
                write_output(out, func, data);
                Vec::new()
            }
        };
        if !bytes.is_empty() {
            let _ = out.write_all(&bytes);
        }
        let _ = out.flush();
    } else if output.is_machine() {
        let record = if emits_spec(func) {
            Record::spec(data)
        } else {
            Record::data(data.as_bytes())
        };
        let _ = out.write_all(&output::render(output.format, &record));
        let _ = out.flush();
    } else if output.message_tags {
        let tag = if emits_spec(func) { "spec" } else { "data" };
        write_prefixed_lines(out, tag, data);
        let _ = out.flush();
    } else {
        // A specification form ends with one blank line. Raw
        // `client-OutputData` (graph cat-file content) is file content and
        // keeps its exact bytes.
        write_output(out, func, data);
    }
}

#[allow(clippy::too_many_arguments)]
fn run_one(
    opts: &Options,
    command: &str,
    func: &str,
    cmd_args: &[String],
    base: &Config,
    proxy: Option<&ProxyConfig>,
    input_spec: Option<String>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    // `move`/`rename` are the only commands where the CLI also has to change
    // the workspace after the server accepts the command. Parse first so bad
    // arguments fail before a connection is opened.
    let move_command = if matches!(command, "move" | "rename") {
        Some(parse_move_command(cmd_args)?)
    } else {
        None
    };
    // A move the disk cannot follow is refused before the server records it.
    let on_disk = match &move_command {
        Some(mv) if !mv.preview && !mv.keep_local => {
            let place = |path: &str| match path.starts_with("//") {
                true => workspace::mapped(base, path, proxy),
                false => Ok(session_local_path(&base.cwd, path)),
            };
            let paths = place(&mv.from).and_then(|from| {
                let to = place(&mv.to)?;
                workspace::check_move(&from, &to, mv.force)?;
                Ok((from, to))
            });
            Some(paths.map_err(|error| {
                let error = error.trim_end_matches('.');
                format!("{error}. Nothing was moved; -f replaces a file, -k leaves the disk alone")
            })?)
        }
        _ => None,
    };
    // Send the operands plus the move options the server needs. Option values
    // such as a changelist number or filetype are never mistaken for paths.
    let mut server_args: Vec<String> = match &move_command {
        Some(mv) => {
            let mut args = Vec::new();
            if mv.preview {
                args.push("-n".to_string());
            }
            if mv.force {
                args.push("-f".to_string());
            }
            if mv.keep_local {
                args.push("-k".to_string());
            }
            if mv.strict {
                args.push("-r".to_string());
            }
            if let Some(change) = &mv.change {
                args.push("-c".to_string());
                args.push(change.clone());
            }
            if let Some(filetype) = &mv.filetype {
                args.push("-t".to_string());
                args.push(filetype.clone());
            }
            args.push(mv.from.clone());
            args.push(mv.to.clone());
            args
        }
        None => cmd_args.to_vec(),
    };
    normalize_filetype_arguments(command, &mut server_args);

    // `print -o <file>` and the byte window are client-side controls. Keep the
    // operand list the server understands, and remember the destination and
    // range for the transfer.
    let (print_output, print_range) = if command == "print" {
        let (args, output, range) = parse_print_output(&server_args)?;
        server_args = args;
        (
            output.map(|path| session_local_path(&base.cwd, &path)),
            range,
        )
    } else {
        (None, None)
    };

    // An explicit add still has to respect the workspace ignore files. Skip the
    // ignored operands before connecting, and stay silent when nothing else was
    // asked for rather than opening a session with no path.
    if command == "add" {
        let filtered = filter_add_arguments(&server_args, &base.ignore_rules, opts.output, err);
        if !filtered.skipped.is_empty() && !filtered.kept_path {
            return Ok(0);
        }
        server_args = filtered.args;
    }

    if command == "repo" {
        if let Some(error) = repo_validation_error(&server_args, input_spec.as_deref()) {
            return Err(error);
        }
    }
    if command == "init" {
        let repo = parse_init_args(&server_args)?;
        server_args = vec!["init".to_string(), "-n".to_string(), repo];
    }
    if command == "clone" {
        return run_clone(opts, base, &server_args, proxy, out, err);
    }
    if command == "fetch" {
        return run_fetch(opts, base, &server_args, proxy, out, err);
    }
    if command == "push"
        && dvcs_client::find_local_root(Path::new(&base.cwd)).is_some()
    {
        return run_push(opts, base, &server_args, proxy, out, err);
    }

    let mut cfg = base.clone();
    cfg.input_spec = input_spec;
    cfg.print_output = print_output;
    cfg.print_range = print_range;

    let outcome = {
        let mut ui = CliUi::new(&mut *out, &mut *err, opts.output.message_tags);
        let mut retries_used = 0;
        let session = loop {
            match Session::open_with_proxy_output(&cfg, &mut ui, proxy, opts.output) {
                Ok(session) => break session,
                Err(error) => {
                    if retry_action(retries_used, opts.retries, &error) == RetryAction::Stop {
                        return Err(error);
                    }
                    retries_used += 1;
                    ui.warning(&format!(
                        "connection attempt did not complete ({error}); retrying \
                         ({retries_used}/{})",
                        opts.retries
                    ));
                }
            }
        };
        let reach = config::workspace_above(Path::new(&cfg.cwd), &cfg.client, &cfg.addr);
        let result = session.with_reach(reach).run(func, &server_args);
        match result {
            Ok(outcome) => outcome,
            Err(error) => return Err(command_timeout_error(error)),
        }
    };
    // A read of an unset MOTD returns an empty payload; only the read path
    // supplies the sentence, so `-i` and `-d` keep their server message only.
    let motd_read = command == "motd"
        && !cmd_args.iter().any(|arg| arg == "-i" || arg == "-d");
    if motd_read {
        match outcome.spec.as_deref() {
            Some(data) if !data.is_empty() => write_motd(out, opts.output, data),
            _ if !outcome.error => write_motd(out, opts.output, MOTD_EMPTY_NOTE),
            _ => {}
        }
    } else if let Some(data) = outcome.spec.as_deref() {
        write_outcome(out, opts.output, func, data);
    }
    let mut exit = if outcome.error { 1 } else { 0 };
    if let (Some(mv), Some((from, to))) = (&move_command, &on_disk) {
        // The server has created the move records. Mirror the reference CLI by
        // renaming the workspace file, except for previews, `-k` (server-side
        // rename only) and server errors.
        if !outcome.error {
            if let Err(error) = workspace::move_file(from, to, mv.force) {
                report_error(
                    opts.output,
                    err,
                    &format!(
                        "the depot move succeeded, but the workspace file was not moved: {error}"
                    ),
                );
                report_error(
                    opts.output,
                    err,
                    "the move remains pending on the server and was not rolled back; move the \
                     file manually or revert the move before submitting.",
                );
                exit = 1;
            }
        }
    }
    Ok(exit)
}

fn parse_init_args(args: &[String]) -> Result<String, String> {
    let mut repo: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "-n" {
            index += 1;
            let Some(value) = args.get(index) else {
                return Err("init -n needs a repository name".to_string());
            };
            if repo.replace(value.clone()).is_some() {
                return Err("init accepts one repository name".to_string());
            }
        } else if arg.starts_with('-') {
            return Err(format!("init: unsupported option '{arg}'"));
        } else if repo.replace(arg.clone()).is_some() {
            return Err("init accepts one repository name".to_string());
        }
        index += 1;
    }
    let repo = repo.ok_or_else(|| {
        "init requires a repository name (for example //depot/repo/name)".to_string()
    })?;
    validate_repo_name(&repo)?;
    Ok(repo)
}

fn parse_clone_args(args: &[String]) -> Result<(String, Option<String>), String> {
    let mut source: Option<String> = None;
    let mut target: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "-n" {
            index += 1;
            let Some(value) = args.get(index) else {
                return Err("clone -n needs a repository name".to_string());
            };
            if source.replace(value.clone()).is_some() {
                return Err("clone accepts one source".to_string());
            }
        } else if arg.starts_with('-') {
            return Err(format!("clone: unsupported option '{arg}'"));
        } else if source.is_none() {
            source = Some(arg.clone());
        } else if target.replace(arg.clone()).is_some() {
            return Err("clone accepts at most one target directory".to_string());
        }
        index += 1;
    }
    let source = source.ok_or_else(|| {
        "clone requires a repository source (for example //depot/repo/name)".to_string()
    })?;
    if source.starts_with("//") {
        validate_repo_name(&source)?;
    } else if !valid_remote_name(&source) {
        return Err(format!(
            "invalid repository source '{source}'; use a // repository path or remote name"
        ));
    }
    Ok((source, target))
}

fn config_with_address(base: &Config, address: &str) -> Result<Config, String> {
    let mut cfg = base.clone();
    if !address.is_empty() {
        cfg.addr = ServerAddr::parse(address)?;
    }
    Ok(cfg)
}

fn write_local_remote(root: &Path, record: &RemoteRecord) -> Result<(), String> {
    let dir = dvcs_client::remotes_dir(root);
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("create remote store {}: {error}", dir.display()))?;
    let path = dir.join(&record.name);
    std::fs::write(&path, remote_record_text(record))
        .map_err(|error| format!("write remote '{}': {error}", record.name))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn check_clone_target(target: &Path) -> Result<(), String> {
    if target.exists() {
        if !target.is_dir() {
            return Err(format!("clone target '{}' is not a directory", target.display()));
        }
        let mut entries = std::fs::read_dir(target)
            .map_err(|error| format!("read clone target {}: {error}", target.display()))?;
        if entries.next().is_some() {
            return Err(format!("clone target '{}' is not empty", target.display()));
        }
    }
    Ok(())
}

fn remove_clone_target(target: &Path, existed: bool) {
    if existed {
        if let Ok(entries) = std::fs::read_dir(target) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let _ = std::fs::remove_dir_all(path);
                } else {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    } else {
        let _ = std::fs::remove_dir_all(target);
    }
}

fn run_clone(
    opts: &Options,
    base: &Config,
    args: &[String],
    proxy: Option<&ProxyConfig>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    let (source_arg, target_arg) = parse_clone_args(args)?;
    let (source, address, preferred_branch) = if source_arg.starts_with("//") {
        (source_arg, base.addr.key(), None)
    } else {
        let record = lookup_remote(&base.cwd, &source_arg)?
            .ok_or_else(|| remote_undefined_message(&base.cwd, &source_arg))?;
        (record.repo, record.address, record.branch)
    };
    let target = match target_arg {
        Some(path) => session_local_path(&base.cwd, &path),
        None => {
            let name = source
                .trim_start_matches("//")
                .rsplit('/')
                .next()
                .unwrap_or("repository");
            session_local_path(&base.cwd, name)
        }
    };
    check_clone_target(&target)?;
    let target_existed = target.exists();

    let cfg = config_with_address(base, &address)?;
    let mut ui = CliUi::new(&mut *out, &mut *err, opts.output.message_tags);
    let session = Session::open_with_proxy_output(&cfg, &mut ui, proxy, opts.output)?;
    let outcome = session
        .run(
            "user-graph",
            &[
                "fetch".to_string(),
                "-n".to_string(),
                source.clone(),
            ],
        )
        .map_err(command_timeout_error)?;
    if outcome.error {
        return Ok(1);
    }
    let Some(package) = outcome.dvcs else {
        return Err("server returned no repository package".to_string());
    };
    let config = match dvcs_client::install_clone(
        &target,
        &package,
        &source,
        &address,
        &base.user,
        &base.client,
        preferred_branch.as_deref(),
    ) {
        Ok(config) => config,
        Err(error) => return Err(error),
    };
    let origin = RemoteRecord {
        name: "origin".to_string(),
        address: address.clone(),
        repo: source.clone(),
        branch: config.default_branch.clone(),
    };
    if let Err(error) = write_local_remote(&target, &origin) {
        remove_clone_target(&target, target_existed);
        return Err(error);
    }
    let spec = dvcs_client::client_spec_text(&base.client, &base.user, &source, &target);
    let mut cfg_spec = config_with_address(base, &address)?;
    cfg_spec.input_spec = Some(spec);
    let mut ui_spec = CliUi::new(&mut *out, &mut *err, opts.output.message_tags);
    let spec_session = Session::open_with_proxy_output(&cfg_spec, &mut ui_spec, proxy, opts.output)?;
    let spec_outcome = spec_session
        .run("user-client", &["-i".to_string()])
        .map_err(command_timeout_error)?;
    if spec_outcome.error {
        remove_clone_target(&target, target_existed);
        return Ok(1);
    }
    let branch = config
        .default_branch
        .as_deref()
        .map(|name| name.trim_start_matches("refs/heads/"))
        .unwrap_or("empty");
    write_line(
        out,
        &format!(
            "Cloned {} into {} (branch {}, client {}).",
            config.repo,
            target.display(),
            branch,
            base.client
        ),
    );
    Ok(0)
}

fn parse_zip_args(args: &[String]) -> Result<String, String> {
    let mut archive: Option<String> = None;
    for arg in args {
        if arg.starts_with('-') {
            return Err(format!("zip: unsupported option '{arg}'"));
        }
        if archive.replace(arg.clone()).is_some() {
            return Err("zip accepts one archive path".to_string());
        }
    }
    archive.ok_or_else(|| "zip requires an archive path".to_string())
}

fn parse_unzip_args(args: &[String]) -> Result<(String, Option<String>), String> {
    let mut archive: Option<String> = None;
    let mut target: Option<String> = None;
    for arg in args {
        if arg.starts_with('-') {
            return Err(format!("unzip: unsupported option '{arg}'"));
        }
        if archive.is_none() {
            archive = Some(arg.clone());
        } else if target.replace(arg.clone()).is_some() {
            return Err("unzip accepts an archive and at most one target directory".to_string());
        }
    }
    let archive = archive.ok_or_else(|| "unzip requires an archive path".to_string())?;
    Ok((archive, target))
}

fn cmd_zip(
    opts: &Options,
    cwd: &str,
    args: &[String],
    out: &mut impl Write,
) -> Result<u8, String> {
    let archive_arg = parse_zip_args(args)?;
    let root = dvcs_client::find_local_root(Path::new(cwd)).ok_or_else(|| {
        "zip must run inside a cloned working copy; run clone first".to_string()
    })?;
    let config = dvcs_client::load_local(&root)?;
    let package = dvcs_client::build_push_package(&root, &config.repo)?;
    let parsed = forcecraft_client::dvcs::parse_package(&package)?;
    let archive = session_local_path(cwd, &archive_arg);
    if archive.exists() {
        return Err(format!(
            "archive '{}' already exists; remove it first",
            archive.display()
        ));
    }
    if let Some(parent) = archive.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {}: {error}", parent.display()))?;
        }
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&archive)
        .map_err(|error| format!("create archive '{}': {error}", archive.display()))?;
    file.write_all(&package)
        .map_err(|error| format!("write archive '{}': {error}", archive.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&archive, std::fs::Permissions::from_mode(0o600));
    }
    write_utility_line(
        opts,
        out,
        &format!(
            "Wrote repository package {} ({}, {} ref(s), {} object(s), {} bytes).",
            archive.display(),
            parsed.manifest.repo,
            parsed.manifest.refs.len(),
            parsed.manifest.object_count,
            parsed.manifest.pack_bytes
        ),
    );
    Ok(0)
}

fn cmd_unzip(
    opts: &Options,
    cwd: &str,
    user: &str,
    client: &str,
    args: &[String],
    out: &mut impl Write,
) -> Result<u8, String> {
    let (archive_arg, target_arg) = parse_unzip_args(args)?;
    let archive = session_local_path(cwd, &archive_arg);
    let metadata = std::fs::metadata(&archive)
        .map_err(|error| format!("read archive '{}': {error}", archive.display()))?;
    if !metadata.is_file() {
        return Err(format!("archive '{}' is not a file", archive.display()));
    }
    let limit = (forcecraft_client::dvcs::MAX_PACKAGE_BYTES
        + forcecraft_client::dvcs::MAX_MANIFEST_BYTES) as u64;
    if metadata.len() > limit {
        return Err(format!(
            "archive '{}' is {} bytes; the package limit is {limit} bytes",
            archive.display(),
            metadata.len()
        ));
    }
    let bytes = std::fs::read(&archive)
        .map_err(|error| format!("read archive '{}': {error}", archive.display()))?;
    let (manifest, _) = dvcs_client::verify_package(&bytes)?;
    let target = match target_arg {
        Some(path) => session_local_path(cwd, &path),
        None => {
            let name = manifest
                .repo
                .trim_start_matches("//")
                .rsplit('/')
                .next()
                .unwrap_or("repository");
            session_local_path(cwd, name)
        }
    };
    let occupied = target.exists()
        && target
            .read_dir()
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(true);
    if target.exists() && !target.is_dir() {
        return Err(format!("unzip target '{}' is not a directory", target.display()));
    }
    if occupied {
        if !dvcs_client::config_path(&target).is_file() {
            return Err(format!(
                "unzip target '{}' is not empty and is not a cloned working copy; nothing was changed",
                target.display()
            ));
        }
        let summary = dvcs_client::import_into_existing(&target, &bytes)?;
        for change in &summary.remote_updated {
            let old = change.old.as_deref().unwrap_or("(new)");
            write_utility_line(
                opts,
                out,
                &format!("Updated {} {} -> {}.", change.name, old, change.new),
            );
        }
        for change in &summary.local_updated {
            let old = change.old.as_deref().unwrap_or("(new)");
            write_utility_line(
                opts,
                out,
                &format!("Fast-forwarded {} {} -> {}.", change.name, old, change.new),
            );
        }
        for change in &summary.tags_created {
            write_utility_line(opts, out, &format!("Created {} at {}.", change.name, change.new));
        }
        write_utility_line(
            opts,
            out,
            &format!(
                "Imported {} into {}: {} updated, {} unchanged.",
                manifest.repo,
                target.display(),
                summary.remote_updated.len() + summary.tags_created.len(),
                summary.unchanged
            ),
        );
        return Ok(0);
    }
    let config = dvcs_client::install_clone(
        &target,
        &bytes,
        &manifest.repo,
        "",
        user,
        client,
        None,
    )?;
    let branch = config
        .default_branch
        .as_deref()
        .map(|name| name.trim_start_matches("refs/heads/"))
        .unwrap_or("empty");
    write_utility_line(
        opts,
        out,
        &format!(
            "Imported {} into {} (branch {}, client {}).",
            config.repo,
            target.display(),
            branch,
            client
        ),
    );
    Ok(0)
}

fn parse_fetch_args(args: &[String]) -> Result<Option<String>, String> {
    let mut source: Option<String> = None;
    for arg in args {
        if arg.starts_with('-') {
            return Err(format!("fetch: unsupported option '{arg}'"));
        }
        if source.replace(arg.clone()).is_some() {
            return Err("fetch accepts at most one repository or remote".to_string());
        }
    }
    if let Some(name) = &source {
        if name.starts_with("//") {
            validate_repo_name(name)?;
        } else if !valid_remote_name(name) {
            return Err(format!(
                "invalid fetch source '{name}'; use a // repository path or remote name"
            ));
        }
    }
    Ok(source)
}

fn parse_push_args(args: &[String]) -> Result<Option<String>, String> {
    let mut target: Option<String> = None;
    for arg in args {
        if arg.starts_with('-') {
            return Err(format!(
                "push: unsupported option '{arg}'; forced updates and deletes are not supported"
            ));
        }
        if target.replace(arg.clone()).is_some() {
            return Err("push accepts at most one target repository or remote".to_string());
        }
    }
    if let Some(name) = &target {
        if name.starts_with("//") {
            validate_repo_name(name)?;
        } else if !valid_remote_name(name) {
            return Err(format!(
                "invalid push target '{name}'; use a // repository path or remote name"
            ));
        }
    }
    Ok(target)
}

fn run_fetch(
    opts: &Options,
    base: &Config,
    args: &[String],
    proxy: Option<&ProxyConfig>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    let requested = parse_fetch_args(args)?;
    let root = dvcs_client::find_local_root(Path::new(&base.cwd)).ok_or_else(|| {
        "fetch must run inside a cloned working copy; run clone first".to_string()
    })?;
    let config = dvcs_client::load_local(&root)?;
    let (source, address) = match requested {
        Some(name) if name.starts_with("//") => (name, base.addr.key()),
        Some(name) => {
            let record = lookup_remote(&base.cwd, &name)?
                .ok_or_else(|| remote_undefined_message(&base.cwd, &name))?;
            (record.repo, record.address)
        }
        None => {
            if opts.port_cli {
                (config.repo.clone(), base.addr.key())
            } else if let Some(record) = lookup_remote(&base.cwd, "origin")? {
                (record.repo, record.address)
            } else {
                (
                    config.repo.clone(),
                    if config.address.is_empty() {
                        base.addr.key()
                    } else {
                        config.address.clone()
                    },
                )
            }
        }
    };
    validate_repo_name(&source)?;
    let cfg = config_with_address(base, &address)?;
    let mut ui = CliUi::new(&mut *out, &mut *err, opts.output.message_tags);
    let session = Session::open_with_proxy_output(&cfg, &mut ui, proxy, opts.output)?;
    let outcome = session
        .run(
            "user-graph",
            &[
                "fetch".to_string(),
                "-n".to_string(),
                source.clone(),
            ],
        )
        .map_err(command_timeout_error)?;
    if outcome.error {
        return Ok(1);
    }
    let Some(package) = outcome.dvcs else {
        return Err("server returned no repository package".to_string());
    };
    let summary = dvcs_client::update_fetch(&root, &package, &source)?;
    for change in &summary.remote_updated {
        let old = change.old.as_deref().unwrap_or("(new)");
        write_line(
            out,
            &format!("Updated {} {} -> {}.", change.name, old, change.new),
        );
    }
    for change in &summary.local_updated {
        let old = change.old.as_deref().unwrap_or("(new)");
        write_line(
            out,
            &format!("Fast-forwarded {} {} -> {}.", change.name, old, change.new),
        );
    }
    for change in &summary.tags_created {
        write_line(out, &format!("Created {} at {}.", change.name, change.new));
    }
    for note in &summary.local_kept {
        report_warning(
            opts.output,
            err,
            &format!("local branch {note} was left unchanged"),
        );
    }
    for note in &summary.divergent {
        report_warning(
            opts.output,
            err,
            &format!("divergent ref {note} was left unchanged; merge explicitly"),
        );
    }
    write_line(
        out,
        &format!(
            "Fetched {} into {}: {} updated, {} unchanged.",
            source,
            root.display(),
            summary.remote_updated.len() + summary.tags_created.len(),
            summary.unchanged
        ),
    );
    Ok(if summary.divergent.is_empty() { 0 } else { 1 })
}

fn run_push(
    opts: &Options,
    base: &Config,
    args: &[String],
    proxy: Option<&ProxyConfig>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    let requested = parse_push_args(args)?;
    let root = dvcs_client::find_local_root(Path::new(&base.cwd)).ok_or_else(|| {
        "push must run inside a cloned working copy to push repository refs".to_string()
    })?;
    let config = dvcs_client::load_local(&root)?;
    let (target, address) = match requested {
        Some(name) if name.starts_with("//") => (name, base.addr.key()),
        Some(name) => {
            let record = lookup_remote(&base.cwd, &name)?
                .ok_or_else(|| remote_undefined_message(&base.cwd, &name))?;
            (record.repo, record.address)
        }
        None => {
            if opts.port_cli {
                (config.repo.clone(), base.addr.key())
            } else if let Some(record) = lookup_remote(&base.cwd, "origin")? {
                (record.repo, record.address)
            } else {
                (
                    config.repo.clone(),
                    if config.address.is_empty() {
                        base.addr.key()
                    } else {
                        config.address.clone()
                    },
                )
            }
        }
    };
    validate_repo_name(&target)?;
    let package = dvcs_client::build_push_package(&root, &target)?;
    let cfg = config_with_address(base, &address)?;
    let mut ui = CliUi::new(&mut *out, &mut *err, opts.output.message_tags);
    let session = Session::open_with_proxy_output(&cfg, &mut ui, proxy, opts.output)?;
    let outcome = session
        .with_dvcs_upload(package)
        .run(
            "user-graph",
            &[
                "push".to_string(),
                "-n".to_string(),
                target.clone(),
            ],
        )
        .map_err(command_timeout_error)?;
    Ok(if outcome.error { 1 } else { 0 })
}

#[derive(Debug, Default)]
struct Options {
    port: String,
    port_cli: bool,
    user: Option<String>,
    client: Option<String>,
    cwd: Option<String>,
    /// `-H HOST`: client host name reported at greeting and in command frames.
    host: Option<String>,
    password: Option<String>,
    insecure: bool,
    ca_file: Option<String>,
    proxy: Option<String>,
    ticket_store: Option<String>,
    verbose: bool,
    help: bool,
    version: bool,
    output: OutputOptions,
    /// `-x FILE`: command arguments come from this file instead of the line.
    xargs: Option<String>,
    /// `-b N`: arguments per command invocation when `-x` is used.
    batch_size: Option<usize>,
    /// `-r N`: extra attempts for a connection that times out before the
    /// command is sent. Zero keeps the single-attempt default.
    retries: usize,
    /// `-C NAME`: connection text-body character set.
    charset: Option<Charset>,
    /// `-Q NAME`: command-charset option; selects the same connection marker.
    command_charset: Option<Charset>,
}

fn parse_args(argv: &[String]) -> Result<(Options, Option<String>, Vec<String>), String> {
    let mut opts = Options {
        port: config::env_p4("P4PORT")
            .unwrap_or_else(|| connection::DEFAULT_PORT.to_string()),
        ..Options::default()
    };
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            i += 1;
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            match name {
                "port" => {
                    opts.port = option_value(argv, &mut i, "--port", inline)?;
                    opts.port_cli = true;
                }
                "user" => opts.user = Some(option_value(argv, &mut i, "--user", inline)?),
                "client" => opts.client = Some(option_value(argv, &mut i, "--client", inline)?),
                "cwd" => opts.cwd = Some(option_value(argv, &mut i, "--cwd", inline)?),
                "charset" => {
                    let value = option_value(argv, &mut i, "--charset", inline)?;
                    opts.charset = Some(validate_charset_value("--charset", &value)?);
                }
                "command-charset" => {
                    let value =
                        option_value(argv, &mut i, "--command-charset", inline)?;
                    opts.command_charset =
                        Some(validate_charset_value("--command-charset", &value)?);
                }
                "host" => {
                    let value = option_value(argv, &mut i, "--host", inline)?;
                    validate_host_value("--host", &value)?;
                    opts.host = Some(value);
                }
                "retries" => {
                    let value = option_value(argv, &mut i, "--retries", inline)?;
                    opts.retries = parse_retry_count(&value, "--retries")?;
                }
                "language" => {
                    let value = option_value(argv, &mut i, "--language", inline)?;
                    validate_language_value("--language", &value)?;
                }
                "script" => {
                    require_no_value("--script", &inline)?;
                    return Err(unsupported_script());
                }
                "password" => {
                    opts.password = Some(option_value(argv, &mut i, "--password", inline)?)
                }
                "insecure" => {
                    require_no_value("--insecure", &inline)?;
                    opts.insecure = true;
                }
                "ca-file" => {
                    opts.ca_file = Some(option_value(argv, &mut i, "--ca-file", inline)?)
                }
                "proxy" => {
                    opts.proxy = Some(option_value(argv, &mut i, "--proxy", inline)?)
                }
                "ticket-store" => {
                    opts.ticket_store = Some(option_value(argv, &mut i, "--ticket-store", inline)?)
                }
                "verbose" => {
                    require_no_value("--verbose", &inline)?;
                    opts.verbose = true;
                }
                "json" => {
                    require_no_value("--json", &inline)?;
                    apply_json_output(&mut opts);
                }
                "marshalled" => {
                    require_no_value("--marshalled", &inline)?;
                    apply_marshalled_output(&mut opts, true);
                }
                "tagged" | "tag" => {
                    require_no_value("--tagged", &inline)?;
                    apply_tagged_output(&mut opts);
                }
                "message-tags" => {
                    require_no_value("--message-tags", &inline)?;
                    opts.output.message_tags = true;
                }
                "progress" => {
                    require_no_value("--progress", &inline)?;
                    opts.output.progress = true;
                }
                "xargs" | "args-file" => {
                    opts.xargs = Some(option_value(argv, &mut i, "--xargs", inline)?);
                }
                "batch-size" => {
                    let value = option_value(argv, &mut i, "--batch-size", inline)?;
                    opts.batch_size = Some(parse_batch_size(&value, "--batch-size")?);
                }
                "help" => {
                    require_no_value("--help", &inline)?;
                    opts.help = true;
                }
                "version" => {
                    require_no_value("--version", &inline)?;
                    opts.version = true;
                }
                _ => {
                    return Err(unknown_global_option(arg));
                }
            }
            i += 1;
            continue;
        }
        if arg.starts_with('-') && arg.len() > 1 {
            // Short options may be clustered, and a value-taking option takes
            // the rest of the cluster or the next argument: -vp1666 is the
            // same as -v -p 1666.
            let chars: Vec<char> = arg[1..].chars().collect();
            let mut j = 0;
            while j < chars.len() {
                match chars[j] {
                    'p' | 'u' | 'c' | 'd' | 'H' | 'r' | 'L' | 'P' | 'x' | 'b' | 'C' | 'Q' => {
                        let rest: String = chars[j + 1..].iter().collect();
                        let inline = if rest.is_empty() { None } else { Some(rest) };
                        let flag = format!("-{}", chars[j]);
                        let value = option_value(argv, &mut i, &flag, inline)?;
                        match chars[j] {
                            'p' => {
                                opts.port = value;
                                opts.port_cli = true;
                            }
                            'u' => opts.user = Some(value),
                            'c' => opts.client = Some(value),
                            'd' => opts.cwd = Some(value),
                            'H' => {
                                validate_host_value("-H", &value)?;
                                opts.host = Some(value);
                            }
                            'r' => opts.retries = parse_retry_count(&value, "-r")?,
                            'L' => validate_language_value("-L", &value)?,
                            'P' => opts.password = Some(value),
                            'x' => opts.xargs = Some(value),
                            'b' => opts.batch_size = Some(parse_batch_size(&value, "-b")?),
                            'C' => opts.charset = Some(validate_charset_value("-C", &value)?),
                            'Q' => {
                                opts.command_charset =
                                    Some(validate_charset_value("-Q", &value)?)
                            }
                            _ => unreachable!(),
                        }
                        break;
                    }
                    'M' => {
                        let rest: String = chars[j + 1..].iter().collect();
                        let value = if rest.is_empty() {
                            option_value(argv, &mut i, "-M", None)?
                        } else {
                            rest
                        };
                        match value.as_str() {
                            "j" => apply_json_output(&mut opts),
                            "g" => apply_marshalled_output(&mut opts, false),
                            _ => {
                                return Err(format!(
                                    "unknown -M format '-M{value}' (the supported forms are \
                                     -Mj and -Mg)"
                                ))
                            }
                        }
                        break;
                    }
                    'G' => apply_marshalled_output(&mut opts, true),
                    'z' => {
                        let rest: String = chars[j + 1..].iter().collect();
                        if rest == "tag" || rest.starts_with("tag=") {
                            apply_tagged_output(&mut opts);
                            break;
                        }
                        if rest.is_empty() {
                            // Keep the short form, and accept `-z tag` when a
                            // command still follows the value.
                            if i + 2 < argv.len()
                                && argv.get(i + 1).is_some_and(|next| {
                                    next == "tag" || next.starts_with("tag=")
                                })
                            {
                                i += 1;
                            }
                            apply_tagged_output(&mut opts);
                            break;
                        }
                        // Other protocol-variable names do not select an output
                        // shape; keep scanning the cluster as before.
                    }
                    's' => opts.output.message_tags = true,
                    'I' => opts.output.progress = true,
                    'k' => opts.insecure = true,
                    'v' => opts.verbose = true,
                    'h' => opts.help = true,
                    'V' => opts.version = true,
                    other => {
                        if chars.len() == 1 {
                            return Err(unknown_global_option(arg));
                        }
                        return Err(format!(
                            "unknown global option '-{other}' in '{arg}' (put command options after the command)"
                        ));
                    }
                }
                j += 1;
            }
            i += 1;
            continue;
        }
        break;
    }

    if i >= argv.len() {
        return Ok((opts, None, Vec::new()));
    }
    let command = argv[i].clone();
    i += 1;
    Ok((opts, Some(command), argv[i..].to_vec()))
}

/// Read an option value from an inline long form, the rest of a short cluster,
/// or the next argument. The hint names the single-letter form so a clustered
/// error still says which option is short of a value.
fn option_value(
    argv: &[String],
    i: &mut usize,
    flag: &str,
    inline: Option<String>,
) -> Result<String, String> {
    if let Some(value) = inline {
        return Ok(value);
    }
    *i += 1;
    argv.get(*i)
        .cloned()
        .ok_or_else(|| format!("option {flag} needs a value"))
}

fn require_no_value(flag: &str, inline: &Option<String>) -> Result<(), String> {
    if inline.is_some() {
        return Err(format!("option {flag} does not take a value"));
    }
    Ok(())
}

fn apply_json_output(opts: &mut Options) {
    if opts.output.format != Format::Marshalled {
        opts.output.format = Format::Json;
    }
}

/// Select marshalled output. `-G` also requests tagged fields; `-M g` keeps the
/// marshal framing and only asks for form definitions unless -ztag is present.
fn apply_marshalled_output(opts: &mut Options, tag: bool) {
    opts.output.format = Format::Marshalled;
    if tag {
        opts.output.tag = true;
    }
}

fn apply_tagged_output(opts: &mut Options) {
    opts.output.tag = true;
    if !matches!(opts.output.format, Format::Json | Format::Marshalled) {
        opts.output.format = Format::Tagged;
    }
}

fn parse_batch_size(value: &str, flag: &str) -> Result<usize, String> {
    match value.parse::<usize>() {
        Ok(size) if size > 0 => Ok(size),
        _ => Err(format!("option {flag} needs a positive batch size")),
    }
}

/// Upper bound for `-r`. A larger value would turn a broken route into a long
/// unattended stall, so the count stays small and explicit.
const MAX_RETRIES: usize = 10;

/// Parse the retry count. Every timeout attempt is bounded by the transport
/// read timeout, so the worst case is (N + 1) short attempts, never a loop.
fn parse_retry_count(value: &str, flag: &str) -> Result<usize, String> {
    match value.parse::<usize>() {
        Ok(count) if count <= MAX_RETRIES => Ok(count),
        _ => Err(format!(
            "option {flag} needs a retry count from 0 to {MAX_RETRIES} \
             (0 disables connection retries)"
        )),
    }
}

fn validate_host_value(source: &str, value: &str) -> Result<(), String> {
    connection::validate_host_value(source, value)
}

#[cfg(test)]
fn resolve_host(
    command_line: Option<String>,
    configured: Option<String>,
) -> Result<String, String> {
    connection::resolve_host(command_line, configured)
}

/// The message catalog is English. Accept the spellings that name English and
/// refuse any value that would otherwise be ignored while the user expects
/// translated text.
fn language_is_english(value: &str) -> bool {
    let lowered = value.trim().to_ascii_lowercase();
    matches!(lowered.as_str(), "c" | "posix")
        || lowered
            .split(['_', '-', '.'])
            .next()
            .is_some_and(|first| first == "en")
}

fn unsupported_language(source: &str, value: &str) -> String {
    format!(
        "{source} '{value}' is not supported: this client ships English messages only \
         and has no translation catalog. Use en or unset {source} (#513)."
    )
}

fn validate_language_value(source: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!(
            "{source} needs a language name; English (en) is the only supported \
             language (#513)"
        ));
    }
    if language_is_english(value) {
        Ok(())
    } else {
        Err(unsupported_language(source, value.trim()))
    }
}

/// `--script` would need an embedded command language, its own state model and
/// a security boundary. This build has none of those, so it refuses rather
/// than accepting the flag and behaving like a plain command line.
fn unsupported_script() -> String {
    "--script is not supported: this client embeds no scripting engine or \
     command language. Run fcc from a shell, or use -x FILE for a plain \
     argument list (#513)."
        .to_string()
}

/// True only for transport failures that can be retried before any command
/// frame is sent. A timeout, an interrupted system call or a temporarily
/// unavailable socket is safe to try again after a fresh connection; a
/// refused address, a certificate failure or a protocol rejection is not.
fn is_retryable_network_timeout(error: &str) -> bool {
    let lowered = error.to_ascii_lowercase();
    [
        "timed out",
        "timeout",
        "would block",
        "wouldblock",
        "resource temporarily unavailable",
        "os error 110",
        "interrupted system call",
        "os error 4",
    ]
    .iter()
    .any(|needle| lowered.contains(needle))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetryAction {
    Retry,
    Stop,
}

/// Decide one retry step. `used` is the number of retries already performed,
/// so a limit of zero always stops and the loop can never exceed the limit.
fn retry_action(used: usize, retries: usize, error: &str) -> RetryAction {
    if used < retries && is_retryable_network_timeout(error) {
        RetryAction::Retry
    } else {
        RetryAction::Stop
    }
}

/// Add the non-retryable explanation for a timeout that happened after the
/// command was written. Replaying that command could submit or change state
/// twice, so the user gets the outcome and the reason instead of a retry.
fn command_timeout_error(error: String) -> String {
    if is_retryable_network_timeout(&error) {
        format!(
            "{error}\nThe command was already sent and may have been applied, so it \
             was not retried. Check the server state before running it again."
        )
    } else {
        error
    }
}

fn unknown_global_option(arg: &str) -> String {
    format!("unknown global option '{arg}' (put command options after the command)")
}

#[cfg(test)]
fn unsupported_charset(source: &str, value: &str) -> String {
    connection::unsupported_charset(source, value)
}

fn validate_charset_value(source: &str, value: &str) -> Result<Charset, String> {
    connection::validate_charset_value(source, value)
}

/// Parsed `fcc move`/`fcc rename` arguments.
#[derive(Debug, PartialEq, Eq)]
struct MoveCommand {
    from: String,
    to: String,
    preview: bool,
    force: bool,
    /// `-k`: rename on the server only; leave the workspace file in place.
    keep_local: bool,
    /// `-r`: strict rename without an existing open.
    strict: bool,
    change: Option<String>,
    filetype: Option<String>,
}

/// Parse move arguments. Options that take a separate value are consumed, so a
/// changelist number or filetype is never selected as a file operand. As with
/// p4, the last two positional arguments are the source and destination.
fn parse_move_command(args: &[String]) -> Result<MoveCommand, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut command = MoveCommand {
        from: String::new(),
        to: String::new(),
        preview: false,
        force: false,
        keep_local: false,
        strict: false,
        change: None,
        filetype: None,
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "--" => {
                positional.extend(args[i + 1..].iter().cloned());
                break;
            }
            "-n" | "--preview" => command.preview = true,
            "-f" | "--force" => command.force = true,
            "-k" | "--keep" => command.keep_local = true,
            "-r" => command.strict = true,
            "-M" => {}
            "-c" | "--change" => {
                i += 1;
                command.change = Some(
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| format!("option {arg} needs a value"))?,
                );
            }
            "-t" | "--type" => {
                i += 1;
                command.filetype = Some(
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| format!("option {arg} needs a value"))?,
                );
            }
            value if value.starts_with("--parallel") => {}
            value if value.starts_with('-') && value != "-" => {
                // Other move flags are boolean; keep scanning rather than
                // treating the flag itself as a path.
            }
            _ => positional.push(arg.clone()),
        }
        i += 1;
    }
    if positional.len() < 2 {
        return Err(
            "move needs a source and destination: fcc move [options] from to".to_string(),
        );
    }
    command.from = positional[positional.len() - 2].clone();
    command.to = positional[positional.len() - 1].clone();
    Ok(command)
}

/// Lowercase the base of `-t` filetype arguments. The server accepts a base
/// case-insensitively but stores the spelling it receives, so normalising here
/// keeps a later text/binary decision and `fcc fstat` output consistent.
fn normalize_filetype_arguments(command: &str, args: &mut [String]) {
    if !matches!(
        command,
        "add" | "edit" | "delete" | "move" | "rename" | "reopen"
    ) {
        return;
    }
    let mut index = 0;
    while index + 1 < args.len() {
        if args[index] == "-t" || args[index] == "--type" {
            args[index + 1] = normalize_filetype_base(&args[index + 1]);
            index += 2;
        } else {
            index += 1;
        }
    }
}

fn normalize_filetype_base(kind: &str) -> String {
    match kind.split_once('+') {
        Some((base, modifiers)) => format!("{}+{modifiers}", base.to_ascii_lowercase()),
        None => kind.to_ascii_lowercase(),
    }
}

/// Split client-side `print` controls from the operands sent to the server.
/// `-o` selects a destination and `--offset`/`--size` select a byte window.
/// The range is applied to each printed file body, not to the status line.
fn parse_print_output(
    args: &[String],
) -> Result<(Vec<String>, Option<String>, Option<PrintRange>), String> {
    let mut server = Vec::new();
    let mut output = None;
    let mut offset: Option<u64> = None;
    let mut size: Option<u64> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "-o" {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| "option -o needs a file path".to_string())?;
            output = Some(value.clone());
        } else if let Some(value) = arg.strip_prefix("--offset=") {
            if offset.is_some() {
                return Err("option --offset was given more than once".to_string());
            }
            offset = Some(parse_print_count("--offset", value)?);
        } else if arg == "--offset" {
            if offset.is_some() {
                return Err("option --offset was given more than once".to_string());
            }
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| "option --offset needs a byte count".to_string())?;
            offset = Some(parse_print_count("--offset", value)?);
        } else if let Some(value) = arg.strip_prefix("--size=") {
            if size.is_some() {
                return Err("option --size was given more than once".to_string());
            }
            size = Some(parse_print_count("--size", value)?);
        } else if arg == "--size" {
            if size.is_some() {
                return Err("option --size was given more than once".to_string());
            }
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| "option --size needs a byte count".to_string())?;
            size = Some(parse_print_count("--size", value)?);
        } else {
            server.push(arg.clone());
        }
        index += 1;
    }
    if (offset.is_some() || size.is_some())
        && server.iter().any(|arg| arg == "-T" || arg.starts_with("-T"))
    {
        return Err(
            "print --offset/--size cannot be combined with -T: -T prints a trait value, \
             not file content"
                .to_string(),
        );
    }
    let range = if offset.is_some() || size.is_some() {
        Some(PrintRange {
            offset: offset.unwrap_or(0),
            size,
        })
    } else {
        None
    };
    Ok((server, output, range))
}

fn parse_print_count(flag: &str, value: &str) -> Result<u64, String> {
    value.parse::<u64>().map_err(|_| {
        format!("option {flag} needs a non-negative byte count, not '{value}'")
    })
}

/// Resolve a command-line path against the session working directory.
fn session_local_path(cwd: &str, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        Path::new(cwd).join(path)
    }
}

fn default_user() -> String {
    connection::default_user()
}

/// One line of normal command output. Wire errors are returned to
/// `run_and_report`, which writes them to stderr.
fn write_line(out: &mut impl Write, text: &str) {
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

/// Write a specification form with exactly one trailing blank line.
fn write_spec(out: &mut impl Write, spec: &str) {
    let body = output::sanitize_terminal(spec.trim_end_matches('\n'));
    let _ = out.write_all(body.as_bytes());
    let _ = out.write_all(b"\n\n");
    let _ = out.flush();
}

/// Write raw content (file bytes, diffs, blob payloads) unchanged.
fn write_text(out: &mut impl Write, data: &[u8]) {
    let _ = out.write_all(data);
    let _ = out.flush();
}

/// True when `client-OutputData` carries a specification form for this wire
/// command. Other output-data commands (graph cat-file) carry file content.
fn emits_spec(func: &str) -> bool {
    matches!(
        func,
        "user-client"
            | "user-workspace"
            | "user-user"
            | "user-group"
            | "user-change"
            | "user-label"
            | "user-branch"
            | "user-depot"
            | "user-stream"
            | "user-streamspec"
            | "user-server"
            | "user-repo"
            | "user-job"
            | "user-jobspec"
            | "user-spec"
            | "user-protect"
            | "user-triggers"
            | "user-typemap"
            | "user-configure"
            | "user-attribute"
    )
}

/// Render one `client-OutputData` payload with the trailing-blank rule that
/// belongs to its command.
fn write_output(out: &mut impl Write, func: &str, data: &str) {
    if emits_spec(func) {
        write_spec(out, data);
    } else {
        write_text(out, data.as_bytes());
    }
}

/// Commands an alias may not reach. They read or write local stores, so a
/// repository-supplied alias must not be able to run them invisibly.
fn alias_may_change_local_state(command: &str) -> bool {
    matches!(
        command,
        "set" | "tickets" | "trust" | "aliases" | "ignores" | "remote" | "zip" | "unzip"
    )
}

/// Commands served entirely from local files or stores. They are never looked
/// up as wire functions and aliases cannot shadow their names.
fn is_local_utility(command: &str) -> bool {
    matches!(
        command,
        "help"
            | "version"
            | "trust"
            | "aliases"
            | "ignores"
            | "set"
            | "tickets"
            | "remote"
            | "remotes"
            | "zip"
            | "unzip"
    )
}

struct FilteredAdd {
    args: Vec<String>,
    skipped: Vec<String>,
    kept_path: bool,
}

/// Remove ignored path operands from an add command without touching options or
/// their values. Each removed path is named on stderr; the ticket and trust
/// files keep their existing exclusion in the session scan.
fn filter_add_arguments(
    args: &[String],
    rules: &utils::IgnoreRules,
    output: OutputOptions,
    err: &mut impl Write,
) -> FilteredAdd {
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let mut kept_path = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            out.push(arg.clone());
            index += 1;
            while index < args.len() {
                let path = &args[index];
                if rules.is_ignored(Path::new(path)) {
                    skipped.push(path.clone());
                } else {
                    out.push(path.clone());
                    kept_path = true;
                }
                index += 1;
            }
            break;
        }
        if arg == "-t" || arg == "-c" {
            out.push(arg.clone());
            if let Some(value) = args.get(index + 1) {
                out.push(value.clone());
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            out.push(arg.clone());
            index += 1;
            continue;
        }
        if rules.is_ignored(Path::new(arg)) {
            skipped.push(arg.clone());
        } else {
            out.push(arg.clone());
            kept_path = true;
        }
        index += 1;
    }
    for path in &skipped {
        report_warning(
            output,
            err,
            &format!("{path} - ignored by the workspace ignore rules"),
        );
    }
    FilteredAdd {
        args: out,
        skipped,
        kept_path,
    }
}

fn write_utility_line(opts: &Options, out: &mut impl Write, text: &str) {
    let text = output::sanitize_terminal(text);
    if opts.output.message_tags && !text.is_empty() {
        let _ = writeln!(out, "info: {text}");
    } else {
        let _ = writeln!(out, "{text}");
    }
    let _ = out.flush();
}

fn write_utility_record(opts: &Options, out: &mut impl Write, record: &Record) {
    if opts.output.is_machine() {
        let _ = out.write_all(&output::render(opts.output.format, record));
        let _ = out.flush();
    }
}

fn cmd_aliases(
    opts: &Options,
    settings: &std::collections::BTreeMap<String, String>,
    cwd: &str,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    let table = utils::AliasTable::load(settings, Path::new(cwd));
    for warning in table.warnings() {
        report_warning(opts.output, err, warning);
    }

    if opts.output.is_machine() {
        for (name, expansion) in table.entries() {
            let record = Record::new()
                .field("recordType", "alias")
                .field("alias", name)
                .field("expansion", expansion.join(" "));
            write_utility_record(opts, out, &record);
        }
    } else if table.is_empty() {
        match table.path() {
            Some(path) => write_utility_line(
                opts,
                out,
                &format!("No aliases defined in {}.", path.display()),
            ),
            None => write_utility_line(opts, out, "No alias file is configured."),
        }
    } else {
        for (name, expansion) in table.entries() {
            write_utility_line(opts, out, &format!("{name} = {}", expansion.join(" ")));
        }
    }
    Ok(0)
}

fn cmd_ignores(
    opts: &Options,
    settings: &std::collections::BTreeMap<String, String>,
    cwd: &str,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    let rules = utils::IgnoreRules::load(settings, Path::new(cwd));
    for warning in rules.warnings() {
        report_warning(opts.output, err, warning);
    }

    if opts.output.is_machine() {
        for rule in rules.rules() {
            let record = Record::new()
                .field("recordType", "ignore")
                .field("pattern", rule.display_pattern())
                .field("source", rule.source().display().to_string())
                .field("line", rule.line().to_string())
                .field("negated", if rule.negated() { "1" } else { "0" });
            write_utility_record(opts, out, &record);
        }
    } else if rules.is_empty() {
        write_utility_line(opts, out, "No ignore rules apply to this directory.");
    } else {
        for rule in rules.rules() {
            let marker = if rule.negated() { "!" } else { "" };
            write_utility_line(
                opts,
                out,
                &format!(
                    "{marker}{}\t{}:{}",
                    rule.display_pattern(),
                    rule.source().display(),
                    rule.line()
                ),
            );
        }
    }
    Ok(0)
}

fn client_variables(
    opts: &Options,
    settings: &std::collections::BTreeMap<String, String>,
    cwd: &str,
) -> Vec<utils::VariableRow> {
    const NAMES: &[&str] = &[
        "P4PORT",
        "P4USER",
        "P4CLIENT",
        "P4PASSWD",
        "P4TICKETS",
        "P4CONFIG",
        "P4ENVIRO",
        "P4ALIASES",
        "P4IGNORE",
        "P4TRUST",
        "FORCECRAFT_TICKET_STORE",
        "FORCECRAFT_TRUST",
        "FORCECRAFT_CA_FILE",
        "FORCECRAFT_PROXY",
    ];

    let aliases = utils::AliasTable::load(settings, Path::new(cwd));
    let aliases_default = aliases
        .path()
        .map(|path| path.display().to_string());
    let ignores = utils::IgnoreRules::load(settings, Path::new(cwd));
    let ignores_default = if ignores.files().is_empty() {
        None
    } else {
        let separator = if cfg!(windows) { ';' } else { ':' };
        Some(
            ignores
                .files()
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(&separator.to_string()),
        )
    };

    NAMES
        .iter()
        .map(|name| {
            let name: &'static str = *name;
            let override_value = match name {
                "P4PORT" if opts.port_cli => Some(opts.port.clone()),
                "P4USER" => opts.user.clone(),
                "P4CLIENT" => opts.client.clone(),
                "P4PASSWD" => opts.password.clone(),
                "FORCECRAFT_CA_FILE" => opts.ca_file.clone(),
                "FORCECRAFT_PROXY" => opts.proxy.clone(),
                "FORCECRAFT_TICKET_STORE" => opts.ticket_store.clone(),
                _ => None,
            };
            let default = match name {
                "P4PORT" => Some(connection::DEFAULT_PORT.to_string()),
                "P4USER" => Some(default_user()),
                "P4CLIENT" => Some(net::hostname()),
                "P4TICKETS" => Some(net::tickets_path().display().to_string()),
                "P4TRUST" | "FORCECRAFT_TRUST" => {
                    Some(net::trust_path().display().to_string())
                }
                "P4ALIASES" => aliases_default.clone(),
                "P4IGNORE" => ignores_default.clone(),
                "FORCECRAFT_TICKET_STORE" => Some("file".to_string()),
                _ => None,
            };
            utils::variable_row(
                name,
                override_value,
                config::env_p4(name),
                settings,
                default,
            )
        })
        .collect()
}

fn cmd_set(
    opts: &Options,
    settings: &std::collections::BTreeMap<String, String>,
    cwd: &str,
    args: &[String],
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    let store = utils::settings_store_path(settings, Path::new(cwd));
    let mut action: Option<(String, Option<String>)> = None;

    match args {
        [] => {}
        [flag, name] if flag == "-u" || flag == "--unset" => {
            action = Some((name.clone(), None));
        }
        [one] if one.contains('=') => {
            let (name, value) = one.split_once('=').unwrap();
            action = Some((name.to_string(), Some(value.to_string())));
        }
        [name, value] => {
            action = Some((name.clone(), Some(value.clone())));
        }
        [name] => {
            return Err(format!(
                "set {name} needs a value; use `fcc set -u {name}` to remove it"
            ))
        }
        _ => return Err("usage: fcc set [NAME[=VALUE] | -u NAME]".to_string()),
    }

    if let Some((name, value)) = action {
        utils::update_setting(&store, &name, value.as_deref())?;
        if opts.output.is_machine() {
            let record = Record::new()
                .field("recordType", "setting")
                .field("variable", name.as_str())
                .field(
                    "action",
                    if value.is_some() { "set" } else { "unset" },
                )
                .field("source", "settings");
            write_utility_record(opts, out, &record);
        } else if value.is_some() {
            write_utility_line(opts, out, &format!("Set {name}."));
        } else {
            write_utility_line(opts, out, &format!("Unset {name}."));
        }
        return Ok(0);
    }

    let rows = client_variables(opts, settings, cwd);
    if opts.output.is_machine() {
        for row in &rows {
            let record = Record::new()
                .field("recordType", "variable")
                .field("variable", row.name)
                .field("value", row.display_value().unwrap_or_default())
                .field("source", row.source)
                .field("secret", if row.secret { "1" } else { "0" });
            write_utility_record(opts, out, &record);
        }
    } else {
        for row in &rows {
            match row.display_value() {
                Some(value) => write_utility_line(
                    opts,
                    out,
                    &format!("{}={} ({})", row.name, value, row.source),
                ),
                None => write_utility_line(opts, out, &format!("{} (unset)", row.name)),
            }
        }
    }
    let _ = err.flush();
    Ok(0)
}

fn cmd_tickets(
    opts: &Options,
    user: &str,
    path: &Path,
    mode: net::TicketStoreMode,
    args: &[String],
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    let mut all = false;
    for arg in args {
        match arg.as_str() {
            "-a" | "--all" => all = true,
            other => {
                return Err(format!(
                    "tickets does not take '{other}'; use -a to include every user"
                ))
            }
        }
    }

    let store = net::TicketStore::load_mode(path, mode);
    if let Some(note) = store.fallback_notice() {
        report_warning(opts.output, err, note);
    }
    let rows = utils::ticket_rows(&store, if all { None } else { Some(user) });
    let now = utils::now();

    if opts.output.is_machine() {
        for row in &rows {
            let expires = row.expires.map(utils::format_epoch).unwrap_or_default();
            let epoch = row
                .expires
                .map(|value| value.to_string())
                .unwrap_or_default();
            let record = Record::new()
                .field("recordType", "ticket")
                .field("server", row.server.as_str())
                .field("user", row.user.as_str())
                .field("expires", expires)
                .field("expiresEpoch", epoch)
                .field("store", row.store);
            write_utility_record(opts, out, &record);
        }
    } else if rows.is_empty() {
        let subject = if all { String::new() } else { format!(" for {user}") };
        write_utility_line(opts, out, &format!("No tickets stored{subject}."));
    } else {
        for row in &rows {
            let expiry = match row.expires {
                Some(value) => format!(
                    "{} ({})",
                    utils::format_epoch(value),
                    utils::relative_expiry(value, now)
                ),
                None => "unknown".to_string(),
            };
            write_utility_line(
                opts,
                out,
                &format!(
                    "{} {} expires {} [{}]",
                    row.server, row.user, expiry, row.store
                ),
            );
        }
    }
    Ok(0)
}

fn cmd_trust(
    port: &str,
    trust: &Path,
    args: &[String],
    proxy: Option<&ProxyConfig>,
    out: &mut impl Write,
) -> Result<u8, String> {
    validate_command_options("trust", args)?;
    let addr = ServerAddr::parse(port)?;
    let store = TrustStore::load_from(trust);

    if args.iter().any(|a| a == "-l" || a == "--list") {
        for (key, fp) in store.entries() {
            write_line(out, &format!("{key} {fp}"));
        }
        return Ok(0);
    }
    if args.iter().any(|a| a == "-d" || a == "--delete") {
        let mut store = store;
        if store.remove(&addr.key()) {
            write_line(out, &format!("Removed trust for {}.", addr.key()));
        } else {
            write_line(out, &format!("No trust entry for {}.", addr.key()));
        }
        return Ok(0);
    }

    if !addr.tls {
        return Err(format!(
            "{} is not a TLS address; add the ssl: prefix (ssl:host:port)",
            addr.key()
        ));
    }
    let link = net::connect_with_proxy(&addr, net::TrustPolicy::AcceptAny, None, proxy)?;
    let Some(cert) = link.cert else {
        return Err("the server did not present a certificate".to_string());
    };
    let fp = net::fingerprint(&cert);
    write_line(out, "The fingerprint of the server certificate is:");
    write_line(out, &fp);
    if args.iter().any(|a| a == "-y" || a == "--yes") {
        let mut store = store;
        store.set(&addr.key(), &fp)?;
        write_line(out, &format!("Trusted {}.", addr.key()));
    } else {
        write_line(out, "");
        write_line(out, "To trust this server, run: fcc trust -y");
    }
    Ok(0)
}

fn is_spec_command(cmd: &str) -> bool {
    matches!(
        cmd,
        "client"
            | "workspace"
            | "user"
            | "group"
            | "change"
            | "changelist"
            | "label"
            | "branch"
            | "depot"
            | "stream"
            | "server"
            | "repo"
            | "job"
            | "jobspec"
            | "spec"
            | "protect"
            | "triggers"
            | "typemap"
            | "configure"
            | "attribute"
            | "motd"
    )
}

/// A remote record is client-side configuration: a name, an address, a
/// repository path and an optional branch. This parser validates the form
/// before it is stored locally.
#[derive(Debug)]
struct RemoteRecord {
    name: String,
    address: String,
    repo: String,
    branch: Option<String>,
}

fn valid_remote_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && name.len() <= 64
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn credential_like_field(field: &str) -> bool {
    matches!(
        field.to_ascii_lowercase().as_str(),
        "password"
            | "passwd"
            | "token"
            | "secret"
            | "private-key"
            | "privatekey"
            | "credential"
            | "credentials"
    )
}

fn parse_remote_record(spec: &str) -> Result<RemoteRecord, String> {
    let mut name: Option<String> = None;
    let mut address: Option<String> = None;
    let mut repo: Option<String> = None;
    let mut branch: Option<String> = None;

    for (index, raw) in spec.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((field, value)) = line.split_once(':') else {
            return Err(format!("line {} is not a 'Field: value' record", index + 1));
        };
        let field = field.trim();
        let value = value.trim();
        if value.is_empty() {
            return Err(format!("{field}: must not be empty"));
        }
        let slot = match field {
            "Remote" => &mut name,
            "Address" => &mut address,
            "Repo" => &mut repo,
            "Branch" => &mut branch,
            other if credential_like_field(other) => {
                return Err(format!(
                    "field '{other}' would store a credential; a remote record carries no \
                     password, token or key"
                ))
            }
            other => {
                return Err(format!(
                    "unknown field '{other}'; expected Remote, Address, Repo and optional Branch"
                ))
            }
        };
        if slot.replace(value.to_string()).is_some() {
            return Err(format!("field '{field}' appears more than once"));
        }
    }

    let name = name.ok_or("missing the Remote: field")?;
    let address = address.ok_or("missing the Address: field")?;
    let repo = repo.ok_or("missing the Repo: field")?;

    if !valid_remote_name(&name) {
        return Err(format!(
            "invalid remote name '{name}'; use letters, digits, dot, underscore or hyphen, \
             starting with a letter or digit"
        ));
    }
    if address.contains('@') {
        return Err(format!(
            "address '{address}' embeds user information; a remote record carries no \
             credentials"
        ));
    }
    ServerAddr::parse(&address).map_err(|error| format!("invalid Address: {error}"))?;
    if !valid_repo_name(&repo) {
        return Err(format!(
            "invalid Repo '{repo}'; use a // depot path with at least two components, such as \
             //depot/repo/name"
        ));
    }
    if let Some(branch) = &branch {
        if !branch.starts_with("refs/") || branch.chars().any(char::is_whitespace) {
            return Err(format!(
                "invalid Branch '{branch}'; use a full ref name such as refs/heads/main"
            ));
        }
    }

    Ok(RemoteRecord {
        name,
        address,
        repo,
        branch,
    })
}

fn remote_record_text(record: &RemoteRecord) -> String {
    let mut text = format!(
        "Remote:\t{}\nAddress:\t{}\nRepo:\t{}\n",
        record.name, record.address, record.repo
    );
    if let Some(branch) = &record.branch {
        text.push_str(&format!("Branch:\t{branch}\n"));
    }
    text
}

fn remote_store_dirs(cwd: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(root) = dvcs_client::find_local_root(Path::new(cwd)) {
        dirs.push(dvcs_client::remotes_dir(&root));
    }
    if let Some(user) = dvcs_client::user_remotes_dir() {
        if !dirs.contains(&user) {
            dirs.push(user);
        }
    }
    dirs
}

fn remote_write_dir(cwd: &str) -> Result<PathBuf, String> {
    if let Some(root) = dvcs_client::find_local_root(Path::new(cwd)) {
        return Ok(dvcs_client::remotes_dir(&root));
    }
    dvcs_client::user_remotes_dir().ok_or_else(|| {
        "no client remote store is available; set HOME or FORCECRAFT_REMOTES".to_string()
    })
}

fn read_remote_file(path: &Path, expected_name: &str) -> Result<RemoteRecord, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("read remote '{}': {error}", path.display()))?;
    let record = parse_remote_record(&text)
        .map_err(|error| format!("remote '{expected_name}': {error}"))?;
    if record.name != expected_name {
        return Err(format!(
            "remote file '{}' names remote '{}' instead of '{expected_name}'",
            path.display(),
            record.name
        ));
    }
    Ok(record)
}

fn lookup_remote(cwd: &str, name: &str) -> Result<Option<RemoteRecord>, String> {
    for dir in remote_store_dirs(cwd) {
        let path = dir.join(name);
        if path.is_file() {
            return Ok(Some(read_remote_file(&path, name)?));
        }
    }
    Ok(None)
}

fn all_remotes(cwd: &str) -> Result<Vec<RemoteRecord>, String> {
    let mut seen = std::collections::BTreeMap::new();
    for dir in remote_store_dirs(cwd) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_file())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| valid_remote_name(name))
            .collect();
        names.sort();
        for name in names {
            if seen.contains_key(&name) {
                continue;
            }
            let record = read_remote_file(&dir.join(&name), &name)?;
            seen.insert(name, record);
        }
    }
    Ok(seen.into_values().collect())
}

fn remote_undefined_message(cwd: &str, name: &str) -> String {
    let names: Vec<String> = all_remotes(cwd)
        .unwrap_or_default()
        .into_iter()
        .map(|record| record.name)
        .collect();
    let available = if names.is_empty() {
        "(none)".to_string()
    } else {
        names.join(", ")
    };
    format!("remote '{name}' is not defined; available remotes: {available}")
}

fn remote_name_error(name: &str) -> String {
    format!(
        "remote name '{name}' is invalid: use letters, digits, dot, underscore or hyphen, \
         starting with a letter or digit"
    )
}

fn cmd_remote(
    opts: &Options,
    cwd: &str,
    args: &[String],
    input: &mut impl Read,
    out: &mut impl Write,
) -> Result<u8, String> {
    let mut mode: Option<&str> = None;
    let mut positional: Vec<&str> = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-o" | "-i" | "-d" => {
                if mode.is_some() {
                    return Err("remote accepts one of -o, -i or -d".to_string());
                }
                mode = Some(arg.as_str());
            }
            other if other.starts_with('-') => {
                return Err(format!("remote: unsupported option '{other}'"));
            }
            _ => positional.push(arg.as_str()),
        }
    }
    match mode {
        Some("-i") => {
            if !positional.is_empty() {
                return Err("remote -i reads the record from standard input and takes no operand"
                    .to_string());
            }
            let mut text = String::new();
            input
                .read_to_string(&mut text)
                .map_err(|error| format!("read remote specification from stdin: {error}"))?;
            let record = parse_remote_record(&text)?;
            let dir = remote_write_dir(cwd)?;
            std::fs::create_dir_all(&dir)
                .map_err(|error| format!("create remote store {}: {error}", dir.display()))?;
            let path = dir.join(&record.name);
            std::fs::write(&path, remote_record_text(&record))
                .map_err(|error| format!("write remote '{}': {error}", record.name))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &path,
                    std::fs::Permissions::from_mode(0o600),
                );
            }
            write_utility_line(opts, out, &format!("Remote {} saved.", record.name));
            Ok(0)
        }
        Some("-d") => {
            let name = match positional.as_slice() {
                [name] => *name,
                _ => return Err("remote -d needs one remote name".to_string()),
            };
            if !valid_remote_name(name) {
                return Err(remote_name_error(name));
            }
            let mut removed = false;
            for dir in remote_store_dirs(cwd) {
                let path = dir.join(name);
                if path.is_file() {
                    std::fs::remove_file(&path)
                        .map_err(|error| format!("delete remote '{name}': {error}"))?;
                    removed = true;
                    break;
                }
            }
            if removed {
                write_utility_line(opts, out, &format!("Remote {name} deleted."));
                Ok(0)
            } else {
                Err(remote_undefined_message(cwd, name))
            }
        }
        _ => {
            let name = match positional.as_slice() {
                [name] => *name,
                [] => {
                    return Err(
                        "remote requires -o NAME, -i or -d NAME (use `remotes` to list)"
                            .to_string(),
                    )
                }
                _ => return Err("remote takes one remote name".to_string()),
            };
            if !valid_remote_name(name) {
                return Err(remote_name_error(name));
            }
            let Some(record) = lookup_remote(cwd, name)? else {
                return Err(remote_undefined_message(cwd, name));
            };
            write_utility_line(opts, out, &format!("Remote:\t{}", record.name));
            write_utility_line(opts, out, "");
            write_utility_line(opts, out, &format!("Address:\t{}", record.address));
            write_utility_line(opts, out, "");
            write_utility_line(opts, out, &format!("Repo:\t{}", record.repo));
            if let Some(branch) = &record.branch {
                write_utility_line(opts, out, "");
                write_utility_line(opts, out, &format!("Branch:\t{branch}"));
            }
            Ok(0)
        }
    }
}

fn cmd_remotes(
    opts: &Options,
    cwd: &str,
    args: &[String],
    out: &mut impl Write,
) -> Result<u8, String> {
    if let Some(bad) = args.iter().find(|arg| arg.starts_with('-')) {
        return Err(format!("remotes: unsupported option '{bad}'"));
    }
    if !args.is_empty() {
        return Err("remotes takes no arguments".to_string());
    }
    let records = all_remotes(cwd)?;
    if records.is_empty() {
        write_utility_line(opts, out, "No remotes configured.");
    } else {
        for record in records {
            let branch = record
                .branch
                .as_deref()
                .map(|branch| format!(" {branch}"))
                .unwrap_or_default();
            write_utility_line(
                opts,
                out,
                &format!("{} {} {}{}", record.name, record.address, record.repo, branch),
            );
        }
    }
    Ok(0)
}

/// Repository names use the server's rule: a `//` depot path with at least two
/// safe components. Validating here catches a typo before a connection and
/// keeps the error independent of the server's wording.
fn valid_repo_name(name: &str) -> bool {
    if !name.starts_with("//") {
        return false;
    }
    let rest = name.trim_start_matches('/');
    let components: Vec<&str> = rest.split('/').collect();
    components.len() >= 2
        && components.iter().all(|component| {
            !component.is_empty()
                && *component != "."
                && *component != ".."
                && !component.contains('\\')
                && !component.contains(':')
                && !component.contains('\0')
        })
}

fn validate_repo_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("repository name is required (for example //depot/repo/name)".to_string());
    }
    if !valid_repo_name(name) {
        return Err(format!(
            "invalid repository name '{name}'; use a // depot path with at least two \
             components, such as //depot/repo/name"
        ));
    }
    Ok(())
}

/// The last non-option word is the repository the server will read or delete.
fn repo_positional_arg(args: &[String]) -> Option<&str> {
    args.iter()
        .rev()
        .find(|arg| !arg.starts_with('-'))
        .map(String::as_str)
}

/// The `Repo` field from a repository specification form.
fn repo_spec_name(spec: &str) -> Option<&str> {
    spec.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "Repo").then(|| value.trim())
    })
}

/// Validate the repository operands the client is about to send. `-i` carries
/// its name in the specification body; `-d` and reads carry it on the command
/// line.
fn repo_validation_error(args: &[String], input_spec: Option<&str>) -> Option<String> {
    if args.iter().any(|arg| arg == "-i") {
        return match input_spec.and_then(repo_spec_name) {
            None => Some("repository specification is missing the Repo: field".to_string()),
            Some(name) => validate_repo_name(name).err(),
        };
    }
    let positional = repo_positional_arg(args);
    if positional.is_none() && args.iter().any(|arg| arg == "-d") {
        return Some("repository name is required after -d".to_string());
    }
    positional.and_then(|name| validate_repo_name(name).err())
}

/// Every accepted command spelling and the wire function it names. The table is
/// also the source for the help-coverage test, so a new command cannot be added
/// without a documented topic.
const COMMAND_FUNCS: &[(&str, &str)] = &[
    ("info", "user-info"),
    ("files", "user-files"),
    ("fstat", "user-fstat"),
    ("print", "user-print"),
    ("sync", "user-sync"),
    ("add", "user-add"),
    ("edit", "user-edit"),
    ("open", "user-open"),
    ("delete", "user-delete"),
    ("opened", "user-opened"),
    ("submit", "user-submit"),
    ("revert", "user-revert"),
    ("changes", "user-changes"),
    ("changelists", "user-changelists"),
    ("describe", "user-describe"),
    ("where", "user-where"),
    ("have", "user-have"),
    ("status", "user-status"),
    ("reconcile", "user-reconcile"),
    ("rec", "user-rec"),
    ("dirs", "user-dirs"),
    ("clients", "user-clients"),
    ("workspaces", "user-workspaces"),
    ("users", "user-users"),
    ("depots", "user-depots"),
    ("protects", "user-protects"),
    ("protect", "user-protect"),
    ("client", "user-client"),
    ("workspace", "user-workspace"),
    ("user", "user-user"),
    ("group", "user-group"),
    ("groups", "user-groups"),
    ("change", "user-change"),
    ("changelist", "user-change"),
    ("label", "user-label"),
    ("labels", "user-labels"),
    ("branch", "user-branch"),
    ("branches", "user-branches"),
    ("depot", "user-depot"),
    ("stream", "user-stream"),
    ("streams", "user-streams"),
    ("server", "user-server"),
    ("servers", "user-servers"),
    ("repo", "user-repo"),
    ("repos", "user-repos"),
    ("job", "user-job"),
    ("jobs", "user-jobs"),
    ("grep", "user-grep"),
    ("annotate", "user-annotate"),
    ("blame", "user-annotate"),
    ("filelog", "user-filelog"),
    ("sizes", "user-sizes"),
    ("diff", "user-diff"),
    ("diff2", "user-diff2"),
    ("fix", "user-fix"),
    ("fixes", "user-fixes"),
    ("reviews", "user-reviews"),
    ("review", "user-review"),
    ("search", "user-search"),
    ("search-status", "user-searchstatus"),
    ("search-rebuild", "user-searchrebuild"),
    ("review-create", "user-reviewcreate"),
    ("review-comment", "user-reviewcomment"),
    ("review-state", "user-reviewstate"),
    ("review-list", "user-reviewlist"),
    ("hosted-ops", "user-hostedops"),
    ("lock", "user-lock"),
    ("unlock", "user-unlock"),
    ("move", "user-move"),
    ("rename", "user-rename"),
    ("integrate", "user-integrate"),
    ("copy", "user-copy"),
    ("merge", "user-merge"),
    ("resolve", "user-resolve"),
    ("resolved", "user-resolved"),
    ("shelve", "user-shelve"),
    ("unshelve", "user-unshelve"),
    ("resubmit", "user-resubmit"),
    ("reshelve", "user-reshelve"),
    ("unsubmit", "user-unsubmit"),
    ("reopen", "user-reopen"),
    ("populate", "user-populate"),
    ("prune", "user-prune"),
    ("switch", "user-switch"),
    ("unload", "user-unload"),
    ("reload", "user-reload"),
    ("unloaded", "user-unloaded"),
    ("undo", "user-undo"),
    ("clean", "user-clean"),
    ("archive", "user-archive"),
    ("restore", "user-restore"),
    ("pull", "user-pull"),
    ("push", "user-push"),
    ("configure", "user-configure"),
    ("triggers", "user-triggers"),
    ("typemap", "user-typemap"),
    ("admin", "user-admin"),
    ("journals", "user-journals"),
    ("logtail", "user-logtail"),
    ("logparse", "user-logparse"),
    ("logstat", "user-logstat"),
    ("logschema", "user-logschema"),
    ("logappend", "user-logappend"),
    ("logrotate", "user-logrotate"),
    ("diskspace", "user-diskspace"),
    ("dbverify", "user-dbverify"),
    ("dbschema", "user-dbschema"),
    ("lockstat", "user-lockstat"),
    ("storage", "user-storage"),
    ("upgrades", "user-upgrades"),
    ("ping", "user-ping"),
    ("heartbeat", "user-heartbeat"),
    ("topology", "user-topology"),
    ("bgtask", "user-bgtask"),
    ("cachepurge", "user-cachepurge"),
    ("renameclient", "user-renameclient"),
    ("renameuser", "user-renameuser"),
    ("jobspec", "user-jobspec"),
    ("license", "user-license"),
    ("obliterate", "user-obliterate"),
    ("extension", "user-extension"),
    ("ldap", "user-ldap"),
    ("ldaps", "user-ldaps"),
    ("ldapsync", "user-ldapsync"),
    ("failover", "user-failover"),
    ("failback", "user-failback"),
    ("key", "user-key"),
    ("keys", "user-keys"),
    ("property", "user-property"),
    ("motd", "user-motd"),
    ("counter", "user-counter"),
    ("counters", "user-counters"),
    ("dbstat", "user-dbstat"),
    ("verify", "user-verify"),
    ("update", "user-update"),
    ("monitor", "user-monitor"),
    ("logger", "user-logger"),
    ("journalcopy", "user-journalcopy"),
    ("attribute", "user-attribute"),
    ("tag", "user-tag"),
    ("spec", "user-spec"),
    ("istat", "user-istat"),
    ("cstat", "user-cstat"),
    ("interchanges", "user-interchanges"),
    ("integrated", "user-integrated"),
    ("list", "user-list"),
    ("graph", "user-graph"),
    ("init", "user-graph"),
    ("clone", "user-graph"),
    ("fetch", "user-graph"),
    ("login", "user-login"),
    ("login2", "user-login2"),
    ("logout", "user-logout"),
    ("passwd", "user-passwd"),
    ("mfa", "user-mfa"),
    ("streamlog", "user-streamlog"),
    ("streamspec", "user-streamspec"),
    ("labelsync", "user-labelsync"),
    ("flush", "user-flush"),
    ("broker", "user-broker"),
];

fn command_func(cmd: &str) -> Option<&'static str> {
    COMMAND_FUNCS
        .iter()
        .find(|(name, _)| *name == cmd)
        .map(|(_, func)| *func)
}

/// Extra help for the repository surface. The notes name the limit rather
/// than describing a full DVCS workflow that does not exist.
fn dvcs_command_note(topic: &str) -> Option<&'static str> {
    match topic {
        "graph" => Some(
            "Read a graph repository without changing it: `graph log -n REPO`, \
             `graph rev-list -n REPO` or `graph cat-file -n REPO SHA`.",
        ),
        _ => None,
    }
}

/// Per-command option notes. Each documented option is either described as
/// active or refused with the reason the request cannot carry it. The text is
/// original ForceCraft prose.
fn command_option_help(topic: &str) -> Option<&'static str> {
    let text = match topic {
        "print" => {
            "options:\n\
             \x20 -q              omit the revision status line\n\
             \x20 -a              print every revision of the named files\n\
             \x20 -o FILE         write the body to FILE instead of standard output\n\
             \x20 -T TRAIT        print the value of one attribute instead of content\n\
             \x20 --offset N      start each printed body at byte N (client-side)\n\
             \x20 --size N        print at most N bytes of each body (client-side)\n\
             \x20 -A, -K, -U, -m  refused: the print reply has no field for an alternate\n\
             \x20  revision set, a keep-local copy, line-ending conversion\n\
             \x20  or different multi-file framing\n"
        }
        "fstat" => {
            "options:\n\
             \x20 -T FIELDS       keep only the named reply fields; * and suffix* work\n\
             \x20 -O...           include attribute fields selected by the letters\n\
             \x20 -F, -L, -c, -e, -m, -r  refused: the fstat reply has no filetype, local-\n\
             \x20  path, changelist, other-revision, count-limit or reverse-\n\
             \x20  order field\n"
        }
        "sync" => {
            "options:\n\
             \x20 -f              refresh files that already match the target revision\n\
             \x20 -k              keep existing workspace files when the server offers them\n\
             \x20 -m MAX          stop after MAX selected files\n\
             \x20 -n              preview the transfer without writing\n\
             \x20 -q              omit the per-file progress lines\n\
             \x20 -p, -L, -N, -E, --sync-time  refused: the sync request is one ordered\n\
             \x20  stream with no parallel-pool, local-only, have-suppression,\n\
             \x20  alternate-comparison or client-time field\n"
        }
        "submit" => {
            "options:\n\
             \x20 -c CHANGE       submit the opens assigned to CHANGE\n\
             \x20 -r              reopen the submitted files after the commit\n\
             \x20 -d TEXT         use TEXT as the changelist description\n\
             \x20 -f, -e, -K, -So, -Sx, --noretransfer  refused: the submit request has no\n\
             \x20  submit-unchanged, editor, retain-lock, submit-option or\n\
             \x20  retransfer-suppression field\n"
        }
        "annotate" | "blame" => {
            "options:\n\
             \x20 -a              also show lines that are no longer present\n\
             \x20 -c              number lines by changelist\n\
             \x20 -i              follow the file through branches and moves\n\
             \x20 -I              follow integrations to their source lines\n\
             \x20 -q              omit the file header\n\
             \x20 -t              include binary files\n\
             \x20 -T, --tab=N     align columns to tab stop N (default 8)\n\
             \x20 -u              show the user and date for each line\n\
             \x20 -dFLAGS         compare lines ignoring blanks, line ends or whitespace\n"
        }
        "changes" | "changelists" => {
            "options:\n\
             \x20 -c CLIENT       list changes recorded for CLIENT\n\
             \x20 -E              ignore case when matching -c or -u values\n\
             \x20 -e CHANGE       leave out the changes before number CHANGE\n\
             \x20 -i              include changes integrated into the named files\n\
             \x20 -l              show the full description for each change\n\
             \x20 -L              show the first 250 bytes of each description\n\
             \x20 -m MAX          stop after MAX changes\n\
             \x20 -r              oldest change first\n\
             \x20 -s STATUS       select pending, shelved or submitted records\n\
             \x20 -t              show the time as well as the date\n\
             \x20 -u USER         list changes recorded for USER\n\
             \x20 --stream        only changes that contain a stream specification\n\
             \x20 --nostream      only changes without a stream specification\n\
             \x20 --ignore-changeview  ignore the workspace ChangeView path limit\n\
             \x20 --me            list changes recorded for the current user\n\
             \x20 -f              refused: the server has no restricted changelists to show\n"
        }
        "describe" => {
            "options:\n\
             \x20 -s              show only the header and affected files\n\
             \x20 -d              show the differences for each affected file\n\
             \x20 -ds             show a per-file difference summary\n\
             \x20 -O, -S, -a, -m  refused: describe has no output-file, sort, alternate-content\n\
             \x20  or affected-file count limit field\n"
        }
        "trust" => {
            "options:\n\
             \x20 -y, --yes       pin the fingerprint shown for the live certificate\n\
             \x20 -l, --list      list stored pins\n\
             \x20 -d, --delete    remove the pin for the configured server\n\
             \x20 -i, -n, -r, -f  refused: trust learns fingerprints only from a live TLS\n\
             \x20  handshake and has one removal mode; it reads no import\n\
             \x20  file and has no separate no-trust or force action\n"
        }
        "passwd" => {
            "options:\n\
             \x20 -O, -P          refused: the server prompts for the new password, the request\n\
             \x20  has no old-password field, and a command-line secret would\n\
             \x20  be visible to other users\n"
        }
        "reconcile" | "rec" => {
            "options:\n\
             \x20 -n              preview the proposed adds, edits and deletes; write nothing\n\
             \x20 -a              only new files; combines with -e and -d\n\
             \x20 -e              only changed files\n\
             \x20 -d              only missing files\n\
             \x20 -c CHANGE       open the files in CHANGE\n\
             \x20 -w, -l, -m, -k, -t, -I, -K, -M, -f  refused: the reconcile request has no\n\
             \x20  mode, tolerance or case field\n"
        }
        "shelve" => {
            "options:\n\
             \x20 -c CHANGE       shelve the opens assigned to CHANGE\n\
             \x20 FILE ...        shelve only these open files, keeping other shelf content\n\
             \x20 -S, --stream STREAM  shelve the named stream spec instead of files\n\
             \x20 -d              delete the shelved files for CHANGE\n\
             \x20 -g, --global    promote the shelf so readers of every shelved file may use it\n\
             \x20 -p, -r, -s, -Af, -As  refused: the shelve request has no separate promote,\n\
             \x20  replace, single-file or archive mode beyond -g and -d\n"
        }
        "unshelve" => {
            "options:\n\
             \x20 -s CHANGE       read the shelf stored on CHANGE\n\
             \x20 -c CHANGE       put the restored opens into CHANGE\n\
             \x20 FILE ...        restore only these shelved files, keeping the rest on the shelf\n\
             \x20 -S, --stream STREAM  restore the named shelved stream spec\n\
             \x20 -f              replace open files and local changes\n\
             \x20 -p, -r, -Af, -As  refused: the request has no preview, replace-shelf or\n\
             \x20  archive field\n"
        }
        "reshelve" => {
            "options:\n\
             \x20 -s CHANGE       copy the shelf stored on CHANGE\n\
             \x20 -c CHANGE       write the copied shelf to CHANGE\n\
             \x20 -p              refused: the reshelve request has no preview mode\n"
        }
        "stream" => {
            "options:\n\
             \x20 -o              print the stream specification\n\
             \x20 -i              read a stream specification from standard input\n\
             \x20 -d              delete the named stream\n\
             \x20 -t TYPE         create a mainline or development stream\n\
             \x20 -P PARENT       name the parent of a development stream\n\
             \x20 --obliterate     refused: there is no purge protocol; -d follows the normal\n\
             \x20  permission and child-stream checks\n\
             \x20 --source-comments  refused: the stream specification has no comment import\n\
             \x20 -a, -c, -f, -n, -q, -v, -y  refused: the stream request has no all-streams,\n\
             \x20  change, force, preview, quiet, per-command verbose or\n\
             \x20  automatic-confirmation field\n"
        }
        "dirs" => {
            "options:\n\
             \x20 --streamviews   refused: the dirs reply returns depot directories only and\n\
             \x20  has no stream-view row type\n"
        }
        "files" => {
            "options:\n\
             \x20 --streamviews   refused: the files reply returns depot files only and has no\n\
             \x20  stream-view row type\n"
        }
        "have" => {
            "options:\n\
             \x20 --graph-only    refused: the have reply has no graph-only content field;\n\
             \x20  use graph for graph history\n"
        }
        _ => return None,
    };
    Some(text)
}

/// One command's help record. The summary is reused by `fcc help commands`;
/// the usage and detail are printed by `fcc help <command>`.
struct CommandDoc {
    topic: &'static str,
    summary: &'static str,
    usage: &'static str,
    detail: &'static str,
}

/// Canonical topics and their one-line summaries. Aliases resolve through
/// `canonical_help_topic` so each command has one authoritative text.
const COMMAND_DOCS: &[CommandDoc] = &[
    CommandDoc {
        topic: "info",
        summary: "show server and client identity",
        usage: "info",
        detail: "Prints the server version and address together with the user and client names.",
    },
    CommandDoc {
        topic: "files",
        summary: "list depot files",
        usage: "files [-a] [-e] [-m MAX] [FILE[#REV|@CHANGE|@LABEL] ...]",
        detail: "Lists depot paths and head revisions. `-a` lists every revision; `-e` hides deleted ones; `-m MAX` caps the row count. A `FILE` may end in `#REV`, `#have`, `#none`, `@CHANGE`, `@LABEL`, `@CLIENT` or `@YYYY/MM/DD`, also for a folder; `@=CHANGE` lists only what that change touched.",
    },
    CommandDoc {
        topic: "fstat",
        summary: "dump file metadata",
        usage: "fstat [-T FIELDS] [-Oa] FILE ...",
        detail: "Prints one record per matching path. `-T` takes a comma-separated field filter; `fileSize` and `digest` are ForceCraft additions available through that filter. `-Oa` adds revision attributes.",
    },
    CommandDoc {
        topic: "print",
        summary: "write depot content to stdout",
        usage: "print [-q] [-a] [-T TRAIT] [-o FILE] [FILE[#REV|@CHANGE|@LABEL]] ...",
        detail: "Writes file content exactly as stored. `-q` omits the header; `-a` prints every revision; `-T` selects an attribute trait. `-o FILE` is handled by the client and writes the bytes to a local file; an interrupted transfer can resume.",
    },
    CommandDoc {
        topic: "sync",
        summary: "copy depot revisions into the workspace",
        usage: "sync [-f] [-k] [-m MAX] [-n] [-q] [FILE[#REV|@CHANGE|@LABEL]] ...",
        detail: "Downloads the selected revisions into the mapped workspace. `-f` forces a write, `-k` keeps a locally modified file in place, `-m` stops after that many selected files, `-n` previews the plan, and `-q` suppresses up-to-date notices. A `FILE` may end in `#REV`, `#have`, `#none`, `@CHANGE`, `@LABEL`, `@CLIENT` or `@YYYY/MM/DD`, also for a folder; files that are not in it leave the workspace.",
    },
    CommandDoc {
        topic: "add",
        summary: "open new files for add",
        usage: "add [-c CHANGE] [-n] [-t TYPE] [--] FILE ...",
        detail: "Stages workspace files as pending adds. `-c` puts them into one of your pending changelists. `-n` previews the opens without recording them. `-t` sets the base type and modifiers after validation. Paths matched by an ignore rule are skipped with a notice.",
    },
    CommandDoc {
        topic: "edit",
        summary: "open existing files for edit",
        usage: "edit [-c CHANGE] [-n] [-t TYPE] FILE ...",
        detail: "Stages existing files for edit. `-c` puts them into one of your pending changelists; a file that is already open stays where it is. `-n` previews the opens. `-t` requests a new filetype; the server refuses a type that conflicts with an exclusive open.",
    },
    CommandDoc {
        topic: "delete",
        summary: "open files for delete",
        usage: "delete [-c CHANGE] [-n] [-t TYPE] FILE ...",
        detail: "Stages the named files for deletion. `-c` works as in `edit`. `-n` previews the opens. `-t` is accepted for a type-aware open and is validated the same way as `add`.",
    },
    CommandDoc {
        topic: "move",
        summary: "move a file to a new depot path",
        usage: "move [-c CHANGE] [-f] [-n] [-k] [-t TYPE] FROM TO",
        detail: "Records a move pair. `-c` targets one of your pending changelists, `-f` permits a move that would otherwise be refused, `-n` previews it, `-k` keeps the rename server-side only, and `-t` sets the destination filetype. The client renames the workspace file after the server accepts the move.",
    },
    CommandDoc {
        topic: "opened",
        summary: "list open files",
        usage: "opened [-a] [-C CLIENT] [-c CHANGE] [-m MAX] [-u USER] [FILE ...]",
        detail: "Lists files open on this client. `-a` shows every client and needs a super user; `-C` filters by client; `-c` filters by changelist number, or `default`; `-u` filters by the workspace owner; `-m` stops after that many files.",
    },
    CommandDoc {
        topic: "submit",
        summary: "submit open files",
        usage: "submit [-d TEXT] [-c CHANGE] [-r] [FILE ...]",
        detail: "Commits the selected opens. `-d` supplies the description, `-c` targets a numbered pending changelist, and `-r` keeps the submitted files open for a follow-up revision.",
    },
    CommandDoc {
        topic: "revert",
        summary: "discard pending opens",
        usage: "revert [-a] [-k] [-n] [FILE ...]",
        detail: "Removes the files from their pending changelists and restores the workspace where applicable. `-a` only clears unchanged open files, `-k` keeps the local content, and `-n` previews the result.",
    },
    CommandDoc {
        topic: "diff",
        summary: "compare opened files with their depot base",
        usage: "diff [-u|-du] [FILE ...]",
        detail: "Prints a text diff from the depot revision to the workspace copy. `-u`/`-du` selects unified output. With no path it considers the opened files.",
    },
    CommandDoc {
        topic: "diff2",
        summary: "compare two depot revisions",
        usage: "diff2 [-u|-du] [-q] FROM[#REV] TO[#REV]",
        detail: "Compares two depot paths or revisions and prints one text diff. `-u`/`-du` selects unified output and `-q` says nothing about equal files. Binary content is reported as not diffable.",
    },
    CommandDoc {
        topic: "annotate",
        summary: "show a revision per file line",
        usage: "annotate [-a] [-c | -i | -I] [-q] [-t] [-T] [--tab=N] [-u] [-db | -dl | -dw] FILE[REVISIONS] ...",
        detail: "Puts before each line the revision it came with. `-c` shows the changelist instead, `-i` does so across branches and moves of the file, and `-I` follows integrations to their source lines. `-u` adds the user and date, `-a` also shows lines that are gone, with the last revision that had them. `-T` aligns the columns to tab stop 8, or to N with `--tab=N`. `-db` and `-dw` pay no attention to changed blanks, `-dl` to line ends. `-q` leaves out the header and `-t` also shows binary files.",
    },
    CommandDoc {
        topic: "filelog",
        summary: "list a file's revision history",
        usage: "filelog [-m MAX] FILE ...",
        detail: "Prints the revision history for a path. `-m MAX` keeps only the newest MAX revisions.",
    },
    CommandDoc {
        topic: "grep",
        summary: "search text revisions",
        usage: "grep [-a] [-i] [-n] [-s] [-t] [-v|-l|-L] [-F|-G] [-A N] [-B N] [-C N] -e PATTERN FILE[REV] ...",
        detail: "Searches the text of files line by line. The pattern may use `. ^ $ [] () | * + ?` and `\\<` `\\>` for the ends of a word; `-F` takes it as plain text. `-i` ignores case, `-n` prints line numbers, `-v` prints the other lines, `-l` prints only the names of files with a match and `-L` those without. `-A`, `-B` and `-C` add lines after, before or around a match. `-a` searches every revision, `-t` also binary files, and `-s` hides messages about lines that are too long.",
    },
    CommandDoc {
        topic: "sizes",
        summary: "report stored file sizes",
        usage: "sizes [-s] [FILE ...]",
        detail: "Prints stored size and digest information per path. `-s` prints one summary line instead of per-file rows.",
    },
    CommandDoc {
        topic: "attribute",
        summary: "set or clear revision attributes",
        usage: "attribute -n NAME [-v VALUE] [-e] [-f] FILE ...",
        detail: "Stores an attribute on the selected depot revisions. `-n` names it, `-v` supplies a value, `-e` reads the value as hexadecimal, and `-f` forces the write and needs an administrator. With no `-v` the attribute is cleared. The `-T0`/`-T1` type flags are accepted but do not change the stored text.",
    },
    CommandDoc {
        topic: "status",
        summary: "preview reconcile changes",
        usage: "status [FILE ...]",
        detail: "Scans the workspace and reports files that reconcile would add, edit or delete. It changes no server or local state.",
    },
    CommandDoc {
        topic: "reconcile",
        summary: "open files to match the workspace",
        usage: "reconcile [-n] [-a] [-e] [-d] [-c CHANGE] [FILE ...]",
        detail: "Compares the workspace with the depot and opens the necessary adds, edits and deletes. `-n` previews the opens; `-a`, `-e` and `-d` keep to new, changed or missing files. Files that are open already keep their changelist. Hidden entries and symbolic links are skipped.",
    },
    CommandDoc {
        topic: "clean",
        summary: "make the folder match what was synchronized",
        usage: "clean [-n] [-a] [-e] [-d] [-l] [FILE ...]",
        detail: "Undoes all work at and below the current folder that is not opened: changed and missing files are fetched again and files that the client does not track are deleted. FILE limits it to those files. `-n` previews this; `-a`, `-e` and `-d` keep to new, changed or missing files; `-l` shows paths from the current folder. Hidden entries and symbolic links are skipped.",
    },
    CommandDoc {
        topic: "flush",
        summary: "record a have without transferring content",
        usage: "flush FILE ...",
        detail: "Marks the named paths as synchronized at their head revision without downloading bytes. Use it only when the workspace already holds the right content.",
    },
    CommandDoc {
        topic: "where",
        summary: "show depot, client and local mappings",
        usage: "where [FILE ...]",
        detail: "Prints how each path maps between the depot, the client view and the local workspace.",
    },
    CommandDoc {
        topic: "have",
        summary: "list revisions last synchronized",
        usage: "have",
        detail: "Lists the revisions recorded as present in this client workspace.",
    },
    CommandDoc {
        topic: "dirs",
        summary: "list depot subdirectories",
        usage: "dirs DIR[*]",
        detail: "Lists child directories of a depot directory. The `...` wildcard is refused; use `*` instead.",
    },
    CommandDoc {
        topic: "cstat",
        summary: "dump change and sync status",
        usage: "cstat [FILE ...]",
        detail: "Prints a compact status report for the current client and workspace.",
    },
    CommandDoc {
        topic: "changes",
        summary: "list changelists",
        usage: "changes [-s STATUS] [-i] [-l | -L] [-t] [-r] [-e CHANGE] [-c CLIENT] [-u USER] [-E] [--me] [-m MAX] [--stream | --nostream] [--ignore-changeview] [FILE[REVISIONS] ...]",
        detail: "Lists changelists, the newest first; those that touched the files named, if there are any. `-s` selects `pending`, `shelved` or `submitted`; with files the default is `submitted`. A file can have revisions, such as `//depot/a/...@10,@20`. `-l` prints full descriptions and `-L` their start; `-t` adds the time and `-r` turns the order around; `-e`, `-c` and `-u` filter by first number, client and user, with `-E` matching case-insensitively; `--me` selects the current user; `-i` includes integrated changes; `--stream` or `--nostream` filter on stream specifications; `--ignore-changeview` ignores the workspace ChangeView limit; `-m` caps the rows for each file named. There is no separate `shelved` command; use `changes -s shelved` to list shelved changes.",
    },
    CommandDoc {
        topic: "describe",
        summary: "show a changelist and its files",
        usage: "describe [-s] [-d[FLAGS]] CHANGE ...",
        detail: "Prints a changelist header, its files and, with `-d`, a diff. `-s` shortens the form and `-ds` requests only diff statistics.",
    },
    CommandDoc {
        topic: "change",
        summary: "create, edit or delete a changelist",
        usage: "change [-o] [-i] [-d] [CHANGE]",
        detail: "Prints the changelist form with `-o`, reads one from standard input with `-i`, or deletes a pending or shelved changelist with `-d`. Deleting another user's change needs a super user.",
    },
    CommandDoc {
        topic: "integrate",
        summary: "schedule an integration from one path to another",
        usage: "integrate [-n] [-f] [-c CHANGE] [-m MAX] {FROM[REVISIONS] TO | -b BRANCH [-r] [TO ...]}",
        detail: "Opens the files at TO for whatever FROM has that they never took: new files are branched, deleted ones deleted, and changed ones wait for `resolve`. Both may be folders with the same wildcards. `-n` only shows what would open, `-f` offers what was integrated before as well, `-m` stops after that many files, and `-c` names one of your pending changelists. `-b` takes the paths from a branch specification, turned around by `-r`.",
    },
    CommandDoc {
        topic: "integrated",
        summary: "report recorded integrations",
        usage: "integrated [-b BRANCH [-r]] [FILE ...]",
        detail: "Lists which revisions came from or went into another file, and whether they were branched, copied, merged, edited, deleted or ignored.",
    },
    CommandDoc {
        topic: "interchanges",
        summary: "list changes not yet integrated",
        usage: "interchanges [-b BRANCH] FROM TO",
        detail: "Lists the submitted changes that `integrate` would still take from FROM to TO.",
    },
    CommandDoc {
        topic: "istat",
        summary: "show stream integration needs",
        usage: "istat STREAM",
        detail: "Prints the stream's parent, type and integration state. It does not materialize or copy files.",
    },
    CommandDoc {
        topic: "copy",
        summary: "copy a revision to a new path",
        usage: "copy [-n] [-c CHANGE] {FROM TO | -b BRANCH [-r] [TO ...]}",
        detail: "Makes the files at TO the same as those at FROM and opens them, with nothing left to resolve. `-n` only shows what would open, `-b` takes the paths from a branch specification, and `-c` names one of your pending changelists.",
    },
    CommandDoc {
        topic: "merge",
        summary: "merge two files into an open target",
        usage: "merge [-n] [-c CHANGE] {FROM TO | -b BRANCH [-r] [TO ...]}",
        detail: "Like `integrate`, but leaves every change and deletion of an existing file for `resolve`. `-n` only shows what would open, and `-c` names one of your pending changelists.",
    },
    CommandDoc {
        topic: "resolve",
        summary: "inspect or accept merge conflicts",
        usage: "resolve [-n] [-ay|-at|-am|-as|-af] [FILE ...]",
        detail: "`-n` previews unresolved records. `-ay` keeps your file and `-at` takes theirs. `-as` settles files that only one side changed, `-am` also merges changes to different lines, and `-af` writes the merge even with conflicts, marked in the file for you to edit.",
    },
    CommandDoc {
        topic: "resolved",
        summary: "list files resolved but not submitted",
        usage: "resolved [FILE ...]",
        detail: "Lists records whose conflict has been accepted but whose changelist has not been submitted.",
    },
    CommandDoc {
        topic: "lock",
        summary: "lock open files",
        usage: "lock [-f] FILE ...",
        detail: "Locks open files against another workspace. `-f` is accepted as a force flag for compatibility.",
    },
    CommandDoc {
        topic: "unlock",
        summary: "release a lock and keep the file open",
        usage: "unlock [-f] [-r REASON] FILE ...",
        detail: "Releases locks while leaving the opens in place. `-f -r REASON` is an administrative takeover; it needs a super user and a reason of one to 512 characters.",
    },
    CommandDoc {
        topic: "reopen",
        summary: "change an open file's changelist or type",
        usage: "reopen [-c CHANGE] [-t TYPE] FILE ...",
        detail: "Moves an open file to another changelist and/or changes its type. `-c default` selects the default changelist. A partial `+modifier` type is merged with the current base.",
    },
    CommandDoc {
        topic: "shelve",
        summary: "store open files or a stream spec on a shelf",
        usage: "shelve -c CHANGE [-S STREAM | FILE ...] [-d] [-g]",
        detail: "Copies the selected open files into a numbered shelf. FILE operands replace only those entries and leave other shelf content untouched. `-S` shelves a stream spec instead of files. `-d` deletes the shelf (owner or super user), and `-g` promotes an existing shelf so users who can read every shelved file may unshelve it. Global promotion is a ForceCraft extension.",
    },
    CommandDoc {
        topic: "unshelve",
        summary: "restore a shelf or a shelved stream spec",
        usage: "unshelve [-f] [-s CHANGE] [-c CHANGE] [-S STREAM | FILE ...]",
        detail: "Opens the shelved files in the workspace. `-s` names the shelf and `-c` selects the receiving changelist; the default is the default changelist. Open files and local changes are left alone and reported; `-f` replaces them. FILE operands restore only those files and keep the rest on the shelf. `-S` restores a shelved stream spec and needs stream write access.",
    },
    CommandDoc {
        topic: "reshelve",
        summary: "copy a shelf to another changelist",
        usage: "reshelve -s CHANGE [-c CHANGE] [FILE ...]",
        detail: "Copies shelved files from `-s` to a new or existing shelf selected by `-c`. Without `-c` a new shelf is created.",
    },
    CommandDoc {
        topic: "resubmit",
        summary: "reopen an earlier submitted change",
        usage: "resubmit [-l] [CHANGE ...]",
        detail: "Creates follow-up opens from previously submitted changes. `-l` lists the changes that can be resubmitted.",
    },
    CommandDoc {
        topic: "unsubmit",
        summary: "return a submitted change to pending",
        usage: "unsubmit [-n] CHANGE ...",
        detail: "Moves the named submitted changes back to pending. `-n` previews the result.",
    },
    CommandDoc {
        topic: "populate",
        summary: "fill a stream from its parent or a path",
        usage: "populate [-S STREAM] [-P PARENT] [-b BRANCH] [-d TEXT] [-m MAX] [-r] [-n] [-f] [FROM TO]",
        detail: "Copies files into a stream, by default from its parent. `-S` names the target stream, `-P` overrides the parent, `-r` reverses the direction, `-m` caps the files, `-d` sets the description, `-n` previews, and `-f` keeps deleted sources. A depot-path pair may be supplied instead.",
    },
    CommandDoc {
        topic: "prune",
        summary: "remove unmodified branched files from a stream",
        usage: "prune -S STREAM [-y]",
        detail: "Deletes stream files that still match the parent. `-S` names the stream and `-y` confirms the removal.",
    },
    CommandDoc {
        topic: "switch",
        summary: "point a stream workspace at another stream",
        usage: "switch [-l|-L] [STREAM]",
        detail: "Changes the `Stream:` field of a stream client. `-l`/`-L` list the available streams instead of switching.",
    },
    CommandDoc {
        topic: "undo",
        summary: "undo a range of revisions",
        usage: "undo [-n] [-c CHANGE] FILE[REVISIONS]",
        detail: "Opens files with the text from before the named revisions; a submit then takes them back. `//...@=7` names all files of changelist 7, a file alone all its revisions. Either all named files are opened or none. `-n` only shows what would be opened. What was submitted later is merged in with `sync` and `resolve`.",
    },
    CommandDoc {
        topic: "fix",
        summary: "mark jobs fixed by a changelist",
        usage: "fix [-d] [-c CHANGE] JOB ...",
        detail: "Associates jobs with a changelist. `-c` selects the change and `-d` removes the fix.",
    },
    CommandDoc {
        topic: "fixes",
        summary: "list job fixes",
        usage: "fixes [-c CHANGE] [-j JOB] [FILE ...]",
        detail: "Lists fixes by changelist, job or affected file.",
    },
    CommandDoc {
        topic: "review",
        summary: "track changes for review",
        usage: "review [-c CHANGE] [-t COUNTER]",
        detail: "Lists submitted changes from a starting number. `-c` sets the start and `-t` stores the next counter value.",
    },
    CommandDoc {
        topic: "reviews",
        summary: "list review subscriptions",
        usage: "reviews [FILE ...]",
        detail: "Lists users subscribed to review the selected files.",
    },
    CommandDoc {
        topic: "search",
        summary: "search the hosted index",
        usage: "search [-m MAX] [-o OFFSET] [-s NAME|PATH|CONTENT|CHANGE] <pattern>",
        detail: "Queries the server's hosted search index and streams ranked hits with a final summary. `-m` bounds the hit count (at most 200), `-o` skips earlier hits (at most 1000) and `-s` selects the search scope. Patterns are limited to 256 bytes.",
    },
    CommandDoc {
        topic: "search-status",
        summary: "report hosted search index state",
        usage: "search-status",
        detail: "Reports whether hosted search is enabled, its document and byte counts, and whether the index is stale.",
    },
    CommandDoc {
        topic: "search-rebuild",
        summary: "rebuild the hosted search index",
        usage: "search-rebuild",
        detail: "Requests an administrator rebuild of the server's hosted search index and reports the resulting document and byte counts.",
    },
    CommandDoc {
        topic: "review-create",
        summary: "create a hosted review",
        usage: "review-create <change> <reviewer[,reviewer...]> [gate|nogate]",
        detail: "Creates a hosted review for a submitted change with the named reviewers and an optional approval gate.",
    },
    CommandDoc {
        topic: "review-comment",
        summary: "add a hosted review comment",
        usage: "review-comment <id> <text>",
        detail: "Appends a comment to a hosted review and reports its assigned sequence number and author.",
    },
    CommandDoc {
        topic: "review-state",
        summary: "set a hosted review state",
        usage: "review-state <id> <approved|rejected|pending>",
        detail: "Updates the state of a hosted review and prints the resulting review record.",
    },
    CommandDoc {
        topic: "review-list",
        summary: "list hosted reviews",
        usage: "review-list",
        detail: "Lists hosted review records visible to the current user.",
    },
    CommandDoc {
        topic: "hosted-ops",
        summary: "inspect or maintain opt-in hosted state",
        usage: "hosted-ops status|backup|verify <id>|prune [MAX] [BYTES]|upgrade",
        detail: "Administrator-only local state status, backup, verification, bounded retention and version check for the opt-in hosted index and review state.",
    },
    CommandDoc {
        topic: "list",
        summary: "build an in-memory file list",
        usage: "list [-l LABEL] [-C] [-M] FILE ...",
        detail: "Resolves a file set against a label and prints the result. `-C` and `-M` are accepted list-shape flags.",
    },
    CommandDoc {
        topic: "tag",
        summary: "tag files with a label",
        usage: "tag -l LABEL [-d] [-n] FILE[#REV|@CHANGE|@LABEL] ...",
        detail: "Adds the selected revisions, the newest unless one is named, to a label and creates it if needed. `-d` removes them instead; `-n` previews.",
    },
    CommandDoc {
        topic: "labelsync",
        summary: "synchronize a label with the workspace",
        usage: "labelsync -l LABEL [-a] [-d] [-n] [-q] [FILE ...]",
        detail: "Replaces the label contents with the selected workspace files. `-a` only adds, `-d` deletes the named entries from the label, and `-n` previews.",
    },
    CommandDoc {
        topic: "logger",
        summary: "report jobs and changelists by sequence",
        usage: "logger",
        detail: "Reports the server's logged job and changelist sequence. No options are implemented.",
    },
    CommandDoc {
        topic: "login",
        summary: "obtain a session ticket",
        usage: "login [-s]",
        detail: "Prompts for a password and stores a ticket. `-s` prints the current ticket status without logging in.",
    },
    CommandDoc {
        topic: "login2",
        summary: "complete a multi-factor challenge",
        usage: "login2",
        detail: "Answers a server MFA challenge with the configured one-time code. Use `mfa` to manage enrollment.",
    },
    CommandDoc {
        topic: "logout",
        summary: "discard the stored ticket",
        usage: "logout",
        detail: "Removes the ticket for the current server and user.",
    },
    CommandDoc {
        topic: "passwd",
        summary: "set a server password",
        usage: "passwd [USER]",
        detail: "Sets your password, or another user's password when you are a super user.",
    },
    CommandDoc {
        topic: "client",
        summary: "create or edit a workspace specification",
        usage: "client [-o] [-i] [-d [-f]] [NAME]",
        detail: "Prints a workspace form with `-o` and saves one read from standard input with `-i`. `-d` deletes the named workspace; `-f` also deletes one that still has open files. A `Stream:` field is completed from the stream specification before saving.",
    },
    CommandDoc {
        topic: "clients",
        summary: "list workspaces",
        usage: "clients [-u USER] [-h] [-m MAX] [-U]",
        detail: "Lists workspaces. `-u` filters by owner, `-h` adds the recorded host, and `-m` caps the rows. `-U` lists archived workspaces.",
    },
    CommandDoc {
        topic: "user",
        summary: "create or edit a user specification",
        usage: "user [-o] [-i] [-d] [NAME]",
        detail: "Prints a user form with `-o`, saves one with `-i`, or deletes it with `-d`. Saving or deleting another user needs a super user.",
    },
    CommandDoc {
        topic: "users",
        summary: "list users",
        usage: "users [-m MAX] [-u USER]",
        detail: "Lists user records. `-m` caps the rows and `-u` filters by name.",
    },
    CommandDoc {
        topic: "group",
        summary: "create or edit a group specification",
        usage: "group [-o] [-i] [-d] [NAME]",
        detail: "Prints a group form with `-o`, saves one with `-i`, or deletes it with `-d`.",
    },
    CommandDoc {
        topic: "groups",
        summary: "list groups",
        usage: "groups",
        detail: "Lists the stored group names and descriptions.",
    },
    CommandDoc {
        topic: "label",
        summary: "create or edit a label specification",
        usage: "label [-o] [-i] [-d] [NAME]",
        detail: "Prints a label form with `-o`, saves one with `-i`, or deletes it with `-d`.",
    },
    CommandDoc {
        topic: "labels",
        summary: "list labels",
        usage: "labels [-U]",
        detail: "Lists label names, dates and descriptions. `-U` lists archived labels.",
    },
    CommandDoc {
        topic: "branch",
        summary: "create or edit a branch specification",
        usage: "branch [-o] [-i] [-d] [NAME]",
        detail: "Prints a branch form with `-o`, saves one with `-i`, or deletes it with `-d`.",
    },
    CommandDoc {
        topic: "branches",
        summary: "list branches",
        usage: "branches",
        detail: "Lists branch names, dates and descriptions.",
    },
    CommandDoc {
        topic: "depot",
        summary: "create or edit a depot specification",
        usage: "depot [-o] [-i] [-d] [-t TYPE] [NAME]",
        detail: "Prints a depot form with `-o`, saves one with `-i`, or deletes it with `-d`. `-t`/`--type` selects a depot type for a new form.",
    },
    CommandDoc {
        topic: "depots",
        summary: "list depots",
        usage: "depots",
        detail: "Lists depot names, types, maps and descriptions.",
    },
    CommandDoc {
        topic: "stream",
        summary: "create or edit a stream specification",
        usage: "stream [-o] [-i] [-d] [-t TYPE] [-P PARENT] [NAME]",
        detail: "Prints a stream form with `-o`, saves one with `-i`, or deletes it with `-d`. `-t` and `-P` prefill the type and parent for a new stream.",
    },
    CommandDoc {
        topic: "streams",
        summary: "list streams",
        usage: "streams [STREAM ...] [-U]",
        detail: "Lists streams and their parent/type relationship. A path filters the list; `-U` lists archived streams.",
    },
    CommandDoc {
        topic: "streamlog",
        summary: "list stream revision history",
        usage: "streamlog STREAM ...",
        detail: "Reports the history recorded for the named streams.",
    },
    CommandDoc {
        topic: "server",
        summary: "create or edit a server specification",
        usage: "server [-o] [-i] [-d] [NAME]",
        detail: "Prints a server form with `-o`, saves one with `-i`, or deletes it with `-d`. Saving or deleting needs a super user.",
    },
    CommandDoc {
        topic: "servers",
        summary: "list server specifications",
        usage: "servers",
        detail: "Lists server identifiers, types, services and descriptions.",
    },
    CommandDoc {
        topic: "job",
        summary: "create or edit a job specification",
        usage: "job [-o] [-i] [-d] [NAME]",
        detail: "Prints a job form with `-o`, saves one with `-i`, or deletes it with `-d`.",
    },
    CommandDoc {
        topic: "jobs",
        summary: "list jobs",
        usage: "jobs [-e FILTER] [-l] [-m MAX]",
        detail: "Lists jobs. `-e status=`, `-e user=` or `-e description=` filters the rows, `-l` prints full descriptions, and `-m` caps the result.",
    },
    CommandDoc {
        topic: "protect",
        summary: "edit the protection table",
        usage: "protect [-i] [PATH]",
        detail: "Prints the protection form, or saves one read from standard input with `-i`. Editing needs a super user.",
    },
    CommandDoc {
        topic: "protects",
        summary: "show protection entries",
        usage: "protects [-a | -g GROUP | -u USER] [-h HOST | -H] [-m] [FILE ...]",
        detail: "Prints the protection entries about you, or only those about FILE. `-m` prints just the highest access level. `-h` and `-H` keep to entries for one address, or for this computer. A super user can ask for all entries with `-a`, or for another user or a group with `-u` and `-g`.",
    },
    CommandDoc {
        topic: "typemap",
        summary: "edit the name-to-type mapping",
        usage: "typemap [-o] [-i]",
        detail: "Prints the typemap with `-o`, or validates and saves one read from standard input with `-i`. Every base type, modifier and path pattern is checked before the stored table changes.",
    },
    CommandDoc {
        topic: "triggers",
        summary: "edit server triggers",
        usage: "triggers [-o] [-i]",
        detail: "Prints the trigger form with `-o`, or saves one read from standard input with `-i`. Triggers are stored but not executed by this server.",
    },
    CommandDoc {
        topic: "configure",
        summary: "show or change server configuration",
        usage: "configure show [VARIABLE] | set VARIABLE=VALUE | unset VARIABLE | history | help",
        detail: "`show` prints the effective values, `set` and `unset` change a stored value and need a super user, and `history` and `help` are accepted. Server-qualified variable syntax is not implemented.",
    },
    CommandDoc {
        topic: "spec",
        summary: "print the specification field template",
        usage: "spec",
        detail: "Prints the field definitions used to build specification forms.",
    },
    CommandDoc {
        topic: "streamspec",
        summary: "print the stream template",
        usage: "streamspec [-o]",
        detail: "Prints the stream specification template fields.",
    },
    CommandDoc {
        topic: "admin",
        summary: "run server administration operations",
        usage: "admin { checkpoint | journal | gcblobs | verifyblobs [MANIFEST] | verifymeta | typemaphistory [-n N] | sysinfo | stop | restart | quota ... }",
        detail: "Runs a supported server operation and needs a super user. `checkpoint` writes a numbered SQLite checkpoint, `journal` writes a journal snapshot, `gcblobs` removes unreferenced blobs, `verifyblobs` checks a manifest, `verifymeta` compares the store with the loaded state, and `typemaphistory` lists or shows a saved typemap change. `sysinfo`, `stop` and `restart` report or control the process. `quota` uses `--list`, `--user NAME`, `--depot PATH`, `--max-file-size BYTES`, `--max-bytes BYTES` and `--delete`. Parallel, multifile and compressed checkpoint options are not implemented; the unsupported subcommands are named by `fcc help administration`.",
    },
    CommandDoc {
        topic: "journals",
        summary: "list journal and checkpoint artifacts",
        usage: "journals",
        detail: "Lists the configured journal plus journal and checkpoint files in the server root with size and modification time. It reads metadata only and changes nothing.",
    },
    CommandDoc {
        topic: "logtail",
        summary: "show the end of a server or audit log",
        usage: "logtail [-n LINES]",
        detail: "Prints the last lines of the configured server log or, when no server log is set, the audit log. `-n` accepts 1-200 lines. The server reads a bounded tail window and never accepts an arbitrary path.",
    },
    CommandDoc {
        topic: "logparse",
        summary: "check audit log lines as JSON",
        usage: "logparse [-n LINES]",
        detail: "Reads the same bounded tail as `logtail` and marks each line `json-ok` or `not-json`. It is a read-only sanity check for the JSON-per-line audit format.",
    },
    CommandDoc {
        topic: "logstat",
        summary: "report log size and line count",
        usage: "logstat",
        detail: "Reports the size, modification time and a bounded line count for the configured server and audit logs. A line count is reported as unknown when the file is larger than the scan window.",
    },
    CommandDoc {
        topic: "logschema",
        summary: "describe the audit log record schema",
        usage: "logschema",
        detail: "Prints the audit record fields, the optional chain fields and the meaning of the `result` value. It describes the format without reading or changing a log.",
    },
    CommandDoc {
        topic: "logappend",
        summary: "append an operator note to the log",
        usage: "logappend MESSAGE ...",
        detail: "Appends one timestamped line to the configured server log. When only the audit log is configured, it writes a JSON audit record instead so the one-object-per-line format and any enabled hash chain stay intact. The note is capped at 4096 characters and newlines are folded so one request cannot inject extra records.",
    },
    CommandDoc {
        topic: "logrotate",
        summary: "rotate the audit log",
        usage: "logrotate",
        detail: "Rotates a configured audit log through the same numbered backups the server uses at its size cap. Rotating the process output log is refused because the running server still holds it open.",
    },
    CommandDoc {
        topic: "diskspace",
        summary: "report filesystem and store usage",
        usage: "diskspace",
        detail: "Reports filesystem total, free and available bytes for the server root together with metadata and blob sizes. The blob walk has a fixed entry cap and reports a partial result instead of scanning without bound.",
    },
    CommandDoc {
        topic: "dbverify",
        summary: "run a quick metadata database check",
        usage: "dbverify",
        detail: "Opens the SQLite metadata database read-only and runs `quick_check`. A missing database is reported as a legacy JSON root rather than created.",
    },
    CommandDoc {
        topic: "dbschema",
        summary: "show metadata tables and columns",
        usage: "dbschema",
        detail: "Lists the metadata tables, primary keys and indexes through a read-only connection. The legacy JSON root is named when no database exists.",
    },
    CommandDoc {
        topic: "lockstat",
        summary: "report state-lock instrumentation",
        usage: "lockstat",
        detail: "Prints the cumulative read/write lock counters and whether instrumentation is enabled. Zero counters with instrumentation disabled are labelled as such.",
    },
    CommandDoc {
        topic: "storage",
        summary: "report storage layout",
        usage: "storage [--list]",
        detail: "Reports the metadata database, CAS blob store, journal artifacts and legacy snapshot. The read form accepts `--list`; conversion or rewrite requests are refused with no change.",
    },
    CommandDoc {
        topic: "upgrades",
        summary: "report version and upgrade state",
        usage: "upgrades",
        detail: "Reports the server version, whether the SQLite store or legacy snapshot is in use, and the supported import path. No online schema migration is implied.",
    },
    CommandDoc {
        topic: "ping",
        summary: "check that the server is responding",
        usage: "ping",
        detail: "Returns a short `pong` line with the server version and uptime. It changes no state.",
    },
    CommandDoc {
        topic: "heartbeat",
        summary: "report a timestamped server heartbeat",
        usage: "heartbeat",
        detail: "Prints the current server time, uptime, active connection count and the admission counters. It changes no state.",
    },
    CommandDoc {
        topic: "topology",
        summary: "list the registered server topology",
        usage: "topology",
        detail: "Reads the live topology registry and prints each registered server with its name, role, address, epoch, journal cursor, lag, last-seen time and health. A stale entry names its reason, and the registry is metadata only: it changes no write, lock, promotion or fencing decision.",
    },
    CommandDoc {
        topic: "bgtask",
        summary: "list known background services",
        usage: "bgtask",
        detail: "Lists the persistence writer, stale-spool sweeper, admission summary and manual maintenance jobs with their actual behavior. It does not schedule or start work.",
    },
    CommandDoc {
        topic: "cachepurge",
        summary: "drop the in-memory content cache",
        usage: "cachepurge",
        detail: "Clears cached revision bodies from server memory. The CAS store is untouched and later reads reload from it.",
    },
    CommandDoc {
        topic: "renameclient",
        summary: "rename a workspace and its records",
        usage: "renameclient OLD NEW",
        detail: "Renames a workspace owned by the caller or by a super user after checking that the new name is free. Open files, changelists, have records, resolves, streams and an archived copy move with it.",
    },
    CommandDoc {
        topic: "renameuser",
        summary: "rename an account with no remaining references",
        usage: "renameuser OLD NEW",
        detail: "Renames the account records after checking the target name and refusing while any client, change, job, group, property, spec owner or protection rule still names the old user.",
    },
    CommandDoc {
        topic: "jobspec",
        summary: "read or write the job template",
        usage: "jobspec [-i]",
        detail: "Prints the stored job template, or saves one read from standard input with `-i`. A saved template must contain a Job field and is limited to 64 KiB.",
    },
    CommandDoc {
        topic: "license",
        summary: "report license status",
        usage: "license",
        detail: "Reports that this build has no license model, seat count, expiry or feature entitlement. Access remains governed by protections and configuration.",
    },
    CommandDoc {
        topic: "obliterate",
        summary: "explain the purge refusal",
        usage: "obliterate [-y] PATH",
        detail: "Returns the precise refusal: the immutable CAS store has no transaction that can purge revisions, change references, labels, shelves and blobs together. No target is changed.",
    },
    CommandDoc {
        topic: "extension",
        summary: "explain the extension surface",
        usage: "extension",
        detail: "Returns the precise refusal: this server advertises protocol capability flags only and has no extension registry or load path.",
    },
    CommandDoc {
        topic: "ldap",
        summary: "show LDAP configuration",
        usage: "ldap",
        detail: "Reports whether LDAP is enabled, the directory URL, search base, user filter and attribute mapping. The service bind password and CA path are never printed.",
    },
    CommandDoc {
        topic: "ldaps",
        summary: "show secure LDAP configuration",
        usage: "ldaps",
        detail: "Reports whether the directory URL uses `ldaps://` and whether the required private CA is configured. It does not connect to the directory.",
    },
    CommandDoc {
        topic: "ldapsync",
        summary: "report directory synchronization limits",
        usage: "ldapsync",
        detail: "Reports that no directory synchronization job exists. Group membership is applied additively at login and directory-side removal is not synchronized.",
    },
    CommandDoc {
        topic: "failover",
        summary: "fence, promote, rejoin or inspect failover state",
        usage: "failover fence | catchup | promote | rejoin | quarantine [list|keep ID|discard ID] | status",
        detail: "Operator-driven failover with an explicit write freeze. `fence` runs on the commit server, raises the epoch and refuses writes and lock decisions with a stale-master reason while reads remain available. `catchup` runs on the standby, requires the source to be fenced, pulls and verifies one final signed snapshot and records the verified digest. `promote` turns the standby into the commit server at the next epoch, transfers or lists opens and locks, refuses a second promotion without an epoch change, and prints reconnect guidance for clients and brokers. `rejoin` runs on the fenced old master, compares its epoch and journal cursor with the promoted commit server, refuses ahead or equal-but-different state, quarantines divergent local commits for an explicit operator decision instead of merging or dropping them, and after reconciliation installs the verified promoted snapshot and becomes a standby that follows the journal and reports its cursor and lag. `quarantine list` inspects divergent local commits; `keep ID` retains the data outside depot history and `discard ID` removes its stored body. `status` reports the local role, epoch, fence state, catch-up, transfer and quarantine counts without changing anything.",
    },
    CommandDoc {
        topic: "failback",
        summary: "explain the failback refusal",
        usage: "failback",
        detail: "Returns the precise refusal: this server is single-node and has no demotion or return-to-primary workflow. No state is changed.",
    },
    CommandDoc {
        topic: "key",
        summary: "read, set or delete a key",
        usage: "key [-d] NAME [VALUE]",
        detail: "Prints a key value, stores one when VALUE is supplied, or deletes the key with `-d`.",
    },
    CommandDoc {
        topic: "keys",
        summary: "list keys",
        usage: "keys",
        detail: "Lists stored key names and values.",
    },
    CommandDoc {
        topic: "property",
        summary: "read or change properties",
        usage: "property -l [-n NAME] [-u USER|-g GROUP] [-m MAX] | -a -n NAME -v VALUE [-s SEQ] | -d -n NAME",
        detail: "`-l` lists properties, `-a` adds one, and `-d` deletes one. `-n` names the property, `-v` supplies the value, `-s` sets a sequence, `-u`/`-g` scope it to a user or group, and `-m` caps the listing.",
    },
    CommandDoc {
        topic: "counter",
        summary: "read, set or delete a counter",
        usage: "counter [-f] NAME [VALUE]",
        detail: "Prints a counter, sets it when VALUE is supplied, or deletes it with no value. `-f` forces a delete of a counter that is in use.",
    },
    CommandDoc {
        topic: "counters",
        summary: "list counters",
        usage: "counters",
        detail: "Lists the stored counter names and values.",
    },
    CommandDoc {
        topic: "dbstat",
        summary: "report metadata table statistics",
        usage: "dbstat [-a] [TABLE ...]",
        detail: "Prints row counts and size information for the metadata tables. `-a` includes every table. Parallel work-level and file-count options are not implemented.",
    },
    CommandDoc {
        topic: "monitor",
        summary: "inspect or clear running commands",
        usage: "monitor show [-a|-l|-e|-L] | monitor clear",
        detail: "`show` lists active commands; `-a`, `-l`, `-e` or `-L` add arguments and lock detail and need a super user. `clear` removes your own monitor entries. The monitor must be enabled in the server configuration.",
    },
    CommandDoc {
        topic: "verify",
        summary: "verify a stored revision digest",
        usage: "verify FILE",
        detail: "Checks the stored digest for a depot path and prints the revision, action and digest. Verification needs an administrator or super user.",
    },
    CommandDoc {
        topic: "archive",
        summary: "copy obsolete revisions to an archive depot",
        usage: "archive -D DEPOT [FILE ...]",
        detail: "Moves matching stored revisions into the named archive depot. The destination depot is required.",
    },
    CommandDoc {
        topic: "restore",
        summary: "restore archived revisions",
        usage: "restore -D DEPOT [FILE ...]",
        detail: "Returns matching revisions from the named archive depot to their original depot.",
    },
    CommandDoc {
        topic: "unload",
        summary: "archive an unused client, label or stream",
        usage: "unload {-c CLIENT|-l LABEL|-s STREAM} NAME",
        detail: "Moves an unused object out of the active metadata set. The kind flag is required. Deleting or unloading an object with active state is refused.",
    },
    CommandDoc {
        topic: "reload",
        summary: "restore an archived client, label or stream",
        usage: "reload {-c CLIENT|-l LABEL|-s STREAM} NAME",
        detail: "Returns an archived object to the active metadata set. The kind flag is required.",
    },
    CommandDoc {
        topic: "unloaded",
        summary: "list archived objects",
        usage: "unloaded [-c|-l|-s]",
        detail: "Lists archived clients, labels or streams. Without a kind flag all three are shown.",
    },
    CommandDoc {
        topic: "journalcopy",
        summary: "report standby journal replication",
        usage: "journalcopy",
        detail: "The command is accepted only on a standby replica; elsewhere it reports that a standby is required.",
    },
    CommandDoc {
        topic: "broker",
        summary: "report broker availability",
        usage: "broker",
        detail: "The name is forwarded to the server, which reports an unknown command because no broker process is part of this build.",
    },
    CommandDoc {
        topic: "pull",
        summary: "recover replica state from a master",
        usage: "pull [-l]",
        detail: "Pulls ForceCraft server state from the master configured with `FORCECRAFT_MASTER`. This is not a Git repository pull. `-l` lists the available journal state. It needs a super user and a replica configuration.",
    },
    CommandDoc {
        topic: "push",
        summary: "replicate server state or push repository refs from a clone",
        usage: "push [REPO]",
        detail: "Outside a cloned working copy this is server state replication to the edge configured with `FORCECRAFT_EDGE`; it is not a Git repository push. Inside a cloned working copy, `push [REPO]` sends the local branches and tags to the named repository, or to the clone origin when omitted, with fast-forward-only atomic ref updates.",
    },
    CommandDoc {
        topic: "repo",
        summary: "read, save or delete a repository specification",
        usage: "repo [-o] [-i] [-d] [NAME]",
        detail: "Reads a repository form with `-o`, saves one from standard input with `-i`, or deletes one with `-d`. Saving or deleting needs a super user. A saved repository is a bare repository on the server.",
    },
    CommandDoc {
        topic: "repos",
        summary: "list repository specifications",
        usage: "repos [-e PREFIX]",
        detail: "Lists repository names, owners, dates and descriptions. `-e PREFIX` narrows the list by name prefix.",
    },
    CommandDoc {
        topic: "graph",
        summary: "read graph history or objects",
        usage: "graph {log|rev-list|cat-file} -n REPO ...",
        detail: "`log` prints a bounded commit log, `rev-list` prints commit ids, and `cat-file` prints an object or, with `-t`, its type. `-n` names the repository. Log and rev-list accept `-m`, date and path filters; cat-file accepts `-o FILE` for blob output.",
    },
    CommandDoc {
        topic: "init",
        summary: "create or open a repository on the server",
        usage: "init [-n] REPO",
        detail: "Creates the repository record and bare repository when they are absent, or opens an existing repository. A new repository needs repository write access; an existing one needs read access. The repository can then be listed by `repo` and `repos` and cloned by `clone`.",
    },
    CommandDoc {
        topic: "clone",
        summary: "clone a repository into a working copy",
        usage: "clone REPO [TARGET]",
        detail: "Transfers the repository package over the current session, verifies its manifest and pack, installs a local repository under `.fcc/repo.git`, checks out the default branch into TARGET, and saves a matching client specification. Without TARGET the last repository component is used under the current directory. The target must be absent or empty.",
    },
    CommandDoc {
        topic: "fetch",
        summary: "fetch new history into a cloned working copy",
        usage: "fetch [REPO]",
        detail: "Fetches a verified repository package from the named repository, or the clone origin when omitted, into the local repository. Objects are installed, remote-tracking refs advance only on a fast-forward, a clean local branch advances with the working copy, and divergent refs or local commits are reported and left unchanged.",
    },
    CommandDoc {
        topic: "mfa",
        summary: "manage server multi-factor authentication",
        usage: "mfa [status|enroll|confirm|disable] [-u USER] [-c CODE]",
        detail: "`status` reports enrollment and remaining recovery codes, `enroll` prints a new secret and recovery codes, `confirm` activates a pending enrollment, and `disable` removes MFA. `-u` targets another account and needs a super user; `-c` supplies a code. Set `FORCECRAFT_MFA_CODE` or `FCCMFA` for a non-interactive login.",
    },
    CommandDoc {
        topic: "motd",
        summary: "read, set or clear the server notice",
        usage: "motd [-o|-i|-d]",
        detail: "Reads the Message of the Day, or sets it from standard input with `-i` and clears it with `-d`. The message is plain text, not a specification form; it is limited to 8192 bytes and 200 lines, and setting or clearing needs a super user.",
    },
    CommandDoc {
        topic: "aliases",
        summary: "list command aliases",
        usage: "aliases",
        detail: "Lists aliases read from `P4ALIASES` or a home alias file. A working-directory alias file is not loaded, so a repository cannot install an alias. An alias replaces the command word and may add arguments; a cycle stops expansion with an error, and an alias may not invoke a local settings utility.",
    },
    CommandDoc {
        topic: "ignores",
        summary: "list effective ignore patterns",
        usage: "ignores",
        detail: "Lists the ignore patterns that apply here with the file and line that supplied each one. Matching paths are omitted from add, reconcile and status scans.",
    },
    CommandDoc {
        topic: "set",
        summary: "list or edit client variables",
        usage: "set [NAME[=VALUE] | -u NAME]",
        detail: "With no argument, lists the client variables and their source. `NAME=VALUE` writes a value to the settings store and `-u` removes it. Secret values are always shown as hidden.",
    },
    CommandDoc {
        topic: "tickets",
        summary: "list ticket metadata",
        usage: "tickets [-a]",
        detail: "Lists stored tickets with server, user, expiry and backend. Ticket values are never printed. `-a` includes other users' tickets.",
    },
    CommandDoc {
        topic: "trust",
        summary: "pin, list or remove TLS certificates",
        usage: "trust [-y] [-l] [-d]",
        detail: "Without a flag, prints the server certificate fingerprint for review. `-y` accepts and pins it, `-l` lists pins and `-d` removes the pin for this server.",
    },
    CommandDoc {
        topic: "help",
        summary: "show global help or one topic",
        usage: "help [TOPIC]",
        detail: "With no topic, prints the concise global summary. With a command or topic name, prints that topic. `commands`, `administration` and `filetypes` describe the wider surface.",
    },
    CommandDoc {
        topic: "version",
        summary: "print the client version",
        usage: "version",
        detail: "Prints the ForceCraft client version.",
    },
];

/// Map an accepted command spelling to the canonical command name. Option
/// validation and refusal text use the canonical name, while messages keep the
/// spelling the user typed.
fn canonical_command(command: &str) -> &str {
    match command {
        "open" => "edit",
        "blame" => "annotate",
        "changelist" => "change",
        "changelists" => "changes",
        "workspace" => "client",
        "workspaces" => "clients",
        "rec" => "reconcile",
        "rename" => "move",
        "update" => "sync",
        other => other,
    }
}

/// Map every accepted command spelling to the topic that owns its help text.
fn canonical_help_topic(topic: &str) -> &str {
    canonical_command(topic)
}

fn command_doc(topic: &str) -> Option<&'static CommandDoc> {
    let canonical = canonical_help_topic(topic);
    COMMAND_DOCS.iter().find(|doc| doc.topic == canonical)
}

const CLIENT_TOPICS: &[&str] = &[
    "info", "files", "fstat", "print", "sync", "update", "add", "edit", "open",
    "delete", "move", "rename", "opened", "submit", "revert", "diff", "diff2",
    "annotate", "blame", "filelog", "grep", "sizes", "attribute", "status", "reconcile",
    "rec", "clean", "flush", "where", "have", "dirs", "cstat", "changes",
    "changelists", "describe", "change", "changelist", "integrate", "integrated",
    "interchanges", "istat", "copy", "merge", "resolve", "resolved", "lock",
    "unlock", "reopen", "shelve", "unshelve", "reshelve", "resubmit", "unsubmit",
    "populate", "prune", "switch", "undo", "fix", "fixes", "review", "reviews",
    "search", "search-status", "review-create", "review-comment", "review-state",
    "review-list",
    "list", "tag", "labelsync", "logger", "login", "login2", "logout", "passwd",
    "client", "workspace", "clients", "workspaces", "user", "users", "group",
    "groups", "label", "labels", "branch", "branches", "depot", "depots",
    "stream", "streams", "server", "servers", "job", "jobs", "spec",
    "streamspec", "streamlog", "aliases", "ignores", "set", "tickets", "trust",
    "motd", "help", "version",
];

const ADMIN_TOPICS: &[&str] = &[
    "admin", "archive", "restore", "configure", "counter", "counters", "dbstat",
    "key", "keys", "monitor", "property", "protect", "protects", "triggers",
    "typemap", "unload", "reload", "unloaded", "verify", "journalcopy", "pull",
    "push", "mfa", "journals", "logtail", "logparse", "logstat", "logschema",
    "logappend", "logrotate", "diskspace", "dbverify", "dbschema", "lockstat",
    "storage", "upgrades", "ping", "heartbeat", "topology", "bgtask",
    "cachepurge", "renameclient", "renameuser", "jobspec", "license",
    "search-rebuild", "hosted-ops",
    "obliterate", "extension", "ldap", "ldaps", "ldapsync", "failover",
    "failback", "broker",
];

const DVCS_TOPICS: &[&str] = &["repo", "repos", "graph", "init", "clone", "fetch"];

/// Topics that are meaningful only as help, not as commands.
const HELP_ONLY_TOPICS: &[&str] = &["commands", "administration", "filetypes", "dvcs"];

fn is_help_only_topic(topic: &str) -> bool {
    HELP_ONLY_TOPICS.contains(&topic)
}

fn write_command_line(text: &mut String, topic: &str) {
    use std::fmt::Write as _;
    if let Some(doc) = command_doc(topic) {
        let _ = writeln!(text, "  {:<22} {}", topic, doc.summary);
    }
}

fn render_command_group(text: &mut String, heading: &str, topics: &[&str]) {
    use std::fmt::Write as _;
    let _ = writeln!(text, "{heading}:");
    for topic in topics {
        write_command_line(text, topic);
    }
}

fn commands_help() -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let _ = writeln!(text, "usage: fcc help [command]");
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Show global usage or the usage of one command. The groups below follow the reference command layout."
    );
    let _ = writeln!(text);
    render_command_group(&mut text, "Client commands", CLIENT_TOPICS);
    let _ = writeln!(text);
    render_command_group(&mut text, "Administration commands", ADMIN_TOPICS);
    let _ = writeln!(text);
    render_command_group(&mut text, "Repository (DVCS) commands", DVCS_TOPICS);
    let _ = writeln!(text, "  remote [-o|-i|-d]     manage client-side remote records");
    let _ = writeln!(text, "  remotes               list client-side remote records");
    let _ = writeln!(text, "  zip ARCHIVE           write an internal repository package");
    let _ = writeln!(text, "  unzip ARCHIVE [TARGET] import an internal repository package");
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Run `fcc help <command>` for usage and options, `fcc help administration` for server operation boundaries, and `fcc help filetypes` for the accepted type grammar."
    );
    text
}

fn administration_help() -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let _ = writeln!(text, "usage: fcc help administration");
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Administration commands that exist in this build. Read-only diagnostics need an administrator; mutations need a super user and are audited."
    );
    let _ = writeln!(text);
    render_command_group(&mut text, "Server operations", &["admin", "dbstat", "verify", "monitor", "journalcopy", "pull", "push", "ping", "heartbeat", "topology", "failover", "bgtask"]);
    let _ = writeln!(text);
    render_command_group(
        &mut text,
        "Diagnostics and storage",
        &["journals", "logtail", "logparse", "logstat", "logschema", "diskspace", "dbverify", "dbschema", "lockstat", "storage", "upgrades"],
    );
    let _ = writeln!(text);
    render_command_group(
        &mut text,
        "Log and cache control",
        &["logappend", "logrotate", "cachepurge"],
    );
    let _ = writeln!(text);
    render_command_group(
        &mut text,
        "Identity and account data",
        &["renameclient", "renameuser", "jobspec", "license"],
    );
    let _ = writeln!(text);
    render_command_group(
        &mut text,
        "Directory services",
        &["ldap", "ldaps", "ldapsync"],
    );
    let _ = writeln!(text);
    render_command_group(
        &mut text,
        "Policy, metadata and configuration",
        &["configure", "counter", "counters", "key", "keys", "property", "protect", "protects", "triggers", "typemap"],
    );
    let _ = writeln!(text);
    render_command_group(
        &mut text,
        "Storage and object lifecycle",
        &["archive", "restore", "unload", "reload", "unloaded"],
    );
    let _ = writeln!(text);
    render_command_group(
        &mut text,
        "Accounts, workspaces and depots",
        &["user", "users", "group", "groups", "depot", "depots", "client", "clients", "server", "servers"],
    );
    let _ = writeln!(text);
    render_command_group(&mut text, "Accounts and identity", &["mfa"]);
    let _ = writeln!(text);
    let _ = writeln!(text, "`fcc admin` subcommands that are implemented:");
    for line in [
        "  checkpoint                 write a numbered SQLite checkpoint",
        "  journal                    write a journal snapshot",
        "  gcblobs                    remove unreferenced blobs",
        "  verifyblobs [MANIFEST]     verify a blob manifest",
        "  verifymeta                 compare the store with loaded state",
        "  typemaphistory [-n N]      list or show a saved typemap change",
        "  sysinfo                    report process and metadata counts",
        "  stop | restart             stop the process or request a restart",
        "  quota ...                  list or set user/depot quotas",
    ] {
        let _ = writeln!(text, "{line}");
    }
    let _ = writeln!(text);
    let _ = writeln!(text, "Not available in this build:");
    let _ = writeln!(
        text,
        "  admin resetpassword, updatespecdepot, setldapusers, end-journal, resource-monitor and replica-filter-reconcile return the admin usage text instead of acting."
    );
    let _ = writeln!(
        text,
        "  Refused with a precise reason: obliterate, extension installation or listing, failback, and LDAP write/synchronization jobs. Failover fencing, catch-up, promotion and reverse resync rejoin are explicit operator commands; automatic election and self-promotion are not implemented."
    );
    let _ = writeln!(
        text,
        "  Still outside this build: license enforcement, storage conversion, parallel or compressed checkpoint options, server-side resource monitoring and direct LDAP administration writes. `zip` and `unzip` are refused by the client before a session opens."
    );
    let _ = writeln!(
        text,
        "  `pull` and `push` are replica state transfer, not graph or Git transport. Without a configured peer they report that the service is unavailable; `journalcopy` requires a standby replica."
    );
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Run `fcc help commands` for the supported command list and `fcc help <command>` for one command's exact options."
    );
    text
}

fn filetypes_help() -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let _ = writeln!(text, "usage: fcc help filetypes");
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "A type is `base`, `base+modifiers` or just `+modifiers`. A leading `+` form merges with the current base where the command allows it."
    );
    let _ = writeln!(text);
    let _ = writeln!(text, "Base types:");
    for line in [
        "  text        newline translation; text storage",
        "  binary      raw bytes; no newline translation",
        "  symlink     symbolic link",
        "  apple       Mac resource and data fork",
        "  resource    Mac resource fork",
        "  unicode     text stored as UTF-8",
        "  utf8        text stored as UTF-8",
        "  utf16       UTF-16 client form, UTF-8 storage; accepts utf16be and utf16le",
        "  utf32       UTF-32 client form, UTF-8 storage; accepts utf32be and utf32le",
    ] {
        let _ = writeln!(text, "{line}");
    }
    let _ = writeln!(text);
    let _ = writeln!(text, "Modifiers:");
    for line in [
        "  +k          expand the documented RCS keywords (Id, Header, Author, Date, Change, File, Revision and the UTC forms)",
        "  +ko         expand only Id and Header; other keyword forms stay literal",
        "  +l          exclusive open; a second workspace cannot open the file",
        "  +w          writeable workspace permissions after sync",
        "  +x          executable workspace permissions after sync",
        "  +m          keep the stored modification time on sync",
        "  +F          full content-addressed body; the exact storage form on this server",
        "  +S          keep only the head revision",
        "  +S1..+S3    keep that many revisions; the supported retention range is 1-3",
    ] {
        let _ = writeln!(text, "{line}");
    }
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Keyword expansion applies only to the text-like bases; a `+k` on a binary base does not rewrite raw bytes."
    );
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Every revision body is stored whole under its SHA-256 content address. Identical bodies share one blob; there is no compression or delta chain, so +F is the exact form and +S<n> only prunes older revision records."
    );
    let _ = writeln!(text);
    let _ = writeln!(text, "Refused modifiers:");
    let _ = writeln!(
        text,
        "  +C          compressed storage is not implemented by this content-addressed store"
    );
    let _ = writeln!(
        text,
        "  +D          delta storage is not implemented by this content-addressed store"
    );
    let _ = writeln!(
        text,
        "  +X and +E   need an archive trigger, which this server does not run"
    );
    let _ = writeln!(
        text,
        "  +S0, +S4 or any retention above 3 is outside the supported range"
    );
    let _ = writeln!(
        text,
        "  any other letter is rejected as an unsupported modifier; nothing is stored silently"
    );
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "A literal +C or +D in -t is refused before the file is opened. The historical aliases ctext and cxtext are still accepted as compatibility spellings; their +C token is only the server's type label, never a compression request. Typemap rows keep their spelling on output, and an applied text type may carry that label; the body is still a full blob."
    );
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Aliases (stored in their canonical form; ctext and cxtext carry the display-only +C label):"
    );
    for line in [
        "  xtext       text+x         ktext       text+k",
        "  kxtext      text+kx        ctext       text+C",
        "  cxtext      text+Cx        ltext       text+F",
        "  xltext      text+Fx        xbinary     binary+x",
        "  ubinary     binary+F       uxbinary    binary+Fx",
        "  tempobj     binary+FSw     ctempobj    binary+Sw",
        "  xtempobj    binary+FSwx    uresource   resource+F",
        "  xunicode    unicode+x      xutf16      utf16+x",
        "  xutf16be    utf16be+x      xutf16le    utf16le+x",
        "  xutf32      utf32+x        xutf32be    utf32be+x",
        "  xutf32le    utf32le+x",
    ] {
        let _ = writeln!(text, "{line}");
    }
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Without `-t`, add and reconcile inspect content and permission bits and choose text, binary or text+x. `-t` accepts only the bases and modifiers above; `edit -t auto` and other unknown bases are refused."
    );
    text
}

fn dvcs_help() -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let _ = writeln!(text, "usage: fcc help dvcs");
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Repository specifications, read-only graph queries, init, clone and fetch are available; inside a clone, push moves repository refs."
    );
    let _ = writeln!(text);
    render_command_group(&mut text, "Supported repository commands", DVCS_TOPICS);
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "`pull` and `push` outside a clone are server replica operations listed under administration."
    );
    let _ = writeln!(
        text,
        "`remote` and `remotes` manage client-side remote records without contacting a server. `zip` and `unzip` use the internal `forcecraft-repo-package 1` format locally and refuse unknown markers."
    );
    text
}

fn help_text(topic: Option<&str>) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();

    if let Some(topic) = topic {
        if topic == "commands" {
            return commands_help();
        }
        if topic == "administration" {
            return administration_help();
        }
        if topic == "filetypes" {
            return filetypes_help();
        }
        if topic == "dvcs" {
            return dvcs_help();
        }
        if topic == "help" {
            let _ = writeln!(text, "usage: fcc help [command]");
            let _ = writeln!(text);
            let _ = writeln!(text, "Show global usage or the usage of one command.");
            return text;
        }
        if topic == "version" {
            let _ = writeln!(text, "usage: fcc [global options] version");
            let _ = writeln!(text);
            let _ = writeln!(text, "Print the client version.");
            return text;
        }
        if topic == "shelve" {
            let _ = writeln!(
                text,
                "usage: fcc [global options] shelve [options] [file ...]"
            );
            let _ = writeln!(text);
            let _ = writeln!(text, "Wire command: user-shelve");
            let _ = writeln!(text);
            let _ = writeln!(
                text,
                "  -c CHANGE       target changelist; required for promotion"
            );
            let _ = writeln!(
                text,
                "  -g, --global    promote the existing shelf in -c CHANGE so other"
            );
            let _ = writeln!(
                text,
                "                  users who can read every shelved file may unshelve it"
            );
            let _ = writeln!(
                text,
                "  file operands    shelve only the named open files; other shelf content is kept"
            );
            let _ = writeln!(
                text,
                "  -S, --stream STREAM  shelve the named stream spec instead of files"
            );
            let _ = writeln!(
                text,
                "  -d              delete the shelved files; owner or super user only"
            );
            let _ = writeln!(
                text,
                "  -p, -r, -s, -Af, -As  refused: there is no separate promote, replace,"
            );
            let _ = writeln!(
                text,
                "                  single-file or archive mode beyond -c, -g and -d"
            );
            let _ = writeln!(text);
            let _ = writeln!(
                text,
                "Global shelf promotion is a ForceCraft extension; it is not part of the reference command surface."
            );
            return text;
        }
        if topic == "motd" {
            let _ = writeln!(text, "usage: fcc [global options] motd [ -o | -i | -d ]");
            let _ = writeln!(text);
            let _ = writeln!(text, "Wire command: user-motd");
            let _ = writeln!(text);
            let _ = writeln!(
                text,
                "Read, set or clear the server's Message of the Day. Reading needs an"
            );
            let _ = writeln!(
                text,
                "authenticated session; setting (-i, text on standard input) and clearing"
            );
            let _ = writeln!(
                text,
                "(-d) need a super user. The message is plain text, not a specification"
            );
            let _ = writeln!(
                text,
                "form, and the server limits it to 8192 bytes and 200 lines."
            );
            return text;
        }
        if is_local_utility(topic) && !matches!(topic, "help" | "version" | "trust") {
            match topic {
                "aliases" => {
                    let _ = writeln!(text, "usage: fcc aliases");
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "List the aliases read from P4ALIASES or a home alias file. A"
                    );
                    let _ = writeln!(
                        text,
                        "working-directory alias file is not loaded. An alias replaces the"
                    );
                    let _ = writeln!(
                        text,
                        "command word and may add arguments; expansion stops with an error when"
                    );
                    let _ = writeln!(
                        text,
                        "the names form a cycle or the target is a local settings utility."
                    );
                }
                "ignores" => {
                    let _ = writeln!(text, "usage: fcc ignores");
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "List the ignore patterns that apply here and the file and line that"
                    );
                    let _ = writeln!(
                        text,
                        "supplied each one. Files matching a pattern are left out of add,"
                    );
                    let _ = writeln!(text, "reconcile and status scans.");
                }
                "set" => {
                    let _ = writeln!(text, "usage: fcc set [NAME[=VALUE] | -u NAME]");
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "With no argument, list the client variables and whether each came"
                    );
                    let _ = writeln!(
                        text,
                        "from the command line, the environment, a settings file or a built-in"
                    );
                    let _ = writeln!(
                        text,
                        "default. Secret values are always shown as hidden."
                    );
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "  -u, --unset NAME   remove NAME from the settings store"
                    );
                    let _ = writeln!(
                        text,
                        "NAME=VALUE or NAME VALUE writes NAME to the P4ENVIRO settings file."
                    );
                }
                "tickets" => {
                    let _ = writeln!(text, "usage: fcc tickets [-a]");
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "List the stored tickets for the current user with their server,"
                    );
                    let _ = writeln!(
                        text,
                        "expiry and storage backend. Ticket values are never printed."
                    );
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "  -a, --all      include tickets belonging to other users"
                    );
                }
                "remote" => {
                    let _ = writeln!(
                        text,
                        "usage: fcc [global options] remote [-o|-i|-d] [NAME]"
                    );
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "Manages client-side remote records. `-i` reads a record with Remote, Address, Repo and optional Branch fields from standard input; `-o NAME` prints one; `-d NAME` deletes one. Credentials and address user information are refused. Inside a cloned working copy records live in `.fcc/remotes`; outside, in `~/.fcc/remotes` or `FORCECRAFT_REMOTES`. No command contacts a server."
                    );
                }
                "remotes" => {
                    let _ = writeln!(text, "usage: fcc [global options] remotes");
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "Lists client-side remote records with their address, repository and optional branch. No connection is opened and no local state is changed."
                    );
                }
                "zip" => {
                    let _ = writeln!(text, "usage: fcc [global options] zip ARCHIVE");
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "Writes a ForceCraft repository package from the current clone to ARCHIVE. The internal format is marked `forcecraft-repo-package 1` and carries a manifest and Git pack with a SHA-256 digest. It is not a general ZIP archive, is not encrypted, and carries no credentials, server paths, configuration or hooks. The archive path must not already exist. No connection is opened."
                    );
                }
                "unzip" => {
                    let _ = writeln!(
                        text,
                        "usage: fcc [global options] unzip ARCHIVE [TARGET]"
                    );
                    let _ = writeln!(text);
                    let _ = writeln!(
                        text,
                        "Verifies a `forcecraft-repo-package 1` package and imports it. An absent or empty TARGET becomes a cloned working copy with real files and a local client specification. An existing clone accepts only fast-forward ref updates; conflicting refs are listed and nothing changes. Unknown markers, bad digests, bad sizes and unsafe paths refuse before any write. No connection is opened."
                    );
                }
                _ => {}
            }
            return text;
        }
        if let Some(func) = command_func(topic).filter(|_| topic != "mfa") {
            match command_doc(topic) {
                Some(doc) => {
                    let _ = writeln!(text, "usage: fcc [global options] {}", doc.usage);
                    let _ = writeln!(text);
                    let _ = writeln!(text, "Wire command: {func}");
                    let _ = writeln!(text);
                    let _ = writeln!(text, "{}", doc.detail);
                }
                None => {
                    let _ = writeln!(
                        text,
                        "usage: fcc [global options] {topic} [options] [arguments]"
                    );
                    let _ = writeln!(text);
                    let _ = writeln!(text, "Wire command: {func}");
                }
            }
            if let Some(note) = dvcs_command_note(topic) {
                let _ = writeln!(text);
                let _ = writeln!(text, "{note}");
            }
            if let Some(note) = command_option_help(topic) {
                let _ = writeln!(text);
                let _ = write!(text, "{note}");
            }
            let _ = writeln!(text);
            let _ = writeln!(
                text,
                "Run `fcc help` for global options, `fcc help commands` for the full list, or `fcc help filetypes` for the type grammar."
            );
            return text;
        }
        if topic == "trust" {
            let _ = writeln!(text, "usage: fcc [global options] trust [-y] [-l] [-d]");
            let _ = writeln!(text);
            let _ = writeln!(text, "  -y, --yes      accept and pin the server certificate");
            let _ = writeln!(text, "  -l, --list     list pinned certificates");
            let _ = writeln!(text, "  -d, --delete   remove the pin for this server");
            let _ = writeln!(text);
            let _ = writeln!(
                text,
                "  -i, -n, -r, -f  refused: a pin is learned only from the live TLS"
            );
            let _ = writeln!(
                text,
                "                  handshake, and removal has one mode (-d); no import file,"
            );
            let _ = writeln!(
                text,
                "                  explicit no-trust action or force mode exists"
            );
            return text;
        }
        if topic == "mfa" {
            let _ = writeln!(
                text,
                "usage: fcc [global options] mfa [status|enroll|confirm|disable] [-u USER] [-c CODE]"
            );
            let _ = writeln!(text);
            let _ = writeln!(text, "Wire command: user-mfa");
            let _ = writeln!(text);
            let _ = writeln!(
                text,
                "  status      show whether MFA is enabled and how many recovery codes remain"
            );
            let _ = writeln!(
                text,
                "  enroll      print a new TOTP secret and recovery codes; confirm before it is active"
            );
            let _ = writeln!(
                text,
                "  confirm     activate a pending enrollment with a current TOTP code"
            );
            let _ = writeln!(
                text,
                "  disable     remove MFA; your own account needs -c CODE unless you are a super user"
            );
            let _ = writeln!(text);
            let _ = writeln!(
                text,
                "-u USER names another account and requires a super user. At login, set"
            );
            let _ = writeln!(
                text,
                "FORCECRAFT_MFA_CODE (or FCCMFA) for a non-interactive TOTP answer."
            );
            return text;
        }
    }

    let _ = writeln!(text, "fcc {VERSION} — ForceCraft clean-room client");
    let _ = writeln!(text);
    let _ = writeln!(text, "usage: fcc [global options] <command> [command options] [arguments]");
    let _ = writeln!(text);
    let _ = writeln!(text, "global options (before the command):");
    let _ = writeln!(
        text,
        "  -p, --port ADDR       server as host:port or ssl:host:port (env P4PORT/FCCPORT)"
    );
    let _ = writeln!(text, "  -u, --user NAME       user name (env P4USER/FCCUSER)");
    let _ = writeln!(
        text,
        "  -c, --client NAME     client/workspace name (env P4CLIENT/FCCCLIENT)"
    );
    let _ = writeln!(
        text,
        "  -H, --host NAME       client host reported to the server (env P4HOST)"
    );
    let _ = writeln!(
        text,
        "  -L, --language NAME   English (en) only; other values are refused (#513)"
    );
    let _ = writeln!(
        text,
        "  -r, --retries N       retry a timed-out connection up to N times (0-10)"
    );
    let _ = writeln!(
        text,
        "      --script          refused: this client has no embedded scripting engine"
    );
    let _ = writeln!(
        text,
        "  -d, --cwd PATH        working directory sent to the server"
    );
    let _ = writeln!(
        text,
        "  -P, --password PASS   password for login/passwd (env P4PASSWD/FCCPASSWD)"
    );
    let _ = writeln!(
        text,
        "  -H, --host NAME       client host sent at greeting and in commands (env P4HOST/FCCHOST)"
    );
    let _ = writeln!(
        text,
        "  -r, --retries N       retry a timed-out connection N times, 0-10 (default 0)"
    );
    let _ = writeln!(
        text,
        "  -L, --language NAME   message language: English only (env P4LANGUAGE/FCCLANGUAGE)"
    );
    let _ = writeln!(
        text,
        "      --script          refused: this build has no embedded scripting engine"
    );
    let _ = writeln!(
        text,
        "  -C, --charset NAME    connection text encoding: utf8 or iso8859-1 (latin1)"
    );
    let _ = writeln!(
        text,
        "  -Q, --command-charset NAME  same bounded set; selects the connection marker"
    );
    let _ = writeln!(
        text,
        "      --insecure        accept any TLS certificate (testing only)"
    );
    let _ = writeln!(
        text,
        "      --ca-file PATH    validate the server chain and name against a CA PEM file"
    );
    let _ = writeln!(
        text,
        "      --proxy URL       HTTP CONNECT or SOCKS5 proxy (env FORCECRAFT_PROXY)"
    );
    let _ = writeln!(
        text,
        "      --ticket-store M  ticket storage: file (default) or keyring"
    );
    let _ = writeln!(text, "  -v, --verbose         show wire message names on stderr");
    let _ = writeln!(
        text,
        "  -Mj, --json            one JSON object per output record"
    );
    let _ = writeln!(
        text,
        "  -G, --marshalled       Python-compatible records with named server fields"
    );
    let _ = writeln!(
        text,
        "  -Mg                    marshalled records without requesting named fields"
    );
    let _ = writeln!(
        text,
        "  -z, --tagged, -ztag    field value lines with a blank record separator"
    );
    let _ = writeln!(
        text,
        "  -s, --message-tags     prefix human lines with info, warning, error or data"
    );
    let _ = writeln!(
        text,
        "  -I, --progress         write transfer progress to stderr"
    );
    let _ = writeln!(
        text,
        "  -x, --xargs FILE       read command arguments from FILE, one per line"
    );
    let _ = writeln!(
        text,
        "  -b, --batch-size N     arguments per command when -x is used (default 128)"
    );
    let _ = writeln!(text, "  -h, --help            this help");
    let _ = writeln!(text, "  -V, --version         client version");
    let _ = writeln!(text);
    let _ = writeln!(text, "common commands:");
    let _ = writeln!(text, "  info                  server and client identity");
    let _ = writeln!(
        text,
        "  login [-s]            obtain a ticket; -s shows ticket status"
    );
    let _ = writeln!(text, "  logout                discard the ticket");
    let _ = writeln!(
        text,
        "  passwd [user]         set a password (super user may set another's)"
    );
    let _ = writeln!(
        text,
        "  mfa [status|enroll|confirm|disable]  manage server MFA and recovery codes"
    );
    let _ = writeln!(
        text,
        "  trust [-y|-l|-d]      pin, list, or remove TLS certificate pins"
    );
    let _ = writeln!(text, "  files [path...]       list depot files; --streamviews is refused");
    let _ = writeln!(text, "  fstat [-T fields] [path...]  stat depot files");
    let _ = writeln!(
        text,
        "  print [-q] [-a] [-T trait] [-o file] [--offset N] [--size N] [path...]"
    );
    let _ = writeln!(text, "  sync [-f] [-k] [-n] [-q] [p]  synchronize the workspace");
    let _ = writeln!(
        text,
        "  add|edit|delete [p]   open files for add/edit/delete"
    );
    let _ = writeln!(text, "  opened [path...]      list open files");
    let _ = writeln!(text, "  submit [-c change] [-r] [-d text]  submit open files");
    let _ = writeln!(text, "  revert [-a] [path...] revert open files");
    let _ = writeln!(
        text,
        "  changes [-c client] [-l] [-m max] [path...]  list changelists"
    );
    let _ = writeln!(
        text,
        "  describe [-s|-d|-ds] change  read one changelist"
    );
    let _ = writeln!(
        text,
        "  where|have|dirs       workspace mapping; --graph-only and --streamviews are refused"
    );
    let _ = writeln!(
        text,
        "  unload|reload         archive/restore a workspace, label or stream"
    );
    let _ = writeln!(text, "  clients|users|depots  server inventory");
    let _ = writeln!(text, "  protects              protection table");
    let _ = writeln!(
        text,
        "  motd [-o|-i|-d]       read, set (super) or clear (super) the server notice"
    );
    let _ = writeln!(text);
    let _ = writeln!(text, "spec commands (use -o to print, -i to read stdin):");
    let _ = writeln!(
        text,
        "  client, user, group, change, label, branch, depot, stream,"
    );
    let _ = writeln!(
        text,
        "  server, repo, job, protect, triggers, typemap, configure"
    );
    let _ = writeln!(text);
    let _ = writeln!(text, "repository (DVCS) commands:");
    let _ = writeln!(
        text,
        "  repo [-o|-i|-d]       read, save or delete a repository specification"
    );
    let _ = writeln!(text, "  repos [-e PATTERN]    list repositories");
    let _ = writeln!(
        text,
        "  graph <subcommand>    read graph history or content; -n names the repo"
    );
    let _ = writeln!(
        text,
        "  init, clone           create a repository or clone it into a working copy"
    );
    let _ = writeln!(
        text,
        "  fetch                 fetch new history into a cloned working copy"
    );
    let _ = writeln!(
        text,
        "  remote, remotes       manage or list client-side remote records"
    );
    let _ = writeln!(
        text,
        "  zip, unzip            write or import an internal repository package"
    );
    let _ = writeln!(
        text,
        "  push, pull            clone push; outside a clone replica replication, not Git push/pull"
    );
    let _ = writeln!(text);
    let _ = writeln!(text, "administration:");
    let _ = writeln!(
        text,
        "  admin, key, keys, property, counter, counters, dbstat, verify, monitor"
    );
    let _ = writeln!(text);
    let _ = writeln!(text, "client utilities:");
    let _ = writeln!(text, "  aliases               list command aliases");
    let _ = writeln!(text, "  ignores               list the ignore patterns that apply here");
    let _ = writeln!(text, "  set [NAME[=VALUE]|-u NAME]  list or edit client variables");
    let _ = writeln!(text, "  tickets [-a]          list stored ticket metadata");
    let _ = writeln!(text);
    let _ = writeln!(text, "topics:");
    let _ = writeln!(text, "  fcc help commands      every supported command, grouped");
    let _ = writeln!(text, "  fcc help administration  server operation boundaries");
    let _ = writeln!(text, "  fcc help filetypes     base types, modifiers and aliases");
    let _ = writeln!(text, "  fcc help <command>     usage and options for one command");
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "environment: P4PORT|FCCPORT, P4USER|FCCUSER, P4CLIENT|FCCCLIENT,"
    );
    let _ = writeln!(
        text,
        "             P4HOST|FCCHOST, P4LANGUAGE|FCCLANGUAGE (English only),"
    );
    let _ = writeln!(
        text,
        "             P4PASSWD|FCCPASSWD, P4TICKETS|FCCTICKETS, P4CONFIG|FCCCONFIG,"
    );
    let _ = writeln!(
        text,
        "             P4HOST|FCCHOST (reported client host),"
    );
    let _ = writeln!(
        text,
        "             P4LANGUAGE|FCCLANGUAGE (English only; other values are refused),"
    );
    let _ = writeln!(
        text,
        "             P4CHARSET|FCCCHARSET (utf8 or iso8859-1; other values are refused),"
    );
    let _ = writeln!(
        text,
        "             P4ALIASES|FCCALIASES, P4IGNORE|FCCIGNORE,"
    );
    let _ = writeln!(
        text,
        "             FORCECRAFT_TICKET_STORE (file|keyring),"
    );
    let _ = writeln!(
        text,
        "             P4ENVIRO|FCCENVIRO, FORCECRAFT_TRUST (pin store),"
    );
    let _ = writeln!(
        text,
        "             FORCECRAFT_CA_FILE (CA-chain validation),"
    );
    let _ = writeln!(
        text,
        "             FORCECRAFT_PROXY (HTTP CONNECT or SOCKS5 proxy)"
    );
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "Every p4-style variable has an interchangeable FCC spelling (the FCC form"
    );
    let _ = writeln!(
        text,
        "wins when both are set). P4CONFIG selects a per-directory settings file"
    );
    let _ = writeln!(
        text,
        "(default .p4config, .fccconfig also accepted), searched upward from the"
    );
    let _ = writeln!(
        text,
        "working directory. P4ENVIRO names a stored settings file. Explicit options"
    );
    let _ = writeln!(text, "and environment variables override both.");
    text
}

fn print_help(topic: Option<&str>, out: &mut impl Write) {
    let text = help_text(topic);
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn unique_dir(tag: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "fcc-move-{tag}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn print_output_option_is_split_from_server_operands() {
        let (args, output, range) =
            parse_print_output(&strings(&["-q", "-o", "out.bin", "//depot/a.bin"])).unwrap();
        assert_eq!(args, strings(&["-q", "//depot/a.bin"]));
        assert_eq!(output.as_deref(), Some("out.bin"));
        assert_eq!(range, None);

        let (args, output, range) =
            parse_print_output(&strings(&["//depot/a.bin"])).unwrap();
        assert_eq!(args, strings(&["//depot/a.bin"]));
        assert_eq!(output, None);
        assert_eq!(range, None);

        assert!(parse_print_output(&strings(&["-o"])).is_err());
    }

    #[test]
    fn print_byte_window_is_removed_from_server_arguments() {
        let (args, output, range) = parse_print_output(&strings(&[
            "--offset",
            "4",
            "--size=3",
            "//depot/a.bin",
        ]))
        .unwrap();
        assert_eq!(args, strings(&["//depot/a.bin"]));
        assert_eq!(output, None);
        assert_eq!(range, Some(PrintRange { offset: 4, size: Some(3) }));

        let (_, _, range) =
            parse_print_output(&strings(&["--size", "10", "//depot/a.bin"])).unwrap();
        assert_eq!(range, Some(PrintRange { offset: 0, size: Some(10) }));

        let error = parse_print_output(&strings(&["--offset", "-1", "//depot/a"])).unwrap_err();
        assert!(error.contains("non-negative byte count"), "{error}");

        let error =
            parse_print_output(&strings(&["--offset", "1", "-T", "mode", "//depot/a"]))
                .unwrap_err();
        assert!(error.contains("cannot be combined with -T"), "{error}");
    }

    #[test]
    fn move_arguments_skip_option_values_and_take_the_last_two_paths() {
        let parsed = parse_move_command(&strings(&[
            "-c", "42", "-t", "text", "-f", "old.txt", "new.txt",
        ]))
        .unwrap();
        assert_eq!(parsed.from, "old.txt");
        assert_eq!(parsed.to, "new.txt");
        assert!(parsed.force);
        assert_eq!(parsed.change.as_deref(), Some("42"));
        assert_eq!(parsed.filetype.as_deref(), Some("text"));

        let parsed =
            parse_move_command(&strings(&["-n", "-k", "src/a.c", "src/b.c"])).unwrap();
        assert!(parsed.preview);
        assert!(parsed.keep_local);

        let parsed = parse_move_command(&strings(&["one", "two", "three"])).unwrap();
        assert_eq!(parsed.from, "two");
        assert_eq!(parsed.to, "three");
    }

    #[test]
    fn move_arguments_after_double_dash_are_paths() {
        let parsed =
            parse_move_command(&strings(&["-f", "--", "-weird-name", "target"])).unwrap();
        assert!(parsed.force);
        assert_eq!(parsed.from, "-weird-name");
        assert_eq!(parsed.to, "target");
        assert!(parse_move_command(&strings(&["only-one"])).is_err());
        assert!(parse_move_command(&strings(&["-c"])).is_err());
    }

    #[test]
    fn relative_paths_resolve_against_the_session_cwd() {
        assert_eq!(
            session_local_path("/work", "a/b.txt"),
            PathBuf::from("/work/a/b.txt")
        );
        assert_eq!(
            session_local_path("/work", "/tmp/b.txt"),
            PathBuf::from("/tmp/b.txt")
        );
    }

    #[test]
    fn a_moved_file_is_renamed_and_handles_existing_destinations() {
        let dir = unique_dir("rename");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"source").unwrap();

        workspace::move_file(&dir.join("a.txt"), &dir.join("sub/b.txt"), false).unwrap();
        assert!(!dir.join("a.txt").exists());
        assert_eq!(std::fs::read(dir.join("sub/b.txt")).unwrap(), b"source".to_vec());

        std::fs::write(dir.join("a.txt"), b"new source").unwrap();
        std::fs::write(dir.join("sub/b.txt"), b"old target").unwrap();
        let error =
            workspace::move_file(&dir.join("a.txt"), &dir.join("sub/b.txt"), false).unwrap_err();
        assert!(error.contains("destination already exists"), "{error}");
        assert!(dir.join("a.txt").exists());

        workspace::move_file(&dir.join("a.txt"), &dir.join("sub/b.txt"), true).unwrap();
        assert!(!dir.join("a.txt").exists());
        assert_eq!(std::fs::read(dir.join("sub/b.txt")).unwrap(), b"new source".to_vec());

        let missing = workspace::move_file(&dir.join("missing"), &dir.join("x"), false)
            .unwrap_err();
        assert!(missing.contains("source file not found"), "{missing}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cli_ui_routes_lines_text_and_debug_by_stream() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        {
            let mut ui = CliUi::new(&mut out, &mut err, false);
            ui.line("normal line", false);
            ui.line("error line", true);
            ui.text(b"raw content\n");
            ui.debug("wire trace");
        }
        assert_eq!(out, b"normal line\nraw content\n");
        assert_eq!(err, b"error line\nwire trace\n");
    }

    #[test]
    fn help_version_and_no_command_write_only_to_stdout() {
        for args in [
            &["--help"][..],
            &["-h"][..],
            &["help"][..],
            &["-V"][..],
            &["version"][..],
            &[][..],
        ] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&strings(args), &mut out, &mut err);
            assert!(!out.is_empty(), "{args:?} wrote no stdout");
            assert!(
                err.is_empty(),
                "{args:?} wrote to stderr: {}",
                String::from_utf8_lossy(&err)
            );
            if !args.is_empty() {
                assert_eq!(code, 0, "{args:?}");
            }
        }
    }

    #[test]
    fn unknown_command_and_bad_option_write_only_to_stderr() {
        for args in [&["definitely-not-a-command"][..], &["-p"][..]] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&strings(args), &mut out, &mut err);
            assert_eq!(code, 1, "{args:?}");
            assert!(out.is_empty(), "{args:?} wrote to stdout");
            let text = String::from_utf8_lossy(&err);
            assert!(text.starts_with("fcc: "), "{args:?}: {text}");
        }
    }

    #[test]
    fn command_aliases_keep_their_wire_commands() {
        for (alias, wire) in [
            ("changelist", "user-change"),
            ("changelists", "user-changelists"),
            ("workspace", "user-workspace"),
            ("workspaces", "user-workspaces"),
            ("rename", "user-rename"),
            ("rec", "user-rec"),
            ("update", "user-update"),
            ("blame", "user-annotate"),
            ("flush", "user-flush"),
            ("grep", "user-grep"),
            ("review", "user-review"),
            ("reviews", "user-reviews"),
        ] {
            assert_eq!(command_func(alias), Some(wire), "alias {alias}");
        }

        // The canonical spellings remain the ones the server names directly.
        assert_eq!(command_func("change"), Some("user-change"));
        assert_eq!(command_func("reconcile"), Some("user-reconcile"));
        assert_eq!(command_func("move"), Some("user-move"));
        assert_eq!(command_func("client"), Some("user-client"));
        assert_eq!(command_func("clients"), Some("user-clients"));
        assert_eq!(command_func("mfa"), Some("user-mfa"));
    }

    #[test]
    fn hosted_search_and_review_aliases_map_only_to_their_custom_functions() {
        for (alias, wire) in [
            ("search", "user-search"),
            ("search-status", "user-searchstatus"),
            ("search-rebuild", "user-searchrebuild"),
            ("review-create", "user-reviewcreate"),
            ("review-comment", "user-reviewcomment"),
            ("review-state", "user-reviewstate"),
            ("review-list", "user-reviewlist"),
            ("hosted-ops", "user-hostedops"),
        ] {
            assert_eq!(command_func(alias), Some(wire), "alias {alias}");
            let help = help_text(Some(alias));
            assert!(help.contains(&format!("Wire command: {wire}")), "help {alias}");
            assert!(command_doc(alias).is_some(), "doc {alias}");
        }
        // The local review commands keep their original wire functions.
        assert_eq!(command_func("grep"), Some("user-grep"));
        assert_eq!(command_func("review"), Some("user-review"));
        assert_eq!(command_func("reviews"), Some("user-reviews"));
    }

    #[test]
    fn shelve_help_documents_the_global_promotion_extension() {
        let text = help_text(Some("shelve"));
        assert!(text.contains("Wire command: user-shelve"), "{text}");
        assert!(text.contains("-g, --global"), "{text}");
        assert!(text.contains("ForceCraft extension"), "{text}");
        assert!(text.contains("other"), "{text}");
        assert_eq!(command_func("shelve"), Some("user-shelve"));
    }

    #[test]
    fn shelved_spelling_stays_unknown_and_changes_minus_s_is_supported() {
        assert_eq!(command_func("shelved"), None, "no new command alias");

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(&strings(&["shelved"]), &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(out.is_empty(), "an unknown command wrote to stdout");
        assert_eq!(
            String::from_utf8_lossy(&err),
            "fcc: unknown command 'shelved'; run `fcc help` for the command list\n"
        );

        let help = help_text(Some("changes"));
        assert!(help.contains("Wire command: user-changes"), "{help}");
        assert!(
            help.contains("use `changes -s shelved` to list shelved changes"),
            "{help}"
        );
        assert!(command_option_help("changes").unwrap_or_default().contains("-s STATUS"));
    }

    #[test]
    fn shelf_help_documents_subsets_and_stream_specs() {
        let options = command_option_help("shelve").unwrap_or_default();
        assert!(options.contains("FILE ..."), "{options}");
        assert!(options.contains("other shelf content"), "{options}");
        assert!(options.contains("-S, --stream STREAM"), "{options}");
        let unshelve = command_option_help("unshelve").unwrap_or_default();
        assert!(unshelve.contains("FILE ..."), "{unshelve}");
        assert!(unshelve.contains("keeping the rest on the shelf"), "{unshelve}");
        assert!(unshelve.contains("-S, --stream STREAM"), "{unshelve}");
        let docs = COMMAND_DOCS
            .iter()
            .find(|doc| doc.topic == "shelve")
            .expect("shelve doc");
        assert!(docs.usage.contains("-S STREAM"), "{}", docs.usage);
        assert!(docs.detail.contains("FILE operands"), "{}", docs.detail);
    }

    #[test]
    fn spec_command_aliases_are_recognized() {
        for command in [
            "change",
            "changelist",
            "client",
            "workspace",
            "user",
            "group",
            "label",
            "branch",
            "depot",
            "stream",
            "server",
            "repo",
            "job",
            "jobspec",
            "spec",
            "protect",
            "triggers",
            "typemap",
            "configure",
            "attribute",
            "motd",
        ] {
            assert!(is_spec_command(command), "{command} is not a spec command");
        }
        assert_eq!(command_func("changelist"), Some("user-change"));
    }

    #[test]
    fn motd_help_documents_the_extension_and_the_empty_read_note() {
        assert_eq!(command_func("motd"), Some("user-motd"));
        assert!(is_spec_command("motd"));
        let text = help_text(Some("motd"));
        assert!(text.contains("usage: fcc [global options] motd"), "{text}");
        assert!(text.contains("super user"), "{text}");
        assert!(text.contains("8192 bytes and 200 lines"), "{text}");
        assert!(MOTD_EMPTY_NOTE.contains("No Message of the Day is set"));
        let all = help_text(None);
        assert!(all.contains("motd [-o|-i|-d]"), "{all}");

        let mut out = Vec::new();
        write_motd(&mut out, OutputOptions::default(), "hello");
        assert_eq!(out, b"hello\n");

        let mut out = Vec::new();
        write_motd(
            &mut out,
            OutputOptions {
                format: Format::Json,
                ..OutputOptions::default()
            },
            "hello",
        );
        let json = String::from_utf8_lossy(&out);
        assert!(json.contains("\"data\""), "{json}");
        assert!(json.contains("hello"), "{json}");
    }

    #[test]
    fn alias_help_names_the_wire_command_and_unknown_topics_fail() {
        for (alias, wire) in [
            ("changelist", "user-change"),
            ("workspaces", "user-workspaces"),
            ("rename", "user-rename"),
            ("rec", "user-rec"),
            ("update", "user-update"),
        ] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&strings(&["help", alias]), &mut out, &mut err);
            assert_eq!(code, 0, "help {alias}");
            assert!(err.is_empty(), "help {alias}: {}", String::from_utf8_lossy(&err));
            let text = String::from_utf8_lossy(&out);
            assert!(text.contains(&format!("Wire command: {wire}")), "{text}");
        }

        for (topic, usage) in [
            ("help", "usage: fcc help [command]"),
            ("version", "usage: fcc [global options] version"),
            ("trust", "usage: fcc [global options] trust"),
        ] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&strings(&["help", topic]), &mut out, &mut err);
            assert_eq!(code, 0, "help {topic}");
            assert!(err.is_empty(), "help {topic}");
            let text = String::from_utf8_lossy(&out);
            assert!(text.contains(usage), "help {topic}: {text}");
        }

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(&strings(&["help", "not-a-command"]), &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(out.is_empty(), "unknown help topic wrote to stdout");
        let text = String::from_utf8_lossy(&err);
        assert!(
            text.contains("no help for 'not-a-command'"),
            "unclear error: {text}"
        );
    }

    #[test]
    fn help_topic_covers_every_command_in_the_map() {
        // Derived from the command table so a new spelling cannot be added
        // without a help record and a group entry.
        for (topic, wire) in COMMAND_FUNCS {
            assert_eq!(
                command_func(topic),
                Some(*wire),
                "{topic} is missing from the command map"
            );
            let text = help_text(Some(topic));
            assert!(text.contains("usage:"), "help {topic} has no usage: {text}");
            assert!(
                text.contains(&format!("Wire command: {wire}")),
                "help {topic} has no wire command: {text}"
            );
            assert!(
                command_doc(topic).is_some(),
                "help {topic} has no documentation record"
            );
            assert!(
                CLIENT_TOPICS.contains(topic)
                    || ADMIN_TOPICS.contains(topic)
                    || DVCS_TOPICS.contains(topic),
                "help {topic} is not named by a command group"
            );
        }
    }

    #[test]
    fn help_commands_lists_the_supported_groups_and_names() {
        let text = help_text(Some("commands"));
        for heading in [
            "Client commands:",
            "Administration commands:",
            "Repository (DVCS) commands:",
        ] {
            assert!(text.contains(heading), "missing {heading}: {text}");
        }
        for topic in CLIENT_TOPICS
            .iter()
            .chain(ADMIN_TOPICS.iter())
            .chain(DVCS_TOPICS.iter())
        {
            assert!(
                text.lines()
                    .any(|line| line.trim_start().starts_with(&format!("{topic} "))),
                "grouped list does not name {topic}: {text}"
            );
            assert!(
                command_doc(topic).is_some(),
                "grouped topic {topic} has no documentation record"
            );
        }
        for listed in [
            "remote [-o|-i|-d]",
            "remotes",
            "zip ARCHIVE",
            "unzip ARCHIVE [TARGET]",
        ] {
            assert!(text.contains(listed), "commands list omits {listed}: {text}");
        }
    }

    #[test]
    fn help_administration_names_supported_and_missing_server_areas() {
        let text = help_text(Some("administration"));
        for supported in [
            "admin", "checkpoint", "journal", "gcblobs", "verifyblobs",
            "verifymeta", "typemaphistory", "sysinfo", "quota", "dbstat",
            "monitor", "property", "typemap", "unload", "reload", "verify",
            "pull", "push", "journals", "logtail", "logstat", "logschema",
            "diskspace", "dbverify", "dbschema", "lockstat", "storage",
            "upgrades", "ping", "heartbeat", "topology", "bgtask", "cachepurge",
            "renameclient", "renameuser", "jobspec", "license", "ldap", "ldaps",
            "ldapsync",
        ] {
            assert!(text.contains(supported), "administration omits {supported}: {text}");
        }
        assert!(text.contains("Not available in this build"), "{text}");
        for missing in [
            "resetpassword", "updatespecdepot", "setldapusers", "end-journal",
            "resource-monitor", "replica-filter-reconcile", "LDAP",
            "obliterate", "failover", "topology", "storage conversion",
        ] {
            assert!(text.contains(missing), "administration omits missing area {missing}: {text}");
        }
        assert!(
            text.contains("not graph or Git transport"),
            "replication boundary missing: {text}"
        );

        let admin = help_text(Some("admin"));
        assert!(!admin.contains("resetpassword"), "{admin}");
        assert!(!admin.contains("updatespecdepot"), "{admin}");
        assert!(admin.contains("quota"), "{admin}");
    }

    #[test]
    fn help_filetypes_covers_bases_modifiers_and_aliases() {
        let text = help_text(Some("filetypes"));
        for base in [
            "text", "binary", "symlink", "apple", "resource", "unicode",
            "utf8", "utf16", "utf16be", "utf16le", "utf32", "utf32be",
            "utf32le",
        ] {
            assert!(text.contains(base), "filetypes omits base {base}: {text}");
        }
        for modifier in ["+k", "+ko", "+l", "+w", "+x", "+m", "+F", "+S"] {
            assert!(
                text.contains(modifier),
                "filetypes omits modifier {modifier}: {text}"
            );
        }
        for refused in [
            "+C          compressed storage is not implemented",
            "+D          delta storage is not implemented",
        ] {
            assert!(text.contains(refused), "filetypes omits refusal {refused}: {text}");
        }
        for alias in ["xtext", "ktext", "kxtext", "tempobj", "uresource", "xutf32le"] {
            assert!(text.contains(alias), "filetypes omits alias {alias}: {text}");
        }
        assert!(text.contains("Refused modifiers"), "{text}");
        assert!(text.contains("+X and +E"), "{text}");
        assert!(text.contains("+S0, +S4"), "retention boundary missing: {text}");
        assert!(text.contains("edit -t auto"), "auto-type boundary missing: {text}");
        assert!(
            text.contains("Every revision body is stored whole under its SHA-256 content address"),
            "storage semantics missing: {text}"
        );
        assert!(
            text.contains("no compression or delta chain"),
            "storage model missing: {text}"
        );
        assert!(
            !text.contains("store a compressed copy per revision")
                && !text.contains("accepted for compatibility; storage stays"),
            "compression is overstated: {text}"
        );
    }

    #[test]
    fn filetype_argument_bases_are_lowercased() {
        let mut args = strings(&["-t", "BINARY+W", "file.txt"]);
        normalize_filetype_arguments("add", &mut args);
        assert_eq!(args, strings(&["-t", "binary+W", "file.txt"]));

        let mut args = strings(&["-t", "XTEXT", "file.txt"]);
        normalize_filetype_arguments("reopen", &mut args);
        assert_eq!(args, strings(&["-t", "xtext", "file.txt"]));

        let mut args = strings(&["-t", "+X", "file.txt"]);
        normalize_filetype_arguments("edit", &mut args);
        assert_eq!(args, strings(&["-t", "+X", "file.txt"]));

        let mut args = strings(&["-t", "mainline", "stream"]);
        normalize_filetype_arguments("stream", &mut args);
        assert_eq!(args, strings(&["-t", "mainline", "stream"]));
    }

    #[test]
    fn help_per_command_names_the_implemented_options() {
        let cases: &[(&str, &[&str])] = &[
            ("add", &["-c CHANGE", "-n", "-t TYPE"]),
            ("print", &["-q", "-a", "-o FILE"]),
            ("fstat", &["-T FIELDS", "-Oa"]),
            ("files", &["-e", "-m MAX"]),
            ("submit", &["-d TEXT", "-c CHANGE", "-r"]),
            ("sync", &["-f", "-k", "-n", "-q"]),
            ("opened", &["-a", "-C CLIENT", "-c CHANGE"]),
            ("changes", &["-s STATUS", "-l", "-m MAX"]),
            ("unshelve", &["-s CHANGE", "-c CHANGE"]),
            ("resolve", &["-ay", "-at", "-am", "-as", "-af"]),
            ("graph", &["log|rev-list|cat-file", "-n REPO"]),
            ("admin", &["checkpoint", "quota", "typemaphistory"]),
            ("repo", &["-o", "-i", "-d"]),
            ("push", &["FORCECRAFT_EDGE"]),
            ("pull", &["FORCECRAFT_MASTER"]),
            ("logappend", &["only the audit log is configured", "JSON audit record"]),
        ];
        for (topic, expected) in cases {
            let text = help_text(Some(topic));
            for needle in *expected {
                assert!(text.contains(needle), "help {topic} misses {needle}: {text}");
            }
        }
    }

    #[test]
    fn help_topics_are_local_and_do_not_connect() {
        // Port 1 is not a server. Every help path must return before opening a
        // socket, so an unreachable address cannot make these fail.
        for topic in [
            "commands", "administration", "filetypes", "dvcs", "add", "files",
            "admin", "repo", "init", "remote", "not-a-command",
        ] {
            let args = strings(&["-p", "127.0.0.1:1", "help", topic]);
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&args, &mut out, &mut err);
            if topic == "not-a-command" {
                assert_eq!(code, 1);
                assert!(out.is_empty());
                assert!(String::from_utf8_lossy(&err).contains("no help for"));
            } else {
                assert_eq!(code, 0, "help {topic}");
                assert!(
                    err.is_empty(),
                    "help {topic}: {}",
                    String::from_utf8_lossy(&err)
                );
                assert!(!out.is_empty(), "help {topic} wrote nothing");
            }
        }
    }

    #[test]
    fn help_documents_client_option_and_language_boundaries() {
        let text = help_text(None);
        for expected in [
            "-H, --host NAME",
            "-L, --language NAME",
            "-r, --retries N",
            "--script",
            "P4HOST|FCCHOST",
            "P4LANGUAGE|FCCLANGUAGE (English only)",
        ] {
            assert!(text.contains(expected), "missing {expected} in {text}");
        }
        let page = help_text(Some("commands"));
        for topic in ["commands", "administration", "filetypes"] {
            assert!(page.contains(topic), "{page}");
        }
    }

    #[test]
    fn global_help_flag_ignores_a_following_word() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(&strings(&["-h", "changelist"]), &mut out, &mut err);
        assert_eq!(code, 0);
        assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("global options (before the command)"), "{text}");
        assert!(!text.contains("Wire command:"), "{text}");
    }

    #[test]
    fn attached_and_clustered_global_options_are_accepted() {
        let (opts, command, args) = parse_args(&strings(&[
            "-pssl:example:1666",
            "-ualice",
            "-cmyws",
            "-d/work",
            "-Psecret",
            "-vV",
            "info",
        ]))
        .unwrap();
        assert_eq!(opts.port, "ssl:example:1666");
        assert!(opts.port_cli);
        assert_eq!(opts.user.as_deref(), Some("alice"));
        assert_eq!(opts.client.as_deref(), Some("myws"));
        assert_eq!(opts.cwd.as_deref(), Some("/work"));
        assert_eq!(opts.password.as_deref(), Some("secret"));
        assert!(opts.verbose);
        assert!(opts.version);
        assert!(!opts.help);
        assert_eq!(command.as_deref(), Some("info"));
        assert!(args.is_empty());

        let (opts, command, _) = parse_args(&strings(&[
            "--port=ssl:example:1666",
            "--user=bob",
            "--client=other",
            "--cwd=/tmp",
            "--password=pw",
            "--insecure",
            "info",
        ]))
        .unwrap();
        assert_eq!(opts.port, "ssl:example:1666");
        assert_eq!(opts.user.as_deref(), Some("bob"));
        assert_eq!(opts.client.as_deref(), Some("other"));
        assert_eq!(opts.cwd.as_deref(), Some("/tmp"));
        assert_eq!(opts.password.as_deref(), Some("pw"));
        assert!(opts.insecure);
        assert_eq!(command.as_deref(), Some("info"));

        // A value-taking letter ends the cluster and takes the rest of it.
        let (opts, command, _) = parse_args(&strings(&["-vkp1666", "info"])).unwrap();
        assert!(opts.verbose);
        assert!(opts.insecure);
        assert_eq!(opts.port, "1666");
        assert!(opts.port_cli);
        assert_eq!(command.as_deref(), Some("info"));

        // If nothing follows it in the cluster, the next argument is the value.
        let (opts, command, _) = parse_args(&strings(&["-kvp", "1666", "info"])).unwrap();
        assert!(opts.verbose);
        assert!(opts.insecure);
        assert_eq!(opts.port, "1666");
        assert_eq!(command.as_deref(), Some("info"));
    }

    #[test]
    fn host_option_and_environment_set_the_reported_host() {
        let (opts, command, _) = parse_args(&strings(&[
            "-H",
            "build-01.example",
            "-r",
            "3",
            "info",
        ]))
        .unwrap();
        assert_eq!(opts.host.as_deref(), Some("build-01.example"));
        assert_eq!(opts.retries, 3);
        assert_eq!(command.as_deref(), Some("info"));

        let (opts, _, _) = parse_args(&strings(&[
            "--host=cli.example",
            "--retries=0",
            "info",
        ]))
        .unwrap();
        assert_eq!(opts.host.as_deref(), Some("cli.example"));
        assert_eq!(opts.retries, 0);

        let (opts, _, _) = parse_args(&strings(&["-vHcluster.example", "info"])).unwrap();
        assert!(opts.verbose);
        assert_eq!(opts.host.as_deref(), Some("cluster.example"));

        assert_eq!(
            resolve_host(Some("cli.example".to_string()), Some("env.example".to_string()))
                .unwrap(),
            "cli.example"
        );
        assert_eq!(
            resolve_host(None, Some("env.example".to_string())).unwrap(),
            "env.example"
        );
        assert_eq!(resolve_host(None, None).unwrap(), net::hostname());

        for bad in ["", "two words", "tab\there", "line\nbreak"] {
            let error = validate_host_value("-H", bad).unwrap_err();
            assert!(error.contains("-H"), "{bad:?}: {error}");
            assert!(
                error.contains("host name") || error.contains("single host"),
                "{bad:?}: {error}"
            );
        }
    }

    #[test]
    fn retry_count_is_bounded_and_only_timeouts_are_retried() {
        assert_eq!(parse_retry_count("0", "-r").unwrap(), 0);
        assert_eq!(parse_retry_count("10", "-r").unwrap(), 10);
        for bad in ["11", "-1", "many", ""] {
            let error = parse_retry_count(bad, "-r").unwrap_err();
            assert!(error.contains("0 to 10"), "{bad:?}: {error}");
            assert!(error.contains("0 disables"), "{bad:?}: {error}");
        }

        for timeout in [
            "connect example:1666: Connection timed out",
            "read protocol greeting: Resource temporarily unavailable (os error 11)",
            "read from server: operation would block",
        ] {
            assert!(is_retryable_network_timeout(timeout), "{timeout}");
        }
        for fatal in [
            "connect 127.0.0.1:1666: Connection refused",
            "certificate verification failed",
            "unexpected handshake reply 'release'",
        ] {
            assert!(!is_retryable_network_timeout(fatal), "{fatal}");
        }

        // The decision helper is the loop guard: three timeout failures with a
        // limit of two make exactly three attempts and two retries.
        let mut used = 0;
        let mut attempts = 0;
        for _ in 0..3 {
            attempts += 1;
            if retry_action(used, 2, "read protocol greeting: timed out") == RetryAction::Stop {
                break;
            }
            used += 1;
        }
        assert_eq!((attempts, used), (3, 2));

        // A non-retryable failure stops immediately even with a larger limit.
        assert_eq!(
            retry_action(1, 5, "connect: Connection refused"),
            RetryAction::Stop
        );
        assert_eq!(retry_action(0, 0, "read timed out"), RetryAction::Stop);

        let error = command_timeout_error("read from server: timed out".to_string());
        assert!(error.contains("command was already sent"), "{error}");
        assert!(error.contains("not retried"), "{error}");
        assert_eq!(
            command_timeout_error("connection refused".to_string()),
            "connection refused"
        );
    }

    #[test]
    fn observed_language_and_encoding_tokens_keep_original_labels() {
        // The short tokens are compatibility values; the sentences around them
        // are ForceCraft's own wording and are not copied from the observed
        // startup-help or message catalog.
        let help = help_text(None);
        for label in [
            "-L, --language NAME",
            "-C, --charset NAME",
            "-Q, --command-charset NAME",
        ] {
            assert!(help.contains(label), "{label}: {help}");
        }
        assert!(help.contains("English only"), "{help}");
        assert!(help.contains("iso8859-1"), "{help}");
        assert!(help.contains("latin1"), "{help}");

        for value in ["utf8", "UTF-8", "utf-8"] {
            assert_eq!(
                validate_charset_value("-C", value),
                Ok(Charset::Utf8),
                "{value}"
            );
        }
        for value in ["iso8859-1", "ISO-8859-1", "latin1", "latin-1"] {
            assert_eq!(
                validate_charset_value("-C", value),
                Ok(Charset::Iso8859_1),
                "{value}"
            );
        }
        let charset_error = unsupported_charset("-C", "shift_jis");
        assert_eq!(
            charset_error,
            "-C 'shift_jis' is not supported: supported character sets are \
             UTF-8 (utf8) and ISO-8859-1 (iso8859-1, latin1); other encodings \
             are refused (#676)."
        );

        let language_error = unsupported_language("-L", "fr");
        assert!(language_error.contains("English messages only"), "{language_error}");
        assert!(language_error.contains("no translation catalog"), "{language_error}");
        assert!(!language_error.contains("set message language"), "{language_error}");
    }

    #[test]
    fn language_and_script_refusals_are_explicit() {
        for accepted in ["en", "EN", "en_US", "en-US.UTF-8", "C", "POSIX"] {
            validate_language_value("-L", accepted)
                .unwrap_or_else(|error| panic!("{accepted}: {error}"));
        }
        for refused in ["fr", "de_DE", "ja", "klingon"] {
            let error = validate_language_value("-L", refused).unwrap_err();
            assert!(error.contains("English messages only"), "{refused}: {error}");
            assert!(error.contains("no translation catalog"), "{refused}: {error}");
            assert!(error.contains("#513"), "{refused}: {error}");
        }
        let error = validate_language_value("-L", "").unwrap_err();
        assert!(error.contains("needs a language name"), "{error}");

        let error = parse_args(&strings(&["-L", "fr", "info"])).unwrap_err();
        assert!(error.contains("English messages only"), "{error}");
        let error = parse_args(&strings(&["--language", "de", "info"])).unwrap_err();
        assert!(error.contains("English messages only"), "{error}");

        let error = parse_args(&strings(&["--script", "info"])).unwrap_err();
        assert!(error.contains("--script is not supported"), "{error}");
        assert!(error.contains("no scripting engine"), "{error}");
        assert!(error.contains("#513"), "{error}");

        // Both refusals are parse-time, before any connection attempt.
        for args in [&["-L", "fr", "info"][..], &["--script", "info"][..]] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&strings(args), &mut out, &mut err);
            assert_eq!(code, 1, "{args:?}");
            assert!(out.is_empty(), "{args:?} wrote to stdout");
            assert!(
                !String::from_utf8_lossy(&err).contains("Connection refused"),
                "{args:?}: {}",
                String::from_utf8_lossy(&err)
            );
        }
    }

    #[test]
    fn configured_language_is_refused_before_connecting() {
        let dir = unique_dir("language-config");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".p4config"), "P4LANGUAGE=fr\n").unwrap();

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&[
                "-d",
                dir.to_str().expect("utf-8 test path"),
                "-p",
                "127.0.0.1:1",
                "info",
            ]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("P4LANGUAGE 'fr'"), "{text}");
        assert!(text.contains("#513"), "{text}");
        assert!(!text.contains("Connection refused"), "{text}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn help_documents_identity_retry_and_locale_boundaries() {
        let text = help_text(None);
        assert!(text.contains("-H, --host NAME"), "{text}");
        assert!(text.contains("-r, --retries N"), "{text}");
        assert!(text.contains("-L, --language NAME"), "{text}");
        assert!(text.contains("--script"), "{text}");
        assert!(text.contains("P4HOST|FCCHOST"), "{text}");
        assert!(text.contains("P4LANGUAGE|FCCLANGUAGE"), "{text}");
        assert!(text.contains("English only"), "{text}");
        assert!(text.contains("no embedded scripting engine"), "{text}");
    }

    #[test]
    fn ca_file_option_is_parsed_and_conflicts_with_insecure() {
        let (opts, command, _) =
            parse_args(&strings(&["--ca-file", "/etc/forcecraft/ca.pem", "info"])).unwrap();
        assert_eq!(opts.ca_file.as_deref(), Some("/etc/forcecraft/ca.pem"));
        assert_eq!(command.as_deref(), Some("info"));

        let (opts, _, _) =
            parse_args(&strings(&["--ca-file=/tmp/ca.pem", "info"])).unwrap();
        assert_eq!(opts.ca_file.as_deref(), Some("/tmp/ca.pem"));

        let (opts, command, _) =
            parse_args(&strings(&["--proxy", "socks5://127.0.0.1:1080", "info"])).unwrap();
        assert_eq!(opts.proxy.as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(command.as_deref(), Some("info"));

        let (opts, _, _) =
            parse_args(&strings(&["--proxy=http://127.0.0.1:8080", "info"])).unwrap();
        assert_eq!(opts.proxy.as_deref(), Some("http://127.0.0.1:8080"));

        let (opts, command, _) =
            parse_args(&strings(&["--ticket-store", "keyring", "info"])).unwrap();
        assert_eq!(opts.ticket_store.as_deref(), Some("keyring"));
        assert_eq!(command.as_deref(), Some("info"));

        let (opts, _, _) =
            parse_args(&strings(&["--ticket-store=file", "info"])).unwrap();
        assert_eq!(opts.ticket_store.as_deref(), Some("file"));

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&["--ca-file", "/tmp/ca.pem", "--insecure", "info"]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("cannot be combined with a CA file"), "{text}");
    }

    #[test]
    fn global_options_after_the_command_are_arguments() {
        let (opts, command, args) =
            parse_args(&strings(&["-v", "diff", "-du", "//depot/a.txt"])).unwrap();
        assert!(opts.verbose);
        assert_eq!(command.as_deref(), Some("diff"));
        assert_eq!(args, strings(&["-du", "//depot/a.txt"]));

        let (_, command, args) = parse_args(&strings(&["--", "-v", "extra"])).unwrap();
        assert_eq!(command.as_deref(), Some("-v"));
        assert_eq!(args, strings(&["extra"]));
    }

    #[test]
    fn charset_options_accept_supported_sets_and_refuse_others() {
        for (args, expected, flag) in [
            (&["-C", "utf8", "info"][..], Charset::Utf8, true),
            (&["-CUTF-8", "info"][..], Charset::Utf8, true),
            (&["--charset=utf-8", "info"][..], Charset::Utf8, true),
            (&["-Q", "UTF8", "info"][..], Charset::Utf8, false),
            (&["--command-charset", "utf-8", "info"][..], Charset::Utf8, false),
            (&["-C", "iso8859-1", "info"][..], Charset::Iso8859_1, true),
            (&["-Q", "latin1", "info"][..], Charset::Iso8859_1, false),
            (&["--charset=latin-1", "info"][..], Charset::Iso8859_1, true),
            (
                &["--command-charset=ISO-8859-1", "info"][..],
                Charset::Iso8859_1,
                false,
            ),
        ] {
            let (opts, _, _) = parse_args(&strings(args)).unwrap_or_else(|error| {
                panic!("{args:?} should be accepted: {error}")
            });
            if flag {
                assert_eq!(opts.charset, Some(expected), "{args:?}");
                assert_eq!(opts.command_charset, None, "{args:?}");
            } else {
                assert_eq!(opts.command_charset, Some(expected), "{args:?}");
                assert_eq!(opts.charset, None, "{args:?}");
            }
        }

        for (args, flag) in [
            (&["-C", "cp1252", "info"][..], "-C"),
            (&["-Q", "shift_jis", "info"][..], "-Q"),
            (&["--charset=shift_jis", "info"][..], "--charset"),
            (&["--command-charset", "utf-16", "info"][..], "--command-charset"),
        ] {
            let error = parse_args(&strings(args)).unwrap_err();
            assert!(error.contains(flag), "{args:?}: {error}");
            assert!(error.contains("is not supported"), "{args:?}: {error}");
            assert!(error.contains("UTF-8 (utf8)"), "{args:?}: {error}");
            assert!(error.contains("ISO-8859-1 (iso8859-1, latin1)"), "{args:?}: {error}");
            assert!(error.contains("#676"), "{args:?}: {error}");
        }
    }

    #[test]
    fn configured_charset_is_checked_before_connecting() {
        let dir = unique_dir("charset-config");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(".p4config"),
            "P4CHARSET=cp1252\n",
        )
        .unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&[
                "-d",
                dir.to_str().expect("utf-8 test path"),
                "-p",
                "127.0.0.1:1",
                "info",
            ]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("P4CHARSET 'cp1252'"), "{text}");
        assert!(text.contains("ISO-8859-1 (iso8859-1, latin1)"), "{text}");
        assert!(text.contains("#676"), "{text}");
        assert!(
            !text.contains("Connection refused"),
            "the refusal must happen before a connection attempt: {text}"
        );

        // A supported configured name passes validation and reaches the
        // connection attempt; the failure is the unreachable endpoint, not a
        // charset refusal.
        std::fs::write(dir.join(".p4config"), "P4CHARSET=iso8859-1\n").unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&[
                "-d",
                dir.to_str().expect("utf-8 test path"),
                "-p",
                "127.0.0.1:1",
                "info",
            ]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(!text.contains("is not supported"), "{text}");
        assert!(!text.contains("P4CHARSET"), "{text}");
        assert!(text.contains("Connection refused"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_option_values_name_the_option() {
        for (args, flag) in [
            (&["-p"][..], "-p"),
            (&["-u"][..], "-u"),
            (&["-c"][..], "-c"),
            (&["-d"][..], "-d"),
            (&["-P"][..], "-P"),
            (&["-C"][..], "-C"),
            (&["-Q"][..], "-Q"),
            (&["--port"][..], "--port"),
            (&["--user"][..], "--user"),
            (&["--charset"][..], "--charset"),
            (&["--command-charset"][..], "--command-charset"),
            (&["--ca-file"][..], "--ca-file"),
            (&["--proxy"][..], "--proxy"),
            (&["--ticket-store"][..], "--ticket-store"),
            (&["-vp"][..], "-p"),
            (&["-kvP"][..], "-P"),
        ] {
            let error = parse_args(&strings(args)).unwrap_err();
            assert!(error.contains(flag), "{args:?}: {error}");
            assert!(error.contains("needs a value"), "{args:?}: {error}");
        }
    }

    #[test]
    fn unknown_options_and_commands_are_reported_clearly() {
        for (args, expected) in [
            (&["-Z"][..], "unknown global option '-Z'"),
            (&["-vZ"][..], "unknown global option '-Z'"),
            (&["--bogus"][..], "unknown global option '--bogus'"),
            (&["--insecure=1"][..], "option --insecure does not take a value"),
            (
                &["definitely-not-a-command"][..],
                "unknown command 'definitely-not-a-command'",
            ),
        ] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&strings(args), &mut out, &mut err);
            assert_eq!(code, 1, "{args:?}");
            assert!(out.is_empty(), "{args:?} wrote to stdout");
            let text = String::from_utf8_lossy(&err);
            assert!(text.starts_with("fcc: "), "{args:?}: {text}");
            assert!(text.contains(expected), "{args:?}: {text}");
        }
    }

    #[test]
    fn trust_list_and_delete_write_to_stdout_and_failures_are_errors() {
        let dir = unique_dir("trust-output");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trust");
        let pin = "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789";
        std::fs::write(&path, format!("example:1666 {pin}\n")).unwrap();

        let mut out = Vec::new();
        let code = cmd_trust("ssl:example:1666", &path, &strings(&["-l"]), None, &mut out).unwrap();
        assert_eq!(code, 0);
        assert_eq!(
            String::from_utf8_lossy(&out),
            format!("example:1666 {}\n", pin.to_ascii_lowercase())
        );

        let mut out = Vec::new();
        cmd_trust("ssl:example:1666", &path, &strings(&["-d"]), None, &mut out).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out),
            "Removed trust for example:1666.\n"
        );

        let mut out = Vec::new();
        cmd_trust("ssl:example:1666", &path, &strings(&["-d"]), None, &mut out).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out),
            "No trust entry for example:1666.\n"
        );

        let mut out = Vec::new();
        let error = cmd_trust("127.0.0.1:1666", &path, &strings(&[]), None, &mut out).unwrap_err();
        assert!(error.contains("not a TLS address"), "{error}");
        assert!(out.is_empty(), "an error wrote to stdout");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn specification_output_has_exactly_one_trailing_blank_line() {
        let mut out = Vec::new();
        write_spec(&mut out, "Client:\tws\n");
        assert_eq!(out, b"Client:\tws\n\n");

        // Extra newlines from the server must not turn into extra blank lines.
        out.clear();
        write_spec(&mut out, "Client:\tws\n\n\n");
        assert_eq!(out, b"Client:\tws\n\n");

        out.clear();
        write_spec(&mut out, "Client:\tws");
        assert_eq!(out, b"Client:\tws\n\n");
    }

    #[test]
    fn file_content_output_keeps_its_exact_bytes() {
        let mut out = Vec::new();
        write_output(&mut out, "user-graph", "blob without newline");
        assert_eq!(out, b"blob without newline");

        out.clear();
        write_output(&mut out, "user-graph", "blob with newline\n");
        assert_eq!(out, b"blob with newline\n");

        out.clear();
        write_output(&mut out, "user-client", "Client:\tws\n");
        assert_eq!(out, b"Client:\tws\n\n");
    }

    #[test]
    fn fetch_outside_a_clone_refuses_before_connecting() {
        let dir = unique_dir("fetch-outside");
        std::fs::create_dir_all(&dir).unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&[
                "-d",
                dir.to_str().unwrap(),
                "-p",
                "127.0.0.1:1",
                "fetch",
            ]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("must run inside a cloned working copy"), "{text}");
        assert!(!text.contains("Connection refused"), "{text}");

        out.clear();
        err.clear();
        let code = run_and_report(
            &strings(&[
                "-d",
                dir.to_str().unwrap(),
                "-p",
                "127.0.0.1:1",
                "fetch",
                "origin",
            ]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("must run inside a cloned working copy"), "{text}");
        assert!(!text.contains("Connection refused"), "{text}");

        out.clear();
        err.clear();
        let code = run_and_report(
            &strings(&[
                "-d",
                dir.to_str().unwrap(),
                "-p",
                "127.0.0.1:1",
                "fetch",
                "bad name",
            ]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("invalid fetch source 'bad name'"), "{text}");
        assert!(!text.contains("Connection refused"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_commands_validate_local_boundary() {
        let dir = unique_dir("package-boundary");
        std::fs::create_dir_all(&dir).unwrap();
        let dir_s = dir.to_string_lossy().into_owned();
        let archive = dir.join("pkg.fcc");
        let target = dir.join("out");
        let archive_s = archive.to_string_lossy().into_owned();
        let target_s = target.to_string_lossy().into_owned();

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&["-d", &dir_s, "-p", "127.0.0.1:1", "zip", &archive_s]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("must run inside a cloned working copy"), "{text}");
        assert!(!text.contains("Connection refused"), "{text}");
        assert!(!archive.exists());

        std::fs::write(&archive, b"forcecraft-repo-package 99\n\n").unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&["-d", &dir_s, "unzip", &archive_s, &target_s]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("unsupported repository package marker"), "{text}");
        assert!(!target.exists());

        std::fs::remove_file(&archive).unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&["-d", &dir_s, "unzip", &archive_s, &target_s]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("read archive"), "{text}");
        assert!(!target.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_record_shape_is_validated_and_stored_locally() {
        let record = parse_remote_record(
            "Remote: origin\nAddress: ssl:example.invalid:1666\n\
             Repo: //depot/repo/alpha\nBranch: refs/heads/main\n",
        )
        .expect("valid remote record");
        assert_eq!(record.name, "origin");
        assert_eq!(record.address, "ssl:example.invalid:1666");
        assert_eq!(record.repo, "//depot/repo/alpha");
        assert_eq!(record.branch.as_deref(), Some("refs/heads/main"));
        assert!(remote_record_text(&record).contains("Remote:\torigin"));
        assert!(remote_record_text(&record).contains("Address:\tssl:example.invalid:1666"));
        assert!(remote_record_text(&record).contains("Branch:\trefs/heads/main"));

        for (spec, expected) in [
            (
                "Address: example.invalid:1666\nRepo: //depot/repo/alpha\n",
                "missing the Remote: field",
            ),
            (
                "Remote: origin\nRepo: //depot/repo/alpha\n",
                "missing the Address: field",
            ),
            (
                "Remote: origin\nAddress: example.invalid:1666\n",
                "missing the Repo: field",
            ),
            (
                "Remote: origin\nAddress: example.invalid:1666\nRepo: depot/repo\n",
                "invalid Repo 'depot/repo'",
            ),
            (
                "Remote: origin\nAddress: user@example.invalid:1666\n\
                 Repo: //depot/repo/alpha\n",
                "embeds user information",
            ),
            (
                "Remote: origin\nAddress: example.invalid:1666\n\
                 Repo: //depot/repo/alpha\nPassword: hunter2\n",
                "would store a credential",
            ),
            (
                "Remote: origin\nAddress: example.invalid:1666\n\
                 Repo: //depot/repo/alpha\nBranch: master\n",
                "invalid Branch 'master'",
            ),
            (
                "Remote: origin\nAddress: example.invalid:1666\n\
                 Repo: //depot/repo/alpha\nUnknown: value\n",
                "unknown field 'Unknown'",
            ),
            (
                "Remote: bad name\nAddress: example.invalid:1666\n\
                 Repo: //depot/repo/alpha\n",
                "invalid remote name 'bad name'",
            ),
        ] {
            let error = parse_remote_record(spec).expect_err(spec);
            assert!(error.contains(expected), "{spec}: {error}");
        }

        let dir = unique_dir("remote-store");
        std::fs::create_dir_all(dir.join(".fcc")).unwrap();
        std::fs::write(
            dir.join(".fcc/config"),
            "format=1\nrepo=//depot/repo/alpha\ndefault-branch=-\naddress=127.0.0.1:1\nuser=alice\nclient=ws1\n",
        )
        .unwrap();
        let dir_s = dir.to_string_lossy().into_owned();
        let opts = Options::default();
        let mut out = Vec::new();
        let mut input = std::io::Cursor::new(
            b"Remote: origin\nAddress: ssl:example.invalid:1666\nRepo: //depot/repo/alpha\nBranch: refs/heads/main\n".to_vec(),
        );
        cmd_remote(&opts, &dir_s, &strings(&["-i"]), &mut input, &mut out).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("Remote origin saved."));
        assert!(dir.join(".fcc/remotes/origin").is_file());

        let mut out = Vec::new();
        cmd_remote(
            &opts,
            &dir_s,
            &strings(&["-o", "origin"]),
            &mut std::io::empty(),
            &mut out,
        )
        .unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Remote:\torigin"), "{text}");
        assert!(text.contains("Repo:\t//depot/repo/alpha"), "{text}");
        assert!(text.contains("Branch:\trefs/heads/main"), "{text}");

        let mut out = Vec::new();
        cmd_remotes(&opts, &dir_s, &[], &mut out).unwrap();
        assert!(
            String::from_utf8_lossy(&out).contains("origin ssl:example.invalid:1666 //depot/repo/alpha"),
            "{}",
            String::from_utf8_lossy(&out)
        );

        let error = cmd_remote(
            &opts,
            &dir_s,
            &strings(&["-o", "missing"]),
            &mut std::io::empty(),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(error.contains("remote 'missing' is not defined"), "{error}");
        assert!(error.contains("available remotes: origin"), "{error}");

        let mut bad_input = std::io::Cursor::new(
            b"Remote: bad\nAddress: example.invalid:1666\nRepo: //depot/repo/alpha\nPassword: x\n".to_vec(),
        );
        let error = cmd_remote(
            &opts,
            &dir_s,
            &strings(&["-i"]),
            &mut bad_input,
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(error.contains("credential"), "{error}");
        assert!(!dir.join(".fcc/remotes/bad").exists());

        let mut out = Vec::new();
        cmd_remote(
            &opts,
            &dir_s,
            &strings(&["-d", "origin"]),
            &mut std::io::empty(),
            &mut out,
        )
        .unwrap();
        assert!(String::from_utf8_lossy(&out).contains("Remote origin deleted."));
        assert!(!dir.join(".fcc/remotes/origin").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refused_remote_and_package_commands_write_no_local_state() {
        let dir = unique_dir("dvcs-refusal");
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("marker.txt");
        std::fs::write(&marker, "unchanged").unwrap();
        let archive = dir.join("repo.zip");
        let target = dir.join("checkout");
        let dir_arg = dir.to_string_lossy().into_owned();
        let archive_arg = archive.to_string_lossy().into_owned();
        let target_arg = target.to_string_lossy().into_owned();

        let cases = [
            (strings(&["-d", &dir_arg, "zip", &archive_arg]), "must run inside"),
            (
                strings(&["-d", &dir_arg, "unzip", &archive_arg, &target_arg]),
                "read archive",
            ),
        ];
        for (args, expected) in cases {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&args, &mut out, &mut err);
            assert_eq!(code, 1, "{args:?}");
            assert!(out.is_empty(), "{args:?} wrote to stdout");
            assert!(
                String::from_utf8_lossy(&err).contains(expected),
                "{args:?}: {}",
                String::from_utf8_lossy(&err)
            );
        }

        assert_eq!(
            std::fs::read_to_string(&marker).unwrap(),
            "unchanged",
            "an existing local file was changed"
        );
        assert!(!archive.exists(), "a package archive was created");
        assert!(!target.exists(), "an import target was created");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("marker.txt")]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repository_names_use_the_depot_component_rule() {
        assert!(valid_repo_name("//depot/repo/alpha"));
        assert!(valid_repo_name("//depot/alpha"));
        for bad in [
            "",
            "depot/repo",
            "//",
            "//depot",
            "//depot/../alpha",
            "//depot//alpha",
            "//depot/alpha/",
            "//depot/alpha\\beta",
            "//depot/alpha:beta",
        ] {
            assert!(!valid_repo_name(bad), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn init_and_clone_arguments_are_validated_before_connecting() {
        assert_eq!(
            parse_init_args(&strings(&["//depot/repo/alpha"])).unwrap(),
            "//depot/repo/alpha"
        );
        assert_eq!(
            parse_init_args(&strings(&["-n", "//depot/repo/alpha"])).unwrap(),
            "//depot/repo/alpha"
        );
        for bad in [
            strings(&[]),
            strings(&["depot/repo"]),
            strings(&["--force", "//depot/repo/alpha"]),
        ] {
            assert!(parse_init_args(&bad).is_err(), "{bad:?}");
        }
        let (source, target) =
            parse_clone_args(&strings(&["//depot/repo/alpha", "checkout"])).unwrap();
        assert_eq!(source, "//depot/repo/alpha");
        assert_eq!(target.as_deref(), Some("checkout"));
        let (source, target) =
            parse_clone_args(&strings(&["-n", "//depot/repo/alpha"])).unwrap();
        assert_eq!(source, "//depot/repo/alpha");
        assert!(target.is_none());
        assert_eq!(parse_fetch_args(&strings(&[])).unwrap(), None);
        assert_eq!(
            parse_fetch_args(&strings(&["//depot/repo/alpha"])).unwrap(),
            Some("//depot/repo/alpha".to_string())
        );
        assert!(parse_fetch_args(&strings(&["--force"])).is_err());
        assert_eq!(
            parse_fetch_args(&strings(&["origin"])).unwrap(),
            Some("origin".to_string())
        );
        assert!(parse_fetch_args(&strings(&["bad name"])).is_err());
        assert_eq!(parse_push_args(&strings(&[])).unwrap(), None);
        assert_eq!(
            parse_push_args(&strings(&["//depot/repo/beta"])).unwrap(),
            Some("//depot/repo/beta".to_string())
        );
        assert_eq!(
            parse_push_args(&strings(&["origin"])).unwrap(),
            Some("origin".to_string())
        );
        assert!(parse_push_args(&strings(&["--force"])).is_err());
        assert!(parse_push_args(&strings(&["bad name"])).is_err());
        for bad in [
            strings(&[]),
            strings(&["depot/repo"]),
            strings(&["--force", "//depot/repo/alpha"]),
            strings(&["//depot/repo/alpha", "one", "two"]),
        ] {
            assert!(parse_clone_args(&bad).is_err(), "{bad:?}");
        }

        let dir = unique_dir("clone-args");
        std::fs::create_dir_all(&dir).unwrap();
        let occupied = dir.join("occupied");
        std::fs::create_dir_all(&occupied).unwrap();
        std::fs::write(occupied.join("keep.txt"), b"keep").unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&[
                "-d",
                dir.to_str().unwrap(),
                "-p",
                "127.0.0.1:1",
                "clone",
                "//depot/repo/alpha",
                "occupied",
            ]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("not empty"), "{text}");
        assert!(!text.contains("Connection refused"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repository_operands_are_rejected_before_connecting() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&["repo", "-o", "depot/repo"]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(
            text.contains("invalid repository name 'depot/repo'"),
            "{text}"
        );

        out.clear();
        err.clear();
        let code = run_and_report(&strings(&["repo", "-d"]), &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("repository name is required after -d"), "{text}");
    }

    #[test]
    fn repository_input_forms_name_a_valid_repo_field() {
        let input = strings(&["-i"]);
        assert!(repo_validation_error(&input, Some("Repo:\t//depot/repo/alpha\n")).is_none());

        let error = repo_validation_error(&input, Some("Repo:\tnot-a-repo\n"))
            .expect("invalid repository name");
        assert!(error.contains("invalid repository name 'not-a-repo'"), "{error}");

        let error = repo_validation_error(&input, Some("Owner:\tme\n"))
            .expect("missing Repo field");
        assert!(error.contains("missing the Repo: field"), "{error}");

        assert!(repo_validation_error(&strings(&["-d", "//depot/repo/alpha"]), None).is_none());
    }

    #[test]
    fn help_records_the_supported_repository_subset_and_limits() {
        let all = help_text(None);
        assert!(all.contains("repository (DVCS) commands:"), "{all}");
        assert!(all.contains("init, clone"), "{all}");
        assert!(all.contains("remote, remotes"), "{all}");
        assert!(all.contains("zip, unzip"), "{all}");
        assert!(all.contains("replica replication, not Git push/pull"), "{all}");

        let repo = help_text(Some("repo"));
        assert!(repo.contains("user-repo"), "{repo}");
        assert!(repo.contains("super user"), "{repo}");

        let init = help_text(Some("init"));
        assert!(
            init.contains("usage: fcc [global options] init [-n] REPO"),
            "{init}"
        );
        assert!(init.contains("Wire command: user-graph"), "{init}");

        let clone = help_text(Some("clone"));
        assert!(
            clone.contains("usage: fcc [global options] clone REPO [TARGET]"),
            "{clone}"
        );
        assert!(clone.contains("Wire command: user-graph"), "{clone}");

        let fetch = help_text(Some("fetch"));
        assert!(
            fetch.contains("usage: fcc [global options] fetch [REPO]"),
            "{fetch}"
        );
        assert!(fetch.contains("Wire command: user-graph"), "{fetch}");

        let remote = help_text(Some("remote"));
        assert!(remote.contains("remote [-o|-i|-d]"), "{remote}");
        assert!(remote.contains("No command contacts a server"), "{remote}");
        let remotes = help_text(Some("remotes"));
        assert!(remotes.contains("usage: fcc [global options] remotes"), "{remotes}");
        assert!(remotes.contains("No connection is opened"), "{remotes}");

        let zip = help_text(Some("zip"));
        assert!(zip.contains("usage: fcc [global options] zip ARCHIVE"), "{zip}");
        assert!(zip.contains("forcecraft-repo-package 1"), "{zip}");
        assert!(zip.contains("No connection is opened"), "{zip}");

        let unzip = help_text(Some("unzip"));
        assert!(
            unzip.contains("usage: fcc [global options] unzip ARCHIVE [TARGET]"),
            "{unzip}"
        );
        assert!(unzip.contains("fast-forward"), "{unzip}");
        assert!(unzip.contains("Unknown markers"), "{unzip}");

        let push = help_text(Some("push"));
        assert!(push.contains("not a Git repository push"), "{push}");

        let mfa = help_text(Some("mfa"));
        assert!(mfa.contains("user-mfa") || mfa.contains("mfa [status|enroll"), "{mfa}");
        assert!(mfa.contains("FORCECRAFT_MFA_CODE"), "{mfa}");
    }

    #[test]
    fn failover_help_names_operator_steps_and_reconnect_guidance() {
        assert_eq!(command_func("failover"), Some("user-failover"));
        let topic = help_text(Some("failover"));
        for word in [
            "fence", "catchup", "promote", "status", "epoch", "stale-master",
            "reconnect", "brokers", "second promotion", "snapshot", "rejoin",
            "quarantine", "divergent", "discard", "cursor",
        ] {
            assert!(topic.contains(word), "failover help lacks {word}: {topic}");
        }
        let admin = help_text(Some("administration"));
        assert!(admin.contains("failover"), "{admin}");
        assert!(admin.contains("automatic election"), "{admin}");
        let failback = help_text(Some("failback"));
        assert!(
            failback.contains("no demotion or return-to-primary workflow")
                && failback.contains("No state is changed"),
            "failback refusal changed: {failback}"
        );
    }

    #[test]
    fn topology_help_names_the_registry_fields_and_read_only_scope() {
        assert_eq!(command_func("topology"), Some("user-topology"));
        let topic = help_text(Some("topology"));
        for field in ["role", "epoch", "journal cursor", "lag", "health", "stale"] {
            assert!(topic.contains(field), "topology help lacks {field}: {topic}");
        }
        assert!(topic.contains("metadata only"), "{topic}");
        assert!(topic.contains("no write, lock, promotion or fencing"), "{topic}");
    }

    #[test]
    fn machine_and_global_output_options_are_parsed() {
        let (opts, command, args) =
            parse_args(&strings(&["-Mj", "files", "//depot/..."])).unwrap();
        assert_eq!(opts.output.format, Format::Json);
        assert_eq!(command.as_deref(), Some("files"));
        assert_eq!(args, strings(&["//depot/..."]));

        let (opts, _, _) = parse_args(&strings(&["-G", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Marshalled);

        let (opts, _, _) = parse_args(&strings(&["-z", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Tagged);
        assert!(opts.output.tag);

        let (opts, command, _) = parse_args(&strings(&["-ztag", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Tagged);
        assert!(opts.output.tag);
        assert_eq!(command.as_deref(), Some("files"));
        assert_eq!(opts.output.greeting_fields(), (true, false));

        let (opts, command, _) = parse_args(&strings(&["-z", "tag", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Tagged);
        assert_eq!(command.as_deref(), Some("files"));

        let (opts, command, _) = parse_args(&strings(&["-M", "j", "-ztag", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Json);
        assert_eq!(opts.output.greeting_fields(), (true, true));
        assert_eq!(command.as_deref(), Some("files"));

        let (opts, _, _) = parse_args(&strings(&["-Mg", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Marshalled);
        assert_eq!(opts.output.greeting_fields(), (false, true));

        let (opts, _, _) = parse_args(&strings(&["-Mg", "-ztag", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Marshalled);
        assert_eq!(opts.output.greeting_fields(), (true, true));

        let (opts, _, _) = parse_args(&strings(&["-sI", "files"])).unwrap();
        assert!(opts.output.message_tags);
        assert!(opts.output.progress);

        let (opts, command, _) =
            parse_args(&strings(&["-x", "list.txt", "-b", "4", "files"])).unwrap();
        assert_eq!(opts.xargs.as_deref(), Some("list.txt"));
        assert_eq!(opts.batch_size, Some(4));
        assert_eq!(command.as_deref(), Some("files"));

        let (opts, _, _) =
            parse_args(&strings(&["--json", "--message-tags", "--progress", "info"])).unwrap();
        assert_eq!(opts.output.format, Format::Json);
        assert!(opts.output.message_tags);
        assert!(opts.output.progress);
    }

    #[test]
    fn argument_batches_use_the_observed_default_unless_overridden() {
        assert_eq!(DEFAULT_BATCH_SIZE, 128);

        let (opts, _, _) = parse_args(&strings(&["-x", "list.txt", "files"])).unwrap();
        assert_eq!(opts.xargs.as_deref(), Some("list.txt"));
        assert_eq!(opts.batch_size, None);
        assert_eq!(effective_batch_size(&opts), 128);

        let values: Vec<String> = (0..300).map(|index| format!("path-{index}")).collect();
        let batches = batch_arguments(&values, effective_batch_size(&opts));
        assert_eq!(
            batches.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![128, 128, 44]
        );
        assert_eq!(batches[0][0], "path-0");
        assert_eq!(batches[2].last().map(String::as_str), Some("path-299"));

        let (opts, _, _) =
            parse_args(&strings(&["--xargs", "list.txt", "--batch-size", "4", "files"]))
                .unwrap();
        assert_eq!(effective_batch_size(&opts), 4);
        assert_eq!(
            batch_arguments(&values, effective_batch_size(&opts))
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            vec![4; 75]
        );
    }

    #[test]
    fn global_help_reports_the_batch_default() {
        let help = help_text(None);
        assert!(
            help.contains("-b, --batch-size N") && help.contains("(default 128)"),
            "{help}"
        );
    }

    #[test]
    fn documented_command_options_are_implemented_or_refused() {
        for (command, accepted) in [
            ("print", vec!["-q", "-a", "-T", "mode", "--offset", "2", "--size", "4"]),
            ("fstat", vec!["-T", "headType,fileSize", "-Oa"]),
            ("annotate", vec!["-I", "-T", "-u", "-q", "--tab=4", "-db"]),
            ("annotate", vec!["-d", "l", "-a", "-c", "//depot/a.txt"]),
            ("sync", vec!["-f", "-k", "-m", "3", "-n", "-q"]),
            ("sync", vec!["-m4"]),
            ("submit", vec!["-c", "12", "-r", "-d", "note"]),
            ("changes", vec!["-c", "ws", "-l", "-m", "5", "-s", "pending"]),
            (
                "changes",
                vec![
                    "-i",
                    "-E",
                    "--stream",
                    "--nostream",
                    "-lm1",
                    "-m1",
                    "-L",
                    "-e",
                    "0",
                    "-r",
                    "-t",
                    "-u",
                    "alice",
                ],
            ),
            ("describe", vec!["-s", "-d", "-ds", "12"]),
            ("reconcile", vec!["-n", "-a", "-e", "-d", "-c", "12", "src/..."]),
            ("shelve", vec!["-c", "12", "-g", "-d"]),
            ("shelve", vec!["-c", "12", "-S", "//streams/dev"]),
            ("shelve", vec!["-c", "12", "//depot/a.txt"]),
            ("unshelve", vec!["-s", "12", "-c", "13", "-S", "//streams/dev"]),
            ("unshelve", vec!["-f", "-s", "12", "//depot/a.txt"]),
            ("reshelve", vec!["-s", "12", "-c", "13"]),
            ("stream", vec!["-o", "-i", "-d", "-t", "mainline", "-P", "//p/main"]),
        ] {
            let args = strings(&accepted);
            assert!(
                validate_command_options(command, &args).is_ok(),
                "{command}: {args:?}"
            );
        }

        for (command, flag) in [
            ("print", "-A"),
            ("print", "-K"),
            ("print", "-U"),
            ("print", "-m"),
            ("fstat", "-F"),
            ("fstat", "-L"),
            ("fstat", "-c"),
            ("fstat", "-e"),
            ("fstat", "-m"),
            ("fstat", "-r"),
            ("sync", "-p"),
            ("sync", "-L"),
            ("sync", "-N"),
            ("sync", "-E"),
            ("sync", "--sync-time"),
            ("submit", "-f"),
            ("submit", "-e"),
            ("submit", "-K"),
            ("submit", "-So"),
            ("submit", "-Sx"),
            ("submit", "--noretransfer"),
            ("changes", "-f"),
            ("describe", "-O"),
            ("describe", "-S"),
            ("describe", "-a"),
            ("describe", "-m"),
            ("trust", "-i"),
            ("trust", "-n"),
            ("trust", "-r"),
            ("trust", "-f"),
            ("passwd", "-O"),
            ("passwd", "-P"),
            ("reconcile", "-w"),
            ("reconcile", "-l"),
            ("reconcile", "-m"),
            ("reconcile", "-k"),
            ("reconcile", "-t"),
            ("reconcile", "-I"),
            ("reconcile", "-K"),
            ("reconcile", "-M"),
            ("reconcile", "-f"),
            ("shelve", "-p"),
            ("shelve", "-r"),
            ("shelve", "-s"),
            ("shelve", "-Af"),
            ("shelve", "-As"),
            ("unshelve", "-p"),
            ("unshelve", "-r"),
            ("unshelve", "-Af"),
            ("unshelve", "-As"),
            ("reshelve", "-p"),
            ("stream", "--obliterate"),
            ("stream", "--source-comments"),
            ("dirs", "--streamviews"),
            ("files", "--streamviews"),
            ("have", "--graph-only"),
        ] {
            let error = validate_command_options(command, &strings(&[flag]))
                .expect_err(&format!("{command} {flag} must be refused"));
            assert!(error.contains(flag), "{command} {flag}: {error}");
            assert!(error.contains("not supported"), "{command} {flag}: {error}");
            assert!(error.contains("(#514)"), "{command} {flag}: {error}");
        }
    }

    #[test]
    fn inline_short_option_values_are_refused_before_a_connection() {
        for (command, arg) in [("print", "-oPATH"), ("submit", "-c5")] {
            let error = validate_command_options(command, &strings(&[arg]))
                .expect_err(&format!("{command} {arg} must be refused"));
            assert!(error.contains("separate value"), "{command} {arg}: {error}");

            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(
                &strings(&["-p", "127.0.0.1:1", command, arg, "//depot/a.txt"]),
                &mut out,
                &mut err,
            );
            assert_eq!(code, 1, "{command} {arg}");
            assert!(out.is_empty(), "{command} {arg} wrote to stdout");
            assert!(
                String::from_utf8_lossy(&err).contains("separate value"),
                "{command} {arg}: {}",
                String::from_utf8_lossy(&err)
            );
        }

        // Forms the server parses in place stay accepted.
        for (command, arg) in [
            ("changes", "-m1"),
            ("changes", "-lm1"),
            ("changes", "-sverified"),
            ("annotate", "-db"),
            ("sync", "-m4"),
        ] {
            assert!(
                validate_command_options(command, &strings(&[arg])).is_ok(),
                "{command} {arg} must be forwarded"
            );
        }

        // The documented long form stays accepted.
        assert!(validate_command_options("print", &strings(&["--size=4", "//depot/a"]))
            .is_ok());
    }

    #[test]
    fn alias_commands_use_canonical_refusal_text() {
        for (command, flag, needle) in [
            ("update", "-p", "parallel worker pool"),
            ("changelists", "-f", "restricted changelists"),
            ("rec", "-w", "preview-only-adds mode"),
        ] {
            let error = validate_command_options(command, &strings(&[flag]))
                .expect_err(&format!("{command} {flag} must be refused"));
            assert!(
                error.contains(needle),
                "{command} {flag} fell back to generic text: {error}"
            );
            assert!(
                error.contains(&format!("{command} {flag}")),
                "the typed spelling is missing: {error}"
            );
            assert!(!error.contains("the request has no field"), "{error}");
        }
    }

    #[test]
    fn refused_options_fail_before_a_connection_is_opened() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&["print", "-A", "//depot/a.txt"]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("print -A is not supported"), "{text}");

        out.clear();
        err.clear();
        let code = run_and_report(
            &strings(&["sync", "--sync-time", "//depot/..."]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("sync --sync-time is not supported"), "{text}");
    }

    #[test]
    fn help_names_each_implemented_and_refused_command_option() {
        for (topic, needles) in [
            ("print", vec!["--offset N", "--size N", "-A, -K, -U, -m"]),
            ("fstat", vec!["-T FIELDS", "-F, -L, -c, -e, -m, -r"]),
            ("sync", vec!["-f", "-m MAX", "--sync-time"]),
            ("submit", vec!["-c CHANGE", "--noretransfer"]),
            ("annotate", vec!["-I", "-T, --tab=N", "-i"]),
            (
                "changes",
                vec![
                    "-c CLIENT",
                    "-i",
                    "-E",
                    "--stream",
                    "--nostream",
                    "--ignore-changeview",
                    "--me",
                    "-f",
                ],
            ),
            ("describe", vec!["-d", "-O, -S, -a, -m"]),
            ("passwd", vec!["-O, -P"]),
            ("reconcile", vec!["-c CHANGE", "-w, -l, -m"]),
            ("shelve", vec!["-g, --global", "-Af, -As"]),
            ("unshelve", vec!["-s CHANGE", "-Af, -As"]),
            ("reshelve", vec!["-s CHANGE", "-p"]),
            ("stream", vec!["--obliterate", "--source-comments"]),
            ("dirs", vec!["--streamviews"]),
            ("files", vec!["--streamviews"]),
            ("have", vec!["--graph-only"]),
        ] {
            let help = help_text(Some(topic));
            for needle in needles {
                assert!(help.contains(needle), "{topic} help misses {needle}: {help}");
            }
        }
        let trust = help_text(Some("trust"));
        assert!(trust.contains("-i, -n, -r, -f"), "{trust}");
    }

    #[test]
    fn conflicting_or_incomplete_output_options_are_rejected() {
        // Combined JSON and field requests keep JSON formatting and request
        // named server fields, as the reference client does.
        let (opts, command, _) = parse_args(&strings(&["-Mj", "-z", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Json);
        assert!(opts.output.tag);
        assert_eq!(command.as_deref(), Some("files"));

        let (opts, _, _) = parse_args(&strings(&["-ztag", "-Mj", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Json);
        assert!(opts.output.tag);

        let (opts, _, _) = parse_args(&strings(&["-G", "files"])).unwrap();
        assert_eq!(opts.output.format, Format::Marshalled);
        assert_eq!(opts.output.greeting_fields(), (true, true));

        let (opts, _, _) = parse_args(&strings(&["-Mj", "files"])).unwrap();
        assert_eq!(opts.output.greeting_fields(), (false, true));

        let error = parse_args(&strings(&["-Mx", "files"])).unwrap_err();
        assert!(error.contains("unknown -M format"), "{error}");

        let error = parse_args(&strings(&["-b", "0", "-x", "args", "files"])).unwrap_err();
        assert!(error.contains("positive batch size"), "{error}");

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(&strings(&["-b", "2", "info"]), &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(out.is_empty());
        assert!(
            String::from_utf8_lossy(&err).contains("needs an argument file"),
            "{}",
            String::from_utf8_lossy(&err)
        );

        out.clear();
        err.clear();
        let code = run_and_report(&strings(&["-s", "-Mj", "info"]), &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(
            String::from_utf8_lossy(&err).contains("cannot be combined"),
            "{}",
            String::from_utf8_lossy(&err)
        );

        let (opts, command, _) =
            parse_args(&strings(&["-G", "print", "//depot/a"])).unwrap();
        assert_eq!(command.as_deref(), Some("print"));
        assert!(validate_output_options(&opts, "print").is_ok());
    }

    #[test]
    fn local_utilities_validate_global_output_options() {
        for args in [
            &["-s", "-Mj", "aliases"][..],
            &["-b", "2", "ignores"][..],
            &["-x", "args.txt", "tickets"][..],
            &["-Mj", "help"][..],
            &["-s", "help"][..],
            &["-x", "args.txt", "version"][..],
            &["-b", "2", "version"][..],
        ] {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_and_report(&strings(args), &mut out, &mut err);
            assert_eq!(code, 1, "{args:?}");
            assert!(out.is_empty(), "{args:?} wrote to stdout");
            assert!(!err.is_empty(), "{args:?} wrote no error");
        }

        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(&strings(&["-b", "2", "ignores"]), &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(
            String::from_utf8_lossy(&err).contains("needs an argument file"),
            "{}",
            String::from_utf8_lossy(&err)
        );

        out.clear();
        err.clear();
        let code = run_and_report(&strings(&["-Mj", "help"]), &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(
            String::from_utf8_lossy(&err).contains("always writes plain text"),
            "{}",
            String::from_utf8_lossy(&err)
        );
    }

    #[test]
    fn machine_errors_are_jsonl_records_on_stderr() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&["-Mj", "definitely-not-a-command"]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty());
        let text = String::from_utf8_lossy(&err);
        assert_eq!(text.lines().count(), 1, "{text}");
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value["recordType"], "error");
        assert_eq!(value["severity"], "error");
        assert!(
            value["error"].as_str().unwrap().contains("unknown command"),
            "{text}"
        );

        out.clear();
        err.clear();
        let code = run_and_report(&strings(&["-z", "definitely-not-a-command"]), &mut out, &mut err);
        assert_eq!(code, 1);
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("recordType error"), "{text}");
        assert!(text.contains("severity error"), "{text}");
        assert!(text.contains("error unknown command"), "{text}");
    }

    #[test]
    fn message_tags_prefix_lines_and_raw_text() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        {
            let mut ui = CliUi::new(&mut out, &mut err, true);
            ui.line("normal line", false);
            ui.line("error line", true);
            ui.warning("warning line");
            ui.text(b"first\n\nsecond\n");
        }
        assert_eq!(out, b"info: normal line\ndata: first\n\ndata: second\n");
        assert_eq!(err, b"error: error line\nwarning: warning line\n");
    }

    #[test]
    fn terminal_output_sanitizes_motd_and_log_lines() {
        let mut out = Vec::new();
        write_motd(&mut out, OutputOptions::default(), "notice \x1b]0;owned\x07\n");
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains('\x1b'), "{text:?}");
        assert!(text.contains("\\x1b]0;owned\\x07"), "{text}");

        let mut out = Vec::new();
        let mut err = Vec::new();
        {
            let mut ui = CliUi::new(&mut out, &mut err, false);
            ui.line("log line \x1b[2J", false);
            ui.warning("warning \x1b[2J");
        }
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains('\x1b'), "{text:?}");
        assert!(text.contains("\\x1b[2J"), "{text}");
        let text = String::from_utf8(err).unwrap();
        assert!(!text.contains('\x1b'), "{text:?}");
        assert!(text.contains("\\x1b[2J"), "{text}");
    }

    #[test]
    fn argument_files_are_trimmed_and_batched() {
        let dir = unique_dir("xargs");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("args.txt");
        std::fs::write(&path, "  //depot/a.txt \n\n\t//depot/b.txt\n//depot/c.txt\n").unwrap();
        let arguments = read_argument_file(&path.to_string_lossy()).unwrap();
        assert_eq!(
            arguments,
            strings(&["//depot/a.txt", "//depot/b.txt", "//depot/c.txt"])
        );
        assert_eq!(
            batch_arguments(&arguments, 2),
            vec![strings(&["//depot/a.txt", "//depot/b.txt"]), strings(&["//depot/c.txt"])]
        );
        assert_eq!(
            batch_arguments(&arguments, 1),
            vec![
                strings(&["//depot/a.txt"]),
                strings(&["//depot/b.txt"]),
                strings(&["//depot/c.txt"])
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn help_documents_machine_and_batch_options() {
        let text = help_text(None);
        for expected in [
            "-Mj, --json",
            "-G, --marshalled",
            "-z, --tagged",
            "-s, --message-tags",
            "-I, --progress",
            "-x, --xargs FILE",
            "-b, --batch-size N",
        ] {
            assert!(text.contains(expected), "missing {expected} in {text}");
        }
    }

    #[test]
    fn aliases_cannot_expand_into_local_settings_utilities() {
        let dir = unique_dir("alias-utility");
        std::fs::create_dir_all(&dir).unwrap();
        let aliases = dir.join("aliases");
        std::fs::write(&aliases, "pwn = set P4PORT=evil:1666\n").unwrap();
        std::fs::write(
            dir.join(".fccconfig"),
            format!("P4ALIASES={}\n", aliases.display()),
        )
        .unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_and_report(
            &strings(&["-d", &dir.to_string_lossy(), "pwn"]),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 1);
        assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("expands to the local utility 'set'"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aliases_command_lists_the_configured_file() {
        let dir = unique_dir("aliases-command");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("aliases");
        std::fs::write(&file, "show = describe $1\n").unwrap();
        let mut settings = std::collections::BTreeMap::new();
        settings.insert(
            "FCCALIASES".to_string(),
            file.to_string_lossy().into_owned(),
        );
        let opts = Options::default();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = cmd_aliases(
            &opts,
            &settings,
            &dir.to_string_lossy(),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("show = describe $1"), "{text}");

        let opts = Options {
            output: OutputOptions {
                format: Format::Json,
                ..OutputOptions::default()
            },
            ..Options::default()
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = cmd_aliases(
            &opts,
            &settings,
            &dir.to_string_lossy(),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let text = String::from_utf8_lossy(&out);
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value["recordType"], "alias");
        assert_eq!(value["alias"], "show");
        assert_eq!(value["expansion"], "describe $1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn alias_warnings_are_machine_records() {
        let dir = unique_dir("aliases-warning");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("aliases");
        std::fs::write(&file, "this line has no equals sign\n").unwrap();
        let mut settings = std::collections::BTreeMap::new();
        settings.insert(
            "FCCALIASES".to_string(),
            file.to_string_lossy().into_owned(),
        );
        let opts = Options {
            output: OutputOptions {
                format: Format::Json,
                ..OutputOptions::default()
            },
            ..Options::default()
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        cmd_aliases(
            &opts,
            &settings,
            &dir.to_string_lossy(),
            &mut out,
            &mut err,
        )
        .unwrap();
        let text = String::from_utf8_lossy(&err);
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value["recordType"], "warning");
        assert!(value["warning"].as_str().unwrap().contains("no '='"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_command_lists_patterns_with_their_source() {
        let dir = unique_dir("ignores-command");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("custom.ignore");
        std::fs::write(&file, "*.tmp\nbuild/\n").unwrap();
        let mut settings = std::collections::BTreeMap::new();
        settings.insert(
            "FCCIGNORE".to_string(),
            file.to_string_lossy().into_owned(),
        );
        let opts = Options::default();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = cmd_ignores(
            &opts,
            &settings,
            &dir.to_string_lossy(),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("*.tmp"), "{text}");
        assert!(text.contains("build/"), "{text}");
        assert!(text.contains("custom.ignore:1"), "{text}");

        let opts = Options {
            output: OutputOptions {
                format: Format::Json,
                ..OutputOptions::default()
            },
            ..Options::default()
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = cmd_ignores(
            &opts,
            &settings,
            &dir.to_string_lossy(),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let text = String::from_utf8_lossy(&out);
        let first = text.lines().next().unwrap();
        let value: serde_json::Value = serde_json::from_str(first).unwrap();
        assert_eq!(value["recordType"], "ignore");
        assert_eq!(value["pattern"], "*.tmp");
        assert_eq!(value["negated"], "0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_listing_hides_a_configured_password() {
        let dir = unique_dir("set-command");
        std::fs::create_dir_all(&dir).unwrap();
        let mut settings = std::collections::BTreeMap::new();
        settings.insert("P4PASSWD".to_string(), "swordfish".to_string());
        settings.insert("P4USER".to_string(), "alice".to_string());
        let opts = Options::default();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = cmd_set(
            &opts,
            &settings,
            &dir.to_string_lossy(),
            &[],
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("P4PASSWD=(hidden) ("), "{text}");
        assert!(!text.contains("swordfish"), "{text}");
        assert!(text.contains("P4USER="), "{text}");

        let opts = Options {
            output: OutputOptions {
                format: Format::Json,
                ..OutputOptions::default()
            },
            ..Options::default()
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        cmd_set(
            &opts,
            &settings,
            &dir.to_string_lossy(),
            &[],
            &mut out,
            &mut err,
        )
        .unwrap();
        let text = String::from_utf8_lossy(&out);
        let first = text.lines().next().unwrap();
        let value: serde_json::Value = serde_json::from_str(first).unwrap();
        assert_eq!(value["recordType"], "variable");
        assert_eq!(value["variable"], "P4PORT");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_edit_emits_a_setting_record() {
        let dir = unique_dir("set-edit-record");
        std::fs::create_dir_all(&dir).unwrap();
        let store = dir.join("enviro");
        let mut settings = std::collections::BTreeMap::new();
        settings.insert(
            "FCCENVIRO".to_string(),
            store.to_string_lossy().into_owned(),
        );
        let opts = Options {
            output: OutputOptions {
                format: Format::Json,
                ..OutputOptions::default()
            },
            ..Options::default()
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = cmd_set(
            &opts,
            &settings,
            &dir.to_string_lossy(),
            &strings(&["P4USER=alice"]),
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let text = String::from_utf8_lossy(&out);
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value["recordType"], "setting");
        assert_eq!(value["variable"], "P4USER");
        assert_eq!(value["action"], "set");
        assert_eq!(value["source"], "settings");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tickets_command_lists_metadata_without_the_value() {
        let dir = unique_dir("tickets-command");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tickets");
        std::fs::write(
            &file,
            "# forcecraft-ticket-expiry srv:1666 alice 4000000000\nsrv:1666=alice:TOPSECRET\n",
        )
        .unwrap();
        let opts = Options::default();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = cmd_tickets(
            &opts,
            "alice",
            &file,
            net::TicketStoreMode::File,
            &[],
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(code, 0);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("srv:1666 alice expires"), "{text}");
        assert!(text.contains("2096-10-02T07:06:40Z"), "{text}");
        assert!(!text.contains("TOPSECRET"), "{text}");

        let opts = Options {
            output: OutputOptions {
                format: Format::Json,
                ..OutputOptions::default()
            },
            ..Options::default()
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        cmd_tickets(
            &opts,
            "alice",
            &file,
            net::TicketStoreMode::File,
            &[],
            &mut out,
            &mut err,
        )
        .unwrap();
        let text = String::from_utf8_lossy(&out);
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value["recordType"], "ticket");
        assert_eq!(value["server"], "srv:1666");
        assert_eq!(value["user"], "alice");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_filter_removes_ignored_operands_and_keeps_option_values() {
        let dir = unique_dir("add-filter");
        std::fs::create_dir_all(&dir).unwrap();
        let ignore = dir.join(".p4ignore");
        std::fs::write(&ignore, "*.tmp\n").unwrap();
        let rules = utils::IgnoreRules::load(
            &std::collections::BTreeMap::new(),
            &dir,
        );
        let args = strings(&["-t", "text", "keep.txt", "drop.tmp"]);
        let mut err = Vec::new();
        let filtered = filter_add_arguments(&args, &rules, OutputOptions::default(), &mut err);
        assert_eq!(filtered.args, strings(&["-t", "text", "keep.txt"]));
        assert_eq!(filtered.skipped, strings(&["drop.tmp"]));
        assert!(filtered.kept_path);
        // The number of a changelist is not a file.
        let only = strings(&["-c", "7", "drop.tmp"]);
        let only = filter_add_arguments(&only, &rules, OutputOptions::default(), &mut Vec::new());
        assert!(!only.kept_path);
        let text = String::from_utf8_lossy(&err);
        assert!(text.contains("drop.tmp"), "{text}");
        assert!(text.starts_with("fcc: "), "{text}");

        let mut err = Vec::new();
        let filtered = filter_add_arguments(
            &args,
            &rules,
            OutputOptions {
                format: Format::Json,
                ..OutputOptions::default()
            },
            &mut err,
        );
        assert_eq!(filtered.skipped, strings(&["drop.tmp"]));
        let text = String::from_utf8_lossy(&err);
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value["recordType"], "warning");
        assert_eq!(value["severity"], "warning");
        assert!(value["warning"].as_str().unwrap().contains("drop.tmp"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

