# Native desktop migration

## Fork baseline at 9095e72

The shipping client remains egui. The opt-in GPUI window can:

- list depot files through the configured proxy, and preview one of them
- find the user's workspaces, and create, edit and delete them
- browse depot folders in a tree, up to 5000 direct subfolders each
- show open files by pending changelist
- create, describe, fill and delete changelists; descriptions may have several
  lines
- shelve and unshelve a whole numbered changelist, and delete its shelf
- check out one file at a time, and revert one after asking
- get the newest revision of a file or a whole folder, keeping local work
- add files or whole folders chosen in the system dialog, to the chosen
  changelist
- rename or move an open file, and mark a file for delete
- submit a pending changelist, after asking
- show the revisions of a file and the text of each
- compare a revision with the one before it, and an open file with its base
- mark open files that need resolving, and settle them one at a time: merge,
  keep both with marks, or keep one side
- integrate a file or folder into another one, after listing what would happen
- list streams and switch the workspace to one, after asking
- remember connections, only on request

It cannot yet compare any two revisions, integrate chosen revisions only, create
or edit streams, or merge and copy between streams where the server demands the
stream commands. It has no editor for merging by hand. See the checks for the
[window](../gui-parity/evidence/EV-010/1782-connection-shell.txt),
[proxy and discovery](../gui-parity/evidence/EV-010/1784-native-proxy-discovery.txt),
[workspace editor](../gui-parity/evidence/EV-010/1785-native-workspace-editor.txt),
[folder tree](../gui-parity/evidence/EV-010/1786-native-depot-tree.txt),
[file preview](../gui-parity/evidence/EV-010/1791-native-file-preview.txt),
[open files](../gui-parity/evidence/EV-010/1792-native-open-files.txt),
[check out and revert](../gui-parity/evidence/EV-010/1794-native-edit-revert.txt),
[sync](../gui-parity/evidence/EV-010/1798-native-sync.txt),
[submit](../gui-parity/evidence/EV-010/1799-native-submit.txt),
[add and delete](../gui-parity/evidence/EV-010/1801-native-add-delete.txt),
[shelves](../gui-parity/evidence/EV-010/1803-native-shelves.txt),
[changelists](../gui-parity/evidence/EV-010/1805-native-changelists.txt),
[rename](../gui-parity/evidence/EV-010/1806-native-rename.txt),
[add a folder](../gui-parity/evidence/EV-010/1808-native-add-folder.txt),
[history](../gui-parity/evidence/EV-010/1810-native-history.txt),
[differences](../gui-parity/evidence/EV-010/1812-native-differences.txt),
[resolve](../gui-parity/evidence/EV-010/1814-native-resolve.txt),
[long descriptions](../gui-parity/evidence/EV-010/1826-native-long-descriptions.txt),
[integration](../gui-parity/evidence/EV-010/1827-native-integrate.txt)
and [streams](../gui-parity/evidence/EV-010/1829-native-streams.txt).
Neither window mapping nor interaction tests establish visual parity.

Several rounds fixed shared client and server faults that the window's file
operations would have inherited:
[large submits, reconcile and clean](../gui-parity/evidence/EV-010/1787-large-submit-reconcile.txt),
[files with the same name](../gui-parity/evidence/EV-010/1788-same-name-operands.txt),
[revert, reopen and diff](../gui-parity/evidence/EV-010/1789-exact-open-files.txt),
[listings of several files](../gui-parity/evidence/EV-010/1790-listings-every-file.txt),
[open files per workspace](../gui-parity/evidence/EV-010/1793-opens-per-workspace.txt),
[lost work in submit and sync](../gui-parity/evidence/EV-010/1795-no-lost-work.txt),
[sync after a deletion](../gui-parity/evidence/EV-010/1796-sync-removes-deleted.txt),
[moves and reused paths](../gui-parity/evidence/EV-010/1797-moves-and-readds.txt),
[moves as one change](../gui-parity/evidence/EV-010/1800-whole-moves.txt),
[unshelve over local work](../gui-parity/evidence/EV-010/1802-safe-unshelve.txt),
[opening in a changelist](../gui-parity/evidence/EV-010/1804-open-in-changelist.txt),
[moves by depot path](../gui-parity/evidence/EV-010/1807-move-by-depot-path.txt),
[reconcile, status and clean outside the paths given](../gui-parity/evidence/EV-010/1809-scan-scope.txt),
[small differences](../gui-parity/evidence/EV-010/1811-line-differences.txt),
[merging both sides](../gui-parity/evidence/EV-010/1813-resolve-merges.txt),
[deleting an edited file](../gui-parity/evidence/EV-010/1816-protected-opens.txt)
and [changed files on sync and delete](../gui-parity/evidence/EV-010/1817-changed-files-kept.txt).

