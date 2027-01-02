//! One protocol session: command framing, prompts, file transfer, and spec
//! exchange. A session is opened per command, matching the server's model.

use crate::charset::Charset;
use crate::linediff::diff_text;
use crate::merge::{Decision, Merge};
use crate::net::{self, CancelToken, Conn, ProxyConfig, ServerAddr, TicketStore, TrustStore};
use crate::output::{self, Format, OutputOptions, Record};
use crate::protocol::{decode, encode, Message};
use crate::ui::Ui;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Once, OnceLock};

static DOWNLOAD_SEQ: AtomicU64 = AtomicU64::new(0);

const DEFAULT_MAX_DIFF_BYTES: usize = 256 * 1024 * 1024;

/// Parse a configured diff ceiling. An absent or malformed value keeps the
/// default; `0` is the documented opt-out and becomes the largest possible
/// ceiling so the rest of the code has one comparison to make.
fn parse_diff_limit(value: Option<&str>) -> usize {
    match value.and_then(|value| value.parse::<usize>().ok()) {
        Some(0) => usize::MAX,
        Some(value) => value,
        None => DEFAULT_MAX_DIFF_BYTES,
    }
}

/// In-memory diff ceiling. `FORCECRAFT_MAX_DIFF_BYTES` overrides the 256 MiB
/// default; `0` removes the limit (the caller then owns the memory risk).
fn max_diff_buffer() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        parse_diff_limit(std::env::var("FORCECRAFT_MAX_DIFF_BYTES").ok().as_deref())
    })
}

fn diff_limit_text(limit: usize) -> String {
    if limit == usize::MAX {
        "unlimited".to_string()
    } else if limit >= 1024 * 1024 {
        format!("{} MiB", limit / (1024 * 1024))
    } else {
        format!("{limit} bytes")
    }
}

/// Append one diff frame under `limit`. The body is left untouched when the
/// frame would cross the ceiling, so a rejected diff never grows past it.
fn append_diff_body(body: &mut Vec<u8>, data: &[u8], limit: usize) -> Result<(), String> {
    if limit != usize::MAX && body.len().saturating_add(data.len()) > limit {
        return Err(format!(
            "fcc: diff output exceeds the {} limit",
            diff_limit_text(limit)
        ));
    }
    body.extend_from_slice(data);
    Ok(())
}

/// Upload frames stay well below the protocol's 256 MiB frame limit.
const UPLOAD_CHUNK: usize = 4 * 1024 * 1024;

/// Streaming MD5 of a whole file: size and uppercase digest without loading
/// the body into memory. The I/O error is preserved so callers can tell an
/// absent path from a file that exists but could not be read.
fn md5_file(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    md5_reader(&mut file)
}

/// Digest a reader in a fixed 64 KiB window. Kept separate from `md5_file` so
/// the bounded buffer and read-failure behavior can be exercised directly.
fn md5_reader(reader: &mut impl Read) -> std::io::Result<(u64, String)> {
    let mut context = md5::Context::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        context.consume(&buffer[..read]);
        size += read as u64;
    }
    Ok((size, format!("{:X}", context.compute())))
}

/// Resumable downloads keep their part under this age before it is treated as
/// abandoned and restarted from zero.
const RESUME_PART_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(86_400);

/// Stable part name for a resumable download. The target path, advertised size
/// and digest are part of the key so a part from another revision or another
/// workspace file is never reused.
fn download_part_path(target: &Path, size: u64, digest: &str) -> PathBuf {
    let mut context = md5::Context::new();
    context.consume(target.to_string_lossy().as_bytes());
    context.consume([0u8]);
    context.consume(size.to_le_bytes());
    context.consume([0u8]);
    context.consume(digest.as_bytes());
    let tag = format!("{:X}", context.compute());
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".forcecraft-dl-{tag}.part"))
}

/// Open a stable resume part, discard it when it is stale or longer than the
/// advertised size, and seed MD5 from the retained prefix so close-time
/// verification still covers the whole file.
fn open_resume_part(
    path: &Path,
    expected_size: u64,
) -> std::io::Result<(fs::File, u64, md5::Context)> {
    match fs::OpenOptions::new().read(true).write(true).open(path) {
        Ok(mut file) => {
            let len = file.metadata()?.len();
            let stale = fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .map(|age| age > RESUME_PART_MAX_AGE)
                .unwrap_or(false);
            if stale || len > expected_size {
                file.set_len(0)?;
                file.seek(SeekFrom::Start(0))?;
                return Ok((file, 0, md5::Context::new()));
            }
            let context = digest_prefix(&mut file, len)?;
            Ok((file, len, context))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let file = options.open(path)?;
            Ok((file, 0, md5::Context::new()))
        }
        Err(error) => Err(error),
    }
}

/// Create a fresh, non-resumable download part. Retries around stale names
/// left by a killed process with a recycled PID.
pub(crate) fn create_download_temp(parent: &Path) -> std::io::Result<(fs::File, PathBuf)> {
    for _ in 0..16 {
        let seq = DOWNLOAD_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp_path = parent.join(format!(
            ".forcecraft-dl-{}-{seq}.part",
            std::process::id()
        ));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temp_path) {
            Ok(opened) => return Ok((opened, temp_path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                // Remove a temp left by a killed process whose PID was
                // recycled; recent files may belong to a live transfer.
                let stale = fs::metadata(&temp_path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| modified.elapsed().ok())
                    .map(|age| age > std::time::Duration::from_secs(86_400))
                    .unwrap_or(false);
                if stale {
                    let _ = fs::remove_file(&temp_path);
                }
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free download temp name",
    ))
}

/// Hash `len` bytes from the start of a part and leave the cursor at the end.
fn digest_prefix(file: &mut fs::File, len: u64) -> std::io::Result<md5::Context> {
    file.seek(SeekFrom::Start(0))?;
    let mut context = md5::Context::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut left = len;
    while left > 0 {
        let want = left.min(buffer.len() as u64) as usize;
        let read = file.read(&mut buffer[..want])?;
        if read == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "download part ended before its recorded length",
            ));
        }
        context.consume(&buffer[..read]);
        left -= read as u64;
    }
    file.seek(SeekFrom::Start(len))?;
    Ok(context)
}

/// Reconcile status for a tracked workspace file: `same`, `modified`, or
/// `missing`. Only a path that is genuinely absent is `missing`; an existing
/// file that cannot be read is `modified`, because reporting it as missing
/// would let a transient read failure turn into a delete.
fn reconcile_status(path: &Path, expected_digest: &str) -> &'static str {
    reconcile_status_from(md5_file(path), expected_digest)
}

fn reconcile_status_from(
    hashed: std::io::Result<(u64, String)>,
    expected_digest: &str,
) -> &'static str {
    match hashed {
        Ok((_, actual)) if actual == expected_digest => "same",
        Ok(_) => "modified",
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "missing",
        Err(_) => "modified",
    }
}

/// Byte window for `print --offset/--size`. The window applies to each printed
/// file body independently; the status line that names the revision is not
/// trimmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrintRange {
    pub offset: u64,
    pub size: Option<u64>,
}

#[derive(Clone)]
pub struct Config {
    pub addr: ServerAddr,
    pub user: String,
    pub client: String,
    pub cwd: String,
    pub host: String,
    pub insecure: bool,
    /// Validate the server chain and name against this CA PEM file instead of
    /// using the pin store. `--insecure` cannot be combined with it.
    pub ca_file: Option<PathBuf>,
    pub password: Option<String>,
    pub input_spec: Option<String>,
    pub verbose: bool,
    pub tickets: PathBuf,
    /// File (default) or OS keyring with the file as fallback.
    pub ticket_store: net::TicketStoreMode,
    pub trust: PathBuf,
    /// Local destination for `print -o`. When set, print bodies go to this
    /// file instead of the terminal sink and may use download resume.
    pub print_output: Option<PathBuf>,
    /// Byte window for `print --offset/--size`, applied to each file body.
    pub print_range: Option<PrintRange>,
    /// Effective ignore rules used when the server asks the client to enumerate
    /// workspace files for add, reconcile or status.
    pub ignore_rules: crate::utils::IgnoreRules,
    /// Negotiated text-body character set for this connection.
    pub charset: Charset,
}

pub struct Outcome {
    pub spec: Option<String>,
    pub error: bool,
    /// Raw bytes from a `client-DvcsData` stream, used by repository transfer.
    pub dvcs: Option<Vec<u8>>,
    /// Files put into the workspace.
    pub transferred: usize,
}

/// What a deliberate cancellation already applied before the connection was
/// closed. The counts are taken at the client boundary, so they describe local
/// workspace effects and the one server-side step a submit can no longer undo:
/// the commit reply that was already on its way when the socket closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CancelReport {
    /// Command function (`user-sync`, `user-submit`, ...).
    pub command: String,
    /// Files fully written and published to the workspace before the stop.
    pub transferred: Vec<String>,
    /// Bytes covered by `transferred`.
    pub transferred_bytes: u64,
    /// Bytes written into a part file that was not published. A resumable part
    /// is kept for the next attempt; a plain part is removed with the session.
    pub partial_bytes: u64,
    /// Files whose upload body was completely sent before the stop.
    pub uploaded: Vec<String>,
    /// Bytes covered by `uploaded`.
    pub uploaded_bytes: u64,
    /// Change number whose `dm-CommitSubmit` reply was sent before the stop.
    /// The server may have committed it; the client cannot un-commit it.
    pub commit_requested: Option<u32>,
}

impl CancelReport {
    /// True when the stop may have reached the server's commit step.
    pub fn may_have_committed(&self) -> bool {
        self.commit_requested.is_some()
    }
}

/// Why a session stopped before its normal release. A deliberate cancel is a
/// front-end decision with a report; a transport failure is the server or the
/// network breaking the conversation and carries the original message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunFailure {
    Cancelled(CancelReport),
    Transport(String),
}

impl RunFailure {
    /// The stable message used by the CLI, where cancellation has no report
    /// consumer. It never disguises a transport error as a cancel.
    pub fn message(self) -> String {
        match self {
            Self::Cancelled(_) => net::cancelled_message(),
            Self::Transport(message) => message,
        }
    }
}

/// Classify a failure during connect as a deliberate cancellation only when the
/// token was cancelled and the link reported the cancellation message. Anything
/// else stays a transport failure even if a cancel was requested meanwhile.
fn open_failure(cancel: Option<&CancelToken>, error: String) -> RunFailure {
    if cancel.is_some_and(CancelToken::is_cancelled) && error == net::cancelled_message() {
        RunFailure::Cancelled(CancelReport::default())
    } else {
        RunFailure::Transport(error)
    }
}

/// Front-end hook for the ForceCraft `dm-Mfa` login challenge.
///
/// The CLI leaves this unset and keeps using `FORCECRAFT_MFA_CODE` or the
/// terminal prompt. A front end with its own event loop installs a hook so the
/// one-time code never passes through the saved `-P` password or command
/// settings.
pub type MfaPromptHook = std::sync::Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

#[derive(Default)]
struct Download {
    path: String,
    perms: String,
    /// Preserved modification time for `+m` downloads.
    mtime: Option<i64>,
    data: Vec<u8>,
    diff_flags: Option<String>,
    file: Option<fs::File>,
    temp: Option<PathBuf>,
    target: Option<PathBuf>,
    bytes: u64,
    rejected: bool,
    expected_size: Option<u64>,
    expected_digest: String,
    md5: Option<md5::Context>,
    /// Unpacks a body that is sent as gzip.
    unpack: Option<flate2::write::GzDecoder<Vec<u8>>>,
    /// Server asked for an explicit resolve acknowledgement.
    ack_resolve: bool,
    /// The download negotiated an offset and may keep its part file for a
    /// later retry instead of deleting it when the connection drops.
    resumable: bool,
    keep_part: bool,
    /// Print window state for a file-backed `print -o` body.
    print_range: Option<PrintRange>,
    print_skip: u64,
    print_remaining: Option<u64>,
}

impl Drop for Download {
    fn drop(&mut self) {
        if let Some(temp) = self.temp.take() {
            if !self.keep_part {
                let _ = fs::remove_file(temp);
            }
        }
    }
}

/// Server records with a warning (5...) or error (8...) code belong on stderr;
/// everything else is ordinary command output. Error codes also set the exit
/// status.
fn is_warning_or_error(code: &str) -> bool {
    code.starts_with('5') || code.starts_with('8')
}

/// Indentation level the server's continuation records expect.
fn message_level(code: &str) -> u32 {
    match code {
        "335694874" | "318904554" => 2,
        "402725097" | "318839001" | "369171432" => 1,
        _ => 0,
    }
}

/// The numbered `codeN`/`fmtN` pairs of one server message record, in index
/// order. A reply can carry several messages in a single frame.
fn message_entries(msg: &Message) -> Vec<(u32, String, String)> {
    let mut entries: BTreeMap<u32, (String, String)> = BTreeMap::new();
    for (key, value) in &msg.fields {
        let (is_code, digits) = if let Some(rest) = key.strip_prefix(b"code") {
            (true, rest)
        } else if let Some(rest) = key.strip_prefix(b"fmt") {
            (false, rest)
        } else {
            continue;
        };
        if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
            continue;
        }
        let Some(index) = std::str::from_utf8(digits)
            .ok()
            .and_then(|digits| digits.parse::<u32>().ok())
        else {
            continue;
        };
        let text = String::from_utf8_lossy(value).into_owned();
        let slot = entries.entry(index).or_default();
        if is_code {
            slot.0 = text;
        } else {
            slot.1 = text;
        }
    }
    entries
        .into_iter()
        .map(|(index, (code, fmt))| (index, code, fmt))
        .collect()
}

/// Select the bytes a print body contributes inside its `--offset/--size`
/// window. The skip count is consumed across chunks; the remaining size is
/// `None` when the caller did not name one. A fully consumed window returns
/// `None`, which lets the caller drop the chunk without copying it.
fn window_bytes(
    skip: &mut u64,
    remaining: &mut Option<u64>,
    data: &[u8],
) -> Option<(usize, usize)> {
    let mut start = 0usize;
    if *skip > 0 {
        let dropped = (*skip).min(data.len() as u64) as usize;
        *skip -= dropped as u64;
        start = dropped;
        if start == data.len() {
            return None;
        }
    }
    let mut end = data.len();
    if let Some(left) = *remaining {
        if left == 0 {
            return None;
        }
        let take = left.min((end - start) as u64) as usize;
        end = start + take;
        *remaining = Some(left - take as u64);
        if end == start {
            return None;
        }
    }
    Some((start, end))
}

pub struct Session<'a> {
    cfg: &'a Config,
    ui: &'a mut dyn Ui,
    conn: Conn,
    /// Where files may change, if it is more than the current folder.
    reach: Option<PathBuf>,
    ticket: Option<String>,
    spec: Option<String>,
    /// Connection path used only for a nested stream-spec lookup when a
    /// workspace save names a stream. Keeping it here means the lookup uses
    /// the same proxy as the command it supports.
    proxy: Option<ProxyConfig>,
    downloads: HashMap<String, Download>,
    /// The merge being received and the file it is for.
    merge: Option<(Option<PathBuf>, Merge)>,
    /// Fields gathered from `client-FstatPartial` frames until the record's
    /// terminating `client-FstatInfo` frame arrives.
    fstat_pending: Option<Vec<(Vec<u8>, Vec<u8>)>>,
    deferred: VecDeque<Message>,
    error: bool,
    received: u64,
    tracked: Vec<String>,
    cancel: Option<CancelToken>,
    /// Command function of the running `run` call, used in a cancel report.
    active_command: String,
    /// Files published to the workspace by this command.
    transferred: Vec<String>,
    transferred_bytes: u64,
    /// Files whose upload body was completely sent by this command.
    uploaded: Vec<String>,
    /// Uploaded files that nobody has open once the submit is done.
    settled: Vec<PathBuf>,
    uploaded_bytes: u64,
    /// Change whose commit reply was sent; the commit may already be applied.
    commit_requested: Option<u32>,
    /// The last download did not reach its place.
    skipped: bool,
    /// The server advertised the ForceCraft download-resume extension.
    download_resume: bool,
    already_merged: bool,
    /// Append-only sink for a non-resumable `print -o` body. A resumable open
    /// takes over through the normal download part and this file is dropped.
    print_sink: Option<fs::File>,
    /// Remaining bytes to discard and emit for the current streamed print
    /// body. The state is reset at every print boundary.
    print_skip: u64,
    print_remaining: Option<u64>,
    /// Optional front-end prompt for the MFA challenge.
    mfa_prompt: Option<MfaPromptHook>,
    /// Machine-readable and global output controls. The default is the
    /// original human renderer, so existing front ends keep their bytes.
    output: OutputOptions,
    /// Package bytes sent when the server asks for a repository push.
    dvcs_upload: Option<Vec<u8>>,
    /// Package bytes received from a clone or fetch.
    dvcs_download: Vec<u8>,
}


impl<'a> Session<'a> {
    pub fn open(cfg: &'a Config, ui: &'a mut dyn Ui) -> Result<Self, String> {
        Self::open_inner(cfg, ui, None, None, OutputOptions::default())
            .map_err(RunFailure::message)
    }

    /// Open a session with output options known before the opening handshake,
    /// so field and form requests go out with the greeting.
    pub fn open_with_output(
        cfg: &'a Config,
        ui: &'a mut dyn Ui,
        output: OutputOptions,
    ) -> Result<Self, String> {
        Self::open_inner(cfg, ui, None, None, output).map_err(RunFailure::message)
    }

    /// Open a session through an explicit proxy. The proxy is a connection
    /// parameter rather than a `Config` field so front ends that do not expose
    /// a proxy setting keep the direct path.
    pub fn open_with_proxy(
        cfg: &'a Config,
        ui: &'a mut dyn Ui,
        proxy: Option<&ProxyConfig>,
    ) -> Result<Self, String> {
        Self::open_inner(cfg, ui, None, proxy, OutputOptions::default())
            .map_err(RunFailure::message)
    }

    /// Open a proxied session with output options known before the greeting.
    pub fn open_with_proxy_output(
        cfg: &'a Config,
        ui: &'a mut dyn Ui,
        proxy: Option<&ProxyConfig>,
        output: OutputOptions,
    ) -> Result<Self, String> {
        Self::open_inner(cfg, ui, None, proxy, output).map_err(RunFailure::message)
    }

    /// Open a session that a front end can cancel. The token is optional so
    /// the CLI and every existing caller keep the plain `open` entry point.
    pub fn open_with_cancel(
        cfg: &'a Config,
        ui: &'a mut dyn Ui,
        cancel: Option<CancelToken>,
    ) -> Result<Self, String> {
        Self::open_with_cancel_report(cfg, ui, cancel).map_err(RunFailure::message)
    }

    /// Open a session and keep a cancel separate from a transport failure. A
    /// token that is already cancelled reports an empty cancellation instead
    /// of a connection error, so a front end can say that nothing started.
    pub fn open_with_cancel_report(
        cfg: &'a Config,
        ui: &'a mut dyn Ui,
        cancel: Option<CancelToken>,
    ) -> Result<Self, RunFailure> {
        Self::open_inner(cfg, ui, cancel, None, OutputOptions::default())
    }

    /// Open a session through an optional proxy while keeping a deliberate
    /// cancel separate from a transport failure. A token that is already
    /// cancelled reports an empty cancellation before dialing the proxy or
    /// server.
    pub fn open_with_proxy_and_cancel_report(
        cfg: &'a Config,
        ui: &'a mut dyn Ui,
        cancel: Option<CancelToken>,
        proxy: Option<&ProxyConfig>,
    ) -> Result<Self, RunFailure> {
        Self::open_inner(cfg, ui, cancel, proxy, OutputOptions::default())
    }

