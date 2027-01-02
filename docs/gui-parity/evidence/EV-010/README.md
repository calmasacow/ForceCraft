# EV-010 — live GUI acceptance run (2026-11-27)

Disposable server-backed run of the `forcecraft-gui` client against a fresh
ForceCraft server and a real workspace. The run verifies that the views and
dialogs render live server state rather than demo rows; it does not replace the
per-task acceptance checks that need multi-step interaction (noted below).

Index status (2027-01-02): 1881 numbered records, contiguous 1-1881, and every
record stays named below. The ranges 1357-1560 are listed by their owningchord, 1583-1593 the fstat paths, 1594-1598 the resource analysis,
1599-1602 the changes and history-cache fixes, 1603-1604 the empty shelve,
1605-1608 the sync cost, 1609-1610 the blob investigation, 1611-1613 the
proxy budget, 1614-1616 the idle release, 1617-1620 the blob sweep,
1621-1626 the chunk store, 1627-1634 internal drag and drop, 1635-1639 the
multi-target tools, 1640-1643 the executable-bit parity fix, 1644-1647 the
resident-state measurement, 1648-1653 the measurement confidence pass,
1654-1660 the batch 19 fixes, 1661-1670 replication topology and status
(#687), 1671-1680 character-set conversion (#676), 1681-1690 replication
failover (#688), 1701-1703 the multi-target Rename/Move and Change Filetype
batch (#673 M3), 1704-1705 aggregate File Properties (#673 M4), and
1706-1708 batched Delete Local File and Mark for Add (#673 M5),
1709-1710 multi-file Revision Graph and Time-lapse input (#673 M6),
1721-1733 the internal drag and drop live follow-up (#672),
1734-1738 the Windows server+CLI build and service smoke slice (#235), and
1739-1743 the Windows x86_64 release archive packaging, CI validation and
publication slice (#723), 1744-1749 the opt-in hosted search/review close-out
and conservative README audit (#677), 1750-1754 Windows release archive binary
parity and user installer (#723/#729), 1755-1758 the Linux end-user
installer and full uninstall cleanup (#730), 1759-1762 the Linux package
icon and `.desktop` Icon fix (#730 follow-up), 1763-1767 installer
consolidation (PR #735), 1768-1770 the end-user guide and state audit
(PR #734), 1771-1773 shipping the guide in both 17-entry archives,
1774-1837 the fork rounds and fixes through fork #175, 1838-1840 the
2027-01-01 server parity refresh (#739), 1841-1843 the 2026.2 server surface
fields (#740), 1844-1847 the fcc option and structured-output parity slice
(#750), 1848-1851 move metadata and history continuity (#742), 1852-1854 shelf
semantics, @=N resolution and refusal contracts (#744), 1855-1857 the server
structured-answer field completion (#741), and 1858-1860 changelist lifecycle
wording and pending describe (#743), 1861-1863 timezone-aware server date
rendering (#747), 1864-1866 deleted-file, revert/disk and merge/sync wording
(#746), 1867-1870 protection visibility and matching semantics (#751),
1871-1873 undo first revision, verify `-q` and end-state parity (#745),
1874-1877 revision specifiers, wildcards and special names (#748), and
1878-1881 native-window history, diff, stream and integration workflows (#752).
The earlier 1-597 records are unchanged. The batch 2adds the per-job-view column design, save/apply, relaunch, malformed,
removed-id, reset, global-fallback, test, check and summary records 929–938.
Issue #477 adds the persistent-session lock harness, instrumentation, read,
mixed and write scaling runs, wait detail, decision and checks records 939–948.
Issue #469 adds the cross-root folder diff byte probe records 949–958. Issue
#506 adds the server command line and checkpoint records 959–968. Issue #470
adds the expanded thumbnail formats and scene preview records 969–978. Issue
#507 adds the filetype keyword, mode-bit, auto-detection, alias, retention and
check records 979–988. Issue #471 uses 989–998 and issue #508 uses 999–1008;
both land before this change. Issue #517 adds the fail-closed random-source
design, helper, challenge, ticket, MFA, password, audit, test, check and
summary records 1009–1018. Issue #472 adds the bounded media-preview design,
PCM WAV sample and waveform, codec, time-cap, over-cap, missing-copy, test,
check and summary records 1019–1028.
Issue #450
added the M8 client/server parity rerun records 760–761; issue #458 adds the
theme-surface build record 762 and the live records 763–766; issue #456 adds
the cancel build record 767 and the live/test records 768–777; issue #451 adds
the lazy small-body record 778; issue #459 adds the launch-path records
779–798; issue #452 adds the wildcard listing records 799–808; issue #453 adds
the streaming read-memory records 809–818; issue #455 adds the global-shelf
records 819–828; issue #454 adds the first-write records 829–838; issue #457
adds the Get Revision records 839–848; issue #465 adds the optional-column
records 849–858; issue #463 adds the lock enforcement and admin recovery
records 859–868; issue #467 adds the typemap canonicalisation and case records
869–878; issue #464 adds the bounded replica write/lock forwarding design,
subset, unit tests, two-server acceptance run, per-case state checks, checks
and summary (879–888). Issue #164
added the stream workspace and CLI/GUI stream parity records 598–607; issue
#210 added the server strict-WAL SIGKILL/counter records 608–609; issue #162
added the stream populate/import records 610–614; issue #303 added the
repository/DVCS command-surface records 615–620; issue #288 added the live
desktop/GUI DVCS subset records 621–630; issue #302 added the native
administration panel records 631–640; issue #166 added the fresh-server stream
acceptance records 641–650; issue #304 added the local search and
review-service boundary records 651–655; issue #289 added the administration
re-verification records 656–665; issue #291 added the search and review
re-verification records 666–675; issue #290 added the theme re-verification
records 676–685; issue #192 added the GUI accessibility records 686–695; issue
#197 added the GUI MFA and charset records 696–705; issue #201 added the GUI
thumbnail cache eviction records 706–715; issue #202 added the HTML tab
sanitizer records 716–717; issue #199 added the image and folder diff edge
case records 718–727; issue #200 added the dashboard recovery records 728–737;
issue #203 added the context menu customization test records 738–739; issue
#194 added the localisation, date and non-ASCII records 740–749; issue #195
added the repeatable screenshot driver and its capture records 750–759.
Issue #508 adds the client machine-readable output, message tags, progress and
argument-batch records 999–1008.

## Environment

- Server: `target/release/forcecraft` with
  `FORCECRAFT_PORT=17772`, `FORCECRAFT_ROOT=/tmp/opencode/fc-gui/root`
- Client workspace: `accept-ws`, user `accept`, root `/tmp/opencode/fc-gui/ws`
- View: `//depot/... //accept-ws/...`
- GUI: `target/debug/forcecraft-gui` (build clean), settings file containing
  only `server`, `user`, `client`, `cwd`, `insecure`, `ui.version`.

## Seeded data

- Initial submit: `src/hello.txt`, `src/util.rs`, `docs/readme.md`,
  `assets/pixel.png`.
- Second submit: `hello.txt` revision 2 (`Update hello text`).
- Pending: `hello.txt` revision 3 edit in numbered changelist 3
  (`Pending work for acceptance`), plus a `util.rs` edit.
- Specs: label `LAB-1`, branch `BR-1`, job `JOB-001`, group `accept-group`,
  user `tester`, stream depot `streams`, streams `//streams/main` (mainline)
  and `//streams/dev` (development, parent `//streams/main`).

Commands used are ordinary `fcc` client commands (`client -i`, `add`,
`submit`, `edit`, `change -i`, `label -i`, `branch -i`, `job -i`, `group -i`,
`user -i`, `depot -i`, `stream -i`). The server and workspace are disposable;
no system services were created.

## Capture mechanism

The GUI has acceptance-only environment hooks (documented in
`ORCHESTRATION.md`): `FORCECRAFT_GUI_SCREENSHOT` writes the rendered frame as a
PPM and optionally exits, and `FORCECRAFT_GUI_SELECT`, `_OPEN` and `_FIND`
select a path / open a selection-driven view / run a Find File query. These are
inert in normal use.

## Observed results

| Artifact | Task | Observation |
|---|---|---|
| `01-files-workspace.png` | P0-14, P1-16 | Files lists four depot files with head revision, have revision, type, status, pending action and changelist. The workspace tree is the live client root `/tmp/opencode/fc-gui/ws`, with `#2 <text> · edit` overlays. |
| `02-pending.png` | P0-3, P0-9 | Pending view shows the default and numbered pending changelists, the edited file, filters and details tabs. |
| `03-submitted.png` | P1-15 / P0-14 | Submitted changes list live history. |
| `04-history.png` | P1-15 | File history shows revisions `#2` and `#1` with change, date, user, filetype, action and description; filters and Get Rev / Diff Prev / Diff 2 / Preview / Annotate / Copy actions are present. |
| `05-streams.png` | P1-6 | Streams lists `//streams/dev` (development, parent `//streams/main`) and `//streams/main` (mainline). |
| `06-workspaces.png` | P0-7, P1-16 | Workspaces lists `accept-ws` with owner, date and the real root `/tmp/opencode/fc-gui/ws`. |
| `07-branches.png` | P1-5 | Branches lists `BR-1` from the live spec list. |
| `08-labels.png` | P1-5 | Labels lists `LAB-1` with date and owner. |
| `09-jobs.png` | P1-5 | Jobs lists `JOB-001`, status `open`, user and description. |
| `10-groups.png` | P1-4 | Groups lists `accept-group` with users and description. |
| `11-stream-graph.png` | P1-13 | Stream Graph renders the live `main → dev` hierarchy, type styling, picker/filters, hint note, zoom/width controls and legend. |
| `12-dashboard.png` | P1-12 | Dashboard counts match the server: 1 pending changelist, 2 open files, 4 recent submitted changes, 4 have revisions, 1 job, 0 fixes, 0 out-of-sync; resolve-needed is explicitly unsupported, MOTD/What’s New are explicitly unavailable, update check is marked a local placeholder. |
| `13-find-file.png` | P1-14 | Find File ran `*.txt` against `//depot/...` and returned one live row with path, revision, action, change and filetype. Date/size show `—` with the note that `files` does not report them. Find Text/Search Service are disabled with reasons. |
| `14-revision-graph.png` | P1-1 | Revision Graph shows `#1 add` and `#2 edit` nodes/edges, filters, node details, SVG export enabled, PNG/PDF disabled with reasons. |
| `15-time-lapse.png` | P1-2 | Time-lapse View loaded revisions `#1–#2`, rendered line numbers, per-line attribution, legend and revision/line details. |
| `16-diff.png` | P0-4 | In-app diff of head vs workspace for `hello.txt` with combined/side-by-side, chunk navigation, whitespace control and export. |
| `17-preview.png` | P1-3 | Preview pane renders the workspace text of `hello.txt` with line numbers. |
| `18-connection.png` | P1-7 | Connection dialog shows the live profile, recent/favourite selectors, environment access and the saved-setting sources. |
| `19-notifications.png` | P1-17 | Notification Center shows the local update-check placeholder, severity filters, dismiss controls and explicitly unavailable MOTD/What’s New sources. |
| `20-menu-file.png` | P0-13 | File menu renders real commands and disabled items with no silent placeholders (`Print...` disabled without a backend, `Cancel Operation` disabled while idle). |
| `21-menu-actions.png` | P0-13 | Actions menu disables selection-dependent commands; no `Noop` entries. |
| `22-menu-view.png` | P0-13 | View menu: tree/view actions are wired or disabled with reasons. |
| `23-menu-tools.png` | P0-13 | Tools menu: custom tools, HTML tools and disabled administration entries. |
| `24-context-header.png` | P0-13 | Table-header context menu: column toggles, Export, Print Preview and the disabled print backend. |
| `25-jobs-views.png` | P2-2 | Jobs view selector, New/Save As/Edit/Rename/Delete/Use in Pending, query preview and note that file-path filtering is unavailable. |
| `26-job-view-builder.png` | P2-2 | New Job View builder with field/operator/value rows, query preview, Copy and inline name validation. |
| `27-image-diff-side-by-side.png` | P2-3 | PNG revision vs workspace in Side-by-side mode with dimensions, byte sizes and format/limits notes. |
| `28-image-diff-overlay.png` | P2-3 | Overlay mode at 50% opacity. |
| `29-image-diff-slider.png` | P2-3 | Slider mode with the draggable divider. |
| `30-image-diff-tween.png` | P2-3 | Tween mode (crossfade). |
| `31-folder-diff.png` | P2-3 | Folder Diff: changed/unique classification, counts, filters and pair actions. |
| `32-folder-diff-changed-filter.png` | P2-3 | Folder Diff filtered to Changed only. |
| `33-system-info.png` | P2-11 | System Info: app/server versions, connection, workspace root source, TLS/trust state, paths, OS and explicit unavailable fields; credential value never shown. |
| `34-debugging-info.png` | P2-11 | Debugging Info: bounded log, redaction notice, connection summary, active job/tabs/notifications, recent commands/errors, Copy/Save. |
| `35-whats-new.png` | P2-11 | Local What’s New notes, explicitly non-authoritative with no network feed. |
| `36-menu-help.png` | P2-11 | Help menu with System Info, Debugging Info, What’s New, local documentation, and disabled online help/support/MOTD with reasons. |
| `37-open-with.png` | P2-12 | Open With: resolved local target, extension key, program/arguments, remember/default options, and explicit OS-association/single-instance limits. |
| `38-manage-associations.png` | P2-12 | Manage Associations: per-extension program/args, default-on-open, save/remove/reset, and the in-app-only scope note. |
| `39-thumbnails-120.png` | P2-4 | Files in Thumbnails 120: real PNG thumbnails for local images; text/depot-only cells show icons with "not an image"/format reasons. |
| `40-thumbnails-160.png` | P2-4 | Thumbnails 160 mode. |
| `41-date-format-iso-submitted.png` | P2-9 | Submitted changes rendered with the ISO date format. |
| `42-date-format-iso-history.png` | P2-9 | File history dates use the same formatter. |
| `43-unloaded-surface.png` | P2-1 | Unloaded Workspaces tab shows the archived workspace with owner/root/date/description, filters, Reload and section tabs. |
| `44-unloaded-reloaded.png` | P2-1 | After Reload, the workspace is gone from the archived list (0 archived workspaces) and the server confirms `Client w reloaded.` |
| `45-context-menu-prefs.png` | P2-13 | Context Menus preference: object selector, per-item visibility, move up/down, reset, preview. |
| `46-double-click-prefs.png` | P2-13 | Double Click preference matrix per object type with unsupported actions explained. |
| `47-context-menu-default.png` | P2-13 | Default tree-folder context menu includes “Folder History”. |
| `48-context-menu-hidden.png` | P2-13 | Same menu with “Folder History” hidden via the persisted preference. |
| `49-torn-off-pending.png` | P1-8 | Pending torn off: it is absent from the main tab strip and the Window menu lists “Main Window” and “Pending Changelists — torn off”. `xprop` showed two separate ForceCraft windows. |
| `50-docked-pending.png` | P1-8 | After Dock: one window, “No torn-off windows” in the Window menu, Pending Changelists restored to the tab strip, and `ui.torn` cleared. Restart restored the torn window before docking. |
| `51-core-fstat-move.txt` | — | Core-gap log: `fstat` size/digest/lock fields, exclusive-lock flow and local move. |
| `52-resolve-gui.png` | P0-6 | Resolve workflow captured from the live GUI. |
| `53-resolve-core.txt` | P0-6 | Server-owned resolve acceptance log: preview, accept source and submit blocking. |
| `54-typemap-editor.png` | — | Server typemap editor: ordered rows, comments, effective examples and test path. |
| `55-typemap-saved.png` | — | GUI typemap save round-trip, accepted and reloaded. |

## Live workflow smoke (2026-12-04)

A second live run against a fresh disposable server exercised the write flows
that the first run left open. It used the debug GUI on a real display, a
disposable workspace and ordinary `fcc` setup commands. Button positions were
located from the rendered frame so restored window geometry did not affect the
run.

| Artifact | Task | Observation |
|---|---|---|
| `138-gui-submit-dialog.png` | P0-3 | Submit Changelist: 2 shows the description, validation notes and the one included file `//depot/src/util.rs`. |
| `139-gui-submit-result.png` | P0-3 | Submitted Changelists lists change 2 "GUI submit smoke"; the file is no longer pending. |
| `140-gui-shelve-dialog.png` | P0-5 | Shelve Files: 3 shows the target changelist, the included file and the whole-changelist limitation. |
| `141-gui-shelve-result.png` | P0-5 | The log reports "Change 3 files shelved." and the pending change remains listed. |
| `142-gui-unshelve-dialog.png` | P0-5 | Unshelve: default shows shelf 3, the target changelist and the included file. |
| `143-gui-unshelve-result.png` | P0-5 | The log reports `//depot/docs/readme.md#1 - unshelved, opened for edit`; the default changelist now has two open files. |
| `144-gui-resolve-dialog.png` | P0-6 | Resolve reports 1 unresolved file, the merge record, reported source, diff, and Accept Source / Target / Merged controls. |
| `145-gui-resolve-result.png` | P0-6 | Accept Source marks the record resolved (Source) and shows the merged workspace content. |
| `146-gui-submit-shelve-resolve.txt` | P0-3, P0-5, P0-6 | Environment, setup, server checks and residual notes for the workflow run. |

## Pending Edit routing live check (2026-12-04)

A disposable loopback server and workspace held two opened files in numbered
pending changelist 2. On the live debug GUI, the details-strip Edit button and
the pending-changelist context item both opened the changelist editor. No
Submit dialog appeared and the server still listed change 2 as pending after
the routes were exercised.

| Artifact | Task | Observation |
|---|---|---|
| `151-pending-details-edit.png` | P0-0.2 | Details Edit opens "Pending Changelist: 2" with the description, files, jobs, and Save/New/Delete/Cancel; no Submit control. |
| `152-pending-context-menu.png` | P0-0.2 | Pending changelist context menu shows "Edit Pending Changelist '2'" and no submit action is invoked by opening the menu. |
| `153-pending-context-edit-result.png` | P0-0.2 | The context item opens the same changelist editor for change 2. |
| `154-pending-edit-routing.txt` | P0-0.2 | Environment, seed, input/capture method, server state before/after, and evidence that change 2 stayed pending and only change 1 was submitted. |

## Delete routing live check (2026-12-04)

A disposable loopback server held three depot files and a two-stream hierarchy.
The Streams context menu deleted `//streams/dev` while the depot file list and
opened list stayed unchanged. The same live GUI confirmed an untracked local
file before removing it, and refused the local delete of the tracked
`src/hello.txt`. The pre-fix frame is included to identify the defect; the
post-fix frames and the text log are the acceptance record.

| Artifact | Task | Observation |
|---|---|---|
| `159-gui-delete-stream-dialog.png` | P0-0.1 | Stream Spec editor for `//streams/dev` with the "Delete stream … This cannot be undone." confirmation. |
| `160-gui-delete-stream-result.png` | P0-0.1 | After Delete, Streams lists only `//streams/main`; the log reports the stream deleted and the workspace still reports 3/3 files. |
| `161-gui-delete-local-tracked-before-fix.png` | P0-0.1 | Baseline defect: a tracked `src/hello.txt` (`#1`) gets the local delete confirmation. The dialog was cancelled. |
| `162-gui-delete-local-tracked-refused.png` | P0-0.1 | After the fix, Actions shows Delete Local File disabled for the same tracked selection. |
| `163-gui-delete-local-confirm.png` | P0-0.1 | Untracked `scratch.txt` gets the explicit local delete confirmation. |
| `164-gui-delete-local-result.png` | P0-0.1 | After Delete and Refresh, `scratch.txt` is gone from the tree while tracked `src/hello.txt` remains. |
| `165-gui-delete-routing.txt` | P0-0.1 | Builds and hashes, seed, server before/after output, checks and residual notes. |

## Workspace editor save round-trip (2026-12-04)

A disposable server held an existing workspace with four custom mappings (one
exclude line), non-default options and submit options, an alternate root, a
unix line ending and a description. The live GUI opened that spec, saved it
without edits, and read it back. All mappings, options, alt roots, line ending
and description were unchanged; only the server-maintained Update/Access
timestamps moved. A New Workspace attempt with the same name was rejected by
inline validation before any write.

| Artifact | Task | Observation |
|---|---|---|
| `170-workspace-editor-existing.png` | P0-0.4 | Workspace editor loads custws with every custom mapping (including the exclude line), options, submit options, alt root and line ending; no fixed default mapping is shown. |
| `171-workspace-save-roundtrip.txt` | P0-0.4 | Environment, binary hashes, seed, capture method, normalized body hashes, stored-spec comparison and residual notes. |
| `172-new-workspace-existing-name.png` | P0-0.4 | New Workspace with the existing name custws shows the "already exists" validation error and does not create or overwrite. |
| `173-workspace-save-result.png` | P0-0.4 | The unchanged save closes the editor and the Log reports "Workspace 'custws' saved." |

## Filter builder facade live check (2026-12-04)

A disposable server and workspace held four streams (two of them development),
three submitted changes and two numbered pending changelists. On the live debug
GUI, the Streams field/operator controls changed the predicate and reduced the
table to the two matching rows; an unsupported Streams field stayed labelled
"(ignored: no data)" and returned all rows. The Pending view exposed a real
count/rows mismatch, which is fixed and re-checked here. Files, which has no
filter bar, keeps its filter commands visibly disabled.

| Artifact | Task | Observation |
|---|---|---|
| `174-gui-filter-streams-initial.png` | P0-0.5 | Streams with no filter: "4 matches" and four rows (dev, feat, main, rel); summary says "none applied". |
| `175-gui-filter-streams-applied.png` | P0-0.5 | Streams with Type is "development": "2 matches" and only dev and feat are drawn. |
| `176-gui-filter-field-ignored.png` | P0-0.5 | Streams with the unsupported Depot field: summary says "(ignored: no data)" and all four rows return; the count agrees. |
| `177-gui-filter-pending-bug.png` | P0-0.5 | Before the fix: Pending "Files is 1" reported "2 matches" but still drew the default, 4 and 5 changelists. |
| `178-gui-filter-pending-fixed.png` | P0-0.5 | After the fix: the same filter reports "2 matches" and draws only changes 4 and 5. |
| `179-gui-filter-disabled-files.png` | P0-0.5 | Files in Folder has no filter bar; Save Filter…, Clear Filter and Refresh Filter are greyed out in the menu. |
| `180-gui-filter-builder.txt` | P0-0.5 | Environment, seed, input/capture method, the two defects and fixes, targeted checks and residual notes. |

## Tab lifecycle live check (2026-12-04)

A disposable loopback server held three pending changelists and a custom
Pending column/filter/sort fixture. On the live debug GUI the Pending tab was
closed, reopened from "+", selected again after a restart, and finally removed
with the rest of the open set to exercise the fallback. Opening all fifteen
views exposed an overflow defect: tabs after the visible run could not be
reached. The strip now clips before the view-mode control, scrolls with the
wheel and reveals the selected tab.

| Artifact | Task | Observation |
|---|---|---|
| `298-tab-strip-labels.png` | P0-12 | Agreed labels in order: Files in Folder, Pending Changelists, History, Workspaces, Submitted Changelists, Streams. Pending shows the custom filter (2 matches), Description-first columns with Files hidden, and Alpha before Zebra. |
| `299-pending-closed-neighbor.png` | P0-12 | Closing the active Pending tab selects the left neighbour Files in Folder; settings immediately record `ui.tabs=files,history,workspaces,submitted,streams` and `ui.current_tab=files`. |
| `300-add-view-menu.png` | P0-12 | The "+" menu lists only unopened views (Pending Changelists, Branch Mappings, Labels, Jobs, Stream Graph, Groups, Remote Mappings, Repos, Git References, HTML); no open view can be duplicated. |
| `301-pending-reopened-state.png` | P0-12 | Pending reopened from "+" at the end of the strip; filter, count, row order and visible columns are unchanged, and `ui.tabs` now ends in `pending`. |
| `302-restart-active-tab.png` | P0-12 | After a kill and relaunch the saved open set returns in the same order and History is active. |
| `303-restart-pending-state.png` | P0-12 | Selecting the restored Pending tab shows the same filter, count, sort and column set as before the restart. |
| `304-close-last-tab-fallback.png` | P0-12 | Six Window > Close Tab closes reduce the strip to the defined single-tab fallback: Files in Folder remains, `ui.tabs=files`. |
| `305-all-open-before-fix.png` | P0-12 | Baseline defect: with all fifteen views open the strip runs under the view-mode control and later tabs are unreachable. |
| `306-all-open-scrolled.png` | P0-12 | After the overflow fix the strip is clipped and scrolled to the tail (Labels through HTML) with HTML active; "+" remains in its own slot and takes no click when every view is open. |
| `307-tab-lifecycle-live.txt` | P0-12 | Environment, seed, step log, settings snapshots, the overflow fix and its test, duplicate guard, checks and residual notes. |

## Submit window live check (2026-12-04)

A disposable loopback server held two edited files in numbered changelist 2 and
an open job. The live debug GUI selected that changelist, opened the Submit
window, excluded and re-included one file, cleared the description to expose
the validation blocker, added `job-001`, survived a server-side job rejection,
and then submitted. Server `change -o`, `files`, `opened`, `changes` and
`fixes` output match the final dialog.

| Artifact | Task | Observation |
|---|---|---|
| `181-submit-dialog-two-files.png` | P0-2 | "Submit Changelist: 2" lists both depot files as included, the description, validation notes, Jobs/Options sections and Save/Submit/Cancel. |
| `182-submit-file-excluded.png` | P0-2 | Clearing the `//depot/docs/readme.md` checkbox changes the header to "Files (1 of 2 included)" and leaves only `//depot/src/hello.txt` checked. |
| `183-submit-validation-empty-description.png` | P0-2 | An empty description produces "Description is empty; a description is required before submit." and disables Submit. |
| `184-submit-failed-retained.png` | P0-2 | After the server rejects the job sync, the dialog keeps the description, the `job-001` row, both included files and shows the error. |
| `185-submit-progress.png` | P0-2 | Submit shows a spinner and "Submitting…" with the log reporting `job-001 fixed by change 2`, "Submitting change 2." and "Locking 2 files ...". |
| `186-submit-result.png` | P0-2 | The dialog reports "Change 2 was submitted." and Pending drops to one match (the default changelist). |
| `187-submit-live.txt` | P0-2 | Build hashes, seed, GUI steps, server before/after output, checks and residual notes. |

## Pending changelist editing live check (2026-12-04)

A disposable loopback server held three files opened for edit in the default
changelist and one job. The live GUI created a numbered changelist, moved the
open files into it, removed one back to the default, attached the job, and
submitted the remaining two files. The server describe, opened list and job
fix list match the dialog state. The check exposed three real defects: the
New form's Save was disabled, an untouched move into an existing changelist
cleared its description, and the server rejected a reopen to the default
changelist. All three are fixed in this branch and the frames below are the
acceptance record.

| Artifact | Task | Observation |
|---|---|---|
| `188-pending-create-before-fix.png` | P0-3 | Baseline defect: the New form shows a filled description but Save is disabled, and the read-only note describes the default changelist. |
| `189-pending-create-form.png` | P0-3 | Fixed creation form: Save is enabled and the default-changelist note is absent. |
| `190-pending-created.png` | P0-3 | After Save, change 2 exists with the entered description; the editor now edits change 2 and the log reports "Change 2 created." |
| `191-pending-move-before-fix.png` | P0-3 | Baseline defect: the move form targets change 2 but its description field is empty instead of showing the existing description. |
| `192-pending-move-dialog.png` | P0-3 | Fixed move form: the target description is loaded, so an untouched move preserves it. |
| `193-pending-moved.png` | P0-3 | All three default-changelist files moved into change 2; the server lists them in change 2. |
| `194-pending-removed.png` | P0-3 | `readme.md` removed back to the default changelist; change 2 now has the two acceptance files and the log reports the reopen to the default change. |
| `195-pending-job-added.png` | P0-3 | JOB-001 attached in the editor; Jobs (1) shows the job and the server reports the fix as open. |
| `196-pending-submit-dialog.png` | P0-3 | Submit Changelist: 2 shows two included files and the attached job. |
| `197-pending-submitted.png` | P0-3 | After Submit, change 2 is submitted, the two files are at `#2`, and only the default changelist remains pending. |
| `198-pending-submitted-view.png` | P0-3 | Submitted Changelists lists change 2 "GUI pending changelist check". |
| `199-pending-changelist-live.txt` | P0-3 | Environment, build hashes, seed, step log, defect descriptions and server describe/opened/fixes output. |

## Integrated diff viewer live check (2026-12-04)

A disposable loopback server and workspace held a modified `demo.txt` with two
text edits and one trailing-space-only edit, an unchanged `clean.txt`, and a
120-line `long.txt` with two distant edits. On a private virtual X display the
debug GUI opened the in-app diff, switched combined/side-by-side, changed the
whitespace mode, stepped chunks and closed the window. The no-difference case
exposed a misleading malformed-output note for a header-only payload; the
parser now treats that payload as an empty comparison.

| Artifact | Task | Observation |
|---|---|---|
| `200-gui-diff-open.png` | P0-4 | Combined head-vs-workspace diff for the modified `demo.txt`: +3/-3, three chunks and "Difference 1 of 3". |
| `201-gui-diff-side-by-side.png` | P0-4 | Side-by-side mode keeps the pair, counts and chunk list and renders two aligned columns. |
| `202-gui-diff-whitespace-ignored.png` | P0-4 | "Ignore Whitespace" drops the trailing-space-only change: +2/-2 and two chunks. |
| `203-gui-diff-chunk-next.png` | P0-4 | Next selects "Difference 2 of 2" and scrolls to the second change. |
| `204-gui-diff-closed.png` | P0-4 | Close returns to the Files view; the GUI process stayed alive with no child process, so no external viewer ran. |
| `205-gui-diff-no-differences-before-fix.png` | P0-4 | Baseline defect: an unchanged file shows the misleading "did not contain any hunks" note next to "No differences to show." |
| `206-gui-diff-no-differences.png` | P0-4 | After the fix: +0/-0, "No differences." and disabled Previous/Next. |
| `207-gui-diff-long-open.png` | P0-4 | `long.txt` in Combined mode with two chunks about 100 lines apart. |
| `208-gui-diff-long-chunk-next.png` | P0-4 | Next scrolls the long diff from the top of the file to "Difference 2 of 2". |
| `209-gui-diff-live.txt` | P0-4 | Environment, build hashes, seed, method, defect and residual notes. |

## Shelve and unshelve live check (2026-12-04)

A disposable loopback server held a working edit in numbered change 2. The live
debug GUI shelved it with the revert option, unshelved the same shelf into the
default changelist, and deleted the shelf through its confirmation dialog. The
restored file hash matched the pre-shelve file, and the server showed the shelf
created, retained and removed in that order. A second change exposed a rejected
shelf transfer: the dialog reported the unreadable working copy, the pending
row and included file stayed visible, no shelf was published, and the local
bytes did not change. The check also exposed and fixed two defects: unshelve
wrote nested depot paths to a basename at the workspace root, and a successful
shelve with revert raised a false command error from the canonical empty-open
reply.

| Artifact | Task | Observation |
|---|---|---|
| `210-shelve-dialog.png` | P0-5 | "Shelve Files: 2" shows the target change, the included `//depot/src/hello.txt` row, the revert option and the whole-changelist limitation. |
| `211-shelve-result.png` | P0-5 | Pending shows change 2 with "Shelved Items (1)" and the file marked shelved; the log reports the shelf and the revert, with no error toast. |
| `212-unshelve-dialog.png` | P0-5 | "Unshelve: default" shows shelf 2, its source change and the included file. |
| `213-unshelve-result.png` | P0-5 | The log reports the unshelve and the file is open in the default changelist; the restored hash equals the pre-shelve hash and no root-basename copy exists. |
| `214-delete-shelf-confirm.png` | P0-5 | "Delete Shelved Files" names change 2, states that one shelved file will be removed and requires an explicit Delete. |
| `215-delete-shelf-result.png` | P0-5 | The log reports the shelved files deleted, the shelf row is gone and the unshelved local content is unchanged. |
| `216-shelve-failed.png` | P0-5 | A shelf whose working copy became unreadable keeps the dialog, the included file and the change row, and shows the read error. |
| `217-shelve-failed-retained.png` | P0-5 | After closing the failed dialog, change 3 remains pending with its file, the shelf list is empty and the error notification names the path. |
| `218-live-shelve-unshelve.txt` | P0-5 | Build hashes, seed, GUI steps, server before/after output, the two fixes, checks and residual notes. |

## Background refresh, activity and error window live check (2026-12-04)

A disposable loopback server and a private X11/Xwayland display carried the
live GUI through timed refresh, a server stop, the error window, reconnect and a
cancelled command. A file submitted outside the GUI appeared in the Files table
and tree after the timer without F5. Stopping the server left the rows visible
but marked the link lost and showed the elapsed refresh age, so stale rows were
not presented as fresh. The error list recorded three distinct failing commands
and Previous/Next moved through them. Reconnect returned the client to
"Connected" and refreshed the active view. The run also exposed a copy defect:
Preferences said cancellation was unavailable even though the Activity window
could stop a running command. The page now describes the wired client-boundary
cancel path, with a regression test.

| Artifact | Task | Observation |
|---|---|---|
| `249-gui-files-before-refresh.png` | P0-10 | Files with three seeded rows, status "Connected" and "Refreshed just now". |
| `250-gui-files-after-auto-refresh.png` | P0-10 | A file submitted outside the GUI appears after the timed refresh; hello.txt also moved to #3. No F5 or Refresh was pressed. |
| `251-gui-activity-popup.png` | P0-10 | Activity lists 12 commands with state, duration and item counts; footer shows the last refresh age. |
| `252-gui-before-server-stop.png` | P0-10 | Last connected frame before the server is stopped. |
| `253-gui-server-stopped.png` | P0-10 | "Connection lost", "Refreshed 25.2s ago", red error badge and a reconnect banner naming the 30-second retry. |
| `254-gui-error-window.png` | P0-10 | Errors: "1 of 1", command user-files, connection refused; Copy/Clear enabled and Previous/Next disabled for one entry. |
| `255-gui-second-error-pending.png` | P0-10 | Pending tab after the timer adds a second failing command. |
| `256-gui-error-window-three.png` | P0-10 | Three distinct errors (user-files, user-info, user-opened); "3 of 3". |
| `257-gui-error-previous.png` | P0-10 | Previous moves to "2 of 3" (user-info) with Next enabled. |
| `258-gui-error-first.png` | P0-10 | Previous reaches "1 of 3" (user-files); Next enabled and Previous disabled at the oldest entry. |
| `259-gui-reconnect-menu.png` | P0-10 | Connection menu offers Reconnect while the link is down. |
| `260-gui-reconnected.png` | P0-10 | After Reconnect: "Connected" and "Refreshed 2.3s ago"; the old errors remain reviewable. |
| `261-gui-activity-after-reconnect.png` | P0-10 | The empty-open reply after reconnect is recorded as completed user-opened, not failed. |
| `262-gui-cancel-running.png` | P0-10 | Blocked command shown as running with elapsed time and an enabled Cancel button. |
| `263-gui-cancelling.png` | P0-10 | Cancel logs "cancellation requested" and "Operation cancelled"; the entry is marked cancelled. |
| `264-gui-cancelled.png` | P0-10 | Final cancelled state with duration and no running command. |
| `265-gui-preferences-stale-cancel-text.png` | P0-10 | Defect frame: Performance page wrongly says Cancel stays disabled because the core has no cancellation hook. |
| `266-gui-preferences-cancel-text-fixed.png` | P0-10 | Fixed copy describes client-boundary cancellation and the server-side completion caveat. |
| `267-live-refresh-activity-errors.txt` | P0-10 | Build, seed, steps, exact observations, the copy defect and fix, checks and residual limits. |
## Saved filters live check (2026-12-04)

A fresh disposable server and workspace held three Pending rows: the default
changelist, change 2 from `accept-ws` with a shelved file, and change 4 from
`accept-ws` without a shelf. A numbered change from another workspace/user was
seeded as well, but the Pending shelf fetch is scoped to the current user and
workspace, so it was not drawn. The debug GUI ran on a private nested
`kwin_wayland` Xwayland display with an isolated settings file and instance
socket.

The run applied the built-in "My workspace with shelved files" filter, saved it
as "Workspace shelf view", killed and relaunched the app, cleared the restored
filter, and re-applied the saved filter from the Search submenu. The visible
list went from three rows to the single change 2 row in both directions, and
the persisted keys were:

```text
ui.filters.pending.Workspace%20shelf%20view=1;5;1;1;1:0:Current workspace
ui.filters.pending.last=Workspace shelf view
ui.view.pending.filter=1;5;1;1;1:0:Current workspace
```

`flags=5` is the shelved-only bit plus the default stream-contains bit; the
row is `Workspace is "Current workspace"`. Renaming the filter to "Workspace
shelf v2" replaced the key and the last-used marker, and deleting it through
the confirmation removed both the row and the key. An empty name leaves Save
disabled, and typing an existing name switches the action to Replace with the
note that saving replaces the filter.

The run exposed one real UI defect: the custom checkbox painter drew the
`U+2713` character from a font that does not provide it, so a checked
`shelved files only` box looked empty even while the list was filtered. The
mark is now drawn as two painter line segments, and
`saved_filter_tests::check_mark_segments_stay_inside_the_box_and_are_visible`
covers the geometry.

A malformed-settings pass injected an invalid encoded name, a non-state value,
an empty name and out-of-range field/operator indices. On relaunch the malformed
entries were dropped, the out-of-range row was clamped to the last Pending
field/operator, and the valid rows loaded without a panic. Deleting the clamped
row removed its key and left only the valid entry. `ui.filters.version=2`
read-only loading was not exercised.

| Artifact | Task | Observation |
|---|---|---|
| `278-gui-saved-filter-pending-unfiltered.png` | P0-11 | Pending with no filter: 3 matches and the default, change 2 and change 4 rows. |
| `279-gui-saved-filter-builtin-applied.png` | P0-11 | Built-in "My workspace with shelved files": summary names the workspace and shelved-only conditions, 1 match, only change 2, and the checked shelved box is visible after the fix. |
| `280-gui-saved-filter-save-dialog.png` | P0-11 | Save Filter with the name "Workspace shelf view" and Save enabled. |
| `281-gui-saved-filter-menu-after-relaunch.png` | P0-11 | After a kill/relaunch and Clear Filter: 3 matches and the saved "Workspace shelf view" entry under Pending Changelist Filters. |
| `282-gui-saved-filter-reapplied.png` | P0-11 | Applying the saved filter again returns 1 match and the same change 2 row. |
| `283-gui-saved-filter-manage.png` | P0-11 | Manage Filters lists the filter, its two conditions, Apply/Duplicate/Delete and the rename controls. |
| `284-gui-saved-filter-renamed.png` | P0-11 | Renamed to "Workspace shelf v2"; the list, last-applied line, settings key and message all use the new name. |
| `285-gui-saved-filter-duplicate-name.png` | P0-11 | Reusing an existing name shows the replace note and changes the action to Replace. |
| `286-gui-saved-filter-empty-name.png` | P0-11 | Empty name: Save is disabled and the hint remains visible. |
| `287-gui-saved-filter-invalid-settings.png` | P0-11 | Malformed settings: only the valid `Good` and clamped `Clamped` filters load; the invalid name, non-state value and empty-name entry are absent. |

## Revision Graph live check (2026-12-04)

A fresh disposable server held two workspaces and a multi-action history: three
revisions by `tester@graph-ws`, one by `bob@bob-ws`, branch revisions and a
delete revision. The debug GUI ran on a private nested `kwin_wayland` Wayland
output with an isolated settings file and instance socket; the built-in PPM
capture hook produced the frames, so the user's real display and settings file
were not touched.

Each filtered capture loaded the visible `ui.revgraph.*` keys at startup (the
same keys the filter bar persists). The invalid-input frame used the
`FORCECRAFT_GUI_REVGRAPH_FILTERS` acceptance hook to keep malformed date/change
text, which the settings loader normally rejects; the export frame used
`FORCECRAFT_GUI_REVGRAPH_EXPORT`, which calls the same export function as the
SVG button.

The run exposed one real defect: a failed `user-filelog` still painted "No
revisions match the current filters." on the canvas, contradicting the error
banner. The empty-canvas text now names the read failure instead, and
`revgraph_tests::empty_canvas_distinguishes_loading_errors_and_filters` covers
the three states. The filter predicate moved to `filter_revision_nodes` so the
date/change/client/lane/deleted composition is tested directly.

| Artifact | Task | Observation |
|---|---|---|
| `328-gui-revgraph-unfiltered.png` | P1-1 | `//depot/live.txt`, 4 of 4: #4 branch, #3 edit, #2 edit, #1 add with edges; #4 details show change 11, tester, graph-ws, lane integrated. |
| `329-gui-revgraph-date-range.png` | P1-1 | From 2020/01/01 To 2026/12/04: 4 of 4, the inclusive date range keeps every revision. |
| `330-gui-revgraph-no-history.png` | P1-1 | `//depot/ghost.txt`: the server error "no such file(s)." and the corrected "could not be read" canvas message; no fake filter result. |
| `331-gui-revgraph-filter-empty.png` | P1-1 | From 2026/12/05: 0 of 4, "No revisions match the current filters.", SVG export disabled. |
| `332-gui-revgraph-change-client-filter.png` | P1-1 | Change 10 plus Client bob-ws: 1 of 4, only #3 edit (change 10, bob@bob-ws). |
| `333-gui-revgraph-lane-filter.png` | P1-1 | Branch/lane "integrated" plus Integration only: 1 of 4, only the #4 branch node and its integrated lane details. |
| `334-gui-revgraph-deleted-filter.png` | P1-1 | `//depot/graph.txt` with Deleted unchecked: 5 of 6; delete revision #6 is absent (6 of 6 with the box checked). |
| `335-gui-revgraph-invalid-filter.png` | P1-1 | Raw From 2026/13/40 and Change abc: both inline validation messages, and the graph stays at 4 of 4 instead of hiding rows. |
| `336-revision-graph-main-export.svg` | P1-1 | Exported main lane: 3 of 4 revisions, nodes #1-#3, two edges, no #4; valid XML, 2,932 bytes. |
| `337-live-revgraph.txt` | P1-1 | Build hashes, seed, environment, filter/export steps, server `filelog` output, the defect and fix, tests and residual limits. |

## Not covered by this run

These require input automation or multi-step interaction and remain open for a
supervised acceptance run:

- filtering/zooming/exporting from the stream graph; the revision graph filters
  and export are covered by the 2026-12-04 check above, but true branch lanes
  still wait on a core reply that reports integration sources;
- stepping TLV revisions and changing color modes;
- activating a Find result, folder history, history filter and revision
  actions (Get Rev/Diff/Annotate);
- tree toggles (hidden/ignored/deleted/type) and expansion-survives-refresh;
- stream create/edit/populate/unload, spec create/edit/delete round-trips;
- bookmarks/Go To, custom tools and HTML, print/export dialogs (submit is
  covered by the 2026-12-04 submit check above; shelve/unshelve by the
  2026-12-04 shelve check; resolve by the earlier workflow smoke);
- dismissal persistence across restarts (connection loss, timed refresh and
  reconnect are covered by the 2026-12-04 refresh/activity/error check).

Most of these were covered by the later dated checks below; the individual
sections name the residual `[PENDING]` items. No row here claims a check that
was not run.

## Numbered evidence index

Every numbered file in this directory is named below so the set stays
discoverable from the index. Screens `01`-`55` are described in the observed
results above; the records from `56` onward are dated acceptance logs for the
core, storage, security, metadata-scale and release work. Numbers are
contiguous: add the next free number and never reuse or renumber a cited record
without updating its references.

| File | Claim |
|---|---|
| `56-cas-blobs.txt` | Content-addressed revision bodies; a 1 MiB binary round-tripped after restart. |
| `57-blob-gc.txt` | Blob garbage collection, grace period and checkpoint manifest. |
| `58-large-assets.txt` | 300 MiB binary submit, sync and print. |
| `59-concurrent-reads.txt` | Concurrent read acceptance. |
| `60-backup-bundle.txt` | Backup and restore bundle verification. |
| `61-chunked-transfers.txt` | Chunked 64 KiB transfer frames. |
| `62-bounded-memory.txt` | Bounded-memory large assets; 300 MiB at low server RSS. |
| `63-concurrent-large.txt` | Concurrent large transfers. |
| `64-4.5gib-asset.txt` | 4.5 GiB submit, restart, sync and print. |
| `65-archive-hardlink.txt` | Archive mirror hardlinks immutable blobs. |
| `66-prespool-commit.txt` | Spool commit before the state write lock. |
| `67-sqlite-migration.txt` | SQLite schema and offline migration phase. |
| `68-sqlite-cutover.txt` | SQLite metadata cutover. |
| `69-sqlite-changes-opened.txt` | `changes` and `opened` normalization. |
| `70-sqlite-have.txt` | `have` and `have_rev` normalization. |
| `71-sqlite-concurrency.txt` | SQLite WAL concurrency. |
| `72-sqlite-specs.txt` | Generic specs and admin normalization. |
| `73-metadata-verify.txt` | Shadow verification of metadata sections. |
| `74-quotas.txt` | Server quota enforcement. |
| `75-resume-uploads.txt` | Resumable and chunked uploads. |
| `76-fstat-parity.txt` | Reference parity after the storage, quota and resume work. |
| `77-load-harness.txt` | Load harness and stability pass. |
| `78-session-storm.txt` | 1,000-connection session storm. |
| `79-typemap-history.txt` | Typemap audit history. |
| `80-durable-submit.txt` | Durable submit and shelve before success is reported. |
| `81-replica-mode.txt` | Read-only replica mode. |
| `82-single-instance-and-drop.txt` | Single-instance focus and local file drop. |
| `83-remote-workspace-io.txt` | Remote workspace I/O hardening. |
| `84-default-authz.txt` | Default authorization fix. |
| `85-security-hardening.txt` | Security hardening pass. |
| `86-security-followup.txt` | Security follow-up. |
| `87-final-acceptance.txt` | Final acceptance pass. |
| `88-review2-fixes.txt` | Second-review fixes. |
| `89-final-gaps.txt` | Final gap closure. |
| `90-final-review-fixes.txt` | Final-review fixes. |
| `91-strict-release-save.txt` | Strict save-before-release. |
| `92-remote-resolve.txt` | Remote accept-source resolve. |
| `93-mtls-audit.txt` | Mutual TLS and audit log. |
| `94-metadata-scale.txt` | 1M-file metadata scale. |
| `95-current-large-asset.txt` | 4.5 GiB transfer on the current code. |
| `96-sync-open-protection.txt` | Targeted sync and open-file protection. |
| `97-per-ip-and-proxy-streaming.txt` | Per-IP caps and streaming proxy misses. |
| `98-audit-rotation-cert-reload.txt` | Audit rotation and certificate-map reload. |
| `99-open-file-sync-parity.txt` | Open-file sync parity. |
| `100-1m-compact-listing.txt` | Compact 1M full-listing rows and memory. |
| `101-large-cache-and-submit-retry.txt` | Large proxy objects, submit retry and configurable ceilings. |
| `102-1m-realistic-metadata.txt` | 1M-file metadata re-test with realistic bodies. |
| `103-proxy-submit-streaming.txt` | Proxy submit cache streaming. |
| `104-replication-hmac.txt` | Replication HMAC and replay guard. |
| `105-diff3-engine.txt` | diff3 merge engine. |
| `106-resolve-merge-integration.txt` | Resolve merge integration. |
| `107-gui-resolve-results.txt` | GUI resolve result handling. |
| `108-audit-outcome.txt` | Audit outcome field. |
| `109-audit-shipping.txt` | Bounded audit shipping. |
| `110-per-revision-resolve-preview.txt` | Per-revision resolve preview. |
| `111-group-commit.txt` | Group-commit persistence. |
| `112-blob-transfer-module.txt` | Blob-transfer module. |
| `113-replica-pull-content.txt` | Replica pull content hydration. |
| `114-replica-push-content.txt` | Replica push content hydration. |
| `115-activity-cancel.txt` | Cancelling a running GUI command. |
| `116-m0-metrics.txt` | M0 metadata instrumentation. |
| `117-m1-lazy-revisions.txt` | M1 interim lazy clean revisions. |
| `118-integrity-followups.txt` | Integrity follow-ups. |
| `119-m3-reads.txt` | Store-backed metadata reads. |
| `120-m4-reads.txt` | Store-backed read commands. |
| `121-m5-listings.txt` | Compact listings and early `-m`. |
| `122-m6-writes.txt` | Write paths with lazy revision histories. |
| `123-m7-cache.txt` | Whole-map reduction and bounded cache. |
| `124-m7-1m.txt` | M8 large-metadata acceptance summary at 1M. |
| `125-verify-backup.txt` | Backup bundle verification. |
| `126-release-string-scan.txt` | Release string scan smoke. |
| `127-restore-drill.txt` | Restore drill from a verified backup. |
| `128-m8-acceptance.txt` | M8 large-metadata acceptance harness smoke. |
| `129-evidence-index-check.txt` | Read-only evidence-index gate; before/after output for issue #130. |
| `130-crl-revocation.txt` | Local CRL revocation checks for client certificates and proxy/broker upstream TLS; OCSP remains unimplemented. |
| `131-download-resume.txt` | fcc-only download resume capability, offset request and whole-file verification. |
| `132-client-ca-chain.txt` | Explicit client CA-chain validation mode; local CA/leaf accept and wrong-CA/hostname rejection, with pinning unchanged. |
| `133-mixed-300-load.txt` | Mixed read/add 300-session storm after M1-M7; zero errors, default and store+lazy p50/p99 and peak RSS. |
| `134-m8-10m.txt` | M8 10M store+lazy acceptance: 7.7 MiB startup RSS, full 10,000,001-line listing, restart and restore. |
| `135-64-client-load.txt` | 64-client full profile after M1-M7; default and store+lazy, reference and clean-room clients, medians of three runs. |
| `136-remote-safe-resolve.txt` | Remote safe resolve callback: base-revision proof, source streaming, fail-closed legacy and changed-workspace paths. |
| `137-upgrade-drill.txt` | Disposable installer upgrade and rollback drill: checkpoint/backup verify, staged binary+environment replacement, post-upgrade serve and submit, rollback to the saved binary/environment/root. |
| `138-gui-submit-dialog.png` | Live GUI submit dialog for change 2. |
| `139-gui-submit-result.png` | Submitted view after the GUI submit of change 2. |
| `140-gui-shelve-dialog.png` | Live GUI shelve dialog for change 3. |
| `141-gui-shelve-result.png` | Pending view and log after the GUI shelve. |
| `142-gui-unshelve-dialog.png` | Live GUI unshelve dialog for shelf 3. |
| `143-gui-unshelve-result.png` | Pending view and log after unshelving shelf 3. |
| `144-gui-resolve-dialog.png` | Live GUI resolve preview for the src/tgt branch conflict. |
| `145-gui-resolve-result.png` | Resolve result after accepting the source side. |
| `146-gui-submit-shelve-resolve.txt` | Environment, checks and residual notes for the live workflow smoke. |
| `147-print-resume.txt` | fcc-only file-backed print resume: capability negotiation, exact size/digest, stale-offset restart and non-resume terminal path. |
| `148-restore-drill-gate.txt` | Opt-in round-gate wrapper for the restore drill: bounded run, explicit skip, dry run and smoke test. |
| `149-audit-chain.txt` | Optional tamper-evident audit hash chain, genesis/rotation rules, verifier and disabled-mode schema. |
| `150-replica-idempotency.txt` | Replica snapshot replay, replacement, row deletion and idempotent blob hydration. |
| `151-pending-details-edit.png` | Details Edit opens the pending changelist editor for change 2. |
| `152-pending-context-menu.png` | Pending changelist context menu with "Edit Pending Changelist '2'". |
| `153-pending-context-edit-result.png` | Context Edit opens the same changelist editor. |
| `154-pending-edit-routing.txt` | Environment, server state and no-submit checks for the Pending Edit routing run. |
| `155-gui-settings-before-save.png` | Seeded settings loaded into the live GUI before the unrelated save. |
| `156-gui-settings-after-restart.png` | SIGKILL/relaunch restored the saved window size, tab set, History tab and splitters. |
| `157-gui-settings-pending-filter.png` | Pending view restored the saved filter rows and column order. |
| `158-gui-settings-persistence.txt` | Settings persistence run: seed, two save paths, kill/relaunch and residual notes. |
| `159-gui-delete-stream-dialog.png` | Stream Spec delete confirmation for `//streams/dev`. |
| `160-gui-delete-stream-result.png` | Streams view and log after the stream spec delete. |
| `161-gui-delete-local-tracked-before-fix.png` | Baseline defect frame: tracked file receives the local delete confirmation. |
| `162-gui-delete-local-tracked-refused.png` | Tracked file refuses Delete Local File after the fix. |
| `163-gui-delete-local-confirm.png` | Untracked file local delete confirmation. |
| `164-gui-delete-local-result.png` | Untracked file removed while the tracked file remains. |
| `165-gui-delete-routing.txt` | Environment, server state, checks and residual notes for the delete routing run. |
| `166-gui-layout-before-kill.png` | Pending view before SIGKILL: 1416x842 window, User is "accept" filter, Description descending sort, hidden Files column and a widened Change column. |
| `167-gui-layout-after-relaunch.png` | Same window size, tab, filter, column order/width/visibility and sort after SIGKILL and relaunch. |
| `168-gui-layout-columns-after-relaunch.png` | Columns chooser after relaunch showing the persisted order Change, Description, User with Files unchecked. |
| `169-gui-layout-persistence.txt` | Environment, seed, GUI-set state, saved keys, kill/relaunch observations and residual notes for the layout persistence run. |
| `170-workspace-editor-existing.png` | Existing workspace loaded with custom mappings, options, alt root and line ending. |
| `171-workspace-save-roundtrip.txt` | Environment, hashes and field-by-field comparison for the unchanged workspace save. |
| `172-new-workspace-existing-name.png` | New Workspace rejects an existing name with inline validation. |
| `173-workspace-save-result.png` | Editor closes after the save and the Log reports the workspace save. |
| `174-gui-filter-streams-initial.png` | Streams with no filter: 4 matches and four rows. |
| `175-gui-filter-streams-applied.png` | Streams filtered to Type is "development": 2 matches and two rows. |
| `176-gui-filter-field-ignored.png` | Streams unsupported Depot field labelled ignored; all four rows remain. |
| `177-gui-filter-pending-bug.png` | Pending "Files is 1" before the fix: 2 matches but three rows. |
| `178-gui-filter-pending-fixed.png` | Pending "Files is 1" after the fix: 2 matches and two rows. |
| `179-gui-filter-disabled-files.png` | Files view with the filter commands visibly disabled. |
| `180-gui-filter-builder.txt` | Filter facade run: environment, seed, method, defects, checks and residual. |
| `181-submit-dialog-two-files.png` | Submit window for change 2 with both files included and the description. |
| `182-submit-file-excluded.png` | Per-file exclusion: "Files (1 of 2 included)" after clearing one checkbox. |
| `183-submit-validation-empty-description.png` | Empty-description blocker and disabled Submit button. |
| `184-submit-failed-retained.png` | Server-rejected job sync with the working copy retained. |
| `185-submit-progress.png` | Spinner and "Submitting…" stage while both files are locked and sent. |
| `186-submit-result.png` | "Change 2 was submitted." and the pending list reduced to the default changelist. |
| `187-submit-live.txt` | Environment, seed, steps, server before/after, checks and residual notes for the submit run. |
| `188-pending-create-before-fix.png` | Baseline defect: the New pending-changelist form cannot save. |
| `189-pending-create-form.png` | New pending-changelist form after the fix with Save enabled. |
| `190-pending-created.png` | Change 2 created with the entered description. |
| `191-pending-move-before-fix.png` | Baseline defect: the move form targets change 2 with an empty description. |
| `192-pending-move-dialog.png` | Move form with the existing target description loaded. |
| `193-pending-moved.png` | Three default-changelist files moved into change 2. |
| `194-pending-removed.png` | `readme.md` removed from change 2 back to the default changelist. |
| `195-pending-job-added.png` | JOB-001 attached to change 2 in the editor. |
| `196-pending-submit-dialog.png` | Submit Changelist: 2 with two files and the attached job. |
| `197-pending-submitted.png` | Change 2 submitted; the two files are at `#2` and only the default remains pending. |
| `198-pending-submitted-view.png` | Submitted Changelists lists change 2. |
| `199-pending-changelist-live.txt` | Environment, hashes, defects and server verification for the pending-changelist run. |
| `200-gui-diff-open.png` | Combined head-vs-workspace diff for the modified demo.txt: +3/-3 and three chunks. |
| `201-gui-diff-side-by-side.png` | Side-by-side mode with the same pair, counts and chunk list. |
| `202-gui-diff-whitespace-ignored.png` | Ignore Whitespace drops the trailing-space-only change: +2/-2 and two chunks. |
| `203-gui-diff-chunk-next.png` | Next selects "Difference 2 of 2" and scrolls to the second change. |
| `204-gui-diff-closed.png` | Close returns to Files with the GUI still running and no external viewer. |
| `205-gui-diff-no-differences-before-fix.png` | Baseline no-change defect: misleading "did not contain any hunks" note. |
| `206-gui-diff-no-differences.png` | Fixed no-change result: "No differences." and disabled navigation. |
| `207-gui-diff-long-open.png` | Long-file diff with two chunks about 100 lines apart. |
| `208-gui-diff-long-chunk-next.png` | Next scrolls the long diff to "Difference 2 of 2". |
| `209-gui-diff-live.txt` | Diff viewer run: environment, hashes, seed, method, defect and residual. |
| `210-shelve-dialog.png` | Shelve dialog for change 2 with the file included and revert enabled. |
| `211-shelve-result.png` | Shelf row created after the shelve and revert; no false error toast. |
| `212-unshelve-dialog.png` | Unshelve dialog for shelf 2 into the default changelist. |
| `213-unshelve-result.png` | Unshelved file open in the default changelist after the mapped-path fix. |
| `214-delete-shelf-confirm.png` | Delete Shelved Files confirmation for change 2. |
| `215-delete-shelf-result.png` | Shelf removed and the unshelved local content retained. |
| `216-shelve-failed.png` | Unreadable working copy: the shelf dialog keeps the file and shows the error. |
| `217-shelve-failed-retained.png` | Pending row and content retained after the rejected shelf; no shelf published. |
| `218-live-shelve-unshelve.txt` | Environment, seed, steps, two fixes, server checks and residual notes for the shelve run. |
| `219-gui-resolve-dialog-source-target-merged.png` | Interactive Resolve page for `tgt_b.txt`: unresolved record, Source vs Target diff, editable merged pane, Accept Source/Target/Merged. |
| `220-gui-resolve-accept-target-confirm.png` | Accept Target confirmation for `tgt_a.txt`, naming the workspace path. |
| `221-gui-resolve-target-result.png` | `tgt_a.txt` resolved (Target); the log shows `user-resolve -ay` and the resolved list shows one file. |
| `222-gui-resolve-accept-source-confirm.png` | Accept Source confirmation for `tgt_b.txt`. |
| `223-gui-resolve-source-result.png` | `tgt_b.txt` resolved (Source); the log shows the source print, `user-resolve -at`, and the source content in the merged pane. |
| `224-gui-resolve-merged-edited.png` | Merged pane edited in-app with both sides for `tgt_c.txt`. |
| `225-gui-resolve-accept-merged-confirm.png` | Accept Merged confirmation for the edited `tgt_c.txt` buffer. |
| `226-gui-resolve-merged-result.png` | `tgt_c.txt` resolved (Merged) after the fix; the log shows `user-resolve -af` and the server reports "- edit from //depot/src_c.txt". |
| `227-gui-resolve-am-before-fix.png` | Pre-fix defect frame: `user-resolve -am` returned "automatic merge needs local workspace access"; the record stayed unresolved. |
| `228-gui-resolve-live.txt` | Environment, seed, three accept paths, the `-am` defect and fix, server content checks and residual notes. |
| `229-gui-rename-dialog.png` | Rename/Move for the unopened `hello.txt` with the same-path validation and disabled Apply. |
| `230-gui-rename-destination-exists.png` | Rename to an existing `util.rs`: destination-exists message and overwrite checkbox. |
| `231-gui-rename-ready.png` | Rename ready: `//depot/src/greeting.txt` and its workspace path preview. |
| `232-gui-rename-pending.png` | After Apply: greeting.txt [move/add], hello.txt [move/delete], and a clean Files refresh. |
| `233-gui-pathmove-ready.png` | Path move of the open readme.md to `//depot/notes` with the destination preview. |
| `234-gui-pathmove-pending.png` | After the path move: docs/readme.md [move/delete] and notes/readme.md [move/add]. |
| `235-gui-rename-moved-change2.png` | Move All Files to change 2; both move/delete actions survive the changelist move. |
| `236-gui-rename-submit-dialog.png` | Submit Changelist: 2 with five included files and the move warnings. |
| `237-gui-rename-submitted.png` | Change 2 submitted; source workspace files removed by the GUI. |
| `238-gui-filetype-dialog.png` | Change Filetype for config.txt with the unchanged-type validation and disabled Apply. |
| `239-gui-filetype-ready.png` | Executable (+x) selected: New filetype text+x and Apply enabled. |
| `240-gui-filetype-pending.png` | Pending row shows `edit default change (text+x)` after the reopen. |
| `241-gui-filetype-submit-dialog.png` | Submit Changelist: 4 for the filetype change. |
| `242-gui-filetype-submitted.png` | After submit: config.txt #2 is visible as `<text+x>`. |
| `243-gui-properties-before-fix.png` | Baseline defect: the properties grid collapses labels and values to one character per line. |
| `244-gui-properties-after-fix.png` | Fixed properties layout with full-width values and per-row Copy buttons. |
| `245-gui-properties-untracked.png` | Untracked scratch.txt properties: local-only note, path, size and modified time. |
| `246-gui-filetype-disabled-unopened.png` | Actions menu with Change Filetype disabled for a closed file. |
| `247-gui-final-files.png` | Final `//depot/...` listing: both rename sides, the moved readme and config.txt #2 `<text+x>`. |
| `248-live-rename-filetype-properties.txt` | Environment, seed, steps, both fixes, server checks, validation cases and residual notes for the P0-8 run. |
| `219-gui-resolve-dialog-source-target-merged.png` | Interactive Resolve page for `tgt_b.txt`: unresolved record, Source vs Target diff, editable merged pane, Accept Source/Target/Merged. |
| `220-gui-resolve-accept-target-confirm.png` | Accept Target confirmation for `tgt_a.txt`, naming the workspace path. |
| `221-gui-resolve-target-result.png` | `tgt_a.txt` resolved (Target); the log shows `user-resolve -ay` and the resolved list shows one file. |
| `222-gui-resolve-accept-source-confirm.png` | Accept Source confirmation for `tgt_b.txt`. |
| `223-gui-resolve-source-result.png` | `tgt_b.txt` resolved (Source); the log shows the source print, `user-resolve -at`, and the source content in the merged pane. |
| `224-gui-resolve-merged-edited.png` | Merged pane edited in-app with both sides for `tgt_c.txt`. |
| `225-gui-resolve-accept-merged-confirm.png` | Accept Merged confirmation for the edited `tgt_c.txt` buffer. |
| `226-gui-resolve-merged-result.png` | `tgt_c.txt` resolved (Merged) after the fix; the log shows `user-resolve -af` and the server reports "- edit from //depot/src_c.txt". |
| `227-gui-resolve-am-before-fix.png` | Pre-fix defect frame: `user-resolve -am` returned "automatic merge needs local workspace access"; the record stayed unresolved. |
| `228-gui-resolve-live.txt` | Environment, seed, three accept paths, the `-am` defect and fix, server content checks and residual notes. |
| `249-gui-files-before-refresh.png` | Initial Files view with three live rows, "Connected" and "Refreshed just now". |
| `250-gui-files-after-auto-refresh.png` | Timed refresh adds later.txt and hello.txt #3 without F5. |
| `251-gui-activity-popup.png` | Activity popup with 12 completed commands, durations, item counts and refresh age. |
| `252-gui-before-server-stop.png` | Connected frame immediately before the server is stopped. |
| `253-gui-server-stopped.png` | Link lost: stale rows, "Refreshed 25.2s ago", error badge and reconnect banner. |
| `254-gui-error-window.png` | One-entry Errors window with command, message and disabled Previous/Next. |
| `255-gui-second-error-pending.png` | Pending view after the timer records a second failing command. |
| `256-gui-error-window-three.png` | Errors window with three distinct failing commands, "3 of 3". |
| `257-gui-error-previous.png` | Previous moves to "2 of 3" and enables Next. |
| `258-gui-error-first.png` | Previous reaches the oldest entry; Next enabled, Previous disabled. |
| `259-gui-reconnect-menu.png` | Connection menu with Reconnect available while the link is down. |
| `260-gui-reconnected.png` | Manual reconnect returns "Connected" and "Refreshed 2.3s ago". |
| `261-gui-activity-after-reconnect.png` | Empty-open reply after reconnect is completed, not failed. |
| `262-gui-cancel-running.png` | Running command with elapsed time and enabled Cancel. |
| `263-gui-cancelling.png` | Cancellation requested and the command marked cancelled. |
| `264-gui-cancelled.png` | Final cancelled state with duration and no running command. |
| `265-gui-preferences-stale-cancel-text.png` | Defect frame: Performance page claims Cancel stays disabled. |
| `266-gui-preferences-cancel-text-fixed.png` | Corrected cancellation copy after the fix. |
| `267-live-refresh-activity-errors.txt` | Environment, seed, steps, defect/fix, checks and residual limits for the P0-10 run. |
| `268-gui-selection-shift-range.png` | Click file01 then Shift-click file10: 10 contiguous rows selected, 15/15 files, scope unchanged. |
| `269-gui-selection-ctrl-toggle.png` | Ctrl-click adds file12 and removes file04 from the range, leaving 10 rows selected. |
| `270-gui-selection-ctrl-a.png` | Ctrl-A selects all 15 visible rows with the focused selection colour. |
| `271-gui-selection-keyboard-nav.png` | End/PageUp/PageDown/Home/arrows move the lead and leave notes.md selected. |
| `272-gui-selection-shift-arrows.png` | Home plus nine Shift-ArrowDown presses extend the range to file01..file10. |
| `273-gui-selection-refresh.png` | Refresh keeps all 15 rows and the same 10-row selection. |
| `274-gui-selection-copy.png` | Edit > Copy with 10 rows selected; the clipboard holds exactly those 10 depot paths. |
| `275-gui-selection-mark-delete.png` | Delete acts on the 10-row selection; Pending and the Log list only file01..file10. |
| `276-gui-selection-revert.png` | GUI Revert of the bulk delete returns Pending to Files 0 and clears the opens. |
| `277-live-selection-keyboard.txt` | Environment, seed, steps, two defects with fixes/tests, server checks and residuals for the P0-9 run. |
| `278-gui-saved-filter-pending-unfiltered.png` | P0-11 | Pending, no filter: 3 matches and default/change 2/change 4 rows. |
| `279-gui-saved-filter-builtin-applied.png` | P0-11 | Built-in my-workspace-plus-shelved filter: 1 match, only change 2, checked box visible. |
| `280-gui-saved-filter-save-dialog.png` | P0-11 | Save Filter dialog with the name entered and Save enabled. |
| `281-gui-saved-filter-menu-after-relaunch.png` | P0-11 | After relaunch and Clear Filter: saved filter is still listed under Pending Changelist Filters. |
| `282-gui-saved-filter-reapplied.png` | P0-11 | Saved filter re-applied: 1 match and the same change 2 row. |
| `283-gui-saved-filter-manage.png` | P0-11 | Manage Filters: conditions, Apply/Duplicate/Delete and rename controls. |
| `284-gui-saved-filter-renamed.png` | P0-11 | Rename to "Workspace shelf v2" updates the row, last-applied line and settings key. |
| `285-gui-saved-filter-duplicate-name.png` | P0-11 | Existing name shows the replace note and a Replace action. |
| `286-gui-saved-filter-empty-name.png` | P0-11 | Empty name leaves Save disabled. |
| `287-gui-saved-filter-invalid-settings.png` | P0-11 | Malformed settings are dropped or clamped; only valid filters load. |
| `288-gui-workspace-new-fields.png` | New Workspace with mapws details: root, alt root, description and custom option/line-ending fields. |
| `289-gui-workspace-test-mapping.png` | Non-default view rows and Test Mapping for `//depot/src/hello.txt` -> `//mapws/proj/src/hello.txt` with its local path. |
| `290-gui-workspace-validate.png` | Validate reports "Validation passed. Nothing was sent to the server." and Create stays enabled. |
| `291-gui-workspace-created.png` | After Create: the workspace list includes mapws and the Log reports "Workspace 'mapws' saved." |
| `292-gui-workspace-reloaded.png` | Reopened mapws editor: saved Root, AltRoots, Options, SubmitOptions and LineEnd are loaded in the structured form. |
| `293-gui-workspace-spec.txt` | Server read-back of mapws with the include/exclude view, alt root, options and description. |
| `294-gui-workspace-sync.png` | Selected mapws row and Get Latest; the Log shows the recursive sync into `/tmp/opencode/fc-259/ws/proj/...`. |
| `295-gui-workspace-synced-files.txt` | Files, sizes and SHA-256 values created through the mapping, plus the exclude residual. |
| `296-gui-workspace-stream-editor.png` | streamws editor with Stream `//streams/main`, Root and option fields loaded from the server. |
| `297-gui-workspace-live.txt` | Environment, build hashes, seed, steps, the Get Latest routing fix and residual notes for the P0-7 run. |
| `298-tab-strip-labels.png` | Agreed tab labels and the custom Pending filter/column/sort fixture. |
| `299-pending-closed-neighbor.png` | Closing the active Pending tab selects the left neighbour and writes the reduced tab set. |
| `300-add-view-menu.png` | The "+" menu lists only unopened views. |
| `301-pending-reopened-state.png` | Pending reopened from "+" with filters, columns and sort unchanged. |
| `302-restart-active-tab.png` | The open set and active History tab return after a relaunch. |
| `303-restart-pending-state.png` | Pending state is unchanged after the restart. |
| `304-close-last-tab-fallback.png` | Closing every view leaves the defined Files in Folder fallback. |
| `305-all-open-before-fix.png` | Pre-fix overflow: all-open tabs are unreachable past the view-mode control. |
| `306-all-open-scrolled.png` | Post-fix clipped/scrolled all-open strip with HTML active; "+" stays fixed. |
| `307-tab-lifecycle-live.txt` | Environment, seed, steps, settings snapshots, overflow fix and residual notes. |
| `328-gui-revgraph-unfiltered.png` | P1-1 | Live graph for live.txt: 4 nodes and edges, #4 branch selected with change/user/client/lane details. |
| `329-gui-revgraph-date-range.png` | P1-1 | Inclusive From/To date range keeps all four revisions. |
| `330-gui-revgraph-no-history.png` | P1-1 | Missing path shows the server error and the corrected read-failure message. |
| `331-gui-revgraph-filter-empty.png` | P1-1 | Future-only date range hides every revision and disables export. |
| `332-gui-revgraph-change-client-filter.png` | P1-1 | Change 10 plus client bob-ws leaves only revision #3. |
| `333-gui-revgraph-lane-filter.png` | P1-1 | Derived integrated lane plus Integration only leaves the branch node. |
| `334-gui-revgraph-deleted-filter.png` | P1-1 | Deleted unchecked hides the delete revision (5 of 6). |
| `335-gui-revgraph-invalid-filter.png` | P1-1 | Malformed date and change show inline errors without hiding the graph. |
| `336-revision-graph-main-export.svg` | P1-1 | Exported main lane: three nodes, two edges, no branch node; valid XML. |
| `337-live-revgraph.txt` | P1-1 | Environment, seed, filter/export checks, defect/fix, tests and residual limits. |

## Command dispatch live check (2026-12-04)

A disposable loopback server held three depot files and a label. The live
debug GUI invoked representative commands from the toolbar, a menu and a
context menu; each visible command text was compared with the server audit
record and the returned listing. A server refusal and an invalid name stayed
visible failures instead of closing as success.

| Artifact | Task | Observation |
|---|---|---|
| `308-toolbar-refresh-dispatch.png` | P0-13 | Toolbar Refresh; the Files table stays at 3/3 and the Log lists the same three depot paths returned by the server. |
| `309-activity-command-log.png` | P0-13 | Activity names `fcc user-files //...` with 3 items, plus user-have and user-opened for the same refresh. |
| `310-actions-checkout-dispatch.png` | P0-13 | Actions > Check Out on util.rs; Activity and Log report `fcc user-edit //depot/src/util.rs`, and the file opens in the default changelist. |
| `311-context-menu-commands.png` | P0-13 | File-row context menu with enabled commands and grayed entries (Mark for Add, Delete Local File, Change Filetype, Shelve), no silent placeholders. |
| `312-context-mark-delete-dispatch.png` | P0-13 | Context Mark for Delete on util.rs; the Log reports the delete and the Pending view shows one open file. |
| `313-context-disabled-mark-add.png` | P0-13 | Clicking the grayed Mark for Add on a tracked file does nothing; no command reaches the server. |
| `314-context-revert-refused.png` | P0-13 | Context Revert Files on a modified unopened file is refused by the server; the red banner and Log show `file(s) not opened on this client.` |
| `315-open-label-invalid-name.png` | P0-13 | Empty Open Label Spec name: inline `Enter a name.` and no command sent. |
| `316-open-label-unknown-name.png` | P0-13 | Unknown label name opens a new-spec template with empty fields, not a fabricated existing label. |
| `317-live-command-dispatch.txt` | P0-13 | Environment, build hashes, seed, step log, audit excerpt, server state and residual notes. |

## Primary-view columns live check (2026-12-04)

A third live run used a disposable server and workspace to verify the six
primary views' columns against `fcc` output, including column order, width,
visibility, sort and a kill/relaunch cycle.

| Artifact | Task | Observation |
|---|---|---|
| `318-gui-pending-sort-before-fix.png` | P0-14 | Pre-fix Pending Change descending: the marker flips but the rows stay default then 12. |
| `319-gui-files-revision-sort-before-fix.png` | P0-14 | Pre-fix Files Revision ascending: #1, #1, #11, #2, the text order. |
| `320-gui-files-columns-sorted.png` | P0-14 | Files with Revision ascending #1, #1, #2, #11 and live date/size/type/status values. |
| `321-gui-pending-columns-sorted.png` | P0-14 | Pending after relaunch with the persisted User/Change/Description order, hidden Files, 171 px User width and Change descending. |
| `322-gui-submitted-columns-sorted.png` | P0-14 | Submitted change order and live date/user/description/client cells. |
| `323-gui-history-columns-sorted.png` | P0-14 | File history revision order and live changelist/date/user/filetype/action cells. |
| `324-gui-streams-columns-sorted.png` | P0-14 | Streams type order with live stream/root/parent/type/description cells. |
| `325-gui-workspaces-columns-sorted.png` | P0-14 | Workspaces order with live owner/date/host/root cells; missing hosts are empty. |
| `326-gui-columns-reset.png` | P0-14 | Pending column chooser after Reset to defaults: all columns checked in schema order. |
| `327-primary-view-columns-live.txt` | P0-14 | Build, seed, server values, defects/fixes, persistence, empty/unknown-column checks and residual gaps. |

## Time-lapse view live check (2026-12-04)

A disposable loopback server and private virtual display held five revisions of
`//depot/alpha.txt` from two users, a single-revision file and the refusal
cases. The GUI was launched at fixed revision bounds for the state frames and
driven with XTest for the Previous/Next and slider steps. Numbers 308-337 are
the earlier command-dispatch, primary-view and revision-graph checks.

| Artifact | Task | Observation |
|---|---|---|
| `338-tlv-head-rev5.png` | P1-2 | Head #5: bounds #1-#5, 5 loaded, line attribution 1/3/5 matching server annotate, line numbers, whitespace and LF markers, Age legend and revision #5 details (change 5, alice). |
| `339-tlv-rev4.png` | P1-2 | Revision #4: bounds #1-#4, 4 loaded, attribution 1/3/1 and change 4 by tester. |
| `340-tlv-rev3.png` | P1-2 | Revision #3: bounds #1-#3, attribution 1/3/1/2 and change 3 by tester. |
| `341-tlv-rev1.png` | P1-2 | Revision #1: bounds #1-#1, every line #1, change 1 add by tester. |
| `342-tlv-step-previous.png` | P1-2 | Previous clicked at head: the view moved to #4 with the expected attribution and metadata. |
| `343-tlv-slider-scrub.png` | P1-2 | Slider scrubbed to #1 with whitespace markers off; frame 338 shows them on. |
| `344-tlv-bounds-lower.png` | P1-2 | Bounds #3-#5: three revisions loaded, all lines attributed to #3 and the attribution-start note shown. |
| `345-tlv-single-revision.png` | P1-2 | One-revision file: bounds #1-#1, Previous and Next disabled, one revision loaded. |
| `346-tlv-out-of-range.png` | P1-2 | Persisted bounds 9000-9500 fall back to #1-#5 and load all five revisions. |
| `347-tlv-live-check.txt` | P1-2 | Environment, seed, server annotate/filelog checks, all observations, the message fix and residual notes. |
| `tlv-user-mode.png` | P1-2 | User colour mode legend lists tester and alice; the gamma line uses alice's colour. |
| `tlv-lifetime-mode.png` | P1-2 | Lifetime colour mode legend and per-line colours. |
| `tlv-line-details.png` | P1-2 | Selected-line details: line 1, revision #1, change 1, tester, date, add, age and lifetime. |
| `tlv-no-history-fixed.png` | P1-2 | Missing path: server error plus "Revision #1 is unavailable; see the error above." after the fix. |
| `tlv-nul-refusal.png` | P1-2 | NUL-byte text refusal with the corrected error sentence. |
| `tlv-large-limit.png` | P1-2 | 11.7 MB revision refused at the 8 MiB cap with the corrected error sentence. |

## Preview pane live check (2026-12-04)

A disposable loopback server held a text file, a Markdown file, a 96x64 PNG, a
binary blob, an archive-named payload and two oversized text files. The live
debug GUI opened the Preview tab from a selection, exercised the empty and
over-cap states, and populated the pending Diff Summary. The run also exposed
one date-formatting defect in the file metadata, fixed with two targeted tests.

| Artifact | Task | Observation |
|---|---|---|
| `348-gui-preview-text.png` | P1-3 | Workspace text with a line-number gutter, preserved tabs and the `hello.txt workspace` source label. |
| `349-gui-preview-image.png` | P1-3 | 96x64 PNG rendered in Fit mode with 1:1/zoom controls and the image dimensions. |
| `350-gui-preview-markdown.png` | P1-3 | Markdown headings, emphasis, inline code, list, link label and fenced code render in the safe local renderer. |
| `351-gui-preview-binary.png` | P1-3 | NUL-containing binary shows the explicit `Binary file: no text preview is available` message. |
| `352-gui-preview-no-selection.png` | P1-3 | No selection: `Select a single file to preview.` with no stale content. |
| `353-gui-preview-over-cap-default.png` | P1-3 | 9.1 MiB text refused by the default 8 MiB cap with the size and limit in the reason. |
| `354-gui-preview-over-cap-env-1mib.png` | P1-3 | `FORCECRAFT_GUI_PREVIEW_MAX_MB=1` refuses a 1.5 MiB file at the 1.0 MiB limit. |
| `355-gui-preview-over-cap-invalid-env.png` | P1-3 | `FORCECRAFT_GUI_PREVIEW_MAX_MB=0` falls back to the 8 MiB default instead of disabling the cap. |
| `356-gui-preview-diff-summary.png` | P1-3 | Pending Diff Summary for `hello.txt` shows `+3 -1 (workspace vs head)` and the whitespace/context controls. |
| `357-gui-preview-live.txt` | P1-3 | Environment, seed, per-frame observations, the UTC date fix and residual notes. |

## Groups, remotes, repos and Git refs live check (2026-12-04)

A disposable loopback server held two groups with nested membership and one
repository with a non-default branch after the edit. The live debug GUI showed
the empty Groups table, then listed the live groups and repo, created and
updated a group, edited the repo branch, and deleted the temporary group and
repo through their confirmation dialogs. Remote Mappings and Git References
rendered their explicit unsupported states because this client core exposes no
listing command for either. Empty and whitespace-containing group names were
rejected inline without a server write.

| Artifact | Task | Observation |
|---|---|---|
| `358-gui-groups-empty.png` | P1-4 | Groups with no server group: empty table, `no matches`, and no fake row. |
| `359-gui-groups-live.png` | P1-4 | Groups lists checkers (accept / tester / sub-checkers) and sub-checkers (accept / tester2) from the live group specs. |
| `360-gui-group-created.png` | P1-4 | New Group `gui-created` saved from the editor; the Log reports the create and the refreshed row is listed. |
| `361-gui-group-updated.png` | P1-4 | Edit Group `checkers`; the description is saved as "Code review group updated live" and the membership columns are unchanged. |
| `362-gui-group-deleted.png` | P1-4 | Delete Group `gui-created` after the explicit confirmation; the row is gone and the server lists only checkers and sub-checkers. |
| `363-gui-group-empty-name.png` | P1-4 | Empty Group name: `Group is required.` inline and in the footer; no write. |
| `364-gui-group-invalid-name.png` | P1-4 | Name `bad group`: `Group name cannot contain whitespace.` inline and in the footer; no write. |
| `365-gui-repos-live.png` | P1-4 | Repos lists `//depot/repo/alpha` with owner, created date, Options lfs and Default Branch main from the live spec fetch. |
| `366-gui-repo-edited.png` | P1-4 | Repo `//depot/repo/alpha` saved with Default Branch develop; the refreshed row and the server both show develop, Options lfs. |
| `367-gui-remotes-gitrefs-unsupported.png` | P1-4 | Remote Mappings and Git References show explicit unsupported messages and no invented rows; New > Remote Mapping is disabled. |
| [`live-groups-remotes-repos-gitrefs.txt`](live-groups-remotes-repos-gitrefs.txt) | P1-4 | Environment, build hashes, seed, step log, server state, validation cases and residual notes. |


## Generic spec editor live round-trip (2026-12-04)

A disposable loopback server and the live debug GUI opened, edited and saved
label, job, branch, stream, depot, user and group specs. Validation was checked
against a deliberately invalid label View line and against a stream parent the
core rejects. The advanced tab was used to add an unknown field and a comment.
A layout defect found by the run (action rows falling under the bottom Log
panel and receiving no clicks) was fixed in this branch.

| Artifact | Task | Observation |
|---|---|---|
| `368-spec-label-editor.png` | P1-5 | Label Spec: LAB-1 loaded through `user-label -o`; descriptor fields, required marker, read-only Update/Access and the List section are populated from the server. |
| `369-spec-label-validation.png` | P1-5 | A three-token View line is rejected inline with "View line 1 must be a depot path or a source/target pair."; Create stays open and no command is sent. |
| `370-spec-label-roundtrip.png` | P1-5 | Reopened LAB-1 after Save: the edited description and server timestamps are present, proving the text round-tripped through `user-label -i`/`-o`. |
| `371-spec-job-roundtrip.png` | P1-5 | JOB-001 with Status changed to suspended and a new description; the saved server form is recorded in the run log. |
| `372-spec-branch-roundtrip.png` | P1-5 | Reopened BR-1 with the edited description and refreshed Update/Access values. |
| `373-spec-stream-server-error.png` | P1-5 | A locally valid Parent (`//streams/missing`) is refused by the core; the exact server message is shown inline in red and in the Log. |
| `374-spec-stream-roundtrip.png` | P1-5 | Reopened //streams/dev with the corrected parent, edited description and refreshed timestamps. |
| `375-spec-unknown-field.png` | P1-5 | Advanced raw mode with a user comment and `X-Acceptance-Field: keep-me` before Save; the editor preserved both lines, while the core dropped them on save. |
| `376-spec-user-roundtrip.png` | P1-5 | Reopened tester with FullName "Live User Roundtrip" and refreshed timestamps. |
| `377-spec-live-roundtrip.txt` | P1-5 | Environment, validation and unknown-field results, the layout fix and test, server read-back for every spec, and residual limits. |

The live run also exposed and fixed the action-row/layout defect: spec windows
could extend below the bottom Log panel, where the panel swallowed pointer
input, leaving Save/Delete/Cancel visible but inert. `clamp_spec_window_rect`
now keeps the window inside the screen area above the panel, and the fields
ScrollArea reserves room for the action row. The regression test is
`spec_window_geometry_tests::spec_window_is_clamped_above_the_log_panel`.

## Stream-actions live check (2026-12-04)

A disposable StreamDepth 1 `//streams` depot was used to create, edit, copy,
merge, populate, unload, reload and delete stream specifications from the live
Streams view. Each step was read back with the ordinary client; the run also
covers the invalid-parent and parent-with-children refusals.

| Artifact | Task | Observation |
|---|---|---|
| `378-gui-stream-create-livechild.png` | P1-6 | `//streams/livechild` created from the `//streams/dev` context menu; the list row and "Stream //streams/livechild saved." are visible. |
| `379-gui-stream-edit-saved.png` | P1-6 | A stream spec description was edited and saved; the Log reports "Stream //streams/dev saved." |
| `380-gui-stream-invalid-parent.png` | P1-6 | Parent `//streams/nope` is refused inline with "Parent stream ... doesn't exist."; the editor keeps the form. |
| `381-gui-stream-copy-saved.png` | P1-6 | Copy of `//streams/livechild` to `//streams/livecopy` saved and listed; the Log shows the copied pair. |
| `382-gui-stream-merge-saved.png` | P1-6 | Merge of `//streams/livechild` into `//streams/livemerge` saved; the row shows parent `//streams/livechild`. |
| `383-gui-stream-populate-live.png` | P1-6 | Populate `//streams/livechild` from `//streams/dev`: "2 files branched (change 16)." |
| `384-gui-stream-reload.png` | P1-6 | Unloaded `//streams/livecopy` restored through the Unloaded surface; the Log reports "reloaded". |
| `385-gui-stream-delete-leaf.png` | P1-6 | Leaf stream `//streams/livemerge` deleted after confirmation; the list and Log agree. |
| `386-gui-stream-delete-with-children-refused.png` | P1-6 | Deleting `//streams/dev` is refused with the four child paths and a "Delete or reparent the children first." reason that stays visible. |
| `387-live-stream-actions.txt` | P1-6 | Environment, seed, build hashes, step log, server read-backs, defect/fix, tests and residual limits. |
## Connection manager live check (2026-12-04)

Two disposable loopback servers held different users and workspaces. The live
debug GUI added two favourites, switched between them, renamed and removed an
entry, rejected a duplicate and an empty name, attempted a dead endpoint, and
was killed and relaunched. The run exposed one stale workspace-selector defect,
fixed with a focused regression test.

| Artifact | Task | Observation |
|---|---|---|
| `388-gui-connection-favorites-two.png` | P1-7 | Manage Favorite Connections lists A-main (tester @ server A / conn-a) and B-side (alice @ server B / conn-b); the selected row fills name and endpoint details. |
| `389-gui-connection-switch-a.png` | P1-7 | A-main connected: title/workspace conn-a, Files `hello-a.txt`, Log server root `rootA`, status Connected. |
| `390-gui-connection-switch-b-before-fix.png` | P1-7 | Pre-fix B-side switch: data and server root are B, but the workspace combo still names conn-a. |
| `391-gui-connection-switch-b-fixed.png` | P1-7 | Post-fix B-side switch: workspace combo conn-b, Files `hello-b.txt`, Log server root `rootB`, Connected. |
| `392-gui-connection-duplicate-name.png` | P1-7 | Renaming a favourite to the other name shows "already exists"; the stored list is unchanged. |
| `393-gui-connection-empty-name.png` | P1-7 | Empty name shows the 1-80 character/whitespace/control-character rule; the stored list is unchanged. |
| `394-gui-connection-failed-port.png` | P1-7 | Dead endpoint 127.0.0.1:18699 shows Connection lost and the reconnect banner; favourites and recents remain intact. |
| `395-gui-connection-settings.txt` | P1-7 | Persisted active fields, `conn.favorites.v1` and `conn.recent.v1`, field order and surviving-list checks. |
| `396-gui-connection-relaunch.png` | P1-7 | After a stop/relaunch the GUI restored the A connection and the two favourites; workspace combo conn-a. |
| `397-live-connection-manager.txt` | P1-7 | Environment, server seed, per-frame observations, the workspace-selector fix, tests and residual limits. |

## Multi-window and docking live check (2026-12-04)

A disposable loopback server held five pending changelists across one workspace. The live debug GUI tore Pending into its own window, docked it from its Dock control, the Window menu and the native title-bar close, raised it from the Window menu without duplicating it, restored it with its saved 1100x700 size after a kill/relaunch, and refused tear-off for the last remaining tab and for Stream Graph. The X11 registry and `_NET_ACTIVE_WINDOW` confirm two real toplevels and independent focus.

| Artifact | Task | Observation |
|---|---|---|
| `398-gui-torn-pending-two-windows.png` | P1-8 | Pending in its own titled window with the live 3-match list, filter bar, details strip and Dock control; Files remains in the main window. |
| `399-gui-torn-window-menu.png` | P1-8 | Window menu lists the main window and the checked "Pending Changelists — torn-off window" with Close Tab, Dock Window and Errors. |
| `400-gui-docking-window-registry.txt` | P1-8 | Two ForceCraft toplevels with one PID, their geometry/titles, `_NET_ACTIVE_WINDOW` changes for Window-menu focus, the View-menu duplicate guard and the main-close result. |
| `401-gui-docked-after-dock-button.png` | P1-8 | After the child Dock control: one window, Pending active and "4 matches" after Refresh for a change created outside the GUI. |
| `402-gui-docked-after-native-close.png` | P1-8 | Native title-bar close docked Pending and left the main window running; Refresh showed the fifth pending change. |
| `403-gui-torn-restored-after-restart.png` | P1-8 | After SIGKILL and relaunch the saved torn window returned at 1100x700 and loaded the current five pending rows. |
| `404-gui-last-tab-tearoff-disabled.png` | P1-8 | With only Files open, Tear Off Current Tab and Dock Window are disabled and the menu says "No torn-off windows". |
| `405-gui-streamgraph-tearoff-disabled.png` | P1-8 | Stream Graph active: Tear Off Current Tab stays disabled because that view is not tearable. |
| `406-gui-docked-from-window-menu.png` | P1-8 | Window > Dock Window > Pending Changelists returns Pending to the main strip with its five rows and filter state. |
| `407-gui-docking-live.txt` | P1-8 | Environment, build hashes, seed, step log, independent close results, the [PENDING] child-refresh limit and residual notes. |

## Bookmarks and Go To live check (2026-12-04)

A disposable loopback server held two submitted changes, a three-file depot, a
stream depot with mainline and development streams, and a label. The live debug
GUI added depot and workspace bookmarks, renamed one, reopened both, exercised
Go To for a depot file, a change and a stream, checked empty and stale targets,
removed a bookmark, and kept the remaining records across a kill/relaunch. The
run exposed one defect in Go To change: the Submitted listing was not loaded
and its rows did not carry the changelist number, so the tab opened empty and
unselected. The row model, the load request and the post-load reselection were
fixed and covered by a GUI test.

| Artifact | Task | Observation |
|---|---|---|
| `408-add-bookmark-dialog.png` | P1-9 | Add Bookmark for the depot folder `//depot/src`; the label is edited to `Source files` and the connection scope is `127.0.0.1:18701 / tester / bookmark-ws`. |
| `409-manage-bookmarks-renamed.png` | P1-9 | Manage Bookmarks lists the depot folder and the workspace folder `/tmp/opencode/fc-275/ws/src`; the second entry was renamed to `WS source` and its details are shown. |
| `410-bookmark-open-depot.png` | P1-9 | Opening `Source files` switches to Depot, reveals and selects `//depot/src`, sets the address and lists `app.txt #2/2` and `util.txt #1/1`. |
| `411-goto-depot-file.png` | P1-9 | Go To Depot `//depot/src/app.txt` expands the tree, selects `app.txt`, lists 1/1 file and shows the path in the status bar. |
| `412-goto-change.png` | P1-9 | Go To Change 2 after the fix: Submitted Changelists shows five matches, change 2 is selected, and the editor reports submitted with the live description. |
| `413-goto-stream.png` | P1-9 | Go To Stream `//main/dev` opens the Streams view and `Stream Spec: //main/dev` with owner, parent, type and options from the server. |
| `414-goto-empty-target.png` | P1-9 | An empty Change name stays in the dialog with `Enter a change name.`; the selected change row is unchanged behind it. |
| `415-bookmark-removed.png` | P1-9 | After Remove, the list holds only `WS source`; the removed depot entry is gone from the settings store. |
| `416-bookmarks-after-relaunch.png` | P1-9 | After a kill/relaunch both bookmarks return with the same labels, targets, server, user and workspace. |
| `417-bookmarks-goto-live.txt` | P1-9 | Environment, seed, per-step observations, empty/stale target checks, the Go To change fix and test, persistence/removal settings excerpts and residual limits. |

## Custom tools and HTML surface live check (2026-12-04)

A disposable loopback server and workspace with one selected tracked file
exercised the tools manager, the tool editor, a file context-menu entry, the
exact-command confirmation, a successful argv run and two failure paths. A
local HTML document with script, remote-resource and `javascript:` content was
opened in the sandboxed tab while an HTTP listener confirmed that nothing was
fetched. The run exposed and fixed one rendering defect: HTML table cells put
each character on its own line.

| Artifact | Task | Observation |
|---|---|---|
| `418-gui-custom-tools-manager.png` | P1-10 | Custom Tools manager lists Argv Tool, Broken Program and Exit Seven as File-selection in-app-console tools; the window states arguments are an argv vector, never a shell. |
| `419-gui-custom-tool-editor.png` | P1-10 | Add Custom Tool with name, description, program, `%f %F %d %D %c %p %u %s` argument template, working directory, terminal, applicability and context-menu inclusion; saved as a File-selection tool. |
| `420-gui-file-context-custom-tools.png` | P1-10 | The tracked notes.md context menu exposes a Custom Tools submenu with all three enabled file tools. |
| `421-gui-custom-tool-confirm.png` | P1-10 | Confirmation shows the exact substituted command for `%f`, `%p`, `%u`, `%s` and `%d`, the selected file and the working directory. |
| `422-gui-custom-tool-console-argv.png` | P1-10 | In-app console lists the ten argv entries, the substituted values and `cwd`; status Completed and Log "Tool 'Argv Tool' completed". |
| `423-gui-custom-tool-bad-program.png` | P1-10 | Missing program: red "Could not start: No such file or directory (os error 2)" in the console and the Log. |
| `424-gui-custom-tool-exit-code.png` | P1-10 | Non-zero exit: "Exited with status 7", the red stderr line "failing on purpose" and the Log status line. |
| `425-gui-html-tab-sample.png` | P1-10 | The documented sample renders headings, lists, a two-column table and a preformatted local-path example. |
| `426-gui-html-injection-blocked.png` | P1-10 | A local document with script, stylesheet, image, iframe, `javascript:` link and entity-encoded tags renders only safe text; warnings list every removed construct and the HTTP listener recorded no request. |
| `427-gui-html-subset-help.png` | P1-10 | HTML API Help lists the supported subset, the disabled-by-design features (scripts, API, windows, actions, remote URLs, images, stylesheets, frames, plugins, network) and the 256 KiB/5000-line limits. |
| [`html-table-before-fix.png`](html-table-before-fix.png) | P1-10 | Defect frame: the same table before the fix renders header text one character per line (`C/a/p/a`, `S/t/a/t`). |
| [`live-custom-tools-html.txt`](live-custom-tools-html.txt) | P1-10 | Environment, build hashes, seed, step log, safety-boundary observations, the table fix and its tests, checks and residual limits. |

## Print and export live check (2026-12-06)

A disposable loopback server held a 125-path Files listing (five seed files and
120 bulk files), three submitted revisions of `hello.txt` and an open workspace
edit. The live debug GUI exported the listing as CSV and HTML, opened the
print preview with empty fields hidden, exported the current diff and the
revision graph as SVG, and exercised the empty and unsupported surfaces. A
fake `lp` executable was first in `PATH` so the print path could be observed
without a printer. The run exposed one defect: printed titles and footers were
left-aligned even though the preview centered them; `center_print_text` now
computes the real leading margin and two targeted tests cover centering and
three-page pagination.

| Artifact | Task | Observation |
|---|---|---|
| `428-gui-export-dialog.png` | P1-11 | Export View for Files in Folder: 125 row(s), 14 column(s), CSV/HTML formats, hidden/empty options and a workspace-relative safe path. |
| `429-export-files.csv` | P1-11 | 125 data rows plus header, 14 columns in saved order, CRLF and quoted values. |
| `430-export-files.html` | P1-11 | 125 data rows plus header, 14 escaped `<th>` cells, title and generated-at note; no script or remote resource. |
| `431-gui-print-preview-hide-empty.png` | P1-11 | 120-row bulk listing in Print Preview with Hide empty fields on: 11 of 14 columns remain, Page 1 of 3, and the explicit "Send 120 row(s), 3 page(s) to the system printer with lp?" confirmation. |
| `432-print-files-output.txt` | P1-11 | Product renderer output for the same 120-row model: three pages, two form feeds, centered title and footer; generated by the targeted pagination test after the shared `/tmp` reset removed the temporary print file. |
| `433-gui-diff-export.png` | P1-11 | In-app Diff for `hello.txt`, head #3 vs workspace, +2/-1, with the export result naming `hello-txt.diff`. |
| `434-diff-export.diff` | P1-11 | Text diff with the ForceCraft header, side labels, whitespace mode, +2/-1 and the `@@` hunk. |
| `435-gui-revgraph-export.png` | P1-11 | Revision Graph with #1 add, #2 edit and #3 edit; SVG export succeeded and PNG/PDF are disabled with their renderer reason. |
| `436-revision-graph.svg` | P1-11 | 700x400 SVG document with the title, depot path, 3/3 summary, nodes, edges and legend. |
| `437-gui-empty-selection.png` | P1-11 | Empty Repos view: Print Preview and Export are disabled with "This view has no rows to export."; nothing is written. |
| [`gui-unsupported-streamgraph.png`](gui-unsupported-streamgraph.png) | P1-11 | Stream Graph selected: Export is disabled with "The Stream Graph is a diagram, not a table; there are no rows or columns to export." |
| [`gui-tools-export-import.png`](gui-tools-export-import.png) | P1-11 | Custom Tools: "Round Trip Tool" exported, deleted (empty list), and re-imported; the Log records both writes. |
| [`custom-tools-roundtrip.txt`](custom-tools-roundtrip.txt) | P1-11 | The exported `forcecraft.custom-tools/1` file that was re-imported. |
| [`live-print-export.txt`](live-print-export.txt) | P1-11 | Environment, build hashes, seed, observations, the centering fix and tests, checks and residual limits. |

## Dashboard widgets live check (2026-12-04)

A disposable loopback server held six depot files, two submitted-work
workspaces (one shelved numbered change), two jobs, a fix, an unresolved
integrate and a deliberately out-of-sync have list. A second empty server
provided the zero-data state. The debug GUI ran on a private kwin_wayland
Xwayland display with isolated settings and sockets. The run checked the nine
widgets against the corresponding client commands, removed three widgets and
changed the column count from the live controls, waited for the timed refresh,
killed the server, and relaunched to check the persisted layout.

The run exposed four defects: the Pending widget missed shelf-only numbered
changes because shelving flips the change status; the Resolve widget never
queried the server and claimed no unresolved files; an empty `resolve -n`
result was treated as a failed probe; and the offline banner claimed the last
successful counts were visible after the probe chain had reset them. All four
are fixed in this branch with targeted tests.

| Artifact | Task | Observation |
|---|---|---|
| `438-dashboard-before-fix.png` | P1-12 | Pre-fix: Pending 0 despite change 7 being open and shelved, and Resolve "—" while `resolve -n` reports one file. Open 4, Shelved 1, Submitted 6, Jobs 2, Fixes 1, Have 6, Out of sync 2. |
| `439-dashboard-live-all-widgets.png` | P1-12 | Post-fix: Pending 1, Open 4, Shelved 1, Submitted 6, Jobs 2, Fixes 1, Have 6, Out of sync 2, Resolve 1 with "user-resolve -n"; six recent submitted changes. |
| `440-dashboard-widgets-menu.png` | P1-12 | Widgets menu with all nine checkboxes selected and the Recent changes limit. |
| `441-dashboard-configured-3-columns.png` | P1-12 | Jobs, Fixes and Have revisions unchecked; Columns changed from 5 to 3 in the live DragValue. Six tiles in three columns; the persisted keys agree. |
| `442-dashboard-auto-refresh.png` | P1-12 | After change 9 was created outside the GUI, the 5-second timer updated Pending 1 -> 2 and Open 4 -> 5 without Update now or F5. |
| `443-dashboard-layout-restored.png` | P1-12 | After SIGKILL and relaunch, the six-widget, three-column layout and the current five open files returned. |
| `444-dashboard-source-failed-before-fix.png` | P1-12 | Server stopped: explicit dashes and "Not connected" notes, layout retained, but the banner wrongly claimed the last successful counts were still shown. |
| `445-dashboard-source-failed-fixed.png` | P1-12 | Same failure after the copy fix: counts are unavailable until the connection returns; six widgets and three columns unchanged. |
| `446-empty-dashboard.png` | P1-12 | Empty server and workspace: every count is 0, Resolve is 0, and Out of sync is "—" with the Files-view prerequisite. |
| `447-dashboard-live.txt` | P1-12 | Environment, build hashes, seed, server counts, defects/fixes, per-frame observations, checks and residual limits. |

## Stream Graph live check (2026-12-04/06)

A disposable loopback server held nine streams in three stream depots with a
four-level parent hierarchy, plus a depot with a single mainline stream. On a
private nested X11/Xwayland display the live debug GUI rendered the graph from
`user-streams`, selected nodes and loaded their specs, filtered by text, type
and depot, switched the hint layer, zoomed and fitted, and double-clicked a
node into the Streams view. The run exposed and fixed three real UI defects:
a toolbar overflow that hid Fit, graph shapes painting outside the canvas, and
an empty-filter legend overprint. The single-stream and invalid persisted
states are recorded in the text log; no capture was fabricated.

| Artifact | Task | Observation |
|---|---|---|
| `448-gui-streamgraph-live.png` | P1-13 | Nine live streams in three depots: roots `//solo/main`, `//streams/main`, `//streams2/main`; `main → dev/rel/virt`, `dev → feat → task`, `streams2 main → dev2`; type legend and "9 stream(s)". |
| `449-gui-streamgraph-selection.png` | P1-13 | `//streams/main` selected: Path, short name, mainline type, root parent and stream-list title; the details pane loaded from the lazy `user-stream -o` read. |
| `450-gui-streamgraph-children.png` | P1-13 | Same selection scrolled: `Children: 3` with `//streams/dev`, `//streams/rel`, `//streams/virt`, Open in Streams, Edit Spec and Reload details. |
| `451-gui-streamgraph-text-filter.png` | P1-13 | Text filter `task`: one task node after Fit at 160%, "1 node(s) have a filtered-out parent and are shown as roots.", task-only legend and "1 stream(s)". |
| `452-gui-streamgraph-type-filter.png` | P1-13 | Stream type `development`: dev, feat and dev2, `dev → feat` retained, two filtered-out parents and a development-only legend. |
| `453-gui-streamgraph-clipping-before-fix.png` | P1-13 | Before the clip fix: the filtered task node is painted left of the canvas over the picker and text-filter controls. |
| `454-gui-streamgraph-single-stream.png` | P1-13 | Depot `solo` has one mainline stream and no edges; the selected details report `Children: 0` and "1 stream(s)". |
| `455-gui-streamgraph-toolbar-before-fix.png` | P1-13 | Before the toolbar fix: the row ends "- 54% + Refresh"; Fit is painted under the right-aligned Refresh and cannot be clicked. |
| `456-gui-streamgraph-toolbar-fixed.png` | P1-13 | After the fix: "- 160% + Fit Refresh" all visible in the default 1500px window. |
| `457-live-stream-graph.txt` | P1-13 | Environment, seed, build hashes, per-step observations, navigation and export result, invalid/no-match/single-stream cases, the three fixes and tests, and residual limits. |
## Find File results live check (2026-12-06)

A disposable loopback server held eight seeded files with one edited head and
one deleted head. The live debug GUI searched by name, path and wildcard in
explicit subtree scopes, checked empty and capped result sets, refused an
invalid depot scope, compared deleted-file exclusion on and off, and activated
a result to reach the file in the depot tree and Files view. The run exposed a
subtree-scope defect: `//depot/...` scopes hid bare-name matches and widened
wildcard queries to the whole depot. The query builder was fixed and covered by
`find_query_tests`.

| Artifact | Task | Observation |
|---|---|---|
| `458-find-name-scope-before-fix.png` | P1-14 | Before the fix, `hello.txt` in `//depot/...` shows "Showing 0 of at most 500 result(s)" and "1 loaded row(s) hidden by the scope/pattern/filter" even though the core returned the row. |
| `459-find-name-scope-fixed.png` | P1-14 | After the fix the same query shows 1 of 500: `//depot/src/hello.txt`, Revision `#2`, Action `edit`, Change `4`, Filetype `text`, with Date/Size `—`. |
| `460-find-path-pattern.png` | P1-14 | Pattern `src/other.rs` returns `//depot/src/other.rs #1 add change 3 text`, narrowed by the path fragment. |
| `461-find-wildcard-scope.png` | P1-14 | `*.rs` in `//depot/src/...` returns 2 of 500 (`other.rs`, `util.rs`), combining the subtree root with the wildcard instead of searching the whole depot. |
| `462-find-empty-result.png` | P1-14 | `nomatch-xyz` shows 0 of 500 and the empty-state line; the core's no-match message is also shown in red. |
| `463-find-result-cap.png` | P1-14 | With `ui.find.max=2`, `*.txt` shows "Showing 2 of at most 2 result(s)" and the cap-reached notice with `guide.txt` and `notes.txt`. |
| `464-find-invalid-scope.png` | P1-14 | Scope `depot` in Depot mode shows the inline error requiring a `//` path; no search command is recorded and the dialog says no search has run. |
| `465-find-deleted-excluded.png` | P1-14 | `removed.txt` with Exclude deleted checked returns 0 rows and the plain empty-state line. |
| `466-find-deleted-included.png` | P1-14 | The same query with exclusion off returns `//depot/src/removed.txt #2 delete change 5 text`. |
| `467-find-navigation-open.png` | P1-14 | Open on the `hello.txt` result sets the address to `//depot/src/`, expands and selects the file in the depot tree, lists 1/1 in Files and shows the path in the status bar. |
| `live-find-file-runs.txt` | P1-14 | Environment, build hashes, seed, per-step observations, the scope fix and test, and residual limits. |

## History viewer live check (2026-12-06)

A disposable loopback server held four revisions of `//depot/src/app.txt`
(one by a second user), a deleted file, a notes change and a label. The live
debug GUI opened file and folder history, compared the rows and details with
the server replies, applied a user filter, opened a revision pair diff, ran
annotate, and exercised the invalid-target and no-change states. The run
exposed three display defects: the header named the workspace path instead of
the depot target, the right-hand detail fields fell outside the default pane,
and the folder Files tab count was hard-coded to zero. The fixes are covered
by `history_view_tests`.

| Artifact | Task | Observation |
|---|---|---|
| `468-file-history-rows.png` | P1-15 | File history for `//depot/src/app.txt` lists revisions #4..#1 with the live change, date, user, filetype, action and description. The header names the depot target. |
| `469-file-history-revision-details.png` | P1-15 | Selecting #2 shows the revision, date, submitter, workspace, action, changelist 2, filetype text and the description inside the visible pane. |
| `470-file-history-filter-user.png` | P1-15 | The User filter `bob` reports "1 of 4 match" and draws only revision #3. |
| `471-get-revision-core-gap.png` | P1-15 | Get Rev on #1 sends `user-sync //depot/src/app.txt#1`; the core rejects the #rev form with "no such file(s)" (the CLI fails identically). |
| `472-history-diff-previous.png` | P1-15 | Diff Prev on #3 opens Left Revision #2 vs Right Revision #3, +1/-1, with the `line three` → `line three bob` change. |
| `473-history-annotate.png` | P1-15 | Annotate on #2 opens Time-lapse View with bounds #1-#2 and per-line attribution 1, 2, 1 from the printed revisions. |
| `474-folder-history-rows.png` | P1-15 | Folder history for `//depot/src` lists 5 changes with the live per-change file lists. |
| `475-folder-history-details.png` | P1-15 | Change 6 details show the date, user, client, files `1: util.rs` and description; the Files tab reads 1. |
| `476-history-invalid-target.png` | P1-15 | An unmapped workspace folder leaves an explicit "Select a depot folder in the tree first." state. |
| `477-history-no-history.png` | P1-15 | `//depot/empty` reports 0 change(s) and "The server returned no changes for this folder." |
| [`live-history-viewer.txt`](live-history-viewer.txt) | P1-15 | Environment, seed, server output, per-frame observations, the three fixes and residual limits. |
## Workspace tree live check (2026-12-06)

A disposable loopback server held three workspaces: a normal client root with
tracked, pending, local, hidden, ignored, deleted and missing-local rows; an
empty root; and a partly unmapped root whose view maps only a `mapped/`
subtree. The live debug GUI scanned each client root, expanded the tree,
selected a file, used the type/hidden/ignored/deleted controls, and opened the
diff from the tree context menu. The run exposed and fixed two defects: a
folder selection refreshed `user-files` with a bare depot path, and the tree
filter/sort menu was dismissed by its own opening click after one frame.

| Artifact | Task | Observation |
|---|---|---|
| `478-workspace-tree-root.png` | P1-16 | Workspace tree scans the live client root `/tmp/opencode/fc-282/ws` even though the configured cwd was `ws/src` and the process cwd was outside the workspace; footer `5 / 9 files · selected workspace root`. |
| `479-workspace-tree-expanded-selected.png` | P1-16 | `src` expanded and `hello.txt` selected: `hello.txt #1 <text> · edit` and `util.rs #1 <text>`; the Files address follows the selection and the pending edit marker is live. |
| `480-workspace-tree-type-text.png` | P1-16 | Text type restriction hides the binary `pixel.png` and its `assets/` folder; footer drops to `4 / 9 files`. |
| `481-workspace-tree-hidden-toggle.png` | P1-16 | Show Hidden Files reveals `.hidden.txt` and `.p4ignore` as local text rows; footer `6 / 9 files`. |
| `482-workspace-tree-ignored-toggle.png` | P1-16 | Show Ignored Files reveals `build/out.o` as `out.o <binary> · local · ignored` from the root `.p4ignore`; footer `8 / 9 files`. |
| `483-depot-tree-deleted-shown.png` | P1-16 | Depot tree `old/` shows `gone.txt #2 <text> · deleted` while Show Deleted Files is on; the server reports a delete action. |
| `484-depot-tree-deleted-hidden.png` | P1-16 | Show Deleted Files off removes the old/ folder and its only deleted child; footer drops to `4 / 5 files`. |
| `485-empty-workspace.png` | P1-16 | A real empty client root shows only the root row and `0 / 5 files · selected workspace root`; no rows are invented. |
| `486-unmapped-root.png` | P1-16 | `unmapped-ws` maps `//depot/...` under `mapped/`: mapped rows are tracked (`#1 <text>`) while `outside.txt` and `rootonly/` are local rows outside the mapping. |
| `487-workspace-tree-live.txt` | P1-16 | Environment, build hashes, seed, per-frame observations, both fixes and regression tests, and residual limits. |
| [`tree-missing-local.png`](tree-missing-local.png) | P1-16 | A tracked `docs/readme.md` removed from disk is absent from the workspace tree (no docs/ row); the depot row remains in Files. |
| [`tree-filter-menu.png`](tree-filter-menu.png) | P1-16 | The filter menu stays open after the opening click and lists all visibility/type controls plus Refresh/Collapse/Expand/Clear. |
| [`tree-context-menu.png`](tree-context-menu.png) | P1-16 | The selected tree file exposes Open, Get Latest, Rename/Move, Diff Files Against..., Revision Graph, Time-lapse View, Show In and the other file actions. |
| [`tree-diff-from-tree.png`](tree-diff-from-tree.png) | P1-16 | Diff Files Against... on the selected tree row opens the in-app Diff for `hello.txt` (Head #1 vs Workspace, +1/-1). |
| [`tree-expansion-after-refresh.png`](tree-expansion-after-refresh.png) | P1-16 | After Filter > Refresh Tree, the expanded `src` folder and its edit/tracked rows survive the refresh. |
| [`tree-folder-refresh-error-before-fix.png`](tree-folder-refresh-error-before-fix.png) | P1-16 | Defect frame: selecting the `src` folder triggered `fcc user-files //depot/src` and the server rejected the bare folder spec. |
| [`tree-folder-click-fixed.png`](tree-folder-click-fixed.png) | P1-16 | After the folder-address fix the same folder selection refreshes with no error. |
| [`tree-filter-menu-before-fix-open.png`](tree-filter-menu-before-fix-open.png) | P1-16 | Defect frame: the filter menu in the frame that opened it. |
| [`tree-filter-menu-before-fix-gone.png`](tree-filter-menu-before-fix-gone.png) | P1-16 | Defect frame: the next frame with no further click, when the menu had already vanished. |
## Notification surface live check (2026-12-06)

A disposable loopback server on 127.0.0.1:18883 held one submitted change and
three files. The live debug GUI drove real notification sources: Log Off and
Reconnect produced informational notices, a cleared server field produced the
reconnect warning, an invalid endpoint and a stopped server produced command
errors, and repeated refreshes aggregated them per command family. Dismissal,
Dismiss All, the severity filters, the empty state, the persistent-dismissal
restart, the non-modal banner and the modal-suppression rule were exercised. No
product defect required a code change.

| Artifact | Task | Observation |
|---|---|---|
| `488-gui-notification-center-seeded.png` | P1-17 | The centre holds the single read, locally generated update notice with 0 unread; filters read All (1), Info (1), Warning (0), Error (0), and Message of the Day is disabled with its no-core-command reason. |
| `489-gui-notification-center-empty-after-relaunch.png` | P1-17 | After Dismiss All and a kill/relaunch the centre is empty (0 notifications, 0 unread, all counters 0, badge 0) and the update notice does not return; the settings line still records `d=update-check-placeholder`. |
| `490-gui-notification-dismiss-aggregation.png` | P1-17 | Dismissing the user-files error drops exactly that row (8/8 to 7/7, Error 4 to 3, badge 8 to 7) while the other aggregated rows and their x3/x8/x13 counters remain. |
| `491-gui-notification-info-stack.png` | P1-17 | Log Off, Reconnect attempt and Reconnected stack as three distinct unread info rows with ages, bodies and Connection... actions. |
| `492-gui-notification-warning-banner.png` | P1-17 | Reconnect with an empty server field sends no command and raises the warning "Reconnect not started" in both the centre and the amber top-right banner. |
| `493-gui-notification-error-filter.png` | P1-17 | The Error filter shows the two command-error rows with their exact core messages and Show Errors actions, with Info and Warning excluded. |
| `494-gui-notification-error-banner.png` | P1-17 | A refresh failure raises the red non-modal banner with the newest error title/body and Open/Dismiss controls over the unchanged Files view. |
| `495-gui-notification-confirmation-unobstructed.png` | P1-17 | The Delete Local File confirmation for `scratch.txt` stays complete and clickable with an unread error pending; no notification or banner is painted over the modal. |
| `496-gui-notification-many-unread.png` | P1-17 | Eight notifications (Info 3, Warning 1, Error 4) with x4/x3/x8 aggregation plus connection-lost x13 stay scrollable and responsive while automatic reconnect keeps retrying. |
| [`notification-clear-errors-retained.png`](notification-clear-errors-retained.png) | P1-17 | Support frame: Dismiss All leaves zero notifications and an explicit empty state while the Errors window keeps its 15 recorded entries. |
| [`497-live-notifications.txt`](497-live-notifications.txt) | P1-17 | Environment, build hashes, seed, per-frame observations, the settings excerpt, the confirmation-suppression check and residual limits (MOTD unavailable, 60-item cap not reached live). |
## Unloaded surface live check (2026-12-06)

A disposable loopback server held two workspaces, two labels, a stream depot
with a mainline and a development stream, and a three-file depot. The live
debug GUI opened the Unloaded surface, unloaded a workspace and a label through
their context menus, reloaded both through the surface, and exercised the
stream section, filters, the empty state, a stale reload target and server
restart persistence. Two defects were fixed: the workspace context menu had no
unload entry, and the filter-bar Unloaded... control always opened Streams.

| Artifact | Task | Observation |
|---|---|---|
| `498-gui-unloaded-empty.png` | P2-1 | Empty state: the Workspaces section says "0 archived workspaces" and "No archived objects match these filters."; Show deleted is rendered disabled. |
| `499-gui-workspace-menu-before-after.png` | P2-1 | Workspace context menu before the fix (left: no unload entry) and after (right: "Unload Workspace 'old-ws'..." and "Open Unloaded Workspaces..."). |
| `500-unload-workspace-confirm.png` | P2-1 | "Unload Workspace 'old-ws'?" confirmation with the archive/restore note; Unload and Cancel. |
| `501-unloaded-workspaces-list.png` | P2-1 | Workspaces section after unload: "1 archived workspaces", old-ws with owner accept, type workspace, root /tmp/opencode/fc-284/oldws, date and a Reload... control; the main view no longer lists old-ws. |
| `502-workspace-reloaded.png` | P2-1 | After the reload confirmation the surface is empty again and the main Workspaces view shows both workspaces; the server again lists accept-ws and old-ws and `fcc unloaded` is empty. |
| `503-unloaded-labels-list.png` | P2-1 | Labels section opened from the Labels view's Unloaded... control (Labels, not Streams): "1 archived labels", rel-1 with owner, type label, date and description. |
| `504-unloaded-streams-list.png` | P2-1 | Streams section: "1 archived streams", //streams/dev, type development, parent //streams/main, owner and description. |
| `505-unloaded-filter-empty.png` | P2-1 | Name filter "zzz" hides the one archived row and says "No archived objects match these filters." while the section count stays "1 archived workspaces". |
| `506-unloaded-stale-reload.png` | P2-1 | A row whose object was reloaded server-side keeps its stale entry; Reload... now shows "Error: Workspace 'old-ws': Client 'old-ws' is already loaded." and Status "failed". |
| `507-live-unloaded.txt` | P2-1 | Environment, build hashes, seed, per-step observations, the two fixes and tests, restart persistence, [PENDING] items and residual limits. |
## Job view builder live check (2026-12-06)

A disposable loopback server held four jobs with different statuses, users and
descriptions, two numbered pending changelists linked through fixes, and a
default-changelist edit. The live debug GUI built a three-condition job view,
saved it, hid the Date column, moved User before Description, killed and
relaunched the client, and reused the view as a Pending filter. The server
listing and fix links match every drawn row. The run exposed one layout
defect at the default window width: the Pending-bridge buttons were clipped
off the filter row, so `Use in Pending` could not be reached. The action bar
now wraps into two rows and the expanded Jobs filter area reserves the extra
row; two targeted layout tests cover the split.

| Artifact | Task | Observation |
|---|---|---|
| `508-gui-jobs-actions-clipped-before-fix.png` | P2-2 | Baseline defect at the default 1500x920 window: the Jobs view row clips `Use in Pending` at the right edge and hides `Clear Pending`. |
| `509-gui-jobs-default-after-fix.png` | P2-2 | After the fix: view selection and management on the first row, `Use in Pending` and `Clear Pending` on the second, then the quick filter, applied query and notes; four live jobs are listed. |
| `510-gui-job-view-builder.png` | P2-2 | New Job View "Asset open" with Status is open, Description contains Asset and User is accept, the generated query preview, inline validation state and Create. |
| `511-gui-job-view-applied.png` | P2-2 | Saved and applied view: `1 match`, only JOB-001 with status open, user accept and description "Asset review pending"; Date is hidden and User precedes Description. |
| `512-gui-job-view-invalid-blank.png` | P2-2 | Invalid view: an empty condition value reports "Condition 1 needs a value." and Create stays disabled with no write. |
| `513-gui-job-view-empty-result.png` | P2-2 | Empty result: "Closed accept" reports `no matches` and "No jobs match job view \"Closed accept\"." with no synthesized row. |
| `514-gui-job-view-after-relaunch.png` | P2-2 | After a kill and relaunch the view is still applied: "Asset open", `1 match`, JOB-001 and the same visible-column order with Date hidden. |
| `515-gui-pending-job-view.png` | P2-2 | Use in Pending: `job view "Asset open" (1 linked change(s))`, `1 match`, only change 2 "Job bridge alpha work"; the default change and change 3 are absent. |
| `516-gui-job-view-duplicate-name.png` | P2-2 | Invalid view: the duplicate name "Asset open" reports that it already exists and Create stays disabled. |
| [`gui-pending-job-view-cleared.png`](gui-pending-job-view-cleared.png) | P2-2 | Support frame: `clear job view` drops the bridge and Pending returns to `3 matches` (default, change 2 and change 3). |
| [`517-live-job-view.txt`](517-live-job-view.txt) | P2-2 | Environment, build hashes, seed, step log, server rows and fix links, settings excerpts, the clipping fix and its tests, checks and residual limits. |

## Image and folder diff live check (2026-12-06)

A disposable loopback server held two labelled states of one depot folder:
unchanged, edited, added, deleted and moved paths plus a two-revision PNG and a
20-megapixel PNG. The live debug GUI compared the two labels with every folder
filter, opened the PNG pair in all four image modes, compared identical bytes
against the workspace, and refused the oversized image explicitly. A second
seed with 2,001 labelled files exposed the folder-query cap. The run found one
rendering defect: the moved-pair label used a Unicode arrow the bundled font
cannot draw, so it now uses an ASCII `->` relation.

| Artifact | Task | Observation |
|---|---|---|
| `518-image-diff-side-by-side.png` | P2-3 | `logo.png` opened from a Changed folder pair as Revision #1 vs Revision #2: 96x64 red-yellow vs 96x64 blue-cyan, 454 B vs 456 B, same dimensions, "Raw bytes: differ (454 B vs 456 B)", with mode, Fit/1:1/zoom and format/limit controls. |
| `519-image-diff-overlay.png` | P2-3 | Overlay mode at 0.50 opacity blends the two revisions into one 96x64 frame. |
| `520-image-diff-slider.png` | P2-3 | Slider mode splits the canvas at Divider 0.50, revision #1 on the left and revision #2 on the right. |
| `521-image-diff-tween.png` | P2-3 | Tween mode with Play and Blend; Blend 0.45 renders the crossfade and the footer reads "blend 0.45". |
| `522-image-diff-no-difference.png` | P2-3 | Head Revision #2 vs Workspace when the workspace is synced to head: both sides 96x64/456 B, "Raw bytes: identical (content hash)" and "same dimensions". |
| `523-image-diff-oversized.png` | P2-3 | `huge.png` #1 vs #2: both sides measured at 5000x4000 and refused with "this view refuses to decode more than 16 megapixels"; raw byte counts still compare and no partial texture is drawn. |
| `524-folder-diff-all.png` | P2-3 | `//depot/tree/...@L1` vs `//depot/tree/...@L2`: Total 7 · Identical 1 · Changed 3 · Unique 2 (left 1 / right 1) · Moved 1, with the added/removed/moved/same rows and live revisions and actions. |
| `525-folder-diff-changed-filter.png` | P2-3 | Changed (3) filter draws only `assets/huge.png`, `assets/logo.png` and `changed/b.txt`, each #1 add -> #2 edit. |
| `526-folder-diff-unique-filter.png` | P2-3 | Unique (2) filter draws `added/new.txt` (right only) and `removed/old.txt` (left only), each with a missing other side. |
| `527-folder-diff-moved-filter.png` | P2-3 | Moved (1) filter draws the single `left/move.txt -> right/move.txt` pair (#1 add -> #1 move/add) with the renderable ASCII relationship label. |
| [`folder-diff-identical-filter.png`](folder-diff-identical-filter.png) | P2-3 | Support frame: Identical (1) filter leaves only `same/a.txt` (#1 add -> #1 add). |
| [`folder-diff-no-difference.png`](folder-diff-no-difference.png) | P2-3 | Support frame: both sides `@L2` give Total 6 · Identical 6 and six Identical rows, an explicit no-difference comparison rather than an empty table. |
| [`folder-diff-capped.png`](folder-diff-capped.png) | P2-3 | Support frame: both sides `@L3` (2,001 files) report Total 2000 · Identical 2000 plus "One or both queries were capped at 2000 files ... the classification and counts may be incomplete." |
| [`live-image-folder-diff.txt`](live-image-folder-diff.txt) | P2-3 | Environment, build hashes, seed and server `@L1`/`@L2`/`@L3` output, per-frame observations, the ASCII-arrow fix and its test, checks, [PENDING] content-digest/folder-cap items and residual limits. |

## File thumbnails live check (2026-12-06)

A disposable loopback server and an `//depot/assets` folder of eleven image and
non-image files exercised the Files view as List and as Small (80), Medium (120)
and Large (160) thumbnails. The live GUI also covered a missing workspace copy,
the exposed per-file MiB preference at 1 and 8 MiB, a 300-image folder for the
bounded cache, and a 160 -> List switch with a retained selection. The run
needed no product fix: the PNG tiles, the explicit reasons, the preference
boundary and the memory plateau all matched the implementation. Only PNG
pixels decode in this build, so the other image formats are recorded as
unsupported rather than rendered.

| Artifact | Task | Observation |
|---|---|---|
| `528-gui-thumbs-80-assets.png` | P2-4 | Files in Thumbnails 80 over `//depot/assets/` (11 of 11 files, seven columns): blue.png, red.png, mid.png and tall.png render as images; gif/zip/binary/broken/huge/large/mega/jpg/text rows show type icons with reason lines and the live status check. |
| `529-gui-thumbs-120-assets.png` | P2-4 | Thumbnails 120 for the same folder: five columns, the same order and the same image/icon mix. |
| `530-gui-thumbs-160-reasons.png` | P2-4 | Thumbnails 160: four columns with the format reasons readable (GIF/JPG unsupported, broken PNG header) and the 33.0 MiB, 8.3 MiB and 5000x5000 refusals; mid.png renders. |
| `531-gui-thumbs-not-local.png` | P2-4 | `blue.png` removed from the workspace: the depot row keeps `#1/1 · current` and its tile becomes a type icon with the reason "not local" instead of a stale or fabricated thumbnail. |
| `532-gui-thumbs-max-mb1-refused.png` | P2-4 | `ui.files.thumbs.max_mb=1`: the 6.9 MiB mid.png is refused (`image is 6.9 MiB; thumbnails stop at 1 MiB`) while blue.png and red.png still render. |
| `533-gui-thumbs-max-mb8-rendered.png` | P2-4 | Default `ui.files.thumbs.max_mb=8`: the same mid.png renders; large.png (8.3 MiB) and huge.png (33.0 MiB) remain refused. |
| `534-gui-thumbs-list-selection.png` | P2-4 | Switching 160 -> List keeps the selected large.png highlighted, with its 8,655,141-byte size and the same eleven rows; the view-mode label becomes "List". |
| `535-gui-thumbs-many-top.png` | P2-4 | `//depot/many/` (300 of 300 files) at Thumbnails 80, img001..img021 visible; GUI VmRSS 209,824 kB before scrolling. |
| `536-gui-thumbs-many-bottom.png` | P2-4 | The end of the same folder: img274..img300 render correctly; VmRSS 363,812 kB after the first pass and 366,864 kB after two more full cycles, a plateau under the 48-megapixel cache cap. |
| [`537-live-thumbnails.txt`](537-live-thumbnails.txt) | P2-4 | Environment, build hashes, seed sizes, exact refusal strings, cache constants and RSS measurements, the new `thumbnail_tests`, checks and [PENDING] items (Maya option, PNG-only decoding, hidden cache counters, tooltip capture, folder-address navigation). |
## Localisation, charset and dates live check (2026-12-06)

A disposable loopback server held four depot files, including a UTF-8 path and
content, two submitted changes, a label and one archived workspace. The live
debug GUI switched the date layout and clock controls, checked server and local
time, exercised the invalid-value fallback, rendered non-ASCII server text, and
read the fixed charset state in the connection surface. The run exposed and
fixed two real defects: the Unloaded surface bypassed the shared date formatter,
and the bundled font families had no CJK glyphs.

| Artifact | Task | Observation |
|---|---|---|
| `538-gui-display-preferences.png` | P2-9 | Display page: date layout, time layout, seconds and server/local time zone are live controls with a formatted sample; language and encoding controls are disabled with their core reasons. |
| `539-gui-iso-eu-submitted.png` | P2-9 | Submitted Changelists with ISO (top, `2026-12-06`) and EU (bottom, `06/12/2026`); both live changes use the selected layout. |
| `540-gui-workspaces-vs-unloaded-before.png` | P2-9 | Before the fix: the main Workspaces view renders `2026-12-06` while the Unloaded surface renders the same server date as `2026/12/06`. |
| `541-gui-invalid-display-settings-fallback.png` | P2-9 | Persisted `mars-42`/`warp`/`orbital` values fall back to OS default, 24-hour and Server time on load without an error dialog. |
| `542-gui-nonascii-preview-before.png` | P2-9 | Before the font fix: accented Latin and Greek render, but Japanese text and the file name are replacement boxes. |
| `543-gui-connection-charset.png` | P2-9 | Connection Environment reports `UTF-8 (wire charset=1)` from the fixed core; "Choose Character Encoding..." is disabled. |
| `544-gui-unloaded-date-fixed.png` | P2-9 | After the fix: the Unloaded surface shows old-ws as `2026-12-06`, matching the main Workspaces view. |
| `545-gui-nonascii-preview-fixed.png` | P2-9 | After the fix: the Japanese file name, tree row, log line and preview render alongside the Latin and Greek text. |
| `546-gui-server-vs-local-time.png` | P2-9 | Left: server time with ISO and 24-hour (`2026-12-06 12:31 UTC`). Right: the same instant in local time (Europe/Rome) with US, 12-hour and seconds (`12/06/2026 01:31:15 PM`). |
| `547-live-localisation.txt` | P2-9 | Environment, build hashes, seed, per-step observations, the two fixes and tests, [PENDING] language/charset items and residual limits. |

## Help surface live check (2026-12-06)

A disposable loopback server held two files across changes 2 and 3. The live
debug GUI on a private nested Xwayland display opened the Help menu, System
Info, Debugging Info, What's New, Help Contents, HTML API Help and About,
copied the two diagnostic reports through the X clipboard, saved a report, and
repeated System Info/Debugging Info with no configured connection. The
external manual check used a logging `xdg-open` stub and an empty PATH. The run
exposed two defects: System Info (and the Window menu reason) still described
single-instance reuse as unimplemented, and a failed Help Contents launch
produced no visible error. Both are fixed in this branch with targeted tests.

| Artifact | Task | Observation |
|---|---|---|
| `548-system-info-live.png` | P2-11 | System Info from the live connection: app 0.1.0, server ForceCraft/LINUX26X86_64/0.1.0, address, user, workspace, root source, connection/TLS, settings/ticket/trust paths, OS, language, credential state and reply age. The single-instance row now describes the Unix focus socket. |
| `549-help-menu-live.png` | P2-11 | Help menu: System Info (Ctrl+I), Debugging Info, What's New, Help Contents / Documentation, disabled Online Help/Support/Message of the Day with reasons, local update placeholder, Notifications and About. |
| `550-debugging-info-live.png` | P2-11 | Debugging Info: live connection, idle job, six open tabs, notification/error counts, recent `user-files`/`user-have`/`user-opened`/`user-info` timings, no errors, the last 20 log lines and the redacted settings keys. |
| `551-whats-new-live.png` | P2-11 | Local What's New: ForceCraft 0.1.0, the six shipped entries, non-authoritative notice, "Core / network feed: not available" and the local update placeholder. |
| `552-about-live.png` | P2-11 | About ForceCraft: logo, Version 0.1.0, clean-room description, copyright and Rev. ForceCraft/0.1.0 matching the other Help tabs. |
| `553-html-api-help-live.png` | P2-11 | HTML API Help: supported subset, disabled-by-design scripts/API/windows/actions/remote schemes/images/stylesheets/frames/plugins/network, post-action reason and the 256 KiB/5000-line limits that match the constants. |
| `554-help-contents-opened.png` | P2-11 | Help Contents resolved the local README and handed the absolute path to the logging `xdg-open`; the Log names the same path and no network target was used. |
| `555-system-info-no-connection.png` | P2-11 | No connection: server version/uptime are explicitly unavailable, the info reply is "not read yet", the state is "disconnected (link lost)" and the root comes from the cwd fallback. |
| `556-debugging-info-empty.png` | P2-11 | No connection: two failed commands (`user-info`, `user-clients -h`), their Connection refused errors and the two matching log lines; no successful connection is fabricated. |
| [`557-live-help-surface.txt`](557-live-help-surface.txt) | P2-11 | Environment, build hashes, seed, per-frame observations, clipboard/report excerpts, both defects and fixes, tests, checks and residual limits. |
| [`system-info-before-fix.png`](system-info-before-fix.png) | P2-11 | Support frame: the pre-fix System Info row claimed single-instance reuse was not implemented. |
| [`help-contents-no-opener.png`](help-contents-no-opener.png) | P2-11 | Support frame: with no `xdg-open` the Log now shows the red "Could not open ...README.md: No such file or directory (os error 2)" line instead of a silent failure. |

## OS integration live check (2026-12-06)

A disposable loopback server on 127.0.0.1:19395 held a four-file workspace.
The live debug GUI exercised Open With with an argv/cwd-logging target
program, persisted a per-extension association and default, reused it through
the Files-row context menu, opened a file and its containing folder through a
PATH-first system-opener stub, and checked the explicit OS-registration
limits. Single-instance reuse was checked with a second launch, a stale
socket, a competing focused window and a command-line path argument. Three
defects were fixed: Open failed on synced depot rows before the client spec
loaded (and failed silently), Files-row context Open With was disabled, and
the dialog repeated a stale "single-instance not implemented" claim.

| Artifact | Task | Observation |
|---|---|---|
| `558-gui-open-with-before-fix.png` | P2-12 | Defect frame: Open With for `note.txt` says "Single-instance reuse is not implemented: this app has no IPC listener"; the Unix socket implementation and the P2 status say otherwise. |
| `559-gui-context-open-with-disabled.png` | P2-12 | Defect frame: the Files-row context menu for a synced `pixel.bin` shows `Open With...` greyed out although the local file exists. |
| `560-gui-open-with-after-fix.png` | P2-12 | After the fix: target `/tmp/opencode/fc-295/ws/src/note.txt`, file with `.txt` association key, remembered program/arguments, `Remember this program for .txt`, `Set as default for .txt`, the in-app OS-association limit and the corrected Unix single-instance note. |
| `561-gui-manage-associations.png` | P2-12 | Manage Associations after restart: `.txt` -> `/tmp/opencode/fc-295/bin/fake-editor [default]`, args `"%f" --folder "%d"`, default-on-open checked, Save/Remove/Set Default/Clear Default/Reset All and the in-app-only scope note. |
| `562-gui-context-open-with-after-fix.png` | P2-12 | After the fix the same Files-row context entry is enabled and opens Open With on `/tmp/opencode/fc-295/ws/src/note.txt`; no depot-only rejection. |
| `563-gui-open-missing-visible.png` | P2-12 | Failure path: with `docs/readme.md` removed locally, File > Open writes the red Log line `open: File is not available locally: /tmp/opencode/fc-295/ws/docs/readme.md`; the missing Size cell stays empty. |
| `564-gui-os-association-disabled.png` | P2-12 | File menu: `Register File Associations with the OS...` is disabled; Open With/Manage Associations state that only the in-app extension map is stored. |
| [`565-xdg-open-fallback.txt`](565-xdg-open-fallback.txt) | P2-12 | System-opener dispatch log: Open sends the local file `/tmp/opencode/fc-295/ws/docs/readme.md`; Show In > File Browser sends the folder `/tmp/opencode/fc-295/ws/docs`; no shell is involved. |
| [`566-single-instance.txt`](566-single-instance.txt) | P2-12 | Second launch exits 0 in 2-3 ms with one process/window; stale socket is replaced by a 0600 Unix socket and a new window; a competing focused window keeps focus and ForceCraft gets `_NET_WM_STATE_DEMANDS_ATTENTION`; a CLI path is ignored. |
| [`567-live-os-integration.txt`](567-live-os-integration.txt) | P2-12 | Environment, build hashes, seed, launch argv/cwd, association settings, the three fixes and their four tests, checks, [PENDING] OS registration/path forwarding/macOS/Windows items and residual limits. |

## Context menus, double-click and drop live check (2026-12-06)

A disposable loopback server held a four-file depot, a numbered pending
changelist with two files, a second workspace and a stream depot with a
mainline and a development child. The live debug GUI opened the file, folder,
pending-changelist, stream and workspace context menus, proved that each action
followed the clicked object, exercised the default pending-row double-click and
a persisted Preview mapping for file rows, and dropped an untracked local file
through the documented hook. Three defects were fixed: dialogs that extended
under the Log panel lost their action-row clicks, the Files details pane used
the unsorted row model, and a Preview double-click loaded content without
selecting the Preview tab. Internal file-on-file drag remains `[PENDING]`.

| Artifact | Task | Observation |
|---|---|---|
| `568-gui-file-context.png` | P2-13 | File row context menu for `util.rs`, titled by its `Refresh 'util.rs'` entry; tracked-only entries `Mark for Add...` and `Delete Local File` are disabled, while Check Out, Rename/Move, Change Filetype, Diff, Revision Graph and Time-lapse are enabled. |
| `569-gui-file-properties-target.png` | P2-13 | `File Properties...` from that menu opens "File Properties: util.rs" with Depot path `//depot/src/util.rs`, head #1 and file size 13, proving the action followed the right-clicked row. |
| `570-gui-folder-context.png` | P2-13 | Tree folder `src` menu: file actions, Check Out, Rename/Move, Merge/Integrate Files..., Copy Files..., Branch File..., Undo Changes..., Clean... and Tag with Label... are disabled; Folder History, Diff Files Against..., Find File..., New Folder... and Refresh 'src' remain enabled. |
| `571-gui-folder-history-target.png` | P2-13 | Folder History from that menu opens "History of Folder: //depot/src"; the Log shows `user-filelog -m 200 //depot/src/...` and the returned changes 1 and 2. |
| `572-gui-pending-context.png` | P2-13 | Pending changelist `3` menu names change 3 in View/Edit/Delete Pending Changelist, keeps Submit... enabled, and disables Resolve/Move/Shelve/Unshelve/Delete Shelved/Remove All Jobs with their reasons. |
| `573-gui-pending-editor-target.png` | P2-13 | View Pending Changelist '3' opens "Pending Changelist: 3" with both files, the scrollable body and the Save/New Numbered/Delete/Cancel row above the Log panel after the geometry fix; Cancel closes it. |
| `574-gui-stream-context.png` | P2-13 | Stream `//streams/dev` menu shows View Stream, Work in this Stream..., New/Edit/Delete/Merge/Copy/Populate/Unload entries and disables cross-stream file operations, stream resolve, stream history and the stream revision graph with explicit reasons. |
| `575-gui-stream-view-target.png` | P2-13 | View Stream from that menu opens "Stream Spec: //streams/dev" with Parent `//streams/main`, Type development and the seeded description. |
| `576-gui-workspace-context.png` | P2-13 | Workspace menu for the non-current `probe-ws` row lists View/Switch/Get Revision/New/Clone/Edit/Rename/Delete/Unload/Open Unloaded/Refresh entries for `probe-ws`. |
| [`context-workspace-view-target.png`](context-workspace-view-target.png) | P2-13 | Support frame: View Workspace 'probe-ws' opens "Workspace: probe-ws" with Client `probe-ws` and Root `/tmp/opencode/fc-296/probe`, not the current accept-ws. |
| [`context-doubleclick-preview.png`](context-doubleclick-preview.png) | P2-13 | Support frame: with `ui.doubleclick.v1.filerow=preview`, double-clicking `util.rs` selects the Preview tab and renders "util.rs workspace" with the line "util pending". |
| [`context-prefs-doubleclick.png`](context-prefs-doubleclick.png) | P2-13 | Support frame: Double Click preferences show File row = Preview and spell out the unavailable actions below every object type, e.g. Preview/Diff/History/Properties are not available for folders or streams. |
| [`context-drag-drop.png`](context-drag-drop.png) | P2-13 | Support frame: a local drop of untracked `ws/src/drop-new.txt` logs `//depot/src/drop-new.txt#1 - add default change (text)` and the default changelist grows to two files. |
| [`context-prefs-dragdrop.png`](context-prefs-dragdrop.png) | P2-13 | Support frame: Drag and Drop preferences keep local file drop enabled and disable the three internal gestures with the click-only hit-testing explanation. |
| [`context-prefs-contextmenus.png`](context-prefs-contextmenus.png) | P2-13 | Support frame: Context Menus preferences list the ordered per-object items, visibility toggles, move controls and the live preview for Tree file. |
| [`context-pending-editor-before-fix.png`](context-pending-editor-before-fix.png) | P2-13 | Support frame: before the fix the pending editor extended under the Log panel; its Save/Cancel row painted there and the panel swallowed the clicks. |
| [`context-submit-editor-after-fix.png`](context-submit-editor-after-fix.png) | P2-13 | Support frame: after the fix Submit Changelist: 3 fits above the Log panel, keeps its scrollable body and leaves Save/Submit/Cancel clickable. |
| [`context-file-details-before-fix.png`](context-file-details-before-fix.png) | P2-13 | Support frame: before the fix a sorted Files view highlighted util.rs while Details rendered pixel.png because the pane used the unsorted row model. |
| [`577-live-context-menus.txt`](577-live-context-menus.txt) | P2-13 | Environment, binary hashes, seed, per-menu observations and disabled reasons, double-click and drop steps, the three fixes and tests, checks and residual limits. |

## Update check and analytics policy live check (2026-12-06)

A disposable loopback server on 127.0.0.1:18693 held two depot files in change
1. The live debug GUI on a private kwin_wayland Xwayland display opened
Preferences -> Connections, clicked the disabled update toggle, opened Help ->
Check for Updates (local placeholder), read the dashboard notice and the
Notification Center row, opened What's New, killed and relaunched the client,
and repeated the controls. The run exposed one policy defect: the "unavailable"
reasons existed only as disabled-widget tooltips, which egui never displays, so
the controls were disabled without a reachable reason. The page now draws both
reasons as text. A network trace over the whole session shows the only TCP
peer was the configured loopback server.

| Artifact | Task | Observation |
|---|---|---|
| `578-gui-pref-update-analytics-before-fix.png` | P2-10 | Pre-fix Connections page: both toggles greyed and unchecked; no reason text is visible. |
| `579-gui-pref-update-hover-no-reason-before-fix.png` | P2-10 | Defect frame: pointer parked on the disabled update control; no tooltip or reason appears because egui does not report hover for disabled widgets. |
| `580-gui-pref-update-analytics-reasons-after-fix.png` | P2-10 | After the fix: both disabled controls carry their explicit "no service or endpoint" reasons as visible text. |
| `581-gui-pref-update-analytics-after-restart.png` | P2-10 | After kill/relaunch and reconnect: both controls still off and disabled with the same reasons; nothing is persisted or re-enabled. |
| `582-gui-help-menu-update-placeholder.png` | P2-10 | Help menu: local update placeholder; online help/support/MOTD disabled with reasons; no version claim. |
| `583-gui-dashboard-update-placeholder.png` | P2-10 | Dashboard after the update action: local-placeholder note naming no service, no contact and no version; MOTD/What's New/update notices. |
| `584-gui-notification-update-placeholder.png` | P2-10 | Notification Center: one unread informational update notice with the no-service body and "Open update notice" action. |
| `585-gui-whats-new-local.png` | P2-10 | What's New renders the six shipped entries and states that no core or network feed exists. |
| [`586-gui-update-analytics-network-trace.txt`](586-gui-update-analytics-network-trace.txt) | P2-10 | strace network trace (only 127.0.0.1:18693 over TCP), settings grep (no endpoint/toggle keys), binary URL scan and hashes. |
| [`587-live-update-analytics-policy.txt`](587-live-update-analytics-policy.txt) | P2-10 | Environment, build hashes, seed, per-step observations, the tooltip defect and its fix/test, checks, [PENDING] update/analytics/MOTD items and residual limits. |
## Theme live check — Light/Dark/System (2026-12-06)

A disposable loopback server on 127.0.0.1:17993 served a two-file workspace.
The live debug GUI opened Preferences → Display, switched the application
colour scheme through the combo without restarting, watched the persisted
`ui.display.theme` value change with each choice, and was closed and relaunched
to confirm the last choice survived. System mode was also started with
`GTK_THEME=Adwaita:light` and `:dark`; on a host with no detectable platform
signal it painted the documented Dark fallback.

| Artifact | Task | Observation |
|---|---|---|
| [`588-gui-theme-dark-main.png`](588-gui-theme-dark-main.png) | P2-7 | Historical Dark palette on the live Files view: the saved default opens with the same dark panels and light ink. |
| [`589-gui-theme-light-main.png`](589-gui-theme-light-main.png) | P2-7 | Light palette: pale panels, dark ink, dark-tinted monochrome icons and readable live rows. |
| [`590-gui-theme-display-dark.png`](590-gui-theme-display-dark.png) | P2-7 | Display page with Dark selected. |
| [`591-gui-theme-display-light.png`](591-gui-theme-display-light.png) | P2-7 | Display page with Light selected; the control says the change applies immediately. |
| [`592-gui-theme-display-light-selected-live.png`](592-gui-theme-display-light-selected-live.png) | P2-7 | Same process after a live click on Light: the window repaints light, the combo reads Light and the settings file becomes `ui.display.theme=light`. |
| [`593-gui-theme-display-dark-selected-live.png`](593-gui-theme-display-dark-selected-live.png) | P2-7 | Same process after a live click on Dark: the window repaints dark and the key becomes `dark`. |
| [`594-gui-theme-display-system-selected-live.png`](594-gui-theme-display-system-selected-live.png) | P2-7 | Same process after a live click on System: the combo reads System and, with no platform signal, the documented Dark fallback paints; the key becomes `system`. |
| [`595-gui-theme-system-light.png`](595-gui-theme-system-light.png) | P2-7 | System mode with `GTK_THEME=Adwaita:light` follows the detectable platform preference and paints light. |
| [`596-gui-theme-system-dark.png`](596-gui-theme-system-dark.png) | P2-7 | System mode with `GTK_THEME=Adwaita:dark` paints dark. |
| [`597-gui-theme-relaunch-light.png`](597-gui-theme-relaunch-light.png) | P2-7 | After the live Light choice was persisted and the window closed, a relaunch with no theme override starts light. |
| [`live-gui-theme.txt`](live-gui-theme.txt) | P2-7 | Environment, build commit, live click sequence, settings excerpt, frames, checks, focused tests and [PENDING] icon/font/count residual. |

## Theme palette live re-verification — main views, dialogs, details, diff/TLV (issue #290, 2026-12-06)

A fresh disposable loopback server on 127.0.0.1:19641 held a three-revision
`//depot/src/main.rs`, a pending workspace edit in `src/lib.rs` and a pending
`docs/notes.txt` add. The GUI ran from this worktree on a private nested
kwin_wayland Xwayland display at 1600x1000 with isolated settings and socket.
Dark and Light were captured on the same live state; a single process then
painted Dark, Light and System without a restart, and a relaunch from the
persisted Light choice started light. The nested compositor dropped XTest
pointer/keyboard events, so the live step invoked the combo handler's own
`apply_theme` call under gdb (the same call a click makes); the prior 588-597
run records real combo clicks. Icon scaling, the app/content/log font pickers
and the detail-tab item-count toggle are still inert and keep P2-7 partial.

| Artifact | Task | Observation |
|---|---|---|
| [`676-gui-theme-dark-main.png`](676-gui-theme-dark-main.png) | P2-7 | Dark Files view with the depot tree, live rows, active tab, details strip and log strip; tree/folder selection and focus remain distinguishable. |
| [`677-gui-theme-light-main.png`](677-gui-theme-light-main.png) | P2-7 | The same Files view in Light: pale panes, dark ink, dark-tinted monochrome icons and readable rows; text/selection contrast measures about 12:1. |
| [`678-gui-theme-dark-details.png`](678-gui-theme-dark-details.png) | P2-7 | Dark file details for `//depot/src/lib.rs` after a depot folder selection: workspace/depot paths, revision, date, size, type and filetype. |
| [`679-gui-theme-light-details.png`](679-gui-theme-light-details.png) | P2-7 | The same details pane in Light; labels, values and the Details tab accent stay readable on the pale panel. |
| [`680-gui-theme-dark-dialog.png`](680-gui-theme-dark-dialog.png) | P2-7 | Display preferences in Dark: Application color scheme = Dark, icon-scale row, item-count checkbox, disabled language/charset fields and dialog buttons. |
| [`681-gui-theme-light-dialog.png`](681-gui-theme-light-dialog.png) | P2-7 | The same Display dialog in Light: pale dialog frame, dark labels, readable disabled fields and Light selected. |
| [`682-gui-theme-dark-diff-tlv.png`](682-gui-theme-dark-diff-tlv.png) | P2-7 | Composite of two raw frames: dark Diff with +5/-1 add/remove accents, then dark Time-lapse View with age-tinted line numbers and legend. |
| [`683-gui-theme-light-diff-tlv.png`](683-gui-theme-light-diff-tlv.png) | P2-7 | The same Diff and Time-lapse View in Light: darkened add/remove ink, pale green/red chunk backgrounds and visibly darkened TLV age accents. |
| [`684-gui-theme-live-switch.png`](684-gui-theme-live-switch.png) | P2-7 | Composite of four raw frames from one process: Dark, Light, System with prefer-light and System with prefer-dark; the combo follows Dark/Light/System/System without a restart. |
| [`685-live-gui-theme.txt`](685-live-gui-theme.txt) | P2-7 | Environment, build hashes, one-process switch, gsettings detection, relaunch and settings excerpt, per-view observations, checks and the `[PENDING]` icon/font/item-count residual. |
| [`fonts-page-inert.png`](fonts-page-inert.png) | P2-7 | Supporting frame: Fonts page with static family/style/size combos and the "next time you start" note; no app/content/log font is applied. |

## Stream workspace defaults — live CLI check (2026-12-06)

A disposable loopback server created a `stream` depot at `//streams/1` and the
server's default mainline `//streams/main`. The `fcc` workspace save named that
stream with a hand-written `//depot/...` view. The client read the stream spec,
replaced the view with the stream mapping, and the server read-back retained
both the view and the association.

| Artifact | Task | Observation |
|---|---|---|
| [`598-stream-workspace-view.txt`](598-stream-workspace-view.txt) | #161 S3 | `client -o` after the save shows `View: //streams/main/... //stream-ws/...` and `Stream: //streams/main`; the old view is gone. |
| [`599-stream-workspace-invalid.txt`](599-stream-workspace-invalid.txt) | #161 S3 | A non-stream workspace keeps `//depot/... //plain-ws/...` and no `Stream:`; missing `//streams/absent` and malformed `not-a-stream` both exit 1 with no workspace stored. |

## CLI/GUI stream creation parity live check (2026-12-06)

A disposable loopback server on 127.0.0.1:18964 held a stream depot `streams`
with `StreamDepth //streams/1`, mainline `//streams/main`, development child
`//streams/dev`, and two mainline files. The terminal client created one child
with `stream -o -t development -P //streams/dev`, and the live desktop client
created a sibling through Streams -> Create New Stream from `//streams/dev`.
Both then edited Description, populated from the development parent, unloaded
and reloaded, and deleted their leaf. The read-back specs matched in parent,
type, description, owner, options, parent view, path rules and depth; only the
operator-chosen stream name and its derived short `Name` differed. One desktop
defect was fixed: the child candidate was one level below its parent
(`<parent>/newstream`), which the server refuses because parent and child must
share the depot depth. The candidate now stays at the parent's component count
and a new stream's `Name` follows the `Stream` path, using the shared
`forcecraft_client::stream` helpers. Focused parity tests cover that render.

| Artifact | Task | Observation |
|---|---|---|
| [`600-cli-child-create.txt`](600-cli-child-create.txt) | S6 #164 | CLI template with `-t development -P //streams/dev`, save, read-back, and the normalized comparison with the GUI child: parent `//streams/dev`, type development, description "Created by accept.", owner accept, options `allsubmit unlocked toparent fromparent mergedown`, ParentView inherit, paths `share ...`, depth 1. Only Stream/Name differ by the chosen name. |
| `601-gui-child-create.png` | S6 #164 | Top: the desktop child editor proposes `//streams/newstream` (sibling depth), prefills Parent `//streams/dev`, Type development and updates Name to `gui-child` as the target is typed. Bottom: Create saved it and the Streams list plus Log show `//streams/gui-child`. |
| [`602-cli-child-edit.txt`](602-cli-child-edit.txt) | S6 #164 | CLI `stream -o` -> change only Description -> `stream -i`; the read-back keeps parent, type, owner, options, ParentView, paths and depth. The GUI read-back for the matching edit is included. |
| `603-gui-child-edit.png` | S6 #164 | Top: Edit Stream `//streams/gui-child` with only Description changed. Bottom: after Save the Log reports `Stream '//streams/gui-child' saved.` and the list retains parent `//streams/dev` and type development. |
| [`604-stream-populate-parity.txt`](604-stream-populate-parity.txt) | S6 #164 | CLI populated dev (change 8), then `//streams/cli-child` (change 9); `describe` shows the two branch records. GUI populate created change 10 with the same two branch records for `//streams/gui-child`. Both used the parent-to-child `-r` direction. |
| `605-gui-populate.png` | S6 #164 | Top: Populate Stream for `//streams/gui-child`, Source `//streams/dev`, Target `//streams/gui-child`, `-r` checked. Bottom: the live Log reports `2 files branched (change 10).` and the refresh. |
| [`606-cli-unload-reload-delete.txt`](606-cli-unload-reload-delete.txt) | S6 #164 | CLI unload archived the child with owner/date/type/parent/description intact; `fcc unloaded` listed it, `reload` restored it and emptied the unloaded list, and `stream -d` removed the leaf while dev and main stayed. |
| `607-gui-unload-reload-delete.png` | S6 #164 | Three live frames: the Unloaded surface lists Stream `//streams/gui-child`; after Reload the Log reports `Stream '//streams/gui-child' reloaded.` and the list regains it; after Delete the Log reports `Stream '//streams/gui-child' deleted.` and only dev/main remain. |

## Server strict WAL durability (2026-12-06)

A disposable loopback server ran with `FORCECRAFT_STRICT_WAL=1`, accepted one
submitted file and was killed with SIGKILL immediately after the submit ACK.
The restarted server loaded the change and `print -q` matched the submitted
bytes. The record also lists the committed SQLite journal/synchronous state,
the focused strict-WAL tests and the remaining in-memory rollback limit. This
is server write-path evidence, not a GUI frame run.

| Artifact | Task | Observation |
|---|---|---|
| [`608-strict-wal-sigkill.txt`](608-strict-wal-sigkill.txt) | #210 | Opt-in flag, SIGKILL/restart procedure, strict-mode startup logs, `wal`/`FULL` pragmas, `//depot/seed.txt#1` read-back, focused tests, checks and residual limits. |
| [`609-strict-wal-live-counter.txt`](609-strict-wal-live-counter.txt) | #210 | Several live mutating commands under strict mode; the admission line reports `strict_commits=4` and the second revision is listed. |

## Stream populate and import — live CLI check (2026-12-06)

A disposable loopback server on 127.0.0.1:18762 started on an empty root. A
`stream` depot and its default `//streams/main` mainline were created, a
workspace was saved against that stream, and a two-file local tree was copied
under the workspace root. `add` and `submit` stored both files in the stream,
and `files`/`print` read them back. A development child `//streams/dev` was
then previewed and populated with `populate -r -S`; the parent files appeared
as branch revisions and the child spec kept `//streams/main` as its parent. A
populate from an absent depot path reported `No files to populate.` and left
the change list unchanged. A second child was given one sparse file with
`-m 1`; a full populate then reported the existing target and exited 1 without
adding a file, change or archive body.

| Artifact | Task | Observation |
|---|---|---|
| [`610-stream-import-local-tree.txt`](610-stream-import-local-tree.txt) | #162 S4 | The local tree was added and submitted through a workspace mapped to `//streams/main`; `files` and `print` returned both files with the submitted change. |
| [`611-stream-populate-child.txt`](611-stream-populate-child.txt) | #162 S4 | A preview reported `2 files branched.` with no stored change; `populate -r -S //streams/dev` stored change 4 and `print` returned the branch revision. |
| [`612-stream-populate-missing-source.txt`](612-stream-populate-missing-source.txt) | #162 S4 | `populate //depot/absent/... //streams/main/...` printed `No files to populate.` and exited 1; the before/after change lists are identical. |
| [`613-stream-populate-conflict-no-partial.txt`](613-stream-populate-conflict-no-partial.txt) | #162 S4 | After a one-file sparse populate, the full populate reported `Can't populate target path when files already exist.` and exited 1; the change list gained nothing and the archive tree held only the sparse file. |
| [`614-stream-populate-checks.txt`](614-stream-populate-checks.txt) | #162 S4 | Targeted server tests, the bin test suite, `cargo check` and the original-prose check for this branch. |

The live client printed the child print line together with the mainline line
because `print` also matches the same basename in another stream; the branch
revision and archive body are the evidence for the populated child. The
conflict path was exercised with a real target file rather than a synthetic
failure, and the archive-write rollback is covered by a unit test.

## Repository and DVCS command surface — live CLI check (2026-12-06)

A disposable loopback server on 127.0.0.1:18504 started on an empty root with
`FORCECRAFT_SUPERUSER=accept`. The super-user account created, read, listed and
deleted a repository specification through the supported `user-repo` and
`user-repos` commands. Graph log and rev-list were queried against the new bare
repository and against a missing name, so the read path and its server errors
are both shown. `fetch`, `clone` and `init` were refused locally with reasons
before any connection; the missing-remote and supplied-remote fetch forms are
recorded separately. The GUI has no transfer dialog, and its Repos details pane
states that only repo specs are supported.

| Artifact | Task | Observation |
|---|---|---|
| [`615-dvcs-repo-create-and-list.txt`](615-dvcs-repo-create-and-list.txt) | #303 | `repo -i` saved `//depot/repo/live303`; `repos` listed it and `repo -o` returned the stored form. |
| [`616-dvcs-graph-read.txt`](616-dvcs-graph-read.txt) | #303 | `graph log`/`rev-list` reported the missing default ref on the new repo, and a missing repo returned `Repo ... doesn't exist.` |
| [`617-dvcs-transfer-refusals.txt`](617-dvcs-transfer-refusals.txt) | #303 | `fetch` with and without a remote, `clone` and `init` failed locally with exit 1 and created no workspace or record. |
| [`618-dvcs-invalid-repo.txt`](618-dvcs-invalid-repo.txt) | #303 | Relative and one-component names plus a bare `repo -d` were rejected with the accepted shape. |
| [`619-dvcs-repo-delete.txt`](619-dvcs-repo-delete.txt) | #303 | The test repository was deleted and the following `repos` listing was empty. |
| [`620-dvcs-help-and-checks.txt`](620-dvcs-help-and-checks.txt) | #303 | The help subset and command notes, client tests, `cargo check` and the original-prose check. |

## Live desktop DVCS subset — GUI and CLI check (2026-12-06)

A disposable loopback server on 127.0.0.1:18888 with super-user `accept` and a
private nested `kwin_wayland` Xwayland display :1 ran the desktop client. The
Repos tab started empty, a `New Repo Spec` template was opened through
File > New > Repo, `//depot/repo/live288` was created from the GUI and the list
refreshed from `user-repos`. Selecting the row and opening it with a
double-click read the stored spec back through `user-repo -o`. A disposable
seed repository pushed two commits into the server's bare
`graph/depot/repo/live288.git`; `fcc graph log` and `graph rev-list` returned
them, while a missing name stayed a server error. `init`, `clone` and `fetch`
failed locally with exit 1 and created no workspace; `push` and `pull` refused
with the replica-replication messages. No GUI menu or toolbar offers a
transfer command, and the Repos details note names clone/fetch/push as
unsupported.

The run found two GUI defects. An unsafe repo name such as `//depot//bad` was
accepted inline because the GUI only counted components; it now uses the same
empty/current/parent/backslash/colon/NUL component rule as `fcc` and the
server. The Repos DVCS note was painted at x=1680 in the default 789 px details
strip and was invisible; secondary detail fields now stack under the primary
fields when the strip is too narrow. `cargo test -p forcecraft-gui` covers both
with `repo_names_follow_the_cli_component_rule` and
`details_notes_stack_when_the_default_pane_is_too_narrow`.

| Artifact | Task | Observation |
|---|---|---|
| [`621-gui-repos-empty.png`](621-gui-repos-empty.png) | #288 | The Repos tab is empty before any spec, and the shell offers only the File/Edit/Search/View/Actions/Connection/Tools/Window/Help menus and normal toolbar commands. |
| [`622-gui-repo-new-template.png`](622-gui-repo-new-template.png) | #288 | File > New > Repo opened the server template `//depot/repo/newrepo` with Owner, Created, Description, Options and DefaultBranch fields and only Create/Cancel/Delete actions. |
| [`623-gui-repos-list.png`](623-gui-repos-list.png) | #288 | The GUI-created `//depot/repo/live288` appears with owner `accept`, the creation time and `lfs`; the Log records `Repo //depot/repo/live288 saved.` and the matching `user-repos` row. |
| [`624-gui-repo-details-dvcs.png`](624-gui-repo-details-dvcs.png) | #288 | The selected row's details pane shows the stored fields and the visible note `repo specs only; clone/fetch/push unsupported`. |
| [`625-gui-repo-invalid.png`](625-gui-repo-invalid.png) | #288 | `//depot//bad` is refused inline with the safe-component message and Create does not send a save. |
| [`626-gui-repo-open-spec.png`](626-gui-repo-open-spec.png) | #288 | Double-clicking the row loaded `Repo Spec: //depot/repo/live288` from `user-repo -o`; Repo, Owner, Created, Description, Options and DefaultBranch match the CLI read. |
| [`627-dvcs-graph-read.txt`](627-dvcs-graph-read.txt) | #288 | `graph log` and `graph rev-list` returned the two seeded commits; a missing repository returned `Repo '//depot/repo/missing' doesn't exist.`; `cat-file -t` returned `blob`. |
| [`628-dvcs-transfer-refusals.txt`](628-dvcs-transfer-refusals.txt) | #288 | `init`, `clone`, `fetch` (no remote) and `fetch <remote>` exited 1 with local reasons, wrote only stderr and created no checkout or repository record. |
| [`629-dvcs-replica-push-pull.txt`](629-dvcs-replica-push-pull.txt) | #288 | `push`/`push <address>` reported the unconfigured service and `pull` reported replica-only; the graph read was unchanged. |
| [`630-live-dvcs-gui.txt`](630-live-dvcs-gui.txt) | #288 | Records the build hashes, menu audit (no clone/fetch/push), Git References reason, CLI/GUI repo-name parity and the remaining unsupported scope. |

Support frames: [`gui-file-new-menu.png`](gui-file-new-menu.png),
[`gui-connection-menu.png`](gui-connection-menu.png),
[`gui-gitrefs-unsupported.png`](gui-gitrefs-unsupported.png),
[`gui-repo-new-filled.png`](gui-repo-new-filled.png) and
[`repo-details-dvcs-before-fix.png`](repo-details-dvcs-before-fix.png). The
before-fix frame shows the note was absent from the default details strip. The
GUI has no repository-history surface; graph log/rev-list remain `fcc` reads
under the #303 subset. Clone, fetch and push remain `[PENDING]`, so P2-5 is not
Done.

## Native administration panel (issue #302, 2026-12-06)

The desktop no longer offers a disabled reference admin-tool entry. Tools >
Administration opens a native, read-only panel whose sections map to the same
server commands the `fcc` CLI sends. No separate administration process is
started and the panel states that no such tool exists.

Live run: `forcecraft-gui` SHA-256 `748d090f…` on branch `issue/302-gui-admin`
at base `e912347`, against a disposable loopback server on 127.0.0.1:19302
(root `/tmp/opencode/fc-302/root`, `FORCECRAFT_SUPERUSER=admin`). Private nested
`kwin_wayland` Xwayland display :1, 1600x1000; isolated settings and instance
socket; built-in PPM screenshot hook and ImageMagick conversion. Seed: user
`alice`, group `ops`, three protection rules, one trigger, two quota rows and
the workspaces `accept-ws`/`alice-ws`. A second run used the ordinary account
`alice` to capture the server's permission refusal.

| Artifact | Task | Observation |
|---|---|---|
| [`631-gui-admin-server.png`](631-gui-admin-server.png) | #302 | Server tab: live version, root, transport, replica mode, uptime, store counts and admission counters match `fcc admin sysinfo`; the intro says ForceCraft launches no separate administration tool and the section names the super-user limit. |
| [`632-gui-admin-quotas.png`](632-gui-admin-quotas.png) | #302 | Quotas tab: the user and depot rows plus the defaults line match `fcc admin quota --list`. |
| [`633-gui-admin-protections.png`](633-gui-admin-protections.png) | #302 | Protections tab: the three live rules match `fcc protects`. |
| [`634-gui-admin-users.png`](634-gui-admin-users.png) | #302 | Users tab: both accounts with email, full name and access date. |
| [`635-gui-admin-groups.png`](635-gui-admin-groups.png) | #302 | Groups tab: the live group list shows `ops`. |
| [`636-gui-admin-triggers.png`](636-gui-admin-triggers.png) | #302 | Triggers tab: the stored trigger table and its original spec help block. |
| [`637-gui-admin-configuration.png`](637-gui-admin-configuration.png) | #302 | Configuration tab: the five `P4ROOT`/`P4PORT`/`P4JOURNAL`/`P4LOG`/`server` lines match `fcc configure show`. |
| [`638-gui-admin-non-super.png`](638-gui-admin-non-super.png) | #302 | Ordinary account `alice`: the Server tab shows the server's exact `You don't have permission for this operation.` in red instead of data. |
| [`639-gui-admin-diagnostics.txt`](639-gui-admin-diagnostics.txt) | #302 | Copy Diagnostics payload from the live server section: every section command, `Not read` for unfetched sections, the super-user note and all five unavailable-change reasons with their CLI forms. |
| [`640-live-admin-gui.txt`](640-live-admin-gui.txt) | #302 | Build hashes, environment, seed/read-back commands, per-record observations and the read-only scope. |

The panel lists quota, protections, trigger, server-configuration and
server-lifecycle writes as unavailable with the real CLI form and the reason
the desktop does not run them; users and groups link to the existing spec
editors. Only one section is fetched at a time, the copy report applies the
shared defensive redaction (which also hides `auth_failures` because the key
contains "auth"), and only Linux X11/Xwayland was exercised.

## Administration live re-verification (issue #289, 2026-12-06)

Independent re-run of the P2-6 acceptance on the merged administration surface.
`forcecraft-gui` SHA-256 `bc1f09c4…`, `forcecraft` `f8cf3af2…` and `fcc`
`b82c6ed7…`, from `issue/289-gui-admin-verify` at base `21f0e80`, against a
disposable loopback server on 127.0.0.1:19489 (root
`/tmp/opencode/fc-289/root`, `FORCECRAFT_SUPERUSER=admin`). Private nested
`kwin_wayland` virtual frame 1600x1000 with Xwayland :1; isolated settings and
instance sockets; built-in PPM screenshot hook and ImageMagick conversion.
Seed: user `alice` (ordinary), group `ops`, three protection rules, one
trigger, two quota rows, the workspaces `accept-ws`/`alice-ws` and one
submitted depot file.

A loopback proxy logged every byte for one GUI session per section. Extracted
functions were `user-admin sysinfo`, `user-admin quota --list`,
`user-protects`, `user-users`, `user-groups`, `user-triggers` and
`user-configure show`; each session issued one administration read and no
write function (support file `admin-command-trace.txt`). An `execve` trace over
a live administration session contains only the GUI and the `gsettings` theme
probe, so no separate administration tool starts (`admin-exec-trace.txt`).

| Artifact | Task | Observation |
|---|---|---|
| [`656-gui-admin-server.png`](656-gui-admin-server.png) | #289 | Server tab: live version, root, transport, replica mode, uptime, store counts and admission counters match `fcc admin sysinfo`; the intro says no separate administration tool is launched. |
| [`657-gui-admin-quotas.png`](657-gui-admin-quotas.png) | #289 | Quotas tab: the user and depot rows plus the defaults line match `fcc admin quota --list`. |
| [`658-gui-admin-protections.png`](658-gui-admin-protections.png) | #289 | Protections tab: the three live rules match `fcc protects`. |
| [`659-gui-admin-users.png`](659-gui-admin-users.png) | #289 | Users tab: both accounts with email, full name and access date. |
| [`660-gui-admin-groups.png`](660-gui-admin-groups.png) | #289 | Groups tab: the live `ops` group. |
| [`661-gui-admin-triggers.png`](661-gui-admin-triggers.png) | #289 | Triggers tab: the stored trigger table and its spec help block. |
| [`662-gui-admin-configuration.png`](662-gui-admin-configuration.png) | #289 | Configuration tab: the five `P4ROOT`/`P4PORT`/`P4JOURNAL`/`P4LOG`/`server` lines match `fcc configure show`. |
| [`663-gui-admin-non-super.png`](663-gui-admin-non-super.png) | #289 | Ordinary account `alice`: the Server tab shows the exact `You don't have permission for this operation.` in red instead of data; `admin-nonsuper-quotas.png` shows the same refusal for Quotas, while `admin-alice-protections.png` shows that the non-super protections read still works. |
| [`664-gui-admin-diagnostics.txt`](664-gui-admin-diagnostics.txt) | #289 | Copy Diagnostics payload: live server fields, every section command, `Not read` for unfetched sections, the super-user note, and all five unavailable-change reasons with their CLI forms; `auth_failures` is `<redacted>`. |
| [`665-live-admin-gui.txt`](665-live-admin-gui.txt) | #289 | Build hashes, environment, seed, CLI read-back, issued-command trace, per-record observations, disabled-write behavior and the read-only scope. |

The disabled quota, protections, trigger, server-configuration and
server-lifecycle writes state the exact CLI form and reason in visible text;
their buttons have no click handler, the proxy trace recorded no write
function, and the session audit log held no write record. No GUI defect was
exposed, so this run changed documentation only. Support artifacts:
`admin-command-trace.txt`, `admin-exec-trace.txt`, `admin-cli-readback.txt`,
`admin-nonsuper-quotas.png` and `admin-alice-protections.png`.

## Fresh-server stream acceptance (issue #166, 2026-12-06)

Disposable loopback server on 127.0.0.1:18766 with root
`/tmp/opencode/fc-s8-166/root`, super user `admin`, and debug `forcecraft`,
`fcc` and `forcecraft-gui` from branch `issue/166-stream-acceptance`. The run
covered depot/mainline creation, a child stream, the stream-aware workspace
view, first submit, populate, unload/reload, leaf deletion and a parent-delete
refusal. The first pass exposed that `stream -d` removed a parent while child
streams still named it; the delete handler now refuses that case (commit
`c8e6e52`).

| Artifact | Task | Observation |
|---|---|---|
| [`641-fresh-server-stream-depot.txt`](641-fresh-server-stream-depot.txt) | #166 S8 | `depot -o -t stream proj`, `depot -i` and `streams` created exactly one mainline `//proj/main`; its spec read back with `Parent: none` and `Paths: share ...`. |
| [`642-fresh-server-child-stream.txt`](642-fresh-server-child-stream.txt) | #166 S8 | The development template and save produced `//proj/dev` with parent `//proj/main` at the same depth, and `streams //proj/...` listed both. |
| [`643-fresh-server-workspace-view.txt`](643-fresh-server-workspace-view.txt) | #166 S8 | Adding `Stream: //proj/dev` replaced the hand-written `//depot/...` view with `//proj/dev/... //proj-dev/...` and a second read-back kept both fields. |
| [`644-fresh-server-seed-submit.txt`](644-fresh-server-seed-submit.txt) | #166 S8 | `sync`, `add`, `submit`, `files`, `print` and `where` succeeded on the child; `print` returned the submitted text and the workspace kept its association. |
| [`645-fresh-server-populate-mainline.txt`](645-fresh-server-populate-mainline.txt) | #166 S8 | A second stream workspace imported two local files into `//proj/main` (change 4) and read them back with `files`. |
| [`646-fresh-server-populate-child.txt`](646-fresh-server-populate-child.txt) | #166 S8 | The release child `//proj/rel` was created, `populate -n` previewed 2 files, the populate branched them in change 6, and a `//proj/rel` workspace synced and read both. |
| [`647-fresh-server-unload-reload.txt`](647-fresh-server-unload-reload.txt) | #166 S8 | `unload -s //proj/rel` removed it from `streams`, `unloaded -s` listed its parent and type, and `reload -s` restored the same record. |
| [`648-fresh-server-stream-delete.txt`](648-fresh-server-stream-delete.txt) | #166 S8 | Deleting `//proj/main` while children existed was refused with the parent named and the list unchanged; deleting both leaves and then the mainline succeeded. The pre-fix run removed the parent and orphaned the children. |
| [`649-fresh-server-gui-streams.png`](649-fresh-server-gui-streams.png) | #166 S8 | The desktop Streams tab showed `//ui/dev` (development, parent `//ui/main`) and `//ui/main` (mainline), matching `fcc streams //ui/...` on the same server. |
| [`650-fresh-server-acceptance-summary.txt`](650-fresh-server-acceptance-summary.txt) | #166 S8 | Environment, sequence, failure/fix, GUI capture command, checks and residual for the run. |

The CLI is the acceptance gate; the GUI read-back confirms the same server
state in the stream list. GUI create/edit and CLI/GUI creation parity stay
covered by records 378–387 and 600–607.

### Search and review-service boundary (issue #304, 2026-12-06)

A disposable loopback server held three submitted text files. The GUI ran from
this worktree on a private kwin_wayland Xwayland display; frames came from the
built-in screenshot hook. The CLI checks ran against the same server and
workspace.

| Artifact | Task | Observation |
|---|---|---|
| [`651-gui-find-boundary.png`](651-gui-find-boundary.png) | #304 | Find dialog opened from a content-search request: Find File stays the only executable tab; Find Text and Search Service are dim, the note points at `fcc grep -n -e <text> <filespec>`, and the service/review text says no endpoint is contacted. |
| [`652-gui-find-file-live.png`](652-gui-find-file-live.png) | #304 | Supported desktop search: `*.txt` against `//depot/...` reports 2 of 500 and lists `//depot/src/a.txt` and `//depot/src/b.txt`. |
| [`653-live-cli-grep.txt`](653-live-cli-grep.txt) | #304 | `fcc grep` transcript: depot and single-file hits with `-n`, case-folded hits with `-i`, and an empty successful no-match result; `fcc help grep` names `user-grep`. |
| [`654-live-review-surface.txt`](654-live-review-surface.txt) | #304 | `fcc review` lists the submitted change; `fcc reviews` is empty; source anchors show no hosted review action, endpoint or upload path in the GUI. |
| [`655-search-review-boundary.txt`](655-search-review-boundary.txt) | #304 | Build hashes, display/settings isolation, supported and disabled states, the four new GUI tests, the client alias test, targeted results and the remaining `[PENDING]` scope. |

Decision 0003 records the rule: local Find File, `fcc grep` and the History
filter are the supported search surfaces; hosted search and review stay
disabled with reasons and no command. The desktop content-result view and every
review action remain `[PENDING]`.

### Search and review boundary live re-verification (issue #291, 2026-12-06)

A fresh disposable loopback server and workspace held four head files, one at
revision 2. The GUI ran from this worktree on a private nested kwin_wayland
Xwayland display with an isolated settings file; the built-in screenshot hook
captured frames and XWarp only positioned the pointer for the hover reasons.
The CLI checks ran against the same server.

| Artifact | Task | Observation |
|---|---|---|
| [`666-gui-find-boundary.png`](666-gui-find-boundary.png) | #291 | Content-search request opens Find: Find File is the only executable tab, Find Text and Search Service are dim, the note points at `fcc grep -n -e <text> <filespec>`, and it states the hosted services have no endpoint and are never contacted. |
| [`667-gui-find-file-live.png`](667-gui-find-file-live.png) | #291 | `*.txt` over `//depot/...` reports 3 of at most 500 rows: `notes.txt#1 add`, `src/a.txt#2 edit change 2` and `src/b.txt#1 add`. Date and size stay — because the files reply omits them. |
| [`668-gui-search-menu-disabled.png`](668-gui-search-menu-disabled.png) | #291 | Search menu: Search Service... and Code Review Service... are dim disabled entries beside the working Find, Find File and Go To items. |
| [`669-gui-review-disabled-reason.png`](669-gui-review-disabled-reason.png) | #291 | Hover on Code Review Service... shows the exact reason: no review endpoint, credential or upload path, no review command or content is sent, and `fcc review` only reads the submitted-change list. |
| [`670-gui-find-text-disabled-reason.png`](670-gui-find-text-disabled-reason.png) | #291 | Hover on the disabled Find Text tab shows the exact reason: no desktop content-result view, the core supports content search through grep, and the CLI form is the supported path. |
| [`671-live-cli-grep.txt`](671-live-cli-grep.txt) | #291 | `fcc grep`: depot-wide and single-file head-revision lines with `-n`, case-folded hits with `-i`, an empty successful no-match, and help naming `user-grep`. |
| [`672-live-review-surface.txt`](672-live-review-surface.txt) | #291 | `fcc review` lists both submitted changes; `fcc reviews` is empty; the GUI has no review action, status, badge, link or upload path; the disabled entry carries the exact reason. |
| [`673-live-command-trace.txt`](673-live-command-trace.txt) | #291 | Proxy decode of one GUI session: user-clients, user-info, user-files (initial load), user-opened, user-changes, user-have and user-files (Find). No grep/review/service function; disabled entries have no Action. |
| [`674-live-outbound-check.txt`](674-live-outbound-check.txt) | #291 | `strace -f -e trace=connect`: 13 connects, all TCP to the configured 127.0.0.1 server plus three local UNIX sockets; no remote host, HTTP port or name lookup. |
| [`675-live-search-review-summary.txt`](675-live-search-review-summary.txt) | #291 | Build hashes, display/settings isolation, seed, per-record observations, targeted test and evidence/prose checks, and the residual scope. |

No GUI defect was found, so this run changed documentation and evidence only.
The hosted search and review acceptance stays blocked under decision 0003; the
local Find File, `fcc grep` and History filter paths are the supported surface,
and the desktop content-result view plus every review action remain
`[PENDING]`.

## GUI accessibility: focus order, labels and contrast (issue #192, 2026-12-06)

A source audit and live run of the main surfaces (Files, Pending, tabs, dialogs,
details, toolbar, status and log) in both Dark and Light. The live GUI ran from
this worktree on a private nested `kwin_wayland` Xwayland display :2 at
1600x1000 against a disposable loopback server on 127.0.0.1:19592 with client
`accept-ws`. Frames came from the built-in PPM hook; keyboard focus was held
with the acceptance-only `FORCECRAFT_GUI_FOCUS` hook, and XWarpPointer supplied
the disabled-button hover. The server and workspace were disposable.

| Artifact | Task | Observation |
|---|---|---|
| [`686-toolbar-focus-dark.png`](686-toolbar-focus-dark.png) | #192 | Dark Files view: the Refresh toolbar button holds keyboard focus and paints the accent focus ring around its full hit area. |
| [`687-tab-focus-dark.png`](687-tab-focus-dark.png) | #192 | Dark Files view: the active Files in Folder tab holds focus and paints the ring around the tab and close control. |
| [`688-details-focus-dark.png`](688-details-focus-dark.png) | #192 | Dark Files view: the details chevron holds focus; the Details/Checked Out By/Preview tabs stay labelled beside it. |
| [`689-toolbar-focus-light.png`](689-toolbar-focus-light.png) | #192 | Light Files view: the same toolbar focus ring is visible on pale panels and the darkened header gradient keeps header ink readable. |
| [`690-tab-focus-light.png`](690-tab-focus-light.png) | #192 | Light Files view: the focused tab ring and the selected-tab underline stay distinct. |
| [`691-preferences-light.png`](691-preferences-light.png) | #192 | Preferences dialog in Light: readable labels and "Unavailable: ..." reasons under the disabled update-check and analytics controls. |
| [`692-disabled-toolbar-reason-dark.png`](692-disabled-toolbar-reason-dark.png) | #192 | Hover on disabled Get Latest: the tooltip names the command and shortcut, then the exact reason "Select a row in the active view first." |
| [`693-contrast-audit.txt`](693-contrast-audit.txt) | #192 | WCAG ratio table for both palettes: enabled text 4.5:1+, header text 4.5:1+ on all gradient stops, focus ring 3:1+. |
| [`694-accessibility-tests.txt`](694-accessibility-tests.txt) | #192 | Seven focused a11y tests, the full GUI suite (256 passed), `cargo check`, and the command output. |
| [`695-live-gui-accessibility.txt`](695-live-gui-accessibility.txt) | #192 | Build hashes, environment, observed focus order, label/disabled-reason fixes, contrast values, tests and residual. |

The run fixed custom-painted controls that were reachable but invisible under
keyboard focus: toolbar commands, view tabs and their close button, view-mode
and tear-off controls, details chevron and tabs, sortable table headers, status
badges, tree filter clear and the add-view button now paint an accent ring.
The same controls publish `WidgetInfo` labels; short toolbar names expand for
assistive technology and tabs report their selected state. Disabled toolbar
commands leave the Tab order and append their exact precondition to the tooltip.
Pointer-only splitters, column dividers and the static log body no longer add
silent Tab stops. The dark header gradient, muted/log text, accent, error and
removed-diff ink and the light dim/muted/accent/warning/added-diff ink were
retuned to clear 4.5:1. Residual: no live screen-reader/AT-SPI client was run,
and only Linux X11/Xwayland was exercised.

## GUI accessibility follow-up: live AT-SPI pass (issue #478, 2026-12-08)

A live AT-SPI pass over the shell and the new surfaces using pyatspi on the
session accessibility bus, AT-SPI actions, XTest keyboard/pointer input and the
built-in frame hook. The run closed the earlier "no assistive client" gap and
found unnamed custom controls that the source audit could not see. No
screen-reader speech engine or accerciser was available; the observations are
the live tree (role, name, state, bounds) and a 50-step focus order.

| Artifact | Task | Observation |
|---|---|---|
| [`1159-a11y-audit-method.txt`](1159-a11y-audit-method.txt) | #478 | Method, binaries, private nested display, disposable server/workspace seed, AT-SPI tools, coverage and method limits. |
| [`1160-a11y-baseline-tree.txt`](1160-a11y-baseline-tree.txt) | #478 | Pre-fix tree excerpts: unnamed frame, menu titles, entries, nav tabs, status icons, log tabs, table rows and missing thumbnail tiles. |
| [`1161-a11y-focus-order.txt`](1161-a11y-focus-order.txt) | #478 | 50-step forward Tab order with the live focused role/name/rect after each step. |
| [`1162-a11y-shell-and-menu-labels.txt`](1162-a11y-shell-and-menu-labels.txt) | #478 | Post-fix shell names, frame title, navigation/status controls and every Help menu item. |
| [`1163-a11y-rows-and-thumbnails.txt`](1163-a11y-rows-and-thumbnails.txt) | #478 | Named Files rows, tree rows, and 80-pixel thumbnail tiles with captions. |
| [`1164-a11y-find-text.txt`](1164-a11y-find-text.txt) | #478 | Find Text fields, tabs, options, result cells and the window-title residual. |
| [`1165-a11y-mfa.txt`](1165-a11y-mfa.txt) | #478 | MFA management and login prompt names on a security-enabled disposable server, with secrets omitted. |
| [`1166-a11y-motd.txt`](1166-a11y-motd.txt) | #478 | Message of the Day opened through the real Help menu item; body and actions named. |
| [`1167-a11y-tests-checks.txt`](1167-a11y-tests-checks.txt) | #478 | Full GUI suite 422 passed, 10 a11y tests, cargo check, prose and whitespace checks, contrast note, reserved evidence gap. |
| [`1168-a11y-summary.txt`](1168-a11y-summary.txt) | #478 | Verified defects fixed, coverage and the honest residual list. |

Supporting frames (not numbered records): [`a11y-thumbnails.png`](a11y-thumbnails.png),
[`a11y-find-text.png`](a11y-find-text.png) and [`a11y-motd.png`](a11y-motd.png).

The pass fixed the unnamed window/frame, menu titles and items, address/tree
filter/Find Text/MFA entries, navigation and filter controls, bottom-panel tabs,
status activity/update icons, table/tree rows and thumbnail tiles. Residual:
egui window title bars are paint-only, table/tree containers do not publish grid
semantics, the log scroll viewport is an unnamed focus stop, there are no live
regions/announcements, only the dark palette and X11/Xwayland were exercised
live, and the evidence gap 1139-1158 stays reserved for #511 and #510.

## GUI MFA challenge and charset limits (issue #197, 2026-12-06)

A live run of the connection login against a disposable ForceCraft server with
`security=1`, an `accept` account with confirmed TOTP MFA, and a real
`accept-ws` workspace. The GUI ran from this worktree on a private nested
`kwin_wayland` Xwayland display :2 at 1600x1000 with isolated settings, socket
and ticket files. The acceptance-only `FORCECRAFT_GUI_LOGIN` hook started the
explicit login and `FORCECRAFT_GUI_MFA_ACTION` drove the prompt; the built-in
PPM hook captured each frame. A loopback protocol proxy decoded the live
frames for 703 and redacted every `data` value.

| Artifact | Task | Observation |
|---|---|---|
| [`696-gui-mfa-prompt.png`](696-gui-mfa-prompt.png) | #197 | Login reaches `client-Prompt confirm=dm-Mfa`; the Multi-Factor Authentication window shows the server prompt, a code field, Continue and Cancel, and states that the code stays in memory and never enters settings or the log. |
| [`697-gui-mfa-wrong-code.png`](697-gui-mfa-wrong-code.png) | #197 | A wrong code returns "MFA code invalid or expired."; the dialog keeps that exact reason and offers Retry Login and Cancel. No ticket is issued. |
| [`698-gui-mfa-retry-success.png`](698-gui-mfa-retry-success.png) | #197 | Retry Login starts a new login and a one-time recovery code is accepted; the log shows "User accept logged in." and the status is connected. The earlier failure remains in the log. |
| [`699-gui-mfa-cancel.png`](699-gui-mfa-cancel.png) | #197 | Cancel answers the pending worker with the core cancellation, logs "fcc: Operation cancelled" and shows the "MFA login cancelled" notice without counting it as a command error. The connection fields stay available. |
| [`700-gui-charset-disabled.png`](700-gui-charset-disabled.png) | #197 | Preferences > Display keeps both charset controls disabled and states that the core is fixed to UTF-8 and the GUI cannot propagate an override. |
| [`701-gui-mfa-management-disabled.png`](701-gui-mfa-management-disabled.png) | #197 | Connection menu: Choose Character Encoding... and Multi-Factor Authentication... are visibly disabled; login MFA works while account enrollment stays CLI-only. |
| [`702-gui-environment-mfa-charset.png`](702-gui-environment-mfa-charset.png) | #197 | Connection Environment shows UTF-8 (wire charset=1) from the fixed core, and MFA as prompted during login with enrollment CLI-only; passwords and codes are not displayed. |
| [`703-live-mfa-protocol.txt`](703-live-mfa-protocol.txt) | #197 | Proxy trace: `mfa=1` in greeting and echo, wrong `dm-Mfa` answer, 819997174, retry `dm-Mfa`, client-SetPassword/client-Crypto, logged in; a six-digit TOTP login succeeds and a replay is refused. All `data` values redacted. |
| [`704-mfa-tests.txt`](704-mfa-tests.txt) | #197 | Eight focused GUI MFA/charset tests, three focused client session tests, the full GUI suite (264 passed), the client suite (98+24 passed) and `cargo check`. |
| [`705-live-gui-mfa.txt`](705-live-gui-mfa.txt) | #197 | Build hashes, display/settings isolation, seed, per-record observations, the mangling defect and fix, tests and residual. |

The run found one real core defect: the server includes the password `mangle`
field on the `dm-Mfa` prompt, and the session mangled the one-time code as if
it were a password, rejecting every TOTP and recovery code. The session now
skips mangling for `dm-Mfa`; the new session test places a mangle seed on the
prompt and asserts the code arrives unchanged. The charset stays fixed UTF-8
with the control disabled and the exact reason; MFA enrollment remains
CLI-only and no working override is claimed.

## GUI thumbnail cache eviction (issue #201, 2026-12-06)

A live run of the Files thumbnail grid against a disposable ForceCraft server
and a synced `accept-ws` workspace. The listing held 300 PNGs at 500x500 and
300 PNGs at 1x1, so the same grid could reach the decoded-pixel cap and the
entry cap in one scroll. The GUI ran from this worktree on a private nested
`kwin_wayland` Xwayland display :2 at 1600x1000 with isolated settings and
instance socket; auto-refresh was off so the row model stayed fixed. XTest
wheel events scrolled the grid and `import -window` captured each frame. The
cache now carries a presentation-only accounting line above the grid and a
deterministic `(last_used, key)` eviction plan; evicted textures are forgotten
with `forget_image`, and a miss paints "Loading…" and queues a fresh read.

| Artifact | Task | Observation |
|---|---|---|
| [`706-gui-thumb-cache-initial.png`](706-gui-thumb-cache-initial.png) | #201 | Initial Thumbnails 80 frame over the 600-row listing: "35 / 256 entries · 0.1 / 64 MiB · 8.8 / 48 MP". Only visible rows requested reads, so loading stays lazy. |
| [`707-gui-thumb-cache-entry-cap.png`](707-gui-thumb-cache-entry-cap.png) | #201 | First pass reaches the 1x1 files: "256 / 256 entries · 0.1 / 64 MiB · 0.0 / 48 MP". The entry cap stops the cache at exactly 256 entries. |
| [`708-gui-thumb-cache-pixel-cap.png`](708-gui-thumb-cache-pixel-cap.png) | #201 | Pixel-heavy position: "244 / 256 entries · 0.4 / 64 MiB · 48.0 / 48 MP". The decoded-pixel cap is enforced at exactly 48.0 MP. |
| [`709-gui-thumb-cache-after-cycles.png`](709-gui-thumb-cache-after-cycles.png) | #201 | After three complete down/up cycles at the same 1x1 position: the same "256 / 256 entries · 0.1 / 64 MiB · 0.0 / 48 MP" state; no accumulation across passes. |
| [`710-gui-thumb-cache-loading-placeholder.png`](710-gui-thumb-cache-loading-placeholder.png) | #201 | Rapid scroll captures queued cells showing "Loading…" on the last row; the tile is a placeholder while the worker reads, not a broken texture or a stale image. |
| [`711-thumb-cache-rss-cycles.txt`](711-thumb-cache-rss-cycles.txt) | #201 | Six cycles of VmRSS samples beside the counters: the 500x500 position held 372,776–380,584 kB without monotonic growth; the 1x1 position settled at 303,560–303,564 kB. |
| [`712-thumb-cache-tests.txt`](712-thumb-cache-tests.txt) | #201 | Eight new focused tests (entry, byte, pixel, hit ordering, visible protection, miss reload, retry window, shipped caps) plus the three earlier tests; full GUI suite 272 passed and `cargo check` clean. |
| [`713-live-thumb-cache.txt`](713-live-thumb-cache.txt) | #201 | Build hashes, display/settings isolation, 600-image seed, method, per-record observations, cache behavior and residual limits. |
| [`714-thumb-cache-checks.txt`](714-thumb-cache-checks.txt) | #201 | `cargo test -p forcecraft-gui`, `cargo check -p forcecraft-gui`, the original-prose check and the evidence-index check with their exit status. |
| [`715-gui-thumb-cache-accounting-crop.png`](715-gui-thumb-cache-accounting-crop.png) | #201 | Enlarged crop of the accounting line from 708: "Thumbnail cache: 244 / 256 entries · 0.4 / 64 MiB · 48.0 / 48 MP". |

The run found no new product defect in eviction. It closed the gap recorded by
the earlier P2-4 pass: the entry, byte and pixel caps now have a visible
accounting line, and the eviction plan is deterministic and unit-tested rather
than inferred only from RSS. Residual: only X11/Xwayland was exercised; the
64 MiB compressed-byte cap is covered by the unit test and the live total
stayed well below it, because a folder of that size would dominate the run;
the accounting line is not written to the log or settings.

## GUI HTML tab sanitization (issue #202, 2026-12-06)

Parser-level acceptance of the sandboxed HTML subset. The sanitizer never
applies attributes and never fetches a resource, so the run used focused unit
tests rather than a live frame; the existing egui table-cell test keeps the
render path covered. A non-blocking loopback listener catches any connection
attempt while http image, stylesheet and link references plus an http
local-path request are processed.

| Artifact | Task | Observation |
|---|---|---|
| [`716-html-sanitizer-tests.txt`](716-html-sanitizer-tests.txt) | #202 | Nine new `html_tests` cover script/style/frame/plugin removal, remote image/link/stylesheet text, `javascript:`/`data:` URLs, event-handler attributes, entity-encoded tags, malformed nesting, the exact 256 KiB and 5000-line boundaries, the safe table/list/pre subset, and a loopback assertion that parsing and remote-path refusal attempt no connection. 12 tests matched the `html` filter (11 in the module plus the export-table test), all passed. |
| [`717-html-sanitizer-checks.txt`](717-html-sanitizer-checks.txt) | #202 | `cargo test -p forcecraft-gui html`, the full GUI suite (281 passed), `cargo check -p forcecraft-gui` and `check-original-prose.sh` all exit 0. |

The tests exposed one diagnostic gap: `<style>` blocks were discarded without
a warning even though `<script>` and every other stripped element warned. The
parser now adds "Style blocks were removed; stylesheets are not applied." The
documented subset and rendering behavior are unchanged. Residual: the
sanitizer is tested at parser level, not with a fresh live GUI frame; the
egui layout is covered only by the existing table test, and the warning
strings are asserted in code rather than captured on screen.

## GUI image and folder diff edge cases (issue #199, 2026-12-06)

Live acceptance of the remaining P2-3 dimensions on a disposable ForceCraft
server and workspace. The run used `//depot/shapes` for a 120x80 head revision
against a 96x64 workspace copy, a 5000x4000 PNG for the 16-megapixel refusal,
a mode-000 workspace image for the unreadable path, two labelled roots for the
cross-root caveat, and the L1/L2/L3 tree for classification, missing sides,
the 2,000-entry cap and a folder `#revision` refusal. Build hashes, the seed,
server queries and per-frame observations are in
[`live-image-folder-diff-edge-cases.txt`](live-image-folder-diff-edge-cases.txt).

| Artifact | Task | Observation |
|---|---|---|
| [`718-image-diff-different-dimensions.png`](718-image-diff-different-dimensions.png) | #199 | Head #2 (120x80, 517 B) vs Workspace (96x64, 457 B): the relation line names both sizes as different and each side keeps its own fit scale. |
| [`719-image-diff-pixel-cap-refusal.png`](719-image-diff-pixel-cap-refusal.png) | #199 | Both sides are 5000x4000; each is measured then refused above 16 megapixels, with no partial texture and "an image side is unavailable". |
| [`720-image-diff-unreadable-workspace.png`](720-image-diff-unreadable-workspace.png) | #199 | The workspace PNG is mode 000; the right side reports the exact `Permission denied (os error 13)` path while the left side still loads. |
| [`721-folder-diff-cross-root-caveat.png`](721-folder-diff-cross-root-caveat.png) | #199 | Two labelled roots pair x.txt at #1 add on both sides and classify Identical, with the notice that no content digest exists and cross-folder byte equality is not proven. |
| [`722-folder-diff-classification.png`](722-folder-diff-classification.png) | #199 | L1 vs L2: Total 7 · Identical 1 · Changed 3 · Unique 2 (left 1 / right 1) · Moved 1; moved uses the ASCII `->` relation. |
| [`723-folder-diff-moved-filter.png`](723-folder-diff-moved-filter.png) | #199 | The Moved (1) filter keeps only `left/move.txt -> right/move.txt` with both revision/action labels. |
| [`724-folder-diff-unique-filter.png`](724-folder-diff-unique-filter.png) | #199 | The Unique (2) filter keeps `added/new.txt` (right only) and `removed/old.txt` (left only), each with a `(missing)` other side. |
| [`725-folder-diff-no-difference.png`](725-folder-diff-no-difference.png) | #199 | L2 vs L2: Total 6 · Identical 6, all changed/unique/moved counts zero; the no-difference state is explicit. |
| [`726-folder-diff-cap-notice.png`](726-folder-diff-cap-notice.png) | #199 | The 2,001-file L3 label yields Total 2000 and the cap/label notice; the 2,001st file is not claimed classified. |
| [`727-folder-diff-revision-refused.png`](727-folder-diff-revision-refused.png) | #199 | A folder `#revision` is refused with the head-revisions-only reason; the counts stay zero and no previous rows remain. |

The run fixed two real defects: a rejected folder run left the previous
classification on screen (now reset before validation, covered by
`folder_diff_tests::a_rejected_run_clears_the_previous_classification`), and
cross-root `Identical` rows had no digest caveat (now appended whenever the
folder bases differ, covered by
`cross_root_identical_rows_are_revision_based_not_content_proof`). Image
failure paths were also hardened to drop the payload/decoded image and stale
state, with `image_diff_tests` covering the same-revision refusal, the pixel
cap, unreadable local reads, the failed fetch and `reset_pair`.

Residual: cross-root byte equality still needs a core digest; entries beyond
the 2,000 cap are not classified; a folder `#revision` remains unsupported;
only PNG pixels decode; the 2,000-row table at the saved 1180x1015 geometry
did not finish a capture in this headless session (a fresh 1080x650 window
rendered 726); and only X11/Xwayland was exercised.

## Dashboard refresh recovery (issue #200, 2026-12-06)

Live acceptance of the dashboard per-widget failure, stale-marking, retry and
reconnect recovery paths. A disposable loopback server held `accept-ws` with
three depot files, JOB-001 and one open edited file. A private kwin_wayland
Xwayland display ran the GUI; the built-in PPM hook captured the frames. A
small loopback proxy forwarded the unchanged framing but injected one server
error record before the `release` of the second `user-jobs` request, so only
that dashboard probe failed while the rest succeeded. Environment, build
hashes, seed, proxy sequence and reproduce steps are in
[`737-live-dashboard-recovery.txt`](737-live-dashboard-recovery.txt) and
[`730-dashboard-partial-failure.txt`](730-dashboard-partial-failure.txt).

| Artifact | Task | Observation |
|---|---|---|
| [`728-dashboard-live-baseline.png`](728-dashboard-live-baseline.png) | #200 | Clean live dashboard before any fault: Pending 0, Open files 1, Shelved 0, Submitted 1, Jobs 1, Fixes 0, Have 3, Out of sync 0, Resolve 0, with the last-update age. |
| [`729-dashboard-partial-failure-stale.png`](729-dashboard-partial-failure-stale.png) | #200 | Only `user-jobs` failed: Jobs shows `1?` in warning colour with "Stale: user-jobs failed. Last good count kept; retrying on the next refresh."; the other tiles stay fresh and the banner reports one failed probe. |
| [`730-dashboard-partial-failure.txt`](730-dashboard-partial-failure.txt) | #200 | Proxy sequence and environment. `user-fixes` and `user-resolve` still run after the injected `user-jobs` error, proving the chain no longer aborts; the next chain retries without the injection. |
| [`731-dashboard-retry-recovered.png`](731-dashboard-retry-recovered.png) | #200 | The next chain in the same process succeeds: Jobs `1` with no `?`, no dashboard banner, and a newer "Last updated" age. |
| [`732-dashboard-server-stopped-unavailable.png`](732-dashboard-server-stopped-unavailable.png) | #200 | The server stopped: every tile becomes "Not connected; no refresh was attempted", the header returns to "Last updated: never", and the banner says no counts are available. No stale count survives. |
| [`733-dashboard-server-restart-recovered.png`](733-dashboard-server-restart-recovered.png) | #200 | The same GUI process reconnected after the server restarted: all nine live counts return, "Last updated: 2.9s ago" and Connected, with no relaunch; the earlier command-error notification is no longer on screen. |
| [`734-dashboard-state-tests.txt`](734-dashboard-state-tests.txt) | #200 | `cargo test -p forcecraft-gui dashboard`: 11 passed, including partial failure, unavailable without a previous count, stale retry/recovery, offline reset then recovery, the shelf union and the submitted list. |
| [`735-dashboard-full-suite.txt`](735-dashboard-full-suite.txt) | #200 | `cargo test -p forcecraft-gui`: 303 passed, 0 failed. |
| [`736-dashboard-checks.txt`](736-dashboard-checks.txt) | #200 | `cargo check -p forcecraft-gui`, `check-original-prose.sh` and `check-evidence-index.sh` all exit 0; command transcript and test-count movement. |
| [`737-live-dashboard-recovery.txt`](737-live-dashboard-recovery.txt) | #200 | Run summary: build hashes, isolated environment, seed, each frame's observed values, tests and residual limits. |
| [`738-context-menu-tests.txt`](738-context-menu-tests.txt) | #203 | Focused `cargo test -p forcecraft-gui context`: 14 passed. The new module covers built-in items and the named contexts, stable keys, show/hide and ordering, custom-tool inclusion and filtering, unsupported reasons and the no-dispatch gate, persistence/reset and double-click fallback and behavior. |
| [`739-context-menu-checks.txt`](739-context-menu-checks.txt) | #203 | Full GUI suite 314 passed, `cargo check` clean, original-prose and evidence-index checks pass; the test count moved from 303 to 314. |

The change fixed three real behaviours: a failed probe used to abort the whole
chain and blank the remaining tiles, a partial cycle had no per-widget stale
marker, and a reconnect did not start a dashboard refresh until the next timer
tick. New `dashboard_tests` cover the state helpers; the full suite moved from
297 to 303 tests.

Residual: the live single-probe failure is proxy-injected, not produced by a
naturally failing command; probes are still sequential on the one worker; the
stale marker is a trailing `?` plus the note text rather than an icon; the
submitted stale list is memory-only; and only X11/Xwayland was exercised.

## Localisation boundary and non-ASCII rendering (issue #194, 2026-12-06)

Live acceptance of the Display localisation surface, the date/zone/time-format
controls and their invalid-value fallback, plus non-ASCII paths and content in
both themes. A disposable loopback server held four depot files including
`//depot/docs/notes-日本語.txt`, two submitted changes, label `rel-1` and the
archived workspace `old-ws`. The X11/Xwayland GUI used isolated settings and
socket files; the built-in PPM hook captured the frames. Environment, build
hashes, seed and per-frame observations are in
[`749-live-localisation-notes.txt`](749-live-localisation-notes.txt).

| Artifact | Task | Observation |
|---|---|---|
| [`740-live-display-preferences-dark.png`](740-live-display-preferences-dark.png) | #194 | Dark Display page: date format, time format, seconds and Server time are live; the Language selector is disabled with the no-catalogue reason and both encoding controls are disabled with the fixed-UTF-8 reason. |
| [`741-live-display-preferences-light.png`](741-live-display-preferences-light.png) | #194 | The same page and disabled reasons in the light theme; wording and state do not change with the palette. |
| [`742-live-nonascii-preview-dark.png`](742-live-nonascii-preview-dark.png) | #194 | Dark Files view with `notes-日本語.txt` selected: tree, table, address, Log, details and Preview show the Japanese path and both content lines. |
| [`743-live-nonascii-preview-light.png`](743-live-nonascii-preview-light.png) | #194 | The same UTF-8 path and content in the light theme, with no replacement boxes. |
| [`744-live-dates-iso-server-dark.png`](744-live-dates-iso-server-dark.png) | #194 | ISO / 24-hour / Server time: details show `2026-12-06 22:37:15 UTC` and the table uses the same layout. |
| [`745-live-dates-local-12h-rome-dark.png`](745-live-dates-local-12h-rome-dark.png) | #194 | US / 12-hour / seconds / Local time with `TZ=Europe/Rome`: details show `12/06/2026 11:37:15 PM`, converted from the offset-qualified server value. |
| [`746-live-display-invalid-fallback-dark.png`](746-live-display-invalid-fallback-dark.png) | #194 | Persisted `mars-42`/`warp`/`orbital` values load as OS default, 24-hour and Server time; the preview uses the OS layout and nothing is half-applied. |
| [`747-localisation-tests.txt`](747-localisation-tests.txt) | #194 | `cargo test -p forcecraft-gui`: 332 passed. New cases pin the disabled reasons, the key catalogue, date fallback, persistence, non-ASCII truncation, filter round-trip and CSV/HTML export. |
| [`748-localisation-checks.txt`](748-localisation-checks.txt) | #194 | `cargo check`, `check-original-prose.sh`, `check-evidence-index.sh` and `git diff --check` transcripts; the change is confined to `Gui/src/main.rs` plus docs. |
| [`749-live-localisation-notes.txt`](749-live-localisation-notes.txt) | #194 | Run summary: hashes, isolated environment, seed, per-frame observations, the honest boundary and residual limits. |

The change added a small `l10n::TextKey`/`text()` seam and routed the Display,
Connection-menu and System Info language/charset strings through it. It invents
no translation and changes no wire or persisted value; the language selector
stays disabled because no catalogue exists, and the encoding controls stay
disabled because the core is fixed to UTF-8 with no per-connection override.
Date/time layout remains the one live regional path, persisted under
`ui.display.*`.

Residual: no alternate language exists to exercise as a working path, no
non-UTF-8 charset can be negotiated, local conversion needs a platform timezone
probe and an offset-qualified source, colour emoji remain a text-backend
limitation, and only X11/Xwayland was exercised.

## Screenshot automation (issue #195, 2026-12-06)

A single command now drives the existing PPM hook against a disposable
loopback server and a small seeded workspace. `scripts/gui-screenshot.sh`
starts the server, creates the client spec and files, waits for the view to
settle through `FORCECRAFT_GUI_SCREENSHOT_READY` / `FORCECRAFT_GUI_READY_FILE`,
and writes one frame or a numbered set. The capture below used the issue
branch, an X11/Xwayland display, isolated settings/sockets and 1600x1000
window geometry. The command, binary hashes, seed and per-frame observations
are in [`759-gui-screenshot-automation.txt`](759-gui-screenshot-automation.txt).

| Artifact | Task | Observation |
|---|---|---|
| [`750-files.png`](750-files.png) | #195 | Files lists the three seeded depot files; `hello.txt` is at #2/2 with the pending edit, and the other two are at #1/1. |
| [`751-pending.png`](751-pending.png) | #195 | Pending Changelists lists the default change for `accept` with one file and the filter summary shows one match. |
| [`752-submitted.png`](752-submitted.png) | #195 | Submitted Changelists lists changes 2 and 1, both submitted by `accept` through `accept-ws`, with the seed descriptions. |
| [`753-history.png`](753-history.png) | #195 | History of `//depot/src/hello.txt` shows #2 edit and #1 add with change, date, user, filetype, action and description. |
| [`754-workspaces.png`](754-workspaces.png) | #195 | Workspaces lists `accept-ws` with its owner, access date and live client root in the Log. |
| [`755-dashboard.png`](755-dashboard.png) | #195 | Dashboard reports 0 pending, 1 open, 0 shelved, 2 recent submitted, 1 job, 0 fixes, 3 have revisions, 0 out of sync and 0 resolve-needed. |
| [`756-branches.png`](756-branches.png) | #195 | Branches lists `BR-1` from the live branch spec. |
| [`757-labels.png`](757-labels.png) | #195 | Labels lists `LAB-1` with its access date and owner. |
| [`758-jobs.png`](758-jobs.png) | #195 | Jobs lists `JOB-001`, status `open`, user `accept` and the seed description. |
| [`759-gui-screenshot-automation.txt`](759-gui-screenshot-automation.txt) | #195 | Run record: command, binary hashes, isolated environment, seed, per-frame observations, checks and residual limits. |

The helper adds a readiness marker and a one-shot ready-gated screenshot to the
inert acceptance hooks; the historical frame delay remains the fallback for
older binaries. It does not build, does not use a hosted service and stops only
the processes it starts.

Residual: only X11/Xwayland was exercised; the private-Xvfb branch is covered by
the display checks and fake-GUI tests, not by a real Xvfb run in this
environment. PNG output needs ImageMagick, the seed leaves several spec-only
views empty, and live timestamps plus relative age text still advance. The
readiness gate drains the command queue plus three frames, so a view that loads
more data later can still change.

## M8 parity rerun (issue #450, 2026-12-07)

Both parity harnesses were rerun after the M1-M7 store/lazy changes, once with
the metadata flags unset and once with `FORCECRAFT_METADATA_STORE=1` and
`FORCECRAFT_METADATA_LAZY_REVISIONS=1`. All four runs were green: client
69/69 in both modes and server 81/81 in both modes, matching the 0.2.0
baseline. No case diverged and no application code or harness normalisation
changed. Environment, commit, binary hashes, reference tool revisions and
residual limits are in each record.

| Artifact | Task | Observation |
|---|---|---|
| [`760-m8-parity-default.txt`](760-m8-parity-default.txt) | #450 | Default path: client 69 passed / 0 failed / 69 total; server 81 passed / 0 failed / 81 total. |
| [`761-m8-parity-store-lazy.txt`](761-m8-parity-store-lazy.txt) | #450 | Store+lazy path: client 69 passed / 0 failed / 69 total; server 81 passed / 0 failed / 81 total. |

Residual: the harnesses are loopback single-host runs and do not cover TLS,
multi-host networking or concurrent-client storms; the store/lazy path remains
opt-in and off by default.

## GUI theme surface — icon scaling, fonts and item counts (issue #458, 2026-12-07)

The Display and Fonts preference pages now drive live rendering instead of
static labels: a custom icon factor, independent application/content/log font
faces and sizes, and the detail-tab item-count toggle. Each setting is written
under `ui.display.*`/`ui.fonts.*`, restored by the next process and applied
without a restart. The frames below came from fresh 1600x1000 X11/Xwayland
processes with isolated settings, against disposable loopback servers seeded
with three depot files, two submitted changes, a pending edit, a label, a
branch, a job and a group. Dark/Light palettes were not changed; the existing
contrast and focus-ring tests remain green.

| Artifact | Task | Observation |
|---|---|---|
| [`762-theme-surface-build-and-check.txt`](762-theme-surface-build-and-check.txt) | #458 | Build hashes, targeted checks, the changed controls and the six focused tests; written first so the numbered set stays contiguous. |
| [`763-gui-theme-icon-scaling-dark-light.png`](763-gui-theme-icon-scaling-dark-light.png) | #458 | Dark (left) and Light (right) Display pages with Custom 1.50 icons: toolbar, tab and tree icons are visibly larger in both palettes, and the focus/contrast tokens are unchanged. |
| [`764-gui-theme-font-pickers.png`](764-gui-theme-font-pickers.png) | #458 | Fonts page with three live pickers: Application (DejaVu Sans, Bold, 15), File content (Noto Sans Mono, Regular, 14) and Log (DejaVu Sans Mono, Regular, 14), each with its own sample; the command log uses the selected log face/size. |
| [`765-gui-theme-detail-item-counts.png`](765-gui-theme-detail-item-counts.png) | #458 | Pending details strip side by side: `Open Files (0)`/`Jobs (0)` with the setting on (left) and `Open Files`/`Jobs` with it off (right); the tabs and accessible names stay present. |
| [`766-live-gui-theme-surface.txt`](766-live-gui-theme-surface.txt) | #458 | Run record: binary hashes, isolated environment, persisted settings, per-frame observations, focused checks and residual limits. |

The focused `theme_tests` cover icon-mode parsing and 0.5–2.0 clamping, font
family/style keys and 8–24 pt clamping, invalid-setting fallback, persistence,
the process-wide applied icon factor and egui text styles, and the item-count
on/off labels. `cargo test -p forcecraft-gui` is 338 passed; `cargo check`
is clean.

Residual: only Linux X11/Xwayland was exercised at one display scale; the
picker offers the six faces it can probe at the usual system paths, a missing
face falls back with a visible warning, submitted-change/label file counts have
no live model and stay 0, and the build/check record 762 is part of this
branch.

## Cancel sync and submit at the client boundary (issue #456, 2026-12-07)

A deliberate stop now leaves the client session with a report instead of only a
generic error: a sync names the files and bytes already written and any
unpublished part, and a submit names the files already uploaded plus whether a
commit reply was sent. The two live runs used a disposable loopback server and
a throttled loopback proxy so an ordinary toolbar Cancel could land during a
48 MiB workspace sync and a 16 MiB changelist upload. The stopped sync left the
resumable part for a safe retry and published nothing; the stopped submit left
change 2 pending and committed nothing. The earlier activity Cancelled state and
the error-window behaviour are unchanged.

| Artifact | Task | Observation |
|---|---|---|
| [`767-cancel-build-and-check.txt`](767-cancel-build-and-check.txt) | #456 | Build hashes and the focused client/GUI checks; written first so the numbered set stays contiguous. |
| [`768-gui-sync-in-progress.png`](768-gui-sync-in-progress.png) | #456 | Workspaces active for cancel-ws with `user-sync -f ...` running; the Log shows big.bin being refreshed and the toolbar Cancel button is enabled. |
| [`769-gui-sync-cancelled.png`](769-gui-sync-cancelled.png) | #456 | After Cancel: "Sync stopped after 0 file(s) (0 byte(s)) were written to the workspace. 1179648 byte(s) in an incomplete part were not published." No file was published; the resumable part remains for retry. |
| [`770-gui-submit-in-progress.png`](770-gui-submit-in-progress.png) | #456 | Submit Changelist: 2 with up.bin [add], a spinner and "Submitting…"; the Log shows the change, lock and add steps. |
| [`771-gui-submit-cancelled.png`](771-gui-submit-cancelled.png) | #456 | After Cancel: "Submit stopped before the commit request; nothing was committed." The dialog is idle with its description and file row intact, and change 2 is still pending. |
| [`772-cancel-client-tests.txt`](772-cancel-client-tests.txt) | #456 | Focused client cancel cases: cancel before start, mid-transfer, before commit, after the commit reply and pre-cancelled open; full client suite 127 passed. |
| [`773-cancel-gui-tests.txt`](773-cancel-gui-tests.txt) | #456 | Focused GUI report cases for sync counts, submit commit-race wording and the no-commit wording; full GUI suite 341 passed. |
| [`774-cancel-checks.txt`](774-cancel-checks.txt) | #456 | `cargo check -p forcecraft-gui`, the original-prose check and `git diff --check` transcripts at this HEAD. |
| [`775-live-cancel-sync-submit.txt`](775-live-cancel-sync-submit.txt) | #456 | Run record: hashes, throttle rates, seed, method, per-frame observations, server state and residual limits. |
| [`776-cancel-server-state.txt`](776-cancel-server-state.txt) | #456 | Server/workspace queries after the run: change 2 pending, up.bin open, empty have list, no big.bin or small.txt published. |
| [`777-cancel-evidence-index.txt`](777-cancel-evidence-index.txt) | #456 | Evidence-index and prose-check transcript for the numbered set 1–777. |

Residual: the live stop is a client-boundary stop, so the server may finish work
in flight; the post-commit race is covered by a deterministic client test rather
than a live click because the window is too small to hit by hand; a resumable
part is kept on purpose; only plain TCP on loopback and the X11/Xwayland backend
were exercised. A depot row's Get Latest still hits the pre-existing workspace
root guard, so the live sync was started from the Workspaces view.

## Lazy small revision bodies at 1M rows (issue #451, 2026-12-07)

The acceptance harness now has `--body-bytes N`, which publishes a distinct
content-addressed body for every synthetic row and verifies one read
byte-for-byte. The 1M run with 1,024 distinct bytes per row started at
1,330.2 MiB RSS on the default whole-map path, essentially the same as the
zero-body control at 1,330.4 MiB, so no per-row body copy was retained; the
same store on the opt-in store+lazy path started at 7.7 MiB and listed
1,000,001 rows at a 9.2 MiB HWM. A failed `print -q` would have exposed a
lazy-read regression. The regression tests pin zero retained startup bytes and
the 64 MiB cache budget.

| Artifact | Task | Observation |
|---|---|---|
| [`778-lazy-small-bodies.txt`](778-lazy-small-bodies.txt) | #451 | 1M distinct 1 KiB bodies: default startup 1,330.2 MiB vs 1,330.4 MiB control; store+lazy 7.7 MiB; byte-exact print; 64 MiB LRU budget and regression tests. |

Residual: the default path still pays the whole-map metadata cost at 1M rows;
store+lazy remains opt-in; the bodies are synthetic text and the run used a
disk-backed sandbox parent because the host `/tmp` tmpfs has only 1,048,576
inodes.

## Wildcard and bare-basename listings (issue #452, 2026-12-07)

The store-backed `files` listing now answers wildcard and bare-basename
filespecs from one ordered metadata scan instead of loading the deferred whole
file map. Exact paths and `...` prefixes keep their indexed lookup, `//...`
keeps the full ordered range, and the snapshot matcher's predicate is shared by
both paths. At 1,000,001 rows a wildcard listing fell from a 1,330.3 MiB
high-water mark to 8.2 MiB, a bare basename from 1,330.3 MiB to 9.1 MiB, and a
wildcard `-m 1000` from 1,330.3 MiB to 8.8 MiB; the before and after output and
the store-versus-snapshot output were byte-identical.

| Artifact | Task | Observation |
|---|---|---|
| [`799-wildcard-listing-design.txt`](799-wildcard-listing-design.txt) | #452 | The ordered-scan design, the shared matcher, the unchanged `-m`/ordering rules and the SQLite query plan for wildcard, bare, prefix and exact lookups. |
| [`800-wildcard-listing-parity-tests.txt`](800-wildcard-listing-parity-tests.txt) | #452 | Focused listing-test transcript: the new deferred-map parity test plus the required `listings` filter. |
| [`801-wildcard-listing-bin-tests.txt`](801-wildcard-listing-bin-tests.txt) | #452 | Full `cargo test -p forcecraft --bin forcecraft` transcript, 313 passed. |
| [`802-wildcard-listing-checks.txt`](802-wildcard-listing-checks.txt) | #452 | `cargo check`, original-prose and `git diff --check` transcripts. |
| [`803-wildcard-listing-release-build.txt`](803-wildcard-listing-release-build.txt) | #452 | Release build command, source commit and the before/after/client binary hashes. |
| [`804-wildcard-listing-1m-before.txt`](804-wildcard-listing-1m-before.txt) | #452 | 1M seed method and the pre-change HWM/time table: wildcard, bare and `-m` each hit 1,330.3 MiB; `//...` was already 8.8 MiB. |
| [`805-wildcard-listing-1m-after.txt`](805-wildcard-listing-1m-after.txt) | #452 | The same four commands after the change: 8.2–9.1 MiB HWM, with the wildcard at 59 ms and `-m 1000` at 21 ms. |
| [`806-wildcard-listing-1m-parity.txt`](806-wildcard-listing-1m-parity.txt) | #452 | Byte-identical before/after output for all four shapes and store-versus-snapshot output at 1M, with order and first-match samples. |
| [`807-wildcard-listing-evidence-index.txt`](807-wildcard-listing-evidence-index.txt) | #452 | Evidence-index transcript for the contiguous numbered set 1–808. |
| [`808-wildcard-listing-summary.txt`](808-wildcard-listing-summary.txt) | #452 | Consolidated before/after table, test and check counts, binary/commit identifiers and residual limits. |

Residual: `fstat`, `sizes`, `grep` and unbounded `print` still keep the
snapshot fallback for wildcard and bare-basename inputs; store+lazy remains
opt-in; the measurement is a synthetic single-host 1M-row store without
per-row bodies.

## Streaming print, grep and sizes (issue #453, 2026-12-07)

The store-backed `print`, `grep` and `sizes` commands now decode one head
record at a time instead of collecting their match set. Histories are fetched
per depot only for `-a` or an explicit `#rev`, and wildcard and bare-basename
filespecs use the ordered store scan from #452 instead of loading the deferred
whole file map. At 1,000,001 rows the server high-water mark for an unbounded
`print //depot/...` fell from 2,118.1 MiB to 10.4 MiB, `grep` from 2,118.0 MiB
to 10.7 MiB, `sizes` from 2,117.8 MiB to 9.3 MiB and `sizes -s` from 2,118.3
MiB to 8.9 MiB. Output was byte-identical before and after, and wildcard and
bare-basename shapes fell from about 1.33-1.35 GiB to 9.1-10.5 MiB.

| Artifact | Task | Observation |
|---|---|---|
| [`809-read-stream-design.txt`](809-read-stream-design.txt) | #453 | The single-record cursor, per-depot history reads, two-pass print ordering, failure propagation and remaining fallback rules. |
| [`810-read-stream-1m-before.txt`](810-read-stream-1m-before.txt) | #453 | 1M-row seed method and the before table: print/grep/sizes/sizes -s each reached about 2,118 MiB VmHWM. |
| [`811-read-stream-1m-after.txt`](811-read-stream-1m-after.txt) | #453 | The same commands after the change: 8.9-10.7 MiB VmHWM and the before/after deltas. |
| [`812-read-stream-1m-parity.txt`](812-read-stream-1m-parity.txt) | #453 | Byte-identical output SHA-256 values and the snapshot-versus-store frame-parity test scope. |
| [`813-read-stream-wildcard-bare.txt`](813-read-stream-wildcard-bare.txt) | #453 | Wildcard and bare-basename print/grep/sizes: 1.33-1.35 GiB before, 9.1-10.5 MiB after, byte-identical output. |
| [`814-read-stream-tests.txt`](814-read-stream-tests.txt) | #453 | Focused metadata read tests, including the large deferred-result test and the interrupted-response test. |
| [`815-read-stream-bin-tests.txt`](815-read-stream-bin-tests.txt) | #453 | Full `cargo test -p forcecraft` and `--bin forcecraft` transcripts: 210 library and 316 binary tests passed. |
| [`816-read-stream-checks.txt`](816-read-stream-checks.txt) | #453 | `cargo check`, original-prose, diff and evidence-index check results. |
| [`817-read-stream-build.txt`](817-read-stream-build.txt) | #453 | Base and branch release builds, source commits and server/client binary hashes. |
| [`818-read-stream-summary.txt`](818-read-stream-summary.txt) | #453 | Consolidated before/after table, test counts and residual limits. |

Residual at the time of #453: `fstat` still collects its match set for wildcard
and bare-basename inputs, which #558 later replaced with the ordered cursor
below; print pays a second index scan when it must report denied paths before
content; labels keep their bounded resolver; store+lazy remains opt-in; the
measurement is a synthetic single-host 1M-row store without per-row bodies.

## Launch-path intake and Linux desktop registration (issue #459, 2026-12-07)

The client now parses non-option launch paths, forwards them over the private
single-instance socket as `open<TAB>path` lines, and selects the file after the
first load settles. Each path is canonicalised against the workspace root, so a
sibling directory, a missing file and an unmapped depot path are refused with a
status and log line instead of a guessed mapping. A per-user registration
script writes a `.desktop` entry with `MimeType` and `%f`, optionally sets the
default handler, and removes only its own entry. The frames below came from
fresh 1600x1000 X11 processes against disposable loopback servers; the launch
path was passed as a real argv argument through the screenshot driver's new
`--launch` option.

| Artifact | Task | Observation |
|---|---|---|
| [`779-launch-path-build-metadata.txt`](779-launch-path-build-metadata.txt) | #459 | Branch/HEAD, GUI build and binary SHA-256 at the recorded run. |
| [`780-launch-path-source-map.txt`](780-launch-path-source-map.txt) | #459 | Source locations for the launch constants, parser, socket forwarder, validator, selector and registration script keys. |
| [`781-launch-path-argument-tests.txt`](781-launch-path-argument-tests.txt) | #459 | Focused argument-parsing test transcript. |
| [`782-launch-path-instance-protocol-tests.txt`](782-launch-path-instance-protocol-tests.txt) | #459 | Focused `focus`/`open` protocol, forwarding and socket-private test transcripts. |
| [`783-launch-path-selection-tests.txt`](783-launch-path-selection-tests.txt) | #459 | Focused selection and OS-integration test transcripts. |
| [`784-launch-path-rejection-cases.txt`](784-launch-path-rejection-cases.txt) | #459 | Source lines and frame names for outside, missing and unmapped path refusals. |
| [`785-live-launch-selection-record.txt`](785-live-launch-selection-record.txt) | #459 | Live run record for the selected-file frame: command, sandbox, ready marker and seed read-back. |
| [`786-live-launch-rejection-record.txt`](786-live-launch-rejection-record.txt) | #459 | Live run record for the outside and missing-path refusal frames. |
| [`787-desktop-registration-entry.txt`](787-desktop-registration-entry.txt) | #459 | Installed `.desktop` entry with the quoted `Exec` and `%f`. |
| [`788-desktop-registration-uninstall.txt`](788-desktop-registration-uninstall.txt) | #459 | Uninstall removes only the entry written by the script. |
| [`789-launch-path-files.png`](789-launch-path-files.png) | #459 | Launching `forcecraft-gui <workspace>/src/hello.txt` focuses the Files view, shows `//depot/src/hello.txt` in the address field and selects it in the depot tree; the log lists the synced path. |
| [`790-launch-path-outside.png`](790-launch-path-outside.png) | #459 | A launch path under `/tmp/opencode` outside the seeded workspace is refused: "the path is outside the workspace root …"; no row or tree selection changes. |
| [`791-launch-path-missing.png`](791-launch-path-missing.png) | #459 | A missing file inside the workspace is refused with "the path does not exist: …"; the Files view stays on the loaded rows. |
| [`792-launch-argument-and-protocol-tests.txt`](792-launch-argument-and-protocol-tests.txt) | #459 | Argument parsing, `focus`/`open` protocol round-trip and OS-integration tests, including the outside/missing/unmapped cases. |
| [`793-gui-test-suite.txt`](793-gui-test-suite.txt) | #459 | Full `cargo test -p forcecraft-gui`: 345 passed. |
| [`794-gui-check.txt`](794-gui-check.txt) | #459 | `cargo check -p forcecraft-gui` transcript. |
| [`795-desktop-registration-dry-run.txt`](795-desktop-registration-dry-run.txt) | #459 | Dry-run and real install in a temporary directory: quoted `Exec`, `%f`, `MimeType=text/plain;text/x-rust;`, `--default` plan and uninstall. |
| [`796-desktop-registration-tests.txt`](796-desktop-registration-tests.txt) | #459 | `scripts/tests/test-install-gui-desktop.sh`: 14 passed (dry run, entry content, invalid MIME, missing binary, uninstall). |
| [`797-script-syntax-and-prose.txt`](797-script-syntax-and-prose.txt) | #459 | `bash -n` on the changed scripts, the original-prose check and the existing screenshot-driver suite. |
| [`798-evidence-index-check.txt`](798-evidence-index-check.txt) | #459 | Evidence-index transcript for the numbered set 1–798. |

Residual: the release tarball still carries only the server installer, so a
package hook that runs the desktop registration script is `[PENDING]`. Windows
has no listener or association fragment and remains build groundwork only;
macOS remains unsupported. The live frames use a disposable loopback server and
the X11 backend on one display scale.

## Global shelf promotion (issue #455, 2026-12-07)

Private shelves keep their owner-only behavior. The ForceCraft extension
`shelve -c CHANGE -g` (or `--global`) marks an existing shelf global; the server
then lists and unshelves it for other users who may read every shelved file,
while replacement and deletion stay owner/super-only. The GUI confirmation says
that this is a ForceCraft extension and does not claim reference-client parity.
The flag is a serde-defaulted field on the change record, so older stores load
as private and the flag survives restart. The live runs used a disposable
loopback server and two local users; source and test transcripts used a private
target directory to avoid a shared-cache stale binary from a concurrent
worktree.

| Artifact | Task | Observation |
|---|---|---|
| [`819-global-shelf-design.txt`](819-global-shelf-design.txt) | #455 | Supported semantics, command surface, owner/super and read-access rules, persistence, GUI behavior and residual limits; explicitly states that this is not verified vendor parity. |
| [`820-global-shelf-server-tests.txt`](820-global-shelf-server-tests.txt) | #455 | Focused `cargo test -p forcecraft shelf`: promotion, unauthorized promotion, second-user global unshelve and private-shelf denial pass. |
| [`821-global-shelf-serde-and-bin-tests.txt`](821-global-shelf-serde-and-bin-tests.txt) | #455 | Older change JSON without `global` deserializes as private; full server bin suite, 318 passed. |
| [`822-global-shelf-client-tests.txt`](822-global-shelf-client-tests.txt) | #455 | Client suite passes (103 + 25) and `fcc help shelve` documents `-g`/`--global` and the extension status. |
| [`823-global-shelf-gui-tests.txt`](823-global-shelf-gui-tests.txt) | #455 | Confirmation, success status, refusal retention and the un-pinned shelf query; 14 shelf tests pass. |
| [`824-global-shelf-gui-full.txt`](824-global-shelf-gui-full.txt) | #455 | Full GUI suite, 348 passed. |
| [`825-global-shelf-live-private-and-promotion.txt`](825-global-shelf-live-private-and-promotion.txt) | #455 | Bob sees no private shelf and is refused; after alice promotes, bob lists it, unshelves it and receives the `two` content; bob is not the first-request bootstrap super user. |
| [`826-global-shelf-live-restart-and-refusal.txt`](826-global-shelf-live-restart-and-refusal.txt) | #455 | After a server restart the global shelf is still listed for bob; bob cannot re-promote or delete it; alice's delete removes it from bob's listing. |
| [`827-global-shelf-checks.txt`](827-global-shelf-checks.txt) | #455 | `cargo check`, original-prose check, evidence-index check and `git diff --check` transcripts. |
| [`828-global-shelf-summary.txt`](828-global-shelf-summary.txt) | #455 | Source map, test counts, commit identifiers, promotion semantics and residuals. |

Residual: the Pending table has no per-row global badge; a non-owner shelf row
may not enumerate its files because `changes -s shelved` reports the changelist
rather than its contents; per-file shelf subsets and stream-spec shelving remain
unsupported. No GUI frame was captured for the confirmation because the
screenshot driver captures settled views and does not drive menu interaction;
the dialog state and refusal/success paths are covered by unit tests.

## First write without a full-map clone (issue #454, 2026-12-07)

A flag-on store+lazy server now primes only the depots a write can touch. The
open/submit/shelve family reads the current client's open files, its unresolved
records, the shelved rows named by unshelve, and the command's path arguments
from `metadata.db`; the rows are inserted untracked so the next save still
writes only dirty rows. Sync/update and repository administration keep the
full-map fallback because their handlers enumerate every file, and a missing or
unreadable store still falls back to the loaded snapshot. At 1,000,001 rows the
first `add` fell from 1,330.8 MiB to 9.2 MiB HWM and from 3,647 ms to 14 ms,
with the following submit at 9.2 MiB HWM; the written file survived a restart,
byte-exact print and backup restore.

| Artifact | Task | Observation |
|---|---|---|
| [`829-first-write-design.txt`](829-first-write-design.txt) | #454 | Command classification, targeted priming set, dirty/removal safeguards and scope limits. |
| [`830-first-write-code-map.txt`](830-first-write-code-map.txt) | #454 | Source functions, boundary change, merge-on-full-load fix, tests and harness option. |
| [`831-first-write-focused-tests.txt`](831-first-write-focused-tests.txt) | #454 | `lazy_write_tests`: 25 passed, including add/edit/shelve priming, sync fallback and missing-store snapshot. |
| [`832-first-write-1m-before.txt`](832-first-write-1m-before.txt) | #454 | Pre-change binary at 1,000,001 rows: first add 3,647 ms and 1,330.8 MiB HWM. |
| [`833-first-write-1m-after.txt`](833-first-write-1m-after.txt) | #454 | After binary: first add 14 ms and 9.2 MiB HWM, submit 13 ms at 9.2 MiB HWM. |
| [`834-first-write-memory-summary.txt`](834-first-write-memory-summary.txt) | #454 | Before/after RSS, HWM and time table with unchanged context rows. |
| [`835-first-write-restart-durability.txt`](835-first-write-restart-durability.txt) | #454 | Live restart listing and byte-exact print, plus the repository-level reload assertions. |
| [`836-first-write-bin-tests.txt`](836-first-write-bin-tests.txt) | #454 | Full server binary suite: 326 passed. |
| [`837-first-write-checks.txt`](837-first-write-checks.txt) | #454 | Store-filtered tests, `cargo check`, prose check and evidence-index expectation. |
| [`838-first-write-summary.txt`](838-first-write-summary.txt) | #454 | Commit map, before/after numbers, durability result and residuals. |

Residual: `sync`/`update` and repository administration still materialize the
map on their first use; this issue covers the open/submit/shelve write family.
The measurement is a synthetic single-host store with no per-row bodies, and
store+lazy remains opt-in.
## Get Revision (issue #457, 2026-12-07)

Revision-suffix sync is supported for an existing or lazy history: `#N`
fetches a historical revision, `#head` the head and `#have` the client's have
row. A missing revision or missing have row is an explicit error with no head
fallback and no workspace write. Depot and workspace spelling, have/have_rev
bookkeeping and opened-file conflicts follow a normal sync. The live run used
a disposable loopback server and one workspace with three revisions; the
missing cases used a second user with no have row.

| Artifact | Task | Observation |
|---|---|---|
| [`839-get-revision-design.txt`](839-get-revision-design.txt) | #457 | Supported `#N`/`#head`/`#have` syntax, per-depot selection, hydration, explicit misses, have bookkeeping, opened-file behavior and the remaining selector limit. |
| [`840-get-revision-server-tests.txt`](840-get-revision-server-tests.txt) | #457 | Focused `cargo test -p forcecraft sync`: historical content, lazy hydration, head/have, missing revision, workspace spelling and opened-file conflict; 9 passed. |
| [`841-get-revision-client-tests.txt`](841-get-revision-client-tests.txt) | #457 | The client forwards `//depot/a.bin#2` unchanged and turns the server's missing-revision record into an error outcome. |
| [`842-get-revision-gui-tests.txt`](842-get-revision-gui-tests.txt) | #457 | Suffix validation, target-named finish status and the Get Revision action opening a clean dialog. |
| [`843-get-revision-live-historical-content.txt`](843-get-revision-live-historical-content.txt) | #457 | Live CLI: `#2` writes "two", `#head` writes "three", `#have` is up-to-date, and an absolute workspace path with `#1` writes "one". |
| [`844-get-revision-live-missing-revision.txt`](844-get-revision-live-missing-revision.txt) | #457 | Live CLI: a fresh workspace gets exit 1 for `#99` and `#have`, no local file and no have row, then fetches `#2` normally. |
| [`845-get-revision-opened-conflict.txt`](845-get-revision-opened-conflict.txt) | #457 | Opened local edit is kept, a resolve names source #2 over base #3, and have_rev advances. |
| [`846-get-revision-checks.txt`](846-get-revision-checks.txt) | #457 | `cargo check`, full client/GUI suites, original-prose check and `git diff --check`; the expected 829–838 evidence gap is noted. |
| [`847-get-revision-summary.txt`](847-get-revision-summary.txt) | #457 | Source map, verified syntax, test counts and the selector/range residuals. |
| [`848-get-revision-gui-behavior.txt`](848-get-revision-gui-behavior.txt) | #457 | History and standalone-dialog wiring, target confirmation, failure text and why the dialog has no live frame. |

Residual: only decimal, `#head` and `#have` are sync selectors; change, date,
label and revision-range selectors after `#` are not, and a suffix on a
directory expansion applies to every matched file. The standalone dialog
requires an explicit suffix. No live GUI frame was captured; its action,
parser and finish status are unit-tested and the protocol path is live-verified
from the CLI.

## Optional per-view columns (issue #465, 2026-12-08)

Pending and Submitted can now show the reply-backed Client, Stream, Jobs and
Shelved fields, and Workspaces can show Stream and Options. The list replies
still omit most of these fields, so the values are read with the existing
`user-client -o`, `user-fixes -c` and `changes -s shelved` commands. Optional
columns start hidden, persist order/width/visibility with the existing column
state, and are reconciled into old or damaged layouts. A field whose reply has
not arrived shows `—`; a read empty field stays blank. Submitted Shelved is
disabled with a stated reason because submitted changes are not shelves.

| Artifact | Task | Observation |
|---|---|---|
| [`849-optional-columns-design.txt`](849-optional-columns-design.txt) | #465 | Column/data-source matrix, absence rules, source map, persistence compatibility, test list and concurrency note. |
| [`850-optional-columns-focused-tests.txt`](850-optional-columns-focused-tests.txt) | #465 | Focused `optional_column` transcript: 6 passed. |
| [`851-optional-columns-gui-suite.txt`](851-optional-columns-gui-suite.txt) | #465 | Full `cargo test -p forcecraft-gui`: 357 passed. |
| [`852-optional-columns-check-and-build.txt`](852-optional-columns-check-and-build.txt) | #465 | `cargo check`, debug build and GUI/server/fcc SHA-256 values. |
| [`853-optional-columns-checks.txt`](853-optional-columns-checks.txt) | #465 | Original-prose check, evidence-index check and `git diff --check` transcript. |
| [`854-optional-columns-live-seed.txt`](854-optional-columns-live-seed.txt) | #465 | Disposable server, two workspaces, pending/shelved/submitted seed and server read-back. |
| [`855-optional-columns-live-pending.txt`](855-optional-columns-live-pending.txt) | #465 | Pending frame values: Client, real empty Stream, JOB-001 and Shelved yes; placeholder transition. |
| [`856-optional-columns-live-submitted-workspaces.txt`](856-optional-columns-live-submitted-workspaces.txt) | #465 | Submitted Client/Stream/Jobs values and Workspaces Stream/Options values. |
| [`857-optional-columns-pending.png`](857-optional-columns-pending.png) | #465 | Live Pending Changelists frame with Change/User/Description/Files/Client/Stream/Jobs/Shelved. |
| [`858-optional-columns-summary.txt`](858-optional-columns-summary.txt) | #465 | Change summary, test counts, verified behavior and residuals. |

Support frames: [`optional-columns-submitted.png`](optional-columns-submitted.png)
and [`optional-columns-workspaces.png`](optional-columns-workspaces.png).

Residual: Submitted Jobs/Stream reads cover the 200 newest rows; older rows
keep `—`. Shelf file counts appear only when the process learned the files;
an older shelf shows `yes` instead of a guessed count. Only Linux X11 was
exercised, and the server/wire replies were not changed.
## Lock enforcement and administrative recovery (issue #463, 2026-12-08)

Server-only change. `+l` is now checked on the source and destination of a
move, and on the destination of integrate/copy using the destination type. An
explicit `unlock -f -r <reason>` lets a super user recover a lock record only
when it meets the documented orphan criterion (no client, or a client absent
from the active map), and writes a `lock-recovery` JSON audit line naming the
acting admin and the previous owner/client.

| Artifact | Task | Observation |
|---|---|---|
| [`859-lock-enforcement-design.txt`](859-lock-enforcement-design.txt) | #463 | Lock representation, move/integrate rules, target-type choice, supported orphan criterion, admin command, audit fields and unchanged normal-unlock behavior. |
| [`860-move-lock-conflict-tests.txt`](860-move-lock-conflict-tests.txt) | #463 | Source and destination move conflicts refused with `alice@ws1`; two isolated tests pass and the opens stay unchanged. |
| [`861-move-lock-holder-test.txt`](861-move-lock-holder-test.txt) | #463 | The lock holder's own move succeeds and produces ws1 move/delete plus move/add records. |
| [`862-integrate-lock-conflict-test.txt`](862-integrate-lock-conflict-test.txt) | #463 | Integrate into another client's locked target is refused with the owner; no open or resolve is written. |
| [`863-integrate-target-type-and-holder-tests.txt`](863-integrate-target-type-and-holder-tests.txt) | #463 | An existing `binary+l` target opens locked even when the source is plain text; the holder may copy its own file; merge follows the same target-type rule. |
| [`864-lock-restart-persistence-test.txt`](864-lock-restart-persistence-test.txt) | #463 | A `+l` open persists through `metadata::load`; ws2 still gets the owner-attributed move refusal after restart. |
| [`865-admin-lock-recovery-audit-test.txt`](865-admin-lock-recovery-audit-test.txt) | #463 | Orphaned open is removed, recovery names `unknown@orphan-ws`, and the JSON audit carries admin, previous owner/client, depot, reason and result. |
| [`866-recovery-authorization-and-live-lock-tests.txt`](866-recovery-authorization-and-live-lock-tests.txt) | #463 | Non-admin `-f -r` is denied and leaves the orphan; an admin cannot recover a lock owned by a live client. |
| [`867-normal-unlock-semantics-tests.txt`](867-normal-unlock-semantics-tests.txt) | #463 | Plain unlock and `unlock -f` without a reason still clear only the caller's own flag. |
| [`868-lock-enforcement-checks.txt`](868-lock-enforcement-checks.txt) | #463 | Targeted lock suite, full server binary suite, `cargo check`, original-prose check, `git diff --check` and the expected 849–858 evidence-index gap. |

Residual: the recovery action has no GUI surface and is a server/CLI form only;
the orphan criterion recognises a missing client record, not a stale connection;
an orphaned open's resolves and have rows are left untouched; the audit record
uses the configured local JSON path and shipping queue, so an unconfigured
server writes no audit line.

## Typemap canonicalisation and case (issue #467, 2026-12-08)

Two disposable loopback reference servers (one default, one started with `-C1`)
and a disposable ForceCraft server on fresh roots. The fixtures use distinctive
mapped types so a match is visible against the default `text` type, and the
stored table is shown with the vendor comment header stripped.

| Artifact | Task | Observation |
|---|---|---|
| [`869-typemap-ref-bare-text.txt`](869-typemap-ref-bare-text.txt) | #467 | Reference: `typemap -o` keeps a bare `text` row verbatim; `add` reports `text+C`, `files`/`fstat` keep `text+C`, and an unmatched `.log` stays `text`. |
| [`870-typemap-fc-before-fix.txt`](870-typemap-fc-before-fix.txt) | #467 | Pre-change ForceCraft on the same fixture reports `text` for the matched `.txt`, so the canonicalisation was missing. |
| [`871-typemap-ref-base-types.txt`](871-typemap-ref-base-types.txt) | #467 | Reference base-type matrix: text/unicode/utf8/utf16/symlink gain `+C`; binary/apple/resource do not. |
| [`872-typemap-ref-modifiers.txt`](872-typemap-ref-modifiers.txt) | #467 | Reference modifier matrix: `+C` is inserted before ordinary modifiers, `+D` is hidden and suppresses compression, `+F`/`+X` are shown, `+C` is dropped on binary-storage bases, and `add -t text` is left alone. |
| [`873-typemap-ref-case-sensitive.txt`](873-typemap-ref-case-sensitive.txt) | #467 | Reference `Case Handling: sensitive`: `....aaa` matches only `a.aaa`, not `a.AAA`; unmatched files take `text`. |
| [`874-typemap-ref-case-insensitive.txt`](874-typemap-ref-case-insensitive.txt) | #467 | Reference `-C1` (`Case Handling: insensitive`): every case variant matches and the effective type is canonical (`text+CSw`, `binary+l`, `unicode+C`, `utf8+C`). |
| [`875-typemap-fc-after-fix-case.txt`](875-typemap-fc-after-fix-case.txt) | #467 | ForceCraft after the fix: bare `text` becomes `text+C`; exact-case matching matches 873 for every corresponding file. |
| [`876-typemap-fc-after-fix-matrices.txt`](876-typemap-fc-after-fix-matrices.txt) | #467 | ForceCraft after the fix reproduces the 871/872 type matrices; only the lexical row order differs. |
| [`877-typemap-checks.txt`](877-typemap-checks.txt) | #467 | 8 typemap-focused tests pass, the full server binary suite reports 335 passed, plus `cargo check`, original-prose and `git diff --check`. |
| [`878-typemap-summary.txt`](878-typemap-summary.txt) | #467 | Decision, implementation and residual: case-insensitive server mode stays unsupported; wider ForceCraft-only base/modifier validation is unchanged. |

Residual: ForceCraft has no `-C1` equivalent and always reports
`Case Handling: sensitive`, so case-insensitive matching is a deliberate
divergence. The reference rejects `utf16be`/`utf16le`/`utf32*` and `+E` in a
typemap row while ForceCraft accepts them; that pre-existing validation gap was
not changed.

## Replica write/lock forwarding (issue #464, 2026-12-08)

A read replica can forward a small metadata subset to the commit server over
the existing signed replication channel: lock/unlock, property add/delete and
changelist delete. The replica relays the commit server's real reply and never
applies the command locally. Everything else returns an explicit routing error;
an unreachable or failed commit leaves the replica snapshot unchanged.

| Artifact | Task | Observation |
|---|---|---|
| [`879-replication-forward-design.txt`](879-replication-forward-design.txt) | #464 | Topology, transport reuse and the fail-closed boundary. |
| [`880-replication-forward-supported-subset.txt`](880-replication-forward-supported-subset.txt) | #464 | Exact supported forms, refusals, authentication and operator configuration. |
| [`881-replication-forward-unit-tests.txt`](881-replication-forward-unit-tests.txt) | #464 | Subset and fail-closed allowlist tests: 2 passed. |
| [`882-replication-forward-two-server-test.txt`](882-replication-forward-two-server-test.txt) | #464 | Two real processes on loopback: seed, pull, forward, refuse and fail closed. |
| [`883-replication-forward-lock.txt`](883-replication-forward-lock.txt) | #464 | Forwarded lock: commit is locked, replica snapshot stays unlocked. |
| [`884-replication-forward-write.txt`](884-replication-forward-write.txt) | #464 | Forwarded property write and changelist delete; commit owns the row, replica does not. |
| [`885-replication-forward-out-of-subset.txt`](885-replication-forward-out-of-subset.txt) | #464 | `edit` gets the explicit routing error and no local open change. |
| [`886-replication-forward-unreachable.txt`](886-replication-forward-unreachable.txt) | #464 | Stopped commit: precise error, no local row, unchanged change/open state. |
| [`887-replication-forward-checks.txt`](887-replication-forward-checks.txt) | #464 | Targeted tests, post-merge 350-test binary suite, `cargo check`, prose and diff checks. |
| [`888-replication-forward-summary.txt`](888-replication-forward-summary.txt) | #464 | Commit map, verified behavior and residuals. |

Residual: depot-content/multi-frame writes are not forwarded; successful
forwards appear on the replica only after the next pull; forwarding is disabled
until the commit server's `FORCECRAFT_FORWARD_USERS` allowlist is set. See
[`server-replication.md`](../../../server-replication.md) for the topology.
## MFA management (issue #466, 2026-12-08)

Connection > Multi-Factor Authentication now opens a native status, enrollment
and disable dialog. It uses the same `user-mfa` command and session path as the
CLI. The one-time secret, otpauth URI and recovery codes are shown only in the
bounded dialog, never in settings or the log ring, and are cleared on close.
Disable requires a current code and an explicit warning checkbox. No
server-side change was made.

| Artifact | Task | Observation |
|---|---|---|
| [`889-gui-mfa-status.png`](889-gui-mfa-status.png) | #466 | Live GUI frame: enabled status, ten recovery codes remaining, disable controls, no secret. |
| [`890-mfa-gui-design.txt`](890-mfa-gui-design.txt) | #466 | Surface, state machine, bounded capture, redaction and source map. |
| [`891-mfa-gui-tests.txt`](891-mfa-gui-tests.txt) | #466 | Focused MFA tests: 14 passed, including routing, refusal, confirmation and redaction. |
| [`892-mfa-gui-suite-and-check.txt`](892-mfa-gui-suite-and-check.txt) | #466 | Full GUI suite: 363 passed; `cargo check` clean. |
| [`893-mfa-live-enroll-confirm.txt`](893-mfa-live-enroll-confirm.txt) | #466 | Live disposable-server enrollment, confirmation and status with redacted one-time values. |
| [`894-mfa-live-wrong-code-disable.txt`](894-mfa-live-wrong-code-disable.txt) | #466 | Live wrong-code refusal, MFA login with a fresh code, disable and post-disable status. |
| [`895-mfa-gui-live-status.txt`](895-mfa-gui-live-status.txt) | #466 | Frame 889 environment and visible state; enrollment frame intentionally omitted because it carries the secret. |
| [`896-mfa-redaction-proof.txt`](896-mfa-redaction-proof.txt) | #466 | Unit and live proof that secret, URI and codes do not reach settings, logs or command labels. |
| [`897-mfa-checks.txt`](897-mfa-checks.txt) | #466 | Prose, diff, check and test results; expected 859–888 evidence gap. |
| [`898-mfa-summary.txt`](898-mfa-summary.txt) | #466 | Behavior, verified counts, server-change decision and residuals. |

Residual: the CLI exits 1 on a successful confirm/disable because the server
acknowledgement uses an 8-prefixed message id; the GUI uses the acknowledgement
text. The enrollment surface is unit-tested rather than captured live because
the live frame would contain the real one-time secret. Only Linux X11 was
exercised for the GUI frame.
## Batch 2 server security review (2026-12-08)

Seven verified server findings from the independent batch 2 review are fixed on
`fix/review-server-security`. The replica now authenticates the end user before
forwarding, MFA challenges are bound to the password account, `+l` survives
type-change requests and submit, MFA codes are redacted from the audit log,
self-disable requires a code even for super users, unshelve primes only its
named shelf, and a replica serves `sync`/`update` from its own snapshot. The
duplicate store iterators were reviewed and deliberately left separate.

| Artifact | Task | Observation |
|---|---|---|
| [`899-server-auth-forward-design.txt`](899-server-auth-forward-design.txt) | server review | Finding 1: challenge ordering, security=0 behavior and HMAC/allowlist preservation. |
| [`900-server-mfa-account-binding.txt`](900-server-mfa-account-binding.txt) | server review | Finding 2: stored password account, mismatch refusal and cross-user test. |
| [`901-server-lock-type-preservation.txt`](901-server-lock-type-preservation.txt) | server review | Finding 3: `+l` rejection on edit/move/reopen, submit backstop and two-client test. |
| [`902-server-mfa-audit-redaction.txt`](902-server-mfa-audit-redaction.txt) | server review | Finding 4: audit argument redaction and the code-absent test. |
| [`903-server-mfa-self-disable.txt`](903-server-mfa-self-disable.txt) | server review | Finding 5: self-disable always needs a code; super-user other-account path and docs. |
| [`904-server-unshelve-targeted-prime.txt`](904-server-unshelve-targeted-prime.txt) | server review | Finding 6: named-shelf parsing and the unrelated-shelf test. |
| [`905-server-replica-sync.txt`](905-server-replica-sync.txt) | server review | Finding 7: replica `sync`/`update`, read-set docs and the live two-process test. |
| [`906-server-replica-registration-order.txt`](906-server-replica-registration-order.txt) | server review | Finding 8: no user/client registration for forwarded or rejected commands. |
| [`907-server-fix-tests.txt`](907-server-fix-tests.txt) | server review | Two-server authentication test, MFA cross-user test and full binary suite. |
| [`908-server-fix-checks.txt`](908-server-fix-checks.txt) | server review | `cargo check`, prose, diff, the finding 9 decision and residuals. |

Residual: forwarded commands still return only the commit reply and are not
applied to the replica snapshot until the next pull; `sync` materialization
uses the replica snapshot and does not refresh it; the duplicate store iterators
remain separate because a shared generic row decoder would enlarge the diff
without changing behavior.
Residual: the server review branch changes the successful confirm/disable
acknowledgement to the normal success prefix; until it merges, a CLI run of
those two commands still exits 1. The GUI no longer depends on the sentence and
uses the command flag. The enrollment surface is unit-tested rather than
captured live because the live frame would contain the real one-time secret.
Only Linux X11 was exercised for the GUI frame.

## Batch 2 review fixes (GUI/client, 2026-12-08)

The GUI/client review fixes remove the MFA wording-based success path, clear a
partial enrollment capture on every error, stop treating every non-error shelf
promotion reply as a promotion, and drop an unused cancel report constructor.
No server source file was edited here. The MFA success tests exercise the
dialog state machine; the server branch that changes the acknowledgement ids
merges first and owns records 899–908.

| Artifact | Task | Observation |
|---|---|---|
| [`909-mfa-success-classification.txt`](909-mfa-success-classification.txt) | Review batch 2 | The GUI uses the command error flag and the normal status; the acknowledgement is displayed, not matched. |
| [`910-mfa-success-tests.txt`](910-mfa-success-tests.txt) | Review batch 2 | Focused MFA suite: 19 passed; normal ack, closed-dialog and real-error cases. |
| [`911-mfa-enrollment-error-capture.txt`](911-mfa-enrollment-error-capture.txt) | Review batch 2 | Every enrollment error path clears the raw capture; `MfaEnrollment` no longer derives Debug. |
| [`912-mfa-enrollment-error-tests.txt`](912-mfa-enrollment-error-tests.txt) | Review batch 2 | Partial-capture test: a transport error and a parse error both leave no secret. |
| [`913-shelf-promotion-acknowledgement.txt`](913-shelf-promotion-acknowledgement.txt) | Review batch 2 | The promotion reply is captured; only the real success record closes the dialog and claims promotion. |
| [`914-shelf-promotion-tests.txt`](914-shelf-promotion-tests.txt) | Review batch 2 | Focused shelf suite: 5 passed, including no-shelved-files and already-global. |
| [`915-cancel-report-helper-removal.txt`](915-cancel-report-helper-removal.txt) | Review batch 2 | `CancelReport::before_start` removed; client 104 + 25 tests pass; cancellation behavior unchanged. |
| [`916-gui-client-check-and-tests.txt`](916-gui-client-check-and-tests.txt) | Review batch 2 | GUI 370 passed, client 104 + 25 passed, `cargo check` clean. |
| [`917-mfa-account-target-and-redaction.txt`](917-mfa-account-target-and-redaction.txt) | Review batch 2 | No other-user operand; secret, URI and codes stay out of settings, logs, status and errors. |
| [`918-review-fix-summary.txt`](918-review-fix-summary.txt) | Review batch 2 | Finding map, checks, evidence-index gap and residuals. |

## Batch 2 server protocol review (2026-12-08)

Eight verified protocol findings from the independent batch 2 review are fixed
on `fix/review-server-protocol`. Shelf metadata now follows the owner and
global-read rule in the change form and describe paths. Reshelve and unshelve
validate the target change before copying or opening anything. The property
listen flag no longer hides an accompanying add or delete from the read-only
classifier. A qualified `sync #rev` operand matches only the named path, a move
needs an open source owned by the caller, a sync preview leaves resolve state
alone, and administrative lock recovery revalidates the orphan criterion under
the same write guard that removes the open.

| Artifact | Task | Observation |
|---|---|---|
| [`919-server-shelf-metadata-gating.txt`](919-server-shelf-metadata-gating.txt) | server protocol review | Finding 1: change form and describe apply the shelf visibility rule; private hidden, readable global visible, owner visible. |
| [`920-server-reshelve-target.txt`](920-server-reshelve-target.txt) | server protocol review | Finding 2: reshelve validates an explicit target or allocates one; cross-user, submitted and missing targets are refused without inserts. |
| [`921-server-unshelve-target-owner.txt`](921-server-unshelve-target-owner.txt) | server protocol review | Finding 3: `-c` must name a visible target before opens are added. |
| [`922-server-property-readonly.txt`](922-server-property-readonly.txt) | server protocol review | Finding 4: `-l` alone stays read-only; `-l` with `-a` or `-d` is a mutation, audited and persisted. |
| [`923-server-qualified-sync.txt`](923-server-qualified-sync.txt) | server protocol review | Finding 5: basename fallback only for unqualified operands; qualified `#rev` touches one path. |
| [`924-server-move-source-open.txt`](924-server-move-source-open.txt) | server protocol review | Finding 6: move refuses without an open source on this client and writes no destination open. |
| [`925-server-sync-preview-resolve.txt`](925-server-sync-preview-resolve.txt) | server protocol review | Finding 7: `sync -n` computes the open-file preview without upserting a resolve row. |
| [`926-server-unlock-recovery-toctou.txt`](926-server-unlock-recovery-toctou.txt) | server protocol review | Finding 8: orphan revalidation and removal share one write guard; a live second pass is refused. |
| [`927-server-protocol-fix-tests.txt`](927-server-protocol-fix-tests.txt) | server protocol review | Focused and full binary runs, check, prose and diff results. |
| [`928-server-protocol-fix-summary.txt`](928-server-protocol-fix-summary.txt) | server protocol review | Finding map, deferred items, residual risks and file scope. |

Deferred for separate issues: forwarded-frame replay inside the 300 s window
still needs a persisted monotonic counter or nonce; a `getrandom` failure still
falls back instead of failing closed; forwarding still opens one commit
connection per command. None of these were changed here.

Residual: the tests drive the in-process handler, not a live multi-process
server. The lock-recovery test simulates the second pass by making the client
record live before the guarded removal rather than pausing a real thread.

## Saved job view columns (2026-12-08)

Issue #468 adds an optional Jobs column layout to each saved job view. The
layout stores order, widths and visibility, is applied when the view is
applied, and is reconciled against the current Jobs schema when used. A view
without a layout, including an older record or a damaged entry, keeps using
the global header-chooser layout. The change is confined to `Gui/src/main.rs`
and these documents; no server or client-core code changed.

| Artifact | Task | Observation |
|---|---|---|
| [`929-jobview-columns-design.txt`](929-jobview-columns-design.txt) | #468 | Model, storage keys, reconciliation and source map. |
| [`930-jobview-columns-save-apply.txt`](930-jobview-columns-save-apply.txt) | #468 | New-view snapshot, existing-layout preservation and apply path. |
| [`931-jobview-columns-relaunch.txt`](931-jobview-columns-relaunch.txt) | #468 | Restore order and the active view's layout after a restart. |
| [`932-jobview-columns-malformed.txt`](932-jobview-columns-malformed.txt) | #468 | Incomplete `cols` entries are ignored and fall back to the chooser. |
| [`933-jobview-columns-removed.txt`](933-jobview-columns-removed.txt) | #468 | Removed and newer ids are dropped; current schema ids are appended. |
| [`934-jobview-columns-reset.txt`](934-jobview-columns-reset.txt) | #468 | Reset restores the applied view's layout; Default resets to the schema. |
| [`935-jobview-columns-global-fallback.txt`](935-jobview-columns-global-fallback.txt) | #468 | The global chooser layout and a view layout stay separate. |
| [`936-jobview-columns-tests.txt`](936-jobview-columns-tests.txt) | #468 | Focused job-view run: 12 passed. |
| [`937-jobview-columns-check.txt`](937-jobview-columns-check.txt) | #468 | Full GUI suite, check, prose, evidence-index and diff results. |
| [`938-jobview-columns-summary.txt`](938-jobview-columns-summary.txt) | #468 | Summary, behavior and residuals. |

Residual: the per-view switching is verified through the in-process GUI model
and the settings round-trip, not a new live server frame. Sort order remains
per tab, and only the Jobs table has saved views.

## Persistent-session lock evaluation (2026-12-08)

Issue #477 keeps the existing `Arc<RwLock<State>>` after measuring it with one
process that holds many protocol connections open and runs many commands per
connection. Read-only sessions never block on the shared lock. A 25-percent
write mix reaches 52,798 commands/s at p99 3.4 ms with 64 sessions and 16,018
commands/s at p99 27.4 ms with 256. The all-write storm saturates above 128
sessions: 11,404 commands/s at 64, 8,497 at 128 and 4,800 at 256, with the write
queue at the session count and the guard held for 0.85 of one core at 256.
The write guard itself averages 0.035 ms; the tail is queueing behind many
short writers. A striped/row-lock rewrite would have to redesign the
cross-map checks and the consistent persistence snapshot, so it is not the
bounded change the issue allowed.

| Artifact | Task | Observation |
|---|---|---|
| [`939-locking-harness.txt`](939-locking-harness.txt) | #477 | One-process, many-connection method, counters, environment and exact flags. |
| [`940-locking-instrumentation.txt`](940-locking-instrumentation.txt) | #477 | Instrumented guard wrapper, default-off behavior, build and targeted test. |
| [`941-locking-read-scaling.txt`](941-locking-read-scaling.txt) | #477 | 1/64/256 read sessions: zero blocked shared acquisitions. |
| [`942-locking-mixed-128.txt`](942-locking-mixed-128.txt) | #477 | 25-percent writes at 64 and 128 sessions. |
| [`943-locking-mixed-256.txt`](943-locking-mixed-256.txt) | #477 | 25-percent writes at 256 sessions. |
| [`944-locking-write-128.txt`](944-locking-write-128.txt) | #477 | Write-only at 64 and 128 sessions; the scaling knee. |
| [`945-locking-write-256.txt`](945-locking-write-256.txt) | #477 | Write-only at 256 sessions; measured saturation. |
| [`946-locking-wait-detail.txt`](946-locking-wait-detail.txt) | #477 | Raw wait, queue and hold lines behind the tables. |
| [`947-locking-decision.txt`](947-locking-decision.txt) | #477 | Keep the current lock; reasons and the bounded follow-up. |
| [`948-locking-checks-residual.txt`](948-locking-checks-residual.txt) | #477 | Checks, no-stats control, residuals and file scope. |

Residual: the run is loopback, plain TCP and tmpfs; the harness omits the final
`release2` acknowledgement to reuse a connection, so it exercises handlers and
locks but not the product client's close path. The all-write shape is
`user-add` only; submit, shelve and sync bursts are not covered.
## Cross-root folder diff content probe (2026-12-08)

Issue #469 follows folder classification with a bounded `user-print -q`
payload probe for same-revision pairs on different roots. It compares at most
32 pairs at 1 MiB per side, labels a completed match "content verified", moves a
completed difference to Changed, and leaves every unprobed or unreadable row as
revision identity only. `user-print` exposes no digest and no raw-text mode, so
text revisions are compared in the server's printed UTF-8 form; binary
revisions use the raw payload.

| Artifact | Task | Observation |
|---|---|---|
| [`949-folder-diff-byte-probe-design.txt`](949-folder-diff-byte-probe-design.txt) | #469 | Problem, supported command, protocol limit, bounds and state model. |
| [`950-folder-diff-byte-probe-implementation.txt`](950-folder-diff-byte-probe-implementation.txt) | #469 | Queue, probe schedule, row labels, notice and preserved behaviour. |
| [`951-folder-diff-byte-probe-equal.txt`](951-folder-diff-byte-probe-equal.txt) | #469 | Equal payloads stay Identical and become content verified. |
| [`952-folder-diff-byte-probe-different.txt`](952-folder-diff-byte-probe-different.txt) | #469 | Different payloads move the row to Changed and update counts. |
| [`953-folder-diff-byte-probe-unavailable.txt`](953-folder-diff-byte-probe-unavailable.txt) | #469 | Unreadable sides stay revision identity only and never claim equality. |
| [`954-folder-diff-probe-size-cap.txt`](954-folder-diff-probe-size-cap.txt) | #469 | 32-pair queue and 1 MiB per-file cap with explicit notice text. |
| [`955-folder-diff-probe-same-revision-text.txt`](955-folder-diff-probe-same-revision-text.txt) | #469 | Same-revision text pairs are probed; text uses the printed UTF-8 form. |
| [`956-folder-diff-probe-tests.txt`](956-folder-diff-probe-tests.txt) | #469 | Focused folder diff run: 16 passed. |
| [`957-folder-diff-probe-check.txt`](957-folder-diff-probe-check.txt) | #469 | Full GUI suite, check, prose, evidence-index and diff results. |
| [`958-folder-diff-probe-summary.txt`](958-folder-diff-probe-summary.txt) | #469 | Delivered behaviour, protocol limit, files and residuals. |

Residual: the probe's live progress frame was not captured. Only the first 32
same-revision pairs and the first 1 MiB of each side are proven.
## Server command line and checkpoint modes (2026-12-08)

Issue #506 replaces the permissive startup that ignored unknown arguments. The
server parses the documented option set, resolves explicit option over
environment over default, rejects an unknown option before touching a root or
binding a socket, and runs checkpoint/journal modes without entering the
listener loop. Case-insensitive mode is refused explicitly because it is not
implemented.

| Artifact | Task | Observation |
|---|---|---|
| [`959-server-cli-parse.txt`](959-server-cli-parse.txt) | #506 | Parser coverage for the supported options, values, ports and mode flags. |
| [`960-server-cli-precedence.txt`](960-server-cli-precedence.txt) | #506 | Explicit option beats environment; environment beats the default. |
| [`961-server-cli-unknown-option.txt`](961-server-cli-unknown-option.txt) | #506 | Unknown option exits 2 with no root and no listener; `-C1` is rejected. |
| [`962-server-cli-live-root-port-log.txt`](962-server-cli-live-root-port-log.txt) | #506 | Live `-r`, `-p`, `-L`, `-J`, pid file and quiet startup. |
| [`963-server-cli-journal-option.txt`](963-server-cli-journal-option.txt) | #506 | `-J` selects the active journal and the rotated generation. |
| [`964-server-cli-checkpoint.txt`](964-server-cli-checkpoint.txt) | #506 | `-jc` writes a SQLite checkpoint, manifests and a truncated journal. |
| [`965-server-cli-checkpoint-no-listen.txt`](965-server-cli-checkpoint-no-listen.txt) | #506 | A held port proves checkpoint mode never binds. |
| [`966-server-cli-journal-rotate.txt`](966-server-cli-journal-rotate.txt) | #506 | `-jj` writes numbered journal generations and truncates the active file. |
| [`967-server-cli-dump-verify-gzip.txt`](967-server-cli-dump-verify-gzip.txt) | #506 | `-jd`, `-z`, `-Z` and `-jv` cover plain and compressed snapshots. |
| [`968-server-cli-help-and-residual.txt`](968-server-cli-help-and-residual.txt) | #506 | Help text, daemon/inetd/maintenance behavior and the remaining limits. |

Residual: journal snapshots remain full JSON state snapshots rather than an
append-only record stream, so no journal restore mode is offered. Gzip output
uses the system `gzip` command. The live runs used empty disposable roots; a
large-root recovery drill is not part of this record.
## Expanded thumbnail formats and scene previews (2026-12-08)

Issue #470 keeps the list/80/120/160 grid and extends its pixel sources. PNG
decodes directly, JPEG/GIF/BMP/WebP use a bounded conversion to a 160 px PNG,
and a stored `thumb` revision attribute supplies a preview for any row that has
one, including `.ma`/`.mb` scene files. A scene row without a stored preview
keeps an explicit reason. The source byte/side/pixel caps and the 256-entry,
64 MiB and 48-megapixel cache caps are unchanged.

| Artifact | Task | Observation |
|---|---|---|
| [`969-live-thumb80-formats.png`](969-live-thumb80-formats.png) | #470 | Live 80 px grid: PNG, GIF, BMP, JPEG, WebP and a stored scene preview render; broken PNG and missing scene preview are explicit. |
| [`970-live-thumb160-formats.png`](970-live-thumb160-formats.png) | #470 | Live 160 px grid with the same sources and the full reason lines. |
| [`971-thumbnail-formats-design.txt`](971-thumbnail-formats-design.txt) | #470 | Source priority, format paths, bounds and refusal vocabulary. |
| [`972-thumbnail-conversion-path.txt`](972-thumbnail-conversion-path.txt) | #470 | Converter selection, limits, timeout, output validation and cleanup. |
| [`973-thumbnail-stored-attribute.txt`](973-thumbnail-stored-attribute.txt) | #470 | Folder fstat pass, hex PNG attribute, cache accounting and table bounds. |
| [`974-thumbnail-maya-missing.txt`](974-thumbnail-maya-missing.txt) | #470 | Missing scene preview reason and the live `nothumb.ma` check. |
| [`975-thumbnail-tests.txt`](975-thumbnail-tests.txt) | #470 | Focused 17-test run and the new coverage. |
| [`976-thumbnail-full-check.txt`](976-thumbnail-full-check.txt) | #470 | Full GUI suite, check, prose, diff and the reserved evidence range. |
| [`977-live-thumbnail-formats.txt`](977-live-thumbnail-formats.txt) | #470 | Live environment, seed, observed frames and cache lines. |
| [`978-thumbnail-summary.txt`](978-thumbnail-summary.txt) | #470 | Behavior summary, checks and residuals. |

Residual: local non-PNG decoding needs a local converter; without one the tile
is an explicit reason. The stored-preview pass is limited to listings that
contain a scene file. Only X11 was exercised.

## Documented filetype semantics (2026-12-08)

Issue #507 implements the observable part of the documented type modifiers.
Submit-time keyword expansion covers `+k` and the `+ko` subset and runs only for
text-storage bases; binary bytes are never rewritten. Downloads carry the type
and derive `ro`/`rw`/`rox`/`rwx` workspace modes, and `+m` restores the stored
modification time. Untyped adds and reconcile entries ask the client for a
text/binary/executable detection while a matching typemap row still wins.
Historical aliases expand to base plus modifiers, `+S<n>` retains up to three
revisions, and archive-trigger storage is refused rather than approximated.

| Artifact | Task | Observation |
|---|---|---|
| [`979-filetype-keyword-expansion.txt`](979-filetype-keyword-expansion.txt) | #507 | Keyword forms, values, UTC/TZ handling, determinism and binary safety. |
| [`980-filetype-keyword-fixture.txt`](980-filetype-keyword-fixture.txt) | #507 | Full-keyword and `+ko` fixture bytes plus the forced-sync frame. |
| [`981-filetype-mode-bits.txt`](981-filetype-mode-bits.txt) | #507 | `+x`, `+w` and `+m` on download close, edit and upload. |
| [`982-filetype-mode-tests.txt`](982-filetype-mode-tests.txt) | #507 | Mode-bit integration and client unit results. |
| [`983-filetype-auto-detect.txt`](983-filetype-auto-detect.txt) | #507 | Detection heuristic, typemap precedence, add and reconcile flow. |
| [`984-filetype-auto-detect-tests.txt`](984-filetype-auto-detect-tests.txt) | #507 | Client detector, add and reconcile fixtures. |
| [`985-filetype-alias-expansion.txt`](985-filetype-alias-expansion.txt) | #507 | Historical alias matrix and canonical storage. |
| [`986-filetype-storage-retention.txt`](986-filetype-storage-retention.txt) | #507 | Storage modifiers, explicit refusals and `+S<n>` retention. |
| [`987-filetype-checks.txt`](987-filetype-checks.txt) | #507 | Server/client suites, check, prose and diff results. |
| [`988-filetype-summary.txt`](988-filetype-summary.txt) | #507 | Delivered behaviour, files and residuals. |

Residual: `+C` and `+D` keep their type token but the content-addressed store
uses one full body per digest, so only `+F` describes the physical shape
exactly; `+X` and `+E` are rejected. Keyword rewriting is skipped above 64 MiB
per body. The DateTime family reports UTC. The checks drive the in-process
handler and the client library rather than a separate remote host.

## Bounded Preview syntax highlighting (2026-12-08)

Issue #471 adds a local, line-local highlighter to the Preview tab for Rust,
Python, shell, JSON, YAML, TOML, C/C++ and Markdown. It paints token spans over
the existing decoded lines and leaves the byte cap, line/character cap,
selection, copy and raw view untouched. Unknown extensions, truncated previews
and over-long lines take the original plain painter. No network call, external
process, grammar download, theme asset or bundled font was added.

| Artifact | Task | Observation |
|---|---|---|
| [`989-gui-preview-syntax-rust.png`](989-gui-preview-syntax-rust.png) | #471 | Live preview of `//depot/src/main.rs` with the Rust badge; `fn`, `main`, the string and the body are painted from token spans. |
| [`990-gui-preview-syntax-raw.png`](990-gui-preview-syntax-raw.png) | #471 | Live preview of `//depot/src/hello.txt`: unknown extension, no badge, exact plain text. |
| [`991-preview-syntax-design.txt`](991-preview-syntax-design.txt) | #471 | Data model, paint flow, bounds, theme mapping and fallback rules. |
| [`992-preview-syntax-formats.txt`](992-preview-syntax-formats.txt) | #471 | Extension map and per-format token rules. |
| [`993-preview-syntax-caps-fallback.txt`](993-preview-syntax-caps-fallback.txt) | #471 | Byte/line/render caps, fallback matrix and text-equality argument. |
| [`994-preview-syntax-tests.txt`](994-preview-syntax-tests.txt) | #471 | Focused 12-test run and coverage map. |
| [`995-preview-syntax-check.txt`](995-preview-syntax-check.txt) | #471 | `cargo check` and the full 387-test GUI suite. |
| [`996-preview-syntax-checks.txt`](996-preview-syntax-checks.txt) | #471 | Prose, diff and evidence-index results, including the reserved predecessor range. |
| [`997-preview-syntax-summary.txt`](997-preview-syntax-summary.txt) | #471 | Live observation, source map and summary. |
| [`998-preview-syntax-residual.txt`](998-preview-syntax-residual.txt) | #471 | Residual limits and explicit non-goals. |

Residual: highlighting is line-local, so a block comment or triple-quoted string
that continues on the next line restarts plain. It is a lexical preview aid, not
a parser. An over-cap file was not recaptured live; the byte cap stays covered
by 348–357 and the new line/character fallback test.

## Bounded media preview (2026-12-08)

Issue #472 adds one decoded media type to the Preview tab: uncompressed PCM WAV
renders as a bounded waveform with sample rate, channel count, bit depth,
duration and frame count. Compressed audio and every video container state the
exact no-decoder/no-codec-assets blocker and offer the existing validated
external-open action. No playback, audio output, frame extraction or bundled
codec asset is added. Text, Markdown, image and binary routing and the shared
byte cap are unchanged.

| Artifact | Task | Observation |
|---|---|---|
| [`1019-media-preview-design.txt`](1019-media-preview-design.txt) | #472 | Classification, fetch flow, external-open path and the no-player boundary. |
| [`1020-media-preview-wav-sample.txt`](1020-media-preview-wav-sample.txt) | #472 | Deterministic 8 kHz/16-bit mono PCM fixture and decoded metadata. |
| [`1021-media-preview-waveform.txt`](1021-media-preview-waveform.txt) | #472 | Accepted PCM shapes, pre-decode refusals and waveform/decode bounds. |
| [`1022-media-preview-unsupported-codec.txt`](1022-media-preview-unsupported-codec.txt) | #472 | Non-PCM WAV tag, MP3 and MP4 reasons and the external-player action. |
| [`1023-media-preview-time-cap.txt`](1023-media-preview-time-cap.txt) | #472 | A 700-second stream refused at the 600-second cap before decode. |
| [`1024-media-preview-over-cap.txt`](1024-media-preview-over-cap.txt) | #472 | Audio shares the preview payload cap and refuses over-cap bytes. |
| [`1025-media-preview-missing-local.txt`](1025-media-preview-missing-local.txt) | #472 | Depot-only selection with no local copy and the sync/mapping remedy. |
| [`1026-media-preview-tests.txt`](1026-media-preview-tests.txt) | #472 | Focused 9-test run and coverage map. |
| [`1027-media-preview-check.txt`](1027-media-preview-check.txt) | #472 | `cargo check`, the 405-test GUI suite and repository checks. |
| [`1028-media-preview-summary.txt`](1028-media-preview-summary.txt) | #472 | Delivered behaviour, source map and residuals. |

Residual: the waveform is amplitude-only and not a transport. Video and
compressed audio remain external-open states because this build has no decoder
and bundles no codec assets. WAV beyond the byte, time, frame or sample-data
limit is refused rather than partially decoded. No live GUI frame was captured
for this change; the supported sample and failure paths are deterministic
parser and reader tests, while the shared preview renderer is covered by
348–357.
## Client machine-readable and global output (2026-12-08)

Issue #508 adds `-Mj` JSON lines, `-z` tagged records, `-G` Python-compatible
marshal records for record-producing commands, `-s` message-type prefixes,
`-I` progress on stderr, and `-x`/`-b` argument batches. The default text path
is unchanged. Golden records cover `files`, `fstat`, `changes`, `opened`,
`print` and error output, and every `-Mj` line is parsed as JSON.

| Artifact | Task | Observation |
|---|---|---|
| [`999-client-output-options.txt`](999-client-output-options.txt) | #508 | Option surface, conflict refusal, `-b` without `-x` and unit coverage. |
| [`1000-json-records.txt`](1000-json-records.txt) | #508 | Live `-Mj` records for files, fstat, changes, print and opened, parsed as JSON. |
| [`1001-tagged-records.txt`](1001-tagged-records.txt) | #508 | `-z` record shape, escaping, and warning/error records. |
| [`1002-marshalled-records.txt`](1002-marshalled-records.txt) | #508 | Python `marshal` round-trip and the explicit raw-command refusal. |
| [`1003-message-tags.txt`](1003-message-tags.txt) | #508 | `-s` info, warning, error and data prefixes. |
| [`1004-progress.txt`](1004-progress.txt) | #508 | `-I` download progress on stderr with clean command output. |
| [`1005-argument-batches.txt`](1005-argument-batches.txt) | #508 | `-x` file expansion and `-b 2` batch concatenation. |
| [`1006-human-output-stability.txt`](1006-human-output-stability.txt) | #508 | Default human output and byte counts. |
| [`1007-checks.txt`](1007-checks.txt) | #508 | Client and server test, check, prose and diff results. |
| [`1008-client-output-summary.txt`](1008-client-output-summary.txt) | #508 | Implemented options, schema, tests and residuals. |

Residual: `-G` supports record-producing commands only; raw print, diff,
annotate/grep and graph payloads are refused before connecting. Progress shares
stderr with diagnostic records, so a machine consumer should read stdout or
ignore `progress:` lines. None of the options changes the wire command or exit
status.

## Fail closed when OS randomness is unavailable (2026-12-08)

Issue #517 removes the time/process/counter/SHA-256 fallback from the security
random helper. A failed operating-system source now refuses the operation
instead of producing predictable material. Login challenges and tickets, MFA
enrollment and confirmation, recovery-code salts and password salts all return
an explicit error, leave no partial state and write a refusal record to the
audit trail. The dm-* correlation identifier is unchanged because it is not a
credential.

| Artifact | Task | Observation |
|---|---|---|
| [`1009-rng-failclosed-design.txt`](1009-rng-failclosed-design.txt) | #517 | Problem, decision, security scope and the non-security correlation exception. |
| [`1010-rng-failclosed-helper.txt`](1010-rng-failclosed-helper.txt) | #517 | Result-returning helper, error type, readiness probe and removed fallback. |
| [`1011-rng-failclosed-challenge.txt`](1011-rng-failclosed-challenge.txt) | #517 | Per-connection challenge generation and refusal before deferral. |
| [`1012-rng-failclosed-ticket.txt`](1012-rng-failclosed-ticket.txt) | #517 | Ticket and proof challenge generated before state; login and MFA refusal. |
| [`1013-rng-failclosed-mfa.txt`](1013-rng-failclosed-mfa.txt) | #517 | Secret, recovery codes and salts return errors; enroll and confirm gate. |
| [`1014-rng-failclosed-password.txt`](1014-rng-failclosed-password.txt) | #517 | Salt failure at change time and both legacy-upgrade paths. |
| [`1015-rng-failclosed-audit.txt`](1015-rng-failclosed-audit.txt) | #517 | Refusal audit record and its relation to the ordinary request line. |
| [`1016-rng-failclosed-tests.txt`](1016-rng-failclosed-tests.txt) | #517 | Test-only failure switch and the five refusal tests. |
| [`1017-rng-failclosed-checks.txt`](1017-rng-failclosed-checks.txt) | #517 | 389-test run, check, prose and whitespace results. |
| [`1018-rng-failclosed-summary.txt`](1018-rng-failclosed-summary.txt) | #517 | Delivered behaviour, files and residuals. |

Residual: the dm-* correlation value remains time-based but is never used as a
credential. The forced-failure tests use the in-process handler rather than a
two-process run with a broken OS source.

## Client utility commands (2026-12-08)

Issue #509 adds four local commands. `aliases` parses the configured alias file,
expands an alias with its arguments before dispatch and reports cycles.
`ignores` lists the ordered patterns with their source and line and applies the
same rules to add, reconcile and status scans. `set` lists client variables
with the first source and edits the settings store; secret values stay hidden.
`tickets` lists the current user's ticket metadata from the file or keyring
store without printing a ticket value.

| Artifact | Task | Observation |
|---|---|---|
| [`1029-client-utils-aliases-design.txt`](1029-client-utils-aliases-design.txt) | #509 | Alias file discovery, grammar, expansion order, arguments, cycles and reserved utility names. |
| [`1030-client-utils-alias-expansion.txt`](1030-client-utils-alias-expansion.txt) | #509 | Live listing, expansion to local commands and JSON records. |
| [`1031-client-utils-alias-recursion.txt`](1031-client-utils-alias-recursion.txt) | #509 | Live two-name cycle, self-reference and malformed-line behavior. |
| [`1032-client-utils-ignores-rules.txt`](1032-client-utils-ignores-rules.txt) | #509 | Pattern model, precedence, matching and live listing with sources. |
| [`1033-client-utils-ignores-exclusion.txt`](1033-client-utils-ignores-exclusion.txt) | #509 | Add operand filtering and the reconcile/status scan exclusion. |
| [`1034-client-utils-set-precedence.txt`](1034-client-utils-set-precedence.txt) | #509 | Command/env/config/default precedence, store editing and secret redaction. |
| [`1035-client-utils-ticket-listing.txt`](1035-client-utils-ticket-listing.txt) | #509 | Current-user rows, expiry fields, backends and value redaction. |
| [`1036-client-utils-tests.txt`](1036-client-utils-tests.txt) | #509 | New unit and command-level coverage; exact test counts. |
| [`1037-client-utils-checks.txt`](1037-client-utils-checks.txt) | #509 | Test, check, prose and whitespace results plus the dependency range note. |
| [`1038-client-utils-summary.txt`](1038-client-utils-summary.txt) | #509 | Delivered behavior, file scope and residuals. |

Residual: alias expansion does not rewrite the topic word of `fcc help` or text
inside a specification form. Ignore matching is case-sensitive and does not
implement escaped trailing spaces. `set` edits the P4ENVIRO store, so a value
supplied only by P4CONFIG is listed but not edited there. A ticket with no
recorded expiry shows the field as unknown.

## Forwarded-frame replay protection (2026-12-08)

Issue #516 binds a per-replica identity and strictly increasing counter to every
forwarded write or lock frame. Both values are inside the HMAC. The commit
server persists the highest accepted counter in the authoritative metadata
store, advances it in one transaction before the inner command runs, and refuses
duplicate, stale and out-of-window frames. A captured frame therefore cannot be
applied twice, including after a commit-server restart. Rebuild rotation and the
plaintext policy are documented; the allowlist, command subset and fail-closed
behaviour are unchanged.

| Artifact | Task | Observation |
|---|---|---|
| [`1039-forward-replay-design.txt`](1039-forward-replay-design.txt) | #516 | Threat model, decision, invariants and why the clock window is retained. |
| [`1040-forward-replay-signature.txt`](1040-forward-replay-signature.txt) | #516 | Outer fields, signed byte layout and the full verification order. |
| [`1041-forward-replay-counter-store.txt`](1041-forward-replay-counter-store.txt) | #516 | Replica `forward.state` allocation and the atomic metadata-store row. |
| [`1042-forward-replay-reset-plaintext.txt`](1042-forward-replay-reset-plaintext.txt) | #516 | Rebuild and rotation, restored-server case, plaintext and fail-closed list. |
| [`1043-forward-replay-case.txt`](1043-forward-replay-case.txt) | #516 | Captured frame replayed after a newer write; refusal and unchanged value. |
| [`1044-forward-replay-restart.txt`](1044-forward-replay-restart.txt) | #516 | Same root, new process: replay refused, fresh counter accepted. |
| [`1045-forward-replay-unit-tests.txt`](1045-forward-replay-unit-tests.txt) | #516 | Signature, counter-store and replica-state unit coverage. |
| [`1046-forward-replay-checks.txt`](1046-forward-replay-checks.txt) | #516 | Targeted test, check, prose and whitespace results. |
| [`1047-forward-replay-docs.txt`](1047-forward-replay-docs.txt) | #516 | Replication, security and index documentation changes. |
| [`1048-forward-replay-summary.txt`](1048-forward-replay-summary.txt) | #516 | Delivered behaviour, files and residual limits. |

Residual: the counter protects captured frames, not a holder of the shared
secret. A crash between the counter commit and the handler loses one legitimate
command, which the client must retry with a fresh counter. Rows for abandoned
identities are not pruned. A commit server restored from an older backup can
leave a replica below the restored floor until the operator rotates that
identity. Forwarding remains a bounded metadata-only subset.
## Charset boundary (2026-12-08)

Issue #473 resolves the charset boundary. [Decision
0009](../../../decisions/0009-charset-boundary.md) keeps per-connection conversion
out of scope for the 0.2.x line. `-C`/`-Q` and the configured charset names
accept UTF-8 spellings only and refuse every other value before connecting
(#513); the server refuses non-UTF-8 command arguments instead of replacing
bytes; preview, diff, merged editing and form import keep their explicit
non-UTF-8 errors. The GUI status text names the same limit. Records 1049-1058
follow; records 1029-1038 (#509) are already merged and 1039-1048 (#516) merges
before this change, so the merged set is contiguous 1-1058.

| Artifact | Task | Observation |
|---|---|---|
| [`1049-charset-decision.txt`](1049-charset-decision.txt) | #473 | Fixed-UTF-8 decision, refused conversion options and the reasons. |
| [`1050-charset-cli-utf8.txt`](1050-charset-cli-utf8.txt) | #473 | UTF-8 aliases accepted through short, clustered and configured paths. |
| [`1051-charset-cli-refusals.txt`](1051-charset-cli-refusals.txt) | #473 | `-C`, `-Q`, long forms and an empty value refused with #513. |
| [`1052-charset-env-refusal.txt`](1052-charset-env-refusal.txt) | #473 | `P4CHARSET`/`P4COMMANDCHARSET` and `.p4config` refused before connecting. |
| [`1053-charset-server-non-utf8-args.txt`](1053-charset-server-non-utf8-args.txt) | #473 | Non-UTF-8 command argument refused without replacement or handler entry. |
| [`1054-charset-gui-status.txt`](1054-charset-gui-status.txt) | #473 | GUI status text and System Info row state the same boundary. |
| [`1055-charset-preview-refusal.txt`](1055-charset-preview-refusal.txt) | #473 | Text preview refuses non-UTF-8 without U+FFFD; truncated prefix preserved. |
| [`1056-charset-tests.txt`](1056-charset-tests.txt) | #473 | Focused client, server and GUI tests and their coverage. |
| [`1057-charset-checks.txt`](1057-charset-checks.txt) | #473 | Three test suites, prose check, whitespace check and index-order note. |
| [`1058-charset-summary.txt`](1058-charset-summary.txt) | #473 | Delivered behavior, documentation and residuals. |
## DVCS command refusals (2026-12-08)

Issue #515 gives `remote`, `remotes`, `zip` and `unzip` precise refusals under
decision 0008. None of them opens a connection or writes local state. `remote
-i` validates a client-side record shape and discards it because no store
exists. `zip` and `unzip` name the missing manifest, pack, digest, object
closure, conflict rules and compatible archive layout. Help topics and the main
command list state the same boundary, and the existing `init`, `clone` and
`fetch` refusals keep their behavior.

| Artifact | Task | Observation |
|---|---|---|
| [`1059-dvcs-refusals-design.txt`](1059-dvcs-refusals-design.txt) | #515 | Boundary, refusal properties, original prose and the no-simulation rule. |
| [`1060-remote-spec-validation.txt`](1060-remote-spec-validation.txt) | #515 | Remote fields, accepted shapes and every rejected form; no storage. |
| [`1061-remote-command-output.txt`](1061-remote-command-output.txt) | #515 | Live `remote`, `remote -o`, `remote -i`, `remote -d` and `remotes` refusals. |
| [`1062-zip-command-output.txt`](1062-zip-command-output.txt) | #515 | Live export refusal, missing package contract and absent archive. |
| [`1063-unzip-command-output.txt`](1063-unzip-command-output.txt) | #515 | Live import refusal, missing verification and unchanged target. |
| [`1064-no-state-check.txt`](1064-no-state-check.txt) | #515 | Marker file, directory listing, absent archive and target after all four. |
| [`1065-help-surface.txt`](1065-help-surface.txt) | #515 | Help for the four topics and the repository section of the main list. |
| [`1066-tests.txt`](1066-tests.txt) | #515 | Three new command-level tests, coverage and exact counts. |
| [`1067-checks.txt`](1067-checks.txt) | #515 | Test, check, prose, whitespace and evidence-index notes. |
| [`1068-summary.txt`](1068-summary.txt) | #515 | Delivered behavior, file scope and residuals. |

Residual: there is still no repository-scoped read or write authorization, no
ref listing, no client object store, no pack or manifest format and no
transport. P2-5 remains blocked. The remote parser is a validation aid, not a
stable record format; no record can be saved until a store and a reopened
decision exist. The two earlier evidence ranges 1039-1048 (#516) and 1049-1058
(#473) must merge before this range, so the local evidence-index check reports
those numbers as missing until then.

## Message of the Day (2026-12-08)

Issue #474 adds a ForceCraft-specific, server-stored Message of the Day under
[decision 0011](../../../decisions/0011-motd-command.md). The server keeps one
bounded plain-text notice; any authenticated session reads it and a super user
sets or clears it. The desktop reads it once per connection session, shows one
dismissible information notice and a non-modal full-text window, and states an
unset notice explicitly. The server protocol and CLI paths were exercised on a
disposable loopback server; the GUI behavior is focused-tested without a live
window capture.

| Artifact | Task | Observation |
|---|---|---|
| [`1069-motd-decision.txt`](1069-motd-decision.txt) | #474 | Decision 0011 scope, chosen option and the reason the action is no longer a permanent disabled placeholder. |
| [`1070-motd-server-storage.txt`](1070-motd-server-storage.txt) | #474 | `MotdRecord`, the `State` field, the read/write/clear flow and restart persistence. |
| [`1071-motd-authorization.txt`](1071-motd-authorization.txt) | #474 | Any authenticated read; super-user set and clear; live ordinary-user refusal and unchanged text. |
| [`1072-motd-bounded-input.txt`](1072-motd-bounded-input.txt) | #474 | 8192-byte and 200-line caps, write refusal, legacy read bounding and the live oversized case. |
| [`1073-motd-session-once.txt`](1073-motd-session-once.txt) | #474 | `Job::Motd` trigger, per-session `checked` flag, reset points and the focused GUI test. |
| [`1074-motd-dismissal.txt`](1074-motd-dismissal.txt) | #474 | Session dismissal, no automatic re-creation and the new-session cycle. |
| [`1075-motd-no-startup-block.txt`](1075-motd-no-startup-block.txt) | #474 | Queued read, non-modal window and the modal-state test. |
| [`1076-motd-cli.txt`](1076-motd-cli.txt) | #474 | `fcc motd` mapping, help text, terminal newline and live read/set/clear output. |
| [`1077-motd-checks.txt`](1077-motd-checks.txt) | #474 | Focused and full test counts, check, prose, whitespace and evidence-index results. |
| [`1078-live-motd-summary.txt`](1078-live-motd-summary.txt) | #474 | Full disposable-server transcript and the residual limits. |

Residual: the notice is plain text and server-wide; per-user notices, expiry,
history and replica write forwarding are out of scope. No live GUI window frame
was captured and no interoperability run against a different server implementation was made. The read is
a ForceCraft extension, so a server that does not implement it is treated as
having no notice.
## Client identity and retry options (2026-12-08)

Issue #513 closes the remaining identity, locale, retry and scripting options.
`-H HOST` and `P4HOST`/`FCCHOST` set the client host sent in the greeting and
every command frame. `-r N` retries only a timed-out connection before the
command is sent, with a bound of 0-10 and no command replay. `-L` and
`P4LANGUAGE` keep an English-only surface and refuse other languages before
connecting. `--script` is refused because no engine exists. `-C`, `-Q` and the
configured charset names keep the UTF-8-only rule from decision 0009. The
reasons and rejected alternatives are recorded in [decision
0010](../../../decisions/0010-client-option-boundaries.md). Records 1069-1078
(#474) merge before this change, so the merged set is contiguous 1-1088.

| Artifact | Task | Observation |
|---|---|---|
| [`1079-client-host-design.txt`](1079-client-host-design.txt) | #513 | Host override, precedence, greeting and command fields, validation and tests. |
| [`1080-client-host-refusal.txt`](1080-client-host-refusal.txt) | #513 | Live refusals for bad option and configured hosts; accepted values reach the connect step. |
| [`1081-client-retry-design.txt`](1081-client-retry-design.txt) | #513 | Bounded retry loop, pre-command scope and the no-replay rule. |
| [`1082-client-retry-classification.txt`](1082-client-retry-classification.txt) | #513 | Count refusals, non-retryable refused connection and the tested decision table. |
| [`1083-client-language-policy.txt`](1083-client-language-policy.txt) | #513 | English-only accepted spellings and live option/configured refusals. |
| [`1084-client-script-refusal.txt`](1084-client-script-refusal.txt) | #513 | `--script` refusal, message and the missing engine boundary. |
| [`1085-client-charset-boundary.txt`](1085-client-charset-boundary.txt) | #513 | Decision 0009 retained: UTF-8 aliases accepted, conversion values refused. |
| [`1086-client-option-tests.txt`](1086-client-option-tests.txt) | #513 | Focused host, retry, language, script and wire tests. |
| [`1087-client-option-checks.txt`](1087-client-option-checks.txt) | #513 | Client tests, check, prose check and whitespace check. |
| [`1088-client-option-summary.txt`](1088-client-option-summary.txt) | #513 | Delivered behavior, source map and residuals. |

Residual: a translated message catalog and an embedded scripting language are
not implemented. Their refusals are deliberate and documented; adding either
needs a separate issue and a tested surface. Retries cover connection and
greeting timeouts only, because replaying a command frame after a timeout could
duplicate a server-side operation.
## Help-topic surface (2026-12-08)

Issue #512 fills the local help surface. `fcc help commands` groups every
supported command under client, administration and repository (DVCS) headings
and keeps the seven unavailable DVCS names in a separate section.
`fcc help administration` names the implemented admin subcommands and the
server areas that do not exist, `fcc help filetypes` documents the base types,
modifiers, retention range, archive-trigger refusals and historical aliases,
and every command-map key has a `fcc help <command>` topic with the options
the client or server honors. Help runs entirely from local text and opens no
connection. Records 1069-1078 (#474) and 1079-1088 (#513) merge before this
range; records 1089-1098 follow.

| Artifact | Task | Observation |
|---|---|---|
| [`1089-help-topics-design.txt`](1089-help-topics-design.txt) | #512 | Local topic model, canonical command records, alias resolution and prose rule. |
| [`1090-help-commands.txt`](1090-help-commands.txt) | #512 | Live grouped command list, all 119 map keys plus utilities and the unavailable DVCS section. |
| [`1091-help-administration.txt`](1091-help-administration.txt) | #512 | Implemented admin subcommands and the explicit unavailable server areas. |
| [`1092-help-filetypes.txt`](1092-help-filetypes.txt) | #512 | Base types, modifiers, 1-3 retention, +X/+E refusal, aliases and auto-detection. |
| [`1093-help-per-command-options.txt`](1093-help-per-command-options.txt) | #512 | Per-command usage and option coverage, including #508/#509/#513/#515 boundaries. |
| [`1094-help-unknown-topic.txt`](1094-help-unknown-topic.txt) | #512 | Unknown-topic exit 1, help-only topics, refusals and the corrected init usage line. |
| [`1095-help-local-only.txt`](1095-help-local-only.txt) | #512 | Network trace with port 127.0.0.1:1 shows no socket call and no stderr. |
| [`1096-help-tests.txt`](1096-help-tests.txt) | #512 | Test names, coverage and the 127 library + 48 binary + 8 golden result. |
| [`1097-help-checks.txt`](1097-help-checks.txt) | #512 | Test, check, prose, whitespace and evidence-order notes. |
| [`1098-help-summary.txt`](1098-help-summary.txt) | #512 | Delivered surface, file scope and residuals. |

Residual: the text is static and does not vary by server version. The #513
option names are documented so the merged branch stays consistent, but this
worktree alone does not implement their parsing. `integrated`, `logger`,
`journalcopy` and `broker` are documented at their real empty or refused
boundary rather than as full features. The local evidence-index check reports
1069-1088 as missing until #474 and #513 merge.
## Bounded replica forwarding (2026-12-08)

Issue #518 caps simultaneous forwarded commands on a read-only replica so a
busy client population cannot multiply commit-server connections without
bound. The cap is per replica process and per asserted user; an over-cap
request is refused locally with no connection, counter value or state change.
The current request/release conversation is not safely poolable, so the design
keeps one bounded connection per forwarded command and documents the reason.

| Artifact | Task | Observation |
|---|---|---|
| [`1099-forward-pool-design.txt`](1099-forward-pool-design.txt) | #518 | Problem, decision, configuration and fail-closed invariants. |
| [`1100-forward-pool-limiter.txt`](1100-forward-pool-limiter.txt) | #518 | Limiter structures, permit lifetime and acquisition point. |
| [`1101-forward-pool-refusal.txt`](1101-forward-pool-refusal.txt) | #518 | Exact client-visible refusal and its no-connection consequences. |
| [`1102-forward-pool-no-reuse.txt`](1102-forward-pool-no-reuse.txt) | #518 | Why connection reuse is unsafe with the current protocol. |
| [`1103-forward-pool-unit-tests.txt`](1103-forward-pool-unit-tests.txt) | #518 | Total and per-user accounting, refusal and release test. |
| [`1104-forward-pool-concurrency-test.txt`](1104-forward-pool-concurrency-test.txt) | #518 | Held first connection, refused second client and post-release forward. |
| [`1105-forward-pool-normal-command.txt`](1105-forward-pool-normal-command.txt) | #518 | Existing real-server forwarding acceptance plus the new normal command. |
| [`1106-forward-pool-checks.txt`](1106-forward-pool-checks.txt) | #518 | Test, check, prose, whitespace and index notes. |
| [`1107-forward-pool-docs.txt`](1107-forward-pool-docs.txt) | #518 | Operational limits and no-pool rationale in the replication guide. |
| [`1108-forward-pool-summary.txt`](1108-forward-pool-summary.txt) | #518 | Delivered behavior, files and residual limits. |
| [`1109-command-options-matrix.txt`](1109-command-options-matrix.txt) | #514 | Implemented and refused option matrix for every covered command. |
| [`1110-print-byte-window.txt`](1110-print-byte-window.txt) | #514 | Client-side offset/size window, per-body reset and file-backed print. |
| [`1111-print-window-tests.txt`](1111-print-window-tests.txt) | #514 | Parsing, window arithmetic and loopback differential cases. |
| [`1112-forwarded-options.txt`](1112-forwarded-options.txt) | #514 | Options that already have a server or client handler and stay unchanged. |
| [`1113-refusals-before-connect.txt`](1113-refusals-before-connect.txt) | #514 | Refusal text and proof that no session or socket is opened. |
| [`1114-help-surface.txt`](1114-help-surface.txt) | #514 | Per-topic help for implemented and refused options. |
| [`1115-tests.txt`](1115-tests.txt) | #514 | Client test suites and the new cases. |
| [`1116-checks.txt`](1116-checks.txt) | #514 | Check, prose, whitespace and shared-target notes. |
| [`1117-option-contract-design.txt`](1117-option-contract-design.txt) | #514 | Table matching, cluster detection, refusal shape and destructive rules. |
| [`1118-summary.txt`](1118-summary.txt) | #514 | Implemented and refused lists plus residual option groups. |

The ranges 1069-1078 (#474), 1079-1088 (#513), 1089-1098 (#512) and
1099-1108 (#518) merged before this range. No record was renumbered.
## Performance baseline refresh (2026-12-08, issue #479)

Issue #479 re-runs the dated server baseline on commit `c42937a` after batches
1-3. The 2026-12-04 rows remain in
[`../../../load-benchmarks.md`](../../../load-benchmarks.md) as the historical
baseline; the new 2026-12-08 table leads that page. The 1M/10M acceptance,
64-client full profile, mixed 300-session storm and the persistent-session
read/write shapes were measured with the same harnesses and flags. First-write
priming and persistent-session locking match their earlier values; the
store+lazy fork-per-command read path uses about five times the server CPU of
the 2026-12-04 row, and the 64-client peak RSS is now dominated by
cache-retained 1 MiB bodies. Records 1119-1128.

| Artifact | Task | Observation |
|---|---|---|
| [`1119-perf-baseline-method.txt`](1119-perf-baseline-method.txt) | #479 | Commit, binary hashes, host state, exact commands and profile flags. |
| [`1120-1m-acceptance.txt`](1120-1m-acceptance.txt) | #479 | 1M store+lazy startup, listing, restart, restore and the first add/submit. |
| [`1121-10m-acceptance.txt`](1121-10m-acceptance.txt) | #479 | 10M store+lazy startup, listing, restart, memory and restore. |
| [`1122-64-client-default.txt`](1122-64-client-default.txt) | #479 | 64-client default path for both clients, three-run medians and the cache-off RSS diagnostic. |
| [`1123-64-client-store-lazy.txt`](1123-64-client-store-lazy.txt) | #479 | 64-client store+lazy path, the read-CPU increase and the cache-off diagnostic. |
| [`1124-mixed-300-default.txt`](1124-mixed-300-default.txt) | #479 | Mixed 300-session default run, three-run medians and host noise. |
| [`1125-mixed-300-store-lazy.txt`](1125-mixed-300-store-lazy.txt) | #479 | Mixed 300-session store+lazy run and the p50 comparison. |
| [`1126-persistent-read.txt`](1126-persistent-read.txt) | #479 | Persistent read-only shapes at 64 and 256 sessions; unchanged. |
| [`1127-persistent-write.txt`](1127-persistent-write.txt) | #479 | Persistent 25%-write and all-write shapes at 64, 128 and 256 sessions; unchanged. |
| [`1128-perf-baseline-summary.txt`](1128-perf-baseline-summary.txt) | #479 | Measured effect of the batch 1-3 paths, checks and residual limits. |

Residual: the host was shared during the session, so absolute throughput is a
conservative figure; CPU time and the cache-off diagnostic carry the
regression signal. The store+lazy read CPU increase is narrowed to the
store-backed read handlers but not attributed to one command. Synthetic rows
share one body, store+lazy remains opt-in, and the profiles are loopback only.
The evidence-index check is green at this branch head: merging origin/master
brought the reserved 1069-1118 ranges from #474, #513, #512, #518 and #514, and
this range adds 1119-1128.
## Local content-result view (2026-12-08)

Issue #475 fills the desktop content-search gap with a local Find Text view
over the existing `user-grep` command. The view parses numbered line records,
keeps a capped result set with an explicit more-results state, jumps to the
matched file and revision in the Files view, and handles changed or missing
files. Search Service and Code Review Service stay disabled under decision
0003 and no network call was added. Records 1109-1118 (#514) and 1119-1128
(#479) merge before this range, so the merged set is contiguous 1-1138.

| Artifact | Task | Observation |
|---|---|---|
| [`1129-find-text-design.txt`](1129-find-text-design.txt) | #475 | Problem, separate state, local cap decision and no-network boundary. |
| [`1130-find-text-parsing.txt`](1130-find-text-parsing.txt) | #475 | Parser shape, colon handling, rejected inputs and live loopback records. |
| [`1131-find-text-results-view.txt`](1131-find-text-results-view.txt) | #475 | Tabs, query fields, result columns, filter, empty state and controls. |
| [`1132-find-text-cap.txt`](1132-find-text-cap.txt) | #475 | Local cap, received-count accounting, more-results and exact-cap states. |
| [`1133-find-text-navigation.txt`](1133-find-text-navigation.txt) | #475 | Folder listing, row selection, revision pin and one-shot line reveal. |
| [`1134-find-text-changed-file.txt`](1134-find-text-changed-file.txt) | #475 | Head-move notice, pinned preview and missing-row error. |
| [`1135-find-text-skips-errors.txt`](1135-find-text-skips-errors.txt) | #475 | Skipped bodies, no matches, core errors and disabled hosted controls. |
| [`1136-find-text-tests.txt`](1136-find-text-tests.txt) | #475 | Ten new tests plus the updated search-boundary assertions. |
| [`1137-find-text-checks.txt`](1137-find-text-checks.txt) | #475 | Test, check, prose, evidence-order and whitespace results. |
| [`1138-find-text-summary.txt`](1138-find-text-summary.txt) | #475 | Delivered behavior, files and residual limits. |

Residual: the hosted search index and review actions remain out of scope. The
content query is not persisted, skip counts cannot be read from the core, and
the line reveal is one-shot per jump. The local evidence-index check reports
1109-1128 as missing until #514 and #479 merge; no record was renumbered.
## Case-insensitive server mode (2026-12-08)

Issue #511 adds an opt-in server mode selected by `-C1` or
`FORCECRAFT_CASE_HANDLING=insensitive`. Depot paths, typemap patterns and
branch/label/depot/stream names then match without regard to ASCII case while
the stored spelling is preserved. `p4 info` reports `Case Handling:
insensitive`; the default stays `sensitive`. A new path or specification that
differs only by case from an existing one is refused on add, move, branch,
label, depot and stream save. The selected mode is persisted with the server
state.

| Artifact | Task | Observation |
|---|---|---|
| [`1139-case-mode-design.txt`](1139-case-mode-design.txt) | #511 | Mode scope, persisted flag, per-connection matcher and the snapshot read fallback. |
| [`1140-case-mode-config.txt`](1140-case-mode-config.txt) | #511 | `-C1`, environment values, precedence and the `p4 info` report. |
| [`1141-case-mode-path-matching.txt`](1141-case-mode-path-matching.txt) | #511 | Mixed-case `files` and `fstat` return the stored spelling. |
| [`1142-case-mode-add-sync-typemap.txt`](1142-case-mode-add-sync-typemap.txt) | #511 | Cross-case typemap match on add, effective type and sync have row. |
| [`1143-case-mode-collisions.txt`](1143-case-mode-collisions.txt) | #511 | Add and move refuse a case-only target with no partial open. |
| [`1144-case-mode-spec-collisions.txt`](1144-case-mode-spec-collisions.txt) | #511 | Branch and label saves refuse a case-only duplicate; fetch keeps stored spelling. |
| [`1145-case-mode-default.txt`](1145-case-mode-default.txt) | #511 | Default mode remains exact, reports `sensitive` and keeps the indexed read path. |
| [`1146-case-mode-restart.txt`](1146-case-mode-restart.txt) | #511 | The saved mode reloads and is reported after restart. |
| [`1147-case-mode-tests.txt`](1147-case-mode-tests.txt) | #511 | Focused cases and the 404-test binary run. |
| [`1148-case-mode-checks.txt`](1148-case-mode-checks.txt) | #511 | Test, check, prose and whitespace results; ASCII-only and GUI-mirror residual. |

The ranges 1119-1128 (#479) and 1129-1138 (#475) merge before this range. No
record was renumbered.

## Administrative command surface (2026-12-08, issue #510)

Issue #510 adds the operational command surface that the help text had
previously listed as missing. Read-only diagnostics answer from the running
state, the configured logs or a read-only SQLite connection; mutations are
super-user checks that leave an audit record. Commands that the storage or
topology cannot support return a precise refusal and change nothing. Records
1149-1158 follow the reserved 1129-1138 (#475) and 1139-1148 (#511) ranges.

| Artifact | Task | Observation |
|---|---|---|
| [`1149-admin-surface-design.txt`](1149-admin-surface-design.txt) | #510 | Command groups, permission model and the audit rule for refusals. |
| [`1150-diagnostics-logs-diskspace.txt`](1150-diagnostics-logs-diskspace.txt) | #510 | `journals`, `logtail`, `logstat`, `logschema` and `diskspace` output. |
| [`1151-db-storage-lock-upgrades.txt`](1151-db-storage-lock-upgrades.txt) | #510 | `dbverify`, `dbschema`, `lockstat`, `storage` and `upgrades` output. |
| [`1152-ping-heartbeat-topology-bgtask-license.txt`](1152-ping-heartbeat-topology-bgtask-license.txt) | #510 | Liveness, heartbeat, single-node topology, background services and license display. |
| [`1153-renameclient.txt`](1153-renameclient.txt) | #510 | Workspace rename, target collision and foreign-owner denial. |
| [`1154-renameuser.txt`](1154-renameuser.txt) | #510 | Account rename, target collision and reference refusal. |
| [`1155-jobspec-obliterate.txt`](1155-jobspec-obliterate.txt) | #510 | Job template read/write and the bounded purge refusal plus audit lines. |
| [`1156-log-control.txt`](1156-log-control.txt) | #510 | `logappend`, `logtail`, `logparse`, `logstat` and audit-log rotation. |
| [`1157-cache-extension-ldap.txt`](1157-cache-extension-ldap.txt) | #510 | Cache purge, extension refusal and LDAP reads with and without configuration. |
| [`1158-refusals-and-checks.txt`](1158-refusals-and-checks.txt) | #510 | Failover/failback and client-side package refusals, permission denials and checks. |

Residual: `obliterate`, `extension`, `failover` and `failback` are explicit
refusals, not implemented operations. `ldapsync` reports the login-time
additive group behavior because no directory-sync job exists. `logrotate`
rotates a configured audit log only; rotating the process output log while the
server holds it open is refused. `renameuser` refuses while any client,
change, job, group, property, spec owner or protection rule still names the
old account, so the operator reassigns those objects first. `zip` and `unzip`
remain client-side refusals before a session opens.

## Final-review server fixes (2026-12-08, issue #549)

Issue #549 fixes verified final-review findings on the server command surface,
the audit log, the forwarded counter, rename paths, case-insensitive mode with
the deferred store, reconcile collision checks, keyword quota accounting,
malformed loadstate handling and the stop/restart audit line. Records
1169-1178 follow the reserved 1149-1158 (#510) range.

| Artifact | Task | Observation |
|---|---|---|
| [`1169-logrotate-failure.txt`](1169-logrotate-failure.txt) | #549 | Failed rotation returns an error and is not reported as success. |
| [`1170-logappend-json.txt`](1170-logappend-json.txt) | #549 | Audit-only `logappend` writes a JSON record; audit verification stays valid. |
| [`1171-forward-counter-durability.txt`](1171-forward-counter-durability.txt) | #549 | The forwarded counter syncs its parent directory after the rename. |
| [`1172-renameclient-view-and-count.txt`](1172-renameclient-view-and-count.txt) | #549 | Rename rewrites the view and client-scoped records and counts one have row. |
| [`1173-admin-options-and-logtail-count.txt`](1173-admin-options-and-logtail-count.txt) | #549 | Undocumented options and invalid `-n` values are refused with usage. |
| [`1174-topology-store-count.txt`](1174-topology-store-count.txt) | #549 | Topology reports the store-backed file count in deferred mode. |
| [`1175-obliterate-audit-and-format.txt`](1175-obliterate-audit-and-format.txt) | #549 | Refusal audit uses `user-obliterate`; duplicated blob reporting is removed. |
| [`1176-change-explicit-unknown.txt`](1176-change-explicit-unknown.txt) | #549 | Explicit unknown changelists are refused instead of claimed created. |
| [`1177-case-store-reconcile-uniform.txt`](1177-case-store-reconcile-uniform.txt) | #549 | Case mode loads the deferred store and all lookups use stored keys. |
| [`1178-keyword-quota-loadstate-stop-checks.txt`](1178-keyword-quota-loadstate-stop-checks.txt) | #549 | Keyword quota, expansion cap, malformed loadstate, stop audit and checks. |

Residual: the stop/restart audit line is verified by source inspection because
the handler exits the test process. Reconcile collision coverage uses the
worker/commit server paths in-process rather than a two-process transport run.
## Final-review client output and security fixes (issue #549, 2026-12-08)

The client lane closes the verified final-review findings in the machine-output
and local-utility surfaces, then the security-review findings that touch local
alias/ignore input, filetype semantics and terminal control characters. Local
warnings now use the same output layer as errors; every local record has a
stable type; help and version reject output controls they cannot honor; short
option values must be separate arguments; alias refusal text uses the canonical
command; `help commands` lists motd and broker; and `changelist -i` reads its
specification. On the security side, the working directory no longer supplies
aliases, an alias cannot invoke a local settings utility, ignore files are
bounded, filetype help matches storage behavior, typemap rows need a base, and
human/tagged output sanitizes control characters. Records 1169-1178 are the
server lane and merge first; this range is 1179-1188 and was not renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1179-output-layer-warnings.txt`](1179-output-layer-warnings.txt) | #549 | Utility and add-filter diagnostics become warning records, `-s` lines, or the unchanged human line. |
| [`1180-local-record-types.txt`](1180-local-record-types.txt) | #549 | alias, ignore, variable, ticket and setting records with their fields. |
| [`1181-local-output-validation.txt`](1181-local-output-validation.txt) | #549 | Local utilities and help/version validate the global controls before any read. |
| [`1182-inline-options-alias-refusals.txt`](1182-inline-options-alias-refusals.txt) | #549 | Attached short values are refused; update/changelists/rec get their precise refusal text. |
| [`1183-help-dead-code-and-spec-alias.txt`](1183-help-dead-code-and-spec-alias.txt) | #549 | motd/broker coverage, derived command test, dead-code cleanup, logappend wording and `changelist -i`. |
| [`1184-alias-trust-boundary.txt`](1184-alias-trust-boundary.txt) | #549 | Working-directory aliases are not loaded and an alias cannot run a local settings utility. |
| [`1185-ignore-load-bounds.txt`](1185-ignore-load-bounds.txt) | #549 | Ignore file, line, pattern, rule and match-text limits with warnings. |
| [`1186-filetype-semantics-and-perms.txt`](1186-filetype-semantics-and-perms.txt) | #549 | Storage help, lowercase bases, typemap base requirement and server/type permissions. |
| [`1187-terminal-control-safety.txt`](1187-terminal-control-safety.txt) | #549 | Human, tagged, MOTD, log and utility text escape control characters. |
| [`1188-client-fix-checks.txt`](1188-client-fix-checks.txt) | #549 | Client and server test/check results, prose, evidence order and whitespace for this range. |

Residual: the GUI lane owns its typemap validation and MOTD open behavior.
The client cannot sanitize a caller that writes server bytes directly, so the
raw `print` payload path stays byte-exact by design. The server change is
limited to lowercase canonical types and the typemap base requirement; the
server lane still merges 1169-1178 first.
## Final-review GUI fixes (2026-12-08, issue #549)

Issue #549 closes three verified GUI review findings. The TypeMap editor now
accepts the same filetype modifiers as the server, a manual Message of the Day
open waits for a connection instead of starting a doomed read, and the local
What's New heading matches the newest entry it lists. Records 1189-1198 follow
the server review range 1169-1178 and the client review range 1179-1188, which
merge before this range; no record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1189-final-review-typemap-validator.txt`](1189-final-review-typemap-validator.txt) | #549 | Accepted modifier table, server rule and the archive-trigger refusal. |
| [`1190-typemap-modifier-tests.txt`](1190-typemap-modifier-tests.txt) | #549 | text+E and text+X refused; text+S through text+S3 accepted; S4 boundary. |
| [`1191-typemap-help-prose.txt`](1191-typemap-help-prose.txt) | #549 | +D as delta storage, the S1..S3 retention range and the +X archive reason. |
| [`1192-motd-open-gate.txt`](1192-motd-open-gate.txt) | #549 | Manual open requires configured and connected before it queues a read. |
| [`1193-motd-gate-test.txt`](1193-motd-gate-test.txt) | #549 | Configured-but-disconnected open states the precondition and starts nothing. |
| [`1194-whats-new-date.txt`](1194-whats-new-date.txt) | #549 | The local What's New date now matches its 2026-12-08 entries. |
| [`1195-gui-tests.txt`](1195-gui-tests.txt) | #549 | Full GUI suite: 425 passed, 0 failed. |
| [`1196-gui-check.txt`](1196-gui-check.txt) | #549 | `cargo check -p forcecraft-gui` finished clean. |
| [`1197-prose-and-whitespace.txt`](1197-prose-and-whitespace.txt) | #549 | Original-prose check ok, whitespace clean and the reserved index gap noted. |
| [`1198-summary.txt`](1198-summary.txt) | #549 | Delivered fixes, checks and the honest residual list. |

Residual: the GUI keeps its own base-type and modifier list; the server remains
authoritative and validates every saved table. Historic base-type aliases stay
server-only and are not offered by the local preview. The MOTD fixes are unit
tested, not live-run on a disposable server, and the evidence-index check still
reports the reserved 1169-1188 gap until those two ranges merge.

## Security-review GUI follow-up (2026-12-08, issue #549)

The security review added two verified GUI findings to the same issue. Server-
supplied `have` local paths now pass the canonical workspace-root confinement
before any preview, thumbnail, metadata or launch use, and the image converter
runs with an option terminator and an O_EXCL random temp output. Find Text now
bounds the retained match text per line and in total and shows an explicit
truncation state. Records 1199-1206 extend this range; 1189-1198 keep their
numbers.

| Artifact | Task | Observation |
|---|---|---|
| [`1199-security-review-workspace-paths.txt`](1199-security-review-workspace-paths.txt) | #549 | Canonical-root confinement, symlink handling and the `have` ingestion point. |
| [`1200-workspace-path-tests.txt`](1200-workspace-path-tests.txt) | #549 | Outside-root, parent escape, symlink, dangling link and live-root tests. |
| [`1201-converter-invocation-temp.txt`](1201-converter-invocation-temp.txt) | #549 | `--` before the input path and the O_EXCL random temp output. |
| [`1202-find-text-text-caps.txt`](1202-find-text-text-caps.txt) | #549 | 4096-character line cap, 1 MiB total text cap and the truncation state. |
| [`1203-find-text-cap-tests.txt`](1203-find-text-cap-tests.txt) | #549 | Per-line and total cap test with received-count accounting. |
| [`1204-gui-tests-security.txt`](1204-gui-tests-security.txt) | #549 | Full GUI suite: 431 passed, 0 failed. |
| [`1205-gui-check-prose.txt`](1205-gui-check-prose.txt) | #549 | Check, original-prose and whitespace results plus the reserved index gap. |
| [`1206-security-summary.txt`](1206-security-summary.txt) | #549 | Delivered security fixes, checks and residual limits. |

Residual: the GUI mirrors the core confinement rule instead of importing it.
The converter command is tested without requiring ImageMagick on the host. The
Find Text caps bound retained view text, not the bytes the core sends over the
wire, and the reserved 1169-1188 evidence gap remains until the earlier review
ranges merge.

## Store+lazy read fix (2026-12-09, issue #554)

Records 1207-1216 document the profile, the four store-backed handlers that
held the extra CPU, the retained 1 MiB text body, the fix, the byte-exact and
cache-bound tests, and the before/after load profiles. Numbers 1217 and above
are left for later lanes; none of the earlier records was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1207-store-perf-profile-design.txt`](1207-store-perf-profile-design.txt) | #554 | Flags, binaries, harness, handler profile method and root cause. |
| [`1208-store-perf-handler-cpu.txt`](1208-store-perf-handler-cpu.txt) | #554 | Per-command CPU/RSS for files, fstat, print, changes, filelog and the `files -m 1` control. |
| [`1209-store-perf-fix-design.txt`](1209-store-perf-fix-design.txt) | #554 | Read-only store open, bounded connection pool, streamed text print and body-cache bounds. |
| [`1210-store-perf-tests.txt`](1210-store-perf-tests.txt) | #554 | Test names and the 429-test server run plus checks. |
| [`1211-store-perf-64-client-before.txt`](1211-store-perf-64-client-before.txt) | #554 | 64-client before medians for both clients in both modes. |
| [`1212-store-perf-64-client-after.txt`](1212-store-perf-64-client-after.txt) | #554 | 64-client after medians and the change against 1211. |
| [`1213-store-perf-mixed-before.txt`](1213-store-perf-mixed-before.txt) | #554 | Mixed 300-session before medians and exact flags. |
| [`1214-store-perf-mixed-after.txt`](1214-store-perf-mixed-after.txt) | #554 | Mixed 300-session after medians and the accepted residual. |
| [`1215-store-perf-checks.txt`](1215-store-perf-checks.txt) | #554 | Final check results, prose/whitespace and hashes. |
| [`1216-store-perf-summary.txt`](1216-store-perf-summary.txt) | #554 | Delivered change, honest measurements and remaining gaps. |

Residual: the mixed 300-session store+lazy p50 is still above the default path
because its write half keeps the write-side store setup and persistence path.
Store+lazy stays opt-in. The 1M and 10M rows were not re-run by this issue.
## Streams owner, date and options columns (issue #555, 2026-12-09)

The `user-streams --meta` reply appends the stored owner, update date and
options for each row. The desktop exposes them as three hidden-by-default
Streams columns with persisted order, width and visibility, and renders an
explicit unavailable marker when a token is empty. This lane adds 1217-1226
without renumbering any earlier record.

| Artifact | Task | Observation |
|---|---|---|
| [`1217-stream-meta-reply-shape.txt`](1217-stream-meta-reply-shape.txt) | #555 | Standard row shape unchanged; `--meta` appends owner/date/options from stored values. |
| [`1218-server-meta-tests.txt`](1218-server-meta-tests.txt) | #555 | Server protocol tests for real values, empty values and the unchanged default reply; 427 bin tests passed. |
| [`1219-gui-column-schema.txt`](1219-gui-column-schema.txt) | #555 | Three optional columns, explicit unavailable cells, details panel from reply data and every Streams load requesting the flag. |
| [`1220-gui-parse-values.txt`](1220-gui-parse-values.txt) | #555 | Suffix parsing preserves the original row fields; real and empty values render as specified. |
| [`1221-gui-persistence-tests.txt`](1221-gui-persistence-tests.txt) | #555 | Hidden defaults, order/width/relaunch/reset and unknown or removed saved entries. |
| [`1222-gui-tests.txt`](1222-gui-tests.txt) | #555 | Full GUI suite: 434 passed, 0 failed. |
| [`1223-gui-check.txt`](1223-gui-check.txt) | #555 | `cargo check -p forcecraft-gui` finished clean. |
| [`1224-prose-and-whitespace.txt`](1224-prose-and-whitespace.txt) | #555 | Original-prose and whitespace checks clean; no new expressive text. |
| [`1225-boundary.txt`](1225-boundary.txt) | #555 | Other clients keep the standard reply; no live GUI frame and lane numbering boundary. |
| [`1226-summary.txt`](1226-summary.txt) | #555 | Delivered behavior, checks and residual. |

Residual: the live-frame claim for the new columns is not made here; the
protocol and unit tests cover the reply, parsing, layout and unavailable
values. The evidence index is contiguous once the earlier lane's 1207-1216
records are merged.
## Packaged desktop association from the release tarball (issue #557)

The registration helper now ships in the binary tarball as an opt-in post-install
step. This lane adds 1227-1236.

| Artifact | Task | Observation |
|---|---|---|
| [`1227-packaged-registration-design.txt`](1227-packaged-registration-design.txt) | #557 | Workflow staging, checker requirement, documented opt-in step and the default MIME type. |
| [`1228-packaged-dry-run.txt`](1228-packaged-dry-run.txt) | #557 | Dry run from the unpacked artifact names the shipped binary and writes no entry. |
| [`1229-packaged-install.txt`](1229-packaged-install.txt) | #557 | Install with no `--bin` registers the shipped binary for `text/plain`. |
| [`1230-packaged-uninstall.txt`](1230-packaged-uninstall.txt) | #557 | Uninstall removes the entry and leaves defaults unchanged. |
| [`1231-existing-default-preserved.txt`](1231-existing-default-preserved.txt) | #557 | `--default` keeps another handler's default and makes no `xdg-mime default` call. |
| [`1232-headless-packaged-install.txt`](1232-headless-packaged-install.txt) | #557 | Install succeeds with no display and no default change. |
| [`1233-release-tarball-contents.txt`](1233-release-tarball-contents.txt) | #557 | Tarball layout and checker result with the registration script. |
| [`1234-desktop-registration-tests.txt`](1234-desktop-registration-tests.txt) | #557 | Script behavior and packaged-path shell tests. |
| [`1235-release-clean-room-check.txt`](1235-release-clean-room-check.txt) | #557 | Prose, syntax, tarball, whitespace and evidence-index results. |
| [`1236-packaging-summary.txt`](1236-packaging-summary.txt) | #557 | Delivered step, verification and honest residual list. |

Residual: registration is a user-run step, not an unpack hook; no prebuilt
`.desktop` file or icon is shipped. Only `text/plain` is advertised by default
because the client accepts local paths rather than parsing type-specific
content. The evidence-index check still reports the reserved 1207-1226 gap until
the earlier lanes merge.

## Error-window Copy and Clear (issue #556, 2026-12-09)

Copy now writes the exact selected Message body to the clipboard, confirms in
the window and status bar, and reports a manual-copy fallback when no display
server is available. Clear asks inline first; Cancel keeps every entry and the
unread count, and confirming resets the list, selection and navigation. This
lane adds 1237-1246 without renumbering any earlier record.

| Artifact | Task | Observation |
|---|---|---|
| [`1237-error-window-behavior.txt`](1237-error-window-behavior.txt) | #556 | Acceptance mapping: exact payload, visible feedback, fallback, inline confirmation, navigation and accessibility. |
| [`1238-live-copy-clipboard.txt`](1238-live-copy-clipboard.txt) | #556 | Live X11 clipboard read-back matched the 52-byte message exactly; success frame `error-window-copied.png`. |
| [`1239-error-window-copy-fallback.png`](1239-error-window-copy-fallback.png) | #556 | Live frame with the clipboard-unavailable notice and the selectable message. |
| [`1240-error-window-clear-confirmation.png`](1240-error-window-clear-confirmation.png) | #556 | Live frame with the inline count, "Clear all" and "Cancel" in the non-modal window. |
| [`1241-error-window-after-clear.png`](1241-error-window-after-clear.png) | #556 | Live frame after confirmation: empty list, disabled navigation and the removal notice. |
| [`1242-error-window-tests.txt`](1242-error-window-tests.txt) | #556 | Six focused tests: text equality, fallback, clear/cancel, navigation, accessibility and display detection. |
| [`1243-gui-suite.txt`](1243-gui-suite.txt) | #556 | Full GUI suite: 440 passed, 0 failed. |
| [`1244-gui-check.txt`](1244-gui-check.txt) | #556 | `cargo check -p forcecraft-gui` finished clean. |
| [`1245-clean-room-and-whitespace.txt`](1245-clean-room-and-whitespace.txt) | #556 | Original prose, whitespace and evidence-index checks. |
| [`1246-summary.txt`](1246-summary.txt) | #556 | Delivered behavior, checks and honest residual list. |

Residual: no Copy/Clear residual remains. The separate P0-10 item about silently
dropped queued commands is still open and is not claimed by this lane.
## Bounded wildcard and bare-basename fstat memory (issue #558, 2026-12-09)

Wildcard, bare-basename and root-filespec fstat requests now stream from the
ordered store record cursor instead of collecting a match set and loading the
deferred whole file map. Exact paths and `...` prefixes keep their indexed
lookup and collection; the snapshot path remains only for a store that cannot
answer. At 1,000,001 rows the server high-water mark fell from 2,518.3-2,518.6
MiB to 10.5-10.7 MiB for the wildcard and bare shapes, while exact-path memory
stayed at 8.6-8.8 MiB. All six before/after outputs were byte-identical with
the exact argv flags listed in record 1255. This lane adds 1247-1256 after lane #556 recorded 1237-1246; no earlier
record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1247-fstat-memory-design.txt`](1247-fstat-memory-design.txt) | #558 | Cursor scope, shared field writer, bounded duplicate check, fallback rule and the fstat `-m` note. |
| [`1248-fstat-memory-before.txt`](1248-fstat-memory-before.txt) | #558 | 1M-row seed, exact flags and the before table at 2,518 MiB VmHWM for wildcard shapes. |
| [`1249-fstat-memory-after.txt`](1249-fstat-memory-after.txt) | #558 | Same commands after the change at 10.5-10.7 MiB VmHWM with exact-path memory unchanged. |
| [`1250-fstat-memory-parity.txt`](1250-fstat-memory-parity.txt) | #558 | Byte-identical output digests and the seven-shape encoded-frame parity test. |
| [`1251-fstat-memory-tests.txt`](1251-fstat-memory-tests.txt) | #558 | Focused test names, 8 fstat tests, 434 binary tests and 214 library tests. |
| [`1252-fstat-memory-checks.txt`](1252-fstat-memory-checks.txt) | #558 | cargo test/check, original prose, whitespace and evidence-index results. |
| [`1253-fstat-memory-boundary.txt`](1253-fstat-memory-boundary.txt) | #558 | Changed paths, lane numbering boundary and measurement scope. |
| [`1254-plan-followup.txt`](1254-plan-followup.txt) | #558 | The updated `Known follow-ups after M7` text and its documented residual. |
| [`1255-fstat-memory-flags.txt`](1255-fstat-memory-flags.txt) | #558 | Exact server environment and client argv, including why no fstat `-m` was used. |
| [`1256-fstat-memory-summary.txt`](1256-fstat-memory-summary.txt) | #558 | Consolidated before/after, parity, checks and residual list. |

Residual: fstat still clones the client's opened, have, attribute and
client-spec maps for field construction, and qualified exact/prefix lookups
keep their bounded result list. fstat has no result-count limit in this server;
the client refuses `fstat -m`. The flag-off path keeps the whole-map snapshot.

## Case-insensitive lookup coverage (issue #560, 2026-12-09)

Remaining path and specification lookups now use the stored-key helpers, the
enable-time inventory names existing case-only variants and no command picks a
variant without an exact spelling. This lane adds 1267-1276 after lane #559
recorded 1257-1266; no earlier record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1267-case-lookup-inventory.txt`](1267-case-lookup-inventory.txt) | #560 | Full exact-lookup inventory, converted categories and deliberate exact-name exceptions. |
| [`1268-case-variant-report.txt`](1268-case-variant-report.txt) | #560 | Live `-C1` startup inventory of paths, label specs and typemap patterns, plus the empty-set report. |
| [`1269-case-variant-refusal.txt`](1269-case-variant-refusal.txt) | #560 | Live refusal of a differently-cased ambiguous name and successful exact spelling. |
| [`1270-case-spec-lookups.txt`](1270-case-spec-lookups.txt) | #560 | Unload/reload, client, stream and job fixtures with mixed-case operands. |
| [`1271-case-label-lookups.txt`](1271-case-label-lookups.txt) | #560 | Label save, labelsync, tag and delete fixtures on one stored label key. |
| [`1272-case-path-lookups.txt`](1272-case-path-lookups.txt) | #560 | Flush, two-path diff, hydration and conflict-check fixtures on stored paths. |
| [`1273-case-admin-spec-lookups.txt`](1273-case-admin-spec-lookups.txt) | #560 | Repo and server spec fixtures plus case-only save refusal. |
| [`1274-case-default-regression.txt`](1274-case-default-regression.txt) | #560 | Exact-mode live and unit regression; no inventory and no case folding. |
| [`1275-case-audit-tests.txt`](1275-case-audit-tests.txt) | #560 | Eight new focused tests and the full binary suite result. |
| [`1276-case-audit-checks.txt`](1276-case-audit-checks.txt) | #560 | Test/check/prose/whitespace results and honest residual list. |

Residual: ASCII folding only, the GUI "test a path" mirror is still exact,
authentication and protection names stay exact by design, and lookups keyed by
a name already read from a stored record remain exact.
## Replication snapshot replay and stamp commit (issue #559, 2026-12-09)

Signed snapshots now carry a replay identity of timestamp plus the digest of
the exact signed payload. An equal timestamp with different bytes is refused;
the identical frame stays idempotent. The accepted stamp is committed with the
state in one metadata transaction, and a failed commit restores the previous
in-memory state. This lane adds 1257-1266 after lane #558 recorded 1247-1256; no earlier
record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1257-replay-rule.txt`](1257-replay-rule.txt) | #559 | Timestamp-plus-digest decision table; equal-timestamp last-write-wins is gone. |
| [`1258-stamp-transaction.txt`](1258-stamp-transaction.txt) | #559 | Stamp row shares the state transaction; the file mirror is written afterwards. |
| [`1259-idempotency.txt`](1259-idempotency.txt) | #559 | Signed window, duplicate handling, blob fetch and forwarding counter tests retained. |
| [`1260-two-server-replay.txt`](1260-two-server-replay.txt) | #559 | Two live servers: capture, older replay, equal-second replacement, exact re-send. |
| [`1261-equal-timestamp-test.txt`](1261-equal-timestamp-test.txt) | #559 | In-window equal-timestamp replacement refused; state, reload and stamp unchanged. |
| [`1262-crash-window-test.txt`](1262-crash-window-test.txt) | #559 | Deterministic pre-commit failure leaves old state and stamp, then retries cleanly. |
| [`1263-test-runs.txt`](1263-test-runs.txt) | #559 | 18 replication unit tests, 7 replication integration tests, 436 bin tests. |
| [`1264-checks.txt`](1264-checks.txt) | #559 | Check, prose and whitespace results; lane numbering boundary. |
| [`1265-docs-and-boundary.txt`](1265-docs-and-boundary.txt) | #559 | Operator doc changes and unchanged wire/blob/forwarding behavior. |
| [`1266-summary.txt`](1266-summary.txt) | #559 | Delivered behavior, numbering boundary and honest residual list. |

Residual: no live interoperability matrix was re-run by this lane. Legacy
unsigned mode still has no replay ordering; a legacy root with only a timestamp
mirror refuses equal-timestamp retries until a strictly newer snapshot arrives.

With both lanes present the evidence index is contiguous through 1276.
## Storage-modifier semantics (issue #561, 2026-12-09)

The CAS stores one whole, deduplicated blob per distinct body. This lane makes
the accepted filetype tokens match that model: +F and +S1..+S3 keep their
tokens with real effects, literal +C/+D requests fail before mutation, and the
typemap keeps its verified display marker. It adds 1277-1286.
record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1277-storage-modifier-decision.txt`](1277-storage-modifier-decision.txt) | #561 | Decision per token and the full-blob CAS model. |
| [`1278-type-validation-accepted-refused.txt`](1278-type-validation-accepted-refused.txt) | #561 | Accepted/refused sets and the exact refusal reasons. |
| [`1279-storage-accounting.txt`](1279-storage-accounting.txt) | #561 | One blob per distinct body; exact byte size; no compression container. |
| [`1280-retention-accounting.txt`](1280-retention-accounting.txt) | #561 | +S1 keeps one revision row with a full 4-byte head blob. |
| [`1281-typemap-display-parity.txt`](1281-typemap-display-parity.txt) | #561 | Verbatim rows and canonical display preserved; +D row refused on save. |
| [`1282-client-help.txt`](1282-client-help.txt) | #561 | fcc help filetypes lists +C/+D as refused and describes the store. |
| [`1283-preserved-behavior.txt`](1283-preserved-behavior.txt) | #561 | +l, +k/+ko and client +x/+w/+m behavior unchanged. |
| [`1284-focused-tests.txt`](1284-focused-tests.txt) | #561 | Focused and full targeted test runs with the new test names. |
| [`1285-checks-and-boundary.txt`](1285-checks-and-boundary.txt) | #561 | Cargo checks, prose/whitespace checks and lane numbering boundary. |
| [`1286-summary.txt`](1286-summary.txt) | #561 | Delivered behavior and the honest residual list. |

Residual: legacy tables can still display a +C label with no storage effect;
ctext and cxtext stay accepted as compatibility spellings. No separate-host
parity matrix was rerun by this lane. The GUI label residual was closed by
#575 in records 1307-1316; the display marker remains a compatibility label.

## Bounded depot-content forwarding (issue #562, 2026-12-09)

The replica relay now accepts one bounded content row: add, edit or delete of a
single file up to 65,536 bytes. The replica stages the body in its CAS, forwards
a compact descriptor over the signed channel, and the commit server fetches the
object with digest and size verification before applying one submitted change.
No depot write is applied on the replica; its snapshot still changes only on the
next pull. This lane adds 1287-1296 after lane #561 recorded 1277-1286; no
earlier record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1287-subset-and-boundary.txt`](1287-subset-and-boundary.txt) | #562 | Accepted command grammar, one-file limit and the untouched repository-transfer boundary. |
| [`1288-signed-channel.txt`](1288-signed-channel.txt) | #562 | Counter, HMAC, allowlist, permission check, in-flight cap and fail-closed behavior carry over. |
| [`1289-cas-staging.txt`](1289-cas-staging.txt) | #562 | Replica staging, reverse fc-fetchblob verification and atomic commit-side application. |
| [`1290-two-server-success.txt`](1290-two-server-success.txt) | #562 | One supported write on the commit server, no local write, then visibility after pull. |
| [`1291-refusals.txt`](1291-refusals.txt) | #562 | Oversized, unsupported action, digest mismatch and unsigned direct request refused with no state change. |
| [`1292-replay-and-failure.txt`](1292-replay-and-failure.txt) | #562 | Captured frame replay refused; unreachable commit leaves no local or commit file. |
| [`1293-tests.txt`](1293-tests.txt) | #562 | Replication tests, binary suite and checker output with the new test names. |
| [`1294-checks.txt`](1294-checks.txt) | #562 | Original prose, whitespace and compile checks. |
| [`1295-docs-and-boundary.txt`](1295-docs-and-boundary.txt) | #562 | Operator doc changes and the unchanged decision 0008 boundary. |
| [`1296-summary.txt`](1296-summary.txt) | #562 | Delivered behavior, numbering boundary and honest residual list. |

Residual: the ordinary multi-frame content commands remain outside the subset,
the replica needs a pull to see a forwarded write, and a failed state save after
verification is reported as a failure without rolling back the in-memory change.

## Mixed-session write setup (issue #574, 2026-12-09/10)

The persistence writer now keeps one metadata write connection so a burst of
commits does not repeat the WAL pragma and schema setup. Durability, dirty-row
handling, strict WAL and the #554 read-only pool are unchanged. This lane adds
1297-1306 after lane #562 recorded 1287-1296; no earlier record was renumbered.
The mixed store+lazy p50 remains far above default: the profile attributes it
to cold store listings and overlapping commit waits, not to the write-side open.

| Artifact | Task | Observation |
|---|---|---|
| [`1297-mixed-profile-design.txt`](1297-mixed-profile-design.txt) | #574 | Exact flags, binaries, harness and per-command profiling method. |
| [`1298-mixed-profile-by-command.txt`](1298-mixed-profile-by-command.txt) | #574 | Write-side setup counters, listing breakdown and the loaded-map finding. |
| [`1299-write-setup-fix-design.txt`](1299-write-setup-fix-design.txt) | #574 | Reusable writer connection, unchanged semantics and reverted experiment. |
| [`1300-write-reuse-tests.txt`](1300-write-reuse-tests.txt) | #574 | Repeated-write restart test and the full 456-test binary suite. |
| [`1301-mixed-before-after.txt`](1301-mixed-before-after.txt) | #574 | Mixed 300-session before/after medians in both modes. |
| [`1302-64-client-before-after.txt`](1302-64-client-before-after.txt) | #574 | 64-client full profile before/after in both modes. |
| [`1303-residual-attribution.txt`](1303-residual-attribution.txt) | #574 | Measured cause of the remaining gap and its limits. |
| [`1304-durability-and-boundary.txt`](1304-durability-and-boundary.txt) | #574 | Durability, strict WAL, dirty rows, read pool and file boundary. |
| [`1305-checks.txt`](1305-checks.txt) | #574 | Targeted checks and evidence index result. |
| [`1306-summary.txt`](1306-summary.txt) | #574 | Delivered work, accepted residual and numbering boundary. |

Residual: the mixed store+lazy latency gap is not closed. p50 is 46.07 ms after
the change against 42.34 ms before in the interleaved set, inside this host's
run spread; the measured listing and commit-wait cost is documented in 1303
instead of being presented as parity.
## Honest filetype storage labels in the GUI (issue #575, 2026-12-09)

The typemap editor and the change-filetype picker no longer describe +C as
compressed storage or +D as delta storage. +C is labelled as a display-only
compatibility marker, the checkbox that would request it is disabled, and +D
is refused in typemap validation and in a filetype request. Stored spec text,
including a legacy +C row, still round-trips verbatim and does not mark the
editor dirty. This lane adds 1307-1316.

| Artifact | Task | Observation |
|---|---|---|
| [`1307-modifier-help-prose.txt`](1307-modifier-help-prose.txt) | #575 | Original help and label wording for the display marker and the refusal. |
| [`1308-typemap-validation.txt`](1308-typemap-validation.txt) | #575 | +D refused before a write; +C kept verbatim with a display-only warning; other tokens unchanged. |
| [`1309-filetype-picker-refusal.txt`](1309-filetype-picker-refusal.txt) | #575 | Disabled marker checkbox and refusal before a reopen request. |
| [`1310-legacy-c-round-trip.txt`](1310-legacy-c-round-trip.txt) | #575 | Stored +C row parses, renders and leaves the editor clean. |
| [`1311-focused-tests.txt`](1311-focused-tests.txt) | #575 | Six focused tests, including the four added here; labels checked for the old claims. |
| [`1312-gui-suite-and-check.txt`](1312-gui-suite-and-check.txt) | #575 | GUI suite 444 passed; cargo check clean. |
| [`1313-prose-and-diff-checks.txt`](1313-prose-and-diff-checks.txt) | #575 | Original prose and whitespace pass; index gap 1297-1306 belongs to #574. |
| [`1314-docs-and-numbering.txt`](1314-docs-and-numbering.txt) | #575 | GUI docs touched and the lane numbering boundary. |
| [`1315-residual-and-boundary.txt`](1315-residual-and-boundary.txt) | #575 | No live frame; display marker preserved; compatibility and storage boundary unchanged. |
| [`1316-summary.txt`](1316-summary.txt) | #575 | Delivered behavior, checks and residual list. |

Residual: no live GUI frame was captured by this lane; a stored +C remains a
display marker with no storage effect, and the exact-case "test a path" mirror
gap from #560 is unchanged. The evidence index check must be rerun after #574
lands with 1297-1306.
## Case-mode folding and bounded preflight (issue #576, 2026-12-09)

The folding boundary is settled as ASCII only: ASCII `A-Z` folds in the server
and the GUI preview, and non-ASCII code points keep their exact values. The
GUI "test a path" preview follows the `Case Handling` field of the last server
info reply, falls back to exact case with an explicit note when that reply is
unavailable, and the per-command ambiguity preflight uses a cached folded-name
index invalidated on state write guard release. Exact spelling still wins and
an ambiguous name is refused without selecting a variant. This lane adds
1317-1326 after lane #575 recorded 1307-1316 and lane #574 owns 1297-1306; no
earlier record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1317-case-folding-boundary.txt`](1317-case-folding-boundary.txt) | #576 | ASCII-only decision, non-ASCII examples and the server/GUI consistency boundary. |
| [`1318-gui-mirror-mode.txt`](1318-gui-mirror-mode.txt) | #576 | Reported mode parsing, preview wording and the offline exact-case note. |
| [`1319-index-design.txt`](1319-index-design.txt) | #576 | Folded-name buckets, per-namespace rule, invalidation and race handling. |
| [`1320-one-million-fixture.txt`](1320-one-million-fixture.txt) | #576 | 1M-row fixture: 28.5 ms linear scan, 1.10 s rebuild, 578 ns warm median. |
| [`1321-default-mode-regression.txt`](1321-default-mode-regression.txt) | #576 | Default exact-mode lookups, preflight and typemap matching regression. |
| [`1322-cache-invalidation-tests.txt`](1322-cache-invalidation-tests.txt) | #576 | Cache reuse, generation bump, rebuild and namespace-scoped refusal tests. |
| [`1323-gui-mirror-tests.txt`](1323-gui-mirror-tests.txt) | #576 | Five focused mirror tests and the 445-test GUI suite. |
| [`1324-targeted-checks.txt`](1324-targeted-checks.txt) | #576 | Server/GUI tests, cargo check, original prose, whitespace and index results. |
| [`1325-docs-and-numbering.txt`](1325-docs-and-numbering.txt) | #576 | Final boundary in the operator roadmap and the lane numbering boundary. |
| [`1326-summary.txt`](1326-summary.txt) | #576 | Delivered behavior, mechanism and honest residual list. |

Residual: Unicode folding stays out of scope, a mutation-heavy workload pays
one index rebuild per state change, no live GUI frame was captured in this
lane, and the local index check remains gapped until 1297-1316 merge.
## Forwarded content-write state semantics (issue #577, 2026-12-09)

A replica cannot install one row of a signed full-snapshot replacement without
creating a divergent depot view, so the pull-only rule stays. The success reply
now says so explicitly. A save failure after verification restores the one
file, change, counter and archive state the command staged, and the client is
never told a change succeeded unless it was durable. This lane adds 1327-1336.

| Artifact | Task | Observation |
|---|---|---|
| [`1327-pull-only-decision.txt`](1327-pull-only-decision.txt) | #577 | Why no immediate replica-local view; pull remains the only honest refresh. |
| [`1328-cli-notice.txt`](1328-cli-notice.txt) | #577 | Exact client notice on success and its absence on a failed write. |
| [`1329-rollback-design.txt`](1329-rollback-design.txt) | #577 | Bounded one-file capture and restore under one state write lock. |
| [`1330-rollback-add.txt`](1330-rollback-add.txt) | #577 | Failed add leaves no file, change or archive; retry reuses change 1. |
| [`1331-no-partial-edit.txt`](1331-no-partial-edit.txt) | #577 | Failed edit preserves the prior revision and mirror; retry uses change 2. |
| [`1332-two-server-refresh.txt`](1332-two-server-refresh.txt) | #577 | Two-server notice, stale replica view and visibility after pull. |
| [`1333-focused-tests.txt`](1333-focused-tests.txt) | #577 | Replication, integration and binary suite results with the new test names. |
| [`1334-checks.txt`](1334-checks.txt) | #577 | Cargo check, original prose, whitespace and evidence-index checks. |
| [`1335-docs-and-boundary.txt`](1335-docs-and-boundary.txt) | #577 | Operator doc changes and the 1297-1326 numbering boundary. |
| [`1336-summary.txt`](1336-summary.txt) | #577 | Delivered behavior and the honest residual list. |

Residual: the replica still needs a pull for read-your-writes, ordinary
multi-frame content commands remain outside the subset, the fault is injected
by a test-only hook, and the live interoperability matrix was not rerun.
## Legacy unsigned replay ordering (issue #578, 2026-12-10)

An unsigned snapshot is now admitted only on a fresh root and only once with a
given body. The receiver commits a prefixed payload digest with the state,
accepts an identical re-send as a no-op, refuses any different unsigned body,
and refuses unsigned frames entirely once a signed stamp exists. A signed
upgrade must be strictly newer than the unsigned receipt time. Signed mode,
the clock window and the forwarding path are unchanged. This lane adds 1337-1346.

| Artifact | Task | Observation |
|---|---|---|
| [`1337-unsigned-ordering-rule.txt`](1337-unsigned-ordering-rule.txt) | #578 | First-apply digest guard, identical retry, refusal cases and signed upgrade rule. |
| [`1338-fresh-legacy-root.txt`](1338-fresh-legacy-root.txt) | #578 | Fresh root installs v1, records the guard, and refuses a different unsigned body. |
| [`1339-identical-retry.txt`](1339-identical-retry.txt) | #578 | Three identical unsigned frames leave state, stamp and mirror unchanged. |
| [`1340-signed-upgrade.txt`](1340-signed-upgrade.txt) | #578 | Equal receipt time refused; a newer signed frame migrates the root; old bodies stay out. |
| [`1341-no-downgrade.txt`](1341-no-downgrade.txt) | #578 | A signed root refuses unsigned frames even with the legacy opt-in enabled. |
| [`1342-equal-timestamps.txt`](1342-equal-timestamps.txt) | #578 | Timestamp-only mirror blocks unsigned and equal-timestamp frames until a newer one arrives. |
| [`1343-tests.txt`](1343-tests.txt) | #578 | Five new tests, 26 replication unit tests, 10 integration tests and 456 binary tests. |
| [`1344-checks.txt`](1344-checks.txt) | #578 | Cargo check, prose and whitespace checks; lane numbering boundary. |
| [`1345-docs-and-boundary.txt`](1345-docs-and-boundary.txt) | #578 | Operator doc changes; forwarded content-write state left to its own lane. |
| [`1346-summary.txt`](1346-summary.txt) | #578 | Delivered behavior and the honest residual list. |

Residual: a root with no durable guard from an older unsigned build cannot
identify a first captured frame; changed bodies need signed frames; a signed
upgrade in the same second as the last unsigned apply must be retried later.
No live multi-server interoperability matrix was rerun by this lane.
## Broadened packaged desktop association (issue #579, 2026-12-09)

The opt-in tarball helper now advertises the ten types the client opens as
local paths: plain text, Markdown, Rust, Python, shell, C source and header,
JSON, YAML and PNG. Well-formed types outside that set are refused with the
reason, `--default` still leaves existing handlers alone, and `--uninstall`
removes only this entry. No icon ships: the original project mark is allowed by
policy, but a flat archive has no stable icon install path. This lane adds
1347-1356 after the reserved 1297-1346 ranges of lanes #574-#578; no earlier
record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1347-desktop-type-decision.txt`](1347-desktop-type-decision.txt) | #579 | Supported-type decision from text preview/diff and PNG-only image decoding. |
| [`1348-supported-types.txt`](1348-supported-types.txt) | #579 | Exact generated MimeType line, per-type assertions and a narrow --mime list. |
| [`1349-refusal-reasons.txt`](1349-refusal-reasons.txt) | #579 | Refusal message for each unsupported category; a mixed list writes no entry. |
| [`1350-default-and-uninstall.txt`](1350-default-and-uninstall.txt) | #579 | Existing, self-owned and unreadable defaults; eight unclaimed types set; uninstall. |
| [`1351-help-and-validation.txt`](1351-help-and-validation.txt) | #579 | Help text, syntax-first validation and supported-set membership check. |
| [`1352-icon-decision.txt`](1352-icon-decision.txt) | #579 | No icon ships: policy permits the original mark, packaging has no stable path; gate refuses icons. |
| [`1353-packaging-checker.txt`](1353-packaging-checker.txt) | #579 | Tarball gate, per-type and icon checks, packaged install/refusal/default/uninstall. |
| [`1354-shell-checks.txt`](1354-shell-checks.txt) | #579 | Syntax, prose, diff and both shell checks: 78 and 39 passes. |
| [`1355-docs-and-boundary.txt`](1355-docs-and-boundary.txt) | #579 | Operator/release/workflow prose updates and the reserved numbering boundary. |
| [`1356-summary.txt`](1356-summary.txt) | #579 | Delivered behavior and the honest residual list. |

Residual: the index is contiguous only after the five preceding lanes land;
no live desktop double-click was captured, no real default handler was changed,
and other image formats stay outside the advertised set.
## Per-file shelf subsets and stream-spec shelves (issue #588, 2026-12-10)

A shelf now stores a bounded list of stream specifications on the same
changelist record as shelved files. File operands on shelve and unshelve select
a subset without changing the rest of a shelf; `-S` shelves or restores a
named spec with owner and write-access checks. The client, GUI and server
tests, loopback runs and restart check are recorded here. This lane adds
1357-1366 after #579 recorded 1347-1356; no earlier number was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1357-shelf-subset-design.txt`](1357-shelf-subset-design.txt) | #588 | Bounded spec rows on the change record, command flags and unchanged checks. |
| [`1358-server-subset-tests.txt`](1358-server-subset-tests.txt) | #588 | Two focused server tests: only the named file changed, shelf and digest survive restart. |
| [`1359-server-spec-tests.txt`](1359-server-spec-tests.txt) | #588 | Spec shelf persistence, bounds, validation and read-only refusal. |
| [`1360-client-help-and-options.txt`](1360-client-help-and-options.txt) | #588 | Client option validation, help text and preserved compatibility flags. |
| [`1361-gui-subset-actions.txt`](1361-gui-subset-actions.txt) | #588 | GUI subset dialogs, command labels and full 451-test suite. |
| [`1362-gui-stream-spec-action.txt`](1362-gui-stream-spec-action.txt) | #588 | Confirmed stream-spec action and its server-acknowledgement rule. |
| [`1363-live-subset-shelve-unshelve.txt`](1363-live-subset-shelve-unshelve.txt) | #588 | Live subset shelve and restore; the unselected file keeps its earlier body. |
| [`1364-live-stream-spec-shelf.txt`](1364-live-stream-spec-shelf.txt) | #588 | Live spec shelf, listing and explicit restore through the client. |
| [`1365-live-restart-and-checks.txt`](1365-live-restart-and-checks.txt) | #588 | Restart persistence, all checks and the parallel-test isolation note. |
| [`1366-summary.txt`](1366-summary.txt) | #588 | Verified behavior, evidence map and the honest residual list. |

Residual: conflict preview, skip-unchanged and revert-before-unshelve stay
unsupported; no live GUI frame was captured in this lane; and the default
parallel server suite keeps a pre-existing environment-variable race in a
download-resume test.
## Live GUI frames for the delivered row surface (issue #589, 2026-12-10)

Five delivered surfaces were captured from a disposable loopback server and
workspace with the existing screenshot driver. The driver gained four capture
options (extra GUI hooks, extra settings lines, an extra seed script and a
frame-delay mode); its targeted shell suite passes 44/44. Two inert
acceptance-only GUI hooks open the Message of the Day window and dismiss the
session notice for a capture. No product command, dialog flow or persistence
rule changed. Record 1367 carries the binaries, hashes, full commands and the
shared environment; the per-surface records carry the seeds, flags and exact
observations. Frame sources were validated PPMs converted to PNG; no vendor
asset was used. This lane adds 1367-1376.
at 1367 and does not renumber any cited record.

| Artifact | Task | Observation |
|---|---|---|
| [`1367-live-capture-setup.txt`](1367-live-capture-setup.txt) | #589 | Environment, binary hashes, driver options, all five capture commands and the shared initial-load observation. |
| [`1368-streams-optional-columns.png`](1368-streams-optional-columns.png) | P0-14 | Streams list with Owner, Date and Options enabled: dev and main rows, both owner `accept`, date `2026/12/10` and the `user-streams --meta` option text. |
| [`1369-streams-optional-columns.txt`](1369-streams-optional-columns.txt) | P0-14 | Stream depot/child seed, saved column string, server output and the clipped-cell limit. |
| [`1370-find-text-results.png`](1370-find-text-results.png) | P2-8 | Find Text with `seed`: one File/Rev/Line/Text row for `//depot/src/main.rs` #1 line 2, `println!("seed");`. |
| [`1371-find-text-results.txt`](1371-find-text-results.txt) | P2-8 | Find Text hook flag, seeded file body, result count and the hosted-search residual. |
| [`1372-job-view-columns.png`](1372-job-view-columns.png) | P2-2 | Saved view `Capture Columns`: one live JOB-001 row with User, Status, Job and Description in the view's order and Date hidden. |
| [`1373-job-view-columns.txt`](1373-job-view-columns.txt) | P2-2 | Settings keys, query, column order and the difference from the global Jobs layout. |
| [`1374-folder-diff-content-verified.png`](1374-folder-diff-content-verified.png) | P2-3 | Cross-root label pair with one probed, printed-payload-equal `main.rs` row and a separate Changed row. |
| [`1375-folder-diff-content-verified.txt`](1375-folder-diff-content-verified.txt) | P2-3 | Mirror seed, labels, probe notice, counts and the label-scope/1 MiB/32-pair limits. |
| [`1376-motd-shown.png`](1376-motd-shown.png) | P1-17 | Message of the Day full-text window with the seeded two-line notice and Dismiss for this session. |
| [`live-motd-frames.txt`](live-motd-frames.txt) | P1-17 | MOTD seed, three hook sets, ports and the notice/dismissal transcript. |
| [`motd-notice.png`](motd-notice.png) | P1-17 | Support frame: Notification Center before dismissal, 2 notices including the unread MOTD notice. |
| [`motd-dismissed.png`](motd-dismissed.png) | P1-17 | Support frame: same center after dismissal, 1 notice and no MOTD row. |

Residual: the numbered index is contiguous only once lane #588 carries
1357-1366. The first Files/Info refresh is delayed by the session MOTD read at
this head, so the Streams and Jobs captures use the timed refresh and the
frame-delay mode; no product fix was made here. Options and classification
cells clip at their pane widths, with the full text quoted from the Log pane.
Find Text showed one match and did not re-drive navigation or cap states; the
folder probe compares printed text rather than a content digest and used label
scopes because a direct cross-depot folder path is refused from this client
view. MOTD open and dismiss were invoked by acceptance hooks rather than
pointer clicks; the button paths stay covered by the GUI tests.
## Signed journal following and its boundary (issue #594, 2026-12-10)

A commit server now publishes a bounded, ordered change feed for the compact
single-file writes its forwarding path already commits. An ordinary follower
requests records explicitly; each request and entry is signed, the entry
carries the digest of the exact record bytes and the previous chain digest,
and the stamped state install reuses the existing snapshot replay decision.
The two-server follow test applies two commits in order; a test-only save fault
rolls the first one back with no file, change, archive or cursor row, and the
disarmed retry applies the same record. Locks are never transferred: journal
records carry submitted changes only, a local open on the journaled path blocks
its record, and there is no promotion. Failover, lock takeover, multi-frame
journaling and topology registration are dated non-goals. This lane adds
1377-1386 after #589 recorded up to 1376; no earlier number was renumbered and
later batches own 1387 onward.

| Artifact | Task | Observation |
|---|---|---|
| [`1377-journal-transport-decision.txt`](1377-journal-transport-decision.txt) | #594 | Supported one-way flow, signed request/entry policy, digest chain and retention bound. |
| [`1378-signature-primitives.txt`](1378-signature-primitives.txt) | #594 | Four new signing primitives, constant-time tags and three unit tests. |
| [`1379-journal-storage-and-chain.txt`](1379-journal-storage-and-chain.txt) | #594 | Source journal/id files, follower cursor, strict-chain validation and pruning anchor. |
| [`1380-two-server-follow.txt`](1380-two-server-follow.txt) | #594 | Two commits applied in order, archives verified, no local lock, idempotent retry. |
| [`1381-deterministic-rollback.txt`](1381-deterministic-rollback.txt) | #594 | Test-only save fault, empty rollback, successful retry and forged-head refusal. |
| [`1382-lock-boundary.txt`](1382-lock-boundary.txt) | #594 | No lock transfer, local-open block, no promotion and reasons for the non-goals. |
| [`1383-existing-guards.txt`](1383-existing-guards.txt) | #594 | Forwarding counter, snapshot stamp, legacy policy and blob checks left unchanged. |
| [`1384-targeted-tests.txt`](1384-targeted-tests.txt) | #594 | Focused replication run: 3 library, 26 binary unit and 14 integration tests passed. |
| [`1385-checks-and-boundary.txt`](1385-checks-and-boundary.txt) | #594 | Cargo check, prose, whitespace and evidence-index checks; docs and numbering boundary. |
| [`1386-summary-and-residual.txt`](1386-summary-and-residual.txt) | #594 | Delivered behavior, append/cursor/timestamp residuals and the no-live-matrix note. |

Residual: a failed source-side journal append leaves the change out of the feed
until a full pull reseeds the follower; a cursor behind the retention window
needs a verified backup; snapshot pulls mix with journal state only when
strictly newer; and no live interoperability matrix was rerun.
## Broker and proxy trust, cache and flag coverage (issue #595, 2026-12-10)

This lane closes the broker/proxy rows of the shipped-artifact compatibility
inventory. Broker identity settings, `checkauth` probes and external handlers
now have bounded deadlines and negative tests; proxy submit caching accepts a
gzip representation, the bounded cache reports eviction metrics, and the
documented option matrix has parse tests. Direct listeners keep TLS 1.2 under
decision 0012, with credentials still relayed pass-through. This lane adds 1387-1396.

| Artifact | Task | Observation |
|---|---|---|
| [`1387-broker-trust-model.txt`](1387-broker-trust-model.txt) | #595 | Identity settings, ticket precedence, certificate authority and the pass-through boundary for client challenges. |
| [`1388-broker-handler-timeouts.txt`](1388-broker-handler-timeouts.txt) | #595 | Configurable 1-60 second deadline, killed process groups, stalled probe and invalid-output refusals. |
| [`1389-broker-flag-matrix.txt`](1389-broker-flag-matrix.txt) | #595 | `P4BROKEROPTIONS` precedence, accepted flags and explicit unknown-option refusal. |
| [`1390-proxy-cache-submit-gzip.txt`](1390-proxy-cache-submit-gzip.txt) | #595 | Gzip representation accepted on submit, mismatches still discarded, opt-in default preserved. |
| [`1391-proxy-eviction-metrics.txt`](1391-proxy-eviction-metrics.txt) | #595 | Evicted files/bytes and cache errors in the snapshot; additive `-l -s` line only when non-zero. |
| [`1392-proxy-flag-matrix.txt`](1392-proxy-flag-matrix.txt) | #595 | `-u/-e/-xD/-l/-m` and the other proxy options, bounds, attached forms and `P4POPTIONS` precedence. |
| [`1393-tls13-scope.txt`](1393-tls13-scope.txt) | #595 | TLS 1.2 direct-listener decision, external terminator route and unchanged credential handling. |
| [`1394-docs-and-roadmap.txt`](1394-docs-and-roadmap.txt) | #595 | Documentation and roadmap status updates, original prose and the numbering boundary. |
| [`1395-checks.txt`](1395-checks.txt) | #595 | Owner checks: 36 proxy and 60 broker tests, cargo check, prose check and whitespace check. |
| [`1396-summary.txt`](1396-summary.txt) | #595 | Delivered behavior, evidence map and honest residual list. |

Residual: TLS 1.3 was not negotiated against a real client, no live reference
client was driven through the flag matrices, and replication, shelf-preview and
capture-only parity items stay with their own batches. The numbered set is
contiguous only after the reserved ranges from those lanes land.

## Client shortcuts, shelf preview and refusals (issue #596, 2026-12-10)

The desktop now keeps local global-chord assignments with a collision check on
Save, a bounded read-only revision-conflict preview in the Unshelve dialog, a
consolidated refusal matrix and one cap semantics table. Three disabled
controls gained visible reasons. This lane adds 1397-1406. The earlier
1376 records; the 1377-1396 range belongs to parallel batches, so no earlier
number was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1397-shortcut-assignment-design.txt`](1397-shortcut-assignment-design.txt) | #596 | Editable chord set, canonical parsing, reserved labels and settings keys. |
| [`1398-shortcut-collision-tests.txt`](1398-shortcut-collision-tests.txt) | #596 | Duplicate, reserved and unsupported warnings plus synthetic-key dispatch tests. |
| [`1399-shortcut-save-and-shelf-warning.txt`](1399-shortcut-save-and-shelf-warning.txt) | #596 | Save/Revert/Reset wiring, status text and preserved focus rules. |
| [`1400-shelf-conflict-preview-design.txt`](1400-shelf-conflict-preview-design.txt) | #596 | Bounded rows from open/have/Files data; shelve and unshelve commands untouched. |
| [`1401-shelf-conflict-preview-tests.txt`](1401-shelf-conflict-preview-tests.txt) | #596 | Real revision values, six findings, omission count and unchanged workflow tests. |
| [`1402-unshelve-preview-surface.txt`](1402-unshelve-preview-surface.txt) | #596 | Dialog rows, boundary note and visible overwrite reason. |
| [`1403-refusal-coverage-matrix.txt`](1403-refusal-coverage-matrix.txt) | #596 | Disabled families, visible reasons and linked tests. |
| [`1404-visible-refusal-fixes.txt`](1404-visible-refusal-fixes.txt) | #596 | Tooltip-only and missing reasons fixed without relaxing enabled states. |
| [`1405-cap-semantics-table.txt`](1405-cap-semantics-table.txt) | #596 | One bound table and the Find Text note generated from constants. |
| [`1406-summary.txt`](1406-summary.txt) | #596 | Delivered behavior, checks and the honest residual list. |

Residual: no live pointer capture of the Shortcuts page or the Unshelve preview
was taken, and no second-user shelf conflict run was performed. The intervening
numbered records belong to parallel batches; the index check is contiguous only
after they land.

## CLI defaults, help and error text (issue #597, 2026-12-10)

The local client's argument-batch default now matches the observed 128, with
explicit `-b N` unchanged. A narrow startup-help pass produced a differential
flag matrix for the server, proxy and broker; server tokens outside the
implemented set are refused by name. Quota, frame-cap and bound errors keep
their shared functional tokens, embedded-library diagnostics are excluded, and
the companion-service startup banners plus language/encoding labels are
compared at token level. This lane adds 1407-1416 and does not renumber earlier
records.

| Artifact | Task | Observation |
|---|---|---|
| [`1407-startup-help-pass.txt`](1407-startup-help-pass.txt) | #597 | Narrow token capture for the three startup-help paths; no help prose retained. |
| [`1408-client-batch-default.txt`](1408-client-batch-default.txt) | #597 | Default 128, explicit `-b N` preserved, help and docs updated, batching tests. |
| [`1409-server-flag-matrix.txt`](1409-server-flag-matrix.txt) | #597 | Accepted server tokens, named refusals for the rest, help list and tests. |
| [`1410-proxy-broker-flag-matrix.txt`](1410-proxy-broker-flag-matrix.txt) | #597 | Every observed proxy and broker token accepted; extensions marked separately. |
| [`1411-quota-error-text.txt`](1411-quota-error-text.txt) | #597 | Shared file-size and quota tokens, original ForceCraft sentences, focused test. |
| [`1412-frame-and-limit-text.txt`](1412-frame-and-limit-text.txt) | #597 | 64 KiB frame-limit wording, monitor/retry/batch bounds and focused test. |
| [`1413-excluded-library-strings.txt`](1413-excluded-library-strings.txt) | #597 | Library-origin diagnostics excluded from CLI comparison and asserted absent. |
| [`1414-startup-banner-comparison.txt`](1414-startup-banner-comparison.txt) | #597 | One-line proxy/broker notices with endpoint attribution and quiet suppression. |
| [`1415-language-encoding-labels.txt`](1415-language-encoding-labels.txt) | #597 | `-L`/`-C`/`-Q` labels, en/C/POSIX and UTF-8 tokens, original refusal prose. |
| [`1416-summary.txt`](1416-summary.txt) | #597 | Delivered items, checks, documentation links and residual scope. |

Residual: refused server flags are documented divergences rather than
implementations; the matrices are parse-level; library-origin diagnostics stay
outside the comparison. Later batches own 1417 and above.

## Capture and documentation parity set (issue #598, 2026-12-10)

The shipped-artifact compatibility inventory left a capture/documentation set
that changes no product behavior. This lane captured live frames of the tab
strip, the top-level menu tree, notification wording, a saved job query with a
status filter, a task/sparse stream boundary and the preview over-limit
message. It published a per-view column map, a UI state-key map, saved-filter
naming and association boundaries, and a preference-label check. The frame
sources were validated PPMs converted locally to PNG. Acceptance hooks and
settings fixtures stand in for pointer gestures; the driver has no input
synthesis, and no hook was added to the product for this lane. This lane owns
1417-1426; the parallel client-fidelity lane owns 1407-1416, so the index is
contiguous only after that lane lands.

| Artifact | Task | Observation |
|---|---|---|
| [`1417-live-capture-setup.txt`](1417-live-capture-setup.txt) | #598 | Binary hashes, driver options, base and extra seeds, settings fixtures and all capture commands. |
| [`1418-tab-strip.png`](1418-tab-strip.png) | P0-12 | Eleven restored tabs, their live labels, the selected Pending tab and the "+" / view-mode controls at 2400x1200; notes in `tab-strip-notes.txt`. |
| [`1419-menu-tree.png`](1419-menu-tree.png) | P0-13 | File menu hierarchy with submenu arrows, enabled items and greyed associations/print/cancel entries; notes in `menu-tree-notes.txt`. |
| [`1420-notification-wording.png`](1420-notification-wording.png) | P1-17 | Two notices with exact visible wording, filter counts and an unread server notice; notes in `notification-wording-notes.txt`. |
| [`1421-job-query-status.png`](1421-job-query-status.png) | P2-2 | Saved "Open Jobs" query, `user-jobs -m 2000 -e status=open`, two open rows and the closed row excluded; notes in `job-query-status-notes.txt`. |
| [`1422-preview-over-limit.png`](1422-preview-over-limit.png) | P1-3 | Preview pane refusal for a 1.5 MiB file at a 1 MiB cap with the exact visible sentence; notes in `preview-over-limit-notes.txt`. |
| [`1423-task-stream-boundary.png`](1423-task-stream-boundary.png) | P1-6 | Live task-stream row in Streams; paired server refusal transcript and source-verified shell literal; notes in `task-stream-boundary-notes.txt`. |
| [`1424-column-map-and-state-keys.txt`](1424-column-map-and-state-keys.txt) | #598 | Live-row column map, state-key map and saved-filter/association boundaries with the two contact sheets. |
| [`1425-preference-label-checks.txt`](1425-preference-label-checks.txt) | #598 | System-palette change, font/icon labels and language/encoding labels with explicit limits. |
| [`1426-summary-and-residual.txt`](1426-summary-and-residual.txt) | #598 | Checks, status-marker changes, accepted evidence and the honest residual list. |
| [`column-map-primary.png`](column-map-primary.png) | #598 | Support contact sheet of the twelve primary views drawn from live rows. |
| [`column-map-optional.png`](column-map-optional.png) | #598 | Support contact sheet of Pending, Submitted, Workspaces and Streams with optional columns enabled. |
| [`preferences-display.png`](preferences-display.png) | P2-7, P2-9 | Support frame: icon, palette, language and encoding labels on the Display page. |
| [`preferences-fonts.png`](preferences-fonts.png) | P2-7 | Support frame: application, content and log font pickers and their labels. |
| [`theme-system-light.png`](theme-system-light.png) | P2-7 | Support frame: System palette sampled from a light platform signal. |
| [`theme-system-dark.png`](theme-system-dark.png) | P2-7 | Support frame: same fixture sampled from a dark platform signal. |

Residual: no pointer-driven child-stream refusal, submenu expansion or
per-extension association dialog was captured; language selection and charset
conversion remain explicit unavailable states. The 1407-1416 gap belongs to
the parallel lane. No numbered record was renumbered, and no vendor text,
asset, icon, font or translation was added.

## Auto Resolve and re-resolve cycle (issue #606, 2026-12-11)

A seeded two-user conflict was accepted by the Auto Resolve page, then reopened
and accepted again through the Re-resolve… entry point. The server records and
workspace bytes were checked after each step; a read-only workspace file exposed
and fixed a write failure in the second path. This lane owns 1427-1436; later
lanes own 1437 and above.

| Artifact | Task | Observation |
|---|---|---|
| [`1427-resolve-seed-and-environment.txt`](1427-resolve-seed-and-environment.txt) | #606 | Disposable loopback setup, two users and workspaces, the integrated conflict and the safe-accept boundary. |
| [`1428-auto-resolve-page.png`](1428-auto-resolve-page.png) | P0-6 | Auto Resolve page after the acceptance: one file `resolved (safe)`, the Safe strategy selected, the session resolved list and the command log. |
| [`1429-auto-resolve-server-state.txt`](1429-auto-resolve-server-state.txt) | #606 | Empty unresolved query, `copy from` server record and incoming workspace bytes after Auto Resolve. |
| [`1430-re-resolve-result.png`](1430-re-resolve-result.png) | P0-6 | Reopened resolved file on the Interactive page, `resolved (Merged)`, the resolved list and the second acceptance in the log. |
| [`1431-reresolve-server-state.txt`](1431-reresolve-server-state.txt) | #606 | Same record moved to `edit from`, new workspace bytes, and the read-only write fix. |
| [`1432-resolve-command-transcript.txt`](1432-resolve-command-transcript.txt) | #606 | Preview, safe auto flag, resolved query and force accept lines with server results. |
| [`1433-focused-tests.txt`](1433-focused-tests.txt) | #606 | Four focused tests for both paths, the disabled reasons and the read-only write. |
| [`1434-checks.txt`](1434-checks.txt) | #606 | Full GUI suite, GUI check, prose and whitespace checks. |
| [`1435-status-and-boundary.txt`](1435-status-and-boundary.txt) | P0-6 | Verified items, unchanged submit item, safe-resolve boundary and diff residual. |
| [`1436-summary.txt`](1436-summary.txt) | #606 | Outcome of the two resolve passes and the owned evidence range. |
## Additive keyboard selection (issue #607, 2026-12-11)

The table navigation path now distinguishes plain Shift range replacement from
Ctrl/Cmd+Shift additive range extension. Plain arrow movement, Ctrl/Cmd
anchor moves, Ctrl+A, and the reserved letter chords keep their earlier
behaviour. Flat tables and tree-shaped tables share the same selection store,
and the range is bounded by the rows the view has loaded. Six focused tests
were added; the keyboard row in [`P0.md`](../../P0.md) records the verified
behaviour and its residual.

| Artifact | Task | Observation |
|---|---|---|
| [`1437-additive-selection-semantics.txt`](1437-additive-selection-semantics.txt) | #607 | Modifier matrix, anchor rules and the loaded-row boundary of the new helper. |
| [`1438-modifier-matrix-tests.txt`](1438-modifier-matrix-tests.txt) | #607 | Plain arrow, Shift, Ctrl, Ctrl+Shift and the reserved letter chords, focused run. |
| [`1439-additive-range-tests.txt`](1439-additive-range-tests.txt) | #607 | Disjoint rows survive, passed rows survive reversal, plain Shift still shrinks. |
| [`1440-boundary-row-tests.txt`](1440-boundary-row-tests.txt) | #607 | First and last loaded rows, empty model, stale anchor, no invented indices. |
| [`1441-tree-row-tests.txt`](1441-tree-row-tests.txt) | #607 | Additive step across change headers, indented file rows and shelf placeholders. |
| [`1442-live-dispatch-check.txt`](1442-live-dispatch-check.txt) | #607 | Real key events through the production handler and the shortcut registry. |
| [`1443-suite-and-check.txt`](1443-suite-and-check.txt) | #607 | Full GUI suite 464 passed, focused filters, clean compile. |
| [`1444-prose-and-diff-check.txt`](1444-prose-and-diff-check.txt) | #607 | Original-prose check, patch check and evidence-index scope. |
| [`1445-p0-status-update.txt`](1445-p0-status-update.txt) | #607 | Keyboard row update tied to the verified checks. |
| [`1446-summary.txt`](1446-summary.txt) | #607 | Delivered behaviour, checks, residual and numbering boundary. |

Residual: the live check used real key events in the running handler, with no
desktop pointer or key-forwarding capture in this lane. The 1427-1436 range is
owned by parallel batches, so the numbered set is contiguous only after those
records land. This lane owns 1437-1446; later lanes own 1447 onward.

## Mixed store+lazy latency residual (issue #612, 2026-12-11)

The mixed 300-session shape was profiled again on a three-logical-CPU host.
Phase counters put the remaining p50 in listing read-lock waits that overlap
commit acknowledgement waits; cold connection checkout and statement
preparation add variance but are not the main term. Removing the artificial
commit window gave no stable gain, so the gap is recorded as an accepted
residual with medians instead of a parity claim. No product source changed.

| Artifact | Task | Observation |
|---|---|---|
| [`1447-mixed-profile-method.txt`](1447-mixed-profile-method.txt) | #612 | Host, binary identities, exact flags, modes and median convention. |
| [`1448-mixed-by-command.txt`](1448-mixed-by-command.txt) | #612 | Mixed, all-files and all-write medians in both metadata modes. |
| [`1449-residual-attribution.txt`](1449-residual-attribution.txt) | #612 | Phase counters: read-lock waits, access checks, commit waits and save work. |
| [`1450-bounded-fix-evaluation.txt`](1450-bounded-fix-evaluation.txt) | #612 | Commit-window experiment and rejected bounded alternatives. |
| [`1451-mixed-300-medians.txt`](1451-mixed-300-medians.txt) | #612 | Mixed 300-session medians and individual runs on the clean server. |
| [`1452-64-client-medians.txt`](1452-64-client-medians.txt) | #612 | 64-client read, submit, sync, CPU and RSS medians in both modes. |
| [`1453-correctness-boundary.txt`](1453-correctness-boundary.txt) | #612 | Unchanged digest, bound, ordering, access and durability paths. |
| [`1454-checks.txt`](1454-checks.txt) | #612 | Targeted test, check and prose commands with results. |
| [`1455-baseline-update.txt`](1455-baseline-update.txt) | #612 | Dated benchmark table update and retained earlier baselines. |
| [`1456-summary.txt`](1456-summary.txt) | #612 | Delivered items, accepted residual and numbering boundary. |

Residual: the mixed store+lazy p50 median is 24.07 ms against 15.60 ms on
default, with p99 medians 68.85 ms and 66.30 ms inside the run spread. The
numbers are loopback and tmpfs on three logical CPUs, not a 1M-row or remote
result. Numbers 1427-1446 belong to parallel lanes and remain in this index;
no earlier record was renumbered.
## Independent Refresh control (issue #608, 2026-12-11)

The active view now has an explicit refresh command in the View menu, the main
toolbar and the header of a torn-off window. The command uses one availability
rule, refuses to duplicate an in-flight read, keeps selection and filter state
and reports refusals and failures on the existing status and error surfaces.
The timed refresh and the all-views shortcut are unchanged. The P1 multi-window
row records the verified production paths; no desktop gesture or external
server mutation was driven in this lane. This lane owns 1457-1466.

| Artifact | Task | Observation |
|---|---|---|
| [`1457-refresh-control-design.txt`](1457-refresh-control-design.txt) | #608 | Scope, boundaries and the shared availability rule for the explicit command. |
| [`1458-action-availability.txt`](1458-action-availability.txt) | P1-8 | Enabled views, refused views, spoken label and enabled/disabled tooltips. |
| [`1459-busy-and-duplicate-guard.txt`](1459-busy-and-duplicate-guard.txt) | #608 | Busy refusal, empty queue, one log line and the reset timer. |
| [`1460-error-path.txt`](1460-error-path.txt) | #608 | Offline, failed start and failed reply on the status, log and error surfaces. |
| [`1461-view-data-update.txt`](1461-view-data-update.txt) | #608 | Fresh row swapped in through the reply loop with selection and filters intact. |
| [`1462-torn-window-control.txt`](1462-torn-window-control.txt) | P1-8 | Header button beside Dock, shared label/tooltip and child-tab dispatch. |
| [`1463-focused-tests.txt`](1463-focused-tests.txt) | #608 | Seven focused tests covering availability, busy state, errors and data update. |
| [`1464-guarded-checks.txt`](1464-guarded-checks.txt) | #608 | Full GUI suite, compile check, original-prose check and patch check. |
| [`1465-status-row.txt`](1465-status-row.txt) | P1-8 | Row update limited to verified paths and the numbering boundary. |
| [`1466-summary.txt`](1466-summary.txt) | #608 | Delivered behaviour, checks and the honest residual. |

## Deep-tree responsiveness (issue #609, 2026-12-11)

A seeded 10,000-file / 32-level tree served from a disposable loopback listener
was used to time the four tree operations through the production functions. The
verified bottleneck was the per-frame row loop, which laid out and text-measured
every flattened row; it is now bounded to the scroll viewport. Filter, selection,
expansion and refresh medians are recorded as an accepted budget rather than a
parity claim.
| Artifact | Task | Observation |
|---|---|---|
| [`1467-deep-tree-method.txt`](1467-deep-tree-method.txt) | #609 | Host, build profile, seeded 10,000-file / 32-level fixture, loopback source, operations and median convention. |
| [`1468-baseline-medians.txt`](1468-baseline-medians.txt) | #609 | Warm and cold before medians; 11,814 rows laid out and measured per frame. |
| [`1469-bottleneck-attribution.txt`](1469-bottleneck-attribution.txt) | #609 | Per-frame row work identified as the bottleneck; other four operations attributed. |
| [`1470-bounded-fix.txt`](1470-bounded-fix.txt) | #609 | Fixed-row viewport change, unchanged row set and stable identities. |
| [`1471-after-medians.txt`](1471-after-medians.txt) | #609 | Warm after medians; per-frame row text work 0.036 ms against 15.7 ms. |
| [`1472-correctness-boundary.txt`](1472-correctness-boundary.txt) | #609 | Cap enforcement, filter/toggle/expansion/selection preservation, no server change. |
| [`1473-focused-tests.txt`](1473-focused-tests.txt) | #609 | Four added tests for caps, reachable selection and the measured operations. |
| [`1474-guarded-checks.txt`](1474-guarded-checks.txt) | #609 | Full GUI suite, compile check, prose check, patch check and evidence index. |
| [`1475-status-row.txt`](1475-status-row.txt) | P1-16 | Row update limited to verified behaviour and the accepted budget. |
| [`1476-summary.txt`](1476-summary.txt) | #609 | Delivered change, numbers, residual and numbering boundary. |

Residual: the filter and refresh medians are accepted budgets, not a parity
match, and no desktop pointer gesture was driven in this lane. The numbers are
debug-profile medians on a three-logical-CPU host. Earlier records were not
renumbered; 1477 and above remain for later lanes.
## Cross-root proof bounds (2026-12-11, #610)

The cross-root content proof now covers up to 128 same-revision pairs at 8 MiB
per side, chosen from an in-process budget measurement rather than set by hand.
Exact payload comparison and every result label are unchanged; rows beyond the
caps still say revision identity only. This lane owns 1477-1486; the 1467-1476
range is another lane's and 1487 onward is reserved.

| Artifact | Task | Observation |
|---|---|---|
| [`1477-cross-root-proof-bound-design.txt`](1477-cross-root-proof-bound-design.txt) | #610 | Problem, measurement approach, budget terms and the final boundary. |
| [`1478-before-after-bounds.txt`](1478-before-after-bounds.txt) | #610 | Old and new caps, held buffers, command counts, transfer and unchanged labels. |
| [`1479-byte-compare-measurements.txt`](1479-byte-compare-measurements.txt) | #610 | Equal and differing comparison timings from 1 to 16 MiB per side. |
| [`1480-queue-notice-measurements.txt`](1480-queue-notice-measurements.txt) | #610 | Queue and notice cost at 32, 128, 256 and 2,000 rows. |
| [`1481-measured-budget-decision.txt`](1481-measured-budget-decision.txt) | #610 | Budget applied, measured headroom and why the caps stop where they do. |
| [`1482-large-fixture-test.txt`](1482-large-fixture-test.txt) | #610 | 40-pair, 1 MiB+64 KiB fixture beyond the former caps and its assertions. |
| [`1483-final-caps-and-labels.txt`](1483-final-caps-and-labels.txt) | #610 | Pinned constants, pair and byte boundaries, and unchanged label text. |
| [`1484-protocol-and-residual-limits.txt`](1484-protocol-and-residual-limits.txt) | #610 | Printed-text protocol limit, failure states and worst-case transfer residual. |
| [`1485-focused-tests.txt`](1485-focused-tests.txt) | #610 | Nineteen focused tests, ignored measurement harness and coverage. |
| [`1486-summary-and-checks.txt`](1486-summary-and-checks.txt) | #610 | Full suite, check, prose and diff results, plus the numbering boundary. |
## Non-PNG thumbnails decoded in-process (issue #611, 2026-12-11)

JPEG/JPG, GIF, BMP and WebP thumbnails are now decoded inside the GUI. The
local read, header parse and source caps are unchanged; the decoded picture is
shrunk to the largest grid cell, encoded as PNG and validated before it reaches
the texture cache. No external conversion program is started for a supported
format, and unsupported or broken files keep their explicit reason icons. This
lane owns 1487-1496 and did not capture a new live frame.

| Artifact | Task | Observation |
|---|---|---|
| [`1487-in-process-decoder-design.txt`](1487-in-process-decoder-design.txt) | #611 | Guard order, bounded inner task, PNG output shape and unchanged cache rules. |
| [`1488-dependency-and-licence.txt`](1488-dependency-and-licence.txt) | #611 | Existing image crate, selected formats, permissive transitive licences and offline audit. |
| [`1489-format-jpeg.txt`](1489-format-jpeg.txt) | #611 | JPEG fixture decoded to a 160x80 PNG; broken header and header-only refusals. |
| [`1490-format-gif.txt`](1490-format-gif.txt) | #611 | GIF fixture decoded to 160x80; side and pixel guards precede pixel work. |
| [`1491-format-bmp.txt`](1491-format-bmp.txt) | #611 | BMP fixture decoded to 160x80; header-only and output-cap refusals. |
| [`1492-format-webp.txt`](1492-format-webp.txt) | #611 | Lossless WebP fixture decoded to 160x80; lossy branch not separately claimed. |
| [`1493-caps-and-refusals.txt`](1493-caps-and-refusals.txt) | #611 | Byte, side, pixel, output and time bounds plus the unsupported-format fallback. |
| [`1494-broken-inputs.txt`](1494-broken-inputs.txt) | #611 | Text payloads and pixel-less headers for all five formats refuse explicitly. |
| [`1495-tests-and-checks.txt`](1495-tests-and-checks.txt) | #611 | Focused 18, full GUI 474, compile, prose, patch, licence and index checks. |
| [`1496-summary.txt`](1496-summary.txt) | #611 | Delivered items, retained boundaries, residual and numbering scope. |

Residual: no new live frame was captured for this change, the WebP fixture is
lossless, and a decode that misses the ten-second wait cannot be interrupted
although its allocation is bounded. Numbers 1467-1486 are reserved for lanes
that merge first and were not renumbered here.
## NOT SUPPORTED boundaries from the stress run (2026-12-12)

Three by-design boundaries are pinned without product changes: the exact
storage-modifier refusals, the `binary+C` type-map display-marker exception and
the large text-print/`noallwrite` limits. This lane owns 1533-1548.

| Artifact | Task | Observation |
|---|---|---|
| [`1533-storage-refusal-matrix.txt`](1533-storage-refusal-matrix.txt) | #629 | Exact reasons for `+D`, literal `+C`, `+X`, `+E`, `text+S4` and `bogus`. |
| [`1534-typemap-row-refusals.txt`](1534-typemap-row-refusals.txt) | #629 | Line-numbered type-map save refusals. |
| [`1535-accepted-boundaries.txt`](1535-accepted-boundaries.txt) | #629 | Accepted `+F`, `+S`, `+S3` and `+l` forms stay valid. |
| [`1536-focused-matrix-test.txt`](1536-focused-matrix-test.txt) | #629 | Exact-equality matrix test and result. |
| [`1537-gui-editor-text.txt`](1537-gui-editor-text.txt) | #629 | Type-map editor explanation reconciled. |
| [`1538-summary.txt`](1538-summary.txt) | #629 | Delivered items, checks and residual. |
| [`1539-binary-plus-c-row.txt`](1539-binary-plus-c-row.txt) | #630 | Row saved, echoed verbatim and applied as `binary`. |
| [`1540-no-compression.txt`](1540-no-compression.txt) | #630 | Marker has no physical effect; body stays a whole blob. |
| [`1541-literal-plus-c-refusal.txt`](1541-literal-plus-c-refusal.txt) | #630 | Literal `-t binary+C` still refused with exact text. |
| [`1542-summary.txt`](1542-summary.txt) | #630 | Exception pinned, no product change. |
| [`1543-large-text-print-refusal.txt`](1543-large-text-print-refusal.txt) | #631 | Exact 1.6 GB text-print refusal. |
| [`1544-headerless-transfer.txt`](1544-headerless-transfer.txt) | #631 | Headerless file-output frame shape and sync alternative. |
| [`1545-noallwrite-readonly.txt`](1545-noallwrite-readonly.txt) | #631 | Live 444 / `Permission denied` / 644 after checkout sequence. |
| [`1546-focused-tests.txt`](1546-focused-tests.txt) | #631 | Three server and one client focused tests. |
| [`1547-docs-boundary.txt`](1547-docs-boundary.txt) | #631 | Roadmap records both limits and alternatives. |
| [`1548-summary.txt`](1548-summary.txt) | #631 | Delivered items, checks, residual and numbering. |

## Server-core stress findings (2026-12-12)

Three live server fixes from the large-data run: an edit of a path with no
depot revision or workspace file is refused before an open is recorded; a
submitted head keeps its retention token and older revision rows are pruned;
and a depot-scoped `....ext` typemap row takes effect. This lane owns 1497-1514
and did not renumber any earlier record.

| Artifact | Task | Observation |
|---|---|---|
| [`1497-nonexistent-edit-refusal.txt`](1497-nonexistent-edit-refusal.txt) | #622 | Live edit refusal, exact reason, exit status and no state change. |
| [`1498-open-target-rule.txt`](1498-open-target-rule.txt) | #622 | Target validation rule and the four preserved open sources. |
| [`1499-server-focused-tests.txt`](1499-server-focused-tests.txt) | #622 | Missing-target refusal and preserved adds, moves and synced paths. |
| [`1500-client-visible-refusal.txt`](1500-client-visible-refusal.txt) | #622 | The reason reaches the client with no success line. |
| [`1501-parity-and-boundary.txt`](1501-parity-and-boundary.txt) | #622 | Parity paths keep their opens; remote workspaces stay opaque. |
| [`1502-summary.txt`](1502-summary.txt) | #622 | Delivered items, checks and residual. |
| [`1503-retention-token-on-head.txt`](1503-retention-token-on-head.txt) | #623 | `fstat` reports the exact `+S1` token after three submits. |
| [`1504-pruning-window.txt`](1504-pruning-window.txt) | #623 | Older history rows are gone while `headRev` stays 3. |
| [`1505-server-retention-tests.txt`](1505-server-retention-tests.txt) | #623 | Five focused tests for token, windows, restart and protection. |
| [`1506-restart-and-store.txt`](1506-restart-and-store.txt) | #623 | Token and window survive a save/reload; store history is hydrated. |
| [`1507-blob-and-backup-safety.txt`](1507-blob-and-backup-safety.txt) | #623 | Manifest blobs, head rows, resolves, opens and shelves are protected. |
| [`1508-summary.txt`](1508-summary.txt) | #623 | Delivered items, checks and residual. |
| [`1509-scoped-typemap-rule.txt`](1509-scoped-typemap-rule.txt) | #624 | Supported scoped and bare `....ext` spellings. |
| [`1510-first-match-precedence.txt`](1510-first-match-precedence.txt) | #624 | Exact, scoped and bare rows resolve in first-match order. |
| [`1511-cross-depot-and-case.txt`](1511-cross-depot-and-case.txt) | #624 | Cross-depot refusal and case-mode boundary. |
| [`1512-live-add-open.txt`](1512-live-add-open.txt) | #624 | Live add/open shows the applied types and `*exclusive*`. |
| [`1513-editor-and-docs.txt`](1513-editor-and-docs.txt) | #624 | Editor, preview and roadmap spelling updated. |
| [`1514-summary.txt`](1514-summary.txt) | #624 | Delivered items, checks, residual and numbering. |

## GUI stress-run fixes (issues #625, #626, #627, 2026-12-12)

Three short-lived GUI findings were fixed: bare Find File patterns now carry a
depot anchor, the startup tab hook selects the visible view after settings
restore, and an empty resolve reply is presented as information rather than a
command failure. Each change has focused tests; the live checks used one
disposable loopback server per frame with a readiness-gated capture. This lane
owns 1515-1532; 1497-1514 and 1533-1548 are recorded above, and no earlier
record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1515-find-bare-pattern-before-note.txt`](1515-find-bare-pattern-before-note.txt) | #625 | The observed bare-pattern refusal and the depot-qualified success. |
| [`1516-find-qualification-tests.txt`](1516-find-qualification-tests.txt) | #625 | Focused query-builder cases, full GUI suite and compile check. |
| [`1517-gui-find-bare-qualified.png`](1517-gui-find-bare-qualified.png) | #625 | `fewbig` qualified as `//depot/*fewbig`, note visible, three typed rows. |
| [`1518-gui-find-wildcard.png`](1518-gui-find-wildcard.png) | #625 | `*.txt` qualified as `//depot/*.txt` with four live rows. |
| [`1519-gui-find-no-match.png`](1519-gui-find-no-match.png) | #625 | No-match state, cap count and visible qualification note. |
| [`1520-gui-find-explicit-equivalent.png`](1520-gui-find-explicit-equivalent.png) | #625 | Explicit `//depot/*fewbig` returns the same three rows as the bare name. |
| [`1521-initial-tab-tests.txt`](1521-initial-tab-tests.txt) | #626 | Hook precedence, default behavior, initial-load path and ready predicate. |
| [`1522-pending-initial-tab.png`](1522-pending-initial-tab.png) | #626 | Pending tab selected with its one live change and file. |
| [`1523-workspaces-initial-tab.png`](1523-workspaces-initial-tab.png) | #626 | Workspaces tab selected with the live workspace row. |
| [`1524-initial-tab-capture-order.txt`](1524-initial-tab-capture-order.txt) | #626 | Save-key conflict, launch commands and marker ordering. |
| [`1525-submitted-initial-tab.png`](1525-submitted-initial-tab.png) | #626 | Submitted tab selected with both seeded changes. |
| [`1526-initial-tab-summary.txt`](1526-initial-tab-summary.txt) | #626 | Delivered behavior, unchanged paths and the Files-view residual. |
| [`1527-resolve-no-conflict-classification.txt`](1527-resolve-no-conflict-classification.txt) | #627 | Classification rule, dialog state and mixed-selection handling. |
| [`1528-gui-resolve-nothing.png`](1528-gui-resolve-nothing.png) | #627 | No-conflict resolve dialog with the calm empty-result note. |
| [`1529-resolve-live-log.txt`](1529-resolve-live-log.txt) | #627 | Live preview command and the raw no-file-to-resolve line. |
| [`1530-resolve-error-preservation-tests.txt`](1530-resolve-error-preservation-tests.txt) | #627 | Genuine error, mixed selection and empty preview cases. |
| [`1531-resolve-candidate-list-tests.txt`](1531-resolve-candidate-list-tests.txt) | #627 | Candidate wording and preserved candidate rows. |
| [`1532-resolve-summary.txt`](1532-resolve-summary.txt) | #627 | Delivered behavior, checks and the command-exit residual. |

Residual: the Find File expansion uses a depot-root wildcard, so a bare word
matches names anywhere under that root rather than only exact basenames; the
client-side scope filter still narrows subtree scopes. The resolve command keeps
its own exit status for an empty reply, so the raw Log severity is unchanged.

## GUI-side NOT SUPPORTED boundaries (issues #632, #633, 2026-12-12)

The unsupported `shelved` command spelling stays unknown; `changes -s shelved`
is named in help and pinned in a client test. The GUI type-map editor's
by-design refusal texts and its scoped `....ext` hint are pinned in focused GUI
tests. This lane owns 1549-1560; the earlier ranges are recorded above. The
multiple-selection lane owns 1561-1572 below, and later lanes own 1573 and
above. No earlier record was renumbered.

| Artifact | Task | Observation |
|---|---|---|
| [`1549-command-vocabulary-decision.txt`](1549-command-vocabulary-decision.txt) | #632 | Why no `shelved` alias was added and what was documented instead. |
| [`1550-live-unknown-command.txt`](1550-live-unknown-command.txt) | #632 | Exact live refusal and the shelved change listed by the supported spelling. |
| [`1551-supported-spelling-help.txt`](1551-supported-spelling-help.txt) | #632 | The original help sentence naming `changes -s shelved`. |
| [`1552-focused-client-test.txt`](1552-focused-client-test.txt) | #632 | Test assertions for both spellings and the focused/full client results. |
| [`1553-vocabulary-checks.txt`](1553-vocabulary-checks.txt) | #632 | Client suite, compile, prose and patch checks. |
| [`1554-summary.txt`](1554-summary.txt) | #632 | Delivered boundary and the residual unchanged spelling. |
| [`1555-gui-refusal-texts.txt`](1555-gui-refusal-texts.txt) | #633 | Exact pinned editor and picker strings for all observed tokens. |
| [`1556-scoped-pattern-hint.txt`](1556-scoped-pattern-hint.txt) | #633 | Scoped spelling hint, nested match, cross-depot non-match and example. |
| [`1557-focused-gui-tests.txt`](1557-focused-gui-tests.txt) | #633 | Four new focused validation tests and their results. |
| [`1558-boundary-classification.txt`](1558-boundary-classification.txt) | #633 | By-design boundaries kept separate from #627 and #629. |
| [`1559-guarded-checks.txt`](1559-guarded-checks.txt) | #633 | Full GUI suite, compile, prose, patch and index checks. |
| [`1560-summary.txt`](1560-summary.txt) | #632/#633 | Delivered items and residual for both boundaries. |

## Multiple selection across GUI actions (2026-12-12)

The navigation trees keep an authoritative selected-node list beside the lead
item used for focus. A shared target model feeds table and tree selections into
the same command paths. History shows one separated, server-backed block per
selected file (or per loaded file under a selected folder), and Get Latest and
the other file commands consume the whole list. Actions that truly need one
target show a visible reason instead of quietly using the lead item. This lane
owns 1561-1572; earlier ranges are unchanged and later lanes own 1573 onward.

| Artifact | Task | Observation |
|---|---|---|
| [`1561-selection-model-design.txt`](1561-selection-model-design.txt) | GUI selection | Lead item plus full tree list; one target shape for trees and tables. |
| [`1562-tree-click-modifiers.txt`](1562-tree-click-modifiers.txt) | GUI selection | Replace, toggle, Shift range and additive Ctrl+Shift range in both trees. |
| [`1563-tree-selection-actions.txt`](1563-tree-selection-actions.txt) | GUI actions | Depot and workspace tree selections drive the same batched actions. |
| [`1564-folder-expansion.txt`](1564-folder-expansion.txt) | GUI actions | Folder expands from loaded rows, with a recursive spec when none are loaded. |
| [`1565-history-blocks-design.txt`](1565-history-blocks-design.txt) | History | Bounded per-file blocks with the existing cache keys and sequential fetch. |
| [`1566-history-multi-file-blocks.txt`](1566-history-multi-file-blocks.txt) | History | Multi-file and folder selections produce the expected section lists. |
| [`1567-history-block-rows.txt`](1567-history-block-rows.txt) | History | Separator and heading rows bound each file's revision rows. |
| [`1568-history-single-target-reasons.txt`](1568-history-single-target-reasons.txt) | History | Revision tools explain a multi-block selection. |
| [`1569-get-latest-multi.txt`](1569-get-latest-multi.txt) | Get Latest | One batch for several files, one spec per loaded child of a folder. |
| [`1570-batched-file-actions.txt`](1570-batched-file-actions.txt) | GUI actions | Check Out, Revert, copy and custom-tool context carry the full list. |
| [`1571-single-target-refusals.txt`](1571-single-target-refusals.txt) | GUI actions | One-target actions show a reason for a multi-selection. |
| [`1572-checks-summary.txt`](1572-checks-summary.txt) | Checks | GUI suite 507 passed, check clean, screenshot smoke 44 passed, prose and patch checks clean. |

## Workspace paths in fstat (issue #644, 2026-12-13)

`fcc fstat` now accepts a depot path in a stream depot that the client view
maps (for example `//proj/dev/src/hello.txt`), and a workspace path (relative
to the current directory, or absolute under the client root) returns the same
bytes as the depot form of the same file. The refusal stays for a path outside
the client root and for a depot the view does not map. Two supporting changes
are in the same lane: `.` and `..` components are resolved in the shared
workspace mapper, and fstat no longer matches a depot path by file name alone,
so a missing path cannot answer with another file of the same name. This lane
owns 1583-1592. Records 1573-1582 belong to another lane; until both lanes are
merged the in-tree index check reports the gap at 1573-1582.

| Artifact | Task | Observation |
|---|---|---|
| [`1583-before-refusal.txt`](1583-before-refusal.txt) | #644 | Before the fix: `fstat //proj/dev/src/hello.txt` refused with the client-or-depot sentence; workspace forms of the same file answered. |
| [`1584-root-cause.txt`](1584-root-cause.txt) | #644 | The refusal comes from the fstat gate in the server (valid_depot_pattern and the client-side-only mapper); the client forwards unchanged; files and where differ. |
| [`1585-reference-comparison.txt`](1585-reference-comparison.txt) | #644 | Black-box reference client and server results for depot, workspace, dot-dot, other-depot and outside-root forms. |
| [`1586-workspace-resolution.txt`](1586-workspace-resolution.txt) | #644 | How a workspace operand reaches the depot path through the shared mapper, and its shared effect on other commands. |
| [`1587-missing-file-basename.txt`](1587-missing-file-basename.txt) | #644 | The removed basename fallback: a missing depot path no longer returns a same-named file. |
| [`1588-focused-tests.txt`](1588-focused-tests.txt) | #644 | Four new server tests; forcecraft binary 489 passed; client 215 passed. |
| [`1589-live-after-transcript.txt`](1589-live-after-transcript.txt) | #644 | Live check on loopback 19802: twelve workspace/depot byte comparisons identical; refusals kept; where and files unchanged. |
| [`1590-parity-suites.txt`](1590-parity-suites.txt) | #644 | parity 42/42, parity-authz 70/70, parity-server 81/81; parity-client 68/69 with one sync-mode case that also fails on the base commit. |
| [`1591-checks.txt`](1591-checks.txt) | #644 | Compile, test, prose, whitespace and index checks for this lane. |
| [`1592-summary.txt`](1592-summary.txt) | #644 | Delivered behaviour, decisions, refusals kept and the residual list. |
| [`1593-review-dot-guard.txt`](1593-review-dot-guard.txt) | #644 | Orchestrator review fix: refuse dot components in depot operands, plus the rerun parity results. |

Residual: a folder with no loaded children is shown as one folder-history block
rather than invented file sections. Revision-row tools remain single-file by
design and refuse a multi-block selection explicitly. Live frames for the new
History blocks and Get Latest batches are owned by the acceptance run after
this change; the records above are focused and build-level evidence.

## Ctrl+Shift+G dispatches Get Latest (2026-12-13)

Ctrl+Shift+G is an editable registry command, so it dispatches the same Get
Latest path as the menu item and shows the same status text in each disabled
case. The label in the Actions and context menus and the toolbar tooltip come
from the stored chord. The chord yields only to a focused text edit; a focused
table or tree does not block it. This lane owns 1573-1582; earlier ranges are
unchanged.

| Artifact | Task | Observation |
|---|---|---|
| [`1573-chord-routing-design.txt`](1573-chord-routing-design.txt) | Shortcut registry | Editable GetLatest command; dispatch moved into one method; reserved entry removed. |
| [`1574-chord-focus-gate.txt`](1574-chord-focus-gate.txt) | Focus | Only a focused text edit blocks the chord; tree, table and folder cases tested. |
| [`1575-chord-disabled-reasons.txt`](1575-chord-disabled-reasons.txt) | Disabled cases | No selection, outside the workspace root and no root show the menu's status text. |
| [`1576-chord-collision-test.txt`](1576-chord-collision-test.txt) | Collisions | Default chords are unique and unreserved; a rebind to the chord is refused. |
| [`1577-menu-label-registry.txt`](1577-menu-label-registry.txt) | Menu label | The Actions menu item shows the stored chord, so a rebind changes the label. |
| [`1578-gui-suite-count.txt`](1578-gui-suite-count.txt) | Tests | GUI suite 517 passed, 0 failed; test-fixture fixes recorded. |
| [`1579-live-environment.txt`](1579-live-environment.txt) | Live check | Disposable loopback server, small seed, stale workspace, input path and the compositor note. |
| [`1580-live-have-before-after.txt`](1580-live-have-before-after.txt) | Live check | Stale hello.txt: have #1 before and #2 after, bytes changed. |
| [`1581-live-dispatch-observations.txt`](1581-live-dispatch-observations.txt) | Live check | The job's refresh line is shown; no command echo for the file path. |
| [`1582-checks-summary.txt`](1582-checks-summary.txt) | Checks | Check, test, prose, evidence-index and cleanup results. |

Residual: the live run covered one stale file selected in the depot tree. The
table path, multi-file and folder selections are covered by focused tests only.
The file branch of Get Latest writes no command-echo line to the Log panel.
Other editable commands (Find File, Revision Graph, Time-lapse, and the rest)
still show their literal chords in menus; only Get Latest reads the registry.

## Empty shelve replies promptly (issue #652, 2026-12-13)

`shelve -c N` on a pending changelist with no opened files opened a shelve
transfer with zero files and sent no release, so the client waited for its
120 s read timeout. The reply now matches the reference reply for the same
case (start line, then the short refusal, then a release). Records 1601-1602
belong to #648 and are not on this base.

| Artifact | Task | Observation |
|---|---|---|
| [`1603-652-shelve-empty.txt`](1603-652-shelve-empty.txt) | #652 | Before 122.04 s; after 0.019 s; reference reply shown for comparison. |
| [`1604-652-checks.txt`](1604-652-checks.txt) | #652 | Server tests, parity 42/42, 70/70 and 81/81, workspace check and prose checks. |

## Resource analysis of long-running deployments (issue #638, 2026-12-13)

A 93-minute sustained server run (three clients, mixed writes, idle and churn
phases), a 30-minute desktop GUI idle-refresh soak, and the per-command latency
attribution behind the findings in
[`docs/resource-analysis-2026-12.md`](../../../resource-analysis-2026-12.md).
Fixes for two findings are in their own PRs (#649 records 1599-1600; #648
records 1601-1602). Records 1594-1598 belong to this analysis.

| Artifact | Task | Observation |
|---|---|---|
| [`1594-638-server-soak.txt`](1594-638-server-soak.txt) | #638 | RSS 18.8 to 487 MB and tracks stored state; idle flat; churn leaves no residue; threads and descriptors flat; latency rises with history. |
| [`1595-638-latency-attribution.txt`](1595-638-latency-attribution.txt) | #638 | Fresh root vs 93-minute root: changes and sync rise; fstat, print and opened stay at the 20 ms floor. |
| [`1596-638-gui-soak.txt`](1596-638-gui-soak.txt) | #638 | GUI idle refresh: RSS 265 to 282 MB then flat from minute 18; 6 threads; 41 descriptors. |
| [`1597-638-issues-filed.txt`](1597-638-issues-filed.txt) | #638 | Issues #648 to #654, one per finding, with PR mapping. |
| [`1598-638-checks.txt`](1598-638-checks.txt) | #638 | Script syntax, prose, evidence index and whitespace checks for this PR. |

## Changes listing without a full copy (issue #649, 2026-12-13)

`changes` copied every stored change record on each command and applied the
`-m` limit last. The listing now filters and sorts references under the same
read guard and clones only the rows it returns. Output, visibility checks and
ordering are unchanged. Records 1594-1598 belong to the analysis lane (#638);
records 1599-1600 belong to this lane.

| Artifact | Task | Observation |
|---|---|---|
| [`1599-649-changes-probe.txt`](1599-649-changes-probe.txt) | #649 | On the 93-minute soak root, `changes -m 1` p50 fell from 40.7 ms to 20.0 ms and `-m 50` from 42.7 ms to 20.1 ms; seven variants give identical output. |
| [`1600-649-checks.txt`](1600-649-checks.txt) | #649 | Server tests, workspace check, parity 42/42, parity-authz 70/70 and parity-server 81/81 with the reference server. |

## File-history cache bound (issue #648, 2026-12-13)

The history viewer cached one entry per distinct file, folder and limit it had
loaded and never evicted any. Entries are now capped at 64; the selection and
the entry just stored are never dropped. Records 1594-1600 belong to the
analysis and changes lanes (#638, #649).

| Artifact | Task | Observation |
|---|---|---|
| [`1601-648-history-cache.txt`](1601-648-history-cache.txt) | #648 | Unit-level harness: 301 entries before, 64 after, selected entry kept; GUI idle-refresh soak flat. |
| [`1602-648-checks.txt`](1602-648-checks.txt) | #648 | GUI suite 518 passed; parity 42/42 and 70/70; workspace check and prose checks. |

## No-op sync cost (issue #654, 2026-12-13)

A no-argument `sync` copied and processed every matched file record even when
the client was already at head, so the cost grew with the number of files. The
copy is now skipped for depots that are already current for the client, and the
have maps are built only for processed depots. The permission check and output
order are unchanged. Records 1603-1604 belong to #652.

| Artifact | Task | Observation |
|---|---|---|
| [`1605-654-sync-attribution.txt`](1605-654-sync-attribution.txt) | #654 | Phase split on the 19,850-file root: copy 32-34 ms, per-file loop 16 ms, sort 4 ms. |
| [`1606-654-sync-before-after.txt`](1606-654-sync-before-after.txt) | #654 | No-op sync p50 79 to 39 ms; preview 75 to 39 ms; seed pattern unchanged; preview output identical. |
| [`1607-654-checks.txt`](1607-654-checks.txt) | #654 | Server tests, parity 42/42, 70/70 and 81/81, workspace check and prose checks. |
| [`1608-654-review-test.txt`](1608-654-review-test.txt) | #654 | Orchestrator review fix: one focused test for the at-head skip rule (pinned, stale, lazy and label cases). |

## Blob store growth (issue #651, 2026-12-13)

Investigation only. No unreferenced blobs were found (`admin gcblobs` removed 0 of
69,153 blobs). The growth is full-copy revision storage of repeatedly edited files,
and reducing it needs a storage-format change or breaks revision history, so no
retention change is made here. Records 1609-1610 are the investigation and decision.

| Artifact | Task | Observation |
|---|---|---|
| [`1609-651-blob-investigation.txt`](1609-651-blob-investigation.txt) | #651 | 0 unreferenced blobs; growth is full copies per revision (about 574 MB estimated vs 592 MB measured). |
| [`1610-651-decision.txt`](1610-651-decision.txt) | #651 | Not implemented: retention breaks history; the reduction is a storage-format change. |

## Proxy cache default budget (issue #653, 2026-12-13)

Default change: the proxy content cache had no byte budget unless one was set,
so the disk use grew with every distinct digest. The default budget is now
10 GiB, with the existing eviction path. `proxy.maxcachesize=unlimited` (or
`P4PCACHEMAX=unlimited`) restores the old unbounded behaviour; an explicit size
or `0` keeps its meaning. Records 1603-1609 belong to #652, #654 and the #651
investigation and are not on this base.

| Artifact | Task | Observation |
|---|---|---|
| [`1611-653-proxy-budget-default.txt`](1611-653-proxy-budget-default.txt) | #653 | Default, override and unit test; behaviour change stated. |
| [`1612-653-proxy-budget-measure.txt`](1612-653-proxy-budget-measure.txt) | #653 | 192 MiB workload: default and unlimited 192 MiB, explicit 64 MiB budget bounded at 64 MiB; syncs succeed. |
| [`1613-653-checks.txt`](1613-653-checks.txt) | #653 | Server tests, parity 42/42, 70/70 and 81/81, workspace check and prose checks. |

## Idle release of server memory (issue #650, 2026-12-13)

After the server has had no connection for 60 s, it purges the metadata and
content caches, drops pooled read connections and calls `malloc_trim` once per
idle period. These caches are optimizations, refilled from the store on the next
request; no stored state changes. Records 1603-1612 belong to #652, #654 and #653
and are not on this base.

| Artifact | Task | Observation |
|---|---|---|
| [`1614-650-rss-separation.txt`](1614-650-rss-separation.txt) | #650 | Loaded store 80.6 MB at startup; the remaining idle residency is caches and allocator high-water. |
| [`1615-650-idle-release.txt`](1615-650-idle-release.txt) | #650 | Idle RSS 109.7 MB flat before; 73.8 MB after the release; load latency and throughput unchanged. |
| [`1616-650-checks.txt`](1616-650-checks.txt) | #650 | Server tests, parity 42/42, 70/70 and 81/81, workspace check and prose checks. |

## Reclaim of blobs published before a failed submit (issue #651, 2026-12-13)

The 93-minute soak root held no unreferenced bodies, but a separate probe found
one failure path that does. A quota re-check runs after the spooled body has
been published and before the revision is installed; a rejection at that point
left an unreferenced body. The existing `admin gcblobs` check already removed it
after the one-hour grace, but only when an operator ran the command. The same
check now runs hourly in a background sweep, with the grace, protected set and
digest verification unchanged. The default history retention is unchanged; a
`+S` type and its history behave as before. Records 1594-1616 belong to the
analysis and the other follow-up lanes.

| Artifact | Task | Observation |
|---|---|---|
| [`1617-651-failure-paths.txt`](1617-651-failure-paths.txt) | #651 | Pre-publish quota rejection and an aborted upload leave no body; a post-publish quota rejection leaves one 2 MiB orphan that the manual GC reclaims only after the grace. |
| [`1618-651-reclaim-design.txt`](1618-651-reclaim-design.txt) | #651 | Automatic hourly sweep, state lock released before the walk, grace and protected set unchanged, opt-out setting, focused tests. |
| [`1619-651-measurement.txt`](1619-651-measurement.txt) | #651 | Same failure sequence: 9 files / 2,129,920 bytes with 1 orphan before; 8 / 32,768 after the sweep. |
| [`1620-651-checks.txt`](1620-651-checks.txt) | #651 | Server suites, workspace check, parity and prose checks for this PR. |


## Chunk-level deduplication of revision bodies (issue #651, 2026-12-13)

New bodies of 1 MiB or more are stored as content-defined chunks plus a `c1.`
manifest in the existing content-addressed store. An edit stores only the
chunks it changed; old whole-body blobs stay readable. The default changes the
on-disk layout for new writes and `FORCECRAFT_CHUNK_STORE=0` opts out. GC
expands every live manifest to its chunk digests, and backup manifests list
chunks as well as bodies. Measured on reused ~1.74 GiB text and ~2.09 GiB
binary bodies: the base added a full body per edit (100%); the branch added
0.04-0.24% per overwrite and 0.84-1.14% per insertion.

| Artifact | Task | Observation |
|---|---|---|
| [`1621-651-chunk-design.txt`](1621-651-chunk-design.txt) | #651 | Chunk rule, `c1.` manifest format, read/write paths, GC protection, backup listing, default and opt-out. |
| [`1622-651-chunk-unit-tests.txt`](1622-651-chunk-unit-tests.txt) | #651 | 12 focused tests for stability, sharing, edit growth, reassembly, GC, legacy bodies, a missing chunk and state roundtrip; full bin suite 506 passed. |
| [`1623-651-base-measurement.txt`](1623-651-base-measurement.txt) | #651 | Base: every edit adds one whole body and one file (100%), at fe50235. |
| [`1624-651-branch-measurement.txt`](1624-651-branch-measurement.txt) | #651 | Branch: one changed chunk per overwrite and about five per insertion; total store 87.5 MB in 36 files for the 12-revision workload. |
| [`1625-651-identity-restart-gc-backup.txt`](1625-651-identity-restart-gc-backup.txt) | #651 | Sync/print SHA-256 identity, restart, live GC keeping all 36 objects, checkpoint, backup, verify-backup and a served restore. |
| [`1626-651-checks.txt`](1626-651-checks.txt) | #651 | Server, lib and client suites, workspace check, three parity matrices and document checks. |

## Internal drag and drop (issue #672, 2026-12-13)

Table rows and tree nodes now start an internal drag after a 5-point threshold,
paint a payload preview and cancel on Escape without changing the selection.
Drops move an open file or a whole pending changelist with `reopen -c`, compare
one file pair with the existing `user-diff2` viewer, open the existing folder
comparison for multi-file drops, integrate folder contents with
`user-integrate`, and add-then-move folder contents into a changelist. Submitted
changelists, another user's changelist, locked files and boundary mismatches are
refused in the notification centre and the log. The Preferences page no longer
lists the three unavailable drag rows.

| Artifact | Task | Observation |
|---|---|---|
| [`1627-internal-drag-tests.txt`](1627-internal-drag-tests.txt) | #672 | 11 focused tests: threshold, selection payload, changelist payload, cancel, pair diff, folder comparison and refusal paths. |
| [`1628-drag-preview-frame.png`](1628-drag-preview-frame.png) | #672 | Live Files frame with the payload preview "3 file(s) / Release on a target - Esc cancels". |
| [`1629-drag-pair-diff-frame.png`](1629-drag-pair-diff-frame.png) | #672 | Live diff window opened by the drop handler for `readme.md` vs `hello.txt`, with the server's `user-diff2` body. |
| [`1630-preferences-dragdrop-frame.png`](1630-preferences-dragdrop-frame.png) | #672 | Live Preferences -> Drag and Drop page; the three unavailable rows are gone and the working gestures and refusals are described. |
| [`1631-internal-drag-design.txt`](1631-internal-drag-design.txt) | #672 | Gesture, payload, drop dispatch, bounds and visible-refusal design. |
| [`1632-internal-drag-live-run.txt`](1632-internal-drag-live-run.txt) | #672 | Capture commands, isolated server/display setup and cleanup. |
| [`1633-gui-tests.txt`](1633-gui-tests.txt) | #672 | Full `forcecraft-gui` suite: 529 passed, 1 ignored. |
| [`1634-internal-drag-checks.txt`](1634-internal-drag-checks.txt) | #672 | GUI check, screenshot-helper tests, original-prose and diff checks. |

## Multi-target Open, Show In and Show In Browser (issue #673, 2026-12-13)

The first multi-target group converts Open, Show In and Show In Browser from
single-target refusals to bounded batch actions on the existing selection.
Open launches every selected file, Show In reveals every target and keeps the
tree multi-selection, and Show In Browser deduplicates the selected files'
folders. Each gesture stops at 20 targets and writes the processed, skipped and
bounded counts to the log and the notification centre.

| Artifact | Task | Observation |
|---|---|---|
| [`1635-multi-open-tests.txt`](1635-multi-open-tests.txt) | #673 | Five focused tests: bound notice, selection expansion, folder exclusion, browser deduplication and the Open batch no longer taking the single-target refusal. |
| [`1636-multi-showin-frame.png`](1636-multi-showin-frame.png) | #673 | Live frame: two files selected in the tree, log line "Showed 2 of 2 selected item(s)", one unread notification badge. |
| [`1637-multi-open-design.txt`](1637-multi-open-design.txt) | #673 | Selection source, per-action behaviour, bound, visible notice and the single-target views left unchanged. |
| [`1638-multi-open-live-run.txt`](1638-multi-open-live-run.txt) | #673 | Capture command, isolated server/display setup, what the frame shows and cleanup. |
| [`1639-multi-open-checks.txt`](1639-multi-open-checks.txt) | #673 | Full GUI suite, check, screenshot-helper tests, original-prose and diff checks. |

## Executable-bit parity for an automatic add (issue #669, 2026-12-13)

The client behaviour matrix failed only on the mode of a file added without an
explicit type. The add reply folded the local 755 mode into the revision type,
so the stored type was text+x and the sync path wrote 555. The automatic add
now records only the text/binary shape; an explicit `-t` or a typemap row still
selects +x and still syncs executable.

| Artifact | Task | Observation |
|---|---|---|
| [`1640-669-attribution.txt`](1640-669-attribution.txt) | #669 | The add reply carries the local execute bit, the depot record stores text+x, and sync applies the stored type; both clients transfer identical bytes. |
| [`1641-669-fix-design.txt`](1641-669-fix-design.txt) | #669 | Automatic add keeps only the shape; explicit and typemap types are untouched; focused client and server tests. |
| [`1642-669-measurement.txt`](1642-669-measurement.txt) | #669 | Client parity 68/69 before, 69/69 after; plain add 444 and the explicit +x type still executable. |
| [`1643-669-checks.txt`](1643-669-checks.txt) | #669 | Client and server suites, workspace check, both parity matrices, prose, evidence index and diff check. |

## Resident state, cache and allocator at soak scale (issue #670, 2026-12-13)

A rebuilt root of the 93-minute soak's row scale measured the resident file
map, the cache the idle path can drop, and the allocator that stays. Lazy
revision mode was measured on the same root; it does not change the resident
set because the deferred store load skips the lazy pass and the later full-map
fallback dominates. Records 1644-1647 are the lane's evidence.

| Artifact | Task | Observation |
|---|---|---|
| [`1644-670-root.txt`](1644-670-root.txt) | #670 | Rebuilt equivalent: 20,001 files, 68,001 revisions, 20,002 have rows, 46.6 MB metadata. |
| [`1645-670-resident-table.txt`](1645-670-resident-table.txt) | #670 | Resident 62.9 MB, 13.4 MB released by idle, 29.4 MB retained allocator high-water, 105.7 MB peak. |
| [`1646-670-lazy.txt`](1646-670-lazy.txt) | #670 | Lazy mode is inert on the deferred load; forcing it dropped 12,001 histories with no RSS gain, so it was not kept. |
| [`1647-670-checks.txt`](1647-670-checks.txt) | #670 | Root build, four measured server lifetimes, workspace check, lazy suites, prose and diff check. |

## Measurement confidence pass (issue #671, 2026-12-13)

Four confidence gaps were measured on the release build: proxy and broker
under thousands of distinct digests, a 1,000-session connection storm, the
10M-file metadata path, and audit rotation past 256 MiB under load. One defect
was filed separately: the rotated audit segment has no chain anchor (#683).

| Artifact | Task | Observation |
|---|---|---|
| [`1648-671-m1-proxy-broker.txt`](1648-671-m1-proxy-broker.txt) | #671 | 3,000 distinct 4 KiB digests through broker -> proxy -> server; 4 MiB budget, eviction, 100% hits on the retained subset, 0 errors. |
| [`1649-671-m2-storm.txt`](1649-671-m2-storm.txt) | #671 | 1,000 simultaneous sessions, p99 4.606 ms, 354.4/s, 0 errors, 51 MiB and 1,006 threads. |
| [`1650-671-m3-10m.txt`](1650-671-m3-10m.txt) | #671 | 10,000,001 files/revisions: listing 35.4 s, `files -m 1000` 9 ms, add/submit 30/27 ms, restart 5.55 s, 9-12 MiB. |
| [`1651-671-m4-audit-rotation.txt`](1651-671-m4-audit-rotation.txt) | #671 | 64,000 audited writes, rotation at 256.0 MiB, 64,007/64,007 lines, both segments chain-verified; anchor gap #683. |
| [`1652-671-summary.txt`](1652-671-summary.txt) | #671 | One table of the four measured results and the filed defect. |
| [`1653-671-checks.txt`](1653-671-checks.txt) | #671 | Harness outcomes, evidence index, prose and diff checks. |

## Rotated audit segment anchor (issue #683, 2026-12-13)

Rotation moves the chain anchor with the file (`<log>.1.head` beside
`<log>.1`, shifted with later backups) and drops the anchor of a backup the cap
removes. The new active file starts a fresh anchor, so each segment is checked
against its own; a shortened rotated tail is rejected rather than only
structurally checked. Record 1654 holds the focused tests and checks.

| Artifact | Task | Observation |
|---|---|---|
| [`1654-683-rotation-anchor.txt`](1654-683-rotation-anchor.txt) | #683 | Rotation moves the segment anchor to the backup name, rotated segments verify, a shortened rotated tail is rejected, and the chain continues in the new segment after a restart. |

## Lazy flag is inert in store mode (issue #685, 2026-12-13)

The lazy-revision pass is explicitly inert on the store-backed load: startup
prints one notice when both flags are set, `apply_lazy_revisions` returns zero
there, and the eager path still drops clean single-revision histories. Record
1655 holds the live startup lines, the test and the checks.

| Artifact | Task | Observation |
|---|---|---|
| [`1655-685-lazy-store-inert.txt`](1655-685-lazy-store-inert.txt) | #685 | Both flags print the inert notice, the lazy-only startup does not, the store load keeps full histories, and the flag test passes. |

## Chunked submit latency (issue #667, 2026-12-13)

Large submits keep the content-defined boundary scan on one pass, hash and
publish chunks on at most four bounded workers, and move the already-streamed
spool into the archive mirror instead of rebuilding the body. Both reused
bodies are back within about 20% of the whole-body submit time, with identical
chunk and manifest ids. Record 1656 holds the before/after tables, the phase
attribution, the identity check and the suite results.

| Artifact | Task | Observation |
|---|---|---|
| [`1656-667-submit-latency.txt`](1656-667-submit-latency.txt) | #667 | text 6.60 s and binary 8.11 s median versus 5.54 s / 6.75 s whole-body; scan halved, archive copy replaced by a spool move, ids byte-identical, parity 42/42, 70/70 and 81/81. |

## Multi-file diff and per-block revision actions (issue #673 M2, 2026-12-13)

A multi-file selection now opens one Diff window with a separated section per
file (bounded at 10). History revision actions resolve the selected row's block:
Get Revision syncs every selected row, Diff Prev opens per-file sections,
Diff 2 stays a same-file pair with an explicit cross-file reason, and Preview
and Annotate follow the selected block. Records 1657-1660 hold the design, the
two live frames and the checks.

| Artifact | Task | Observation |
|---|---|---|
| [`1657-673-m2-diff-blocks.txt`](1657-673-m2-diff-blocks.txt) | #673 | Sectioned diff model, per-row revision targets, focused GUI tests and the two live frames. |
| [`1658-673-m2-multi-diff-frame.png`](1658-673-m2-multi-diff-frame.png) | #673 | "2 files" Diff window with hello.txt (+1/-0) and main.rs (No differences) in separate sections. |
| [`1659-673-m2-history-block-frame.png`](1659-673-m2-history-block-frame.png) | #673 | Second History block selected; Diff Prev opens hello.txt #1 vs #2. |
| [`1660-673-m2-checks.txt`](1660-673-m2-checks.txt) | #673 | GUI suite 537 passed; live run stopped every process; prose and diff checks. |

## Replication A: topology registration and replica status (issue #687, 2026-12-29)

Metadata-only topology registration for commits and standbys: persisted server
identity (name, address, role, epoch, journal cursor), signed standby
registration and cursor refresh, last-seen and lag, stale entries with an
explicit reason, `fcc topology`, and a read-only desktop Topology panel over
the same live registry. No promotion, fencing or lock movement is included.
Records 1661-1670 hold the design, tests, CLI/GUI evidence, live two-server
run, checks, docs and boundary.

| Artifact | Task | Observation |
|---|---|---|
| [`1661-687-topology-design.txt`](1661-687-topology-design.txt) | #687 | Metadata-only identity/registry design, signed `fc-register`, lag/stale rules, read-only command and panel scope. |
| [`1662-687-server-registry-tests.txt`](1662-687-server-registry-tests.txt) | #687 | 237 lib, 517 bin, 17 replication_forward and 5 server_cli tests passed; registration, refresh, stale, restart and forged-frame cases. |
| [`1663-687-cli-output.txt`](1663-687-cli-output.txt) | #687 | `fcc topology` help/output test and live row output with role, epoch, cursor, lag, health and stale reason. |
| [`1664-687-gui-panel.txt`](1664-687-gui-panel.txt) | #687 | Topology panel section, columns, explicit stale/empty/unreachable states; GUI suite 538 passed, 1 ignored. |
| [`1665-687-live-two-server.txt`](1665-687-live-two-server.txt) | #687 | Two loopback servers: standby appears role=standby, cursor 0 lag 1 after a journal commit, then cursor 1 lag 0 after following. |
| [`1666-687-live-stale-and-restart.txt`](1666-687-live-stale-and-restart.txt) | #687 | Stopped standby shows `health=stale` with heartbeat reason; identity/registry rows persist and restart/re-register works. |
| [`1667-687-checks.txt`](1667-687-checks.txt) | #687 | Workspace check, server/client/GUI suites, three parity harnesses, prose, evidence index and diff check all passed. |
| [`1668-687-docs.txt`](1668-687-docs.txt) | #687 | Updates to server replication docs, plans index, GUI parity board, CLI help and this evidence index. |
| [`1669-687-boundary.txt`](1669-687-boundary.txt) | #687 | Metadata-only boundary; existing forwarding, journal, replay and lock behaviour unchanged; #688/#689 remain. |
| [`1670-687-summary.txt`](1670-687-summary.txt) | #687 | Summary of A1-A5 and evidence split. |

## Per-connection character sets (issue #676, 2026-12-29)

Decision 0014 adds UTF-8 (marker 1, byte-identical default) and ISO-8859-1
(marker 2), with server-side conversion of text bodies on read and write,
explicit refusal of unmappable characters, and binary types untouched. Records
1671-1680 are this lane's reserved range; the CLI, session, conversion and live
checks are listed below.

| Artifact | Task | Observation |
|---|---|---|
| [`1671-676-charset-decision.txt`](1671-676-charset-decision.txt) | #676 | Supported names and markers, truthful default, and rejected conversion options. |
| [`1672-676-charset-design.txt`](1672-676-charset-design.txt) | #676 | Server-side conversion points, binary exclusion, resume/size rules and unchanged UTF-8 path. |
| [`1673-676-conversion-tests.txt`](1673-676-conversion-tests.txt) | #676 | Server charset module 7 passed and protocol conversion tests 5 passed. |
| [`1674-676-cli-charset.txt`](1674-676-cli-charset.txt) | #676 | Accepted names, precedence, exact refusal text, help lines and client tests. |
| [`1675-676-client-session-tests.txt`](1675-676-client-session-tests.txt) | #676 | Marker 2 frame test, ISO local type detection, GUI label and suite result. |
| [`1676-676-live-roundtrip.txt`](1676-676-live-roundtrip.txt) | #676 | Live ISO-8859-1 add/submit/print/sync round-trip with stored UTF-8 and matching local bytes. |
| [`1677-676-live-refusals.txt`](1677-676-live-refusals.txt) | #676 | Unmappable euro refusal, unsupported name refusal and unknown marker refusal. |
| [`1678-676-live-binary.txt`](1678-676-live-binary.txt) | #676 | Binary bytes pass through submit and ISO-8859-1 sync unchanged. |
| [`1679-676-checks.txt`](1679-676-checks.txt) | #676 | Server, client and GUI suites, workspace check, three parity suites, prose and diff checks. |
| [`1680-676-summary.txt`](1680-676-summary.txt) | #676 | Delivered M1-M5 summary and residual limits. |

## Batched Rename/Move and Change Filetype (issue #673 M3, 2026-12-29)

A multi-file selection opens one Rename/Move or Change Filetype dialog that
lists every target (bounded at 20 with a visible notice), validates each row
explicitly, runs the existing commands sequentially and reports per-file
results in the status, Log and Notification Center. Folders and changelist
rows are refused by name, and single-file behaviour is unchanged. Records
1701-1703 cover the design and tests plus two live frames.

| Artifact | Task | Observation |
|---|---|---|
| [`1701-673-m3-batch-rename-filetype.txt`](1701-673-m3-batch-rename-filetype.txt) | #673 | Batch dialog design, explicit per-file refusals and summaries, focused tests, frames and checks. |
| [`1702-673-m3-rename-batch.png`](1702-673-m3-rename-batch.png) | #673 | "Rename/Move: 2 files" listing hello.txt (existing destination refusal) and main.rs (valid), confirmation "Rename/Move 1 file(s)". |
| [`1703-673-m3-filetype-batch.png`](1703-673-m3-filetype-batch.png) | #673 | "Change Filetype: 2 files" listing both files with main.rs explicitly refused as not open and "Apply to 1 file(s)". |
## Replication B: operator-driven failover, fencing and lock transfer (issue #688, 2026-12-29)

Operator-driven failover adds epoch fencing of the old master, verified final
signed catch-up on the standby, explicit promotion with a second-promotion
refusal, open/lock transfer under the new epoch with refusal listing, signed
old-master reconnect notice, client/broker guidance, and a repeatable two-server
drill. Reverse resync remains #689. Records 1681-1690 hold the design, tests,
promotion/lock transfer, drill transcript, client/broker behaviour, checks,
docs, boundary and summary.

| Artifact | Task | Observation |
|---|---|---|
| [`1681-688-failover-design.txt`](1681-688-failover-design.txt) | #688 | Durable fence/promotion/epoch semantics, signed fence-state and notice frames, settled docs. |
| [`1682-688-server-tests.txt`](1682-688-server-tests.txt) | #688 | 246 library, 523 binary, 19 replication_forward and 5 server_cli tests passed; new fence and failover coverage. |
| [`1683-688-signed-fence-catchup.txt`](1683-688-signed-fence-catchup.txt) | #688 | Signed fence-state/notice tests, catch-up verification and refusals before fence or without catch-up. |
| [`1684-688-promotion-lock-transfer.txt`](1684-688-promotion-lock-transfer.txt) | #688 | Promotion epoch 2, reconnect guidance, open/lock transfer, lock contention and second-promotion refusal. |
| [`1685-688-live-drill.txt`](1685-688-live-drill.txt) | #688 | 11-step two-server drill transcript: fence, restarts, catch-up, promote, contention, old-master guidance. |
| [`1686-688-client-broker-behaviour.txt`](1686-688-client-broker-behaviour.txt) | #688 | Error-severity stale-master refusals, reconnect text, broker log notice, client help/74 tests. |
| [`1687-688-checks.txt`](1687-688-checks.txt) | #688 | Workspace check, server/client suites, three parity harnesses, drill, prose, evidence and diff checks. |
| [`1688-688-docs.txt`](1688-688-docs.txt) | #688 | Updates to replication docs, plans index, decision 0013 status, client help and this evidence index. |
| [`1689-688-boundary.txt`](1689-688-boundary.txt) | #688 | Existing snapshot, journal, forwarding, replay, topology and failback behaviour unchanged; #689 remains. |
| [`1690-688-summary.txt`](1690-688-summary.txt) | #688 | Summary of B1-B6 and remaining reverse resync. |

## Replication C: reverse resync after failover (issue #689, 2026-12-29)

Reverse resync adds explicit epoch/cursor reconciliation and demotion of the
fenced old master to standby, signed `fc-resyncstate` snapshot/position
verification, durable divergent-commit quarantine with explicit keep/discard
operator actions, restart persistence and topology cursor/lag reporting, plus
unit, integration and live drill coverage. Automatic election remains out of
scope under decision 0013. Records 1711-1720 hold the design, tests, refusals,
quarantine transcript, drills, checks, docs, boundary and summary.

| Artifact | Task | Observation |
|---|---|---|
| [`1711-689-resync-design.txt`](1711-689-resync-design.txt) | #689 | C1-C3 reconciliation rules, signed `fc-resyncstate`, quarantine layout/actions, demotion and restart semantics. |
| [`1712-689-server-tests.txt`](1712-689-server-tests.txt) | #689 | 247 lib, 525 bin (1 ignored), 23 replication_forward and 5 server_cli tests passed; four new resync integration cases. |
| [`1713-689-reconcile-refusals.txt`](1713-689-reconcile-refusals.txt) | #689 | Ahead, equal-epoch, ahead-cursor, equal-cursor-different-chain and non-commit/non-fenced refusals plus metadata demotion tests. |
| [`1714-689-quarantine-decisions.txt`](1714-689-quarantine-decisions.txt) | #689 | Live transcript: two divergent commits quarantined, list inspected, one kept and one discarded, rejoin refused while pending then demoted. |
| [`1715-689-rejoin-standby.txt`](1715-689-rejoin-standby.txt) | #689 | Six-step resync drill transcript with three nodes, rejoin, restart, write refusal, topology cursor/lag and pull catch-up. |
| [`1716-689-failover-drill-regression.txt`](1716-689-failover-drill-regression.txt) | #689 | Existing eleven-step failover drill transcript unchanged and passing. |
| [`1717-689-checks.txt`](1717-689-checks.txt) | #689 | Workspace check, server and client suites, parity 42/42, 70/70 and 81/81, both drills, prose and diff checks. |
| [`1718-689-docs.txt`](1718-689-docs.txt) | #689 | Updates to server replication docs, plans index, decision status, client failover help and this index. |
| [`1719-689-boundary.txt`](1719-689-boundary.txt) | #689 | Existing failover commands/refusals unchanged; promoted forward acceptance, journal idempotence and archive hard-link fix bounded. |
| [`1720-689-summary.txt`](1720-689-summary.txt) | #689 | Summary of C1-C4 delivery, evidence split and residual out-of-scope items. |

## DVCS transfer (issue #675, 2026-12-29)

M1-M4 deliver repository init and clone, fetch and fast-forward-only atomic
push with package validation, client-side remote/remotes records, and an
internal `forcecraft-repo-package 1` zip/unzip boundary, plus tests and docs.
Records 1691-1700 hold the format, tests, live round-trip, permissions,
interrupted/concurrent checks, offline package, remotes, gate checks and
summary.

| Artifact | Task | Observation |
|---|---|---|
| [`1691-675-package-format.txt`](1691-675-package-format.txt) | #675 | Internal marker, manifest fields, limits, digest/size/closure and unknown-marker refusals. |
| [`1692-675-unit-tests.txt`](1692-675-unit-tests.txt) | #675 | Shared, server, client and CLI tests for package, init, clone, fetch, push, import and remotes. |
| [`1693-675-live-init-clone.txt`](1693-675-live-init-clone.txt) | #675 | Live init listable by repos/repo and clone with real files, local refs and client spec. |
| [`1694-675-live-two-server-roundtrip.txt`](1694-675-live-two-server-roundtrip.txt) | #675 | Clone, push to beta/gamma, fetch new commit and push to second server with identical id/content. |
| [`1695-675-permission-refusal.txt`](1695-675-permission-refusal.txt) | #675 | Repository read/write refusals for init, push, clone and fetch. |
| [`1696-675-interrupted-concurrent.txt`](1696-675-interrupted-concurrent.txt) | #675 | Disconnect leaves refs unchanged; concurrent push moves exactly one ref with no partial state. |
| [`1697-675-live-zip-unzip.txt`](1697-675-live-zip-unzip.txt) | #675 | Offline package write/import, unknown marker refusal, fast-forward import and non-empty target refusal. |
| [`1698-675-remotes.txt`](1698-675-remotes.txt) | #675 | Local remote records, origin, second-server mapping, named clone/push and deletion. |
| [`1699-675-checks.txt`](1699-675-checks.txt) | #675 | Server/client suites, workspace check, three parity harnesses, prose and diff checks. |
| [`1700-675-summary.txt`](1700-675-summary.txt) | #675 | Delivered M1-M4/M5/M6 summary and remaining limits. |

## Aggregate File Properties window (issue #673 M4, 2026-12-29)

File Properties now opens one aggregate window for a multi-file selection
(bounded at 20 with a visible notice), with a per-file list and detail pane
fed by one fstat per depot file matched by depotFile. Missing records stay
explicit errors and no value is borrowed or invented. Records 1704-1705 hold
the design, tests, checks and the live frame.

| Artifact | Task | Observation |
|---|---|---|
| [`1704-673-m4-properties.txt`](1704-673-m4-properties.txt) | #673 | Aggregate window design, per-file fstat matching and explicit missing-record errors, focused tests, frame and checks. |
| [`1705-673-m4-properties-batch.png`](1705-673-m4-properties-batch.png) | #673 | "File Properties: 2 files" with hello.txt and main.rs listed; hello.txt selected with live read-only fstat rows and Refresh/Copy Selected/Close. |

## Batched Delete Local File and Mark for Add (issue #673 M5, 2026-12-29)

Delete Local File and Mark for Add now accept a multi-file selection (bounded
at 20 with a visible notice), show one confirmation listing every target with
explicit per-row refusals for tracked, folder or missing entries, and report
per-file results in the status line, Log and Notification Center. Single-file
behaviour is unchanged. Records 1706-1708 hold the design, tests, checks and
two live frames.

| Artifact | Task | Observation |
|---|---|---|
| [`1706-673-m5-delete-add.txt`](1706-673-m5-delete-add.txt) | #673 | Batch confirmation and summary design, per-row refusals and bounds, focused tests, frames and checks. |
| [`1707-673-m5-mark-add-batch.png`](1707-673-m5-mark-add-batch.png) | #673 | "Mark for Add: 3 files" with two ready files, hello.txt refused as already tracked, confirmation "Mark for Add 2 file(s)". |
| [`1708-673-m5-delete-local-batch.png`](1708-673-m5-delete-local-batch.png) | #673 | "Delete Local Files: 3 files" with two files to delete, hello.txt refused as tracked, confirmation "Delete 2 file(s)". |

## Multi-file Revision Graph and Time-lapse input (issue #673 M6, 2026-12-29)

Revision Graph and Time-lapse View accept a bounded file list (20 files with a
visible bound notice) and reuse the existing viewers with a file selector; the
current file is shown unchanged and switching resets and reloads that file.
Unmapped files and unsupported Time-lapse types are refused per file with the
exact reason. Records 1709-1710 hold the design, focused tests, checks and the
Revision Graph live frame.

| Artifact | Task | Observation |
|---|---|---|
| [`1709-673-m6-viewers.txt`](1709-673-m6-viewers.txt) | #673 | Viewer selector design, bound and per-file refusals, focused tests, frame and checks. |
| [`1710-673-m6-revgraph-multi.png`](1710-673-m6-revgraph-multi.png) | #673 | "Revision Graph: 2 files" with hello.txt/main.rs selector and hello.txt's two revisions rendered in the existing graph. |

## Internal drag and drop live follow-up (issue #672, 2026-12-29)

Live verification of the remaining internal drag paths on a disposable server:
M2 file -> pending changelist, M2 pending changelist -> pending changelist,
M4 folder -> folder integrate with Pending refresh, and the folder -> pending
changelist add/move path. Folder integrate now falls back to the have list
when the Files view has not been loaded, and the capture helper runs an
optional after script and enables local workspace IO on its disposable
loopback server. The follow-up polish fixes the server integrate status line
to report the actual target/source revisions and refuses dropping a folder
onto itself. Records 1721-1731 hold the design and seed notes, frames,
transcripts, checks and summary; 1732-1733 hold the polish fix, focused tests
and checks.

| Artifact | Task | Observation |
|---|---|---|
| [`1721-672-drag-hook-seeds.txt`](1721-672-drag-hook-seeds.txt) | #672 | Updated acceptance hook actions, folder-integrate fallback and refresh, helper after-script/local-workspace settings, seed and after scripts. |
| [`1722-672-file-to-changelist.png`](1722-672-file-to-changelist.png) | #672 | Live Pending frame: default 0 files, change 3 "File drop target" 1 file after dropping //depot/src/hello.txt on change 3. |
| [`1723-672-file-to-changelist.txt`](1723-672-file-to-changelist.txt) | #672 | Transcript: fcc opened proves //depot/src/hello.txt is in change 3; drop accepted and batch completed. |
| [`1724-672-changelist-to-changelist.png`](1724-672-changelist-to-changelist.png) | #672 | Live Pending frame: source change 3 now 0 files, target change 4 has 2 files after the changelist drop. |
| [`1725-672-changelist-to-changelist.txt`](1725-672-changelist-to-changelist.txt) | #672 | Transcript: fcc opened shows both files in change 4 and change 3 empty. |
| [`1726-672-folder-integrate.png`](1726-672-folder-integrate.png) | #672 | Live Pending frame after folder integrate: default changelist shows 2 files; Log shows both //depot/alt files opened branch from //depot/src. |
| [`1727-672-folder-integrate.txt`](1727-672-folder-integrate.txt) | #672 | Transcript: fcc opened/files/filelog show //depot/alt/hello.txt and //depot/alt/main.rs opened branch and local WS/alt/hello.txt updated to source head. |
| [`1728-672-folder-add-move.png`](1728-672-folder-add-move.png) | #672 | Live Pending frame: change 3 "Folder add and move target" shows 1 file after dropping //depot/extra with untracked note.txt. |
| [`1729-672-folder-add-move.txt`](1729-672-folder-add-move.txt) | #672 | Transcript: untracked WS/extra/note.txt added and moved into change 3. |
| [`1730-672-checks.txt`](1730-672-checks.txt) | #672 | GUI suite 560 passed/1 ignored, focused folder tests 6 passed, helper tests 51 passed, cargo check, prose, evidence index and diff checks; PNG validation. |
| [`1731-672-summary.txt`](1731-672-summary.txt) | #672 | M1-M6 complete, no remaining live gap; bounded folder integrate and server status-line notes. |
| [`1732-672-integrate-polish.txt`](1732-672-integrate-polish.txt) | #672 | Follow-up polish: integrate status line uses target/source head revisions; folder self-drop refuses with a visible reason; focused tests. |
| [`1733-672-polish-checks.txt`](1733-672-polish-checks.txt) | #672 | GUI suite 561 passed/1 ignored, focused folder tests 7 passed, server status test 1 passed, helper tests 51 passed, prose, evidence index and diff checks. |

## Windows server+CLI build and service smoke slice (issue #235, 2026-12-29)

Native server `forcecraft.exe` and CLI client `fcc.exe` build in release mode on
`windows-latest`, and the native service script is exercised end to end by
`.github/workflows/windows.yaml` (run 52569376538): parser, fresh `-WhatIf`,
elevated LocalSystem install, service configuration, environment and registry
match, ACLs, listener, `fcc info` and `protect -o`, stop/start PID change,
plain uninstall with retained state, purge, failure paths and finally cleanup.
No Windows release archive, GUI build, signing or desktop association is added.
Records 1734-1738 hold the design/workflow, live transcript, local checks and
first CI failure, summary and final checks.

| Artifact | Task | Observation |
|---|---|---|
| [`1734-windows-slice-design.txt`](1734-windows-slice-design.txt) | #235 | Cross-device rename helper fix, `windows.yaml` workflow and `test-windows-service-smoke.ps1` coverage. |
| [`1735-windows-smoke-live.txt`](1735-windows-smoke-live.txt) | #235 | GitHub Actions run 52569376538 on windows-latest: job success, build 15m13s, smoke 21s, parser/WhatIf/install/service/env/ACL/protocol/restart/uninstall/purge/failure transcript, RESULT PASS. |
| [`1736-windows-local-checks.txt`](1736-windows-local-checks.txt) | #235 | Local PowerShell parse 0 errors, temp-path WhatIf no leftover dirs, client cargo check, YAML/prose/evidence/diff checks, and the first CI failure fixed by 60aed71. |
| [`1737-windows-slice-summary.txt`](1737-windows-slice-summary.txt) | #235 | Verified items and remaining gaps: no Windows release archive/packaging/signing, no Windows GUI or desktop association, untested operator checklist paths. |
| [`1738-windows-evidence-checks.txt`](1738-windows-evidence-checks.txt) | #235 | Final parser, original-prose, evidence-index 1..1738 contiguous and diff checks for the docs/evidence update. |

## Windows x86_64 release archive packaging and publication slice (issue #723, 2026-12-29)

The flat `forcecraft-windows-x86_64.zip` release archive is built, gated and
live-smoke tested from its unpacked files on `windows-latest` by
`.github/workflows/windows.yaml`, and the `windows-package` job in
`.github/workflows/build.yaml` publishes the zip and its standard sha256sum
file to the same `v<version>` release beside the Linux tarball and source
archive. The archive contains the server, CLI client, service installer,
installation/checklist documents, SBOM and notice set; it has no proxy, broker,
desktop GUI, desktop association or detached signature. Records 1739-1743 hold
the design/scripts/workflows, live run transcript, local checks, summary and
final checks.

| Artifact | Task | Observation |
|---|---|---|
| [`1739-windows-archive-design.txt`](1739-windows-archive-design.txt) | #723 | Flat 13-entry layout, deterministic packaging script, archive gate/tests, smoke script parameters, Windows CI workflow, build.yaml windows-package job, checksum-only signing policy and docs updates. |
| [`1740-windows-archive-live.txt`](1740-windows-archive-live.txt) | #723 | GitHub Actions Windows run: job/steps, archive listing, checksum, archive gate output and packaged service smoke RESULT PASS. |
| [`1741-windows-archive-local-checks.txt`](1741-windows-archive-local-checks.txt) | #723 | Local PowerShell parse, 34 archive-gate cases, synthetic packaging/checksum check, SBOM/licence generation, YAML, prose, evidence-index, diff and link checks. |
| [`1742-windows-archive-summary.txt`](1742-windows-archive-summary.txt) | #723 | Verified items and residual gaps: build.yaml release publication left for master validation, Windows checksum checksum-only, no Windows GUI/desktop association, operator paths untested. |
| [`1743-windows-archive-final-checks.txt`](1743-windows-archive-final-checks.txt) | #723 | Final parser, 34-case archive test, bash/YAML/prose/evidence-index 1..1743 contiguous, link and diff checks; tested-head run 52583833359 green. |

## Hosted search/review close-out, Windows parity and end-user installers (issues #677, #723, #729, #730, 2026-12-29)

Opt-in local-server search and review state, a bounded client/GUI contract, a
conservative README face-value audit, 1:1 Windows binary parity, and Linux and
Windows end-user GUI+CLI installers with full uninstall cleanup. Local-only
search stays the default; hosted controls stay disabled unless explicitly
opted in; every release tag remains a testing-only build not for production or
important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1744-677-hosted-design.txt`](1744-677-hosted-design.txt) | #677 | Module contracts, server wiring, wire codes, README conservative audit and M7 boundary. |
| [`1745-677-live-disabled.txt`](1745-677-live-disabled.txt) | #677 | Live loopback default-off refusals with local fallback and no hosted state files. |
| [`1746-677-live-enabled.txt`](1746-677-live-enabled.txt) | #677 | Live loopback opt-in search, rebuild, ops backup/verify/upgrade, gated review and commit ingestion with audit events. |
| [`1747-677-checks.txt`](1747-677-checks.txt) | #677 | Focused server, client, GUI, installer, archive and helper test results. |
| [`1748-677-final-checks.txt`](1748-677-final-checks.txt) | #677 | Full workspace gate, parity matrices, daemons/topology, prose and evidence index checks. |
| [`1749-677-summary.txt`](1749-677-summary.txt) | #677 | Close-out summary of M1-M7, README caveat and residual boundaries. |
| [`1750-windows-parity-design.txt`](1750-windows-parity-design.txt) | #723 | Five-binary Windows parity layout, packager, gate and workflow changes. |
| [`1751-windows-parity-live.txt`](1751-windows-parity-live.txt) | #723 | Green Windows CI package build, 17-entry listing, checksum and packed smoke. |
| [`1752-windows-parity-local-checks.txt`](1752-windows-parity-local-checks.txt) | #723 | Local parser, zip gate tests, prose and link checks. |
| [`1753-windows-parity-summary.txt`](1753-windows-parity-summary.txt) | #723 | Windows parity delivery and residual runtime boundaries. |
| [`1754-windows-user-installer.txt`](1754-windows-user-installer.txt) | #729 | Windows user installer Path/Start Menu/icon/uninstall design and live checks. |
| [`1755-linux-user-installer-design.txt`](1755-linux-user-installer-design.txt) | #730 | Linux end-user installer and full server uninstall design. |
| [`1756-linux-user-installer-tests.txt`](1756-linux-user-installer-tests.txt) | #730 | Local client/server/desktop/tarball test suite results. |
| [`1757-linux-user-installer-checks.txt`](1757-linux-user-installer-checks.txt) | #730 | Syntax, prose, diff and link checks. |
| [`1758-linux-user-installer-summary.txt`](1758-linux-user-installer-summary.txt) | #730 | Linux installer delivery, options and residual notes. |

## Linux package icon and .desktop Icon fix (issue #730 follow-up, 2026-12-30)

The Linux release tarball now ships its single original `forcecraft.svg` icon
and both per-user desktop installers write `Icon=forcecraft` and install the
scalable icon into the user icon directory. Extra image/icon assets remain
refused by the release gate.

| Artifact | Task | Observation |
|---|---|---|
| [`1759-linux-icon-fix-design.txt`](1759-linux-icon-fix-design.txt) | #730 | Packaged icon, --icon-dir uninstall ownership and document updates. |
| [`1760-linux-icon-tests.txt`](1760-linux-icon-tests.txt) | #730 | Desktop helper 82 passed, packed desktop 42 passed, client installer 121 passed, server installer 44 passed. |
| [`1761-linux-icon-checks.txt`](1761-linux-icon-checks.txt) | #730 | Shell syntax, prose, diff and evidence index checks. |
| [`1762-linux-icon-summary.txt`](1762-linux-icon-summary.txt) | #730 | Summary and testing-only boundary. |

## Installer consolidation, user guide and 17-entry archives (2026-12-30)

One server installer and one client installer per platform; `USER-GUIDE.md`
ships in both 17-entry release archives.

| Artifact | Task | Observation |
|---|---|---|
| [`1763-consolidation-design.txt`](1763-consolidation-design.txt) | #730 | Removed desktop helper and cmd wrapper; folded MIME/default/icon into single client installer. |
| [`1764-linux-client-installer-tests.txt`](1764-linux-client-installer-tests.txt) | #730 | 188 client installer tests passed. |
| [`1765-linux-package-checks.txt`](1765-linux-package-checks.txt) | #730 | 60 packed Linux package tests, 44 server uninstall tests, shell syntax and prose checks. |
| [`1766-consolidation-summary.txt`](1766-consolidation-summary.txt) | #730 | Consolidated installer summary and boundaries. |
| [`1767-windows-consolidation.txt`](1767-windows-consolidation.txt) | #730 | Windows server/client single-installer layout, 66 zip gate tests. |
| [`1768-state-audit.txt`](1768-state-audit.txt) | #730 | Source audit of GUI/CLI state file paths and connections data. |
| [`1769-user-guide-checks.txt`](1769-user-guide-checks.txt) | #730 | Flat-archive link, prose and diff checks. |
| [`1770-user-guide-summary.txt`](1770-user-guide-summary.txt) | #730 | User guide summary and testing-only caveat. |
| [`1771-guide-packaging-design.txt`](1771-guide-packaging-design.txt) | #730 | USER-GUIDE.md added to both packages and release gates. |
| [`1772-guide-packaging-tests.txt`](1772-guide-packaging-tests.txt) | #730 | 17-entry gate checks and consolidated test counts. |
| [`1773-guide-packaging-summary.txt`](1773-guide-packaging-summary.txt) | #730 | Final 17-entry two-installer layout summary. |
| [`1774-authz-lock-fixtures.txt`](1774-authz-lock-fixtures.txt) | #4 | Independent exclusive lock targets in both authorization comparisons. |
| [`1775-client-status.txt`](1775-client-status.txt) | fork #1 | Shared file status, field parsing and deep tree fixture. |
| [`1776-session-contract.txt`](1776-session-contract.txt) | fork #3 | Loopback session contracts and interrupted sync. |
| [`1777-desktop-cache.txt`](1777-desktop-cache.txt) | fork #5 | Linux desktop cache cleanup and package checks. |
| [`1778-gpui-probe.txt`](1778-gpui-probe.txt) | fork #2 | Opt-in native browser feasibility and limitations. |
| [`1779-proxy-session.txt`](1779-proxy-session.txt) | fork #13 | Proxy routing and command cancellation. |
| [`1780-depot-input.txt`](1780-depot-input.txt) | fork #14 | Native depot input and stale results. |
| [`1781-proxy-contract.txt`](1781-proxy-contract.txt) | fork #15 | Public proxy routing and isolation contracts. |
| [`1782-connection-shell.txt`](1782-connection-shell.txt) | fork #25 | Identity switching and Linux window mapping. |
| [`1783-shared-connection.txt`](1783-shared-connection.txt) | fork #24, #26 | Shared settings, handshake cancellation and refusal. |
| [`1784-native-proxy-discovery.txt`](1784-native-proxy-discovery.txt) | fork #34–#37 | Native proxy routing, opt-in history and workspace discovery. |
| [`1785-native-workspace-editor.txt`](1785-native-workspace-editor.txt) | fork #43 | Create, edit and delete workspaces in the native window. |
| [`1786-native-depot-tree.txt`](1786-native-depot-tree.txt) | fork #45 | Bounded depot folder tree in the native window. |
| [`1787-large-submit-reconcile.txt`](1787-large-submit-reconcile.txt) | fork #48, #49 | Large submits, and reconcile and clean without lost files. |
| [`1788-same-name-operands.txt`](1788-same-name-operands.txt) | fork #50 | Naming one file no longer selects others with the same name. |
| [`1789-exact-open-files.txt`](1789-exact-open-files.txt) | fork #52, #54 | revert, reopen and diff act on exactly the named files. |
| [`1790-listings-every-file.txt`](1790-listings-every-file.txt) | fork #56, #55 | fstat, filelog, where and annotate answer for every named file. |
| [`1791-native-file-preview.txt`](1791-native-file-preview.txt) | fork #61 | The native window shows the text of a listed revision. |
| [`1792-native-open-files.txt`](1792-native-open-files.txt) | fork #63 | The native window shows open files by changelist; opened honours its filters. |
| [`1793-opens-per-workspace.txt`](1793-opens-per-workspace.txt) | fork #64 | Workspaces at the same folder path keep their own open files; older databases upgrade. |
| [`1794-native-edit-revert.txt`](1794-native-edit-revert.txt) | fork #68 | The native window checks out and reverts one file, with consent. |
| [`1795-no-lost-work.txt`](1795-no-lost-work.txt) | fork #69, #70 | Submit refuses out-of-date files; sync keeps local work. |
| [`1796-sync-removes-deleted.txt`](1796-sync-removes-deleted.txt) | fork #72 | Sync removes files deleted in the depot and keeps local work. |
| [`1797-moves-and-readds.txt`](1797-moves-and-readds.txt) | fork #74, #75 | Moved files submit; a deleted path can be added again. |
| [`1798-native-sync.txt`](1798-native-sync.txt) | fork #80, #81 | The native window syncs a file or folder; a broken sync leaves nothing missing. |
| [`1799-native-submit.txt`](1799-native-submit.txt) | fork #83, #84 | The native window submits a changelist; a submit never drops a shelf. |
| [`1800-whole-moves.txt`](1800-whole-moves.txt) | fork #85, #87 | Both names of a move stay together; opening an open file again changes nothing by surprise. |
| [`1801-native-add-delete.txt`](1801-native-add-delete.txt) | fork #89, #90 | The native window adds and deletes files; adding many files keeps every type. |
| [`1802-safe-unshelve.txt`](1802-safe-unshelve.txt) | fork #92, #93 | Unshelve leaves local work alone; a shelf keeps its revision, type and moves. |
| [`1803-native-shelves.txt`](1803-native-shelves.txt) | fork #97 | The native window shelves, unshelves and deletes shelves, and asks before a shelf is lost. |
| [`1804-open-in-changelist.txt`](1804-open-in-changelist.txt) | fork #98 | Files open in the changelist that `-c` names; a changelist that cannot take them is refused. |
| [`1805-native-changelists.txt`](1805-native-changelists.txt) | fork #101, #102 | The native window creates, describes, fills and deletes changelists; one with a shelf is not deleted. |
| [`1806-native-rename.txt`](1806-native-rename.txt) | fork #104, #105, #107 | The native window renames open files; moves are checked on disk first; a file is open once however it is spelled. |
| [`1807-move-by-depot-path.txt`](1807-move-by-depot-path.txt) | fork #106 | `where` answers from the view, with or without a file; `fcc move` with depot or client paths renames the workspace file. |
| [`1808-native-add-folder.txt`](1808-native-add-folder.txt) | fork #110 | The native window opens the new files of a whole folder for add and counts what it leaves out. |
| [`1809-scan-scope.txt`](1809-scan-scope.txt) | fork #111 | `reconcile`, `status` and `clean` keep to the paths and options they are given; open files keep their changelist. |
| [`1810-native-history.txt`](1810-native-history.txt) | fork #116 | The native window shows the revisions of a file and the text of each. |
| [`1811-line-differences.txt`](1811-line-differences.txt) | fork #118 | Small changes in long files give small differences; `diff2` compares the revisions it is asked for. |
| [`1812-native-differences.txt`](1812-native-differences.txt) | fork #120 | The native window compares a revision with the one before it and an open file with its base. |
| [`1813-resolve-merges.txt`](1813-resolve-merges.txt) | fork #122 | `resolve -am`, `-as` and `-af` merge both sides for a client that owns its files. |
| [`1814-native-resolve.txt`](1814-native-resolve.txt) | fork #124 | The native window marks open files that need resolving and settles them; `opened` names the revision the workspace has. |
| [`1815-reference-server.txt`](1815-reference-server.txt) | fork #126 | `fcc` works against a real reference server: login, daily work, binary files, merging, shelving, moves, reconcile. |
| [`1816-protected-opens.txt`](1816-protected-opens.txt) | fork #128 | `delete` no longer drops an edit; `edit`, `revert` and `fstat` use the revision the workspace has. |
| [`1817-changed-files-kept.txt`](1817-changed-files-kept.txt) | fork #130 | `fcc` keeps changed files on `sync` and `delete`, makes submitted files read-only and edits the submit form; `have` honours its operands. |
| [`1818-window-against-reference.txt`](1818-window-against-reference.txt) | fork #132 | The native window's actions work with the reference server; `unshelve` works again. |
| [`1819-egui-against-reference.txt`](1819-egui-against-reference.txt) | fork #134 | The egui client works with the reference server; hand-merged files and changed files are kept. |
| [`1820-submitted-numbers.txt`](1820-submitted-numbers.txt) | fork #136 | A second submit no longer replaces a submitted change; `change -i` moves the files its form lists. |
| [`1821-reference-client-writes.txt`](1821-reference-client-writes.txt) | fork #140 | The reference client no longer loses local work or hangs here; the server comparison covers writing. |
| [`1822-reference-client-merges.txt`](1822-reference-client-merges.txt) | fork #142 | The reference client can merge here: automatic, chosen, forced, binary and by answering its questions. |
| [`1823-reference-client-folders.txt`](1823-reference-client-folders.txt) | fork #144 | The reference client edits, adds, deletes, locks and reverts folders here; file types and unchanged files are read from its answers. |
| [`1824-integration-history.txt`](1824-integration-history.txt) | fork #143 | Folders and branch views integrate, merge and copy; history is kept, so only missing revisions are offered. |
| [`1825-sync-revision-marks.txt`](1825-sync-revision-marks.txt) | fork #149 | `sync`, `files`, `print` and `tag` take a label, change, date or `#none` for whole folders. |
| [`1826-native-long-descriptions.txt`](1826-native-long-descriptions.txt) | fork #151 | The native window edits descriptions with several lines and adds files to a numbered changelist; our server keeps every line. |
| [`1827-native-integrate.txt`](1827-native-integrate.txt) | fork #153 | The native window integrates a file or folder after listing what would happen; result compared on both servers. |
| [`1828-stream-workspaces.txt`](1828-stream-workspaces.txt) | fork #155 | Workspace forms are saved under their own name, workspaces switch streams, and `sync` follows a changed view. |
| [`1829-native-streams.txt`](1829-native-streams.txt) | fork #157 | The native window lists streams and switches the workspace to one after a question; checked on both servers. |
| [`1830-labels.txt`](1830-labels.txt) | fork #160 | The native window lists labels, fills them and gets their files; our server honours label locks, views, names and filters. |
| [`1831-jobs.txt`](1831-jobs.txt) | fork #162 | The native window finds, makes, edits and closes jobs and ties them to a changelist; our server understands job searches and the `Jobs:` field. |
| [`1832-search.txt`](1832-search.txt) | fork #164 | The native window searches text and file names and opens a found line; our server reads `grep` patterns, options and revisions like the reference server. |
| [`1833-submitted-changelists.txt`](1833-submitted-changelists.txt) | fork #166 | The native window lists submitted changelists, their files and differences; our server's `changes` takes the options and revisions of the reference server. |
| [`1834-line-authors.txt`](1834-line-authors.txt) | fork #169 | The native window shows who changed each line and compares any two revisions, also across a move; the server's `annotate` takes the options and revisions of the reference server. |
| [`1835-undo-changelist.txt`](1835-undo-changelist.txt) | fork #171 | The native window lists one user's changelists and undoes a whole changelist after a look; the server's `undo` takes options, patterns and all revisions, and `fcc undo` works against the reference server. |
| [`1836-structured-answers.txt`](1836-structured-answers.txt) | fork #173 | The server answers with named fields when a client asks for them, forms included; `counter -d` deletes. |
| [`1837-protections-clean-describe.txt`](1837-protections-clean-describe.txt) | fork #175 | protections with wildcards inside a name, quotes or address patterns now hide what they should, and a table that cannot be read is refused; `clean` brings files back; `describe` takes several numbers; `protects` takes options and files. |

## Reference server parity refresh (issue #739, 2027-01-01)

Fresh server parity run against reference server and client 2026.2, build
3151160. `scripts/parity-server.sh --keep --timeout 20` exited 0 with 355
compared cases: 325 matched, 30 known differences from the 30 active labels in
[`scripts/parity-server.known`](../../../../scripts/parity-server.known), and
0 failed. The kept sandbox was `/tmp/forcecraft-parity-server.sbhDd6`.
Documentation only; no server or client behaviour changed. Every release tag
remains a testing-only build not for production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1838-parity-server-run.txt`](1838-parity-server-run.txt) | #739 | Fresh 2027-01-01 reference run: 355 total, 325 matched, 30 known, 0 failed; 30 active labels. |
| [`1839-parity-docs-checks.txt`](1839-parity-docs-checks.txt) | #739 | Evidence index, original-prose, diff and relative-link checks. |
| [`1840-parity-docs-summary.txt`](1840-parity-docs-summary.txt) | #739 | Summary of the parity documentation refresh and boundary. |

## Server 2026.2 surface fields (issue #740, 2027-01-01)

`counters` gains the 2026.2 `depotStats`, `security` and `upgrade = 61`
records; `configure show` adds `security`, `dataset.id` and
`dm.user.noautocreate` in the reference layout; group specs add `MaxCost`,
`CostThreshold` and `MaxCommands` before `Timeout: 43200`.

| Artifact | Task | Observation |
|---|---|---|
| [`1841-server-2026-fields-design.txt`](1841-server-2026-fields-design.txt) | #740 | Design and emitted fields for counters, configure and group spec. |
| [`1842-server-2026-fields-tests.txt`](1842-server-2026-fields-tests.txt) | #740 | Nine focused tests pass; full server suite 937 passed, 1 ignored; checks recorded. |
| [`1843-server-2026-fields-parity.txt`](1843-server-2026-fields-parity.txt) | #740 | Final parity run 328 passed, 0 failed, 27 known; counters/configure/group cases now match; normalization notes. |

## Client option and structured-output parity (issue #750, 2027-01-01)

The command-line client forwards the annotate, changes and sync options from
the evidence gap map and requests the protocol fields needed by `-ztag`, `-G`
and `-Mj` (with `-Mg` keeping marshal framing without requesting named fields),
rendering the reference tagged, JSON and marshalled shapes while keeping
ticket, charset and refusal behaviour. Partial field records are joined, diff
bodies use the same structured data frames, structured information records
carry numeric levels, human/tagged multi-entry messages use one prefix, human
fstat output is sanitized while tagged fields stay raw, and `-Mg` spec forms
marshal as info level 0. Release checks passed with 69 of 69 client parity
cases and 353 focused client tests; the reference-server comparison covered the
listed 34-case and 31-case matrices only. Server field additions (#741) and
revision forms (#748) remain separate.

| Artifact | Task | Observation |
|---|---|---|
| [`1844-fcc-options.txt`](1844-fcc-options.txt) | #750 | Option forwarding matrix, protocol field requests, partial-record/diff/level/spec-form handling and representative tagged, JSON and marshalled outputs. |
| [`1845-fcc-tests.txt`](1845-fcc-tests.txt) | #750 | Focused client suites: 353 passed, 0 failed, 0 ignored; release build clean. |
| [`1846-fcc-checks.txt`](1846-fcc-checks.txt) | #750 | 69/69 client parity, reference-server 34/34 and 31/31 matrices, prose, evidence index and diff checks. |
| [`1847-fcc-summary.txt`](1847-fcc-summary.txt) | #750 | Delivered client surface, review-round fixes, residual server-side identity differences and dependencies on #741/#748. |

## Move metadata and history continuity (issue #742, 2027-01-01)

Moved files now match the reference across listings, history, attribution and
integration: `fstat` names the other half and its revisions, `revert` reports
the move/delete half first, `filelog` continues into the old name with
relationship lines, `annotate` follows branches and moves (including legacy
move actions), and integration enforces the both-halves rule and the old-name
action. Every release tag remains a testing-only build not for production or
important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1848-move-history-behavior.txt`](1848-move-history-behavior.txt) | #742 | Per-command before/after behavior for fstat, revert, filelog, annotate and integrate, with file kinds and legacy records. |
| [`1849-move-history-parity-run.txt`](1849-move-history-parity-run.txt) | #742 | Final server parity run 331 passed, 0 failed, 24 known; three move cases removed from known list. |
| [`1850-move-history-tests-and-checks.txt`](1850-move-history-tests-and-checks.txt) | #742 | Targeted filters, store-mode and kind coverage; full server suite 951 passed, 1 ignored; evidence index, prose and diff checks. |
| [`1851-move-history-summary.txt`](1851-move-history-summary.txt) | #742 | Summary, all changed files including orchestrator parity edits, baseline references and residual bounds. |

## Shelf semantics, @=N and refusal contracts (issue #744, 2027-01-01)

The server refuses a second `shelve -c N` without `-f`, resolves shelved
revisions in `files @=N` and `print @=N` with view-independent selector/depot
operands, view-aware local operands, per-file permissions, mixed operands,
`-m` and print output/attribute options, shows the pending/shelved header and
shelved rows or reference diff modes in `describe -S`, orders and reports
unshelve clobbers as the reference does, and matches reference text/exit codes
for submit, change delete, mixed shelf delete and subset shelve warnings. The
stored shelf format is unchanged. Every release tag remains a testing-only
build not for production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1852-shelf-parity-behaviour.txt`](1852-shelf-parity-behaviour.txt) | #744 | Before/after behaviour for the shelf gaps and review follow-up: view-independent depot/selector and view-aware local resolution, per-file permissions and protected explicit-path refusals, `-m`/`-o`/`-T`, submitted and non-short `describe -S`, mixed delete, subset warnings, one-release charset refusal, live probes and boundaries. |
| [`1853-shelf-parity-tests.txt`](1853-shelf-parity-tests.txt) | #744 | Focused shelf 22 passed, unshelve 6 passed, merged full server suite 963 passed, 1 ignored, live probes and checks. |
| [`1854-shelf-parity-parity.txt`](1854-shelf-parity-parity.txt) | #744 | Final review-fix parity 340 passed, 0 failed, 15 known; shelf and move labels removed, normalization note and active label list. |

## Server structured-answer field completion (issue #741, 2027-01-01)

Structured server replies now match the reference field surface for `have`
(`syncTime`), `info` and `info -s`, workspace/user form defaults, 2026.2
typemap and reconcile type rules, `opened -s`, `status`/`status -s` including
status `-A` reconcile execution, cwd scoping and ordering, `review`, `verify`,
`resolve`/`resolved`, several-number `describe`, `protects` field order and the
protections form `Update`. Plain form output is unchanged, and scripts were
exercised with the reference server. Every release tag remains a testing-only
build not for production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1855-server-ztag-fields-design.txt`](1855-server-ztag-fields-design.txt) | #741 | Structured fields corrected, before/after field lists, form round-trips and explicit info/protects boundaries. |
| [`1856-server-ztag-fields-tests.txt`](1856-server-ztag-fields-tests.txt) | #741 | Focused structured/status/resolve/metadata tests, merged full server suite 986 passed, 1 ignored, and checks recorded. |
| [`1857-server-ztag-fields-parity.txt`](1857-server-ztag-fields-parity.txt) | #741 | Reference/ForceCraft structured probes, typemap/form matrices, parity 340 passed/15 known, and boundaries. |

## Changelist lifecycle wording and pending describe (issue #743, 2027-01-01)

Changelist output now matches the reference for `opened` selection attribution,
`reopen` default/type wording, canonical reopen modifier order, pending
`describe` including `-m`, submit and delete errors, and the description
trailing line end with 31-byte short forms in changes and filelog. Every release
tag remains a testing-only build not for production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1858-changelist-behavior.txt`](1858-changelist-behavior.txt) | #743 | Per-command before/after behavior and reference probes for opened -c attribution and -m/-u/-C, reopen default/type and canonical modifier order, retype, pending describe including -m, submit/delete errors, description line ends and 31-byte changes/filelog short forms. |
| [`1859-changelist-parity-run.txt`](1859-changelist-parity-run.txt) | #743 | Merged server parity run 349 passed, 0 failed, 6 known of 355; nine #743 labels removed from the merged 15 (base 24 minus #744 shelf nine), with shelf, move and #741 structured cases retained. |
| [`1860-changelist-tests-and-checks.txt`](1860-changelist-tests-and-checks.txt) | #743 | Targeted filters, merged full server suite 993 passed and 1 ignored, release build, parity, prose/diff/evidence checks, changed files, residual boundaries and summary. |

## Timezone-aware server date rendering (issue #747, 2027-01-01)

Server date and time output follows the configured timezone (`TZ`) with TZif
zone files, POSIX rules and DST transitions: `info`, handshake `tzoffset`,
changes, describe, filelog, annotate, jobs/users/labels, forms, keyword
expansion and diff headers. Stored Unix timestamps are unchanged and numeric
formats stay untranslated. Every release tag remains a testing-only build not
for production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1861-timezone-rendering-behavior.txt`](1861-timezone-rendering-behavior.txt) | #747 | Reference comparison matrix under UTC, New York, Sydney DST and Rome for info, changes, describe, filelog, annotate, forms, keywords, diff headers and date specifications, with before/after behavior, ambiguous-time/invalid-TZ notes and DST coverage. |
| [`1862-timezone-rendering-parity-run.txt`](1862-timezone-rendering-parity-run.txt) | #747 | Server parity runs under UTC and America/New_York on old base and merged reruns, kept sandboxes and timezone-pinning note. |
| [`1863-timezone-rendering-tests-and-summary.txt`](1863-timezone-rendering-tests-and-summary.txt) | #747 | Changed files, targeted and full test counts, release build, checks, environment assumptions and residual bounds. |

## Deleted-file, revert/disk and merge/sync wording (issue #746, 2027-01-01)

`files -e` on a deleted path reports no such file; editing a deleted file
warns that it is deleted while keeping the old-revision refusal rules;
reverting a locked open reports `unlocked and reverted`; an outdated submit
reports the out-of-date resolve lines and errors in reference order and keeps
the workspace revision; and syncing an opened file already recorded for
resolve reports it is opened and not being changed without repeating the
warning. Every release tag remains a testing-only build not for production or
important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1864-delete-merge-behavior.txt`](1864-delete-merge-behavior.txt) | #746 | Per-case before/after behavior, reference probes and residual boundaries. |
| [`1865-delete-merge-tests-and-checks.txt`](1865-delete-merge-tests-and-checks.txt) | #746 | Seven new focused tests, merged full server suite 1015 passed, 1 ignored, release build and checks. |
| [`1866-delete-merge-parity-run.txt`](1866-delete-merge-parity-run.txt) | #746 | Final server parity run after merge with #743/#747: 354 passed, 0 failed, 1 known; five labels removed. |

## Protection semantics follow-up (issue #751, 2027-01-01)

Protections visibility, rights ordering, host/address matching, quoted table
canonicalisation, `protects` options and `-m`/`-M` wildcard path-scoped results,
own file-row filtering, `-s` validation, operand-level hidden/denied warnings
across owned commands, sizes/lock/sync fixes and workspace precondition
behaviour matched the reference server. Every release tag remains a
testing-only build not for production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1867-protection-semantics.txt`](1867-protection-semantics.txt) | #751 | 12 protection forms and negative cases; operand warnings, right/open ordering, host CIDR/comma/`proxy-` matching, canonical quoted tables, typed relative operands, relative hidden lock and add wildcard cases. |
| [`1868-protects-options-m.txt`](1868-protects-options-m.txt) | #751 | `protects` option matrix and `-m`/`-M` results including bounded wildcard witnesses, numbered wildcards, own file-row filtering, `-S`/`-A`/`-s` handling and error codes. |
| [`1869-protection-tests-checks.txt`](1869-protection-tests-checks.txt) | #751 | Server tests, targeted protects/security/lock/sync/pick tests, parity-server 354/1 known, parity-authz 70/70, prose, diff and evidence index checks. |
| [`1870-protection-residuals.txt`](1870-protection-residuals.txt) | #751 | Residual boundaries in handlers owned elsewhere, historical `-s` snapshots, streamspec limits, proxy synthesis, and the parity-authz owner note. |

## Undo first revision, verify -q and end-state parity (issue #745, 2027-01-01)

An open delete at an older workspace revision now submits without demanding a
resolve, so undoing a first revision or first change with newer history
leaves no dangling resolve, credit, have, open or pending-change state and
keeps workspace/change listings consistent. `verify` parses its options with
the reference grammar and conflict rules, expands filespec patterns and
revision selectors, reports every non-delete revision with the reference
output, stream and exit status (`verify -q //...` is silent and exits 0),
reports BAD!/MISSING! rows with error severity, computed/expected fields and
tagged/-Mj shapes, validates regular, shelf (`-S`) and archive (`-A`)
selectors (including explicit `@=N`-only pending checks, zero-change dates,
archive range warnings, missing-path selector warnings, bounded constant-time
date-like normalisation and multipart change ranges), looks up shelves by path
or pending `@=change` (base revision column, deletes omitted), validates
unknown depots before the `-U` summary, applies per-file
list/read/administrator checks without emitting denied metadata or digests,
and is classified read-only. Every release tag remains a testing-only build
not for production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1871-undo-verify-behavior.txt`](1871-undo-verify-behavior.txt) | #745 | Before/after undo first revision/change state, workspace and changes behaviour, reference probes, verify option grammar/conflicts, selector-edge rules for pending/zero/range/missing-path/date/multipart selectors with bounded constant-time date parsing, healthy and BAD!/MISSING! rows with tagged/-Mj shapes, regular/shelf/archive selectors, per-file protection probes and refusals, and residual verification depth. |
| [`1872-undo-verify-tests-and-checks.txt`](1872-undo-verify-tests-and-checks.txt) | #745 | Focused verify/undo tests, review-fix selector/shelf/error/option tests, selector-edge pending/date/multipart tests, bounded-date, missing-path archive and epoch-timezone boundary tests, protected shelf and global shelf regressions, merged full server suite 1052 passed/1 ignored, 66-command plus 191-case differential, 24-case error-row, 78-case selector-edge, 52-case bounded-date/missing-path and 84-case timezone probes, release build, prose/diff/evidence checks and changed files. |
| [`1873-undo-verify-parity-run.txt`](1873-undo-verify-parity-run.txt) | #745 | Server parity 355 passed, 0 failed, 0 known of 355; no active known labels remain, earlier 354/1 and 350/5 history, 78-case selector-edge, 52-case bounded-date/missing-path and 84-case timezone probes, acceptance and residual note. |

## Revision specifiers, wildcards and special names (issue #748, 2027-01-01)

Revision-specifier parsing is shared in `Server/src/revision.rs` and exposed
through `Pick`: comparison selectors `@>N`, `@<N`, `@>=N`, `@<=N`, hash
comparisons, `#0`/`#none` messages and ranges now match the reference across
files, print, fstat, sizes, filelog, annotate, grep, changes, sync, verify,
undo and diff2; `changes` accepts `--stream`/`--nostream`, `--ignore-changeview`
and `-i` with recursive file integration; `*` stays in one folder under
decision 0015; special names `@ # % *` are escaped as `%40 %23 %25 %2A` in
the depot and decoded for workspace paths under decision 0017; `streams`
supports `-F`/`-T` and the reference `-u`/argument refusals; `merge`/`copy`
accept `-S` with stream view/flow checks; decision 0016 records the
client-only workspace-root trust rule. Every release tag remains a
testing-only build not for production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1874-revision-query-behavior.txt`](1874-revision-query-behavior.txt) | #748 | Decision links; per-form reference matrix for @>N/#0/comparisons/ranges, fstat/sizes/filelog/diff2 selectors (including missing-side and both-none reasons), changes --stream/--nostream/-i, one-folder * wildcard, special-name escaping with the persisted escaped_paths marker and legacy raw names/collisions, streams -F/-T/-u reference ! semantics, options and Update/Access timestamps, merge/copy -S flow mapping, diagnostics and target limits, sync forms, verify selector warnings, pick marks and adjacent-wildcard refusals; before/after behavior and residual boundaries. |
| [`1875-revision-query-tests.txt`](1875-revision-query-tests.txt) | #748 | Original suites plus review-follow-up focused tests (hash exact/mixed/bounded head-have selectors, sync/undo deletion safety, cross-command bounded selector queries, warning filtering, clean-room usage wording, tagged diff2) and updated integrate/diff2/status/stream/verify cases; final full server tests 1075 passed, 0 failed, 1 ignored; release build, original-prose, evidence-index and diff checks; changed files. |
| [`1876-revision-query-parity.txt`](1876-revision-query-parity.txt) | #748 | Final server parity 355 passed, 0 failed, 0 known of 355 (rerun after bounded head/have follow-up); fresh-server streams empty-list fix history; reference/working differentials and live reference-client probes including selector/bounded head-have/sync-undo/mark/wildcard/diagnostic/tagged/scan matrices and original clean-room usage wording note. |
| [`1877-revision-query-summary.txt`](1877-revision-query-summary.txt) | #748 | Acceptance checklist including all review follow-up rounds, bounded head/have sync/undo safety, test/build/parity counts and residual boundaries (including stream-client -P/-S residual) for decisions 0015/0016/0017 and stream/integration edges. |

## Native-window history, diff, stream and integration workflows (issue #752, 2027-01-02)

The opt-in native GPUI window now compares any two revisions with the older
side on the left and shows per-revision line authors; integrates chosen
revisions, single changes, submitted changelists within their listed scope,
branch specifications and stream copies/merges with a server plan before
confirmation; and creates, edits and deletes streams. Refusals, stale-form
checks and cancellation states stay visible, and every action holds the exact
shown selection. Every release tag remains a testing-only build not for
production or important data.

| Artifact | Task | Observation |
|---|---|---|
| [`1878-gpui-history-streams-workflow.txt`](1878-gpui-history-streams-workflow.txt) | #752 | Workflow behaviour and scripted interaction notes: older-left compare, per-revision authors, exact revision/change/changelist/branch/stream integration with plans and cancels, stream create/edit/delete/child templates, copy/merge directions and refusals. |
| [`1879-gpui-history-streams-reference.txt`](1879-gpui-history-streams-reference.txt) | #752 | Same client operations exercised against fresh ForceCraft and reference servers: stream read/template/save/edit/stale/delete, copy refusal, merge plans/actual, branch/revision/change plans, change-number and -o protocol findings, and wording residuals. |
| [`1880-gpui-history-streams-tests.txt`](1880-gpui-history-streams-tests.txt) | #752 | First commit 63 passed (8 new), review hardening adds 13 focused tests (path safety, duplicate/stale saves, target pinning, all form fields, close/delete states, folder/plan invalidation, refresh isolation, navigation cleanup): 76 passed total from 55 baseline; desktop build, prose, diff and evidence checks; changed files. |
| [`1881-gpui-history-streams-summary.txt`](1881-gpui-history-streams-summary.txt) | #752 | Acceptance checklist, residual reference wording/merge behavior, stream editor and stale-save bounds, missing display screenshots note, and testing-only caveat. |
| [`1882-native-labels-jobs.txt`](1882-native-labels-jobs.txt) | fork #178 | Native window edits, makes, deletes labels and takes files out of them, edits all fields of a job and deletes jobs; scripted window runs on both servers; label forms with a slip are refused instead of saved. |
| [`1883-native-themes.txt`](1883-native-themes.txt) | fork #180 | Native window in light, dark or the theme of the system: computed contrast of both palettes, the kept choice, scripted window runs in light. |
| [`1884-subfolder-writes.txt`](1884-subfolder-writes.txt) | fork #55 | `fcc` in a subfolder changes files of the whole workspace when a settings file there names it (decision 0016); hostile-server test and runs on both servers. |
| [`1885-native-keys.txt`](1885-native-keys.txt) | fork #185 | Native window with egui's shortcuts and a list of them on F1; what differs from egui, which keys ask, scripted window runs on both servers. |
