# Server parity against the official `p4d`

This document records a black-box comparison of the ForceCraft server against
the official reference server (`p4d`), with both servers driven by the official
`p4` client. The harness is
[`scripts/parity-server.sh`](../scripts/parity-server.sh).

## Result at a glance

Run on **2027-01-01** on Linux x86_64 with fork #140, #142 to #144 and #149, which added cases that
write: adding, editing, deleting, moving, merging, folders, changelists, shelves,
branches, labels and undo, comparing the files left on disk too. The run was
`scripts/parity-server.sh --keep --timeout 20`; EV-010
[1873](../docs/gui-parity/evidence/EV-010/1873-undo-verify-parity-run.txt)
records the latest run (355 matched, 0 known). No active labels remain in
[`scripts/parity-server.known`](../scripts/parity-server.known). Earlier
#745 history before #746/#751 recorded 350/5; 1869 records the 354/1 run on
#751 and 1866 records 354/1 on #746; 1859/1862, 1854, 1849, 1843 and 1838
record the 349/6, 340/15, 331/24, 328/27 and 325/30 runs before #743/#747,
#744, #742 and #740.

| Item | Value |
|---|---|
| Reference server and client | version 2026.2, build 3151160 |
| Compared cases | **355** |
| Matched | **355** |
| Known differences | **0**; [`scripts/parity-server.known`](../scripts/parity-server.known) has no active labels |
| Script exit status | **0** |

A known difference does not fail the run. A listed case that matches again does,
until its line is removed, so the list cannot go stale. There are no active
known labels.

A new 2026.2 database refuses users without a password. The script therefore
starts it once, stops it, sets `security` and `dm.user.noautocreate` back, and
starts it again.

## Earlier result: 81 cases, version 2025.2

Run on **2026-11-28** on Linux x86_64 after the SQLite, quota, lazy-body and
open-file sync work (the 2026-11-25 result was also 73/73; the eight open-file
sync cases bring the current matrix to 81):

| Item | Value |
|---|---|
| Reference server | official `p4d` `P4D/LINUX26X86_64/2025.2/2882317` |
| Reference client | `p4` build 2025.2/2882317 (2026/01/27) |
| Subject | ForceCraft `0.2.0` (release identity; the recorded run predates the version bump and reported `0.1.0`) |
| Compared cases | **81** |
| Matched | **81** |
| Known divergences | **0** |
| Script exit status | **0** |

**All 81 compared cases match** byte-for-byte after environment normalization.
The default `fstat` field set now matches the reference; ForceCraft's
`fileSize`/`digest` extensions are returned only when `-T` requests them
(the GUI asks for them explicitly). The harness also normalizes epoch
`headTime`/`headModTime` values, which differ by submit timing between two
independent servers. The 11 divergences from the 2026-11-23 run (counters, protections, typemap and
configure reporting plus the seven spec help blocks) were resolved on
2026-11-25. The original list is retained below as history:
`counters`, `protects`, `typemap -o`, `configure show`, and the `spec client`,
`spec label`, `spec branch`, `spec job`, `spec depot`, `spec user`, and
`spec group` prints.

The exact failing-case list from this run is:

```text
(2026-11-23) counters, protects, typemap -o, configure show, spec client,
spec label, spec branch, spec job, spec depot, spec user, spec group
```

Since the earlier runs, the rebuilt server now matches for `describe` history,
`describe -s`, `describe -ds`, `annotate`, empty `opened` and `opened -a`,
`spec stream //depot/main`, missing change/file, binary `print`, `print -a`
ordering, `filelog -m`, and `fstat -T`. Client specs now carry `Update`/`Access`
and the `noaltsync` default, and group templates use the reference `Timeout`
default. Those are confirmed by the run below, not assumed.

The recorded result was confirmed with `scripts/parity-server.sh --timeout 20`,
passing `P4D_BIN` for `p4d` because it was not on `PATH` in this environment;
`p4` resolved from `PATH` (the same 2025.2/2882317 release). A `--keep` run was
used to inspect the remaining diffs. The confirmation run produced the same
81/0/81 split.