    fn open_inner(
        cfg: &'a Config,
        ui: &'a mut dyn Ui,
        cancel: Option<CancelToken>,
        proxy: Option<&ProxyConfig>,
        output: OutputOptions,
    ) -> Result<Self, RunFailure> {
        if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(open_failure(cancel.as_ref(), net::cancelled_message()));
        }
        let pinned = if cfg.addr.tls && cfg.ca_file.is_none() {
            TrustStore::load_from(&cfg.trust).get(&cfg.addr.key())
        } else {
            None
        };
        let policy = net::trust_policy(cfg.ca_file.as_deref(), pinned, cfg.insecure);
        let mut link = net::connect_with_proxy(&cfg.addr, policy, cancel.as_ref(), proxy)
            .map_err(|error| open_failure(cancel.as_ref(), error))?;
        let (tag, specstring) = output.greeting_fields();
        let greeted = net::send_greeting_fields(
            &mut link.conn,
            &cfg.addr,
            &cfg.host,
            tag,
            specstring,
        );
        if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(open_failure(cancel.as_ref(), net::cancelled_message()));
        }
        greeted.map_err(|error| open_failure(cancel.as_ref(), error))?;

        let tickets = TicketStore::load_mode(&cfg.tickets, cfg.ticket_store);
        if let Some(note) = tickets.fallback_notice() {
            static TICKET_FALLBACK_NOTICE: Once = Once::new();
            TICKET_FALLBACK_NOTICE.call_once(|| {
                ui.line(&format!("fcc: {note}; using the ticket file"), true);
            });
        }
        let ticket = tickets.get(&cfg.addr.key(), &cfg.user);
        Ok(Self {
            reach: None,
            cfg,
            ui,
            conn: link.conn,
            ticket,
            spec: None,
            proxy: proxy.cloned(),
            downloads: HashMap::new(),
            deferred: VecDeque::new(),
            error: false,
            received: 0,
            tracked: Vec::new(),
            cancel,
            active_command: String::new(),
            transferred: Vec::new(),
            transferred_bytes: 0,
            uploaded: Vec::new(),
            settled: Vec::new(),
            uploaded_bytes: 0,
            commit_requested: None,
            skipped: false,
            // Until the server's greeting says otherwise.
            download_resume: false,
            already_merged: false,
            merge: None,
            fstat_pending: None,
            print_sink: None,
            print_skip: 0,
            print_remaining: None,
            mfa_prompt: None,
            output,
            dvcs_upload: None,
            dvcs_download: Vec::new(),
        })
    }

    /// Attach a repository package for a push request on this session.
    pub fn with_dvcs_upload(mut self, package: Vec<u8>) -> Self {
        self.dvcs_upload = Some(package);
        self
    }

    /// Select a machine-readable or tagged representation for this session.
    /// A builder keeps the default human path unchanged for the GUI and for
    /// every caller that does not opt in.
    pub fn with_output(mut self, output: OutputOptions) -> Self {
        self.output = output;
        self
    }

    /// Install a front-end prompt for the `dm-Mfa` challenge. This is a
    /// per-session builder method rather than a `Config` field so the CLI and
    /// every existing caller keep their current constructors unchanged.
    pub fn with_mfa_prompt(mut self, hook: MfaPromptHook) -> Self {
        self.mfa_prompt = Some(hook);
        self
    }

    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(CancelToken::is_cancelled)
    }

    fn check_cancelled(&self) -> Result<(), String> {
        if self.cancelled() {
            Err(net::cancelled_message())
        } else {
            Ok(())
        }
    }

    /// Send one already-built record to the selected machine format. Data
    /// records go to stdout; error and warning records go to stderr so each
    /// stream remains independently parsable.
    fn write_record(&mut self, record: Record, error: bool) {
        let bytes = output::render(self.output.format, &record);
        if error {
            self.ui.error_text(&bytes);
        } else {
            self.ui.text(&bytes);
        }
    }

    /// A local diagnostic line. In machine formats it becomes an error record
    /// instead of mixing plain text into the record stream.
    fn report(&mut self, text: &str, error: bool) {
        if error && self.output.is_machine() {
            self.write_record(Record::error(text), true);
        } else {
            self.ui.line(text, error);
        }
    }

    /// Start a fresh print window. A print command can carry several files or
    /// revisions, so the offset and size apply again at each body boundary.
    fn reset_print_window(&mut self) {
        if let Some(range) = self.cfg.print_range {
            self.print_skip = range.offset;
            self.print_remaining = range.size;
        }
    }

    /// Route raw output to the `print -o` file when one is open, otherwise to
    /// the front-end sink. Print bodies are streamed, so this stays bounded.
    fn emit_output(&mut self, data: &[u8]) {
        if self.cfg.print_range.is_some() && self.active_command == "user-print" {
            if data.is_empty() {
                // The server separates print bodies with an empty text chunk.
                self.reset_print_window();
                return;
            }
            let Some((start, end)) =
                window_bytes(&mut self.print_skip, &mut self.print_remaining, data)
            else {
                return;
            };
            self.emit_output_windowed(&data[start..end]);
            return;
        }
        self.emit_output_windowed(data);
    }

    fn emit_output_windowed(&mut self, data: &[u8]) {
        match self.print_sink.as_mut().map(|sink| sink.write_all(data)) {
            Some(Ok(())) => {}
            Some(Err(error)) => {
                self.print_sink = None;
                self.error = true;
                let message = format!("fcc: write print output: {error}");
                self.report(&message, true);
            }
            None => self.emit_data_frame(data),
        }
    }

    /// Write one raw output frame with the selected representation.
    fn emit_data_frame(&mut self, data: &[u8]) {
        if self.output.legacy {
            if self.output.is_machine() {
                self.write_record(Record::data(data), false);
            } else {
                self.ui.text(data);
            }
            return;
        }
        if !self.output.is_machine() {
            self.ui.text(data);
            return;
        }
        match self.output.format {
            Format::Json => self.ui.text(&output::reference_json_data(data)),
            Format::Marshalled => self.ui.text(&output::reference_marshal_text(data)),
            _ => self.ui.text(data),
        }
    }

    fn progress(&mut self, text: &str) {
        if self.output.progress {
            self.ui.debug(&format!("progress: {text}"));
        }
    }

    fn read_error(&self, error: impl std::fmt::Display) -> String {
        if self.cancelled() {
            net::cancelled_message()
        } else {
            format!("read from server: {error}")
        }
    }

    /// `resolve -af` takes the workspace file as the merged result, instead of
    /// asking the server to merge.
    pub fn already_merged(mut self, merged: bool) -> Self {
        self.already_merged = merged;
        self
    }

    /// Run one command and drive the server's follow-up messages.
    pub fn run(self, func: &str, args: &[String]) -> Result<Outcome, String> {
        self.run_cancellable(func, args).map_err(RunFailure::message)
    }

    /// Run one command, reporting a deliberate cancellation separately from a
    /// transport failure and carrying what it already applied.
    pub fn run_cancellable(
        mut self,
        func: &str,
        args: &[String],
    ) -> Result<Outcome, RunFailure> {
        self.active_command = func.to_string();
        self.reset_print_window();
        let mut cmd = Message::new();
        for arg in args {
            cmd.put("", arg.as_str());
        }
        cmd.put("version", "2026.1/FCC/LINUX26X86_64/1")
            .put("prog", "fcc")
            .put("client", self.cfg.client.as_str())
            .put("cwd", self.cfg.cwd.as_str())
            .put("host", self.cfg.host.as_str())
            .put("os", "UNIX")
            .put("locale", "C")
            .put("user", self.cfg.user.as_str())
            .put("charset", self.cfg.charset.marker())
            .put("utf8bom", "1")
            .put("clientCase", "0")
            .put("func", func);

        if func == "user-delete" {
            // A changed copy is kept, so the server may ask for removal at once.
            cmd.put("deleteKeepsChanges", "1");
        }
        if func == "user-resolve" {
            // Ask the server to stream accepted-source content back as a
            // normal download instead of writing a local path server-side, and
            // confirm the local write so the server only marks the record
            // resolved after the file is on disk. The safe callback lets the
            // server ask whether this workspace still matches the base before
            // it allows `-as`.
            cmd.put("resolveCallback", "1")
                .put("resolveAck", "1")
                .put("resolveSafeCallback", "1");
            if !self.already_merged {
                cmd.put("resolveMerge", "1");
            }
        }
        if func == "user-print" {
            if let Some(path) = self.cfg.print_output.clone() {
                match fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(&path)
                {
                    Ok(file) => {
                        self.print_sink = Some(file);
                        // Only a file-backed print can resume. The path is
                        // echoed back in the open so the client can verify
                        // the server targeted the file it chose. A server that
                        // cannot do it ignores both.
                        let print_path = path.to_string_lossy().into_owned();
                        cmd.put("printResume", "1")
                            .put("printPath", print_path.as_str());
                    }
                    Err(error) => {
                        self.error = true;
                        let message = format!(
                            "fcc: cannot write print output {}: {error}",
                            path.display()
                        );
                        self.report(&message, true);
                    }
                }
            }
        }
        if let Err(error) = self.send(&cmd) {
            return Err(self.stopped(error));
        }
        if let Err(error) = self.drive() {
            return Err(self.stopped(error));
        }
        if let Some(sink) = self.print_sink.take() {
            let _ = sink.sync_all();
        }
        if self.commit_requested.is_some() && !self.error {
            // Else a later sync would take them for local work.
            for path in &self.settled {
                set_readonly(path, true);
            }
        }

        Ok(Outcome {
            spec: self.spec,
            transferred: self.transferred.len(),
            error: self.error,
            dvcs: if self.dvcs_download.is_empty() {
                None
            } else {
                Some(self.dvcs_download)
            },
        })
    }

    /// Classify a command failure at the client boundary.
    fn stopped(&self, error: String) -> RunFailure {
        if error == net::cancelled_message() && self.cancelled() {
            RunFailure::Cancelled(self.cancel_report())
        } else {
            RunFailure::Transport(error)
        }
    }

    fn cancel_report(&self) -> CancelReport {
        CancelReport {
            command: self.active_command.clone(),
            transferred: self.transferred.clone(),
            transferred_bytes: self.transferred_bytes,
            partial_bytes: self.downloads.values().map(|dl| dl.bytes).sum(),
            uploaded: self.uploaded.clone(),
            uploaded_bytes: self.uploaded_bytes,
            commit_requested: self.commit_requested,
        }
    }

    fn drive(&mut self) -> Result<(), String> {
        loop {
            self.check_cancelled()?;
            let msg = match self.deferred.pop_front() {
                Some(msg) => msg,
                None => match decode(&mut self.conn) {
                    Ok(Some(m)) => m,
                    Ok(None) if self.cancelled() => {
                        return Err(net::cancelled_message());
                    }
                    Ok(None) => return Err("server closed the connection".to_string()),
                    Err(e) => return Err(self.read_error(e)),
                },
            };
            if self.cfg.verbose {
                self.ui
                    .debug(&format!("<- {}", msg.func().unwrap_or("(none)")));
            }
            let func = msg.func().unwrap_or("").to_string();
            match func.as_str() {
                "release" => {
                    self.flush_fstat_pending();
                    self.send_simple("release2")?;
                    return Ok(());
                }
                "release2" => {
                    self.flush_fstat_pending();
                    return Ok(());
                }
                // The greeting, which precedes everything else.
                "protocol" => {
                    self.download_resume = msg.get_str("downloadResume") == Some("1");
                }
                "flush1" => self.answer_flush(&msg)?,
                "flush2" | "client-Stats" => {}
                "client-Message" => {
                    if self.cfg.print_range.is_some() && self.active_command == "user-print" {
                        // A status line precedes each file or revision body.
                        self.reset_print_window();
                    }
                    self.show_message(&msg);
                }
                "client-OutputText" | "client-OutputBinary" => {
                    if let Some(data) = msg.get(b"data") {
                        self.emit_output(data);
                    }
                    if func == "client-OutputBinary"
                        && msg.get(b"commit").is_some()
                        && self.cfg.print_range.is_some()
                        && self.active_command == "user-print"
                    {
                        self.reset_print_window();
                    }
                }
                "client-OutputData" => {
                    if let Some(data) = msg.get(b"data") {
                        self.spec = Some(String::from_utf8_lossy(data).into_owned());
                    }
                }
                "client-FstatInfo" => self.finish_fstat(&msg),
                "client-FstatPartial" => self.partial_fstat(&msg),
                "client-Prompt" => self.answer_prompt(&msg)?,
                "client-SetPassword" => self.take_ticket(&msg),
                "client-Crypto" => self.answer_crypto(&msg)?,
                "client-InputData" => self.send_input_data(&msg)?,
                "client-DvcsData" => {
                    if let Some(data) = msg.get(b"data") {
                        if self.dvcs_download.len() + data.len()
                            > crate::dvcs::MAX_PACKAGE_BYTES
                        {
                            self.error = true;
                            self.report(
                                &format!(
                                    "fcc: repository package exceeds the {}-byte limit",
                                    crate::dvcs::MAX_PACKAGE_BYTES
                                ),
                                true,
                            );
                        } else {
                            self.dvcs_download.extend_from_slice(data);
                        }
                    }
                }
                "client-DvcsUpload" => self.send_dvcs_upload(&msg)?,
                "client-OpenFile" => self.open_download(&msg)?,
                "client-WriteFile" => self.write_download(&msg),
                "client-CloseFile" => self.close_download(&msg)?,
                "dm-OpenFile" => self.accept_download_resume(&msg)?,
                "client-DeleteFile" => self.delete_local(&msg),
                "client-ChmodFile" => self.chmod_local(&msg),
                "client-CheckFile" => self.answer_check_file(&msg)?,
                "client-SendFile" => self.send_file(&msg)?,
                "client-Ack" => self.answer_ack(&msg)?,
                "client-OpenDiff" => self.open_diff(&msg),
                "client-WriteDiff" => self.write_diff(&msg),
                "client-CloseDiff" => self.close_diff(&msg),
                "client-OpenMerge3" | "client-OpenMerge2" => self.open_merge(&msg),
                "client-WriteMerge" => {
                    if let (Some((_, merge)), Some(data)) = (self.merge.as_mut(), msg.get(b"data"))
                    {
                        let bits = msg.get_str("bits").and_then(|bits| bits.parse().ok());
                        merge.piece(bits.unwrap_or(0), data);
                    }
                }
                "client-CloseMerge" => self.close_merge(&msg)?,
                "client-ReconcileEdit" => self.answer_reconcile_edit(&msg)?,
                "client-ReconcileAdd" => self.answer_reconcile_add(&msg)?,
                "client-ReconcileFlush" => {}
                "client-MoveFile" => self.answer_move(&msg)?,
                "client-EditData" => self.edit_data(&msg)?,
                other if other.starts_with("dm-") => {
                    // Follow-ups we do not need to answer.
                    if self.cfg.verbose {
                        self.ui.debug(&format!("fcc: ignoring {other}"));
                    }
                }
                other if other.starts_with("client-") => {
                    // Saying nothing would look like success.
                    self.error = true;
                    let message = format!(
                        "fcc: the server asked for '{other}', which is not supported; \
                         the command may be incomplete"
                    );
                    self.report(&message, true);
                }
                other => {
                    if self.cfg.verbose {
                        self.ui
                            .debug(&format!("fcc: unhandled server message '{other}'"));
                    }
                }
            }
        }
    }

    fn send(&mut self, msg: &Message) -> Result<(), String> {
        self.check_cancelled()?;
        if self.cfg.verbose {
            self.ui
                .debug(&format!("-> {}", msg.func().unwrap_or("(none)")));
        }
        if let Err(error) = self.conn.write_all(&encode(msg)) {
            return Err(if self.cancelled() {
                net::cancelled_message()
            } else {
                format!("send to server: {error}")
            });
        }
        if self.conn.flush().is_err() {
            self.check_cancelled()?;
        }
        Ok(())
    }

    fn send_simple(&mut self, func: &str) -> Result<(), String> {
        let mut m = Message::new();
        m.put("func", func);
        self.send(&m)
    }

    /// Acknowledge a server flush. Submit uses the final fseq to release.
    fn answer_flush(&mut self, msg: &Message) -> Result<(), String> {
        let mut m = Message::new();
        m.put("himark", msg.get_str("himark").unwrap_or("0"))
            .put("fseq", msg.get_str("fseq").unwrap_or("0"))
            .put("func", "flush2");
        self.send(&m)
    }

    fn show_message(&mut self, msg: &Message) {
        if self.output.legacy {
            let code = msg.get_str("code0").unwrap_or("");
            let fmt = msg.get_str("fmt0").unwrap_or("");
            if fmt.is_empty() {
                return;
            }
            // p4 classifies server records by their message id: warnings (5...)
            // and errors (8...) go to stderr, informational records go to
            // stdout. The exit status still follows the error flag only.
            let warning_or_error = is_warning_or_error(code);
            if code.starts_with('8') {
                self.error = true;
            }
            // p4 indents history, affected-file, and streamlog continuation
            // records, nested stream fields by two levels.
            let indent = match code {
                "335694874" | "318904554" => 2,
                "402725097" | "318839001" | "369171432" => 1,
                _ => 0,
            };
            let prefix = "... ".repeat(indent);
            let line = format!("{prefix}{}", render(fmt, msg));
            if self.output.is_machine() {
                let mut record = Record::new();
                if code.starts_with('8') {
                    record.push("recordType", "error");
                    record.push("severity", "error");
                    record.push("error", line.clone());
                } else if code.starts_with('5') {
                    record.push("recordType", "warning");
                    record.push("severity", "warning");
                    record.push("warning", line.clone());
                } else {
                    record.push("recordType", "message");
                }
                record.push("serverCode", code);
                for (key, value) in &msg.fields {
                    if key.is_empty() || matches!(key.as_slice(), b"func" | b"code0" | b"fmt0") {
                        continue;
                    }
                    let key = String::from_utf8_lossy(key).into_owned();
                    let value = String::from_utf8_lossy(value).into_owned();
                    record.push(key, value);
                }
                if !warning_or_error {
                    record.push("message", line);
                }
                self.write_record(record, warning_or_error);
            } else if code.starts_with('5') {
                self.ui.warning(&line);
            } else {
                self.ui.line(&line, warning_or_error);
            }
            return;
        }

        let entries = message_entries(msg);
        if entries.is_empty() || entries.iter().all(|entry| entry.2.is_empty()) {
            return;
        }
        let codes: Vec<&str> = entries
            .iter()
            .filter(|entry| !entry.2.is_empty())
            .map(|entry| entry.1.as_str())
            .collect();
        let warning_or_error = codes.iter().any(|code| is_warning_or_error(code));
        if codes.iter().any(|code| code.starts_with('8')) {
            self.error = true;
        }
        if self.output.is_machine() && self.output.format != Format::Tagged {
            if warning_or_error {
                let mut lines = Vec::new();
                for (_, _, fmt) in entries.iter().rev() {
                    if fmt.is_empty() {
                        continue;
                    }
                    lines.push(render(fmt, msg));
                }
                let data = if lines.is_empty() {
                    String::new()
                } else {
                    format!("{}\n", lines.join("\n"))
                };
                let fields: Vec<(u32, u32, String)> = entries
                    .iter()
                    .map(|(index, code, fmt)| {
                        (*index, code.parse::<u32>().unwrap_or(0), fmt.clone())
                    })
                    .collect();
                let (generic, severity, severity_format) =
                    output::reference_message_kinds(&codes);
                let bytes = match self.output.format {
                    Format::Json => output::reference_json_message(
                        &fields,
                        &data,
                        generic,
                        severity,
                        severity_format,
                    ),
                    Format::Marshalled => output::reference_marshal_message(
                        &fields,
                        &data,
                        generic,
                        severity,
                        severity_format,
                    ),
                    _ => Vec::new(),
                };
                self.ui.text(&bytes);
            } else {
                let mut lines = Vec::new();
                let mut level = 0;
                for (_, code, fmt) in entries.iter().rev() {
                    if fmt.is_empty() {
                        continue;
                    }
                    if lines.is_empty() {
                        level = message_level(code);
                    }
                    lines.push(render(fmt, msg));
                }
                if lines.is_empty() {
                    return;
                }
                let line = lines.join("\n");
                let bytes = match self.output.format {
                    Format::Json => output::reference_json_info(&line, level),
                    Format::Marshalled => output::reference_marshal_info(&line, level),
                    _ => Vec::new(),
                };
                self.ui.text(&bytes);
            }
            return;
        }
        let mut lines = Vec::new();
        let mut level = 0;
        for (_, code, fmt) in entries.iter().rev() {
            if fmt.is_empty() {
                continue;
            }
            if lines.is_empty() {
                level = message_level(code);
            }
            lines.push(render(fmt, msg));
        }
        if lines.is_empty() {
            return;
        }
        let prefix = "... ".repeat(level as usize);
        let line = format!("{prefix}{}", lines.join("\n"));
        if codes.iter().any(|code| code.starts_with('8')) {
            self.ui.line(&line, true);
        } else if codes.iter().any(|code| code.starts_with('5')) {
            self.ui.warning(&line);
        } else {
            self.ui.line(&line, false);
        }
    }

    /// Collect one chunk of a field record that the server split into
    /// `client-FstatPartial` frames. The terminating `client-FstatInfo` frame
    /// ends and emits the combined record.
    fn partial_fstat(&mut self, msg: &Message) {
        let pending = self.fstat_pending.get_or_insert_with(Vec::new);
        for (key, value) in &msg.fields {
            if !key.is_empty() && key != b"func" {
                pending.push((key.clone(), value.clone()));
            }
        }
    }

    fn finish_fstat(&mut self, msg: &Message) {
        if let Some(mut pending) = self.fstat_pending.take() {
            for (key, value) in &msg.fields {
                if !key.is_empty() && key != b"func" {
                    pending.push((key.clone(), value.clone()));
                }
            }
            let mut combined = Message::new();
            combined.fields = pending;
            combined.put("func", "client-FstatInfo");
            self.show_fstat(&combined);
        } else if msg
            .fields
            .iter()
            .any(|(key, _)| !key.is_empty() && key != b"func")
        {
            self.show_fstat(msg);
        }
    }

    fn flush_fstat_pending(&mut self) {
        if let Some(pending) = self.fstat_pending.take() {
            let mut combined = Message::new();
            combined.fields = pending;
            combined.put("func", "client-FstatInfo");
            self.show_fstat(&combined);
        }
    }

    fn show_fstat(&mut self, msg: &Message) {
        if self.output.legacy {
            if self.output.is_machine() {
                let mut record = Record::new().field("recordType", "fstat");
                for (key, value) in &msg.fields {
                    if key.is_empty() || key == b"func" {
                        continue;
                    }
                    let key = String::from_utf8_lossy(key).into_owned();
                    let value = String::from_utf8_lossy(value).into_owned();
                    record.push(key, value);
                }
                self.write_record(record, false);
                return;
            }
            for (key, value) in &msg.fields {
                if key.is_empty() || key == b"func" {
                    continue;
                }
                let key = String::from_utf8_lossy(key);
                let value = String::from_utf8_lossy(value);
                let line = if value.is_empty() {
                    format!("... {key} ")
                } else {
                    format!("... {key} {value}")
                };
                self.ui.line(&line, false);
            }
            // p4 separates records with a blank line, including after the last one.
            self.ui.line("", false);
            return;
        }
        let fields: Vec<(String, String)> = msg
            .fields
            .iter()
            .filter(|(key, _)| !key.is_empty())
            .map(|(key, value)| {
                (
                    String::from_utf8_lossy(key).into_owned(),
                    String::from_utf8_lossy(value).into_owned(),
                )
            })
            .collect();
        match self.output.format {
            Format::Tagged if !self.output.message_tags => {
                self.ui.text(&output::reference_tagged_fields(&fields));
            }
            Format::Human | Format::Tagged => {
                for (name, value) in &fields {
                    if !output::field_visible(name) {
                        continue;
                    }
                    let prefix = if name.starts_with("other") {
                        "... ... "
                    } else {
                        "... "
                    };
                    self.ui.line(&format!("{prefix}{name} {value}"), false);
                }
                self.ui.line("", false);
            }
            Format::Json => self
                .ui
                .text(&output::reference_json_fields(&fields)),
            Format::Marshalled => self
                .ui
                .text(&output::reference_marshal_fields(&fields)),
        }
    }

    fn answer_prompt(&mut self, msg: &Message) -> Result<(), String> {
        let confirm = msg.get_str("confirm").unwrap_or("dm-Login").to_string();
        let prompt = msg.get_str("fmt0").unwrap_or("Password: ").to_string();
        // The prompt's user is the account the reply belongs to; for
        // `passwd otheruser` it is not the connecting user.
        let prompt_user = msg
            .get_str("user")
            .unwrap_or(&self.cfg.user)
            .to_string();
        let password = if confirm == "dm-Mfa" {
            // The MFA step is not the account password: a saved `-P` value
            // must not be resent as a one-time code. A script can supply the
            // current code through the environment; a GUI supplies its own
            // prompt; otherwise the terminal prompt handles it.
            match std::env::var("FORCECRAFT_MFA_CODE")
                .or_else(|_| std::env::var("FCCMFA"))
            {
                Ok(code) if !code.is_empty() => code,
                _ => match &self.mfa_prompt {
                    Some(hook) => hook(&prompt)?,
                    None => self.ui.password(&prompt)?,
                },
            }
        } else {
            match &self.cfg.password {
                Some(p) => p.clone(),
                None => self.ui.password(&prompt)?,
            }
        };

        // The server may ask for a mangled password. Its `mangle` field is the
        // seed, and `user` names the account whose key is used (a superuser
        // setting someone else's password gets that other user here). The MFA
        // prompt carries the same field for form compatibility, but a one-time
        // code is a plain value and must never be mangled as a password.
        let data = match msg.get(b"mangle") {
            Some(raw_seed) if confirm != "dm-Mfa" => {
                let seed = std::str::from_utf8(raw_seed).map_err(|_| {
                    "server sent a non-UTF-8 mangle seed; refusing to send a plaintext password"
                        .to_string()
                })?;
                let bytes = password.as_bytes();
                let bytes = if msg.get(b"truncate").is_some() && bytes.len() > 16 {
                    &bytes[..16]
                } else {
                    bytes
                };
                crate::mangle::mangle_bytes(bytes, &prompt_user, seed)
            }
            _ => password.clone(),
        };

        let mut reply = Message::new();
        reply
            .put("data", data.as_str())
            .put("user", prompt_user.as_str())
            .put("client", self.cfg.client.as_str())
            .put("cwd", self.cfg.cwd.as_str())
            .put("os", "UNIX");
        reply.put("func", confirm.as_str());
        echo(&mut reply, msg);
        self.send(&reply)
    }

    fn take_ticket(&mut self, msg: &Message) {
        let data = msg.get_str("data").unwrap_or("").to_string();
        let action = msg.get_str("data2").unwrap_or("");
        if action == "logout" {
            let mut store = TicketStore::load_mode(&self.cfg.tickets, self.cfg.ticket_store);
            store.remove(&self.cfg.addr.key(), &self.cfg.user);
            self.ticket = None;
            return;
        }
        if !data.is_empty() {
            self.ticket = Some(data.clone());
            let mut store = TicketStore::load_mode(&self.cfg.tickets, self.cfg.ticket_store);
            store.set(&self.cfg.addr.key(), &self.cfg.user, &data);
        }
    }

    fn answer_crypto(&mut self, msg: &Message) -> Result<(), String> {
        let challenge = msg.get_str("token").unwrap_or("").to_string();
        let response = match &self.ticket {
            Some(ticket) => ticket_response(ticket, &challenge, &self.cfg.addr.key()),
            None => {
                self.error = true;
                let message = format!(
                    "fcc: no ticket for {}; run `fcc login` (security level requires one)",
                    self.cfg.user
                );
                self.report(&message, true);
                String::new()
            }
        };
        let mut reply = Message::new();
        reply
            .put("token", response.as_str())
            .put("daddr", self.cfg.addr.key().as_str())
            .put("user", self.cfg.user.as_str())
            .put("func", "crypto");
        self.send(&reply)
    }

    /// Send the package attached to a push request in bounded chunks.
    fn send_dvcs_upload(&mut self, msg: &Message) -> Result<(), String> {
        let token = msg.get_str("func2").unwrap_or("").to_string();
        let Some(package) = self.dvcs_upload.clone() else {
            self.error = true;
            self.report("fcc: the server asked for a repository package but none was prepared", true);
            let mut reply = Message::new();
            reply.put("func", "dm-AbortCommand");
            return self.send(&reply);
        };
        const CHUNK: usize = 64 * 1024;
        let mut sent = 0usize;
        if package.is_empty() {
            let mut frame = Message::new();
            frame
                .put("data", b"".as_slice())
                .put("func2", token.as_str())
                .put("func", "dvcs-UploadChunk");
            self.send(&frame)?;
        } else {
            for chunk in package.chunks(CHUNK) {
                let mut frame = Message::new();
                frame
                    .put("data", chunk)
                    .put("func2", token.as_str())
                    .put("func", "dvcs-UploadChunk");
                self.send(&frame)?;
                sent += chunk.len();
                self.progress(&format!("repository package: sent {sent} bytes"));
            }
        }
        let mut end = Message::new();
        end.put("size", package.len().to_string())
            .put("func2", token.as_str())
            .put("func", "dvcs-UploadEnd");
        self.send(&end)
    }

    fn send_input_data(&mut self, msg: &Message) -> Result<(), String> {
        let Some(spec) = self.cfg.input_spec.clone() else {
            self.error = true;
            self.ui
                .line("fcc: this command needs a spec on standard input (use -i)", true);
            let mut reply = Message::new();
            reply.put("func", "dm-AbortCommand");
            return self.send(&reply);
        };
        let confirm = msg.get_str("confirm").unwrap_or("client-InputData").to_string();
        // A workspace save that names a stream gets the stream-derived view.
        // The stream must already exist; an invalid or unknown name aborts
        // before the server can store a half-configured workspace.
        let spec = if confirm == "dm-UpdateClientSpec" {
            match self.stream_client_spec(&spec) {
                Ok(spec) => spec,
                Err(error) => {
                    self.error = true;
                    let message = format!("fcc: {error}");
                    self.report(&message, true);
                    let mut reply = Message::new();
                    reply.put("func", "dm-AbortCommand");
                    return self.send(&reply);
                }
            }
        } else {
            spec
        };
        let mut reply = Message::new();
        reply
            .put("data", spec.as_str())
            .put("func2", msg.get_str("func2").unwrap_or(""))
            .put("user", self.cfg.user.as_str())
            .put("client", self.cfg.client.as_str())
            .put("cwd", self.cfg.cwd.as_str())
            .put("os", "UNIX")
            .put("func", confirm.as_str());
        self.send(&reply)
    }

    /// Replace the view in a workspace save with the view generated from its
    /// `Stream:` field. A spec without a stream keeps its bytes unchanged.
    fn stream_client_spec(&self, spec: &str) -> Result<String, String> {
        stream_aware_input(spec, &self.cfg.client, |stream| {
            self.fetch_stream_spec(stream)
        })
    }

    fn fetch_stream_spec(&self, stream: &str) -> Result<String, String> {
        let mut cfg = self.cfg.clone();
        cfg.input_spec = None;
        let mut ui = NullUi;
        let session = Session::open_with_proxy(&cfg, &mut ui, self.proxy.as_ref())?;
        let outcome = session.run(
            "user-stream",
            &["-o".to_string(), stream.to_string()],
        )?;
        if outcome.error {
            return Err(format!("Stream '{stream}' doesn't exist."));
        }
        outcome
            .spec
            .ok_or_else(|| format!("Stream '{stream}' returned no specification."))
    }

    fn safe_workspace_path(&self, path: &str) -> Option<PathBuf> {
        let folder = self.reach.as_deref().unwrap_or(Path::new(&self.cfg.cwd));
        safe_local_in(folder, path)
    }

    /// Lets this session change files below `folder`, which holds the current one.
    /// Only for a folder the user has named, see [`crate::config::workspace_above`].
    pub fn with_reach(mut self, folder: Option<PathBuf>) -> Self {
        self.reach = folder;
        self
    }

    fn open_download(&mut self, msg: &Message) -> Result<(), String> {
        if self.downloads.len() >= 64 {
            self.error = true;
            self.ui
                .line("fcc: too many concurrent download handles", true);
            return Ok(());
        }
        let handle = msg.get_str("handle").unwrap_or("dl").to_string();
        let path = msg.get_str("path").unwrap_or("").to_string();
        let file_type = msg.get_str("fileType").unwrap_or("").to_string();
        let (packed, executable) = wire_type(msg.get_str("type").unwrap_or(""));
        // Servers before fork #132 say so of the plain body of a shelved file.
        // Only they send a `fileType`.
        let packed = packed && file_type.is_empty();
        let perms = match msg.get_str("perms").filter(|value| !value.is_empty()) {
            Some(perms) => with_execute(perms, executable),
            None => perms_for_type(&file_type),
        }
        .to_string();
        let mtime = if type_preserves_modtime(&file_type) {
            msg.get_str("mtime").and_then(|value| value.parse::<i64>().ok())
        } else {
            // Sent only for a type that keeps it; zero is unknown.
            msg.get_str("time")
                .and_then(|value| value.parse::<i64>().ok())
                .filter(|time| *time > 0)
        };
        self.skipped = false;
        let print_open = msg.get_str("print") == Some("1");
        // A print body may target a file the user named on the command line,
        // which is not necessarily inside the workspace. Only accept the exact
        // path this session configured; the server cannot redirect it.
        let target = if print_open {
            match self.cfg.print_output.as_deref() {
                Some(expected) if Path::new(&path) == expected => Some(expected.to_path_buf()),
                _ => None,
            }
        } else {
            self.safe_workspace_path(&path)
        };
        if print_open && target.is_some() {
            // The resumable part owns the output now; release the fallback
            // append handle so the part can be renamed over the target.
            self.print_sink = None;
        }
        let expected_size = msg
            .get_str("fileSize")
            .or_else(|| msg.get_str("serverSize"))
            .and_then(|value| value.parse::<u64>().ok())
            // The size of the packed body says nothing about the file.
            .filter(|_| !packed);
        let expected_digest = msg.get_str("digest").unwrap_or("").to_string();
        // A resume part is only reusable when the server also provides the
        // exact size and digest it will verify at close. Resolve downloads
        // keep their separate acknowledgement flow.
        let negotiate_resume = self.download_resume
            && msg.get_str("resumeSupported") == Some("1")
            && msg.get_str("resolveAck") != Some("1");
        // A window writes a byte range rather than the advertised whole body,
        // so a partial part could not be verified against the file digest.
        // Negotiation still runs with offset zero because the server waits for
        // the reply once it advertises the capability.
        let want_resume = negotiate_resume
            && expected_size.is_some()
            && !expected_digest.is_empty()
            && !(print_open && self.cfg.print_range.is_some());
        let print_range = if print_open { self.cfg.print_range } else { None };
        let mut file = None;
        let mut temp = None;
        let mut bytes = 0u64;
        let mut md5 = None;
        let mut resumable = false;
        let changed = target.as_deref().filter(|target| {
            // The server says what the last sync put here; anything else is
            // local work. ponytail: a change made during the download is missed.
            // A reference server only says to leave writable files alone.
            let had = msg.get_str("haveDigest");
            (had.is_some() || msg.get_str("noclobber").is_some())
                && has_local_work(target, &[had.unwrap_or(""), expected_digest.as_str()])
        });
        if let Some(target) = changed {
            let advice = match msg.get_str("handle") {
                Some("resolve") => "resolve it again",
                Some("unshelve") => "move it away, or use unshelve -f to drop them",
                _ => "move it away, or use sync -f to drop them",
            };
            let message = format!(
                "fcc: {} has local changes and was not replaced; {advice}",
                target.display()
            );
            self.report(&message, true);
        }
        let changed = changed.is_some();
        let mut rejected = target.is_none() || changed;
        if rejected {
            // Nothing to prepare; the body is read and dropped.
        } else if let Some(target_path) = target.as_ref() {
            if target_path.is_dir() {
                rejected = true;
            } else if let Some(parent) = target_path.parent() {
                if fs::create_dir_all(parent).is_err() {
                    rejected = true;
                } else if want_resume {
                    let expected = expected_size.unwrap_or(0);
                    let part = download_part_path(target_path, expected, &expected_digest);
                    match open_resume_part(&part, expected) {
                        Ok((opened, offset, context)) => {
                            file = Some(opened);
                            temp = Some(part);
                            bytes = offset;
                            md5 = Some(context);
                            resumable = true;
                        }
                        Err(error) => {
                            let _ = fs::remove_file(&part);
                            rejected = true;
                            let message = format!("fcc: cannot prepare download for {path}: {error}");
                            self.report(&message, true);
                        }
                    }
                } else {
                    match create_download_temp(parent) {
                        Ok((opened, part)) => {
                            file = Some(opened);
                            temp = Some(part);
                        }
                        Err(_) => rejected = true,
                    }
                }
            } else {
                rejected = true;
            }
        }
        if md5.is_none() && file.is_some() {
            md5 = Some(md5::Context::new());
        }
        self.error |= changed;
        if rejected && !changed {
            self.error = true;
            let mut message = format!("fcc: refusing unsafe download path '{path}'");
            if self.safe_workspace_path(&path).is_none() {
                message.push_str(
                    ": it is outside the current folder and was not changed; if it belongs to \
                     this workspace, run the command from the workspace root, or keep a \
                     P4CONFIG file with P4CLIENT there",
                );
            }
            self.report(&message, true);
        }
        let progress_path = path.clone();
        let progress_total = expected_size
            .map(|value| format!("{value} bytes"))
            .unwrap_or_else(|| "unknown size".to_string());
        self.downloads.insert(
            handle.clone(),
            Download {
                path,
                perms,
                mtime,
                data: Vec::new(),
                diff_flags: None,
                file,
                temp,
                target,
                bytes,
                rejected,
                expected_size,
                expected_digest: expected_digest.clone(),
                md5,
                unpack: packed.then(|| flate2::write::GzDecoder::new(Vec::new())),
                ack_resolve: msg.get_str("resolveAck") == Some("1"),
                resumable,
                keep_part: resumable,
                print_range,
                print_skip: print_range.map_or(0, |range| range.offset),
                print_remaining: print_range.and_then(|range| range.size),
            },
        );
        self.progress(&format!("{progress_path}: downloading ({progress_total})"));
        if negotiate_resume {
            // Always answer a negotiated open, even when the local path was
            // rejected, so the server never waits for a reply that will not
            // come. A non-resumable open offers offset zero.
            let offset = if resumable { bytes } else { 0 };
            let mut request = Message::new();
            request
                .put("handle", handle.as_str())
                .put("offset", offset.to_string())
                .put("fileSize", expected_size.unwrap_or(0).to_string())
                .put("digest", expected_digest.as_str())
                .put("func", "client-ResumeFile");
            self.send(&request)?;
        }
        Ok(())
    }

    /// Apply the server's accepted offset. The server may reject a stale part
    /// and restart from zero; the local part is truncated to match before any
    /// new bytes are written.
    fn accept_download_resume(&mut self, msg: &Message) -> Result<(), String> {
        let handle = msg.get_str("handle").unwrap_or("dl");
        let Some(dl) = self.downloads.get_mut(handle) else {
            return Ok(());
        };
        if !dl.resumable {
            return Ok(());
        }
        let offset = msg
            .get_str("offset")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        let expected = dl.expected_size.unwrap_or(u64::MAX);
        if offset > dl.bytes || offset > expected {
            // The server resumed past the prefix we actually hold. Continuing
            // would silently assemble the wrong body, so stop the transfer.
            dl.rejected = true;
            dl.keep_part = false;
            self.error = true;
            let message = format!(
                "fcc: download resume rejected for {} (server offset {offset}, local {})",
                dl.path, dl.bytes
            );
            self.report(&message, true);
            return Ok(());
        }
        if offset == dl.bytes {
            return Ok(());
        }
        let Some(file) = dl.file.as_mut() else {
            return Ok(());
        };
        file.set_len(offset)
            .map_err(|error| format!("truncate {}: {error}", dl.path))?;
        let context = digest_prefix(file, offset)
            .map_err(|error| format!("read {}: {error}", dl.path))?;
        dl.md5 = Some(context);
        dl.bytes = offset;
        Ok(())
    }

    fn write_download(&mut self, msg: &Message) {
        let handle = msg.get_str("handle").unwrap_or("dl");
        if let (Some(dl), Some(data)) = (self.downloads.get_mut(handle), msg.get(b"data")) {
            if dl.rejected {
                return;
            }
            let data = if dl.print_range.is_some() {
                let Some((start, end)) =
                    window_bytes(&mut dl.print_skip, &mut dl.print_remaining, data)
                else {
                    return;
                };
                &data[start..end]
            } else {
                data
            };
            if let Some(file) = dl.file.as_mut() {
                if dl
                    .expected_size
                    .map(|expected| dl.bytes.saturating_add(data.len() as u64) > expected)
                    .unwrap_or(false)
                {
                    dl.rejected = true;
                    self.error = true;
                    let message = format!("fcc: {} exceeds the advertised size", dl.path);
                    self.report(&message, true);
                    return;
                }
                let written = match dl.unpack.as_mut() {
                    // Small steps, as a few bytes can unpack to a lot.
                    Some(unpack) => data.chunks(4096).try_for_each(|part| {
                        unpack.write_all(part)?;
                        take_unpacked(unpack, file, &mut dl.md5, &mut dl.bytes)
                    }),
                    None => file.write_all(data).map(|()| {
                        dl.bytes += data.len() as u64;
                        if let Some(context) = dl.md5.as_mut() {
                            context.consume(data);
                        }
                    }),
                };
                match written {
                    Ok(()) => {}
                    Err(error) => {
                        dl.rejected = true;
                        self.error = true;
                        let message = format!("fcc: write {}: {error}", dl.path);
                        self.report(&message, true);
                    }
                }
            } else {
                // Diff bodies stay in memory; bound them rather than letting a
                // hostile server exhaust the client.
                if let Err(message) = append_diff_body(&mut dl.data, data, max_diff_buffer()) {
                    dl.rejected = true;
                    self.error = true;
                    self.report(&message, true);
                }
            }
        }
        let update = self
            .downloads
            .get(handle)
            .map(|dl| (dl.path.clone(), dl.bytes, dl.expected_size));
        if let Some((path, bytes, total)) = update {
            let total = total
                .map(|value| format!("{value} bytes"))
                .unwrap_or_else(|| "unknown size".to_string());
            self.progress(&format!("{path}: {bytes}/{total}"));
        }
    }

    fn close_download(&mut self, msg: &Message) -> Result<(), String> {
        let handle = msg.get_str("handle").unwrap_or("dl").to_string();
        if let Some(mut dl) = self.downloads.remove(&handle) {
            let ack_resolve = dl.ack_resolve;
            // Until the file is in place.
            self.skipped = true;
            if dl.rejected {
                if let Some(temp) = dl.temp.take() {
                    let _ = fs::remove_file(temp);
                }
                if ack_resolve {
                    self.ack_resolve(false)?;
                }
                return Ok(());
            }
            if let Some(target) = dl.target.clone() {
                if let Some(mut file) = dl.file.take() {
                    if let Some(mut unpack) = dl.unpack.take() {
                        let ended = unpack.try_finish().and_then(|()| {
                            take_unpacked(&mut unpack, &mut file, &mut dl.md5, &mut dl.bytes)
                        });
                        if let Err(error) = ended {
                            self.error = true;
                            let message = format!("fcc: unpack {}: {error}", target.display());
                            self.report(&message, true);
                            if let Some(temp) = dl.temp.take() {
                                let _ = fs::remove_file(temp);
                            }
                            return Ok(());
                        }
                    }
                    file.sync_all()
                        .map_err(|e| format!("sync {}: {e}", target.display()))?;
                }
                // A print window writes only the selected byte range, so the
                // advertised file size and digest describe a body this command
                // intentionally did not store in full.
                let size_ok = dl.print_range.is_some()
                    || dl
                        .expected_size
                        .map(|expected| dl.bytes == expected)
                        .unwrap_or(true);
                let digest_ok = if dl.print_range.is_some() || dl.expected_digest.is_empty() {
                    true
                } else {
                    let actual = dl
                        .md5
                        .take()
                        .map(|context| format!("{:X}", context.compute()))
                        .unwrap_or_default();
                    actual.eq_ignore_ascii_case(&dl.expected_digest)
                };
                if !size_ok || !digest_ok {
                    if let Some(temp) = dl.temp.take() {
                        let _ = fs::remove_file(temp);
                    }
                    self.error = true;
                    let message = format!(
                        "fcc: download verification failed for {} (size {} / {})",
                        target.display(),
                        dl.bytes,
                        dl.expected_size.map(|v| v.to_string()).unwrap_or_else(|| "?".to_string())
                    );
                    self.report(&message, true);
                    if ack_resolve {
                        self.ack_resolve(false)?;
                    }
                    return Ok(());
                }
                // A resolve rewrites an open file, which keeps its mode.
                let mode = fs::metadata(&target)
                    .ok()
                    .filter(|meta| ack_resolve && !meta.permissions().readonly());
                if target.exists() {
                    set_perms(&target, "rw");
                }
                let written = if let Some(temp) = dl.temp.take() {
                    fs::rename(&temp, &target).map_err(|e| {
                        let _ = fs::remove_file(&temp);
                        format!("rename {}: {e}", target.display())
                    })
                } else {
                    fs::write(&target, &dl.data)
                        .map_err(|e| format!("write {}: {e}", target.display()))
                };
                match written {
                    Ok(()) => {
                        self.skipped = false;
                        match mode {
                            Some(meta) => drop(fs::set_permissions(&target, meta.permissions())),
                            None => set_perms(&target, &dl.perms),
                        }
                        if let Some(mtime) = dl.mtime {
                            set_mtime(&target, mtime);
                        }
                        let bytes = dl.bytes.max(dl.data.len() as u64);
                        self.received += bytes;
                        self.transferred.push(dl.path.clone());
                        self.transferred_bytes += bytes;
                        let message = format!("{}: complete ({bytes} bytes)", dl.path);
                        self.progress(&message);
                        if ack_resolve {
                            self.ack_resolve(true)?;
                        }
                    }
                    Err(error) => {
                        self.error = true;
                        let message = format!("fcc: {error}");
                        self.report(&message, true);
                        if ack_resolve {
                            self.ack_resolve(false)?;
                        }
                    }
                }
            } else {
                self.error = true;
                let message = format!("fcc: refusing unsafe server path '{}'", dl.path);
                self.report(&message, true);
                if ack_resolve {
                    self.ack_resolve(false)?;
                }
            }
        }
        Ok(())
    }

    fn open_merge(&mut self, msg: &Message) {
        let whole = (msg.func() == Some("client-OpenMerge2"))
            .then(|| msg.get_str("digest").unwrap_or("").to_string());
        let target = self.safe_workspace_path(msg.get_str("path").unwrap_or(""));
        self.merge = Some((target, Merge::new(whole, max_diff_buffer())));
    }

    /// Decide the received merge, put it in place, and tell the server.
    fn close_merge(&mut self, msg: &Message) -> Result<(), String> {
        // Some servers send their merge no matter what; it must not replace the user's.
        let how = match self.already_merged {
            true => "done",
            false => msg.get_str("mergeAuto").unwrap_or(""),
        };
        let done = match self.merge.take() {
            Some((Some(target), merge)) => settle_merge(&target, merge, how)
                .map_err(|error| format!("cannot resolve {}: {error}", target.display())),
            _ => Err("cannot resolve a file outside the current folder".to_string()),
        };
        let used = match done {
            Ok((line, used)) => {
                self.report(&line, false);
                used
            }
            Err(error) => {
                self.error = true;
                self.report(&format!("fcc: {error}"), true);
                None
            }
        };
        let answer = match used {
            Some(_) => msg.get_str("mergeConfirm").unwrap_or("dm-ResolvedFile"),
            None => msg.get_str("mergeDecline").unwrap_or("dm-ResolvedFailed"),
        };
        let mut reply = Message::new();
        reply
            .put("mergeHow", used.unwrap_or("skip"))
            .put("func", answer);
        echo(&mut reply, msg);
        self.send(&reply)
    }

    fn ack_resolve(&mut self, ok: bool) -> Result<(), String> {
        let mut ack = Message::new();
        ack.put("func", "client-ResolveAck")
            .put("status", if ok { "ok" } else { "error" })
            .put("handle", "resolve");
        self.send(&ack)
    }

    /// Lets the user fill in a form the server needs, such as a submit without a
    /// description.
    fn edit_data(&mut self, msg: &Message) -> Result<(), String> {
        let form = msg.get_str("data").unwrap_or("");
        let mut reply = Message::new();
        match self.ui.edit(form) {
            Ok(text) if text.trim().is_empty() || text == form => {
                self.error = true;
                self.report("fcc: the form was not changed; nothing was done", true);
                reply.put("func", msg.get_str("decline").unwrap_or("dm-AbortCommand"));
            }
            Ok(text) => {
                reply
                    .put("data", text)
                    .put("func", msg.get_str("confirm").unwrap_or(""));
            }
            Err(error) => {
                self.error = true;
                self.report(&format!("fcc: {error}"), true);
                reply.put("func", msg.get_str("decline").unwrap_or("dm-AbortCommand"));
            }
        }
        echo(&mut reply, msg);
        self.send(&reply)
    }

    /// Lets the server record a move. The caller of the command renames the file
    /// afterwards, as it does for a server that does not ask.
    fn answer_move(&mut self, msg: &Message) -> Result<(), String> {
        let local = |key| {
            let path = msg.get_str(key).unwrap_or("");
            self.safe_workspace_path(path)
                .ok_or_else(|| format!("'{path}' is outside the current folder"))
        };
        let ready = local("path").and_then(|from| {
            // Whether the target may be replaced is for the caller to say.
            crate::workspace::check_move(&from, &local("path2")?, true)
        });
        if let Err(error) = ready {
            self.error = true;
            self.report(&format!("fcc: not moved: {error}"), true);
            return Ok(());
        }
        let mut reply = Message::new();
        reply.put("func", msg.get_str("confirm").unwrap_or("dm-MoveFile"));
        echo(&mut reply, msg);
        self.send(&reply)
    }

    fn delete_local(&mut self, msg: &Message) {
        self.skipped = false;
        let named = msg.get_str("path").unwrap_or("");
        let failed = match self.safe_workspace_path(named) {
            None => Some(format!("'{named}' is outside the current folder")),
            Some(path) if msg.get_str("noclobber").is_some()
                && has_local_work(&path, &[msg.get_str("digest").unwrap_or("")]) => {
                Some(format!(
                    "{} has local changes and was not deleted; move it away to keep them",
                    path.display()
                ))
            }
            Some(path) => match fs::remove_file(&path).or_else(|error| {
                // Windows keeps read-only files.
                match cfg!(windows) && path.is_file() {
                    true => {
                        set_perms(&path, "rw");
                        fs::remove_file(&path)
                    }
                    false => Err(error),
                }
            }) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Some(format!("cannot delete {}: {error}", path.display()))
                }
                _ => None,
            },
        };
        if let Some(message) = failed {
            self.skipped = true;
            self.error = true;
            self.report(&format!("fcc: {message}"), true);
        }
    }

    fn chmod_local(&mut self, msg: &Message) {
        if let (Some(path), Some(perms)) = (msg.get_str("path"), msg.get_str("perms")) {
            if let Some(path) = self.safe_workspace_path(path) {
                let (_, executable) = wire_type(msg.get_str("type").unwrap_or(""));
                set_perms(&path, with_execute(perms, executable));
            }
        }
    }

    fn answer_check_file(&mut self, msg: &Message) -> Result<(), String> {
        let confirm = msg.get_str("confirm").unwrap_or("dm-OpenFile").to_string();
        let path = msg.get_str("path").unwrap_or("").to_string();
        let mut reply = Message::new();

        if confirm == "server-ReleaseFile" {
            let digest = msg.get_str("digest").unwrap_or("").to_string();
            let status = match self.safe_workspace_path(&path) {
                Some(safe) => match md5_file(&safe) {
                    Ok((_, actual)) if actual == digest => "same",
                    Ok(_) => "modified",
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => "missing",
                    Err(_) => "unreadable",
                },
                None => "unreadable",
            };
            reply
                .put("path", path.as_str())
                .put("type", msg.get_str("type").unwrap_or("000"))
                .put("handle", msg.get_str("handle").unwrap_or("revert"))
                .put("digest", digest.as_str())
                .put("status", status)
                .put("func2", msg.get_str("func2").unwrap_or(""))
                .put("confirm", confirm.as_str())
                .put("func", confirm.as_str());
        } else if confirm == "server-ResolveSafe" {
            // The server cannot inspect a remote workspace; hash the copy here
            // and report whether it still equals the recorded base revision.
            let digest = msg.get_str("digest").unwrap_or("").to_string();
            let status = match self.safe_workspace_path(&path) {
                Some(safe) => reconcile_status(&safe, &digest),
                None => "missing",
            };
            reply
                .put("path", path.as_str())
                .put("type", msg.get_str("type").unwrap_or("000"))
                .put("handle", msg.get_str("handle").unwrap_or("resolve"))
                .put("digest", digest.as_str())
                .put("status", status)
                .put("func2", msg.get_str("func2").unwrap_or(""))
                .put("confirm", confirm.as_str())
                .put("func", confirm.as_str());
        } else {
            let safe = self.safe_workspace_path(&path);
            let detected = safe
                .as_deref()
                .map(|path| detect_add_filetype_with(path, self.cfg.charset))
                .unwrap_or_else(|| "text".to_string());
            let meta = safe.as_ref().and_then(|safe| fs::metadata(safe).ok());
            let digest = msg.get_str("digest").unwrap_or("");
            let status = match (&safe, &meta) {
                // Any other word than these makes the server replace the file.
                (Some(safe), Some(_))
                    if !digest.is_empty() && reconcile_status(safe, digest) == "same" =>
                {
                    "same"
                }
                (_, Some(_)) => "exists",
                _ => "missing",
            };
            let size = meta.map(|m| m.len()).unwrap_or(0);
            reply
                .put("path", path.as_str())
                .put("type", msg.get_str("type").unwrap_or(&detected))
                .put("fileType", detected.as_str())
                .put("fileSize", size.to_string())
                .put("status", status)
                .put("func2", msg.get_str("func2").unwrap_or(""))
                .put("workRec", msg.get(b"workRec").unwrap_or_default())
                .put("sendFileSize", "")
                .put("ignore", "")
                .put("diffFlags", msg.get_str("diffFlags").unwrap_or(""))
                .put("confirm", confirm.as_str())
                .put("func", confirm.as_str());
        }
        echo(&mut reply, msg);
        self.send(&reply)
    }

    fn send_file(&mut self, msg: &Message) -> Result<(), String> {
        let path = msg.get_str("path").unwrap_or("").to_string();
        let handle = msg.get_str("handle").unwrap_or("submit").to_string();
        let open = msg.get_str("open").unwrap_or("dm-LbrOpen").to_string();
        let write = msg.get_str("write").unwrap_or("lbr-WriteFile").to_string();
        let confirm = msg.get_str("confirm").unwrap_or("dm-SubmitFile").to_string();
        // Only ask for an offset when the server explicitly advertises
        // support. A reference server sends no reply and must not be waited on.
        let resume_supported = msg.get_str("resumeSupported") == Some("1");
        let Some(safe_path) = self.safe_workspace_path(&path) else {
            self.error = true;
            let message = format!("fcc: refusing path outside the workspace: {path}");
            self.report(&message, true);
            let mut abort = Message::new();
            abort.put("func", "dm-AbortCommand");
            return self.send(&abort);
        };
        let (size, digest) = match md5_file(&safe_path) {
            Ok(value) => value,
            Err(error) => return self.abort_unreadable(&path, &error.to_string()),
        };
        self.progress(&format!("{path}: uploading ({size} bytes)"));

        let mut opened = Message::new();
        opened
            .put("path", path.as_str())
            .put("handle", handle.as_str())
            .put("func2", msg.get_str("func2").unwrap_or(""))
            .put("type", msg.get_str("type").unwrap_or("000"))
            .put("perms", msg.get_str("perms").unwrap_or("ro"))
            .put("depotRec", msg.get(b"depotRec").unwrap_or_default())
            .put("workRec", msg.get(b"workRec").unwrap_or_default())
            .put("open", open.as_str())
            .put("write", write.as_str())
            .put("confirm", confirm.as_str())
            .put("decline", msg.get_str("decline").unwrap_or("lbr-ForsakeFile"));
        if resume_supported {
            opened
                .put("resume", "1")
                .put("fileSize", size.to_string())
                .put("digest", digest.as_str());
        }
        opened.put("func", open.as_str());
        echo(&mut opened, msg);
        self.send(&opened)?;

        let mut offset = 0u64;
        if resume_supported {
            let reply = self.read_open_reply()?;
            offset = reply
                .get_str("offset")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0)
                .min(size);
        }

        if size == 0 {
            let mut body = Message::new();
            body.put("data", b"".as_slice())
                .put("handle", handle.as_str())
                .put("func", write.as_str());
            self.send(&body)?;
        } else if offset < size {
            let mut file = match fs::File::open(&safe_path) {
                Ok(file) => file,
                Err(error) => return self.abort_unreadable(&path, &error.to_string()),
            };
            if offset > 0 {
                if let Err(error) = file.seek(SeekFrom::Start(offset)) {
                    return self.abort_unreadable(&path, &error.to_string());
                }
            }
            let mut remaining = size - offset;
            let mut buffer = vec![0u8; UPLOAD_CHUNK];
            while remaining > 0 {
                let want = remaining.min(UPLOAD_CHUNK as u64) as usize;
                let mut filled = 0usize;
                while filled < want {
                    match file.read(&mut buffer[filled..want]) {
                        Ok(0) => break,
                        Ok(read) => filled += read,
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                            continue;
                        }
                        Err(error) => {
                            return self.abort_unreadable(&path, &error.to_string());
                        }
                    }
                }
                if filled == 0 {
                    break;
                }
                let mut body = Message::new();
                body.put("data", &buffer[..filled])
                    .put("handle", handle.as_str())
                    .put("func", write.as_str());
                self.send(&body)?;
                remaining -= filled as u64;
            }
        }

        let mut done = Message::new();
        done.put("data", b"".as_slice())
            .put("path", path.as_str())
            .put("fileSize", size.to_string())
            .put("digest", digest.as_str())
            .put("type", msg.get_str("type").unwrap_or("000"))
            .put("perms", msg.get_str("perms").unwrap_or("ro"))
            .put("handle", handle.as_str())
            .put("func2", msg.get_str("func2").unwrap_or(""))
            .put("depotRec", msg.get(b"depotRec").unwrap_or_default())
            .put("workRec", msg.get(b"workRec").unwrap_or_default())
            .put("open", open.as_str())
            .put("write", write.as_str())
            .put("confirm", confirm.as_str())
            .put("decline", msg.get_str("decline").unwrap_or("lbr-ForsakeFile"))
            .put("func", confirm.as_str());
        if let Some(secs) = fs::metadata(&safe_path)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
        {
            // The server keeps this only for a `+m` head, where it restores the
            // submitted timestamp on the next sync.
            done.put("modTime", secs.to_string());
            done.put("time", secs.to_string());
        }
        echo(&mut done, msg);
        self.send(&done)?;
        self.progress(&format!("{path}: uploaded ({size} bytes)"));
        self.uploaded.push(path);
        let kept = msg.get_str("perms").is_some_and(|perms| perms.starts_with("ro"));
        if kept && handle == "submit" {
            self.settled.push(safe_path);
        }
        self.uploaded_bytes += size;
        Ok(())
    }

    fn abort_unreadable(&mut self, path: &str, error: &str) -> Result<(), String> {
        self.error = true;
        let message = format!("fcc: cannot read {path}: {error}");
        self.report(&message, true);
        let mut abort = Message::new();
        abort.put("func", "dm-AbortCommand");
        self.send(&abort)
    }

    /// Wait for the server's `dm-LbrOpen`/`dm-ShelveOpen` resume reply while
    /// handling protocol chatter that may arrive first. There is no limit on
    /// that chatter: a large submit queues every later file before this reply.
    fn read_open_reply(&mut self) -> Result<Message, String> {
        loop {
            self.check_cancelled()?;
            let msg = match decode(&mut self.conn) {
                Ok(Some(msg)) => msg,
                Ok(None) if self.cancelled() => {
                    return Err(net::cancelled_message());
                }
                Ok(None) => return Err("server closed the connection".to_string()),
                Err(error) => return Err(self.read_error(error)),
            };
            if self.cfg.verbose {
                self.ui
                    .debug(&format!("<- {}", msg.func().unwrap_or("(none)")));
            }
            let func = msg.func().unwrap_or("").to_string();
            match func.as_str() {
                "dm-LbrOpen" | "dm-ShelveOpen" => return Ok(msg),
                "release" => return Err("server released the upload".to_string()),
                "client-Message" => self.show_message(&msg),
                "client-OutputText" | "client-OutputBinary" => {
                    if let Some(data) = msg.get(b"data") {
                        self.emit_output(data);
                    }
                }
                "flush1" => self.answer_flush(&msg)?,
                "flush2" | "client-Stats" => {}
                // A multi-file submit sends every client-SendFile up front.
                // Keep later files queued for drive instead of dropping them.
                other if other.starts_with("client-") => {
                    self.deferred.push_back(msg);
                }
                other => {
                    if self.cfg.verbose {
                        self.ui.debug(&format!(
                            "fcc: ignoring {other} while awaiting upload offset"
                        ));
                    }
                }
            }
        }
    }

    fn answer_ack(&mut self, msg: &Message) -> Result<(), String> {
        let confirm = msg.get_str("confirm").unwrap_or("").to_string();
        let func = match confirm.as_str() {
            "dm-CommitSubmit" => "dm-CommitSubmit",
            "dm-TookFile" => "dm-TookFile",
            "dm-ReleaseFile" => "dm-ReleaseFile",
            "dm-OpenFile" => "dm-OpenFile",
            // The reference server asks with `server-UndoFile` after an undo.
            other if other.starts_with("dm-") || other.starts_with("server-") => other,
            _ => return Ok(()),
        };
        // A reference server takes silence to mean that it was not done. One that
        // counts the answers names a `decline` or is a ForceCraft server.
        let done = matches!(func, "dm-TookFile" | "dm-OpenFile" | "dm-ResolvedFile" | "server-UndoFile");
        if done
            && !self.download_resume
            && msg.get_str("decline").is_none()
            && std::mem::take(&mut self.skipped)
        {
            return Ok(());
        }
        let func = match msg.get_str("decline") {
            Some("dm-SkippedFile") if std::mem::take(&mut self.skipped) => "dm-SkippedFile",
            Some("dm-UnshelveFileFailed") if std::mem::take(&mut self.skipped) => {
                "dm-UnshelveFileFailed"
            }
            Some("dm-IntegFileFailed") if std::mem::take(&mut self.skipped) => "dm-IntegFileFailed",
            _ => func,
        };

        let mut reply = Message::new();
        for (key, value) in &msg.fields {
            if key == b"func" {
                continue;
            }
            reply.put(key.clone(), value.clone());
        }
        if func == "dm-CommitSubmit" {
            reply.put("os", "UNIX");
            // The reply itself is the commit request. Record it before the
            // write: a socket shutdown can race the last frame, and the server
            // may already have applied the commit.
            self.commit_requested = msg
                .get_str("changeNo")
                .and_then(|value| value.parse::<u32>().ok());
        }
        if func == "dm-TookFile" {
            reply.put("syncTime", crate::now_secs().to_string());
        }
        reply.put("func", func);
        self.send(&reply)
    }

    // Local `p4 diff`: the server ships its revision, and the client diffs it
    // against the workspace file. Stored under the "diff" handle.
    fn open_diff(&mut self, msg: &Message) {
        let handle = msg.get_str("handle").unwrap_or("diff").to_string();
        let path = msg.get_str("path").unwrap_or("").to_string();
        self.downloads.insert(
            handle,
            Download {
                path,
                perms: "ro".to_string(),
                mtime: None,
                data: Vec::new(),
                diff_flags: Some(msg.get_str("diffFlags").unwrap_or("").to_string()),
                file: None,
                temp: None,
                target: None,
                bytes: 0,
                rejected: false,
                expected_size: None,
                expected_digest: String::new(),
                md5: None,
                unpack: None,
                ack_resolve: false,
                resumable: false,
                keep_part: false,
                print_range: None,
                print_skip: 0,
                print_remaining: None,
            },
        );
    }

    fn write_diff(&mut self, msg: &Message) {
        let handle = msg.get_str("handle").unwrap_or("diff");
        if let (Some(dl), Some(data)) = (self.downloads.get_mut(handle), msg.get(b"data")) {
            if dl.rejected {
                return;
            }
            if let Err(message) = append_diff_body(&mut dl.data, data, max_diff_buffer()) {
                dl.rejected = true;
                self.error = true;
                self.report(&message, true);
            }
        }
    }

    fn close_diff(&mut self, msg: &Message) {
        let handle = msg.get_str("handle").unwrap_or("diff").to_string();
        if let Some(dl) = self.downloads.remove(&handle) {
            if dl.rejected {
                return;
            }
            let local = self
                .safe_workspace_path(&dl.path)
                .filter(|safe| fs::metadata(safe).map(|m| m.len() <= 16 * 1024 * 1024).unwrap_or(false))
                .and_then(|safe| fs::read(safe).ok())
                .unwrap_or_default();
            let unified = dl.diff_flags.as_deref() == Some("u");
            // The server's header names the depot revision first and the
            // workspace file second, so the depot revision is the old side.
            // Keep the raw bytes so binary detection is not hidden by a lossy
            // text conversion.
            let rendered = diff_bytes(&dl.data, &local, unified);
            self.emit_data_frame(rendered.as_bytes());
        }
    }

    fn answer_reconcile_edit(&mut self, msg: &Message) -> Result<(), String> {
        let path = msg.get_str("path").unwrap_or("").to_string();
        let digest = msg.get_str("digest").unwrap_or("").to_string();
        self.tracked.push(path.clone());
        // Stream the digest: a large tracked file must not be reported as
        // "missing", which the server would turn into a delete.
        let status = match self.safe_workspace_path(&path) {
            Some(safe) => reconcile_status(&safe, &digest),
            // Outside the scanned directory, as when reconcile runs in a
            // subfolder. "missing" would open the file for delete.
            None => "same",
        };
        let mut reply = Message::new();
        reply
            .put("path", path.as_str())
            .put("digest", digest.as_str())
            .put("status", status)
            .put("type", msg.get_str("type").unwrap_or("000"))
            .put("handle", msg.get_str("handle").unwrap_or("reconcile"))
            .put("index", msg.get_str("index").unwrap_or("0"))
            .put("count", msg.get_str("count").unwrap_or("0"))
            .put("func2", msg.get_str("func2").unwrap_or(""))
            .put("confirm", msg.get_str("confirm").unwrap_or("server-ReconcileFile"))
            .put("func", "server-ReconcileFile");
        echo(&mut reply, msg);
        self.send(&reply)
    }

    fn answer_reconcile_add(&mut self, msg: &Message) -> Result<(), String> {
        let requested = msg
            .get_str("dir")
            .filter(|d| !d.is_empty())
            .unwrap_or(&self.cfg.cwd)
            .to_string();
        let Some(dir_path) = self.safe_workspace_path(&requested) else {
            let mut reply = Message::new();
            reply
                .put("dir", requested.as_str())
                .put("handle", msg.get_str("handle").unwrap_or("reconcile"))
                .put("func2", msg.get_str("func2").unwrap_or(""))
                .put("confirm", msg.get_str("confirm").unwrap_or("server-ReconcileAdds"))
                .put("func", "server-ReconcileAdds");
            echo(&mut reply, msg);
            return self.send(&reply);
        };
        let dir = dir_path.to_string_lossy().into_owned();
        let mut files = Vec::new();
        collect_files(&dir_path, &mut files);
        // A scan for add, reconcile or status must not propose files excluded by
        // the workspace ignore files.
        self.cfg.ignore_rules.retain_included(&mut files);
        let tracked: std::collections::HashSet<String> = self.tracked.iter().cloned().collect();
        let skip_tickets = self.cfg.tickets.to_string_lossy().into_owned();
        let skip_trust = self.cfg.trust.to_string_lossy().into_owned();
        files.retain(|f| !tracked.contains(f) && *f != skip_tickets && *f != skip_trust);
        files.sort();
        // After the filters: files that are never sent must not use up the limit.
        let found = files.len();
        if found > MAX_RECONCILE_ADDS {
            files.truncate(MAX_RECONCILE_ADDS);
            self.report(
                &format!(
                    "fcc: {found} untracked files found, only the first {MAX_RECONCILE_ADDS} \
                     were handled; submit or remove those, then run this again"
                ),
                true,
            );
        }

        let mut reply = Message::new();
        for (i, file) in files.iter().enumerate() {
            reply.put(format!("file{i}"), file.as_str());
            reply.put(
                format!("type{i}"),
                detect_local_filetype_with(Path::new(file), self.cfg.charset).as_str(),
            );
        }
        reply
            .put("dir", dir.as_str())
            .put("handle", msg.get_str("handle").unwrap_or("reconcile"))
            .put("func2", msg.get_str("func2").unwrap_or(""))
            .put("confirm", msg.get_str("confirm").unwrap_or("server-ReconcileAdds"))
            .put("func", "server-ReconcileAdds");
        echo(&mut reply, msg);
        self.send(&reply)
    }
}

