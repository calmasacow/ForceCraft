#!/usr/bin/env python3
"""GitHub issue-board helper for disconnected agents.

Uses the repository's git credential for github.com (or GH_TOKEN/GITHUB_TOKEN)
and the GitHub REST API. It never prints the token.

Typical flow:
    python3 scripts/issueboard.py list
    python3 scripts/issueboard.py show 12
    python3 scripts/issueboard.py claim 12 --branch issue/12-foo --worktree ../fc-wt-12 \
        --plan "..." --eta "2026-12-05" --assign   # GitHub issue status -> Todo
    python3 scripts/issueboard.py status 12 --body "done: ..."  # -> In progress
    python3 scripts/issueboard.py unclaim 12 --reason "..."      # -> Todo
    python3 scripts/issueboard.py blocked 12 --reason "needs #9" --needs "#9"
    python3 scripts/issueboard.py ready 12 --pr 34 --evidence docs/...
    python3 scripts/issueboard.py close 12
"""

from __future__ import annotations

import argparse
import json
import os
import re
import datetime
from concurrent.futures import ThreadPoolExecutor
import subprocess
import sys
import time
from functools import lru_cache
import urllib.error
import urllib.parse
import urllib.request

API = "https://api.github.com"


@lru_cache(maxsize=1)
def token() -> str:
    for name in ("GH_TOKEN", "GITHUB_TOKEN"):
        value = os.environ.get(name)
        if value:
            return value
    env = dict(os.environ)
    env["GIT_TERMINAL_PROMPT"] = "0"
    proc = subprocess.run(
        ["git", "credential", "fill"],
        input="protocol=https\nhost=github.com\n\n",
        text=True,
        capture_output=True,
        env=env,
    )
    for line in proc.stdout.splitlines():
        if line.startswith("password="):
            return line.split("=", 1)[1]
    raise SystemExit("issueboard: no GitHub token; set GH_TOKEN or configure git credentials")


def repo() -> str:
    explicit = os.environ.get("GH_REPO")
    if explicit:
        return explicit
    proc = subprocess.run(
        ["git", "remote", "get-url", "origin"], text=True, capture_output=True
    )
    url = proc.stdout.strip()
    match = re.search(r"github\.com[:/]([^/]+)/([^/\s]+?)(?:\.git)?$", url)
    if not match:
        raise SystemExit(f"issueboard: cannot parse GitHub repo from {url!r}")
    return f"{match.group(1)}/{match.group(2)}"


class ApiError(SystemExit):
    """An HTTP error that callers may inspect without losing the exit status."""


def request(method: str, path: str, data: dict | None = None, allow_missing: bool = False):
    body = json.dumps(data).encode() if data is not None else None
    req = urllib.request.Request(
        API + path,
        data=body,
        method=method,
        headers={
            "Authorization": f"token {token()}",
            "Accept": "application/vnd.github+json",
            "Content-Type": "application/json",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "forcecraft-issueboard",
        },
    )
    try:
        with urllib.request.urlopen(req) as response:
            payload = response.read()
            return json.loads(payload) if payload else None
    except urllib.error.HTTPError as error:
        detail = error.read().decode(errors="replace")
        if allow_missing and (
            error.code == 404
            or (error.code == 422 and "Reference does not exist" in detail)
        ):
            return None
        raise ApiError(f"{method} {path}: HTTP {error.code}: {detail[:600]}")


def label_names(issue: dict) -> list[str]:
    return [label["name"] for label in issue.get("labels", [])]


def print_issue(issue: dict) -> None:
    labels = ",".join(label_names(issue)) or "-"
    print(f"#{issue['number']:>4} [{issue['state']}] {labels}  {issue['title']}")


def body_from(args) -> str:
    if getattr(args, "body_file", None):
        with open(args.body_file, encoding="utf-8") as handle:
            return handle.read()
    return getattr(args, "body", None) or ""


def add_labels(repo_name: str, number: int, labels: list[str]) -> None:
    if labels:
        request("POST", f"/repos/{repo_name}/issues/{number}/labels", {"labels": labels})


