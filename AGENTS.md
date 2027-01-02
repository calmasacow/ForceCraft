# AGENTS.md

This file is the entry point for AI agents and human contributors working on
ForceCraft. Read it before editing anything. It points to the operational
documents and defines the non-negotiable workflow.

## 1. Read first

- [`docs/orchestration-ruleset.md`](docs/orchestration-ruleset.md) — roles,
  exact overrides, concurrency, lifecycle, gates and the `[FIXED]`/`[PENDING]`
  reporting convention.
- [`docs/plans/parallel-work-methodology.md`](docs/plans/parallel-work-methodology.md)
  — one issue = one branch = one worktree = one owner, hotspot files,
  GitHub Issues as the handoff bus, CLAIM/STATUS/BLOCKED/READY, takeover.
- [`docs/plans/metadata-scale-plan.md`](docs/plans/metadata-scale-plan.md) —
  the current weeks-long metadata/listings architecture plan and issue graph.
- [`docs/server-security.md`](docs/server-security.md) — trust boundaries,
  replication, audit, TLS, workspace I/O.
- [`docs/gui-parity/README.md`](docs/gui-parity/README.md) — UI status and
  acceptance evidence.
- [`docs/plans/README.md`](docs/plans/README.md) — index of long-running plans.

## 2. Non-negotiable workflow

1. **Check the board before any edit.** List open issues and read the ones near
   your task. Do not start work that another owner has claimed.
2. **Claim before editing.** Post a structured `CLAIM` comment through
   `scripts/issueboard.py claim` (or the GitHub UI) with owner, branch,
   worktree, plan and ETA. The claim gate sets the **GitHub Issue Status** to
   `Todo` (the issue header/board UI, not only the label). Do not edit before
   the claim is posted and acknowledged.
   - When work starts, post `STATUS` (or run
     `scripts/issueboard.py status`) and set the Issue Status to `In progress`.
   - If a claim is released, previously claimed and then unclaimed work goes
     back to `Todo` (`scripts/issueboard.py unclaim`).
   - `READY` sets the Issue Status to `In review`; merged/closed work is
     `Done`. Unclaimed backlog items stay in `Backlog` until claimed.
3. **One issue = one branch = one worktree = one owner.** Work in your own
   worktree; never edit another owner's files or a hotspot owned by another
   issue.
4. **Post status at milestones.** `STATUS` at start/first slice, `BLOCKED`
   immediately when stuck, `HANDOFF` if ownership changes, `READY` when the PR
   is open. Keep the GitHub Issue Status in the page UI consistent with these
   states (`Todo`, `In progress`, `In review`, `Done`).
5. **Targeted checks only for agents.** Owners run the tests for their files.
   The orchestrator/reviewer runs the full gate and merges.
6. **Do not merge.** Open a PR that closes the issue; the orchestrator gates
   and merges in dependency order.
7. **No secrets, credentials, private keys, vendor code or copied assets** in
   issues, branches, evidence or logs.
8. **Leave the tree clean.** No background servers, test processes, stray
   artifacts or generated caches in the commit.

If the board is unreachable (no token/credential), stop and ask the
maintainer. Do not edit unclaimed work.