## Scope and methodology

- **Reference implementation:** the official `p4d`. The harness resolves `p4d`
  from `PATH`; `P4D_BIN` overrides it. If `p4d` cannot be found, the harness
  exits `2` with an instruction to set `P4D_BIN`.
- **Driver:** the official `p4` client. The harness resolves `p4` from `PATH`;
  `P4BIN` overrides it. The recorded run used the same 2025.2/2882317 release
  as the server. ForceCraft is never driven by `fcc` in this harness, so client
  differences cannot hide or create server differences.
- **Subject:** the prebuilt release server
  `target/release/forcecraft`.
- **Clean-room, black-box only:** the harness starts the shipped binary,
  performs ordinary client operations, and compares client-visible output. It
  does not inspect server sources, internal storage, or protocol captures, and
  it does not use any ForceCraft test hooks.
- **Fresh state:** each run starts a new `p4d` and a new ForceCraft server on
  separate free loopback ports, with independent temporary roots, homes,
  `TMPDIR`s, ticket files, and client `enviro` files. `p4d`'s root directory is
  created before startup.
- **Identical setup:** both servers receive the same user spec, the same client
  name/owner/options/view (only the workspace root path differs), the same two
  source files, and the same write flow through the official client:
  `p4 client -i`, `p4 add`, `p4 submit -d "first parity change"`,
  `p4 edit`, modify, and `p4 submit -d "second parity change"`.
- **Same read matrix after the same history:** the matrix runs after the second
  revision exists. `opened` is additionally captured while the edit is open,
  before the second submit, so both the non-empty and empty forms are covered.
- **Strict comparison:** stdout, stderr, and exit status are compared
  separately. Wording, flags, counts, ordering, spacing, blank lines, and
  stream placement are kept. Only environment-dependent text is normalized
  (see below).
- **Isolation:** `env -i` with explicit `P4PORT`, `P4USER`, `P4CLIENT`,
  `P4TICKETS`, `P4ENVIRO`, `P4CONFIG`, `HOME`, and `TMPDIR`; a `trap` stops
  only the two servers this run started; no `pkill`/`killall`; free ports avoid
  reference client and long-lived lab daemons. On the supported Linux images, coreutils
  `timeout` bounds every client command, so a hang is a failure rather than a
  silent wait.

## How to run

```sh
scripts/parity-server.sh
scripts/parity-server.sh --keep
scripts/parity-server.sh --timeout 30
```

Options and environment:

| Option / variable | Meaning |
|---|---|
| `--keep` | Keep the sandbox, logs, and per-case captures for inspection. |
| `--timeout SECONDS` | Per-command timeout; default `20` (also `PARITY_TIMEOUT`). |
| `P4D_BIN` | Official `p4d` binary; defaults to `p4d` on `PATH`. |
| `P4BIN` | Official `p4` client; defaults to `p4` on `PATH`. |
| `SERVER_BIN` | ForceCraft server binary (default `target/release/forcecraft`). |
| `PARITY_TMPDIR` | Parent directory for the sandbox; default `/tmp`. |

By default the harness uses `p4d` and `p4` from `PATH`. Set `P4D_BIN`/`P4BIN`
if the official tools live elsewhere. Missing tools are a hard error: the
script prints a clear message and exits `2`; it never silently skips.

Exit status is `0` when every case matches or is a listed known difference, `1`
when another case diverges or a listed one matches again, and `2` for usage
errors, missing binaries, server startup failure, or setup failure. If `p4d`,
`p4`, or the ForceCraft server is missing, the script prints a clear message and
exits `2`.

### CI

The repository CI images do not ship `p4d` or the official `p4` client, so this
test is **local/manual** unless a CI image or job provides both binaries. The
existing CI parity job continues to use `scripts/parity.sh --fcc-only`, which
needs neither. To run this harness in CI, provide `p4d`/`p4` on `PATH` or set
`P4D_BIN`/`P4BIN` (and any required license) in the image or job environment; no
workflow change is made here.

## What is covered

