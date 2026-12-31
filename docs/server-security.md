# Server security model

Status: current controls and explicit limitations

ForceCraft assumes **remote clients are untrusted**, **administrators are
trusted**, and the server root is not a shared client filesystem. This document
lists the controls that enforce that model and the places where behaviour
intentionally degrades for remote clients.

## Authentication and authorization

- `security` follows the reference levels. `security=0` is explicitly
  unauthenticated and logs a startup warning; any client can claim a user name.
  Set `security>=2` or place the server behind a trusted network.
- The reference leaves a fresh protections table empty. At `security=0` an
  empty table allows ordinary read/write access (reference semantics) but does
  **not** make every user super. The first registered account becomes a hidden
  bootstrap super user; `FORCECRAFT_SUPERUSER` chooses that account explicitly.
  The table itself stays empty, so `p4 protect -o` matches the reference. At
  `security>=1` an empty table denies until an administrator installs one. The
  server binds to `127.0.0.1` by default and warns when a non-loopback bind has
  no explicit super user.
- Super/admin gates use `require_super`/`require_admin`. Commands that change
  protections, users, groups, depots, triggers, typemaps, quotas, checkpoints,
  journals and other server configuration are gated.
- Passwords are stored as one-way hashes; tickets are validated against a
  connection challenge, not against a client-supplied replay value.
- Server-side TOTP MFA is opt-in per account (`fcc mfa enroll` / `confirm`).
  When active it gates password and ticket issuance, keeps a replay floor,
  supports single-use recovery codes, and follows the login backoff. A client
  that does not negotiate the `mfa=1` capability is refused with an explicit
  message instead of being logged in without the second factor. See
  [`server-mfa.md`](server-mfa.md).
- LDAP simple bind is an explicit opt-in (`FORCECRAFT_LDAP_URL` and related
  variables, documented in [`server-ldap.md`](server-ldap.md)). When enabled it
  replaces the local password check: a denied, empty, expired, malformed or
  unreachable bind fails closed with no fallback. `ldaps://` requires a private
  CA file; `ldap://` is limited to loopback unless the operator explicitly
  accepts a cleartext network path. The configured group attribute is mapped to
  ForceCraft group membership additively; directory-side removal and nested
  groups are not synchronized.
- Protections, ownership checks and `+l` exclusive locks are enforced in the
  handlers that open, edit, delete, move, integrate and submit.
- Initial-password bootstrap is off by default. For a local-only server set
  `FORCECRAFT_ALLOW_INITIAL_PASSWORD_BOOTSTRAP=1` (or
  `FORCECRAFT_ALLOW_LOCAL_WORKSPACE_IO=1`) while the peer is loopback. A
  forwarded remote client looks loopback, so never enable it behind a broker or
  reverse proxy. `FORCECRAFT_ALLOW_REMOTE_INITIAL_PASSWORD=1` is the explicit
  remote override. Otherwise set passwords locally before exposing the port.
- Client names are not identities. A workspace whose `Owner` differs from the
  authenticated user is refused for non-super connections, client deletion
  checks the target owner, and `clients`/`opened -a` only list other workspaces
  for super users. Revert/reopen/lock/unlock also require the open to belong to
  the session client, and merge/reconcile validate paths through the client
  view before storing an open or resolve record.
- The visible bootstrap super only applies while the protections table is empty;
  installing a table revokes it.

## Workspace file I/O (local clients only)

Workspace paths belong to the client. The server never reads or writes them for
a remote connection. This closes two classes of abuse:

1. **File oracle:** a remote client could otherwise create an open whose
   `local_file` is `/etc/shadow` and ask `fstat -T fileSize,digest` for its size
   and MD5.
2. **Arbitrary write:** a remote client could otherwise place a resolve record
   whose `local_file` points anywhere writable by the server and accept the
   source revision to overwrite it.

The gate is:

```text
peer is loopback AND FORCECRAFT_ALLOW_LOCAL_WORKSPACE_IO=1
```

