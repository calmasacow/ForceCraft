//! Authoritative SQLite metadata store.
//!
//! File/revision, change, opened-file, per-client have and every named entity
//! map/set (clients, users, specs, jobs, archives, ...) live in normalized
//! tables so a save writes only the entries a command touched. Generic maps and
//! sets use one `specs(kind, id, body)` row per entry, with `kind` equal to the
//! `State` field name. Scalars and the few remaining list fields are serialized
//! as one JSON value in `meta('state')`. Content remains in the content-addressed
//! blob store; the database stores only ids/sizes/digests (and change/opened
//! bodies never carry content bytes, since shelved bodies are lazy blob
//! references).
//!
//! `state.json`/`state.json.prev` are read-only migration inputs after the
//! cutover. Named checkpoints/journals continue to use JSON snapshots.

use crate::{ChangeRecord, DirtyMap, DirtySet, FileRecord, OpenedFile, Revision, State};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS files (
    depot          TEXT PRIMARY KEY,
    body           TEXT NOT NULL,
    head_rev       INTEGER NOT NULL DEFAULT 0,
    head_type      TEXT NOT NULL DEFAULT '',
    content_id     TEXT NOT NULL DEFAULT '',
    content_size   INTEGER NOT NULL DEFAULT 0,
    content_digest TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS revisions (
    depot          TEXT NOT NULL,
    rev            INTEGER NOT NULL,
    body           TEXT NOT NULL,
    change         INTEGER NOT NULL DEFAULT 0,
    action         TEXT NOT NULL DEFAULT '',
    content_id     TEXT NOT NULL DEFAULT '',
    content_size   INTEGER NOT NULL DEFAULT 0,
    content_digest TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (depot, rev)
);
-- Revision history is ordered by `rev` under the primary key; these indexes
-- answer per-depot and cross-depot change filters (filelog @change, submitted
-- sets) without scanning the table.
CREATE INDEX IF NOT EXISTS revisions_depot_change ON revisions(depot, change);
CREATE INDEX IF NOT EXISTS revisions_change ON revisions(change);
CREATE TABLE IF NOT EXISTS changes (
    number INTEGER PRIMARY KEY,
    body   TEXT NOT NULL,
    user   TEXT NOT NULL DEFAULT '',
    client TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS changes_client ON changes(client);
CREATE INDEX IF NOT EXISTS changes_status ON changes(status);
CREATE TABLE IF NOT EXISTS opened (
    local     TEXT PRIMARY KEY,
    body      TEXT NOT NULL,
    depot     TEXT NOT NULL DEFAULT '',
    client    TEXT NOT NULL DEFAULT '',
    action    TEXT NOT NULL DEFAULT '',
    change    INTEGER NOT NULL DEFAULT 0,
    locked    INTEGER NOT NULL DEFAULT 0,
    file_type TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS opened_client ON opened(client);
CREATE INDEX IF NOT EXISTS opened_depot ON opened(depot);
CREATE TABLE IF NOT EXISTS have (
    client TEXT NOT NULL,
    depot  TEXT NOT NULL,
    local  TEXT NOT NULL DEFAULT '',
    rev    INTEGER NOT NULL DEFAULT 0,
    sync_time INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (client, depot)
);
CREATE INDEX IF NOT EXISTS have_client ON have(client);
CREATE INDEX IF NOT EXISTS have_depot ON have(depot);
CREATE TABLE IF NOT EXISTS meta (
    key  TEXT PRIMARY KEY,
    body TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS specs (
    kind TEXT NOT NULL,
    id   TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (kind, id)
);
CREATE TABLE IF NOT EXISTS quotas (
    scope TEXT NOT NULL,
    id TEXT NOT NULL,
    max_file_size INTEGER NOT NULL DEFAULT 0,
    max_bytes INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope, id)
);
";

fn secure_db_files(root: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let db = db_path(root);
        for path in [
            db.clone(),
            std::path::PathBuf::from(format!("{}-wal", db.display())),
            std::path::PathBuf::from(format!("{}-shm", db.display())),
        ] {
            if path.exists() {
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

pub fn db_path(root: &str) -> PathBuf {
    Path::new(root).join("metadata.db")
}


fn io_err(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::Other, error.to_string())
}

/// SQLite durability mode. `FULL` (default) fsyncs every commit and matches the
/// old fsync-per-save behaviour. `NORMAL` only syncs the WAL at checkpoints: a
/// power loss can lose recent commits but not corrupt the database. `OFF`
/// skips syncs entirely and is intended only for disposable test stores.
///
/// The opt-in strict WAL mode always wins: a per-command commit is only as
/// durable as its sync, so it forces `FULL` even when `FORCECRAFT_SYNC` asks
/// for a weaker mode.
fn strict_wal_requested() -> bool {
    std::env::var("FORCECRAFT_STRICT_WAL")
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

fn sync_mode() -> &'static str {
    static MODE: OnceLock<&'static str> = OnceLock::new();
    MODE.get_or_init(|| {
        if strict_wal_requested() {
            return "FULL";
        }
        match std::env::var("FORCECRAFT_SYNC") {
            Ok(value) => match value.trim().to_ascii_lowercase().as_str() {
                "normal" => "NORMAL",
                "off" | "none" => "OFF",
                _ => "FULL",
            },
            Err(_) => "FULL",
        }
    })
}

/// Open the database, switch it to a WAL configuration and make sure the
/// schema exists. Durability is selected by `FORCECRAFT_SYNC`
/// (`full`/`normal`/`off`).
fn open(root: &str) -> io::Result<Connection> {
    std::fs::create_dir_all(root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700));
    }
    let conn = Connection::open(db_path(root)).map_err(io_err)?;
    secure_db_files(root);
    conn.busy_timeout(Duration::from_secs(30)).map_err(io_err)?;
    // journal_mode returns the resulting mode, so query it instead of using
    // `pragma_update`.
    let _mode: String = conn
        .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
        .map_err(io_err)?;
    conn.pragma_update(None, "synchronous", sync_mode())
        .map_err(io_err)?;
    conn.execute_batch(SCHEMA).map_err(io_err)?;
    upgrade_have_sync_time(&conn)?;
    Ok(conn)
}

/// Databases created before `have.sync_time` keep their rows; add the column
/// once, defaulting older rows to zero.
fn upgrade_have_sync_time(conn: &Connection) -> io::Result<()> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(have)")
        .map_err(io_err)?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(io_err)?;
    let mut has_sync_time = false;
    for column in columns {
        if column.map_err(io_err)? == "sync_time" {
            has_sync_time = true;
        }
    }
    if !has_sync_time {
        conn.execute("ALTER TABLE have ADD COLUMN sync_time INTEGER NOT NULL DEFAULT 0", [])
            .map_err(io_err)?;
    }
    Ok(())
}

/// Load the authoritative metadata store, or `None` when it does not exist (or
/// cannot be read). The caller falls back to the legacy JSON snapshot and
/// migrates it.
pub fn exists(root: &str) -> bool {
    db_path(root).is_file()
}

/// True when the database has the schema but no state has ever been written.
/// This is the crash window between `open()` and the first save; it must not be
/// treated as corruption.
pub fn is_pristine(root: &str) -> bool {
    let Ok(conn) = open(root) else {
        return false;
    };
    let has_state: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'state')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(true);
    if has_state {
        return false;
    }
    for table in ["files", "revisions", "changes", "opened", "have"] {
        let count: i64 = conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get(0))
            .unwrap_or(1);
        if count != 0 {
            return false;
        }
    }
    let specs: i64 = conn
        .query_row(
            "SELECT count(*) FROM specs WHERE kind IN ('users','passwords','clients')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(1);
    specs == 0
}

/// Quick integrity check plus a parseable meta row. Used by strict startup.
pub fn integrity(root: &str) -> Result<(), String> {
    if !exists(root) {
        return Err("metadata.db is missing".to_string());
    }
    let conn = Connection::open(db_path(root)).map_err(|e| e.to_string())?;
    let check: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if !check.eq_ignore_ascii_case("ok") {
        return Err(format!("SQLite quick_check failed: {check}"));
    }
    let body: Option<String> = conn
        .query_row("SELECT body FROM meta WHERE key = 'state'", [], |row| row.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(body) = body else {
        return Err("metadata.db has no state row".to_string());
    };
    let value: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("state row is invalid JSON: {e}"))?;
    if !value.is_object() {
        return Err("state row is not a JSON object".to_string());
    }
    Ok(())
}

/// One quota row. `scope` is `"user"` or `"depot"`; a zero limit is unlimited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quota {
    pub scope: String,
    pub id: String,
    pub max_file_size: u64,
    pub max_bytes: u64,
}

/// Effective limits for one user/depot pair. Every field is a hard ceiling
/// unless it is zero, which means unlimited.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    pub max_file_size: u64,
    pub max_user_bytes: u64,
    pub max_depot_bytes: u64,
}

fn valid_quota_scope(scope: &str) -> io::Result<()> {
    match scope {
        "user" | "depot" => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "quota scope must be 'user' or 'depot'",
        )),
    }
}

fn env_u64(name: &str) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

/// Env-var defaults, read at call time. Zero/unset means unlimited.
pub fn default_limits() -> Limits {
    Limits {
        max_file_size: env_u64("FORCECRAFT_MAX_FILE_SIZE"),
        max_user_bytes: env_u64("FORCECRAFT_USER_QUOTA"),
        max_depot_bytes: env_u64("FORCECRAFT_DEPOT_QUOTA"),
    }
}

/// `u64` values are stored in SQLite's signed 64-bit INTEGER; clamp rather than
/// wrapping for absurd values.
fn clamp_i64(value: u64) -> i64 {
    value.min(i64::MAX as u64) as i64
}

fn row_u64(value: i64) -> u64 {
    value.max(0) as u64
}

fn min_nonzero(a: u64, b: u64) -> u64 {
    match (a, b) {
        (0, value) | (value, 0) => value,
        (left, right) => left.min(right),
    }
}

/// Open an existing database, or `None` when this root has no metadata store.
/// Opening runs the schema batch, so a pre-quota database gains the `quotas`
/// table here.
fn open_existing(root: &str) -> io::Result<Option<Connection>> {
    if !db_path(root).is_file() {
        return Ok(None);
    }
    open(root).map(Some)
}

/// Reserved `meta` key prefix for the replay counter of one forwarded replica.
///
/// The counter is receiver-local bookkeeping, like `replication.stamp`: it is
/// never part of `State` and is never replicated to a peer. Keeping it in the
/// same SQLite store as the rest of the authoritative metadata makes the value
/// durable across restarts and shared by every connection thread.
const FORWARD_COUNTER_PREFIX: &str = "forward-seq:";

fn forward_counter_key(replica: &str) -> io::Result<String> {
    if !forcecraft::repl::valid_replica_id(replica) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid forwarded replica identifier",
        ));
    }
    Ok(format!("{FORWARD_COUNTER_PREFIX}{replica}"))
}

/// Last counter accepted from `replica`, if one has been recorded.
#[allow(dead_code)] // read by tests and available for diagnostics
pub fn forward_counter(root: &str, replica: &str) -> io::Result<Option<u64>> {
    let key = forward_counter_key(replica)?;
    let conn = open(root)?;
    let body: Option<String> = conn
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .map_err(io_err)?;
    body.map(|text| {
        text.trim().parse::<u64>().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "stored forwarded counter is not a number",
            )
        })
    })
    .transpose()
}

/// Atomically accept `seq` for `replica` when it is strictly newer than the
/// last accepted value, and persist it before returning.
///
/// An `IMMEDIATE` transaction takes the write lock before the read, so two
/// concurrent frames from the same replica cannot both observe the old value.
/// A false result means the frame is a duplicate or a stale replay and must be
/// refused before any command state changes. An I/O error fails closed at the
/// caller as well.
pub fn accept_forward_counter(root: &str, replica: &str, seq: u64) -> io::Result<bool> {
    let key = forward_counter_key(replica)?;
    if seq == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "forwarded counter must be positive",
        ));
    }
    let mut conn = open(root)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io_err)?;
    let previous: Option<String> = tx
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .map_err(io_err)?;
    if let Some(text) = previous {
        let last = text.trim().parse::<u64>().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "stored forwarded counter is not a number",
            )
        })?;
        if seq <= last {
            return Ok(false);
        }
    }
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![key, seq.to_string()],
    )
    .map_err(io_err)?;
    tx.commit().map_err(io_err)?;
    Ok(true)
}

/// Local server identity and role record. It is metadata only and never part
/// of the replicated `State`, so a snapshot cannot overwrite the identity of
/// the server that received it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerIdentity {
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub epoch: u64,
    #[serde(default)]
    pub cursor: u64,
    /// The old master marks itself fenced after the operator raises the epoch.
    #[serde(default)]
    pub fenced: bool,
    /// A standby records that an operator promoted it to the commit role.
    #[serde(default)]
    pub promoted: bool,
    /// Highest epoch this server was promoted to; a second promotion without a
    /// newer epoch is refused.
    #[serde(default)]
    pub promoted_epoch: u64,
    /// New commit address/epoch learned from a signed failover notice.
    #[serde(default)]
    pub reconnect_to: String,
    #[serde(default)]
    pub reconnect_epoch: u64,
    /// Set when a fenced old master reconciled with a promoted commit server
    /// and was demoted to standby. The durable role survives restart even when
    /// the environment still describes a commit server.
    #[serde(default)]
    pub rejoined: bool,
    /// Promoted commit address this rejoined standby follows, pulls from and
    /// registers with when the environment does not name one explicitly.
    #[serde(default)]
    pub standby_target: String,
}

/// One standby registration in the commit server's topology registry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopologyRegistration {
    pub name: String,
    pub address: String,
    pub role: String,
    pub epoch: u64,
    pub cursor: u64,
    pub last_seen: u64,
}

/// Verified final catch-up from a fenced commit server. It is local metadata
/// and is never carried in a replicated snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailoverCatchup {
    pub source_name: String,
    pub source_address: String,
    pub fence_epoch: u64,
    pub snapshot_timestamp: u64,
    pub snapshot_digest: String,
    pub verified_at: u64,
}

/// Record of an operator-driven promotion and the open/lock transfer under the
/// new epoch. Refused entries are listed for re-establishment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailoverTransfer {
    pub epoch: u64,
    pub source_epoch: u64,
    pub source_name: String,
    pub source_address: String,
    pub snapshot_digest: String,
    pub transferred_opens: Vec<String>,
    pub transferred_locks: Vec<String>,
    pub refused: Vec<String>,
    pub promoted_at: u64,
}

const SERVER_IDENTITY_KEY: &str = "server-identity";
const TOPOLOGY_REGISTRY_KEY: &str = "topology-registry";
const FAILOVER_CATCHUP_KEY: &str = "failover-catchup";
const FAILOVER_TRANSFER_KEY: &str = "failover-transfer";
const DATASET_ID_KEY: &str = "dataset-id";

fn read_meta_text(conn: &Connection, key: &str) -> io::Result<Option<String>> {
    conn.query_row(
        "SELECT body FROM meta WHERE key = ?1",
        params![key],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(io_err)
}

/// Read the server-wide dataset identifier, if one has been persisted.
pub fn load_dataset_id(root: &str) -> io::Result<Option<String>> {
    if !exists(root) {
        return Ok(None);
    }
    let conn = open(root)?;
    let Some(text) = read_meta_text(&conn, DATASET_ID_KEY)? else {
        return Ok(None);
    };
    let id = text.trim().to_string();
    if id.is_empty() {
        Ok(None)
    } else {
        Ok(Some(id))
    }
}

/// Store the server-wide dataset identifier in the local metadata table.
pub fn store_dataset_id(root: &str, id: &str) -> io::Result<()> {
    let conn = open(root)?;
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![DATASET_ID_KEY, id],
    )
    .map_err(io_err)?;
    Ok(())
}

/// Aggregate depot statistics for servers whose file map is deferred.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DepotFileStats {
    pub revisions: u64,
    pub files: u64,
    pub bytes: u64,
    pub deleted: u64,
}

/// Count file rows, revision rows, stored bytes and deleted heads directly
/// from the metadata store. Used by `counters` so store-backed servers never
/// materialize the whole file map just to answer an aggregate.
pub fn depot_file_stats(root: &str) -> io::Result<DepotFileStats> {
    let path = db_path(root);
    if !path.is_file() {
        return Ok(DepotFileStats::default());
    }
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(io_err)?;
    conn.busy_timeout(Duration::from_secs(30)).map_err(io_err)?;
    let scalar = |sql: &str| -> io::Result<i64> {
        conn.query_row(sql, [], |row| row.get(0)).map_err(io_err)
    };
    let files = scalar("SELECT COUNT(*) FROM files")?.max(0) as u64;
    let deleted = scalar(
        "SELECT COUNT(*) FROM files WHERE json_extract(body, '$.head_action') IN ('delete', 'move/delete')",
    )?
    .max(0) as u64;
    let mut revisions = scalar("SELECT COUNT(*) FROM revisions")?.max(0) as u64;
    let mut bytes = scalar(
        "SELECT COALESCE(SUM(CASE WHEN action IN ('delete', 'move/delete') THEN 0 ELSE content_size END), 0) FROM revisions",
    )?
    .max(0) as u64;
    // Old records can have no revision rows; their head fields are the only
    // history available, matching the in-memory fallback.
    let orphan_revisions = scalar(
        "SELECT COALESCE(SUM(head_rev), 0) FROM files f WHERE NOT EXISTS (SELECT 1 FROM revisions r WHERE r.depot = f.depot)",
    )?
    .max(0) as u64;
    let orphan_bytes = scalar(
        "SELECT COALESCE(SUM(CASE WHEN json_extract(f.body, '$.head_action') IN ('delete', 'move/delete') THEN 0 ELSE f.content_size END), 0) FROM files f WHERE NOT EXISTS (SELECT 1 FROM revisions r WHERE r.depot = f.depot)",
    )?
    .max(0) as u64;
    revisions = revisions.saturating_add(orphan_revisions);
    bytes = bytes.saturating_add(orphan_bytes);
    Ok(DepotFileStats {
        revisions,
        files,
        bytes,
        deleted,
    })
}

fn parse_stored_identity(text: &str) -> io::Result<ServerIdentity> {
    serde_json::from_str(text).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stored server identity is malformed",
        )
    })
}

fn parse_stored_registry(text: &str) -> io::Result<Vec<TopologyRegistration>> {
    serde_json::from_str(text).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stored topology registry is malformed",
        )
    })
}

/// Read the persisted server identity, if one has been written.
pub fn load_server_identity(root: &str) -> io::Result<Option<ServerIdentity>> {
    if !exists(root) {
        return Ok(None);
    }
    let conn = open(root)?;
    let Some(text) = read_meta_text(&conn, SERVER_IDENTITY_KEY)? else {
        return Ok(None);
    };
    parse_stored_identity(&text).map(Some)
}

/// Load or create the local identity record and update its current role,
/// address and journal cursor. The name and epoch are kept across restarts;
/// `preferred_name` pins or changes the name when a valid identifier is given.
pub fn ensure_server_identity(
    root: &str,
    role: &str,
    address: &str,
    preferred_name: Option<&str>,
    cursor: u64,
) -> io::Result<ServerIdentity> {
    let conn = open(root)?;
    let existing = match read_meta_text(&conn, SERVER_IDENTITY_KEY)? {
        Some(text) => Some(parse_stored_identity(&text)?),
        None => None,
    };
    let name = match preferred_name.map(str::trim).filter(|value| !value.is_empty()) {
        Some(candidate) => {
            if !forcecraft::repl::valid_replica_id(candidate) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the server name must use only ASCII letters, digits, '.', '-' or '_' \
                     (at most 128 bytes)",
                ));
            }
            candidate.to_string()
        }
        None => match existing
            .as_ref()
            .map(|identity| identity.name.clone())
            .filter(|name| forcecraft::repl::valid_replica_id(name))
        {
            Some(name) => name,
            None => format!(
                "server-{}",
                forcecraft::repl::random_replica_id()
                    .map_err(|error| io::Error::new(io::ErrorKind::Other, error))?
            ),
        },
    };
    let epoch = existing.as_ref().map(|identity| identity.epoch).unwrap_or(0);
    // Fenced and promoted roles are durable operator decisions, not startup
    // defaults. A restart keeps them even when the environment still names the
    // old master or replica mode.
    let (
        role,
        fenced,
        promoted,
        promoted_epoch,
        reconnect_to,
        reconnect_epoch,
        rejoined,
        standby_target,
    ) = match existing.as_ref() {
        Some(identity) if identity.fenced || identity.role == "fenced" => (
            "fenced".to_string(),
            true,
            identity.promoted,
            identity.promoted_epoch,
            identity.reconnect_to.clone(),
            identity.reconnect_epoch,
            false,
            String::new(),
        ),
        Some(identity) if identity.promoted && identity.role == "commit" => (
            "commit".to_string(),
            false,
            true,
            identity.promoted_epoch.max(identity.epoch),
            identity.reconnect_to.clone(),
            identity.reconnect_epoch,
            false,
            String::new(),
        ),
        Some(identity) if identity.rejoined && identity.role == "standby" => (
            "standby".to_string(),
            false,
            false,
            identity.promoted_epoch,
            String::new(),
            0,
            true,
            identity.standby_target.clone(),
        ),
        _ => (
            role.to_string(),
            false,
            false,
            0,
            String::new(),
            0,
            false,
            String::new(),
        ),
    };
    let identity = ServerIdentity {
        name,
        role,
        address: address.to_string(),
        epoch,
        cursor,
        fenced,
        promoted,
        promoted_epoch,
        reconnect_to,
        reconnect_epoch,
        rejoined,
        standby_target,
    };
    let body = serde_json::to_string(&identity)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![SERVER_IDENTITY_KEY, body],
    )
    .map_err(io_err)?;
    Ok(identity)
}

/// Update the journal cursor recorded beside the local identity. This is
/// best-effort bookkeeping for standby status; the replication cursor file and
/// the replicated state remain authoritative for replication itself.
pub fn update_server_identity_cursor(root: &str, cursor: u64) -> io::Result<()> {
    if !exists(root) {
        return Ok(());
    }
    let conn = open(root)?;
    let Some(text) = read_meta_text(&conn, SERVER_IDENTITY_KEY)? else {
        return Ok(());
    };
    let mut identity = parse_stored_identity(&text)?;
    if identity.cursor == cursor {
        return Ok(());
    }
    identity.cursor = cursor;
    let body = serde_json::to_string(&identity)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![SERVER_IDENTITY_KEY, body],
    )
    .map_err(io_err)?;
    Ok(())
}