/// Whether a body of this wire type is sent as gzip, and whether the file is
/// executable. The three hex digits are: binary 1 and executable 2, line
/// endings, and packing.
fn wire_type(kind: &str) -> (bool, bool) {
    let digits = kind.as_bytes();
    let first = digits.first().and_then(|digit| (*digit as char).to_digit(16));
    (
        digits.len() == 3 && digits[2] == b'1',
        digits.len() == 3 && first.is_some_and(|digit| digit & 2 != 0),
    )
}

fn with_execute(perms: &str, executable: bool) -> &str {
    match perms {
        "ro" if executable => "rox",
        "rw" if executable => "rwx",
        _ => perms,
    }
}

/// Moves what has been unpacked so far into `file`.
fn take_unpacked(
    unpack: &mut flate2::write::GzDecoder<Vec<u8>>,
    file: &mut fs::File,
    md5: &mut Option<md5::Context>,
    bytes: &mut u64,
) -> std::io::Result<()> {
    let ready = std::mem::take(unpack.get_mut());
    file.write_all(&ready)?;
    *bytes += ready.len() as u64;
    if let Some(context) = md5.as_mut() {
        context.consume(&ready);
    }
    Ok(())
}

/// Decides `merge` for `target` and writes the result. Returns the line about
/// the comparison and how it was settled, or `None` if it was not.
fn settle_merge(
    target: &Path,
    merge: Merge,
    how: &str,
) -> Result<(String, Option<&'static str>), String> {
    let say = |error: std::io::Error| error.to_string();
    let (_, local) = md5_file(target).map_err(say)?;
    let (line, decision) = merge.finish(how, &local)?;
    let used = match decision {
        Decision::Skip => None,
        Decision::Keep(used) => Some(used),
        Decision::Write(used, body) => {
            let mode = fs::metadata(target).map_err(say)?.permissions();
            let parent = target.parent().ok_or("it has no folder")?;
            let (mut file, temp) = create_download_temp(parent).map_err(say)?;
            let written = file
                .write_all(&body)
                .and_then(|()| file.sync_all())
                .and_then(|()| fs::set_permissions(&temp, mode))
                .and_then(|()| fs::rename(&temp, target));
            if let Err(error) = written {
                let _ = fs::remove_file(&temp);
                return Err(error.to_string());
            }
            Some(used)
        }
    };
    Ok((line, used))
}

