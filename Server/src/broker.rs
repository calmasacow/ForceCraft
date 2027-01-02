//! `forcecraft-broker` — a clean-room reference software command broker.
//!
//! The broker accepts p4 client connections and forwards each command to a
//! configured target or alternate server after applying a command policy. It
//! supports the reference configuration shape (`target`, `listen`, `altserver`
//! blocks, `command` rules, `pass`/`reject`/`redirect`/`filter` actions) plus
//! the same TLS, logging, and daemonisation surface as the proxy.

use crate::limits::IpLimiter;
use crate::protocol::Message;
use crate::relay::{
    self, accept_tls, connect_endpoint, daemonize, daemonized, ensure_private_dir, split_options,
    Connection, Endpoint, FrameStream, Poll, UpstreamTls,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const BROKER_VERSION: &str = concat!("ForceCraft-P4BROKER/LINUX26X86_64/", env!("CARGO_PKG_VERSION"));
const BROKER_VERSION_DATE: &str = "2026/11/23";
const IDLE_POLL: Duration = Duration::from_millis(5);
const DEFAULT_HANDLER_TIMEOUT_SECS: u64 = 10;
const MIN_HANDLER_TIMEOUT_SECS: u64 = 1;
const MAX_HANDLER_TIMEOUT_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redirection {
    Selective,
    Pedantic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Pass,
    Reject,
    /// Informational reply; the command is not sent to any server.
    Respond,
    Redirect,
    /// Reference-compatible trigger program (line-oriented protocol).
    Trigger,
    /// Clean-room JSON filter program (extension).
    FilterJson,
}

impl Action {
    fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "pass" => Ok(Action::Pass),
            "reject" => Ok(Action::Reject),
            "respond" => Ok(Action::Respond),
            "redirect" => Ok(Action::Redirect),
            "filter" => Ok(Action::Trigger),
            "filter-json" => Ok(Action::FilterJson),
            other => Err(format!("unknown broker action '{other}'")),
        }
    }
}

/// One `command: <regex> { ... }` block.
#[derive(Debug, Clone)]
pub struct Rule {
    pub pattern: Regex,
    /// Single-character (`-a`) or long (`--all`) flags that must all be
    /// present. This mirrors the reference broker, where `flags` is a list of
    /// flags rather than a regex.
    pub flags: Option<Vec<String>>,
    pub args: Option<Regex>,
    pub user: Option<Regex>,
    pub workspace: Option<Regex>,
    pub prog: Option<Regex>,
    pub version: Option<Regex>,
    pub action: Action,
    pub destination: Option<String>,
    pub execute: Option<String>,
    pub message: Option<String>,
    /// Per-handler authentication check (`p4 protects -m`). Reference brokers
    /// only accept this inside a command handler.
    pub checkauth: Option<bool>,
    /// Position in the configuration file; used for deterministic precedence
    /// and audit output.
    pub index: usize,
}

impl Rule {
    /// Compact identity for audit lines. Never includes the message body.
    fn describe(&self) -> String {
        format!("#{}({})", self.index + 1, self.pattern.as_str())
    }

    fn matches(&self, command: &CommandInfo) -> bool {
        if !self.pattern.is_match(&command.name) {
            return false;
        }
        if let Some(required) = &self.flags {
            if !required.iter().all(|flag| command.has_flag(flag)) {
                return false;
            }
        }
        if let Some(regex) = &self.args {
            if !regex.is_match(&command.args) {
                return false;
            }
        }
        if let Some(regex) = &self.user {
            if !regex.is_match(&command.user) {
                return false;
            }
        }
        if let Some(regex) = &self.workspace {
            if !regex.is_match(&command.workspace) {
                return false;
            }
        }
        if let Some(regex) = &self.prog {
            if !regex.is_match(&command.prog) {
                return false;
            }
        }
        if let Some(regex) = &self.version {
            if !regex.is_match(&command.version) {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct BrokerConfig {
    pub target: String,
    pub listen: String,
    pub directory: PathBuf,
    pub logfile: Option<String>,
    pub debug_level: String,
    pub admin_name: Option<String>,
    pub admin_phone: Option<String>,
    pub admin_email: Option<String>,
    pub server_id: Option<String>,
    pub compress: bool,
    pub service_user: Option<String>,
    pub ticket_file: Option<String>,
    /// Seconds allowed for one external handler program or broker-originated
    /// authentication probe. Bounded so a stalled helper cannot hold a client
    /// command open indefinitely.
    pub handler_timeout_secs: u64,
    pub redirection: Redirection,
    pub altservers: HashMap<String, String>,
    pub rules: Vec<Rule>,
    /// CA that must sign inbound client certificates. When set, the listener
    /// requires TLS and a valid client certificate.
    pub ssl_client_ca: Option<String>,
    /// Optional fingerprint -> user file for inbound client certificates.
    pub ssl_client_cert_map: Option<String>,
}

impl Default for BrokerConfig {
    fn default() -> Self {
        Self {
            target: String::new(),
            listen: String::new(),
            directory: PathBuf::from("."),
            logfile: None,
            debug_level: String::new(),
            admin_name: None,
            admin_phone: None,
            admin_email: None,
            server_id: None,
            compress: false,
            service_user: None,
            ticket_file: None,
            handler_timeout_secs: DEFAULT_HANDLER_TIMEOUT_SECS,
            redirection: Redirection::Selective,
            altservers: HashMap::new(),
            rules: Vec::new(),
            ssl_client_ca: None,
            ssl_client_cert_map: None,
        }
    }
}

impl BrokerConfig {
    pub fn parse_file(path: &str) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("read config {path}: {e}"))?;
        Self::parse_str(&text, path)
    }

    pub fn parse_str(text: &str, origin: &str) -> Result<Self, String> {
        let mut config = Self::default();
        let mut saw_directory = false;
        let lines = clean_lines(text);
        let mut index = 0usize;
        while index < lines.len() {
            let line = lines[index].1.trim().to_string();
            if line.is_empty() {
                index += 1;
                continue;
            }
            if line.starts_with("command:") || line.starts_with("altserver:") {
                let header = line.clone();
                let (head, inline_body) = match header.split_once('{') {
                    // A regex quantifier such as `opened{1}` is not an inline
                    // block; only a `{` followed by non-numeric content starts
                    // a body on the same line.
                    Some((head, rest))
                        if rest.trim().is_empty()
                            || !rest
                                .trim_start()
                                .starts_with(|ch: char| ch.is_ascii_digit()) =>
                    {
                        (head.to_string(), Some(rest.trim().to_string()))
                    }
                    _ => (header.clone(), None),
                };
                let mut body = Vec::new();
                let header_line = lines[index].0;
                index += 1;
                if let Some(rest) = inline_body {
                    if !rest.is_empty() && rest != "}" {
                        body.push((header_line, rest));
                    }
                } else {
                    while index < lines.len() && lines[index].1.trim().is_empty() {
                        index += 1;
                    }
                    if index >= lines.len() || lines[index].1.trim() != "{" {
                        return Err(format!(
                            "{origin}:{header_line}: expected '{{' after block header"
                        ));
                    }
                    index += 1;
                }
                while index < lines.len() && lines[index].1.trim() != "}" {
                    body.push((lines[index].0, lines[index].1.clone()));
                    index += 1;
                }
                if index >= lines.len() {
                    return Err(format!("{origin}: unterminated block '{}'", head.trim()));
                }
                index += 1; // consume '}'
                if head.trim_start().starts_with("altserver:") {
                    let name = head
                        .trim_start()
                        .strip_prefix("altserver:")
                        .unwrap()
                        .trim()
                        .trim_matches('"')
                        .to_string();
                    if name.is_empty() {
                        return Err(format!("{origin}: empty altserver name"));
                    }
                    if name.eq_ignore_ascii_case("random") {
                        return Err(format!("{origin}: altserver name 'random' is reserved"));
                    }
                    let values = parse_block(&body, origin)?;
                    for key in values.keys() {
                        if key != "target" {
                            return Err(format!(
                                "{origin}: unrecognized altserver parameter '{key}'"
                            ));
                        }
                    }
                    let target = values
                        .get("target")
                        .cloned()
                        .ok_or_else(|| format!("{origin}: altserver '{name}' is missing target"))?;
                    Endpoint::parse(&target)
                        .map_err(|e| format!("{origin}: altserver '{name}': {e}"))?;
                    if config.altservers.insert(name.clone(), target).is_some() {
                        return Err(format!("{origin}: duplicate altserver '{name}'"));
                    }
                } else {
                    let pattern = head
                        .trim_start()
                        .strip_prefix("command:")
                        .unwrap()
                        .trim()
                        .to_string();
                    if pattern.is_empty() {
                        return Err(format!("{origin}: empty command pattern"));
                    }
                    let values = parse_block(&body, origin)?;
                    for key in values.keys() {
                        if !matches!(
                            key.as_str(),
                            "flags"
                                | "args"
                                | "user"
                                | "workspace"
                                | "prog"
                                | "version"
                                | "action"
                                | "destination"
                                | "execute"
                                | "message"
                                | "checkauth"
                        ) {
                            return Err(format!(
                                "{origin}: unrecognized command parameter '{key}'"
                            ));
                        }
                    }
                    let action = values
                        .get("action")
                        .ok_or_else(|| format!("{origin}: command '{pattern}' is missing action"))
                        .and_then(|value| Action::parse(value))?;
                    let message = values
                        .get("message")
                        .filter(|value| !value.trim().is_empty())
                        .cloned();
                    let execute = values
                        .get("execute")
                        .filter(|value| !value.trim().is_empty())
                        .cloned();
                    let destination = values
                        .get("destination")
                        .filter(|value| !value.trim().is_empty())
                        .cloned();
                    let checkauth = values
                        .get("checkauth")
                        .map(|value| parse_bool_strict(value))
                        .transpose()
                        .map_err(|e| format!("{origin}: checkauth {e}"))?;
                    let rule = Rule {
                        pattern: compile(&pattern, origin, "command")?,
                        flags: values
                            .get("flags")
                            .map(|value| parse_flags(value, origin))
                            .transpose()?,
                        args: optional_regex(&values, "args", origin)?,
                        user: optional_regex(&values, "user", origin)?,
                        workspace: optional_regex(&values, "workspace", origin)?,
                        prog: optional_regex(&values, "prog", origin)?,
                        version: optional_regex(&values, "version", origin)?,
                        action,
                        destination,
                        execute,
                        message,
                        checkauth,
                        index: config.rules.len(),
                    };
                    match action {
                        Action::Redirect => {
                            if rule.destination.is_none() {
                                return Err(format!(
                                    "{origin}: required parameter 'destination' missing from 'command: {pattern}' block"
                                ));
                            }
                        }
                        Action::Reject | Action::Respond if rule.message.is_none() => {
                            return Err(format!(
                                "{origin}: required parameter 'message' missing from 'command: {pattern}' block"
                            ))
                        }
                        Action::Trigger | Action::FilterJson if rule.execute.is_none() => {
                            return Err(format!(
                                "{origin}: required parameter 'execute' missing from 'command: {pattern}' block"
                            ))
                        }
                        _ => {}
                    }
                    config.rules.push(rule);
                }
                continue;
            }

            let (key, value) = parse_assignment(&line)
                .ok_or_else(|| format!("{origin}:{}: expected 'key = value;'", lines[index].0))?;
            match key.as_str() {
                "target" => config.target = value,
                "listen" => config.listen = value,
                "directory" => {
                    config.directory = PathBuf::from(value);
                    saw_directory = true;
                }
                "logfile" => config.logfile = Some(value),
                "debug-level" => config.debug_level = value,
                "admin-name" => config.admin_name = Some(value),
                "admin-phone" => config.admin_phone = Some(value),
                "admin-email" => config.admin_email = Some(value),
                "server.id" => config.server_id = Some(value),
                "compress" => {
                    config.compress = parse_bool_strict(&value)
                        .map_err(|e| format!("{origin}:{}: compress {e}", lines[index].0))?
                }
                "service-user" => config.service_user = Some(value),
                "ticket-file" => config.ticket_file = Some(value),
                "handler-timeout" => {
                    config.handler_timeout_secs = value
                        .parse::<u64>()
                        .map_err(|e| format!("{origin}: handler-timeout {e}"))?;
                }
                "ssl-client-ca" => config.ssl_client_ca = Some(value),
                "ssl-client-cert-map" => config.ssl_client_cert_map = Some(value),
                "redirection" => {
                    config.redirection = match value.to_ascii_lowercase().as_str() {
                        "selective" => Redirection::Selective,
                        "pedantic" => Redirection::Pedantic,
                        _ => {
                            return Err(format!(
                                "{origin}:{}: redirection must be selective or pedantic",
                                lines[index].0
                            ))
                        }
                    }
                }
                other => {
                    return Err(format!(
                        "{origin}:{}: unrecognized keyword '{other}'",
                        lines[index].0
                    ))
                }
            }
            index += 1;
        }

        if config.target.trim().is_empty() {
            return Err(format!("{origin}: target is required"));
        }
        if config.listen.trim().is_empty() {
            return Err(format!("{origin}: listen is required"));
        }
        if !saw_directory {
            return Err(format!(
                "{origin}: configuration is missing the required parameter 'directory'"
            ));
        }
        if config.directory.as_os_str().is_empty() {
            return Err(format!("{origin}: directory must not be empty"));
        }
        if config
            .admin_name
            .as_deref()
            .map(|value| value.trim().is_empty())
            .unwrap_or(true)
        {
            return Err(format!(
                "{origin}: configuration is missing the required parameter 'admin-name'"
            ));
        }
        if config
            .admin_phone
            .as_deref()
            .map(|value| value.trim().is_empty())
            .unwrap_or(true)
        {
            return Err(format!(
                "{origin}: configuration is missing the required parameter 'admin-phone'"
            ));
        }
        if config
            .admin_email
            .as_deref()
            .map(|value| value.trim().is_empty())
            .unwrap_or(true)
        {
            return Err(format!(
                "{origin}: configuration is missing the required parameter 'admin-email'"
            ));
        }
        Endpoint::parse(&config.target).map_err(|e| format!("{origin}: target: {e}"))?;
        parse_listen(&config.listen).map_err(|e| format!("{origin}: listen: {e}"))?;
        if let Some(name) = &config.server_id {
            if name.trim().is_empty() {
                return Err(format!("{origin}: server.id must not be empty"));
            }
        }
        if let Some(user) = &config.service_user {
            if user.trim().is_empty() {
                return Err(format!("{origin}: service-user must not be empty"));
            }
        }
        if let Some(path) = &config.ticket_file {
            if path.trim().is_empty() {
                return Err(format!("{origin}: ticket-file must not be empty"));
            }
        }
        if !(MIN_HANDLER_TIMEOUT_SECS..=MAX_HANDLER_TIMEOUT_SECS)
            .contains(&config.handler_timeout_secs)
        {
            return Err(format!(
                "{origin}: handler-timeout must be between {MIN_HANDLER_TIMEOUT_SECS} and {MAX_HANDLER_TIMEOUT_SECS} seconds"
            ));
        }
        if let Some(path) = &config.ssl_client_ca {
            if path.trim().is_empty() {
                return Err(format!("{origin}: ssl-client-ca must not be empty"));
            }
        }
        if let Some(path) = &config.ssl_client_cert_map {
            if path.trim().is_empty() {
                return Err(format!(
                    "{origin}: ssl-client-cert-map must not be empty"
                ));
            }
        }
        for rule in &config.rules {
            if let Some(destination) = &rule.destination {
                if rule.action == Action::Redirect
                    && !destination.eq_ignore_ascii_case("random")
                    && !config.altservers.contains_key(destination)
                {
                    return Err(format!(
                        "{origin}: invalid destination '{destination}' in 'command: {}' (destination must name an altserver)",
                        rule.pattern.as_str()
                    ));
                }
            }
        }
        Ok(config)
    }
}

fn clean_lines(text: &str) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    for (number, raw) in text.lines().enumerate() {
        let mut line = String::new();
        let mut quote: Option<char> = None;
        let mut escaped = false;
        for ch in raw.chars() {
            if escaped {
                line.push(ch);
                escaped = false;
                continue;
            }
            if ch == '\\' && quote != Some('\'') {
                line.push(ch);
                escaped = true;
                continue;
            }
            if let Some(q) = quote {
                line.push(ch);
                if ch == q {
                    quote = None;
                }
                continue;
            }
            if ch == '\'' || ch == '"' {
                quote = Some(ch);
                line.push(ch);
                continue;
            }
            if ch == '#' {
                break;
            }
            line.push(ch);
        }
        lines.push((number + 1, line));
    }
    lines
}

fn parse_block(lines: &[(usize, String)], origin: &str) -> Result<HashMap<String, String>, String> {
    let mut values = HashMap::new();
    for (number, line) in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = parse_assignment(line)
            .ok_or_else(|| format!("{origin}:{number}: expected 'key = value;'"))?;
        values.insert(key, value);
    }
    Ok(values)
}

fn parse_assignment(line: &str) -> Option<(String, String)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut equals = None;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
            continue;
        }
        if ch == '=' {
            equals = Some(index);
            break;
        }
    }
    let equals = equals?;
    let key = line[..equals].trim().to_string();
    if key.is_empty() {
        return None;
    }
    let value = line[equals + 1..]
        .trim()
        .trim_end_matches(';')
        .trim()
        .to_string();
    Some((key, unquote(&value)))
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

fn compile(pattern: &str, origin: &str, field: &str) -> Result<Regex, String> {
    Regex::new(pattern).map_err(|e| format!("{origin}: invalid {field} regex '{pattern}': {e}"))
}

fn optional_regex(
    values: &HashMap<String, String>,
    key: &str,
    origin: &str,
) -> Result<Option<Regex>, String> {
    values
        .get(key)
        .map(|value| compile(value, origin, key))
        .transpose()
}

#[allow(dead_code)]
fn parse_bool(value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" | "on" => Ok(true),
        "false" | "no" | "0" | "off" => Ok(false),
        other => Err(format!("invalid boolean '{other}'")),
    }
}

/// The reference broker only accepts the literal spellings `true`/`false`.
fn parse_bool_strict(value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!(
            "must be either 'true' or 'false' (got '{other}')"
        )),
    }
}

/// Parse the reference `flags` list: space-separated short (`-a`) or long
/// (`--all`) flags. Combined short flags (`-al`) and bare words are rejected.
fn parse_flags(value: &str, origin: &str) -> Result<Vec<String>, String> {
    let mut flags = Vec::new();
    for token in value.split_whitespace() {
        let valid_short = token.len() == 2 && token.starts_with('-');
        let valid_long = token.len() > 2 && token.starts_with("--");
        if valid_short || valid_long {
            flags.push(token.to_string());
        } else if token.starts_with('-') {
            return Err(format!(
                "{origin}: '{token}': only single-character flags are allowed here"
            ));
        } else {
            return Err(format!("{origin}: '{token}': is not a valid flag"));
        }
    }
    Ok(flags)
}

fn parse_listen(value: &str) -> Result<Endpoint, String> {
    let value = value.trim();
    if let Ok(port) = value.parse::<u16>() {
        return Ok(Endpoint {
            host: "0.0.0.0".to_string(),
            port,
            tls: false,
        });
    }
    if let Some(rest) = value.strip_prefix("ssl:") {
        if let Ok(port) = rest.parse::<u16>() {
            return Ok(Endpoint {
                host: "0.0.0.0".to_string(),
                port,
                tls: true,
            });
        }
    }
    if let Some(rest) = value.strip_prefix("tcp:") {
        if let Ok(port) = rest.parse::<u16>() {
            return Ok(Endpoint {
                host: "0.0.0.0".to_string(),
                port,
                tls: false,
            });
        }
    }
    Endpoint::parse(value)
}

/// Normalise the host spellings that all address the same local interfaces.
fn normalized_listen_host(host: &str) -> String {
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    match host.as_str() {
        "localhost" | "127.0.0.1" | "::1" => "loopback".to_string(),
        other => other.to_string(),
    }
}

fn is_wildcard_listen_host(host: &str) -> bool {
    matches!(host, "0.0.0.0" | "::" | "*")
}

/// True when `candidate` would connect back to this broker's `listen` socket.
/// A bare port binds every local interface, so a same-port loopback or
/// wildcard altserver is a self-loop even when the text differs.
fn same_listen_endpoint(listen: &Endpoint, candidate: &Endpoint) -> bool {
    if listen.port != candidate.port {
        return false;
    }
    let listen_host = normalized_listen_host(&listen.host);
    let candidate_host = normalized_listen_host(&candidate.host);
    if listen_host == candidate_host {
        return true;
    }
    let listen_wild = is_wildcard_listen_host(&listen_host);
    let candidate_wild = is_wildcard_listen_host(&candidate_host);
    (listen_wild && (candidate_wild || candidate_host == "loopback"))
        || (candidate_wild && listen_host == "loopback")
}

/// Parse and validate altserver targets, rejecting any that would loop back to
/// the broker's own listen endpoint.
fn resolve_altservers(
    config: &BrokerConfig,
    listen: &Endpoint,
) -> Result<HashMap<String, Endpoint>, String> {
    let mut altservers = HashMap::new();
    for (name, value) in &config.altservers {
        let endpoint =
            Endpoint::parse(value).map_err(|e| format!("altserver '{name}': {e}"))?;
        if same_listen_endpoint(listen, &endpoint) {
            return Err(format!(
                "altserver '{name}' uses the broker's own listen endpoint"
            ));
        }
        altservers.insert(name.clone(), endpoint);
    }
    Ok(altservers)
}

/// Command metadata extracted from one client frame.
#[derive(Debug, Clone, Default)]
pub struct CommandInfo {
    pub name: String,
    pub flags: String,
    pub flag_tokens: Vec<String>,
    pub args: String,
    pub positional: Vec<String>,
    pub user: String,
    pub workspace: String,
    pub prog: String,
    pub version: String,
    pub host: String,
    pub cwd: String,
    pub func: String,
}

impl CommandInfo {
    pub fn from_frame(frame: &Message) -> Option<Self> {
        let func = frame.func()?.to_string();
        if !func.starts_with("user-") {
            return None;
        }
        let name = func.strip_prefix("user-").unwrap_or(&func).to_string();
        let positional: Vec<String> = frame
            .args()
            .iter()
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect();
        let flag_tokens: Vec<String> = positional
            .iter()
            .filter(|arg| arg.starts_with('-') && arg.as_str() != "-")
            .cloned()
            .collect();
        Some(Self {
            name,
            flags: flag_tokens.join(" "),
            flag_tokens,
            args: positional.join(" "),
            positional,
            user: frame.get_str("user").unwrap_or("").to_string(),
            workspace: frame.get_str("client").unwrap_or("").to_string(),
            prog: frame.get_str("prog").unwrap_or("").to_string(),
            version: frame.get_str("version").unwrap_or("").to_string(),
            host: frame.get_str("host").unwrap_or("").to_string(),
            cwd: frame.get_str("cwd").unwrap_or("").to_string(),
            func,
        })
    }