/// Raise the epoch and fence this commit server. A fenced server keeps serving
/// reads but the request gate refuses writes and lock decisions with an
/// explicit reason. Repeated fencing is refused rather than silently advancing
/// the epoch again.
pub fn fence_server_identity(root: &str) -> io::Result<ServerIdentity> {
    let mut conn = open(root)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io_err)?;
    let text: Option<String> = tx
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![SERVER_IDENTITY_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(io_err)?;
    let Some(text) = text else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "server identity is missing; start the server once before fencing it",
        ));
    };
    let mut identity = parse_stored_identity(&text)?;
    if identity.fenced || identity.role == "fenced" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "server is already fenced at epoch {}; no epoch change was made",
                identity.epoch
            ),
        ));
    }
    if identity.role != "commit" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only a commit server can be fenced; this server has the standby role",
        ));
    }
    identity.epoch = identity
        .epoch
        .checked_add(1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "epoch is exhausted"))?;
    identity.fenced = true;
    identity.role = "fenced".to_string();
    identity.reconnect_to.clear();
    identity.reconnect_epoch = 0;
    let body = serde_json::to_string(&identity)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![SERVER_IDENTITY_KEY, body],
    )
    .map_err(io_err)?;
    tx.commit().map_err(io_err)?;
    Ok(identity)
}

/// Apply a signed failover notice to a fenced server: record where clients and
/// brokers must reconnect and update the promoted server's registry row. Old
/// notices never overwrite a newer reconnect epoch.
pub fn notify_fenced_server(
    root: &str,
    new_name: &str,
    new_address: &str,
    new_epoch: u64,
    now: u64,
) -> io::Result<ServerIdentity> {
    let mut conn = open(root)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io_err)?;
    let text: Option<String> = tx
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![SERVER_IDENTITY_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(io_err)?;
    let Some(text) = text else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "server identity is missing",
        ));
    };
    let mut identity = parse_stored_identity(&text)?;
    if !identity.fenced && identity.role != "fenced" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only a fenced server accepts a failover notice",
        ));
    }
    if new_epoch < identity.reconnect_epoch {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "failover notice epoch {new_epoch} is older than the recorded reconnect epoch {}",
                identity.reconnect_epoch
            ),
        ));
    }
    identity.reconnect_to = new_address.to_string();
    identity.reconnect_epoch = new_epoch;
    let body = serde_json::to_string(&identity)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![SERVER_IDENTITY_KEY, body],
    )
    .map_err(io_err)?;

    if new_name != identity.name {
        let registry_text: Option<String> = tx
            .query_row(
                "SELECT body FROM meta WHERE key = ?1",
                params![TOPOLOGY_REGISTRY_KEY],
                |row| row.get(0),
            )
            .optional()
            .map_err(io_err)?;
        let mut entries = match registry_text {
            Some(text) => parse_stored_registry(&text)?,
            None => Vec::new(),
        };
        let promoted = TopologyRegistration {
            name: new_name.to_string(),
            address: new_address.to_string(),
            role: "commit".to_string(),
            epoch: new_epoch,
            cursor: 0,
            last_seen: now,
        };
        if let Some(slot) = entries.iter_mut().find(|entry| entry.name == new_name) {
            let cursor = slot.cursor;
            *slot = TopologyRegistration { cursor, ..promoted };
        } else {
            entries.push(promoted);
        }
        entries.sort_by(|left, right| left.name.cmp(&right.name));
        let registry =
            serde_json::to_string(&entries).map_err(|error| {
                io::Error::new(io::ErrorKind::InvalidData, error.to_string())
            })?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
            params![TOPOLOGY_REGISTRY_KEY, registry],
        )
        .map_err(io_err)?;
    }
    tx.commit().map_err(io_err)?;
    Ok(identity)
}

/// Demote a fenced old master to a standby after it has reconciled with a
/// promoted commit server at a newer epoch. The transaction keeps the old
/// server's name, adopts the promoted epoch and cursor, records the promoted
/// commit as its persistent standby target, and refreshes the promoted
/// server's registry row. A fenced server whose local epoch is not behind the
/// promoted epoch is refused instead of overwriting a newer identity.
pub fn rejoin_server_as_standby(
    root: &str,
    target_name: &str,
    target_address: &str,
    target_epoch: u64,
    cursor: u64,
    now: u64,
) -> io::Result<ServerIdentity> {
    if !forcecraft::repl::valid_replica_id(target_name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "promoted commit server name is invalid",
        ));
    }
    if target_address.is_empty() || target_address.len() > 256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "promoted commit server address is invalid",
        ));
    }
    let mut conn = open(root)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io_err)?;
    let text: Option<String> = tx
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![SERVER_IDENTITY_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(io_err)?;
    let Some(text) = text else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "server identity is missing; start the old master once before rejoining",
        ));
    };
    let mut identity = parse_stored_identity(&text)?;
    if !identity.fenced && identity.role != "fenced" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "rejoin is only for a fenced old master; this server is role={} at epoch {}",
                identity.role, identity.epoch
            ),
        ));
    }
    if target_epoch <= identity.epoch {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "promoted commit epoch {target_epoch} does not advance the old master's epoch {}",
                identity.epoch
            ),
        ));
    }
    if target_name == identity.name {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a server cannot rejoin to itself as its promoted commit server",
        ));
    }
    let previous_epoch = identity.epoch;
    identity.role = "standby".to_string();
    identity.fenced = false;
    identity.promoted = false;
    identity.promoted_epoch = 0;
    identity.epoch = target_epoch;
    identity.cursor = cursor;
    identity.reconnect_to.clear();
    identity.reconnect_epoch = 0;
    identity.rejoined = true;
    identity.standby_target = target_address.to_string();
    let body = serde_json::to_string(&identity)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![SERVER_IDENTITY_KEY, body],
    )
    .map_err(io_err)?;

    let registry_text: Option<String> = tx
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![TOPOLOGY_REGISTRY_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(io_err)?;
    let mut entries = match registry_text {
        Some(text) => parse_stored_registry(&text)?,
        None => Vec::new(),
    };
    let target_row = TopologyRegistration {
        name: target_name.to_string(),
        address: target_address.to_string(),
        role: "commit".to_string(),
        epoch: target_epoch,
        cursor: 0,
        last_seen: now,
    };
    if let Some(slot) = entries.iter_mut().find(|entry| entry.name == target_name) {
        let cursor = slot.cursor;
        *slot = TopologyRegistration {
            cursor,
            ..target_row
        };
    } else {
        entries.push(target_row);
    }
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    let registry = serde_json::to_string(&entries).map_err(|error| {
        io::Error::new(io::ErrorKind::InvalidData, error.to_string())
    })?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![TOPOLOGY_REGISTRY_KEY, registry],
    )
    .map_err(io_err)?;
    tx.commit().map_err(io_err)?;
    let _ = previous_epoch;
    Ok(identity)
}

/// Promote a standby to the commit role at `new_epoch`, updating its identity,
/// the topology registry entry for the fenced source and the transfer record in
/// one metadata transaction. A second promotion without a newer epoch fails.
pub fn promote_server_identity(
    root: &str,
    new_epoch: u64,
    transfer: &FailoverTransfer,
    source_entry: Option<&TopologyRegistration>,
) -> io::Result<ServerIdentity> {
    let mut conn = open(root)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io_err)?;
    let text: Option<String> = tx
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![SERVER_IDENTITY_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(io_err)?;
    let Some(text) = text else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "server identity is missing; run the server before promotion",
        ));
    };
    let mut identity = parse_stored_identity(&text)?;
    if identity.fenced || identity.role == "fenced" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a fenced server cannot be promoted; promote the standby",
        ));
    }
    if identity.promoted && new_epoch <= identity.promoted_epoch.max(identity.epoch) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "this server was already promoted at epoch {}; a second promotion without an epoch change is refused",
                identity.promoted_epoch.max(identity.epoch)
            ),
        ));
    }
    if identity.role != "standby" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "this server is already a {} server at epoch {}; only a standby can be promoted",
                identity.role, identity.epoch
            ),
        ));
    }
    identity.role = "commit".to_string();
    identity.fenced = false;
    identity.promoted = true;
    identity.promoted_epoch = new_epoch;
    identity.epoch = new_epoch;
    identity.reconnect_to.clear();
    identity.reconnect_epoch = 0;
    let body = serde_json::to_string(&identity)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![SERVER_IDENTITY_KEY, body],
    )
    .map_err(io_err)?;

    let transfer_body = serde_json::to_string(transfer)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![FAILOVER_TRANSFER_KEY, transfer_body],
    )
    .map_err(io_err)?;

    if let Some(source) = source_entry {
        if source.name != identity.name {
            let registry_text: Option<String> = tx
                .query_row(
                    "SELECT body FROM meta WHERE key = ?1",
                    params![TOPOLOGY_REGISTRY_KEY],
                    |row| row.get(0),
                )
                .optional()
                .map_err(io_err)?;
            let mut entries = match registry_text {
                Some(text) => parse_stored_registry(&text)?,
                None => Vec::new(),
            };
            if let Some(slot) = entries.iter_mut().find(|entry| entry.name == source.name) {
                *slot = source.clone();
            } else {
                entries.push(source.clone());
            }
            entries.sort_by(|left, right| left.name.cmp(&right.name));
            let registry =
                serde_json::to_string(&entries).map_err(|error| {
                    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
                })?;
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
                params![TOPOLOGY_REGISTRY_KEY, registry],
            )
            .map_err(io_err)?;
        }
    }
    tx.commit().map_err(io_err)?;
    Ok(identity)
}

/// Persist the verified final catch-up record.
pub fn record_failover_catchup(root: &str, catchup: &FailoverCatchup) -> io::Result<()> {
    let conn = open(root)?;
    let body = serde_json::to_string(catchup)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![FAILOVER_CATCHUP_KEY, body],
    )
    .map_err(io_err)?;
    Ok(())
}

/// Load the verified final catch-up record, if one exists.
pub fn load_failover_catchup(root: &str) -> io::Result<Option<FailoverCatchup>> {
    if !exists(root) {
        return Ok(None);
    }
    let conn = open(root)?;
    let Some(text) = read_meta_text(&conn, FAILOVER_CATCHUP_KEY)? else {
        return Ok(None);
    };
    serde_json::from_str(&text).map(Some).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stored failover catch-up record is malformed",
        )
    })
}

/// Load the promotion/open-transfer record, if one exists.
pub fn load_failover_transfer(root: &str) -> io::Result<Option<FailoverTransfer>> {
    if !exists(root) {
        return Ok(None);
    }
    let conn = open(root)?;
    let Some(text) = read_meta_text(&conn, FAILOVER_TRANSFER_KEY)? else {
        return Ok(None);
    };
    serde_json::from_str(&text).map(Some).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stored failover transfer record is malformed",
        )
    })
}

/// Read the registered standby entries, sorted by name.
pub fn load_topology_registry(root: &str) -> io::Result<Vec<TopologyRegistration>> {
    if !exists(root) {
        return Ok(Vec::new());
    }
    let conn = open(root)?;
    let Some(text) = read_meta_text(&conn, TOPOLOGY_REGISTRY_KEY)? else {
        return Ok(Vec::new());
    };
    let mut entries = parse_stored_registry(&text)?;
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(entries)
}

/// Insert or refresh one standby registration in a single transaction, then
/// persist the registry. A repeated name updates its address, epoch, cursor and
/// last-seen stamp in place instead of creating a second row.
pub fn register_topology_server(
    root: &str,
    entry: TopologyRegistration,
) -> io::Result<TopologyRegistration> {
    if !forcecraft::repl::valid_replica_id(&entry.name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid registered server name",
        ));
    }
    if entry.role != "standby" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "registration role must be 'standby'",
        ));
    }
    if entry.address.is_empty() || entry.address.len() > 256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid registered server address",
        ));
    }
    let mut conn = open(root)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io_err)?;
    let existing = tx
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![TOPOLOGY_REGISTRY_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(io_err)?;
    let mut entries = match existing {
        Some(text) => parse_stored_registry(&text)?,
        None => Vec::new(),
    };
    if let Some(slot) = entries.iter_mut().find(|stored| stored.name == entry.name) {
        *slot = entry.clone();
    } else {
        entries.push(entry.clone());
    }
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    let body = serde_json::to_string(&entries)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
        params![TOPOLOGY_REGISTRY_KEY, body],
    )
    .map_err(io_err)?;
    tx.commit().map_err(io_err)?;
    Ok(entry)
}

/// Insert or replace one quota row.
pub fn set_quota(
    root: &str,
    scope: &str,
    id: &str,
    max_file_size: u64,
    max_bytes: u64,
) -> io::Result<()> {
    valid_quota_scope(scope)?;
    if id.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "quota id must not be empty",
        ));
    }
    let conn = open(root)?;
    conn.execute(
        "INSERT OR REPLACE INTO quotas (scope, id, max_file_size, max_bytes) \
         VALUES (?1, ?2, ?3, ?4)",
        params![scope, id, clamp_i64(max_file_size), clamp_i64(max_bytes)],
    )
    .map_err(io_err)?;
    secure_db_files(root);
    Ok(())
}

/// Delete one quota row. Returns whether a row existed.
pub fn remove_quota(root: &str, scope: &str, id: &str) -> io::Result<bool> {
    valid_quota_scope(scope)?;
    if id.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "quota id must not be empty",
        ));
    }
    let Some(conn) = open_existing(root)? else {
        return Ok(false);
    };
    let removed = conn
        .execute(
            "DELETE FROM quotas WHERE scope = ?1 AND id = ?2",
            params![scope, id],
        )
        .map_err(io_err)?;
    Ok(removed > 0)
}

