# Agent status

> **Historical log.** This page records engineering work and hand-off notes from
> 2026-11-23 through 2026-11-25. It is not current status, and it preserves the
> counts and "uncommitted" notes written at the time. All work described here is
> merged into the 0.2.0 line unless a note says otherwise. For current status use
> [`README.md`](../README.md), [`PARITY.md`](../PARITY.md),
> [`Server/PARITY.md`](../Server/PARITY.md),
> [`Client/PARITY.md`](../Client/PARITY.md) and
> [`docs/gui-parity/README.md`](gui-parity/README.md).
>
> Current facts that supersede the log below:
>
> - Release 0.2.0 is the first public release; Linux x86_64 remains the
>   supported deployment target with the desktop GUI artifact, the Windows
>   server+CLI+installer archive `forcecraft-windows-x86_64.zip` is published
>   alongside the Linux tarball and live-smoked from its unpacked files in CI
>   (no Windows GUI or desktop association), and macOS is unsupported.
> - The password-mangling investigation is resolved; see
>   [`Client/MANGLE.md`](../Client/MANGLE.md).
> - The current matrix (2026-12-08) is server 81/81 and client 69/69 in both
>   metadata modes, with 1661 workspace tests (server 860 including the
>   integration tests, client 231, GUI 570).
> - The initial-password bootstrap is off by default, not merely disableable;
>   see [`server-security.md`](server-security.md) for the loopback and explicit
>   remote opt-ins.
> - The "uncommitted" and "no commit was made" notes below describe the working
>   state at the time; do not treat them as the current tree.

## Client-work

### Scope and state

Repository: `DonnieAlex/ForceCraft`, branch `master`.
Base commit before this work: `383267a` (“Split into Server and Client workspace;
add clean-room fcc CLI”).

The `fcc` client now covers the deployment and workspace scenarios exercised by
the server. The only known functional limitation left from the original
`Client/README.md` list is **official `p4` password mangling**.

### Completed in this pass

- **IPv6 addresses.** `ServerAddr::parse` accepts bracketed literals:
  - `[::1]:1666`
  - `ssl:[2001:db8::10]:1666`
  - ticket/trust keys use `[addr]:port` so they are unambiguous.
  - Plain unbracketed IPv6 with a port is rejected with a clear error.
- **P4CONFIG / P4ENVIRO.**
  - `Client/src/config.rs` reads `P4ENVIRO` (or `~/.p4enviro` on Unix) and then
    the nearest `P4CONFIG` file (default `.p4config`) walking upward from cwd.
  - Precedence: CLI option, environment, `P4CONFIG`, `P4ENVIRO`, built-in
    defaults.
  - Supports `P4PORT`, `P4USER`, `P4CLIENT`, `P4PASSWD`, `P4TICKETS`, and
    `FORCECRAFT_TRUST` (quote stripping and comments supported).
- **`status` / `reconcile` / `clean`.**
  - Handles `client-ReconcileEdit`: hashes each local file against the server
    digest and replies `server-ReconcileFile` with
    `same` / `modified` / `missing`.
  - Handles `client-ReconcileAdd`: recursively scans the client root, skips
    hidden names and symlinks, excludes tracked paths, and replies with
    `file0..fileN` in `server-ReconcileAdds`.
  - Ignores `client-ReconcileFlush`; the server then releases normally.
  - Verified: preview and real `status`, `reconcile`, `clean -n`, and `clean`.
- **Diff.**
  - Replaced the naive line-by-line diff with an LCS edit script.
  - Normal p4-style output (`2c2`, `< old`, `---`, `> new`).
  - Unified output (`@@ -l,c +l,c @@`) when the server sets `diffFlags=u`
    (`fcc diff -u`).
  - Direction matches the server header: depot revision is old, workspace file
    is new.
  - Large inputs (>4M LCS cells) fall back to a linear comparison.
  - The client now echoes `diffFlags` back in `server-DiffFile`, which is what
    makes the server choose its unified path.
- **Output robustness.** On Unix `fcc` restores the default `SIGPIPE`
  disposition so `fcc ... | head` exits quietly instead of panicking.
- **Tests.** 11 client unit tests: framing, checksum, frame cap, substitution
  rendering, ticket response determinism, MD5, IPv6 parsing, config parsing,
  normal/unified diffs, insertion/deletion diffs. Server tests remain at 4.

### Remaining limitation: official `p4` password mangling

> **Update (2026-11-23):** this limitation is resolved. The SEED-CFB lead below was
> disproved by gdb watchpoints; the real algorithm is a 16-round Feistel keyed by
> `MD5(seed + user)`, implemented in `Client/src/mangle.rs` with evidence in
> `Client/MANGLE.md`. The original investigation log is kept for history.

**Symptom.** `fcc` sends the password string as typed. The official `p4` client
sends a mangled value. The server stores exactly what it receives, so:

- passwords set by `fcc` are not accepted by official `p4`;
- passwords set by official `p4` are not accepted by `fcc`;
- tickets and `security=2` challenge flows still work for `fcc`.

**Clean-room rule.** This investigation used black-box wire observation and gdb
on the official client only to identify the algorithm. Do not copy vendor code.
Any implementation must be written from the derived behavior.