/// Adds what `reply` does not answer itself from the request `msg`. The
/// reference server keeps no state between the two; it expects its own back.
fn echo(reply: &mut Message, msg: &Message) {
    for (key, value) in &msg.fields {
        if reply.get(key).is_none() {
            reply.put(key.clone(), value.clone());
        }
    }
}

/// Response to the ticket challenge: `MD5(MD5(challenge + ticket) + daddr)`, both
/// in uppercase hex. The server derives the expected value from the ticket and the
/// fresh per-connection challenge, so this is replay-resistant as long as the
/// challenge is unique.
///
/// `daddr` is the address this client connected to, so an answer passed on by
/// another server is of no use there.
pub fn ticket_response(ticket: &str, challenge: &str, daddr: &str) -> String {
    let first = md5_hex(format!("{challenge}{ticket}").as_bytes());
    md5_hex(format!("{first}{daddr}").as_bytes())
}

pub fn md5_hex(data: &[u8]) -> String {
    md5::compute(data)
        .0
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

/// Resolve a server-supplied path only when it stays inside the workspace
/// root. This blocks a malicious/compromised server from writing, deleting,
/// chmodding, hashing or uploading arbitrary local files.
pub(crate) fn safe_local_in(root: &Path, path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return None;
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let root = root.canonicalize().ok()?;
    // If the target exists, canonicalize it so a symlink to an outside file is
    // rejected rather than followed by write/delete/chmod.
    if path.exists() {
        let full = path.canonicalize().ok()?;
        return full.starts_with(&root).then_some(full);
    }
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return None;
        }
    }
    // Canonicalize the nearest existing ancestor so symlinked intermediates
    // cannot escape the root.
    let mut ancestor = path.parent()?;
    while !ancestor.exists() {
        ancestor = ancestor.parent()?;
    }
    let ancestor = ancestor.canonicalize().ok()?;
    if !ancestor.starts_with(&root) {
        return None;
    }
    let relative = path.strip_prefix(&ancestor).ok()?;
    Some(ancestor.join(relative))
}

/// Whether a writable file is there that is none of the `known` versions.
fn has_local_work(path: &Path, known: &[&str]) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.permissions().readonly() {
        return false;
    }
    // A file that cannot be read may hold anything.
    md5_file(path).map_or(true, |(_, digest)| {
        !known.iter().any(|known| known.eq_ignore_ascii_case(&digest))
    })
}

fn set_perms(path: &Path, perms: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = match perms {
            "rw" => 0o644,
            "rwx" => 0o755,
            "rox" => 0o555,
            _ => 0o444,
        };
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    set_readonly(path, !perms.starts_with("rw"));
}

/// Takes away or gives back only the right to write.
fn set_readonly(path: &Path, readonly: bool) {
    if let Ok(meta) = fs::metadata(path) {
        let mut mode = meta.permissions();
        mode.set_readonly(readonly);
        let _ = fs::set_permissions(path, mode);
    }
}

/// Split a type into its base and modifier string. Legacy aliases keep working
/// on the wire, so the client expands the same aliases the server stores in
/// canonical form before it looks at permissions or modification time.
fn type_parts(kind: &str) -> (String, String) {
    let (raw_base, raw_modifiers) = match kind.split_once('+') {
        Some((base, modifiers)) => (base, modifiers),
        None => (kind, ""),
    };
    let lower = raw_base.to_ascii_lowercase();
    let (base, implied) = match lower.as_str() {
        "xtext" => ("text", "x"),
        "ktext" => ("text", "k"),
        "kxtext" => ("text", "kx"),
        "ctext" => ("text", "C"),
        "cxtext" => ("text", "Cx"),
        "ltext" => ("text", "F"),
        "xltext" => ("text", "Fx"),
        "xbinary" => ("binary", "x"),
        "ubinary" => ("binary", "F"),
        "uxbinary" => ("binary", "Fx"),
        "tempobj" => ("binary", "FSw"),
        "ctempobj" => ("binary", "Sw"),
        "xtempobj" => ("binary", "FSwx"),
        "uresource" => ("resource", "F"),
        "xunicode" => ("unicode", "x"),
        "xutf16" => ("utf16", "x"),
        "xutf16be" => ("utf16be", "x"),
        "xutf16le" => ("utf16le", "x"),
        "xutf32" => ("utf32", "x"),
        "xutf32be" => ("utf32be", "x"),
        "xutf32le" => ("utf32le", "x"),
        _ => (raw_base, ""),
    };
    (base.to_string(), format!("{implied}{raw_modifiers}"))
}

/// Modifier string of a type after alias expansion.
fn type_modifiers(kind: &str) -> String {
    type_parts(kind).1
}

/// Workspace permissions implied by `+w` and `+x`.
fn perms_for_type(kind: &str) -> &'static str {
    let modifiers = type_modifiers(kind);
    match (modifiers.contains('w'), modifiers.contains('x')) {
        (true, true) => "rwx",
        (false, true) => "rox",
        (true, false) => "rw",
        (false, false) => "ro",
    }
}

fn type_preserves_modtime(kind: &str) -> bool {
    type_modifiers(kind).contains('m')
}

/// Set a file's modification time. Best-effort: a failure to restore `+m`
/// must not fail the transfer that already wrote and verified the bytes.
fn set_mtime(path: &Path, secs: i64) {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(raw) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return;
        };
        let times = [
            libc::timespec {
                tv_sec: secs as libc::time_t,
                tv_nsec: 0,
            },
            libc::timespec {
                tv_sec: secs as libc::time_t,
                tv_nsec: 0,
            },
        ];
        // SAFETY: `raw` is a valid NUL-terminated path and `times` points to
        // two initialized timespecs for the duration of the call.
        unsafe {
            libc::utimensat(libc::AT_FDCWD, raw.as_ptr(), times.as_ptr(), 0);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, secs);
    }
}

/// Determine the file type to propose for an untyped add or reconcile entry.
/// The first 1 KiB is inspected: a NUL or invalid UTF-8 marks binary storage,
/// and the Unix execute bit adds `+x`. The result is deterministic for the
/// same file bytes and mode.
#[cfg(test)]
fn detect_local_filetype(path: &Path) -> String {
    detect_local_filetype_with(path, Charset::Utf8)
}

fn detect_local_filetype_with(path: &Path, charset: Charset) -> String {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(_) => return "text".to_string(),
    };
    if meta.file_type().is_symlink() {
        return "symlink".to_string();
    }
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return "text".to_string(),
    };
    let mut prefix = [0u8; 1024];
    let mut read = 0usize;
    while read < prefix.len() {
        match std::io::Read::read(&mut file, &mut prefix[read..]) {
            Ok(0) | Err(_) => break,
            Ok(filled) => read += filled,
        }
    }
    let sample = &prefix[..read];
    let binary = sample.contains(&0)
        || match charset {
            Charset::Utf8 => std::str::from_utf8(sample).is_err(),
            Charset::Iso8859_1 => false,
        };
    let mut kind = if binary { "binary" } else { "text" }.to_string();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 != 0 {
            kind.push_str("+x");
        }
    }
    kind
}

/// Type reported for an automatic add. The text/binary shape is detected from
/// the bytes, but the local executable bit is not folded into the revision
/// type: a plain add keeps the file read-only after sync, and only an explicit
/// type request (`-t`) or a typemap row can make the depot copy executable.
fn detect_add_filetype_with(path: &Path, charset: Charset) -> String {
    let detected = detect_local_filetype_with(path, charset);
    match detected.split_once('+') {
        Some((base, _)) => base.to_string(),
        None => detected,
    }
}

#[cfg(test)]
fn detect_add_filetype(path: &Path) -> String {
    detect_add_filetype_with(path, Charset::Utf8)
}

/// Find an opening `%'` that begins a quoted literal block. A `%'` that is
/// actually the trailing quote of a `'%key%'` substitution (preceded by the
/// key name) is not a literal opener, and an opener must have a `'%` closer.
fn literal_block_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(index) = text[from..].find("%'") {
        let position = from + index;
        let unquoted = position == 0 || {
            let previous = bytes[position - 1];
            !(previous.is_ascii_alphanumeric() || previous == b'_')
        };
        if unquoted && text[position + 2..].contains("'%") {
            return Some(position);
        }
        from = position + 1;
    }
    None
}

/// Render a server format string: `%key%` substitutions and `[one|many]`
/// plural groups. A group uses its single-value form when the first
/// substitution inside it is present and non-empty, and the alternative form
/// when it is absent or empty. That is why `"[%argc% - no|No] such stream."`
/// renders as `"No such stream."` with no argument and
/// `"name - no such stream."` with one.
pub fn render(fmt: &str, msg: &Message) -> String {
    let mut out = String::new();
    let mut rest = fmt;
    loop {
        // Quoted literal blocks (`%'...'%`) may contain brackets, pipes, and
        // percent signs that are not format syntax (for example the dbstat and
        // grep usage text). Detect them before bracket groups so their content
        // is emitted verbatim.
        let literal = literal_block_start(rest);
        let bracket = rest.find('[');
        if let (Some(start), bracket) = (literal, bracket) {
            if bracket.map(|b| start < b).unwrap_or(true) {
                out.push_str(&substitute(&rest[..start], msg));
                let after = &rest[start + 2..];
                let Some(end) = after.find("'%") else {
                    out.push_str(&substitute(&rest[start..], msg));
                    return out;
                };
                out.push_str(&after[..end]);
                rest = &after[end + 2..];
                continue;
            }
        }
        let Some(start) = bracket else {
            out.push_str(&substitute(rest, msg));
            return out;
        };
        out.push_str(&substitute(&rest[..start], msg));
        let after = &rest[start + 1..];
        let Some(end) = after.find(']') else {
            out.push_str(&substitute(&rest[start..], msg));
            return out;
        };
        let body = &after[..end];
        let chosen = match body.split_once('|') {
            Some((one, many)) if first_value_empty(one, msg) => many,
            Some((one, _)) => one,
            None if first_value_empty(body, msg) => "",
            None => body,
        };
        out.push_str(&substitute(chosen, msg));
        rest = &after[end + 1..];
    }
}

/// True when the first `%key%` in `template` is absent or empty. Templates
/// without a substitution always keep their single-value form.
fn first_value_empty(template: &str, msg: &Message) -> bool {
    let Some(start) = template.find('%') else {
        return false;
    };
    let after = &template[start + 1..];
    let Some(end) = after.find('%') else {
        return false;
    };
    let key = after[..end].trim_matches('\'');
    match msg.get(key.as_bytes()) {
        Some(value) => value.is_empty(),
        None => true,
    }
}

fn substitute(template: &str, msg: &Message) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push('%');
            out.push_str(after);
            return out;
        };
        let key = &after[..end];
        let key = key
            .strip_prefix('\'')
            .and_then(|k| k.strip_suffix('\''))
            .unwrap_or(key);
        match msg.get(key.as_bytes()) {
            Some(value) => out.push_str(&String::from_utf8_lossy(value)),
            None => {
                // A missing substitution is left visible, which makes protocol
                // mismatches easy to spot instead of silently empty.
                out.push('%');
                out.push_str(key);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Recursively collect regular files under `dir`, skipping hidden entries and
/// symbolic links. Used by `status`, `reconcile`, and `clean`.
/// One reply carries every new file of a scan, and the server reads no more
/// than this many from it.
const MAX_RECONCILE_ADDS: usize = 10_000;

fn collect_files(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files(&path, out);
        } else if meta.is_file() {
            out.push(path.to_string_lossy().into_owned());
        }
    }
}

/// The reference client's whole-output refusal for a binary pair.
const BINARY_DIFF_REASON: &str = "(... files differ ...)\n";

/// Binary data has no line structure to show. NUL bytes and invalid UTF-8 are
/// the signals available on this side of the diff protocol.
fn is_binary_diff(data: &[u8]) -> bool {
    data.contains(&0) || std::str::from_utf8(data).is_err()
}

/// Render a p4-style diff from the raw sides. Binary pairs refuse with the
/// reference reason instead of lossy text.
fn diff_bytes(old: &[u8], new: &[u8], unified: bool) -> String {
    if old == new {
        return String::new();
    }
    if is_binary_diff(old) || is_binary_diff(new) {
        return BINARY_DIFF_REASON.to_string();
    }
    let old = String::from_utf8_lossy(old);
    let new = String::from_utf8_lossy(new);
    diff_text(&old, &new, unified)
}

/// Sink for the short-lived nested session that reads a stream specification.
struct NullUi;

impl Ui for NullUi {
    fn line(&mut self, _text: &str, _error: bool) {}
    fn text(&mut self, _data: &[u8]) {}
    fn debug(&mut self, _text: &str) {}
    fn password(&mut self, _prompt: &str) -> Result<String, String> {
        Ok(String::new())
    }
}

/// Apply the stream defaults to a workspace save. The lookup is injected so
/// the validation branches stay testable without a server.
fn stream_aware_input<F>(spec: &str, client: &str, mut fetch: F) -> Result<String, String>
where
    F: FnMut(&str) -> Result<String, String>,
{
    let Some(stream) = spec_field(spec, "Stream") else {
        return Ok(spec.to_string());
    };
    let stream = stream.trim();
    if stream.is_empty() {
        return Ok(spec.to_string());
    }
    if !valid_stream_name(stream) {
        return Err(format!(
            "Stream '{stream}' is not a depot path such as //depot/main."
        ));
    }
    let stream_spec = fetch(stream)?;
    // `stream -o` renders a template for a name it does not know. A saved
    // stream always carries Update; the template does not.
    if spec_field(&stream_spec, "Update").is_none() {
        return Err(format!("Stream '{stream}' doesn't exist."));
    }
    apply_stream_view(client, spec, &stream_spec)
        .map_err(|error| format!("Stream '{stream}' cannot supply a workspace view: {error}"))
}

/// One field from a spec form, including indented continuation lines.
fn spec_field(data: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    let mut lines = data.lines();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix(&prefix) {
            let first = rest.trim();
            if !first.is_empty() {
                return Some(first.to_string());
            }
            let mut parts = Vec::new();
            for next in lines.by_ref() {
                if next.starts_with('\t') || next.starts_with("    ") {
                    parts.push(next.trim().to_string());
                } else if next.trim().is_empty() {
                    continue;
                } else {
                    break;
                }
            }
            return Some(parts.join("\n"));
        }
    }
    None
}

/// A stream name is a depot path with at least one component below it.
fn valid_stream_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("//") else {
        return false;
    };
    let components: Vec<&str> = rest.split('/').collect();
    components.len() >= 2
        && components.iter().all(|component| {
            !component.is_empty()
                && *component != "."
                && *component != ".."
                && *component != "..."
                && !component.chars().any(|c| {
                    c.is_whitespace()
                        || c.is_control()
                        || matches!(c, '@' | '#' | '*' | '%' | '"' | '\\')
                })
        })
}

fn trim_dots(path: &str) -> &str {
    path.trim_matches(|c| c == '.' || c == '/')
}