fn quota_row(conn: &Connection, scope: &str, id: &str) -> io::Result<Option<(u64, u64)>> {
    let row = conn
        .query_row(
            "SELECT max_file_size, max_bytes FROM quotas WHERE scope = ?1 AND id = ?2",
            params![scope, id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()
        .map_err(io_err)?;
    Ok(row.map(|(file, bytes)| (row_u64(file), row_u64(bytes))))
}

/// All quota rows, ordered by scope then id.
pub fn list_quotas(root: &str) -> io::Result<Vec<Quota>> {
    let Some(conn) = open_existing(root)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn
        .prepare(
            "SELECT scope, id, max_file_size, max_bytes FROM quotas ORDER BY scope, id",
        )
        .map_err(io_err)?;
    let rows = stmt
        .query_map([], |row| {
            Ok(Quota {
                scope: row.get::<_, String>(0)?,
                id: row.get::<_, String>(1)?,
                max_file_size: row_u64(row.get::<_, i64>(2)?),
                max_bytes: row_u64(row.get::<_, i64>(3)?),
            })
        })
        .map_err(io_err)?;
    let mut quotas = Vec::new();
    for row in rows {
        quotas.push(row.map_err(io_err)?);
    }
    Ok(quotas)
}

/// Effective limits for a user and a depot root.
///
/// Env vars provide global defaults, a `user` row contributes its file-size
/// and byte limits to the user total, and a `depot` row contributes its
/// file-size limit and byte limit to that depot's total. File-size limits
/// combine as the strictest non-zero value; byte limits combine the env default
/// with the matching row only.
pub fn effective_limits(root: &str, user: &str, depot: &str) -> io::Result<Limits> {
    let defaults = default_limits();
    let mut max_file_size = defaults.max_file_size;
    let mut max_user_bytes = defaults.max_user_bytes;
    let mut max_depot_bytes = defaults.max_depot_bytes;

    if let Some(conn) = open_existing(root)? {
        if let Some((file, bytes)) = quota_row(&conn, "user", user)? {
            max_file_size = min_nonzero(max_file_size, file);
            max_user_bytes = min_nonzero(max_user_bytes, bytes);
        }
        if let Some((file, bytes)) = quota_row(&conn, "depot", depot)? {
            max_file_size = min_nonzero(max_file_size, file);
            max_depot_bytes = min_nonzero(max_depot_bytes, bytes);
        }
    }

    Ok(Limits {
        max_file_size,
        max_user_bytes,
        max_depot_bytes,
    })
}

/// Interpret a feature-flag environment value. Unset, empty and `0` mean off;
/// every other value means on.
fn flag_value(value: Option<&str>) -> bool {
    matches!(value, Some(value) if !value.is_empty() && value != "0")
}

/// Interpret a sample-size environment value. Missing or unparsable values use
/// `default`, and the result never drops below one row.
fn sample_value(value: Option<&str>, default: usize) -> usize {
    value
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(default)
        .max(1)
}

/// Metadata feature flags. M0 reports them; the shadow flags add report-only
/// startup comparisons and the first two are reserved for later workstreams.
#[derive(Clone, Copy, Debug)]
pub struct Flags {
    pub lazy_revisions: bool,
    pub store: bool,
    pub shadow: bool,
    pub shadow_sample: usize,
    pub shadow_store: bool,
    pub shadow_store_sample: usize,
    pub stats_secs: u64,
}

/// Environment names for the two flags reported together in the store-mode
/// lazy notice.
pub const LAZY_REVISIONS_ENV: &str = "FORCECRAFT_METADATA_LAZY_REVISIONS";
pub const STORE_ENV: &str = "FORCECRAFT_METADATA_STORE";

/// Notice printed once at startup when the lazy pass cannot take effect.
pub const LAZY_STORE_NOTICE: &str = "forcecraft: FORCECRAFT_METADATA_LAZY_REVISIONS has no effect with FORCECRAFT_METADATA_STORE=1: the deferred load keeps no file map, and the snapshot fallback that materializes it does not re-run the pass; the flag is ignored";

impl Flags {
    pub fn from_env() -> Self {
        let flag = |name: &str| flag_value(std::env::var(name).ok().as_deref());
        Self {
            lazy_revisions: flag(LAZY_REVISIONS_ENV),
            store: flag(STORE_ENV),
            shadow: flag("FORCECRAFT_METADATA_SHADOW"),
            shadow_sample: sample_value(
                std::env::var("FORCECRAFT_METADATA_SHADOW_SAMPLE")
                    .ok()
                    .as_deref(),
                1000,
            ),
            shadow_store: flag("FORCECRAFT_METADATA_SHADOW_STORE"),
            shadow_store_sample: sample_value(
                std::env::var("FORCECRAFT_METADATA_SHADOW_STORE_SAMPLE")
                    .ok()
                    .as_deref(),
                1000,
            ),
            stats_secs: std::env::var("FORCECRAFT_METADATA_STATS_SECS")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0),
        }
    }

    /// True when the lazy history pass cannot take effect.
    ///
    /// Store mode defers the file map: the eager pass at startup has no map to
    /// trim, and the whole-map fallback that later materializes it does not
    /// re-run the pass. Forcing the pass after the fallback was measured with
    /// no resident gain and a worse post-sync idle (see
    /// `docs/load-benchmarks.md`), so the flag is reported as ignored rather
    /// than silently inert.
    pub fn lazy_revisions_ignored(&self) -> bool {
        self.lazy_revisions && self.store
    }

    /// Report settings the active load mode overrides.
    pub fn warn_inert(&self) {
        if self.lazy_revisions_ignored() {
            eprintln!("{LAZY_STORE_NOTICE}");
        }
    }

    pub fn log(&self) {
        println!(
            "forcecraft: metadata flags lazy_revisions={} store={} shadow={} shadow_sample={} shadow_store={} shadow_store_sample={} stats_secs={} cache_entries={} cache_bytes={}",
            self.lazy_revisions,
            self.store,
            self.shadow,
            self.shadow_sample,
            self.shadow_store,
            self.shadow_store_sample,
            self.stats_secs,
            cache_limit("FORCECRAFT_METADATA_CACHE_ENTRIES", DEFAULT_CACHE_ENTRIES),
            cache_limit("FORCECRAFT_METADATA_CACHE_BYTES", DEFAULT_CACHE_BYTES),
        );
    }
}

/// Process-wide metadata counters. Gauges are the last load; counters are
/// monotonic since start.
#[derive(Default)]
pub struct Metrics {
    load_rows: AtomicU64,
    load_revisions: AtomicU64,
    load_us: AtomicU64,
    listings: AtomicU64,
    listing_rows: AtomicU64,
    listing_us: AtomicU64,
    shadow_checked: AtomicU64,
    shadow_mismatches: AtomicU64,
}

impl Metrics {
    pub fn record_load(&self, rows: usize, revisions: usize, elapsed: Duration) {
        self.load_rows.store(rows as u64, Ordering::Relaxed);
        self.load_revisions
            .store(revisions as u64, Ordering::Relaxed);
        self.load_us
            .store(elapsed.as_micros() as u64, Ordering::Relaxed);
    }

    pub fn record_listing(&self, rows: usize, elapsed: Duration) {
        self.listings.fetch_add(1, Ordering::Relaxed);
        self.listing_rows
            .fetch_add(rows as u64, Ordering::Relaxed);
        self.listing_us
            .fetch_add(elapsed.as_micros() as u64, Ordering::Relaxed);
    }

    pub fn record_shadow(&self, checked: u64, mismatches: u64) {
        self.shadow_checked.fetch_add(checked, Ordering::Relaxed);
        self.shadow_mismatches
            .fetch_add(mismatches, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> String {
        let cache = cache_snapshot();
        format!(
            "load_rows={} load_revisions={} load_ms={} listings={} listing_rows={} listing_ms={} shadow_checked={} shadow_mismatches={} cache_entries={} cache_bytes={} cache_hits={} cache_misses={} cache_evictions={}",
            self.load_rows.load(Ordering::Relaxed),
            self.load_revisions.load(Ordering::Relaxed),
            self.load_us.load(Ordering::Relaxed) / 1000,
            self.listings.load(Ordering::Relaxed),
            self.listing_rows.load(Ordering::Relaxed),
            self.listing_us.load(Ordering::Relaxed) / 1000,
            self.shadow_checked.load(Ordering::Relaxed),
            self.shadow_mismatches.load(Ordering::Relaxed),
            cache.entries,
            cache.bytes,
            cache.hits,
            cache.misses,
            cache.evictions,
        )
    }
}

static METRICS: OnceLock<Metrics> = OnceLock::new();

pub fn metrics() -> &'static Metrics {
    METRICS.get_or_init(Metrics::default)
}

/// Default metadata cache limits. Both are read from the environment at first
/// use so an operator can size them for the deployment:
///
/// - `FORCECRAFT_METADATA_CACHE_ENTRIES` (default 10,000): maximum cached file
///   or revision-list entries. `0` means unlimited.
/// - `FORCECRAFT_METADATA_CACHE_BYTES` (default 64 MiB): estimated maximum
///   bytes held by cached records. `0` means unlimited.
///
/// An entry larger than the byte limit is not cached; the read itself still
/// succeeds. A smaller cache is never persisted or replicated: it is rebuilt
/// from `metadata.db` on demand and cleared after every committed mutation.
pub const DEFAULT_CACHE_ENTRIES: usize = 10_000;
pub const DEFAULT_CACHE_BYTES: usize = 64 * 1024 * 1024;

fn cache_limit(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(default)
}

#[derive(Clone)]
enum CacheValue {
    File(FileRecord),
    Revisions(Vec<Revision>),
}

struct CacheEntry {
    value: CacheValue,
    bytes: usize,
    seq: u64,
}

/// A bounded, oldest-first cache of whole file records and revision lists.
///
/// The cache is an optimization only. Every miss falls through to SQLite, and
/// the accounting counters are process-wide diagnostics rather than a
/// consistency mechanism.
struct MetadataCache {
    entries: HashMap<String, CacheEntry>,
    order: VecDeque<(String, u64)>,
    bytes: usize,
    seq: u64,
    max_entries: usize,
    max_bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheSnapshot {
    pub entries: u64,
    pub bytes: u64,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

impl MetadataCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            seq: 0,
            max_entries,
            max_bytes,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    fn over_limit(&self) -> bool {
        (self.max_entries > 0 && self.entries.len() > self.max_entries)
            || (self.max_bytes > 0 && self.bytes > self.max_bytes)
    }

    fn evict(&mut self) {
        while self.over_limit() {
            let Some((key, seq)) = self.order.pop_front() else {
                break;
            };
            if self.entries.get(&key).map(|entry| entry.seq) != Some(seq) {
                continue;
            }
            if let Some(entry) = self.entries.remove(&key) {
                self.bytes = self.bytes.saturating_sub(entry.bytes);
                self.evictions += 1;
            }
        }
        // A hot key is re-queued on every hit; drop stale order entries once
        // they dominate so the queue cannot grow without bound.
        if self.order.len() > self.entries.len().saturating_mul(4).max(64) {
            self.order.retain(|(key, seq)| {
                self.entries
                    .get(key)
                    .map(|entry| entry.seq == *seq)
                    .unwrap_or(false)
            });
        }
    }

    fn get(&mut self, key: &str) -> Option<CacheValue> {
        let Some(entry) = self.entries.get_mut(key) else {
            self.misses += 1;
            return None;
        };
        self.seq += 1;
        let seq = self.seq;
        entry.seq = seq;
        let value = entry.value.clone();
        self.order.push_back((key.to_string(), seq));
        self.hits += 1;
        Some(value)
    }

    fn insert(&mut self, key: String, value: CacheValue, bytes: usize) {
        let bytes = bytes.saturating_add(key.len());
        if self.max_bytes > 0 && bytes > self.max_bytes {
            return;
        }
        if let Some(previous) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(previous.bytes);
        }
        self.seq += 1;
        let seq = self.seq;
        self.entries.insert(
            key.clone(),
            CacheEntry {
                value,
                bytes,
                seq,
            },
        );
        self.bytes = self.bytes.saturating_add(bytes);
        self.order.push_back((key, seq));
        self.evict();
    }

    fn snapshot(&self) -> CacheSnapshot {
        CacheSnapshot {
            entries: self.entries.len() as u64,
            bytes: self.bytes as u64,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }
}

static CACHE: OnceLock<Mutex<MetadataCache>> = OnceLock::new();

fn cache() -> &'static Mutex<MetadataCache> {
    CACHE.get_or_init(|| {
        Mutex::new(MetadataCache::new(
            cache_limit("FORCECRAFT_METADATA_CACHE_ENTRIES", DEFAULT_CACHE_ENTRIES),
            cache_limit("FORCECRAFT_METADATA_CACHE_BYTES", DEFAULT_CACHE_BYTES),
        ))
    })
}

fn cache_lock() -> MutexGuard<'static, MetadataCache> {
    match cache().lock() {
        Ok(guard) => guard,
        Err(error) => error.into_inner(),
    }
}

/// Drop every cached metadata record and return how many were dropped. The
/// cache is an optimization only, so the next read falls through to the store.
pub fn purge_cache() -> usize {
    let mut cache = cache_lock();
    let removed = cache.entries.len();
    cache.entries.clear();
    cache.order.clear();
    cache.bytes = 0;
    removed
}

fn file_cache_key(root: &str, depot: &str) -> String {
    format!("{root}\u{1}file\u{1}{depot}")
}

fn revision_cache_key(root: &str, depot: &str) -> String {
    format!("{root}\u{1}rev\u{1}{depot}")
}

fn record_bytes(record: &FileRecord) -> usize {
    serde_json::to_vec(record).map(|body| body.len()).unwrap_or(512)
}

fn revisions_bytes(revisions: &[Revision]) -> usize {
    serde_json::to_vec(revisions)
        .map(|body| body.len())
        .unwrap_or(revisions.len().saturating_mul(64))
}

fn cache_file(root: &str, depot: &str, record: &FileRecord) {
    cache_lock().insert(
        file_cache_key(root, depot),
        CacheValue::File(record.clone()),
        record_bytes(record),
    );
}

fn cache_revisions(root: &str, depot: &str, revisions: &[Revision]) {
    cache_lock().insert(
        revision_cache_key(root, depot),
        CacheValue::Revisions(revisions.to_vec()),
        revisions_bytes(revisions),
    );
}

fn cached_file(root: &str, depot: &str) -> Option<FileRecord> {
    match cache_lock().get(&file_cache_key(root, depot)) {
        Some(CacheValue::File(record)) => Some(record),
        _ => None,
    }
}

fn cached_revisions(root: &str, depot: &str) -> Option<Vec<Revision>> {
    match cache_lock().get(&revision_cache_key(root, depot)) {
        Some(CacheValue::Revisions(revisions)) => Some(revisions),
        _ => None,
    }
}

/// Drop every cached record. Called after a committed save and before a state
/// load, so an in-memory store view is never served from an older snapshot.
pub fn invalidate_cache() {
    if let Some(cache) = CACHE.get() {
        let mut cache = match cache.lock() {
            Ok(guard) => guard,
            Err(error) => error.into_inner(),
        };
        // Keep the gauges comparable and the counters monotonic across a
        // mutation; only the resident records are stale.
        cache.entries.clear();
        cache.order.clear();
        cache.bytes = 0;
        cache.seq = 0;
    }
}

/// Current cache gauges and counters for the metadata stats line.
pub fn cache_snapshot() -> CacheSnapshot {
    CACHE
        .get()
        .map(|cache| {
            let cache = match cache.lock() {
                Ok(guard) => guard,
                Err(error) => error.into_inner(),
            };
            cache.snapshot()
        })
        .unwrap_or_default()
}

/// Sample the legacy in-memory map against the rows in `metadata.db`. M0 uses
/// this to prove the two views agree before any read path is migrated.
pub fn shadow_compare(state: &State, root: &str, sample: usize) {
    let path = db_path(root);
    let Ok(conn) = Connection::open(&path) else {
        eprintln!("forcecraft: metadata shadow could not open {}", path.display());
        return;
    };
    let total = state.files.len();
    let step = (total / sample.max(1)).max(1);
    let mut checked = 0u64;
    let mut mismatches = 0u64;
    for (index, (depot, record)) in state.files.iter().enumerate() {
        if index % step != 0 {
            continue;
        }
        if checked as usize >= sample {
            break;
        }
        checked += 1;
        let body: Option<String> = conn
            .query_row(
                "SELECT body FROM files WHERE depot = ?1",
                params![depot],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None);
        let Some(body) = body else {
            mismatches += 1;
            eprintln!("forcecraft: metadata shadow missing {depot}");
            continue;
        };
        let Ok(db) = serde_json::from_str::<FileRecord>(&body) else {
            mismatches += 1;
            eprintln!("forcecraft: metadata shadow unreadable body for {depot}");
            continue;
        };
        // Revision bodies live in their own table; the files.body row carries
        // the head fields only.
        let db_revisions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM revisions WHERE depot = ?1",
                params![depot],
                |row| row.get(0),
            )
            .unwrap_or(-1);
        if db.head_rev != record.head_rev
            || db.head_action != record.head_action
            || db.head_change != record.head_change
            || db.head_type != record.head_type
            || db_revisions as usize != record.revisions.len()
        {
            mismatches += 1;
            eprintln!(
                "forcecraft: metadata shadow mismatch {depot}: mem rev/action/change/type/revs={}/{}/{}/{}/{} db={}/{}/{}/{}/{}",
                record.head_rev,
                record.head_action,
                record.head_change,
                record.head_type,
                record.revisions.len(),
                db.head_rev,
                db.head_action,
                db.head_change,
                db.head_type,
                db_revisions
            );
        }
    }
    metrics().record_shadow(checked, mismatches);
    println!(
        "forcecraft: metadata shadow checked={checked} mismatches={mismatches} sample={} total={total}",
        sample
    );
}

/// True when a record has exactly one revision and every head field carries
/// that revision's data. Such a history is fully reconstructible from the
/// `FileRecord` head, so it can be dropped and fetched again on demand.
fn head_reconstructs_single_revision(record: &FileRecord) -> bool {
    if record.head_rev == 0 {
        return false;
    }
    let [revision] = record.revisions.as_slice() else {
        return false;
    };
    if revision.rev != record.head_rev
        || revision.action != record.head_action
        || revision.change != record.head_change
        || revision.time != record.head_time
        || revision.content_size != record.content_size
        || revision.content_digest != record.content_digest
    {
        return false;
    }
    if !record.content_id.is_empty() || !revision.content_id.is_empty() {
        record.content_id == revision.content_id
    } else {
        record.content == revision.content
    }
}

/// Interim M1 step: release the history vector of clean single-revision files
/// whose head fields can rebuild the revision exactly.
///
/// The `revisions` table still owns the durable row and the record is not
/// marked dirty, so the next save leaves the database untouched. Consumers of
/// history call [`hydrate_histories`] before looking at `record.revisions`.
///
/// In store mode the pass is explicitly inert: the deferred load keeps no file
/// map here, and the whole-map fallback does not re-run the pass. Startup
/// reports that with [`Flags::warn_inert`] instead of leaving the flag silent.
pub fn apply_lazy_revisions(state: &mut State, flags: &Flags) -> usize {
    if !flags.lazy_revisions || flags.store {
        return 0;
    }
    let dirty = state.files.dirty_keys().clone();
    let mut dropped = 0usize;
    for (depot, record) in state.files.iter_mut_untracked() {
        if dirty.contains(depot) || record.history_lazy {
            continue;
        }
        if head_reconstructs_single_revision(record) {
            record.revisions.clear();
            record.history_lazy = true;
            dropped += 1;
        }
    }
    if dropped > 0 {
        println!("forcecraft: metadata lazy histories dropped={dropped}");
    }
    dropped
}

/// Attach full revision histories to lazy records from `metadata.db`.
///
/// Only records flagged [`FileRecord::history_lazy`] are touched. A missing
/// file, an empty history or an open/query error leaves the record exactly as
/// it was: no revision is invented and the head fields stay authoritative.
pub fn hydrate_histories(state: &mut State, root: &str, depots: &[String]) -> usize {
    let wanted: Vec<String> = depots
        .iter()
        .filter(|depot| {
            state
                .files
                .get(*depot)
                .map(|record| record.history_lazy && record.revisions.is_empty())
                .unwrap_or(false)
        })
        .cloned()
        .collect();
    if wanted.is_empty() {
        return 0;
    }
    let path = db_path(root);
    if !path.is_file() {
        eprintln!(
            "forcecraft: cannot hydrate lazy histories: {} is missing",
            path.display()
        );
        return 0;
    }
    let store = match MetadataStore::open_read(root) {
        Ok(store) => store,
        Err(error) => {
            eprintln!("forcecraft: cannot open metadata store to hydrate histories: {error}");
            return 0;
        }
    };
    let mut hydrated = 0usize;
    for depot in wanted {
        match store.revisions(&depot) {
            Ok(revisions) if !revisions.is_empty() => {
                if let Some(record) = state.files.get_mut_untracked(&depot) {
                    if record.history_lazy && record.revisions.is_empty() {
                        record.revisions = revisions;
                        record.history_lazy = false;
                        hydrated += 1;
                    }
                }
            }
            Ok(_) => {
                // The row vanished or has no revisions. Keep the lazy marker so
                // a later retry can succeed, and never fabricate a revision.
            }
            Err(error) => {
                eprintln!("forcecraft: cannot hydrate history for {depot}: {error}");
            }
        }
    }
    hydrated
}

/// Hydrate every lazy history. Used before producing a full serialized
/// snapshot (named checkpoint/journal and replication), which must carry the
/// complete revision lists.
pub fn hydrate_all_histories(state: &mut State, root: &str) -> io::Result<usize> {
    let depots: Vec<String> = state
        .files
        .iter()
        .filter(|(_, record)| record.history_lazy)
        .map(|(depot, _)| depot.clone())
        .collect();
    if depots.is_empty() {
        return Ok(0);
    }
    let path = db_path(root);
    if !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} is missing", path.display()),
        ));
    }
    let before = depots.len();
    let hydrated = hydrate_histories(state, root, &depots);
    if hydrated != before {
        let remaining = state
            .files
            .iter()
            .filter(|(_, record)| record.history_lazy)
            .count();
        return Err(io::Error::new(
            io::ErrorKind::Other,
            format!("{remaining} lazy histories could not be hydrated"),
        ));
    }
    Ok(hydrated)
}

/// Load the historical full snapshot. Callers that want the flag-on deferred
/// shape use [`load_with`]; keeping this entry point independent of the
/// process environment makes tests and admin reads deterministic.
pub fn load(root: &str) -> Option<State> {
    load_impl(root, true)
}

/// Load the snapshot with explicit flags. Flag-off keeps the historical
/// whole-map load. Flag-on defers the file/revision map: only specs, scalars
/// and any pre-cutover embedded maps are retained, and the migrated read paths
/// answer from [`MetadataStore`] instead. A query the store cannot express
/// materializes the map through [`load_files`] (the safe fallback), so no
/// command silently sees an empty repository.
pub fn load_with(root: &str, flags: &Flags) -> Option<State> {
    load_impl(root, !flags.store)
}

fn load_impl(root: &str, load_files: bool) -> Option<State> {
    let path = db_path(root);
    if !path.is_file() {
        return None;
    }
    secure_db_files(root);
    invalidate_cache();
    let started = Instant::now();
    match load_from(&path, load_files) {
        Ok(Some(state)) => {
            let rows = state.files.len();
            let revisions = state
                .files
                .iter()
                .map(|(_, record)| record.revisions.len())
                .sum();
            metrics().record_load(rows, revisions, started.elapsed());
            println!(
                "forcecraft: metadata loaded rows={rows} revisions={revisions} deferred={} in {} ms",
                !state.files_loaded,
                started.elapsed().as_millis()
            );
            Some(state)
        }
        Ok(None) => {
            eprintln!(
                "forcecraft: {} has no state row; falling back to state.json",
                path.display()
            );
            None
        }
        Err(error) => {
            eprintln!(
                "forcecraft: failed to read {}: {error}; falling back to state.json",
                path.display()
            );
            None
        }
    }
}

/// Load only the file/revision map from an existing store. This is the safe
/// whole-map fallback for queries the depot-path index cannot express; it is
/// never called on the normal flag-on read path.
pub fn load_files(root: &str) -> io::Result<HashMap<String, FileRecord>> {
    let path = db_path(root);
    if !path.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} is missing", path.display()),
        ));
    }
    let conn = Connection::open(path).map_err(io_err)?;
    conn.execute_batch(SCHEMA).map_err(io_err)?;
    load_file_map(&conn)
}

/// Read every `files` row and attach its ordered `revisions` rows. Shared by
/// the flag-off snapshot load, the flag-on fallback and [`MetadataStore`].
fn load_file_map(conn: &Connection) -> io::Result<HashMap<String, FileRecord>> {
    let mut files: HashMap<String, FileRecord> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT depot, body, head_rev, head_type, content_id, content_size, content_digest \
                 FROM files",
            )
            .map_err(io_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, String>(6)?,
                ))
            })
            .map_err(io_err)?;
        for row in rows {
            let (depot, body, head_rev, head_type, content_id, content_size, content_digest) =
                row.map_err(io_err)?;
            let mut record: FileRecord = if body.trim().is_empty() {
                FileRecord::default()
            } else {
                serde_json::from_str(&body).map_err(io_err)?
            };
            // Revisions are their own rows; never trust a duplicated list.
            record.revisions.clear();
            // Fall back to the indexed columns when an older/minimal body
            // omitted a field.
            if record.head_rev == 0 {
                record.head_rev = head_rev.max(0) as u32;
            }
            if record.head_type.is_empty() {
                record.head_type = head_type;
            }
            if record.content_id.is_empty() {
                record.content_id = content_id;
            }
            if record.content_size == 0 {
                record.content_size = content_size.max(0) as u64;
            }
            if record.content_digest.is_empty() {
                record.content_digest = content_digest;
            }
            files.insert(depot, record);
        }
    }
    {
        let mut stmt = conn
            .prepare(
                "SELECT depot, body, rev, change, action, content_id, content_size, content_digest \
                 FROM revisions ORDER BY depot, rev",
            )
            .map_err(io_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, String>(7)?,
                ))
            })
            .map_err(io_err)?;
        for row in rows {
            let (depot, body, rev, change, action, content_id, content_size, content_digest) =
                row.map_err(io_err)?;
            let mut revision: Revision = if body.trim().is_empty() {
                Revision::default()
            } else {
                serde_json::from_str(&body).map_err(io_err)?
            };
            if revision.rev == 0 {
                revision.rev = rev.max(0) as u32;
            }
            if revision.change == 0 {
                revision.change = change.max(0) as u32;
            }
            if revision.action.is_empty() {
                revision.action = action;
            }
            if revision.content_id.is_empty() {
                revision.content_id = content_id;
            }
            if revision.content_size == 0 {
                revision.content_size = content_size.max(0) as u64;
            }
            if revision.content_digest.is_empty() {
                revision.content_digest = content_digest;
            }
            files
                .entry(depot)
                .or_default()
                .revisions
                .push(revision);
        }
    }
    Ok(files)
}

