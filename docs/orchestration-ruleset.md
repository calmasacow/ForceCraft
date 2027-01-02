# ForceCraft orchestration ruleset

Status: process document. It defines how work is planned, delegated, gated and
reported. It is not a status report; current status always lives in the latest
progress report.

Owner: the user. The orchestrator and subagents operate under these rules.

## 1. Roles

- **User** — product owner and process authority. Sets priorities, approves
  scope, and may override any operational rule at any time.
- **Orchestrator** — plans the dependency order, writes agent briefs, reviews
  every change, owns the full build/test/parity gate, commits and pushes, keeps
  the evidence and status records, and reports progress.
- **Subagents** — implement one scoped task each. They may run targeted checks
  for their own files, but never the full gate, parity, load tests or the GUI.
  They do not commit or push.

## 2. Overrides

- An override from the user is authoritative and exact. Apply it as stated.
- Do not reinterpret an override against older instructions, machine capacity
  or process caution. Do not add unsolicited caveats or re-litigate it.
- The latest override wins. The user owns issuing further overrides; the
  orchestrator does not decide when more are needed.
- Overrides that affect concurrency, scope or reporting are reflected in the
  next progress report.

## 3. Concurrency and file ownership

- Default maximum: **two subagents plus the orchestrator**. The user may
  override this at any time; the override applies immediately.
- Parallel tasks must not overlap in files. Assign one owner per file group.
- Determine which area is a contention hotspot: only one worker (agent or
  orchestrator) edits it at a time. The orchestrator stays out of files owned
  by a running agent.
- Prefer delegating isolated modules or disjoint file sets. Keep shared-file
  wiring for the orchestrator once parallel workers are idle.
- Subagents must be told which files they own and which files they must not
  touch.

## 4. Task lifecycle

1. Place the task in the dependency ladder (section 11).
2. Write a brief with: absolute workspace path, task id, goal, context, files
   allowed, files forbidden, acceptance criteria, allowed checks, and the
   report format.
   Apply the claiming gate before edits: the owner posts `CLAIM` via
   `scripts/issueboard.py claim` (GitHub Issue Status **Todo**), then a
   `STATUS` when work starts (Issue Status **In progress**). If the claim is
   released, `unclaim` returns the Issue Status to **Todo**; `READY` sets
   **In review**. Untouched backlog items remain **Backlog**.
3. The agent implements scoped changes and runs targeted checks.
4. The agent reports files, behavior, tests and unresolved items. No commit.
5. The orchestrator reviews the diff, fixes integration gaps if needed, and
   runs the full gate (section 5).
6. On green: add evidence/docs, commit, push, then report.
7. If the gate fails: return the concrete failure to the same agent session or
   fix it in orchestration, then re-run the gate. Never commit un-gated work.

A feature is **not** `[FIXED]` until it is committed, pushed and verified at the
current HEAD.

## 5. Gates

Every completed item runs, at minimum:

```sh
cargo test --workspace
cargo build --release -p forcecraft --bins
cargo build --release -p forcecraft-gui
./scripts/check-evidence-index.sh
./scripts/parity-client.sh
P4D_BIN=/home/alessio/OpenCodeProjects/p4d/helix-core-server_x86_64/p4d \
  ./scripts/parity-server.sh
```

Plus live checks for behavior that unit tests cannot prove (wire paths,
transfers, restarts, concurrency, proxy/server topology).

The restore drill is an **opt-in** round step, not part of every PR and not part
of the twice-weekly scheduled build. Run it when a round touches backup,
restore, metadata storage or the release layout, and periodically for
[`backup-retention.md`](backup-retention.md) section 3:

```sh
scripts/restore-drill-gate.sh --timeout 240
```

The helper runs `scripts/restore-drill.sh` under a total wall-clock bound and a
bounded per-command timeout, and never builds. If release binaries, required
commands or a writable sandbox are missing, it prints a `SKIP` line naming every
reason and exits 0; `--require` makes a skip fatal and `--dry-run` prints the
resolved command without running. Record the pass or skip on the round issue. A
skip is not restore evidence.