    /// True when the command carries the required flag. Short flags may be
    /// combined by the client (`-al` satisfies `-a` and `-l`), matching the
    /// reference broker's flag handling.
    pub fn has_flag(&self, flag: &str) -> bool {
        if self.flag_tokens.iter().any(|token| token == flag) {
            return true;
        }
        if flag.len() == 2 && flag.starts_with('-') {
            let wanted = flag.as_bytes()[1] as char;
            return self.flag_tokens.iter().any(|token| {
                token.starts_with('-')
                    && !token.starts_with("--")
                    && token[1..].chars().any(|ch| ch == wanted)
            });
        }
        false
    }
}

#[derive(Debug, Clone)]
enum Decision {
    Pass(Option<String>),
    Reject(String),
    Respond(String),
    Redirect {
        destination: String,
        notice: Option<String>,
    },
}

/// Per-connection client facts used by filters, triggers, and audit output.
#[derive(Debug, Clone, Default)]
struct ClientContext {
    peer_ip: String,
    client_port: String,
    client_protocol: String,
    api_protocol: String,
}

impl ClientContext {
    fn new(hello: &Message, peer: Option<std::net::SocketAddr>) -> Self {
        Self {
            peer_ip: peer
                .map(|addr| addr.ip().to_string())
                .unwrap_or_default(),
            client_port: hello.get_str("port").unwrap_or("").to_string(),
            client_protocol: hello.get_str("client").unwrap_or("").to_string(),
            api_protocol: hello.get_str("api").unwrap_or("").to_string(),
        }
    }
}

/// A service-user ticket loaded from `ticket-file`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ServiceTicket {
    user: String,
    /// The 32-character ticket hash, without the `user:` prefix.
    hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TicketEntry {
    user: Option<String>,
    address: String,
    hash: String,
}

/// Parse the p4 ticket file. Both current (`server=user:hash`) and legacy
/// (`user:server=hash`) layouts are accepted. Malformed or unrelated lines are
/// skipped.
fn parse_ticket_file(text: &str) -> Vec<TicketEntry> {
    let mut entries = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() || value.is_empty() {
            continue;
        }

        // Current layout: key is the server address, value is "user:hash".
        let (value_user, hash) = match value.rsplit_once(':') {
            Some((user, hash)) if !user.is_empty() && is_ticket_hash(hash) => {
                (Some(user.to_string()), hash.to_string())
            }
            _ if is_ticket_hash(value) => (None, value.to_string()),
            _ => continue,
        };

        // Legacy layout: key is "user:server", value is a bare hash.
        let (user, address) = if value_user.is_none() {
            match key.split_once(':') {
                Some((user, rest))
                    if !user.is_empty()
                        && rest.contains(':')
                        && rest.rsplit_once(':').map(|(_, p)| p.parse::<u16>().is_ok()).unwrap_or(false) =>
                {
                    (Some(user.to_string()), rest.to_string())
                }
                _ => (None, key.to_string()),
            }
        } else {
            (value_user, key.to_string())
        };
        // A ticket without an identified user can never be selected for a
        // service user; treat it as unrelated rather than carrying it around.
        let Some(user) = user else {
            continue;
        };

        entries.push(TicketEntry {
            user: Some(user),
            address,
            hash,
        });
    }
    entries
}

fn is_ticket_hash(value: &str) -> bool {
    value.len() == 32 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Pick the best ticket for `service_user` and `target`. p4 ticket files are
/// keyed by the address the client used (or the address the server
/// advertised), so an exact address match wins, then a same-host match, then
/// any ticket belonging to the requested user.
fn select_service_ticket(
    entries: &[TicketEntry],
    service_user: &str,
    target_raw: &str,
    target: &Endpoint,
) -> Option<ServiceTicket> {
    let authority = target.authority();
    let mut best: Option<(u8, &TicketEntry)> = None;
    for entry in entries {
        let user_matches = entry
            .user
            .as_deref()
            .map(|user| user.eq_ignore_ascii_case(service_user))
            .unwrap_or(false);
        if !user_matches {
            continue;
        }
        let score = if entry.address == authority || entry.address == target_raw {
            3
        } else if entry.address == target.host
            || entry.address.ends_with(&format!(":{}", target.port))
        {
            2
        } else {
            1
        };
        if best.map(|(best_score, _)| score > best_score).unwrap_or(true) {
            best = Some((score, entry));
        }
    }
    best.map(|(_, entry)| ServiceTicket {
        user: entry.user.clone().unwrap_or_else(|| service_user.to_string()),
        hash: entry.hash.clone(),
    })
}

/// Response to a `client-Crypto` challenge for a ticket. Derived from the
/// reference client's on-the-wire behavior:
/// `MD5(hex(MD5(challenge + ticket)) + destination-address)`.
fn ticket_response(ticket_hash: &str, challenge: &str, daddr: &str) -> String {
    let inner = md5_hex(format!("{challenge}{ticket_hash}").as_bytes());
    md5_hex(format!("{}{}", inner.to_ascii_uppercase(), daddr).as_bytes()).to_ascii_uppercase()
}

fn md5_hex(data: &[u8]) -> String {
    format!("{:x}", md5::compute(data))
}

/// Parse debug settings (`server=1`, `broker=2`, comma/space separated) and
/// return the effective audit/trace level. The reference uses `server=1` for
/// per-command logging and `server=2` for completion detail.
fn parse_debug_level(values: &[String]) -> u32 {
    let mut level = 0;
    for value in values {
        for part in value.split([',', ' ', ';']) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let (key, number) = match part.split_once('=') {
                Some((key, number)) => (key.trim(), number.trim()),
                None => (part, "1"),
            };
            let Ok(number) = number.parse::<u32>() else {
                continue;
            };
            if key.parse::<u32>().is_ok() {
                level = level.max(number);
                continue;
            }
            if matches!(key, "server" | "broker" | "time" | "rpl") {
                level = level.max(number);
            }
        }
    }
    level
}

/// Parsed broker command line (distinct from the config file).
#[derive(Debug, Clone, Default)]
pub struct BrokerCli {
    pub config_path: Option<String>,
    pub sample: bool,
    pub help: bool,
    pub version: bool,
    pub daemon: bool,
    pub single_threaded: bool,
    pub quiet: bool,
    pub debug: Vec<String>,
    pub generate_cert: bool,
    pub fingerprint: bool,
    pub tls_cert: Option<String>,
    pub tls_key: Option<String>,
    pub tls_ca: Option<String>,
    /// CA used to require and verify inbound client certificates.
    pub tls_client_ca: Option<String>,
    /// Optional fingerprint -> user file for inbound client certificates.
    pub tls_client_cert_map: Option<String>,
    /// Local CRL enforced against the upstream certificate.
    pub tls_crl: Option<String>,
    /// Log and allow an absent, stale or unusable upstream CRL.
    pub tls_crl_optional: bool,
    pub tls_insecure: bool,
}

impl BrokerCli {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        Self::parse_with_options(args, relay::env_p4("P4BROKEROPTIONS").as_deref())
    }

    /// Parse a command line with an explicit `P4BROKEROPTIONS` value. Kept as a
    /// separate entry point so the option precedence can be tested without
    /// mutating process-wide environment in a parallel test run.
    pub fn parse_with_options(args: &[String], broker_options: Option<&str>) -> Result<Self, String> {
        let mut cli = Self::default();
        let mut all = Vec::new();
        if let Some(options) = broker_options {
            all.extend(split_options(options));
        }
        all.extend(args.iter().cloned());
        let mut index = 0usize;
        while index < all.len() {
            let arg = &all[index];
            index += 1;
            match arg.as_str() {
                "-C" | "--sample" => cli.sample = true,
                "-h" | "--help" => cli.help = true,
                "-V" | "--version" => cli.version = true,
                "-d" => cli.daemon = true,
                "-f" => cli.single_threaded = true,
                "-q" => cli.quiet = true,
                "-Gc" => cli.generate_cert = true,
                "-Gf" => cli.fingerprint = true,
                "--ssl-insecure" => cli.tls_insecure = true,
                "--ssl-crl-optional" => cli.tls_crl_optional = true,
                arg if arg.starts_with("--ssl-crl=") => {
                    cli.tls_crl = Some(arg["--ssl-crl=".len()..].to_string())
                }
                "--ssl-crl" => {
                    cli.tls_crl = Some(
                        all.get(index)
                            .ok_or("--ssl-crl requires a file")?
                            .clone(),
                    );
                    index += 1;
                }
                "-v" => {
                    let value = all
                        .get(index)
                        .ok_or("-v requires a value")?
                        .clone();
                    index += 1;
                    cli.debug.push(value);
                }
                "-c" => {
                    cli.config_path = Some(
                        all.get(index)
                            .ok_or("-c requires a config file")?
                            .clone(),
                    );
                    index += 1;
                }
                arg if arg.starts_with("--ssl-cert=") => {
                    cli.tls_cert = Some(arg["--ssl-cert=".len()..].to_string())
                }
                "--ssl-cert" => {
                    cli.tls_cert = Some(
                        all.get(index)
                            .ok_or("--ssl-cert requires a file")?
                            .clone(),
                    );
                    index += 1;
                }
                arg if arg.starts_with("--ssl-key=") => {
                    cli.tls_key = Some(arg["--ssl-key=".len()..].to_string())
                }
                "--ssl-key" => {
                    cli.tls_key = Some(
                        all.get(index)
                            .ok_or("--ssl-key requires a file")?
                            .clone(),
                    );
                    index += 1;
                }
                arg if arg.starts_with("--ssl-ca=") => {
                    cli.tls_ca = Some(arg["--ssl-ca=".len()..].to_string())
                }
                "--ssl-ca" => {
                    cli.tls_ca = Some(
                        all.get(index)
                            .ok_or("--ssl-ca requires a file")?
                            .clone(),
                    );
                    index += 1;
                }
                arg if arg.starts_with("--ssl-client-ca=") => {
                    cli.tls_client_ca = Some(arg["--ssl-client-ca=".len()..].to_string())
                }
                "--ssl-client-ca" => {
                    cli.tls_client_ca = Some(
                        all.get(index)
                            .ok_or("--ssl-client-ca requires a file")?
                            .clone(),
                    );
                    index += 1;
                }
                arg if arg.starts_with("--ssl-client-cert-map=") => {
                    cli.tls_client_cert_map =
                        Some(arg["--ssl-client-cert-map=".len()..].to_string())
                }
                "--ssl-client-cert-map" => {
                    cli.tls_client_cert_map = Some(
                        all.get(index)
                            .ok_or("--ssl-client-cert-map requires a file")?
                            .clone(),
                    );
                    index += 1;
                }
                other => return Err(format!("unknown p4broker option '{other}' (try -h)")),
            }
        }
        Ok(cli)
    }
}

/// Inbound client-certificate fingerprint -> user map.
///
/// Fingerprints are SHA-256 of the DER leaf certificate, accepted with or
/// without colons and in either hex case. The file is checked for changes on
/// new connections (rate limited). A failed reload keeps the previous map so a
/// typo cannot silently turn mapped identities into ticket fallback.
struct ClientCertMap {
    path: PathBuf,
    inner: Mutex<CertMapInner>,
}

struct CertMapInner {
    map: Arc<HashMap<String, String>>,
    modified: Option<SystemTime>,
    len: u64,
    checked: Instant,
}

fn parse_client_cert_map(path: &Path) -> std::io::Result<Arc<HashMap<String, String>>> {
    let text = fs::read_to_string(path)?;
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let fingerprint = parts
            .next()
            .unwrap_or("")
            .replace(':', "")
            .to_ascii_lowercase();
        let user = parts.next().unwrap_or("");
        if fingerprint.len() == 64 && !user.is_empty() {
            map.insert(fingerprint, user.to_string());
        }
    }
    if map.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "client certificate map {} has no valid fingerprint entries",
                path.display()
            ),
        ));
    }
    Ok(Arc::new(map))
}

impl ClientCertMap {
    fn load(path: &Path) -> std::io::Result<Arc<Self>> {
        let meta = fs::metadata(path)?;
        let map = parse_client_cert_map(path)?;
        Ok(Arc::new(Self {
            path: path.to_path_buf(),
            inner: Mutex::new(CertMapInner {
                map,
                modified: meta.modified().ok(),
                len: meta.len(),
                checked: Instant::now(),
            }),
        }))
    }

    fn current(&self) -> Arc<HashMap<String, String>> {
        let mut inner = match self.inner.lock() {
            Ok(guard) => guard,
            Err(error) => error.into_inner(),
        };
        if inner.checked.elapsed() < Duration::from_secs(5) {
            return Arc::clone(&inner.map);
        }
        inner.checked = Instant::now();
        let Ok(meta) = fs::metadata(&self.path) else {
            return Arc::clone(&inner.map);
        };
        let modified = meta.modified().ok();
        if modified == inner.modified && meta.len() == inner.len {
            return Arc::clone(&inner.map);
        }
        match parse_client_cert_map(&self.path) {
            Ok(map) => {
                inner.map = map;
                inner.modified = modified;
                inner.len = meta.len();
            }
            Err(error) => {
                crate::safe_eprintln!(
                    "forcecraft-broker: cannot reload client certificate map {}: {error}; keeping the previous map",
                    self.path.display()
                );
            }
        }
        Arc::clone(&inner.map)
    }
}

/// Compact SHA-256 fingerprint used as the client-certificate map key.
fn certificate_fingerprint(der: &[u8]) -> String {
    relay::fingerprint(der).replace(':', "").to_ascii_lowercase()
}

struct BrokerState {
    config: BrokerConfig,
    target: Endpoint,
    /// The original `target` string, used for ticket-file lookups.
    target_raw: String,
    altservers: HashMap<String, Endpoint>,
    altserver_raw: HashMap<String, String>,
    upstream_tls: UpstreamTls,
    /// Fingerprint -> user map for inbound client certificates. The map is
    /// only meaningful together with a configured client CA.
    client_cert_map: Option<Arc<ClientCertMap>>,
    active: AtomicU64,
    connections: AtomicU64,
    started: Instant,
    log: Mutex<Option<std::fs::File>>,
    debug_level: u32,
    quiet: bool,
    listen_port: u16,
    directory: PathBuf,
}

impl BrokerState {
    fn log(&self, message: &str) {
        if let Ok(mut slot) = self.log.lock() {
            if let Some(file) = slot.as_mut() {
                let _ = writeln!(file, "{} {message}", unix_timestamp());
                let _ = file.flush();
            }
        }
        if self.debug_level > 0 || !self.quiet {
            crate::safe_eprintln!("forcecraft-broker: {message}");
        }
    }

    /// Operator diagnostics are emitted only when debugging is enabled.
    fn trace(&self, message: &str) {
        if self.debug_level > 0 {
            self.log(message);
        }
    }

    fn audit(
        &self,
        info: &CommandInfo,
        ctx: &ClientContext,
        rule: Option<&Rule>,
        decision: &str,
    ) {
        fn field(value: &str) -> String {
            value
                .chars()
                .map(|ch| if ch.is_control() { '?' } else { ch })
                .collect()
        }
        let rule = rule
            .map(|rule| field(&rule.describe()))
            .unwrap_or_else(|| "-".to_string());
        self.log(&format!(
            "command={} user={} client={} prog={} ip={} rule={} decision={}",
            field(&info.name),
            field(&info.user),
            field(&info.workspace),
            field(&info.prog),
            field(&ctx.peer_ip),
            rule,
            field(decision)
        ));
    }

    fn service_ticket_for(&self, endpoint: &Endpoint, raw: &str) -> Option<ServiceTicket> {
        select_service_ticket(
            &self.config_ticket_entries(),
            self.config.service_user.as_deref()?,
            raw,
            endpoint,
        )
    }

    fn config_ticket_entries(&self) -> Vec<TicketEntry> {
        // Parsed once at startup; cached in the state via a lazily re-read is
        // unnecessary because tickets can be rotated. Re-reading keeps long
        // running brokers working after a `p4 login`.
        let Some(path) = self.ticket_path() else {
            return Vec::new();
        };
        match fs::read_to_string(&path) {
            Ok(text) => parse_ticket_file(&text),
            Err(_) => Vec::new(),
        }
    }

    fn ticket_path(&self) -> Option<PathBuf> {
        self.config
            .ticket_file
            .as_deref()
            .map(|value| PathBuf::from(resolve_path(&self.directory, value)))
            .or_else(|| relay::env_p4("P4TICKETS").map(PathBuf::from))
    }
}

/// Broker entry point used by the `forcecraft-broker` binary.
pub fn main() -> i32 {
    crate::relay::reset_sigpipe();
    match run() {
        Ok(()) => 0,
        Err(error) => {
            crate::safe_eprintln!("forcecraft-broker: {error}");
            1
        }
    }
}

pub fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_with_args(args)
}

pub fn run_with_args(args: Vec<String>) -> Result<(), String> {
    let cli = BrokerCli::parse(&args)?;
    if cli.help {
        print_usage();
        return Ok(());
    }
    if cli.version {
        println!("{BROKER_VERSION}");
        return Ok(());
    }
    if cli.sample {
        print_sample_config();
        return Ok(());
    }

    if cli.generate_cert || cli.fingerprint {
        let directory = match cli.config_path.as_deref() {
            Some(path) => BrokerConfig::parse_file(path)
                .map(|config| resolve_directory(&config.directory))
                .unwrap_or_else(|_| {
                    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
                }),
            None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        };
        ensure_private_dir(&directory).map_err(|e| e.to_string())?;
        let cert = cli
            .tls_cert
            .clone()
            .or_else(|| std::env::var("FORCECRAFT_SSL_CERT").ok())
            .map(|path| resolve_path(&directory, &path))
            .unwrap_or_else(|| directory.join("ssl-cert.pem").to_string_lossy().into_owned());
        let key = cli
            .tls_key
            .clone()
            .or_else(|| std::env::var("FORCECRAFT_SSL_KEY").ok())
            .map(|path| resolve_path(&directory, &path))
            .unwrap_or_else(|| directory.join("ssl-key.pem").to_string_lossy().into_owned());
        if cli.fingerprint {
            relay::print_cert_fingerprint(&cert)?;
        } else {
            generate_certificate(Some(&cert), Some(&key), &directory)?;
        }
        return Ok(());
    }

    let config_path = cli
        .config_path
        .as_deref()
        .ok_or("a broker configuration file is required (-c FILE)")?;
    let mut config = BrokerConfig::parse_file(config_path)?;
    config.directory = resolve_directory(&config.directory);
    let directory = config.directory.clone();
    ensure_private_dir(&directory).map_err(|e| e.to_string())?;

    let listen = parse_listen(&config.listen)?;
    let target = Endpoint::parse(&config.target)?;
    if same_listen_endpoint(&listen, &target) {
        return Err("target and listen must be different endpoints".to_string());
    }
    let altservers = resolve_altservers(&config, &listen)?;

    let tls_cert = cli
        .tls_cert
        .clone()
        .or_else(|| std::env::var("FORCECRAFT_SSL_CERT").ok())
        .map(|path| resolve_path(&directory, &path));
    let tls_key = cli
        .tls_key
        .clone()
        .or_else(|| std::env::var("FORCECRAFT_SSL_KEY").ok())
        .map(|path| resolve_path(&directory, &path));
    let tls_ca = cli
        .tls_ca
        .clone()
        .or_else(|| std::env::var("FORCECRAFT_SSL_CA").ok())
        .map(|path| resolve_path(&directory, &path));
    let tls_crl = cli
        .tls_crl
        .clone()
        .or_else(|| std::env::var("FORCECRAFT_SSL_CRL").ok())
        .map(|path| resolve_path(&directory, &path));
    let tls_crl_optional = cli.tls_crl_optional
        || crate::tls_revocation::env_flag(
            crate::tls_revocation::UPSTREAM_CRL_OPTIONAL_ENV,
        );
    let tls_client_ca = cli
        .tls_client_ca
        .clone()
        .or_else(|| {
            std::env::var("FORCECRAFT_TLS_CLIENT_CA")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .or_else(|| config.ssl_client_ca.clone())
        .map(|path| resolve_path(&directory, &path));
    let tls_client_cert_map = cli
        .tls_client_cert_map
        .clone()
        .or_else(|| {
            std::env::var("FORCECRAFT_TLS_CLIENT_CERT_MAP")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .or_else(|| config.ssl_client_cert_map.clone())
        .map(|path| resolve_path(&directory, &path));

    if tls_client_cert_map.is_some() && tls_client_ca.is_none() {
        return Err(
            "client certificate mapping requires --ssl-client-ca (or FORCECRAFT_TLS_CLIENT_CA)"
                .to_string(),
        );
    }
    if tls_client_ca.is_some() && (tls_cert.is_none() || tls_key.is_none()) {
        return Err(
            "client certificate authentication requires --ssl-cert and --ssl-key".to_string(),
        );
    }
    let client_cert_map = match tls_client_cert_map.as_deref() {
        Some(path) => Some(
            ClientCertMap::load(Path::new(path))
                .map_err(|e| format!("client certificate map {path}: {e}"))?,
        ),
        None => None,
    };

    if cli.daemon && !daemonized() {
        let child_args: Vec<String> = args.iter().filter(|arg| *arg != "-d").cloned().collect();
        daemonize(&child_args).map_err(|e| e.to_string())?;
        return Ok(());
    }

    let inbound_tls = match (&tls_cert, &tls_key) {
        (Some(cert), Some(key)) => Some(relay::load_server_tls_with_client_ca(
            cert,
            key,
            tls_client_ca.as_deref(),
        )?),
        (None, None) if listen.tls => {
            return Err("ssl: listen endpoint requires --ssl-cert and --ssl-key".to_string())
        }
        (Some(_), None) | (None, Some(_)) => {
            return Err("both --ssl-cert and --ssl-key are required".to_string())
        }
        _ => None,
    };

    let log_path = config
        .logfile
        .as_deref()
        .map(|path| resolve_path(&directory, path));
    let log = match log_path {
        Some(path) => {
            let mut options = OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let file = options
                .open(&path)
                .map_err(|e| format!("open logfile {path}: {e}"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
            Some(file)
        }
        None => None,
    };
    let upstream_tls = UpstreamTls {
        ca: tls_ca,
        insecure: cli.tls_insecure,
        crl: crate::tls_revocation::load_upstream_crl(
            tls_crl.as_deref(),
            tls_crl_optional,
        )?,
    };
    let debug_level = parse_debug_level(
        &cli.debug
            .iter()
            .cloned()
            .chain(std::iter::once(config.debug_level.clone()))
            .collect::<Vec<_>>(),
    );
    let state = Arc::new(BrokerState {
        config: config.clone(),
        target,
        target_raw: config.target.clone(),
        altservers,
        altserver_raw: config.altservers.clone(),
        upstream_tls,
        client_cert_map,
        active: AtomicU64::new(0),
        connections: AtomicU64::new(0),
        started: Instant::now(),
        log: Mutex::new(log),
        debug_level,
        quiet: cli.quiet,
        listen_port: listen.port,
        directory,
    });

    let ip_limiter = IpLimiter::from_env();

    if let Some(ca_path) = &tls_client_ca {
        let map_path = tls_client_cert_map
            .as_deref()
            .unwrap_or("(none; all certificates use ticket fallback)");
        state.log(&format!(
            "inbound client certificates required: CA {ca_path}; fingerprint map: {map_path}"
        ));
    }

    if let Some(user) = &state.config.service_user {
        // Never log the ticket itself, only the lookup configuration.
        let path = state
            .ticket_path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| "(none)".to_string());
        state.log(&format!(
            "service-user configured: {user}; ticket-file: {path}"
        ));
        let entries = state.config_ticket_entries();
        if select_service_ticket(
            &entries,
            user,
            &state.target_raw,
            &state.target,
        )
        .is_none()
        {
            state.log(&format!(
                "warning: no ticket for service-user '{user}' in {path}; authenticated commands will be rejected"
            ));
        }
    }

    if !cli.quiet {
        crate::safe_eprintln!(
            "{}",
            startup_banner(listen.display(), state.target.display(), state.config.rules.len())
        );
    }
    state.log(&format!(
        "configuration: server.id={} redirection={:?} compress={} debug-level={} started={}",
        state.config.server_id.as_deref().unwrap_or(""),
        state.config.redirection,
        state.config.compress,
        state.debug_level,
        state.started.elapsed().as_millis()
    ));

    let listener = TcpListener::bind((listen.host.as_str(), listen.port))
        .map_err(|e| format!("bind {}: {e}", listen.display()))?;
    if cli.single_threaded {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    if let Err(error) =
                        accept_and_run(stream, inbound_tls.clone(), &state)
                    {
                        state.log(&format!("connection error: {error}"));
                    }
                }
                Err(error) => state.log(&format!("accept error: {error}")),
            }
        }
        return Ok(());
    }

    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(error) => {
                state.log(&format!("accept error: {error}"));
                continue;
            }
        };
        if state.active.load(Ordering::Relaxed) >= max_connections() {
            state.log("connection limit reached; rejecting client");
            continue;
        }
        let ip_guard = match stream.peer_addr() {
            Ok(addr) => match ip_limiter.acquire(addr.ip()) {
                Some(guard) => Some(guard),
                None => {
                    state.log(&format!(
                        "per-IP connection limit {} reached; rejecting {}",
                        ip_limiter.limit(),
                        addr.ip()
                    ));
                    continue;
                }
            },
            Err(_) => None,
        };
        let state = Arc::clone(&state);
        let log_state = Arc::clone(&state);
        let inbound_tls = inbound_tls.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("forcecraft-broker-conn".to_string())
            .stack_size(1024 * 1024)
            .spawn(move || {
                let _ip_guard = ip_guard;
                if let Err(error) = accept_and_run(stream, inbound_tls, &state) {
                    state.log(&format!("connection error: {error}"));
                }
            })
        {
            log_state.log(&format!("cannot spawn connection thread: {error}"));
        }
    }
    Ok(())
}