/// Load one `specs` kind as a map. Each row's body is the JSON value for that
/// id (for nested maps the body is the inner map object).
fn load_spec_map<V: serde::de::DeserializeOwned>(
    conn: &Connection,
    kind: &str,
) -> io::Result<HashMap<String, V>> {
    let mut stmt = conn
        .prepare("SELECT id, body FROM specs WHERE kind = ?1")
        .map_err(io_err)?;
    let rows = stmt
        .query_map(params![kind], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(io_err)?;
    let mut values = HashMap::new();
    for row in rows {
        let (id, body) = row.map_err(io_err)?;
        let value: V = serde_json::from_str(&body).map_err(io_err)?;
        values.insert(id, value);
    }
    Ok(values)
}

/// Load one `specs` kind as a set of row ids.
fn load_spec_set(conn: &Connection, kind: &str) -> io::Result<HashSet<String>> {
    let mut stmt = conn
        .prepare("SELECT id FROM specs WHERE kind = ?1")
        .map_err(io_err)?;
    let rows = stmt
        .query_map(params![kind], |row| row.get::<_, String>(0))
        .map_err(io_err)?;
    let mut values = HashSet::new();
    for row in rows {
        values.insert(row.map_err(io_err)?);
    }
    Ok(values)
}

/// Give a legacy protections table without a recorded update time a stable
/// value from the database file instead of leaving the form field empty.
fn backfill_protects_time(path: &Path, state: &mut State) {
    if state.protects_time > 0 || state.protects.trim().is_empty() {
        return;
    }
    let from_file = std::fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .filter(|time| *time > 0);
    state.protects_time = from_file.unwrap_or_else(crate::unix_now);
}

fn load_from(path: &Path, load_files: bool) -> io::Result<Option<State>> {
    let conn = Connection::open(path).map_err(io_err)?;
    // Repair/upgrade the schema before reading: a pre-cutover database has no
    // `changes`/`opened`/`have` tables yet, and those maps are recovered from
    // the JSON meta row below.
    conn.execute_batch(SCHEMA).map_err(io_err)?;
    upgrade_have_sync_time(&conn)?;
    let meta: Option<String> = conn
        .query_row("SELECT body FROM meta WHERE key = 'state'", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(io_err)?;
    let Some(meta) = meta else {
        return Ok(None);
    };
    // The JSON row intentionally omits the normalized entity maps (files,
    // changes, opened, have, specs, ...); their `State` fields default empty.
    // A pre-cutover database may still carry those maps inside this same JSON
    // row, so keep them as migration input when the normalized tables are empty.
    let mut state: State = serde_json::from_str(&meta).map_err(io_err)?;
    if let Some(id) = read_meta_text(&conn, DATASET_ID_KEY)? {
        let id = id.trim();
        if !id.is_empty() {
            state.dataset_id = id.to_string();
        }
    }
    backfill_protects_time(path, &mut state);
    let legacy_files = state.files.clone_inner();
    let legacy_changes = state.changes.clone_inner();
    let legacy_opened = state.opened.clone_inner();
    let legacy_have = state.have.clone_inner();
    let legacy_have_rev = state.have_rev.clone_inner();

    // Restore generic spec maps/sets from `specs`. A kind with no rows is
    // either genuinely empty or still embedded in the legacy meta row; when the
    // legacy value is non-empty it becomes migration input and is queued for
    // the next save.
    macro_rules! restore_map {
        ($field:ident, $kind:literal) => {{
            let mut loaded = load_spec_map(&conn, $kind)?;
            let legacy = state.$field.clone_inner();
            let migrated = loaded.is_empty() && !legacy.is_empty();
            if migrated {
                loaded = legacy;
            }
            state.$field = DirtyMap::from_inner(loaded);
            if migrated {
                state.$field.mark_all_dirty();
            }
        }};
    }
    macro_rules! restore_set {
        ($field:ident, $kind:literal) => {{
            let mut loaded = load_spec_set(&conn, $kind)?;
            let legacy: HashSet<String> = state.$field.clone_inner();
            let migrated = loaded.is_empty() && !legacy.is_empty();
            if migrated {
                loaded = legacy;
            }
            state.$field = DirtySet::from_inner(loaded);
            if migrated {
                state.$field.mark_all_dirty();
            }
        }};
    }

    restore_map!(clients, "clients");
    restore_map!(users, "users");
    restore_set!(provisioned_users, "provisioned_users");
    restore_map!(counters, "counters");
    restore_map!(passwords, "passwords");
    restore_map!(labels, "labels");
    restore_map!(jobs, "jobs");
    restore_map!(fixes, "fixes");
    restore_map!(branches, "branches");
    restore_map!(label_specs, "label_specs");
    restore_map!(user_specs, "user_specs");
    restore_map!(groups, "groups");
    restore_map!(config, "config");
    restore_map!(tickets, "tickets");
    restore_map!(ticket_checks, "ticket_checks");
    restore_map!(ticket_expiry, "ticket_expiry");
    restore_map!(depots, "depots");
    restore_map!(streams, "streams");
    restore_map!(servers, "servers");
    restore_map!(repos, "repos");
    restore_map!(keys, "keys");
    restore_map!(label_revs, "label_revs");
    restore_map!(archived_clients, "archived_clients");
    restore_map!(archived_labels, "archived_labels");
    restore_map!(archived_streams, "archived_streams");
    restore_map!(resolves, "resolves");
    restore_map!(credits, "credits");
    restore_map!(attributes, "attributes");
    restore_map!(undo_blobs, "undo_blobs");
    restore_set!(undo_delete, "undo_delete");

    if load_files {
        let mut files = load_file_map(&conn)?;
        let migrated_files = files.is_empty() && !legacy_files.is_empty();
        if migrated_files {
            files = legacy_files;
        }
        state.files = DirtyMap::from_inner(files);
        state.files_loaded = true;
        if migrated_files {
            state.files.mark_all_dirty();
        }
    } else if !legacy_files.is_empty() {
        // A pre-cutover snapshot still carries files inside the meta row. Keep
        // them as migration input so a flag-on first start cannot drop them;
        // the next save rewrites the normalized rows.
        state.files = DirtyMap::from_inner(legacy_files);
        state.files_loaded = true;
        state.files.mark_all_dirty();
    } else {
        state.files = DirtyMap::new();
        state.files_loaded = false;
    }

    let mut changes: HashMap<u32, ChangeRecord> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT number, body, user, client, status FROM changes")
            .map_err(io_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(io_err)?;
        for row in rows {
            let (number, body, user, client, status) = row.map_err(io_err)?;
            let number = number.max(0) as u32;
            let mut record: ChangeRecord = if body.trim().is_empty() {
                ChangeRecord {
                    number,
                    user: String::new(),
                    client: String::new(),
                    time: 0,
                    description: String::new(),
                    files: Vec::new(),
                    status: String::new(),
                    shelved: Vec::new(),
                    shelf_specs: Vec::new(),
                    unsubmitted: false,
                    global: false,
                }
            } else {
                serde_json::from_str(&body).map_err(io_err)?
            };
            if record.number == 0 {
                record.number = number;
            }
            if record.user.is_empty() {
                record.user = user;
            }
            if record.client.is_empty() {
                record.client = client;
            }
            if record.status.is_empty() {
                record.status = status;
            }
            changes.insert(number, record);
        }
    }
    let changes_migrated = changes.is_empty() && !legacy_changes.is_empty();
    if changes_migrated {
        changes = legacy_changes;
    }
    state.changes = DirtyMap::from_inner(changes);
    if changes_migrated {
        state.changes.mark_all_dirty();
    }

    let mut opened: HashMap<String, OpenedFile> = HashMap::new();
    // Rows saved before opens were kept per workspace: (old key, new key).
    let mut rekeyed: Vec<(String, String)> = Vec::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT local, body, depot, client, action, change, locked, file_type \
                 FROM opened",
            )
            .map_err(io_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, String>(7)?,
                ))
            })
            .map_err(io_err)?;
        for row in rows {
            let (local, body, depot, client, action, change, locked, file_type) =
                row.map_err(io_err)?;
            let mut record: OpenedFile = if body.trim().is_empty() {
                OpenedFile {
                    moved: String::new(),
                    depot_file: String::new(),
                    action: String::new(),
                    local_file: String::new(),
                    change: 0,
                    locked: false,
                    client: String::new(),
                    file_type: String::new(),
                    epoch: 0,
                }
            } else {
                serde_json::from_str(&body).map_err(io_err)?
            };
            if record.local_file.is_empty() {
                record.local_file = local.clone();
            }
            if record.depot_file.is_empty() {
                record.depot_file = depot;
            }
            if record.client.is_empty() {
                record.client = client;
            }
            if record.action.is_empty() {
                record.action = action;
            }
            if record.change == 0 {
                record.change = change.max(0) as u32;
            }
            record.locked = record.locked || locked != 0;
            if record.file_type.is_empty() {
                record.file_type = file_type;
            }
            let key = record.key();
            if key == local {
                // A leftover old row is newer: only an older server that ran
                // after the upgrade writes one.
                opened.entry(key).or_insert(record);
            } else {
                opened.insert(key.clone(), record);
                rekeyed.push((local, key));
            }
        }
    }
    let opened_migrated = opened.is_empty() && !legacy_opened.is_empty();
    if opened_migrated {
        opened = legacy_opened;
    }
    state.opened = DirtyMap::from_inner(opened);
    for (old, new) in rekeyed {
        state.opened.drop_missing(old);
        state.opened.get_mut(&new);
    }
    if opened_migrated {
        state.opened.mark_all_dirty();
    }

    let mut have: HashMap<String, String> = HashMap::new();
    let mut have_rev: HashMap<String, u32> = HashMap::new();
    let mut have_time: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT client, depot, local, rev, sync_time FROM have")
            .map_err(io_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(io_err)?;
        for row in rows {
            let (client, depot, local, rev, sync_time) = row.map_err(io_err)?;
            let key = crate::have_key(&client, &depot);
            have.insert(key.clone(), local);
            // Revision zero means "no recorded revision"; keeping it out of the
            // map preserves the legacy fallback to the file's head revision.
            if rev > 0 {
                have_rev.insert(key.clone(), rev as u32);
            }
            if sync_time > 0 {
                have_time.insert(key, sync_time);
            }
        }
    }
    let have_migrated = have.is_empty() && (!legacy_have.is_empty() || !legacy_have_rev.is_empty());
    if have_migrated {
        have = legacy_have;
        have_rev = legacy_have_rev;
    }
    let legacy_have_time = state.have_time.clone_inner();
    if have_migrated && !legacy_have_time.is_empty() {
        have_time = legacy_have_time;
    }
    state.have = DirtyMap::from_inner(have);
    state.have_rev = DirtyMap::from_inner(have_rev);
    state.have_time = DirtyMap::from_inner(have_time);
    if have_migrated {
        state.have.mark_all_dirty();
        state.have_rev.mark_all_dirty();
        state.have_time.mark_all_dirty();
    }

    Ok(Some(state))
}

/// Split a `have_key` (`client\x01depot`) into its table columns.
fn split_have_key(key: &str) -> Option<(&str, &str)> {
    key.split_once('\u{1}')
}

/// The JSON body of a file row: the full record without its revision list.
fn file_body(record: &FileRecord) -> io::Result<String> {
    let mut value = serde_json::to_value(record).map_err(io_err)?;
    if let Some(object) = value.as_object_mut() {
        object.remove("revisions");
    }
    serde_json::to_string(&value).map_err(io_err)
}

// The read boundary below lands before its consumers: M3/M4 switch handlers to
// it in later issues. Until then the binary does not construct it, so silence
// dead-code warnings without hiding the interface.
/// One `files` row before its revision history is attached.
#[allow(dead_code)]
struct FileRow {
    depot: String,
    body: String,
    head_rev: i64,
    head_type: String,
    content_id: String,
    content_size: i64,
    content_digest: String,
}

#[allow(dead_code)]
impl FileRow {
    /// Rebuild the head record exactly as `load_from` does: the JSON body wins,
    /// the indexed columns fill in fields an older body omitted, and the
    /// revision list always comes from the `revisions` table.
    fn into_record(self) -> io::Result<FileRecord> {
        let mut record: FileRecord = if self.body.trim().is_empty() {
            FileRecord::default()
        } else {
            serde_json::from_str(&self.body).map_err(io_err)?
        };
        record.revisions.clear();
        if record.head_rev == 0 {
            record.head_rev = self.head_rev.max(0) as u32;
        }
        if record.head_type.is_empty() {
            record.head_type = self.head_type;
        }
        if record.content_id.is_empty() {
            record.content_id = self.content_id;
        }
        if record.content_size == 0 {
            record.content_size = self.content_size.max(0) as u64;
        }
        if record.content_digest.is_empty() {
            record.content_digest = self.content_digest;
        }
        Ok(record)
    }
}

/// One `revisions` row before it becomes a `Revision`.
#[allow(dead_code)]
struct RevisionRow {
    body: String,
    rev: i64,
    change: i64,
    action: String,
    content_id: String,
    content_size: i64,
    content_digest: String,
}

#[allow(dead_code)]
impl RevisionRow {
    fn into_revision(self) -> io::Result<Revision> {
        let mut revision: Revision = if self.body.trim().is_empty() {
            Revision::default()
        } else {
            serde_json::from_str(&self.body).map_err(io_err)?
        };
        if revision.rev == 0 {
            revision.rev = self.rev.max(0) as u32;
        }
        if revision.change == 0 {
            revision.change = self.change.max(0) as u32;
        }
        if revision.action.is_empty() {
            revision.action = self.action;
        }
        if revision.content_id.is_empty() {
            revision.content_id = self.content_id;
        }
        if revision.content_size == 0 {
            revision.content_size = self.content_size.max(0) as u64;
        }
        if revision.content_digest.is_empty() {
            revision.content_digest = self.content_digest;
        }
        Ok(revision)
    }
}

#[allow(dead_code)]
fn file_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        depot: row.get(0)?,
        body: row.get(1)?,
        head_rev: row.get(2)?,
        head_type: row.get(3)?,
        content_id: row.get(4)?,
        content_size: row.get(5)?,
        content_digest: row.get(6)?,
    })
}

#[allow(dead_code)]
fn revision_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RevisionRow> {
    revision_row_at(row, 0)
}

#[allow(dead_code)]
fn revision_depot_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, RevisionRow)> {
    Ok((row.get(0)?, revision_row_at(row, 1)?))
}

#[allow(dead_code)]
fn revision_row_at(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<RevisionRow> {
    Ok(RevisionRow {
        body: row.get(offset)?,
        rev: row.get(offset + 1)?,
        change: row.get(offset + 2)?,
        action: row.get(offset + 3)?,
        content_id: row.get(offset + 4)?,
        content_size: row.get(offset + 5)?,
        content_digest: row.get(offset + 6)?,
    })
}

/// Smallest string greater than every string that starts with `prefix`, or
/// `None` when the prefix has no successor. Used to turn a prefix into a
/// half-open SQLite range.
#[allow(dead_code)]
fn prefix_upper_bound(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        if let Some(next) = char::from_u32(last as u32 + 1) {
            chars.push(next);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

/// Read-only boundary over the authoritative `metadata.db`.
///
/// The store exposes indexed file/revision lookups for one SQLite connection.
/// It does not mutate rows: [`load`] and [`save`] remain the whole-state
/// snapshot and commit paths, and handler wiring is a later workstream.
#[allow(dead_code)]
/// Result of a legacy-state vs store sample comparison.
#[derive(Debug, Default, Clone)]
pub struct Comparison {
    pub checked: usize,
    pub mismatches: usize,
    pub missing: usize,
    /// First few divergent paths, for a log line.
    pub different: Vec<String>,
}

const COMPARISON_EXAMPLES: usize = 20;

pub struct MetadataStore {
    conn: Connection,
    root: String,
}

/// Ordered revision history for one depot from an already-open connection.
///
/// Streaming read handlers keep one cursor over the file rows and fetch only
/// the current depot's history when a command (for example `print -a`) needs
/// it, so a large result never materializes every history at once.
pub(crate) fn revisions_for(conn: &rusqlite::Connection, depot: &str) -> io::Result<Vec<Revision>> {
    let mut stmt = conn
        .prepare(
            "SELECT body, rev, change, action, content_id, content_size, content_digest \
             FROM revisions WHERE depot = ?1 ORDER BY rev",
        )
        .map_err(io_err)?;
    let rows = stmt
        .query_map(params![depot], revision_row)
        .map_err(io_err)?;
    let mut revisions = Vec::new();
    for row in rows {
        revisions.push(row.map_err(io_err)?.into_revision()?);
    }
    Ok(revisions)
}

#[allow(dead_code)]
impl MetadataStore {
    /// Open or create the database for `root` and apply the idempotent schema
    /// and index batch.
    pub fn open(root: &str) -> io::Result<Self> {
        let conn = open(root)?;
        Ok(Self {
            conn,
            root: root.to_string(),
        })
    }

    /// Open an existing database for reads without changing it.
    ///
    /// Read commands must not pay for the write-side `PRAGMA journal_mode` and
    /// schema batch on every invocation. A missing or unreadable store returns
    /// an error so the caller can use the loaded snapshot; no database file is
    /// created here.
    pub fn open_read(root: &str) -> io::Result<Self> {
        let path = db_path(root);
        if !path.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} is missing", path.display()),
            ));
        }
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(io_err)?;
        conn.busy_timeout(Duration::from_secs(30)).map_err(io_err)?;
        Ok(Self {
            conn,
            root: root.to_string(),
        })
    }

    /// One file head with its full revision history, or `None` when the depot
    /// path has no row. A resident record is answered from the bounded cache.
    pub fn file(&self, depot: &str) -> io::Result<Option<FileRecord>> {
        if let Some(record) = cached_file(&self.root, depot) {
            return Ok(Some(record));
        }
        let row = self
            .conn
            .query_row(
                "SELECT depot, body, head_rev, head_type, content_id, content_size, content_digest \
                 FROM files WHERE depot = ?1",
                params![depot],
                file_row,
            )
            .optional()
            .map_err(io_err)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let mut record = row.into_record()?;
        record.revisions = self.revisions(depot)?;
        cache_file(&self.root, depot, &record);
        Ok(Some(record))
    }

    /// Files whose depot path starts with `prefix`, ordered by path and with
    /// history attached.
    ///
    /// A trailing `...` is removed first, so `//depot/...` covers everything
    /// below the depot root. The query uses half-open bounds (`>= prefix`,
    /// `< successor`) so SQLite walks the `files(depot)` primary-key index
    /// instead of scanning the table.
    pub fn files_in(&self, prefix: &str) -> io::Result<Vec<(String, FileRecord)>> {
        let prefix = prefix.strip_suffix("...").unwrap_or(prefix);
        let upper = prefix_upper_bound(prefix);

        let mut rows: Vec<FileRow> = Vec::new();
        {
            let sql = if upper.is_some() {
                "SELECT depot, body, head_rev, head_type, content_id, content_size, content_digest \
                 FROM files WHERE depot >= ?1 AND depot < ?2 ORDER BY depot"
            } else {
                "SELECT depot, body, head_rev, head_type, content_id, content_size, content_digest \
                 FROM files WHERE depot >= ?1 ORDER BY depot"
            };
            let mut stmt = self.conn.prepare(sql).map_err(io_err)?;
            let mapped = match upper.as_deref() {
                Some(upper) => stmt
                    .query_map(params![prefix, upper], file_row)
                    .map_err(io_err)?,
                None => stmt.query_map(params![prefix], file_row).map_err(io_err)?,
            };
            for row in mapped {
                rows.push(row.map_err(io_err)?);
            }
        }

        // Load the whole range's revisions in one indexed query, then attach
        // each depot's ordered history to its head row.
        let mut histories: HashMap<String, Vec<Revision>> = HashMap::new();
        {
            let sql = if upper.is_some() {
                "SELECT depot, body, rev, change, action, content_id, content_size, content_digest \
                 FROM revisions WHERE depot >= ?1 AND depot < ?2 ORDER BY depot, rev"
            } else {
                "SELECT depot, body, rev, change, action, content_id, content_size, content_digest \
                 FROM revisions WHERE depot >= ?1 ORDER BY depot, rev"
            };
            let mut stmt = self.conn.prepare(sql).map_err(io_err)?;
            let mapped = match upper.as_deref() {
                Some(upper) => stmt
                    .query_map(params![prefix, upper], revision_depot_row)
                    .map_err(io_err)?,
                None => stmt
                    .query_map(params![prefix], revision_depot_row)
                    .map_err(io_err)?,
            };
            for row in mapped {
                let (depot, revision) = row.map_err(io_err)?;
                histories
                    .entry(depot)
                    .or_default()
                    .push(revision.into_revision()?);
            }
        }

        let mut files = Vec::with_capacity(rows.len());
        for row in rows {
            let depot = row.depot.clone();
            let mut record = row.into_record()?;
            record.revisions = histories.remove(&depot).unwrap_or_default();
            files.push((depot, record));
        }
        Ok(files)
    }

    /// Compare a deterministic sample of the loaded state with the store.
    /// Used by the M2/M3 shadow verification before read paths are switched.
    pub fn compare_with_state(&self, state: &State, sample: usize) -> io::Result<Comparison> {
        // Shadow comparison is a diagnostic over the current database, including
        // rows another writer changed outside this process.
        invalidate_cache();
        let sample = sample.max(1);
        let total = state.files.len();
        let step = (total / sample).max(1);
        let mut result = Comparison::default();
        for (index, (depot, record)) in state.files.iter().enumerate() {
            if index % step != 0 {
                continue;
            }
            if result.checked >= sample {
                break;
            }
            result.checked += 1;
            let Some(stored) = self.file(depot)? else {
                result.missing += 1;
                if result.different.len() < COMPARISON_EXAMPLES {
                    result.different.push(format!("{depot}: missing"));
                }
                continue;
            };
            let revisions_differ = stored.revisions.len() != record.revisions.len()
                || stored
                    .revisions
                    .iter()
                    .zip(record.revisions.iter())
                    .any(|(left, right)| {
                        left.rev != right.rev
                            || left.change != right.change
                            || left.action != right.action
                    });
            if stored.head_rev != record.head_rev
                || stored.head_action != record.head_action
                || stored.head_change != record.head_change
                || stored.head_type != record.head_type
                || revisions_differ
            {
                result.mismatches += 1;
                if result.different.len() < COMPARISON_EXAMPLES {
                    result
                        .different
                        .push(format!("{depot}: head/revision mismatch"));
                }
            }
        }
        Ok(result)
    }

    /// One file's revisions, oldest first. A missing file yields an empty list.
    /// The ordered history is cached under the same bounded budget as records.
    pub fn revisions(&self, depot: &str) -> io::Result<Vec<Revision>> {
        if let Some(revisions) = cached_revisions(&self.root, depot) {
            return Ok(revisions);
        }
        let revisions = revisions_for(&self.conn, depot)?;
        cache_revisions(&self.root, depot, &revisions);
        Ok(revisions)
    }

    /// Number of file rows in the store.
    pub fn count_files(&self) -> io::Result<usize> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
            .map_err(io_err)?;
        Ok(count.max(0) as usize)
    }
}

/// Compare the loaded snapshot with [`MetadataStore`] at startup. This is a
/// report-only M2 check: an open or comparison error is logged and startup
/// continues, and no read path changes.
pub fn shadow_compare_store(state: &State, root: &str, sample: usize) {
    let store = match MetadataStore::open(root) {
        Ok(store) => store,
        Err(error) => {
            eprintln!("forcecraft: metadata store shadow could not open {root}: {error}");
            return;
        }
    };
    match store.compare_with_state(state, sample) {
        Ok(result) => {
            metrics().record_shadow(result.checked as u64, result.mismatches as u64);
            println!(
                "forcecraft: metadata store shadow checked={} mismatches={} missing={} examples={:?}",
                result.checked, result.mismatches, result.missing, result.different
            );
        }
        Err(error) => {
            eprintln!("forcecraft: metadata store shadow failed on {root}: {error}");
        }
    }
}

/// Counts of entity rows written by one save. Used by the cutover benchmark and
/// available for diagnostics without emitting product log lines.
///
/// Fields are only read by tests in non-production builds.
#[allow(dead_code)]
#[derive(Debug, Default, Clone, Copy)]
pub struct SaveReport {
    pub files: usize,
    pub revisions: usize,
    pub changes: usize,
    pub opened: usize,
    pub have: usize,
    pub specs: usize,
    /// Rows inserted/updated/deleted reported by SQLite for this transaction.
    pub sql_changes: usize,
}

/// Accepted replication stamp. The timestamp and the digest of the exact
/// signed payload travel together so an equal timestamp cannot silently swap
/// one snapshot for another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplicationStamp {
    pub timestamp: u64,
    pub payload_digest: String,
}

impl ReplicationStamp {
    fn encode(&self) -> String {
        format!("{} {}", self.timestamp, self.payload_digest)
    }

    fn decode(text: &str) -> Option<Self> {
        let mut fields = text.split_whitespace();
        let timestamp = fields.next()?.parse().ok()?;
        let payload_digest = fields.next().unwrap_or_default().to_string();
        Some(Self {
            timestamp,
            payload_digest,
        })
    }
}

/// Deterministic failure point for the replication crash-window test. When
/// set, the next stamped save returns before its transaction commits, which is
/// exactly the window in which a state commit and its stamp must stay together.
#[cfg(test)]
pub static FAIL_REPLICATION_COMMIT: AtomicBool = AtomicBool::new(false);

const REPLICATION_STAMP_KEY: &str = "replication-stamp";

/// One write connection held by the long-lived persistence writer.
///
/// Opening the store applies WAL mode, the configured sync pragma and the
/// idempotent schema batch. A burst of dirty commands used to pay that setup at
/// every commit. The writer sets it up once and reuses the same connection for
/// each transaction; the SQL, dirty-row handling and commit point are shared
/// with the per-save path.
pub(crate) struct WriterConnection {
    conn: Connection,
    root: String,
}

impl WriterConnection {
    pub(crate) fn open(root: &str) -> io::Result<Self> {
        let conn = open(root)?;
        Ok(Self {
            conn,
            root: root.to_string(),
        })
    }

