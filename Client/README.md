# `fcc` — ForceCraft clean-room client

`fcc` is a command-line client for the p4 binary wire protocol. It links no
vendor library: framing, prompts, tickets, TLS trust, and file transfer are all
implemented here from observed wire behavior.

It is the base for a complete clean-room replacement client and is developed
against the ForceCraft server in [`../Server`](../Server).

## Build

From the repository root:

```sh
cargo build --release -p forcecraft-client
# binary: target/release/fcc
```

Or build the whole workspace (server and client):

```sh
cargo build --release
```

## Quick start

Start a server (see [`../Server/README.md`](../Server/README.md)) and point
`fcc` at it:

```sh
export P4PORT=localhost:1666
export P4USER=alice
export P4CLIENT=myws

fcc info
fcc client -o                       # print the client spec
fcc add file.txt
fcc submit -d "first change"
fcc files //...
fcc print //depot/file.txt
fcc print -o asset.bin //depot/big.bin   # file-backed output can resume
```

The client determines its workspace root from the current directory. A client
spec is registered automatically on the first workspace command, mapping
`//depot/...` to that directory under the client name.

## Global options

Global options go **before** the command, so command flags such as
`submit -d "text"` keep their meaning.

| Option | Meaning |
|---|---|
| `-p, --port ADDR` | `host:port` or `ssl:host:port` (env `P4PORT`) |
| `-u, --user NAME` | user name (env `P4USER`) |
| `-c, --client NAME` | client/workspace name (env `P4CLIENT`) |
| `-d, --cwd PATH` | working directory reported to the server |
| `-P, --password PASS` | password for `login`/`passwd` (env `P4PASSWD`) |
| `--insecure` | accept any TLS certificate (testing only) |
| `--proxy URL` | HTTP CONNECT or SOCKS5 proxy for the p4 connection (env `FORCECRAFT_PROXY`) |
| `--ticket-store MODE` | ticket storage: `file` (default) or `keyring` (env `FORCECRAFT_TICKET_STORE`) |
| `-v, --verbose` | print wire message names to stderr |
| `-h, --help` | help; `fcc help <command>` for one command |
| `-V, --version` | version |

Environment: `P4PORT`, `P4USER`, `P4CLIENT`, `P4PASSWD`, `P4TICKETS`,
`P4ALIASES`, `P4IGNORE`, `FORCECRAFT_TICKET_STORE`, `FORCECRAFT_TRUST`,
`FORCECRAFT_CA_FILE`, `FORCECRAFT_PROXY`.

## Commands

Workspace and history:

```
info, login [-s], logout, passwd [user]
files, fstat, print [-q] [-a] [-o file], sync [-f] [-n] [-q]
add, edit, open, delete, move, revert, opened
submit [-d text] [-c change], changes, describe
where, have, dirs, status, sizes, filelog, annotate, grep
diff, diff2, lock, unlock, integrate, copy, merge, resolve
shelve, unshelve, resubmit, reshelve, reopen, switch
populate, prune, undo, clean, reconcile, flush
```

Server inventory and administration:

```
depots, clients, users, groups, jobs, labels, branches, streams, servers, repos
protect, protects, triggers, typemap, configure
admin, key, keys, property, counters, dbstat, monitor
archive, restore, pull, push, fetch
```

Local client utilities read only local files and stores:

```sh
fcc aliases             # list command aliases and their expansions
fcc ignores             # list the effective ignore patterns and their sources
fcc set                 # list variables with command-line/env/config/default source
fcc set P4PORT=host:1666
fcc set -u P4PORT
fcc tickets             # list the current user's ticket metadata, never values
```

Alias lines use `name = command [arguments]`. An alias may add default
arguments, take `$1`…`$9` or `$*`, and may not form a cycle. Aliases are
expanded before a command is dispatched, but the four utility names keep their
meaning. Ignore files use `#` comments, `!` negation, `*`/`?`/`**` wildcards,
leading `/` for an anchored pattern and a trailing `/` for a directory. The
`P4IGNORE` list, or `.p4ignore`/`.fccignore` from the working directory and its
parents, applies to add, reconcile and status scans. A pattern later in the
list wins.

`set` writes to the `P4ENVIRO` file (or the home settings file) when given a
value or `-u`. Secret values such as `P4PASSWD` are shown as `(hidden)` and are
never echoed. `tickets` reports the server, user, expiry and backend without
printing the ticket value.

Spec commands accept `-o` to print a spec and `-i` to read one from standard
input:

```sh
fcc client -o > my.client
fcc client -i < my.client

fcc user -i <<'EOF'
User:	bob
Email:	bob@example.com
FullName:	Bob Brown
EOF

fcc depot -i <<'EOF'
Depot:	tools
Description:
	Internal tools
Type:	local
Map:	tools/...
EOF
```