def remove_label(repo_name: str, number: int, label: str) -> None:
    request(
        "DELETE",
        f"/repos/{repo_name}/issues/{number}/labels/{urllib.parse.quote(label)}",
        allow_missing=True,
    )


def comment(repo_name: str, number: int, text: str) -> None:
    request("POST", f"/repos/{repo_name}/issues/{number}/comments", {"body": text})


def set_issue_status(repo_name: str, number: int, status: str) -> None:
    """Set the GitHub issue UI Status (Backlog, Todo, In progress, In review, Done...)."""
    request("PATCH", f"/repos/{repo_name}/issues/{number}", {"status": status})


def milestone_number(repo_name: str, title: str | None) -> int | None:
    if not title:
        return None
    for milestone in request("GET", f"/repos/{repo_name}/milestones?state=all"):
        if milestone["title"] == title:
            return milestone["number"]
    raise SystemExit(f"issueboard: milestone {title!r} not found; run setup")


def setup(repo_name: str) -> None:
    labels = {
        "area:metadata": "1D76DB", "area:store": "1D76DB", "area:read": "1D76DB",
        "area:write": "1D76DB", "area:listings": "1D76DB", "area:proxy": "5319E7",
        "area:replication": "5319E7", "area:gui": "5319E7", "area:docs": "5319E7",
        "area:security": "D93F0B", "area:protocol": "5319E7",
        "kind:epic": "6F42C1", "kind:task": "0E8A16", "kind:spike": "FBCA04",
        "kind:bug": "D73A4A",
        "status:todo": "EDEDED", "status:claimed": "FBCA04",
        "status:in-progress": "1D76DB", "status:blocked": "D93F0B",
        "status:review": "6F42C1", "status:done": "0E8A16", "status:stale": "808080",
        "priority:P0": "B60205", "priority:P1": "D93F0B", "priority:P2": "FBCA04",
        "priority:P3": "C2E0C6",
        "hotspot:main": "D93F0B", "hotspot:metadata": "D93F0B", "hotspot:lib": "D93F0B",
        "needs:gate": "FBCA04", "needs:decision": "FBCA04", "needs:design": "FBCA04",
        "ci:green": "0E8A16", "ci:red": "B60205", "ci:pending": "FBCA04",
        "ready-for-group": "6F42C1", "merge-group": "5319E7",
        "clean-room": "5319E7", "security": "D93F0B", "compat": "5319E7",
    }
    existing = {
        label["name"]
        for label in request("GET", f"/repos/{repo_name}/labels?per_page=100")
    }
    for name, color in labels.items():
        if name in existing:
            continue
        request("POST", f"/repos/{repo_name}/labels", {"name": name, "color": color})
    milestones = {m["title"] for m in request("GET", f"/repos/{repo_name}/milestones?state=all")}
    if "Metadata scale" not in milestones:
        request("POST", f"/repos/{repo_name}/milestones", {"title": "Metadata scale"})
    print("issueboard: labels/milestone ready")


def default_branch(repo_name: str) -> str:
    return request("GET", f"/repos/{repo_name}")["default_branch"]


def pr_check_state(repo_name: str, pr: dict):
    sha = pr["head"]["sha"]
    runs = request("GET", f"/repos/{repo_name}/commits/{sha}/check-runs?per_page=100")
    combined = request("GET", f"/repos/{repo_name}/commits/{sha}/status")
    red, pending, green = [], [], []
    for run in runs.get("check_runs", []):
        name = run.get("name") or "check"
        state = run.get("status") or "unknown"
        conclusion = run.get("conclusion")
        if state != "completed":
            pending.append(f"{name}: {state}")
        elif conclusion in ("success", "neutral", "skipped"):
            green.append(f"{name}: {conclusion}")
        else:
            detail = ""
            run_id = run.get("id")
            if run_id:
                annotations = request(
                    "GET", f"/repos/{repo_name}/check-runs/{run_id}/annotations"
                )
                if annotations:
                    detail = f" — {annotations[0].get('message', '')}"
            red.append(f"{name}: {conclusion}{detail}")
    statuses = combined.get("statuses") or []
    if statuses:
        state = combined.get("state") or "pending"
        if state == "success":
            green.append("combined status: success")
        elif state in ("failure", "error"):
            red.append(f"combined status: {state}")
        else:
            pending.append(f"combined status: {state}")
    if not runs.get("check_runs") and not statuses:
        pending.append("no CI checks found for the PR head")
    return red, pending, green