    /// Commit the dirty state on this connection. The caller holds the state
    /// write lock, so no other save can interleave with the transaction.
    pub(crate) fn save(&mut self, state: &mut State) -> io::Result<()> {
        save_on(&mut self.conn, &self.root, state, None).map(|_| ())
    }
}

/// Read the durable replication stamp. A root that has never applied a signed
/// snapshot has none; the caller may then fall back to a legacy stamp file.
pub fn replication_stamp(root: &str) -> io::Result<Option<ReplicationStamp>> {
    if !exists(root) {
        return Ok(None);
    }
    let conn = open(root)?;
    let body: Option<String> = conn
        .query_row(
            "SELECT body FROM meta WHERE key = ?1",
            params![REPLICATION_STAMP_KEY],
            |row| row.get(0),
        )
        .optional()
        .map_err(io_err)?;
    body.map(|text| {
        ReplicationStamp::decode(&text).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "stored replication stamp is malformed",
            )
        })
    })
    .transpose()
}

/// Commit one replication stamp in the same transaction as the state it
/// describes. No other save path may move the stamp, or a crash could pair a
/// newer state with an older accepted replay guard.
pub fn save_with_replication_stamp(
    root: &str,
    state: &mut State,
    stamp: &ReplicationStamp,
) -> io::Result<()> {
    save_reporting_with_stamp(root, state, Some(stamp)).map(|_| ())
}

/// Persist one transaction: the meta row, every dirty file/change/opened/have
/// entry, every dirty generic spec, and deletions for removed entities.
/// Tracking is cleared only after the transaction commits.
pub fn save(root: &str, state: &mut State) -> io::Result<()> {
    save_reporting(root, state).map(|_| ())
}

/// Like [`save`], but reports how many entity rows were written. This exists so
/// tests can assert that a save is proportional to the dirty set rather than to
/// the size of the store; production callers use [`save`].
pub fn save_reporting(root: &str, state: &mut State) -> io::Result<SaveReport> {
    save_reporting_with_stamp(root, state, None)
}

fn save_reporting_with_stamp(
    root: &str,
    state: &mut State,
    stamp: Option<&ReplicationStamp>,
) -> io::Result<SaveReport> {
    let mut conn = open(root)?;
    save_on(&mut conn, root, state, stamp)
}

/// Commit one save on an already-open write connection.
///
/// The long-lived persistence writer keeps one connection so a burst of dirty
/// commands does not reopen the database, re-run the WAL pragma and re-apply the
/// schema batch for every commit. The transaction, sync mode and dirty-row
/// handling below are exactly the same as the per-save path.
pub(crate) fn save_on(
    conn: &mut Connection,
    root: &str,
    state: &mut State,
    stamp: Option<&ReplicationStamp>,
) -> io::Result<SaveReport> {
    let file_dirty: Vec<String> = state.files.dirty_keys().iter().cloned().collect();
    let file_removed: Vec<String> = state.files.removed_keys().iter().cloned().collect();
    let change_dirty: Vec<u32> = state.changes.dirty_keys().iter().copied().collect();
    let change_removed: Vec<u32> = state.changes.removed_keys().iter().copied().collect();
    let opened_dirty: Vec<String> = state.opened.dirty_keys().iter().cloned().collect();
    let opened_removed: Vec<String> = state.opened.removed_keys().iter().cloned().collect();
    // The have row is the union of the two maps: a change to either the local
    // path or the revision must rewrite the combined row.
    let have_dirty: BTreeSet<String> = state
        .have
        .dirty_keys()
        .iter()
        .chain(state.have_rev.dirty_keys().iter())
        .chain(state.have_time.dirty_keys().iter())
        .cloned()
        .collect();
    let have_removed: BTreeSet<String> = state
        .have
        .removed_keys()
        .iter()
        .chain(state.have_rev.removed_keys().iter())
        .chain(state.have_time.removed_keys().iter())
        .cloned()
        .collect();

    let changes_before = conn.total_changes();
    let tx = conn.transaction().map_err(io_err)?;

    // Serialize the meta row without walking the (potentially large) entity
    // maps: temporarily take them out, serialize the remaining State, then
    // restore them with their dirty/removed sets intact.
    macro_rules! serialize_meta {
        ($($field:ident),+ $(,)?) => {{
            $(let $field = std::mem::take(&mut state.$field);)+
            let serialized = serde_json::to_value(&*state).map_err(io_err);
            $(state.$field = $field;)+
            serialized
        }};
    }
    let mut value = serialize_meta!(
        files,
        changes,
        opened,
        have,
        have_rev,
        have_time,
        resolves,
        credits,
        clients,
        users,
        provisioned_users,
        counters,
        passwords,
        labels,
        jobs,
        fixes,
        branches,
        label_specs,
        user_specs,
        groups,
        config,
        tickets,
        ticket_checks,
        ticket_expiry,
        depots,
        streams,
        servers,
        repos,
        keys,
        label_revs,
        archived_clients,
        archived_labels,
        archived_streams,
        attributes,
        undo_blobs,
        undo_delete,
    )?;
    if let Some(object) = value.as_object_mut() {
        for name in [
            "files",
            "changes",
            "opened",
            "have",
            "have_rev",
            "have_time",
            "resolves",
            "credits",
            "clients",
            "users",
            "provisioned_users",
            "counters",
            "passwords",
            "labels",
            "jobs",
            "fixes",
            "branches",
            "label_specs",
            "user_specs",
            "groups",
            "config",
            "tickets",
            "ticket_checks",
            "ticket_expiry",
            "depots",
            "streams",
            "servers",
            "repos",
            "keys",
            "label_revs",
            "archived_clients",
            "archived_labels",
            "archived_streams",
            "attributes",
            "undo_blobs",
            "undo_delete",
        ] {
            object.remove(name);
        }
    }
    let meta_json = serde_json::to_string(&value).map_err(io_err)?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key, body) VALUES('state', ?1)",
        params![meta_json],
    )
    .map_err(io_err)?;
    if !state.dataset_id.is_empty() {
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
            params![DATASET_ID_KEY, state.dataset_id],
        )
        .map_err(io_err)?;
    }

    if let Some(stamp) = stamp {
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, body) VALUES(?1, ?2)",
            params![REPLICATION_STAMP_KEY, stamp.encode()],
        )
        .map_err(io_err)?;
    }

    let mut report = SaveReport::default();

    for depot in &file_removed {
        tx.execute("DELETE FROM revisions WHERE depot = ?1", params![depot])
            .map_err(io_err)?;
        tx.execute("DELETE FROM files WHERE depot = ?1", params![depot])
            .map_err(io_err)?;
    }

    for depot in &file_dirty {
        let Some(record) = state.files.get(depot) else {
            continue;
        };
        let body = file_body(record)?;
        tx.execute(
            "INSERT OR REPLACE INTO files\
             (depot, body, head_rev, head_type, content_id, content_size, content_digest)\
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                depot,
                body,
                record.head_rev as i64,
                record.head_type,
                record.content_id,
                record.content_size as i64,
                record.content_digest
            ],
        )
        .map_err(io_err)?;
        report.files += 1;
        // A dirty file row always owns the complete revision list so removed
        // revisions cannot linger.
        tx.execute("DELETE FROM revisions WHERE depot = ?1", params![depot])
            .map_err(io_err)?;
        for revision in &record.revisions {
            let revision_body = serde_json::to_string(revision).map_err(io_err)?;
            tx.execute(
                "INSERT OR REPLACE INTO revisions\
                 (depot, rev, body, change, action, content_id, content_size, content_digest)\
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    depot,
                    revision.rev as i64,
                    revision_body,
                    revision.change as i64,
                    revision.action,
                    revision.content_id,
                    revision.content_size as i64,
                    revision.content_digest
                ],
            )
            .map_err(io_err)?;
            report.revisions += 1;
        }
    }

    for number in &change_removed {
        tx.execute("DELETE FROM changes WHERE number = ?1", params![*number as i64])
            .map_err(io_err)?;
    }

    for number in &change_dirty {
        let Some(record) = state.changes.get(number) else {
            continue;
        };
        // Shelved content is a lazy blob reference (`skip_serializing`), so this
        // body only carries ids/sizes/digests, never bytes.
        let body = serde_json::to_string(record).map_err(io_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO changes(number, body, user, client, status)\
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![
                *number as i64,
                body,
                record.user,
                record.client,
                record.status
            ],
        )
        .map_err(io_err)?;
        report.changes += 1;
    }

    for local in &opened_removed {
        tx.execute("DELETE FROM opened WHERE local = ?1", params![local])
            .map_err(io_err)?;
    }

    for local in &opened_dirty {
        let Some(record) = state.opened.get(local) else {
            continue;
        };
        let body = serde_json::to_string(record).map_err(io_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO opened\
             (local, body, depot, client, action, change, locked, file_type)\
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                local,
                body,
                record.depot_file,
                record.client,
                record.action,
                record.change as i64,
                record.locked as i64,
                record.file_type
            ],
        )
        .map_err(io_err)?;
        report.opened += 1;
    }

    // A have row combines the local path and the revision, so reconcile the
    // union of both maps. Deletions win when the two halves disagree.
    for key in &have_removed {
        let Some((client, depot)) = split_have_key(key) else {
            continue;
        };
        tx.execute(
            "DELETE FROM have WHERE client = ?1 AND depot = ?2",
            params![client, depot],
        )
        .map_err(io_err)?;
    }

    for key in &have_dirty {
        if have_removed.contains(key) {
            continue;
        }
        let Some((client, depot)) = split_have_key(key) else {
            continue;
        };
        let local = state.have.get(key).map(String::as_str).unwrap_or("");
        let rev = state.have_rev.get(key).copied().unwrap_or(0);
        let sync_time = state.have_time.get(key).copied().unwrap_or(0);
        tx.execute(
            "INSERT INTO have(client, depot, local, rev, sync_time) VALUES(?1, ?2, ?3, ?4, ?5)\
             ON CONFLICT(client, depot) DO UPDATE SET local = excluded.local, rev = excluded.rev, sync_time = excluded.sync_time",
            params![client, depot, local, rev as i64, sync_time],
        )
        .map_err(io_err)?;
        report.have += 1;
    }

    // Generic spec maps/sets: one row per dirty key (upsert) or removed key
    // (delete) in the same transaction as the core tables.
    macro_rules! save_spec_map {
        ($field:ident, $kind:literal) => {{
            for key in state.$field.removed_keys() {
                tx.execute(
                    "DELETE FROM specs WHERE kind = ?1 AND id = ?2",
                    params![$kind, key],
                )
                .map_err(io_err)?;
            }
            for key in state.$field.dirty_keys() {
                let Some(value) = state.$field.get(key) else {
                    continue;
                };
                let body = serde_json::to_string(value).map_err(io_err)?;
                tx.execute(
                    "INSERT OR REPLACE INTO specs(kind, id, body) VALUES(?1, ?2, ?3)",
                    params![$kind, key, body],
                )
                .map_err(io_err)?;
                report.specs += 1;
            }
        }};
    }
    macro_rules! save_spec_set {
        ($field:ident, $kind:literal) => {{
            for member in state.$field.removed_keys() {
                tx.execute(
                    "DELETE FROM specs WHERE kind = ?1 AND id = ?2",
                    params![$kind, member],
                )
                .map_err(io_err)?;
            }
            for member in state.$field.dirty_keys() {
                tx.execute(
                    "INSERT OR REPLACE INTO specs(kind, id, body) VALUES(?1, ?2, '')",
                    params![$kind, member],
                )
                .map_err(io_err)?;
                report.specs += 1;
            }
        }};
    }

    save_spec_map!(clients, "clients");
    save_spec_map!(users, "users");
    save_spec_set!(provisioned_users, "provisioned_users");
    save_spec_map!(counters, "counters");
    save_spec_map!(passwords, "passwords");
    save_spec_map!(labels, "labels");
    save_spec_map!(jobs, "jobs");
    save_spec_map!(fixes, "fixes");
    save_spec_map!(branches, "branches");
    save_spec_map!(label_specs, "label_specs");
    save_spec_map!(user_specs, "user_specs");
    save_spec_map!(groups, "groups");
    save_spec_map!(config, "config");
    save_spec_map!(tickets, "tickets");
    save_spec_map!(ticket_checks, "ticket_checks");
    save_spec_map!(ticket_expiry, "ticket_expiry");
    save_spec_map!(depots, "depots");
    save_spec_map!(streams, "streams");
    save_spec_map!(servers, "servers");
    save_spec_map!(repos, "repos");
    save_spec_map!(keys, "keys");
    save_spec_map!(label_revs, "label_revs");
    save_spec_map!(archived_clients, "archived_clients");
    save_spec_map!(archived_labels, "archived_labels");
    save_spec_map!(archived_streams, "archived_streams");
    save_spec_map!(resolves, "resolves");
    save_spec_map!(credits, "credits");
    save_spec_map!(attributes, "attributes");
    save_spec_map!(undo_blobs, "undo_blobs");
    save_spec_set!(undo_delete, "undo_delete");

    #[cfg(test)]
    if stamp.is_some() && FAIL_REPLICATION_COMMIT.swap(false, Ordering::SeqCst) {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "simulated replication commit failure",
        ));
    }

    tx.commit().map_err(io_err)?;
    report.sql_changes = (conn.total_changes() - changes_before) as usize;
    // Every committed mutation can change a file head or history row. Clear
    // the read cache as part of the same commit boundary; the next read rebuilds
    // only what it needs.
    invalidate_cache();
    secure_db_files(root);
    state.files.clear_tracking();
    state.changes.clear_tracking();
    state.opened.clear_tracking();
    state.have.clear_tracking();
    state.have_rev.clear_tracking();
    state.have_time.clear_tracking();
    state.resolves.clear_tracking();
    state.credits.clear_tracking();
    state.clients.clear_tracking();
    state.users.clear_tracking();
    state.provisioned_users.clear_tracking();
    state.counters.clear_tracking();
    state.passwords.clear_tracking();
    state.labels.clear_tracking();
    state.jobs.clear_tracking();
    state.fixes.clear_tracking();
    state.branches.clear_tracking();
    state.label_specs.clear_tracking();
    state.user_specs.clear_tracking();
    state.groups.clear_tracking();
    state.config.clear_tracking();
    state.tickets.clear_tracking();
    state.ticket_checks.clear_tracking();
    state.ticket_expiry.clear_tracking();
    state.depots.clear_tracking();
    state.streams.clear_tracking();
    state.servers.clear_tracking();
    state.repos.clear_tracking();
    state.keys.clear_tracking();
    state.label_revs.clear_tracking();
    state.archived_clients.clear_tracking();
    state.archived_labels.clear_tracking();
    state.archived_streams.clear_tracking();
    state.attributes.clear_tracking();
    state.undo_blobs.clear_tracking();
    state.undo_delete.clear_tracking();
    Ok(report)
}

/// One-time (or repair) import from the legacy JSON state: everything is dirty.
pub fn migrate_from_json(root: &str, state: &mut State) -> io::Result<()> {
    if state.protects_time <= 0 && !state.protects.trim().is_empty() {
        state.protects_time = crate::unix_now();
    }
    state.files.mark_all_dirty();
    state.changes.mark_all_dirty();
    state.opened.mark_all_dirty();
    state.have.mark_all_dirty();
    state.have_rev.mark_all_dirty();
    state.have_time.mark_all_dirty();
    state.resolves.mark_all_dirty();
    state.credits.mark_all_dirty();
    state.clients.mark_all_dirty();
    state.users.mark_all_dirty();
    state.provisioned_users.mark_all_dirty();
    state.counters.mark_all_dirty();
    state.passwords.mark_all_dirty();
    state.labels.mark_all_dirty();
    state.jobs.mark_all_dirty();
    state.fixes.mark_all_dirty();
    state.branches.mark_all_dirty();
    state.label_specs.mark_all_dirty();
    state.user_specs.mark_all_dirty();
    state.groups.mark_all_dirty();
    state.config.mark_all_dirty();
    state.tickets.mark_all_dirty();
    state.ticket_checks.mark_all_dirty();
    state.ticket_expiry.mark_all_dirty();
    state.depots.mark_all_dirty();
    state.streams.mark_all_dirty();
    state.servers.mark_all_dirty();
    state.repos.mark_all_dirty();
    state.keys.mark_all_dirty();
    state.label_revs.mark_all_dirty();
    state.archived_clients.mark_all_dirty();
    state.archived_labels.mark_all_dirty();
    state.archived_streams.mark_all_dirty();
    state.attributes.mark_all_dirty();
    state.undo_blobs.mark_all_dirty();
    state.undo_delete.mark_all_dirty();
    save(root, state)
}

/// Consistent point-in-time SQLite snapshot for `admin checkpoint`.
pub fn checkpoint(root: &str, destination: &Path) -> io::Result<()> {
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("checkpoint already exists: {}", destination.display()),
        ));
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let destination = destination
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "non-UTF-8 checkpoint path"))?;
    let conn = open(root)?;
    // VACUUM INTO writes a compact, internally consistent database and includes
    // the current WAL contents.
    conn.execute("VACUUM INTO ?1", params![destination])
        .map_err(io_err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            destination,
            std::fs::Permissions::from_mode(0o600),
        );
    }
    Ok(())
}

