//! Connection setup: plain TCP, TLS with fingerprint pinning or CA-chain
//! validation, trust and ticket stores.
//!
//! The default remains trust-on-first-use, like the reference client: `fcc
//! trust -y` records the SHA-256 fingerprint of the server certificate, and
//! later connections refuse a different certificate. `--insecure` bypasses the
//! pin for throwaway test servers.
//!
//! `--ca-file` (or `FORCECRAFT_CA_FILE`) is a separate, explicit mode. It
//! validates the normal X.509 chain and the host name/SAN against trust
//! anchors loaded from one PEM file. It never consults the pin store: a leaf
//! signed by the wrong CA is rejected even when its fingerprint has a stored
//! pin, and `--insecure` cannot be combined with it. The chain and name check
//! is delegated to rustls' `WebPkiServerVerifier`; this module only loads the
//! anchors and turns a verification failure into an explicit message.
//!
//! `--proxy` (or `FORCECRAFT_PROXY`) routes the TCP connection through an
//! HTTP CONNECT or SOCKS5 proxy before TLS starts. The proxy only changes how
//! the socket reaches the server: the TLS server name, certificate pin and CA
//! checks still apply to the configured server address. A failed proxy
//! handshake is an error; there is no direct-connection fallback.

use crate::protocol::{decode, encode, Message};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The single message a cancelled session returns. It is intentionally short
/// and stable so the GUI can distinguish a real cancellation from a transport
/// failure when it updates the activity entry.
pub const CANCELLED: &str = "Operation cancelled";

pub fn cancelled_message() -> String {
    CANCELLED.to_string()
}

/// A handle the front end can keep while a command runs. Cancelling sets the
/// flag and shuts down the registered socket, which wakes a blocked protocol
/// read instead of leaving the worker waiting for the server or the timeout.
#[derive(Clone, Default)]
pub struct CancelToken {
    inner: Arc<CancelState>,
}

#[derive(Default)]
struct CancelState {
    cancelled: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    /// Set the flag and shut down the active socket. Shutting down a cloned
    /// handle closes the same connection, so a read on the original stream
    /// returns immediately.
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        if let Ok(mut slot) = self.inner.socket.lock() {
            if let Some(stream) = slot.take() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }

    /// Replace the registered socket. Only one session runs per token at a
    /// time, so the newest registration is the one a cancel must interrupt.
    pub(crate) fn register(&self, stream: &TcpStream) -> Result<(), String> {
        let clone = stream
            .try_clone()
            .map_err(|error| format!("register cancel socket: {error}"))?;
        let mut slot = self
            .inner
            .socket
            .lock()
            .map_err(|_| "cancellation state is unavailable".to_string())?;
        // Check while holding the slot lock: cancel() takes the same lock, so
        // a socket registered after cancellation is caught and never left
        // blocking.
        if self.is_cancelled() {
            return Err(cancelled_message());
        }
        *slot = Some(clone);
        if self.is_cancelled() {
            if let Some(stream) = slot.take() {
                let _ = stream.shutdown(Shutdown::Both);
            }
            return Err(cancelled_message());
        }
        Ok(())
    }
}

/// A parsed `P4PORT`-style address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAddr {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

impl ServerAddr {
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        let (tls, rest) = if let Some(rest) = s.strip_prefix("ssl:") {
            (true, rest)
        } else if let Some(rest) = s.strip_prefix("tcp:") {
            (false, rest)
        } else {
            (false, s)
        };

        let (host, port) = if let Some(rest) = rest.strip_prefix('[') {
            let Some((host, tail)) = rest.split_once(']') else {
                return Err(format!(
                    "invalid server address '{s}' (missing ']' in IPv6 host)"
                ));
            };
            let Some(port) = tail.strip_prefix(':') else {
                return Err(format!(
                    "invalid server address '{s}' (expected [ipv6]:port)"
                ));
            };
            (host, port)
        } else {
            match rest.rsplit_once(':') {
                Some((h, p)) if !h.is_empty() && !p.is_empty() && !h.contains(':') => (h, p),
                _ => return Err(format!("invalid server address '{s}' (expected host:port)")),
            }
        };
        let port: u16 = port
            .parse()
            .map_err(|_| format!("invalid port in server address '{s}'"))?;
        Ok(Self {
            host: host.to_string(),
            port,
            tls,
        })
    }

    /// Stable key used in trust and ticket files.
    pub fn key(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// The proxy protocol used to reach the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyKind {
    /// `CONNECT host:port HTTP/1.1` over a plain proxy connection.
    HttpConnect,
    /// SOCKS5 with no authentication (RFC 1928).
    Socks5,
}

/// A configured proxy endpoint. The tunnel target is always the server from
/// [`ServerAddr`], never the proxy host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
}

impl ProxyConfig {
    /// Parse a proxy setting. `none` and `off` explicitly disable a proxy that
    /// would otherwise come from the environment or a settings file.
    pub fn parse_optional(spec: &str) -> Result<Option<Self>, String> {
        let spec = spec.trim();
        if spec.is_empty()
            || spec.eq_ignore_ascii_case("none")
            || spec.eq_ignore_ascii_case("off")
        {
            return Ok(None);
        }
        Self::parse(spec).map(Some)
    }

    /// `http://host:port`, `socks5://host:port`, `socks5h://host:port`, or a
    /// bare `host:port` (HTTP CONNECT). The scheme is case-insensitive.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let spec = spec.trim();
        let (kind, rest) = match spec.split_once("://") {
            Some((scheme, rest)) => {
                let kind = match scheme.to_ascii_lowercase().as_str() {
                    "http" => ProxyKind::HttpConnect,
                    "socks5" | "socks5h" => ProxyKind::Socks5,
                    other => {
                        return Err(format!(
                            "unsupported proxy scheme '{other}' (use http, socks5 or socks5h)"
                        ))
                    }
                };
                (kind, rest)
            }
            None => (ProxyKind::HttpConnect, spec),
        };
        let (host, port) = parse_proxy_host_port(rest, spec)?;
        Ok(Self { kind, host, port })
    }

    fn connect_endpoint(&self) -> Result<TcpStream, String> {
        TcpStream::connect((self.host.as_str(), self.port))
            .map_err(|error| format!("connect proxy {}:{}: {error}", self.host, self.port))
    }

    /// Negotiate the tunnel to `host:port` over an already connected proxy
    /// socket. Any rejection is an error; the caller never retries directly.
    fn negotiate(
        &self,
        stream: &mut TcpStream,
        host: &str,
        port: u16,
        cancel: Option<&CancelToken>,
    ) -> Result<(), String> {
        match self.kind {
            ProxyKind::HttpConnect => self.http_connect(stream, host, port, cancel),
            ProxyKind::Socks5 => self.socks5_connect(stream, host, port, cancel),
        }
    }

    fn http_connect(
        &self,
        stream: &mut TcpStream,
        host: &str,
        port: u16,
        cancel: Option<&CancelToken>,
    ) -> Result<(), String> {
        let label = format!("HTTP CONNECT proxy {}:{}", self.host, self.port);
        let target = display_host_port(host, port);
        let request =
            format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nProxy-Connection: keep-alive\r\n\r\n");
        stream
            .write_all(request.as_bytes())
            .map_err(|error| proxy_io_error(cancel, &label, "send request", error))?;
        stream.flush().ok();

        let head = read_http_response_head(stream)
            .map_err(|error| proxy_io_error(cancel, &label, "read response", error))?;
        let head = String::from_utf8_lossy(&head);
        let status = head.lines().next().unwrap_or("").trim();
        let mut parts = status.split_whitespace();
        let version = parts.next().unwrap_or("");
        let code = parts.next().and_then(|code| code.parse::<u16>().ok());
        match (version.starts_with("HTTP/"), code) {
            (true, Some(200)) => Ok(()),
            (_, Some(code)) => Err(format!("{label}: tunnel rejected with status {code}")),
            _ => Err(format!("{label}: malformed response '{status}'")),
        }
    }

    fn socks5_connect(
        &self,
        stream: &mut TcpStream,
        host: &str,
        port: u16,
        cancel: Option<&CancelToken>,
    ) -> Result<(), String> {
        let label = format!("SOCKS5 proxy {}:{}", self.host, self.port);
        stream
            .write_all(&[0x05, 0x01, 0x00])
            .map_err(|error| proxy_io_error(cancel, &label, "send greeting", error))?;
        let mut reply = [0u8; 2];
        stream
            .read_exact(&mut reply)
            .map_err(|error| proxy_io_error(cancel, &label, "read greeting reply", error))?;
        if reply[0] != 0x05 {
            return Err(format!(
                "{label}: unsupported protocol version {:#04x}",
                reply[0]
            ));
        }
        if reply[1] != 0x00 {
            return Err(format!(
                "{label}: no acceptable authentication method (reply {:#04x})",
                reply[1]
            ));
        }

        let mut request = vec![0x05, 0x01, 0x00];
        match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => {
                request.push(0x01);
                request.extend_from_slice(&ip.octets());
            }
            Ok(IpAddr::V6(ip)) => {
                request.push(0x04);
                request.extend_from_slice(&ip.octets());
            }
            Err(_) => {
                let name = host.as_bytes();
                if name.is_empty() || name.len() > 255 {
                    return Err(format!("{label}: host name is not valid for SOCKS5"));
                }
                request.push(0x03);
                request.push(name.len() as u8);
                request.extend_from_slice(name);
            }
        }
        request.extend_from_slice(&port.to_be_bytes());
        stream
            .write_all(&request)
            .map_err(|error| proxy_io_error(cancel, &label, "send connect request", error))?;
        stream.flush().ok();

        let mut head = [0u8; 4];
        stream
            .read_exact(&mut head)
            .map_err(|error| proxy_io_error(cancel, &label, "read connect reply", error))?;
        if head[0] != 0x05 {
            return Err(format!(
                "{label}: unsupported protocol version {:#04x}",
                head[0]
            ));
        }
        if head[1] != 0x00 {
            return Err(format!(
                "{label}: tunnel rejected (reply {:#04x})",
                head[1]
            ));
        }
        let mut skip = match head[3] {
            0x01 => vec![0u8; 4 + 2],
            0x04 => vec![0u8; 16 + 2],
            0x03 => {
                let mut length = [0u8; 1];
                stream
                    .read_exact(&mut length)
                    .map_err(|error| proxy_io_error(cancel, &label, "read bound address", error))?;
                vec![0u8; length[0] as usize + 2]
            }
            other => {
                return Err(format!(
                    "{label}: unsupported address type {other:#04x}"
                ))
            }
        };
        stream
            .read_exact(&mut skip)
            .map_err(|error| proxy_io_error(cancel, &label, "read bound address", error))?;
        Ok(())
    }
}

/// Classify a socket I/O error during proxy negotiation as cancellation only
/// when the token was cancelled and the error is not a protocol validation
/// failure (such as an oversized HTTP response header).
fn proxy_io_error(
    cancel: Option<&CancelToken>,
    label: &str,
    step: &str,
    error: io::Error,
) -> String {
    if error.kind() != io::ErrorKind::InvalidData && cancel.is_some_and(CancelToken::is_cancelled)
    {
        cancelled_message()
    } else {
        format!("{label}: {step}: {error}")
    }
}