def cmd_pr_create(repo_name: str, args) -> None:
    payload = {
        "title": args.title,
        "head": args.head,
        "base": args.base or default_branch(repo_name),
        "body": body_from(args),
    }
    if args.draft:
        payload["draft"] = True
    pr = request("POST", f"/repos/{repo_name}/pulls", payload)
    print(f"PR #{pr['number']} {pr['html_url']}")
    return 0


def cmd_pr_checks(repo_name: str, args) -> int:
    pr = request("GET", f"/repos/{repo_name}/pulls/{args.number}")
    if pr.get("merged"):
        print(f"PR #{args.number} is already merged")
        return 0
    deadline = time.time() + args.wait
    while True:
        red, pending, green = pr_check_state(repo_name, pr)
        for line in green:
            print(f"PASS {line}")
        for line in pending:
            print(f"PENDING {line}")
        for line in red:
            print(f"FAIL {line}")
        if red:
            return 1
        if not pending:
            return 0
        if args.wait <= 0 or time.time() >= deadline:
            return 2
        print(f"waiting for checks ({int(deadline - time.time())}s left)...")
        time.sleep(10)


def cmd_pr_merge(repo_name: str, args) -> None:
    pr = request("GET", f"/repos/{repo_name}/pulls/{args.number}")
    if pr.get("merged"):
        print(f"PR #{args.number} is already merged")
        return 0
    if pr.get("state") != "open":
        print(f"issueboard: PR #{args.number} is {pr.get('state')}", file=sys.stderr)
        raise SystemExit(1)
    commits = request("GET", f"/repos/{repo_name}/pulls/{args.number}/commits?per_page=100")
    method = args.method
    if method == "auto":
        method = "squash" if len(commits) > 1 else "merge"
    result = request(
        "PUT",
        f"/repos/{repo_name}/pulls/{args.number}/merge",
        {"merge_method": method},
    )
    if not result.get("merged"):
        print(f"issueboard: merge failed: {result.get('message')}", file=sys.stderr)
        raise SystemExit(1)
    print(f"merged PR #{args.number} with {method}: {result.get('sha')}")
    if args.delete_branch:
        branch = pr["head"]["ref"]
        request(
            "DELETE",
            f"/repos/{repo_name}/git/refs/heads/{urllib.parse.quote(branch, safe='/')}",
            allow_missing=True,
        )
        print(f"deleted remote branch {branch}")
    return 0


def cmd_fixed(repo_name: str, args) -> None:
    text = "FIXED"
    if getattr(args, "pr", None):
        text += f"\nPR #{args.pr}"
    extra = body_from(args)
    if extra:
        text += "\n" + extra
    comment(repo_name, args.number, text)
    for label in ("status:review", "status:in-progress", "status:claimed", "status:blocked"):
        remove_label(repo_name, args.number, label)
    add_labels(repo_name, args.number, ["status:done"])
    request("PATCH", f"/repos/{repo_name}/issues/{args.number}", {"state": "closed"})
    print(f"issueboard: fixed and closed #{args.number}")
    if args.delete_branch:
        request(
            "DELETE",
            f"/repos/{repo_name}/git/refs/heads/{urllib.parse.quote(args.delete_branch, safe='/')}",
            allow_missing=True,
        )
        print(f"issueboard: deleted remote branch {args.delete_branch}")
    # Remove the worktree first: a branch checked out in a worktree cannot be
    # deleted. Preserve a dirty worktree and report it instead of forcing.
    if args.worktree:
        result = subprocess.run(
            ["git", "worktree", "remove", args.worktree],
            text=True,
            capture_output=True,
            check=False,
        )
        if result.returncode != 0:
            print(
                f"issueboard: could not remove worktree {args.worktree}: "
                f"{result.stderr.strip()}",
                file=sys.stderr,
            )
        subprocess.run(["git", "worktree", "prune"], check=False)
    if args.local_branch:
        current = subprocess.run(
            ["git", "rev-parse", "--abbrev-ref", "HEAD"], text=True, capture_output=True
        ).stdout.strip()
        if current == args.local_branch:
            print(
                f"issueboard: not deleting the checked-out local branch {args.local_branch}; "
                "switch to the default branch first",
                file=sys.stderr,
            )
        else:
            result = subprocess.run(
                ["git", "branch", "-D", args.local_branch],
                text=True,
                capture_output=True,
                check=False,
            )
            if result.returncode != 0:
                print(
                    f"issueboard: could not delete local branch {args.local_branch}: "
                    f"{result.stderr.strip()}",
                    file=sys.stderr,
                )
    return 0


