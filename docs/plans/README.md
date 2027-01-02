# Long-running work plans

Status as of 2026-12-07: the metadata plan is `[FIXED]` through M8, and the
streams plan is `[FIXED]` through S8.

- [`metadata-scale-plan.md`](metadata-scale-plan.md) — `[FIXED]` metadata and
  listing scale architecture: M0–M8 delivered (SQLite/WAL store, CAS blobs,
  streaming listings, bounded cache, 1M/10M acceptance and the parity rerun in
  default and store+lazy modes, EV-010 760–761).
- [`parallel-work-methodology.md`](parallel-work-methodology.md) — `[FIXED]`
  multi-agent orchestration: one issue/branch/worktree/owner, hotspot queue,
  GitHub Issues as the handoff bus, gates and takeover.
- [`streams-from-start.md`](streams-from-start.md) — `[FIXED]` fresh-server
  stream depot/mainline/child creation, generated workspace views, populate,
  GUI and acceptance (S1–S8; evidence EV-010 641–650; runbook
  [`../streams-runbook.md`](../streams-runbook.md)).

## Compatibility gap inventory — shipped-artifact pass (2026-12-10)

Two read-only inspections of the shipped server and desktop-client artifacts
produced the inventory below. An “observed” fact is a literal, symbol, header or
embedded setting present in the artifact; it does not prove handler-level
behaviour, runtime ordering or reachability. ForceCraft status is taken from the
current source, tests and status documents. Work items are grouped by severity
and area; every item must be verified against a running instance before it is
marked complete.

### Severe gaps and divergences (P0)

| Area | Observed surface | Current status | Work item |
|---|---|---|---|
| Replication and topology | Journal-copy, standby, replica journal transfer and topology registration literals across the four server artifacts | Bounded metadata/lock relay, CAS pull/push, signed journal following, metadata-only topology registration/status, operator-driven failover with fencing/final catch-up/promotion/open-lock transfer, and reverse resync with epoch/cursor reconciliation and explicit divergent-commit quarantine exist | #687 (674A topology registration and replica status) is implemented in the batch 20 tree, `[PENDING]` until gated; #688 (operator-driven failover, fencing, lock transfer) is implemented in the batch 20 tree, `[PENDING]` until gated; #689 (reverse resync, reconciliation and quarantine) is implemented in the batch 21 tree, `[PENDING]` until gated; automatic election is out of scope under decision 0013 |
| Broker identity and policy | `service-user`, `checkauth`, `ticket-file`, external `trapProg` handlers and trigger-timeout strings in the broker configuration surface | Rule engine, filters and pass/reject/redirect actions exist; these identity and trigger paths are absent | Implement broker-side identity enforcement and trigger handling with negative tests |
| Proxy content cache | `Cache-on-submit`, gzip upstream handling and cache-scan settings | Digest-addressed cache and single-flight faults exist; gzip cache-on-submit and size-based eviction are missing | Close the gzip cache-on-submit gap and add bounded cache eviction |
| Shelf workflow | Shelf file actions, pending-shelved stream types and refusal text for checked-out stream unshelve | Shelve/unshelve/subset/stream-spec paths are live; revision-conflict preview remains unsupported | Add a bounded shelf-revision conflict preview and keep other refusals explicit |
| GUI topology surface | Embedded web markup, CSS, bridge shape and a server-topology node model in the desktop artifact | Native read-only administration panel now includes a read-only Topology section over the live registry, with explicit stale reasons and empty/unreachable states; no nodes are invented | Delivered with #687 (674A) in the batch 20 tree, `[PENDING]` until gated; promotion, fencing and lock movement stay outside the read-only panel |

### Correctness and fidelity items (P1/P2)