fn accept_and_run(
    stream: TcpStream,
    inbound_tls: Option<Arc<rustls::ServerConfig>>,
    state: &Arc<BrokerState>,
) -> Result<(), String> {
    stream.set_nodelay(true).ok();
    let client = match inbound_tls {
        Some(config) => accept_tls(stream, config)?,
        None => Connection::Plain(stream),
    };
    handle_connection(client, state)
}

struct ActiveGuard<'a>(&'a AtomicU64);
impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn max_connections() -> u64 {
    std::env::var("FORCECRAFT_MAX_CONNECTIONS")
        .ok()
        .and_then(|value| value.parse().ok())
        .filter(|value| *value > 0)
        .unwrap_or(4096)
}

fn try_active<'a>(active: &'a AtomicU64) -> Option<ActiveGuard<'a>> {
    if active.fetch_add(1, Ordering::Relaxed) >= max_connections() {
        active.fetch_sub(1, Ordering::Relaxed);
        return None;
    }
    Some(ActiveGuard(active))
}

fn handle_connection(client: Connection, state: &Arc<BrokerState>) -> Result<(), String> {
    let Some(_active) = try_active(&state.active) else {
        return Err("connection limit reached".to_string());
    };
    state.connections.fetch_add(1, Ordering::Relaxed);

    client.set_read_timeout(Some(IDLE_POLL)).map_err(|e| e.to_string())?;
    let peer = match &client {
        Connection::Plain(stream) => stream.peer_addr().ok(),
        Connection::ServerTls(stream) => stream.sock.peer_addr().ok(),
        Connection::ClientTls(stream) => stream.sock.peer_addr().ok(),
        Connection::Stdio { .. } => None,
    };
    let mut client = FrameStream::new(client);
    let client_socket = client.connection().socket_clone();
    let closer = relay::SocketCloser::new(client_socket.into_iter());

    // First frame is the client protocol handshake. The reference server often
    // does not answer the handshake until the next client frame, so the broker
    // forwards the handshake together with the first command on the first
    // upstream connection.
    let hello = match client.next_blocking() {
        Ok(Some(frame)) if frame.func() == Some("protocol") => frame,
        Ok(Some(frame)) => {
            closer.close();
            return Err(format!(
                "expected protocol handshake, got '{}'",
                frame.func().unwrap_or("(none)")
            ));
        }
        Ok(None) => return Ok(()),
        Err(error) if client.connection().is_tls() => {
            // A configured client CA makes rustls reject a missing or
            // wrong-CA certificate during the handshake. Surface the reason
            // and close without forwarding anything upstream.
            closer.close();
            return Err(format!("TLS handshake failed: {error}"));
        }
        Err(error) => {
            closer.close();
            return Err(error.to_string());
        }
    };
    if let Some(reason) = duplicate_identity(&hello) {
        closer.close();
        return Err(reason);
    }

    // The handshake has completed while the protocol frame was read, so the
    // peer leaf certificate (when one was presented) is available now. Map it
    // once per connection; a mapped certificate binds every later command to
    // that user. An unmapped certificate deliberately keeps the normal ticket
    // path.
    let certificate_user = state.client_cert_map.as_ref().and_then(|map| {
        let user = client
            .connection()
            .peer_certificate()
            .map(certificate_fingerprint)
            .and_then(|fingerprint| map.current().get(&fingerprint).cloned());
        match &user {
            Some(mapped) => state.log(&format!(
                "inbound client certificate mapped to user '{mapped}'"
            )),
            None if client.connection().peer_certificate().is_some() => {
                state.log("inbound client certificate has no mapping; using ticket fallback")
            }
            None => {}
        }
        user
    });
    if let (Some(mapped), Some(claimed)) = (
        certificate_user.as_deref(),
        hello.get_str("user").filter(|value| !value.is_empty()),
    ) {
        if !claimed.eq_ignore_ascii_case(mapped) {
            closer.close();
            return Err(format!(
                "client certificate identity '{mapped}' does not match requested user '{claimed}'"
            ));
        }
    }

    let ctx = ClientContext::new(&hello, peer);

    // Send the greeting upstream immediately and relay it. Clients that wait
    // for the protocol reply before issuing their first command (notably fcc)
    // would otherwise deadlock behind the broker's first-command batching.
    let mut primed = Some(prime_handshake(state, &state.target, &hello, &mut client)?);
    let mut master_executed = false;
    let mut handshake_sent = primed
        .as_ref()
        .map(|primed| primed.forwarded_protocol)
        .unwrap_or(false);
    if !handshake_sent {
        // Some servers (notably official p4d) withhold the protocol reply until
        // they see the first command, while some clients (fcc) wait for it.
        // Send a synthetic greeting so the client can proceed; the real reply
        // is suppressed later.
        client
            .write(&synthetic_protocol_reply())
            .map_err(|e| format!("synthetic greeting: {e}"))?;
        if let Some(primed) = primed.as_mut() {
            primed.forwarded_protocol = true;
        }
        handshake_sent = true;
    }
    loop {
        let frame = match client.next_blocking().map_err(|e| e.to_string())? {
            Some(frame) => frame,
            None => break,
        };
        if frame.func() == Some("protocol") || frame.func() == Some("release2") {
            continue;
        }
        if let Some(reason) = duplicate_identity(&frame) {
            reject_command(&mut client, "Invalid request.")?;
            closer.close();
            return Err(reason);
        }
        let Some(info) = CommandInfo::from_frame(&frame) else {
            // Follow-up frames outside a command are not expected; ignore them
            // safely rather than corrupting a policy decision.
            continue;
        };

        // A mapped certificate is authoritative for this connection. The
        // harmless discovery probe carries no user and is allowed; every
        // other command must name exactly the mapped account. This check runs
        // before policy matching, triggers and any upstream request, so a
        // mismatch cannot inherit another identity or expose a ticket.
        if let Some(mapped) = certificate_user.as_deref() {
            if info.name != "discover"
                && (info.user.is_empty() || !info.user.eq_ignore_ascii_case(mapped))
            {
                let requested = if info.user.is_empty() {
                    "(missing)".to_string()
                } else {
                    info.user.clone()
                };
                let reason = format!(
                    "Client certificate identity '{mapped}' does not match user '{requested}'."
                );
                reject_command(&mut client, &reason)?;
                closer.close();
                state.log(&format!(
                    "client certificate identity mismatch: mapped={mapped} requested={requested}"
                ));
                return Err(reason);
            }
        }

        // Evaluate the first matching handler. A trigger program may return
        // CONTINUE, which defers to the next matching handler.
        let mut start = 0usize;
        let (decision, rewrite, matched_rule, source) = loop {
            let Some(rule) = state.config.rules[start..]
                .iter()
                .find(|rule| rule.matches(&info))
            else {
                break (Decision::Pass(None), None, None, "default-pass".to_string());
            };

            let mut checkauth_perm: Option<String> = None;
            if rule.checkauth == Some(true) {
                match run_checkauth(state, &hello, &info, &ctx, &mut client, !handshake_sent) {
                    Ok(outcome) => {
                        if outcome.protocol_sent {
                            handshake_sent = true;
                        }
                        checkauth_perm = outcome.max_perm;
                    }
                    Err(reason) => {
                        break (
                            Decision::Reject("Authentication at broker failed!".to_string()),
                            None,
                            Some(rule),
                            format!("checkauth:{reason}"),
                        );
                    }
                }
            }

            match rule.action {
                Action::Pass => {
                    break (
                        Decision::Pass(rule.message.clone()),
                        None,
                        Some(rule),
                        "pass".to_string(),
                    )
                }
                Action::Reject => {
                    let message = rule
                        .message
                        .clone()
                        .unwrap_or_else(|| "Request rejected by broker policy.".to_string());
                    break (
                        Decision::Reject(message),
                        None,
                        Some(rule),
                        "reject".to_string(),
                    )
                }
                Action::Respond => {
                    let message = rule
                        .message
                        .clone()
                        .unwrap_or_else(|| "Request handled by broker policy.".to_string());
                    break (
                        Decision::Respond(message),
                        None,
                        Some(rule),
                        "respond".to_string(),
                    )
                }
                Action::Redirect => {
                    match resolve_redirect(state, rule.destination.as_deref(), master_executed) {
                        Ok(destination) => {
                            break (
                                Decision::Redirect {
                                    destination,
                                    notice: rule.message.clone(),
                                },
                                None,
                                Some(rule),
                                "redirect".to_string(),
                            )
                        }
                        Err(reason) => {
                            break (
                                Decision::Reject(reason.clone()),
                                None,
                                Some(rule),
                                "redirect-error".to_string(),
                            )
                        }
                    }
                }
                Action::Trigger | Action::FilterJson => {
                    let execute = rule
                        .execute
                        .as_deref()
                        .ok_or_else(|| "handler has no execute path".to_string())?;
                    let mode = if rule.action == Action::Trigger {
                        ProgramMode::Trigger
                    } else {
                        ProgramMode::Json
                    };
                    match run_program(
                        state,
                        execute,
                        mode,
                        &info,
                        &ctx,
                        checkauth_perm.as_deref(),
                    ) {
                        Ok(outcome) => match outcome.action {
                            ProgramAction::Continue => {
                                start = rule.index + 1;
                                continue;
                            }
                            ProgramAction::Pass => {
                                break (
                                    Decision::Pass(outcome.message),
                                    outcome.args,
                                    Some(rule),
                                    format!("{}:pass", mode.name()),
                                )
                            }
                            ProgramAction::Reject(message) => {
                                break (
                                    Decision::Reject(message),
                                    outcome.args,
                                    Some(rule),
                                    format!("{}:reject", mode.name()),
                                )
                            }
                            ProgramAction::Respond(message) => {
                                break (
                                    Decision::Respond(message),
                                    outcome.args,
                                    Some(rule),
                                    format!("{}:respond", mode.name()),
                                )
                            }
                            ProgramAction::Redirect(destination) => {
                                match resolve_redirect(
                                    state,
                                    Some(&destination),
                                    master_executed,
                                ) {
                                    Ok(destination) => {
                                        break (
                                            Decision::Redirect {
                                                destination,
                                                notice: outcome.message,
                                            },
                                            outcome.args,
                                            Some(rule),
                                            format!("{}:redirect", mode.name()),
                                        )
                                    }
                                    Err(reason) => {
                                        break (
                                            Decision::Reject(reason.clone()),
                                            outcome.args,
                                            Some(rule),
                                            format!("{}:redirect-error", mode.name()),
                                        )
                                    }
                                }
                            }
                        },
                        Err(reason) => {
                            // Trigger/filter failures are surfaced as a reject
                            // (fail closed) with the operator diagnostic logged.
                            break (
                                Decision::Reject(reason.clone()),
                                None,
                                Some(rule),
                                format!("{}:error", mode.name()),
                            )
                        }
                    }
                }
            }
        };

        let mut frame = frame;
        if let Some(args) = rewrite {
            rewrite_frame_args(&mut frame, &args);
        }
        match decision {
            Decision::Pass(notice) => {
                if let Some(notice) = notice {
                    send_notice(&mut client, &notice).map_err(|e| e.to_string())?;
                }
                match run_remote(
                    state,
                    &state.target,
                    &state.target_raw,
                    &hello,
                    frame,
                    &mut client,
                    &info,
                    primed.take(),
                    !handshake_sent,
                )? {
                    RemoteOutcome::Executed { protocol_forwarded } => {
                        handshake_sent = handshake_sent || protocol_forwarded;
                        if info.name != "discover" {
                            master_executed = true;
                        }
                        state.audit(&info, &ctx, matched_rule, &format!("pass ({source})"));
                    }
                    RemoteOutcome::Rejected => {
                        handshake_sent = true;
                        state.audit(&info, &ctx, matched_rule, &format!("reject ({source})"));
                    }
                }
            }
            Decision::Redirect { destination, notice } => {
                if let Some(notice) = notice {
                    send_notice(&mut client, &notice).map_err(|e| e.to_string())?;
                }
                let forward_protocol = !handshake_sent;
                if state.config.redirection == Redirection::Selective && master_executed {
                    match run_remote(
                        state,
                        &state.target,
                        &state.target_raw,
                        &hello,
                        frame,
                        &mut client,
                        &info,
                        primed.take(),
                        forward_protocol,
                    )? {
                        RemoteOutcome::Executed { protocol_forwarded } => {
                            handshake_sent = handshake_sent || protocol_forwarded;
                        }
                        RemoteOutcome::Rejected => handshake_sent = true,
                    }
                    state.audit(
                        &info,
                        &ctx,
                        matched_rule,
                        &format!("redirect->master (pinned, requested={destination})"),
                    );
                } else {
                    let Some(endpoint) = state.altservers.get(&destination) else {
                        let message = format!(
                            "Request for redirection to alternate server '{destination}' when no such server has been configured"
                        );
                        if !handshake_sent {
                            client
                                .write(&synthetic_protocol_reply())
                                .map_err(|e| format!("send handshake reply: {e}"))?;
                            handshake_sent = true;
                        }
                        reject_command(&mut client, &message)?;
                        state.audit(
                            &info,
                            &ctx,
                            matched_rule,
                            &format!("redirect-error: {message} ({source})"),
                        );
                        continue;
                    };
                    let raw = state
                        .altserver_raw
                        .get(&destination)
                        .cloned()
                        .unwrap_or_else(|| endpoint.display());
                    // The primed greeting belongs to the base target; a
                    // redirect uses its own connection.
                    primed = None;
                    match run_remote(
                        state,
                        endpoint,
                        &raw,
                        &hello,
                        frame,
                        &mut client,
                        &info,
                        None,
                        forward_protocol,
                    ) {
                        Ok(RemoteOutcome::Executed { protocol_forwarded }) => {
                            handshake_sent = handshake_sent || protocol_forwarded;
                            state.audit(
                                &info,
                                &ctx,
                                matched_rule,
                                &format!("redirect->{destination} ({source})"),
                            );
                        }
                        Ok(RemoteOutcome::Rejected) => {
                            handshake_sent = true;
                            state.audit(
                                &info,
                                &ctx,
                                matched_rule,
                                &format!("redirect->{destination} ({source})"),
                            );
                        }
                        Err(error) => {
                            if !handshake_sent {
                                client
                                    .write(&synthetic_protocol_reply())
                                    .map_err(|e| format!("send handshake reply: {e}"))?;
                                handshake_sent = true;
                            }
                            let message = format!(
                                "Broker could not redirect the command to alternate server '{destination}': {error}"
                            );
                            reject_command(&mut client, &message)?;
                            state.audit(
                                &info,
                                &ctx,
                                matched_rule,
                                &format!("redirect-error->{destination}: {error} ({source})"),
                            );
                        }
                    }
                }
            }
            Decision::Reject(message) => {
                if !handshake_sent {
                    client
                        .write(&synthetic_protocol_reply())
                        .map_err(|e| format!("send handshake reply: {e}"))?;
                    handshake_sent = true;
                }
                reject_command(&mut client, &message)?;
                state.audit(
                    &info,
                    &ctx,
                    matched_rule,
                    &format!("reject: {message} ({source})"),
                );
            }
            Decision::Respond(message) => {
                if !handshake_sent {
                    client
                        .write(&synthetic_protocol_reply())
                        .map_err(|e| format!("send handshake reply: {e}"))?;
                    handshake_sent = true;
                }
                respond_command(&mut client, &message)?;
                state.audit(
                    &info,
                    &ctx,
                    matched_rule,
                    &format!("respond: {message} ({source})"),
                );
            }
        }
    }
    closer.close();
    Ok(())
}

fn resolve_redirect(
    state: &BrokerState,
    destination: Option<&str>,
    master_executed: bool,
) -> Result<String, String> {
    let destination =
        destination.ok_or_else(|| "redirect rule has no destination".to_string())?;
    if state.config.redirection == Redirection::Selective && master_executed {
        return Ok(destination.to_string());
    }
    if destination.eq_ignore_ascii_case("random") {
        let mut names: Vec<&String> = state.altservers.keys().collect();
        if names.is_empty() {
            return Err(
                "Request for redirection to alternate server 'random' when no such server has been configured"
                    .to_string(),
            );
        }
        names.sort();
        let index = (unix_timestamp() as usize) % names.len();
        return Ok(names[index].clone());
    }
    if !state.altservers.contains_key(destination) {
        return Err(format!(
            "Request for redirection to alternate server '{destination}' when no such server has been configured"
        ));
    }
    Ok(destination.to_string())
}

fn synthetic_protocol_reply() -> Message {
    let mut reply = Message::new();
    reply
        .put("broker", "3")
        .put("xfiles", "7")
        .put("server", "3")
        .put("server2", "61")
        .put("serverID", "")
        .put("revver", "10")
        .put("tzoffset", crate::datetime::tz_offset_now().to_string())
        .put("extensionsEnabled", "1")
        .put("clientStatsFunc", "client-Stats")
        .put("func", "protocol");
    reply
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProgramMode {
    /// Reference-compatible trigger: line-oriented request and response.
    Trigger,
    /// Clean-room JSON filter (extension).
    Json,
}

impl ProgramMode {
    fn name(self) -> &'static str {
        match self {
            ProgramMode::Trigger => "trigger",
            ProgramMode::Json => "filter-json",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProgramAction {
    Pass,
    Reject(String),
    Respond(String),
    Redirect(String),
    Continue,
}

#[derive(Debug, Clone)]
struct ProgramOutcome {
    action: ProgramAction,
    message: Option<String>,
    args: Option<Vec<String>>,
}

/// Render an invalid trigger response using the reference broker's wording.
fn invalid_trigger_response(execute: &str, response: &str) -> String {
    format!(
        "Invalid response from broker trigger '{execute}':\n\n\t{}\n\nis not a valid response.",
        response.trim_end()
    )
}

fn unquote_trigger_message(value: &str) -> String {
    let value = value.trim();
    let inner = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        &value[1..value.len() - 1]
    } else {
        value
    };
    inner.to_string()
}

/// Parse and validate a reference trigger response. Only the documented
/// uppercase actions are accepted; REJECT/RESPOND require a message and
/// REDIRECT requires an altserver name.
fn parse_trigger_response(execute: &str, text: &str) -> Result<ProgramAction, String> {
    let response = text.trim();
    if response.is_empty() {
        return Err(invalid_trigger_response(execute, text));
    }
    let mut action: Option<String> = None;
    let mut message: Option<String> = None;
    let mut altserver: Option<String> = None;
    for line in response.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(invalid_trigger_response(execute, text));
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "action" => action = Some(value.to_string()),
            "message" => message = Some(unquote_trigger_message(value)),
            "altserver" => altserver = Some(value.to_string()),
            // Unknown response keys are ignored, as in the reference parser.
            _ => {}
        }
    }
    let Some(action) = action else {
        return Err(invalid_trigger_response(execute, text));
    };
    match action.as_str() {
        "PASS" => Ok(ProgramAction::Pass),
        "REJECT" => match message.filter(|value| !value.is_empty()) {
            Some(message) => Ok(ProgramAction::Reject(message)),
            None => Err(invalid_trigger_response(execute, text)),
        },
        "RESPOND" => match message.filter(|value| !value.is_empty()) {
            Some(message) => Ok(ProgramAction::Respond(message)),
            None => Err(invalid_trigger_response(execute, text)),
        },
        "REDIRECT" => match altserver.filter(|value| !value.is_empty()) {
            Some(altserver) => Ok(ProgramAction::Redirect(altserver)),
            None => Err(invalid_trigger_response(execute, text)),
        },
        "CONTINUE" => Ok(ProgramAction::Continue),
        other => Err(format!("Invalid action '{other}'.")),
    }
}