`FORCECRAFT_ALLOW_REMOTE_WORKSPACE_IO=1` is a separate explicit override for a
trusted shared filesystem. **Do not set either variable behind a broker, reverse
proxy or TLS terminator on the same host:** every remote client then appears as
a loopback peer. The server cannot distinguish a local GUI from a forwarded
remote client, so workspace I/O is off by default.

For remote clients without the override:

- `fstat -T fileSize,digest` does not read the workspace; pending-add size and
  digest are omitted rather than computed from a server-side path.
- `integrate`/`merge` cannot prove the workspace is clean, so a resolve record
  is always created instead of risking a clobber.
- `revert -a` keeps files open when it cannot compare workspace content, rather
  than reverting unseen edits.
- `-at` (accept source/theirs) streams the source revision to a client that
  advertises `resolveCallback=1` (fcc/GUI), which writes it inside its own
  workspace; the server never touches the path. `-ay` records the decision only.
- `-am`, `-as` and `-af` merge text for a client that advertises
  `resolveMerge=1`. The server asks for the workspace copy with
  `client-SendFile`, merges it in memory within the text size limit, and streams
  the result with the digest of that copy. The client writes it only when the
  file still has that digest, and the record is settled only after the client
  confirms. `-af` from a client that can neither merge nor be asked is refused.
- Without `resolveMerge`, and for binary files, safe resolve (`-as`) works when the incoming revision equals the
  recorded base: the decision is provable from depot metadata alone, so the
  workspace is kept and nothing is streamed. Otherwise the server asks a
  `resolveSafeCallback=1` client to hash its own copy of the file against the
  base digest. `same` streams the source through the normal callback; any other
  answer (or no capability) leaves the record unresolved and reports why. The
  server still never opens a remote workspace path, and the client applies its
  own canonical confinement before writing.

For trusted shared-filesystem deployments (client and server on the same host,
or a shared root), set `FORCECRAFT_ALLOW_REMOTE_WORKSPACE_IO=1` to restore the
full server-side workspace behaviour.

## Paths and storage

- Depot/archive paths are split into components; empty, `.`, `..`, backslash,
  colon and NUL components are rejected before a filesystem write.
- CAS blob ids must be exactly 64 hex characters; arbitrary ids are not turned
  into paths.
- SQLite statements use bound parameters; no user value is interpolated into
  SQL text.
- Metadata database, WAL and spool files are created mode `0600`; the state root
  is mode `0700`. TLS private keys are not chmodded by the server, but startup
  warns if group/other bits are set.
- Upload spools use a stable name derived from user, client and depot, with a
  whole-file digest/size sidecar. A changed local file restarts the spool
  instead of appending to a stale prefix.
- Quotas are checked before the submit ACK and again under the write lock before
  mutation; the alternate revision paths that are not checked are listed in
  `server-quotas.md`.

## Connection and request limits

- `FORCECRAFT_MAX_CONNECTIONS` (default 4096) caps concurrent connections and
  `FORCECRAFT_MAX_CONNECTIONS_PER_IP` (default 256, 0 disables) caps one source
  address in the server, proxy and broker. The accept loop rejects excess
  sockets and logs the limit.
- The server logs an admission summary every 60 seconds: accepted,
  `rejected_global`, `rejected_per_ip`, `tls_failures`, `auth_failures`,
  `idle_timeouts`, `disconnects` and `active`. Set
  `FORCECRAFT_ADMISSION_STATS_SECS` to another interval, or `0` to disable the
  line. Rejections keep their immediate per-connection log message.
- A single wire frame is capped at 16 MiB. Text output is emitted in 64 KiB
  UTF-8-safe `client-OutputText` frames; binary transfers are already chunked.
- After the handshake the read timeout is 1800 seconds, so an idle client cannot
  pin a worker forever.