The initial two-revision write flow is setup: it must succeed on both servers,
but its output is not part of the pass/fail matrix. The compared matrix is:

- `info`, `depots`, `clients`, `users`, `groups`
- `dirs '//depot/*'`, `files '//depot/...'`, `files -e`,
  `fstat` with and without `-T`
- `changes` with `-m`, file, status, user, client, and long forms
- `describe -s`, `-ds`, and `-du` for the add and edit changes
- `print`, `print -a`, `print -q`, `print -q -a`, and binary `print`
- `filelog` with and without `-m`, and `annotate`
- `opened` empty, `opened (edit)`, and `opened -a`
- `have`, `where` in client and depot form, `sizes` and `sizes -s`
- `counters`, `labels`, `branches`, `streams`, `servers`, `repos`
- `protects`, `typemap -o`, `configure show`
- spec prints: `client -o`, `label -o`, `branch -o`, `stream -o`,
  `job -o`, `depot -o`, `user -o`, `group -o`
- negative cases: missing change `987654`, missing stream
  `//depot/no-such-stream-<tag>`, missing file
  `//depot/no-such-file-<tag>.txt`
- since fork #140, the writing cases named above; each group works in its own
  folder, so one difference does not spoil the next
- a later write flow: `add -n`, `add`, `submit`, `edit`, `lock`, `unlock`,
  `revert`, and `sync` with a third change

The spec prints use fresh/template objects; no label, branch, stream, job,
group, or extra depot is created. The protection table is left at each server's
default. This is intentional: the test compares the behavior of a fresh
server, not a fully configured site.

### Not covered

Not exercised by this harness: job creation/fixes, created
branches/streams/graph repos, installed
protection tables, login/tickets/TLS/security levels, multiple users or
clients, restart and durability, checkpoints/journals/admin, proxy/broker
topologies, multi-server replication,
Windows, and concurrency/performance. The initial setup write flow's output is
also not compared. The existing [`scripts/parity.sh`](../scripts/parity.sh) and
[`scripts/parity-authz.sh`](../scripts/parity-authz.sh) cover different slices
(ForceCraft client/server and authorization).

## Normalization policy

Every rule is implemented and commented in
[`scripts/parity-server.sh`](../scripts/parity-server.sh). The harness has no
allowlist and does not drop fields, merge stdout and stderr, or ignore exit
status.

| Pattern | Replacement | Why |
|---|---|---|
| p4d / ForceCraft workspace path | `<WORKSPACE>` | Independent temporary workspaces. |
| p4d / ForceCraft server root | `<SERVERROOT>` | Independent temporary roots. |
| p4d / ForceCraft `HOME` | `<HOME>` | Independent client homes. |
| p4d / ForceCraft `TMPDIR` | `<TMPDIR>` | Independent temporary directories. |
| ticket / enviro files | `<TICKETS>` / `<ENVIRO>` | Independent client state files. |
| p4d log / journal | `<LOGFILE>` / `<JOURNAL>` | Run-specific p4d invocation paths. |
| remaining sandbox path | `<SANDBOX>` | Any other absolute run path. |
| `Peer address:`, `Client address:`, `Server address:` values | `<ADDRESS>` | Ephemeral ports and server bind names. |
| either server port number | `<PORT>` | Free ports differ per run. |
| `Server version:` value; `P4D/...` and `ForceCraft/...` tokens | `<SERVERVERSION>` | Reference vs subject version identity. |
| `Server license:` value | `<LICENSE>` | License/environment state. |
| `ServerID:` value | `<SERVERID>` | Mutable server identity, when present. |
| `YYYY/MM/DD`, `YYYY-MM-DD` | `<DATE>` | Run timestamps. |
| `HH:MM:SS(.fraction)`, including uptime | `<TIME>` | Run timestamps and uptime. |
| trailing `+HHMM GMT` / `+HHMM UTC` | `<TZ>` | Local time-zone rendering. |
| `depotStats` `changes(...)` epoch values | `<TIME>` | Sequential setups can cross a second boundary; change counts and flag suffixes are kept. |