**Confirmed behavior (oracle = official p4 + ForceCraft, inspecting
`state.json`).**

- The mangled value is a multiple of 16 bytes, hex-encoded.
- The function is applied **independently per 16-byte block**, with zero padding
  of the final block:
  - `mangle("0123456789abcdef")` =
    `6DADA28F0DB3EF995197FCA5534D8410`
  - `mangle("0123456789abcdefg")` =
    `6DADA28F0DB3EF995197FCA5534D8410` `8FC2B332D3EF5AB1335C38C9691D8F42`
  - `mangle("g")` = `8FC2B332D3EF5AB1335C38C9691D8F42`
- A one-byte change in a 16-byte block changes the whole 16-byte output, so the
  block function is not a simple XOR/stream cipher on the raw password.
- Known samples for user `testuser`:
  - `a` → `4CC2866265AEB84A73E5ABBF5F780B51`
  - `secret123` → `C9CB88AD27F6EFDAF2F46CC9E9A201D0`
  - `abcdefgh` → `4A1842957AA6BEF1253469B9BEA36C55`
  - `Passw0rd!` → `245B91C07A256431BC8E592DE25390F0`
  - `1234567890123456` → `047C4C7C4E105FF2B2B7C2AFD4E6A46C`
  - `0123456789abcdef` → `6DADA28F0DB3EF995197FCA5534D8410`
  - `0123456789abcdeX` → `95D8DE36979A11B25696138C41B0AE3D`

**gdb observations on the official `p4` binary.**

- The binary is `ET_EXEC`, stripped, linked against system OpenSSL but with
  static OpenSSL internals for digest/cipher lookups.
- During `p4 passwd`, the client computes an MD5 whose 64-byte block is exactly:

  ```text
  "A1B2C3D4E5F60718293A4B5C6D7E8F90" + username + 0x80 + zeros + length 0x140
  ```

  That is `MD5(mangle_string_ascii + username)`. For `testuser` this is
  `3b7ec748f1e1560eaaf299847c3d4b9d`.
- A hardware read watchpoint on that digest showed it being consumed by
  OpenSSL EVP cleanup paths (not directly by the final block output).
- A hardware read watchpoint on the string `SEED-CFB` (VA `0xa6c89f`) showed it
  being read by OpenSSL cipher lookup from the mangle/prompt path. This is the
  strongest current lead: the password block is likely processed with SEED
  (probably CFB), with a key/IV derived from the mangle string and/or the MD5
  digest above.
- The mangle output is later copied into the RPC packet by
  `FUN_004862d0` (field append) and `FUN_004865a0` (field enumeration); those are
  packet builders, not the algorithm.
- Relevant addresses seen in backtraces:
  - `0x98e290` — MD5 block transform (`FUN_0098e290`).
  - `0x933350` — MD5 final/padding (`FUN_00933350`).
  - `0x7a6110` — `EVP_EncryptUpdate`-like wrapper (not called by the passwd path).
  - `0x7a3750` — EVP cipher parameter/key-length path (`FUN_007a3750`).
  - `0x450e80`–`0x4516e0` — large prompt/digest/cipher handling region; Ghidra
    does not currently mark all entries as functions.
  - `0x4862d0`, `0x4865a0` — RPC field append/enumeration.

**Candidate algorithms tested offline (all failed to match both samples).**

- MD5 of password, password+key, key+password, key+user+password, and variants
  with zero-padded blocks, hex encodings, reversed input, separators, and
  repeated hashing.
- HMAC-MD5 with the mangle string, the MD5 digest, or username-derived keys.
- AES-128/192/256 ECB/CBC and Blowfish/CAST/3DES with keys derived from the
  mangle string, username, MD5(mangle+user), and related values; IVs zero, the
  digest, the key, username padding, and mangle halves.
- SEED-CFB/CBC/ECB with the same key/IV candidate set and input transforms
  (raw zero-padded block, space/NUL padding, MD5 of block, MD5 of padded block,
  key/user prefixes, XOR with the digest, reversed, etc.).
- Output compositions such as `MD5(ciphertext)` and `ciphertext XOR digest`.

**Next steps to finish the mangle (recommended order).**

1. Find the low-level SEED-CFB call, not the EVP lookup:
   - The p4 binary statically embeds OpenSSL. Identify the SEED block/CFB code
     (SEED S-box tables) or the `EVP_CIPHER` struct whose `do_cipher` points at
     it.
   - Set a breakpoint at the SEED-CFB function during `p4 passwd` and dump its
     inputs: key, IV, input buffer, length. This directly gives the missing
     parameters.
2. Alternatively, seed Ghidra with a function at the prompt/mangle entry
   around `0x450e80`/`0x4510ce` (REA supports `REA_GHIDRA_SEED_FILE`) and
   decompile the exact block loop.
3. Once key/IV/input layout is known, implement SEED-CFB in Rust (a small,
   auditable implementation or a vetted crate) and add a unit test with the
   known samples above.
4. Verify both directions with the official client:
   - `fcc passwd` then official `p4 login` must succeed.
   - official `p4 passwd` then `fcc login` must succeed.
5. Until then, document the workaround: manage passwords with one client only,
   or use tickets for `fcc` and let the official client own the password.