Baseline at 2026-11-29 (`668dfd4`): 10 suites, 189 server tests, 14 GUI tests,
client parity 69/69, server parity 81/81. This is retained as a historical
gate baseline. Current release baseline (0.2.0): 1661 workspace tests (server
860, client 231, GUI 570), client parity 69/69, server parity 81/81. Counts and
case totals are updated in the docs whenever tests or parity cases are added.

Before reporting or committing:

- no ForceCraft, `p4d` or GUI processes left running,
- `git status` clean of stray artifacts (remove test leftovers; keep Python
  caches out of the tree),
- evidence added under `docs/gui-parity/evidence/EV-010/` with the next number
  and named in its `README.md`; `scripts/check-evidence-index.sh` passes,
- parity counts in `Server/PARITY.md`, `docs/gui-parity/README.md` and
  `docs/agent-status.md` updated when they change.

A gate failure is real until classified as code, infrastructure or a flake
candidate. Never rerun red merely to see whether it turns green: a rerun needs
a fix commit, an explicit infrastructure fix, or filed flake evidence with one
bounded retry. Keep the current green round run and its artifacts, keep red-run
logs until the linked `[OPS]` issue closes, and clean branches, worktrees,
temporary `target/` trees and stray processes after every round. See
[`parallel-work-methodology.md`](plans/parallel-work-methodology.md) §9b.

## 6. Status tags and reports

- `[FIXED]` — implemented, committed, pushed and verified at the current HEAD.
- `[PENDING]` — known gap, in-flight work, or anything not yet gated.
- Tag list titles and individual items. When a list mixes states, tag each
  item.
- Verification and measurement sections carry no status tag unless they close
  a defect.

Progress report template:

```text
## Progress report
- [PENDING] task — agent/state, what changed, checks
- [FIXED] item — where/commit, verification
- Gate: tests/parity/live checks
- Next: the next ladder items and any blockers
```

Rules:

- never present in-flight work as fixed,
- distinguish "implemented by an agent" from "gated and committed",
- report concrete failures and unresolved items, not just successes,
- keep reports short enough to scan at first glance.

## 7. Agent brief template

```text
Workspace: /home/alessio/OpenCodeProjects/p4d/ForceCraft
Board: check `python3 scripts/issueboard.py list`; claim #N before editing
       (claim gate: post CLAIM and set the issue UI status Todo; post STATUS
       and set In progress when work starts; if unclaimed, return to Todo);
       do not touch a claimed issue or its owned files.
Task: [PENDING] #N <name>
Goal: <one paragraph>
Context: <current behavior, relevant files/functions>
Own only: <files>
Do not touch: <files owned by other workers, shared hotspots>
Acceptance: <behavior, compatibility, failure paths>
Checks allowed: targeted cargo test/check for your files only
Do not: commit, run parity/load/GUI
Report: files, API/behavior, tests and results, unresolved items
```

## 8. Clean-room and branding

- No vendor code, icons, stylesheets, translations, assets or copied
  implementation.
- In prose call the vendor implementation **reference software**, **reference
  client** or **reference server**. Compatibility-only exceptions: command and
  protocol strings such as `p4`, `fcc`, environment identifiers, and verbatim
  command output.
- Document mechanics from observation; do not paste vendor source.

## 9. Evidence and documentation

- Each behavioural claim gets a numbered evidence file with commands and
  observed results.
- Record measured numbers honestly, including seed shape (a metadata-light seed
  is not comparable to realistic content ids and digests).
- Record residual limitations in the same place as the fix, not only in chat.
- Keep `[FIXED]`/`[PENDING]` language consistent between chat, evidence and the
  review document.

## 10. Branch, PR, build rounds and merge

- Every agent works in a dedicated branch (`issue/<n>-<slug>`); never edit or
  commit directly to the default branch. Open a PR first.
- **Never rebase and never force-push. EVER.** To pick up mainline work, merge
  the default branch into the issue branch and resolve conflicts there.
- Agents do **not** run checks on their PRs and do not wait for a build. They
  open the PR, post `READY` and report to the orchestrator.
- The orchestrator groups all open PRs for the next build round, excluding PRs
  that may conflict or have unresolved dependencies. It merges the selected
  heads into a `round/<date>` branch, opens one round PR and dispatches the
  build on that branch.
- Green round: squash and merge the round PR (multiple commits) or merge it
  (single commit), mark included issues `FIXED`/`status:done`, close them, close
  the individual PRs with a link to the round, delete the round and individual
  branches, and remove local worktrees.
