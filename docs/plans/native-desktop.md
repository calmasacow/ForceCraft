# Native desktop migration

## Fork baseline at 62fc57b

The shipping client remains egui. The opt-in GPUI window can:

- list depot files through the configured proxy, and preview one of them
- find the user's workspaces, and create, edit and delete them
- browse depot folders in a tree, up to 5000 direct subfolders each
- show open files by pending changelist
- check out and revert one file at a time, after asking
- remember connections, only on request

It cannot yet sync, add, delete, submit or shelve. See the checks for the
[window](../gui-parity/evidence/EV-010/1782-connection-shell.txt),
[proxy and discovery](../gui-parity/evidence/EV-010/1784-native-proxy-discovery.txt),
[workspace editor](../gui-parity/evidence/EV-010/1785-native-workspace-editor.txt),
[folder tree](../gui-parity/evidence/EV-010/1786-native-depot-tree.txt),
[file preview](../gui-parity/evidence/EV-010/1791-native-file-preview.txt),
[open files](../gui-parity/evidence/EV-010/1792-native-open-files.txt)
and [check out and revert](../gui-parity/evidence/EV-010/1794-native-edit-revert.txt).
Neither window mapping nor interaction tests establish visual parity.

Several rounds fixed shared client and server faults that the window's file
operations would have inherited:
[large submits, reconcile and clean](../gui-parity/evidence/EV-010/1787-large-submit-reconcile.txt),
[files with the same name](../gui-parity/evidence/EV-010/1788-same-name-operands.txt),
[revert, reopen and diff](../gui-parity/evidence/EV-010/1789-exact-open-files.txt),
[listings of several files](../gui-parity/evidence/EV-010/1790-listings-every-file.txt),
[open files per workspace](../gui-parity/evidence/EV-010/1793-opens-per-workspace.txt),
[lost work in submit and sync](../gui-parity/evidence/EV-010/1795-no-lost-work.txt),
[sync after a deletion](../gui-parity/evidence/EV-010/1796-sync-removes-deleted.txt)
and [moves and reused paths](../gui-parity/evidence/EV-010/1797-moves-and-readds.txt).

Open: [#46](https://github.com/calmasacow/ForceCraft/issues/46) `*` crossing
folders in listings, needs a decision;
[#55](https://github.com/calmasacow/ForceCraft/issues/55) revert and sync from
a subfolder, needs a decision;
[#66](https://github.com/calmasacow/ForceCraft/issues/66) the journal
follower's check for local opens never matches.

## Ownership and dependencies

At this baseline Gui/src/main.rs:22606 owns the application state and
presentation. Client/src/main.rs:228 resolves CLI policy. Client/src/session.rs:426
owns command and transfer state. GuiGpui/src/main.rs:65 owns the browser,
Client/src/query.rs:100 drives the bounded listing and Client/src/workspace.rs
reads and saves workspaces, checks out and reverts. Keep the protocol and
storage implementations intact. Extract one tested operation at a time.

~~~mermaid
graph TD
  CLI --> Client
  egui --> Client
  GPUI --> Client
  Client --> Session
  Session --> Transport
  Transport --> Wire
  Server --> Wire
  Server --> Handlers
  Handlers --> Metadata
  Handlers --> Storage
~~~

Keep connection, depot, workspace, changelist and transfer operations in
forcecraft-client. UI crates own focus, actions, rendering and layout.
Workers own I/O. Drop late results on identity changes. Cache by server,
user and workspace with a byte budget. Revalidate mutations with the server.
Keep tickets in the existing store and never serialize resolved credentials.
Extract server handlers behind existing dispatch one family at a time after
characterizing authorization, field ordering and failures. Keep replication
and administration independent of desktop releases.

## Proposed sequence and acceptance

Each row starts after its prerequisites pass. Retain the previous working
path if a gate fails. Individual issues specify files, tests and evidence
before edits. Serialize manifest, lockfile and evidence index changes. Numbers
give the order; fault fixes in rounds 7 to 10, 13 and 15 to 17 move the unfinished rows back.

| Rounds | Scope | Exit check | Status |
|---|---|---|---|
| 4–5 | Proxy routing, session history, workspace discovery and management | No direct retry, no secrets in history, correct per-user results | Done |
| 6–7 | Virtual trees, background operations, cancellation and reconnect | Bounded nodes and queues, no stale rows or replay of writes | Folder tree done. Background operations and reconnect pending |
| 8–11 | Changelists, file operations, submit and shelves | Compare CLI and desktop state on server, test partial failure | Open files, check out and revert done. Sync, add, delete, submit and shelves pending |
| 12–15 | History, diff, merge, streams and integration | Reject stale revisions, preserve local content on interruption | Pending |
| 16–18 | Specifications, labels, jobs, search and asset previews | Enforce permissions, paging and decoded size limits | Pending |
| 19–21 | Docking, themes, commands, shortcuts, tools and administration | Restore layouts safely, verify keyboard paths and privilege checks | Pending |
| 22–24 | Scale, accessibility and full [inventory](../gui-parity/README.md) | Record evidence for every supported action and outstanding gap | Pending |
| 25–27 | Packaging, migration, release candidate and retirement | Restore previous binary and settings in a rollback drill, obtain explicit retirement approval | Pending |

Proposed budgets require measurement on fixed hardware. Record cold and warm
startup, RSS, idle CPU and p95 frame time over repeated runs. Target warm
startup under two seconds, idle CPU below one core percent and p95 scrolling
under 17 ms at 60 Hz. Exercise a million paths, 100,000 history rows,
100 MiB text, multi-GiB binary content and 200 ms server latency. Measure
cancel acknowledgement separately from worker shutdown. Reproduce the
32-thread replication failures before attributing them to a particular cause.

Qualify Wayland, standalone X11, Windows and macOS independently. Test
mixed DPI, screen readers, IME, keyboard-only operation and offline recovery.
Keep GPUI pinned and opt-in until release builds, dependency notices, clean-room
checks and platform tests pass. No automatic settings overwrite or removal
of egui during the preview.