| Area | Observed surface | Current status | Work item |
|---|---|---|---|
| CLI defaults | `-b` batch size default 128 in the command-line artifact | Local client defaults to 128 and keeps explicit `-b N` | #597 aligns the default with the observed value and adds batching/help tests (EV-010 1408), `[PENDING]` until gated |
| Startup help | Only narrow startup-help fragments were recovered | Full startup-help token pass recorded; ForceCraft prose stays original | #597 captures the option tokens and publishes the differential matrix in [`../cli-flag-matrix.md`](../cli-flag-matrix.md) (EV-010 1407, 1409-1410), `[PENDING]` until gated |
| Proxy/broker flags | `-u`, `-e`, `-xD`, `-l/-m`, `P4BROKEROPTIONS`, TLS 1.3 strings | Observed startup tokens are accepted; option precedence, bounds and TLS scope are recorded | #595 delivered the parse matrices and TLS scope; #597 records the startup-help comparison (EV-010 1410), `[PENDING]` until gated |
| Error wording | Quota, oversized-frame and limit literals | Shared functional tokens kept; ForceCraft sentences remain original | #597 adds focused comparisons and excludes embedded-library diagnostics (EV-010 1411-1413), `[PENDING]` until gated |
| Shortcuts and refusals | Shortcut collision warning and 54 explicit “not supported” strings | Shortcuts and refusal states are implemented | Add a local collision check and a refusal-text coverage matrix |
| Charset/init decisions | `init -C0/-C1`, wide-charset settings and charset failure text | Fixed UTF-8 with explicit refusals; no `init` surface | Charset conversion is now accepted scope in #676; the `init` surface stays undecidedoding label pass (EV-010 1415); a bounded `init` surface is still undecided |
| Security extensions | SASL, directory MFA and OCSP vocabulary | LDAP simple bind, local TOTP and fail-closed CRL checks exist | Record SASL/OCSP scope with a revocation-policy decision |

### Capture and documentation items (P3)

Tab-strip and menu-tree captures, per-view column map, saved-filter naming, UI
state key mapping, system-theme change check, font/icon preference labels,
notification wording, saved job-query check, sparse-stream refusal, preview
over-limit wording, association-boundary help and cap-semantics table. The
narrow language/encoding label pass is covered by #597 (EV-010 1415). These
are evidence/documentation tasks; none changes product behaviour unless a
verified defect is found.

### Work batches from this inventory

- **#594 (P0, batch 9)** — journal-backed replication, failover and topology.
  `[PENDING]`: a signed ordered journal for compact content commits, a two-server
  follow test and a deterministic rollback case are implemented; automatic
  failover, lock transfer and topology registration were recorded non-goals at
  that point.
- **#687 (P2, batch 20)** — replication A: persistent server identity and role
  record, signed standby registration with cursor/lag/last-seen refresh, stale
  entries with an explicit reason, `fcc topology`, and a read-only desktop
  Topology panel over the same live registry. Metadata only: no promotion,
  fencing or lock movement, which remain #688/#689. `[PENDING]` until gated.
- **#675 (P1, batch 21)** — DVCS transfer M1-M4: repository `init`/`clone`,
  `fetch` and fast-forward-only atomic `push` with package validation,
  client-side `remote`/`remotes` records, and offline `zip`/`unzip` over the
  internal `forcecraft-repo-package 1` format. Repository-scoped read/write
  protections apply; GUI transfer dialogs, forced updates/deletes, progress
  and cancellation, graph ref listing, and a reference archive compatibility
  fixture remain unsupported. `[PENDING]` until gated; evidence EV-010
  1691-1700.