**Useful commands for the investigation.**

```sh
# Start a test server and set a password with the official client.
FORCECRAFT_PORT=1910 FORCECRAFT_ROOT=/tmp/fc-mangle ./target/release/forcecraft &
P4PORT=localhost:1910 P4USER=testuser P4CLIENT=m P4TICKETS=/tmp/fc-mangle/tickets \
  p4 passwd
python3 -c "import json;print(json.load(open('/tmp/fc-mangle/state.json'))['passwords'])"
```

gdb snippets that worked:

- Read-watch the mangle string in the client and set a destination watchpoint:

  ```gdb
  rwatch *(char*)0xa6c89f          # "SEED-CFB"
  rwatch *(char*)0xa6c89f          # or scan heap copies at runtime
  ```

- Catch the RPC data field append and inspect the source StrBuf:

  ```gdb
  break *0x4862d0
  # p3 = $rdx is {char *data; u32 len}; print *(u64*)$rdx and the bytes
  ```

- MD5 transform block dump:

  ```gdb
  break *0x98e290
  # $rsi points at the 64-byte block
  ```

### Verification performed for this pass

- `cargo test --release`: server 4 passed, client 11 passed.
- `cargo build --release`: clean.
- `status`, `status -n`, `reconcile`, `opened`, `revert -a`, `clean -n`,
  `clean` against a live server.
- `diff` normal and `diff -u` against a modified opened file.
- `P4CONFIG` discovery from a subdirectory; environment and CLI override.
- `P4ENVIRO` fallback.
- IPv6 `fcc -p '[::1]:1948' info` against `FORCECRAFT_BIND=::1`.
- TLS trust/info/add/submit/sync remain green from the previous pass.

### Current worktree

Changes are uncommitted until the final commit for this pass. Files touched:

- `Client/src/main.rs` — config precedence, paths, trust command signature,
  SIGPIPE, help.
- `Client/src/config.rs` — new.
- `Client/src/net.rs` — IPv6 parsing, load-with-path stores, tests.
- `Client/src/session.rs` — reconcile callbacks, diff engine, diff flags,
  ticket/trust paths, tests.
- `Client/Cargo.toml` — `libc`.
- `Client/README.md` — updated commands, config, IPv6, limits.
- `docs/agent-status.md` — this file.

If picking this up again, start with the SEED-CFB key/IV dump; everything else
in the client limitation list is already implemented and tested.

## Server-work

### 2026-11-23 — reference proxy (`forcecraft-proxy`) and broker (`forcecraft-broker`)

Status: **core implementation complete and manually verified**; advanced parity
items remain (see "Next work").

Repository: the ForceCraft checkout.

The server workspace was split from the client before this work. Everything
below belongs to the `Server` crate; the `Client` crate was not changed.

### What was added

| Path | Purpose |
|---|---|
| `Server/src/lib.rs` | Exposes the shared framing/relay modules and the fail-safe logging macro. |
| `Server/src/relay.rs` | Endpoint parsing, plain/TLS connections, buffered `FrameStream`, socket shutdown, daemonization, option splitting, certificate fingerprints. |
| `Server/src/cache.rs` | Digest-addressed file cache, atomic writes, size policy, purge, single-flight gate, statistics. |
| `Server/src/proxy.rs` | `forcecraft-proxy` CLI, listener, relay, cache hit/miss logic, monitoring, TLS, `-Gc`/`-Gf`, serverID. |
| `Server/src/broker.rs` | `forcecraft-broker` CLI, config parser, policy engine, actions, filter protocol, redirection, audit logging, TLS. |
| `Server/src/bin/forcecraft-proxy.rs` | Proxy binary entry point. |
| `Server/src/bin/forcecraft-broker.rs` | Broker binary entry point. |
| `Server/SERVER_PROXY.md` | Full proxy usage/operations documentation. |
| `Server/SERVER_BROKER.md` | Full broker config/policy/filter documentation. |

`Server/src/main.rs` now imports framing from the library (`forcecraft::protocol`)
instead of declaring a private `mod protocol`. `Server/src/protocol.rs` exposes
`parse_body` to the relay module. The server's wire format and on-disk state did
not change.

Dependencies added to `Server/Cargo.toml`: `regex` (broker policy regexes) and
`sha2` (certificate fingerprints). `Cargo.lock` was updated.

### Build and test