fn percent_encode_nonprintable(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        if (0x20..=0x7e).contains(byte) {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn trigger_input(
    state: &BrokerState,
    info: &CommandInfo,
    ctx: &ClientContext,
    max_perm: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("brokerListenPort: {}\n", state.listen_port));
    out.push_str(&format!(
        "brokerTargetPort: {}\n",
        state.target_raw
    ));
    out.push_str(&format!("command: {}\n", percent_encode_nonprintable(&info.name)));
    out.push_str(&format!("clientProg: {}\n", percent_encode_nonprintable(&info.prog)));
    out.push_str(&format!(
        "clientVersion: {}\n",
        percent_encode_nonprintable(&info.version)
    ));
    out.push_str(&format!(
        "clientProtocol: {}\n",
        percent_encode_nonprintable(&ctx.client_protocol)
    ));
    out.push_str(&format!(
        "apiProtocol: {}\n",
        percent_encode_nonprintable(&ctx.api_protocol)
    ));
    out.push_str(&format!(
        "workspace: {}\n",
        percent_encode_nonprintable(&info.workspace)
    ));
    out.push_str(&format!("user: {}\n", percent_encode_nonprintable(&info.user)));
    out.push_str(&format!(
        "clientIp: {}\n",
        percent_encode_nonprintable(&ctx.peer_ip)
    ));
    out.push_str(&format!(
        "clientHost: {}\n",
        percent_encode_nonprintable(&info.host)
    ));
    out.push_str(&format!("cwd: {}\n", percent_encode_nonprintable(&info.cwd)));
    out.push_str(&format!(
        "clientPort: {}\n",
        percent_encode_nonprintable(&ctx.client_port)
    ));
    if let Some(perm) = max_perm {
        out.push_str(&format!("maxPerm: {perm}\n"));
    }
    out.push_str(&format!("argCount: {}\n", info.positional.len()));
    for (index, arg) in info.positional.iter().enumerate() {
        out.push_str(&format!(
            "Arg{index}: {}\n",
            percent_encode_nonprintable(arg)
        ));
    }
    out
}

#[derive(Debug, Clone)]
struct CheckAuthOutcome {
    max_perm: Option<String>,
    protocol_sent: bool,
}

fn perm_rank(value: &str) -> u8 {
    match value.trim().to_ascii_lowercase().as_str() {
        "super" => 7,
        "admin" => 6,
        "write" => 5,
        "open" => 4,
        "read" => 3,
        "list" => 2,
        "review" => 1,
        _ => 0,
    }
}

fn checkauth_probe_command(info: &CommandInfo) -> Message {
    let mut probe = Message::new();
    probe
        .put("user", info.user.as_str())
        .put("client", info.workspace.as_str())
        .put("cwd", info.cwd.as_str())
        .put("host", info.host.as_str())
        .put("prog", info.prog.as_str())
        .put("version", info.version.as_str())
        .put("os", "UNIX")
        .put("", "-m")
        .put("func", "user-protects");
    probe
}

/// Validate the user's access before honoring a handler with
/// `checkauth = true`, mirroring the reference broker's `p4 protects -m`
/// probe on the user's connection. Auth challenges are relayed to the client
/// when no service-user ticket is in play; probe output is not shown to the
/// user.
fn run_checkauth(
    state: &BrokerState,
    hello: &Message,
    info: &CommandInfo,
    _ctx: &ClientContext,
    client: &mut FrameStream,
    forward_protocol: bool,
) -> Result<CheckAuthOutcome, String> {
    let upstream = connect_endpoint(&state.target, &state.upstream_tls)?;
    let mut upstream = FrameStream::new(upstream);
    upstream
        .set_read_timeout(Some(IDLE_POLL))
        .map_err(|e| e.to_string())?;
    let server_socket = upstream.connection().socket_clone();
    let closer = relay::SocketCloser::new(server_socket.into_iter());

    // This probe is broker-originated, so it may answer a challenge addressed
    // to the configured service user with that user's ticket. The ticket is
    // only selected when the probe runs as the service user; a challenge for
    // any other identity is still relayed to the client.
    let service_auth = state.config.service_user.is_some();
    let service_ticket = state
        .config
        .service_user
        .as_deref()
        .filter(|user| user.eq_ignore_ascii_case(&info.user))
        .and_then(|_| state.service_ticket_for(&state.target, &state.target_raw));
    let mut service_pending = false;
    let mut failed = false;
    let mut completed = false;
    let mut failure_detail = String::new();
    let mut max_perm: Option<String> = None;
    let mut protocol_sent = false;
    let mut protocol_handled = false;
    let deadline = Instant::now() + Duration::from_secs(state.config.handler_timeout_secs);

    upstream
        .write(hello)
        .map_err(|e| format!("checkauth handshake: {e}"))?;
    upstream
        .write(&checkauth_probe_command(info))
        .map_err(|e| format!("checkauth probe: {e}"))?;

    'probe: loop {
        if Instant::now() >= deadline {
            closer.close();
            return Err(format!(
                "authentication probe timed out after {} seconds",
                state.config.handler_timeout_secs
            ));
        }
        match upstream.poll().map_err(|e| e.to_string())? {
            Poll::Frame(frame) => {
                match frame.func() {
                    Some("protocol") => {
                        if forward_protocol && !protocol_handled {
                            client
                                .write(&frame)
                                .map_err(|e| format!("checkauth protocol -> client: {e}"))?;
                            protocol_sent = true;
                        }
                        protocol_handled = true;
                        continue;
                    }
                    Some("client-Crypto") if service_auth => {
                        let challenge_user = frame.get_str("user").unwrap_or("");
                        let is_service_user = state
                            .config
                            .service_user
                            .as_deref()
                            .map(|user| user.eq_ignore_ascii_case(challenge_user))
                            .unwrap_or(false);
                        if is_service_user {
                            if let Some(ticket) = &service_ticket {
                                let challenge = frame.get_str("token").unwrap_or("");
                                let response = ticket_response(
                                    &ticket.hash,
                                    challenge,
                                    &state.target.authority(),
                                );
                                let mut reply = Message::new();
                                reply
                                    .put("daddr", state.target.authority())
                                    .put("token", response)
                                    .put("func", "crypto");
                                upstream
                                    .write(&reply)
                                    .map_err(|e| format!("checkauth service-user: {e}"))?;
                                service_pending = true;
                            } else {
                                let mut reply = Message::new();
                                reply
                                    .put("daddr", state.target.authority())
                                    .put("token", "")
                                    .put("func", "crypto");
                                upstream
                                    .write(&reply)
                                    .map_err(|e| format!("checkauth service-user: {e}"))?;
                                service_pending = true;
                                failed = true;
                                failure_detail = "no service-user ticket".to_string();
                            }
                            continue;
                        }
                        // Otherwise fall through and relay the challenge.
                        client
                            .write(&frame)
                            .map_err(|e| format!("checkauth auth -> client: {e}"))?;
                        continue;
                    }
                    Some("flush1") if service_pending => {
                        upstream
                            .write(&flush2_for(&frame))
                            .map_err(|e| format!("checkauth flush: {e}"))?;
                        service_pending = false;
                        continue;
                    }
                    Some("client-Crypto") | Some("flush1") => {
                        // Pass-through authentication: the client supplies the
                        // ticket response.
                        client
                            .write(&frame)
                            .map_err(|e| format!("checkauth auth -> client: {e}"))?;
                        continue;
                    }
                    Some("client-Message") => {
                        if frame_mentions_auth_failure(&frame) {
                            failed = true;
                            failure_detail = "authentication failed".to_string();
                        }
                        if let Some(perm) = frame.get_str("perm") {
                            if perm_rank(perm) >= max_perm.as_deref().map(perm_rank).unwrap_or(0) {
                                max_perm = Some(perm.to_string());
                            }
                        } else if let Some(fmt) = frame.get_str("fmt0") {
                            let first = fmt.split_whitespace().next().unwrap_or("");
                            if perm_rank(first) > 0 {
                                max_perm = Some(first.to_string());
                            }
                        }
                        // Probe output is intentionally hidden from the client.
                        continue;
                    }
                    Some("release") => {
                        completed = true;
                        break 'probe;
                    }
                    _ => {
                        // Other probe output (e.g. client-FstatInfo) is hidden.
                        continue;
                    }
                }
            }
            Poll::Idle => {}
            Poll::Closed => {
                failed = true;
                failure_detail = "authentication probe closed before release".to_string();
                break 'probe;
            }
        }
        if Instant::now() >= deadline {
            closer.close();
            return Err(format!(
                "authentication probe timed out after {} seconds",
                state.config.handler_timeout_secs
            ));
        }
        match client.poll().map_err(|e| e.to_string())? {
            Poll::Frame(frame) => {
                let func = frame.func().unwrap_or("");
                if let Some(reason) = duplicate_identity(&frame) {
                    failed = true;
                    failure_detail = reason;
                    break 'probe;
                }
                if !is_control_frame(func) {
                    failed = true;
                    failure_detail = "unexpected client frame during authentication".to_string();
                    break 'probe;
                }
                if func == "crypto" && frame.get_str("token").unwrap_or("").is_empty() {
                    failed = true;
                    failure_detail = "empty client ticket response".to_string();
                }
                upstream
                    .write(&frame)
                    .map_err(|e| format!("checkauth client -> upstream: {e}"))?;
            }
            Poll::Idle => {}
            Poll::Closed => {
                closer.close();
                return Err("client disconnected during authentication check".to_string());
            }
        }
    }
    closer.close();
    if !completed && !failed {
        failed = true;
        failure_detail = "authentication probe ended without release".to_string();
    }
    if failed {
        return Err(failure_detail);
    }
    Ok(CheckAuthOutcome {
        max_perm,
        protocol_sent,
    })
}

fn run_program(
    state: &BrokerState,
    execute: &str,
    mode: ProgramMode,
    info: &CommandInfo,
    ctx: &ClientContext,
    max_perm: Option<&str>,
) -> Result<ProgramOutcome, String> {
    let payload = match mode {
        ProgramMode::Trigger => trigger_input(state, info, ctx, max_perm),
        ProgramMode::Json => {
            let input = FilterInput {
                command: info.name.clone(),
                args: info.positional.clone(),
                flags: info.flags.clone(),
                user: info.user.clone(),
                workspace: info.workspace.clone(),
                prog: info.prog.clone(),
                version: info.version.clone(),
                target: state.target_raw.clone(),
            };
            serde_json::to_string(&input).map_err(|e| format!("filter input: {e}"))?
        }
    };
    let program = PathBuf::from(resolve_path(&state.directory, execute));
    let mut command = Command::new(&program);
    command
        // Explicit, bounded sandbox: no inherited environment, fixed working
        // directory, no shell interpretation.
        .current_dir(&state.directory)
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", &state.directory)
        .env("LC_ALL", "C")
        .env("P4BROKER_COMMAND", &info.name)
        .env("FCCBROKER_COMMAND", &info.name)
        .env("P4BROKER_USER", &info.user)
        .env("FCCBROKER_USER", &info.user)
        .env("P4BROKER_CLIENT", &info.workspace)
        .env("FCCBROKER_CLIENT", &info.workspace)
        .env("P4BROKER_PROG", &info.prog)
        .env("FCCBROKER_PROG", &info.prog)
        .env("P4BROKER_VERSION", &info.version)
        .env("FCCBROKER_VERSION", &info.version)
        .env("P4BROKER_TARGET", &state.target_raw)
        .env("FCCBROKER_TARGET", &state.target_raw)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|e| {
        format!("Broker error executing '{execute}': {e}")
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(error) = stdin.write_all(payload.as_bytes()) {
            state.trace(&format!("trigger {execute}: write input: {error}"));
        }
        // Dropping stdin closes the pipe so the program sees EOF.
    }
    // Drain stdout/stderr concurrently so a chatty program cannot fill a pipe
    // buffer and deadlock while we wait for it to exit.
    let stdout_reader = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut data = Vec::new();
            let _ = out.read_to_end(&mut data);
            data
        })
    });
    let stderr_reader = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut data = Vec::new();
            let _ = err.read_to_end(&mut data);
            data
        })
    });
    let timeout_secs = state.config.handler_timeout_secs;
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        match child
            .try_wait()
            .map_err(|e| format!("wait for '{execute}': {e}"))?
        {
            Some(_) => break,
            None if Instant::now() >= deadline => {
                #[cfg(unix)]
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                state.trace(&format!(
                    "trigger {execute}: killed after {timeout_secs} seconds"
                ));
                return Err(format!(
                    "Broker error executing '{execute}': timeout after {timeout_secs} seconds"
                ));
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let stdout = stdout_reader
        .map(|reader| reader.join().unwrap_or_default())
        .unwrap_or_default();
    let stderr = stderr_reader
        .map(|reader| reader.join().unwrap_or_default())
        .unwrap_or_default();
    let status = child
        .try_wait()
        .map_err(|e| format!("program status: {e}"))?
        .ok_or("program did not exit")?;
    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr).trim().to_string();
        if !detail.is_empty() {
            state.trace(&format!("trigger {execute}: {status}: {detail}"));
        }
        // The reference broker honours a syntactically valid response even if
        // the program exits non-zero; invalid output is rejected below.
    }
    let text = String::from_utf8_lossy(&stdout).into_owned();
    match mode {
        ProgramMode::Trigger => {
            let action = parse_trigger_response(execute, &text)?;
            let message = if matches!(action, ProgramAction::Reject(_) | ProgramAction::Respond(_)) {
                None
            } else {
                // PASS may carry an informational message.
                text.lines()
                    .find_map(|line| {
                        line.trim()
                            .strip_prefix("message:")
                            .map(|value| unquote_trigger_message(value))
                    })
                    .filter(|value| !value.is_empty())
            };
            Ok(ProgramOutcome {
                action,
                message,
                args: None,
            })
        }
        ProgramMode::Json => {
            let output: FilterOutput = serde_json::from_slice(&stdout)
                .map_err(|e| format!("filter returned invalid JSON: {e}"))?;
            let action = match output.action.trim().to_ascii_lowercase().as_str() {
                "pass" => ProgramAction::Pass,
                "reject" => ProgramAction::Reject(
                    output.message.clone().unwrap_or_default(),
                ),
                "redirect" => {
                    ProgramAction::Redirect(output.destination.clone().unwrap_or_default())
                }
                other => return Err(format!("unknown filter action '{other}'")),
            };
            Ok(ProgramOutcome {
                action,
                message: output.message,
                args: output.args,
            })
        }
    }
}