- SIGTERM and SIGINT stop the accept loop. Each worker finishes the request it
  already read before closing, so a committed mutation is saved and its
  `release` frame is written in full. The grace window is
  `FORCECRAFT_SHUTDOWN_DRAIN_SECS` (default 10 seconds; `0` exits immediately).
  Idle connections close at their next loop turn, and the deadline bounds how
  long a peer can delay exit.
- Text-oriented commands (diff, annotate, grep, text print) refuse to
  materialize a body above `FORCECRAFT_MAX_TEXT_MATERIALIZE_BYTES` (default
  256 MiB, 0 removes the ceiling) and report the limit instead of OOMing.
  `fcc`/GUI downloads stream to a private temp file and rename on close, so a
  multi-GiB sync does not grow client memory.

## Client workspace paths

The `fcc`/GUI client refuses server-supplied paths outside the declared
workspace root. The check canonicalizes the nearest existing ancestor, rejects
`..`, and applies to downloads, writes, deletes, chmod, hashes and uploads. A
compromised or plaintext server cannot use the client to read or overwrite
arbitrary local files.

## Client view matching

Workspace `View:` rows are applied by depth, not by file order. An include row
maps a depot pattern to a client/local pattern; an exclude row starts with `-`
and removes the matching depot subtree. For a depot path, the most specific
(largest number of fixed path components) matching include row supplies the
mapping. If any exclude row matches at least as deep as that include, the path
is outside the view. Therefore a deeper include can re-open a subtree under an
excluded parent, while an exclude wins a tie at the same depth. A workspace
with no exclude rows keeps the historical first-match order for overlapping
include rows.

Sync, `files`/`user-files` listing and client-path conversion use this matcher,
so an excluded path is neither returned nor materialized. If the view has no
rows at all, the server keeps the implicit `//depot/...` mapping to the client
root.

## Metadata authority and fallback

An existing `metadata.db` is authoritative. If it fails the integrity check or
cannot be loaded, the server refuses to start; it does not silently migrate a
stale `state.json` over newer rows. `FORCECRAFT_METADATA_ALLOW_JSON_FALLBACK=1`
is an explicit recovery override. A `state.json` checksum sidecar must match
when present; a mismatch is rejected, never rewritten.

## Protection matching

Protection paths use segment-aware matching: `*` matches within one path
component, `...` matches zero or more components, and a trailing `...` remains
recursive. A grant such as `//depot/public/*` therefore does not cover
`//depot/public/secret/file`.

## Spools, quotas and submit durability

- Resumable upload keys are serialized with an in-process lock; a concurrent
  writer for the same user/client/depot is rejected instead of interleaving or
  publishing a part another writer still holds.
- Quota enforcement is described in `server-quotas.md`; fail-closed behavior is
  used for configured limits.
- Every mutating command attempts a synchronous save before its `release`
  frame; if a handler still holds the state lock, the coalescing writer takes
  over. A submit or shelve is acknowledged only after the committed state is
  written. If persistence fails, the client receives an error and the server
  fails stop rather than allowing a later save to commit a change the client
  was told failed.
- `FORCECRAFT_STRICT_WAL=1` is an explicit opt-in for deployments that prefer
  per-command durability over group-commit throughput. The default is off and
  keeps the coalescing writer described above. In strict mode each mutating
  command commits its state on the connection thread before the `release`
  frame, without the group-commit window and without a deferred background
  retry. Strict mode forces SQLite `synchronous=FULL` even if
  `FORCECRAFT_SYNC` asks for `normal` or `off`. A failed or blocked commit
  sends `The command could not be persisted` with strict-mode wording and
  ends the connection, so there is no silent fallback to batched mode; the
  command is not reported as committed. Successful strict commits increment
  the process-local `strict_commits` counter on the periodic admission line.
- Checkpoint databases, backup bundles and manifest files are mode `0600`; the
  root is `0700`.

## Remaining resource and abuse controls

- `FORCECRAFT_MAX_SPOOL_BYTES` optionally caps total in-progress upload bytes;
  persisted parts remain charged until commit/abort or the hourly 24-hour stale
  sweeper, and a resumed part is not double-counted. Exceeding the budget aborts
  the submit/shelve with a clear retry message. Zero keeps the historical
  unlimited behaviour.