Cargo is not on the default PATH in this environment:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cd /path/to/ForceCraft
cargo build -p forcecraft
cargo test -p forcecraft
```

Artifacts:

```text
target/debug/forcecraft
target/debug/forcecraft-proxy
target/debug/forcecraft-broker
```

Current unit test result: `22 passed` for the server library. `cargo check
--workspace` and `cargo build --release -p forcecraft` are clean and produce
all three server binaries. `cargo fmt` / `clippy` components are not installed
in this environment, so formatting was done manually.

### Proxy implementation summary

Implemented in `Server/src/proxy.rs` + `Server/src/cache.rs`:

- Transparent p4 frame relay from first frame onward. No separate handshake
  wait: the reference server batches its protocol reply until the next client
  frame, so waiting for a handshake reply alone deadlocks against official
  `p4d`. This was found and fixed during testing.
- Listen/upstream flags and environment: `-p`/`P4PORT`, `-t`/`P4TARGET`,
  `-r`/`P4PCACHE`, `-R`/`P4PROOT`, `-e`, `P4PFSIZE`, `P4POPTIONS`, `P4LOG`,
  `P4DEBUG`.
- Runtime modes: `-d` (re-exec detached), `-f` (sequential), `-i` (stdio/
  inetd), `-q`, `-V`, `-h`.
- Cache: content-addressed by p4 digest, sharded `objects/aa/bb/<digest>`,
  private permissions, temp file + fsync + atomic rename, size thresholds,
  purge by age, statistics.
- Cache hit: forward `client-OpenFile`, send cached body in 1 MiB
  `client-WriteFile` chunks, suppress upstream body frames, then forward the
  server's original `client-CloseFile` so close metadata is preserved.
- Cache miss: forward body frames while assembling, store on `client-CloseFile`.
- Fault coordination: per-digest single-flight gate; `-S` disables it.
- Monitoring: `-l`, `-mN`, `proxy.monitor.interval`, `-xD` serverID display/set.
- TLS: inbound and outbound, `--ssl-cert`, `--ssl-key`, `--ssl-ca`,
  `--ssl-insecure`, `-Gc` (openssl self-signed, localhost/127.0.0.1 SANs),
  `-Gf` SHA-256 fingerprint. `--ssl-ca` verifies a normal chain and also pins
  an exact self-signed certificate, matching p4 trust-by-fingerprint semantics.
- Safe diagnostics: `crate::safe_eprintln!` ignores broken stderr pipes. This
  matters because a daemon started from a closed terminal pipe previously
  panicked and reset client connections.

### Broker implementation summary

Implemented in `Server/src/broker.rs`:

- Config parser supporting comments, quotes, semicolons, `command:` and
  `altserver:` blocks, and braces on the header line or next line.
- Top-level settings: `target`, `listen`, `directory`, `logfile`,
  `debug-level`, `admin-*`, `server.id`, `compress`, `service-user`,
  `ticket-file`, `redirection`, `checkauth`.
- Validation: required target/listen, distinct endpoints, altserver targets,
  reserved `random`, action-specific required fields, regex compilation.
- Policy conditions: command regex, flags, args, user, workspace, prog,
  version. First matching rule wins (matches the reference sample pattern).
- Actions: `pass`, `reject`, `redirect` (named/random), `filter`.
- Redirection: selective (pin after a master-executed command) and pedantic.
- Filter protocol: JSON request on stdin; JSON decision on stdout; optional
  argument rewrite; 10-second limit; concurrent stdout/stderr drain to avoid
  pipe deadlocks; environment variables for command/user/client/prog/target.
- Protocol handling: forwards the client handshake plus the first command on the
  first upstream connection; subsequent commands use fresh upstream connections
  and the broker suppresses the repeated protocol reply. Reject-before-handshake
  sends a synthetic protocol reply so the p4 client can render the reject.
- `user-discover` is treated as `discover` and does not pin selective mode to
  the master.
- TLS, logging/audit, `-C` sample config, `-d`, `-f`, `-q`, `-v`, `-Gc`, `-Gf`.

### Verified scenarios

ForceCraft server:

- `p4 info`, client creation, `p4 add`, `p4 submit`, forced `sync`, cache miss,
  cache hit.
- Binary file transfer (server currently truncates the test large file to
  64 KiB; proxy cached and replayed exactly what the server sent).
- Cache files and proxy hit/miss counters observed.
- TLS client -> proxy (`p4 trust -y`), outbound TLS proxy -> ForceCraft with
  `--ssl-ca` pinning, and broker TLS listen.
- Broker pass-through, reject (`opened -a`), redirect to a second ForceCraft
  server, filter reject, filter argument rewrite, TLS listen.
- Maintenance-mode `command: .*` reject on the first command.

Official `p4d` 2025.2 (from `PATH` or `P4D_BIN`):

- `p4 info`, client creation, `p4 add`, `p4 submit`, forced `sync`, cache miss,
  cache hit through the proxy.
- Broker pass-through, reject, redirect to a ForceCraft altserver, and
  maintenance-mode reject.
- This exposed the batched-handshake behavior described above.

Test artifacts from the manual runs live under a temporary directory and can be deleted.
Several test daemons were launched with `setsid`; they are not part of the repo.

### Important design notes / gotchas

1. **Do not wait for the protocol reply in isolation.** Official `p4d` may not
   send it until it receives the next frame (`user-discover` or the command).
   The proxy relays immediately; the broker sends handshake + first command
   together.
2. **The p4 client reuses/rolls connections.** The proxy log showed `release2`
   followed by a new command on the same connection; the relay loop handles
   both directions and does not assume one connection per command.
3. **Cache hits still use server metadata.** The cache removes the file-body
   transfer, not the metadata exchange. This preserves authorization and
   have-state correctness.
4. **Preserve server CloseFile metadata.** Cache hits supply only
   `client-WriteFile` frames; the server's original `client-CloseFile` is
   forwarded.
5. **Per-command broker connections.** This is deliberate for redirection and
   failure isolation, at the cost of a handshake per command.
6. **Safe logging.** Long-running daemons must not panic when stderr is a closed
   pipe; use `crate::safe_eprintln!` in new daemon code.
7. **`user-discover` is not a policy command.** Do not let it set
   `master_executed`, or selective redirection stops working.

### Next work (remaining parity items)

- Broker triggers (`trapProg`) and trigger-response validation.
- DCS router mode / `p4zk`, cluster discovery, automatic failover.
- Broker-side enforcement for `service-user`, `checkauth`, and `ticket-file`
  (currently parsed/recorded only).
- Transport compression handling; the relay currently assumes frame-level
  access and the `-c` flag is compatibility-only.
- Full reference-proxy monitor/admin query behavior, cache size eviction, and `lbr.*`
  tunables beyond the implemented monitor interval.
- Automated end-to-end tests in CI. The current tests are unit tests plus the
  manual matrix above; CI packages the new binaries but does not run `p4`.
- README/PLAN checkboxes could be expanded item-by-item; the high-level status
  is recorded in `Server/PLAN.md`.

### Files touched

```text
.github/workflows/build.yaml   # package the new binaries
Cargo.lock                     # regex, sha2
Server/Cargo.toml              # regex, sha2
Server/PLAN.md                 # status + remaining work
Server/README.md               # companion daemon links
Server/SERVER_PROXY.md         # new
Server/SERVER_BROKER.md        # new
Server/src/main.rs             # use library framing
Server/src/protocol.rs         # expose parse_body
Server/src/lib.rs              # new
Server/src/relay.rs            # new
Server/src/cache.rs            # new
Server/src/proxy.rs            # new
Server/src/broker.rs           # new
Server/src/bin/forcecraft-proxy.rs     # new
Server/src/bin/forcecraft-broker.rs  # new
docs/agent-status.md           # this file
```

No commit was made.

## 2026-11-23 — security, parity, and rotation pass (lead + rotating agents)

Work in this pass is committed incrementally on `master`. Rebase future work on
the latest commit; the sections above describe the earlier baseline.

### Completed

- **p4/fcc interchangeability.** The server records each connection's `prog`
  and uses it in user-facing messages (`p4` vs `fcc`), with reference-identical
  text per client. Verified with `p4 dirs ...` / `fcc dirs ...`.
- **Environment aliases.** Every `P4*` variable has an interchangeable `FCC*`
  spelling across client, proxy, and broker (FCC wins, reference-prefixed fallback), including
  settings files, tickets, trust, and trigger/filter child environments.
- **Authentication hardening.** Ticket validation fails closed (the old
  trust-on-first-use path was an authentication bypass), tickets are random
  128-bit values with 12-hour expiry, challenge responses are stored as
  SHA-256, and passwords are stored salted/stretched (120k SHA-256) instead of
  reusable material. Legacy password records upgrade on login.
- **Password mangling.** `fcc` now sends exactly the official client's mangled
  value (Ghidra-confirmed; `Client/MANGLE.md`). Both directions verified:
  `fcc passwd` → `p4 login`, `p4 passwd` → `fcc login`.
- **Protections.** Sequential table evaluation with cumulative levels,
  exclusions that lower earlier grants and can be re-granted below, `=read` /
  `=open` / `=write` right denials, list-vs-read visibility, IP/CIDR host
  matching, and owner checks for label/branch specs and shelf deletion.
- **Command access levels.** `dbstat`, `verify`, `monitor` arguments/clear,
  `unsubmit`, and `typemap -i` are restricted per the command reference;
  label/branch/job/stream spec edits require `open` somewhere; `populate`
  requires `open`.
- **Client output parity.** Empty-bracket message rendering, fstat separators,
  `sizes` brackets, and filelog/describe `...` indentation now match `p4`.
- **Client TLS.** Fingerprint pinning now still verifies the TLS
  CertificateVerify signature (previously a pinned public certificate could be
  replayed by an attacker without its private key).
- **Parity harness.** `scripts/parity.sh` (42 cases, p4 vs fcc) plus
  `--fcc-only` for CI; `.github/workflows/build.yaml` gained a `parity` job.

### In flight / next

- Proxy parity work (compression, cache policy, monitor/admin, `lbr.*`).
- Broker parity work (triggers, service-user/checkauth/ticket-file).
- Client stdout/stderr routing and spec trailing blank line (known divergences
  reported by the parity harness).
- Independent review of the mangling implementation (completed; see the review
  fixes in the client prompt handling).
- Additional completed items in this pass: command aliases (`changelist`,
  `rec`), `verify`/`update` mappings, client-spec and change-spec ownership,
  label/branch ownership, counter/key access levels, `integrate -b`, replication
  endpoints exempted from the ticket gate while still secret-gated, first-use
  access checks before any depot content exists, and streamlog indentation.

### Rotation protocol

Every three completed features, retire the finished agents and start reviewers
that (a) reproduce the finished work from its evidence, (b) check it against
the official documentation and, where behavior is non-obvious, decompile the
shipped binary with Ghidra/REA as confirmation only, and (c) leave fixes
uncommitted for the lead to review and commit.

## 2026-11-23 — replay-resistant official ticket challenge

Status: **implemented and verified** at `security=2` with both clients. Changes
are uncommitted in the worktree.

### Derived algorithm (official `p4` 2025.2, SHA-256
`41b2d2f9fa41b2e2775471103270c59d0b098504d52abf3e3e0ce6171ecdc877`)

For the `client-Crypto` challenge (`confirm=crypto`, `token=<challenge>`,
`daddr=<address the client connected to>`, `serverAddress=<advertised server
address>`, `user=<user>`), the client response is uppercase hex:

```text
first  = MD5( challenge || ticket )          # challenge bytes then ticket bytes
bound  = MD5( first || daddr )               # only when negotiated API > 28
response = bound, or first for older clients
```

The ticket is the 32-character lowercase hex ticket exactly as stored/sent; the
challenge is the token string exactly as sent (ASCII). `daddr` is the `daddr`
field the client includes in its `crypto` request (the address it connected
to), not `serverAddress`; the two can differ behind a proxy.

`fcc` answers with the bound form since fork #126. Its older
`MD5(ticket + ":" + challenge)` is still accepted from older clients.

### Evidence

The REA session was pinned to another target by a concurrent agent, so the
derivation used `objdump`/`gdb` directly on the same binary.

- RPC dispatch entry: rodata pointer table at file offset `0x7b0710`
  (VA `0xbb0710`) pairs the string `client-Crypto` (VA `0xbe0518`) with handler
  function VA `0x44ca20`.
- Handler `0x44ca20` reads `confirm` (VA `0xbdfc18`), `token` (VA `0xbdeb70`),
  `serverAddress` (VA `0xbdee98`) and `user` (VA `0xbdeaac`). The ticket for
  `user` is fetched by `0x447cf0` (called at `0x44cc4c`).
- MD5 context creation is `0x68ff90` (EVP MD5, name at VA `0xa693e6`);
  `0x6901a0` → `EVP_DigestUpdate` (`0x7a2a60`); `0x6901e0` → finalise
  (`0x7a2b90`) plus uppercase hex (`0x69cce0`).
- First stage: challenge update call site VA `0x44cd9a`; ticket update call site
  VA `0x44cdaa`.
- Second stage: branch at VA `0x44cdc7` compares `this+0x10` (negotiated API
  level; 61 with ForceCraft) against `0x1c`; the address-bound path at
  `0x44d1e0` starts a new MD5, feeds the first digest (`0x44d1f8`) and `daddr`
  (`0x44d20a`), and finalises (`0x44d21a`). The result is stored in `token`
  (also `token2` for the alternate branch) at `0x44cdd8`.
- Runtime `gdb` breakpoints on `EVP_DigestUpdate` during a real ForceCraft login
  showed, in order: challenge, ticket, `MD5(challenge||ticket)` uppercase hex,
  then `127.0.0.1:<port>`. Reproduced for direct and tapped (`daddr` differs
  from `serverAddress`) connections.
- Confirmed vectors (all uppercase hex):
  - ticket `1a0265314eced9dc2195e6e0425878a8`,
    challenge `forcecraft.fixed.ticket.challenge.v1`, daddr
    `127.0.0.1:1989` →
    `8CDF2A25F59DA5045946D5581F498306` (the originally captured sample; the
    first digest alone is `F03FEAA42C2509EB0F52B2624205F93E`).
  - Further verified vectors:
    - challenge `aa49129cd0e5155c263e4306d23ef608`, ticket
      `e6ef3a0c55f0e26247bf190674bbd922`, daddr `127.0.0.1:24002` →
      `2DB5508FEAAE0FC9FFE3C6AD53ED3CC8`.
    - challenge `6d6759372ec17d0689656ba6dbe2754c`, ticket
      `6ff3a21fe5c5de1cd10a2632961a62df`, daddr `127.0.0.1:24006` →
      `EBFA34CB14F341F6CC9554DBF0A49E5A`.
    - challenge `5acba8f4e96b9cc3cb03f7f96d689fe2`, ticket
      `4247bd6d8e59d7c43372b6e11cb43787`, daddr `127.0.0.1:24001` →
      `51BE3818A6BFBD667617F3714E2C8C86`.
- A fake-server oracle over the official client (no negotiated server API
  level) produced the unbound `MD5(challenge || ticket)`, which is why the
  address-binding stage was initially missed. Against ForceCraft's protocol
  reply (API level 61) the client switched to the bound form; the gdb branch
  check at `0x44cdc7` shows the `this+0x10 > 0x1c` condition.

### Implementation

- `Server/src/main.rs`
  - `official_ticket_response(challenge, ticket, daddr)` and
    `official_ticket_response_unbound(...)` derive both accepted official forms;
    `fcc_ticket_response(...)` keeps the legacy form.
  - `validate_ticket_response(state, user, response, challenge, daddr)` derives
    and compares in constant time. No stored response is consulted; the
    `ticket_checks` field remains in `State` only for on-disk compatibility.
  - Both the login path (`dm-Login` then `crypto`) and the per-connection
    security gate now send `random_hex(16)` challenges and remember exactly the
    token that was sent for validation.
  - Tickets remain random 128-bit values with the 12-hour expiry.
- `Server/README.md` — documents the algorithm and the replay guarantee.
- Unit tests: official bound/unbound and fcc vectors, cross-acceptance, replay
  under a different challenge, address-mismatch rejection, and empty/expired
  fail-closed behaviour.

### Verification

- `cargo test -p forcecraft --release`: 23 server security/unit tests pass
  (38 total in the library target).
- `cargo build -p forcecraft --release`: clean.
- `security=2` end-to-end on a fresh root:
  - official `p4 login` → `User alice logged in.`; `p4 opened`, `p4 files`
    (challenged) succeed.
  - `fcc -P ... login` from an empty ticket store → `User alice logged in.`;
    `fcc opened`, `fcc files` succeed.
  - a ticket issued by `fcc` was then used by official `p4` for challenged
    commands, and vice versa, proving both derivations are accepted.
  - raw-protocol replay of a response captured under an earlier challenge →
    `Your session has expired, please login again.`
  - tampered response → same rejection; a response derived for the fresh
    challenge is accepted.
  - `p4 info` and `fcc info` are clean (`user-info` is exempt from the gate, so
    the challenged commands above are the meaningful checks).
- Not verified: an official client with negotiated API level ≤ 28; that path is
  accepted from the derived conditional (`this+0x10 > 0x1c`) but no such client
  was run. The exact API threshold is inferred from the compare at
  `0x44cdc7`.


### Security/parity pass — second round (2026-11-23)

- Ticket authentication now uses a fresh random challenge per login and per
  connection. The official response (`MD5(challenge||ticket)`, then
  `MD5(first||daddr)` for API > 28) was derived from the shipped client and
  validated by derivation; stored responses are no longer trusted, so captured
  responses cannot be replayed. fcc- and p4-issued tickets work both ways.
- Authenticated connections are bound to the user that answered the challenge;
  identity switching and password-reset takeover on the same connection are
  rejected. Authentication is enforced from `security=1`.
- `admin` is no longer `super`; super-only commands evaluate the protections
  table (with exclusions and host rules), admin-only commands use
  `require_admin`. Empty tables fail closed (the configured super user can
  recover), legacy dash-mode exclusions apply, group owners are not members,
  `=branch` blocks integrate, and integrate requires read on the source.
- Initial-password bootstrap can be disabled with
  `dm.user.setinitialpasswd=0`; non-loopback starts warn about passwordless
  accounts. Protected-out depots disappear from `p4 depots`.
- Client: TLS CertificateVerify signatures are verified while pinning,
  SIGPIPE is restored, piped passwords work, streamlog indentation matches p4,
  and binary prints are byte-exact (binary diffs remain text-converted).
- The proxy gained compression, cache policy/eviction/purge, case folding, monitor
  queries, and cache-on-submit (see SERVER_PROXY.md and PLAN.md).
- Harnesses: `scripts/parity.sh` 42/42 and `scripts/parity-authz.sh` 64/64
  against the current server; CI runs both in fcc-only mode.
- Remaining: broker parity (`trapProg`, service-user/checkauth/ticket-file),
  upstream proxy recompression default once the server speaks `compress1`,
  and binary-diff behaviour.

### Third round — broker parity, ticket hardening, proxy audit (2026-11-23)

- Broker: pass-through restored (handshake primed, one command per policy
  check), reference trigger protocol (PASS/REJECT/RESPOND/REDIRECT/CONTINUE)
  with sandboxing and exact diagnostics, checkauth/maxPerm, service-user and
  ticket-file authentication, config validation, and audit logging.
- Tickets: random per-connection challenges; official response derived from the
  shipped client; captured responses cannot be replayed; p4/fcc tickets work in
  both directions.
- Proxy: MD5 verification before cache-on-submit storage (fixes cache
  poisoning), single-flight timeout plus same-connection dedupe, bounded
  submit/miss buffering and replacement accounting, private monitor/log files,
  control-character sanitizing, non-ASCII option safety, SIGPIPE, half-close
  response drain, and working `-i` inetd polling.
- Harnesses: parity 42/42 and authorization parity 65/65; both run in CI.
- Rotating reviewers are auditing broker/proxy and auth/protections.

### Rotation findings fixed (auth/protections)

- `sync`/`update` now require read access (list-only users cannot download
  content), report the reference permission message, and `sync -k` records only
  readable paths.
- Unknown users can no longer self-provision at `security>=1`: the initial
  password path requires a user created with `p4 user -i` or the configured
  super user. A locked-down server with no `FORCECRAFT_SUPERUSER` no longer
  makes its first caller super.
- Label/branch/job RPC handlers enforce open access and label ownership;
  labelsync/tag respect ownership; protected files are hidden from label
  listings and `p4 dirs`.
- Counter/key changes and `-f` require admin; `protect -o` and `dbstat` require
  super; invalid `security` values are reported once and treated as 0.
- Authorization parity harness now has 70 cases (including sync denials).

### Rotation findings fixed (broker/proxy)

- Broker: client challenges are never answered with the service-user ticket
  (the previous behavior allowed impersonation); duplicate/conflicting
  identity fields and pipelined client commands are rejected so policy and
  target see the same request; checkauth fails closed on an early probe close
  or unexpected frame; trigger inputs are percent-encoded and audit fields are
  sanitized; triggers run in their own process group, a valid response is
  honored despite a non-zero exit, and trigger messages keep escapes literal.
- Proxy: cache-on-submit is opt-in and off by default; oversized hits are
  discarded before reading; downloads are cached only with matching size and
  (for raw representations) digest; debug output and log permissions are
  sanitized.

## 2026-11-23 — GUI parity pass (`Gui/`)

The egui client was rebuilt around the captured reference client specification in
`docs/ui-spec/` while retaining the existing worker, connection, trust, ticket,
settings and log architecture.

- Implemented the measured region stack (menu 24, toolbar 66, address 39,
  navigation 789 + splitter, details strip 33, log 273, status 24), the nine
  complete menu trees with custom popup rendering (shortcuts, checks, disabled
  states, nested submenus and dynamic labels), the 11-button toolbar, address
  bar and status bar.
- Added the Depot/Workspace navigation tabs, workspace selector, sort/filter
  buttons and a 23 px tree with inline revision/filetype suffixes, selection
  syncing and context menus.
- Rebuilt the six main tabs with their filter bars, condition rows, summaries,
  match counts, measured columns, resizable dividers, sorting, sample content
  from the spec, and the per-view details tab sets and forms (including the
  Pending empty state and Diff Summary controls).
- Added custom context menus for tree nodes, table rows, tabs, headers, the log
  area, the collapsible details pane, activity popup and add-tab/view-mode
  menus. Palette, metrics, fonts and original SVG icons follow doc 08.
- `cargo build -p forcecraft-gui` is clean (no warnings). Sample rows are used
  until the first successful data command, then replaced by live data.

## 2026-11-23 — Secondary views and dashboard pass (`Gui/`)

- Added the secondary main views Branch Mappings (tab `Branches`), Labels, Jobs
  and Stream Graph, including their icons, filter chrome, empty-state rows,
  measured columns and details tab sets (Labels exposes `Files (n)`).
- The tab-strip `+` now opens a real 220/178 px menu listing only unopened
  secondary views with icons and shortcuts; it disappears when all are open and
  closing a view returns it to the menu.
- Stream Graph implements the Picker view-mode label, its internal
  Copy/Merge Hints / Label / Width / zoom toolbar, depot and mainline selectors,
  checked stream list, Apply control, stream path and no details strip.
- Dashboard is implemented as a bottom-pane tab next to Log (View > Dashboard),
  with workspace path, update timestamp/link, status line, change table and
  close button. Log remains a functional tab.
- History now has the file variant: `History of File`, six columns, expandable
  depot-path root row, revision rows, file details form and Details /
  Integrations / Labels / Preview / Diff Summary tabs.
- Pending changelists expand to file rows plus `Shelved Items (n)`; sample
  changelist 233 shows the full details form. Details collapse state is per
  view. All additions keep the build warning-free.

## 2026-11-24 — cross-check corrections and dialogs (`Gui/`)

- Applied the REBUILD cross-check delta: fresh navigation pane starts at 789 px
  with a custom 8 px splitter; permanent splitter bands/grips; 38 px details
  strip with 35 px tabs; 39 px bottom tab strip; corrected row heights; 2 px
  toolbar border and 2×6 drag handle; content-sized view control; corrected
  palette, gradient table headers, selection and underline colours; single
  column Files details with `#5 of 5`; `text+ClS5`; column-chooser versus
  revision-cell context routing; content-sized filter controls; 31 px activity
  rows; and the menu/context label corrections.