/// Build workspace view lines from a stream specification. The mapping follows
/// the same share/import/exclude meaning the server uses when it rebuilds a
/// stream client view at run time, so the saved view and the live view agree.
fn stream_view_lines(client: &str, stream_spec: &str) -> Result<Vec<String>, String> {
    let stream = spec_field(stream_spec, "Stream").unwrap_or_default();
    if stream.is_empty() {
        return Err("the stream specification has no Stream field".to_string());
    }
    let parent = spec_field(stream_spec, "Parent").unwrap_or_else(|| "none".to_string());
    let paths = spec_field(stream_spec, "Paths")
        .ok_or_else(|| "the stream specification has no Paths field".to_string())?;
    let mut view = Vec::new();
    let mut mapped = false;
    for line in paths.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let kind = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        match kind {
            "share" | "isolate" => {
                let sub = trim_dots(path);
                let depot = if sub.is_empty() {
                    format!("{stream}/...")
                } else {
                    format!("{stream}/{sub}/...")
                };
                let client_path = if sub.is_empty() {
                    format!("//{client}/...")
                } else {
                    format!("//{client}/{sub}/...")
                };
                view.push(format!("{depot} {client_path}"));
                mapped = true;
            }
            "import" | "import+" => {
                let source = if path == "..." || path.is_empty() {
                    let base = if parent.is_empty() || parent == "none" {
                        stream.clone()
                    } else {
                        parent.clone()
                    };
                    format!("{base}/...")
                } else {
                    path.to_string()
                };
                let source = if source.ends_with("...") {
                    source
                } else {
                    format!("{source}/...")
                };
                let explicit = trim_dots(target);
                let sub = if explicit.is_empty() {
                    source
                        .trim_start_matches("//")
                        .split_once('/')
                        .map(|(_, rest)| trim_dots(rest).to_string())
                        .unwrap_or_default()
                } else {
                    explicit.to_string()
                };
                let client_path = if sub.is_empty() {
                    format!("//{client}/...")
                } else {
                    format!("//{client}/{sub}/...")
                };
                view.push(format!("{source} {client_path}"));
                mapped = true;
            }
            "exclude" => {
                let sub = trim_dots(path);
                let depot = if sub.is_empty() {
                    format!("{stream}/...")
                } else {
                    format!("{stream}/{sub}/...")
                };
                let client_path = if sub.is_empty() {
                    format!("//{client}/...")
                } else {
                    format!("//{client}/{sub}/...")
                };
                view.push(format!("-{depot} {client_path}"));
            }
            _ => {}
        }
    }
    if !mapped {
        return Err("the stream has no share or import paths".to_string());
    }
    Ok(view)
}

fn is_spec_field_start(line: &str) -> bool {
    !line.starts_with('\t')
        && !line.starts_with(' ')
        && !line.starts_with('#')
        && line.find(':').is_some_and(|colon| colon > 0)
}

/// Split a form into its header comments and ordered fields. A field keeps its
/// header line and indented continuation lines; blank separator lines are not
/// part of either.
fn split_spec(spec: &str) -> (Vec<String>, Vec<(String, Vec<String>)>) {
    let mut preamble = Vec::new();
    let mut fields: Vec<(String, Vec<String>)> = Vec::new();
    let mut in_preamble = true;
    for line in spec.lines() {
        if is_spec_field_start(line) {
            in_preamble = false;
            fields.push((line.to_string(), Vec::new()));
        } else if in_preamble {
            preamble.push(line.to_string());
        } else if let Some((_, body)) = fields.last_mut() {
            if !line.trim().is_empty() {
                body.push(line.to_string());
            }
        }
    }
    while preamble.last().is_some_and(|line| line.trim().is_empty()) {
        preamble.pop();
    }
    (preamble, fields)
}