- Login failures are counted per user+host; after five failures the server
  applies an exponential delay (1–64 s) before another attempt. The failure map
  is capped and pruned; account existence is not disclosed beyond the existing
  reference messages. The periodic admission line reports aggregate backoff
  activations, the number of open windows, the longest remaining delay and
  successful-login resets, without user names or host addresses.
- Git graph output is bounded (`log -n 1000`, `rev-list --max-count=10000`) and
  a `cat-file` blob larger than the text materialization ceiling is refused
  before reading it.
- Backups independently verify every blob id referenced by the copied SQLite
  snapshot (files, revisions, shelves and undo blobs), not just the
  server-generated manifest.

## Review-2 hardening details

- A loopback peer is not proof of a local client when a broker, proxy or TLS
  terminator runs on the same host. Workspace I/O and initial-password
  bootstrap are therefore explicit opt-ins (`FORCECRAFT_ALLOW_LOCAL_WORKSPACE_IO`,
  `FORCECRAFT_ALLOW_INITIAL_PASSWORD_BOOTSTRAP`) and the server does not infer
  trust from `peer.ip().is_loopback()` alone.
- `opened`/`have` operations are scoped to the session client: `-C` filtering,
  revert/reopen ownership, and default `diff` selection no longer expose another
  workspace. Open files are stored by workspace and local path, so workspaces
  that use the same folder path on different machines keep their own.
- The client confines reconcile, diff, check-file and release paths to the
  declared workspace root, rejects dangling final symlinks, and caps diff /
  reconcile reads.
- Connection slots use an RAII guard; TLS setup failures, spawn failures and
  panics cannot permanently exhaust the connection cap.
- A database with schema but no state row is treated as a fresh first-save
  window. A `state.json` that exists but does not verify refuses to start rather
  than silently creating an empty server.
- Protection globs anchor literal suffixes; the hidden bootstrap super is
  cleared when a real protections table is installed.
- Outbound frames obey the same 16 MiB cap; diffs are streamed in 64 KiB
  `client-WriteDiff` frames, `cat-file` is capped to the frame budget, and
  populate plans metadata-only records.
- A blob-manifest write failure after a committed database save is logged, not
  reported as a failed submit.

## Mutual TLS and audit logging

- `FORCECRAFT_TLS_CLIENT_CA=<ca.pem>` requires a client certificate signed by
  that CA. `FORCECRAFT_TLS_CLIENT_CERT_MAP=<file>` maps SHA-256 DER fingerprints
  (with or without colons) to users; a mapped certificate binds the connection
  to that user and satisfies the ticket challenge. An unmapped certificate falls
  back to tickets. Clients send a certificate with
  `FORCECRAFT_TLS_CLIENT_CERT` and `FORCECRAFT_TLS_CLIENT_KEY`.
- The broker accepts the same inbound policy through `--ssl-client-ca` /
  `FORCECRAFT_TLS_CLIENT_CA` and `--ssl-client-cert-map` /
  `FORCECRAFT_TLS_CLIENT_CERT_MAP` (or the `ssl-client-ca` and
  `ssl-client-cert-map` configuration settings). A configured CA makes the TLS
  handshake mandatory and fail closed; a mapped certificate binds every command
  to its user and cannot claim another account. An unmapped certificate keeps
  the normal relayed ticket path. The broker still relays target challenges, so
  target and broker identities must agree.
- Direct ForceCraft TLS listeners negotiate TLS 1.2 in this release line; there
  is no version-selection flag and a TLS 1.3-only peer fails the handshake.
  Clients that require TLS 1.3 use an external terminator and a protected
  loopback hop. Protocol negotiation does not alter credential handling: the
  proxy and broker relay client challenges to the client that sent them, and
  the broker's configured service ticket is used only for broker-originated
  access probes. See [`decisions/0012-tls13-scope.md`](decisions/0012-tls13-scope.md).