def cmd_build_run(repo_name: str, args) -> int:
    start = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(seconds=5)
    request(
        "POST",
        f"/repos/{repo_name}/actions/workflows/build.yaml/dispatches",
        {
            "ref": args.ref,
            "inputs": {
                "packaging": "true" if (args.packaging or args.release) else "false",
                "release": "true" if args.release else "false",
            },
        },
    )
    print(f"dispatched build.yaml on {args.ref}")
    if args.wait <= 0:
        return 0
    deadline = time.time() + args.wait
    while True:
        runs = request(
            "GET",
            f"/repos/{repo_name}/actions/runs?branch={urllib.parse.quote(args.ref, safe='/')}"
            "&event=workflow_dispatch&per_page=10",
        )
        candidates = []
        for run in runs.get("workflow_runs", []):
            try:
                created = datetime.datetime.fromisoformat(
                    run["created_at"].replace("Z", "+00:00")
                )
            except (KeyError, ValueError):
                continue
            if created >= start:
                candidates.append(run)
        if candidates:
            run = max(candidates, key=lambda item: item["created_at"])
            print(f"run {run['id']} {run['status']} {run['conclusion']} {run['html_url']}")
            if run["status"] == "completed":
                return 0 if run["conclusion"] == "success" else 1
        if time.time() >= deadline:
            print("build did not complete before the wait deadline")
            return 2
        time.sleep(10)


def find_open_issue(repo_name: str, title: str) -> int | None:
    query = urllib.parse.quote(f'repo:{repo_name} is:issue is:open in:title "{title}"')
    found = request("GET", f"/search/issues?q={query}&per_page=20")
    for item in found.get("items", []):
        if item.get("title") == title:
            return item["number"]
    return None


def cmd_build_report(repo_name: str, args) -> int:
    run = request("GET", f"/repos/{repo_name}/actions/runs/{args.run}")
    print(f"run {run['id']} {run['status']} {run['conclusion']} {run['html_url']}")
    if run["status"] != "completed":
        print("issueboard: run has not completed yet", file=sys.stderr)
        return 2
    if run["conclusion"] == "success":
        print("issueboard: build is green; no OPS issue needed")
        return 0
    title = args.title or "[OPS] Scheduled build failed"
    existing = find_open_issue(repo_name, title)
    body = (
        f"## Impact\n\nThe `{run.get('name', 'Build')}` run failed.\n\n"
        f"- Run: {run['html_url']}\n"
        f"- Branch: `{run.get('head_branch')}`\n"
        f"- Event: `{run.get('event')}`\n"
        f"- Conclusion: `{run['conclusion']}`\n\n"
        "## Required\n\nFix the failure in the next build round (or a hotfix\n"
        "round). Do not rewrite the default branch; revert forward if needed.\n"
    )
    if existing:
        comment(repo_name, existing, f"Still failing: {run['html_url']}")
        print(f"issueboard: updated OPS issue #{existing}")
    else:
        issue = request(
            "POST",
            f"/repos/{repo_name}/issues",
            {
                "title": title,
                "body": body,
                "labels": ["kind:bug", "status:blocked", "priority:P0"],
            },
        )
        print_issue(issue)
    return 1