fn parse_proxy_host_port(rest: &str, spec: &str) -> Result<(String, u16), String> {
    let rest = rest.trim();
    let (host, port) = if let Some(rest) = rest.strip_prefix('[') {
        let Some((host, tail)) = rest.split_once(']') else {
            return Err(format!(
                "invalid proxy address '{spec}' (missing ']' in IPv6 host)"
            ));
        };
        let Some(port) = tail.strip_prefix(':') else {
            return Err(format!(
                "invalid proxy address '{spec}' (expected [ipv6]:port)"
            ));
        };
        (host, port)
    } else {
        match rest.rsplit_once(':') {
            Some((host, port))
                if !host.is_empty() && !port.is_empty() && !host.contains(':') =>
            {
                (host, port)
            }
            _ => {
                return Err(format!(
                    "invalid proxy address '{spec}' (expected host:port)"
                ))
            }
        }
    };
    let port: u16 = port
        .parse()
        .map_err(|_| format!("invalid port in proxy address '{spec}'"))?;
    if port == 0 {
        return Err(format!("invalid port in proxy address '{spec}'"));
    }
    Ok((host.to_string(), port))
}

fn display_host_port(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Read one proxy response header, stopping at the blank line. The cap keeps a
/// misbehaving proxy from growing the buffer without bound.
fn read_http_response_head(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let read = stream.read(&mut byte)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "proxy closed the connection before the response header ended",
            ));
        }
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            return Ok(head);
        }
        if head.len() > 16 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "proxy response header is too large",
            ));
        }
    }
}

pub fn home_file(name: &str) -> PathBuf {
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        PathBuf::from(home).join(name)
    } else {
        PathBuf::from(name)
    }
}

pub fn trust_path() -> PathBuf {
    std::env::var_os("FORCECRAFT_TRUST")
        .map(PathBuf::from)
        .or_else(|| crate::config::env_p4("P4TRUST").map(PathBuf::from))
        .unwrap_or_else(|| home_file(".forcecraft_trust"))
}

pub fn tickets_path() -> PathBuf {
    crate::config::env_p4("P4TICKETS")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("FORCECRAFT_TICKETS").map(PathBuf::from))
        .unwrap_or_else(|| home_file(".forcecraft_tickets"))
}

pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Return the lowercase, separator-free form of a SHA-256 fingerprint.
///
/// A pin is only meaningful when it is a complete 32-byte digest. Values that
/// are shorter, longer or contain anything other than hex digits and the usual
/// separators are rejected instead of being silently truncated into a pin that
/// could never match (or, worse, accidentally match another digest).
fn canonical_pin(fp: &str) -> Option<String> {
    let text = fp.trim();
    let hex: String = text
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | ' ' | '\t'))
        .collect();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(hex.to_ascii_lowercase())
}

/// The trust-on-first-use store: one `host:port fingerprint` line per server.
pub struct TrustStore {
    path: PathBuf,
    entries: Vec<(String, String)>,
}

impl TrustStore {
    pub fn load_from(path: &Path) -> Self {
        let path = path.to_path_buf();
        let mut entries = Vec::new();
        if let Ok(text) = fs::read_to_string(&path) {
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((key, fp)) = line.split_once(char::is_whitespace) {
                    if let Some(fp) = canonical_pin(fp) {
                        entries.push((key.to_string(), fp));
                    }
                }
            }
        }
        Self { path, entries }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }

    /// Pin a certificate. Calling this for an existing key replaces the old
    /// pin, which is the explicit path after a deliberate certificate change.
    pub fn set(&mut self, key: &str, fp: &str) -> Result<(), String> {
        let fp = canonical_pin(fp)
            .ok_or_else(|| "the certificate pin is not a SHA-256 fingerprint".to_string())?;
        if let Some(slot) = self.entries.iter_mut().find(|(k, _)| k == key) {
            slot.1 = fp;
        } else {
            self.entries.push((key.to_string(), fp));
        }
        self.save();
        Ok(())
    }

    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|(k, _)| k != key);
        let removed = self.entries.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    pub fn entries(&self) -> &[(String, String)] {
        &self.entries
    }

    fn save(&self) {
        let mut text = String::from("# forcecraft trust store v1\n");
        for (key, fp) in &self.entries {
            text.push_str(key);
            text.push(' ');
            text.push_str(fp);
            text.push('\n');
        }
        let _ = write_private(&self.path, text.as_bytes());
    }
}

/// Ticket lines keep the interoperable `host:port=user:ticket` shape. The
/// expiry is an adjacent comment so other clients can ignore it rather than
/// misreading the ticket value.
const TICKET_EXPIRY_PREFIX: &str = "# forcecraft-ticket-expiry";
const TICKET_LIFETIME_SECS: i64 = 12 * 60 * 60;

/// One keyring item holds the whole collection: the platform APIs retrieve a
/// single secret per service/account pair and cannot enumerate entries, so a
/// separate item per server would make a secret-free status listing
/// impossible.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const TICKET_KEYRING_SERVICE: &str = "forcecraft-client";
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const TICKET_KEYRING_ACCOUNT: &str = "ticket-store";

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone)]
struct TicketEntry {
    server: String,
    user: String,
    ticket: String,
    expires: Option<i64>,
}

/// Where the ticket store keeps its data. The private file is the default; the
/// OS keyring is an explicit opt-in that still falls back to the file when the
/// keyring is unavailable, denied or empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TicketStoreMode {
    /// The private `host:port=user:ticket` file.
    #[default]
    File,
    /// The operating-system keyring, with the private file as a fallback.
    Keyring,
}

impl TicketStoreMode {
    /// Parse the explicit spelling accepted by `--ticket-store` and
    /// `FORCECRAFT_TICKET_STORE`.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "file" => Ok(Self::File),
            "keyring" | "os-keyring" | "keychain" => Ok(Self::Keyring),
            other => Err(format!(
                "unknown ticket store '{other}'; use 'file' or 'keyring'"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Keyring => "keyring",
        }
    }
}

/// A ticket's non-secret metadata, suitable for a status listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TicketInfo {
    pub server: String,
    pub user: String,
    pub expires: Option<i64>,
}

/// Raw storage for the serialized ticket text. `Ok(None)` means the backend is
/// reachable but has no data; `Err` means it could not be used. Errors never
/// carry the ticket text.
trait TicketBackend {
    fn read(&self) -> Result<Option<String>, &'static str>;
    fn write(&self, text: &str) -> Result<(), &'static str>;
}

struct FileTicketBackend<'a> {
    path: &'a Path,
}

impl TicketBackend for FileTicketBackend<'_> {
    fn read(&self) -> Result<Option<String>, &'static str> {
        match fs::read_to_string(self.path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err("the ticket file could not be read"),
        }
    }

    fn write(&self, text: &str) -> Result<(), &'static str> {
        write_private(self.path, text.as_bytes())
            .map_err(|_| "the ticket file could not be written")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
struct KeyringTicketBackend;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl KeyringTicketBackend {
    fn entry(&self) -> Result<keyring::Entry, &'static str> {
        keyring::Entry::new(TICKET_KEYRING_SERVICE, TICKET_KEYRING_ACCOUNT)
            .map_err(|_| "the OS keyring could not be opened")
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl TicketBackend for KeyringTicketBackend {
    fn read(&self) -> Result<Option<String>, &'static str> {
        match self.entry()?.get_password() {
            Ok(text) => Ok(Some(text)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err("the OS keyring was unavailable or access was denied"),
        }
    }

    fn write(&self, text: &str) -> Result<(), &'static str> {
        self.entry()?
            .set_password(text)
            .map_err(|_| "the OS keyring rejected the ticket write")
    }
}

fn keyring_backend() -> Option<Box<dyn TicketBackend>> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        Some(Box::new(KeyringTicketBackend))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn parse_tickets(text: &str) -> Vec<TicketEntry> {
    let mut raw = Vec::new();
    let mut expiries = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix(TICKET_EXPIRY_PREFIX) {
            let mut fields = rest.split_whitespace();
            if let (Some(server), Some(user), Some(expiry)) =
                (fields.next(), fields.next(), fields.next())
            {
                if let Ok(expiry) = expiry.parse::<i64>() {
                    expiries.insert((server.to_string(), user.to_string()), expiry);
                }
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some((server, rest)) = line.split_once('=') else {
            continue;
        };
        let Some((user, ticket)) = rest.split_once(':') else {
            continue;
        };
        if server.is_empty() || user.is_empty() || ticket.is_empty() {
            continue;
        }
        raw.push((server.to_string(), user.to_string(), ticket.to_string()));
    }
    raw.into_iter()
        .map(|(server, user, ticket)| {
            let expires = expiries.get(&(server.clone(), user.clone())).copied();
            TicketEntry {
                server,
                user,
                ticket,
                expires,
            }
        })
        .collect()
}

fn render_tickets(entries: &[TicketEntry]) -> String {
    let mut text = String::new();
    for entry in entries {
        if let Some(expires) = entry.expires {
            text.push_str(TICKET_EXPIRY_PREFIX);
            text.push(' ');
            text.push_str(&entry.server);
            text.push(' ');
            text.push_str(&entry.user);
            text.push(' ');
            text.push_str(&expires.to_string());
            text.push('\n');
        }
    }
    for entry in entries {
        text.push_str(&entry.server);
        text.push('=');
        text.push_str(&entry.user);
        text.push(':');
        text.push_str(&entry.ticket);
        text.push('\n');
    }
    text
}

/// Ticket store in the familiar `host:port=user:ticket` line format. The
/// default backend is the 0600 file; keyring mode keeps the same text in one
/// OS keyring item so the format and the wire protocol stay unchanged.
pub struct TicketStore {
    path: PathBuf,
    mode: TicketStoreMode,
    keyring: Option<Box<dyn TicketBackend>>,
    entries: Vec<TicketEntry>,
    /// A fixed, secret-free reason the keyring was not used.
    fallback: Option<&'static str>,
}

impl TicketStore {
    pub fn load_from(path: &Path) -> Self {
        Self::load_mode(path, TicketStoreMode::File)
    }

    /// Load the store for an explicit mode. Keyring mode reads the keyring
    /// first and falls back to the file when the keyring is empty, missing,
    /// unavailable or denied.
    pub fn load_mode(path: &Path, mode: TicketStoreMode) -> Self {
        Self::load_mode_at(path, mode, unix_now(), keyring_backend())
    }

    #[cfg(test)]
    fn load_from_at(path: &Path, now: i64) -> Self {
        Self::load_mode_at(path, TicketStoreMode::File, now, None)
    }

    fn load_mode_at(
        path: &Path,
        mode: TicketStoreMode,
        now: i64,
        keyring: Option<Box<dyn TicketBackend>>,
    ) -> Self {
        let mut fallback = None;
        let keyring = if mode == TicketStoreMode::Keyring {
            match keyring {
                Some(backend) => Some(backend),
                None => {
                    fallback = Some("the OS keyring is not available on this platform");
                    None
                }
            }
        } else {
            None
        };
        let mut store = Self {
            path: path.to_path_buf(),
            mode,
            keyring,
            entries: Vec::new(),
            fallback,
        };
        store.reload(now);
        store
    }

    fn reload(&mut self, now: i64) {
        let mut text = None;
        if let Some(keyring) = &self.keyring {
            match keyring.read() {
                Ok(Some(stored)) if !stored.trim().is_empty() => text = Some(stored),
                // An empty keyring is a normal first run: fall through to the
                // file without treating the keyring as broken.
                Ok(_) => {}
                Err(reason) => {
                    if self.fallback.is_none() {
                        self.fallback = Some(reason);
                    }
                }
            }
        }
        if text.is_none() {
            match (FileTicketBackend { path: &self.path }).read() {
                Ok(Some(stored)) => text = Some(stored),
                Ok(None) => {}
                Err(reason) => {
                    if self.fallback.is_none() && self.mode == TicketStoreMode::Keyring {
                        self.fallback = Some(reason);
                    }
                }
            }
        }
        self.entries = parse_tickets(text.as_deref().unwrap_or(""));
        // Drop anything that outlived its recorded lifetime before the caller
        // can select it. The rewrite also removes the stale ticket text.
        self.remove_expired(now);
    }

    pub fn mode(&self) -> TicketStoreMode {
        self.mode
    }

    /// A fixed, secret-free reason the OS keyring was not used, when the caller
    /// opted into it. It never contains a ticket value or user name.
    pub fn fallback_notice(&self) -> Option<&'static str> {
        self.fallback
    }

    pub fn get(&self, server: &str, user: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|entry| entry.server == server && entry.user == user)
            .map(|entry| entry.ticket.clone())
    }

    /// Ticket metadata for status output. The secret stays in the store.
    pub fn list(&self) -> Vec<TicketInfo> {
        self.entries
            .iter()
            .map(|entry| TicketInfo {
                server: entry.server.clone(),
                user: entry.user.clone(),
                expires: entry.expires,
            })
            .collect()
    }

    pub fn set(&mut self, server: &str, user: &str, ticket: &str) {
        self.set_with_expiry(
            server,
            user,
            ticket,
            Some(unix_now() + TICKET_LIFETIME_SECS),
        );
    }

    fn set_with_expiry(
        &mut self,
        server: &str,
        user: &str,
        ticket: &str,
        expires: Option<i64>,
    ) {
        if let Some(slot) = self
            .entries
            .iter_mut()
            .find(|entry| entry.server == server && entry.user == user)
        {
            slot.ticket = ticket.to_string();
            slot.expires = expires;
        } else {
            self.entries.push(TicketEntry {
                server: server.to_string(),
                user: user.to_string(),
                ticket: ticket.to_string(),
                expires,
            });
        }
        self.save();
    }

    pub fn remove(&mut self, server: &str, user: &str) {
        self.entries
            .retain(|entry| !(entry.server == server && entry.user == user));
        self.save();
    }

    /// Remove tickets whose recorded expiry is at or before `now` and persist
    /// the cleaned store. Returns the number removed.
    fn remove_expired(&mut self, now: i64) -> usize {
        let before = self.entries.len();
        self.entries
            .retain(|entry| entry.expires.map_or(true, |expires| expires > now));
        let removed = before - self.entries.len();
        if removed > 0 {
            self.save();
        }
        removed
    }

    fn save(&mut self) {
        let text = render_tickets(&self.entries);
        let keyring_result = self
            .keyring
            .as_ref()
            .map(|keyring| keyring.write(&text));
        if let Some(result) = keyring_result {
            match result {
                Ok(()) => return,
                Err(reason) => self.fallback = Some(reason),
            }
        }
        // The file is the primary store in file mode and the fallback in
        // keyring mode. A keyring failure must never lose the ticket.
        if let Err(reason) = (FileTicketBackend { path: &self.path }).write(&text) {
            if self.fallback.is_none() {
                self.fallback = Some(reason);
            }
        }
    }
}

fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        // Create the file already private so there is no readable window.
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(data)?;
        // Tighten an existing file that predates this code.
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, data)
    }
}

pub enum TrustPolicy {
    /// Accept and record whatever certificate is presented (`fcc trust`).
    AcceptAny,
    /// Require the pinned fingerprint, or any certificate with `--insecure`.
    Verify { pinned: Option<String>, insecure: bool },
    /// Validate the X.509 chain and host name against the anchors in one PEM
    /// file. This mode is separate from the pin store and never accepts a
    /// certificate that the chain check rejects.
    VerifyCa { ca_file: PathBuf },
}

/// Select the TLS verification policy. A configured CA file always wins over a
/// stored pin and over `--insecure`, so an invalid chain has no pin fallback.
pub fn trust_policy(
    ca_file: Option<&Path>,
    pinned: Option<String>,
    insecure: bool,
) -> TrustPolicy {
    match ca_file {
        Some(path) => TrustPolicy::VerifyCa {
            ca_file: path.to_path_buf(),
        },
        None => TrustPolicy::Verify { pinned, insecure },
    }
}

struct FingerprintVerifier {
    expected: Option<String>,
    accept_any: bool,
}

impl std::fmt::Debug for FingerprintVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FingerprintVerifier")
    }
}

impl ServerCertVerifier for FingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if self.accept_any {
            return Ok(ServerCertVerified::assertion());
        }
        let got = canonical_pin(&fingerprint(end_entity.as_ref())).unwrap_or_default();
        let expected = match &self.expected {
            Some(raw) => Some(canonical_pin(raw).ok_or_else(|| {
                rustls::Error::General(
                    "the stored certificate pin is not a SHA-256 fingerprint; \
                     replace it with `fcc trust -y`"
                        .to_string(),
                )
            })?),
            None => None,
        };
        match expected {
            Some(want) if want == got => Ok(ServerCertVerified::assertion()),
            Some(want) => Err(rustls::Error::General(format!(
                "server certificate fingerprint changed (expected {}, got {}); \
                 remove the old pin with `fcc trust -d` only if this is intentional",
                want, got
            ))),
            None => Err(rustls::Error::General(format!(
                "unknown server certificate {}; run `fcc trust -y` to accept it",
                fingerprint(end_entity.as_ref())
            ))),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        // The fingerprint pins the exact certificate, but the CertificateVerify
        // signature still has to prove possession of its private key; skipping
        // this would let anyone replay a public certificate.
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        use rustls::crypto::ring::default_provider;
        default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Wrap rustls' normal chain/name verifier so a failure names the mode, the
/// host and the anchor file without echoing certificate or key bytes.
struct CaChainVerifier {
    inner: Arc<dyn ServerCertVerifier>,
    host: String,
    anchors: String,
}

impl std::fmt::Debug for CaChainVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CaChainVerifier")
    }
}

impl ServerCertVerifier for CaChainVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.inner
            .verify_server_cert(
                end_entity,
                intermediates,
                server_name,
                ocsp_response,
                now,
            )
            .map_err(|error| {
                rustls::Error::General(format!(
                    "CA chain validation failed for {} against {}: {}",
                    self.host, self.anchors, error
                ))
            })
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Load every certificate in `path` as a trust anchor. An absent, unreadable,
/// malformed or empty file is an error, never an empty trust store that would
/// only fail later with a less specific message.
fn load_ca_roots(path: &Path) -> Result<rustls::RootCertStore, String> {
    let file = fs::File::open(path)
        .map_err(|error| format!("open CA file {}: {error}", path.display()))?;
    let mut reader = std::io::BufReader::new(file);
    let mut roots = rustls::RootCertStore::empty();
    let mut count = 0usize;
    for cert in rustls_pemfile::certs(&mut reader) {
        let cert = cert.map_err(|error| format!("read CA file {}: {error}", path.display()))?;
        roots
            .add(cert)
            .map_err(|error| format!("add CA certificate from {}: {error}", path.display()))?;
        count += 1;
    }
    if count == 0 {
        return Err(format!(
            "CA file {} contains no certificates",
            path.display()
        ));
    }
    Ok(roots)
}

fn ca_chain_verifier(ca_file: &Path, host: &str) -> Result<CaChainVerifier, String> {
    ensure_provider();
    let roots = load_ca_roots(ca_file)?;
    let inner = rustls::client::WebPkiServerVerifier::builder(Arc::new(roots))
        .build()
        .map_err(|error| {
            format!(
                "CA chain validation setup failed for {}: {error}",
                ca_file.display()
            )
        })?;
    Ok(CaChainVerifier {
        inner,
        host: host.to_string(),
        anchors: ca_file.display().to_string(),
    })
}

fn ensure_provider() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

pub enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<ClientConnection, TcpStream>>),
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

pub struct Link {
    pub conn: Conn,
    pub cert: Option<Vec<u8>>,
}

pub fn connect(addr: &ServerAddr, policy: TrustPolicy) -> Result<Link, String> {
    connect_with_proxy(addr, policy, None, None)
}

pub fn connect_with_cancel(
    addr: &ServerAddr,
    policy: TrustPolicy,
    cancel: Option<&CancelToken>,
) -> Result<Link, String> {
    connect_with_proxy(addr, policy, cancel, None)
}

/// Connect directly, or through `proxy` when one is configured. The proxy is
/// only a transport step: `addr` still names the TLS server and supplies the
/// certificate identity.
pub fn connect_with_proxy(
    addr: &ServerAddr,
    policy: TrustPolicy,
    cancel: Option<&CancelToken>,
    proxy: Option<&ProxyConfig>,
) -> Result<Link, String> {
    if let Some(token) = cancel {
        if token.is_cancelled() {
            return Err(cancelled_message());
        }
    }
    if addr.tls {
        connect_tls(addr, policy, cancel, proxy)
    } else {
        let tcp = open_socket(addr, proxy, cancel)?;
        Ok(Link {
            conn: Conn::Plain(tcp),
            cert: None,
        })
    }
}

/// Open the TCP socket and finish any proxy tunnel before the caller starts
/// TLS or protocol traffic. Registering the socket first lets a cancellation
/// interrupt a blocked proxy handshake as well as a later read.
fn open_socket(
    addr: &ServerAddr,
    proxy: Option<&ProxyConfig>,
    cancel: Option<&CancelToken>,
) -> Result<TcpStream, String> {
    let mut tcp = match proxy {
        Some(proxy) => proxy.connect_endpoint()?,
        None => TcpStream::connect((addr.host.as_str(), addr.port))
            .map_err(|e| format!("connect {}:{}: {e}", addr.host, addr.port))?,
    };
    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(Duration::from_secs(120))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(120))).ok();
    if let Some(token) = cancel {
        token.register(&tcp)?;
    }
    if let Some(proxy) = proxy {
        proxy.negotiate(&mut tcp, &addr.host, addr.port, cancel)?;
    }
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(cancelled_message());
    }
    Ok(tcp)
}