- The broker's `service-user` and `ticket-file` settings are validated at
  configuration load, including empty-value refusals. A `checkauth = true`
  handler runs a bounded access probe before the command is forwarded; a
  missing or invalid ticket, a stalled probe and an invalid handler response
  reject the command without leaking a ticket hash. Handler programs and probes
  share a configurable `handler-timeout` (1-60 seconds, default 10).
- `FORCECRAFT_TLS_CLIENT_CRL=<crl.pem>` adds a local CRL check after the client
  CA chain is accepted. The CRL issuer must match the leaf issuer and its
  `thisUpdate`/`nextUpdate` window must cover the handshake time; a listed serial
  is rejected. Absent, malformed, wrong-issuer or stale material fails closed.
  `FORCECRAFT_TLS_CLIENT_CRL_OPTIONAL=1` is the explicit offline override: it
  logs a warning and allows an unlisted peer when the CRL cannot be used, but it
  never accepts a serial named by a usable list. The file is re-read when its
  mtime/size changes (rate limited), and a malformed replacement keeps the last
  good list.
- Revocation is deliberately local-file only. `CRLDistributionPoints` in a
  certificate is not read or followed, and there is no OCSP request, cached
  response or stapling path. This is a recorded scope decision, not a missing
  configuration switch: see
  [`decisions/0001-crl-ocsp.md`](decisions/0001-crl-ocsp.md). A network fetch
  would first need CRL signature verification and must never block a handshake.
- The proxy and broker accept the same policy for upstream peers through
  `--ssl-crl`/`FORCECRAFT_SSL_CRL`; `--ssl-crl-optional` or
  `FORCECRAFT_SSL_CRL_OPTIONAL=1` is the matching explicit override.
- `FORCECRAFT_AUDIT_LOG=<path>` appends one JSON line per mutating-classified
  request (time, user, client, func, peer IP, positional args truncated to
  4 KiB, and `result` = `state-changed` or `no-state-change`). The file is
  created `0600`; field values such as passwords are never logged. `result`
  describes whether tracked state changed, not whether authorization passed.
  Pre-dispatch refusals and failed logins are not audited.