- **#688 (P2, batch 20)** — replication B: operator-driven failover. `fcc
  failover fence` raises the epoch and fences the old master with an explicit
  stale-master refusal while keeping reads; `catchup` verifies a signed
  fenced-source statement and one final signed snapshot; `promote` moves every
  open and lock under the next epoch (or lists refused entries for
  re-establishment), rejects a second promotion without an epoch change,
  notifies the old master and prints reconnect guidance for clients and brokers;
  `status` and the registry show roles and epoch. `scripts/replication-failover-drill.sh`
  is the repeatable two-server drill. Reverse resync is delivered by #689;
  automatic election stays out of scope. `[PENDING]` until gated.
- **#689 (P2, batch 21)** — replication C: reverse resync after failover.
  `fcc failover rejoin` runs on the fenced old master, verifies a signed
  `fc-resyncstate` statement and snapshot from the promoted commit server,
  refuses ahead/equal-but-different or otherwise divergent state, quarantines
  divergent local commits under `<root>/quarantine` for an explicit operator
  decision (`failover quarantine list|keep|discard`), and after a clean
  reconciliation installs the promoted snapshot, aligns the journal cursor and
  demotes the old master to a standby at the promoted epoch. Restarts preserve
  the standby role and target, and the returned old master follows journal/pull
  and reports cursor and lag in topology. `scripts/replication-resync-drill.sh`
  is the repeatable two-server and three-node drill. `[PENDING]` until gated.
- **#595 (P1, batch 10)** — broker/proxy trust, cache and flag parity.
- **#596 (P1, batch 11)** — client shortcuts, shelf conflict preview and refusal coverage.
- **#597 (P2, batch 12)** — CLI defaults, help, error text and startup banners.
  `[PENDING]` until gated: the `-b` default is 128 with explicit `-b N`
  preserved, the startup-help token matrix lives in
  [`../cli-flag-matrix.md`](../cli-flag-matrix.md), unimplemented server tokens
  have named refusals, and focused error-text and banner/label comparisons are
  recorded in EV-010 1407–1416. Later batches own 1417 and above.
- **#598 (P3, batch 13)** — capture and documentation parity set; documented
  in this tree with EV-010 1417-1426 (live tab strip, menu tree, notification,
  saved job query, task-stream boundary and preview over-limit frames, plus the
  column map, state-key map and label checks).

Each item is a separate epic issue with its own acceptance criteria. Batch 10
(#595) is implemented in this tree and recorded in EV-010 1387-1396: broker
identity and handler enforcement with bounded timeouts and negative tests,
proxy gzip cache-on-submit and size-based eviction metrics, the documented
flag matrix, and a TLS 1.2 scope decision under
[`../decisions/0012-tls13-scope.md`](../decisions/0012-tls13-scope.md). Direct
listeners keep TLS 1.2; TLS 1.3-only peers use an external terminator. Credential
handling stays pass-through. Batch 9 (#594) is recorded in EV-010 1377-1386,
batch 10 (#595) in 1387-1396, batch 11 (#596) in 1397-1406, batch 12 (#597) in
1407-1416 and batch 13 (#598) in 1417-1426; all are `[PENDING]` until gated.
### Residual fixes (2026-12-11)

- **#606 (P0)** — Auto Resolve and a re-resolve cycle were exercised on a seeded
  one-sided conflict; read-only workspace writes now clear and restore the mode.
  EV-010 1427–1436.
- **#607 (P0)** — Ctrl/Cmd+Shift+arrow adds a selection range while plain Shift
  still replaces it. EV-010 1437–1446.
- **#612 (P2)** — the mixed store+lazy latency residual was profiled and left as
  an accepted, measured budget; no product change. EV-010 1447–1456.
- **#608 (P1)** — an independent Refresh active-view action with a busy guard and
  visible refusal reasons. EV-010 1457–1466.
- **#609 (P1)** — tree rows are bounded to the scroll viewport, cutting per-frame
  text work from 15.7 ms to 0.036 ms at the declared caps. EV-010 1467–1476.
- **#610 (P2)** — cross-root proof caps raised from 32 pairs / 1 MiB to 128 pairs
  / 8 MiB from a measured budget; unprobed rows stay revision-only. EV-010
  1477–1486.
- **#611 (P2)** — JPEG/GIF/BMP/WebP thumbnails decode in-process within the
  existing caps; the external converter dependency is removed. EV-010 1487–1496.

### Server-core stress findings (2026-12-12)

- **#622 (P1)** — an edit of a path with no depot revision, pending open, synced
  record or visible workspace file is refused before an open is recorded;
  pending adds, moves, stream and case-variant paths keep their existing opens.
  `[PENDING]` until gated. EV-010 1497–1502.
- **#623 (P1)** — the submitted head keeps its exact `+S`/`+S1`–`+S3` token and
  `fstat` reports it; a successful submit prunes older revision rows to the
  configured count while the head revision and manifest-protected blobs stay.
  `[PENDING]` until gated. EV-010 1503–1508.
- **#624 (P1)** — the first-match typemap engine accepts depot-scoped
  `//<depot>/path/....ext` rows and rejects cross-depot matches, with the GUI
  editor and preview using the same spelling. `[PENDING]` until gated.
  EV-010 1509–1514. Later lanes own 1515 and above.

