# Decision 0017 — Depot-name escaping for `@`, `#`, `%` and `*`

Status: accepted, 2027-01-01. Issue: #146. Related: #748 and decision 0015.
Supersedes no earlier record.

## 1. Question

A workspace file name can contain the revision and pattern characters `@`,
`#`, `%` and `*`. How should the server store and map such names so that
they cannot be mistaken for revision selectors or wildcards, while existing
files already stored under raw names remain reachable?

## 2. What existed today

- ForceCraft stored a new file under its raw local name (for example
  `//depot/a@b`). The name then collided with revision parsing: a later
  `files //depot/a@b` treated `@b` as a revision selector, and a foreign
  client could not address it without a workaround.
- The reference server was probed on a disposable root. It stores those four
  characters as uppercase percent escapes, percent first:

  | Character | Depot spelling |
  | --- | --- |
  | `%` | `%25` |
  | `@` | `%40` |
  | `#` | `%23` |
  | `*` | `%2A` |

- The workspace copy stays unescaped: `special/a@b.txt` is displayed in
  `clientFile`, `have`, `where` and sync output as the local name `a@b.txt`,
  while depot listings, `files`, `describe`, `fstat depotFile`, `print`,
  `annotate`, `grep`, `changes` and `filelog` show `%40` in the depot path.
- The reference client refuses `add` of such a name without `-f` with the
  two-line wildcard refusal and stores the escaped name with `-f`. A path
  query targets the escaped depot spelling (`//depot/special/a%40b.txt`);
  `%2A` is the literal `*` spelling, not a wildcard.
- Files already stored by older ForceCraft servers may contain the raw
  characters in their depot path.

## 3. Options

### A. Encode on add, decode only for workspace paths (chosen)

Complexity: small and server-side. On add and reconcile-add, map the workspace
path through the cwd and view to a depot path, then escape `%` first and `@`,
`#` and `*` only in the depot-relative portion. Keep all stored depot names
and depot-facing replies encoded. Record every path this server escaped in a
persisted `escaped_paths` state marker; when mapping a marked depot path to a
local workspace path, decode only those four `%XX` sequences in one pass.
Unmarked depot paths are legacy raw names and keep their raw local spelling.
Query patterns match against encoded depot names, so wildcard matching is
unaffected and literal names can be named with `%XX`. Existing raw names are
not rewritten; known-path split logic keeps them addressable.

Failure modes: a name whose text already looks like `%40` is escaped again
(`%2540`) so distinct local names never collide in the depot. A legacy raw
name can spell the same string as a new escaped name (`a@b` locally becomes
`//depot/a%40b`, which an old server could already hold as a raw `%40` name);
add refuses the existing tracked file rather than overwriting it, and a raw
legacy `@`/`#` spelling is checked as the same collision. Depot paths in
queries must use the escaped spelling for a new file; a raw local path with
`@` or `#` is still read as a revision specifier, as on the reference.

### B. Leave names raw and teach the parser to prefer literal names

Complexity: every command, wildcard matcher, revision splitter and error
message needs ambiguity rules. It still differs from the reference depot
spelling, and a name can remain ambiguous between a file and a selector.

Failure modes: accidental widening of wildcard matches and queries whose
meaning depends on what files happen to exist.

### C. Migrate raw names in place

Complexity: rewriting every stored file path, history, label, open, credit,
have row, shelf and archive reference is a storage migration and can break
clients holding old names.

Failure modes: a partial or interrupted migration leaves two names for one
file; existing references stop resolving.

## 4. Decision

- Store new names escaped with uppercase `%25`, `%40`, `%23` and `%2A` in the
  depot, with `%` escaped first, after mapping the local path to its depot
  path so workspace-root path components are never escaped as file names.
  Record the resulting depot paths in the persisted `escaped_paths` state
  marker (absent in older snapshots means no paths are marked).
- Keep depot listings and depot-facing fields encoded; for marked paths map
  `%XX` back to the original characters for local workspace paths
  (`clientFile`, `have`, `where` local path, sync/create/delete paths) in a
  single decoding pass. Unmarked legacy raw names keep their raw `%XX` local
  spelling and are not rewritten.
- Preserve the reference refusal for a reference client adding such a name
  without `-f`, and for foreign `status`/`reconcile` without `-f` (`553917093`
  "can't reconcile filename with wildcards ... Use -f to force reconcile.");
  `status`/`reconcile` accept `-f` to allow the escaped add. ForceCraft's own
  client keeps its existing no-`-f` add path and gets the same escaped depot
  name.
- Refuse to overwrite a legacy raw file whose depot spelling collides with a
  newly escaped name (and the raw `@`/`#` spelling of the same local name).
- Keep raw legacy depot names reachable: do not rewrite them, and prefer a
  known literal file path when splitting a typed operand.
- Query inputs use the depot spelling; `%2A` matches a literal `*` and `*`
  stays a one-folder wildcard under decision 0015.

## 5. Consequences

- Adding `a@b`, `a#b`, `a%b` or `a*b` produces `a%40b`, `a%23b`, `a%25b` and
  `a%2Ab` in the depot while the workspace keeps the original file names.
- A local `a%40b` and a local `a@b` remain distinct depot names
  (`a%2540b` and `a%40b`), while an existing raw legacy `%40` name blocks the
  colliding new add instead of being replaced.
- Snapshots written before the marker was introduced treat stored paths as
  legacy raw names (no automatic decode). Because this decision ships in the
  same unmerged #748 change, no released encoding exists to migrate; any
  development snapshot that already created encoded names without the marker
  needs an explicit follow-up migration or a fresh add.
- Tests cover encoding inside a special-character workspace root, marker
  persistence and decoding, foreign refusal wording and `-f`, exact and
  wildcard queries, legacy raw reachability and collision refusal.
