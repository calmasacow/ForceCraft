# Parallel agent work methodology

Status: `[FIXED]` process document. Last updated 2026-11-29.

This document is the operating method for running several agents on long,
independent workstreams without shared-file collisions. GitHub Issues are the
coordination bus because unconnected agents cannot see each other's context;
the issue thread is the durable, reviewable handoff.

The portable, project-agnostic version of the base rules is on the desktop
copy of the orchestration ruleset. This document adds the multi-worktree and
GitHub Issues layer.

**Entry point:** `AGENTS.md` at the repository root sends every new agent here
and to the plan/rules docs. **Board CLI:** `scripts/issueboard.py` talks to the
GitHub REST API through the repository's git credential (or
`GH_TOKEN`/`GITHUB_TOKEN`); `gh` is optional. `scripts/board-bootstrap.py`
creates/repairs the coordination issue, the metadata epic and its workstream
issues, the current hotfix issue and the external epics.

## 1. Roles and authority

- **User** — owns priorities, scope and process overrides. An override is
  exact; apply it as stated.
- **Orchestrator** — owns the board, issue decomposition, dependency order,
  file-ownership map, integration order, full gate and merges. The orchestrator
  is the only writer of hotspot integration commits and the only one who merges.
- **Issue owner (agent or human)** — owns exactly one issue/branch/worktree at a
  time. It may run targeted checks for its files; it does not merge, does not
  edit another owner's files, and posts structured status comments.
- **Reviewer/gatekeeper** — may be the orchestrator or a second agent with
  review rights. Reviews the diff, runs or verifies the full gate, and records
  the result on the PR.

Default concurrency: two issue owners plus the orchestrator. The user may
override; the latest override wins.

## 2. Unit of work: one issue = one branch = one worktree = one owner

- One GitHub issue per deliverable. Epics contain child issues; a child issue
  is the only executable unit.
- One branch: `issue/<number>-<short-slug>` from `origin/master`.
- One worktree per issue: `git worktree add ../fc-wt-<number> -b issue/...`
  so agents never share a working tree or index.
- One owner at a time. Ownership is recorded by assignment, a `CLAIM` comment,
  and the GitHub Issue Status shown in the issue header/board UI. Labels remain
  advisory signals, not locks.

### Issue fields (required)

```yaml
goal: one paragraph
non_goals: what this issue must not change
depends_on: #123, #456
blocks: #789
owns: [paths/modules this owner may edit]
off_limits: [hotspot files owned by another issue]
acceptance: observable behavior and failure paths
checks: targeted commands the owner may run
gate: full gate required before merge
evidence: expected evidence path or measurements
branch: issue/<n>-<slug>
```

## 3. Board setup

Recommended labels:

- Area: `area:metadata`, `area:store`, `area:read`, `area:write`,
  `area:listings`, `area:proxy`, `area:replication`, `area:gui`, `area:docs`.
- Kind: `kind:epic`, `kind:task`, `kind:spike`, `kind:bug`.
- Status: `status:todo`, `status:claimed`, `status:in-progress`,
  `status:blocked`, `status:review`, `status:done`, `status:stale`.
- Priority: `priority:P0` … `P3`.
- Coordination: `hotspot:main`, `hotspot:metadata`, `hotspot:lib`,
  `needs:gate`, `needs:decision`, `needs:design`.
- Safety: `clean-room`, `security`, `compat`.

GitHub Issue Status (the issue-header/board UI field, set by the claiming gate):

`Backlog (unclaimed backlog) → Todo (claimed, not started yet) → In progress (work active) → In review (PR open/ready) → Done`

- `scripts/issueboard.py claim` sets **Todo** in the issue header/UI, in
  addition to posting `CLAIM` and adding `status:claimed`.
- `scripts/issueboard.py status` sets **In progress** when work starts (or
  post the first `STATUS` and set it in the UI).
- If a claim is released, unclaimed work returns to **Todo**
  (`scripts/issueboard.py unclaim`); untouched backlog items remain
  **Backlog**.