The server/peer/client address lines are normalized as whole values because
one server reports `localhost`, another reports a loopback address, and the
peer port is ephemeral. The version and license lines are normalized as whole
values as required for a reference-vs-subject comparison.

**Not normalized:** spec help/comment text (`reference software` vs `ForceCraft` headers),
default protection tables, internal p4d counters, the `configure` key set and
any non-environment values in it, error wording, exit status, counts, flags,
ordering, spacing, blank lines, and stdout/stderr placement. In particular,
`P4PORT=127.0.0.1:<PORT>` versus `P4PORT=<PORT>` is a real `configure show`
difference and is not smoothed over.

## Actual per-command results

All 81 cases ran against both servers. **No case is "not applicable"** in this
run: every command executed with the same arguments and state on both sides.
The status below is from the run recorded at the top of this file.

| # | Case | Status | Difference |
|---:|---|---|---|
| 1 | `opened (edit)` | match | — |
| 2 | `info` | match | — |
| 3 | `depots` | match | — |
| 4 | `clients` | match | — |
| 5 | `users` | match | — |
| 6 | `groups` | match | — |
| 7 | `dirs //depot/*` | match | — |
| 8 | `files //depot/...` | match | — |
| 9 | `files -e //depot/file.txt` | match | — |
| 10 | `fstat //depot/file.txt` | match | — |
| 11 | `fstat -T //depot/file.txt` | match | — |
| 12 | `changes` | match | — |
| 13 | `changes -m 1` | match | — |
| 14 | `changes //depot/file.txt` | match | — |
| 15 | `changes -s submitted` | match | — |
| 16 | `changes -c` | match | — |
| 17 | `changes -u` | match | — |
| 18 | `changes -l` | match | — |
| 19 | `clients -u` | match | — |
| 20 | `describe -s 1` | match | — |
| 21 | `describe -ds 1` | match | — |
| 22 | `describe -du 1` | match | — |
| 23 | `describe -s 2` | match | — |
| 24 | `describe -ds 2` | match | — |
| 25 | `describe -du 2` | match | — |
| 26 | `print //depot/file.txt` | match | — |
| 27 | `print -a //depot/file.txt` | match | — |
| 28 | `print -q //depot/file.txt` | match | — |
| 29 | `print -q -a //depot/file.txt` | match | — |
| 30 | `print binary` | match | — |
| 31 | `filelog //depot/file.txt` | match | — |
| 32 | `filelog -m 1 //depot/file.txt` | match | — |
| 33 | `annotate //depot/file.txt` | match | — |
| 34 | `opened` | match | — |
| 35 | `opened -a` | match | — |
| 36 | `have` | match | — |
| 37 | `where file.txt` | match | — |
| 38 | `where //depot/file.txt` | match | — |
| 39 | `sizes //depot/...` | match | — |
| 40 | `sizes -s //depot/...` | match | — |
| 41 | `counters` | match | — |
| 42 | `labels` | match | — |
| 43 | `branches` | match | — |
| 44 | `streams` | match | — |
| 45 | `servers` | match | — |
| 46 | `repos` | match | — |
| 47 | `protects` | match | — |
| 48 | `typemap -o` | match | — |
| 49 | `configure show` | match | — |
| 50 | `spec client` | match | — |
| 51 | `spec label` | match | — |
| 52 | `spec branch` | match | — |
| 53 | `spec stream` | match | — |
| 54 | `spec job` | match | — |
| 55 | `spec depot` | match | — |
| 56 | `spec user` | match | — |
| 57 | `spec group` | match | — |
| 58 | `negative change` | match | — |
| 59 | `negative stream` | match | — |
| 60 | `negative file` | match | — |
| 61 | `add -n new.txt` | match | — |
| 62 | `add new.txt` | match | — |
| 63 | `opened (new)` | match | — |
| 64 | `submit third` | match | — |
| 65 | `changes -m 1 (third)` | match | — |
| 66 | `describe -s 3` | match | — |
| 67 | `describe -ds 3` | match | — |
| 68 | `edit file.txt (again)` | match | — |
| 69 | `lock file.txt` | match | — |
| 70 | `opened (locked)` | match | — |
| 71 | `unlock file.txt` | match | — |
| 72 | `revert file.txt` | match | — |
| 73 | `sync (after revert)` | match | — |
| 74 | `sync (open file)` | match | — |
| 75 | `fstat (open after sync)` | match | — |
| 76 | `resolve -n (open after sync)` | match | — |
| 77 | `sync -f (open file)` | match | — |
| 78 | `opened (after open sync)` | match | — |
| 79 | `revert (after open sync)` | match | — |
| 80 | `submit (unresolved)` | match | — |
| 81 | `changes -s pending (unresolved)` | match | — |