All seven residual fixes above are merged and gated. The final gate also exposed four GUI tests that
constructed `App` without the settings guard and could overwrite process-wide
font state; they now take the guard (#620).

## Roadmap refresh cadence

Roadmap and status documents are refreshed by the main orchestrator in batches,
not as part of a worker task. Count completed jobs (issues closed as fixed), not
pull requests. After every 10 completed jobs since the last refresh — after the
10th job merges and before the next batch is claimed — the orchestrator opens a
separate docs-only PR that updates:

- this index and the active plans, [`metadata-scale-plan.md`](metadata-scale-plan.md)
  and [`streams-from-start.md`](streams-from-start.md),
- [`../gui-parity-roadmap.md`](../gui-parity-roadmap.md),
  [`../server-usability-roadmap.md`](../server-usability-roadmap.md),
  [`../gui-parity/README.md`](../gui-parity/README.md) and
  [`../../PARITY.md`](../../PARITY.md),
- current test and evidence counts where they apply.

Exclude the roadmap PR itself, blocked or not-planned issues and draft site PRs
from the count. If a release is imminent, refresh before the release regardless
of the counter. Workers and subagents do not edit roadmap status documents; a
stale claim found during a task is reported in `STATUS`/`READY` and batched by
the orchestrator. The PR carries no code, workflow or generated artefacts and
runs `scripts/check-original-prose.sh`, `scripts/check-evidence-index.sh`, a
relative-link check on the changed Markdown and `git diff --check`. Preserve
partial and unsupported items, link evidence or issues, and never fabricate
completion.

See the [native desktop migration](native-desktop.md) for fork scope and gates.

### Refresh ledger

| Batch | Date | Completed jobs | PR | Commit |
|---|---|---|---|---|
| 0 | 2026-12-07 | 0 (0.2.0 closeout baseline) | #445 | `30ce6c8` |
| 1 | 2026-12-07 | 11 (#448, #450–#459) | #493 | `8019ca2` |
| 2 | 2026-12-08 | 8 (#460–#467) | #501 | `1857537` |
| 3 | 2026-12-08 | 8 (#468–#475) | #553 | `0dc078a` |
| 4 | 2026-12-08 | 7 (#476–#482) | #553 | `0dc078a` |
| 5 | 2026-12-09 | 13 (#506–#518) | #553 | `0dc078a` |
| 6 | 2026-12-09 | 9 (#554–#562) | #573 | `677593a` |
| 7 | 2026-12-10 | 6 (#574–#579) | #586 | `7768226` |
| 8 | 2026-12-10 | 2 (#588–#589) | #593 | `2a6538a` |
| 9 | 2026-12-10 | 5 (#594–#598) | #605 | `fe6a7b0` |
| 10 | 2026-12-11 | 7 (#606–#612) | #621 | `cbc1b1f` |
| 11 | 2026-12-12 | 10 (#622–#627, #629–#633) | #637 | `571b820` |
| 12 | 2026-12-13 | 3 (#639–#641) | #642 | `b35ba63` |
| 13 | 2026-12-13 | 4 (#643–#646) | #647 | `9bc14ff` |
| 14 | 2026-12-13 | 7 (#648–#654) | #663, #664 | pending |
| 15 | 2026-12-13 | 2 (#651 chunk store, #667) | #668 | pending |
| 17 | 2026-12-13 | 5 (#669–#673) | #678–#682, #684 | #686 |
| 19 | 2026-12-13 | 5 (#683, #685, #691, #667, #673 M2) | #692–#697 | #698 |
| 20 | 2026-12-29 | 3 (#699, #687, #676) | #700–#705 | #706 |
| 21 | 2026-12-29 | 4 (#673 M3–M6, #675, #688, #689) | #707–#716 | #717 |
| 22 | 2026-12-29 | 1 (#672) | #718, #720 | #719, #721 |
| 23 | 2026-12-29 | 1 (#677, final private-repo epic) | #725–#730, #732–#735 | #731 |
| Fork 1 | 2026-12-30 | 12 (#1–5, #13–16, #24–26) | #12, #23, #31 | 00bbce2, c047dd0, 4640ac2 |
| Fork 2 | 2026-12-30 | 11 (#34–37, #43, #45, #48–50, #52, #54) | #42, #44, #47, #51, #53, #57 | 88cbc44, 0fc4eec, 8746433, 7491da4, 85a5734, 576acbd |
| Fork 3 | 2026-12-30 | 10 (#56, #61, #63, #64, #68–70, #72, #74, #75) | #60, #62, #65, #67, #71, #73, #76, #77 | 4c8cc12, 5019fc8, 56c7efd, 2d00666, fd3eaac, f4d6ec1, c0ed485, 62fc57b |
| Fork 4 | 2026-12-30 | 10 (#80, #81, #83–85, #87, #89, #90, #92, #93) | #82, #86, #88, #91, #94 | 83c01a9, a3b0137, c6415eb, 4c5f3d5, acce39a |
| Fork 5 | 2026-12-30 | 10 (#97, #98, #101, #102, #104–107, #110, #111) | #99, #100, #103, #108, #109, #112, #113 | 8d58997, f70bcc7, 341b1ff, d6e126a, 60f2b45, 925c662, 392a75a |
| Fork 6 | 2026-12-31 | 10 (#116, #118, #120, #122, #124, #126, #128, #130, #132, #134) | #117, #119, #121, #123, #125, #127, #129, #131, #133, #135 | d3dd48c, f6413cc, ebd3c8b, c6a2711, 57b57aa, 32ed798, 17a6916, 4644ed2, e698627, fc06838 |
| Fork 7 | 2026-12-31 | 10 (#136, #140, #142–144, #149, #151, #153, #155, #157) | #139, #141, #145, #147, #148, #150, #152, #154, #156, #158 | 3b1bd1d, c18d12c, 7a4e1f6, 450c5fb, 77e24dd, 94036c3, cd2ef83, fa007c1, 68ecbcf, 9095e72 |
| Fork 8 | 2027-01-02 | 10 (#160, #162, #164, #166, #169, #171, #173, #175, #178, #180) | #161, #163, #165, #167, #170, #172, #174, #176, #179, #181 | c246539, db8f517, 097e777, e7658aa, 3ce3343, 48856f9, cd48513, a3d3771, 8023ccd, 0761db8 |

The commit column records the refresh branch head; the PR column links its
merge. Batch 1 deliveries are #450–#459 plus the build prerequisite #448;
batch 2 deliveries are #460–#467, batch 3 #468–#475, batch 4 #476–#482, and the
compatibility batch #506–#518, backlog batches #554–#562, #574–#579, #588–#589, #594–#598, the stress batch #622–#633 and the selection batch #639–#641. #235, #723 and the private-repository epic #677 are closed; #677 delivered opt-in local hosted search/review, conservative README audit, Windows archive parity and Linux/Windows end-user installers.

Issue and PR templates: `.github/ISSUE_TEMPLATE/agent-task.yml`,
`.github/pull_request_template.md`.

The base orchestration rules remain in
[`../orchestration-ruleset.md`](../orchestration-ruleset.md). New contributors
and their agents start at [`../../AGENTS.md`](../../AGENTS.md).

Board tools: `scripts/issueboard.py` (list/claim/status/ready) and
`scripts/board-bootstrap.py` (create/repair the coordination and workstream
issues). Board front door:
[#2](https://github.com/DonnieAlex/ForceCraft/issues/2); metadata epic:
[#1](https://github.com/DonnieAlex/ForceCraft/issues/1).