- `FORCECRAFT_AUDIT_CHAIN=1` adds `seq`, `prev` and `hash` to each local record
  and maintains a `<log>.head` anchor, so edits, reorders, gaps and a shortened
  tail are detectable with `forcecraft-audit-verify <log>`. It needs a local
  audit file; the record schema and shipping stay unchanged when it is off.
  The digest is unkeyed SHA-256: it is tamper-evident, not a signature, and an
  attacker who can rewrite both the log and the anchor is outside what the
  chain alone can prove. The format and verification rules are in
  [`observability.md`](observability.md#optional-tamper-evident-chain).
- `FORCECRAFT_AUDIT_SHIP=udp://host:port`, `tcp://host:port` or
  `tls://host:port` forwards each audit line to an external collector through a
  bounded non-blocking queue (`FORCECRAFT_AUDIT_SHIP_QUEUE`, default 8192). It
  works with or without the local file. Delivery is best effort: a full queue
  or process exit can drop lines. Tamper protection and retention belong to
  the collector.
- A `tls://` collector is an explicit opt-in and needs exactly one trust
  setting: `FORCECRAFT_AUDIT_SHIP_CA=<ca.pem>` validates the chain and collector
  name, or `FORCECRAFT_AUDIT_SHIP_PIN=<sha256>` pins the leaf fingerprint. A
  missing, malformed or ambiguous CA/pin disables shipping instead of sending
  plaintext. Handshake and verification failures drop the line, increment the
  `errors`/`dropped` counters and retry a bounded number of times; there is no
  silent fallback to `tcp://`. TLS settings without a `tls://` collector are
  rejected. UDP and plaintext TCP roots that set no TLS variable keep their
  previous behaviour.

## TLS certificate rotation

Routine turnover with short-lived leaves, trust overlap and fingerprint-map
refresh is covered in [`short-lived-certs.md`](short-lived-certs.md). This
section records what the process actually reloads.

- The certificate chain and private key are read once in `run_server` through
  `load_tls_config`/`load_tls_material`; there is no signal handler, file
  watcher or SIGHUP reload for this material. Restarting the process is the
  supported rotation action, and a restart is required before new connections
  see a rotated certificate.
- A connection captures the `rustls::ServerConfig` that existed at its
  handshake. Existing connections keep the old certificate until they close;
  rotation neither upgrades nor terminates them.
- Clients that pin a certificate fingerprint (trust-on-first-use) must accept
  the new fingerprint after rotation. Clients that validate against a CA need
  the new chain to still validate for the configured name.
- The client-certificate fingerprint map (`FORCECRAFT_TLS_CLIENT_CERT_MAP`) is
  different: it is re-read on new connections when the file changes (rate
  limited) and keeps the previous map if a reload fails. That does not reload
  the server certificate or key.
- Startup errors for a missing or malformed certificate/key name the file and
  what failed, and do not echo PEM bodies or private-key bytes.

Operator procedure:

```sh
# 1. Install the new chain/key (owner-only key), for the paths the server uses.
install -m 644 new-chain.pem "$ROOT/ssl-cert.pem"
install -m 600 new-key.pem   "$ROOT/ssl-key.pem"
# 2. Restart the service so the new material is loaded.
sudo systemctl restart forcecraft
# 3. Re-trust clients whose pinned fingerprint changed, then reconnect.
```

## Triggers and monitors

Trigger commands are administrator-authored and run through `sh -c` with the
server account's privileges. `%user%`, `%client%` and `%depotFile%` are
single-quoted, but the command itself is code: only administrators should be
able to edit the trigger table. Treat trigger configuration as equivalent to
shell access on the server host.

## Replication

Replicas run with `FORCECRAFT_REPLICA=1`, serve reads only, and reject every
write or lock decision before its handler. See `server-replication.md`. There
is no journal transport, so a replica must be populated from a verified backup
or shared snapshot; it never decides locks locally. Forwarded write/lock frames
carry a signed per-replica counter that the commit server persists, so a
captured frame cannot be replayed after it has been accepted once.

## Known limitations

- TLS client certificates are optional and depend on
  `FORCECRAFT_TLS_CLIENT_CA`; without that CA the server uses tickets/security
  levels for user authentication. Revocation is local-CRL only. There is no OCSP
  request, no CRL distribution-point fetch and no certificate-transparency check;
  the local-file decision and its fail-closed rules are in
  [`decisions/0001-crl-ocsp.md`](decisions/0001-crl-ocsp.md).
- LDAP group membership is additive and has no directory-side revocation or
  nested-group expansion; group-object searches and SASL are out of scope. See
  [`server-ldap.md`](server-ldap.md).
- TOTP MFA is local to ForceCraft and opt-in per account. Directory MFA
  attributes are not read, there is no server-wide MFA policy, and a ticket
  remains a bearer credential for its lifetime. See
  [`server-mfa.md`](server-mfa.md).
- Trust-on-first-use pins a certificate, but the first connection is trust on
  first use by definition. Distribute the expected fingerprint out of band.
- The client defaults to fingerprint pinning. CA-chain validation is an
  explicit opt-in (`--ca-file` / `FORCECRAFT_CA_FILE`) that delegates the
  chain and SAN check to rustls' normal server verifier. It is separate from
  pinning and never falls back to a stored pin when the chain is invalid. It
  does not fetch CRLs, OCSP responses or certificate-transparency data.
- Remote clients lose server-side fstat convenience (see above) because the
  server does not inspect their workspace. Remote accept-source and safe
  resolve are available only through the client callback; safe resolve also
  depends on the client's own base-revision hash. A client that does not
  advertise the capability keeps the fail-closed refusal.
- The server is single-node. It is not a hardened multi-tenant sandbox; run it
  under a dedicated account and restrict filesystem access to its root.