Board front door: https://github.com/DonnieAlex/ForceCraft/issues/2
(metadata epic: https://github.com/DonnieAlex/ForceCraft/issues/1).
Claimed work is visible in the issue labels and CLAIM comments; do not start a
claimed issue or duplicate its files.

## GitHub CLI (`gh`)

Never assume `gh` is installed. If it is missing:

- ask the user for permission to install it, and install it only after they agree;
- an agent that cannot reach the user directly (a subagent, or any unattended or scheduled run) must treat
  permission as denied and must not install anything.

When `gh` is unavailable, do the work through the GitHub REST API with the credentials already configured
(the git credential helper), not by downloading tools.

## 3. Issue board commands

The repository may not have `gh` installed. `scripts/issueboard.py` uses the
git credential for `github.com` (or `GH_TOKEN`/`GITHUB_TOKEN`) and the REST API;
it never prints the token.

```sh
python3 scripts/issueboard.py list                 # open issues and labels
python3 scripts/issueboard.py show 12              # body + comments
python3 scripts/issueboard.py claim 12 \
  --owner "agent-name" --branch issue/12-slug \
  --worktree ../fc-wt-12 --plan "..." --eta 2026-12-05 --assign
# claim sets GitHub Issue Status to Todo; status sets In progress
python3 scripts/issueboard.py status 12 --body "done: ...\ntests: ...\nnext: ..."
python3 scripts/issueboard.py unclaim 12 --reason "claim released" --unassign
# unclaim returns the Issue Status to Todo
python3 scripts/issueboard.py blocked 12 --reason "needs #9" --needs "#9"
python3 scripts/issueboard.py ready 12 --pr 34 --evidence docs/...
python3 scripts/issueboard.py pr create --head issue/12-slug --title "..." --body-file ...
# Agents: do not run checks; post READY and report.
# Orchestrator only:
python3 scripts/issueboard.py round --date <date> --included <prs>
python3 scripts/issueboard.py build run --ref round/<date> --wait 3600
python3 scripts/issueboard.py build budget --days 30
python3 scripts/issueboard.py pr merge <round-pr> --method auto --delete-branch
python3 scripts/issueboard.py fixed 12 --pr 34 --delete-branch issue/12-slug \
  --local-branch issue/12-slug --worktree ../fc-wt-12
python3 scripts/issueboard.py setup                # labels/milestone (once)
```

Issue and PR templates:
`.github/ISSUE_TEMPLATE/agent-task.yml`, `.github/pull_request_template.md`.

## 4. Branch, PR, build rounds and merge

**Every agent works in a dedicated branch. Never edit or commit directly to
the default branch (`master` here, `main` elsewhere). Never rebase and never
force-push. EVER.**

```sh
git fetch origin
git worktree add ../fc-wt-<issue> -b issue/<issue>-<slug> origin/master
cd ../fc-wt-<issue>
# edit only your issue's owned paths
git add <paths>
git commit -m "..."      # imperative subject + evidence
git push -u origin issue/<issue>-<slug>
python3 scripts/issueboard.py pr create --head issue/<issue>-<slug> \
  --base master --title "<issue title>" --body-file .github/pull_request_template.md
```

- Agents **do not run checks on their own PR** and do not wait for a build.
  Open the PR, post `READY` with the PR, head commit and evidence, then report
  to the orchestrator.
- If the branch needs new mainline work, merge `origin/master` into it. Never
  rebase, never force-push.
- The orchestrator groups all open PRs for the next **build round**, leaving out
  PRs that may conflict or have unresolved dependencies. It merges the selected
  heads into a `round/<date>` integration branch, opens one round PR against
  the default branch, and dispatches the build on that branch.
- Green round: squash and merge the round PR (multiple commits) or merge it
  (single commit). Then mark every included issue `FIXED`/`status:done`, close
  it, close the individual PRs with a link to the round merge, and delete the
  round and individual branches plus local worktrees.
- Red round: fix on the round branch or the source branch, re-merge, and
  re-dispatch until green. Individual PRs are not built or merged separately.
- The scheduled build runs on the default branch twice a week (Tuesday and
  Thursday) as a safety net; it is not per-commit or per-PR CI.
- Every round has a `[ROUND] <date>` issue (`issueboard.py round`). Before a
  round, run `issueboard.py build budget --days 30`; after a red run, run
  `issueboard.py build report --run <id>` (or let `build-watch.yml` open the
  `[OPS]` issue). A merged `round/*` PR auto-closes its `Closes #N` issues via
  `round-close.yml`; `issueboard.py fixed` is the fallback.
- `issueboard.py protect` sets PR + one review and forbids direct/force pushes.
  GitHub rejects this on a private free-plan repository; in that case the rules
  are process-enforced, not bypassed. Packaging/release is manual opt-in so the
  free Actions allowance is not consumed by every change.

### Roadmap refresh cadence (orchestrator only)

Roadmap and status documents are refreshed in batches, never as part of a
worker task.

- **Trigger.** Count completed jobs — issues closed as fixed — not pull
  requests. After every 10 completed jobs since the last refresh, the main
  orchestrator refreshes the roadmap/status documents in a separate docs-only
  PR. Trigger after the 10th job is merged and before the next batch is
  claimed. If a release is imminent, refresh before the release regardless of
  the counter.
- **Do not count** the roadmap PR itself, blocked or not-planned issues, or
  draft site PRs.
- **Workers stay out.** Workers and subagents must not edit roadmap status
  documents as part of their task. A worker that finds a stale claim reports it
  in its `STATUS`/`READY` comment; the orchestrator batches the correction.
- **Scope.** [`docs/plans/README.md`](docs/plans/README.md),
  [`docs/plans/metadata-scale-plan.md`](docs/plans/metadata-scale-plan.md),
  [`docs/plans/streams-from-start.md`](docs/plans/streams-from-start.md),
  [`docs/gui-parity-roadmap.md`](docs/gui-parity-roadmap.md),
  [`docs/server-usability-roadmap.md`](docs/server-usability-roadmap.md),
  [`docs/gui-parity/README.md`](docs/gui-parity/README.md), [`PARITY.md`](PARITY.md)
  and the current test/evidence counts where they apply.
- **Honesty.** Preserve partial and unsupported items, link each claim to its
  evidence or issue, and never mark work complete without it.
- **PR shape.** The refresh PR is docs-only: no code, workflow or generated
  artefacts. Run `scripts/check-original-prose.sh`,
  `scripts/check-evidence-index.sh`, a relative-link check on the changed
  Markdown and `git diff --check`.
- **Ledger.** The batch ledger lives in
  [`docs/plans/README.md`](docs/plans/README.md#roadmap-refresh-cadence) and
  records batch number, date, completed jobs, PR and commit. Baseline: batch 0,
  2026-12-07, 0.2.0 closeout `#445`, commit `30ce6c8`.

## 5. File ownership and hotspots

Every issue lists `owns` and `off_limits`. One owner per file at a time.

Current hotspots (single writer at a time):

- `Server/src/main.rs`
- `Server/src/lib.rs`
- `Server/src/metadata.rs`
- `Cargo.lock`
- the parity harness and shared docs

If your issue needs a hotspot, coordinate on the issue (`needs:decision`) or
extract the shared interface first. Do not edit a hotspot owned by another
issue, even if the change looks small.

## 6. Build, test and gate

Owner checks are local and targeted only; **agents do not run PR checks**:

```sh
cargo test -p forcecraft <filter>
cargo check -p forcecraft
cargo test -p forcecraft-gui
```

Round/scheduled gate (orchestrator only):

```sh
cargo test --workspace
cargo build --release -p forcecraft --bins
cargo build --release -p forcecraft-gui
./scripts/check-evidence-index.sh
./scripts/parity-client.sh
P4D_BIN=/home/alessio/OpenCodeProjects/p4d/helix-core-server_x86_64/p4d \
  ./scripts/parity-server.sh
```

Baseline for the 0.2.0 release: 1661 workspace tests (server 860, client 231,
GUI 570), client parity 69/69, server parity 81/81. Update the counts when the
suites or matrix grow.

The orchestrator dispatches the round build on the integration branch:

```sh
python3 scripts/issueboard.py build run --ref round/<date> --wait 3600
```

Performance or transfer work adds a before/after measurement and a live check.
Every behavioral claim gets numbered evidence under
`docs/gui-parity/evidence/EV-010/`, named in that directory's `README.md`, and
checked by `scripts/check-evidence-index.sh`.

## 7. Status language

- `[FIXED]` — implemented, committed, pushed and verified at the current HEAD.
- `[PENDING]` — known gap, in-flight work or anything not yet gated.
- Tag list titles and items; verification/measurement sections carry no tag.
- Never present in-flight work as fixed. Distinguish "implemented" from
  "gated and committed".

## 8. Clean-room, original prose and branding

**Compatibility and interoperability are mandatory and legally protected.**
Keep wire messages, command names, field names/order, accepted values and the
short functional strings clients parse. Never remove compatibility to avoid
copying.

**Everything expressive is original ForceCraft prose.** Do not copy vendor help
text, manuals, form headers, dialogs, UI prose, documentation, comments, icons,
stylesheets or translations — not even to win a parity diff. Keep the fields,
change the sentences; if a parity harness needs the reference text, strip or
normalize the comment/help block instead.

- No vendor code, binaries, icons, screenshots, styles or translations.
- Black-box observation only; no decompilation.
- Keep `NOTICE`, `ASSETS.md` and `docs/clean-room.md` current.
- Every new asset needs a provenance row in `ASSETS.md`.
- Before publishing, run the public-release checklist in
  [`docs/release-clean-room.md`](docs/release-clean-room.md), including
  `scripts/scan-release-strings.sh` on every shipped binary.
- Run `scripts/check-original-prose.sh` before opening a PR.

Call the other implementation **reference software/client/server**, not by a
product name in prose. `p4`, `P4*`/`FCC*` environment names and short
compatibility tokens are nominative interoperability references.

Read: [`docs/agents/original-prose.md`](docs/agents/original-prose.md),
[`docs/clean-room.md`](docs/clean-room.md), [`NOTICE`](NOTICE),
[`ASSETS.md`](ASSETS.md).

## 9. Definition of done

- Issue acceptance met, including failure paths and compatibility.
- Tests added/updated; targeted checks and the full gate green.
- Evidence recorded; docs and counts updated.
- PR green, reviewed and merged; no out-of-scope files; no stray processes.
- Issue marked FIXED/`status:done` and closed; remote and local branches/
  worktrees removed.

## 10. Overrides

The user's instructions override this document exactly as stated. Do not
reinterpret an override against older rules or machine capacity; the user owns
issuing further overrides.