- `scripts/issueboard.py ready` sets **In review**; merged/closed work is
  **Done**. The legacy status labels (`status:todo`, `status:claimed`,
  `status:in-progress`, `status:review`, `status:done`) remain as a parallel
  machine-readable signal; agents must keep both the label and the Issue
  Status UI field consistent.

Milestones map to plan phases (e.g., `metadata M2 store`, `metadata M3 reads`).

Bootstrap/repair the labels, milestone and work items with:

```sh
python3 scripts/issueboard.py setup
python3 scripts/board-bootstrap.py
```

The equivalent commands when `gh` is available:

```sh
gh label create area:metadata --color 1D76DB
gh label create status:claimed --color FBCA04
gh label create hotspot:main --color D93F0B
gh milestone create "metadata M2 - store" --due-date 2026-12-20
gh issue create --title "[M2] Metadata store and indexes" \
  --body-file .github/ISSUE_TEMPLATE/agent-task.md \
  --label area:metadata,kind:task,status:todo,priority:P0,hotspot:metadata \
  --milestone "metadata M2 - store"
```

If neither tool is available, the same fields apply through the web UI; the
issue template files are the source of truth. A claim that is not on an issue
does not exist for other agents.

Quick reference:

```sh
python3 scripts/issueboard.py list
python3 scripts/issueboard.py show 12
python3 scripts/issueboard.py claim 12 --owner agent --branch issue/12-foo \
  --worktree ../fc-wt-12 --plan "..." --eta 2026-12-05 --assign  # status -> Todo
python3 scripts/issueboard.py status 12 --body "done: ..."        # status -> In progress
python3 scripts/issueboard.py unclaim 12 --reason "claim released" --unassign
# unclaim -> Todo again; READY sets In review
python3 scripts/issueboard.py ready 12 --pr 34
```

## 4. Claim, status and handoff protocol

All coordination is a comment on the issue, in a fixed block so it is scannable
and machine-readable.

### Claim

```text
CLAIM
owner: <agent/session id or human>
branch: issue/123-metadata-store
worktree: ../fc-wt-123
plan: <2-3 bullets>
eta: <date/rough>
gate: targeted now; full gate on PR
```

The orchestrator acknowledges (`ACK`) after checking file ownership and
dependencies. No edits before ACK.

**Claiming gate and Issue Status rules (mandatory for every agent):**

1. Claim before editing using `scripts/issueboard.py claim` (or the UI). The
   claim sets the issue's GitHub **Issue Status** in the page UI to **Todo**.
   Never begin work on an unclaimed issue.
2. When work starts, post `STATUS`/run `scripts/issueboard.py status`; the Issue
   Status becomes **In progress**. `scripts/issueboard.py ready` sets **In
   review** when the branch/PR is ready.
3. If the claim is released/withdrawn (no owner), post `UNCLAIM`/run
   `scripts/issueboard.py unclaim`; the Issue Status goes back to **Todo**.
   Untouched backlog issues remain **Backlog** until claimed.
4. The Issue Status is the UI field in the issue header, in addition to
   `CLAIM`/`STATUS` comments and labels. Update both; do not leave a taken
   issue in `Backlog`.

### Daily / milestone status

```text
STATUS
done: <what changed>
files: <paths touched>
tests: <commands and results>
next: <next step>
blockers: <none or precise>
```

Post at least at start, after the first working slice, when blocked, and when
ready for review. A long silence is not a status.

### Blocked

```text
BLOCKED
reason: <dependency/bug/decision>
needs: <issue #, reviewer, or decision>
tried: <what was attempted>
workaround: <if any>
```

Add `status:blocked`; the orchestrator resolves, reassigns, or sequences the
dependency. Do not silently idle.

### Handoff (owner change)

```text
HANDOFF
from: <owner>
to: <owner>
branch: issue/123-...
head: <commit sha>
files: <changed/untried>
tests: <last known results>
open: <unfinished items>
notes: <traps, design decisions>
```

If ownership is released without a new owner, run `scripts/issueboard.py
unclaim` (or post `UNCLAIM`) so the Issue Status returns to `Todo`.

### Ready for review

