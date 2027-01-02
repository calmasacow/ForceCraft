# Decision 0015 — A `*` wildcard stays in one folder

Status: accepted, 2027-01-01. Issue: #46. Related: #748 and decision 0017.
Supersedes no earlier record.

## 1. Question

Should `*` in a depot file pattern continue to match path separators in
listings and query commands, or should it match within one folder like it
already does in protections and `dirs`?

## 2. What existed today

- The shared depot matcher turned `*` into an any-character wildcard. In
  `files`, `changes`, `print`, `sync`, `sizes`, `fstat`, `filelog`,
  `annotate`, `grep` and the other query paths, `//depot/*` could therefore
  reach files below subfolders.
- Protections already used a separate segment-aware matcher where `*` never
  crossed `/`. `dirs` also listed only immediate child folders.
- The reference server was consulted on a disposable root. `files //depot/*`,
  `files //depot/*.txt` and `files //depot/dir/*` list only one folder;
  `//depot/*/*.txt` matches one subfolder; `//depot/...` and
  `//depot/.../*.txt` are the recursive forms. `sizes`, `fstat`, `print`,
  `changes`, `filelog`, `annotate`, `grep` and `dirs` agree.
- A listing test relied on the wider old result for `//depot/*.txt` with a
  nested file; no compared parity case depended on `*` crossing folders.

## 3. Options

### A. Segment-aware `*` everywhere (chosen)

Complexity: small. Use one matcher for query and protection patterns: `*`
matches any text except `/` inside one path component; `...` remains the
recursive wildcard. Existing `...`, exact-path and bare-basename cases keep
their meaning.

Failure modes: a user or script that expected `//depot/*` to list every
descendant now gets one folder. That is the reference behavior, and switching
to `//depot/...` is explicit and local.

### B. Keep the wider `*` and add a one-level option

Complexity: a new option across every query command plus a new spelling for
recursive patterns. The reference already gives `...` that role, so the extra
surface would only preserve an accidental widening and would leave ordinary
reference-shaped commands different.

Failure modes: two meanings for one pattern depending on the option, and
commands with no such option still return wider results.

## 4. Decision

- Depot file patterns are segment-aware: `*` stays within one folder in every
  listing and query command as well as in protections.
- `...` continues to match across folders. No new one-level option is added.
- Existing passing `...`, `dirs`, shelf, undo, verify and status cases keep
  their behavior.
- A file name containing a literal `*` uses the encoded depot spelling from
  decision 0017; query wildcards never cross `/`.

## 5. Consequences

- The shared matcher and its store fast paths use the same segment rule, so
  store-backed and snapshot answers still agree.
- The historical listing test that expected `*` to cross folders is corrected
  to the one-folder result, and focused tests pin one-folder, recursive,
  nested and encoded-name cases.
- Evidence records the reference probe matrix and the before/after counts.