- Red round: fix on the round/source branch, re-merge and re-dispatch until
  green. Individual PRs are not built or merged separately.
- The scheduled build runs twice a week — Tuesday and Thursday — on the
  default branch as a safety net. Packaging/release is manual opt-in to respect
  the free Actions allowance.
- Every round has a `[ROUND] <date>` issue listing included and deferred PRs.
  `issueboard.py round` creates it; `build budget` warns before the free
  allowance is exhausted; `build report` opens an `[OPS]` issue for a red run.
- Protect the default branch: PR + one review, no direct push, no force-push,
  no branch deletion, and no required per-PR build (CI belongs to the round).
  `issueboard.py protect` does this where the plan allows it; a private free-plan
  repository has no server-side protection, so the rule is process-enforced.
- A merged `round/*` PR closes its `Closes #N` issues automatically with
  `status:done` and a `FIXED` comment; the manual `fixed` helper is the fallback.
- One logical change per issue/PR; include tests, evidence and docs.

## 10a. Roadmap refresh cadence (orchestrator only)

Roadmap and status documents move in batches; a worker never edits them as part
of a task.

- **Trigger.** Count completed jobs — issues closed as fixed — not pull
  requests. The main orchestrator refreshes the roadmap/status documents in a
  separate docs-only PR after every 10 completed jobs since the last refresh.
  The refresh happens after the 10th job is merged and before the next batch is
  claimed. If a release is imminent, refresh before the release regardless of
  the counter.
- **Exclusions.** Do not count the roadmap PR itself, blocked or not-planned
  issues, or draft site PRs.
- **Responsibility.** Workers and subagents must not edit roadmap status
  documents. A worker that finds a stale claim reports it in `STATUS`/`READY`;
  the orchestrator batches the correction into the refresh.
- **Scope.** `docs/plans/README.md`, `docs/plans/metadata-scale-plan.md`,
  `docs/plans/streams-from-start.md`, `docs/gui-parity-roadmap.md`,
  `docs/server-usability-roadmap.md`, `docs/gui-parity/README.md`, `PARITY.md`
  and the current test/evidence counts where they apply. Preserve partial and
  unsupported items, link evidence or issues, and never fabricate completion.
- **PR shape.** The refresh PR is docs-only: no code, workflow or generated
  artefacts. Run `scripts/check-original-prose.sh`,
  `scripts/check-evidence-index.sh`, a relative-link check on the changed
  Markdown and `git diff --check`.