```text
READY
pr: #456 (Closes #123)
branch/head: issue/123-... @ <sha>
files: <summary>
targeted: <commands/results>
risks: <known residual behavior>
evidence: <path>
```

Add `status:review`; the reviewer runs the gate and posts `GATE` with
pass/fail and command output summary, then merges and closes.

## 5. File ownership and hotspots

- Every issue lists `owns` and `off_limits`. The orchestrator keeps an
  ownership map on the epic issue.
- One owner per file at a time. If two issues need the same file, sequence them
  or extract a shared interface into a third, earlier issue.
- **Hotspot files** in this repository: `Server/src/main.rs`,
  `Server/src/lib.rs`, `Server/src/metadata.rs`, `Cargo.lock`, shared docs and
  the parity harness. Only one hotspot issue is active at a time; the
  orchestrator labels it `hotspot:*` and queues the rest.
- Cross-cutting changes (schema, State shape, protocol fields) are their own
  issue and must land before consumers start.
- Advisory locks are labels/comments, not filesystem locks. Local file locks do
  not coordinate across worktrees and must not be used as the protocol.
- Generated files (`target/`, caches) belong to nobody and are never committed.

## 6. Branches, PRs, build rounds and integration

**Every agent works in a dedicated branch. Never edit or commit directly to the
default branch (`master` here, `main` elsewhere). Never rebase and never
force-push. EVER.**

```sh
git fetch origin
git worktree add ../fc-wt-123 -b issue/123-metadata-store origin/master
cd ../fc-wt-123
# work, commit, push early
git push -u origin issue/123-metadata-store
```

- Branch names: `issue/<number>-<short-slug>`.
- Commit early and push the branch so work survives an agent restart.
- If the branch must pick up new mainline work, **merge** it in:
  `git merge origin/master`. Resolve conflicts in the owner's worktree. Do not
  rebase, do not rewrite published history, do not force-push.
- Open a PR from the issue branch with `Closes #<issue>`.
  `python3 scripts/issueboard.py pr create ...` works without `gh`.
- **An agent does NOT run checks on its own PR and does not wait for a build.**
  Post `READY` with the PR, head commit, evidence and known risks; the
  orchestrator takes it from there.

### Build rounds (orchestrator)

Individual PR checks are intentionally not run. This uses the free Actions
allowance and avoids building every commit.

1. Collect all open PRs for the next round. Leave out PRs that may conflict or
   have unresolved dependencies; comment on the PR with the reason and defer
   it to a later round.
2. Create one integration branch from the default branch and merge the selected
   PR heads into it (merge commits only, no rebase):

   ```sh
   git fetch origin
   git switch -c round/2026-11-29 origin/master
   git merge --no-ff issue/123-metadata-store
   # repeat for every included PR; resolve or drop conflicts
   git push -u origin round/2026-11-29
   ```

3. Open one **round PR** against the default branch. Its body lists the included
   PRs, the excluded/deferred PRs, the issues it should close, and the evidence.
4. Dispatch the build on the round branch (the scheduled workflow accepts
   `workflow_dispatch`; packaging/release stays manual):

   ```sh
   python3 scripts/issueboard.py build run --ref round/2026-11-29 --wait 3600
   # exit 0 green, 1 red, 2 pending/timeout
   ```

5. **Green:** merge the round PR into the default branch. Use **squash and
   merge** when the round PR has multiple commits, or a normal **merge** for a
   single commit. Then:
   - post `FIXED` on every included issue, add `status:done`, close it;
   - close the individual PRs with a link to the round PR/merge commit;
   - delete the round branch and every included remote branch;
   - remove local worktrees/branches on this machine and run
     `git worktree prune`.
6. **Red:** fix on the round branch or the owning source branch, re-merge, and
   re-dispatch until green. Do not bypass the check or merge an individual PR.
7. The scheduled build runs on the default branch twice a week (Tuesday and
   Thursday) as a safety net; it is not per-commit or per-PR CI.
   Packaging/release is manual opt-in.

No batch merge without a green round. If a round merge turns the default branch
red, revert the round with a revert commit; never rewrite the default branch.

### Roadmap refresh cadence (orchestrator)

Roadmap status is refreshed in batches, not per task.