fn connect_tls(
    addr: &ServerAddr,
    policy: TrustPolicy,
    cancel: Option<&CancelToken>,
    proxy: Option<&ProxyConfig>,
) -> Result<Link, String> {
    ensure_provider();

    let builder = match policy {
        TrustPolicy::AcceptAny => {
            let verifier = Arc::new(FingerprintVerifier {
                expected: None,
                accept_any: true,
            });
            ClientConfig::builder()
                .dangerous()
                .with_custom_certificate_verifier(verifier)
        }
        TrustPolicy::Verify { pinned, insecure } => {
            let verifier = Arc::new(FingerprintVerifier {
                expected: pinned,
                accept_any: insecure,
            });
            ClientConfig::builder()
                .dangerous()
                .with_custom_certificate_verifier(verifier)
        }
        TrustPolicy::VerifyCa { ca_file } => {
            let verifier = Arc::new(ca_chain_verifier(&ca_file, &addr.host)?);
            ClientConfig::builder()
                .dangerous()
                .with_custom_certificate_verifier(verifier)
        }
    };
    let client_cert = std::env::var_os("FORCECRAFT_TLS_CLIENT_CERT").map(std::path::PathBuf::from);
    let client_key = std::env::var_os("FORCECRAFT_TLS_CLIENT_KEY").map(std::path::PathBuf::from);
    let config = match (client_cert, client_key) {
        (Some(cert_path), Some(key_path)) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = fs::metadata(&key_path) {
                    if meta.permissions().mode() & 0o077 != 0 {
                        eprintln!(
                            "fcc: warning: client private key {} is readable by other users",
                            key_path.display()
                        );
                    }
                }
            }
            let certs = rustls_pemfile::certs(&mut std::io::BufReader::new(
                fs::File::open(&cert_path)
                    .map_err(|e| format!("open {}: {e}", cert_path.display()))?,
            ))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("read client certificate: {e}"))?;
            let key = rustls_pemfile::private_key(&mut std::io::BufReader::new(
                fs::File::open(&key_path)
                    .map_err(|e| format!("open {}: {e}", key_path.display()))?,
            ))
            .map_err(|e| format!("read client key: {e}"))?
            .ok_or_else(|| format!("no private key in {}", key_path.display()))?;
            builder
                .with_client_auth_cert(certs, key)
                .map_err(|e| format!("client certificate: {e}"))?
        }
        (None, None) => builder.with_no_client_auth(),
        _ => {
            return Err(
                "set both FORCECRAFT_TLS_CLIENT_CERT and FORCECRAFT_TLS_CLIENT_KEY".to_string(),
            )
        }
    };

    let name = ServerName::try_from(addr.host.clone())
        .map_err(|_| format!("invalid TLS server name '{}'", addr.host))?;
    let conn = ClientConnection::new(Arc::new(config), name)
        .map_err(|e| format!("TLS setup failed: {e}"))?;

    // The proxy tunnel is established before rustls sees the socket, so the
    // TLS server name and certificate checks stay bound to the configured
    // server address.
    let tcp = open_socket(addr, proxy, cancel)?;

    let mut stream = rustls::StreamOwned::new(conn, tcp);
    // Drive the handshake now so certificate errors name the right step.
    stream
        .flush()
        .map_err(|e| tls_handshake_error(cancel, addr, e))?;
    if let Some(token) = cancel {
        if token.is_cancelled() {
            return Err(cancelled_message());
        }
    }
    let cert = stream
        .conn
        .peer_certificates()
        .and_then(|certs| certs.first().map(|c| c.as_ref().to_vec()));

    Ok(Link {
        conn: Conn::Tls(Box::new(stream)),
        cert,
    })
}

/// Classify a TLS handshake I/O error as cancellation only when the token was
/// cancelled and the error did not come from rustls protocol or certificate
/// validation. Real certificate rejections, TLS alerts and uncancelled socket
/// drops keep their handshake error message.
fn tls_handshake_error(
    cancel: Option<&CancelToken>,
    addr: &ServerAddr,
    error: io::Error,
) -> String {
    let is_tls_error = error.kind() == io::ErrorKind::InvalidData
        || error
            .get_ref()
            .is_some_and(|inner| inner.is::<rustls::Error>());
    if !is_tls_error && cancel.is_some_and(CancelToken::is_cancelled) {
        cancelled_message()
    } else {
        format!("TLS handshake with {}:{} failed: {error}", addr.host, addr.port)
    }
}

/// Send the protocol greeting. The reference server answers it only once the
/// first command is there too, so waiting here would wait for ever.
pub fn send_greeting(
    conn: &mut Conn,
    addr: &ServerAddr,
    host: &str,
) -> Result<(), String> {
    send_greeting_fields(conn, addr, host, false, false)
}

/// Send the protocol greeting and optionally request named fields (`tag`) and
/// form definitions (`specstring`) for this connection.
pub fn send_greeting_fields(
    conn: &mut Conn,
    addr: &ServerAddr,
    host: &str,
    tag: bool,
    specstring: bool,
) -> Result<(), String> {
    let mut hello = Message::new();
    hello
        .put("cmpfile", "")
        .put("altSync", "")
        // A protocol level, not the workspace name: the reference server takes a
        // name for a client from before it knew passwords.
        .put("client", "84")
        .put("api", "99999")
        .put("enableStreams", "")
        .put("enableGraph", "")
        .put("expandAndmaps", "")
        .put("chunking", "")
        // ForceCraft-only capability: ask the server to negotiate a byte
        // offset for interrupted downloads. Reference clients never send it.
        .put("downloadResume", "1")
        // ForceCraft-only capability: the client can answer the `dm-Mfa`
        // login prompt. A client that omits it is refused by an MFA account
        // rather than being logged in without the second factor.
        .put("mfa", "1")
        .put("host", host)
        .put("port", addr.key())
        .put("sndbuf", "0")
        .put("rcvbuf", "0")
        .put("autoTune", "1");
    if tag {
        hello.put("tag", "");
    }
    if specstring {
        hello.put("specstring", "");
    }
    hello.put("func", "protocol");
    conn.write_all(&encode(&hello))
        .map_err(|e| format!("send protocol greeting: {e}"))?;
    conn.flush().ok();
    Ok(())
}

