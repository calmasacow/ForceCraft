# ForceCraft parity status

ForceCraft 0.2.0 is the first public release. It is tested against the official
reference server in two independent directions:

| Axis | Reference | Subject | Harness |
|---|---|---|---|
| Server | official `p4d`, driven by official `p4` | ForceCraft `forcecraft` | [`scripts/parity-server.sh`](scripts/parity-server.sh) |
| Client | official `p4` | clean-room `fcc` | [`scripts/parity-client.sh`](scripts/parity-client.sh) |

Both are black-box suites. They start fresh servers on free loopback ports with
temporary roots, register the same user/client/workspace, and compare stdout,
stderr, and exit status. Binary transfers are compared as bytes. The only
normalization is for genuinely environment-dependent text: server banners,
roots, addresses, ports, dates, times, uptime, license lines, mutable IDs, and
temporary paths. Wording, flags, counts, ordering, blank lines, stream routing,
and exit codes are not relaxed.

## Current result — 0.2.0

The last recorded matrix runs are server **81/81** and client **69/69** on
**2026-12-07**, Linux x86_64, in both the default metadata mode and the opt-in
store+lazy mode (`FORCECRAFT_METADATA_STORE=1`,
`FORCECRAFT_METADATA_LAZY_REVISIONS=1`). The four runs are recorded in EV-010
[760](docs/gui-parity/evidence/EV-010/760-m8-parity-default.txt) and
[761](docs/gui-parity/evidence/EV-010/761-m8-parity-store-lazy.txt); all exit
`0` with no divergence. The fork has since extended the server suite to 355 cases
against version 2026.2; [Server parity](Server/PARITY.md) has that result.

| Suite | Reference version | Subject version | Cases | Match | Divergence | Last recorded |
|---|---|---|---:|---:|---:|---|
| Server, with writing | `p4d` `2026.2/3151160` | fork | 355 | **355** | **0 known** | 2027-01-02 |
| Server | `p4d` `2025.2/2882317` | `forcecraft` `0.2.0` | 81 | **81** | **0** | 2026-12-07 |
| Client | `p4` `2025.2/2882317` | `fcc` `0.2.0` | 69 | **69** | **0** | 2026-12-07 |