def cmd_round_create(repo_name: str, args) -> None:
    included = [x.strip() for x in (args.included or "").split(",") if x.strip()]
    deferred = args.defer or []
    lines = [
        f"## Build round {args.date}",
        "",
        f"- Round branch: `round/{args.date}`",
        "- Included PRs: " + (", ".join(f"#{n}" for n in included) or "—"),
    ]
    for item in deferred:
        number, _, reason = item.partition(":")
        lines.append(f"- Deferred: #{number.strip()} — {reason.strip() or 'dependency/conflict'}")
    lines += [
        "",
        "## Gate",
        "",
        "```sh",
        f"python3 scripts/issueboard.py build run --ref round/{args.date} --wait 3600",
        "```",
        "",
        "## Close",
        "",
        "After a green round, list every included issue with `Closes #N` in the",
        "round PR body; the round-close workflow marks them FIXED and closes them.",
    ]
    if args.body:
        lines += ["", args.body]
    title = f"[ROUND] {args.date}"
    payload = {
        "title": title,
        "body": "\n".join(lines),
        "labels": ["kind:task", "status:in-progress", "priority:P0", "needs:gate", "merge-group"],
    }
    milestone = milestone_number(repo_name, args.milestone) if args.milestone else None
    if milestone:
        payload["milestone"] = milestone
    issue = request("POST", f"/repos/{repo_name}/issues", payload)
    print_issue(issue)
    return 0


def cmd_protect(repo_name: str, args) -> None:
    branch = args.branch or default_branch(repo_name)
    payload = {
        "required_status_checks": None,
        "enforce_admins": bool(args.enforce_admins),
        "required_pull_request_reviews": {
            "dismiss_stale_reviews": True,
            "require_code_owner_reviews": False,
            "required_approving_review_count": 1,
        },
        "restrictions": None,
        "required_linear_history": False,
        "allow_force_pushes": False,
        "allow_deletions": False,
        "required_conversation_resolution": True,
    }
    try:
        request(
            "PUT",
            f"/repos/{repo_name}/branches/{urllib.parse.quote(branch, safe='')}/protection",
            payload,
        )
    except ApiError as exc:
        text = str(exc)
        if "GitHub Pro" in text or "make this repository public" in text:
            print(
                "issueboard: server-side protection is unavailable on this plan "
                "(private repository, free plan). The same rules remain "
                "process-enforced in AGENTS.md.",
                file=sys.stderr,
            )
            return 3
        raise
    print(
        f"issueboard: protected {branch}: PR + 1 review, no direct/force push, "
        "no required per-PR CI; admins "
        + ("are enforced" if args.enforce_admins else "may merge without review")
    )
    return 0


