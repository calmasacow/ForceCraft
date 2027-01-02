# Client machine-readable and global output options

Status: implemented for the `fcc` command-line client.

The default output is the line-oriented text described by each command's help.
The options below add a machine-readable representation or a presentation
change. With none of them selected, stdout, stderr, ordering, blank lines and
exit status are unchanged.

Server replies use the same tagged, JSON and marshalled shapes as the reference
client. Local utilities, local diagnostics and refusals keep the older
self-described `recordType` wrappers described in section 6.

## 1. Selecting a representation

Global options go before the command:

```sh
fcc -Mj -ztag files //depot/...
fcc -ztag describe -s 1
fcc -G opened
fcc -Mg files //depot/...
fcc -s info
fcc -I sync //depot/...
fcc -x arguments.txt -b 50 print
```

| Option | Long form | Effect |
|---|---|---|
| `-Mj` | `--json` | One JSON object per output unit, one object per line, and send `specstring`. |
| `-ztag`, `-z` | `--tagged`, `--tag` | Send `tag` and write field records as `... name value` lines with a blank separator. `-z tag` and `-z tag=value` are also accepted. |
| `-G` | `--marshalled` | Send `tag` and `specstring` and write Python `marshal` dictionaries. |
| `-Mg`, `-M g` | | Write `marshal` dictionaries and send `specstring` without requesting named fields unless `-ztag` is also given. |
| `-s` | `--message-tags` | Prefix human output lines with `info`, `warning`, `error`, `data` or `spec`. |
| `-I` | `--progress` | Write transfer progress to stderr. |
| `-x FILE` | `--xargs FILE` | Read command arguments from `FILE`, one non-empty trimmed line per argument. |
| `-b N` | `--batch-size N` | Run at most `N` file arguments per command when `-x` is used; default `128`. |

`-ztag` and `-Mj` combine: JSON lines carry the named server fields requested
by `tag`. `-G` keeps marshalled output when combined with the other output
selectors. `-s` is a human-output presentation option and cannot be combined
with a machine representation. `-b` requires `-x`. A batch never mixes a
specification read from stdin with `-x`; `-i` and `-x` together are refused.

## 2. JSON lines (`-Mj`)

Every stdout line is one complete JSON object. Keys are sorted, and field values
are strings matching the protocol spelling. A newline inside a value is escaped
by JSON and does not split a record.

### Field records

When the server answers with named fields (for example `fstat`, or another
command with `-ztag`), each record becomes one JSON object with the server's
field names and values. Protocol markers `func`, `specFormatted` and `specdef`
are omitted. Records split across `client-FstatPartial` frames are joined into
one object.

```json
{"action0":"add","action1":"add","change":"1","depotFile0":"//depot/a.txt","depotFile1":"//depot/b.txt","time":"1798812978","user":"alessio"}
```

### Messages and output frames

Plain informational lines are `{"data":"...","level":N}`. The numeric `level`
is 0, 1 or 2 for nested continuation records; structured output keeps the data
without `... ` prefixes. Multiple message entries in one frame are joined in
the reference order and share one level.

Raw output frames (`print`, `diff` bodies, annotation text and other
`client-OutputText`/`client-OutputBinary` payloads) are `{"data":"..."}` with
no level. Invalid UTF-8 bytes are replaced with U+FFFD.

A specification form returned as text without a field request is
`{"data":"...","level":0}`.

Warning and error replies become message objects on stdout with numeric
`codeN`, `generic`, `severity` and string `data`, `fmtN`, `severityformat`:

```json
{"code0":554768759,"data":"//depot/a.txt - no such file(s).\n","fmt0":"[%argc% - no|No] such file(s).","generic":17,"severity":2,"severityformat":"warning"}
```

`generic` comes from the last entry at the record's highest severity; `severity`
and `severityformat` follow the highest severity in the record. The process
exit status still follows the command result: an error severity sets status 1,
a warning alone does not.

## 3. Tagged output (`-ztag`, `-z`)

Field records are `... name value` lines followed by a blank line. Names that
begin with `other` use the second level `... ... name value`. Values are written
raw, including embedded newlines; protocol markers `func`, `specFormatted` and
`specdef` are omitted. Partial field frames are joined into one record.

```text
... depotFile //depot/a.txt
... rev 1
... change 1
... action add
... type text
... time 1700000000
... ... otherOpen 1

```

Ordinary messages and warnings stay plain sentences on stdout and stderr, with
continuation prefixes `... ` or `... ... ` in human text. A frame carrying
several message entries joins them in reverse entry order and applies the
single prefix of the first emitted entry, matching structured levels. Raw
output frames are written verbatim after any field header. Warning and error
sentences go to stderr; `-ztag` does not turn them into field records.

## 4. Marshalled output (`-G`, `-Mg`)

Each record is one Python `marshal` dictionary using the short string mark `s`
for byte strings and the integer mark `i` for numeric values. The dictionary
starts with `code`:

| `code` | Meaning | Other keys |
|---|---|---|
| `stat` | Field record | Server field names in server order, with protocol markers omitted. |
| `text` | Raw output frame | `data` with the raw bytes. |
| `info` | Informational line | Integer `level` and string `data`. |
| `error` | Warning or error reply | `data`, integer `severity` and `generic`, `severityformat`, then `codeN` integers and `fmtN` strings. |

`-G` sends `tag` and `specstring`, so servers answer with fields. `-Mg` sends
only `specstring`; fields are requested only when `-ztag` is also present, and
a server that sends fields anyway is still rendered with `code: stat`. A
specification form returned as plain text under `-Mg` (without tagged fields)
is an `info` record with integer `level` 0 and the form text in `data`; with
tagged fields the form is a `stat` field record.

The byte stream is a concatenation of type-marked dictionaries, for example
`{` followed by `s` `code`, `s` `stat`, the field pairs in order, and the `0`
terminator. A reader loads them one at a time until end of input. The short
string form is read by Python 3 `marshal` as bytes keys and values.

## 5. Message tags and progress (`-s`, `-I`)

`-s` changes only human output. Informational lines start with `info: `,
warning lines with `warning: `, error lines with `error: `, text lines with
`data: ` and a specification form with `spec: `. Blank separator lines stay
blank. Control characters other than tab and newline are written as visible
`\xNN` escapes, so server text cannot send an ESC/OSC sequence to the terminal.

`-I` writes `progress:` lines to stderr when a transfer starts, advances and
completes. Progress never goes to stdout, so `-I` may be used with any output
representation without changing the command data.

## 6. Local utility and diagnostic records

`aliases`, `ignores`, `set` and `tickets` read local files or the settings store
rather than a server. Local command errors and refusals are also produced by
the client before or outside a server reply stream. These keep the
self-described wrappers:

| `recordType` | Fields |
|---|---|
| `alias` | `alias` and `expansion`. |
| `ignore` | `pattern`, `source`, `line` and `negated` (`1` or `0`). |
| `variable` | `variable`, `value`, `source` and `secret` (`1` or `0`). |
| `ticket` | `server`, `user`, `expires`, `expiresEpoch` and `store`. |
| `setting` | `variable`, `action` and `source` for a settings-store edit. |
| `warning` | `severity`, `warning`, `serverCode` and any data fields. |
| `error` | `severity`, `error`, `serverCode` and any data fields. |

In JSON these are objects with `recordType`; tagged output writes `field value`
lines with escaped values; marshalled output uses the length-prefixed string
form. Local diagnostics from these utilities and the ignored-path notices from
`add` go to stderr as warning records. Human output keeps the `fcc: ...` line
and does not change the command status.

`help` and `version` write fixed plain text. They refuse `-Mj`, `-z`, `-G` and
`-s` instead of accepting a representation they cannot produce. Local
utilities and `help`/`version` also refuse `-x`.

### Local file boundary

Aliases are read from `P4ALIASES`/`FCCALIASES` when set, otherwise from a home
alias file only. The working directory is not searched for aliases, so a
repository cannot ship a command that changes local settings, tickets or trust.
An alias that expands to `set`, `tickets`, `trust`, `aliases` or `ignores` is
refused; run the utility directly.

Ignore rules come from `P4IGNORE`/`FCCIGNORE` or from `.p4ignore`/`.fccignore`
in the working directory and its ancestors. Those files are repository input,
so each file is limited to 256 KiB, each line and pattern is limited to 4 KiB
and 512 bytes, and at most 4096 rules are applied per file. A larger file,
overlong line or overlong pattern is skipped with a warning.

## 7. Argument batches (`-x` and `-b`)

`-x FILE` reads arguments from `FILE`, one per line. Leading and trailing
whitespace is trimmed and empty lines are skipped. Without `-b`, arguments are
grouped into runs of 128. With `-b N`, `N` successive arguments are appended to
one command invocation. The command and its own options come from the normal
command line; file arguments follow them. The client stops with the first
nonzero command status only after finishing the batch loop, and reports the
last nonzero status. `-x` cannot be combined with a command that reads a
specification from stdin (`-i`).

## 8. Compatibility and limits

- The default text output is byte-stable when none of these options is used.
- Machine formats describe the command result; they do not change the wire
  command, arguments, permissions or workspace changes.
- Field names and values come from the server record; the client only chooses
  the requested variables and the output shape.
- Field records can be split across partial frames; the client joins them until
  the record terminator arrives.
- Values keep their protocol spelling. A consumer that needs a bare revision
  number should remove the leading `#` from a `depotRev`/`workRev` value.
- Attached values are forwarded for server-parsed options such as `changes -m1`
  and `annotate -dl`; other short value options expect the value in the next
  argument. Long options keep the `--name=value` form.
- Human output sanitizes control characters for terminal safety. Machine field
  and data frames follow the representation rules above; JSON escapes control
  characters, and untagged raw output keeps its bytes.