- Added the dialog milestone: Open Connection, Preferences (Connections,
  Display, Fonts + stubbed pages), New Workspace, New Pending Changelist, About
  reference client and Unloaded Streams, all wired from the corresponding menu entries.
  OK/Apply are non-mutating stubs; explicit connection commands remain in the
  Connections dropdown.
- Build remains warning-free.


## 2026-11-25 — Crash-consistent state, parity divergences, p4d RE study

- **State store.** Added `Server/src/store.rs`: staged writes with `fsync`,
  atomic rename, directory `fsync`, MD5 sidecars, a previous-generation copy
  (`state.json.prev`) and fallback loading. Checkpoints/journals use the same
  durable path. Four store tests cover roundtrip, torn-primary fallback,
  missing sidecar and named snapshots.
- **Server parity.** Closed all 11 documented server divergences, using a
  static reverse-engineering study of the bundled reference server `p4d` for the
  exact reference strings and layout:
  - `counters` now exposes `graphDepotRefcountState` (0) and `upgrade` (58);
    `change` is created by the first submit.
  - `protects` on an empty table prints `Protections table is empty.`, exits 1
    and suppresses stdout; the server no longer seeds a default table. At
    security 0 an empty table is unrestricted, with security enabled it denies.
  - `typemap -o` uses the reference help block and spacing.
  - `configure show` reports root/port/journal/log, raw `P4DEBUG` when present,
    `server: 1 (P4DEBUG)` by default, and configured values with `(configure)`.
  - `client`, `label`, `branch`, `job`, `depot`, `user`, `group` forms use the
    reference comment blocks; stored client specs are re-laid out with the
    reference blank-line rule; group `Timeout: 43200` and list separation match.
- **Measured result.** `scripts/parity-server.sh` → **81/81**, exit 0;
  `scripts/parity-client.sh` → **69/69**, exit 0; `cargo test -p forcecraft`
  → 90 tests (56 + 34) passing.