fn render_spec(preamble: &[String], fields: &[(String, Vec<String>)]) -> String {
    let mut out = String::new();
    let mut first = true;
    if !preamble.is_empty() {
        out.push_str(&preamble.join("\n"));
        out.push('\n');
        first = false;
    }
    for (head, body) in fields {
        if !first {
            out.push('\n');
        }
        out.push_str(head);
        out.push('\n');
        for line in body {
            out.push_str(line);
            out.push('\n');
        }
        first = false;
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Replace the workspace `View:` block, or insert one after `Stream:` when the
/// form has no view yet.
fn set_spec_view(spec: &str, view: &[String]) -> String {
    let (preamble, mut fields) = split_spec(spec);
    let body: Vec<String> = view.iter().map(|line| format!("\t{line}")).collect();
    if let Some((head, current)) = fields
        .iter_mut()
        .find(|(head, _)| head.starts_with("View:"))
    {
        *head = "View:".to_string();
        *current = body;
    } else {
        let at = fields
            .iter()
            .position(|(head, _)| head.starts_with("Stream:"))
            .map(|index| index + 1)
            .unwrap_or(fields.len());
        fields.insert(at, ("View:".to_string(), body));
    }
    render_spec(&preamble, &fields)
}

fn apply_stream_view(client: &str, spec: &str, stream_spec: &str) -> Result<String, String> {
    let view = stream_view_lines(client, stream_spec)?;
    Ok(set_spec_view(spec, &view))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(pairs: &[(&str, &str)]) -> Message {
        let mut m = Message::new();
        for (k, v) in pairs {
            m.put(*k, *v);
        }
        m
    }

    fn temp_dir(name: &str) -> PathBuf {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "forcecraft-{name}-{}-{suffix}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn print_window_spans_chunks_and_stops_at_the_size() {
        let mut skip = 3u64;
        let mut remaining = Some(4u64);
        assert_eq!(window_bytes(&mut skip, &mut remaining, b"ab"), None);
        assert_eq!(skip, 1);
        assert_eq!(
            window_bytes(&mut skip, &mut remaining, b"cdefg"),
            Some((1, 5))
        );
        assert_eq!(remaining, Some(0));
        assert_eq!(window_bytes(&mut skip, &mut remaining, b"hij"), None);
    }

    #[test]
    fn print_window_without_a_size_runs_to_the_end() {
        let mut skip = 0u64;
        let mut remaining = None;
        assert_eq!(
            window_bytes(&mut skip, &mut remaining, b"abcdef"),
            Some((0, 6))
        );
    }

    #[test]
    fn renders_substitutions_and_plural_groups() {
        let m = msg(&[
            ("path", "//depot/a.txt"),
            ("fileSize", "12"),
            ("blockCount", ""),
            ("domainType", "Client"),
            ("root", "root"),
            ("domainMount", "/tmp/ws"),
        ]);
        assert_eq!(
            render("%path% - no such file(s).", &m),
            "//depot/a.txt - no such file(s)."
        );
        assert_eq!(
            render("%path% %fileSize% bytes [%blockCount% blocks]", &m),
            "//depot/a.txt 12 bytes "
        );
        assert_eq!(
            render("%domainType% %'root'% %domainMount%", &m),
            "Client root /tmp/ws"
        );
        assert_eq!(render("[%fileSize% - file(s)|File(s)]", &m), "12 - file(s)");
        assert_eq!(
            render("[%missing% - no|No] such stream.", &m),
            "No such stream."
        );
        assert_eq!(
            render("[%blockCount% - no|No] such stream.", &m),
            "No such stream."
        );
        assert_eq!(
            render("[%fileSize% - no|No] such file(s).", &m),
            "12 - no such file(s)."
        );
    }

    #[test]
    fn renders_quoted_literals_without_treating_them_as_format_syntax() {
        let m = msg(&[("depot", "depot")]);
        assert_eq!(
            render(
                "Usage: %'dbstat [ -h -f | -p [ -w worklevel ] ] { -a | dbtable ... }\n       dbstat -s'%",
                &m
            ),
            "Usage: dbstat [ -h -f | -p [ -w worklevel ] ] { -a | dbtable ... }\n       dbstat -s"
        );
        assert_eq!(
            render("Depot type for '%depot%' must be 'stream'.", &m),
            "Depot type for 'depot' must be 'stream'."
        );
        assert_eq!(render("%'root'%", &msg(&[("root", "ignored")])), "root");
    }

    #[test]
    fn ticket_response_depends_on_the_challenge_and_the_address() {
        let a = ticket_response("TICKET", "challenge", "host:1666");
        assert_eq!(a, ticket_response("TICKET", "challenge", "host:1666"));
        assert_ne!(a, ticket_response("TICKET", "other", "host:1666"));
        assert_ne!(a, ticket_response("TICKET", "challenge", "other:1666"));
        assert_eq!(a.len(), 32);
    }

    #[test]
    fn normal_diff_marks_changes() {
        let out = diff_text("a\nB\nc\n", "a\nb\nc\n", false);
        assert!(out.contains("2c2"), "{out}");
        assert!(out.contains("< B"), "{out}");
        assert!(out.contains("> b"), "{out}");
    }

    #[test]
    fn unified_diff_includes_a_hunk() {
        let out = diff_text("a\nB\nc\n", "a\nb\nc\n", true);
        assert!(out.starts_with("@@ -1,3 +1,3 @@"), "{out}");
        assert!(out.contains("-B"), "{out}");
        assert!(out.contains("+b"), "{out}");
    }

    #[test]
    fn diff_handles_insertions_and_deletions() {
        let insert = diff_text("a\nc\n", "a\nb\nc\n", false);
        assert!(insert.contains("1a2"), "{insert}");
        let delete = diff_text("a\nb\nc\n", "a\nc\n", false);
        assert!(delete.contains("2d1"), "{delete}");
    }

    #[test]
    fn binary_diff_refuses_with_the_reference_reason() {
        let old = b"alpha\n\0old\n";
        let new = b"alpha\n\0new\n";
        assert_eq!(diff_bytes(old, new, false), "(... files differ ...)\n");
        assert_eq!(diff_bytes(old, new, true), "(... files differ ...)\n");

        // Invalid UTF-8 is binary too, and an equal pair still renders nothing.
        let invalid = b"text\n\xff\n";
        assert_eq!(
            diff_bytes(invalid, b"text\n\xfe\n", false),
            "(... files differ ...)\n"
        );
        assert_eq!(diff_bytes(old, old, false), "");
    }

    #[test]
    fn normal_diff_omits_the_missing_final_newline_on_the_correct_side() {
        // Only the new side lacks the newline: its line runs to end of output.
        assert_eq!(
            diff_text("a\nb\nc\n", "a\nb\nDELTA", false),
            "3c3\n< c\n---\n> DELTA"
        );
        // Only the old side lacks it: `---` follows that line immediately.
        assert_eq!(
            diff_text("a\nb\nc", "a\nb\nDELTA\n", false),
            "3c3\n< c---\n> DELTA\n"
        );
    }

    #[test]
    fn unified_diff_marks_a_missing_newline_once_on_each_changed_side() {
        assert_eq!(
            diff_text("a\nb\nc", "a\nb\nDELTA", true),
            concat!(
                "@@ -1,3 +1,3 @@\n",
                " a\n",
                " b\n",
                "-c\n",
                "\\ No newline at end of file\n",
                "+DELTA\n",
                "\\ No newline at end of file\n",
            )
        );
        assert_eq!(
            diff_text("a\nb\nc", "a\nb\nDELTA\n", true),
            concat!(
                "@@ -1,3 +1,3 @@\n",
                " a\n",
                " b\n",
                "-c\n",
                "\\ No newline at end of file\n",
                "+DELTA\n",
            )
        );
        assert_eq!(
            diff_text("a\nb\nc\n", "a\nb\nDELTA", true),
            concat!(
                "@@ -1,3 +1,3 @@\n",
                " a\n",
                " b\n",
                "-c\n",
                "+DELTA\n",
                "\\ No newline at end of file\n",
            )
        );
    }

    #[test]
    fn crlf_differences_keep_their_carriage_returns() {
        assert_eq!(
            diff_text("alpha\nbeta\ngamma\n", "alpha\r\nbeta\r\ngamma\r\n", false),
            concat!(
                "1,3c1,3\n",
                "< alpha\n",
                "< beta\n",
                "< gamma\n",
                "---\n",
                "> alpha\r\n",
                "> beta\r\n",
                "> gamma\r\n",
            )
        );
        assert_eq!(
            diff_text("alpha\nbeta\ngamma\n", "alpha\r\nbeta\r\ngamma\r\n", true),
            concat!(
                "@@ -1,3 +1,3 @@\n",
                "-alpha\n",
                "-beta\n",
                "-gamma\n",
                "+alpha\r\n",
                "+beta\r\n",
                "+gamma\r\n",
            )
        );
    }

    #[test]
    fn tabs_and_trailing_whitespace_are_not_normalized() {
        assert_eq!(
            diff_text("one\ttwo  \nend\n", "one\tTWO  \nend\n", false),
            "1c1\n< one\ttwo  \n---\n> one\tTWO  \n"
        );
    }

    #[test]
    fn diff_limit_parses_default_override_and_unlimited() {
        assert_eq!(parse_diff_limit(None), DEFAULT_MAX_DIFF_BYTES);
        assert_eq!(parse_diff_limit(Some("65536")), 65_536);
        assert_eq!(parse_diff_limit(Some("0")), usize::MAX);
        // An unusable value must not accidentally remove the ceiling.
        assert_eq!(parse_diff_limit(Some("not-a-number")), DEFAULT_MAX_DIFF_BYTES);
        assert_eq!(diff_limit_text(usize::MAX), "unlimited");
        assert_eq!(diff_limit_text(65_536), "65536 bytes");
        assert_eq!(diff_limit_text(DEFAULT_MAX_DIFF_BYTES), "256 MiB");
    }

    #[test]
    fn diff_body_stops_exactly_at_the_ceiling() {
        let limit = 8;
        let mut body = Vec::new();
        append_diff_body(&mut body, b"abcd", limit).unwrap();
        // Reaching the ceiling is accepted; only the next byte crosses it.
        append_diff_body(&mut body, b"efgh", limit).unwrap();
        assert_eq!(body, b"abcdefgh");

        let error = append_diff_body(&mut body, b"i", limit).unwrap_err();
        assert!(
            error.contains("diff output exceeds the 8 bytes limit"),
            "{error}"
        );
        assert_eq!(body, b"abcdefgh", "a rejected frame must not be stored");

        // A single frame larger than the whole ceiling is rejected before it
        // is copied into the body.
        let mut empty = Vec::new();
        assert!(append_diff_body(&mut empty, &[b'x'; 9], limit).is_err());
        assert!(empty.is_empty());
    }

    #[test]
    fn synthetic_large_diff_is_rejected_without_growing_the_body() {
        let limit = 64 * 1024;
        let mut body = Vec::new();
        append_diff_body(&mut body, &vec![b'a'; limit], limit).unwrap();
        let before = body.len();

        let payload = vec![b'b'; 4 * 1024 * 1024];
        let error = append_diff_body(&mut body, &payload, limit).unwrap_err();
        assert!(
            error.contains("diff output exceeds the 65536 bytes limit"),
            "{error}"
        );
        assert_eq!(body.len(), before, "the oversized payload is not retained");
        assert!(body.iter().all(|byte| *byte == b'a'));
    }

    #[test]
    fn unlimited_diff_body_accepts_a_synthetic_large_payload() {
        let payload = vec![b'x'; 3 * 1024 * 1024];
        let mut body = Vec::new();
        append_diff_body(&mut body, &payload, usize::MAX).unwrap();
        assert_eq!(body.len(), payload.len());
        assert_eq!(body, payload);
    }

    #[test]
    fn small_and_empty_diff_frames_pass_under_a_tiny_ceiling() {
        let mut body = Vec::new();
        // A metadata-only diff carries no body; an empty frame is a no-op.
        append_diff_body(&mut body, b"", 4).unwrap();
        assert!(body.is_empty());
        // A small file still flows through a ceiling far above its size.
        append_diff_body(&mut body, b"abc", 4).unwrap();
        assert_eq!(body, b"abc");
    }

    #[test]
    fn md5_matches_known_digest() {
        assert_eq!(md5_hex(b"hello\n"), "B1946AC92492D2347C6235B4D2611184");
    }

    #[test]
    fn server_paths_outside_the_workspace_are_rejected() {
        let root = std::env::temp_dir().join(format!(
            "forcecraft-safe-path-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let inside = root.join("file.txt");
        std::fs::write(&inside, b"x").unwrap();
        assert!(safe_local_in(&root, inside.to_str().unwrap()).is_some());
        assert!(safe_local_in(&root, "/etc/passwd").is_none());
        assert!(safe_local_in(
            &root,
            root.join("../escape.txt").to_str().unwrap()
        )
        .is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = root.join("dangling");
            symlink("/definitely/not/here", &link).unwrap();
            assert!(safe_local_in(&root, link.to_str().unwrap()).is_none());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn md5_file_matches_in_memory_digest() {
        let path = std::env::temp_dir().join(format!(
            "forcecraft-md5-file-{}-{}.tmp",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let data = vec![b'x'; 100_000];
        std::fs::write(&path, &data).unwrap();
        let (size, digest) = md5_file(&path).unwrap();
        assert_eq!(size, data.len() as u64);
        assert_eq!(digest, md5_hex(&data));
        let _ = std::fs::remove_file(&path);
    }

    struct PatternReader {
        remaining: usize,
        max_request: usize,
    }

    impl Read for PatternReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.max_request = self.max_request.max(buf.len());
            let read = self.remaining.min(buf.len());
            for byte in &mut buf[..read] {
                *byte = b'x';
            }
            self.remaining -= read;
            Ok(read)
        }
    }

    struct FailingReader {
        remaining_before_failure: usize,
    }

    impl Read for FailingReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.remaining_before_failure == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "transient read failure",
                ));
            }
            let read = self.remaining_before_failure.min(buf.len());
            for byte in &mut buf[..read] {
                *byte = b'x';
            }
            self.remaining_before_failure -= read;
            Ok(read)
        }
    }

    #[test]
    fn streaming_md5_reads_in_bounded_chunks() {
        let total = 1024 * 1024;
        let mut reader = PatternReader {
            remaining: total,
            max_request: 0,
        };
        let (size, digest) = md5_reader(&mut reader).unwrap();
        assert_eq!(size, total as u64);
        // The whole body is never requested in one call.
        assert_eq!(reader.max_request, 64 * 1024);

        let mut expected = md5::Context::new();
        let chunk = vec![b'x'; 64 * 1024];
        let mut left = total;
        while left > 0 {
            let take = left.min(chunk.len());
            expected.consume(&chunk[..take]);
            left -= take;
        }
        assert_eq!(digest, format!("{:X}", expected.compute()));
    }

    #[test]
    fn a_transient_read_failure_is_modified_not_missing() {
        let mut reader = FailingReader {
            remaining_before_failure: 4096,
        };
        let error = md5_reader(&mut reader).expect_err("the read must fail");
        assert_ne!(error.kind(), std::io::ErrorKind::NotFound);
        // Reporting "missing" here would let the server turn a transient
        // failure into a delete.
        assert_eq!(
            reconcile_status_from(Err(error), &"0".repeat(32)),
            "modified"
        );
    }

    #[test]
    fn reconcile_reports_missing_truncated_unreadable_and_changed_files() {
        let dir = temp_dir("reconcile-edge");
        let path = dir.join("tracked.txt");
        let data = b"alpha\nbeta\ngamma\n";
        std::fs::write(&path, data).unwrap();
        let tracked_digest = md5_hex(data);
        assert_eq!(reconcile_status(&path, &tracked_digest), "same");

        // Truncated: present but no longer the tracked revision.
        std::fs::write(&path, b"alpha\n").unwrap();
        assert_eq!(reconcile_status(&path, &tracked_digest), "modified");

        // Changed without changing length.
        std::fs::write(&path, b"alpha\nBETA\ngamma\n").unwrap();
        assert_eq!(reconcile_status(&path, &tracked_digest), "modified");

        // Missing: the path is genuinely gone, so the documented answer is a
        // delete candidate rather than an edit.
        let missing = dir.join("gone.txt");
        assert_eq!(reconcile_status(&missing, &tracked_digest), "missing");

        // Unreadable: the path exists but no digest can be produced. A
        // directory opens on Unix and fails on read, modelling a file that is
        // present but cannot be read; other platforms fail the open instead.
        // Neither case may be reported as missing.
        let unreadable = dir.join("unreadable");
        std::fs::create_dir(&unreadable).unwrap();
        assert_eq!(reconcile_status(&unreadable, &tracked_digest), "modified");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_streams_a_large_sparse_file_as_same() {
        let dir = temp_dir("reconcile-large");
        let path = dir.join("large.bin");
        let size: u64 = 64 * 1024 * 1024 + 7;
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(size).unwrap();
        drop(file);

        // Compute the expected digest without allocating the file body.
        let mut expected = md5::Context::new();
        let zeros = vec![0u8; 64 * 1024];
        let mut left = size;
        while left > 0 {
            let take = left.min(zeros.len() as u64) as usize;
            expected.consume(&zeros[..take]);
            left -= take as u64;
        }
        let tracked_digest = format!("{:X}", expected.compute());

        let (hashed_size, digest) = md5_file(&path).unwrap();
        assert_eq!(hashed_size, size);
        assert_eq!(digest, tracked_digest);
        assert_eq!(reconcile_status(&path, &tracked_digest), "same");
        // A changed large file is an edit, never a missing/delete.
        assert_eq!(reconcile_status(&path, &"0".repeat(32)), "modified");

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct SilentUi;

    impl Ui for SilentUi {
        fn line(&mut self, _text: &str, _error: bool) {}
        fn text(&mut self, _data: &[u8]) {}
        fn debug(&mut self, _text: &str) {}
        fn password(&mut self, _prompt: &str) -> Result<String, String> {
            Ok(String::new())
        }
    }

    fn test_config(port: u16) -> Config {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Config {
            addr: ServerAddr::parse(&format!("127.0.0.1:{port}")).unwrap(),
            user: "tester".to_string(),
            client: "test-client".to_string(),
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            host: "test-host".to_string(),
            insecure: false,
            ca_file: None,
            password: None,
            input_spec: None,
            verbose: false,
            tickets: std::env::temp_dir().join(format!("fc-tickets-{suffix}")),
            ticket_store: net::TicketStoreMode::File,
            trust: std::env::temp_dir().join(format!("fc-trust-{suffix}")),
            print_output: None,
            print_range: None,
            ignore_rules: crate::utils::IgnoreRules::empty(std::env::temp_dir()),
            charset: Charset::Utf8,
        }
    }

    #[test]
    fn cancel_token_shuts_down_a_registered_socket() {
        use std::io::Read;
        use std::net::TcpListener;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = std::net::TcpStream::connect(addr).unwrap();
        let _server = listener.accept().unwrap().0;
        let probe = client.try_clone().unwrap();
        let token = CancelToken::new();
        token.register(&client).unwrap();

        let reader = std::thread::spawn(move || {
            let mut byte = [0u8; 1];
            client.read(&mut byte)
        });
        std::thread::sleep(Duration::from_millis(50));
        token.cancel();
        assert!(token.is_cancelled());
        let read = reader.join().unwrap();
        assert!(read.is_err() || read.unwrap() == 0);
        assert_eq!(token.register(&probe).unwrap_err(), net::CANCELLED);
    }

    #[test]
    fn a_cancelled_session_returns_the_cancellation_error() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let hello = decode(&mut stream).unwrap().unwrap();
            assert_eq!(hello.func(), Some("protocol"));
            let mut reply = Message::new();
            reply.put("func", "protocol");
            stream.write_all(&encode(&reply)).unwrap();
            stream.flush().unwrap();
            // Read the command, then stay silent so the client blocks waiting
            // for a reply until the token shuts the socket down.
            let _command = decode(&mut stream).unwrap().unwrap();
            ready_tx.send(()).unwrap();
            let mut byte = [0u8; 1];
            let _ = stream.read(&mut byte);
        });

        let token = CancelToken::new();
        let worker_token = token.clone();
        let cfg = test_config(port);
        let runner = std::thread::spawn(move || {
            let mut ui = SilentUi;
            let session =
                Session::open_with_cancel(&cfg, &mut ui, Some(worker_token))?;
            session.run("user-info", &[])
        });

        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the fake server saw the command");
        token.cancel();
        let outcome = runner.join().unwrap();
        assert_eq!(outcome.err().as_deref(), Some(net::CANCELLED));
        server.join().unwrap();
    }

    #[test]
    fn configured_host_is_reported_in_greeting_and_command() {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let hello = decode(&mut stream).unwrap().unwrap();
            assert_eq!(hello.func(), Some("protocol"));
            assert_eq!(hello.get_str("host"), Some("build-01.example"));
            let mut reply = Message::new();
            reply.put("func", "protocol");
            stream.write_all(&encode(&reply)).unwrap();
            stream.flush().unwrap();

            let command = decode(&mut stream).unwrap().unwrap();
            assert_eq!(command.func(), Some("user-info"));
            assert_eq!(command.get_str("host"), Some("build-01.example"));
            let mut release = Message::new();
            release.put("func", "release");
            stream.write_all(&encode(&release)).unwrap();
            stream.flush().unwrap();
            // Read the release acknowledgement so the client can finish.
            let _ = decode(&mut stream);
        });

        let mut cfg = test_config(port);
        cfg.host = "build-01.example".to_string();
        let mut ui = SilentUi;
        let session = Session::open(&cfg, &mut ui).expect("open a session");
        let outcome = session.run("user-info", &[]).expect("run info");
        assert!(!outcome.error);
        server.join().unwrap();
    }

    #[test]
    fn configured_charset_is_written_in_the_command_marker() {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let hello = decode(&mut stream).unwrap().unwrap();
            assert_eq!(hello.func(), Some("protocol"));
            let mut reply = Message::new();
            reply.put("func", "protocol");
            stream.write_all(&encode(&reply)).unwrap();
            stream.flush().unwrap();

            let command = decode(&mut stream).unwrap().unwrap();
            assert_eq!(command.func(), Some("user-info"));
            assert_eq!(command.get_str("charset"), Some("2"));
            let mut release = Message::new();
            release.put("func", "release");
            stream.write_all(&encode(&release)).unwrap();
            stream.flush().unwrap();
            let _ = decode(&mut stream);
        });

        let mut cfg = test_config(port);
        cfg.charset = Charset::Iso8859_1;
        let mut ui = SilentUi;
        let session = Session::open(&cfg, &mut ui).expect("open a session");
        let outcome = session.run("user-info", &[]).expect("run info");
        assert!(!outcome.error);
        server.join().unwrap();
    }

    #[test]
    fn a_cancelled_token_refuses_to_open() {
        let token = CancelToken::new();
        token.cancel();
        let cfg = test_config(1);
        let mut ui = SilentUi;
        let error = Session::open_with_cancel(&cfg, &mut ui, Some(token))
            .err()
            .expect("open must fail");
        assert_eq!(error, net::CANCELLED);
    }

    #[test]
    fn a_pre_cancelled_open_reports_a_cancel_not_a_transport_error() {
        let token = CancelToken::new();
        token.cancel();
        let cfg = test_config(1);
        let mut ui = SilentUi;
        let failure = Session::open_with_cancel_report(&cfg, &mut ui, Some(token))
            .err()
            .expect("open must fail");
        match failure {
            RunFailure::Cancelled(report) => {
                assert!(report.transferred.is_empty());
                assert!(report.uploaded.is_empty());
                assert_eq!(report.commit_requested, None);
            }
            RunFailure::Transport(message) => {
                panic!("a pre-cancelled open is not a transport error: {message}")
            }
        }
    }

    #[test]
    fn cancel_before_the_first_byte_reports_nothing_applied() {
        use std::io::Read as _;
        use std::net::TcpListener;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _hello = decode(&mut stream).unwrap().unwrap();
            let mut reply = Message::new();
            reply.put("func", "protocol");
            send_message(&mut stream, &reply);
            ready_tx.send(()).unwrap();
            // The token stops the session before the command byte is sent, so
            // the server only sees the closed socket.
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert!(read.is_err() || read.unwrap() == 0);
        });

        let token = CancelToken::new();
        let cfg = test_config(port);
        let mut ui = SilentUi;
        let session =
            Session::open_with_cancel_report(&cfg, &mut ui, Some(token.clone())).unwrap();
        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the fake server greeted the session");
        token.cancel();
        let failure = session
            .run_cancellable("user-sync", &[String::from("//depot/...")])
            .err()
            .expect("the command must stop");
        match failure {
            RunFailure::Cancelled(report) => {
                assert_eq!(report.command, "user-sync");
                assert!(report.transferred.is_empty());
                assert_eq!(report.transferred_bytes, 0);
                assert_eq!(report.partial_bytes, 0);
                assert!(report.uploaded.is_empty());
                assert_eq!(report.commit_requested, None);
            }
            RunFailure::Transport(message) => {
                panic!("a deliberate stop before the command is a cancel: {message}")
            }
        }
        server.join().unwrap();
    }

    #[test]
    fn a_mid_transfer_cancel_keeps_published_files_and_drops_the_part() {
        use std::io::Read as _;
        use std::net::TcpListener;
        use std::time::Duration;

        let dir = temp_dir("cancel-mid-sync").canonicalize().unwrap();
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        let first_data = b"the first file is complete\n".to_vec();
        let second_data = b"the second file stops midway\n".to_vec();
        let first_digest = md5_hex(&first_data);
        let second_digest = md5_hex(&second_data);
        let first_len = first_data.len() as u64;
        let second_len = second_data.len() as u64;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let first_server = first.clone();
        let second_server = second.clone();
        let first_body = first_data.clone();
        let second_body = second_data.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, false);
            send_message(
                &mut stream,
                &open_file_message(&first_server, first_len, &first_digest, false),
            );
            send_message(&mut stream, &write_file_message(&first_body));
            send_message(&mut stream, &close_file_message());
            send_message(
                &mut stream,
                &open_file_message(&second_server, second_len, &second_digest, false),
            );
            send_message(&mut stream, &write_file_message(&second_body));
            // flush1 answers only after the write above was processed, so the
            // partial byte count is deterministic when the main thread cancels.
            let mut flush = Message::new();
            flush.put("himark", "0").put("fseq", "1").put("func", "flush1");
            send_message(&mut stream, &flush);
            let answer = decode(&mut stream).unwrap().unwrap();
            assert_eq!(answer.func(), Some("flush2"));
            ready_tx.send(()).unwrap();
            // Cancellation shuts the client socket down: the server sees EOF
            // and never receives a close/release for the second file.
            let mut byte = [0u8; 1];
            let _ = stream.read(&mut byte);
        });

        let token = CancelToken::new();
        let cfg = sync_config(port, &dir);
        let worker_token = token.clone();
        let runner = std::thread::spawn(move || {
            let mut ui = SilentUi;
            let session =
                Session::open_with_cancel_report(&cfg, &mut ui, Some(worker_token)).unwrap();
            session.run_cancellable("user-sync", &[String::from("//depot/...")])
        });

        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the fake server sent the partial body");
        token.cancel();
        let failure = runner.join().unwrap().err().expect("the sync must stop");
        server.join().unwrap();

        match failure {
            RunFailure::Cancelled(report) => {
                assert_eq!(report.command, "user-sync");
                assert_eq!(
                    report.transferred,
                    vec![first.to_string_lossy().into_owned()]
                );
                assert_eq!(report.transferred_bytes, first_len);
                assert_eq!(report.partial_bytes, second_len);
                assert!(report.uploaded.is_empty());
                assert_eq!(report.commit_requested, None);
            }
            RunFailure::Transport(message) => {
                panic!("a deliberate mid-transfer stop is a cancel: {message}")
            }
        }
        assert_eq!(fs::read(&first).unwrap(), first_data);
        assert!(!second.exists(), "an incomplete file is never published");
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".forcecraft-dl-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "the non-resumable part is removed on cancel: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    fn submit_file_message(path: &str) -> Message {
        let mut m = Message::new();
        m.put("path", path)
            .put("handle", "submit")
            .put("type", "text")
            .put("perms", "rw")
            .put("func", "client-SendFile");
        m
    }

    fn commit_ack_message(change: u32) -> Message {
        let mut m = Message::new();
        m.put("client", "test-client")
            .put("cwd", "/tmp")
            .put("os", "UNIX")
            .put("user", "tester")
            .put("func2", "tok")
            .put("handle", "submit")
            .put("changeNo", change.to_string())
            .put("lbrChange", "unset")
            .put("confirm", "dm-CommitSubmit")
            .put("decline", "dm-AbortCommand")
            .put("func", "client-Ack");
        m
    }

    #[test]
    fn an_upload_waits_behind_any_number_of_queued_messages() {
        let dir = temp_dir("submit-queue").canonicalize().unwrap();
        let local = dir.join("note.txt");
        fs::write(&local, b"body\n").unwrap();
        let path = local.to_string_lossy().into_owned();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, false, "user-submit");
            let mut file = submit_file_message(&path);
            file.put("resumeSupported", "1");
            send_message(&mut stream, &file);
            let open = decode(&mut stream).unwrap().unwrap();
            assert_eq!(open.func(), Some("dm-LbrOpen"));
            let mut other = Message::new();
            other.put("func", "client-Stats");
            for _ in 0..10_500 {
                send_message(&mut stream, &other);
            }
            let mut reply = Message::new();
            reply.put("offset", "0").put("func", "dm-LbrOpen");
            send_message(&mut stream, &reply);
            let write = decode(&mut stream).unwrap().unwrap();
            assert_eq!(write.func(), Some("lbr-WriteFile"));
            assert_eq!(write.get(b"data"), Some(&b"body\n"[..]));
            decode(&mut stream).unwrap().unwrap();
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });
        let cfg = sync_config(port, &dir);
        let mut ui = SilentUi;
        let session = Session::open(&cfg, &mut ui).unwrap();
        let outcome = session
            .run("user-submit", &["-d".to_string(), "x".to_string()])
            .unwrap();
        assert!(!outcome.error);
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    /// Whatever the server asks for, nothing outside the named folder changes.
    #[test]
    fn a_wider_folder_lets_no_server_write_outside_it() {
        let dir = temp_dir("reach").canonicalize().unwrap();
        for folder in ["ws/a", "ws/b", "ws2"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        fs::write(dir.join("ws2/theirs"), b"theirs").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("ws2"), dir.join("ws/link")).unwrap();
        for (reach, written) in [(Some(dir.join("ws")), true), (None, false)] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            // `ws2` starts like the folder; the others leave it on the way.
            let asked = ["ws/b/x", "ws2/theirs", "ws2/new", "ws/../ws2/up", "ws/link/new", "top"];
            let paths = asked.map(|path| dir.join(path));
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                greeting(&mut stream, false);
                for path in paths {
                    let digest = md5_hex(b"new\n");
                    send_message(&mut stream, &open_file_message(&path, 4, &digest, false));
                    send_message(&mut stream, &write_file_message(b"new\n"));
                    send_message(&mut stream, &close_file_message());
                }
                send_message(&mut stream, &release_message());
                while let Ok(Some(_)) = decode(&mut stream) {}
            });
            let cfg = sync_config(port, &dir.join("ws/a"));
            let mut ui = SilentUi;
            let session = Session::open(&cfg, &mut ui).unwrap().with_reach(reach);
            let outcome = session.run("user-sync", &["//...".to_string()]).unwrap();
            server.join().unwrap();
            assert!(outcome.error);
            assert_eq!(dir.join("ws/b/x").exists(), written);
            assert_eq!(fs::read(dir.join("ws2/theirs")).unwrap(), b"theirs");
            assert_eq!(fs::read_dir(dir.join("ws2")).unwrap().count(), 1);
            assert!(!dir.join("top").exists());
            let _ = fs::remove_file(dir.join("ws/b/x"));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reconcile_in_a_subfolder_never_reports_other_folders_missing() {
        let dir = temp_dir("reconcile-subfolder").canonicalize().unwrap();
        let sub = dir.join("a");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();
        fs::write(dir.join("b/kept.txt"), b"x").unwrap();
        let asked = [
            (dir.join("b/kept.txt"), "same"),
            (dir.join("b/gone.txt"), "same"),
            (sub.join("gone.txt"), "missing"),
            (sub.join("gone/deep.txt"), "missing"),
        ];
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, false, "user-reconcile");
            for (path, status) in asked {
                let mut edit = Message::new();
                edit.put("path", path.to_string_lossy().into_owned())
                    .put("func", "client-ReconcileEdit");
                send_message(&mut stream, &edit);
                let reply = decode(&mut stream).unwrap().unwrap();
                assert_eq!(reply.get_str("status"), Some(status), "{path:?}");
            }
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });
        let cfg = sync_config(port, &sub);
        let mut ui = SilentUi;
        Session::open(&cfg, &mut ui)
            .unwrap()
            .run("user-reconcile", &[])
            .unwrap();
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_scan_counts_only_new_files_and_says_when_it_is_cut() {
        let dir = temp_dir("reconcile-limit").canonicalize().unwrap();
        for ix in 0..MAX_RECONCILE_ADDS + 2 {
            fs::write(dir.join(format!("f{ix:05}")), b"").unwrap();
        }
        // The first file in order is tracked, so it must not use up a place.
        let tracked = dir.join("f00000").to_string_lossy().into_owned();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, false, "user-reconcile");
            let mut edit = Message::new();
            edit.put("path", tracked.as_str())
                .put("func", "client-ReconcileEdit");
            send_message(&mut stream, &edit);
            decode(&mut stream).unwrap().unwrap();
            let mut add = Message::new();
            add.put("func", "client-ReconcileAdd");
            send_message(&mut stream, &add);
            let adds = decode(&mut stream).unwrap().unwrap();
            assert!(adds.get_str("file0").unwrap().ends_with("f00001"));
            let last = format!("file{}", MAX_RECONCILE_ADDS - 1);
            assert!(adds.get_str(&last).unwrap().ends_with("f10000"));
            assert!(adds.get_str(&format!("file{MAX_RECONCILE_ADDS}")).is_none());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });
        struct Lines(Vec<String>);
        impl Ui for Lines {
            fn line(&mut self, text: &str, _: bool) {
                self.0.push(text.to_string());
            }
            fn text(&mut self, _: &[u8]) {}
            fn debug(&mut self, _: &str) {}
            fn password(&mut self, _: &str) -> Result<String, String> {
                Err("no".to_string())
            }
        }
        let cfg = sync_config(port, &dir);
        let mut ui = Lines(Vec::new());
        Session::open(&cfg, &mut ui)
            .unwrap()
            .run("user-reconcile", &[])
            .unwrap();
        server.join().unwrap();
        assert_eq!(ui.0.len(), 1, "{:?}", ui.0);
        assert!(ui.0[0].contains("10001 untracked files"), "{:?}", ui.0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancel_after_the_commit_reply_reports_the_possible_commit() {
        use std::io::Read as _;
        use std::net::TcpListener;
        use std::time::Duration;

        let dir = temp_dir("cancel-submit-race").canonicalize().unwrap();
        let local = dir.join("src/note.txt");
        fs::create_dir_all(local.parent().unwrap()).unwrap();
        let body = b"submitted body\n".to_vec();
        fs::write(&local, &body).unwrap();
        let size = body.len() as u64;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let local_for_server = local.to_string_lossy().into_owned();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, false, "user-submit");
            send_message(&mut stream, &submit_file_message(&local_for_server));
            let open = decode(&mut stream).unwrap().unwrap();
            assert_eq!(open.func(), Some("dm-LbrOpen"));
            let write = decode(&mut stream).unwrap().unwrap();
            assert_eq!(write.func(), Some("lbr-WriteFile"));
            assert_eq!(write.get(b"data"), Some(body.as_slice()));
            let done = decode(&mut stream).unwrap().unwrap();
            assert_eq!(done.func(), Some("dm-SubmitFile"));
            // The client's reply to this ack is the commit request. The server
            // may apply it even when the client stops before reading a reply.
            send_message(&mut stream, &commit_ack_message(7));
            let commit = decode(&mut stream).unwrap().unwrap();
            assert_eq!(commit.func(), Some("dm-CommitSubmit"));
            assert_eq!(commit.get_str("changeNo"), Some("7"));
            ready_tx.send(()).unwrap();
            let mut byte = [0u8; 1];
            let _ = stream.read(&mut byte);
        });

        let token = CancelToken::new();
        let cfg = sync_config(port, &dir);
        let worker_token = token.clone();
        let runner = std::thread::spawn(move || {
            let mut ui = SilentUi;
            let session =
                Session::open_with_cancel_report(&cfg, &mut ui, Some(worker_token)).unwrap();
            session.run_cancellable("user-submit", &[String::from("-d"), String::from("race")])
        });

        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the fake server saw the commit request");
        token.cancel();
        let failure = runner.join().unwrap().err().expect("the submit must stop");
        server.join().unwrap();

        match failure {
            RunFailure::Cancelled(report) => {
                assert_eq!(report.command, "user-submit");
                assert_eq!(
                    report.uploaded,
                    vec![local.to_string_lossy().into_owned()]
                );
                assert_eq!(report.uploaded_bytes, size);
                assert_eq!(report.commit_requested, Some(7));
                assert!(report.may_have_committed());
                assert!(report.transferred.is_empty());
            }
            RunFailure::Transport(message) => {
                panic!("the deliberate stop after the commit reply is a cancel: {message}")
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancel_before_the_commit_reply_reports_nothing_committed() {
        use std::io::Read as _;
        use std::net::TcpListener;
        use std::time::Duration;

        let dir = temp_dir("cancel-submit-before").canonicalize().unwrap();
        let local = dir.join("note.txt");
        fs::write(&local, b"uploaded but never committed\n").unwrap();
        let size = fs::metadata(&local).unwrap().len();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let local_for_server = local.to_string_lossy().into_owned();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, false, "user-submit");
            send_message(&mut stream, &submit_file_message(&local_for_server));
            assert_eq!(decode(&mut stream).unwrap().unwrap().func(), Some("dm-LbrOpen"));
            assert_eq!(decode(&mut stream).unwrap().unwrap().func(), Some("lbr-WriteFile"));
            assert_eq!(decode(&mut stream).unwrap().unwrap().func(), Some("dm-SubmitFile"));
            // No commit ack: the client stops while waiting for it.
            ready_tx.send(()).unwrap();
            let mut byte = [0u8; 1];
            let _ = stream.read(&mut byte);
        });

        let token = CancelToken::new();
        let cfg = sync_config(port, &dir);
        let worker_token = token.clone();
        let runner = std::thread::spawn(move || {
            let mut ui = SilentUi;
            let session =
                Session::open_with_cancel_report(&cfg, &mut ui, Some(worker_token)).unwrap();
            session.run_cancellable("user-submit", &[String::from("-d"), String::from("stop")])
        });

        ready_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the fake server received the upload");
        token.cancel();
        let failure = runner.join().unwrap().err().expect("the submit must stop");
        server.join().unwrap();

        match failure {
            RunFailure::Cancelled(report) => {
                assert_eq!(
                    report.uploaded,
                    vec![local.to_string_lossy().into_owned()]
                );
                assert_eq!(report.uploaded_bytes, size);
                assert_eq!(report.commit_requested, None);
                assert!(!report.may_have_committed());
            }
            RunFailure::Transport(message) => {
                panic!("a deliberate stop before the commit ack is a cancel: {message}")
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mfa_prompt_hook_is_advertised_answered_and_not_the_saved_password() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let hello = decode(&mut stream).unwrap().unwrap();
            assert_eq!(hello.func(), Some("protocol"));
            assert_eq!(
                hello.get_str("mfa"),
                Some("1"),
                "the GUI shares the CLI greeting and advertises the MFA capability"
            );
            let mut reply = Message::new();
            reply.put("func", "protocol");
            send_message(&mut stream, &reply);

            let command = decode(&mut stream).unwrap().unwrap();
            assert_eq!(command.func(), Some("user-login"));

            let mut password_prompt = Message::new();
            password_prompt
                .put("confirm", "dm-Login")
                .put("fmt0", "Password: ")
                .put("user", "tester")
                .put("func", "client-Prompt");
            send_message(&mut stream, &password_prompt);
            let password_answer = decode(&mut stream).unwrap().unwrap();
            assert_eq!(password_answer.func(), Some("dm-Login"));
            assert_eq!(password_answer.get_str("data"), Some("saved-secret"));

            let mut mfa_prompt = Message::new();
            mfa_prompt
                .put("confirm", "dm-Mfa")
                .put("fmt0", "Enter MFA code: ")
                .put("mangle", "0011223344556677")
                .put("user", "tester")
                .put("func", "client-Prompt");
            send_message(&mut stream, &mfa_prompt);
            let mfa_answer = decode(&mut stream).unwrap().unwrap();
            assert_eq!(mfa_answer.func(), Some("dm-Mfa"));
            assert_eq!(mfa_answer.get_str("data"), Some("123456"));

            let mut message = Message::new();
            message
                .put("code0", "285220165")
                .put("fmt0", "User %user% logged in.")
                .put("user", "tester")
                .put("func", "client-Message");
            send_message(&mut stream, &message);
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let mut cfg = test_config(port);
        cfg.password = Some("saved-secret".to_string());
        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let hook_seen = seen.clone();
        let hook: MfaPromptHook = std::sync::Arc::new(move |prompt: &str| {
            hook_seen.lock().unwrap().push(prompt.to_string());
            Ok("123456".to_string())
        });
        let outcome = {
            let session = Session::open(&cfg, &mut ui)
                .unwrap()
                .with_mfa_prompt(hook);
            session.run("user-login", &[]).unwrap()
        };
        server.join().unwrap();
        assert!(!outcome.error);
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            ["Enter MFA code: ".to_string()]
        );
        assert!(ui.lines.iter().any(|(line, error)| !error
            && line.contains("logged in")));
    }

    #[test]
    fn a_missing_mfa_code_is_rejected_before_any_reply_is_sent() {
        use std::io::Read;
        use std::net::TcpListener;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _hello = decode(&mut stream).unwrap().unwrap();
            let mut reply = Message::new();
            reply.put("func", "protocol");
            send_message(&mut stream, &reply);
            let _command = decode(&mut stream).unwrap().unwrap();

            let mut password_prompt = Message::new();
            password_prompt
                .put("confirm", "dm-Login")
                .put("fmt0", "Password: ")
                .put("func", "client-Prompt");
            send_message(&mut stream, &password_prompt);
            let _ = decode(&mut stream).unwrap().unwrap();

            let mut mfa_prompt = Message::new();
            mfa_prompt
                .put("confirm", "dm-Mfa")
                .put("fmt0", "Enter MFA code: ")
                .put("func", "client-Prompt");
            send_message(&mut stream, &mfa_prompt);

            stream
                .set_read_timeout(Some(Duration::from_millis(250)))
                .unwrap();
            let mut probe = [0u8; 1];
            let readable = stream.read(&mut probe);
            assert!(
                readable.is_err() || readable.unwrap() == 0,
                "a missing code must not be sent as an empty dm-Mfa answer"
            );
        });

        let cfg = test_config(port);
        let mut ui = SilentUi;
        let hook: MfaPromptHook =
            std::sync::Arc::new(|_prompt: &str| Err("MFA code is required.".to_string()));
        let error = Session::open(&cfg, &mut ui)
            .unwrap()
            .with_mfa_prompt(hook)
            .run("user-login", &[])
            .err()
            .expect("a missing code stops the login");
        assert_eq!(error, "MFA code is required.");
        server.join().unwrap();
    }

    #[test]
    fn the_documented_unsupported_client_refusal_is_surfaced() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let refusal = "MFA is required for this account, but this client did not \
                       negotiate the MFA challenge. The login was not completed; use a \
                       client that supports MFA.";
        let server_refusal = refusal.to_string();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _hello = decode(&mut stream).unwrap().unwrap();
            let mut reply = Message::new();
            reply.put("func", "protocol");
            send_message(&mut stream, &reply);
            let _command = decode(&mut stream).unwrap().unwrap();

            let mut password_prompt = Message::new();
            password_prompt
                .put("confirm", "dm-Login")
                .put("fmt0", "Password: ")
                .put("func", "client-Prompt");
            send_message(&mut stream, &password_prompt);
            let _ = decode(&mut stream).unwrap().unwrap();

            let mut refusal = Message::new();
            refusal
                .put("code0", "819997171")
                .put("fmt0", server_refusal)
                .put("func", "client-Message");
            send_message(&mut stream, &refusal);
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = test_config(port);
        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let outcome = {
            let session = Session::open(&cfg, &mut ui).unwrap();
            session.run("user-login", &[]).unwrap()
        };
        server.join().unwrap();
        assert!(outcome.error, "the login is not completed");
        assert!(
            ui.lines
                .iter()
                .any(|(line, error)| *error && line.contains("did not negotiate the MFA challenge")),
            "the documented refusal reaches the front end: {:?}",
            ui.lines
        );
    }

    #[test]
    fn warning_and_error_codes_choose_the_error_stream() {
        assert!(is_warning_or_error("805306368"));
        assert!(is_warning_or_error("554768749"));
        assert!(!is_warning_or_error("285219960"));
        assert!(!is_warning_or_error("402725097"));
    }

    struct RecordingUi {
        lines: Vec<(String, bool)>,
        texts: Vec<Vec<u8>>,
        debug: Vec<String>,
    }

    impl Ui for RecordingUi {
        fn line(&mut self, text: &str, error: bool) {
            self.lines.push((text.to_string(), error));
        }

        fn text(&mut self, data: &[u8]) {
            self.texts.push(data.to_vec());
        }

        fn debug(&mut self, text: &str) {
            self.debug.push(text.to_string());
        }

        fn password(&mut self, _prompt: &str) -> Result<String, String> {
            Ok(String::new())
        }
    }

    #[test]
    fn server_messages_route_by_code_and_set_the_exit_error() {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let hello = decode(&mut stream).unwrap().unwrap();
            assert_eq!(hello.func(), Some("protocol"));
            let mut reply = Message::new();
            reply.put("func", "protocol");
            stream.write_all(&encode(&reply)).unwrap();
            stream.flush().unwrap();

            let command = decode(&mut stream).unwrap().unwrap();
            assert_eq!(command.func(), Some("user-info"));

            let mut info = Message::new();
            info.put("code0", "285219960")
                .put("fmt0", "ticket expires in 12 hours")
                .put("func", "client-Message");
            stream.write_all(&encode(&info)).unwrap();

            let mut error = Message::new();
            error
                .put("code0", "805306368")
                .put("fmt0", "Access denied.")
                .put("func", "client-Message");
            stream.write_all(&encode(&error)).unwrap();

            let mut release = Message::new();
            release.put("func", "release");
            stream.write_all(&encode(&release)).unwrap();
            stream.flush().unwrap();
            // Drain release2 so the client's write does not race test teardown.
            let _ = decode(&mut stream);
        });

        let cfg = test_config(port);
        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let outcome = {
            let session = Session::open(&cfg, &mut ui).unwrap();
            session.run("user-info", &[]).unwrap()
        };

        assert!(outcome.error);
        assert!(outcome.spec.is_none());
        assert_eq!(
            ui.lines,
            vec![
                ("ticket expires in 12 hours".to_string(), false),
                ("Access denied.".to_string(), true),
            ]
        );
        server.join().unwrap();
    }

    #[test]
    fn progress_goes_to_the_debug_sink_and_not_the_data_sink() {
        let dir = temp_dir("progress-output").canonicalize().unwrap();
        let target = dir.join("file.txt");
        let data = b"progress body\n".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;
        let server_target = target.clone();
        let body = data.clone();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, false, "user-sync");
            send_message(
                &mut stream,
                &open_file_message(&server_target, size, &digest, false),
            );
            send_message(&mut stream, &write_file_message(&body));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let outcome = {
            let session = Session::open(&cfg, &mut ui)
                .unwrap()
                .with_output(OutputOptions {
                    format: crate::output::Format::Human,
                    message_tags: false,
                    progress: true,
                    ..OutputOptions::default()
                });
            session
                .run("user-sync", &[String::from("//depot/file.txt")])
                .unwrap()
        };
        server.join().unwrap();
        assert!(!outcome.error);
        assert_eq!(fs::read(&target).unwrap(), data);
        assert!(ui.texts.is_empty(), "progress must not enter the data sink");
        assert!(
            ui.debug
                .iter()
                .any(|line| line.starts_with("progress:") && line.contains("downloading")),
            "{:?}",
            ui.debug
        );
        assert!(
            ui.debug.iter().any(|line| line.contains("complete")),
            "{:?}",
            ui.debug
        );
        let _ = fs::remove_dir_all(&dir);
    }

    fn sync_config(port: u16, dir: &Path) -> Config {
        let mut cfg = test_config(port);
        cfg.cwd = dir.to_string_lossy().into_owned();
        cfg.tickets = dir.join("tickets");
        cfg.trust = dir.join("trust");
        cfg
    }

    fn send_message(stream: &mut std::net::TcpStream, message: &Message) {
        use std::io::Write;
        stream.write_all(&encode(message)).unwrap();
        stream.flush().unwrap();
    }

    fn open_file_message(path: &Path, size: u64, digest: &str, resume: bool) -> Message {
        let mut m = Message::new();
        m.put("path", path.to_string_lossy().into_owned())
            .put("type", "000")
            .put("serverSize", size.to_string())
            .put("fileSize", size.to_string())
            .put("digest", digest)
            .put("handle", "sync");
        if resume {
            m.put("resumeSupported", "1");
        }
        m.put("func", "client-OpenFile");
        m
    }

    fn write_file_message(data: &[u8]) -> Message {
        write_file_message_for("sync", data)
    }

    fn write_file_message_for(handle: &str, data: &[u8]) -> Message {
        let mut m = Message::new();
        m.put("data", data.to_vec())
            .put("handle", handle)
            .put("func", "client-WriteFile");
        m
    }

    fn close_file_message() -> Message {
        close_file_message_for("sync")
    }

    fn close_file_message_for(handle: &str) -> Message {
        let mut m = Message::new();
        m.put("data", Vec::<u8>::new())
            .put("commit", "")
            .put("handle", handle)
            .put("func", "client-CloseFile");
        m
    }

    fn release_message() -> Message {
        let mut m = Message::new();
        m.put("func", "release");
        m
    }

    fn greeting(stream: &mut std::net::TcpStream, advertise: bool) -> Message {
        greeting_for(stream, advertise, "user-sync")
    }

    fn greeting_for(
        stream: &mut std::net::TcpStream,
        advertise: bool,
        expected_func: &str,
    ) -> Message {
        let hello = decode(stream).unwrap().unwrap();
        assert_eq!(hello.func(), Some("protocol"));
        assert_eq!(
            hello.get_str("downloadResume"),
            Some("1"),
            "fcc advertises the download-resume capability"
        );
        let mut reply = Message::new();
        reply.put("func", "protocol");
        if advertise {
            reply.put("downloadResume", "1");
        }
        send_message(stream, &reply);
        let command = decode(stream).unwrap().unwrap();
        assert_eq!(command.func(), Some(expected_func));
        command
    }

    fn print_open_message(
        path: &Path,
        size: u64,
        digest: &str,
        resume: bool,
    ) -> Message {
        let mut m = Message::new();
        m.put("path", path.to_string_lossy().into_owned())
            .put("perms", "rw")
            .put("type", "000")
            .put("serverSize", size.to_string())
            .put("fileSize", size.to_string())
            .put("digest", digest)
            .put("handle", "print")
            .put("print", "1");
        if resume {
            m.put("resumeSupported", "1");
        }
        m.put("func", "client-OpenFile");
        m
    }

    fn read_resume_request(stream: &mut std::net::TcpStream) -> Message {
        let msg = decode(stream).unwrap().unwrap();
        assert_eq!(msg.func(), Some("client-ResumeFile"));
        msg
    }

    fn accept_resume(
        stream: &mut std::net::TcpStream,
        offset: u64,
        size: u64,
        digest: &str,
    ) {
        accept_resume_for(stream, "sync", offset, size, digest)
    }

    fn accept_resume_for(
        stream: &mut std::net::TcpStream,
        handle: &str,
        offset: u64,
        size: u64,
        digest: &str,
    ) {
        let mut m = Message::new();
        m.put("handle", handle)
            .put("offset", offset.to_string())
            .put("fileSize", size.to_string())
            .put("digest", digest)
            .put("status", if offset > 0 { "resume" } else { "restart" })
            .put("func", "dm-OpenFile");
        send_message(stream, &m);
    }

    #[test]
    fn sync_forwards_a_revision_suffix_and_surfaces_a_missing_revision() {
        use std::net::TcpListener;

        let dir = temp_dir("sync-revision").canonicalize().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let command = greeting(&mut stream, false);
            let args: Vec<String> = command
                .args()
                .iter()
                .map(|arg| String::from_utf8_lossy(arg).into_owned())
                .collect();
            assert_eq!(args, vec!["//depot/a.bin#2".to_string()]);
            let mut missing = Message::new();
            missing
                .put("code0", "822220069")
                .put("fmt0", "%path% - no such file(s).")
                .put("path", "//depot/a.bin#99")
                .put("func", "client-Message");
            send_message(&mut stream, &missing);
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        let mut ui = SilentUi;
        let session = Session::open(&cfg, &mut ui).unwrap();
        let outcome = session
            .run("user-sync", &[String::from("//depot/a.bin#2")])
            .unwrap();
        assert!(
            outcome.error,
            "a missing revision is an error, not a quiet success"
        );
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_resume_keeps_a_part_then_finishes_at_the_offset() {
        let dir = temp_dir("download-resume").canonicalize().unwrap();
        let target = dir.join("asset.bin");
        let data = b"0123456789abcdefghijklmnopqrstuvwxyz".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;
        let part = download_part_path(&target, size, &digest);

        // First attempt: accept offset zero, send ten bytes, then drop the
        // link without close. The client must retain the part.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_first = target.clone();
        let digest_first = digest.clone();
        let prefix = data[..10].to_vec();
        let first = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, true);
            send_message(
                &mut stream,
                &open_file_message(&target_first, size, &digest_first, true),
            );
            let request = read_resume_request(&mut stream);
            assert_eq!(request.get_str("offset"), Some("0"));
            assert_eq!(request.get_str("fileSize"), Some(size.to_string().as_str()));
            accept_resume(&mut stream, 0, size, &digest_first);
            send_message(&mut stream, &write_file_message(&prefix));
            // Returning drops the stream: no client-CloseFile and no release.
        });

        let cfg = sync_config(port, &dir);
        {
            let mut ui = SilentUi;
            let session = Session::open(&cfg, &mut ui).unwrap();
            let result = session.run("user-sync", &[String::from("//depot/asset.bin")]);
            assert!(result.is_err(), "the interrupted transfer reports an error");
        }
        first.join().unwrap();
        assert_eq!(fs::read(&part).unwrap(), data[..10].to_vec());
        assert!(!target.exists(), "an incomplete download is never published");

        // Second attempt: the retained length is offered and the server
        // accepts it, so only the tail is sent.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_second = target.clone();
        let digest_second = digest.clone();
        let tail = data[10..].to_vec();
        let second = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, true);
            send_message(
                &mut stream,
                &open_file_message(&target_second, size, &digest_second, true),
            );
            let request = read_resume_request(&mut stream);
            assert_eq!(request.get_str("offset"), Some("10"));
            accept_resume(&mut stream, 10, size, &digest_second);
            send_message(&mut stream, &write_file_message(&tail));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        {
            let mut ui = SilentUi;
            let session = Session::open(&cfg, &mut ui).unwrap();
            let outcome = session
                .run("user-sync", &[String::from("//depot/asset.bin")])
                .unwrap();
            assert!(!outcome.error);
        }
        second.join().unwrap();
        assert_eq!(fs::read(&target).unwrap(), data);
        assert!(!part.exists(), "a completed download removes its part");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rejected_offset_truncates_the_local_part_and_restarts() {
        let dir = temp_dir("download-restart").canonicalize().unwrap();
        let target = dir.join("asset.bin");
        let data = b"the whole file must be rewritten from zero".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;
        let part = download_part_path(&target, size, &digest);
        fs::write(&part, &data[..12]).unwrap();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_server = target.clone();
        let digest_server = digest.clone();
        let body = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, true);
            send_message(
                &mut stream,
                &open_file_message(&target_server, size, &digest_server, true),
            );
            let request = read_resume_request(&mut stream);
            assert_eq!(request.get_str("offset"), Some("12"));
            // The server rejects the stale part and restarts from zero.
            accept_resume(&mut stream, 0, size, &digest_server);
            send_message(&mut stream, &write_file_message(&body));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        {
            let mut ui = SilentUi;
            let session = Session::open(&cfg, &mut ui).unwrap();
            let outcome = session
                .run("user-sync", &[String::from("//depot/asset.bin")])
                .unwrap();
            assert!(!outcome.error);
        }
        server.join().unwrap();
        assert_eq!(fs::read(&target).unwrap(), data);
        assert!(!part.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn digest_mismatch_removes_the_part_and_the_published_file() {
        let dir = temp_dir("download-digest").canonicalize().unwrap();
        let target = dir.join("asset.bin");
        let expected = b"the digest the server promised".to_vec();
        let digest = md5_hex(&expected);
        let size = expected.len() as u64;
        let part = download_part_path(&target, size, &digest);
        // Same length, different bytes: only a whole-file digest catches it.
        let wrong = vec![b'x'; expected.len()];

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_server = target.clone();
        let digest_server = digest.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, true);
            send_message(
                &mut stream,
                &open_file_message(&target_server, size, &digest_server, true),
            );
            read_resume_request(&mut stream);
            accept_resume(&mut stream, 0, size, &digest_server);
            send_message(&mut stream, &write_file_message(&wrong));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let outcome = {
            let session = Session::open(&cfg, &mut ui).unwrap();
            session
                .run("user-sync", &[String::from("//depot/asset.bin")])
                .unwrap()
        };
        server.join().unwrap();
        assert!(outcome.error, "digest mismatch sets the error status");
        assert!(!target.exists(), "a mismatched body is never published");
        assert!(!part.exists(), "the failed part is removed for a clean retry");
        assert!(ui
            .lines
            .iter()
            .any(|(line, error)| *error && line.contains("verification failed")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_server_without_the_capability_streams_without_a_resume_request() {
        use std::io::Read as _;

        let dir = temp_dir("download-nonresume").canonicalize().unwrap();
        let target = dir.join("asset.bin");
        let data = b"ordinary whole-file download".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_server = target.clone();
        let digest_server = digest.clone();
        let body = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // The new client advertises, but this server does not echo it.
            greeting(&mut stream, false);
            send_message(
                &mut stream,
                &open_file_message(&target_server, size, &digest_server, false),
            );
            // Prove the client does not send a resume request unprompted.
            stream
                .set_read_timeout(Some(std::time::Duration::from_millis(200)))
                .unwrap();
            let mut probe = [0u8; 1];
            let read = stream.read(&mut probe);
            assert!(
                read.is_err(),
                "no resume request is expected before the body"
            );
            stream.set_read_timeout(None).unwrap();
            send_message(&mut stream, &write_file_message(&body));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        {
            let mut ui = SilentUi;
            let session = Session::open(&cfg, &mut ui).unwrap();
            let outcome = session
                .run("user-sync", &[String::from("//depot/asset.bin")])
                .unwrap();
            assert!(!outcome.error);
        }
        server.join().unwrap();
        assert_eq!(fs::read(&target).unwrap(), data);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Runs one command against `serve`, which speaks after the greeting.
    fn against(
        dir: &Path,
        func: &'static str,
        serve: impl FnOnce(&mut std::net::TcpStream) + Send + 'static,
    ) -> (Outcome, Vec<(String, bool)>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = sync_config(listener.local_addr().unwrap().port(), dir);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, false, func);
            serve(&mut stream);
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });
        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let session = Session::open(&cfg, &mut ui).unwrap();
        let outcome = session.run(func, &[]).unwrap();
        server.join().unwrap();
        (outcome, ui.lines)
    }

    #[test]
    fn a_packed_body_is_unpacked_and_a_damaged_one_refused() {
        let dir = temp_dir("download-packed").canonicalize().unwrap();
        // Larger than any single step, and packed to almost nothing.
        let data = vec![7u8; 3_000_000];
        let mut packer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        packer.write_all(&data).unwrap();
        let packed = packer.finish().unwrap();
        for damaged in [false, true] {
            let target = dir.join(format!("{damaged}.bin"));
            let (path, digest, mut body) = (target.clone(), md5_hex(&data), packed.clone());
            if damaged {
                body.truncate(packed.len() / 2);
            }
            let (outcome, _) = against(&dir, "user-sync", move |stream| {
                let mut open = open_file_message(&path, body.len() as u64, &digest, false);
                open.put("type", "301").put("perms", "ro");
                send_message(stream, &open);
                for part in body.chunks(1000) {
                    send_message(stream, &write_file_message(part));
                }
                send_message(stream, &close_file_message());
            });
            assert_eq!(outcome.error, damaged);
            assert_eq!(target.exists(), !damaged);
            #[cfg(unix)]
            if !damaged {
                use std::os::unix::fs::PermissionsExt;
                assert!(fs::read(&target).unwrap() == data);
                let mode = fs::metadata(&target).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o555);
            }
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no parts are left");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plain_body_labelled_packed_by_older_servers_is_kept() {
        let dir = temp_dir("download-mislabelled").canonicalize().unwrap();
        let target = dir.join("a");
        let path = target.clone();
        let (outcome, _) = against(&dir, "user-unshelve", move |stream| {
            let mut open = open_file_message(&path, 5, &md5_hex(b"plain"), false);
            open.put("type", "001").put("fileType", "text");
            send_message(stream, &open);
            send_message(stream, &write_file_message(b"plain"));
            send_message(stream, &close_file_message());
        });
        assert!(!outcome.error);
        assert_eq!(fs::read(&target).unwrap(), b"plain");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn submitted_files_become_read_only_unless_kept_open() {
        let dir = temp_dir("submit-settles").canonicalize().unwrap();
        for (perms, commits, readonly) in [
            ("ro", true, true),
            ("rox", true, true),
            ("rw", true, false),
            ("ro", false, false),
        ] {
            let path = dir.join("a");
            let _ = fs::remove_file(&path);
            fs::write(&path, "body").unwrap();
            let sent = path.clone();
            against(&dir, "user-submit", move |stream| {
                let mut ask = submit_file_message(sent.to_str().unwrap());
                ask.put("perms", perms);
                send_message(stream, &ask);
                for _ in 0..3 {
                    decode(stream).unwrap().unwrap();
                }
                if commits {
                    send_message(stream, &commit_ack_message(7));
                    decode(stream).unwrap().unwrap();
                }
            });
            let mode = fs::metadata(&path).unwrap().permissions();
            assert_eq!(mode.readonly(), readonly, "{perms} {commits}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// The reference server does not know about the change; the client has to.
    #[test]
    fn a_writable_file_is_kept_and_not_confirmed_when_asked_to() {
        let dir = temp_dir("noclobber").canonicalize().unwrap();
        for (name, local, writable, kept) in [
            ("changed", "mine", true, true),
            ("newest", "new", true, false),
            ("plain", "old", false, false),
        ] {
            for deleting in [false, true] {
                let kept = kept || (deleting && writable);
                let path = dir.join(name);
                let _ = fs::remove_file(&path);
                fs::write(&path, local).unwrap();
                set_perms(&path, if writable { "rw" } else { "ro" });
                let sent = path.clone();
                let (outcome, _) = against(&dir, "user-sync", move |stream| {
                    let mut open = open_file_message(&sent, 3, &md5_hex(b"new"), false);
                    open.put("noclobber", "true");
                    if deleting {
                        let mut delete = Message::new();
                        delete
                            .put("path", sent.to_str().unwrap())
                            .put("noclobber", "true")
                            .put("func", "client-DeleteFile");
                        send_message(stream, &delete);
                    } else {
                        send_message(stream, &open);
                        send_message(stream, &write_file_message(b"new"));
                        send_message(stream, &close_file_message());
                    }
                    let mut ack = Message::new();
                    ack.put("confirm", "dm-TookFile").put("func", "client-Ack");
                    send_message(stream, &ack);
                    let mut flush = Message::new();
                    flush.put("func", "flush1");
                    send_message(stream, &flush);
                    if !kept {
                        let answer = decode(stream).unwrap().unwrap();
                        assert_eq!(answer.func(), Some("dm-TookFile"));
                    }
                    assert_eq!(decode(stream).unwrap().unwrap().func(), Some("flush2"));
                });
                let case = format!("{name} deleting={deleting}");
                assert_eq!(outcome.error, kept, "{case}");
                let now = fs::read_to_string(&path).ok();
                let expected = match (kept, deleting) {
                    (true, _) => Some(local),
                    (false, true) => None,
                    (false, false) => Some("new"),
                };
                assert_eq!(now.as_deref(), expected, "{case}");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_move_is_confirmed_and_an_unknown_request_is_an_error() {
        let dir = temp_dir("move-confirm").canonicalize().unwrap();
        fs::write(dir.join("a"), "a").unwrap();
        let (from, to) = (dir.join("a"), dir.join("sub/b"));
        let (outcome, _) = against(&dir, "user-move", move |stream| {
            let mut ask = Message::new();
            ask.put("path", from.to_str().unwrap())
                .put("path2", to.to_str().unwrap())
                .put("workRec2", b"\xff\0".as_slice())
                .put("confirm", "dm-MoveFile")
                .put("func", "client-MoveFile");
            send_message(stream, &ask);
            let answer = decode(stream).unwrap().unwrap();
            assert_eq!(answer.func(), Some("dm-MoveFile"));
            assert_eq!(answer.get(b"workRec2"), Some(b"\xff\0".as_slice()));
        });
        assert!(!outcome.error);
        assert!(dir.join("a").exists(), "the caller renames it");
        let (outcome, lines) = against(&dir, "user-move", |stream| {
            let mut ask = Message::new();
            ask.put("func", "client-Unheard");
            send_message(stream, &ask);
        });
        assert!(outcome.error);
        assert!(lines[0].0.contains("client-Unheard"), "{lines:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_merge_sent_in_pieces_is_written_and_reported() {
        let dir = temp_dir("merge-pieces").canonicalize().unwrap();
        let inside = dir.join("a");
        let outside = dir.with_extension("outside");
        for path in [&inside, &outside] {
            fs::write(path, "1\n2\nmine\n").unwrap();
            let sent = path.clone();
            let kept = path == &outside;
            let (outcome, lines) = against(&dir, "user-resolve", move |stream| {
                let mut open = Message::new();
                open.put("path", sent.to_str().unwrap())
                    .put("func", "client-OpenMerge3");
                send_message(stream, &open);
                for (bits, data) in [
                    ("15", "1\n"),
                    ("5", "2\n"),
                    ("10", "theirs\n"),
                    ("15", ""),
                    ("12", "mine\n"),
                ] {
                    let mut piece = Message::new();
                    piece
                        .put("bits", bits)
                        .put("data", data)
                        .put("func", "client-WriteMerge");
                    send_message(stream, &piece);
                }
                let mut close = Message::new();
                close
                    .put("mergeAuto", "auto")
                    .put("mergeConfirm", "dm-ResolvedFile")
                    .put("mergeDecline", "dm-ResolvedFailed")
                    .put("integRec", b"\xff\0".as_slice())
                    .put("func", "client-CloseMerge");
                send_message(stream, &close);
                let answer = decode(stream).unwrap().unwrap();
                let (func, how) = match kept {
                    true => ("dm-ResolvedFailed", "skip"),
                    false => ("dm-ResolvedFile", "merged"),
                };
                assert_eq!(answer.func(), Some(func));
                assert_eq!(answer.get_str("mergeHow"), Some(how));
                assert_eq!(answer.get(b"integRec"), Some(b"\xff\0".as_slice()));
            });
            assert_eq!(outcome.error, kept, "{lines:?}");
        }
        assert_eq!(fs::read_to_string(&inside).unwrap(), "1\ntheirs\nmine\n");
        assert_eq!(fs::read_to_string(&outside).unwrap(), "1\n2\nmine\n");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&outside);
    }

    #[test]
    fn sync_keeps_a_file_with_local_work() {
        let dir = temp_dir("download-local-work").canonicalize().unwrap();
        let target = dir.join("asset.txt");
        // What is on disk, what the server says it was, and whether it stays.
        for (local, had, stays) in [
            (Some("mine"), Some(md5_hex(b"old")), true),
            (Some("mine"), Some(String::new()), true),
            (Some("old"), Some(md5_hex(b"old")), false),
            (Some("new"), Some(String::new()), false),
            (None, Some(md5_hex(b"old")), false),
            // An older server, or a forced sync.
            (Some("mine"), None, false),
        ] {
            let _ = fs::remove_file(&target);
            if let Some(text) = local {
                fs::write(&target, text).unwrap();
            }
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let path = target.clone();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                greeting(&mut stream, false);
                let mut open = open_file_message(&path, 3, &md5_hex(b"new"), false);
                if let Some(had) = &had {
                    open.put("haveDigest", had.as_str());
                }
                send_message(&mut stream, &open);
                send_message(&mut stream, &write_file_message(b"new"));
                send_message(&mut stream, &close_file_message());
                let mut ack = Message::new();
                ack.put("confirm", "dm-TookFile")
                    .put("decline", "dm-SkippedFile")
                    .put("func", "client-Ack");
                send_message(&mut stream, &ack);
                let answer = decode(&mut stream).unwrap().unwrap();
                send_message(&mut stream, &release_message());
                let _ = decode(&mut stream);
                answer.func().unwrap().to_string()
            });
            let cfg = sync_config(port, &dir);
            let mut ui = SilentUi;
            let session = Session::open(&cfg, &mut ui).unwrap();
            let outcome = session.run("user-sync", &[]).unwrap();
            let (text, answer) = match stays {
                true => ("mine", "dm-SkippedFile"),
                false => ("new", "dm-TookFile"),
            };
            assert_eq!(fs::read_to_string(&target).unwrap(), text, "{local:?}");
            assert_eq!(server.join().unwrap(), answer, "{local:?}");
            assert_eq!(outcome.error, stays, "{local:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// The merge replaces only the copy the server was given.
    #[test]
    fn resolve_writes_the_merge_unless_the_file_changed() {
        let dir = temp_dir("resolve-merge").canonicalize().unwrap();
        let target = dir.join("asset.txt");
        for (saved_meanwhile, merged, text) in
            [(false, false, "new"), (true, false, "later"), (false, true, "mine")]
        {
            fs::write(&target, "mine").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let path = target.clone();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let asked = greeting_for(&mut stream, false, "user-resolve");
                let merges = asked.get_str("resolveMerge") == Some("1");
                assert_eq!(merges, !merged);
                if merges {
                    let mut ask = Message::new();
                    ask.put("path", path.to_str().unwrap())
                        .put("open", "server-ResolveOpen")
                        .put("write", "server-ResolveData")
                        .put("confirm", "server-ResolveFile")
                        .put("func", "client-SendFile");
                    send_message(&mut stream, &ask);
                    let mut copy = Vec::new();
                    loop {
                        let frame = decode(&mut stream).unwrap().unwrap();
                        copy.extend_from_slice(frame.get(b"data").unwrap_or_default());
                        if frame.func() == Some("server-ResolveFile") {
                            break;
                        }
                    }
                    assert_eq!(copy, b"mine");
                    if saved_meanwhile {
                        fs::write(&path, "later").unwrap();
                    }
                    let mut open = open_file_message(&path, 3, &md5_hex(b"new"), false);
                    open.put("haveDigest", md5_hex(b"mine")).put("resolveAck", "1");
                    send_message(&mut stream, &open);
                    send_message(&mut stream, &write_file_message(b"new"));
                    send_message(&mut stream, &close_file_message());
                    let answer = decode(&mut stream).unwrap().unwrap();
                    let status = if saved_meanwhile { "error" } else { "ok" };
                    assert_eq!(answer.func(), Some("client-ResolveAck"));
                    assert_eq!(answer.get_str("status"), Some(status));
                }
                send_message(&mut stream, &release_message());
                let _ = decode(&mut stream);
            });
            let cfg = sync_config(port, &dir);
            let mut ui = SilentUi;
            let session = Session::open(&cfg, &mut ui).unwrap().already_merged(merged);
            let outcome = session.run("user-resolve", &["-af".to_string()]).unwrap();
            server.join().unwrap();
            assert_eq!(fs::read_to_string(&target).unwrap(), text);
            assert_eq!(outcome.error, saved_meanwhile);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&target).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o755);
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rejected_open_still_answers_the_resume_negotiation() {
        let dir = temp_dir("download-reject").canonicalize().unwrap();
        let data = b"server-pushed body".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let digest_server = digest.clone();
        let body_data = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, true);
            // A path outside the workspace is rejected locally, but the
            // client must still answer the negotiation so the server proceeds.
            send_message(
                &mut stream,
                &open_file_message(Path::new("/etc/passwd"), size, &digest_server, true),
            );
            let request = read_resume_request(&mut stream);
            assert_eq!(request.get_str("offset"), Some("0"));
            accept_resume(&mut stream, 0, size, &digest_server);
            send_message(&mut stream, &write_file_message(&body_data));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        let outcome = {
            let mut ui = SilentUi;
            let session = Session::open(&cfg, &mut ui).unwrap();
            session
                .run("user-sync", &[String::from("//depot/asset.bin")])
                .unwrap()
        };
        server.join().unwrap();
        assert!(outcome.error, "the rejected path sets the error status");
        assert!(!dir.join("passwd").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_oversized_resume_part_is_discarded_before_writing() {
        let dir = temp_dir("download-oversized").canonicalize().unwrap();
        let target = dir.join("asset.bin");
        let digest = md5_hex(b"small");
        let part = download_part_path(&target, 5, &digest);
        fs::write(&part, vec![0u8; 64]).unwrap();
        let (file, offset, _context) = open_resume_part(&part, 5).unwrap();
        assert_eq!(offset, 0);
        assert_eq!(file.metadata().unwrap().len(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    fn print_config(port: u16, dir: &Path, target: Option<&Path>) -> Config {
        let mut cfg = sync_config(port, dir);
        cfg.print_output = target.map(Path::to_path_buf);
        cfg
    }

    #[test]
    fn file_backed_print_keeps_a_part_then_finishes_at_the_offset() {
        let dir = temp_dir("print-resume").canonicalize().unwrap();
        let target = dir.join("print.out");
        let data = b"the whole printed revision, split across attempts".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;
        let part = download_part_path(&target, size, &digest);
        let prefix_len = 18;

        // First attempt: the server offers the exact body, the client sends its
        // empty part offset, then the connection drops before close.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_first = target.clone();
        let digest_first = digest.clone();
        let prefix = data[..prefix_len].to_vec();
        let first = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let command = greeting_for(&mut stream, true, "user-print");
            assert_eq!(command.get_str("printResume"), Some("1"));
            assert_eq!(
                command.get_str("printPath"),
                Some(target_first.to_string_lossy().as_ref())
            );
            send_message(
                &mut stream,
                &print_open_message(&target_first, size, &digest_first, true),
            );
            let request = read_resume_request(&mut stream);
            assert_eq!(request.get_str("handle"), Some("print"));
            assert_eq!(request.get_str("offset"), Some("0"));
            accept_resume_for(&mut stream, "print", 0, size, &digest_first);
            send_message(&mut stream, &write_file_message_for("print", &prefix));
            // Returning drops the stream without close or release.
        });

        {
            let mut ui = SilentUi;
            let cfg = print_config(port, &dir, Some(&target));
            let session = Session::open(&cfg, &mut ui).unwrap();
            let result = session.run("user-print", &[String::from("//depot/asset.bin")]);
            assert!(result.is_err(), "the interrupted print reports an error");
        }
        first.join().unwrap();
        assert_eq!(fs::read(&part).unwrap(), data[..prefix_len].to_vec());
        assert_eq!(
            fs::read(&target).unwrap(),
            Vec::<u8>::new(),
            "an incomplete print is never published"
        );

        // Second attempt: the retained part length is offered and the server
        // sends only the tail; the whole body then verifies and is published.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_second = target.clone();
        let digest_second = digest.clone();
        let tail = data[prefix_len..].to_vec();
        let second = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, true, "user-print");
            send_message(
                &mut stream,
                &print_open_message(&target_second, size, &digest_second, true),
            );
            let request = read_resume_request(&mut stream);
            assert_eq!(
                request.get_str("offset"),
                Some(prefix_len.to_string().as_str())
            );
            accept_resume_for(&mut stream, "print", prefix_len as u64, size, &digest_second);
            send_message(&mut stream, &write_file_message_for("print", &tail));
            send_message(&mut stream, &close_file_message_for("print"));
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        {
            let mut ui = SilentUi;
            let cfg = print_config(port, &dir, Some(&target));
            let session = Session::open(&cfg, &mut ui).unwrap();
            let outcome = session
                .run("user-print", &[String::from("//depot/asset.bin")])
                .unwrap();
            assert!(!outcome.error);
        }
        second.join().unwrap();
        assert_eq!(fs::read(&target).unwrap(), data);
        assert!(!part.exists(), "a completed print removes its part");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_print_offset_restarts_and_the_part_is_cleaned_up() {
        let dir = temp_dir("print-restart").canonicalize().unwrap();
        let target = dir.join("print.out");
        let data = b"the server rejects the stale print prefix".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;
        let part = download_part_path(&target, size, &digest);
        fs::write(&part, &data[..8]).unwrap();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_server = target.clone();
        let digest_server = digest.clone();
        let body = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, true, "user-print");
            send_message(
                &mut stream,
                &print_open_message(&target_server, size, &digest_server, true),
            );
            let request = read_resume_request(&mut stream);
            assert_eq!(request.get_str("offset"), Some("8"));
            // The stale prefix is rejected: the server restarts at zero.
            accept_resume_for(&mut stream, "print", 0, size, &digest_server);
            send_message(&mut stream, &write_file_message_for("print", &body));
            send_message(&mut stream, &close_file_message_for("print"));
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        {
            let mut ui = SilentUi;
            let cfg = print_config(port, &dir, Some(&target));
            let session = Session::open(&cfg, &mut ui).unwrap();
            let outcome = session
                .run("user-print", &[String::from("//depot/asset.bin")])
                .unwrap();
            assert!(!outcome.error);
        }
        server.join().unwrap();
        assert_eq!(fs::read(&target).unwrap(), data);
        assert!(!part.exists(), "the restarted body replaces the stale part");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_terminal_print_never_asks_for_resume() {
        let dir = temp_dir("print-terminal").canonicalize().unwrap();
        let data = b"terminal print body".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let command = greeting_for(&mut stream, true, "user-print");
            // No file destination means no print resume fields and no wait.
            assert_eq!(command.get_str("printResume"), None);
            assert_eq!(command.get_str("printPath"), None);
            let mut out = Message::new();
            out.put("data", body.clone())
                .put("commit", "")
                .put("func", "client-OutputBinary");
            send_message(&mut stream, &out);
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
            assert_eq!(size, body.len() as u64);
            assert_eq!(digest, md5_hex(&body));
        });

        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let outcome = {
            let cfg = print_config(port, &dir, None);
            let session = Session::open(&cfg, &mut ui).unwrap();
            session
                .run("user-print", &[String::from("//depot/asset.bin")])
                .unwrap()
        };
        server.join().unwrap();
        assert!(!outcome.error);
        assert_eq!(ui.texts.concat(), data);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_server_without_the_capability_writes_the_print_file_without_resuming() {
        let dir = temp_dir("print-nonresume").canonicalize().unwrap();
        let target = dir.join("print.out");
        let data = b"whole print body from a plain server".to_vec();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // The client advertises, but this server does not negotiate.
            let command = greeting_for(&mut stream, false, "user-print");
            // The request goes out with the greeting, before the server has
            // said what it can do.
            assert_eq!(command.get_str("printResume"), Some("1"));
            let mut out = Message::new();
            out.put("data", body.clone())
                .put("commit", "")
                .put("func", "client-OutputBinary");
            send_message(&mut stream, &out);
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        {
            let mut ui = SilentUi;
            let cfg = print_config(port, &dir, Some(&target));
            let session = Session::open(&cfg, &mut ui).unwrap();
            let outcome = session
                .run("user-print", &[String::from("//depot/asset.bin")])
                .unwrap();
            assert!(!outcome.error);
        }
        server.join().unwrap();
        assert_eq!(fs::read(&target).unwrap(), data);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_runs_through_an_http_connect_proxy() {
        use std::io::{Read, Write};
        use std::net::{Shutdown, TcpListener, TcpStream};

        let dir = temp_dir("proxy-sync").canonicalize().unwrap();
        let target = dir.join("proxied.txt");
        let data = b"proxied content".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_path = target.clone();
        let digest_for_server = digest.clone();
        let body = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, false);
            send_message(
                &mut stream,
                &open_file_message(&target_path, size, &digest_for_server, false),
            );
            send_message(&mut stream, &write_file_message(&body));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let expected = format!("CONNECT 127.0.0.1:{port} HTTP/1.1");
            let text = String::from_utf8_lossy(&head);
            assert_eq!(text.lines().next(), Some(expected.as_str()));
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();

            let mut upstream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let mut client_read = stream.try_clone().unwrap();
            let mut upstream_write = upstream.try_clone().unwrap();
            let up = std::thread::spawn(move || {
                let _ = std::io::copy(&mut client_read, &mut upstream_write);
                let _ = upstream_write.shutdown(Shutdown::Write);
            });
            let _ = std::io::copy(&mut upstream, &mut stream);
            let _ = stream.shutdown(Shutdown::Write);
            let _ = up.join();
        });

        let cfg = sync_config(port, &dir);
        let proxy_cfg = ProxyConfig {
            kind: net::ProxyKind::HttpConnect,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let outcome = {
            let mut ui = SilentUi;
            let session =
                Session::open_with_proxy(&cfg, &mut ui, Some(&proxy_cfg)).unwrap();
            session
                .run("user-sync", &[String::from("//depot/proxied.txt")])
                .unwrap()
        };

        server.join().unwrap();
        proxy.join().unwrap();
        assert!(!outcome.error);
        assert_eq!(fs::read(&target).unwrap(), data);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_with_proxy_and_cancel_report_stops_before_dialing_when_pre_cancelled() {
        use std::net::TcpListener;

        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        proxy_listener.set_nonblocking(true).unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();

        let token = CancelToken::new();
        token.cancel();
        let cfg = test_config(1);
        let proxy_cfg = ProxyConfig {
            kind: net::ProxyKind::HttpConnect,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let mut ui = SilentUi;
        let failure = Session::open_with_proxy_and_cancel_report(
            &cfg,
            &mut ui,
            Some(token),
            Some(&proxy_cfg),
        )
        .err()
        .expect("pre-cancelled proxy open must fail");
        match failure {
            RunFailure::Cancelled(report) => {
                assert_eq!(report, CancelReport::default());
            }
            RunFailure::Transport(message) => {
                panic!("a pre-cancelled proxied open is not a transport error: {message}")
            }
        }
        assert_eq!(
            proxy_listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "a pre-cancelled open must not dial the proxy"
        );
    }

    #[test]
    fn open_with_proxy_and_cancel_report_routes_through_http_connect_proxy() {
        use std::io::{Read, Write};
        use std::net::{Shutdown, TcpListener, TcpStream};

        let dir = temp_dir("proxy-cancel-sync").canonicalize().unwrap();
        let target = dir.join("proxied.txt");
        let data = b"proxied cancellable content".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_path = target.clone();
        let digest_for_server = digest.clone();
        let body = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, false);
            send_message(
                &mut stream,
                &open_file_message(&target_path, size, &digest_for_server, false),
            );
            send_message(&mut stream, &write_file_message(&body));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let expected = format!("CONNECT 127.0.0.1:{port} HTTP/1.1");
            let text = String::from_utf8_lossy(&head);
            assert_eq!(text.lines().next(), Some(expected.as_str()));
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();

            let mut upstream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let mut client_read = stream.try_clone().unwrap();
            let mut upstream_write = upstream.try_clone().unwrap();
            let up = std::thread::spawn(move || {
                let _ = std::io::copy(&mut client_read, &mut upstream_write);
                let _ = upstream_write.shutdown(Shutdown::Write);
            });
            let _ = std::io::copy(&mut upstream, &mut stream);
            let _ = stream.shutdown(Shutdown::Write);
            let _ = up.join();
        });

        let cfg = sync_config(port, &dir);
        let proxy_cfg = ProxyConfig {
            kind: net::ProxyKind::HttpConnect,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let token = CancelToken::new();
        let outcome = {
            let mut ui = SilentUi;
            let session = Session::open_with_proxy_and_cancel_report(
                &cfg,
                &mut ui,
                Some(token),
                Some(&proxy_cfg),
            )
            .unwrap();
            session
                .run_cancellable("user-sync", &[String::from("//depot/proxied.txt")])
                .unwrap()
        };

        server.join().unwrap();
        proxy.join().unwrap();
        assert!(!outcome.error);
        assert_eq!(fs::read(&target).unwrap(), data);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_with_proxy_and_cancel_report_reports_cancel_for_proxied_session() {
        use std::io::{Read, Write};
        use std::net::{Shutdown, TcpListener, TcpStream};
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, false);
            started_tx.send(()).unwrap();
            // Hold the proxied command open until the client shuts down the socket.
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert!(read.is_err() || read.unwrap() == 0);
        });

        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let expected = format!("CONNECT 127.0.0.1:{port} HTTP/1.1");
            let text = String::from_utf8_lossy(&head);
            assert_eq!(text.lines().next(), Some(expected.as_str()));
            stream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();

            let mut upstream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let mut client_read = stream.try_clone().unwrap();
            let mut upstream_write = upstream.try_clone().unwrap();
            let up = std::thread::spawn(move || {
                let _ = std::io::copy(&mut client_read, &mut upstream_write);
                let _ = upstream_write.shutdown(Shutdown::Write);
            });
            let _ = std::io::copy(&mut upstream, &mut stream);
            let _ = stream.shutdown(Shutdown::Write);
            let _ = up.join();
        });

        let cfg = test_config(port);
        let proxy_cfg = ProxyConfig {
            kind: net::ProxyKind::HttpConnect,
            host: "127.0.0.1".to_string(),
            port: proxy_port,
        };
        let token = CancelToken::new();
        let worker_token = token.clone();
        let worker = std::thread::spawn(move || {
            let mut ui = SilentUi;
            let session = Session::open_with_proxy_and_cancel_report(
                &cfg,
                &mut ui,
                Some(worker_token),
                Some(&proxy_cfg),
            )
            .unwrap();
            session.run_cancellable("user-sync", &[String::from("//depot/...")])
        });

        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the proxied command must reach the server");
        token.cancel();

        let failure = worker
            .join()
            .unwrap()
            .err()
            .expect("the cancelled proxied command must fail");
        match failure {
            RunFailure::Cancelled(report) => {
                assert_eq!(report.command, "user-sync");
                assert!(report.transferred.is_empty());
                assert_eq!(report.transferred_bytes, 0);
                assert_eq!(report.partial_bytes, 0);
                assert!(report.uploaded.is_empty());
                assert_eq!(report.commit_requested, None);
            }
            RunFailure::Transport(message) => {
                panic!("a deliberate cancel over a proxy is not a transport error: {message}")
            }
        }
        server.join().unwrap();
        proxy.join().unwrap();
    }

    #[test]
    fn open_with_proxy_and_cancel_report_reports_proxy_rejection_as_transport_error() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let server_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        server_listener.set_nonblocking(true).unwrap();
        let server_port = server_listener.local_addr().unwrap().port();

        let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = proxy_listener.local_addr().unwrap().port();
        let proxy = std::thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n")
                .unwrap();
        });

        let cfg = test_config(server_port);
        let proxy_cfg = ProxyConfig {
            kind: net::ProxyKind::HttpConnect,
            host: "127.0.0.1".to_string(),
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
        .expect("a rejected proxy tunnel must fail");
        match failure {
            RunFailure::Transport(message) => {
                assert!(message.contains("403"), "expected 403 in {message}");
            }
            RunFailure::Cancelled(report) => {
                panic!("a proxy rejection must not be classified as cancel: {report:?}")
            }
        }
        assert_eq!(
            server_listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "a rejected proxy tunnel must not fall back to a direct connection"
        );
        proxy.join().unwrap();
    }

    #[test]
    fn open_with_proxy_and_cancel_report_connects_directly_when_proxy_is_none() {
        use std::net::TcpListener;

        let dir = temp_dir("proxy-cancel-direct").canonicalize().unwrap();
        let target = dir.join("direct.txt");
        let data = b"direct content".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let target_path = target.clone();
        let digest_for_server = digest.clone();
        let body = data.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, false);
            send_message(
                &mut stream,
                &open_file_message(&target_path, size, &digest_for_server, false),
            );
            send_message(&mut stream, &write_file_message(&body));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        let outcome = {
            let mut ui = SilentUi;
            let session = Session::open_with_proxy_and_cancel_report(
                &cfg,
                &mut ui,
                Some(CancelToken::new()),
                None,
            )
            .unwrap();
            session
                .run_cancellable("user-sync", &[String::from("//depot/direct.txt")])
                .unwrap()
        };

        server.join().unwrap();
        assert!(!outcome.error);
        assert_eq!(fs::read(&target).unwrap(), data);
        let _ = fs::remove_dir_all(&dir);
    }

    const MAIN_STREAM_SPEC: &str = concat!(
        "# A ForceCraft Stream Specification.\n#\n\n",
        "Stream:\t//depot/main\n\n",
        "Update:\t2026/12/06 12:00:00\n\n",
        "Owner:\talice\n\n",
        "Name:\tmain\n\n",
        "Parent:\tnone\n\n",
        "Type:\tmainline\n\n",
        "Description:\n\tMainline.\n\n",
        "Options:\tallsubmit unlocked notoparent nofromparent mergedown\n\n",
        "ParentView:\tinherit\n\n",
        "Paths:\n\tshare ...\n",
    );

    fn stream_template(stream: &str) -> String {
        format!(
            "# A ForceCraft Stream Specification.\n#\n\nStream:\t{stream}\n\nOwner:\ttester\n\nName:\t{}\n\nParent:\tnone\n\nType:\tmainline\n\nDescription:\n\tCreated by tester.\n\nOptions:\tallsubmit unlocked notoparent nofromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n",
            stream.rsplit('/').next().unwrap_or("main")
        )
    }

    fn client_spec_with_stream(stream: &str) -> String {
        format!(
            "# A ForceCraft Client Specification.\n#\n\nClient:\tws\n\nOwner:\talice\n\nRoot:\t/tmp/ws\n\nOptions:\tnoallwrite noclobber nocompress unlocked nomodtime normdir noaltsync\n\nSubmitOptions:\tsubmitunchanged\n\nView:\n\t//depot/... //ws/...\n\nStream:\t{stream}\n"
        )
    }

    #[test]
    fn stream_view_maps_share_import_and_exclude_paths() {
        let spec = concat!(
            "Stream:\t//depot/dev\n\n",
            "Parent:\t//depot/main\n\n",
            "Paths:\n",
            "\tshare ...\n",
            "\tshare src/...\n",
            "\timport //depot/lib/... shared/lib\n",
            "\timport ...\n",
            "\texclude secret/...\n",
        );
        assert_eq!(
            stream_view_lines("ws", spec).unwrap(),
            vec![
                "//depot/dev/... //ws/...".to_string(),
                "//depot/dev/src/... //ws/src/...".to_string(),
                "//depot/lib/... //ws/shared/lib/...".to_string(),
                "//depot/main/... //ws/main/...".to_string(),
                "-//depot/dev/secret/... //ws/secret/...".to_string(),
            ]
        );
    }

    #[test]
    fn stream_workspace_replaces_the_hand_written_view() {
        let updated = stream_aware_input(
            &client_spec_with_stream("//depot/main"),
            "ws",
            |_| Ok(MAIN_STREAM_SPEC.to_string()),
        )
        .unwrap();
        assert!(updated.contains("Stream:\t//depot/main\n"));
        assert!(updated.contains("View:\n\t//depot/main/... //ws/...\n"));
        assert!(!updated.contains("//depot/... //ws/..."));
        assert!(updated.contains("Owner:\talice\n"));
        assert!(updated.contains("SubmitOptions:\tsubmitunchanged\n"));
        // Saving the read-back form again is stable.
        assert_eq!(
            stream_aware_input(&updated, "ws", |_| Ok(MAIN_STREAM_SPEC.to_string())).unwrap(),
            updated
        );
    }

    #[test]
    fn non_stream_workspace_keeps_its_bytes() {
        let spec = "# A ForceCraft Client Specification.\n#\n\nClient:\tws\n\nRoot:\t/tmp/ws\n\nView:\n\t//depot/... //ws/...\n";
        let updated = stream_aware_input(spec, "ws", |_| {
            panic!("a non-stream save must not query a stream")
        })
        .unwrap();
        assert_eq!(updated, spec);
    }

    #[test]
    fn invalid_and_missing_streams_are_refused_before_save() {
        let invalid = client_spec_with_stream("not-a-depot-path");
        let error = stream_aware_input(&invalid, "ws", |_| {
            panic!("an invalid name must not query a stream")
        })
        .unwrap_err();
        assert!(error.contains("not a depot path"), "{error}");

        let missing = client_spec_with_stream("//depot/missing");
        let error = stream_aware_input(&missing, "ws", |_| {
            Ok(stream_template("//depot/missing"))
        })
        .unwrap_err();
        assert!(error.contains("doesn't exist"), "{error}");
    }

    #[test]
    fn stream_workspace_save_reads_the_stream_then_round_trips() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            // First connection: the workspace save. The client answers the
            // input request by fetching the stream on a second connection.
            let (mut save, _) = listener.accept().unwrap();
            greeting_for(&mut save, true, "user-client");
            let mut input = Message::new();
            input
                .put("confirm", "dm-UpdateClientSpec")
                .put("func2", "token")
                .put("func", "client-InputData");
            send_message(&mut save, &input);

            let (mut stream, _) = listener.accept().unwrap();
            let command = greeting_for(&mut stream, true, "user-stream");
            let args: Vec<String> = command
                .args()
                .iter()
                .map(|arg| String::from_utf8_lossy(arg).into_owned())
                .collect();
            assert_eq!(args, vec!["-o", "//depot/main"]);
            let mut spec = Message::new();
            spec.put("data", MAIN_STREAM_SPEC)
                .put("func", "client-OutputData");
            send_message(&mut stream, &spec);
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);

            let reply = decode(&mut save).unwrap().unwrap();
            assert_eq!(reply.func(), Some("dm-UpdateClientSpec"));
            let saved = reply.get_str("data").unwrap().to_string();
            tx.send(saved.clone()).unwrap();
            assert!(saved.contains("Stream:\t//depot/main\n"));
            assert!(saved.contains("View:\n\t//depot/main/... //ws/...\n"));
            let mut message = Message::new();
            message
                .put("code0", "301996258")
                .put("fmt0", "%domainType% %domainName% saved.")
                .put("domainType", "Client")
                .put("domainName", "ws")
                .put("func", "client-Message");
            send_message(&mut save, &message);
            send_message(&mut save, &release_message());
            let _ = decode(&mut save);
        });

        let mut cfg = test_config(port);
        cfg.client = "ws".to_string();
        cfg.input_spec = Some(client_spec_with_stream("//depot/main"));
        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let outcome = {
            let session = Session::open(&cfg, &mut ui).unwrap();
            session.run("user-client", &["-i".to_string()]).unwrap()
        };
        assert!(!outcome.error);
        let saved = rx.recv().unwrap();
        assert!(saved.contains("Stream:\t//depot/main\n"));
        server.join().unwrap();
    }

    #[test]
    fn missing_stream_save_aborts_without_writing_a_workspace() {
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            // The save connection receives the workspace form request, then an
            // abort instead of an update after the lookup shows no saved stream.
            let (mut save, _) = listener.accept().unwrap();
            greeting_for(&mut save, true, "user-client");
            let mut input = Message::new();
            input
                .put("confirm", "dm-UpdateClientSpec")
                .put("func2", "token")
                .put("func", "client-InputData");
            send_message(&mut save, &input);

            let (mut stream, _) = listener.accept().unwrap();
            greeting_for(&mut stream, true, "user-stream");
            let mut spec = Message::new();
            spec.put("data", stream_template("//depot/missing"))
                .put("func", "client-OutputData");
            send_message(&mut stream, &spec);
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);

            let reply = decode(&mut save).unwrap().unwrap();
            assert_eq!(reply.func(), Some("dm-AbortCommand"));
            send_message(&mut save, &release_message());
            let _ = decode(&mut save);
        });

        let mut cfg = test_config(port);
        cfg.client = "ws".to_string();
        cfg.input_spec = Some(client_spec_with_stream("//depot/missing"));
        let mut ui = RecordingUi {
            lines: Vec::new(),
            texts: Vec::new(),
            debug: Vec::new(),
        };
        let outcome = {
            let session = Session::open(&cfg, &mut ui).unwrap();
            session.run("user-client", &["-i".to_string()]).unwrap()
        };
        assert!(outcome.error);
        assert!(
            ui.lines.iter().any(|(line, error)| *error
                && line.contains("Stream '//depot/missing' doesn't exist.")),
            "{:?}",
            ui.lines
        );
        server.join().unwrap();
    }

    #[test]
    fn detected_type_marks_binary_bytes_and_the_execute_bit() {
        let dir = temp_dir("filetype-detect");
        let text = dir.join("notes.txt");
        fs::write(&text, b"plain text\n").unwrap();
        assert_eq!(detect_local_filetype(&text), "text");

        let binary = dir.join("pixel.bin");
        fs::write(&binary, b"\x00\x01\x02").unwrap();
        assert_eq!(detect_local_filetype(&binary), "binary");

        let invalid = dir.join("latin1.txt");
        fs::write(&invalid, b"caf\xe9\n").unwrap();
        assert_eq!(detect_local_filetype(&invalid), "binary");
        assert_eq!(
            detect_local_filetype_with(&invalid, Charset::Iso8859_1),
            "text"
        );
        let nul = dir.join("nul-latin1.bin");
        fs::write(&nul, b"caf\xe9\x00\n").unwrap();
        assert_eq!(
            detect_local_filetype_with(&nul, Charset::Iso8859_1),
            "binary"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.join("run.sh");
            fs::write(&script, b"#!/bin/sh\necho hi\n").unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(detect_local_filetype(&script), "text+x");
            // A plain add never folds the local mode into the depot type.
            assert_eq!(detect_add_filetype(&script), "text");

            let tool = dir.join("tool.bin");
            fs::write(&tool, b"\x00\x01").unwrap();
            fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(detect_add_filetype(&tool), "binary");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn workspace_permissions_carry_write_and_execute_modifiers() {
        assert_eq!(perms_for_type("text"), "ro");
        assert_eq!(perms_for_type("text+w"), "rw");
        assert_eq!(perms_for_type("text+x"), "rox");
        assert_eq!(perms_for_type("text+wx"), "rwx");
        assert_eq!(perms_for_type("xtext"), "rox");
        assert_eq!(perms_for_type("XBINARY"), "rox");
        assert_eq!(perms_for_type("xtempobj"), "rwx");
        assert_eq!(perms_for_type("tempobj"), "rw");
        assert!(type_preserves_modtime("text+mk"));
        assert!(!type_preserves_modtime("text+k"));

        let dir = temp_dir("filetype-perms");
        let file = dir.join("mode.txt");
        fs::write(&file, b"x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            set_perms(&file, "ro");
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o444,
                "noallwrite leaves a plain text body read-only until checkout"
            );
            set_perms(&file, "rox");
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o555
            );
            set_perms(&file, "rwx");
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o755
            );
            set_perms(&file, "rw");
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o644
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn preserved_modtime_round_trips_through_the_download_path() {
        let dir = temp_dir("filetype-mtime");
        let file = dir.join("stamp.txt");
        fs::write(&file, b"x").unwrap();
        let stamp = 1_600_000_000i64;
        set_mtime(&file, stamp);
        let actual = fs::metadata(&file)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert_eq!(actual, stamp);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn sync_applies_type_mode_bits_and_preserved_modtime() {
        use std::net::TcpListener;
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("sync-type-mods").canonicalize().unwrap();
        let target = dir.join("script.sh");
        let data = b"#!/bin/sh\necho hi\n".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;
        let stamp = 1_600_000_000i64;
        let target_server = target.clone();
        let digest_server = digest.clone();
        let data_server = data.clone();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, false);
            let mut open = open_file_message(&target_server, size, &digest_server, false);
            open.put("fileType", "text+wxm")
                .put("mtime", stamp.to_string());
            send_message(&mut stream, &open);
            send_message(&mut stream, &write_file_message(&data_server));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        let mut ui = SilentUi;
        let session = Session::open(&cfg, &mut ui).unwrap();
        let outcome = session
            .run("user-sync", &[String::from("//depot/script.sh")])
            .unwrap();
        assert!(!outcome.error);
        server.join().unwrap();

        assert_eq!(fs::read(&target).unwrap(), data);
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o755
        );
        let actual = fs::metadata(&target)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert_eq!(actual, stamp);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn server_supplied_perms_take_precedence_over_the_type() {
        use std::net::TcpListener;
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("sync-server-perms").canonicalize().unwrap();
        let target = dir.join("tool.sh");
        let data = b"#!/bin/sh\necho hi\n".to_vec();
        let digest = md5_hex(&data);
        let size = data.len() as u64;
        let target_server = target.clone();
        let digest_server = digest.clone();
        let data_server = data.clone();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            greeting(&mut stream, false);
            let mut open = open_file_message(&target_server, size, &digest_server, false);
            open.put("fileType", "text").put("perms", "rwx");
            send_message(&mut stream, &open);
            send_message(&mut stream, &write_file_message(&data_server));
            send_message(&mut stream, &close_file_message());
            send_message(&mut stream, &release_message());
            let _ = decode(&mut stream);
        });

        let cfg = sync_config(port, &dir);
        let mut ui = SilentUi;
        let session = Session::open(&cfg, &mut ui).unwrap();
        let outcome = session
            .run("user-sync", &[String::from("//depot/tool.sh")])
            .unwrap();
        assert!(!outcome.error);
        server.join().unwrap();

        assert_eq!(fs::read(&target).unwrap(), data);
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o755
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