/// Content ids referenced by a metadata database (used to protect blobs that
/// are only reachable from a checkpoint).
pub fn blob_ids_from_db(path: &Path) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Ok(conn) = Connection::open(path) else {
        return ids;
    };
    let Ok(mut stmt) =
        conn.prepare("SELECT content_id FROM files UNION SELECT content_id FROM revisions")
    else {
        return ids;
    };
    if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
        for id in rows.flatten() {
            if !id.is_empty() {
                ids.insert(id);
            }
        }
    }
    // Shelved bodies are lazy references inside the change JSON, not rows in
    // `files`/`revisions`; include them so a checkpoint-only shelf survives GC.
    if let Ok(mut stmt) = conn.prepare("SELECT body FROM changes") {
        if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
            for body in rows.flatten() {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&body) {
                    if let Some(shelved) = value.get("shelved").and_then(|v| v.as_array()) {
                        for entry in shelved {
                            if let Some(id) = entry.get("content_id").and_then(|v| v.as_str()) {
                                if !id.is_empty() {
                                    ids.insert(id.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    // Undo blobs are also lazy references kept in the specs table.
    if let Ok(mut stmt) =
        conn.prepare("SELECT body FROM specs WHERE kind = 'undo_blobs'")
    {
        if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
            for body in rows.flatten() {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&body) {
                    if let Some(id) = value.get("content_id").and_then(|v| v.as_str()) {
                        if !id.is_empty() {
                            ids.insert(id.to_string());
                        }
                    }
                }
            }
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open_key;
    use crate::default_state;

    fn scratch(name: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("forcecraft-meta-{name}-{nanos}"));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn record(rev: u32, content_id: &str, digest: &str) -> FileRecord {
        FileRecord {
            head_rev: rev,
            head_action: "add".to_string(),
            head_type: "text".to_string(),
            head_change: rev,
            content_id: content_id.to_string(),
            content_size: 7,
            content_digest: digest.to_string(),
            revisions: vec![Revision {
                rev,
                action: "add".to_string(),
                change: rev,
                content_id: content_id.to_string(),
                content_size: 7,
                content_digest: digest.to_string(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn change(number: u32, description: &str) -> ChangeRecord {
        ChangeRecord {
            number,
            user: "alice".to_string(),
            client: "ws".to_string(),
            time: 1_700_000_000,
            description: description.to_string(),
            files: vec![format!("//depot/g{number}.txt")],
            status: "pending".to_string(),
            shelved: vec![crate::ShelvedFile {
                depot_file: format!("//depot/g{number}.txt"),
                action: "edit".to_string(),
                // Deliberately present in memory but never persisted: bodies
                // keep only the lazy blob reference.
                content: b"SECRET-SHELVED-BYTES".to_vec(),
                content_id: "e".repeat(64),
                content_size: 19,
                content_digest: "EEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE".to_string(),
                base_rev: 0,
                file_type: String::new(),
                moved: String::new(),
            }],
            shelf_specs: Vec::new(),
            unsubmitted: false,
            global: false,
        }
    }

    fn opened_file(local: &str) -> OpenedFile {
        OpenedFile {
            moved: String::new(),
            depot_file: format!("//depot/{}", local.rsplit('/').next().unwrap_or(local)),
            action: "edit".to_string(),
            local_file: local.to_string(),
            change: 7,
            locked: true,
            client: "ws".to_string(),
            file_type: "text".to_string(),
            epoch: 0,
        }
    }

    #[test]
    fn forwarded_counter_is_strictly_increasing_and_durable() {
        let root = scratch("forward-counter");
        std::fs::create_dir_all(&root).expect("create scratch root");
        let root_s = root.to_string_lossy().into_owned();
        let replica = "replica-test";

        assert_eq!(forward_counter(&root_s, replica).expect("read counter"), None);
        assert!(accept_forward_counter(&root_s, replica, 1).expect("accept 1"));
        assert!(accept_forward_counter(&root_s, replica, 2).expect("accept 2"));
        // Duplicate and stale values are refused without changing the stored
        // value; each call opens the database again, so the checks also prove
        // the value is read back from disk rather than kept in memory.
        assert!(!accept_forward_counter(&root_s, replica, 2).expect("reject duplicate"));
        assert!(!accept_forward_counter(&root_s, replica, 1).expect("reject stale"));
        assert_eq!(
            forward_counter(&root_s, replica).expect("read counter"),
            Some(2)
        );
        assert!(accept_forward_counter(&root_s, replica, 9).expect("accept gap"));
        assert_eq!(
            forward_counter(&root_s, replica).expect("read counter"),
            Some(9)
        );

        // Another replica has an independent sequence.
        assert!(accept_forward_counter(&root_s, "replica-other", 1).expect("accept other"));
        assert_eq!(
            forward_counter(&root_s, "replica-other").expect("read other"),
            Some(1)
        );

        // Zero and malformed identifiers fail closed.
        assert!(accept_forward_counter(&root_s, replica, 0).is_err());
        assert!(accept_forward_counter(&root_s, "bad:id", 3).is_err());
        assert!(forward_counter(&root_s, "").is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dirty_map_tracks_mutations_and_clones_clean() {
        let mut map: DirtyMap<String, u32> = DirtyMap::new();
        map.insert("a".to_string(), 1);
        map.insert("b".to_string(), 2);
        assert!(map.dirty_keys().contains("a"));
        assert!(map.dirty_keys().contains("b"));

        let clean = map.clone();
        assert!(clean.dirty_keys().is_empty());
        assert!(clean.removed_keys().is_empty());
        assert_eq!(clean.get("a"), Some(&1));

        map.get_mut(&"a".to_string()).unwrap();
        assert!(map.dirty_keys().contains("a"));

        map.remove(&"b".to_string());
        assert!(!map.dirty_keys().contains("b"));
        assert!(map.removed_keys().contains("b"));
        assert!(map.get("b").is_none());

        // Bulk mutation marks every remaining entry.
        map.insert("c".to_string(), 3);
        map.insert("d".to_string(), 4);
        map.take_dirty();
        for value in map.values_mut() {
            *value += 1;
        }
        assert!(map.dirty_keys().contains("a"));
        assert!(map.dirty_keys().contains("c"));
        assert!(map.dirty_keys().contains("d"));

        // Re-inserting a removed key cancels the pending delete.
        map.insert("b".to_string(), 9);
        assert!(!map.removed_keys().contains("b"));
        assert!(map.dirty_keys().contains("b"));

        map.clear_tracking();
        assert!(map.dirty_keys().is_empty());
        assert!(map.removed_keys().is_empty());

        // `retain` queues deletes for dropped keys and dirties survivors.
        map.insert("keep".to_string(), 1);
        map.insert("drop".to_string(), 2);
        map.clear_tracking();
        map.retain(|_, value| *value == 1);
        assert!(!map.contains_key("drop"));
        assert!(map.removed_keys().contains("drop"));
        assert!(map.dirty_keys().contains("keep"));
    }

    #[test]
    fn metadata_roundtrip_updates_and_removes_files() {
        let root = scratch("roundtrip");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.typemap = "binary //depot/....png".to_string();
        state.next_change = 42;
        state
            .users
            .insert("alice".to_string(), "alice@example.com".to_string());
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        state.files.insert(
            "//depot/b.bin".to_string(),
            record(1, &"b".repeat(64), "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"),
        );

        save(&root_s, &mut state).unwrap();
        assert!(state.files.dirty_keys().is_empty());
        assert!(state.files.removed_keys().is_empty());

        let loaded = load(&root_s).expect("metadata db");
        assert_eq!(loaded.typemap, "binary //depot/....png");
        assert_eq!(loaded.next_change, 42);
        assert_eq!(
            loaded.users.get("alice").map(String::as_str),
            Some("alice@example.com")
        );
        assert_eq!(loaded.files.len(), 2);
        let a = loaded.files.get("//depot/a.txt").unwrap();
        assert_eq!(a.head_rev, 1);
        assert_eq!(a.content_id, "a".repeat(64));
        assert_eq!(a.content_size, 7);
        assert_eq!(a.content_digest, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert_eq!(a.revisions.len(), 1);
        assert_eq!(a.revisions[0].content_id, "a".repeat(64));
        assert_eq!(a.revisions[0].content_size, 7);

        // A dirty update rewrites only that file; a removal deletes the row and
        // its revisions.
        let mut loaded = loaded;
        loaded
            .files
            .get_mut(&"//depot/a.txt".to_string())
            .unwrap()
            .head_rev = 2;
        loaded.files.remove(&"//depot/b.bin".to_string());
        assert!(loaded.files.dirty_keys().contains("//depot/a.txt"));
        assert!(loaded.files.removed_keys().contains("//depot/b.bin"));
        save(&root_s, &mut loaded).unwrap();
        assert!(loaded.files.dirty_keys().is_empty());
        assert!(loaded.files.removed_keys().is_empty());

        let reopened = load(&root_s).expect("metadata db after update");
        assert_eq!(reopened.files.len(), 1);
        assert_eq!(reopened.files.get("//depot/a.txt").unwrap().head_rev, 2);
        assert!(!reopened.files.contains_key("//depot/b.bin"));
        assert_eq!(reopened.typemap, "binary //depot/....png");

        let conn = Connection::open(db_path(&root_s)).unwrap();
        let (id, size, digest): (String, i64, String) = conn
            .query_row(
                "SELECT content_id, content_size, content_digest FROM files WHERE depot = ?1",
                params!["//depot/a.txt"],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(id, "a".repeat(64));
        assert_eq!(size, 7);
        assert_eq!(digest, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        let revision_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM revisions WHERE depot = ?1",
                params!["//depot/b.bin"],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(revision_rows, 0);
        let meta_body: String = conn
            .query_row("SELECT body FROM meta WHERE key = 'state'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(!meta_body.contains("\"files\""));
        assert!(!meta_body.contains("\"changes\""));
        assert!(!meta_body.contains("\"opened\""));
        assert!(!meta_body.contains("\"have\""));
        assert!(!meta_body.contains("\"have_rev\""));
        let file_body: String = conn
            .query_row(
                "SELECT body FROM files WHERE depot = ?1",
                params!["//depot/a.txt"],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!file_body.contains("\"revisions\""));
        assert!(!file_body.contains("\"content\""));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn changes_and_opened_roundtrip_updates_and_removes() {
        let root = scratch("core-roundtrip");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.changes.insert(7, change(7, "first pending change"));
        state.changes.insert(8, change(8, "second pending change"));
        state
            .opened
            .open(opened_file("/ws/a.txt"));
        state
            .opened
            .open(opened_file("/ws/b.txt"));

        save(&root_s, &mut state).unwrap();
        assert!(state.changes.dirty_keys().is_empty());
        assert!(state.changes.removed_keys().is_empty());
        assert!(state.opened.dirty_keys().is_empty());
        assert!(state.opened.removed_keys().is_empty());

        let loaded = load(&root_s).expect("metadata db");
        assert_eq!(loaded.changes.len(), 2);
        assert!(loaded.changes.dirty_keys().is_empty());
        let seven = loaded.changes.get(&7).unwrap();
        assert_eq!(seven.description, "first pending change");
        assert_eq!(seven.user, "alice");
        assert_eq!(seven.client, "ws");
        assert_eq!(seven.status, "pending");
        assert_eq!(seven.shelved.len(), 1);
        assert_eq!(seven.shelved[0].content_id, "e".repeat(64));
        assert_eq!(loaded.opened.len(), 2);
        assert!(loaded.opened.dirty_keys().is_empty());
        let a = loaded.opened.get(&open_key("ws", "/ws/a.txt")).unwrap();
        assert_eq!(a.depot_file, "//depot/a.txt");
        assert_eq!(a.change, 7);
        assert!(a.locked);
        assert_eq!(a.client, "ws");
        assert_eq!(a.file_type, "text");

        // Bodies contain metadata only: shelved content never reaches the row.
        let conn = Connection::open(db_path(&root_s)).unwrap();
        let change_body: String = conn
            .query_row(
                "SELECT body FROM changes WHERE number = 7",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!change_body.contains("\"content\""));
        assert!(!change_body.contains("SECRET-SHELVED-BYTES"));
        assert!(change_body.contains(&"e".repeat(64)));
        let opened_body: String = conn
            .query_row(
                "SELECT body FROM opened WHERE local = 'ws' || char(1) || '/ws/a.txt'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!opened_body.contains("\"content\""));

        // Dirty update keeps the other entry untouched; removals delete rows.
        let mut loaded = loaded;
        loaded.changes.get_mut(&7).unwrap().description = "edited".to_string();
        loaded.changes.remove(&8);
        loaded.opened.get_mut(&open_key("ws", "/ws/a.txt")).unwrap().change = 9;
        loaded.opened.remove(&open_key("ws", "/ws/b.txt"));
        let report = save_reporting(&root_s, &mut loaded).unwrap();
        assert_eq!(report.changes, 1);
        assert_eq!(report.opened, 1);
        assert!(loaded.changes.dirty_keys().is_empty());
        assert!(loaded.opened.dirty_keys().is_empty());

        let reopened = load(&root_s).expect("metadata db after update");
        assert_eq!(reopened.changes.len(), 1);
        assert_eq!(reopened.changes.get(&7).unwrap().description, "edited");
        assert!(!reopened.changes.contains_key(&8));
        assert_eq!(reopened.opened.len(), 1);
        assert_eq!(reopened.opened.get(&open_key("ws", "/ws/a.txt")).unwrap().change, 9);
        assert!(!reopened.opened.contains_key(&open_key("ws", "/ws/b.txt")));

        let change_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM changes", [], |row| row.get(0))
            .unwrap();
        let opened_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM opened", [], |row| row.get(0))
            .unwrap();
        assert_eq!(change_rows, 1);
        assert_eq!(opened_rows, 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_writes_only_dirty_core_rows() {
        const FILES: u32 = 10_000;
        const CHANGES: u32 = 5_000;
        const OPENED: u32 = 10_000;

        let root = scratch("dirty-bench");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        for i in 0..FILES {
            let mut rec = FileRecord::default();
            rec.head_rev = 1;
            rec.head_type = "text".to_string();
            rec.content_id = format!("{i:064x}");
            rec.content_size = 1;
            rec.content_digest = "D".repeat(32);
            state.files.insert(format!("//depot/file{i:05}.txt"), rec);
        }
        for i in 0..CHANGES {
            state
                .changes
                .insert(100 + i, change(100 + i, &format!("seeded change {i}")));
        }
        for i in 0..OPENED {
            let local = format!("/ws/file{i:05}.txt");
            state.opened.open(opened_file(&local));
        }

        save(&root_s, &mut state).unwrap();
        assert!(state.files.dirty_keys().is_empty());
        assert!(state.changes.dirty_keys().is_empty());
        assert!(state.opened.dirty_keys().is_empty());

        // Touch exactly one entity of each kind.
        state
            .files
            .get_mut(&"//depot/file00000.txt".to_string())
            .unwrap()
            .head_rev = 2;
        state.changes.get_mut(&100).unwrap().description = "touched".to_string();
        state
            .opened
            .get_mut(&open_key("ws", "/ws/file00000.txt"))
            .unwrap()
            .change = 9;

        let report = save_reporting(&root_s, &mut state).unwrap();
        assert_eq!(report.files, 1, "only the dirty file is rewritten");
        assert_eq!(report.revisions, 0);
        assert_eq!(report.changes, 1, "only the dirty change is rewritten");
        assert_eq!(report.opened, 1, "only the dirty opened row is rewritten");
        // meta (1) + file upsert/replace + revision delete + change + opened.
        assert!(
            report.sql_changes <= 12,
            "save touched {} rows for 3 dirty entities",
            report.sql_changes
        );
        assert!(
            report.sql_changes < (FILES + CHANGES + OPENED) as usize,
            "save must not rewrite the seeded store"
        );
        assert!(state.files.dirty_keys().is_empty());
        assert!(state.changes.dirty_keys().is_empty());
        assert!(state.opened.dirty_keys().is_empty());

        let loaded = load(&root_s).expect("bench store");
        assert_eq!(loaded.files.len() as u32, FILES);
        assert_eq!(loaded.changes.len() as u32, CHANGES);
        assert_eq!(loaded.opened.len() as u32, OPENED);
        assert_eq!(
            loaded.files.get("//depot/file00000.txt").unwrap().head_rev,
            2
        );
        assert_eq!(loaded.changes.get(&100).unwrap().description, "touched");
        assert_eq!(loaded.opened.get(&open_key("ws", "/ws/file00000.txt")).unwrap().change, 9);
        assert!(loaded.files.dirty_keys().is_empty());
        assert!(loaded.changes.dirty_keys().is_empty());
        assert!(loaded.opened.dirty_keys().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Rows written before opens were kept per workspace use the bare path.
    #[test]
    fn opened_rows_from_older_versions_move_to_the_workspace_key() {
        let root = scratch("opened-rekey");
        std::fs::create_dir_all(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.opened.open(opened_file("/ws/a.txt"));
        save(&root_s, &mut state).unwrap();
        let rows = || -> Vec<String> {
            let conn = Connection::open(db_path(&root_s)).unwrap();
            let mut stmt = conn.prepare("SELECT local FROM opened").unwrap();
            let rows = stmt.query_map([], |row| row.get(0)).unwrap();
            rows.map(|row| row.unwrap()).collect()
        };
        let conn = Connection::open(db_path(&root_s)).unwrap();
        assert_eq!(conn.execute("UPDATE opened SET local = '/ws/a.txt'", []).unwrap(), 1);
        drop(conn);

        let key = open_key("ws", "/ws/a.txt");
        let mut loaded = load(&root_s).expect("older db");
        assert_eq!(loaded.opened.len(), 1);
        assert_eq!(loaded.opened[&key].local_file, "/ws/a.txt");
        assert_eq!(loaded.opened[&key].change, 7);
        assert!(loaded.opened[&key].locked);
        save(&root_s, &mut loaded).unwrap();
        assert_eq!(rows(), [key], "the old row must not come back");
        assert!(load(&root_s).unwrap().opened.dirty_keys().is_empty());

        // Snapshots from an older primary carry the bare path as well.
        let json = serde_json::to_string(&loaded).unwrap();
        let old = json.replace("ws\\u0001/ws/a.txt", "/ws/a.txt");
        assert_ne!(old, json);
        let state: State = serde_json::from_str(&old).unwrap();
        assert_eq!(state.opened.keys().collect::<Vec<_>>(), [&open_key("ws", "/ws/a.txt")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_meta_row_core_maps_migrate_into_tables() {
        let root = scratch("legacy-meta");
        let root_s = root.to_string_lossy().into_owned();
        let mut legacy = default_state();
        legacy.changes.insert(3, change(3, "legacy change"));
        legacy
            .opened
            .open(opened_file("/ws/legacy.txt"));

        // Simulate a database written by the previous cutover: the core maps
        // still live in the JSON meta row and the new tables do not exist yet.
        std::fs::create_dir_all(&root).unwrap();
        let conn = Connection::open(db_path(&root_s)).unwrap();
        conn.execute_batch("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, body TEXT NOT NULL);")
            .unwrap();
        let mut value = serde_json::to_value(&legacy).unwrap();
        if let Some(object) = value.as_object_mut() {
            object.remove("files");
        }
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, body) VALUES('state', ?1)",
            params![serde_json::to_string(&value).unwrap()],
        )
        .unwrap();
        drop(conn);

        let mut loaded = load(&root_s).expect("legacy db");
        assert_eq!(loaded.changes.len(), 1);
        assert_eq!(loaded.opened.len(), 1);
        // Loaded-but-not-yet-persisted legacy rows are queued for the next save.
        assert!(loaded.changes.dirty_keys().contains(&3));
        assert!(loaded
            .opened
            .dirty_keys()
            .contains(&open_key("ws", "/ws/legacy.txt")));

        let report = save_reporting(&root_s, &mut loaded).unwrap();
        assert_eq!(report.changes, 1);
        assert_eq!(report.opened, 1);

        let conn = Connection::open(db_path(&root_s)).unwrap();
        let change_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM changes", [], |row| row.get(0))
            .unwrap();
        let opened_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM opened", [], |row| row.get(0))
            .unwrap();
        assert_eq!(change_rows, 1);
        assert_eq!(opened_rows, 1);
        let meta_body: String = conn
            .query_row("SELECT body FROM meta WHERE key = 'state'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(!meta_body.contains("\"files\""));
        assert!(!meta_body.contains("\"changes\""));
        assert!(!meta_body.contains("\"opened\""));
        assert!(!meta_body.contains("\"have\""));
        assert!(!meta_body.contains("\"have_rev\""));

        let reopened = load(&root_s).expect("migrated db");
        assert_eq!(reopened.changes.get(&3).unwrap().description, "legacy change");
        assert_eq!(
            reopened.opened.get(&open_key("ws", "/ws/legacy.txt")).unwrap().depot_file,
            "//depot/legacy.txt"
        );
        assert!(reopened.changes.dirty_keys().is_empty());
        assert!(reopened.opened.dirty_keys().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn have_rows_roundtrip_updates_and_remove() {
        let root = scratch("have-roundtrip");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        let key_a = crate::have_key("ws1", "//depot/a.txt");
        let key_b = crate::have_key("ws1", "//depot/b.txt");
        let key_other = crate::have_key("ws2", "//depot/a.txt");
        state.have.insert(key_a.clone(), "/ws1/a.txt".to_string());
        state.have_rev.insert(key_a.clone(), 2);
        state.have.insert(key_b.clone(), "/ws1/b.txt".to_string());
        state.have_rev.insert(key_b.clone(), 1);
        state.have.insert(key_other.clone(), "/ws2/a.txt".to_string());
        state.have_rev.insert(key_other, 4);

        let report = save_reporting(&root_s, &mut state).unwrap();
        assert_eq!(report.have, 3);
        assert!(state.have.dirty_keys().is_empty());
        assert!(state.have_rev.dirty_keys().is_empty());
        assert!(state.have.removed_keys().is_empty());
        assert!(state.have_rev.removed_keys().is_empty());

        let loaded = load(&root_s).expect("metadata db");
        assert_eq!(loaded.have.len(), 3);
        assert!(loaded.have.dirty_keys().is_empty());
        assert!(loaded.have_rev.dirty_keys().is_empty());
        assert_eq!(loaded.have.get(&key_a).map(String::as_str), Some("/ws1/a.txt"));
        assert_eq!(loaded.have_rev.get(&key_a), Some(&2));

        let mut loaded = loaded;
        // Only the local half is dirty: the combined row keeps the revision.
        loaded.have.get_mut(&key_a).unwrap().push_str(".old");
        let report = save_reporting(&root_s, &mut loaded).unwrap();
        assert_eq!(report.have, 1, "one combined row for one dirty half");
        let reopened = load(&root_s).expect("after local update");
        assert_eq!(
            reopened.have.get(&key_a).map(String::as_str),
            Some("/ws1/a.txt.old")
        );
        assert_eq!(reopened.have_rev.get(&key_a), Some(&2));

        // Only the revision half is dirty: the local path is preserved.
        let mut reopened = reopened;
        *reopened.have_rev.get_mut(&key_a).unwrap() = 9;
        let report = save_reporting(&root_s, &mut reopened).unwrap();
        assert_eq!(report.have, 1);
        let reopened = load(&root_s).expect("after rev update");
        assert_eq!(
            reopened.have.get(&key_a).map(String::as_str),
            Some("/ws1/a.txt.old")
        );
        assert_eq!(reopened.have_rev.get(&key_a), Some(&9));

        // Removing the pair deletes the row and leaves unrelated clients alone.
        let mut reopened = reopened;
        reopened.have.remove(&key_b);
        reopened.have_rev.remove(&key_b);
        save(&root_s, &mut reopened).unwrap();
        assert!(reopened.have.dirty_keys().is_empty());
        assert!(reopened.have.removed_keys().is_empty());
        let final_state = load(&root_s).expect("after removal");
        assert_eq!(final_state.have.len(), 2);
        assert!(!final_state.have.contains_key(&key_b));
        assert!(final_state.have.contains_key(&key_a));
        assert_eq!(final_state.have_rev.get(&key_a), Some(&9));

        let conn = Connection::open(db_path(&root_s)).unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM have", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 2);
        let (local, rev): (String, i64) = conn
            .query_row(
                "SELECT local, rev FROM have WHERE client = 'ws1' AND depot = '//depot/a.txt'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(local, "/ws1/a.txt.old");
        assert_eq!(rev, 9);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn have_sync_time_roundtrips_and_old_schema_adds_the_column() {
        let root = scratch("have-sync-time");
        let root_s = root.to_string_lossy().into_owned();
        let key = crate::have_key("ws1", "//depot/a.txt");
        let mut state = default_state();
        state.have.insert(key.clone(), "/ws1/a.txt".to_string());
        state.have_rev.insert(key.clone(), 2);
        state.have_time.insert(key.clone(), 1700000456);
        let report = save_reporting(&root_s, &mut state).unwrap();
        assert_eq!(report.have, 1);
        let loaded = load(&root_s).expect("metadata db");
        assert_eq!(loaded.have_time.get(&key), Some(&1700000456));
        let conn = Connection::open(db_path(&root_s)).unwrap();
        let stored: (String, i64, i64) = conn
            .query_row(
                "SELECT local, rev, sync_time FROM have WHERE client = 'ws1' AND depot = '//depot/a.txt'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(stored, ("/ws1/a.txt".to_string(), 2, 1700000456));
        drop(conn);

        let legacy = scratch("have-sync-time-legacy");
        let legacy_s = legacy.to_string_lossy().into_owned();
        std::fs::create_dir_all(&legacy).unwrap();
        let conn = Connection::open(db_path(&legacy_s)).unwrap();
        conn.execute_batch(
            "CREATE TABLE have (client TEXT NOT NULL, depot TEXT NOT NULL, \
             local TEXT NOT NULL DEFAULT '', rev INTEGER NOT NULL DEFAULT 0, \
             PRIMARY KEY (client, depot)); \
             INSERT INTO have(client, depot, local, rev) VALUES('ws', '//depot/a', '/ws/a', 3);",
        )
        .unwrap();
        upgrade_have_sync_time(&conn).unwrap();
        upgrade_have_sync_time(&conn).unwrap();
        let upgraded: i64 = conn
            .query_row("SELECT sync_time FROM have", [], |row| row.get(0))
            .unwrap();
        assert_eq!(upgraded, 0);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&legacy);
    }

    #[test]
    fn legacy_protections_get_an_update_time_on_load() {
        let root = scratch("legacy-protects-time");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.protects = "super user alice * //...\n".to_string();
        state.protects_time = 0;
        save(&root_s, &mut state).unwrap();
        let loaded = load(&root_s).expect("metadata db");
        assert!(loaded.protects_time > 0, "missing backfilled protections update time");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn removing_one_half_of_a_have_pair_deletes_the_row() {
        let root = scratch("have-half-remove");
        let root_s = root.to_string_lossy().into_owned();
        let key = crate::have_key("ws1", "//depot/a.txt");
        let mut state = default_state();
        state.have.insert(key.clone(), "/ws1/a.txt".to_string());
        state.have_rev.insert(key.clone(), 4);
        save(&root_s, &mut state).unwrap();

        // Removing only the local half still retires the combined row; the
        // revision map is consulted for the pair but a removal wins.
        let mut loaded = load(&root_s).expect("metadata db");
        loaded.have.remove(&key);
        save(&root_s, &mut loaded).unwrap();

        let reopened = load(&root_s).expect("after half removal");
        assert!(!reopened.have.contains_key(&key));
        assert!(!reopened.have_rev.contains_key(&key));
        let conn = Connection::open(db_path(&root_s)).unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM have", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_meta_row_have_maps_migrate_into_table() {
        let root = scratch("legacy-have");
        let root_s = root.to_string_lossy().into_owned();
        let key = crate::have_key("ws1", "//depot/legacy.txt");
        let mut legacy = default_state();
        legacy.have.insert(key.clone(), "/ws1/legacy.txt".to_string());
        legacy.have_rev.insert(key.clone(), 3);

        // Previous cutover: no normalized tables yet and the maps still live in
        // the JSON meta row.
        std::fs::create_dir_all(&root).unwrap();
        let conn = Connection::open(db_path(&root_s)).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, body TEXT NOT NULL);",
        )
        .unwrap();
        let mut value = serde_json::to_value(&legacy).unwrap();
        if let Some(object) = value.as_object_mut() {
            object.remove("files");
        }
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, body) VALUES('state', ?1)",
            params![serde_json::to_string(&value).unwrap()],
        )
        .unwrap();
        drop(conn);

        let mut loaded = load(&root_s).expect("legacy db");
        assert_eq!(loaded.have.get(&key).map(String::as_str), Some("/ws1/legacy.txt"));
        assert_eq!(loaded.have_rev.get(&key), Some(&3));
        // Loaded-but-not-yet-persisted legacy rows are queued for the next save.
        assert!(loaded.have.dirty_keys().contains(&key));
        assert!(loaded.have_rev.dirty_keys().contains(&key));

        let report = save_reporting(&root_s, &mut loaded).unwrap();
        assert_eq!(report.have, 1);

        let conn = Connection::open(db_path(&root_s)).unwrap();
        let rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM have WHERE client = 'ws1' AND depot = '//depot/legacy.txt'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 1);
        let meta_body: String = conn
            .query_row("SELECT body FROM meta WHERE key = 'state'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(!meta_body.contains("\"have\""));
        assert!(!meta_body.contains("\"have_rev\""));
        drop(conn);

        let reopened = load(&root_s).expect("migrated db");
        assert_eq!(reopened.have.get(&key).map(String::as_str), Some("/ws1/legacy.txt"));
        assert_eq!(reopened.have_rev.get(&key), Some(&3));
        assert!(reopened.have.dirty_keys().is_empty());
        assert!(reopened.have_rev.dirty_keys().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_writes_only_dirty_have_rows() {
        const HAVE: u32 = 500;

        let root = scratch("dirty-have");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        for i in 0..HAVE {
            let key = crate::have_key("ws1", &format!("//depot/file{i:04}.txt"));
            state.have.insert(key.clone(), format!("/ws1/file{i:04}.txt"));
            state.have_rev.insert(key, 1);
        }
        save(&root_s, &mut state).unwrap();
        assert!(state.have.dirty_keys().is_empty());
        assert!(state.have_rev.dirty_keys().is_empty());

        let key_have = crate::have_key("ws1", "//depot/file0001.txt");
        let key_rev = crate::have_key("ws1", "//depot/file0002.txt");
        state
            .have
            .get_mut(&key_have)
            .unwrap()
            .push_str(".new");
        *state.have_rev.get_mut(&key_rev).unwrap() = 5;

        let report = save_reporting(&root_s, &mut state).unwrap();
        assert_eq!(report.have, 2, "only the two touched combined rows");
        assert!(
            report.sql_changes <= 6,
            "save touched {} rows for 2 dirty have halves",
            report.sql_changes
        );
        assert!(state.have.dirty_keys().is_empty());
        assert!(state.have_rev.dirty_keys().is_empty());

        let loaded = load(&root_s).expect("have store");
        assert_eq!(loaded.have.len() as u32, HAVE);
        assert_eq!(
            loaded.have.get(&key_have).map(String::as_str),
            Some("/ws1/file0001.txt.new")
        );
        assert_eq!(loaded.have_rev.get(&key_have), Some(&1));
        assert_eq!(loaded.have_rev.get(&key_rev), Some(&5));
        assert!(loaded.have.dirty_keys().is_empty());
        assert!(loaded.have_rev.dirty_keys().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dirty_set_tracks_mutations_and_clones_clean() {
        let mut set: DirtySet<String> = DirtySet::new();
        assert!(set.insert("a".to_string()));
        assert!(set.insert("b".to_string()));
        assert!(set.dirty_keys().contains("a"));
        assert!(set.dirty_keys().contains("b"));

        let clean = set.clone();
        assert!(clean.dirty_keys().is_empty());
        assert!(clean.removed_keys().is_empty());
        assert!(clean.contains("a"));

        assert!(set.remove("b"));
        assert!(!set.dirty_keys().contains("b"));
        assert!(set.removed_keys().contains("b"));
        assert!(!set.contains("b"));

        // Re-inserting cancels the pending delete.
        set.insert("b".to_string());
        assert!(!set.removed_keys().contains("b"));
        assert!(set.dirty_keys().contains("b"));

        // Retain removes precisely without dirtying survivors.
        set.clear_tracking();
        set.insert("keep".to_string());
        set.insert("drop".to_string());
        set.clear_tracking();
        set.retain(|value| value == "keep");
        assert!(set.contains("keep"));
        assert!(!set.contains("drop"));
        assert!(set.removed_keys().contains("drop"));
        assert!(!set.dirty_keys().contains("keep"));

        set.clear_tracking();
        assert!(set.dirty_keys().is_empty());
        assert!(set.removed_keys().is_empty());
    }

    #[test]
    fn specs_maps_and_sets_roundtrip_update_and_remove() {
        let root = scratch("specs-roundtrip");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state
            .clients
            .insert("ws".to_string(), "Client:\tws\n".to_string());
        state
            .labels
            .insert("rel".to_string(), vec!["//depot/a.txt".to_string()]);
        state.label_revs.insert(
            "rel".to_string(),
            HashMap::from([("//depot/a.txt".to_string(), 3u32)]),
        );
        state.attributes.insert(
            "//depot".to_string(),
            HashMap::from([("owner".to_string(), "alice".to_string())]),
        );
        state.provisioned_users.insert("alice".to_string());
        state.undo_delete.insert("//depot/gone.txt".to_string());
        state.counters.insert("change".to_string(), "5".to_string());

        save(&root_s, &mut state).unwrap();
        assert!(state.clients.dirty_keys().is_empty());
        assert!(state.labels.dirty_keys().is_empty());
        assert!(state.provisioned_users.dirty_keys().is_empty());
        assert!(state.undo_delete.dirty_keys().is_empty());

        let loaded = load(&root_s).expect("metadata db");
        assert_eq!(
            loaded.clients.get("ws").map(String::as_str),
            Some("Client:\tws\n")
        );
        assert_eq!(
            loaded.labels.get("rel"),
            Some(&vec!["//depot/a.txt".to_string()])
        );
        assert_eq!(
            loaded.label_revs.get("rel").and_then(|m| m.get("//depot/a.txt")),
            Some(&3)
        );
        assert_eq!(
            loaded
                .attributes
                .get("//depot")
                .and_then(|m| m.get("owner"))
                .map(String::as_str),
            Some("alice")
        );
        assert!(loaded.provisioned_users.contains("alice"));
        assert!(loaded.undo_delete.contains("//depot/gone.txt"));
        assert_eq!(loaded.counters.get("change").map(String::as_str), Some("5"));
        assert!(loaded.clients.dirty_keys().is_empty());
        assert!(loaded.provisioned_users.dirty_keys().is_empty());

        // Only the dirty map key is rewritten; removals delete precise rows.
        let mut loaded = loaded;
        loaded
            .clients
            .get_mut(&"ws".to_string())
            .unwrap()
            .push_str("updated");
        loaded.labels.remove(&"rel".to_string());
        loaded.provisioned_users.remove("alice");
        let report = save_reporting(&root_s, &mut loaded).unwrap();
        assert_eq!(report.specs, 1, "one upsert for the dirty client spec");
        assert!(loaded.clients.dirty_keys().is_empty());
        assert!(loaded.labels.removed_keys().is_empty());
        assert!(loaded.provisioned_users.removed_keys().is_empty());

        let conn = Connection::open(db_path(&root_s)).unwrap();
        let client_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM specs WHERE kind = 'clients'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(client_rows, 1);
        let label_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM specs WHERE kind = 'labels'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(label_rows, 0);
        let provisioned_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM specs WHERE kind = 'provisioned_users'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(provisioned_rows, 0);
        // Nested maps keep one row whose body is the inner map object.
        let label_rev_body: String = conn
            .query_row(
                "SELECT body FROM specs WHERE kind = 'label_revs' AND id = 'rel'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(label_rev_body.contains("//depot/a.txt"));
        assert!(label_rev_body.contains("3"));

        let reopened = load(&root_s).expect("after update");
        assert!(reopened.clients["ws"].ends_with("updated"));
        assert!(!reopened.labels.contains_key("rel"));
        assert!(!reopened.provisioned_users.contains("alice"));
        assert_eq!(
            reopened
                .label_revs
                .get("rel")
                .and_then(|m| m.get("//depot/a.txt")),
            Some(&3)
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_meta_row_specs_migrate_into_generic_rows() {
        let root = scratch("legacy-specs");
        let root_s = root.to_string_lossy().into_owned();
        let mut legacy = default_state();
        legacy
            .clients
            .insert("ws".to_string(), "Client:\tws\n".to_string());
        legacy
            .users
            .insert("alice".to_string(), "alice@example.com".to_string());
        legacy
            .labels
            .insert("rel".to_string(), vec!["//depot/a.txt".to_string()]);
        legacy.label_revs.insert(
            "rel".to_string(),
            HashMap::from([("//depot/a.txt".to_string(), 2u32)]),
        );
        legacy.attributes.insert(
            "//depot".to_string(),
            HashMap::from([("owner".to_string(), "alice".to_string())]),
        );
        legacy.provisioned_users.insert("alice".to_string());
        legacy.undo_delete.insert("//depot/gone.txt".to_string());

        // Previous cutover: only the meta table exists and the spec maps still
        // live in the JSON row.
        std::fs::create_dir_all(&root).unwrap();
        let conn = Connection::open(db_path(&root_s)).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, body TEXT NOT NULL);",
        )
        .unwrap();
        let mut value = serde_json::to_value(&legacy).unwrap();
        if let Some(object) = value.as_object_mut() {
            object.remove("files");
        }
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, body) VALUES('state', ?1)",
            params![serde_json::to_string(&value).unwrap()],
        )
        .unwrap();
        drop(conn);

        let mut loaded = load(&root_s).expect("legacy db");
        assert_eq!(
            loaded.clients.get("ws").map(String::as_str),
            Some("Client:\tws\n")
        );
        assert_eq!(
            loaded.users.get("alice").map(String::as_str),
            Some("alice@example.com")
        );
        assert_eq!(
            loaded.label_revs.get("rel").and_then(|m| m.get("//depot/a.txt")),
            Some(&2)
        );
        assert!(loaded.provisioned_users.contains("alice"));
        // Legacy values are queued for the next save.
        assert!(loaded.clients.dirty_keys().contains("ws"));
        assert!(loaded.label_revs.dirty_keys().contains("rel"));
        assert!(loaded.provisioned_users.dirty_keys().contains("alice"));
        assert!(loaded.undo_delete.dirty_keys().contains("//depot/gone.txt"));

        let report = save_reporting(&root_s, &mut loaded).unwrap();
        assert!(report.specs >= 7);

        let conn = Connection::open(db_path(&root_s)).unwrap();
        for (kind, expected) in [
            ("clients", 1),
            ("users", 1),
            ("labels", 1),
            ("label_revs", 1),
            ("attributes", 1),
            ("provisioned_users", 1),
            ("undo_delete", 1),
        ] {
            let rows: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM specs WHERE kind = ?1",
                    params![kind],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(rows, expected, "kind {kind}");
        }
        let meta_body: String = conn
            .query_row("SELECT body FROM meta WHERE key = 'state'", [], |row| {
                row.get(0)
            })
            .unwrap();
        for field in [
            "clients",
            "users",
            "labels",
            "label_revs",
            "attributes",
            "provisioned_users",
            "undo_delete",
        ] {
            assert!(!meta_body.contains(&format!("\"{field}\"")), "meta keeps {field}");
        }
        drop(conn);

        let reopened = load(&root_s).expect("migrated db");
        assert_eq!(
            reopened.clients.get("ws").map(String::as_str),
            Some("Client:\tws\n")
        );
        assert!(reopened.provisioned_users.contains("alice"));
        assert!(reopened.clients.dirty_keys().is_empty());
        assert!(reopened.provisioned_users.dirty_keys().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_writes_only_dirty_spec_rows() {
        const USERS: usize = 200;

        let root = scratch("dirty-specs");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        for i in 0..USERS {
            state
                .users
                .insert(format!("user{i:03}"), format!("user{i:03}@example.com"));
        }
        save(&root_s, &mut state).unwrap();
        assert!(state.users.dirty_keys().is_empty());

        state
            .users
            .get_mut(&"user007".to_string())
            .unwrap()
            .push_str(".new");
        state.users.remove(&"user100".to_string());
        let report = save_reporting(&root_s, &mut state).unwrap();
        assert_eq!(report.specs, 1, "only the dirty user is upserted");
        assert!(
            report.sql_changes <= 5,
            "save touched {} rows for one dirty spec",
            report.sql_changes
        );
        assert!(state.users.dirty_keys().is_empty());
        assert!(state.users.removed_keys().is_empty());

        let loaded = load(&root_s).expect("spec store");
        assert_eq!(loaded.users.len(), USERS - 1);
        assert_eq!(
            loaded.users.get("user007").map(String::as_str),
            Some("user007@example.com.new")
        );
        assert!(!loaded.users.contains_key("user100"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wal_mode_survives_reopen_and_integrity_is_ok() {
        let root = scratch("wal");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"c".repeat(64), "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC"),
        );
        state.changes.insert(4, change(4, "wal change"));
        state
            .opened
            .open(opened_file("/ws/a.txt"));
        save(&root_s, &mut state).unwrap();
        drop(state);

        let reopened = load(&root_s).expect("reopen");
        assert_eq!(reopened.files.len(), 1);
        assert_eq!(reopened.changes.get(&4).unwrap().description, "wal change");
        assert_eq!(reopened.opened.get(&open_key("ws", "/ws/a.txt")).unwrap().change, 7);

        let conn = Connection::open(db_path(&root_s)).unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(integrity, "ok");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migration_from_existing_state_json_preserves_data() {
        let root = scratch("migrate");
        let root_s = root.to_string_lossy().into_owned();
        let content_id = crate::write_blob(&root_s, b"payload").unwrap();
        let mut state: State = default_state();
        state.typemap = "text".to_string();
        state
            .clients
            .insert("ws".to_string(), "Client:\tws\n".to_string());
        state.files.insert(
            "//depot/migrated.txt".to_string(),
            record(3, &content_id, "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD"),
        );
        state.changes.insert(11, change(11, "imported change"));
        state
            .opened
            .open(opened_file("/ws/migrated.txt"));
        std::fs::create_dir_all(&root).unwrap();
        crate::store::save_primary(&root, &state).unwrap();
        assert!(!exists(&root_s));

        let loaded = crate::load_state(&root_s).unwrap();
        assert!(exists(&root_s));
        assert_eq!(loaded.files.len(), 1);
        assert_eq!(
            loaded
                .files
                .get("//depot/migrated.txt")
                .unwrap()
                .revisions[0]
                .rev,
            3
        );
        assert_eq!(loaded.changes.get(&11).unwrap().description, "imported change");
        assert_eq!(
            loaded.opened.get(&open_key("ws", "/ws/migrated.txt")).unwrap().depot_file,
            "//depot/migrated.txt"
        );
        // The JSON snapshot remains as a read-only fallback/migration input.
        assert!(root.join("state.json").is_file());

        let from_db = load(&root_s).expect("migrated db");
        assert_eq!(from_db.typemap, "text");
        assert_eq!(
            from_db.clients.get("ws").map(String::as_str),
            Some("Client:\tws\n")
        );
        assert_eq!(
            from_db
                .files
                .get("//depot/migrated.txt")
                .unwrap()
                .content_id,
            content_id
        );
        assert_eq!(from_db.changes.get(&11).unwrap().description, "imported change");
        assert_eq!(
            from_db.opened.get(&open_key("ws", "/ws/migrated.txt")).unwrap().change,
            7
        );
        assert!(from_db.changes.dirty_keys().is_empty());
        assert!(from_db.opened.dirty_keys().is_empty());

        let conn = Connection::open(db_path(&root_s)).unwrap();
        let change_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM changes", [], |row| row.get(0))
            .unwrap();
        let opened_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM opened", [], |row| row.get(0))
            .unwrap();
        assert_eq!(change_rows, 1);
        assert_eq!(opened_rows, 1);
        let meta_body: String = conn
            .query_row("SELECT body FROM meta WHERE key = 'state'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(!meta_body.contains("\"files\""));
        assert!(!meta_body.contains("\"changes\""));
        assert!(!meta_body.contains("\"opened\""));
        assert!(!meta_body.contains("\"have\""));
        assert!(!meta_body.contains("\"have_rev\""));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn quotas_roundtrip_and_keep_db_permissions() {
        let root = scratch("quotas");
        let root_s = root.to_string_lossy().into_owned();

        set_quota(&root_s, "user", "alice", 1024, 2048).unwrap();
        set_quota(&root_s, "depot", "//depot", 0, 4096).unwrap();
        set_quota(&root_s, "user", "bob", 512, 0).unwrap();

        let rows = list_quotas(&root_s).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].scope, "depot");
        assert_eq!(rows[0].id, "//depot");
        assert_eq!(rows[0].max_file_size, 0);
        assert_eq!(rows[0].max_bytes, 4096);
        assert_eq!(rows[1].scope, "user");
        assert_eq!(rows[1].id, "alice");
        assert_eq!(rows[1].max_file_size, 1024);
        assert_eq!(rows[1].max_bytes, 2048);
        assert_eq!(rows[2].id, "bob");

        // Env defaults are combined with the matching rows. Reading the
        // expected default here keeps the assertion valid when the test
        // environment defines the override variables.
        let defaults = default_limits();
        let limits = effective_limits(&root_s, "bob", "//depot").unwrap();
        assert_eq!(
            limits.max_file_size,
            min_nonzero(defaults.max_file_size, 512)
        );
        assert_eq!(limits.max_user_bytes, defaults.max_user_bytes);
        assert_eq!(
            limits.max_depot_bytes,
            min_nonzero(defaults.max_depot_bytes, 4096)
        );

        assert!(remove_quota(&root_s, "user", "alice").unwrap());
        assert!(!remove_quota(&root_s, "user", "alice").unwrap());
        assert_eq!(list_quotas(&root_s).unwrap().len(), 2);
        assert!(set_quota(&root_s, "bogus", "x", 0, 0).is_err());
        assert!(remove_quota(&root_s, "bogus", "x").is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(db_path(&root_s))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // A database created before quotas existed gains the table on the next
        // open instead of failing.
        {
            let conn = Connection::open(db_path(&root_s)).unwrap();
            conn.execute_batch("DROP TABLE quotas").unwrap();
        }
        set_quota(&root_s, "user", "carol", 10, 20).unwrap();
        assert_eq!(list_quotas(&root_s).unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn metadata_flag_values_parse_off_on_and_sample_bounds() {
        assert!(!flag_value(None));
        assert!(!flag_value(Some("")));
        assert!(!flag_value(Some("0")));
        assert!(flag_value(Some("1")));
        assert!(flag_value(Some("true")));

        assert_eq!(sample_value(None, 1000), 1000);
        assert_eq!(sample_value(Some("250"), 1000), 250);
        assert_eq!(sample_value(Some("0"), 1000), 1);
        assert_eq!(sample_value(Some("not-a-number"), 1000), 1000);
    }

    #[test]
    fn store_shadow_compare_detects_head_and_missing_rows() {
        let root = scratch("store-shadow");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/proj/shadow.txt".to_string(),
            record(1, &"e".repeat(64), "EEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE"),
        );
        save(&root_s, &mut state).unwrap();
        let store = MetadataStore::open(&root_s).unwrap();

        let clean = store.compare_with_state(&state, 100).unwrap();
        assert_eq!(clean.checked, 1);
        assert_eq!(clean.mismatches, 0);
        assert_eq!(clean.missing, 0);

        store
            .conn
            .execute("DELETE FROM revisions WHERE depot = ?1", ["//depot/proj/shadow.txt"])
            .unwrap();
        let altered = store.compare_with_state(&state, 100).unwrap();
        assert_eq!(altered.checked, 1);
        assert_eq!(altered.mismatches, 1);
        assert!(!altered.different.is_empty());

        store
            .conn
            .execute("DELETE FROM files WHERE depot = ?1", ["//depot/proj/shadow.txt"])
            .unwrap();
        let missing = store.compare_with_state(&state, 100).unwrap();
        assert_eq!(missing.checked, 1);
        assert_eq!(missing.missing, 1);
    }

    #[test]
    fn store_reads_files_prefix_history_and_counts() {
        let root = scratch("store-read");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();

        let digest = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let mut multi = record(2, &"a".repeat(64), digest);
        multi.head_action = "edit".to_string();
        multi.head_change = 2;
        multi.revisions = vec![
            Revision {
                rev: 1,
                action: "add".to_string(),
                change: 1,
                content_id: "a".repeat(64),
                content_size: 7,
                content_digest: digest.to_string(),
                ..Default::default()
            },
            Revision {
                rev: 2,
                action: "edit".to_string(),
                change: 2,
                content_id: "a".repeat(64),
                content_size: 8,
                content_digest: digest.to_string(),
                ..Default::default()
            },
        ];

        state.files.insert("//depot/proj/a.txt".to_string(), multi);
        state.files.insert(
            "//depot/proj/b.txt".to_string(),
            record(1, &"b".repeat(64), "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"),
        );
        state.files.insert(
            "//depot/proj/sub/c.txt".to_string(),
            record(1, &"c".repeat(64), "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC"),
        );
        // Same textual prefix but a different path component: a `proj/` range
        // must not include it.
        state.files.insert(
            "//depot/proj2/d.txt".to_string(),
            record(1, &"d".repeat(64), "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD"),
        );

        save(&root_s, &mut state).unwrap();

        let store = MetadataStore::open(&root_s).unwrap();
        assert_eq!(store.count_files().unwrap(), 4);

        let head = store.file("//depot/proj/a.txt").unwrap().expect("a.txt");
        assert_eq!(head.head_rev, 2);
        assert_eq!(head.head_action, "edit");
        assert_eq!(head.head_change, 2);
        assert_eq!(head.revisions.len(), 2);
        assert_eq!(head.revisions[0].rev, 1);
        assert_eq!(head.revisions[0].change, 1);
        assert_eq!(head.revisions[1].rev, 2);
        assert_eq!(head.revisions[1].change, 2);
        assert_eq!(head.revisions[1].content_size, 8);

        assert!(store.file("//depot/proj/missing.txt").unwrap().is_none());
        assert!(store
            .revisions("//depot/proj/missing.txt")
            .unwrap()
            .is_empty());

        let listed = store.files_in("//depot/proj/...").unwrap();
        let paths: Vec<&str> = listed.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "//depot/proj/a.txt",
                "//depot/proj/b.txt",
                "//depot/proj/sub/c.txt"
            ]
        );
        assert_eq!(listed[0].1.revisions.len(), 2);
        assert_eq!(listed[1].1.revisions.len(), 1);

        // The explicit path-boundary prefix returns the same rows; `proj2` is
        // outside the half-open range.
        let boundary = store.files_in("//depot/proj/").unwrap();
        assert_eq!(boundary.len(), 3);
        assert!(!boundary.iter().any(|(path, _)| path.contains("proj2")));

        let history = store.revisions("//depot/proj/a.txt").unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].action, "add");
        assert_eq!(history[1].action, "edit");

        // Reopening is idempotent and installs the lookup indexes.
        drop(store);
        let store = MetadataStore::open(&root_s).unwrap();
        assert_eq!(store.count_files().unwrap(), 4);
        let conn = Connection::open(db_path(&root_s)).unwrap();
        let index_names: Vec<String> = {
            let mut stmt = conn
                .prepare(
                    "SELECT name FROM sqlite_master WHERE type = 'index' \
                     AND name IN ('revisions_depot_change', 'revisions_change') \
                     ORDER BY name",
                )
                .unwrap();
            stmt.query_map([], |row| row.get(0))
                .unwrap()
                .map(|row| row.unwrap())
                .collect()
        };
        assert_eq!(
            index_names,
            vec!["revisions_change", "revisions_depot_change"]
        );

        drop(conn);
        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn flags(lazy_revisions: bool) -> Flags {
        Flags {
            lazy_revisions,
            store: false,
            shadow: false,
            shadow_sample: 1,
            shadow_store: false,
            shadow_store_sample: 1,
            stats_secs: 0,
        }
    }

    fn revision(rev: u32, content_id: &str, digest: &str) -> Revision {
        Revision {
            rev,
            action: "add".to_string(),
            change: rev,
            content_id: content_id.to_string(),
            content_size: 7,
            content_digest: digest.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn lazy_flag_off_keeps_full_histories() {
        let root = scratch("lazy-off");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        save(&root_s, &mut state).unwrap();

        let mut loaded = load(&root_s).expect("metadata db");
        assert_eq!(loaded.files.get("//depot/a.txt").unwrap().revisions.len(), 1);
        assert_eq!(apply_lazy_revisions(&mut loaded, &flags(false)), 0);
        let rec = loaded.files.get("//depot/a.txt").unwrap();
        assert_eq!(rec.revisions.len(), 1);
        assert!(!rec.history_lazy);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lazy_revisions_are_explicitly_inert_with_the_store_load() {
        let root = scratch("lazy-store-inert");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        save(&root_s, &mut state).unwrap();

        let mut store_flags = flags(true);
        store_flags.store = true;
        assert!(
            store_flags.lazy_revisions_ignored(),
            "store mode must report the lazy flag as ignored"
        );
        assert!(LAZY_STORE_NOTICE.contains(LAZY_REVISIONS_ENV));
        assert!(LAZY_STORE_NOTICE.contains(STORE_ENV));

        // Startup defers the map, so the eager pass has nothing to trim.
        let deferred = load_with(&root_s, &store_flags).expect("deferred state");
        assert!(!deferred.files_loaded);
        assert!(deferred.files.is_empty());

        // A full eager load still keeps its histories when the store flag is
        // on: the pass is inert rather than quietly dropping them.
        let mut loaded = load(&root_s).expect("full state");
        assert_eq!(apply_lazy_revisions(&mut loaded, &store_flags), 0);
        let rec = loaded.files.get("//depot/a.txt").unwrap();
        assert_eq!(rec.revisions.len(), 1);
        assert!(!rec.history_lazy);

        // Without store mode the same flag still drops the history.
        let mut eager = load(&root_s).expect("full state");
        assert_eq!(apply_lazy_revisions(&mut eager, &flags(true)), 1);
        assert!(eager
            .files
            .get("//depot/a.txt")
            .unwrap()
            .history_lazy);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lazy_flag_on_drops_only_clean_single_revision_histories() {
        let root = scratch("lazy-on");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        let mut multi = record(2, &"b".repeat(64), "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB");
        multi.revisions.insert(
            0,
            revision(1, &"c".repeat(64), "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC"),
        );
        state.files.insert("//depot/b.txt".to_string(), multi);
        let mut mismatched = record(1, &"d".repeat(64), "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD");
        mismatched.head_action = "edit".to_string();
        state
            .files
            .insert("//depot/c.txt".to_string(), mismatched);
        state.files.insert(
            "//depot/d.txt".to_string(),
            record(1, &"e".repeat(64), "EEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE"),
        );
        save(&root_s, &mut state).unwrap();

        let mut loaded = load(&root_s).expect("metadata db");
        // Mark one otherwise-clean record dirty; a dirty head must keep its
        // history because the next save rewrites its revision rows.
        loaded
            .files
            .get_mut(&"//depot/d.txt".to_string())
            .unwrap();

        assert_eq!(apply_lazy_revisions(&mut loaded, &flags(true)), 1);
        let a = loaded.files.get("//depot/a.txt").unwrap();
        assert!(a.revisions.is_empty());
        assert!(a.history_lazy);
        assert_eq!(a.head_rev, 1);
        let b = loaded.files.get("//depot/b.txt").unwrap();
        assert_eq!(b.revisions.len(), 2);
        assert!(!b.history_lazy);
        let c = loaded.files.get("//depot/c.txt").unwrap();
        assert_eq!(c.revisions.len(), 1);
        assert!(!c.history_lazy);
        let d = loaded.files.get("//depot/d.txt").unwrap();
        assert_eq!(d.revisions.len(), 1);
        assert!(!d.history_lazy);

        // A save after dropping must leave the durable revision rows alone.
        save(&root_s, &mut loaded).unwrap();
        let conn = Connection::open(db_path(&root_s)).unwrap();
        let a_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM revisions WHERE depot = ?1",
                params!["//depot/a.txt"],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(a_rows, 1);
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lazy_hydration_returns_the_same_revision_data() {
        let root = scratch("lazy-hydrate");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        save(&root_s, &mut state).unwrap();

        let mut loaded = load(&root_s).expect("metadata db");
        assert_eq!(apply_lazy_revisions(&mut loaded, &flags(true)), 1);
        assert!(loaded.files.get("//depot/a.txt").unwrap().revisions.is_empty());

        let hydrated = hydrate_histories(
            &mut loaded,
            &root_s,
            &["//depot/a.txt".to_string()],
        );
        assert_eq!(hydrated, 1);
        let rec = loaded.files.get("//depot/a.txt").unwrap();
        assert!(!rec.history_lazy);
        assert_eq!(rec.revisions.len(), 1);
        let rev = &rec.revisions[0];
        assert_eq!(rev.rev, rec.head_rev);
        assert_eq!(rev.action, rec.head_action);
        assert_eq!(rev.change, rec.head_change);
        assert_eq!(rev.time, rec.head_time);
        assert_eq!(rev.content_id, rec.content_id);
        assert_eq!(rev.content_size, rec.content_size);
        assert_eq!(rev.content_digest, rec.content_digest);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn store_flags() -> Flags {
        let mut flags = flags(false);
        flags.store = true;
        flags
    }

    #[test]
    fn cache_eviction_evicts_oldest_and_tracks_bytes() {
        let mut cache = MetadataCache::new(2, 0);
        cache.insert(
            "a".to_string(),
            CacheValue::File(record(1, "", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")),
            10,
        );
        cache.insert(
            "b".to_string(),
            CacheValue::File(record(2, "", "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB")),
            20,
        );
        cache.insert(
            "c".to_string(),
            CacheValue::File(record(3, "", "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC")),
            30,
        );

        let snapshot = cache.snapshot();
        assert_eq!(snapshot.entries, 2);
        assert_eq!(snapshot.evictions, 1);
        // Each stored byte count includes the key. `a` was evicted first.
        assert_eq!(snapshot.bytes, 21 + 31);
        assert!(cache.get("a").is_none());
        assert!(cache.get("b").is_some());
        let after = cache.snapshot();
        assert_eq!(after.entries, 2);
        assert_eq!(after.misses, 1);
        assert_eq!(after.hits, 1);
        assert_eq!(after.evictions, 1);
    }

    #[test]
    fn cache_byte_limit_skips_oversized_entries() {
        let mut cache = MetadataCache::new(0, 25);
        cache.insert(
            "a".to_string(),
            CacheValue::File(record(1, "", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")),
            20,
        );
        cache.insert(
            "b".to_string(),
            CacheValue::File(record(2, "", "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB")),
            20,
        );
        assert_eq!(cache.snapshot().entries, 1);
        assert_eq!(cache.snapshot().evictions, 1);

        cache.insert(
            "huge".to_string(),
            CacheValue::File(record(3, "", "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC")),
            100,
        );
        // The oversized entry is skipped rather than evicting everything for
        // one record that cannot fit in the configured budget.
        assert_eq!(cache.snapshot().entries, 1);
        assert!(cache.get("huge").is_none());
    }

    #[test]
    fn cache_hit_returns_the_cached_value() {
        let mut cache = MetadataCache::new(4, 0);
        cache.insert(
            "file".to_string(),
            CacheValue::File(record(4, "", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")),
            10,
        );
        let hit = cache.get("file");
        match hit {
            Some(CacheValue::File(record)) => assert_eq!(record.head_rev, 4),
            _ => panic!("expected a cached file"),
        }
        assert!(cache.get("absent").is_none());
        let snapshot = cache.snapshot();
        assert_eq!(snapshot.hits, 1);
        assert_eq!(snapshot.misses, 1);
        assert_eq!(snapshot.entries, 1);
    }

    #[test]
    fn flag_on_load_defers_files_and_store_reads_answer() {
        let root = scratch("deferred-load");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        save(&root_s, &mut state).unwrap();

        let deferred = load_with(&root_s, &store_flags()).expect("deferred state");
        assert!(!deferred.files_loaded);
        assert!(deferred.files.is_empty(), "flag-on load retains no file map");

        let store = MetadataStore::open(&root_s).unwrap();
        let record = store.file("//depot/a.txt").unwrap().expect("store row");
        assert_eq!(record.head_rev, 1);
        assert_eq!(record.revisions.len(), 1);
        assert!(store.file("//depot/missing.txt").unwrap().is_none());

        // The historical entry point still returns the whole map.
        let full = load(&root_s).expect("full state");
        assert!(full.files_loaded);
        assert!(full.files.contains_key("//depot/a.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_invalidates_cached_records_and_revisions() {
        let root = scratch("cache-invalidate");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        save(&root_s, &mut state).unwrap();
        let store = MetadataStore::open(&root_s).unwrap();
        assert_eq!(store.file("//depot/a.txt").unwrap().unwrap().head_rev, 1);

        let mut loaded = load(&root_s).expect("full state");
        loaded.files.get_mut(&"//depot/a.txt".to_string()).unwrap().head_rev = 2;
        save(&root_s, &mut loaded).unwrap();

        let refreshed = store.file("//depot/a.txt").unwrap().unwrap();
        assert_eq!(refreshed.head_rev, 2);
        assert_eq!(store.revisions("//depot/a.txt").unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn restarted_and_checkpointed_stores_load_on_demand() {
        let root = scratch("restart");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        save(&root_s, &mut state).unwrap();

        // Cold restart on the same root keeps the flag-on shape.
        let restarted = load_with(&root_s, &store_flags()).expect("restart state");
        assert!(!restarted.files_loaded);
        assert!(restarted.files.is_empty());

        // Checkpoint into a fresh root and load that copy the same way.
        let backup = scratch("backup");
        std::fs::create_dir_all(&backup).unwrap();
        let backup_s = backup.to_string_lossy().into_owned();
        let destination = db_path(&backup_s);
        checkpoint(&root_s, &destination).unwrap();
        let restored = load_with(&backup_s, &store_flags()).expect("backup state");
        assert!(!restored.files_loaded);
        assert!(restored.files.is_empty());
        let store = MetadataStore::open(&backup_s).unwrap();
        assert_eq!(store.file("//depot/a.txt").unwrap().unwrap().head_rev, 1);
        assert_eq!(load_files(&backup_s).unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&backup);
    }

    #[test]
    fn metadata_stats_line_reports_cache_gauges_and_counters() {
        let line = metrics().snapshot();
        for key in [
            "cache_entries=",
            "cache_bytes=",
            "cache_hits=",
            "cache_misses=",
            "cache_evictions=",
        ] {
            assert!(line.contains(key), "missing {key} in {line}");
        }
    }

    #[test]
    fn server_identity_and_topology_registry_persist_without_touching_state() {
        let root = scratch("topology");
        std::fs::create_dir_all(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let first =
            ensure_server_identity(&root_s, "commit", "127.0.0.1:1666", Some("commit-node"), 0)
                .unwrap();
        assert_eq!(first.name, "commit-node");
        assert_eq!(first.epoch, 0);
        assert_eq!(first.role, "commit");
        assert_eq!(first.address, "127.0.0.1:1666");

        // A restart keeps the name and epoch, updates the current address and
        // cursor, and refuses an invalid explicit name.
        let restarted =
            ensure_server_identity(&root_s, "commit", "127.0.0.1:1777", None, 4).unwrap();
        assert_eq!(restarted.name, "commit-node");
        assert_eq!(restarted.address, "127.0.0.1:1777");
        assert_eq!(restarted.cursor, 4);
        assert!(ensure_server_identity(
            &root_s,
            "commit",
            "127.0.0.1:1777",
            Some("bad name"),
            4,
        )
        .is_err());
        update_server_identity_cursor(&root_s, 9).unwrap();
        assert_eq!(
            load_server_identity(&root_s)
                .unwrap()
                .expect("persisted identity")
                .cursor,
            9
        );

        let standby = TopologyRegistration {
            name: "standby-node".to_string(),
            address: "127.0.0.1:1667".to_string(),
            role: "standby".to_string(),
            epoch: 0,
            cursor: 2,
            last_seen: 100,
        };
        register_topology_server(&root_s, standby).unwrap();
        let refreshed = TopologyRegistration {
            name: "standby-node".to_string(),
            address: "127.0.0.1:1888".to_string(),
            role: "standby".to_string(),
            epoch: 0,
            cursor: 5,
            last_seen: 200,
        };
        register_topology_server(&root_s, refreshed.clone()).unwrap();
        let entries = load_topology_registry(&root_s).unwrap();
        assert_eq!(entries, vec![refreshed]);
        let reserved = TopologyRegistration {
            name: "bad name".to_string(),
            address: "127.0.0.1:1999".to_string(),
            role: "standby".to_string(),
            epoch: 0,
            cursor: 0,
            last_seen: 300,
        };
        assert!(register_topology_server(&root_s, reserved).is_err());

        // The registry and identity live in meta rows, not State: loading the
        // state still yields the untouched default when none was saved.
        assert!(load(&root_s).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fence_promotion_catchup_and_notice_are_durable_metadata() {
        let old_root = scratch("failover-old");
        std::fs::create_dir_all(&old_root).unwrap();
        let old_s = old_root.to_string_lossy().into_owned();
        ensure_server_identity(&old_s, "commit", "127.0.0.1:1666", Some("old-node"), 0)
            .unwrap();
        let fenced = fence_server_identity(&old_s).unwrap();
        assert!(fenced.fenced);
        assert_eq!(fenced.role, "fenced");
        assert_eq!(fenced.epoch, 1);
        let error = fence_server_identity(&old_s).unwrap_err().to_string();
        assert!(error.contains("already fenced at epoch 1"), "{error}");
        // A restart with the old role argument stays fenced with its epoch.
        let restarted =
            ensure_server_identity(&old_s, "commit", "127.0.0.1:1777", None, 0).unwrap();
        assert!(restarted.fenced);
        assert_eq!(restarted.role, "fenced");
        assert_eq!(restarted.epoch, 1);

        let new_root = scratch("failover-new");
        std::fs::create_dir_all(&new_root).unwrap();
        let new_s = new_root.to_string_lossy().into_owned();
        ensure_server_identity(&new_s, "standby", "127.0.0.1:1667", Some("new-node"), 0)
            .unwrap();
        let catchup = FailoverCatchup {
            source_name: "old-node".to_string(),
            source_address: "127.0.0.1:1666".to_string(),
            fence_epoch: 1,
            snapshot_timestamp: 123,
            snapshot_digest: "a".repeat(64),
            verified_at: 124,
        };
        record_failover_catchup(&new_s, &catchup).unwrap();
        assert_eq!(load_failover_catchup(&new_s).unwrap(), Some(catchup.clone()));
        let transfer = FailoverTransfer {
            epoch: 2,
            source_epoch: 1,
            source_name: "old-node".to_string(),
            source_address: "127.0.0.1:1666".to_string(),
            snapshot_digest: catchup.snapshot_digest.clone(),
            transferred_opens: vec!["/ws/a.txt -> //depot/a.txt (add)".to_string()],
            transferred_locks: vec!["//depot/a.txt (/ws/a.txt)".to_string()],
            refused: Vec::new(),
            promoted_at: 125,
        };
        let source = TopologyRegistration {
            name: "old-node".to_string(),
            address: "127.0.0.1:1666".to_string(),
            role: "fenced".to_string(),
            epoch: 1,
            cursor: 0,
            last_seen: 125,
        };
        let promoted =
            promote_server_identity(&new_s, 2, &transfer, Some(&source)).unwrap();
        assert_eq!(promoted.role, "commit");
        assert_eq!(promoted.epoch, 2);
        assert!(promoted.promoted);
        assert_eq!(promoted.promoted_epoch, 2);
        assert_eq!(load_failover_transfer(&new_s).unwrap(), Some(transfer.clone()));
        let error = promote_server_identity(&new_s, 2, &transfer, Some(&source))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("second promotion without an epoch change is refused"),
            "{error}"
        );
        // Restart with the original standby environment keeps the promotion.
        let restarted =
            ensure_server_identity(&new_s, "standby", "127.0.0.1:1778", None, 0).unwrap();
        assert_eq!(restarted.role, "commit");
        assert_eq!(restarted.epoch, 2);
        assert!(restarted.promoted);
        let registry = load_topology_registry(&new_s).unwrap();
        assert_eq!(registry.len(), 1);
        assert_eq!(registry[0].name, "old-node");
        assert_eq!(registry[0].role, "fenced");
        assert_eq!(registry[0].epoch, 1);

        // A signed-notice apply records the reconnect target and updates the
        // old master's registry row to the new commit role and epoch.
        let notified = notify_fenced_server(&old_s, "new-node", "127.0.0.1:1667", 2, 130).unwrap();
        assert_eq!(notified.reconnect_to, "127.0.0.1:1667");
        assert_eq!(notified.reconnect_epoch, 2);
        let old_registry = load_topology_registry(&old_s).unwrap();
        assert_eq!(old_registry.len(), 1);
        assert_eq!(old_registry[0].name, "new-node");
        assert_eq!(old_registry[0].role, "commit");
        assert_eq!(old_registry[0].epoch, 2);
        assert_eq!(old_registry[0].address, "127.0.0.1:1667");
        // Reverse resync demotes the fenced old master to a durable standby
        // at the promoted epoch and refresh its registry row for the target.
        let rejoined =
            rejoin_server_as_standby(&old_s, "new-node", "127.0.0.1:1667", 2, 7, 140).unwrap();
        assert_eq!(rejoined.role, "standby");
        assert_eq!(rejoined.epoch, 2);
        assert!(!rejoined.fenced);
        assert!(rejoined.rejoined);
        assert_eq!(rejoined.standby_target, "127.0.0.1:1667");
        assert_eq!(rejoined.cursor, 7);
        let restarted_old =
            ensure_server_identity(&old_s, "commit", "127.0.0.1:1777", None, 0).unwrap();
        assert_eq!(restarted_old.role, "standby");
        assert_eq!(restarted_old.epoch, 2);
        assert!(restarted_old.rejoined);
        assert_eq!(restarted_old.standby_target, "127.0.0.1:1667");
        let error = rejoin_server_as_standby(&old_s, "new-node", "127.0.0.1:1667", 2, 7, 141)
            .unwrap_err()
            .to_string();
        assert!(error.contains("only for a fenced old master"), "{error}");

        let _ = std::fs::remove_dir_all(&old_root);
        let _ = std::fs::remove_dir_all(&new_root);
    }

    #[test]
    fn lazy_store_miss_leaves_the_record_safe() {
        let root = scratch("lazy-miss");
        let root_s = root.to_string_lossy().into_owned();
        let mut state = default_state();
        state.files.insert(
            "//depot/a.txt".to_string(),
            record(1, &"a".repeat(64), "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        );
        save(&root_s, &mut state).unwrap();
        let mut loaded = load(&root_s).expect("metadata db");
        assert_eq!(apply_lazy_revisions(&mut loaded, &flags(true)), 1);

        {
            let conn = Connection::open(db_path(&root_s)).unwrap();
            conn.execute(
                "DELETE FROM revisions WHERE depot = ?1",
                params!["//depot/a.txt"],
            )
            .unwrap();
        }
        let hydrated = hydrate_histories(
            &mut loaded,
            &root_s,
            &["//depot/a.txt".to_string()],
        );
        assert_eq!(hydrated, 0);
        let rec = loaded.files.get("//depot/a.txt").unwrap();
        assert!(rec.revisions.is_empty());
        assert!(rec.history_lazy);
        assert_eq!(rec.head_rev, 1);
        assert_eq!(rec.head_action, "add");
        assert_eq!(rec.content_id, "a".repeat(64));
        let _ = std::fs::remove_dir_all(&root);
    }
}