- Count completed jobs — issues closed as fixed — not pull requests. After
  every 10 completed jobs since the last refresh, and before claiming the next
  batch, the main orchestrator refreshes the roadmap/status documents in its
  own docs-only PR. If a release is near, refresh before it regardless of the
  counter.
- Exclude the roadmap PR itself, blocked or not-planned issues and draft site
  PRs from the count.
- Workers and subagents do not edit roadmap status documents. A worker that
  finds a stale claim reports it in `STATUS`/`READY`; the orchestrator batches
  the correction.
- Refresh `docs/plans/README.md`, the active plans,
  `docs/gui-parity-roadmap.md`, `docs/server-usability-roadmap.md`,
  `docs/gui-parity/README.md`, `PARITY.md` and current test/evidence counts as
  applicable. Keep partial and unsupported items marked, link evidence or
  issues, and never fabricate completion.
- The PR is docs-only and runs prose, evidence-index, relative-link and
  `git diff --check` checks. The ledger is in
  [`README.md`](README.md#roadmap-refresh-cadence).

## 7. Gates and review

- Owner checks: local targeted tests/checks for the issue's files. Agents do
  **not** run PR checks.
- Round build (orchestrator): one dispatched build on the round branch plus the
  full workspace tests, release bins and GUI, client/server parity, and a live
  check for behavior unit tests cannot cover.
- **Restore drill (opt-in round check).** When a round touches backup/restore,
  metadata storage or the release layout, run
  `scripts/restore-drill-gate.sh --timeout 240`. It wraps
  `scripts/restore-drill.sh` under a total timeout, never builds, and prints an
  explicit skip naming missing binaries or an unavailable sandbox;
  `--require` turns a skip into a failure and `--dry-run` checks readiness. This
  stays opt-in: not every PR and not the scheduled build. Record the pass or
  skip on the round issue; a skip is not restore evidence. See
  [`metadata-m8-acceptance.md`](metadata-m8-acceptance.md) section 8 and
  [`backup-retention.md`](../backup-retention.md) section 3.
- The twice-weekly (Tuesday/Thursday) scheduled build on the default branch is
  the safety net.
- Performance work adds a before/after measurement and a load run.
- A gate failure returns a concrete failure comment to the owner; do not merge
  or paper over it.
- The reviewer checks the diff against `owns`/`off_limits`; an out-of-scope file
  is a review blocker even if tests pass.

## 8. Communication for disconnected agents

- Agents may not share context, memory or a model session. The issue thread is
  the only reliable bus.
- At start, the owner reads the issue body, all comments, linked issues and the
  epic's ownership map.
- At the end of each work slice, the owner posts `STATUS` or `READY`; the
  orchestrator posts a short `BOARD` summary on the epic at least daily:
  claimed/in-progress/blocked/review/done.
- Cross-issue dependencies are linked (`Depends on #`, `Blocks #`) and mirrored
  in the issue's `depends_on` field. A dependency is not satisfied by a chat
  message.
- Questions that need a decision use `needs:decision`; the user/orchestrator
  answers in the thread so late joiners see the rationale.
- No secrets, credentials, private keys or customer data in issues, comments,
  branches, evidence or logs. Redact before posting.

## 9. Stale work, failure and takeover

- An issue with no status for the agreed interval (default 24 h for active
  work, 72 h for a spike) gets `status:stale`; the orchestrator pings the owner.
- If the owner is gone, the orchestrator posts `TAKEOVER`, preserves the branch
  and worktree, and assigns a new owner with a `HANDOFF`.
- A crashed agent leaves its branch pushed; unpushed work is recovered from the
  worktree if present. Do not delete a stale worktree before the handoff.
- Recurring gate failures on the same issue trigger a design review, not more
  retries.

## 9a. Infrastructure blockers

A red build can be a code failure or an infrastructure failure. Distinguish them
before changing code:

- If the jobs have **zero steps**, or the check annotation mentions billing,
  spending limits, runner capacity or a disabled Actions service, it is an
  infrastructure blocker.
- Do not merge, bypass or force a result. Post `BLOCKED` on the issue with the
  exact annotation, create an `[OPS]` issue, and label it `status:blocked` /
  `priority:P0`.
- The repository owner resolves billing/runner access; agents keep branches and
  PRs open and can continue local gates in the meantime.
- Re-run the round build (`python3 scripts/issueboard.py build run --ref ...`)
  after the infrastructure is fixed; the helper prints failed check
  annotations when checks existed.

## 9b. Flake, rerun, retention and cleanup policy

A red gate is presumed real until evidence shows otherwise.

**Classify the failure before touching it:**

- **Code failure** — deterministic test/check failure, compile error, wire or
  behavior regression, or a parity diff. Fix the cause; do not rerun for luck.
- **Infrastructure failure** — zero-step jobs, a billing/spending/runner/Actions
  annotation, a registry or network outage, or a runner that dies before
  checkout. Post `BLOCKED` with the exact annotation, open an `[OPS]` issue, and
  keep branches/PRs open.
- **Flake candidate** — the same commit and command passed on a clean rerun
  without a code change, and the failure names timing, a busy port, a leftover
  process, a foreign temp file or an OOM. A flake claim needs the full log, the
  failed step and command, the seed/port/timing, whether sibling jobs passed,
  and a local reproduction attempt. Record it on the round issue.

**Rerun rules:**

- Never rerun a red build merely to see whether it turns green.
- Rerun only after a fix commit, an explicit infrastructure fix, or a filed
  `[OPS]`/issue carrying the evidence above and the reason for one retry.
- Allow one evidence-backed retry per failure. A second red on the same test or
  job is a real failure or a design review, not another retry.
- Do not mask a step with `continue-on-error`, `if: always()`, a skipped
  required check, or an administrative force-merge.

**Retention and cleanup:**

- Keep the current green round run and its artifacts; keep red-run logs until
  the linked `[OPS]` issue is closed. GitHub's normal run retention applies
  otherwise.
- Keep release artifacts for as long as the release is supported; delete a
  superseded local tarball only after a newer verified one is stored.
- After a round merge, delete the round and issue branches, remove worktrees,
  run `git worktree prune`, remove temporary `target/` and log copies, and
  confirm no ForceCraft, `p4d` or GUI process is left running.
- Keep committed numbered evidence; do not commit ad-hoc logs or build output.

## 10. Security and clean-room

- Follow the project’s licensing/branding rules: no vendor code or assets; use
  the agreed neutral names; compatibility identifiers only.
- Security-sensitive issues (`security` label) require a second reviewer and a
  threat note in the PR: trust boundary, inputs, failure mode, DoS limits.
- Secrets never go on the board. Use local env or the secret store.

## 11. Metrics

Track per milestone: lead time (claim→merge), gate failures, merge conflicts,
stale issues, and the number of files changed outside `owns`. A rising
out-of-scope count means the issue decomposition is wrong.

## 12. Worked example — metadata scale epic

Epic: `[EPIC] Metadata scale architecture` (plan: `metadata-scale-plan.md`).

Dependency graph:

```text
M0 instrumentation ──> M2 store/schema ──> M3 read: files/fstat/filelog/print
                                      ├──> M4 read: describe/annotate/diff/grep
                                      ├──> M5 listing streaming
                                      └──> M6 write paths/lazy history
M1 interim lazy revisions ────────────┘
M2–M6 ──> M7 remove whole-map load ──> M8 1M/10M acceptance
```

Hotspot queue:

1. M2 owns `metadata.rs` + the store interface; only it edits those until the
   interface lands.
2. M3/M4/M5/M6 are parallel read/write/listing issues; each owns its handler
   region and may not edit the store interface.
3. M7 owns the final State/cache wiring in `main.rs`.
4. M8 owns the harness/docs/evidence and the final gate.

Suggested issue titles:

- `[M0] Metadata instrumentation, flags and shadow-compare harness`
- `[M1] Lazy clean revisions and compact metadata strings`
- `[M2] Metadata store, schema indexes and migration`
- `[M3] Migrate files/fstat/filelog/print to the store`
- `[M4] Migrate describe/annotate/diff/grep/sizes`
- `[M5] Stream file listings and early -m`
- `[M6] Write paths with lazy revision history`
- `[M7] Remove whole-map load; cache/eviction and memory targets`
- `[M8] 1M/10M acceptance, backup/restore, parity and load`

A worker on M3 must not edit `metadata.rs`; if it needs a query, it opens a
`needs:decision` comment and the M2 owner adds the API in M2's branch (or a
small follow-up issue) before M3 proceeds.