All suites exit `0`. The [fork run](docs/gui-parity/evidence/EV-010/1883-native-themes.txt) passed **1998 tests** (server 1076, client 353, egui 569), with two ignored. These numbers are a measured status, not a claim of complete
parity. The server suite covers an 81-case read/write-command matrix after an
identical two-revision write flow; the client suite covers 69 client-focused
cases. Other harnesses cover commands, authorization, daemons, and topology (see
[Coverage](#coverage)).

## Compatibility review — 2026-12-08

The review's findings are delivered or explicitly refused:

- Server startup options and checkpoint/journal modes (#506).
- Filetype keywords, mode bits, auto-detection and aliases (#507).
- Client `-Mj`/`-z`/`-G`/`-s`/`-I`/`-x` output and global options (#508).
- Client `aliases`, `ignores`, `set` and `tickets` (#509).
- Administrative and observability commands, with explicit refusals where the
  storage or HA model cannot support an operation (#510).
- Case-insensitive server mode with collision refusal (#511).
- Help topics (#512), identity/retry/language/scripting boundaries (#513), and
  the per-command option contract (#514).
- DVCS transfer, remote records and offline packages remain out of scope for
  0.2.x ([decision 0008](docs/decisions/0008-dvcs-transfer-boundary.md)); the
  four commands refuse precisely (#515).
- Forwarded-frame replay protection (#516) and a bounded forwarding cap (#518);
  security tokens fail closed when randomness is unavailable (#517).

The only open platform item is the Windows service smoke (#235); macOS is
unsupported (decision 0007). DVCS transfer is a documented non-goal, not an
unfinished implementation.

### Historical results

The server matrix matched **73/73** on **2026-11-25**. The eight open-file sync
cases added for the 2026-11-28 run raised it to **81/81**. The 73 number below is
retained as history, not as current status. The client suite was already 69/69
on 2026-11-23.

| Run | Suite | Subject | Cases | Match | Divergence |
|---|---|---|---:|---:|---:|
| 2026-11-25 | Server | `forcecraft` `0.1.0` | 73 | **73** | **0** |
| 2026-11-23 | Client | `fcc` `0.1.0` | 69 | **69** | **0** |

## Historical server divergences — resolved (2026-11-25)

All 11 divergences reported in the 2026-11-23 run were fixed on 2026-11-25. The
server suite was **73/73** at that point and is **81/81** in the current matrix.
Summary of the changes:

| Case | Resolution |
|---|---|
| `counters` | Server now creates the internal `graphDepotRefcountState` (0) and `upgrade` (58) counter records; `change` is created only by the first submit, as in the reference. |
| `protects` | A fresh protections table is left empty. `p4 protects` prints `Protections table is empty.` on stderr, suppresses stdout and exits 1. At security level 0 an empty table remains unrestricted; with security enabled it denies until a table is installed. |
| `typemap -o` | Reference help block, one blank line, `TypeMap:`, tab-prefixed entries, no extra trailing blank. |
| `configure show` | Reference ordering/annotations: `P4ROOT`, `P4PORT` (full bind address), `P4JOURNAL`, `P4LOG`, optional raw `P4DEBUG`, then `P4DEBUG` sub-variables (`server: 1 (P4DEBUG)` by default), then configured values annotated `(configure)`. |
| `spec client`, `label`, `branch`, `job`, `depot`, `user`, `group` | Exact reference comment blocks, field spacing (one blank line between fields), empty-text/list layout, group `Timeout: 43200` and trailing-list separation, and the client form’s fresh-client field set (no `Update`/`Access` until saved). |

The old detailed divergence descriptions below are retained as history only.

### Historical 2026-11-23 divergence list

The remaining 11 server cases are template, help-text, and server-default
differences rather than protocol failures:

| Case | Difference |
|---|---|
| `counters` | `p4d` exposes its internal `graphDepotRefcountState` and `upgrade` counters; ForceCraft does not (server internals are not part of the data model). |
| `protects` | With no explicit protections table, `p4d` exits `1` with `Protections table is empty.`; ForceCraft reports a default table (`super user ...`, `write user * * //...`) and exits `0`. |
| `typemap -o` | The specification comment/help block and blank lines differ; the `TypeMap:` form itself is present. |
| `configure show` | Reported tunables differ (`P4PORT` rendering, log/journal keys, debug/threading names). |
| `spec client` | ForceCraft uses its own short help block; `Update`/`Access` and the `noaltsync` default now match. |
| `spec label` | ForceCraft uses its own short header instead of the reference help block. |
| `spec branch` | Same: short ForceCraft header, no reference help block. |
| `spec job` | Same, plus a trailing blank-line difference. |
| `spec depot` | Same: short ForceCraft header, no reference help block. |
| `spec user` | Same: short ForceCraft header, no reference help block. |
| `spec group` | Short ForceCraft header and small blank-line/description layout differences; `Timeout: 43200` now matches. |

`spec stream` is not in this list: the server now rejects a non-stream depot
with the reference error and exit status.

These differences were deliberate where they exposed ForceCraft-specific spec
wording or unsupported tunables; all of them are now fixed.

## Coverage

| Harness | Cases | What it checks |
|---|---:|---|
| [`scripts/parity-server.sh`](scripts/parity-server.sh) | 355 | Now also covers writing against version 2026.2: 355 match, 0 known differences ([known list](scripts/parity-server.known) has no active labels). Same write flow on `p4d` and ForceCraft, then read-command output/exit parity through official `p4`. |
| [`scripts/parity-client.sh`](scripts/parity-client.sh) | 69 | Official `p4` vs `fcc` on one ForceCraft server: specs, diffs, binary print, sync bytes/permissions, status/reconcile/clean/revert, aliases, error streams, `FCC*` aliases, ticket interop. |
| [`scripts/parity.sh`](scripts/parity.sh) | 42 | Broad command/output parity between `p4` and `fcc`. |
| [`scripts/parity-authz.sh`](scripts/parity-authz.sh) | 70 | Protections, security levels, ownership, and restricted commands. |
| [`scripts/daemons.sh`](scripts/daemons.sh) | — | Proxy and broker pass-through smoke tests. |
| [`scripts/topology.sh`](scripts/topology.sh) | — | Broker → proxy → server integrated smoke test. |
| `cargo test --workspace` | 1998 | Server 1076, client 353, egui 569. Two ignored. GPUI adds 81 opt-in checks. |

All of the above pass at the recorded heads; the server suite is 81/81 on
version 2025.2, the longer one matches all 355 on 2026.2, and the client suite
is 69/69.

## Running the parity suites

Requirements: a release build of ForceCraft and the official reference server
`p4`/`p4d` binaries. The scripts resolve `p4`/`p4d` from `PATH` and accept
`P4BIN`/`P4D_BIN` overrides.

```sh
cargo build --release

scripts/parity-server.sh            # expected to exit 0 (355 match, 0 known differences)
scripts/parity-client.sh            # expected to exit 0
scripts/parity.sh                   # p4 vs fcc command parity
scripts/parity-authz.sh             # authorization parity
scripts/daemons.sh                  # proxy/broker smoke
scripts/topology.sh                 # integrated topology smoke
```

Both focused suites support `--keep` to retain the sandbox and captures,
`--timeout SECONDS` for a per-command deadline, and `--help`. Environment
overrides include `PARITY_TMPDIR`, `PARITY_TIMEOUT`, `P4BIN`, `P4D_BIN`,
`FCC`, and `SERVER_BIN`. Missing official binaries are a hard error (exit
`2`), not a silent skip.

CI runs the fcc-only parity smokes, authorization smoke, daemons, and topology
jobs, plus `cargo test --workspace --exclude forcecraft-gui` and a separate GUI
build. CI images do not ship `p4`/`p4d`, so the two focused reference suites
are local/manual unless those binaries are provided.

## What parity work fixed

The focused suites found and drove fixes for real behaviour, including:

- `describe` history attribution (the revision created by a change, not always
  the head revision), `describe -s` header suppression, and affected-file order;
- `annotate` last-change revision attribution instead of line numbers;
- empty `opened` output (`File(s) not opened on this client.`);
- `spec stream` rejection for non-stream depots;
- missing-change and missing-file wording and exit status;
- client rendering of quoted `%'...'%` literals such as the `dbstat` usage text;
- binary `print` through `client-OutputBinary`, `print -a` head-first ordering,
  `filelog -m` argument parsing, `fstat -T` field filtering, `describe -ds`
  summaries, and `opened -a` empty wording;
- client-spec `Update`/`Access`/`noaltsync` defaults and the group `Timeout`
  default.

## Known limits outside these suites

The parity documents record the remaining gaps rather than hiding them:

- the proxy's cache-on-submit is opt-in for gzip upstreams;
- the broker parses a service user but does not authenticate client sessions;
- the fixed ticket challenge is mitigated by random challenges/TLS, not removed
  from older configurations;
- inbound proxy TLS is 1.2 only;
- per-connection frame memory can reach 256 MiB;
- binary diff is text-converted;
- the broker trigger timeout (10 s) is stricter than the reference;
- the GUI is covered by its own build and manual checks, not these CLI suites;
- state snapshots are crash-consistent (fsync + atomic rename + previous
  generation), but depot archive files are not fsynced per write.

## Documents

- [Server parity](Server/PARITY.md) — scope, 355-case result, 81-case table,
  and the resolved differences with exact observed text.
- [Client parity](Client/PARITY.md) — scope, 69-case table, normalization, and
  caveats.
- [Server README](Server/README.md) and [Client README](Client/README.md) —
  implemented feature surface.
- [Server PLAN](Server/PLAN.md) — historical parity roadmap.
- [GUI README](Gui/README.md) — desktop client scope and limitations.