- **Ledger.** Keep a ledger with batch number, date, completed jobs, PR and
  commit. It lives in [`plans/README.md`](plans/README.md#roadmap-refresh-cadence)
  and is seeded with batch 0 (2026-12-07, 0.2.0 closeout `#445`, commit
  `30ce6c8`).

## 11. Work ladder

Last updated 2026-11-29. `[FIXED]` means committed, pushed and verified at the
current HEAD; `[PENDING]` means remaining or not yet gated. The ladder is kept
in dependency order so earlier items unblock later ones.

### [FIXED] Completed

1. **[FIXED] Proxy submit streaming** (`b5bc5e9`) — submit bodies stream to an
   anonymous temp cache object; digest/size verified at close; no body buffer.
2. **[FIXED] Replication replay guard** (`98bc12e`) — HMAC-SHA256 over
   timestamp+payload, bounded window, signed dump requests, no secret on the
   wire in signed mode, built-in pull/push covered.
3. **[FIXED] Diff3 merge engine** (`2cca6b7`) — line-preserving three-way merge,
   conflict markers, chunk statistics, conservative large-input fallback.
4. **[FIXED] `resolve -as` statistics** (`ccbd5a6`) — merge preview, chunk counts
   and `resolve skipped.`; both-changed records stay unresolved like the
   reference.
5. **[FIXED] Server-side `-am`** (`ccbd5a6`) — conflict-free local merges are
   written and accepted; conflicts skip and stay unresolved; remote stays
   client-driven.
6. **[FIXED] Audit outcome field** — per-request `state-changed` /
   `no-state-change`, including early releases, errors and connection end.

7. **[FIXED] Audit shipping** — non-blocking UDP/TCP delivery with a bounded
   queue; local rotation remains independent.

8. **[FIXED] Per-revision resolve preview** — skipped source revisions are
   carried in a serde-default history and listed by `resolve -n`; accepting
   clears it. The record stays client+depot keyed.

### [PENDING] Tier 3 — metadata and persistence

9. **[PENDING] Metadata slimming phase 1** — remove duplicated head/revision
   metadata, intern repeated strings, lazy revision vectors.
10. **[PENDING] Group commit** — batched fsync behind the dirty-row writer;
   explicit durability.
11. **[PENDING] DB-backed/lazy metadata queries** — remove the whole-map load;
    indexed reads and bounded caches.
12. **[PENDING] 1M mixed-load verification** — read/add/submit/sync storm after
    9–11.

### [PENDING] Tier 4 — protocol/external

13. **[FIXED] Replica pull content transport** — signed `fc-fetchblob`,
    chunked CAS streaming/hydration on pull, verified before publish.
14. **[FIXED] Replica push content transport** — the edge fetches missing
    blobs from the master's advertised address before applying the snapshot.
15. **[PENDING] Download resume** — fcc-only capability; the reference protocol
    has no range request, so official clients still restart.
16. **[PENDING] Certificate CRL/OCSP or short-lived certificates** — external
    PKI.

## 12. Long-running epics and the issue board

- Weeks-long work gets a plan in `docs/plans/` with phases, workstreams,
  dependencies, acceptance and risks; the metadata scale plan is the current
  example.
- Multi-agent execution follows `docs/plans/parallel-work-methodology.md`:
  one issue = one branch = one worktree = one owner, hotspot files serialized,
  and GitHub Issues are the communication bus for disconnected agents.
  `AGENTS.md` is the repository entry point; `scripts/issueboard.py` is the
  board CLI (git credentials, no `gh` needed), and `scripts/board-bootstrap.py`
  creates/repairs the coordination/epic/workstream issues. Current front door:
  issue #2; metadata epic: #1; claimed work is visible on the board.
- Issue/PR templates live in `.github/`. Every issue records goal, non-goals,
  owns/off-limits, dependencies, acceptance, checks and evidence. Owners post
  CLAIM/STATUS/BLOCKED/HANDOFF/READY comments and keep the GitHub Issue Status
  UI field current (`Todo` on claim, `In progress` when work starts, `Todo` if
  unclaimed, `In review` on READY, `Done` when merged); only the orchestrator
  gates and merges.
- A hotspot file has one active owner. Cross-cutting changes land as their own
  interface issue before consumers start.

## 13. Change log

- 2026-11-29 — initial ruleset: roles, exact overrides, two-agent concurrency,
  file ownership, lifecycle, gate, tags, agent brief, clean-room, evidence,
  commit policy, dependency ladder.
- 2026-11-29 — marked proxy streaming, replication replay guard and the diff3
  engine fixed; added replica content transport after the live pull/push test
  showed metadata-only snapshots.
- 2026-11-29 — generalized the contention-hotspot wording so the rule applies
  to any project's shared file/area, not one specific path.
- 2026-11-29 — marked `resolve -as` statistics and local `-am` fixed; per-revision
  resolve records remain.
- 2026-11-29 — marked the audit outcome field fixed; promoted non-blocking audit
  shipping to the smallest remaining item and moved per-revision resolve records
  below it (display-only divergence).
- 2026-11-29 — marked audit shipping fixed; next is the per-revision resolve
  data model.
- 2026-11-29 — marked the per-revision resolve preview fixed (one record,
  multi-line preview); next is metadata scale work.
- 2026-11-29 — marked group commit fixed; measured ~600 submits/s at 64 clients.
- 2026-11-29 — blob-transfer module added; endpoint and pull wiring remain.
- 2026-11-29 — marked replica pull content fixed; push content transport remains.
- 2026-11-29 — marked replica push content fixed (advertised-address fetch).
- 2026-11-29 — added the metadata scale plan, multi-agent GitHub Issues
  methodology, and issue/PR templates; hotspot and worktree rules documented.
- 2026-12-07 — added the orchestrator-only roadmap refresh cadence: batch after
  every 10 completed jobs in a docs-only PR, workers report stale claims instead
  of editing roadmaps, ledger seeded at batch 0.