## 13. Round operations (adopted 2026-11-29)

These were signed off and are active rules.

1. **Round tracking issue.** Every round has one `[ROUND] <date>` issue listing
   the included PRs, the deferred PRs with reasons, and the gate result.
   `python3 scripts/issueboard.py round --date 2026-11-29 --included 16,18 \
   --defer 19:needs #9` creates it.
2. **Protected default branch.** Require a pull request and one approving
   review; forbid direct pushes, force-pushes and branch deletion. Do **not**
   require per-PR status checks, because CI is attached to the round PR:
   `python3 scripts/issueboard.py protect`. GitHub refuses branch protection and
   repository rulesets on a **private repository on the free plan** (403
   "Upgrade to GitHub Pro"), so the helper prints that and exits 3; until the
   plan changes, the public-repo requirement stands and these rules are
   process-enforced by AGENTS.md and reviewed at merge time.
3. **Build-minute budget.** `python3 scripts/issueboard.py build budget --days 30`
   estimates job-minutes and warns at 80% and over the configured budget
   (`--budget` or `FORCECRAFT_BUILD_BUDGET_MINUTES`, default 2000, the GitHub
   Free private-repo allowance). Packaging and release stay manual. Baseline on
   2026-11-29: 255 runs and ~2,780 job-minutes in 7 days, i.e. 139% of the free
   allowance, caused by per-commit/per-PR builds. The round schedule removes
   both, so a normal week should fit comfortably.