### Open-file sync scenario

A second client (`parity2`, its own workspace) submits a new head while the
main client has the same file open. The matrix then compares:

- the sync messages (`is opened and not being changed` / `must resolve`),
- `fstat -T depotFile,haveRev,headRev` (the have record advances to the new head),
- `resolve -n` (workspace path plus the incoming revision),
- a forced sync of the already-current open file (reported up-to-date),
- a submit with unresolved files (pending change allocation and messages),
- `changes -s pending`, `opened` and `revert` afterwards.

The accept decisions (`-at`/`-ay`) are not in this harness because ForceCraft
needs the explicit local-workspace opt-in for the official client's
server-side write; they were checked manually and now print the reference's
two lines (`<local> - vs <source>#rev`, `//client/rel - copy from|ignored <source>`).

## Resolved differences (historical record, 2026-11-25)

These were the divergences in the 2026-11-23 run. All of them are resolved and
the current matrix is 81/81; the descriptions are retained as history only. The
previously reported `describe` history/`-s`, `annotate`, empty `opened`,
`spec stream`, missing change, and missing file differences also match and are no
longer listed.

### D1 — `counters` exposes different server-internal counters

The reference includes `graphDepotRefcountState = 0` and `upgrade = 58`; ForceCraft
reports only `change = 2` and `maxCommitChange = 2`. These are p4d internals,
not user counters, and they are intentionally not normalized because counters
and counts are part of the compared behavior. Known divergence in the reported
counter surface.

### D2 — Default protection table differs

On a fresh server the reference has an empty protection table:
`p4 protects` exits `1` and prints `Protections table is empty.` ForceCraft
bootstraps a table naming the configured super user:

```text
super user <user> * //...
write user * * //...
```

and exits `0`. This is a deliberate-looking default/security-policy difference,
not a formatting bug. This harness does not install a common protection table;
it compares fresh defaults. See [`scripts/parity-authz.sh`](../scripts/parity-authz.sh)
for installed-table and denial coverage.

### D3 — `typemap -o` help text and trailing blank line differ

The reference emits the reference software typemap help block and a final blank line;
ForceCraft emits a shorter ForceCraft-specific help block and an extra trailing
blank line. The actual `TypeMap:` body is empty on both. Known spec/help-text
divergence.

### D4 — `configure show` reports a different configuration surface

Reference (normalized values shown):

```text
P4ROOT=<SERVERROOT> (-r)
P4PORT=127.0.0.1:<PORT> (-p)
P4JOURNAL=<JOURNAL> (-J)
P4LOG=<LOGFILE> (-L)
server: 1 (P4DEBUG)
```

ForceCraft:

```text
P4ROOT=<SERVERROOT> (-r)
P4PORT=<PORT> (-p)
threadingmode=true (-d)
server: 1 (debug)
```

ForceCraft omits the bind host from `P4PORT`, does not report `P4JOURNAL`/
`P4LOG`, and reports different keys/values. The log/journal keys partly reflect
how the harness launches p4d, but the reported surface is still genuinely
different. Known divergence.

### D5 — `spec client` help text differs

The functional fields now match: `Update:`/`Access:` are present and
`Options:` includes `noaltsync`, with the same ordering. The remaining
difference is the ForceCraft-specific help/comment block; blank-line layout is
close but not byte-identical around the header.

### D6 — Spec templates use server-specific help text (and one extra blank line)

