# Native desktop migration

## Fork baseline at 88cbc44

The shipping client remains egui. The opt-in GPUI browser supports explicit
read-only listings, editing depot paths and switching session identities. It
sends every query through the configured proxy, finds the user's workspaces by
bounded query and remembers connections only on request. Creating, editing and
deleting workspaces is not available there yet. See the
[window checks](../gui-parity/evidence/EV-010/1782-connection-shell.txt)
and [combined checks](../gui-parity/evidence/EV-010/1784-native-proxy-discovery.txt).
Neither window mapping nor interaction tests establish visual parity.

## Ownership and dependencies

At this baseline Gui/src/main.rs:22606 owns the application state and
presentation. Client/src/main.rs:228 resolves CLI policy. Client/src/session.rs:426
owns command and transfer state. GuiGpui/src/main.rs:60 owns the browser and
Client/src/query.rs:91 drives the bounded listing. Keep the protocol and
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
before edits. Serialize manifest, lockfile and evidence index changes.

| Rounds | Scope | Exit check |
|---|---|---|
| 4–5 | Proxy routing, session history, workspace discovery and management | No direct retry, no secrets in history, correct per-user results |
| 6–7 | Virtual trees, background operations, cancellation and reconnect | Bounded nodes and queues, no stale rows or replay of writes |
| 8–11 | Changelists, file operations, submit and shelves | Compare CLI and desktop state on server, test partial failure |
| 12–15 | History, diff, merge, streams and integration | Reject stale revisions, preserve local content on interruption |
| 16–18 | Specifications, labels, jobs, search and asset previews | Enforce permissions, paging and decoded size limits |
| 19–21 | Docking, themes, commands, shortcuts, tools and administration | Restore layouts safely, verify keyboard paths and privilege checks |
| 22–24 | Scale, accessibility and full [inventory](../gui-parity/README.md) | Record evidence for every supported action and outstanding gap |
| 25–27 | Packaging, migration, release candidate and retirement | Restore previous binary and settings in a rollback drill, obtain explicit retirement approval |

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