def cmd_build_budget(repo_name: str, args) -> int:
    since = (
        datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=args.days)
    ).strftime("%Y-%m-%d")
    items = []
    page = 1
    while True:
        batch = request(
            "GET",
            f"/repos/{repo_name}/actions/runs?created=%3E%3D{since}&per_page=100&page={page}",
        )
        page_items = batch.get("workflow_runs", [])
        items.extend(page_items)
        if len(page_items) < 100:
            break
        page += 1

    def run_minutes(run: dict) -> int:
        jobs = request(
            "GET", f"/repos/{repo_name}/actions/runs/{run['id']}/jobs?per_page=100"
        )
        minutes = 0
        for job in jobs.get("jobs", []):
            started = job.get("started_at")
            completed = job.get("completed_at")
            if not started or not completed:
                continue
            try:
                begin = datetime.datetime.fromisoformat(started.replace("Z", "+00:00"))
                end = datetime.datetime.fromisoformat(completed.replace("Z", "+00:00"))
            except ValueError:
                continue
            seconds = max(0, int((end - begin).total_seconds()))
            minutes += max(1, (seconds + 59) // 60)
        return minutes

    with ThreadPoolExecutor(max_workers=8) as pool:
        total = sum(pool.map(run_minutes, items))
    runs = len(items)
    budget = args.budget or int(os.environ.get("FORCECRAFT_BUILD_BUDGET_MINUTES", "2000"))
    percent = (total / budget * 100) if budget else 0
    print(f"builds: {runs} runs, estimated {total} job-minutes in the last {args.days} days")
    print(f"budget: {budget} minutes ({percent:.0f}% used, {max(0, budget - total)} left)")
    if total > budget:
        print("WARNING: estimated usage is over the configured free budget")
        return 1
    if percent >= 80:
        print("WARNING: estimated usage is at or above 80% of the free budget")
    return 0


def cmd_build_status(repo_name: str, args) -> int:
    run = request("GET", f"/repos/{repo_name}/actions/runs/{args.run}")
    print(f"run {run['id']} {run['status']} {run['conclusion']} {run['html_url']}")
    if run["status"] != "completed":
        return 2
    return 0 if run["conclusion"] == "success" else 1


def cmd_list(repo_name: str, args) -> None:
    state = args.state
    issues = request("GET", f"/repos/{repo_name}/issues?state={state}&per_page=100")
    if not issues:
        print("(no issues)")
        return
    for issue in issues:
        print_issue(issue)


def cmd_show(repo_name: str, args) -> None:
    issue = request("GET", f"/repos/{repo_name}/issues/{args.number}")
    print(f"#{issue['number']} {issue['title']}")
    print(f"state: {issue['state']}  labels: {', '.join(label_names(issue)) or '-'}")
    print(f"assignees: {', '.join(a['login'] for a in issue.get('assignees', [])) or '-'}")
    print()
    print(issue.get("body") or "")
    comments = request("GET", f"/repos/{repo_name}/issues/{args.number}/comments?per_page=100")
    for item in comments:
        print(f"\n--- {item['user']['login']} ---\n{item.get('body') or ''}")


def cmd_create(repo_name: str, args) -> None:
    payload = {
        "title": args.title,
        "body": body_from(args),
        "labels": [label for label in (args.label or [])],
    }
    milestone = milestone_number(repo_name, args.milestone)
    if milestone:
        payload["milestone"] = milestone
    issue = request("POST", f"/repos/{repo_name}/issues", payload)
    print_issue(issue)


def cmd_comment(repo_name: str, args) -> None:
    comment(repo_name, args.number, body_from(args))
    print(f"issueboard: commented on #{args.number}")


def cmd_claim(repo_name: str, args) -> None:
    owner = args.owner or os.environ.get("GH_OWNER") or "unassigned"
    text = (
        "CLAIM\n"
        f"owner: {owner}\n"
        f"branch: {args.branch or '-'}\n"
        f"worktree: {args.worktree or '-'}\n"
        f"plan: {args.plan or '-'}\n"
        f"eta: {args.eta or '-'}\n"
        "gate: targeted now; full gate on PR"
    )
    comment(repo_name, args.number, text)
    remove_label(repo_name, args.number, "status:todo")
    add_labels(repo_name, args.number, ["status:claimed"])
    if args.assign:
        me = request("GET", "/user")["login"]
        request("POST", f"/repos/{repo_name}/issues/{args.number}/assignees", {"assignees": [me]})
    set_issue_status(repo_name, args.number, "Todo")
    print(f"issueboard: claimed #{args.number} (status Todo)")


def cmd_status(repo_name: str, args) -> None:
    comment(repo_name, args.number, "STATUS\n" + body_from(args))
    remove_label(repo_name, args.number, "status:claimed")
    remove_label(repo_name, args.number, "status:blocked")
    add_labels(repo_name, args.number, ["status:in-progress"])
    set_issue_status(repo_name, args.number, "In progress")


def cmd_unclaim(repo_name: str, args) -> None:
    text = "UNCLAIM\nreason: " + (args.reason or "-") + "\n"
    comment(repo_name, args.number, text)
    for label in ("status:claimed", "status:in-progress", "status:blocked", "status:review"):
        remove_label(repo_name, args.number, label)
    add_labels(repo_name, args.number, ["status:todo"])
    set_issue_status(repo_name, args.number, "Todo")
    if args.unassign:
        me = request("GET", "/user")["login"]
        request(
            "DELETE",
            f"/repos/{repo_name}/issues/{args.number}/assignees/{urllib.parse.quote(me)}",
            allow_missing=True,
        )
    print(f"issueboard: unclaimed #{args.number} (status Todo)")


def cmd_blocked(repo_name: str, args) -> None:
    text = f"BLOCKED\nreason: {args.reason}\nneeds: {args.needs or '-'}\n" + body_from(args)
    comment(repo_name, args.number, text)
    for label in ("status:claimed", "status:in-progress", "status:review"):
        remove_label(repo_name, args.number, label)
    add_labels(repo_name, args.number, ["status:blocked"])


def cmd_ready(repo_name: str, args) -> None:
    text = (
        "READY\n"
        f"pr: {args.pr or '-'}\n"
        f"commit: {args.commit or '-'}\n"
        f"evidence: {args.evidence or '-'}\n"
        + body_from(args)
    )
    comment(repo_name, args.number, text)
    remove_label(repo_name, args.number, "status:in-progress")
    remove_label(repo_name, args.number, "status:blocked")
    add_labels(repo_name, args.number, ["status:review"])
    set_issue_status(repo_name, args.number, "In review")


def cmd_label(repo_name: str, args) -> None:
    add_labels(repo_name, args.number, [x for x in (args.add or "").split(",") if x])
    for label in (args.remove or "").split(","):
        if label:
            remove_label(repo_name, args.number, label)


def cmd_close(repo_name: str, args) -> None:
    if args.body or args.body_file:
        comment(repo_name, args.number, body_from(args))
    request("PATCH", f"/repos/{repo_name}/issues/{args.number}", {"state": "closed"})
    print(f"issueboard: closed #{args.number}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--repo", help="owner/repo (default: origin)")
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("setup", help="create the recommended labels/milestone")
    p.set_defaults(func=lambda r, a: setup(r))

    p = sub.add_parser("list", help="list issues")
    p.add_argument("--state", choices=["open", "closed", "all"], default="open")
    p.set_defaults(func=cmd_list)

    p = sub.add_parser("show", help="show an issue and its comments")
    p.add_argument("number", type=int)
    p.set_defaults(func=cmd_show)

    p = sub.add_parser("create", help="create an issue")
    p.add_argument("--title", required=True)
    p.add_argument("--body")
    p.add_argument("--body-file")
    p.add_argument("--label", action="append")
    p.add_argument("--milestone")
    p.set_defaults(func=cmd_create)

    p = sub.add_parser("comment", help="post a comment")
    p.add_argument("number", type=int)
    p.add_argument("--body")
    p.add_argument("--body-file")
    p.set_defaults(func=cmd_comment)

    p = sub.add_parser("claim", help="post CLAIM, mark status:claimed and issue status Todo")
    p.add_argument("number", type=int)
    p.add_argument("--owner")
    p.add_argument("--branch")
    p.add_argument("--worktree")
    p.add_argument("--plan")
    p.add_argument("--eta")
    p.add_argument("--assign", action="store_true")
    p.set_defaults(func=cmd_claim)

    p = sub.add_parser("unclaim", help="post UNCLAIM and return issue status to Todo")
    p.add_argument("number", type=int)
    p.add_argument("--reason", default="claim released")
    p.add_argument("--unassign", action="store_true")
    p.set_defaults(func=cmd_unclaim)

    p = sub.add_parser("status", help="post STATUS and set issue status In progress")
    p.add_argument("number", type=int)
    p.add_argument("--body")
    p.add_argument("--body-file")
    p.set_defaults(func=cmd_status)

    p = sub.add_parser("blocked", help="post BLOCKED and add status:blocked")
    p.add_argument("number", type=int)
    p.add_argument("--reason", required=True)
    p.add_argument("--needs")
    p.add_argument("--body")
    p.add_argument("--body-file")
    p.set_defaults(func=cmd_blocked)

    p = sub.add_parser("ready", help="post READY and set issue status In review")
    p.add_argument("number", type=int)
    p.add_argument("--pr")
    p.add_argument("--commit")
    p.add_argument("--evidence")
    p.add_argument("--body")
    p.add_argument("--body-file")
    p.set_defaults(func=cmd_ready)

    pr = sub.add_parser("pr", help="create/check/merge pull requests")
    pr_sub = pr.add_subparsers(dest="pr_command", required=True)
    p = pr_sub.add_parser("create", help="open a PR from a pushed branch")
    p.add_argument("--head", required=True)
    p.add_argument("--base")
    p.add_argument("--title", required=True)
    p.add_argument("--body")
    p.add_argument("--body-file")
    p.add_argument("--draft", action="store_true")
    p.set_defaults(func=cmd_pr_create)
    p = pr_sub.add_parser("checks", help="show build checks; exit 0 green, 1 red, 2 pending")
    p.add_argument("number", type=int)
    p.add_argument("--wait", type=int, default=0, help="seconds to wait for pending checks")
    p.set_defaults(func=cmd_pr_checks)
    p = pr_sub.add_parser("merge", help="merge a green PR (orchestrator only)")
    p.add_argument("number", type=int)
    p.add_argument("--method", choices=["auto", "squash", "merge"], default="auto")
    p.add_argument("--delete-branch", action="store_true")
    p.set_defaults(func=cmd_pr_merge)

    build = sub.add_parser("build", help="dispatch or inspect the scheduled build")
    build_sub = build.add_subparsers(dest="build_command", required=True)
    p = build_sub.add_parser("run", help="dispatch build.yaml on a branch (round)")
    p.add_argument("--ref", required=True)
    p.add_argument("--packaging", action="store_true", help="build the release tarball")
    p.add_argument(
        "--release",
        action="store_true",
        help="publish the tarball as a release (implies --packaging)",
    )
    p.add_argument("--wait", type=int, default=0, help="seconds to wait for completion")
    p.set_defaults(func=cmd_build_run)
    p = build_sub.add_parser("status", help="inspect one workflow run")
    p.add_argument("--run", type=int, required=True)
    p.set_defaults(func=cmd_build_status)
    p = build_sub.add_parser("report", help="open/update an OPS issue for a failed run")
    p.add_argument("--run", type=int, required=True)
    p.add_argument("--title")
    p.set_defaults(func=cmd_build_report)
    p = build_sub.add_parser("budget", help="estimate free-allowance usage")
    p.add_argument("--days", type=int, default=7)
    p.add_argument("--budget", type=int, help="minutes (default FORCECRAFT_BUILD_BUDGET_MINUTES or 1800)")
    p.set_defaults(func=cmd_build_budget)

    p = sub.add_parser("round", help="create a build-round tracking issue")
    p.add_argument("--date", required=True)
    p.add_argument("--included", help="comma-separated PR numbers")
    p.add_argument("--defer", action="append", metavar="PR:REASON")
    p.add_argument("--body")
    p.add_argument("--milestone")
    p.set_defaults(func=cmd_round_create)

    p = sub.add_parser("protect", help="protect the default branch (PR + review, no force push)")
    p.add_argument("--branch")
    p.add_argument(
        "--enforce-admins",
        action="store_true",
        help="also require review for admins (deadlocks a single-owner repo)",
    )
    p.set_defaults(func=cmd_protect)

    p = sub.add_parser("fixed", help="comment FIXED, mark done, close and clean up")
    p.add_argument("number", type=int)
    p.add_argument("--pr", type=int)
    p.add_argument("--body")
    p.add_argument("--body-file")
    p.add_argument("--delete-branch", metavar="REMOTE_BRANCH")
    p.add_argument("--local-branch", metavar="LOCAL_BRANCH")
    p.add_argument("--worktree", metavar="PATH")
    p.set_defaults(func=cmd_fixed)

    p = sub.add_parser("label", help="add/remove labels")
    p.add_argument("number", type=int)
    p.add_argument("--add")
    p.add_argument("--remove")
    p.set_defaults(func=cmd_label)

    p = sub.add_parser("close", help="close an issue, optionally with a comment")
    p.add_argument("number", type=int)
    p.add_argument("--body")
    p.add_argument("--body-file")
    p.set_defaults(func=cmd_close)

    args = parser.parse_args()
    repo_name = args.repo or repo()
    result = args.func(repo_name, args)
    return result if isinstance(result, int) else 0


if __name__ == "__main__":
    raise SystemExit(main())
