# Decision records

Short, dated records for security and architecture choices that the code and
runbooks depend on. Each record states the options that were rejected, the
chosen scope, the operational rules that stay in force, and what remains
unimplemented.

- [0001 — Certificate revocation stays on the local CRL](0001-crl-ocsp.md) —
  no CRL distribution-point fetch, no OCSP; local file plus short-lived
  certificates.
- [0002 — No update check and no analytics by default](0002-update-analytics.md)
  — no hosted update or usage endpoint, no beacon or identifier; the GUI keeps a
  local placeholder and disabled controls until an explicit opt-in exists.
- [0003 — Local search by default; hosted search and review scheduled (#677)](0003-search-review-boundary.md)
  — Find File, `fcc grep` and the History filter are the supported search
  surfaces; hosted search and review stay disabled with no endpoint or upload.
- [0004 — Private repository, per-release corresponding source](0004-source-distribution.md)
  — the repository stays private; every release attaches the source archive
  from the released commit, and the pair is retained or withdrawn together.
- [0005 — The website stays local; publish from a separate site repository later](0005-website-publication.md)
  — no site or Pages workflow on `master`; dark-forge is the future design,
  Dossier is parked, and publication waits for a separate public site
  repository and the copy-audit gate.
- [0006 — Canonical licence-text fallback for crates without files](0006-licence-text-fallback.md)
  — canonical SPDX texts under `third-party/licence-texts/` cover declared
  licences with no shipped file; no holder is fabricated and an unmapped
  identifier blocks the notice generator.
- [0007 — macOS is unsupported](0007-macos-support.md) — Linux x86_64 remains
  the supported deployment target and the only platform with the desktop GUI
  artifact; the Windows server+CLI+installer archive
  `forcecraft-windows-x86_64.zip` is published alongside the Linux tarball and
  validated from its unpacked files in CI (no Windows GUI or desktop
  association); no macOS artifact or claim, and future support requires a
  build host, signing and notarization, packaging, service integration, CI and
  documented GUI backend assumptions.
- [0008 — DVCS transfer accepted as scope (#675)](0008-dvcs-transfer-boundary.md) —
  repository specs and read-only graph queries are the boundary; init, clone
  and fetch stay refusals, remote/remotes/zip/unzip are non-goals for the
  0.2.x line, and any future transport must reuse the session with
  repository-scoped permissions, atomic refs and package validation.
- [0009 — Character-set conversion accepted as scope (#676)](0009-charset-boundary.md)
  — the fixed-UTF-8 interval: the core negotiated one encoding marker, `-C`,
  `-Q` and configured charset names accepted UTF-8 spellings only, every other
  value was refused before connecting, and non-UTF-8 text was reported as an
  error rather than replaced.
- [0010 — Client identity, retry and language boundaries](0010-client-option-boundaries.md)
  — `-H` and `P4HOST` set the reported host, `-r` retries only pre-command
  connection timeouts (0-10) with no replay, messages stay English-only with
  explicit refusals, and `--script` is refused because no engine exists.
- [0011 — A server-stored Message of the Day](0011-motd-command.md) — a
  ForceCraft-specific `motd` command stores one bounded plain-text notice,
  readable by any authenticated session and writable only by a super user; the
  desktop reads it once per session as a dismissible, non-blocking notice.
- [0012 — TLS 1.3 stays out of scope for this batch](0012-tls13-scope.md) —
  direct listeners negotiate TLS 1.2; TLS 1.3-only peers use an external
  terminator, and credential handling stays pass-through.
- [0013 — Replication failover is operator-driven, not automatic](0013-replication-failover-scope.md) — fenced promotion with a write freeze, lock transfer under a new epoch and reverse resync; automatic election and synchronous replication stay out of scope (#674, #687-#689).
- [0014 — Bounded per-connection character sets (#676)](0014-charset-scope.md)
  — UTF-8 (marker 1) and ISO-8859-1 (marker 2) convert text bodies in the
  server at the connection boundary; binary files are never converted, stored
  text stays UTF-8, unmappable characters fail explicitly and every other name
  is refused before connecting.
- [0015 — A `*` wildcard stays in one folder (#46)](0015-listing-wildcards.md)
  — depot file patterns are segment-aware like protections and the reference;
  `...` stays recursive and no one-level option is added.
- [0016 — Trusted workspace root for writes from a subfolder (#55)](0016-workspace-root-trust.md)
  — a client may trust only the nearest `P4CONFIG` below home that sets
  `P4CLIENT`; the server-reported root is not trusted and workspaces without
  it keep the current-folder limit.
- [0017 — Depot-name escaping for `@`, `#`, `%` and `*` (#146)](0017-depot-name-escaping.md)
  — new depot names escape those four characters as `%40`, `%23`, `%25` and
  `%2A`, workspace paths decode them, and raw legacy names stay reachable.