/// Replace the positional arguments of a command frame while preserving its
/// metadata records.
fn rewrite_frame_args(frame: &mut Message, args: &[String]) {
    let mut next = 0usize;
    let mut fields = Vec::with_capacity(frame.fields.len() + args.len());
    for (key, value) in frame.fields.drain(..) {
        if key.is_empty() {
            if let Some(arg) = args.get(next) {
                fields.push((Vec::new(), arg.as_bytes().to_vec()));
            }
            next += 1;
        } else {
            fields.push((key, value));
        }
    }
    if next < args.len() {
        let insert_at = fields
            .iter()
            .position(|(key, _)| !key.is_empty())
            .unwrap_or(fields.len());
        for arg in &args[next..] {
            fields.insert(insert_at, (Vec::new(), arg.as_bytes().to_vec()));
        }
    }
    frame.fields = fields;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemoteOutcome {
    Executed { protocol_forwarded: bool },
    Rejected,
}

#[allow(dead_code)]
fn is_auth_command(name: &str) -> bool {
    matches!(name, "login" | "login2" | "logout" | "passwd")
}

struct PrimedUpstream {
    stream: FrameStream,
    /// True when the protocol reply was already relayed to the client.
    forwarded_protocol: bool,
}

/// Send the client handshake to the base target immediately and relay any
/// greeting frames. The p4 client protocol batcher means the reply may not
/// arrive until a command is sent; in that case this returns the still-open
/// connection after a short grace period so the first command can use it.
fn prime_handshake(
    state: &BrokerState,
    target: &Endpoint,
    hello: &Message,
    client: &mut FrameStream,
) -> Result<PrimedUpstream, String> {
    let upstream = connect_endpoint(target, &state.upstream_tls)?;
    let mut stream = FrameStream::new(upstream);
    stream
        .set_read_timeout(Some(IDLE_POLL))
        .map_err(|e| e.to_string())?;
    stream
        .write(hello)
        .map_err(|e| format!("handshake {}: {e}", target.display()))?;
    let deadline = Instant::now() + Duration::from_millis(150);
    let mut forwarded_protocol = false;
    loop {
        match stream.poll().map_err(|e| e.to_string())? {
            Poll::Frame(frame) => {
                if frame.func() == Some("protocol") && !forwarded_protocol {
                    client
                        .write(&frame)
                        .map_err(|e| format!("handshake -> client: {e}"))?;
                    forwarded_protocol = true;
                    // The p4 client sends its first command as soon as it has
                    // the greeting; return promptly so the command can use
                    // this connection.
                    break;
                }
                client
                    .write(&frame)
                    .map_err(|e| format!("handshake -> client: {e}"))?;
                if Instant::now() >= deadline {
                    break;
                }
            }
            Poll::Idle => {
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Poll::Closed => break,
        }
    }
    Ok(PrimedUpstream {
        stream,
        forwarded_protocol,
    })
}

fn flush2_for(flush1: &Message) -> Message {
    let mut reply = Message::new();
    reply
        .put("himark", flush1.get_str("himark").unwrap_or("0"))
        .put("flushHard", flush1.get_str("flushHard").unwrap_or(""))
        .put("fseq", flush1.get_str("fseq").unwrap_or("0"))
        .put("func", "flush2");
    reply
}

/// Return the reconnect line carried by a server's fenced/stale-master
/// refusal. The broker relays the record to the client unchanged and logs the
/// notice so its operator can point the broker at the promoted commit server.
fn frame_failover_reconnect_notice(frame: &Message) -> Option<String> {
    let mut text = String::new();
    for (key, value) in &frame.fields {
        if key == b"message" || key == b"fmt0" || key == b"reason" {
            text.push_str(&String::from_utf8_lossy(value));
            text.push(' ');
        }
    }
    let lower = text.to_ascii_lowercase();
    if !lower.contains("is fenced at epoch")
        && !lower.contains("reconnect clients and brokers")
    {
        return None;
    }
    let cleaned: String = text
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect();
    Some(format!(
        "failover: target returned a fenced/stale-master refusal; reconnect required: {}",
        cleaned.trim()
    ))
}

fn frame_mentions_auth_failure(frame: &Message) -> bool {
    let mut text = String::new();
    for (key, value) in &frame.fields {
        if key.ends_with(b"fmt0") || key.ends_with(b"fmt1") || key == b"reason" {
            text.push_str(&String::from_utf8_lossy(value));
            text.push(' ');
        }
    }
    let lower = text.to_ascii_lowercase();
    ["invalid", "session has expired", "login again", "must be set", "authentication"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn run_remote(
    state: &BrokerState,
    target: &Endpoint,
    target_raw: &str,
    hello: &Message,
    command: Message,
    client: &mut FrameStream,
    info: &CommandInfo,
    primed: Option<PrimedUpstream>,
    forward_protocol: bool,
) -> Result<RemoteOutcome, String> {
    // Retained for signature stability; policy/trigger data comes from info at
    // the call site.
    let _ = (target_raw, info);
    let mut protocol_forwarded = false;
    let mut hello_written = false;
    let mut upstream = match primed {
        Some(primed) => {
            protocol_forwarded = primed.forwarded_protocol;
            primed.stream
        }
        None => {
            let upstream = connect_endpoint(target, &state.upstream_tls)?;
            let mut upstream = FrameStream::new(upstream);
            upstream
                .set_read_timeout(Some(IDLE_POLL))
                .map_err(|e| e.to_string())?;
            upstream
                .write(hello)
                .map_err(|e| format!("handshake {}: {e}", target.display()))?;
            hello_written = true;
            upstream
        }
    };
    upstream
        .set_read_timeout(Some(IDLE_POLL))
        .map_err(|e| e.to_string())?;
    let server_socket = upstream.connection().socket_clone();
    let closer = relay::SocketCloser::new(server_socket.into_iter());

    // `service-user`: answer challenges addressed to the service user with its
    // ticket. Every other user's challenge is relayed to that client so its
    // own ticket is used (a ticket is bound to the challenged user).
    // Client login/password commands always pass through untouched.
    // The service-user ticket is for broker-originated probes (checkauth), not
    // for answering a client's challenge: doing so would let any client claim
    // the service user's identity without a ticket. Client challenges are
    // relayed so the client's own ticket is used.
    let service_ticket = None::<ServiceTicket>;
    let service_auth = false;
    let mut service_pending = false;
    let mut service_failed = false;
    let mut service_attempted = false;
    let mut service_authed = false;

    // The server batches its protocol reply until it sees the next frame; for
    // a freshly opened connection send the handshake and the command together.
    if !hello_written {
        upstream
            .write(hello)
            .map_err(|e| format!("handshake {}: {e}", target.display()))?;
    }
    upstream
        .write(&command)
        .map_err(|e| format!("send command to {}: {e}", target.display()))?;

    let mut protocol_skipped = false;
    loop {
        match upstream.poll().map_err(|e| e.to_string())? {
            Poll::Frame(frame) => {
                if frame.func() == Some("protocol") && !forward_protocol && !protocol_skipped {
                    // The client already received its handshake from the first
                    // upstream connection; do not send a second one.
                    protocol_skipped = true;
                    continue;
                }
                if frame.func() == Some("protocol") {
                    protocol_forwarded = true;
                }
                if frame.func() == Some("client-Crypto") && service_auth {
                    let challenge_user = frame.get_str("user").unwrap_or("");
                    let is_service_user = state
                        .config
                        .service_user
                        .as_deref()
                        .map(|user| user.eq_ignore_ascii_case(challenge_user))
                        .unwrap_or(false);
                    if is_service_user {
                        if let Some(ticket) = &service_ticket {
                            let challenge = frame.get_str("token").unwrap_or("");
                            let response =
                                ticket_response(&ticket.hash, challenge, &target.authority());
                            let mut reply = Message::new();
                            reply
                                .put("daddr", target.authority())
                                .put("token", response)
                                .put("func", "crypto");
                            upstream
                                .write(&reply)
                                .map_err(|e| format!("service-user authentication: {e}"))?;
                            service_pending = true;
                            service_attempted = true;
                            state.trace(&format!(
                                "service-user {} authenticated to {}",
                                ticket.user,
                                target.display()
                            ));
                        } else {
                            // Fail closed, but still complete the server's
                            // challenge handshake so it can release instead of
                            // waiting forever for a response.
                            let mut reply = Message::new();
                            reply
                                .put("daddr", target.authority())
                                .put("token", "")
                                .put("func", "crypto");
                            upstream
                                .write(&reply)
                                .map_err(|e| format!("service-user authentication: {e}"))?;
                            service_pending = true;
                            service_attempted = true;
                            service_failed = true;
                        }
                        continue;
                    }
                    // A challenge for any other user must be answered by the
                    // client: a ticket is bound to the user named in the
                    // challenge, so the service ticket cannot stand in for it.
                }
                if frame.func() == Some("flush1") && service_pending {
                    upstream
                        .write(&flush2_for(&frame))
                        .map_err(|e| format!("service-user flush: {e}"))?;
                    service_pending = false;
                    service_authed = true;
                    continue;
                }
                if frame.func() == Some("client-Message")
                    && service_attempted
                    && !service_authed
                    && frame_mentions_auth_failure(&frame)
                {
                    service_failed = true;
                }
                if service_failed {
                    if frame.func() == Some("release") {
                        closer.close();
                        reject_command(client, "Authentication at broker failed!")?;
                        return Ok(RemoteOutcome::Rejected);
                    }
                    continue;
                }
                if frame.func() == Some("release") {
                    if service_failed || (service_attempted && !service_authed) {
                        closer.close();
                        reject_command(client, "Authentication at broker failed!")?;
                        return Ok(RemoteOutcome::Rejected);
                    }
                    // One command per upstream connection: do not consume the
                    // client's next command (or release2) here. Leaving it in
                    // the client stream lets the outer loop apply policy to it
                    // and matches the reference broker's per-command model.
                    client
                        .write(&frame)
                        .map_err(|e| format!("upstream -> client: {e}"))?;
                    break;
                }
                if frame.func() == Some("client-Message") {
                    if let Some(notice) = frame_failover_reconnect_notice(&frame) {
                        state.log(&notice);
                    }
                }
                client
                    .write(&frame)
                    .map_err(|e| format!("upstream -> client: {e}"))?;
            }
            Poll::Idle => {}
            Poll::Closed => {
                // The target went away before it sent `release`. Never fall
                // through as if the command completed: the client would wait
                // forever (or keep a truncated reply). Report a failed command
                // so the client gets a clean release, and leave the client
                // connection usable. The next command opens a fresh upstream
                // connection because the primed one has been consumed.
                closer.close();
                if service_failed || (service_attempted && !service_authed) {
                    reject_command(client, "Authentication at broker failed!")?;
                } else {
                    reject_command(
                        client,
                        "Broker lost the connection to the target before the command completed.",
                    )?;
                }
                return Ok(RemoteOutcome::Rejected);
            }
        }
        match client.poll().map_err(|e| e.to_string())? {
            Poll::Frame(frame) => {
                let func = frame.func().unwrap_or("");
                if func == "release2" {
                    // release2 belongs to the command that just completed; do
                    // not forward it to the next command's connection.
                    continue;
                }
                if let Some(reason) = duplicate_identity(&frame) {
                    closer.close();
                    reject_command(client, "Invalid request.")?;
                    return Err(reason);
                }
                if !is_control_frame(func) {
                    // A pipelined client command must not bypass policy.
                    closer.close();
                    reject_command(client, "Unexpected command during request.")?;
                    return Ok(RemoteOutcome::Rejected);
                }
                upstream
                    .write(&frame)
                    .map_err(|e| format!("client -> upstream: {e}"))?;
            }
            Poll::Idle => {}
            Poll::Closed => break,
        }
    }
    closer.close();
    if service_failed || (service_attempted && !service_authed) {
        reject_command(client, "Authentication at broker failed!")?;
        return Ok(RemoteOutcome::Rejected);
    }
    Ok(RemoteOutcome::Executed { protocol_forwarded })
}

/// Reject frames whose policy view would differ from what the server executes.
/// p4d uses the first occurrence of each field; a duplicate with a different
/// value is a policy/identity bypass.
fn duplicate_identity(frame: &Message) -> Option<String> {
    const KEYS: &[&str] = &[
        "func", "user", "client", "prog", "version", "host", "cwd", "port", "api",
    ];
    for key in KEYS {
        let values: Vec<&[u8]> = frame
            .fields
            .iter()
            .filter(|(name, _)| name.as_slice() == key.as_bytes())
            .map(|(_, value)| value.as_slice())
            .collect();
        if values.is_empty() {
            continue;
        }
        if *key == "func" && values.len() != 1 {
            return Some("request contains multiple func fields".to_string());
        }
        if values.iter().any(|value| *value != values[0]) {
            return Some(format!("request contains conflicting {key} fields"));
        }
    }
    None
}

/// Client frames that may arrive while a command is in flight.
fn is_control_frame(func: &str) -> bool {
    // `dm-*` frames are replies to prompts/spec requests within the command and
    // are safe to relay. A new `user-*` command is never part of an in-flight
    // request and would bypass policy; empty funcs are rejected as malformed.
    !func.is_empty() && !func.starts_with("user-")
}

fn reject_command(client: &mut FrameStream, message: &str) -> Result<(), String> {
    let mut msg = Message::new();
    msg.put("code0", "822162650")
        .put("fmt0", "%reason%")
        .put("reason", message)
        .put("func", "client-Message");
    client
        .write(&msg)
        .map_err(|e| format!("send reject message: {e}"))?;
    let mut release = Message::new();
    release.put("func", "release");
    client
        .write(&release)
        .map_err(|e| format!("send reject release: {e}"))?;

    // Wait for release2/EOF so the next command starts on a clean boundary.
    loop {
        match client.poll().map_err(|e| e.to_string())? {
            Poll::Frame(frame) if frame.func() == Some("release2") => break,
            Poll::Frame(_) => {}
            Poll::Idle => {}
            Poll::Closed => break,
        }
    }
    Ok(())
}

fn respond_command(client: &mut FrameStream, message: &str) -> Result<(), String> {
    let mut msg = Message::new();
    msg.put("code0", "285226586")
        .put("fmt0", "%message%")
        .put("message", message)
        .put("func", "client-Message");
    client
        .write(&msg)
        .map_err(|e| format!("send respond message: {e}"))?;
    let mut release = Message::new();
    release.put("func", "release");
    client
        .write(&release)
        .map_err(|e| format!("send respond release: {e}"))?;
    loop {
        match client.poll().map_err(|e| e.to_string())? {
            Poll::Frame(frame) if frame.func() == Some("release2") => break,
            Poll::Frame(_) => {}
            Poll::Idle => {}
            Poll::Closed => break,
        }
    }
    Ok(())
}

/// Informational message attached to a PASS handler or filter response. It is
/// sent before the command output, matching the reference broker.
fn send_notice(client: &mut FrameStream, message: &str) -> Result<(), String> {
    let mut msg = Message::new();
    msg.put("code0", "285226586")
        .put("fmt0", "%message%")
        .put("message", message)
        .put("func", "client-Message");
    client
        .write(&msg)
        .map_err(|e| format!("send notice: {e}"))
}

#[derive(Debug, Serialize, Deserialize)]
struct FilterInput {
    command: String,
    args: Vec<String>,
    flags: String,
    user: String,
    workspace: String,
    prog: String,
    version: String,
    target: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct FilterOutput {
    action: String,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    destination: Option<String>,
    #[serde(default)]
    args: Option<Vec<String>>,
}

fn resolve_directory(value: &Path) -> PathBuf {
    if value.is_absolute() {
        value.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(value)
    }
}

fn resolve_path(directory: &Path, value: &str) -> String {
    let path = Path::new(value);
    if path.is_absolute() {
        value.to_string()
    } else {
        directory.join(path).to_string_lossy().into_owned()
    }
}

fn generate_certificate(
    cert: Option<&str>,
    key: Option<&str>,
    directory: &Path,
) -> Result<(), String> {
    let cert = cert
        .map(PathBuf::from)
        .unwrap_or_else(|| directory.join("ssl-cert.pem"));
    let key = key
        .map(PathBuf::from)
        .unwrap_or_else(|| directory.join("ssl-key.pem"));
    ensure_private_dir(directory).map_err(|e| e.to_string())?;
    let status = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-sha256",
            "-days",
            "3650",
            "-subj",
            "/CN=ForceCraft Broker",
            "-addext",
            "subjectAltName=DNS:localhost,IP:127.0.0.1",
            "-keyout",
            &key.to_string_lossy(),
            "-out",
            &cert.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("run openssl: {e}"))?;
    if !status.success() {
        return Err("openssl failed to generate a certificate".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&key)
            .map_err(|e| e.to_string())?
            .permissions();
        permissions.set_mode(0o600);
        let _ = fs::set_permissions(&key, permissions);
    }
    println!(
        "generated certificate {} and key {}",
        cert.display(),
        key.display()
    );
    println!("fingerprint: {}", relay::pem_fingerprint(&cert.to_string_lossy())?);
    Ok(())
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// One-line startup notice. The shipped compatibility surface prints a name
/// followed by a single `starting` notice; this implementation reports the
/// bound endpoint, the upstream and the loaded rule count instead, keeping the
/// notice on one stream and one line.
fn startup_banner(
    listen: impl std::fmt::Display,
    target: impl std::fmt::Display,
    rules: usize,
) -> String {
    format!("forcecraft-broker: listening on {listen} -> {target} ({rules} rule(s))")
}

fn print_usage() {
    println!(
        "forcecraft-broker {BROKER_VERSION_DATE}\n\n\
Usage: forcecraft-broker [options]\n\n\
\t-C              print a sample configuration file\n\
\t-c <file>       path to configuration file\n\
\t-d              run as a daemon (re-exec detached)\n\
\t-f              run single-threaded\n\
\t-h              print this message\n\
\t-q              suppress startup messages\n\
\t-V              print version\n\
\t-v level        debug modes\n\n\
Configuration: handler-timeout=SECONDS bounds handler programs and probes.\n\n\
TLS:\n\
\t--ssl-cert FILE / --ssl-key FILE  serve TLS (and use TLS to the target)\n\
\t--ssl-ca FILE                     CA for ssl: targets/altservers\n\
\t--ssl-client-ca FILE              require client certs signed by this CA\n\
\t--ssl-client-cert-map FILE        map client cert fingerprints to users\n\
\t--ssl-crl FILE                    CRL for ssl: targets/altservers (fail closed)\n\
\t--ssl-crl-optional                allow an absent/stale CRL with a warning\n\
\t--ssl-insecure                    accept any upstream certificate (test only)\n\
\t-Gc             generate a self-signed cert/key with openssl\n\
\t-Gf             print the configured certificate fingerprint\n"
    );
}

fn print_sample_config() {
    println!(
        "{}",
        r##"# Sample ForceCraft p4broker configuration file.
#
# With no command rules the broker is a transparent pass-through.
# Paths below are relative to the broker directory.

target      = localhost:1666;
listen      = 1667;
directory   = ./p4broker;
logfile     = broker.log;
debug-level = server=1;
admin-name  = "Admins";
admin-phone = 999/911;
admin-email = p4-admins@example.com;
server.id   = brokerSvrID;
compress    = false;
# service-user    = "svc-broker";
# ticket-file     = ".p4tickets";
# handler-timeout = 10;
redirection  = selective;

# Require inbound client certificates signed by this CA and optionally map
# certificate fingerprints to users. Both paths are relative to `directory`.
#ssl-client-ca       = client-ca.pem;
#ssl-client-cert-map = client-users.txt;

# Optional replicas. The target and altservers must share authentication
# (for example with P4AUTH) so login tickets remain valid.
#altserver: replica
#{
#    target = localhost:1669;
#}

# Block all access during maintenance.
#command: .*
#{
#    action  = reject;
#    message = "Server down for maintenance. Back soon";
#}

# Return an informational message without running the command.
#command: depots
#{
#    action  = respond;
#    message = "Depot administration is disabled";
#}

# Allow one user to run `p4 opened -a`; reject it for everyone else.
#command: opened
#{
#    flags  = -a;
#    user   = tony;
#    action = pass;
#}
#command: opened
#{
#    flags   = -a;
#    action  = reject;
#    message = "You don't need to know that";
#}

# Redirect read-only commands to a replica.
#command: users
#{
#    action      = redirect;
#    destination = replica;
#}

# Run a reference-compatible trigger program. It receives line-oriented
# request fields on stdin and responds with `action: PASS|REJECT|RESPOND|
# REDIRECT|CONTINUE` plus message/altserver as required.
#command: changes
#{
#    action  = filter;
#    execute = ./check_changes.sh;
#}

# Handler programs and broker-originated authentication probes are bounded by
# handler-timeout (1-60 seconds, default 10). A timeout fails closed.

# Use the clean-room JSON filter protocol instead (action = filter-json).
# The program receives {command,args,flags,user,workspace,prog,version,target}
# on stdin and returns {action,message,destination,args}.

# Require a successful `p4 protects -m` probe before honoring a handler.
#command: clients
#{
#    action    = pass;
#    checkauth = true;
#}
"##
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
target = localhost:1666;
listen = 1667;
directory = /tmp/p4broker;
admin-name = "Admins";
admin-phone = 999/911;
admin-email = p4-admins@example.com;
redirection = selective;

altserver: replica
{
    target = localhost:1669;
}

command: opened
{
    flags = -a;
    user = tony;
    action = pass;
}
command: opened
{
    flags = -a;
    action = reject;
    message = "no";
}
"#;

    #[test]
    fn startup_banner_names_the_bound_endpoint_and_rule_count() {
        let banner = startup_banner("127.0.0.1:1667", "127.0.0.1:1666", 3);
        assert_eq!(
            banner,
            "forcecraft-broker: listening on 127.0.0.1:1667 -> 127.0.0.1:1666 (3 rule(s))"
        );
        assert!(!banner.contains('\n'));
    }

    #[test]
    fn parses_upstream_crl_options() {
        let cli = BrokerCli::parse(&[
            "--ssl-crl=/tmp/upstream.crl".to_string(),
            "--ssl-crl-optional".to_string(),
        ])
        .unwrap();
        assert_eq!(cli.tls_crl.as_deref(), Some("/tmp/upstream.crl"));
        assert!(cli.tls_crl_optional);

        let separated = BrokerCli::parse(&[
            "--ssl-crl".to_string(),
            "/tmp/other.crl".to_string(),
        ])
        .unwrap();
        assert_eq!(separated.tls_crl.as_deref(), Some("/tmp/other.crl"));
        assert!(!separated.tls_crl_optional);
    }

    #[test]
    fn parses_a_sample_config() {
        let config = BrokerConfig::parse_str(SAMPLE, "test").unwrap();
        assert_eq!(config.target, "localhost:1666");
        assert_eq!(config.listen, "1667");
        assert_eq!(config.rules.len(), 2);
        assert_eq!(config.altservers.get("replica").unwrap(), "localhost:1669");
        assert_eq!(config.rules[0].action, Action::Pass);
        assert_eq!(config.rules[1].action, Action::Reject);
    }

    #[test]
    fn first_matching_rule_wins() {
        let config = BrokerConfig::parse_str(SAMPLE, "test").unwrap();
        let info = CommandInfo {
            name: "opened".to_string(),
            flags: "-a".to_string(),
            flag_tokens: vec!["-a".to_string()],
            args: "-a".to_string(),
            positional: vec!["-a".to_string()],
            user: "tony".to_string(),
            workspace: "ws".to_string(),
            prog: "p4".to_string(),
            version: "2026.1".to_string(),
            host: "host".to_string(),
            cwd: "/tmp".to_string(),
            func: "user-opened".to_string(),
        };
        let rule = config.rules.iter().find(|rule| rule.matches(&info)).unwrap();
        assert_eq!(rule.action, Action::Pass);
    }

    #[test]
    fn rejects_malformed_config() {
        let error = BrokerConfig::parse_str("target = localhost:1666;\n", "test").unwrap_err();
        assert!(error.contains("listen"));
    }

    #[test]
    fn extracts_command_metadata() {
        let mut frame = Message::new();
        frame
            .put("", "-a")
            .put("", "//depot/...")
            .put("user", "alice")
            .put("client", "ws")
            .put("prog", "p4")
            .put("version", "2026.1")
            .put("func", "user-opened");
        let info = CommandInfo::from_frame(&frame).unwrap();
        assert_eq!(info.name, "opened");
        assert_eq!(info.flags, "-a");
        assert_eq!(info.args, "-a //depot/...");
        assert_eq!(info.user, "alice");
    }

    #[test]
    fn bools_and_redirection() {
        assert!(parse_bool("true").unwrap());
        assert!(!parse_bool("off").unwrap());
        assert!(parse_bool("maybe").is_err());
    }

    #[test]
    fn rewrites_positional_arguments() {
        let mut frame = Message::new();
        frame
            .put("", "old")
            .put("", "second")
            .put("user", "alice")
            .put("func", "user-changes");
        rewrite_frame_args(&mut frame, &["-m1".to_string()]);
        assert_eq!(frame.get_str("user"), Some("alice"));
        assert_eq!(frame.func(), Some("user-changes"));
        let args: Vec<String> = frame
            .args()
            .iter()
            .map(|value| String::from_utf8_lossy(value).into_owned())
            .collect();
        assert_eq!(args, vec!["-m1"]);
    }

    #[test]
    fn parses_sample_output() {
        // The sample printed by `-C` must itself be loadable.
        let sample = r#"
target = localhost:1666;
listen = 1667;
directory = ./p4broker;
logfile = broker.log;
debug-level = server=1;
admin-name = "Admins";
admin-phone = 999/911;
admin-email = p4-admins@example.com;
server.id = brokerSvrID;
compress = false;
redirection = selective;
"#;
        let config = BrokerConfig::parse_str(sample, "sample").unwrap();
        assert_eq!(config.target, "localhost:1666");
        assert_eq!(config.listen, "1667");
        assert_eq!(config.redirection, Redirection::Selective);
    }

    #[test]
    fn block_brace_on_next_line_is_accepted() {
        let config = BrokerConfig::parse_str(SAMPLE, "test").unwrap();
        assert_eq!(config.altservers.len(), 1);
    }

    fn config_with_rules(rules: &str) -> String {
        format!(
            "target = localhost:1666;\n\
             listen = 1667;\n\
             directory = /tmp/p4broker;\n\
             admin-name = A;\n\
             admin-phone = 1;\n\
             admin-email = a@b;\n\
             altserver: replica\n{{\n    target = localhost:1669;\n}}\n{rules}"
        )
    }

    fn redirect_state(redirection: Redirection, altservers: &[(&str, &str)]) -> Arc<BrokerState> {
        let mut config = BrokerConfig::default();
        config.redirection = redirection;
        for (name, target) in altservers {
            config.altservers.insert(name.to_string(), target.to_string());
        }
        broker_state_with_config(
            config,
            Endpoint {
                host: "127.0.0.1".to_string(),
                port: 1666,
                tls: false,
            },
        )
    }

    #[test]
    fn selective_redirect_resolves_the_configured_destination() {
        let state = redirect_state(Redirection::Selective, &[("replica", "127.0.0.1:1669")]);
        assert_eq!(
            resolve_redirect(&state, Some("replica"), false).unwrap(),
            "replica"
        );
        // After the base target executes a command, selective routing pins the
        // connection to the base target; the caller still accepts the name.
        assert_eq!(
            resolve_redirect(&state, Some("replica"), true).unwrap(),
            "replica"
        );
        assert_eq!(
            resolve_redirect(&state, Some("unknown"), true).unwrap(),
            "unknown"
        );
    }

    #[test]
    fn pedantic_redirect_keeps_validating_after_a_master_command() {
        let state = redirect_state(Redirection::Pedantic, &[("replica", "127.0.0.1:1669")]);
        assert_eq!(
            resolve_redirect(&state, Some("replica"), true).unwrap(),
            "replica"
        );
        assert!(resolve_redirect(&state, Some("unknown"), true).is_err());
    }

    #[test]
    fn redirect_rejects_unknown_and_missing_altservers() {
        let state = redirect_state(Redirection::Selective, &[("replica", "127.0.0.1:1669")]);

        let missing = resolve_redirect(&state, None, false).unwrap_err();
        assert!(missing.contains("no destination"), "{missing}");

        let unknown = resolve_redirect(&state, Some("missing"), false).unwrap_err();
        assert!(
            unknown.contains("Request for redirection to alternate server 'missing'"),
            "{unknown}"
        );
        assert!(
            unknown.contains("no such server has been configured"),
            "{unknown}"
        );
    }

    #[test]
    fn random_redirect_selects_a_configured_altserver() {
        let state = redirect_state(
            Redirection::Selective,
            &[("alpha", "127.0.0.1:1669"), ("beta", "127.0.0.1:1670")],
        );
        let chosen = resolve_redirect(&state, Some("random"), false).unwrap();
        assert!(chosen == "alpha" || chosen == "beta", "{chosen}");

        let empty = redirect_state(Redirection::Selective, &[]);
        let error = resolve_redirect(&empty, Some("random"), false).unwrap_err();
        assert!(
            error.contains("no such server has been configured"),
            "{error}"
        );
    }

    #[test]
    fn rejects_altserver_that_loops_to_the_listen_endpoint() {
        let config = BrokerConfig::parse_str(&config_with_rules(""), "test").unwrap();
        let listen = parse_listen("127.0.0.1:1667").unwrap();

        let mut looped = config.clone();
        looped
            .altservers
            .insert("replica".to_string(), "127.0.0.1:1667".to_string());
        let error = resolve_altservers(&looped, &listen).unwrap_err();
        assert!(error.contains("own listen endpoint"), "{error}");

        // A bare listen port binds every local interface, so a loopback
        // altserver on that port is the same socket even though the text
        // differs.
        let wildcard = parse_listen("1667").unwrap();
        let mut looped = config.clone();
        looped
            .altservers
            .insert("replica".to_string(), "localhost:1667".to_string());
        let error = resolve_altservers(&looped, &wildcard).unwrap_err();
        assert!(error.contains("own listen endpoint"), "{error}");

        let accepted = resolve_altservers(&config, &listen).unwrap();
        assert!(accepted.contains_key("replica"));
    }

    #[test]
    fn requires_reference_mandatory_settings() {
        for missing in ["directory", "admin-name", "admin-phone", "admin-email"] {
            let mut text = config_with_rules("");
            text = text
                .lines()
                .filter(|line| !line.starts_with(&format!("{missing} =")))
                .collect::<Vec<_>>()
                .join("\n");
            let error = BrokerConfig::parse_str(&text, "test").unwrap_err();
            assert!(
                error.contains(missing),
                "missing {missing} produced: {error}"
            );
        }
    }

    #[test]
    fn handler_timeout_is_configurable_and_bounded() {
        let default = BrokerConfig::parse_str(&config_with_rules(""), "test").unwrap();
        assert_eq!(default.handler_timeout_secs, DEFAULT_HANDLER_TIMEOUT_SECS);

        let custom = BrokerConfig::parse_str(
            &format!("{}handler-timeout = 2;\n", config_with_rules("")),
            "test",
        )
        .unwrap();
        assert_eq!(custom.handler_timeout_secs, 2);

        for value in ["0", "61", "many"] {
            let text = format!("{}handler-timeout = {value};\n", config_with_rules(""));
            let error = BrokerConfig::parse_str(&text, "test").unwrap_err();
            assert!(error.contains("handler-timeout"), "{error}");
        }
    }

    #[test]
    fn identity_settings_reject_empty_values() {
        for key in ["service-user", "ticket-file"] {
            let text = format!("{}{key} = ;\n", config_with_rules(""));
            let error = BrokerConfig::parse_str(&text, "test").unwrap_err();
            assert!(error.contains(key), "{error}");
        }
    }

    #[test]
    fn broker_options_apply_before_the_command_line() {
        let cli = BrokerCli::parse_with_options(
            &["-c".to_string(), "cli.cfg".to_string(), "-d".to_string()],
            Some("-c env.cfg -v server=1 -q -f"),
        )
        .unwrap();
        assert_eq!(cli.config_path.as_deref(), Some("cli.cfg"));
        assert_eq!(cli.debug, vec!["server=1".to_string()]);
        assert!(cli.quiet);
        assert!(cli.daemon);
        assert!(cli.single_threaded);

        let help = BrokerCli::parse_with_options(&[], Some("-C -V")).unwrap();
        assert!(help.sample && help.version);
        assert!(BrokerCli::parse_with_options(&[], Some("-Z")).is_err());
    }

    #[test]
    fn rejects_global_checkauth() {
        let text = format!("{}checkauth = true;\n", config_with_rules(""));
        let error = BrokerConfig::parse_str(&text, "test").unwrap_err();
        assert!(error.contains("checkauth"));
    }

    #[test]
    fn parses_rule_checkauth_and_actions() {
        let text = config_with_rules(
            "command: clients\n{\n    action = pass;\n    checkauth = true;\n}\n\
             command: info\n{\n    action = respond;\n    message = hi;\n}\n\
             command: changes\n{\n    action = filter;\n    execute = ./x.sh;\n}\n\
             command: users\n{\n    action = filter-json;\n    execute = ./y.sh;\n}\n",
        );
        let config = BrokerConfig::parse_str(&text, "test").unwrap();
        assert_eq!(config.rules[0].checkauth, Some(true));
        assert_eq!(config.rules[0].action, Action::Pass);
        assert_eq!(config.rules[1].action, Action::Respond);
        assert_eq!(config.rules[2].action, Action::Trigger);
        assert_eq!(config.rules[3].action, Action::FilterJson);
    }

    #[test]
    fn validates_action_specific_parameters() {
        let cases = [
            ("action = reject;", "message"),
            ("action = respond;", "message"),
            ("action = filter;", "execute"),
            ("action = filter-json;", "execute"),
            ("action = redirect;", "destination"),
            (
                "action = redirect;\n    destination = missing;",
                "altserver",
            ),
        ];
        for (body, needle) in cases {
            let text = config_with_rules(&format!("command: info\n{{\n    {body}\n}}\n"));
            let error = BrokerConfig::parse_str(&text, "test").unwrap_err();
            assert!(
                error.contains(needle),
                "body '{body}' produced: {error}"
            );
        }
    }

    #[test]
    fn validates_flag_lists() {
        assert_eq!(
            parse_flags("-a -l --all", "test").unwrap(),
            vec!["-a", "-l", "--all"]
        );
        assert!(parse_flags("-al", "test").unwrap_err().contains("single-character"));
        assert!(parse_flags("a", "test").unwrap_err().contains("not a valid flag"));
    }

    #[test]
    fn matches_short_and_long_flags() {
        let info = CommandInfo {
            name: "opened".to_string(),
            flags: "-al".to_string(),
            flag_tokens: vec!["-al".to_string()],
            positional: vec!["-al".to_string()],
            ..CommandInfo::default()
        };
        assert!(info.has_flag("-a"));
        assert!(info.has_flag("-l"));
        assert!(!info.has_flag("-m"));
        let text = config_with_rules(
            "command: opened\n{\n    flags = -a -l;\n    action = pass;\n}\n",
        );
        let config = BrokerConfig::parse_str(&text, "test").unwrap();
        assert!(config.rules[0].matches(&info));
        let text = config_with_rules(
            "command: opened\n{\n    flags = -a -m;\n    action = pass;\n}\n",
        );
        let config = BrokerConfig::parse_str(&text, "test").unwrap();
        assert!(!config.rules[0].matches(&info));
    }

    #[test]
    fn parses_valid_trigger_responses() {
        assert!(matches!(
            parse_trigger_response("t", "action: PASS").unwrap(),
            ProgramAction::Pass
        ));
        assert!(matches!(
            parse_trigger_response("t", "action: PASS\nmessage: hello").unwrap(),
            ProgramAction::Pass
        ));
        assert!(matches!(
            parse_trigger_response("t", "action: REJECT\nmessage: denied").unwrap(),
            ProgramAction::Reject(ref message) if message == "denied"
        ));
        assert!(matches!(
            parse_trigger_response("t", "action: RESPOND\nmessage: note").unwrap(),
            ProgramAction::Respond(ref message) if message == "note"
        ));
        assert!(matches!(
            parse_trigger_response("t", "action: REDIRECT\naltserver: replica").unwrap(),
            ProgramAction::Redirect(ref server) if server == "replica"
        ));
        assert!(matches!(
            parse_trigger_response("t", "action: CONTINUE").unwrap(),
            ProgramAction::Continue
        ));
        assert_eq!(
            parse_trigger_response("t", "action: PASS\nmessage: \"a\\nb\"").unwrap(),
            ProgramAction::Pass
        );
    }

    #[test]
    fn rejects_invalid_trigger_responses() {
        for response in [
            "",
            "garbage",
            "action: pass",
            "action: reject",
            "action: respond",
            "action: redirect",
            "action: UNKNOWN",
        ] {
            let error = parse_trigger_response("/f.sh", response).unwrap_err();
            assert!(!error.is_empty(), "response {response:?} was accepted");
        }
        assert!(parse_trigger_response("/f.sh", "action: UNKNOWN")
            .unwrap_err()
            .contains("Invalid action 'UNKNOWN'"));
        assert!(parse_trigger_response("/f.sh", "action: REJECT")
            .unwrap_err()
            .contains("Invalid response from broker trigger '/f.sh'"));
    }

    #[test]
    fn parses_ticket_files() {
        let text = "localhost:1666=alice:00112233445566778899AABBCCDDEEFF\n\
                    bob:localhost:1667=FFEEDDCCBBAA99887766554433221100\n\
                    malformed\n";
        let entries = parse_ticket_file(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].user.as_deref(), Some("alice"));
        assert_eq!(entries[0].address, "localhost:1666");
        assert_eq!(entries[1].user.as_deref(), Some("bob"));
        assert_eq!(entries[1].address, "localhost:1667");
    }

    #[test]
    fn selects_service_ticket_and_computes_response() {
        let entries = parse_ticket_file(
            "127.0.0.1:1666=svc:1C671D922B7B3EF709B7EA40CB71E783\n\
             127.0.0.1:1667=other:AA671D922B7B3EF709B7EA40CB71E783\n",
        );
        let target = Endpoint {
            host: "127.0.0.1".to_string(),
            port: 1666,
            tls: false,
        };
        let ticket =
            select_service_ticket(&entries, "svc", "127.0.0.1:1666", &target).unwrap();
        assert_eq!(ticket.user, "svc");
        assert_eq!(ticket.hash, "1C671D922B7B3EF709B7EA40CB71E783");
        // Reference vector captured from the official client and confirmed
        // against the shipped broker binary.
        assert_eq!(
            ticket_response(
                "1C671D922B7B3EF709B7EA40CB71E783",
                "127.0.0.1.1795396928",
                "127.0.0.1:17702"
            ),
            "204A2A7386977453092F7D2B49AA830C"
        );
    }

    #[test]
    fn ticket_file_parser_skips_malformed_and_unrelated_entries() {
        let text = "\n\
                    # ticket comments are ignored\n\
                    localhost:1666=alice:00112233445566778899AABBCCDDEEFF\n\
                    bob:localhost:1667=FFEEDDCCBBAA99887766554433221100\n\
                    not-an-assignment\n\
                    =missing-key\n\
                    empty-value=\n\
                    bad-hash=carol:ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ\n\
                    short-hash=carol:0011223344556677\n\
                    hash-without-user=00112233445566778899AABBCCDDEEFF\n";
        let entries = parse_ticket_file(text);
        assert_eq!(entries.len(), 2, "unexpected entries: {entries:?}");
        assert_eq!(entries[0].user.as_deref(), Some("alice"));
        assert_eq!(entries[0].address, "localhost:1666");
        assert_eq!(entries[0].hash, "00112233445566778899AABBCCDDEEFF");
        assert_eq!(entries[1].user.as_deref(), Some("bob"));
        assert_eq!(entries[1].address, "localhost:1667");
        assert_eq!(entries[1].hash, "FFEEDDCCBBAA99887766554433221100");
        assert!(
            entries
                .iter()
                .all(|entry| !entry.hash.contains("ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ")),
            "a malformed hash must not become a ticket"
        );
    }

    #[test]
    fn selects_best_service_ticket_for_user() {
        let entries = parse_ticket_file(
            "127.0.0.1:1666=svc:11111111111111111111111111111111\n\
             127.0.0.1:1666=other:22222222222222222222222222222222\n\
             other.example:1666=svc:33333333333333333333333333333333\n\
             fallback.example:9999=svc:44444444444444444444444444444444\n",
        );
        let target = Endpoint {
            host: "127.0.0.1".to_string(),
            port: 1666,
            tls: false,
        };
        let ticket =
            select_service_ticket(&entries, "SVC", "127.0.0.1:1666", &target).unwrap();
        assert_eq!(ticket.user, "svc");
        assert_eq!(ticket.hash, "11111111111111111111111111111111");

        // Without an exact address, any ticket for the requested user is a
        // usable fallback.
        let fallback = parse_ticket_file(
            "fallback.example:9999=svc:44444444444444444444444444444444\n",
        );
        let ticket =
            select_service_ticket(&fallback, "svc", "127.0.0.1:1666", &target).unwrap();
        assert_eq!(ticket.hash, "44444444444444444444444444444444");

        // A ticket for another user is never selected for the service user.
        assert!(select_service_ticket(&entries, "nobody", "127.0.0.1:1666", &target).is_none());
    }

    const SERVICE_HASH: &str = "1C671D922B7B3EF709B7EA40CB71E783";

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "forcecraft-broker-auth-{tag}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create broker auth temp dir");
            Self { path }
        }

        fn join(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn broker_state_with_config(config: BrokerConfig, target: Endpoint) -> Arc<BrokerState> {
        let directory = config.directory.clone();
        let client_cert_map = config.ssl_client_cert_map.as_deref().map(|path| {
            let path = if Path::new(path).is_absolute() {
                PathBuf::from(path)
            } else {
                directory.join(path)
            };
            ClientCertMap::load(&path).expect("load test client certificate map")
        });
        let mut altservers = HashMap::new();
        let mut altserver_raw = HashMap::new();
        for (name, raw) in &config.altservers {
            if let Ok(endpoint) = Endpoint::parse(raw) {
                altservers.insert(name.clone(), endpoint);
                altserver_raw.insert(name.clone(), raw.clone());
            }
        }
        Arc::new(BrokerState {
            config,
            target_raw: target.authority(),
            target,
            altservers,
            altserver_raw,
            upstream_tls: UpstreamTls::default(),
            client_cert_map,
            active: AtomicU64::new(0),
            connections: AtomicU64::new(0),
            started: Instant::now(),
            log: Mutex::new(None),
            debug_level: 0,
            quiet: true,
            listen_port: 0,
            directory,
        })
    }

    fn service_ticket_state(
        dir: &TempDir,
        authority: &str,
        hash: &str,
        target: Endpoint,
    ) -> Arc<BrokerState> {
        std::fs::write(
            dir.join("tickets"),
            format!("{authority}=svc:{hash}\n"),
        )
        .expect("write ticket file");
        let mut config = BrokerConfig::default();
        config.directory = dir.path.clone();
        config.service_user = Some("svc".to_string());
        config.ticket_file = Some("tickets".to_string());
        broker_state_with_config(config, target)
    }

    fn command_info_for(user: &str) -> CommandInfo {
        CommandInfo {
            name: "changes".to_string(),
            user: user.to_string(),
            workspace: "ws".to_string(),
            prog: "p4".to_string(),
            version: "2026.1".to_string(),
            host: "host".to_string(),
            cwd: "/tmp".to_string(),
            ..CommandInfo::default()
        }
    }

    fn crypto_frame(user: &str, token: &str) -> Message {
        let mut frame = Message::new();
        frame
            .put("user", user)
            .put("token", token)
            .put("func", "client-Crypto");
        frame
    }

    fn flush1_frame() -> Message {
        let mut frame = Message::new();
        frame.put("himark", "0").put("func", "flush1");
        frame
    }

    fn client_crypto(token: &str) -> Message {
        let mut frame = Message::new();
        frame.put("token", token).put("func", "crypto");
        frame
    }

    #[test]
    fn checkauth_relays_client_challenge_and_reports_permission() {
        let (upstream, target) = bind_upstream();
        let state = broker_state_with_config(BrokerConfig::default(), target);
        let (client_stream, broker_stream) = connected_client_pair();
        broker_stream
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let mut client = FrameStream::new(Connection::Plain(client_stream));

        let upstream_thread = std::thread::spawn(move || {
            let mut probe = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept probe").0,
            ));
            probe
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut probe, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            let command = read_command_frame(&mut probe, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-protects"));
            assert_eq!(command.get_str("user"), Some("alice"));

            probe
                .write(&crypto_frame("alice", "challenge-token"))
                .unwrap();
            let response = read_frame_within(&mut probe, Duration::from_secs(2));
            assert_eq!(response.func(), Some("crypto"));
            assert_eq!(
                response.get_str("token"),
                Some("client-ticket"),
                "the client's own ticket response must reach the target"
            );
            let mut perm = Message::new();
            perm.put("perm", "write").put("func", "client-Message");
            probe.write(&upstream_output("probe output is hidden")).unwrap();
            probe.write(&perm).unwrap();
            probe.write(&upstream_release()).unwrap();
        });

        let broker_thread = std::thread::spawn(move || {
            let mut broker = FrameStream::new(Connection::Plain(broker_stream));
            run_checkauth(
                &state,
                &protocol_hello(),
                &command_info_for("alice"),
                &ClientContext::default(),
                &mut broker,
                false,
            )
        });

        let challenge = read_frame_within(&mut client, Duration::from_secs(2));
        assert_eq!(challenge.func(), Some("client-Crypto"));
        assert_eq!(challenge.get_str("user"), Some("alice"));
        client.write(&client_crypto("client-ticket")).unwrap();

        let outcome = broker_thread
            .join()
            .expect("checkauth thread panicked")
            .expect("checkauth should succeed");
        upstream_thread.join().expect("upstream thread panicked");
        assert_eq!(outcome.max_perm.as_deref(), Some("write"));
        assert!(!outcome.protocol_sent);
        match next_wire_event(&mut client, Duration::from_millis(30)) {
            WireEvent::Timeout | WireEvent::Closed => {}
            other => panic!("probe output must not be forwarded to the client: {other:?}"),
        }
    }

    #[test]
    fn checkauth_uses_service_ticket_only_for_service_user_probe() {
        let (upstream, target) = bind_upstream();
        let directory = TempDir::new("service-probe");
        let authority = target.authority();
        let state = service_ticket_state(&directory, &authority, SERVICE_HASH, target);
        let (client_stream, broker_stream) = connected_client_pair();
        broker_stream
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let mut client = FrameStream::new(Connection::Plain(client_stream));
        let expected = ticket_response(SERVICE_HASH, "challenge-token", &authority);

        let upstream_thread = std::thread::spawn(move || {
            let mut probe = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept probe").0,
            ));
            probe
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            read_frame_within(&mut probe, Duration::from_secs(2));
            let command = read_command_frame(&mut probe, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-protects"));
            assert_eq!(command.get_str("user"), Some("svc"));

            probe.write(&crypto_frame("svc", "challenge-token")).unwrap();
            let response = read_frame_within(&mut probe, Duration::from_secs(2));
            assert_eq!(response.func(), Some("crypto"));
            assert_eq!(
                response.get_str("token"),
                Some(expected.as_str()),
                "the broker probe must answer with the service ticket"
            );
            probe.write(&flush1_frame()).unwrap();
            assert_eq!(
                read_frame_within(&mut probe, Duration::from_secs(2)).func(),
                Some("flush2")
            );
            probe.write(&upstream_release()).unwrap();
        });

        let mut broker = FrameStream::new(Connection::Plain(broker_stream));
        let outcome = run_checkauth(
            &state,
            &protocol_hello(),
            &command_info_for("svc"),
            &ClientContext::default(),
            &mut broker,
            false,
        )
        .expect("service-user probe should authenticate");
        upstream_thread.join().expect("upstream thread panicked");
        assert_eq!(outcome.max_perm, None);
        assert!(
            matches!(
                next_wire_event(&mut client, Duration::from_millis(30)),
                WireEvent::Timeout | WireEvent::Closed
            ),
            "an answered service-user challenge must not be relayed to the client"
        );
    }

    #[test]
    fn checkauth_service_user_without_valid_ticket_fails_closed_without_leaking_hash() {
        let (upstream, target) = bind_upstream();
        let directory = TempDir::new("bad-service-ticket");
        let authority = target.authority();
        let invalid_hash = "ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ";
        let state = service_ticket_state(&directory, &authority, invalid_hash, target);
        let (client_stream, broker_stream) = connected_client_pair();
        broker_stream
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let mut client = FrameStream::new(Connection::Plain(client_stream));

        let upstream_thread = std::thread::spawn(move || {
            let mut probe = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept probe").0,
            ));
            probe
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            read_frame_within(&mut probe, Duration::from_secs(2));
            let command = read_command_frame(&mut probe, Duration::from_secs(2));
            assert_eq!(command.get_str("user"), Some("svc"));
            probe.write(&crypto_frame("svc", "challenge-token")).unwrap();
            let response = read_frame_within(&mut probe, Duration::from_secs(2));
            assert_eq!(response.func(), Some("crypto"));
            assert_eq!(response.get_str("token"), Some(""));
            probe.write(&upstream_release()).unwrap();
        });

        let mut broker = FrameStream::new(Connection::Plain(broker_stream));
        let error = run_checkauth(
            &state,
            &protocol_hello(),
            &command_info_for("svc"),
            &ClientContext::default(),
            &mut broker,
            false,
        )
        .expect_err("a missing service ticket must fail the probe");
        upstream_thread.join().expect("upstream thread panicked");
        assert_eq!(error, "no service-user ticket");
        assert!(
            !error.contains(invalid_hash),
            "the failure must not print a ticket hash: {error}"
        );
        assert!(
            matches!(
                next_wire_event(&mut client, Duration::from_millis(30)),
                WireEvent::Timeout | WireEvent::Closed
            ),
            "a failed service-user probe must fail closed, not relay the challenge"
        );
    }

    #[test]
    fn checkauth_with_a_missing_ticket_file_fails_closed() {
        let (upstream, target) = bind_upstream();
        let directory = TempDir::new("missing-ticket-file");
        let mut config = BrokerConfig::default();
        config.directory = directory.path.clone();
        config.service_user = Some("svc".to_string());
        config.ticket_file = Some("absent-tickets".to_string());
        let state = broker_state_with_config(config, target);
        let (client_stream, broker_stream) = connected_client_pair();
        broker_stream
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let mut client = FrameStream::new(Connection::Plain(client_stream));

        let upstream_thread = std::thread::spawn(move || {
            let mut probe = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept probe").0,
            ));
            probe
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            read_frame_within(&mut probe, Duration::from_secs(2));
            let command = read_command_frame(&mut probe, Duration::from_secs(2));
            assert_eq!(command.get_str("user"), Some("svc"));
            probe.write(&crypto_frame("svc", "challenge-token")).unwrap();
            let response = read_frame_within(&mut probe, Duration::from_secs(2));
            assert_eq!(response.get_str("token"), Some(""));
            probe.write(&upstream_release()).unwrap();
        });

        let mut broker = FrameStream::new(Connection::Plain(broker_stream));
        let error = run_checkauth(
            &state,
            &protocol_hello(),
            &command_info_for("svc"),
            &ClientContext::default(),
            &mut broker,
            false,
        )
        .expect_err("an absent ticket file must fail the probe");
        upstream_thread.join().expect("upstream thread panicked");
        assert_eq!(error, "no service-user ticket");
        assert!(
            matches!(
                next_wire_event(&mut client, Duration::from_millis(30)),
                WireEvent::Timeout | WireEvent::Closed
            ),
            "a failed identity probe must not relay the challenge"
        );
    }

    #[test]
    fn checkauth_probe_times_out_when_the_target_never_releases() {
        let (upstream, target) = bind_upstream();
        let mut config = BrokerConfig::default();
        config.handler_timeout_secs = 1;
        let state = broker_state_with_config(config, target);
        let (client_stream, broker_stream) = connected_client_pair();
        broker_stream
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();

        let upstream_thread = std::thread::spawn(move || {
            let mut probe = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept probe").0,
            ));
            probe
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            read_frame_within(&mut probe, Duration::from_secs(2));
            read_command_frame(&mut probe, Duration::from_secs(2));
            // Never answer the probe and never send `release`.
            std::thread::sleep(Duration::from_millis(1_200));
        });

        let mut broker = FrameStream::new(Connection::Plain(broker_stream));
        let error = run_checkauth(
            &state,
            &protocol_hello(),
            &command_info_for("alice"),
            &ClientContext::default(),
            &mut broker,
            false,
        )
        .expect_err("a stalled probe must be bounded");
        upstream_thread.join().expect("upstream thread panicked");
        assert!(error.contains("timed out"), "{error}");
        let _ = client_stream;
    }

    #[test]
    fn client_challenge_is_relayed_even_when_service_user_ticket_exists() {
        const REPLY: &str = "client challenge relayed";
        let (upstream, target) = bind_upstream();
        let directory = TempDir::new("client-challenge");
        let authority = target.authority();
        let state = service_ticket_state(&directory, &authority, SERVICE_HASH, target);
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });
        let upstream_thread = std::thread::spawn(move || {
            let mut frames = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept primed connection").0,
            ));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            let hello = read_frame_within(&mut frames, Duration::from_secs(2));
            assert_eq!(hello.func(), Some("protocol"));
            frames.write(&synthetic_protocol_reply()).unwrap();

            let hello = read_frame_within(&mut frames, Duration::from_secs(2));
            assert_eq!(hello.func(), Some("protocol"));
            let command = read_command_frame(&mut frames, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-changes"));
            assert_eq!(command.get_str("user"), Some("alice"));

            frames
                .write(&crypto_frame("alice", "challenge-token"))
                .unwrap();
            let response = read_frame_within(&mut frames, Duration::from_secs(2));
            assert_eq!(response.func(), Some("crypto"));
            assert_eq!(
                response.get_str("token"),
                Some("client-ticket"),
                "a client's challenge must be answered by that client, not the service ticket"
            );
            frames.write(&upstream_output(REPLY)).unwrap();
            frames.write(&upstream_release()).unwrap();
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        client.write(&protocol_hello()).unwrap();
        assert_eq!(
            read_frame_within(&mut client, Duration::from_secs(2)).func(),
            Some("protocol")
        );
        client.write(&command_frame("changes")).unwrap();

        let challenge = read_frame_within(&mut client, Duration::from_secs(2));
        assert_eq!(challenge.func(), Some("client-Crypto"));
        assert_eq!(challenge.get_str("user"), Some("alice"));
        client.write(&client_crypto("client-ticket")).unwrap();

        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some(REPLY)),
            "the command did not complete: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
        upstream_thread.join().expect("upstream thread panicked");
    }

    #[test]
    fn a_client_claiming_the_service_user_supplies_its_own_ticket() {
        const REPLY: &str = "service-user claim handled";
        let (upstream, target) = bind_upstream();
        let directory = TempDir::new("service-claim");
        let authority = target.authority();
        let state = service_ticket_state(&directory, &authority, SERVICE_HASH, target);
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });
        let upstream_thread = std::thread::spawn(move || {
            let mut frames = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept primed connection").0,
            ));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut frames, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            frames.write(&synthetic_protocol_reply()).unwrap();
            read_frame_within(&mut frames, Duration::from_secs(2));
            let command = read_command_frame(&mut frames, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-changes"));
            assert_eq!(command.get_str("user"), Some("svc"));

            frames.write(&crypto_frame("svc", "challenge-token")).unwrap();
            let response = read_frame_within(&mut frames, Duration::from_secs(2));
            assert_eq!(
                response.get_str("token"),
                Some("client-ticket"),
                "the broker ticket is never used to answer a client challenge"
            );
            frames.write(&upstream_output(REPLY)).unwrap();
            frames.write(&upstream_release()).unwrap();
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        client.write(&protocol_hello()).unwrap();
        assert_eq!(
            read_frame_within(&mut client, Duration::from_secs(2)).func(),
            Some("protocol")
        );
        client.write(&command_frame_as("changes", "svc")).unwrap();
        let challenge = read_frame_within(&mut client, Duration::from_secs(2));
        assert_eq!(challenge.func(), Some("client-Crypto"));
        assert_eq!(challenge.get_str("user"), Some("svc"));
        client.write(&client_crypto("client-ticket")).unwrap();

        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some(REPLY)),
            "the claimed identity did not complete: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
        upstream_thread.join().expect("upstream thread panicked");
    }

    #[test]
    fn failed_checkauth_becomes_documented_rejection_and_connection_stays_usable() {
        const SECOND_OK: &str = "second command answered";
        let (upstream, target) = bind_upstream();
        let config = BrokerConfig::parse_str(
            &config_with_rules(
                "command: changes\n{\n    action = pass;\n    checkauth = true;\n}\n",
            ),
            "test",
        )
        .expect("parse checkauth config");
        let state = broker_state_with_config(config, target);
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });
        let upstream_thread = std::thread::spawn(move || {
            // Primed connection: greeting, then the next command after the
            // failed probe.
            let mut primed = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept primed connection").0,
            ));
            primed
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut primed, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            primed.write(&synthetic_protocol_reply()).unwrap();

            // Broker-originated checkauth probe.
            let mut probe = FrameStream::new(Connection::Plain(
                upstream.accept().expect("accept checkauth probe").0,
            ));
            probe
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            read_frame_within(&mut probe, Duration::from_secs(2));
            let command = read_command_frame(&mut probe, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-protects"));
            probe
                .write(&crypto_frame("alice", "challenge-token"))
                .unwrap();
            let response = read_frame_within(&mut probe, Duration::from_secs(2));
            assert_eq!(response.func(), Some("crypto"));
            assert_eq!(response.get_str("token"), Some(""));
            probe.write(&upstream_release()).unwrap();
            drop(probe);

            // The client connection must remain usable for a later command.
            assert_eq!(
                read_frame_within(&mut primed, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            let command = read_command_frame(&mut primed, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-info"));
            primed.write(&upstream_output(SECOND_OK)).unwrap();
            primed.write(&upstream_release()).unwrap();
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        client.write(&protocol_hello()).unwrap();
        assert_eq!(
            read_frame_within(&mut client, Duration::from_secs(2)).func(),
            Some("protocol")
        );
        client.write(&command_frame("changes")).unwrap();

        let challenge = read_frame_within(&mut client, Duration::from_secs(2));
        assert_eq!(challenge.func(), Some("client-Crypto"));
        // An empty ticket response makes the probe fail explicitly.
        client.write(&client_crypto("")).unwrap();

        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            failing_frame(&frames, "Authentication at broker failed!").is_some(),
            "a failed checkauth must reject with the documented message: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        client.write(&command_frame("info")).unwrap();
        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some(SECOND_OK)),
            "the connection was not usable after a checkauth rejection: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
        upstream_thread.join().expect("upstream thread panicked");
    }

    #[test]
    fn renders_trigger_input() {
        let state = BrokerState {
            config: BrokerConfig::default(),
            target: Endpoint {
                host: "127.0.0.1".to_string(),
                port: 1666,
                tls: false,
            },
            target_raw: "127.0.0.1:1666".to_string(),
            altservers: HashMap::new(),
            altserver_raw: HashMap::new(),
            upstream_tls: UpstreamTls::default(),
            client_cert_map: None,
            active: AtomicU64::new(0),
            connections: AtomicU64::new(0),
            started: Instant::now(),
            log: Mutex::new(None),
            debug_level: 0,
            quiet: true,
            listen_port: 1667,
            directory: PathBuf::from("."),
        };
        let info = CommandInfo {
            name: "changes".to_string(),
            positional: vec!["-m5".to_string(), "a\tb".to_string()],
            user: "alice".to_string(),
            workspace: "ws".to_string(),
            prog: "p4".to_string(),
            version: "2025.2".to_string(),
            host: "host".to_string(),
            cwd: "/tmp".to_string(),
            ..CommandInfo::default()
        };
        let ctx = ClientContext {
            peer_ip: "10.0.0.1".to_string(),
            client_port: "127.0.0.1:1666".to_string(),
            client_protocol: "99".to_string(),
            api_protocol: "99999".to_string(),
        };
        let text = trigger_input(&state, &info, &ctx, Some("write"));
        assert!(text.contains("brokerListenPort: 1667\n"));
        assert!(text.contains("command: changes\n"));
        assert!(text.contains("maxPerm: write\n"));
        assert!(text.contains("argCount: 2\n"));
        assert!(text.contains("Arg1: a%09b\n"));
    }

    #[cfg(unix)]
    fn run_test_trigger(script: &str) -> Result<ProgramOutcome, String> {
        run_test_handler(script, DEFAULT_HANDLER_TIMEOUT_SECS)
    }

    #[cfg(unix)]
    fn run_test_handler(script: &str, timeout_secs: u64) -> Result<ProgramOutcome, String> {
        run_test_program(script, timeout_secs, ProgramMode::Trigger)
    }

    #[cfg(unix)]
    fn run_test_program(
        script: &str,
        timeout_secs: u64,
        mode: ProgramMode,
    ) -> Result<ProgramOutcome, String> {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "forcecraft-broker-trigger-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut config = BrokerConfig::default();
        config.directory = dir.clone();
        config.handler_timeout_secs = timeout_secs;
        let state = broker_state_with_config(config, Endpoint {
            host: "127.0.0.1".to_string(),
            port: 1666,
            tls: false,
        });
        let info = CommandInfo {
            name: "changes".to_string(),
            ..CommandInfo::default()
        };

        // The full suite spawns many child processes in parallel. A fork can
        // briefly inherit a writable descriptor for a just-created script,
        // which makes exec fail with ETXTBSY. Retry on a fresh inode so the
        // trigger test is deterministic without touching production code.
        let mut last = None;
        for attempt in 0..8 {
            let path = dir.join(format!("trigger-{attempt}.sh"));
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            let outcome = run_program(
                &state,
                path.to_str().unwrap(),
                mode,
                &info,
                &ClientContext::default(),
                None,
            );
            match outcome {
                Err(error) if error.contains("Text file busy") => {
                    last = Some(error);
                    std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
                }
                other => {
                    let _ = std::fs::remove_dir_all(&dir);
                    return other;
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        Err(last.unwrap_or_else(|| "trigger did not run".to_string()))
    }

    #[cfg(unix)]
    #[test]
    fn trigger_program_continue_and_fail_closed() {
        let outcome = run_test_trigger("#!/bin/sh
cat >/dev/null
printf 'action: CONTINUE\n'
")
            .expect("valid trigger output");
        assert_eq!(outcome.action, ProgramAction::Continue);

        let error = run_test_trigger("#!/bin/sh
cat >/dev/null
echo not-a-trigger-response
")
            .expect_err("invalid output must fail closed");
        assert!(error.contains("Invalid response from broker trigger"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn handler_timeout_kills_the_program_and_fails_closed() {
        let error = run_test_handler(
            "#!/bin/sh
cat >/dev/null
sleep 5
printf 'action: PASS\\n'
",
            1,
        )
        .expect_err("a stalled handler must be killed");
        assert!(error.contains("timeout after 1 seconds"), "{error}");
        assert!(error.contains("Broker error executing"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn json_filter_rejects_invalid_output() {
        let error = run_test_program(
            "#!/bin/sh
cat >/dev/null
printf 'not json\\n'
",
            DEFAULT_HANDLER_TIMEOUT_SECS,
            ProgramMode::Json,
        )
        .expect_err("invalid filter output must fail closed");
        assert!(error.contains("invalid JSON"), "{error}");
    }

    #[test]
    fn missing_handler_program_is_an_explicit_error() {
        let state = broker_state_for(Endpoint {
            host: "127.0.0.1".to_string(),
            port: 1666,
            tls: false,
        });
        let error = run_program(
            &state,
            "/definitely/not/a/handler",
            ProgramMode::Trigger,
            &CommandInfo::default(),
            &ClientContext::default(),
            None,
        )
        .unwrap_err();
        assert!(error.contains("Broker error executing"), "{error}");
    }

    #[test]
    fn trigger_rule_requires_an_execute_program() {
        let error = BrokerConfig::parse_str(
            "target = localhost:1666;\nlisten = 1667;\ndirectory = /tmp/p4broker;\n             command: changes\n{\n    action = filter;\n}\n",
            "test",
        )
        .expect_err("trigger without execute must be rejected");
        assert!(error.contains("execute"), "{error}");
    }

    #[test]
    fn rejects_conflicting_identity_fields() {
        let mut frame = Message::new();
        frame.put("func", "user-counter").put("func", "user-changes");
        assert!(duplicate_identity(&frame).is_some());

        let mut frame = Message::new();
        frame.put("func", "user-info").put("user", "alice").put("user", "bob");
        assert!(duplicate_identity(&frame).is_some());

        let mut frame = Message::new();
        frame.put("func", "user-discover").put("prog", "p4").put("prog", "p4");
        assert!(duplicate_identity(&frame).is_none());
    }

    #[test]
    fn control_frames_exclude_client_commands() {
        assert!(is_control_frame("crypto"));
        assert!(is_control_frame("release2"));
        assert!(!is_control_frame("user-counter"));
        assert!(is_control_frame("dm-UpdateChangeSpec"));
        assert!(is_control_frame("dm-Login"));
        assert!(!is_control_frame(""));
    }

    #[test]
    fn parses_debug_levels() {
        assert_eq!(parse_debug_level(&["1".to_string()]), 1);
        assert_eq!(parse_debug_level(&["server=1".to_string()]), 1);
        assert_eq!(
            parse_debug_level(&["server=1, time=2".to_string(), "broker=0".to_string()]),
            2
        );
        assert_eq!(parse_debug_level(&["".to_string()]), 0);
    }

    // ---- upstream drop/reconnect coverage ---------------------------------
    //
    // The broker primes one upstream connection for the greeting and then
    // forwards one command per connection. These tests use a scripted loopback
    // listener as the target: it can answer the greeting, read a command, then
    // close, which is what a dropped target looks like to the broker.
    //
    // Every read below is bounded so a regression cannot hang the suite.

    #[derive(Debug)]
    enum WireEvent {
        Frame(Message),
        Closed,
        Timeout,
    }

    fn next_wire_event(stream: &mut FrameStream, wait: Duration) -> WireEvent {
        let deadline = Instant::now() + wait;
        loop {
            let polled = match stream.poll() {
                Ok(polled) => polled,
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                            | std::io::ErrorKind::BrokenPipe
                            | std::io::ErrorKind::UnexpectedEof
                    ) =>
                {
                    return WireEvent::Closed;
                }
                Err(error) => panic!("poll frame stream: {error}"),
            };
            match polled {
                Poll::Frame(frame) => return WireEvent::Frame(frame),
                Poll::Closed => return WireEvent::Closed,
                Poll::Idle => {
                    if Instant::now() >= deadline {
                        return WireEvent::Timeout;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }

    fn read_frame_within(stream: &mut FrameStream, wait: Duration) -> Message {
        match next_wire_event(stream, wait) {
            WireEvent::Frame(frame) => frame,
            WireEvent::Closed => panic!("stream closed before the expected frame"),
            WireEvent::Timeout => panic!("timed out before the expected frame"),
        }
    }

    /// Read frames until `release`, returning everything seen including it.
    /// Timeouts and early closes are failures because a command must end with
    /// an explicit release on the client side.
    fn read_until_release(stream: &mut FrameStream, wait: Duration) -> Vec<Message> {
        let deadline = Instant::now() + wait;
        let mut frames = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match next_wire_event(stream, remaining.max(Duration::from_millis(1))) {
                WireEvent::Frame(frame) => {
                    let release = frame.func() == Some("release");
                    frames.push(frame);
                    if release {
                        return frames;
                    }
                }
                WireEvent::Closed => {
                    panic!("client connection closed before release; frames: {frames:?}")
                }
                WireEvent::Timeout => {
                    panic!("timed out waiting for release; frames: {frames:?}")
                }
            }
        }
    }

    fn read_command_frame(stream: &mut FrameStream, wait: Duration) -> Message {
        let deadline = Instant::now() + wait;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let frame = read_frame_within(stream, remaining.max(Duration::from_millis(1)));
            if frame
                .func()
                .map(|func| func.starts_with("user-"))
                .unwrap_or(false)
            {
                return frame;
            }
        }
    }

    fn protocol_hello() -> Message {
        let mut hello = Message::new();
        hello
            .put("prog", "p4")
            .put("version", "2026.1")
            .put("client", "ws")
            .put("api", "99999")
            .put("port", "127.0.0.1:12345")
            .put("func", "protocol");
        hello
    }

    fn command_frame(name: &str) -> Message {
        command_frame_as(name, "alice")
    }

    fn command_frame_as(name: &str, user: &str) -> Message {
        let mut command = Message::new();
        command
            .put("", "-m1")
            .put("user", user)
            .put("client", "ws")
            .put("prog", "p4")
            .put("version", "2026.1")
            .put("func", format!("user-{name}"));
        command
    }

    fn client_release2() -> Message {
        let mut release = Message::new();
        release.put("func", "release2");
        release
    }

    fn upstream_output(text: &str) -> Message {
        let mut output = Message::new();
        output
            .put("fmt0", "%message%")
            .put("message", text)
            .put("func", "client-Message");
        output
    }

    fn upstream_release() -> Message {
        let mut release = Message::new();
        release.put("func", "release");
        release
    }

    fn bind_upstream() -> (TcpListener, Endpoint) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind fake upstream");
        let address = listener.local_addr().unwrap();
        (
            listener,
            Endpoint {
                host: address.ip().to_string(),
                port: address.port(),
                tls: false,
            },
        )
    }

    fn broker_state_for(target: Endpoint) -> Arc<BrokerState> {
        Arc::new(BrokerState {
            config: BrokerConfig::default(),
            target_raw: target.authority(),
            target,
            altservers: HashMap::new(),
            altserver_raw: HashMap::new(),
            upstream_tls: UpstreamTls::default(),
            client_cert_map: None,
            active: AtomicU64::new(0),
            connections: AtomicU64::new(0),
            started: Instant::now(),
            log: Mutex::new(None),
            debug_level: 0,
            quiet: true,
            listen_port: 0,
            directory: PathBuf::from("."),
        })
    }

    /// One end is handed to `handle_connection`, the other to the test.
    fn connected_client_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind client pair");
        let address = listener.local_addr().unwrap();
        let client = TcpStream::connect(address).expect("connect test client");
        let (broker, _) = listener.accept().expect("accept test client");
        client.set_nodelay(true).ok();
        client
            .set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        (client, broker)
    }

    fn failing_frame<'a>(frames: &'a [Message], needle: &str) -> Option<&'a Message> {
        frames.iter().find(|frame| {
            frame
                .get_str("reason")
                .map(|reason| reason.contains(needle))
                .unwrap_or(false)
        })
    }

    #[test]
    fn upstream_drop_mid_command_fails_and_next_command_reconnects() {
        const SECOND_OK: &str = "broker test: second command answered";
        let (upstream, target) = bind_upstream();
        let state = broker_state_for(target);
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });
        let upstream_thread = std::thread::spawn(move || {
            // First command: answer the greeting, read the forwarded command,
            // then close without a release.
            let (stream, _) = upstream.accept().expect("accept primed connection");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            let hello = read_frame_within(&mut frames, Duration::from_secs(2));
            assert_eq!(hello.func(), Some("protocol"));
            frames.write(&synthetic_protocol_reply()).unwrap();
            let command = read_command_frame(&mut frames, Duration::from_secs(2));
            assert!(command.func().unwrap_or("").starts_with("user-"));
            drop(frames);

            // Second command: the broker must open a fresh connection.
            let (stream, _) = upstream.accept().expect("accept reconnected upstream");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            read_command_frame(&mut frames, Duration::from_secs(2));
            frames.write(&upstream_output(SECOND_OK)).unwrap();
            frames.write(&upstream_release()).unwrap();
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        client.write(&protocol_hello()).unwrap();
        let greeting = read_frame_within(&mut client, Duration::from_secs(2));
        assert_eq!(greeting.func(), Some("protocol"));

        client.write(&command_frame("changes")).unwrap();
        let failure = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            failing_frame(&failure, "lost the connection").is_some(),
            "a dropped upstream must produce an explicit failure, got {failure:?}"
        );
        client.write(&client_release2()).unwrap();

        client.write(&command_frame("info")).unwrap();
        let success = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            success
                .iter()
                .any(|frame| frame.get_str("message") == Some(SECOND_OK)),
            "the next command did not reach a fresh upstream connection: {success:?}"
        );

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
        upstream_thread.join().expect("upstream thread panicked");
    }

    #[test]
    fn upstream_drop_after_partial_output_reports_failure() {
        const PARTIAL: &str = "broker test: partial output";
        let (upstream, target) = bind_upstream();
        let state = broker_state_for(target);
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });
        let upstream_thread = std::thread::spawn(move || {
            let (stream, _) = upstream.accept().expect("accept primed connection");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            read_frame_within(&mut frames, Duration::from_secs(2));
            frames.write(&synthetic_protocol_reply()).unwrap();
            read_command_frame(&mut frames, Duration::from_secs(2));
            frames.write(&upstream_output(PARTIAL)).unwrap();
            // Close mid-command: the client saw some output but no release.
            drop(frames);
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        client.write(&protocol_hello()).unwrap();
        read_frame_within(&mut client, Duration::from_secs(2));
        client.write(&command_frame("changes")).unwrap();

        let frames = read_until_release(&mut client, Duration::from_secs(2));
        let partial_at = frames
            .iter()
            .position(|frame| frame.get_str("message") == Some(PARTIAL))
            .expect("partial output should be forwarded");
        let failure_at = frames
            .iter()
            .position(|frame| {
                failing_frame(std::slice::from_ref(frame), "lost the connection").is_some()
            })
            .expect("truncated command needs an explicit failure");
        assert!(
            failure_at > partial_at,
            "failure must follow the partial output: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
        upstream_thread.join().expect("upstream thread panicked");
    }

    #[test]
    fn upstream_connect_refusal_ends_client_with_eof() {
        // Reserve a loopback port and release it so the next connect is
        // refused, without starting a listener that could accept it.
        let port = {
            let probe = TcpListener::bind(("127.0.0.1", 0)).expect("reserve port");
            probe.local_addr().unwrap().port()
        };
        let state = broker_state_for(Endpoint {
            host: "127.0.0.1".to_string(),
            port,
            tls: false,
        });
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        let started = Instant::now();
        client.write(&protocol_hello()).unwrap();
        match next_wire_event(&mut client, Duration::from_secs(2)) {
            WireEvent::Closed => {}
            other => panic!("connect refusal must surface as EOF, got {other:?}"),
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "connect refusal took {:?}",
            started.elapsed()
        );

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        let error = outcome.expect_err("refused connect should end the session");
        assert!(
            error.contains("connect"),
            "unexpected refused-connect error: {error}"
        );
    }

    #[test]
    fn repeated_upstream_drops_do_not_busy_loop() {
        use std::sync::atomic::AtomicBool;

        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind drop listener");
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let target = Endpoint {
            host: address.ip().to_string(),
            port: address.port(),
            tls: false,
        };
        let accepts = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let counter = Arc::clone(&accepts);
        let flag = Arc::clone(&stop);
        let upstream_thread = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        counter.fetch_add(1, Ordering::Relaxed);
                        // Drop immediately: every upstream connection fails.
                        drop(stream);
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });

        let state = broker_state_for(target);
        let (client_stream, broker_stream) = connected_client_pair();
        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        let started = Instant::now();
        client.write(&protocol_hello()).unwrap();
        client.write(&command_frame("changes")).unwrap();

        // A dropped target may surface as EOF or as an explicit failure plus
        // release; either is fine. What matters is that it terminates quickly.
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut frames = Vec::new();
        let mut saw_release = false;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match next_wire_event(&mut client, remaining.max(Duration::from_millis(1))) {
                WireEvent::Frame(frame) => {
                    let release = frame.func() == Some("release");
                    frames.push(frame);
                    if release {
                        saw_release = true;
                        break;
                    }
                }
                WireEvent::Closed => break,
                WireEvent::Timeout => {
                    panic!("repeated drops hung the broker; frames: {frames:?}")
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "repeated drops exceeded the bounded wait"
        );
        if saw_release {
            assert!(
                failing_frame(&frames, "lost the connection").is_some(),
                "a dropped upstream must report a failure: {frames:?}"
            );
            client.write(&client_release2()).unwrap();
        }

        drop(client);
        let _ = server.join().expect("broker thread panicked");

        stop.store(true, Ordering::Relaxed);
        upstream_thread.join().expect("upstream thread panicked");
        let attempts = accepts.load(Ordering::Relaxed);
        assert!(
            attempts <= 2,
            "one command should make a bounded number of upstream attempts, saw {attempts}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "repeated drops took {:?}",
            started.elapsed()
        );
    }

    // ---- redirect and altserver coverage ----------------------------------

    fn redirect_config(base: &Endpoint, alt: &str, rules: &str) -> BrokerConfig {
        let text = format!(
            "target = {};\n\
             listen = 127.0.0.1:1667;\n\
             directory = /tmp/p4broker;\n\
             admin-name = A;\n\
             admin-phone = 1;\n\
             admin-email = a@b;\n\
             altserver: replica\n{{\n    target = {alt};\n}}\n{rules}",
            base.authority()
        );
        BrokerConfig::parse_str(&text, "test").expect("parse redirect config")
    }

    fn reserved_refused_endpoint() -> Endpoint {
        // Reserve a loopback port and release it so the next connect is
        // refused without a listener that could accept it.
        let port = {
            let probe = TcpListener::bind(("127.0.0.1", 0)).expect("reserve port");
            probe.local_addr().unwrap().port()
        };
        Endpoint {
            host: "127.0.0.1".to_string(),
            port,
            tls: false,
        }
    }

    #[test]
    fn selective_redirect_forwards_to_the_configured_altserver() {
        const REPLY: &str = "broker test: replica answered";
        let (base_listener, base) = bind_upstream();
        let (alt_listener, alt) = bind_upstream();
        let config = redirect_config(
            &base,
            &alt.authority(),
            "command: changes\n{\n    action = redirect;\n    destination = replica;\n}\n",
        );
        let state = broker_state_with_config(config, base);
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });
        let base_thread = std::thread::spawn(move || {
            let (stream, _) = base_listener.accept().expect("accept primed base");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut frames, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            frames.write(&synthetic_protocol_reply()).unwrap();
            match next_wire_event(&mut frames, Duration::from_millis(250)) {
                WireEvent::Frame(frame) => {
                    panic!("base target received a redirected command: {frame:?}")
                }
                WireEvent::Closed | WireEvent::Timeout => {}
            }
        });
        let alt_thread = std::thread::spawn(move || {
            let (stream, _) = alt_listener.accept().expect("accept redirected connection");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut frames, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            frames.write(&synthetic_protocol_reply()).unwrap();
            let command = read_command_frame(&mut frames, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-changes"));
            assert_eq!(command.get_str("user"), Some("alice"));
            frames.write(&upstream_output(REPLY)).unwrap();
            frames.write(&upstream_release()).unwrap();
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        client.write(&protocol_hello()).unwrap();
        assert_eq!(
            read_frame_within(&mut client, Duration::from_secs(2)).func(),
            Some("protocol")
        );
        client.write(&command_frame("changes")).unwrap();
        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some(REPLY)),
            "the redirected command did not reach the altserver: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
        base_thread.join().expect("base thread panicked");
        alt_thread.join().expect("alt thread panicked");
    }

    #[test]
    fn selective_redirect_pins_to_base_target_after_a_master_command() {
        const INFO_REPLY: &str = "broker test: info from base";
        const CHANGES_REPLY: &str = "broker test: changes from base";
        let (base_listener, base) = bind_upstream();
        // Selective routing must never contact the altserver after the base
        // target has executed a command, so a refused address is a safe probe.
        let alt = reserved_refused_endpoint();
        let config = redirect_config(
            &base,
            &alt.authority(),
            "command: info\n{\n    action = pass;\n}\n\
             command: changes\n{\n    action = redirect;\n    destination = replica;\n}\n",
        );
        let state = broker_state_with_config(config, base);
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });
        let base_thread = std::thread::spawn(move || {
            // Primed connection: greeting, then the first command.
            let (stream, _) = base_listener.accept().expect("accept primed base");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut frames, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            frames.write(&synthetic_protocol_reply()).unwrap();
            let command = read_command_frame(&mut frames, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-info"));
            frames.write(&upstream_output(INFO_REPLY)).unwrap();
            frames.write(&upstream_release()).unwrap();

            // Fresh connection for the redirect decision pinned to the base.
            let (stream, _) = base_listener.accept().expect("accept pinned base");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut frames, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            frames.write(&synthetic_protocol_reply()).unwrap();
            let command = read_command_frame(&mut frames, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-changes"));
            frames.write(&upstream_output(CHANGES_REPLY)).unwrap();
            frames.write(&upstream_release()).unwrap();
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        client.write(&protocol_hello()).unwrap();
        assert_eq!(
            read_frame_within(&mut client, Duration::from_secs(2)).func(),
            Some("protocol")
        );

        client.write(&command_frame("info")).unwrap();
        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some(INFO_REPLY)),
            "the master command did not reach the base target: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        client.write(&command_frame("changes")).unwrap();
        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some(CHANGES_REPLY)),
            "selective redirect did not pin the command to the base target: {frames:?}"
        );
        assert!(
            failing_frame(&frames, "redirect").is_none(),
            "a pinned command must not report a redirect failure: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
        base_thread.join().expect("base thread panicked");
    }

    #[test]
    fn unreachable_altserver_redirect_is_an_explicit_rejection() {
        const BASE_REPLY: &str = "broker test: base answered after redirect failure";
        let (base_listener, base) = bind_upstream();
        let alt = reserved_refused_endpoint();
        let config = redirect_config(
            &base,
            &alt.authority(),
            "command: changes\n{\n    action = redirect;\n    destination = replica;\n}\n",
        );
        let state = broker_state_with_config(config, base);
        let (client_stream, broker_stream) = connected_client_pair();

        let server = std::thread::spawn(move || {
            handle_connection(Connection::Plain(broker_stream), &state)
        });
        let base_thread = std::thread::spawn(move || {
            let (stream, _) = base_listener.accept().expect("accept primed base");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut frames, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            frames.write(&synthetic_protocol_reply()).unwrap();
            // A failed redirect must not fall through to the base target.
            match next_wire_event(&mut frames, Duration::from_millis(300)) {
                WireEvent::Frame(frame) => {
                    panic!("redirect failure fell through to the base target: {frame:?}")
                }
                WireEvent::Closed | WireEvent::Timeout => {}
            }

            // The client connection stays usable: the next command opens a
            // fresh base connection.
            let (stream, _) = base_listener.accept().expect("accept reconnected base");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            assert_eq!(
                read_frame_within(&mut frames, Duration::from_secs(2)).func(),
                Some("protocol")
            );
            frames.write(&synthetic_protocol_reply()).unwrap();
            let command = read_command_frame(&mut frames, Duration::from_secs(2));
            assert_eq!(command.func(), Some("user-info"));
            frames.write(&upstream_output(BASE_REPLY)).unwrap();
            frames.write(&upstream_release()).unwrap();
        });

        let mut client = FrameStream::new(Connection::Plain(client_stream));
        client.write(&protocol_hello()).unwrap();
        assert_eq!(
            read_frame_within(&mut client, Duration::from_secs(2)).func(),
            Some("protocol")
        );

        client.write(&command_frame("changes")).unwrap();
        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            failing_frame(&frames, "could not redirect").is_some(),
            "a redirect connection failure must be explicit: {frames:?}"
        );
        assert!(
            !frames
                .iter()
                .any(|frame| frame.get_str("message") == Some(BASE_REPLY)),
            "a failed redirect must not run on the base target: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        client.write(&command_frame("info")).unwrap();
        let frames = read_until_release(&mut client, Duration::from_secs(2));
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some(BASE_REPLY)),
            "the connection was not usable after a redirect failure: {frames:?}"
        );
        client.write(&client_release2()).unwrap();

        drop(client);
        let outcome = server.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
        base_thread.join().expect("base thread panicked");
    }

    // -----------------------------------------------------------------------
    // Inbound client-certificate (mutual TLS) coverage.
    // -----------------------------------------------------------------------

    #[test]
    fn parses_inbound_client_certificate_options() {
        let cli = BrokerCli::parse(&[
            "--ssl-client-ca=/tmp/client-ca.pem".to_string(),
            "--ssl-client-cert-map".to_string(),
            "/tmp/client-map.txt".to_string(),
        ])
        .unwrap();
        assert_eq!(cli.tls_client_ca.as_deref(), Some("/tmp/client-ca.pem"));
        assert_eq!(
            cli.tls_client_cert_map.as_deref(),
            Some("/tmp/client-map.txt")
        );

        let separated = BrokerCli::parse(&[
            "--ssl-client-ca".to_string(),
            "/tmp/other-ca.pem".to_string(),
        ])
        .unwrap();
        assert_eq!(separated.tls_client_ca.as_deref(), Some("/tmp/other-ca.pem"));
        assert!(separated.tls_client_cert_map.is_none());
    }

    #[test]
    fn parses_and_normalizes_the_client_certificate_map() {
        let dir = TempDir::new("cert-map");
        let path = dir.join("map.txt");
        fs::write(
            &path,
            "# comment\nAB:CD:EF alice\n\
             00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff bob\n",
        )
        .unwrap();
        let map = parse_client_cert_map(&path).expect("parse map");
        // The short colon form is ignored; the complete fingerprint is
        // normalized to lower-case without separators.
        assert_eq!(map.len(), 1);
        assert_eq!(
            map.get("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"),
            Some(&"bob".to_string())
        );

        fs::write(&path, "# no entries\n").unwrap();
        assert!(parse_client_cert_map(&path).is_err());
    }

    fn openssl_available() -> bool {
        Command::new("openssl")
            .arg("version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    fn run_openssl(args: &[&str]) {
        let output = Command::new("openssl")
            .args(args)
            .output()
            .expect("run openssl");
        assert!(
            output.status.success(),
            "openssl {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    struct TestPki {
        dir: TempDir,
        ca_pem: PathBuf,
        server_pem: PathBuf,
        server_key: PathBuf,
        mapped_pem: PathBuf,
        mapped_key: PathBuf,
        unmapped_pem: PathBuf,
        unmapped_key: PathBuf,
        wrong_pem: PathBuf,
        wrong_key: PathBuf,
    }

    impl TestPki {
        fn generate(tag: &str) -> Option<Self> {
            if !openssl_available() {
                eprintln!("skipping broker mTLS test '{tag}': openssl is unavailable");
                return None;
            }
            let dir = TempDir::new(tag);
            let path = |name: &str| dir.join(name);
            let text = |name: &str| path(name).to_string_lossy().into_owned();

            let ca_key = text("ca.key");
            let ca_pem = text("ca.pem");
            run_openssl(&[
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-sha256",
                "-days",
                "2",
                "-subj",
                "/CN=ForceCraft Broker Test CA",
                "-keyout",
                &ca_key,
                "-out",
                &ca_pem,
            ]);

            let server_key = text("server.key");
            let server_csr = text("server.csr");
            let server_pem = text("server.pem");
            let server_ext = text("server.ext");
            fs::write(&server_ext, "subjectAltName=DNS:localhost,IP:127.0.0.1\n")
                .expect("write server extension");
            run_openssl(&[
                "req",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-sha256",
                "-subj",
                "/CN=localhost",
                "-keyout",
                &server_key,
                "-out",
                &server_csr,
            ]);
            run_openssl(&[
                "x509",
                "-req",
                "-in",
                &server_csr,
                "-CA",
                &ca_pem,
                "-CAkey",
                &ca_key,
                "-CAcreateserial",
                "-days",
                "2",
                "-sha256",
                "-extfile",
                &server_ext,
                "-out",
                &server_pem,
            ]);

            let sign_leaf = |name: &str, ca: &str, ca_key: &str| -> (String, String) {
                let key = text(&format!("{name}.key"));
                let csr = text(&format!("{name}.csr"));
                let pem = text(&format!("{name}.pem"));
                run_openssl(&[
                    "req",
                    "-newkey",
                    "rsa:2048",
                    "-nodes",
                    "-sha256",
                    "-subj",
                    &format!("/CN={name}"),
                    "-keyout",
                    &key,
                    "-out",
                    &csr,
                ]);
                run_openssl(&[
                    "x509",
                    "-req",
                    "-in",
                    &csr,
                    "-CA",
                    ca,
                    "-CAkey",
                    ca_key,
                    "-CAcreateserial",
                    "-days",
                    "2",
                    "-sha256",
                    "-out",
                    &pem,
                ]);
                (pem, key)
            };

            let (mapped_pem, mapped_key) = sign_leaf("mapped-client", &ca_pem, &ca_key);
            let (unmapped_pem, unmapped_key) =
                sign_leaf("unmapped-client", &ca_pem, &ca_key);

            let wrong_ca_key = text("wrong-ca.key");
            let wrong_ca_pem = text("wrong-ca.pem");
            run_openssl(&[
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-sha256",
                "-days",
                "2",
                "-subj",
                "/CN=ForceCraft Wrong Test CA",
                "-keyout",
                &wrong_ca_key,
                "-out",
                &wrong_ca_pem,
            ]);
            let (wrong_pem, wrong_key) =
                sign_leaf("wrong-client", &wrong_ca_pem, &wrong_ca_key);

            Some(Self {
                dir,
                ca_pem: PathBuf::from(ca_pem),
                server_pem: PathBuf::from(server_pem),
                server_key: PathBuf::from(server_key),
                mapped_pem: PathBuf::from(mapped_pem),
                mapped_key: PathBuf::from(mapped_key),
                unmapped_pem: PathBuf::from(unmapped_pem),
                unmapped_key: PathBuf::from(unmapped_key),
                wrong_pem: PathBuf::from(wrong_pem),
                wrong_key: PathBuf::from(wrong_key),
            })
        }
    }

    fn mtls_config(
        directory: &Path,
        map_entry: Option<(&str, &str)>,
    ) -> BrokerConfig {
        let map_line = match map_entry {
            Some((fingerprint, user)) => {
                fs::write(
                    directory.join("client-map.txt"),
                    format!("# fingerprint user\n{fingerprint} {user}\n"),
                )
                .expect("write client certificate map");
                "ssl-client-cert-map = client-map.txt;\n".to_string()
            }
            None => String::new(),
        };
        let text = format!(
            "target = 127.0.0.1:1666;\n\
             listen = 127.0.0.1:1667;\n\
             directory = {};\n\
             admin-name = A;\n\
             admin-phone = 1;\n\
             admin-email = a@b;\n\
             {map_line}\
             command: .*\n\
             {{\n    action = respond;\n    message = \"certificate accepted\";\n}}\n",
            directory.display()
        );
        BrokerConfig::parse_str(&text, "mtls-test").expect("parse mTLS test config")
    }

    fn client_tls_config(
        ca_pem: &Path,
        client: Option<(&Path, &Path)>,
    ) -> Arc<rustls::ClientConfig> {
        use std::fs::File;
        use std::io::BufReader;
        relay::install_crypto();
        let mut roots = rustls::RootCertStore::empty();
        let certs = rustls_pemfile::certs(&mut BufReader::new(
            File::open(ca_pem).expect("open client trust CA"),
        ))
        .collect::<Result<Vec<_>, _>>()
        .expect("read client trust CA");
        for cert in certs {
            roots.add(cert).expect("add client trust CA");
        }
        let builder = rustls::ClientConfig::builder().with_root_certificates(roots);
        let config = match client {
            Some((cert_path, key_path)) => {
                let certs = rustls_pemfile::certs(&mut BufReader::new(
                    File::open(cert_path).expect("open client certificate"),
                ))
                .collect::<Result<Vec<_>, _>>()
                .expect("read client certificate");
                let key = rustls_pemfile::private_key(&mut BufReader::new(
                    File::open(key_path).expect("open client key"),
                ))
                .expect("read client key")
                .expect("client key present");
                builder
                    .with_client_auth_cert(certs, key)
                    .expect("configure client certificate")
            }
            None => builder.with_no_client_auth(),
        };
        Arc::new(config)
    }

    fn tls_client(
        address: std::net::SocketAddr,
        config: Arc<rustls::ClientConfig>,
    ) -> FrameStream {
        relay::install_crypto();
        let tcp = TcpStream::connect(address).expect("connect TLS broker");
        tcp.set_read_timeout(Some(Duration::from_secs(2))).ok();
        tcp.set_write_timeout(Some(Duration::from_secs(2))).ok();
        tcp.set_nodelay(true).ok();
        let name = rustls::pki_types::ServerName::try_from("localhost".to_string())
            .expect("server name");
        let connection =
            rustls::ClientConnection::new(config, name).expect("create TLS client");
        FrameStream::new(Connection::ClientTls(Box::new(
            rustls::StreamOwned::new(connection, tcp),
        )))
    }

    fn spawn_tls_broker(
        state: Arc<BrokerState>,
        server_tls: Arc<rustls::ServerConfig>,
    ) -> (std::net::SocketAddr, std::thread::JoinHandle<Result<(), String>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind TLS broker");
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept TLS client");
            accept_and_run(stream, Some(server_tls), &state)
        });
        (address, handle)
    }

    fn spawn_greeting_upstream(upstream: TcpListener) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let (stream, _) = upstream.accept().expect("accept upstream handshake");
            let mut frames = FrameStream::new(Connection::Plain(stream));
            frames
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            let hello = read_frame_within(&mut frames, Duration::from_secs(2));
            assert_eq!(hello.func(), Some("protocol"));
            frames.write(&synthetic_protocol_reply()).unwrap();
            // The respond rule needs no upstream command. Make sure a mapped
            // identity failure or an accepted command never forwards one.
            let deadline = Instant::now() + Duration::from_millis(400);
            while Instant::now() < deadline {
                match next_wire_event(&mut frames, Duration::from_millis(20)) {
                    WireEvent::Frame(frame) => {
                        assert!(
                            !frame
                                .func()
                                .map(|func| func.starts_with("user-"))
                                .unwrap_or(false),
                            "broker forwarded a command upstream: {frame:?}"
                        );
                    }
                    WireEvent::Closed => return,
                    WireEvent::Timeout => {}
                }
            }
        })
    }

    fn command_frame_for(user: &str, name: &str) -> Message {
        let mut command = Message::new();
        command
            .put("", "-m1")
            .put("user", user)
            .put("client", "ws")
            .put("prog", "p4")
            .put("version", "2026.1")
            .put("func", format!("user-{name}"));
        command
    }

    fn run_mtls_command(
        pki: &TestPki,
        map_entry: Option<(&str, &str)>,
        client_cert: Option<(&Path, &Path)>,
        trust_ca: &Path,
        user: &str,
    ) -> (
        std::thread::JoinHandle<Result<(), String>>,
        std::thread::JoinHandle<()>,
        Vec<Message>,
    ) {
        let (upstream, target) = bind_upstream();
        let config = mtls_config(&pki.dir.path, map_entry);
        let state = broker_state_with_config(config, target);
        let server_tls = relay::load_server_tls_with_client_ca(
            pki.server_pem.to_str().unwrap(),
            pki.server_key.to_str().unwrap(),
            Some(pki.ca_pem.to_str().unwrap()),
        )
        .expect("load broker TLS with client CA");
        let (address, broker) = spawn_tls_broker(state, server_tls);
        let upstream_thread = spawn_greeting_upstream(upstream);

        let client_config = client_tls_config(trust_ca, client_cert);
        let mut client = tls_client(address, client_config);
        client.write(&protocol_hello()).expect("send TLS protocol hello");
        let greeting = read_frame_within(&mut client, Duration::from_secs(2));
        assert_eq!(greeting.func(), Some("protocol"));
        client
            .write(&command_frame_for(user, "changes"))
            .expect("send TLS command");
        let frames = read_until_release(&mut client, Duration::from_secs(2));
        client.write(&client_release2()).expect("send release2");
        client
            .send_tls_close_notify()
            .expect("send TLS close_notify");
        drop(client);
        (broker, upstream_thread, frames)
    }

    #[test]
    fn broker_mtls_accepts_a_mapped_certificate() {
        let Some(pki) = TestPki::generate("mapped-ok") else {
            return;
        };
        let fingerprint = relay::pem_fingerprint(pki.mapped_pem.to_str().unwrap())
            .expect("mapped fingerprint");
        let (broker, upstream, frames) = run_mtls_command(
            &pki,
            Some((&fingerprint, "alice")),
            Some((&pki.mapped_pem, &pki.mapped_key)),
            &pki.ca_pem,
            "alice",
        );
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some("certificate accepted")),
            "a mapped certificate was not accepted: {frames:?}"
        );
        upstream.join().expect("upstream thread panicked");
        let outcome = broker.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
    }

    #[test]
    fn broker_mtls_requires_a_client_certificate() {
        let Some(pki) = TestPki::generate("missing-client-cert") else {
            return;
        };
        let (upstream, target) = bind_upstream();
        upstream.set_nonblocking(true).unwrap();
        let config = mtls_config(&pki.dir.path, None);
        let state = broker_state_with_config(config, target);
        let server_tls = relay::load_server_tls_with_client_ca(
            pki.server_pem.to_str().unwrap(),
            pki.server_key.to_str().unwrap(),
            Some(pki.ca_pem.to_str().unwrap()),
        )
        .unwrap();
        let (address, broker) = spawn_tls_broker(state, server_tls);

        let client_config = client_tls_config(&pki.ca_pem, None);
        let mut client = tls_client(address, client_config);
        let _ = client.write(&protocol_hello());
        let _ = client.next_blocking();
        drop(client);

        let outcome = broker.join().expect("broker thread panicked");
        let error = outcome.expect_err("missing certificate must fail the handshake");
        assert!(
            error.contains("TLS handshake failed"),
            "unexpected handshake error: {error}"
        );
        assert!(
            upstream.accept().is_err(),
            "a failed handshake must not open an upstream connection"
        );
    }

    #[test]
    fn broker_mtls_rejects_a_certificate_from_the_wrong_ca() {
        let Some(pki) = TestPki::generate("wrong-ca-client") else {
            return;
        };
        let (upstream, target) = bind_upstream();
        upstream.set_nonblocking(true).unwrap();
        let config = mtls_config(&pki.dir.path, None);
        let state = broker_state_with_config(config, target);
        let server_tls = relay::load_server_tls_with_client_ca(
            pki.server_pem.to_str().unwrap(),
            pki.server_key.to_str().unwrap(),
            Some(pki.ca_pem.to_str().unwrap()),
        )
        .unwrap();
        let (address, broker) = spawn_tls_broker(state, server_tls);

        // The client trusts the broker's server certificate but presents a
        // leaf signed by an unrelated CA.
        let client_config = client_tls_config(
            &pki.ca_pem,
            Some((&pki.wrong_pem, &pki.wrong_key)),
        );
        let mut client = tls_client(address, client_config);
        let _ = client.write(&protocol_hello());
        let _ = client.next_blocking();
        drop(client);

        let outcome = broker.join().expect("broker thread panicked");
        let error = outcome.expect_err("a wrong-CA certificate must fail the handshake");
        assert!(
            error.contains("TLS handshake failed"),
            "unexpected handshake error: {error}"
        );
        assert!(
            upstream.accept().is_err(),
            "a failed handshake must not open an upstream connection"
        );
    }

    #[test]
    fn broker_mtls_unmapped_certificate_uses_ticket_fallback() {
        let Some(pki) = TestPki::generate("unmapped-client") else {
            return;
        };
        // Map one unrelated fingerprint. The connected certificate is valid
        // but absent from the map, so it must keep the normal ticket path
        // instead of being bound to a user.
        let unrelated = "00".repeat(32);
        let (broker, upstream, frames) = run_mtls_command(
            &pki,
            Some((&unrelated, "other")),
            Some((&pki.unmapped_pem, &pki.unmapped_key)),
            &pki.ca_pem,
            "carol",
        );
        assert!(
            frames
                .iter()
                .any(|frame| frame.get_str("message") == Some("certificate accepted")),
            "an unmapped certificate should fall back to tickets: {frames:?}"
        );
        upstream.join().expect("upstream thread panicked");
        let outcome = broker.join().expect("broker thread panicked");
        assert!(outcome.is_ok(), "broker session ended with {outcome:?}");
    }

    #[test]
    fn broker_mtls_mapped_certificate_cannot_claim_another_user() {
        let Some(pki) = TestPki::generate("mapped-mismatch") else {
            return;
        };
        let fingerprint = relay::pem_fingerprint(pki.mapped_pem.to_str().unwrap())
            .expect("mapped fingerprint");
        let (broker, upstream, frames) = run_mtls_command(
            &pki,
            Some((&fingerprint, "alice")),
            Some((&pki.mapped_pem, &pki.mapped_key)),
            &pki.ca_pem,
            "bob",
        );
        assert!(
            frames.iter().any(|frame| {
                frame
                    .get_str("reason")
                    .map(|reason| {
                        reason.contains("Client certificate identity 'alice'")
                            && reason.contains("does not match user 'bob'")
                    })
                    .unwrap_or(false)
            }),
            "a mapped certificate did not reject another user: {frames:?}"
        );
        upstream.join().expect("upstream thread panicked");
        let outcome = broker.join().expect("broker thread panicked");
        let error = outcome.expect_err("an identity mismatch must fail closed");
        assert!(error.contains("does not match user 'bob'"), "{error}");
    }
}