When a spec command sends `-i`, the client reads all of stdin before opening
the connection and supplies it when the server asks.

A workspace form that names a `Stream:` is completed before it is sent. The
client reads that stream specification, renders its `share`, `import` and
`exclude` paths into the workspace `View:`, and keeps the `Stream:` field so a
later `client -o` still reports the association. A missing or malformed stream
name stops the save with an error and stores no workspace. Forms without a
`Stream:` field keep the view exactly as supplied.

```sh
fcc stream -o //streams/main
fcc client -i <<'EOF'
Client:	stream-ws
Owner:	accept
Root:	/home/accept/stream-ws
Stream:	//streams/main
EOF
fcc client -o stream-ws    # View maps //streams/main/... and Stream is retained
```

Child-stream creation uses the server template too. The terminal client asks for
a target with `stream -o -t development -P <parent> <target>`; the desktop
client loads a candidate and prefills Parent/Type. The desktop candidate and the
short `Name` come from `forcecraft_client::stream`, so the proposed target keeps
the parent's depth and matches the template the terminal client gets from the
server. A stream depot stores all its streams at the configured depth, and the
server rejects a child one level deeper than its parent.

```sh
# A sibling at the parent's depth, not a nested path.
fcc stream -o -t development -P //streams/dev //streams/review
```

## Populate and import a stream

A new child stream can copy the parent's files without a workspace checkout:

```sh
fcc populate -n -r -S //streams/dev              # preview the file count
fcc populate -r -S //streams/dev -d "From main." # branch parent files into dev
```

The stream form reads `-S` as the stream and copies to its parent by default;
`-r` reverses the direction so the parent fills the new child. `-P` selects a
different parent, `-m` limits a sparse copy, `-f` keeps deleted source files,
and `-n` reports the plan without storing a change. The depot-path form uses
the same mechanics:

```sh
fcc populate //depot/legacy/... //streams/main/... -d "Import legacy tree."
```

A stream is filled from a local directory through the normal workspace flow:
save a workspace with that stream, copy the tree under the workspace root, then
`add` and `submit`. The server stores the resulting revisions in the stream and
archives the bodies before reporting the change.

## Workspace scan: status, reconcile, clean

`status`, `reconcile`, and `clean` scan the client root and compare it with the
files the server says the workspace has:

```sh
fcc status              # preview edits, deletes, and adds
fcc reconcile           # open the necessary files for edit/delete/add
fcc clean -n            # preview deletion of untracked files
fcc clean               # delete untracked files
```

The scan skips hidden entries (`.git`, `.p4config`, and similar) and symbolic
links. `fcc status` and `fcc clean -n` are read-only; `reconcile` and `clean`
change the workspace.

## Configuration files

`P4CONFIG` names a per-directory settings file (default `.p4config`). `fcc`
searches from the working directory upward and reads the first match.
`P4ENVIRO` names one machine-wide settings file; on Unix, `~/.p4enviro` is read
when it exists. Both use `NAME=value` lines; for example:

```ini
P4PORT=ssl:p4.example.com:1666
P4USER=alice
P4CLIENT=alice-ws
```

Precedence is command line, then environment, then `P4CONFIG`, then
`P4ENVIRO`, then built-in defaults.

`fcc` changes only files below the current folder, whatever the server asks for.
To work on a whole workspace from any folder in it, keep a settings file with
`P4CLIENT` in the workspace root. Files anywhere below the folder of that file may
then be changed, as long as it names the workspace in use, and the server if it has
a `P4PORT` line. Only the nearest settings file counts, and only one below the home
folder.

## TLS and trust

TLS uses trust-on-first-use, like the reference client. The server certificate
fingerprint is stored in `~/.forcecraft_trust` (override with
`FORCECRAFT_TRUST`).

```sh
# Show the fingerprint without trusting it yet
fcc -p ssl:p4.example.com:1666 trust

# Pin it
fcc -p ssl:p4.example.com:1666 trust -y

# List pins, or remove one
fcc trust -l
fcc trust -d

# Now use the server
fcc -p ssl:p4.example.com:1666 info
```

A different certificate for a pinned server is refused with a fingerprint
mismatch. `--insecure` bypasses pinning for throwaway local tests and should
not be used against a real server.

TLS 1.2 and 1.3 are offered; the ForceCraft server currently negotiates TLS
1.2 for `p4` client compatibility.

IPv4, hostnames, and bracketed IPv6 literals are accepted:

```sh
fcc -p '[2001:db8::10]:1666' info
fcc -p 'ssl:[2001:db8::10]:1666' trust -y
```

## Proxy connections

Set `--proxy` or `FORCECRAFT_PROXY` to route the p4 TCP connection through a
proxy. Accepted forms are:

- `http://host:port` or a bare `host:port` for HTTP CONNECT,
- `socks5://host:port` or `socks5h://host:port` for SOCKS5 without
  authentication.

The proxy is only a transport hop. `--port` still names the p4 server, so the
TLS server name, certificate pin, and `--ca-file` chain check all apply to the
server address rather than to the proxy. If the proxy rejects the tunnel or its
reply is malformed, the command fails; `fcc` does not fall back to a direct
connection. `--proxy none` (or `FORCECRAFT_PROXY=none`) cancels a proxy
inherited from the environment or a settings file. The setting is read only by
`fcc`; other front ends keep their direct connection.

```sh
fcc --proxy http://proxy.example:8080 -p ssl:p4.example.com:1666 info
FORCECRAFT_PROXY=socks5://proxy.example:1080 fcc -p p4.example.com:1666 info
```

## Tickets

`login` obtains a ticket and stores it in the ticket file:
`$P4TICKETS` if set, otherwise `~/.forcecraft_tickets`. The format is the
familiar `host:port=user:ticket` line format.

```sh
fcc login                          # prompts without echo
fcc -P 'secret' login              # automation
fcc login -s                       # ticket status
fcc logout
```

The file is the default store and is created with mode `0600`. An explicit
opt-in moves the same ticket text into the operating-system keyring:

```sh
fcc --ticket-store keyring login
FORCECRAFT_TICKET_STORE=keyring fcc login
```

The setting can also live in the configuration files. Mode selection uses the
usual precedence: command line, then environment, then `P4CONFIG`/`P4ENVIRO`,
then the default `file`. The wire protocol and the ticket line format are the
same in both modes.

Keyring mode is best-effort by design. When the keyring is unavailable, access
is denied, the platform has no supported store, or the keyring has no ticket
yet, `fcc` reads and writes the private ticket file instead. Diagnostics name
the failed backend but never print a ticket value or a secret. On Linux the
native store is the kernel keyring, which is in-memory and may expire; the file
fallback then covers a later command. A successful keyring write does not also
write the plaintext file.

At `security=1` and above commands require authentication; from `security=2`
on, every command is challenged for a valid ticket. The client answers the
challenge from the stored ticket; a missing or forged ticket produces
`Your session has expired, please login again.`

## File transfer

`sync` and `revert` implement the server's file-transfer callbacks
(`client-OpenFile` / `client-WriteFile` / `client-CloseFile`), create parent
directories, and set read-only/read-write permissions. `submit` and `shelve`
stream local file contents back to the server and complete the commit
handshake.

Server-supplied paths are checked before writing: relative paths and paths with
`..` components are refused.

## Limits and caveats

- **Password encoding.** `fcc` mangles passwords the same way as the official
  `p4` client, using the `mangle` seed the server sends in its password prompt,
  so passwords set with `fcc passwd` work with `p4 login` and vice versa. The
  derived algorithm and its verification are documented in
  [`MANGLE.md`](MANGLE.md). One prompt variant remains unimplemented: if a
  server asks for a `digest`-style prompt instead of `mangle`, `fcc` falls back
  to sending the password as typed. No server exercised here uses it.
- **Diff direction.** `fcc diff` compares the depot revision (old) with the
  workspace file (new), matching the server's `--- depot` / `+++ workspace`
  header. A large file falls back to a linear diff rather than allocating an
  unbounded LCS table. Non-text files are still compared as text, so bytes
  that are not valid UTF-8 appear as replacement characters; `p4 diff` skips
  them unless `-t` is given.
- **Reconcile scan.** Hidden files and symbolic links are skipped; there is no
  `.p4ignore` pattern support yet, so build artifacts under visible directories
  are reported as untracked.
- Replica replication (`pull`, `push`) assumes the server side has been
  configured with `FORCECRAFT_REPL_SECRET` and peer addresses. It moves
  ForceCraft server state, not Git commits. `fetch`, `clone`, `init`, `remote`,
  `remotes`, `zip` and `unzip` are not available: the server exposes no
  transfer service and the client has no remote store or verified package
  format, so each command refuses before connecting or writing local state.
  Repository administration (`repo`, `repos`) and read-only graph queries are
  the supported DVCS subset; see
  [`../docs/dvcs-surface.md`](../docs/dvcs-surface.md).

## License

AGPL-3.0-only. See [`../LICENSE`](../LICENSE) and
[`../docs/licensing.md`](../docs/licensing.md).