`spec label`, `spec branch`, `spec job`, `spec depot`, and `spec user` differ
primarily because the embedded help/comment block is ForceCraft-specific
(`# A ForceCraft ... Specification.` and shorter field descriptions) instead of
the reference software block. `spec job` also has one extra trailing blank line. The
actual field values below the header otherwise correspond. This is the
"server-specific text" category; it is not normalized because the reference and
subject are supposed to be interchangeable for the official client.

### D7 — `spec group` help text and formatting differ

`Timeout: 43200` now matches the reference default. The remaining difference
is the shorter help block plus the `Description:`/empty `Owners:`/`Users:`
layout, which differs by a tab line and extra blank lines. Known
comment/formatting divergence.

## Mapping to the parity plan

| Plan phase | Exercised here | Notes |
|---|---|---|
| [Phase 0 — Foundation](PLAN.md#phase-0--foundation-done) | `info`, `depots`, client spec, `clients`, two-revision history | Match; the former `spec client` divergence (D5) is resolved. |
| [Phase 1 — Read commands](PLAN.md#phase-1--read-commands-done) | inventory, history, content, workspace, specs, config, negatives | 81 matches; no open divergences. |
| [Phase 2 — Workspace lifecycle](PLAN.md#phase-2--workspace-lifecycle-done) | `add`, `edit`, two setup `submit`s; later `add`/`submit`/`lock`/`revert`/`sync` | Setup output is not compared; the later write flow is. |
| [Phase 3 — Authentication & security](PLAN.md#phase-3--authentication--security-done) | default `protects` read | Match; no login/tickets/TLS/installed protection table in this matrix. |
| [Phase 4 — Branching, labels, jobs](PLAN.md#phase-4--branching-labels-jobs-done) | empty lists, label/branch/job templates | Labels/branches match; the former job-template divergence (D6) is resolved; no creation/integration. |
| [Phase 5 — Streams & graph](PLAN.md#phase-5--streams--graph-done) | `streams`, `servers`, `repos`, stream template | Lists and `spec stream` match; no stream depot/switch/graph. |
| [Phase 6 — Durability, admin, scale](PLAN.md#phase-6--durability-admin-scale-done) | not exercised | No restart, checkpoint, journal, verify, or scale test. |
| [Packaging & CI](PLAN.md#packaging--ci-done) | local/manual only | CI images do not ship `p4d`/`p4`; see the CI note above. |

## Related documentation

- [Server README](README.md) — server feature overview and status.
- [Parity plan](PLAN.md) — phases and remaining work.
- [`scripts/parity.sh`](../scripts/parity.sh) — ForceCraft server vs official
  `p4`/`fcc` client matrix (single server, no `p4d` reference).
- [`scripts/parity-authz.sh`](../scripts/parity-authz.sh) — protection and
  ownership behavior.
- [`scripts/parity-server.sh`](../scripts/parity-server.sh) — this harness.
- [`scripts/README.md`](../scripts/README.md) — harness usage and safety notes.

## Interpreting and maintaining this result

- **Do not normalize away a divergence to make the suite green.** Only add a
  normalization rule when the text is genuinely environment-dependent, keep it
  as narrow as possible, and document it in both the script and this file.
- **The former 11 failures were output-template/default differences, all fixed
  on 2026-11-25.** They were spec help/template and default-field differences
  (D5, D6, D7), plus server-internal counters, default protections, typemap
  help, and configure reporting (D1, D2, D3, D4). The D entries are history; the
  open ones are in `scripts/parity-server.known`.
- **Keep the fixed cases covered.** `describe` history/`-s`/`-ds`, `annotate`,
  empty `opened`/`opened -a`, binary `print`, `print -a`, `filelog -m`,
  `fstat -T`, `spec stream`, missing change, and missing file now match; do not
  drop those cases from the matrix when editing the harness.
- **Do not treat a green run as overall parity.** It still has one user, one
  workspace and fresh defaults, and known differences do not fail it.
- **Keep the reference version pinned** in the run record above. A different
  `p4d`/`p4` release can change help text, defaults, or error wording and must
  be recorded as a new run.
