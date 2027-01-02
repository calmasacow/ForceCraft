# Decision 0016 — Trusted workspace root for writes from a subfolder

Status: accepted, 2027-01-01. Issue: #55. Related: #748.
Supersedes no earlier record.

## 1. Question

When `revert` or `sync` runs from a subfolder, the server may send a file
whose path is elsewhere in the same workspace. Where may the client get a
trusted workspace root so that it can allow that write without trusting a
server-supplied path?

## 2. What existed today

- The client limited server-requested writes to the current folder. Running
  `revert` from `a/` on `//depot/b/y` closed the file on the server and then
  refused to restore it on disk; `sync -f //...` from a subfolder failed the
  same way.
- The refusal protects against a server writing outside the workspace. The
  workspace root cannot simply be taken from the server's reply.
- A client may have a `P4CONFIG` file above the current folder that names the
  workspace client.

## 3. Options

### A. Trust the nearest P4CONFIG above the current folder (chosen)

Read the nearest `P4CONFIG` file above the current folder, only if it sets
`P4CLIENT`, and stop before the home folder or anything above it. The root
comes from local configuration and the local workspace lookup, never from a
server-supplied path. A workspace without such a file keeps today's
current-folder limit and refusal.

Complexity: small, client-side path policy only. Failure modes: a workspace
without a configured `P4CONFIG` still cannot write outside the current folder
from a subfolder; an untrusted config file in an unrelated parent does not
extend the limit because the search stops at the home folder.

### B. Trust the root the server reports

Works in every workspace, including those without a config file, but a
hostile server could name any folder as the workspace root and write there.
This defeats the check's purpose.

### C. Keep the limit and refuse on the server first

`revert` would refuse before closing a file the client cannot restore, and
`sync` would refuse before sending a delete. This avoids an inconsistent
server-side open state but still prevents the common subfolder workflow from
working. It remains the fallback when no trusted root is available.

## 4. Decision

- Adopt option A: a client may extend the write boundary to the local
  workspace root only when the nearest `P4CONFIG` above the current folder,
  below the home folder, sets `P4CLIENT` and that workspace maps to the target
  path.
- Do not use a server-reported root, and do not read above the home folder.
- Workspaces without that local configuration retain the current-folder limit
  and the existing explicit refusal, which names the workspace root.
- This server-side issue records the decision only. The client policy change
  is in `Client/src/session.rs`, which is outside issue #748's owned paths;
  the server's refusal and path behavior stay unchanged until that follow-up
  lands.

## 5. Consequences

- The decision is durable without relaxing the server-trust boundary.
- A future client change needs tests for a configured root, a missing config,
  a home-folder config, a config without `P4CLIENT`, and a target outside the
  workspace.
- Until then `revert` and `sync` from a subfolder keep the documented refusal
  rather than silently writing outside the current folder.
- Done in `fcc` on 2027-01-02 with those tests. The folder of the settings file is
  the limit, since the workspace root itself is known only from the server. A
  `P4PORT` line in that file has to name the server in use.