All three clients were then run against a reference server, version 2026.2, and
the faults that stopped daily work were fixed: [`fcc`](../gui-parity/evidence/EV-010/1815-reference-server.txt),
[the native window](../gui-parity/evidence/EV-010/1818-window-against-reference.txt) and
[egui](../gui-parity/evidence/EV-010/1819-egui-against-reference.txt). Both windows were driven by
their action code, not by hand. The native window has since been run
with scripted key presses against a reference server, for descriptions,
integration and streams. TLS,
proxies, Windows and macOS were not part of any of this.

The other way round, the reference client now works against our server for
[writing and keeping local work](../gui-parity/evidence/EV-010/1821-reference-client-writes.txt),
[merging](../gui-parity/evidence/EV-010/1822-reference-client-merges.txt),
[folders and file types](../gui-parity/evidence/EV-010/1823-reference-client-folders.txt),
[integration history](../gui-parity/evidence/EV-010/1824-integration-history.txt),
[labels, dates and other revision marks](../gui-parity/evidence/EV-010/1825-sync-revision-marks.txt)
and [stream workspaces](../gui-parity/evidence/EV-010/1828-stream-workspaces.txt). Each record lists what
still differs. A [submitted number](../gui-parity/evidence/EV-010/1820-submitted-numbers.txt)
is no longer used again by a second submit.

Open: [#46](https://github.com/calmasacow/ForceCraft/issues/46) `*` crossing
folders in listings, needs a decision;
[#55](https://github.com/calmasacow/ForceCraft/issues/55) revert and sync from
a subfolder, needs a decision;
[#66](https://github.com/calmasacow/ForceCraft/issues/66) the journal
follower's check for local opens never matches;
[#146](https://github.com/calmasacow/ForceCraft/issues/146) names with `@`, `#`,
`%` or `*` are not written the way the reference server writes them.

## Ownership and dependencies

At this baseline Gui/src/main.rs:22615 owns the application state and
presentation. Client/src/main.rs:239 resolves CLI policy. Client/src/session.rs:432
owns command and transfer state. GuiGpui/src/main.rs:66 owns the browser,
Client/src/query.rs:109 drives the bounded listing and Client/src/workspace.rs
reads and saves workspaces and runs the file actions and submit. Keep the protocol and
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
give the order; fault fixes in rounds 7 to 10, 13, 15 to 17, 20, 22, 24, 27, 29, 31, 33, 35 to 45 and 48 move the unfinished rows back.

| Rounds | Scope | Exit check | Status |
|---|---|---|---|
| 4–5 | Proxy routing, session history, workspace discovery and management | No direct retry, no secrets in history, correct per-user results | Done |
| 6–7 | Virtual trees, background operations, cancellation and reconnect | Bounded nodes and queues, no stale rows or replay of writes | Folder tree done. Background operations and reconnect pending |
| 8–11 | Changelists, file operations, submit and shelves | Compare CLI and desktop state on server, test partial failure | Done |
| 12–15 | History, diff, merge, streams and integration | Reject stale revisions, preserve local content on interruption | History, differences, resolve and integration done. Streams can be listed and switched; editing them and merging between them pending |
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