4. **Scheduled-gate reporting.** If the twice-weekly (Tuesday/Thursday) scheduled build goes red,
   `.github/workflows/build-watch.yml` opens/updates one `[OPS]` issue; the
   orchestrator can do the same with
   `python3 scripts/issueboard.py build report --run <id>`. The failure is fixed
   in the next round or a hotfix round; the default branch is never rewritten.
5. **One issue per PR.** Reject drive-by changes; open a new issue and link it.
   This keeps round composition and issue closure honest.
6. **Dependency-aware rounds.** Defer PRs with unresolved dependencies or
   overlapping hotspots with a PR comment; include them after the blocker lands.
   Prefer separate PRs over stacked branches.
7. **Stale sweep.** After the stale interval, label the issue/PR `status:stale`,
   ping the owner, and preserve branches/worktrees for takeover.
8. **Automatic FIXED/close.** `.github/workflows/round-close.yml` comments
   `FIXED` with the round merge SHA, adds `status:done` and closes every issue
   listed with `Closes #N` in a merged `round/*` PR. The manual
   `issueboard.py fixed` helper remains the fallback.
9. **Local disk hygiene.** After a round merge, remove worktrees/branches and
   run `git worktree prune`; report reclaimed disk for large `target/` trees.
10. **Opt-in restore drill.** When a round changes backup, restore, metadata
    storage or the release layout, run
    `scripts/restore-drill-gate.sh --timeout 240` and record the pass or skip on
    the round issue. The helper is not part of the scheduled build or every PR;
    a skip is not restore evidence. Use `--require` when the round must prove
    the drill rather than record an unavailable environment.

Still `[PENDING]`:

- **Draft PR early.** Open the PR as a draft when the branch is pushed and mark
  it ready when the agent reports `READY`. Not adopted; PRs are opened ready.

## 14. Templates

Issue template: `.github/ISSUE_TEMPLATE/agent-task.yml`.
PR template: `.github/pull_request_template.md`.

Status comment skeleton:

```text
STATUS
done:
files:
tests:
next:
blockers:
```

PR skeleton:

```text
Closes #<issue>
Goal:
Non-goals:
Files owned:
Depends on:
Targeted checks:
Full gate:
Evidence:
Risks/residuals:
```