/// Perform the protocol greeting and return the server's capabilities. Only a
/// ForceCraft server answers before it has a command.
pub fn greet(
    conn: &mut Conn,
    addr: &ServerAddr,
    host: &str,
) -> Result<Message, String> {
    send_greeting(conn, addr, host)?;
    let reply = decode(conn)
        .map_err(|e| format!("read protocol greeting: {e}"))?
        .ok_or("server closed the connection during the handshake")?;
    if reply.func() != Some("protocol") {
        return Err(format!(
            "unexpected handshake reply '{}'",
            reply.func().unwrap_or("(none)")
        ));
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_and_ipv6() {
        let a = ServerAddr::parse("ssl:example.com:1666").unwrap();
        assert_eq!((a.host.as_str(), a.port, a.tls), ("example.com", 1666, true));
        assert_eq!(a.key(), "example.com:1666");

        let b = ServerAddr::parse("[::1]:1666").unwrap();
        assert_eq!((b.host.as_str(), b.port, b.tls), ("::1", 1666, false));
        assert_eq!(b.key(), "[::1]:1666");

        let c = ServerAddr::parse("ssl:[2001:db8::1]:1666").unwrap();
        assert!(c.tls);
        assert_eq!(c.host, "2001:db8::1");
        assert_eq!(c.key(), "[2001:db8::1]:1666");

        assert!(ServerAddr::parse("2001:db8::1").is_err());
        assert!(ServerAddr::parse("[::1]1666").is_err());
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "fcc-net-{tag}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn openssl_available() -> bool {
        std::process::Command::new("openssl")
            .arg("version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    /// A throwaway local CA and its leaf certificates, built with the OpenSSL
    /// command-line tool. Tests skip when the tool is absent; no key material is
    /// stored in the repository.
    struct TestCa {
        dir: PathBuf,
    }

    impl Drop for TestCa {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    impl TestCa {
        fn new(tag: &str) -> Option<Self> {
            if !openssl_available() {
                eprintln!("skipping CA test {tag}: openssl is not available on PATH");
                return None;
            }
            let dir = temp_dir(&format!("ca-{tag}"));
            let pki = Self { dir };
            pki.run(&[
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-keyout",
                "ca.key",
                "-out",
                "ca.pem",
                "-days",
                "2",
                "-subj",
                &format!("/CN=ForceCraft client CA {tag}"),
            ])
            .unwrap_or_else(|error| panic!("{tag}: CA setup failed: {error}"));
            Some(pki)
        }

        fn ca_cert(&self) -> PathBuf {
            self.dir.join("ca.pem")
        }

        fn leaf(&self, name: &str, sans: &str) -> CertificateDer<'static> {
            let ext = format!("{name}.ext");
            fs::write(
                self.dir.join(&ext),
                format!(
                    "basicConstraints=CA:FALSE\n\
                     keyUsage=digitalSignature,keyEncipherment\n\
                     extendedKeyUsage=serverAuth\n\
                     subjectAltName={sans}\n"
                ),
            )
            .unwrap();
            self.run(&[
                "req",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-keyout",
                &format!("{name}.key"),
                "-out",
                &format!("{name}.csr"),
                "-subj",
                &format!("/CN={name}"),
            ])
            .unwrap_or_else(|error| panic!("{name}: leaf request failed: {error}"));
            self.run(&[
                "x509",
                "-req",
                "-in",
                &format!("{name}.csr"),
                "-CA",
                "ca.pem",
                "-CAkey",
                "ca.key",
                "-CAcreateserial",
                "-days",
                "2",
                "-out",
                &format!("{name}.pem"),
                "-extfile",
                &ext,
            ])
            .unwrap_or_else(|error| panic!("{name}: leaf signing failed: {error}"));
            read_pem_cert(&self.dir.join(format!("{name}.pem")))
        }

        fn run(&self, args: &[&str]) -> Result<(), String> {
            let output = std::process::Command::new("openssl")
                .args(args)
                .current_dir(&self.dir)
                .output()
                .map_err(|error| format!("run openssl: {error}"))?;
            if output.status.success() {
                Ok(())
            } else {
                Err(format!(
                    "openssl {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                ))
            }
        }
    }

    fn read_pem_cert(path: &Path) -> CertificateDer<'static> {
        let bytes = fs::read(path).expect("read PEM certificate");
        let mut reader = std::io::BufReader::new(bytes.as_slice());
        let cert = rustls_pemfile::certs(&mut reader)
            .next()
            .expect("certificate in PEM file")
            .expect("parse PEM certificate");
        cert
    }

    fn verify_ca(
        verifier: &CaChainVerifier,
        cert: &CertificateDer<'_>,
        name: &str,
    ) -> Result<(), String> {
        let name = ServerName::try_from(name.to_string()).unwrap();
        verifier
            .verify_server_cert(cert, &[], &name, &[], UnixTime::now())
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn verify_pin(expected: Option<String>, cert: &[u8]) -> Result<(), String> {
        let verifier = FingerprintVerifier {
            expected,
            accept_any: false,
        };
        let cert = CertificateDer::from(cert.to_vec());
        let name = ServerName::try_from("example.com").unwrap();
        verifier
            .verify_server_cert(
                &cert,
                &[],
                &name,
                &[],
                UnixTime::since_unix_epoch(Duration::from_secs(1)),
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    #[test]
    fn ticket_store_removes_expired_entries_and_ignores_bad_lines() {
        let dir = temp_dir("tickets");
        let path = dir.join("tickets");
        let now = 1_700_000_000;
        let expired = "00112233445566778899AABBCCDDEEFF";
        let active = "FFEEDDCCBBAA99887766554433221100";
        fs::write(
            &path,
            format!(
                "{TICKET_EXPIRY_PREFIX} localhost:1666 alice {}\n\
                 localhost:1666=alice:{expired}\n\
                 {TICKET_EXPIRY_PREFIX} localhost:1667 bob {}\n\
                 localhost:1667=bob:{active}\n\
                 malformed line without a separator\n\
                 localhost:1668=:missing-user\n\
                 localhost:1669=user:\n\
                 # comment only\n",
                now - 1,
                now + 60
            ),
        )
        .unwrap();

        let store = TicketStore::load_from_at(&path, now);
        assert_eq!(store.get("localhost:1666", "alice"), None);
        assert_eq!(
            store.get("localhost:1667", "bob").as_deref(),
            Some(active)
        );

        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.contains(expired), "expired ticket remained: {saved}");
        assert!(saved.contains(active));
        assert!(!saved.contains("malformed line"));

        let missing = TicketStore::load_from_at(&dir.join("does-not-exist"), now);
        assert_eq!(missing.get("localhost:1666", "alice"), None);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ticket_store_expiry_is_written_and_boundary_is_expired() {
        let dir = temp_dir("ticket-write");
        let path = dir.join("tickets");
        let now = 1_700_000_000;

        let mut store = TicketStore::load_from_at(&path, now);
        store.set_with_expiry("localhost:1666", "alice", "AABB", Some(now + 10));
        assert_eq!(
            store.get("localhost:1666", "alice").as_deref(),
            Some("AABB")
        );

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(TICKET_EXPIRY_PREFIX));
        assert!(text.contains("localhost:1666=alice:AABB"));

        let still_valid = TicketStore::load_from_at(&path, now + 9);
        assert_eq!(
            still_valid.get("localhost:1666", "alice").as_deref(),
            Some("AABB")
        );
        let expired = TicketStore::load_from_at(&path, now + 10);
        assert_eq!(expired.get("localhost:1666", "alice"), None);
        assert!(!fs::read_to_string(&path).unwrap().contains("AABB"));

        let _ = fs::remove_dir_all(dir);
    }

    /// In-memory stand-in for the platform keyring. The real backend is never
    /// exercised by tests, so no desktop session or unlocked keyring is needed.
    #[derive(Clone, Default)]
    struct FakeKeyring {
        text: Arc<Mutex<Option<String>>>,
        fail_read: Arc<AtomicBool>,
        fail_write: Arc<AtomicBool>,
    }

    impl FakeKeyring {
        fn with_text(text: &str) -> Self {
            let keyring = Self::default();
            *keyring.text.lock().unwrap() = Some(text.to_string());
            keyring
        }

        fn backend(&self) -> Box<dyn TicketBackend> {
            Box::new(self.clone())
        }

        fn stored(&self) -> Option<String> {
            self.text.lock().unwrap().clone()
        }
    }

    impl TicketBackend for FakeKeyring {
        fn read(&self) -> Result<Option<String>, &'static str> {
            if self.fail_read.load(Ordering::SeqCst) {
                return Err("the OS keyring was unavailable or access was denied");
            }
            Ok(self.text.lock().unwrap().clone())
        }

        fn write(&self, text: &str) -> Result<(), &'static str> {
            if self.fail_write.load(Ordering::SeqCst) {
                return Err("the OS keyring rejected the ticket write");
            }
            *self.text.lock().unwrap() = Some(text.to_string());
            Ok(())
        }
    }

    #[test]
    fn ticket_store_mode_is_explicit() {
        assert_eq!(TicketStoreMode::default(), TicketStoreMode::File);
        assert_eq!(TicketStoreMode::File.as_str(), "file");
        assert_eq!(TicketStoreMode::Keyring.as_str(), "keyring");

        assert_eq!(
            TicketStoreMode::parse("file").unwrap(),
            TicketStoreMode::File
        );
        assert_eq!(
            TicketStoreMode::parse(" KEYRING ").unwrap(),
            TicketStoreMode::Keyring
        );
        assert_eq!(
            TicketStoreMode::parse("os-keyring").unwrap(),
            TicketStoreMode::Keyring
        );

        let error = TicketStoreMode::parse("vault").unwrap_err();
        assert!(error.contains("file") && error.contains("keyring"), "{error}");
    }

    #[test]
    fn keyring_store_add_get_list_remove_round_trip() {
        let dir = temp_dir("keyring-roundtrip");
        let path = dir.join("tickets");
        let now = 1_700_000_000;
        let keyring = FakeKeyring::default();

        let mut store = TicketStore::load_mode_at(
            &path,
            TicketStoreMode::Keyring,
            now,
            Some(keyring.backend()),
        );
        assert_eq!(store.mode(), TicketStoreMode::Keyring);
        assert!(store.list().is_empty());

        store.set_with_expiry("localhost:1666", "alice", "AABB", Some(now + 60));
        store.set_with_expiry("localhost:1667", "bob", "CCDD", Some(now + 60));

        assert_eq!(
            store.get("localhost:1666", "alice").as_deref(),
            Some("AABB")
        );
        assert_eq!(store.get("localhost:1667", "bob").as_deref(), Some("CCDD"));

        let list = store.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].server, "localhost:1666");
        assert_eq!(list[0].user, "alice");
        assert_eq!(list[0].expires, Some(now + 60));

        let stored = keyring.stored().unwrap();
        assert!(stored.contains("localhost:1666=alice:AABB"));
        assert!(stored.contains("localhost:1667=bob:CCDD"));
        // Keyring mode must not leave a plaintext copy in the file when the
        // keyring write succeeds.
        assert!(!path.exists(), "keyring mode wrote the ticket file");

        store.remove("localhost:1666", "alice");
        assert_eq!(store.get("localhost:1666", "alice"), None);
        assert_eq!(store.list().len(), 1);
        let stored = keyring.stored().unwrap();
        assert!(!stored.contains("AABB"));
        assert!(stored.contains("CCDD"));

        let reloaded = TicketStore::load_mode_at(
            &path,
            TicketStoreMode::Keyring,
            now + 1,
            Some(keyring.backend()),
        );
        assert_eq!(
            reloaded.get("localhost:1667", "bob").as_deref(),
            Some("CCDD")
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn keyring_failure_falls_back_to_file_without_leaking_secrets() {
        let dir = temp_dir("keyring-fallback");
        let path = dir.join("tickets");
        let now = 1_700_000_000;
        fs::write(&path, "localhost:1666=alice:FILE01\n").unwrap();
        let keyring = FakeKeyring::default();
        keyring.fail_read.store(true, Ordering::SeqCst);
        keyring.fail_write.store(true, Ordering::SeqCst);

        let mut store = TicketStore::load_mode_at(
            &path,
            TicketStoreMode::Keyring,
            now,
            Some(keyring.backend()),
        );
        assert_eq!(
            store.get("localhost:1666", "alice").as_deref(),
            Some("FILE01")
        );
        let notice = store.fallback_notice().unwrap();
        assert!(notice.contains("keyring"));
        assert!(!notice.contains("FILE01"));
        assert!(!notice.contains("alice"));
        assert!(!notice.contains("localhost"));

        store.set_with_expiry("localhost:1667", "bob", "SECRET02", Some(now + 60));
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("localhost:1667=bob:SECRET02"));
        assert!(!store.fallback_notice().unwrap().contains("SECRET02"));

        // The fallback copy remains readable on the next command.
        let reloaded = TicketStore::load_mode_at(
            &path,
            TicketStoreMode::Keyring,
            now + 1,
            Some(keyring.backend()),
        );
        assert_eq!(
            reloaded.get("localhost:1667", "bob").as_deref(),
            Some("SECRET02")
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn empty_keyring_uses_the_file_and_migrates_on_write() {
        let dir = temp_dir("keyring-empty");
        let path = dir.join("tickets");
        let now = 1_700_000_000;
        fs::write(&path, "localhost:1666=alice:FILE01\n").unwrap();
        let keyring = FakeKeyring::default();

        let mut store = TicketStore::load_mode_at(
            &path,
            TicketStoreMode::Keyring,
            now,
            Some(keyring.backend()),
        );
        assert_eq!(
            store.get("localhost:1666", "alice").as_deref(),
            Some("FILE01")
        );
        // An empty keyring is a normal first run, not a backend failure.
        assert_eq!(store.fallback_notice(), None);

        store.set_with_expiry("localhost:1667", "bob", "NEW02", Some(now + 60));
        let stored = keyring.stored().unwrap();
        assert!(stored.contains("localhost:1666=alice:FILE01"));
        assert!(stored.contains("localhost:1667=bob:NEW02"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn malformed_keyring_entries_are_ignored() {
        let dir = temp_dir("keyring-malformed");
        let path = dir.join("tickets");
        let now = 1_700_000_000;
        let keyring = FakeKeyring::with_text(
            "not a ticket line\n\
             localhost:1666=:missing-user\n\
             localhost:1667=user:\n\
             # comment only\n\
             localhost:1668=alice:GOOD01\n",
        );

        let store = TicketStore::load_mode_at(
            &path,
            TicketStoreMode::Keyring,
            now,
            Some(keyring.backend()),
        );
        assert_eq!(
            store.get("localhost:1668", "alice").as_deref(),
            Some("GOOD01")
        );
        assert_eq!(store.list().len(), 1);
        assert!(!path.exists());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn keyring_store_drops_expired_entries() {
        let dir = temp_dir("keyring-expiry");
        let path = dir.join("tickets");
        let now = 1_700_000_000;
        let keyring = FakeKeyring::with_text(&format!(
            "{TICKET_EXPIRY_PREFIX} localhost:1666 alice {}\n\
             localhost:1666=alice:OLD01\n\
             {TICKET_EXPIRY_PREFIX} localhost:1667 bob {}\n\
             localhost:1667=bob:ACTIVE02\n",
            now - 1,
            now + 60
        ));

        let store = TicketStore::load_mode_at(
            &path,
            TicketStoreMode::Keyring,
            now,
            Some(keyring.backend()),
        );
        assert_eq!(store.get("localhost:1666", "alice"), None);
        assert_eq!(
            store.get("localhost:1667", "bob").as_deref(),
            Some("ACTIVE02")
        );
        let stored = keyring.stored().unwrap();
        assert!(!stored.contains("OLD01"));
        assert!(stored.contains("ACTIVE02"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn file_mode_never_reads_or_writes_the_keyring() {
        let dir = temp_dir("file-mode");
        let path = dir.join("tickets");
        let now = 1_700_000_000;
        let keyring = FakeKeyring::with_text("localhost:1666=alice:KEY01\n");
        keyring.fail_read.store(true, Ordering::SeqCst);
        keyring.fail_write.store(true, Ordering::SeqCst);

        let mut store = TicketStore::load_mode_at(
            &path,
            TicketStoreMode::File,
            now,
            Some(keyring.backend()),
        );
        assert_eq!(store.mode(), TicketStoreMode::File);
        assert!(store.list().is_empty());
        assert_eq!(store.fallback_notice(), None);

        store.set_with_expiry("localhost:1667", "bob", "FILE02", Some(now + 60));
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved.contains("localhost:1667=bob:FILE02"));
        // The keyring fake was never read or written in file mode.
        assert_eq!(
            keyring.stored().as_deref().map(str::trim),
            Some("localhost:1666=alice:KEY01")
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn trust_pin_add_verify_replace_and_remove_are_explicit() {
        let dir = temp_dir("trust");
        let path = dir.join("trust");
        let key = "localhost:1666";
        let first_cert = [0x11u8; 32];
        let first = fingerprint(&first_cert);
        let second_cert = [0x22u8; 32];
        let second = fingerprint(&second_cert);
        let first_pin = canonical_pin(&first).unwrap();
        let second_pin = canonical_pin(&second).unwrap();

        let mut store = TrustStore::load_from(&path);
        assert_eq!(store.get(key), None);
        store.set(key, &first).unwrap();
        assert_eq!(store.get(key).as_deref(), Some(first_pin.as_str()));

        let loaded = TrustStore::load_from(&path);
        let pinned = loaded.get(key);
        assert_eq!(pinned.as_deref(), Some(first_pin.as_str()));
        assert!(verify_pin(pinned.clone(), &first_cert).is_ok());
        let changed = verify_pin(pinned, &second_cert).unwrap_err();
        assert!(changed.contains("fingerprint changed"), "{changed}");
        assert!(changed.contains(&first_pin), "{changed}");
        assert!(changed.contains(&second_pin), "{changed}");

        let mut store = TrustStore::load_from(&path);
        store.set(key, &second).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&first_pin), "old pin remained: {text}");
        assert!(text.contains(&second_pin));
        let loaded = TrustStore::load_from(&path);
        let pinned = loaded.get(key);
        assert_eq!(pinned.as_deref(), Some(second_pin.as_str()));
        assert!(verify_pin(pinned.clone(), &second_cert).is_ok());
        assert!(verify_pin(pinned, &first_cert).is_err());

        let mut store = TrustStore::load_from(&path);
        assert!(store.remove(key));
        assert!(!store.remove(key));
        assert_eq!(TrustStore::load_from(&path).get(key), None);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn malformed_pins_are_rejected_and_failed_reads_fail_closed() {
        let dir = temp_dir("trust-bad");
        let path = dir.join("trust");
        fs::write(
            &path,
            "# forcecraft trust store v1\n\
             localhost:1666 short-pin\n\
             localhost:1667=not-a-fingerprint\n\
             localhost:1668 **++**:11:22\n",
        )
        .unwrap();

        let store = TrustStore::load_from(&path);
        assert_eq!(store.get("localhost:1666"), None);
        assert_eq!(store.get("localhost:1667"), None);
        assert_eq!(store.get("localhost:1668"), None);
        let error = verify_pin(store.get("localhost:1666"), &[0x11u8; 32]).unwrap_err();
        assert!(error.contains("unknown server certificate"), "{error}");

        let original = fs::read_to_string(&path).unwrap();
        let mut store = TrustStore::load_from(&path);
        let error = store.set("localhost:1666", "not-a-pin").unwrap_err();
        assert!(!error.contains("not-a-pin"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(store.get("localhost:1666"), None);

        // A failed read (here: a directory instead of a file) behaves like an
        // empty trust store, so the verifier rejects instead of accepting.
        let unreadable = dir.join("as-directory");
        fs::create_dir_all(&unreadable).unwrap();
        let store = TrustStore::load_from(&unreadable);
        let error = verify_pin(store.get("localhost:1666"), &[0x11u8; 32]).unwrap_err();
        assert!(error.contains("unknown server certificate"), "{error}");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn trust_errors_do_not_echo_certificate_or_private_key_material() {
        let cert = b"-----BEGIN CERTIFICATE-----\n\
                     CERT-BODY-MATERIAL\n\
                     -----END CERTIFICATE-----\n\
                     -----BEGIN PRIVATE KEY-----\n\
                     PRIVATE-KEY-MATERIAL\n\
                     -----END PRIVATE KEY-----\n";
        let unknown = verify_pin(None, cert).unwrap_err();
        assert!(unknown.contains("unknown server certificate"), "{unknown}");
        for secret in ["CERT-BODY-MATERIAL", "PRIVATE-KEY-MATERIAL", "BEGIN"] {
            assert!(!unknown.contains(secret), "error leaked {secret}: {unknown}");
        }

        let expected = Some(canonical_pin(&fingerprint(&[0x11u8; 32])).unwrap());
        let changed = verify_pin(expected, cert).unwrap_err();
        for secret in ["CERT-BODY-MATERIAL", "PRIVATE-KEY-MATERIAL", "BEGIN"] {
            assert!(!changed.contains(secret), "error leaked {secret}: {changed}");
        }
    }

    #[test]
    fn ca_chain_mode_accepts_a_valid_leaf() {
        let Some(pki) = TestCa::new("valid") else {
            return;
        };
        let leaf = pki.leaf("localhost", "DNS:localhost");
        let verifier = ca_chain_verifier(&pki.ca_cert(), "localhost").unwrap();
        verify_ca(&verifier, &leaf, "localhost").expect("a leaf signed by the configured CA");
    }

    #[test]
    fn ca_chain_mode_rejects_a_leaf_from_another_ca() {
        let Some(trusted) = TestCa::new("trusted") else {
            return;
        };
        let Some(other) = TestCa::new("other") else {
            return;
        };
        let leaf = other.leaf("localhost", "DNS:localhost");
        let verifier = ca_chain_verifier(&trusted.ca_cert(), "localhost").unwrap();
        let error = verify_ca(&verifier, &leaf, "localhost").unwrap_err();
        assert!(
            error.contains("CA chain validation failed"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn ca_chain_mode_rejects_a_name_mismatch() {
        let Some(pki) = TestCa::new("hostname") else {
            return;
        };
        let leaf = pki.leaf("localhost", "DNS:localhost");
        let verifier = ca_chain_verifier(&pki.ca_cert(), "other.example").unwrap();
        let error = verify_ca(&verifier, &leaf, "other.example").unwrap_err();
        assert!(
            error.contains("CA chain validation failed"),
            "unexpected error: {error}"
        );
        assert!(
            error.contains("other.example"),
            "failure must name the validated host: {error}"
        );
    }

    #[test]
    fn ca_mode_wins_over_a_pin_and_never_falls_back_to_it() {
        let Some(trusted) = TestCa::new("pin-trusted") else {
            return;
        };
        let Some(other) = TestCa::new("pin-other") else {
            return;
        };
        let leaf = other.leaf("localhost", "DNS:localhost");
        let pinned = fingerprint(leaf.as_ref());

        // The CA file is present, so policy selection must ignore both the pin
        // and the insecure override.
        match trust_policy(Some(&trusted.ca_cert()), Some(pinned.clone()), true) {
            TrustPolicy::VerifyCa { ca_file } => assert_eq!(ca_file, trusted.ca_cert()),
            _ => panic!("a configured CA file must select CA-chain validation"),
        }

        // Even though the leaf fingerprint is the stored pin, the wrong anchor
        // rejects it; chain mode has no pin acceptance path.
        let verifier = ca_chain_verifier(&trusted.ca_cert(), "localhost").unwrap();
        let error = verify_ca(&verifier, &leaf, "localhost").unwrap_err();
        assert!(
            error.contains("CA chain validation failed"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn ca_chain_mode_fails_closed_without_a_usable_anchor_file() {
        let Some(pki) = TestCa::new("missing-anchor") else {
            return;
        };
        let missing = pki.dir.join("does-not-exist.pem");
        let error = ca_chain_verifier(&missing, "localhost").unwrap_err();
        assert!(error.contains("open CA file"), "{error}");

        // A private key is not a certificate: it must not be read as an empty
        // trust store, and the error must not echo PEM/key material.
        let key = pki.dir.join("ca.key");
        let error = ca_chain_verifier(&key, "localhost").unwrap_err();
        assert!(error.contains("contains no certificates"), "{error}");
        for secret in ["PRIVATE KEY", "BEGIN"] {
            assert!(!error.contains(secret), "error leaked {secret}: {error}");
        }
    }

    #[test]
    fn proxy_addresses_parse_explicit_schemes_and_bare_http() {
        let http = ProxyConfig::parse("http://proxy.example:8080").unwrap();
        assert_eq!(http.kind, ProxyKind::HttpConnect);
        assert_eq!((http.host.as_str(), http.port), ("proxy.example", 8080));

        let socks = ProxyConfig::parse("SOCKS5://[::1]:1080").unwrap();
        assert_eq!(socks.kind, ProxyKind::Socks5);
        assert_eq!((socks.host.as_str(), socks.port), ("::1", 1080));

        let bare = ProxyConfig::parse("proxy.example:3128").unwrap();
        assert_eq!(bare.kind, ProxyKind::HttpConnect);
        assert_eq!(bare.port, 3128);

        assert_eq!(ProxyConfig::parse_optional("none").unwrap(), None);
        assert_eq!(ProxyConfig::parse_optional(" OFF ").unwrap(), None);
        assert_eq!(
            ProxyConfig::parse_optional("http://proxy.example:1")
                .unwrap()
                .unwrap()
                .port,
            1
        );

        for bad in [
            "https://proxy.example:8080",
            "proxy.example",
            "proxy.example:0",
            "proxy.example:not-a-port",
            "[::1]8080",
        ] {
            assert!(ProxyConfig::parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    /// Relay bytes in both directions until both sides close.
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

    fn accepting(listener: &std::net::TcpListener) -> u16 {
        listener.local_addr().unwrap().port()
    }

    #[test]
    fn http_connect_proxy_tunnels_a_plain_connection() {
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let target_port = accepting(&target);
        let target_thread = std::thread::spawn(move || {
            let (mut stream, _) = target.accept().unwrap();
            let mut request = [0u8; 5];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"hello");
            stream.write_all(b"world").unwrap();
            stream.flush().unwrap();
        });

        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let head = read_http_response_head(&mut stream).unwrap();
            let text = String::from_utf8_lossy(&head);
            let expected = format!("CONNECT 127.0.0.1:{target_port} HTTP/1.1");
            assert_eq!(text.lines().next(), Some(expected.as_str()));
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();
            let server = TcpStream::connect(("127.0.0.1", target_port)).unwrap();
            relay(stream, server);
        });

        let addr = ServerAddr::parse(&format!("127.0.0.1:{target_port}")).unwrap();
        let proxy = ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let mut link = connect_with_proxy(&addr, TrustPolicy::AcceptAny, None, Some(&proxy))
            .expect("HTTP CONNECT tunnel opens");
        link.conn.write_all(b"hello").unwrap();
        link.conn.flush().unwrap();
        let mut reply = [0u8; 5];
        link.conn.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"world");
        drop(link);

        target_thread.join().unwrap();
        proxy_thread.join().unwrap();
    }

    #[test]
    fn socks5_proxy_tunnels_a_plain_connection() {
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let target_port = accepting(&target);
        let target_thread = std::thread::spawn(move || {
            let (mut stream, _) = target.accept().unwrap();
            stream.write_all(b"ready").unwrap();
            stream.flush().unwrap();
        });

        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            assert_eq!(greeting, [0x05, 0x01, 0x00]);
            stream.write_all(&[0x05, 0x00]).unwrap();

            let mut request = [0u8; 4];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(request, [0x05, 0x01, 0x00, 0x01]);
            let mut address = [0u8; 6];
            stream.read_exact(&mut address).unwrap();
            assert_eq!(&address[..4], &[127, 0, 0, 1]);
            assert_eq!(u16::from_be_bytes([address[4], address[5]]), target_port);
            stream
                .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                .unwrap();

            let server = TcpStream::connect(("127.0.0.1", target_port)).unwrap();
            relay(stream, server);
        });

        let addr = ServerAddr::parse(&format!("127.0.0.1:{target_port}")).unwrap();
        let proxy = ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let mut link = connect_with_proxy(&addr, TrustPolicy::AcceptAny, None, Some(&proxy))
            .expect("SOCKS5 tunnel opens");
        let mut reply = [0u8; 5];
        link.conn.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"ready");
        drop(link);

        target_thread.join().unwrap();
        proxy_thread.join().unwrap();
    }

    #[test]
    fn http_proxy_rejection_fails_closed() {
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let _ = read_http_response_head(&mut stream).unwrap();
            stream
                .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .unwrap();
        });

        let addr = ServerAddr::parse("127.0.0.1:1").unwrap();
        let proxy = ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let error = connect_with_proxy(&addr, TrustPolicy::AcceptAny, None, Some(&proxy))
            .err()
            .expect("a rejected tunnel is an error");
        assert!(error.contains("HTTP CONNECT"), "{error}");
        assert!(error.contains("407"), "{error}");
        proxy_thread.join().unwrap();
    }

    #[test]
    fn socks5_rejection_fails_closed() {
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            stream.write_all(&[0x05, 0x00]).unwrap();
            let mut request = [0u8; 4];
            stream.read_exact(&mut request).unwrap();
            let mut address = [0u8; 6];
            stream.read_exact(&mut address).unwrap();
            stream
                .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .unwrap();
        });

        let addr = ServerAddr::parse("127.0.0.1:1666").unwrap();
        let proxy = ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let error = connect_with_proxy(&addr, TrustPolicy::AcceptAny, None, Some(&proxy))
            .err()
            .expect("a rejected tunnel is an error");
        assert!(error.contains("SOCKS5"), "{error}");
        assert!(error.contains("rejected"), "{error}");
        proxy_thread.join().unwrap();
    }

    #[test]
    fn http_connect_cancel_interrupts_stalled_handshake_without_direct_retry() {
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let target_port = accepting(&target);

        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let (received_tx, received_rx) = std::sync::mpsc::channel();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let _ = read_http_response_head(&mut stream).unwrap();
            received_tx.send(()).unwrap();
            // Stall until the client shuts down the socket on cancellation.
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert!(read.is_err() || read.unwrap() == 0);
        });

        let token = CancelToken::new();
        let worker_token = token.clone();
        let worker = std::thread::spawn(move || {
            let addr = ServerAddr::parse(&format!("127.0.0.1:{target_port}")).unwrap();
            let proxy = ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".to_string(),
                port: proxy_port,
            };
            connect_with_proxy(&addr, TrustPolicy::AcceptAny, Some(&worker_token), Some(&proxy))
        });

        received_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("HTTP CONNECT request reached proxy");
        token.cancel();

        let error = worker
            .join()
            .unwrap()
            .err()
            .expect("cancelled HTTP CONNECT must fail");
        assert_eq!(error, CANCELLED);
        assert_eq!(
            target.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "cancelled proxy handshake must not fall back to direct connect"
        );
        proxy_thread.join().unwrap();
    }

    #[test]
    fn socks5_cancel_interrupts_stalled_greeting_and_connect_reply() {
        // Case 1: stalled waiting for SOCKS5 greeting reply.
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let target_port = accepting(&target);

        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let (received_tx, received_rx) = std::sync::mpsc::channel();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            assert_eq!(greeting, [0x05, 0x01, 0x00]);
            received_tx.send(()).unwrap();
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert!(read.is_err() || read.unwrap() == 0);
        });

        let token = CancelToken::new();
        let worker_token = token.clone();
        let worker = std::thread::spawn(move || {
            let addr = ServerAddr::parse(&format!("127.0.0.1:{target_port}")).unwrap();
            let proxy = ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "127.0.0.1".to_string(),
                port: proxy_port,
            };
            connect_with_proxy(&addr, TrustPolicy::AcceptAny, Some(&worker_token), Some(&proxy))
        });

        received_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("SOCKS5 greeting reached proxy");
        token.cancel();

        let error = worker
            .join()
            .unwrap()
            .err()
            .expect("cancelled SOCKS5 greeting must fail");
        assert_eq!(error, CANCELLED);
        assert_eq!(
            target.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        proxy_thread.join().unwrap();

        // Case 2: stalled waiting for SOCKS5 connect reply.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let (received_tx, received_rx) = std::sync::mpsc::channel();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            stream.write_all(&[0x05, 0x00]).unwrap();
            let mut req = [0u8; 10];
            stream.read_exact(&mut req).unwrap();
            received_tx.send(()).unwrap();
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert!(read.is_err() || read.unwrap() == 0);
        });

        let token = CancelToken::new();
        let worker_token = token.clone();
        let worker = std::thread::spawn(move || {
            let addr = ServerAddr::parse(&format!("127.0.0.1:{target_port}")).unwrap();
            let proxy = ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "127.0.0.1".to_string(),
                port: proxy_port,
            };
            connect_with_proxy(&addr, TrustPolicy::AcceptAny, Some(&worker_token), Some(&proxy))
        });

        received_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("SOCKS5 connect request reached proxy");
        token.cancel();

        let error = worker
            .join()
            .unwrap()
            .err()
            .expect("cancelled SOCKS5 connect reply must fail");
        assert_eq!(error, CANCELLED);
        assert_eq!(
            target.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        proxy_thread.join().unwrap();
    }

    #[test]
    fn proxy_rejections_and_uncancelled_eof_stay_transport_errors_with_cancel_token() {
        // Real SOCKS5 auth rejection with an uncancelled token stays a transport error.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            stream.write_all(&[0x05, 0xff]).unwrap();
        });
        let addr = ServerAddr::parse("127.0.0.1:1666").unwrap();
        let proxy_cfg = ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let token = CancelToken::new();
        let error = connect_with_proxy(&addr, TrustPolicy::AcceptAny, Some(&token), Some(&proxy_cfg))
            .err()
            .expect("SOCKS5 auth rejection must fail");
        assert_ne!(error, CANCELLED);
        assert!(error.contains("authentication method"), "{error}");
        proxy_thread.join().unwrap();

        // Proxy closing before sending HTTP status without cancel stays a transport error.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let _ = read_http_response_head(&mut stream);
        });
        let proxy_cfg = ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let token = CancelToken::new();
        let error = connect_with_proxy(&addr, TrustPolicy::AcceptAny, Some(&token), Some(&proxy_cfg))
            .err()
            .expect("unexpected EOF during HTTP CONNECT must fail");
        assert_ne!(error, CANCELLED);
        assert!(error.contains("HTTP CONNECT"), "{error}");
        proxy_thread.join().unwrap();
    }

    #[test]
    fn session_opener_classifies_cancelled_proxy_negotiation_and_preserves_rejection() {
        use crate::session::{CancelReport, Config, RunFailure, Session};
        use crate::ui::Ui;

        struct SilentUi;
        impl Ui for SilentUi {
            fn line(&mut self, _: &str, _: bool) {}
            fn text(&mut self, _: &[u8]) {}
            fn error_text(&mut self, _: &[u8]) {}
            fn debug(&mut self, _: &str) {}
            fn password(&mut self, _: &str) -> Result<String, String> {
                Err("unexpected password prompt".into())
            }
        }

        let make_cfg = |port: u16| Config {
            addr: ServerAddr::parse(&format!("127.0.0.1:{port}")).unwrap(),
            user: "alice".into(),
            client: "ws".into(),
            cwd: String::new(),
            host: "host".into(),
            insecure: false,
            ca_file: None,
            password: None,
            input_spec: None,
            verbose: false,
            tickets: PathBuf::from("/nonexistent/forcecraft-net-test-tickets"),
            ticket_store: TicketStoreMode::File,
            trust: PathBuf::from("/nonexistent/forcecraft-net-test-trust"),
            print_output: None,
            print_range: None,
            ignore_rules: crate::utils::IgnoreRules::empty(""),
            charset: crate::charset::Charset::default(),
        };

        // Stalled SOCKS5 handshake cancelled via public Session opener -> Cancelled.
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let target_port = accepting(&target);

        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let (tx, rx) = std::sync::mpsc::channel();
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            tx.send(()).unwrap();
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert!(read.is_err() || read.unwrap() == 0);
        });

        let token = CancelToken::new();
        let worker_token = token.clone();
        let cfg = make_cfg(target_port);
        let worker = std::thread::spawn(move || {
            let proxy_cfg = ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "127.0.0.1".into(),
                port: proxy_port,
            };
            let mut ui = SilentUi;
            Session::open_with_proxy_and_cancel_report(
                &cfg,
                &mut ui,
                Some(worker_token),
                Some(&proxy_cfg),
            )
            .err()
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        token.cancel();
        match worker.join().unwrap().expect("must fail") {
            RunFailure::Cancelled(report) => assert_eq!(report, CancelReport::default()),
            RunFailure::Transport(msg) => panic!("expected Cancelled, got Transport({msg})"),
        }
        assert_eq!(
            target.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        proxy_thread.join().unwrap();

        // Real SOCKS5 rejection via public Session opener -> Transport.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            let mut greeting = [0u8; 3];
            stream.read_exact(&mut greeting).unwrap();
            stream.write_all(&[0x05, 0x00]).unwrap();
            let mut req = [0u8; 10];
            stream.read_exact(&mut req).unwrap();
            stream
                .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .unwrap();
        });
        let cfg = make_cfg(target_port);
        let proxy_cfg = ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "127.0.0.1".into(),
            port: proxy_port,
        };
        let mut ui = SilentUi;
        match Session::open_with_proxy_and_cancel_report(
            &cfg,
            &mut ui,
            Some(CancelToken::new()),
            Some(&proxy_cfg),
        )
        .err()
        .expect("must fail")
        {
            RunFailure::Transport(msg) => assert!(msg.contains("rejected"), "{msg}"),
            RunFailure::Cancelled(report) => {
                panic!("real rejection must not be Cancelled: {report:?}")
            }
        }
        assert_eq!(
            target.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        proxy_thread.join().unwrap();
    }

    #[test]
    fn tls_handshake_error_classifies_cancel_without_hiding_tls_rejections() {
        let addr = ServerAddr::parse("ssl:127.0.0.1:1666").unwrap();
        let cancelled = CancelToken::new();
        cancelled.cancel();
        let active = CancelToken::new();

        for kind in [
            io::ErrorKind::UnexpectedEof,
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::ConnectionReset,
            io::ErrorKind::ConnectionAborted,
        ] {
            let msg = tls_handshake_error(Some(&cancelled), &addr, io::Error::from(kind));
            assert_eq!(msg, CANCELLED, "cancelled {kind:?} must classify as cancel");
            let uncancelled = tls_handshake_error(Some(&active), &addr, io::Error::from(kind));
            assert_ne!(uncancelled, CANCELLED);
            assert!(uncancelled.contains("TLS handshake"), "{uncancelled}");
            let no_token = tls_handshake_error(None, &addr, io::Error::from(kind));
            assert_ne!(no_token, CANCELLED);
            assert!(no_token.contains("TLS handshake"), "{no_token}");
        }

        // Certificate and protocol errors must stay TLS handshake errors even
        // if a cancel token happens to be set.
        let cert_err = io::Error::new(
            io::ErrorKind::InvalidData,
            rustls::Error::General("unknown server certificate AA:BB".into()),
        );
        let msg = tls_handshake_error(Some(&cancelled), &addr, cert_err);
        assert_ne!(msg, CANCELLED);
        assert!(msg.contains("unknown server certificate"), "{msg}");

        let ca_err = io::Error::new(
            io::ErrorKind::Other,
            rustls::Error::General("CA chain validation failed".into()),
        );
        let msg = tls_handshake_error(Some(&cancelled), &addr, ca_err);
        assert_ne!(msg, CANCELLED);
        assert!(msg.contains("CA chain validation failed"), "{msg}");

        let invalid_data = io::Error::new(io::ErrorKind::InvalidData, "malformed TLS record");
        let msg = tls_handshake_error(Some(&cancelled), &addr, invalid_data);
        assert_ne!(msg, CANCELLED);
        assert!(msg.contains("malformed TLS record"), "{msg}");
    }

    #[test]
    fn http_connect_cancel_interrupts_stalled_tls_handshake_without_direct_retry() {
        use crate::session::{CancelReport, Config, RunFailure, Session};
        use crate::ui::Ui;

        struct SilentUi;
        impl Ui for SilentUi {
            fn line(&mut self, _: &str, _: bool) {}
            fn text(&mut self, _: &[u8]) {}
            fn error_text(&mut self, _: &[u8]) {}
            fn debug(&mut self, _: &str) {}
            fn password(&mut self, _: &str) -> Result<String, String> {
                Err("unexpected password prompt".into())
            }
        }

        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let target_port = accepting(&target);

        let spawn_stalled_tls_proxy = || {
            let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let proxy_port = accepting(&proxy);
            let (started_tx, started_rx) = std::sync::mpsc::channel();
            let thread = std::thread::spawn(move || {
                let (mut stream, _) = proxy.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
                let head = read_http_response_head(&mut stream).unwrap();
                let text = String::from_utf8_lossy(&head);
                let expected = format!("CONNECT 127.0.0.1:{target_port} HTTP/1.1");
                assert_eq!(text.lines().next(), Some(expected.as_str()));
                stream
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .unwrap();
                stream.flush().unwrap();
                // Wait for the TLS ClientHello record header (0x16), then stall
                // until cancellation shuts down the socket.
                let mut record = [0u8; 1];
                stream.read_exact(&mut record).unwrap();
                assert_eq!(record[0], 0x16, "expected TLS handshake record");
                started_tx.send(()).unwrap();
                let mut buf = [0u8; 64];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
            });
            (proxy_port, started_rx, thread)
        };

        // Direct `connect_with_proxy` check.
        let (proxy_port, started_rx, proxy_thread) = spawn_stalled_tls_proxy();
        let token = CancelToken::new();
        let worker_token = token.clone();
        let worker = std::thread::spawn(move || {
            let addr = ServerAddr::parse(&format!("ssl:127.0.0.1:{target_port}")).unwrap();
            let proxy = ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".to_string(),
                port: proxy_port,
            };
            connect_with_proxy(
                &addr,
                TrustPolicy::Verify {
                    pinned: None,
                    insecure: false,
                },
                Some(&worker_token),
                Some(&proxy),
            )
        });
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("TLS ClientHello reached proxy after CONNECT");
        token.cancel();
        let error = worker
            .join()
            .unwrap()
            .err()
            .expect("cancelled TLS handshake must fail");
        assert_eq!(error, CANCELLED);
        assert_eq!(
            target.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "cancelled TLS handshake must not fall back to direct connect"
        );
        proxy_thread.join().unwrap();

        // Public `Session::open_with_proxy_and_cancel_report` check.
        let (proxy_port, started_rx, proxy_thread) = spawn_stalled_tls_proxy();
        let token = CancelToken::new();
        let worker_token = token.clone();
        let worker = std::thread::spawn(move || {
            let cfg = Config {
                addr: ServerAddr::parse(&format!("ssl:127.0.0.1:{target_port}")).unwrap(),
                user: "alice".into(),
                client: "ws".into(),
                cwd: String::new(),
                host: "host".into(),
                insecure: false,
                ca_file: None,
                password: None,
                input_spec: None,
                verbose: false,
                tickets: PathBuf::from("/nonexistent/forcecraft-net-test-tickets"),
                ticket_store: TicketStoreMode::File,
                trust: PathBuf::from("/nonexistent/forcecraft-net-test-trust"),
                print_output: None,
                print_range: None,
                ignore_rules: crate::utils::IgnoreRules::empty(""),
                charset: crate::charset::Charset::default(),
            };
            let proxy = ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".to_string(),
                port: proxy_port,
            };
            let mut ui = SilentUi;
            Session::open_with_proxy_and_cancel_report(
                &cfg,
                &mut ui,
                Some(worker_token),
                Some(&proxy),
            )
            .err()
        });
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("TLS ClientHello reached proxy after CONNECT");
        token.cancel();
        match worker.join().unwrap().expect("must fail") {
            RunFailure::Cancelled(report) => assert_eq!(report, CancelReport::default()),
            RunFailure::Transport(msg) => panic!("expected Cancelled, got Transport({msg})"),
        }
        assert_eq!(
            target.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "cancelled TLS session open must not fall back to direct connect"
        );
        proxy_thread.join().unwrap();
    }

    #[test]
    fn http_connect_preserves_tls_eof_alert_and_certificate_rejections() {
        use crate::session::{Config, RunFailure, Session};
        use crate::ui::Ui;

        struct SilentUi;
        impl Ui for SilentUi {
            fn line(&mut self, _: &str, _: bool) {}
            fn text(&mut self, _: &[u8]) {}
            fn error_text(&mut self, _: &[u8]) {}
            fn debug(&mut self, _: &str) {}
            fn password(&mut self, _: &str) -> Result<String, String> {
                Err("unexpected password prompt".into())
            }
        }

        let make_tls_cfg = |port: u16, ca_file: Option<PathBuf>| Config {
            addr: ServerAddr::parse(&format!("ssl:127.0.0.1:{port}")).unwrap(),
            user: "alice".into(),
            client: "ws".into(),
            cwd: String::new(),
            host: "host".into(),
            insecure: false,
            ca_file,
            password: None,
            input_spec: None,
            verbose: false,
            tickets: PathBuf::from("/nonexistent/forcecraft-net-test-tickets"),
            ticket_store: TicketStoreMode::File,
            trust: PathBuf::from("/nonexistent/forcecraft-net-test-trust"),
            print_output: None,
            print_range: None,
            ignore_rules: crate::utils::IgnoreRules::empty(""),
            charset: crate::charset::Charset::default(),
        };

        // 1. Uncancelled EOF during TLS handshake after CONNECT stays a Transport error.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let _ = read_http_response_head(&mut stream).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();
            stream.flush().unwrap();
            let mut byte = [0u8; 1];
            let _ = stream.read_exact(&mut byte);
        });
        let cfg = make_tls_cfg(1, None);
        let proxy_cfg = ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".into(),
            port: proxy_port,
        };
        let mut ui = SilentUi;
        match Session::open_with_proxy_and_cancel_report(
            &cfg,
            &mut ui,
            Some(CancelToken::new()),
            Some(&proxy_cfg),
        )
        .err()
        .expect("uncancelled TLS EOF must fail")
        {
            RunFailure::Transport(msg) => {
                assert_ne!(msg, CANCELLED);
                assert!(msg.contains("TLS handshake"), "{msg}");
            }
            RunFailure::Cancelled(report) => {
                panic!("uncancelled TLS EOF must not be Cancelled: {report:?}")
            }
        }
        proxy_thread.join().unwrap();

        // 2. TLS fatal handshake_failure alert after CONNECT stays a Transport error.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = accepting(&proxy);
        let proxy_thread = std::thread::spawn(move || {
            let (mut stream, _) = proxy.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let _ = read_http_response_head(&mut stream).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();
            let mut byte = [0u8; 1];
            let _ = stream.read_exact(&mut byte);
            // TLS 1.2 fatal alert: handshake_failure (40 = 0x28).
            let _ = stream.write_all(&[0x15, 0x03, 0x03, 0x00, 0x02, 0x02, 0x28]);
            let _ = stream.flush();
        });
        let proxy_cfg = ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host: "127.0.0.1".into(),
            port: proxy_port,
        };
        let mut ui = SilentUi;
        match Session::open_with_proxy_and_cancel_report(
            &cfg,
            &mut ui,
            Some(CancelToken::new()),
            Some(&proxy_cfg),
        )
        .err()
        .expect("TLS alert must fail")
        {
            RunFailure::Transport(msg) => {
                assert_ne!(msg, CANCELLED);
                assert!(msg.contains("TLS handshake"), "{msg}");
            }
            RunFailure::Cancelled(report) => {
                panic!("TLS alert must not be Cancelled: {report:?}")
            }
        }
        proxy_thread.join().unwrap();

        // 3. Real TLS server certificate rejections (unknown pin + wrong CA)
        // through an HTTP CONNECT proxy stay Transport errors with the
        // certificate verification failure intact.
        let Some(pki) = TestCa::new("proxy-tls-server") else {
            return;
        };
        let Some(other_ca) = TestCa::new("proxy-tls-other-ca") else {
            return;
        };
        let leaf = pki.leaf("loopback", "IP:127.0.0.1");
        let key_bytes = fs::read(pki.dir.join("loopback.key")).unwrap();
        let key = rustls_pemfile::private_key(&mut std::io::BufReader::new(key_bytes.as_slice()))
            .unwrap()
            .unwrap();
        ensure_provider();
        let server_cfg = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![leaf], key)
                .unwrap(),
        );

        let run_tls_proxy_attempt = |ca_file: Option<PathBuf>| -> RunFailure {
            let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let target_port = accepting(&target);
            let scfg = Arc::clone(&server_cfg);
            let target_thread = std::thread::spawn(move || {
                let (mut stream, _) = target.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
                let mut conn = rustls::ServerConnection::new(scfg).unwrap();
                let _ = conn.complete_io(&mut stream);
            });

            let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let proxy_port = accepting(&proxy);
            let proxy_thread = std::thread::spawn(move || {
                let (mut stream, _) = proxy.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
                let _ = read_http_response_head(&mut stream).unwrap();
                stream
                    .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .unwrap();
                let server = TcpStream::connect(("127.0.0.1", target_port)).unwrap();
                server.set_read_timeout(Some(Duration::from_secs(5))).ok();
                server.set_write_timeout(Some(Duration::from_secs(5))).ok();
                relay(stream, server);
            });

            let cfg = make_tls_cfg(target_port, ca_file);
            let proxy_cfg = ProxyConfig {
                kind: ProxyKind::HttpConnect,
                host: "127.0.0.1".into(),
                port: proxy_port,
            };
            let mut ui = SilentUi;
            let failure = Session::open_with_proxy_and_cancel_report(
                &cfg,
                &mut ui,
                Some(CancelToken::new()),
                Some(&proxy_cfg),
            )
            .err()
            .expect("untrusted certificate must be rejected");
            target_thread.join().unwrap();
            proxy_thread.join().unwrap();
            failure
        };

        match run_tls_proxy_attempt(None) {
            RunFailure::Transport(msg) => {
                assert!(msg.contains("unknown server certificate"), "{msg}");
            }
            RunFailure::Cancelled(report) => {
                panic!("unknown cert must not be Cancelled: {report:?}")
            }
        }
        match run_tls_proxy_attempt(Some(other_ca.ca_cert())) {
            RunFailure::Transport(msg) => {
                assert!(msg.contains("CA chain validation failed"), "{msg}");
            }
            RunFailure::Cancelled(report) => {
                panic!("CA chain rejection must not be Cancelled: {report:?}")
            }
        }
    }
}

pub fn hostname() -> String {
    if let Ok(h) = std::env::var("HOSTNAME") {
        if !h.is_empty() {
            return h;
        }
    }
    if let Ok(h) = fs::read_to_string("/proc/sys/kernel/hostname") {
        let h = h.trim();
        if !h.is_empty() {
            return h.to_string();
        }
    }
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".to_string())
}
