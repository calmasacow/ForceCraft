//! `forcecraft-gpui`: opt-in feasibility slice of a native GPUI client.
//!
//! Usage: `forcecraft-gpui [//depot/path/...]`
//!
//! Connection settings come from the same environment and settings files as
//! `fcc`. Nothing is sent until the user asks for a listing.

mod act;
mod editor;
mod forms;
mod history;
mod integrate;
mod keys;
mod path_input;
mod preview;
mod query;
mod shell;
mod streams;
mod theme;
mod tree;

use forcecraft_client::net::{CancelToken, ProxyConfig, CANCELLED};
use forcecraft_client::session::Config;
use gpui::{
    actions, div, prelude::*, px, size, uniform_list, App, Bounds, Context, Div, Entity,
    FocusHandle, FontWeight, KeyBinding, Role, ScrollStrategy, SharedString, TitlebarOptions,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use path_input::{PathEvent, PathInput};
use query::{Kind, Listing, Row};
use shell::{Connection, Fields};
use std::ops::Range;
use std::path::PathBuf;
use theme::{
    rgb, Theme, ACCENT, ADDED, BACKGROUND, BORDER, ERROR, HOVER, MUTED, PANEL, SELECTION, STRIPE,
    TEXT,
};

actions!(
    forcecraft_gpui,
    [
        Load,
        LoadOpen,
        Search,
        Cancel,
        FocusNext,
        FocusPrevious,
        PageUp,
        PageDown,
        Top,
        Bottom
    ]
);

const PATH_CHANGED: &str = "Path changed. Press Enter to load it.";
const CONNECTION_CHANGED: &str = "Connection changed. Press Ctrl+R to load its files.";

struct Found {
    server: String,
    user: String,
    names: Vec<String>,
}

struct Browser {
    /// Startup settings. `fields` decides the server, user and workspace.
    cfg: Config,
    /// Every connection of this window goes through it, never around it.
    proxy: Option<ProxyConfig>,
    fields: Fields,
    /// Workspaces the server reported for one server and user.
    found: Option<Found>,
    tree: tree::Tree,
    /// Takes the place of the file list while it is open.
    editor: Option<editor::Editor>,
    /// Takes the place of the stream list while a stream is edited.
    stream_editor: Option<streams::Editor>,
    /// Likewise the form of a label or job.
    form: Option<forms::Editor>,
    /// Branch specification for an integration.
    branch: Entity<PathInput>,
    /// New stream path for the streams list.
    stream_new: Entity<PathInput>,
    /// Parent override for a stream copy or merge.
    stream_parent: Entity<PathInput>,
    /// Connections to switch between: the first one, each remembered one and
    /// each that answered.
    known: Vec<Connection>,
    /// What the history file holds, as far as this window knows.
    remembered: Vec<Connection>,
    history: PathBuf,
    history_error: Option<SharedString>,
    theme: Theme,
    /// Where the theme is kept.
    theme_file: PathBuf,
    /// Set while the history file is read or written; one change at a time.
    syncing: bool,
    /// The connection `listing` was requested from.
    source: Connection,
    path: Entity<PathInput>,
    /// The path `listing` was requested for, [`query::STREAMS`] or
    /// [`query::LABELS`]; the editor may have moved on. `None` for the open files of the workspace.
    listed: Option<String>,
    listing: Listing,
    /// What was listed, its rows and the chosen one while `listing` is the history
    /// of a file or has the files of a changelist.
    behind: Vec<(Option<String>, Listing, usize)>,
    /// The revision another one of the same file is compared with.
    marked: Option<Row>,
    status: SharedString,
    failed: bool,
    /// Set while the single worker is alive. A cancelled worker keeps the slot
    /// until it returns, so repeated clicks can never pile up threads.
    running: Option<CancelToken>,
    /// What the running worker is doing, so unrelated field edits do not
    /// cancel it.
    running_kind: act::RunningKind,
    /// Set when an edit under the worker made its result unwanted; says why.
    stale: Option<&'static str>,
    visible: Range<usize>,
    scroll: UniformListScrollHandle,
    /// The chosen row, which Enter shows below the list.
    cursor: usize,
    files: FocusHandle,
    /// Of the next submit.
    description: Entity<PathInput>,
    /// The changelist whose description was read into the field, and that text.
    read: Option<(u32, String)>,
    /// What the next press of the button below the list does.
    ask: Option<act::Ask>,
    /// The workspace folder the user let this window change.
    allowed: Option<(Connection, String)>,
    /// A file action is under way.
    acting: bool,
    /// The file dialog of the system is open.
    choosing: bool,
    /// The open file that waits for its new changelist.
    moving: Option<String>,
    /// The file or folder that waits for the place to integrate it into.
    from: Option<String>,
    /// The files that wait for a label.
    labelling: Option<String>,
    label: Entity<PathInput>,
    /// The label whose files are listed.
    in_label: Option<String>,
    /// Which jobs to list, as `jobs -e` takes it.
    find: Entity<PathInput>,
    /// Whose submitted changelists are listed; empty for all.
    whose: Entity<PathInput>,
    /// What to search for in files and their names, and whether the field shows.
    search: Entity<PathInput>,
    searching: bool,
    /// The description of a job, and the job it was read from with that text.
    job: Entity<PathInput>,
    job_read: Option<(String, String)>,
    /// Text of a listed file. It goes when the rows go.
    preview: Option<preview::Preview>,
    focus: FocusHandle,
}

impl Drop for Browser {
    fn drop(&mut self) {
        if let Some(token) = &self.running {
            token.cancel();
        }
    }
}

impl Browser {
    fn new(
        cfg: Config,
        proxy: Option<ProxyConfig>,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let first = Connection::of(&cfg);
        let fields = Fields::new(first.clone(), cx);
        let path = cx.new(|cx| PathInput::new("path", "Depot path", path, cx));
        cx.subscribe(&path, Self::path_event).detach();
        let branch = cx.new(|cx| PathInput::new("branch", "Branch spec", String::new(), cx));
        cx.subscribe(&branch, Self::branch_event).detach();
        let stream_new =
            cx.new(|cx| PathInput::new("stream-new", "New stream path", String::new(), cx));
        let stream_parent =
            cx.new(|cx| PathInput::new("stream-parent", "Parent override", String::new(), cx));
        cx.subscribe(&stream_parent, Self::parent_event).detach();
        Self {
            cfg,
            proxy,
            fields,
            found: None,
            tree: tree::Tree::new(cx),
            editor: None,
            stream_editor: None,
            form: None,
            branch,
            stream_new,
            stream_parent,
            known: vec![first],
            remembered: Vec::new(),
            history: PathBuf::new(),
            history_error: None,
            theme: Theme::default(),
            theme_file: PathBuf::new(),
            syncing: false,
            source: Connection::default(),
            path,
            listed: None,
            listing: Listing::default(),
            behind: Vec::new(),
            marked: None,
            status: "Not loaded".into(),
            failed: false,
            running: None,
            running_kind: act::RunningKind::Other,
            stale: None,
            visible: 0..0,
            scroll: UniformListScrollHandle::new(),
            cursor: 0,
            files: cx.focus_handle().tab_stop(true),
            description: Self::new_description(String::new(), cx),
            read: None,
            ask: None,
            allowed: None,
            acting: false,
            choosing: false,
            moving: None,
            from: None,
            labelling: None,
            label: Self::new_label(cx),
            in_label: None,
            find: cx.new(|cx| PathInput::new("find", "Find jobs", String::new(), cx)),
            whose: cx.new(|cx| PathInput::new("whose", "User", String::new(), cx)),
            search: cx.new(|cx| PathInput::new("search", "Search", String::new(), cx)),
            searching: false,
            job: Self::new_job_text(String::new(), cx),
            job_read: None,
            preview: None,
            focus,
        }
    }

    fn path_event(&mut self, _: Entity<PathInput>, event: &PathEvent, cx: &mut Context<Self>) {
        if matches!(event, PathEvent::Edited) && !self.writing() {
            let target_folder = matches!(
                &self.ask,
                Some(act::Ask::Folder(_, act::Task::Integrate(request, _)))
                    if !request.is_branch() && !request.is_stream()
            );
            if target_folder {
                self.ask = None;
                self.preview = None;
                return self.field_event(
                    event,
                    "Depot path changed. Press Integrate here to look again.",
                    cx,
                );
            }
        }
        self.field_event(event, PATH_CHANGED, cx);
    }

    fn connection_event(
        &mut self,
        _: Entity<PathInput>,
        event: &PathEvent,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, PathEvent::Edited) {
            // Rows of one identity must never show under another.
            self.clear_rows();
            self.from = None;
            self.labelling = None;
            self.tree.reset();
            // Choosing one of the found workspaces keeps the others on offer.
            let now = self.fields.read(cx);
            self.found
                .take_if(|found| (&found.server, &found.user) != (&now.server, &now.user));
        }
        self.field_event(event, CONNECTION_CHANGED, cx);
    }

    fn field_event(&mut self, event: &PathEvent, changed: &'static str, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        self.failed = matches!(event, PathEvent::PasteRefused);
        self.status = match event {
            PathEvent::PasteRefused => path_input::paste_refused().into(),
            PathEvent::Edited => {
                if let Some(token) = &self.running {
                    token.cancel();
                    self.stale = Some(changed);
                }
                changed.into()
            }
        };
        cx.notify();
    }

    fn next_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = self.theme.next();
        self.theme.apply(window.appearance(), cx);
        if let Err(reason) = self.theme.save(&self.theme_file) {
            self.refuse(format!("{reason}. The theme is not kept"), cx);
        }
        cx.notify();
    }

    fn switch(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.write(&self.known[ix], window, cx);
    }

    /// Remembers (`true`) or forgets a connection, or with `None` only reads
    /// the history. Never contacts a server and never touches the disk here.
    fn sync_history(&mut self, change: Option<(Connection, bool)>, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        self.syncing = true;
        let (path, cfg) = (self.history.clone(), self.cfg.clone());
        let work = cx.background_spawn(async move { history::sync(&path, &cfg, change) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                this.history_error = None;
                match result {
                    Ok(items) => {
                        for item in &items {
                            if !this.known.contains(item) {
                                this.known.push(item.clone());
                            }
                        }
                        this.remembered = items;
                    }
                    Err(error) => this.history_error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn clear_rows(&mut self) {
        self.moving = None;
        self.from = None;
        self.behind.clear();
        self.listing = Listing::default();
        self.cursor = 0;
        self.ask = None;
        self.preview = None;
    }

    fn refuse(&mut self, reason: String, cx: &mut Context<Self>) {
        self.failed = true;
        self.status = reason.into();
        cx.notify();
    }

    /// Takes the worker slot, which the caller has found free.
    fn occupy(&mut self, status: &'static str, cx: &mut Context<Self>) -> CancelToken {
        let cancel = CancelToken::new();
        self.running = Some(cancel.clone());
        self.running_kind = act::RunningKind::Other;
        self.stale = None;
        self.ask = None;
        self.failed = false;
        self.status = status.into();
        cx.notify();
        cancel
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Ok(path) = query::depot_path(self.path.read(cx).text()) else {
            if self.running.is_none() {
                let reason = "Enter a depot path that starts with //, such as //depot/...";
                self.refuse(reason.into(), cx);
            }
            return;
        };
        self.fill(Some(path), cx);
    }

    /// Fills the rows with the files under `path`, or with the open files.
    fn fill(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        if self.editor.is_some() {
            return self.refuse("Save or close the workspace first".into(), cx);
        }
        if self.stream_editor.is_some() {
            return self.refuse("Save or close the stream first".into(), cx);
        }
        if self.form.is_some() {
            return self.refuse("Save or close the form first".into(), cx);
        }
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let cancel = self.occupy("Loading…", cx);
        self.source = Connection::of(&cfg);
        self.listed = path.clone();
        self.labelling = None;
        self.in_label = None;
        self.clear_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        let proxy = self.proxy.clone();
        let work = cx.background_spawn(async move {
            match path {
                Some(path) => query::list(&cfg, &path, &cancel, proxy.as_ref()),
                None => query::open_files(&cfg, &cancel, proxy.as_ref()),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            // The window may be gone by now; there is nothing left to update.
            let _ = this.update(cx, |this, cx| this.finish(result, cx));
        })
        .detach();
    }

    /// Asks the server for the workspaces of the user in the fields.
    fn discover(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let asked = self.fields.read(cx);
        // The workspace may still be empty or wrong; that is why one looks.
        let cfg = match (Connection {
            workspace: self.cfg.client.clone(),
            ..asked.clone()
        })
        .config(&self.cfg)
        {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let cancel = self.occupy("Looking for workspaces…", cx);
        self.found = None;
        let proxy = self.proxy.clone();
        let work = cx.background_spawn(async move {
            forcecraft_client::query::workspaces(&cfg, &cancel, proxy.as_ref())
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(result) = this.settle(result, cx) else {
                    return;
                };
                let (names, summary) = result;
                this.status = match (names.len(), summary.truncated, summary.notice) {
                    (n, true, _) => format!("First {n} workspaces; type the name of any other"),
                    (0, _, Some(notice)) => notice,
                    (0, ..) => format!("No workspaces of {}", asked.user),
                    (1, ..) => "1 workspace".into(),
                    (n, ..) => format!("{n} workspaces"),
                }
                .into();
                this.found = Some(Found {
                    server: asked.server,
                    user: asked.user,
                    names,
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = &self.running {
            token.cancel();
            self.status = "Cancelling…".into();
            cx.notify();
        } else if self.moving.take().is_some() {
            self.say("Not moved", cx);
        } else if self.integration_pending() {
            self.stop_integration(cx);
        } else if self.labelling.is_some() {
            self.stop_labelling(cx);
        } else if self.preview.take().is_some() {
            cx.notify();
        } else {
            self.close_history(cx);
        }
    }

    /// Frees the worker slot. Returns the result only if it is still wanted.
    fn settle<T>(&mut self, result: Result<T, String>, cx: &mut Context<Self>) -> Option<T> {
        self.running = None;
        self.running_kind = act::RunningKind::Other;
        cx.notify();
        // The worker may have succeeded just before the edit cancelled it.
        if let Some(changed) = self.stale.take() {
            self.failed = false;
            self.status = changed.into();
            return None;
        }
        result
            .map_err(|error| {
                self.failed = error != CANCELLED;
                self.status = error.into();
            })
            .ok()
    }

    fn finish(&mut self, result: Result<Listing, String>, cx: &mut Context<Self>) {
        let Some(listing) = self.settle(result, cx) else {
            return;
        };
        let files = listing
            .rows
            .iter()
            .filter(|row| row.kind != Kind::Change)
            .count();
        let path = self.listed.as_deref();
        let jobs = path.is_some_and(|path| query::jobs_of(path).is_some());
        let search = path.and_then(query::search_of);
        let lines = search.is_some_and(|(names, ..)| !names);
        let changes = path.and_then(query::changes_of).is_some();
        self.status = match (files, listing.truncated, &listing.notice) {
            (n, true, _) if changes => format!("Newest {n} changelists; narrow the path for older"),
            (0, _, None) if changes => "No submitted changelist has files there".into(),
            (1, _, None) if changes => "1 changelist".into(),
            (n, _, None) if changes => format!("{n} changelists"),
            (n, true, _) if lines => format!("First {n} lines; search a smaller folder for all"),
            (0, _, None) if lines => "Not found in the text of any file".into(),
            (0, false, _) if search.is_some() && !lines => {
                "No such file name; upper and lower case may differ".into()
            }
            (n, true, _) if search.is_some() => {
                format!("{n} files shown, maybe not all; search a smaller folder")
            }
            (n, _, notice) if lines && n > 0 => {
                let rows = &listing.rows;
                let files = 1 + rows.windows(2).filter(|w| w[0].path != w[1].path).count();
                let count = |n, one: &str| match n {
                    1 => format!("1 {one}"),
                    n => format!("{n} {one}s"),
                };
                let more = notice.as_ref().map(|text| format!(" · {text}"));
                let (lines, files) = (count(n, "line"), count(files, "file"));
                format!("{lines} in {files}{}", more.unwrap_or_default())
            }
            (n, true, _) if path == Some(query::LABELS) => format!("First {n} labels"),
            (1, ..) if path == Some(query::LABELS) => "1 label".into(),
            (n, true, _) if jobs => format!("First {n} jobs; find fewer to see the rest"),
            (0, _, Some(notice)) if jobs => notice.clone(),
            (1, ..) if jobs => "1 job".into(),
            (n, ..) if jobs => format!("{n} jobs"),
            (n, ..) if path == Some(query::LABELS) => format!("{n} labels"),
            (n, true, _) if path == Some(query::STREAMS) => format!("First {n} streams"),
            (1, ..) if path == Some(query::STREAMS) => "1 stream".into(),
            (n, ..) if path == Some(query::STREAMS) => format!("{n} streams"),
            (n, true, _) if path.is_none() => {
                format!("First {n} open files; there may be more files or changelists")
            }
            (0, ..) if path.is_none() => "No open files".into(),
            (1, _, None) if path.is_none() => "1 open file".into(),
            (n, _, None) if path.is_none() => format!("{n} open files"),
            (n, true, _) if path.is_some_and(|path| path.ends_with("/*")) => {
                format!("{n} files shown, maybe not all: too many lie in deeper folders")
            }
            (n, true, _) => format!("First {n} files; narrow the path to see the rest"),
            (0, _, Some(notice)) => notice.clone(),
            (n, _, Some(notice)) => format!("{n} files · {notice}"),
            (1, ..) => "1 file".into(),
            (n, ..) => format!("{n} files"),
        }
        .into();
        self.listing = listing;
        if !self.known.contains(&self.source) {
            self.known.push(self.source.clone());
        }
    }

    fn scroll_to(&mut self, ix: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        self.cursor = ix.min(self.listing.rows.len().saturating_sub(1));
        self.ask = None;
        self.scroll.scroll_to_item_strict(self.cursor, strategy);
        cx.notify();
    }

    /// Whether the list is the history of a file.
    fn past(&self) -> bool {
        let row = self.listing.rows.first();
        row.is_some_and(|row| row.kind == Kind::Past)
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let cancelling = self.running.as_ref().is_some_and(|t| t.is_cancelled());
        let label = match (&self.running, cancelling) {
            (Some(_), true) => "Cancelling…",
            (Some(_), false) => "Cancel",
            (None, _) => "Load files",
        };
        div()
            .flex()
            .items_end()
            .gap_4()
            .px_4()
            .pb_3()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(shell::labelled("Depot path", &self.path))
            .child(
                div()
                    .id("load")
                    .debug_selector(|| "load".into())
                    .focusable()
                    .tab_stop(true)
                    .role(Role::Button)
                    .aria_label(label)
                    .flex_none()
                    .px_4()
                    .py_2()
                    .rounded_md()
                    .border_2()
                    .border_color(rgb(ACCENT))
                    .bg(rgb(ACCENT))
                    .text_color(rgb(BACKGROUND))
                    .font_weight(FontWeight::MEDIUM)
                    .focus_visible(|s| s.border_color(rgb(TEXT)))
                    .when(cancelling, |s| s.opacity(0.5))
                    .when(!cancelling, |s| {
                        s.cursor_pointer().hover(|s| s.opacity(0.9))
                    })
                    .on_click(cx.listener(|this, _, _, cx| match this.running {
                        Some(_) => this.cancel(cx),
                        None => this.load(cx),
                    }))
                    .child(label),
            )
            .child(
                shell::button("open-files", "Open files", self.running.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.fill(None, cx))),
            )
            .child(
                shell::button("submitted", "Submitted", self.running.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.list_changes(cx))),
            )
            .child(
                shell::button("streams", "Streams", self.running.is_none()).on_click(
                    cx.listener(|this, _, _, cx| this.fill(Some(query::STREAMS.into()), cx)),
                ),
            )
            .child(
                shell::button("labels", "Labels", self.running.is_none()).on_click(
                    cx.listener(|this, _, _, cx| this.fill(Some(query::LABELS.into()), cx)),
                ),
            )
            .child(
                shell::button("jobs", "Jobs", self.running.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.list_jobs(0, cx))),
            )
            .child(shell::button("search-open", "Search", true).on_click(
                cx.listener(|this, _, window, cx| this.show_search(!this.searching, window, cx)),
            ))
    }

    fn table(&self, cx: &mut Context<Self>) -> Div {
        let count = self.listing.rows.len();
        let streams = self.listed.as_deref() == Some(query::STREAMS);
        let labels = self.listed.as_deref() == Some(query::LABELS);
        let jobs = self.listed.as_deref().and_then(query::jobs_of);
        let search = self.listed.as_deref().and_then(query::search_of);
        let changes = self.listed.as_deref().and_then(query::changes_of);
        let past = self.past();
        let lines = search.is_some_and(|(names, ..)| !names) && !past;
        // Rows stay readable while the path is edited, under their own path.
        let file = match (count, &self.listed) {
            _ if streams => "Stream".into(),
            _ if labels => "Label".into(),
            _ if jobs.is_some() => "Job".into(),
            _ if past => format!("History of {}", self.listing.rows[0].path),
            _ if changes.is_some() => match changes.unwrap_or_default() {
                ("", place) => format!("Changelists with files in {place}"),
                (user, place) => format!("Changelists of {user} with files in {place}"),
            },
            (0, _) => "File".into(),
            (_, Some(path)) => match search {
                Some((true, place, text)) => format!("Files named {text} in {place}"),
                Some((_, place, text)) => format!("Lines with {text} in {place}"),
                None => match query::change_of(path) {
                    Some(number) => format!("Files of changelist {number}"),
                    None => format!("Files in {path}"),
                },
            },
            (_, None) => format!("Open files in workspace {}", self.source.workspace),
        };
        let [rev, action, change, last] = match (streams, past) {
            (true, _) => ["", "Kind", "Workspace", "Parent"],
            _ if labels => ["", "", "", "Date"],
            _ if changes.is_some() => ["", "", "User", "Date"],
            _ if lines => ["Rev", "", "", "Line"],
            _ if jobs.is_some_and(|(change, _)| change > 0) => ["Fixed", "Status", "User", "Date"],
            _ if jobs.is_some() => ["", "Status", "User", "Date"],
            (_, true) => ["Rev", "Action", "Change", "Date"],
            _ => ["Rev", "Action", "Change", "Type"],
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                cells([&file, rev, action, change, last].map(SharedString::new))
                    .text_color(rgb(MUTED))
                    .border_b_1()
                    .border_color(rgb(BORDER)),
            )
            .when(count == 0, |s| {
                s.child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(MUTED))
                        .child(match self.running {
                            Some(_) => "Waiting for the server…",
                            None if streams => "No streams to show.",
                            None if labels => "No labels to show.",
                            None if jobs.is_some() => "No jobs to show.",
                            None if search.is_some() => "Nothing found.",
                            None if changes.is_some() => "No changelists to show.",
                            None => "No files to show. Press Ctrl+R to load.",
                        }),
                )
            })
            .when(count > 0, |s| {
                let list = div().flex().flex_col().flex_1().min_h_0().child(
                    uniform_list("files", count, cx.processor(Self::rows))
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .min_h_0(),
                );
                s.child(preview::files(list, self, cx))
            })
            .when(self.searching, |s| s.child(act::search(self, cx)))
            .child(act::bar(self, cx))
            .children(self.preview.as_ref().map(|p| preview::render(p, cx)))
    }

    /// Builds only the rows the list asks for.
    fn rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Stateful<Div>> {
        // One window has one active item: that of the list with the focus.
        let focused = self.files.is_focused(window);
        let search = self.listed.as_deref().and_then(query::search_of);
        let place = search.and_then(|(_, scope, _)| scope.split_once("..."));
        let place = place.map_or(String::new(), |(folder, _)| folder.to_string());
        // Measuring asks for one row; keep the range that was really shown.
        if range.len() > 1 {
            self.visible = range.clone();
        }
        range
            .filter_map(|ix| Some((ix, self.listing.rows.get(ix)?)))
            .map(|(ix, row)| {
                let Row {
                    kind,
                    path,
                    rev,
                    action,
                    change,
                    filetype,
                    note,
                } = row.clone();
                let current = ix == self.cursor;
                let label = match kind {
                    Kind::Change if filetype.is_empty() => format!("{path}, {action}"),
                    Kind::Change => format!("{path}, {action}, {filetype}"),
                    Kind::Past => format!("{rev}, {action}, {change}, {filetype}, {note}"),
                    Kind::Label => format!("{path}, {note}, {filetype}"),
                    Kind::Submitted => format!("{path}, {note}, {change}, {filetype}"),
                    Kind::Job if rev.is_empty() => {
                        format!("{path}, {note}, {action}, {change}, {filetype}")
                    }
                    Kind::Job => {
                        format!("{path}, {note}, {action}, {change}, {filetype}, fixed here")
                    }
                    Kind::Stream if change.is_empty() => {
                        format!("{path}, {action}, parent {filetype}")
                    }
                    Kind::Stream => format!("{path}, {action}, parent {filetype}, {change}"),
                    Kind::Depot if !note.is_empty() => {
                        format!("{path}, {rev}, line {filetype}, {note}")
                    }
                    _ if !note.is_empty() => {
                        format!("{path}, {rev}, {action}, needs resolving, {change}, {filetype}")
                    }
                    _ => format!("{path}, {rev}, {action}, {change}, {filetype}"),
                };
                let (path, action) = match kind {
                    Kind::Past => (note, action),
                    Kind::Label | Kind::Job | Kind::Submitted if !note.trim().is_empty() => {
                        (format!("{path}: {note}"), action)
                    }
                    Kind::Depot if !note.is_empty() => {
                        let path = path.strip_prefix(&place).unwrap_or(&path);
                        (format!("{path}: {note}"), action)
                    }
                    _ if note.is_empty() => (path, action),
                    _ => (path, format!("{note}, {action}")),
                };
                cells([path, rev, action, change, filetype].map(SharedString::from))
                    .id(ix)
                    .debug_selector(|| format!("row-{ix}"))
                    .role(Role::Row)
                    .aria_row_index(ix)
                    .aria_label(label)
                    .aria_selected(current)
                    .when(ix % 2 == 1, |s| s.bg(rgb(STRIPE)))
                    .when(kind == Kind::Change, |s| s.text_color(rgb(ACCENT)))
                    .when(current, |s| s.bg(rgb(SELECTION)))
                    .when(current && focused, |s| s.aria_active_descendant())
                    .when(!current, |s| s.hover(|s| s.bg(rgb(HOVER))))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(move |this, _, window, cx| {
                            preview::choose(ix, this, window, cx)
                        }),
                    )
            })
            .collect()
    }
}

/// One table line; the header and the rows share the column widths.
fn cells([path, rest @ ..]: [SharedString; 5]) -> Div {
    let widths = [60., 90., 110., 110.];
    div()
        .flex()
        .items_center()
        .w_full()
        .h(px(28.))
        .px_4()
        .gap_3()
        .text_sm()
        .child(div().flex_1().min_w_0().truncate().child(path))
        .children(
            rest.into_iter()
                .zip(widths)
                .map(|(text, width)| div().flex_none().w(px(width)).truncate().child(text)),
        )
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Whatever had the keyboard is gone, such as the text of a file whose
        // list was loaded again. Without this no key would work any more.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        keys::listen(div().id("browser"), cx)
            .role(Role::Application)
            .aria_label("ForceCraft depot browser")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Load, window, cx| {
                if this.whose.read(cx).focus().is_focused(window) {
                    return this.list_changes(cx);
                }
                if this.find.read(cx).focus().is_focused(window) {
                    this.find_jobs(cx)
                } else if this.search.read(cx).focus().is_focused(window) {
                    this.start_search(false, cx)
                } else {
                    this.load(cx)
                }
            }))
            .on_action(
                cx.listener(|this, _: &Search, window, cx| this.show_search(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &LoadOpen, _, cx| this.fill(None, cx)))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_action(
                cx.listener(|this, _: &Top, _, cx| this.scroll_to(0, ScrollStrategy::Top, cx)),
            )
            .on_action(cx.listener(|this, _: &Bottom, _, cx| {
                this.scroll_to(usize::MAX, ScrollStrategy::Bottom, cx)
            }))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| {
                this.scroll_to(this.visible.start, ScrollStrategy::Bottom, cx)
            }))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| {
                this.scroll_to(this.visible.end.saturating_sub(1), ScrollStrategy::Top, cx)
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(shell::sidebar(self, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(shell::fields(self, cx).px_4().py_3().bg(rgb(PANEL)))
                            .map(|s| {
                                let busy = self.running.is_some();
                                if let Some(form) = &self.form {
                                    return s.child(forms::render(form, busy, cx));
                                }
                                match (&self.editor, &self.stream_editor) {
                                    (Some(editor), _) => s.child(editor::render(editor, busy, cx)),
                                    (_, Some(stream)) => s.child(streams::render(stream, busy, cx)),
                                    _ => s.child(self.header(cx)).child(self.table(cx)),
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_1()
                    .bg(rgb(PANEL))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .id("status")
                            .role(Role::Status)
                            .aria_label(self.status.clone())
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(rgb(if self.failed { ERROR } else { MUTED }))
                            .child(self.status.clone()),
                    )
                    .child(
                        shell::button("keys", "Keys: F1", true)
                            .px_2()
                            .py_1()
                            .text_sm()
                            .on_click(cx.listener(|this, _, _, cx| this.show_keys(cx))),
                    )
                    .child(
                        shell::button("theme", format!("Theme: {}", self.theme.word()), true)
                            .px_2()
                            .py_1()
                            .text_sm()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.next_theme(window, cx)),
                            ),
                    ),
            )
    }
}

fn bind_keys(cx: &mut App) {
    keys::bind(cx);
    cx.bind_keys([
        KeyBinding::new("ctrl-r", Load, None),
        KeyBinding::new("ctrl-o", LoadOpen, None),
        KeyBinding::new("ctrl-f", Search, None),
        KeyBinding::new("escape", Cancel, None),
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
        KeyBinding::new("home", Top, None),
        KeyBinding::new("end", Bottom, None),
        KeyBinding::new("pageup", PageUp, None),
        KeyBinding::new("pagedown", PageDown, None),
        KeyBinding::new("enter", Load, Some(path_input::CONTEXT)),
    ]);
    path_input::bind_keys(cx);
    act::bind_keys(cx);
    tree::bind_keys(cx);
    preview::bind_keys(cx);
}

/// Everything that reads files or arguments happens here, before the UI runs.
fn startup() -> Result<(Config, Option<ProxyConfig>, String), String> {
    let mut args = std::env::args().skip(1);
    let path = query::depot_path(&args.next().unwrap_or_else(|| "//...".into()))?;
    if args.next().is_some() {
        return Err("usage: forcecraft-gpui [//depot/path/...]".into());
    }
    let cwd = std::env::current_dir().map_err(|e| format!("current directory: {e}"))?;
    let settings = forcecraft_client::config::load_settings(&cwd);
    let (cfg, proxy) = query::connection(&settings)?;
    Ok((Connection::of(&cfg).config(&cfg)?, proxy, path))
}

fn main() {
    let (cfg, proxy, path) = startup().unwrap_or_else(|error| {
        eprintln!("forcecraft-gpui: {error}");
        std::process::exit(2);
    });
    let history = forcecraft_client::net::home_file(".forcecraft_connections");
    let theme_file = forcecraft_client::net::home_file(".forcecraft_gpui_theme");
    gpui_platform::application().run(move |cx| {
        bind_keys(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1000.), px(680.)),
                cx,
            ))),
            window_min_size: Some(size(px(860.), px(400.))),
            titlebar: Some(TitlebarOptions {
                title: Some("ForceCraft (GPUI preview)".into()),
                ..Default::default()
            }),
            app_id: Some("forcecraft-gpui".into()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let browser = cx.new(|cx| {
                let mut browser = Browser::new(cfg, proxy, path, window, cx);
                browser.history = history;
                browser.sync_history(None, cx);
                browser.theme = Theme::load(&theme_file);
                browser.theme_file = theme_file;
                browser.theme.apply(window.appearance(), cx);
                cx.observe_window_appearance(window, |browser, window, cx| {
                    browser.theme.apply(window.appearance(), cx);
                })
                .detach();
                browser
            });
            let asked = browser.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                asked
                    .update(cx, |browser, cx| browser.may_close(cx))
                    .unwrap_or(true)
            });
            browser
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext};
    use query::tests::{file, send, serve, test_config};

    /// From a new window: past the one connection, its history button, the tree, its
    /// three fields, the workspace search and its editor.
    const TO_PATH: &str = "tab tab tab tab tab tab tab tab tab";

    #[gpui::test]
    fn a_click_loads_and_only_visible_rows_are_built(cx: &mut TestAppContext) {
        let (port, server) = serve(|_, stream| (0..1000).for_each(|ix| send(stream, &file(ix))));
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//...".into(), window, cx)
        });
        // Opening the window must not contact the server.
        view.read_with(cx, |this, _| assert!(this.running.is_none()));

        let button = cx.debug_bounds("load").unwrap().center();
        cx.simulate_click(button, Modifiers::default());
        cx.run_until_parked();
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1000 files");
            assert!(this.running.is_none() && !this.failed);
        });
        assert!(cx.debug_bounds("row-0").is_some());
        assert!(cx.debug_bounds("row-999").is_none());

        cx.simulate_keystrokes("pagedown");
        assert!(cx.debug_bounds("row-0").is_none());
        cx.simulate_keystrokes("pageup");
        assert!(cx.debug_bounds("row-0").is_some());
        cx.simulate_keystrokes("end");
        assert!(cx.debug_bounds("row-999").is_some());
        assert!(cx.debug_bounds("row-0").is_none());
    }

    #[gpui::test]
    fn escape_cancels_and_the_window_can_load_again(cx: &mut TestAppContext) {
        let (port, server) = serve(|_, stream| send(stream, &file(0)));
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//...".into(), window, cx)
        });
        view.update(cx, |this, cx| {
            this.load(cx);
            this.cancel(cx);
            // The slot stays taken until the worker has returned.
            this.load(cx);
            assert!(this.running.as_ref().unwrap().is_cancelled());
        });
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, CANCELLED);
            assert!(this.running.is_none() && !this.failed);
        });

        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        server.join().unwrap();
        view.read_with(cx, |this, _| assert_eq!(this.status, "1 file"));
    }

    #[gpui::test]
    fn an_edited_path_loads_only_on_enter(cx: &mut TestAppContext) {
        let (port, server) = serve(|command, stream| {
            assert_eq!(command.args()[2], b"//depot/main/...");
            send(stream, &file(0));
        });
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        cx.simulate_keystrokes(TO_PATH);
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("main/...");
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        for part in ["Depot path", "main/..."] {
            assert!(tree.contains(part), "{part} missing from {tree}");
        }

        // Not a depot path: refused here, without a connection.
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |this, _| {
            assert!(this.failed && this.running.is_none());
        });
        cx.simulate_keystrokes("home");
        cx.simulate_input("//depot/");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, PATH_CHANGED);
            assert!(!this.failed && this.running.is_none());
        });

        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file");
            assert_eq!(this.listed.as_deref(), Some("//depot/main/..."));
        });

        // Rows on screen keep the path they came from; tab moves to the button.
        cx.simulate_keystrokes("end backspace tab x");
        view.read_with(cx, |this, cx| {
            assert_eq!(this.path.read(cx).text(), "//depot/main/..");
            assert_eq!(this.listed.as_deref(), Some("//depot/main/..."));
            assert_eq!(this.listing.rows.len(), 1);
        });
    }

    #[gpui::test]
    fn an_edit_drops_the_result_of_the_old_path(cx: &mut TestAppContext) {
        let (port, server) = serve(|command, stream| {
            assert_eq!(command.args()[2], b"//...x");
            send(stream, &file(0));
        });
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//...".into(), window, cx)
        });
        cx.simulate_keystrokes(TO_PATH);
        // A worker that finished, but whose result has not been delivered yet.
        view.update(cx, |this, _| this.running = Some(CancelToken::new()));
        // Moving the caret is not an edit.
        cx.simulate_keystrokes("left end");
        view.read_with(cx, |this, _| {
            assert!(!this.running.as_ref().unwrap().is_cancelled());
        });
        cx.simulate_input("x");
        view.update(cx, |this, cx| {
            assert!(this.running.as_ref().unwrap().is_cancelled());
            // The slot is still taken, so nothing new can start.
            this.load(cx);
            assert!(this.running.as_ref().unwrap().is_cancelled());
            let late = Listing {
                truncated: true,
                ..Listing::default()
            };
            this.finish(Ok(late), cx);
            assert_eq!(this.status, PATH_CHANGED);
            assert!(this.running.is_none() && !this.listing.truncated);
        });

        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        server.join().unwrap();
        view.read_with(cx, |this, _| assert_eq!(this.status, "1 file"));
    }

    #[gpui::test]
    fn connections_are_edited_and_switched_without_mixing_rows(cx: &mut TestAppContext) {
        let reply = |user: &'static str, workspace: &'static str, ix| {
            serve(move |command, stream| {
                assert_eq!(command.get_str("user"), Some(user));
                assert_eq!(command.get_str("client"), Some(workspace));
                send(stream, &file(ix));
            })
        };
        let (first, first_server) = reply("ann", "ann-dev", 1);
        let (second, second_server) = reply("bob", "bob-dev", 2);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(first);
            (cfg.user, cfg.client) = ("ann".into(), "ann-dev".into());
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        first_server.join().unwrap();
        assert!(cx.debug_bounds("row-0").is_some());

        // The first edited character already drops the rows of the old identity.
        cx.simulate_keystrokes("tab tab tab tab end x");
        assert!(cx.debug_bounds("row-0").is_none());
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, CONNECTION_CHANGED);
            assert!(this.running.is_none() && this.listing.rows.is_empty());
        });
        // Refused without a connection, and the message names the field.
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |this, _| {
            assert!(this.failed && this.running.is_none(), "{}", this.status);
        });

        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input(&format!("127.0.0.1:{second}"));
        cx.simulate_keystrokes("tab ctrl-a");
        cx.simulate_input("bob");
        cx.simulate_keystrokes("tab ctrl-a");
        cx.simulate_input("bad name");
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |this, _| {
            assert!(this.failed && this.running.is_none());
            assert!(this.status.starts_with("Workspace:"), "{}", this.status);
        });
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("bob-dev");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        second_server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert_eq!(this.listing.rows[0].path, "//depot/2.txt");
            assert_eq!(this.known.len(), 2);
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        for part in ["Switch to workspace ann-dev, ann on", "Server", "bob-dev"] {
            assert!(tree.contains(part), "{part} missing from {tree}");
        }

        // Choosing the current connection keeps its rows; another clears them.
        let click = |ix: &'static str, cx: &mut gpui::VisualTestContext| {
            let item = cx.debug_bounds(ix).unwrap().center();
            cx.simulate_click(item, Modifiers::default());
        };
        click("connection-1", cx);
        assert!(cx.debug_bounds("row-0").is_some());
        click("connection-0", cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.fields.read(cx), this.known[0]);
            assert_eq!(this.status, CONNECTION_CHANGED);
            // Nothing is requested until the user asks.
            assert!(this.running.is_none() && this.listing.rows.is_empty());
        });
    }

    #[gpui::test]
    fn found_workspaces_fill_the_field_and_go_with_their_user(cx: &mut TestAppContext) {
        let (port, server) = serve(|command, stream| {
            assert_eq!(command.func(), Some("user-clients"));
            assert_eq!(command.args()[2..], [&b"-u"[..], b"ann"]);
            for name in ["ann-dev", "ann-rel"] {
                let row = query::tests::message(&[
                    ("code0", "352327909"),
                    ("fmt0", "%domainType% %domainName%"),
                    ("domainName", name),
                    ("func", "client-Message"),
                ]);
                send(stream, &row);
            }
        });
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.user = "ann".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        // Works while the workspace is still unknown.
        cx.simulate_keystrokes("tab tab tab tab tab tab ctrl-a backspace");
        let find = cx.debug_bounds("find-workspaces").unwrap().center();
        cx.simulate_click(find, Modifiers::default());
        cx.run_until_parked();
        server.join().unwrap();
        view.read_with(cx, |this, _| assert_eq!(this.status, "2 workspaces"));
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("Use workspace ann-rel"), "{tree}");

        let second = cx.debug_bounds("found-1").unwrap().center();
        cx.simulate_click(second, Modifiers::default());
        cx.run_until_parked();
        view.read_with(cx, |this, cx| {
            assert_eq!(this.fields.read(cx).workspace, "ann-rel");
            assert!(this.found.is_some() && this.running.is_none());
        });
        view.update_in(cx, |this, window, cx| {
            let user = this.fields.user.clone();
            user.update(cx, |user, cx| user.set_text("bob", window, cx));
        });
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert!(this.found.is_none()));
    }

    #[gpui::test]
    fn the_tree_opens_folders_and_lists_only_their_files(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let folders = |asked: &'static str, names: &'static [&'static str]| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-dirs"));
                assert_eq!(command.args(), [asked.as_bytes()]);
                for name in names {
                    let row = [
                        ("code0", "285219025"),
                        ("fmt0", "%dirName%"),
                        ("dirName", name),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let (port, server) = serve_all(vec![
            folders("//*", &["//depot"]),
            folders("//depot/*", &["//depot/a", "//depot/b"]),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-files"));
                assert_eq!(command.args()[2], b"//depot/b/*");
                for path in ["//depot/b/1.txt", "//depot/b/deep/2.txt"] {
                    let row = [
                        ("code0", "352327915"),
                        ("fmt0", "%depotFile%"),
                        ("depotFile", path),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            }),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        cx.simulate_keystrokes("tab tab tab right");
        cx.run_until_parked();
        cx.simulate_keystrokes("right right");
        cx.run_until_parked();
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        for part in ["Depot folders", "Depots", "depot"] {
            assert!(tree.contains(part), "{part} missing from {tree}");
        }
        cx.simulate_keystrokes("end enter");
        cx.run_until_parked();
        server.join().unwrap();
        view.read_with(cx, |this, cx| {
            assert_eq!(this.status, "1 file");
            assert_eq!(this.path.read(cx).text(), "//depot/b/*");
            assert_eq!(this.listing.rows[0].path, "//depot/b/1.txt");
        });

        // Closing needs no server; another user sees nothing of this tree.
        assert!(cx.debug_bounds("folder-3").is_some());
        let toggle = cx.debug_bounds("toggle-1").unwrap().center();
        cx.simulate_click(toggle, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("folder-1").is_some() && cx.debug_bounds("folder-2").is_none());
        view.update_in(cx, |this, window, cx| {
            let user = this.fields.user.clone();
            user.update(cx, |user, cx| user.set_text("bob", window, cx));
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("folder-0").is_some() && cx.debug_bounds("folder-1").is_none());
    }

    #[gpui::test]
    fn a_chosen_file_is_shown_and_goes_with_its_rows(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let text = |stream: &mut std::net::TcpStream, data: &str| {
            send(
                stream,
                &message(&[("data", data), ("func", "client-OutputText")]),
            );
        };
        let list =
            || -> Reply { Box::new(|_, stream| (0..9).for_each(|ix| send(stream, &file(ix)))) };
        let (port, server) = serve_all(vec![
            list(),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-print"));
                assert_eq!(command.args(), [&b"-q"[..], b"//depot/2.txt#3"]);
                (0..500).for_each(|ix| text(stream, &format!("line {ix}\n")));
            }),
            Box::new(move |_, stream| text(stream, "\0binary")),
            // The server goes away in the middle of an answer.
            Box::new(move |_, stream| {
                text(stream, "half");
                stream.shutdown(std::net::Shutdown::Both).unwrap();
            }),
            // Asking again simply uses a new connection.
            Box::new(move |_, stream| text(stream, "whole")),
            list(),
            list(),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        cx.simulate_keystrokes(TO_PATH);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        // Past the button, into the list.
        cx.simulate_keystrokes("tab tab tab tab tab tab tab tab down down enter");
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "//depot/2.txt#3, 500 lines");
        });
        assert!(cx.debug_bounds("line-0").is_some() && cx.debug_bounds("line-499").is_none());
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(
            tree.contains("//depot/2.txt#3") && tree.contains("line 0"),
            "{tree}"
        );

        // The file actions and the close button come first, then the text.
        cx.simulate_keystrokes("tab tab tab tab tab tab tab tab tab end");
        assert!(cx.debug_bounds("line-499").is_some() && cx.debug_bounds("line-0").is_none());
        assert!(cx.debug_bounds("row-2").is_some());
        cx.simulate_keystrokes("home down");
        assert!(cx.debug_bounds("line-0").is_none() && cx.debug_bounds("line-1").is_some());
        cx.simulate_keystrokes("escape");
        assert!(cx.debug_bounds("preview-text").is_none());

        for (status, failed) in [
            ("This file is not text", true),
            ("", true),
            ("//depot/2.txt#3, 1 line", false),
        ] {
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            view.read_with(cx, |this, _| {
                assert!(this.status.starts_with(status), "{}", this.status);
                assert_eq!(
                    (this.failed, this.preview.is_none()),
                    (failed, failed),
                    "{}",
                    this.status
                );
            });
        }
        // The text has the keyboard when the list is loaded again and it goes.
        cx.simulate_keystrokes("tab tab tab tab tab tab tab tab ctrl-r");
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert!(this.preview.is_none()));
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert!(this.preview.is_none() && this.cursor == 0 && this.listing.rows.len() == 9);
        });
    }

    #[gpui::test]
    fn a_history_takes_the_place_of_the_files_until_it_is_closed(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let print = |spec: &'static str, data: &'static str| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.args()[1], spec.as_bytes());
                let text = [("data", data), ("func", "client-OutputText")];
                send(stream, &message(&text));
            })
        };
        let (port, server) = serve_all(vec![
            Box::new(|_, stream| (0..9).for_each(|ix| send(stream, &file(ix)))),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-filelog"));
                let max = (query::MAX_ROWS + 1).to_string();
                assert_eq!(
                    command.args(),
                    [&b"-m"[..], max.as_bytes(), b"//depot/2.txt"]
                );
                let revisions = [
                    ("#3", "delete", "change 9"),
                    ("#2", "edit", "change 7"),
                    ("#1", "add", "change 6"),
                ];
                for (rev, action, change) in revisions {
                    let row = [
                        ("code0", "402725097"),
                        ("fmt0", "%depotRev%"),
                        ("depotRev", rev),
                        ("action", action),
                        ("change", change),
                        ("date", "2026/12/31"),
                        ("user", "ann"),
                        ("client", "ws"),
                        ("description", " 'why'"),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            }),
            Box::new(|command, stream| {
                assert_eq!(command.args()[1], b"//depot/2.txt#2");
                let text = [("data", "old\n"), ("func", "client-OutputText")];
                send(stream, &message(&text));
            }),
            print("//depot/2.txt#1", "old\n"),
            print("//depot/2.txt#2", "new\n"),
            print("//depot/2.txt#2", "new\n"),
            print("//depot/2.txt#1", "old\n"),
            print("//depot/2.txt#1", "one\n"),
            print("//depot/2.txt#2", "two\n"),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-annotate"));
                assert_eq!(
                    command.args(),
                    [&b"-q"[..], b"-i", b"-u", b"//depot/2.txt#1"]
                );
                let text = [
                    ("data", "9: ann 2026/12/31 one\n10: bo 2026/12/31 two\n"),
                    ("func", "client-OutputText"),
                ];
                send(stream, &message(&text));
            }),
            // A refused history leaves the files alone.
            Box::new(|_, stream| {
                let row = [
                    ("code0", "822220069"),
                    ("fmt0", "no such file(s)."),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            }),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        view.update(cx, |this, _| this.cursor = 2);
        cx.run_until_parked();
        let press = |cx: &mut gpui::VisualTestContext, name: &'static str| {
            let at = cx.debug_bounds(name).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        press(cx, "history");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "3 revisions");
            assert_eq!((this.listing.rows.len(), this.cursor), (3, 0));
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        for part in [
            "#2, edit, change 7, 2026/12/31, ann@ws: why",
            "Back to files",
        ] {
            assert!(tree.contains(part), "{part} missing from {tree}");
        }
        // The actions of the newest revision are not on offer for an old one.
        assert!(cx.debug_bounds("act").is_none() && cx.debug_bounds("delete").is_none());

        // The list has the keyboard. A deleted revision has no text.
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |this, _| {
            assert!(this.failed && this.running.is_none(), "{}", this.status)
        });
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "//depot/2.txt#2, 1 line")
        });

        // A revision against the one before it; a deleted one is empty.
        press(cx, "compare");
        view.read_with(cx, |this, _| {
            let said = "//depot/2.txt#2 against #1: lines added 1, removed 1";
            assert_eq!(this.status, said);
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("-old") && tree.contains("+new"), "{tree}");
        view.update(cx, |this, _| this.cursor = 0);
        press(cx, "compare");
        view.read_with(cx, |this, _| {
            let said = "//depot/2.txt#3 against #2: lines added 0, removed 1";
            assert_eq!(this.status, said);
        });
        view.update(cx, |this, _| this.cursor = 2);
        press(cx, "compare");
        view.read_with(cx, |this, _| {
            let said = "//depot/2.txt#1, the first revision: lines added 1, removed 0";
            assert_eq!(this.status, said);
        });

        // Any two, the older one first whichever was marked.
        assert!(cx.debug_bounds("compare-marked").is_none());
        view.update(cx, |this, _| this.cursor = 1);
        press(cx, "mark");
        view.update(cx, |this, _| this.cursor = 2);
        press(cx, "compare-marked");
        view.read_with(cx, |this, _| {
            let said = "//depot/2.txt#2 against #1: lines added 1, removed 1";
            assert_eq!(this.status, said);
        });
        press(cx, "authors");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "//depot/2.txt#1 with authors, 2 lines");
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("10  bo   2026/12/31  two"), "{tree}");

        // First the text goes, then the history.
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |this, _| {
            assert!(!this.behind.is_empty() && this.preview.is_none());
        });
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |this, _| {
            assert!(this.behind.is_empty() && this.preview.is_none());
            assert_eq!((this.listing.rows.len(), this.cursor), (9, 2));
        });
        press(cx, "history");
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert!(this.failed && this.behind.is_empty(), "{}", this.status);
            assert_eq!((this.listing.rows.len(), this.cursor), (9, 2));
        });
    }

    #[gpui::test]
    fn open_files_are_shown_under_their_changelist(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let changes =
            |status: &'static str, texts: &'static [(&'static str, &'static str)]| -> Reply {
                Box::new(move |command, stream| {
                    assert_eq!(command.func(), Some("user-changes"));
                    assert_eq!(
                        command.args()[..4],
                        [&b"-s"[..], status.as_bytes(), b"-c", b"ws"]
                    );
                    for (change, description) in texts {
                        let row = [
                            ("code0", "352327887"),
                            ("fmt0", "%change%%description%"),
                            ("change", change),
                            ("description", description),
                            ("func", "client-Message"),
                        ];
                        send(stream, &message(&row));
                    }
                })
            };
        let (port, server) = serve_all(vec![
            changes("pending", &[("Change 7", " 'fix'")]),
            changes("shelved", &[]),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-opened"));
                for (path, action, change) in [
                    ("//depot/a", "edit", "change 7"),
                    ("//depot/b", "add", "default change"),
                ] {
                    let row = [
                        ("code0", "352327982"),
                        ("fmt0", "%depotFile%"),
                        ("depotFile", path),
                        ("workRev", "#4"),
                        ("action", action),
                        ("change", change),
                        ("type", "text"),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            }),
            Box::new(|command, stream| {
                assert_eq!(command.args()[1], b"//depot/a#4");
                let text = [("data", "old\n"), ("func", "client-OutputText")];
                send(stream, &message(&text));
            }),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let button = cx.debug_bounds("open-files").unwrap().center();
        cx.simulate_click(button, Modifiers::default());
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "2 open files");
            let rows: Vec<_> = this
                .listing
                .rows
                .iter()
                .map(|row| row.path.as_str())
                .collect();
            let shown = [
                "Default changelist",
                "//depot/b",
                "Changelist 7: fix",
                "//depot/a",
            ];
            assert_eq!(rows, shown);
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("Changelist 7: fix, 1 file"), "{tree}");

        // Neither a changelist nor a new file has text on the server.
        cx.simulate_keystrokes("tab tab tab tab tab tab enter down enter");
        view.read_with(cx, |this, _| {
            assert!(this.failed && this.running.is_none(), "{}", this.status);
        });
        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "//depot/a#4 without your edits, 1 line");
        });
    }

    #[gpui::test]
    fn a_changelist_is_submitted_after_a_question(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-submit-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let root = base.to_str().unwrap().to_string();
        let workspace = |root: &str| -> Reply {
            let form = format!("Client:\tws\n\nUpdate:\t2026/12/30\n\nRoot:\t{root}\n");
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        // What the server says is open, in the three questions one list takes.
        let open = |paths: &'static [&'static str]| -> Vec<Reply> {
            vec![
                Box::new(|_, _| ()),
                Box::new(|_, _| ()),
                Box::new(move |command, stream| {
                    assert_eq!(command.func(), Some("user-opened"));
                    for path in paths {
                        let fields = [
                            ("depotFile", *path),
                            ("action", "edit"),
                            ("change", "default"),
                            ("func", "client-FstatInfo"),
                        ];
                        send(stream, &message(&fields));
                    }
                }),
            ]
        };
        let submit = |code: &'static str, text: &'static str| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-submit"));
                assert_eq!(command.args(), [&b"-d"[..], b"fix"]);
                let said = [("code0", code), ("fmt0", text), ("func", "client-Message")];
                send(stream, &message(&said));
            })
        };
        const BOTH: &[&str] = &["//depot/a", "//depot/b"];
        let mut replies = open(BOTH);
        replies.push(workspace(&root));
        // Someone opened more meanwhile.
        replies.push(workspace(&root));
        replies.extend(open(&["//depot/a", "//depot/b", "//depot/c"]));
        replies.extend(open(BOTH));
        replies.push(workspace(&root));
        replies.extend(open(BOTH));
        replies.push(submit("805379471", "Not today."));
        replies.extend(open(BOTH));
        replies.push(workspace(&root));
        replies.extend(open(BOTH));
        replies.push(submit("285219968", "Change 5 submitted."));
        replies.extend(open(&[]));
        let (port, server) = serve_all(replies);

        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.contains(text), "{}", this.status);
                assert_eq!((this.failed, this.acting), (failed, false));
            });
        };
        click("open-files", cx);
        click("submit", cx);
        says("Enter a description first", true, cx);

        click("description", cx);
        cx.simulate_input("fix");
        cx.simulate_keystrokes("ctrl-enter");
        says("Submit 2 files of Default changelist?", false, cx);
        // A held key does not answer, and an edit takes the question back.
        cx.simulate_keystrokes("ctrl-enter");
        says("Submit 2 files", false, cx);
        cx.simulate_input("x");
        says("Not submitted yet", false, cx);
        cx.simulate_keystrokes("backspace ctrl-enter");
        click("submit", cx);
        says("The server says this workspace is in", false, cx);
        click("act", cx);
        says("Other files are open by now", true, cx);

        click("submit", cx);
        click("submit", cx);
        says("Not today. Nothing submitted", true, cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.description.read(cx).text(), "fix");
        });
        click("submit", cx);
        click("submit", cx);
        says("Change 5 submitted.", false, cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.description.read(cx).text(), "");
        });
        server.join().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn a_file_is_taken_to_the_changelist_that_is_chosen_next(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let open = |change: &'static str| -> Vec<Reply> {
            vec![
                Box::new(|_, stream| {
                    let fields = [
                        ("code0", "352327887"),
                        ("fmt0", "%change%%description%"),
                        ("change", "Change 7"),
                        ("description", "fix"),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&fields));
                }),
                Box::new(|_, _| ()),
                Box::new(move |_, stream| {
                    let fields = [
                        ("depotFile", "//depot/a"),
                        ("action", "edit"),
                        ("change", change),
                        ("func", "client-FstatInfo"),
                    ];
                    send(stream, &message(&fields));
                }),
            ]
        };
        let mut replies = open("default");
        // Goes without the question about the folder: no file is touched.
        replies.push(Box::new(|command, stream| {
            assert_eq!(command.func(), Some("user-reopen"));
            assert_eq!(command.args(), [&b"-c"[..], b"7", b"//depot/a"]);
            let text = "//depot/a#1 - reopened; change 7";
            let said = [
                ("code0", "318773544"),
                ("fmt0", text),
                ("func", "client-Message"),
            ];
            send(stream, &message(&said));
        }));
        replies.extend(open("change 7"));
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.contains(text), "{}", this.status);
                assert_eq!((this.failed, this.acting), (failed, false));
            });
        };
        click("open-files", cx);
        // Row 0 is the default changelist, row 1 its file, row 2 changelist 7.
        for (id, reason) in [
            ("move", "Choose a file first"),
            ("change-new", "Enter a description first"),
            ("change-text", "Enter a description first"),
            ("change-delete", "Choose a numbered changelist first"),
        ] {
            click(id, cx);
            says(reason, true, cx);
        }
        click("row-1", cx);
        click("move", cx);
        says("Choose a changelist for //depot/a", false, cx);
        cx.simulate_keystrokes("escape");
        says("Not moved", false, cx);
        click("move", cx);
        click("row-2", cx);
        click("move", cx);
        says("reopened; change 7", false, cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.listing.rows[2].change, "change 7");
            assert!(this.moving.is_none() && this.listing.rows[1].kind == Kind::Change);
        });
        server.join().unwrap();
        click("change-delete", cx);
        says("This changelist has open files", true, cx);
    }

    #[gpui::test]
    fn a_long_description_is_read_before_it_is_changed(cx: &mut TestAppContext) {
        use forcecraft_client::protocol::decode;
        use query::tests::{message, serve_all, Reply};
        let list = || -> Vec<Reply> {
            vec![
                Box::new(|_, stream| {
                    for change in ["Change 7", "Change 8"] {
                        let fields = [
                            ("code0", "352327887"),
                            ("fmt0", "%change%%description%"),
                            ("change", change),
                            ("description", "one"),
                            ("func", "client-Message"),
                        ];
                        send(stream, &message(&fields));
                    }
                }),
                Box::new(|_, _| ()),
                Box::new(|_, _| ()),
            ]
        };
        let form = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.args(), [&b"-o"[..], b"7"]);
                let form = "Change:\t7\n\nStatus:\tpending\n\nDescription:\n\tone\n\t\n\t  two\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let mut replies = list();
        replies.push(form());
        replies.push(form());
        replies.push(Box::new(|_, stream| {
            let ask = [
                ("confirm", "dm-UpdateChangeSpec"),
                ("func", "client-InputData"),
            ];
            send(stream, &message(&ask));
            let sent = decode(stream).unwrap().unwrap();
            let text = sent.get_str("data").unwrap();
            assert!(text.contains("\tone\n\t\n\t  two\n\tthree\n"), "{text}");
            let said = [
                ("code0", "318773448"),
                ("fmt0", "Change 7 updated."),
                ("func", "client-Message"),
            ];
            send(stream, &message(&said));
        }));
        replies.extend(list());
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-into-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("new"), "new").unwrap();
        let root = format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n", base.display());
        for _ in 0..2 {
            let root = root.clone();
            replies.push(Box::new(move |_, stream| {
                let fields = [("data", &*root), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }));
        }
        replies.push(Box::new(|command, stream| {
            assert_eq!(command.args(), [&b"-c"[..], b"7", b"./new"]);
            let said = [
                ("code0", "318773544"),
                ("fmt0", "//depot/new#1 - opened for add"),
                ("func", "client-Message"),
            ];
            send(stream, &message(&said));
        }));
        replies.extend(list());
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.contains(text), "{}", this.status);
                assert_eq!((this.failed, this.acting), (failed, false));
            });
        };
        let row = |change: &str, cx: &mut gpui::VisualTestContext| {
            view.update(cx, |this, cx| {
                let rows = &this.listing.rows;
                this.cursor = rows.iter().position(|row| row.change == change).unwrap();
                cx.notify();
            });
            cx.run_until_parked();
        };
        click("open-files", cx);
        row("change 7", cx);
        // What the user wrote is not replaced.
        click("description", cx);
        cx.simulate_input("x");
        click("change-read", cx);
        says("Save or empty the description field first", true, cx);
        click("description", cx);
        cx.simulate_keystrokes("backspace");
        click("change-read", cx);
        says("then press Save description", false, cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.description.read(cx).text(), "one\n\n  two");
        });
        // It never lands on another changelist.
        row("change 8", cx);
        click("change-text", cx);
        says("the description of changelist 7", true, cx);
        row("change 7", cx);
        let field = view.read_with(cx, |this, _| this.description.clone());
        cx.update(|window, cx| {
            let focus = field.read(cx).focus().clone();
            window.focus(&focus, cx)
        });
        cx.simulate_keystrokes("ctrl-a right enter");
        cx.simulate_input("three");
        click("change-text", cx);
        says("Description of changelist 7 saved", false, cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.description.read(cx).text(), "");
            assert!(this.read.is_none());
        });

        // New files go where the user is.
        row("change 7", cx);
        click("add", cx);
        cx.simulate_path_prompt_response(|_| Some(vec![base.join("new")]));
        cx.run_until_parked();
        click("act", cx);
        says("1 file opened for add", false, cx);
        std::fs::remove_dir_all(&base).unwrap();
        server.join().unwrap();
    }

    #[gpui::test]
    fn a_folder_is_integrated_after_a_look_at_the_plan(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-from-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let form = format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n", base.display());
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |_, stream| {
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let integrate = |args: Vec<&'static str>| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-integrate"));
                let args: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(command.args(), args);
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", "//new/7.txt#1 - branch/sync from //depot/7.txt#3"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let (port, server) = serve_all(vec![
            Box::new(|_, stream| send(stream, &file(7))),
            workspace(),
            workspace(),
            integrate(vec!["-n", "//depot/...", "//new/..."]),
            workspace(),
            integrate(vec!["-n", "//depot/...", "//newer/..."]),
            workspace(),
            integrate(vec!["//depot/...", "//newer/..."]),
            Box::new(|command, _| assert_eq!(command.func(), Some("user-changes"))),
            Box::new(|_, _| ()),
        ]);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.contains(text), "{}", this.status);
                assert_eq!((this.failed, this.acting), (failed, false));
            });
        };
        let target = |to: &'static str, cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |this, window, cx| {
                let path = this.path.clone();
                path.update(cx, |path, cx| path.set_text(to, window, cx));
            });
            cx.run_until_parked();
        };
        click("load", cx);
        click("integrate-all", cx);
        says("Put the target of //depot/...", false, cx);
        click("integrate-here", cx);
        says("Put another file or folder", true, cx);
        target("//new", cx);
        click("integrate-here", cx);
        says("The server says this workspace is in", false, cx);
        click("act", cx);
        says("1 file new. Integrate into //new/...?", false, cx);
        assert!(cx.debug_bounds("line-0").is_some());
        // Another target gets a look of its own.
        target("//newer/*", cx);
        click("integrate-here", cx);
        says("1 file new. Integrate into //newer/...?", false, cx);
        click("integrate-here", cx);
        says("1 file new. Look at the open files", false, cx);
        view.read_with(cx, |this, _| {
            assert!(this.listed.is_none() && this.from.is_none() && this.preview.is_none());
        });
        server.join().unwrap();
        std::fs::remove_dir(&base).unwrap();
    }

    #[gpui::test]
    fn the_changelist_of_one_user_is_undone_after_a_look(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-undo-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let form = format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n", base.display());
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |_, stream| {
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let undo = |args: Vec<&'static str>| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-undo"));
                let args: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(command.args(), args);
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", "//depot/7.txt#3 - opened for integrate"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let changes = |whose: &'static [&'static str]| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-changes"));
                let args = command.args();
                let whose: Vec<_> = whose.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(args[5..args.len() - 1], whose);
                for number in ["Change 9", "Change 7"] {
                    let row = [
                        ("code0", "352327886"),
                        ("fmt0", "%change% by %user%"),
                        ("change", number),
                        ("user", "bob"),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let (port, server) = serve_all(vec![
            changes(&[]),
            changes(&["-u", "bob"]),
            workspace(),
            workspace(),
            undo(vec!["-n", "//...@=9"]),
            workspace(),
            undo(vec!["-n", "//...@=7"]),
            workspace(),
            undo(vec!["//...@=7"]),
            Box::new(|command, _| assert_eq!(command.func(), Some("user-changes"))),
            Box::new(|_, _| ()),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.contains(text), "{}", this.status);
                assert!(!this.failed && !this.acting);
            });
        };
        click("submitted", cx);
        view.update_in(cx, |this, window, cx| {
            this.whose
                .update(cx, |field, cx| field.set_text("bob", window, cx));
            let focus = this.whose.read(cx).focus().clone();
            window.focus(&focus, cx);
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        says("2 changelists", cx);
        click("undo", cx);
        says("The server says this workspace is in", cx);
        click("undo", cx);
        says("1 file changed back. Undo changelist 9 here?", cx);
        // Another one gets a look of its own.
        view.update(cx, |this, _| this.cursor = 1);
        click("undo", cx);
        says("1 file changed back. Undo changelist 7 here?", cx);
        assert!(cx.debug_bounds("line-0").is_some());
        click("undo", cx);
        says("Changelist 7 undone here: 1 file changed back", cx);
        view.read_with(cx, |this, _| assert!(this.listed.is_none()));
        server.join().unwrap();
        std::fs::remove_dir(&base).unwrap();
    }

    #[gpui::test]
    fn a_workspace_moves_to_a_stream_after_a_question(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let form = |stream: &'static str| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.args(), [&b"-o"[..], b"ws"]);
                let form =
                    format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/w\n\nStream:\t{stream}\n");
                let fields = [("data", form.as_str()), ("func", "client-OutputData")];
                send(out, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-streams"));
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(out, &message(&row));
                }
            })
        };
        let switch = |code: &'static str, said: &'static str| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some("user-client"));
                assert_eq!(command.args(), [&b"-s"[..], b"-S", b"//st/dev"]);
                let fields = [("code0", code), ("fmt0", said), ("func", "client-Message")];
                send(out, &message(&fields));
            })
        };
        let (port, server) = serve_all(vec![
            form("//st/main"),
            list(),
            switch(
                "822220069",
                "Client 'ws' has files opened; use -f to force switch.",
            ),
            form("//st/main"),
            list(),
            switch("301996258", "Client ws switched."),
            form("//st/dev"),
            list(),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        press(cx, "streams");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "2 streams");
            assert_eq!(this.listing.rows[1].change, "in use");
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(
            tree.contains("//st/main, mainline, parent none, in use"),
            "{tree}"
        );

        // The stream in use is no choice, and the first press only asks.
        press(cx, "row-1");
        press(cx, "switch-stream");
        view.read_with(cx, |this, _| assert!(this.ask.is_none() && !this.failed));
        press(cx, "row-0");
        press(cx, "switch-stream");
        view.read_with(cx, |this, _| {
            assert!(this.ask == Some(act::Ask::Switch) && this.status.contains("//st/dev?"));
        });
        press(cx, "switch-stream");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("revert them first"),
                "{}",
                this.status
            );
        });
        press(cx, "switch-stream");
        press(cx, "switch-stream");
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert!(
                !this.failed && this.status.starts_with("Client ws switched."),
                "{}",
                this.status
            );
            assert_eq!(this.listing.rows[0].change, "in use");
        });
    }

    #[gpui::test]
    fn files_go_into_a_label_and_come_back_from_it(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let list = |names: &'static [&'static str]| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some("user-labels"));
                for name in names {
                    let row = [
                        ("code0", "335550694"),
                        ("fmt0", "Label %domainName%"),
                        ("domainName", name),
                        ("updateDate", "2026/12/31"),
                        ("description", "ours "),
                        ("func", "client-Message"),
                    ];
                    send(out, &message(&row));
                }
            })
        };
        let tag = |label: &'static str, files: &'static str| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some("user-tag"));
                assert_eq!(command.args(), [b"-l", label.as_bytes(), files.as_bytes()]);
                let row = [
                    ("code0", "301996304"),
                    ("fmt0", "%depotFile%%haveRev% - added"),
                    ("depotFile", "//depot/main/7.txt"),
                    ("haveRev", "#3"),
                    ("func", "client-Message"),
                ];
                send(out, &message(&row));
            })
        };
        let files = |asked: &'static str| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.args().last(), Some(&asked.as_bytes()));
                send(out, &file(7));
            })
        };
        let form = || -> Reply {
            Box::new(|_, out| {
                let form = format!(
                    "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n",
                    std::env::temp_dir().display()
                );
                let fields = [("data", form.as_str()), ("func", "client-OutputData")];
                send(out, &message(&fields));
            })
        };
        let (port, server) = serve_all(vec![
            files("//depot/main/..."),
            list(&["rel"]),
            tag("new", "//depot/main/..."),
            list(&["new", "rel"]),
            form(),
            form(),
            // An empty label must not empty the workspace.
            Box::new(|command, _| {
                assert_eq!(command.args().last(), Some(&&b"//...@rel"[..]));
            }),
            files("//...@rel"),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/main/...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        press(cx, "label-all");
        view.update_in(cx, |this, window, cx| {
            assert_eq!(this.status, "1 label");
            assert_eq!(this.labelling.as_deref(), Some("//depot/main/..."));
            this.label
                .clone()
                .update(cx, |field, cx| field.set_text("new", window, cx));
        });
        press(cx, "tag");
        view.read_with(cx, |this, _| {
            assert!(this.status.starts_with("Make label new"), "{}", this.status);
        });
        press(cx, "tag");
        view.read_with(cx, |this, cx| {
            assert!(this.status.starts_with("1 file put"), "{}", this.status);
            assert!(this.labelling.is_none() && this.label.read(cx).text().is_empty());
        });

        press(cx, "row-1");
        press(cx, "label-get");
        view.read_with(cx, |this, _| assert!(this.ask == Some(act::Ask::GetLabel)));
        press(cx, "label-get");
        view.read_with(cx, |this, _| {
            assert!(matches!(this.ask, Some(act::Ask::Folder(..))))
        });
        press(cx, "label-get");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("holds no files"),
                "{}",
                this.status
            );
        });
        press(cx, "label-files");
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert_eq!(this.listed.as_deref(), Some("//...@rel"))
        });
    }

    #[gpui::test]
    fn text_and_names_are_searched_and_a_line_is_opened(cx: &mut TestAppContext) {
        use query::tests::{file, message, serve_all};
        let (port, server) = serve_all(vec![
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-grep"));
                let args = [
                    &b"-F"[..],
                    b"-i",
                    b"-n",
                    b"-e",
                    b"-a b",
                    b"//depot/x/...@lab",
                ];
                assert_eq!(command.args(), args);
                for line in ["2", "3"] {
                    let row = [
                        ("code0", "369105429"),
                        ("fmt0", "%depotFile%%depotRev%:%linenumber%:%linecontent%"),
                        ("depotFile", "//depot/x/y/a.txt"),
                        ("depotRev", "#4"),
                        ("linenumber", line),
                        ("linecontent", "\tone -a b"),
                        ("func", "client-Message"),
                    ];
                    send(out, &message(&row));
                }
            }),
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-print"));
                assert!(command.args().contains(&&b"//depot/x/y/a.txt#4"[..]));
                let text = [
                    ("data", "first\n\tone -a b\n"),
                    ("func", "client-OutputText"),
                ];
                send(out, &message(&text));
            }),
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-files"));
                let args = [&b"-e"[..], b"-m", b"5001", b"//depot/...7*"];
                assert_eq!(command.args(), args);
                send(out, &file(7));
                let mut deeper = file(8);
                deeper.fields.retain(|(key, _)| key != b"depotFile");
                deeper.put("depotFile", "//depot/7/other.txt");
                send(out, &deeper);
            }),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(
                test_config(port),
                None,
                "//depot/x/*@lab".into(),
                window,
                cx,
            )
        });
        cx.simulate_accessibility_activation();
        let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        cx.simulate_keystrokes("ctrl-f enter");
        view.update_in(cx, |this, window, cx| {
            assert!(this.failed, "{}", this.status);
            this.search
                .update(cx, |field, cx| field.set_text("-a b", window, cx));
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert_eq!(this.status, "2 lines in 1 file"));
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("a.txt, #4, line 2, one -a b"), "{tree}");
        press(cx, "row-0");
        view.update_in(cx, |this, window, cx| {
            assert_eq!(this.status, "//depot/x/y/a.txt#4, line 2");
            for (path, text) in [("//depot/x", "7"), ("//depot/...", "7#1")] {
                this.path
                    .update(cx, |field, cx| field.set_text(path, window, cx));
                this.search
                    .update(cx, |field, cx| field.set_text(text, window, cx));
                this.start_search(true, cx);
                assert!(this.failed && this.running.is_none(), "{path} {text}");
            }
            this.search
                .update(cx, |field, cx| field.set_text("7", window, cx));
        });
        press(cx, "search-names");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file");
            assert_eq!(this.listing.rows[0].path, "//depot/7.txt");
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn a_submitted_changelist_is_opened_down_to_its_differences(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all};
        let (port, server) = serve_all(vec![
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-changes"));
                let args = [
                    &b"-s"[..],
                    b"submitted",
                    b"-L",
                    b"-m",
                    b"5001",
                    b"//depot/x/...",
                ];
                assert_eq!(command.args(), args);
                for (number, text) in [("9", "later"), ("7", "one\n\ttwo")] {
                    let row = [
                        ("code0", "352327886"),
                        ("fmt0", "%change% on %date% by %user%@%client%%description%"),
                        ("change", &format!("Change {number}")),
                        ("date", "2026/12/31"),
                        ("user", "ann"),
                        ("client", "ws"),
                        ("description", &format!("\n\n\t{text}\n")),
                        ("func", "client-Message"),
                    ];
                    send(out, &message(&row));
                }
            }),
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-change"));
                assert_eq!(command.args(), [&b"-o"[..], b"7"]);
                let form =
                    "# help\nChange:\t7\n\nDate:\tnow\n\nClient:\tws\n\nUser:\tann\n\nStatus:\tsubmitted\n\nDescription:\n\tone\n\ttwo\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(out, &message(&fields));
            }),
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-files"));
                assert_eq!(command.args(), [&b"-m"[..], b"5001", b"//...@=7"]);
                (3..5).for_each(|ix| send(out, &file(ix)));
            }),
            Box::new(|command, out| {
                assert_eq!(command.args().last(), Some(&&b"//depot/4.txt#2"[..]));
                let text = [("data", "old\n"), ("func", "client-OutputText")];
                send(out, &message(&text));
            }),
            Box::new(|command, out| {
                assert_eq!(command.args().last(), Some(&&b"//depot/4.txt#3"[..]));
                let text = [("data", "new\n"), ("func", "client-OutputText")];
                send(out, &message(&text));
            }),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//depot/x/*".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |cx: &mut gpui::VisualTestContext, status: &str| {
            view.read_with(cx, |this, _| assert_eq!(this.status, status));
        };
        press(cx, "submitted");
        says(cx, "2 changelists");
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("7, one, ann, 2026/12/31"), "{tree}");
        press(cx, "row-1");
        says(cx, "Changelist 7, 4 lines");
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("ann@ws on now"), "{tree}");
        press(cx, "change-files");
        says(cx, "2 files in changelist 7");
        cx.simulate_keystrokes("down");
        press(cx, "compare");
        says(cx, "//depot/4.txt#3 against #2: lines added 1, removed 1");
        cx.simulate_keystrokes("escape escape");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Back at the changelists");
            assert_eq!((this.cursor, this.listing.rows.len()), (1, 2));
            assert!(this.behind.is_empty() && this.preview.is_none());
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn a_label_is_edited_emptied_and_deleted(cx: &mut TestAppContext) {
        use forcecraft_client::protocol::decode;
        use query::tests::{message, serve_all, Reply};
        let list = |names: &'static [&'static str]| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some("user-labels"));
                for name in names {
                    let row = [
                        ("code0", "335550694"),
                        ("fmt0", "Label %domainName%"),
                        ("domainName", name),
                        ("func", "client-Message"),
                    ];
                    send(out, &message(&row));
                }
            })
        };
        let form = |name: &'static str, update: &'static str, text: &'static str| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some("user-label"));
                assert_eq!(command.args(), [b"-o", name.as_bytes()]);
                let form = format!(
                    "# help\n\nLabel:\t{name}\n\n{update}Owner:\tann\n\nDescription:\n\t{text}\n\n\
                     Options:\tunlocked noautoreload\n\nView:\n\t//depot/...\n"
                );
                let fields = [("data", form.as_str()), ("func", "client-OutputData")];
                send(out, &message(&fields));
            })
        };
        const STORED: &str = "Update:\t2026/12/31\n\nAccess:\tnow\n\n";
        let said = |args: &'static [&'static str], error: bool, text: &'static str| -> Reply {
            Box::new(move |command, out| {
                let wanted: Vec<&[u8]> = args.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(command.args(), wanted);
                let code = if error { "822220069" } else { "301996260" };
                let row = [("code0", code), ("fmt0", text), ("func", "client-Message")];
                send(out, &message(&row));
            })
        };
        let saved = |parts: &'static [&'static str]| -> Reply {
            Box::new(move |_, out| {
                let ask = [
                    ("confirm", "dm-UpdateLabelSpec"),
                    ("func", "client-InputData"),
                ];
                send(out, &message(&ask));
                let sent = decode(out).unwrap().unwrap();
                let text = sent.get_str("data").unwrap();
                assert!(parts.iter().all(|part| text.contains(part)), "{text}");
                let said = [
                    ("code0", "285219082"),
                    ("fmt0", "Label saved."),
                    ("func", "client-Message"),
                ];
                send(out, &message(&said));
            })
        };
        let files = |some: bool| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.args().last(), Some(&&b"//...@rel"[..]));
                if some {
                    send(out, &file(7));
                }
            })
        };
        let (port, server) = serve_all(vec![
            list(&["rel"]),
            // A new one must not take the place of another.
            form("rel", STORED, "ours"),
            form("new", "", "Created by ann."),
            form("new", "", "Created by ann."),
            saved(&["Label:\tnew\n", "Created by ann."]),
            list(&["new", "rel"]),
            // Someone else was faster, then not.
            form("rel", STORED, "ours"),
            form("rel", STORED, "theirs"),
            list(&["new", "rel"]),
            // The one with another name.
            list(&["new", "rel"]),
            form("rel", "Update:\tlater\n\n", "ours"),
            saved(&["Options:\tlocked\n", "\n\tours too\n"]),
            list(&["new", "rel"]),
            said(&["-d", "rel"], true, "Label 'rel' is locked."),
            list(&["new", "rel"]),
            said(&["-d", "new"], false, "Label new deleted."),
            list(&["rel"]),
            files(true),
            said(
                &["-d", "-l", "rel", "//depot/7.txt"],
                false,
                "//depot/7.txt#3 - deleted",
            ),
            files(false),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//depot/...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("{id}"))
                .center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let name = |cx: &mut gpui::VisualTestContext, text: &str| {
            view.update_in(cx, |this, window, cx| {
                let field = this.label.clone();
                field.update(cx, |field, cx| field.set_text(text, window, cx));
            })
        };
        let write = |cx: &mut gpui::VisualTestContext, old: &str, new: &str| {
            view.update_in(cx, |this, window, cx| {
                let field = this.form.as_ref().expect(&this.status).text().clone();
                let text = field.read(cx).text().replace(old, new);
                field.update(cx, |field, cx| field.set_text(&text, window, cx));
            })
        };
        press(cx, "labels");
        press(cx, "label-new");
        view.read_with(cx, |this, _| assert!(this.failed && this.form.is_none()));
        name(cx, "rel");
        press(cx, "label-new");
        view.read_with(cx, |this, _| {
            assert!(
                this.status.contains("There is a label rel"),
                "{}",
                this.status
            )
        });
        name(cx, "new");
        press(cx, "label-new");
        press(cx, "form-save");
        view.read_with(cx, |this, cx| {
            assert_eq!(this.status, "Label saved.");
            assert!(this.form.is_none() && this.label.read(cx).text().is_empty());
        });

        press(cx, "row-1");
        press(cx, "label-edit");
        write(cx, "unlocked noautoreload", "locked");
        // A tab cannot be typed.
        write(cx, "\tours", " ours too");
        // Nothing else may take the place of the form, and it does not go by itself.
        cx.simulate_keystrokes("ctrl-r");
        press(cx, "form-close");
        view.read_with(cx, |this, _| {
            assert!(this.form.is_some() && this.status.contains("not saved"))
        });
        press(cx, "form-save");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("meanwhile"),
                "{}",
                this.status
            );
            assert!(this.form.is_some());
        });
        // Another name would make another label.
        write(cx, "Label:\trel", "Label:\tother");
        press(cx, "form-save");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("must keep"),
                "{}",
                this.status
            )
        });
        write(cx, "Label:\tother", "Label:\trel");
        press(cx, "form-save");
        view.read_with(cx, |this, _| assert_eq!(this.status, "Label saved."));

        press(cx, "form-delete");
        view.read_with(cx, |this, _| {
            assert!(
                this.status.starts_with("Delete label rel?"),
                "{}",
                this.status
            )
        });
        press(cx, "form-delete");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("locked"),
                "{}",
                this.status
            )
        });
        press(cx, "row-0");
        press(cx, "form-delete");
        press(cx, "form-delete");
        view.read_with(cx, |this, _| assert_eq!(this.status, "Label new deleted."));

        press(cx, "label-files");
        press(cx, "untag");
        view.read_with(cx, |this, _| {
            assert!(
                this.status.starts_with("Take //depot/7.txt out"),
                "{}",
                this.status
            )
        });
        press(cx, "untag");
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file taken out of label rel");
            assert!(this.listing.rows.is_empty());
        });
    }

    #[gpui::test]
    fn jobs_are_found_made_and_tied_to_a_changelist(cx: &mut TestAppContext) {
        use forcecraft_client::protocol::decode;
        use query::tests::{message, serve_all, Reply};
        const JOB: &str = "Job:\tj1\n\nStatus:\topen\n\nUser:\tann\n\nDate:\tnow\n\nDescription:\n\tone\n\t  two\n";
        let list = |find: &'static str| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some("user-jobs"));
                assert_eq!(command.args().last(), Some(&find.as_bytes()));
                for name in ["j1", "j2"] {
                    let row = [
                        ("code0", "352327949"),
                        ("fmt0", "%job% on %date% by %user% *%status%*%description%"),
                        ("job", name),
                        ("status", "open"),
                        ("user", "ann"),
                        ("date", "2026/12/31"),
                        ("description", " 'one two '"),
                        ("func", "client-Message"),
                    ];
                    send(out, &message(&row));
                }
            })
        };
        let form = |form: &'static str| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some("user-job"));
                assert_eq!(command.args()[0], b"-o");
                let fields = [("data", form), ("func", "client-OutputData")];
                send(out, &message(&fields));
            })
        };
        let saved = |part: &'static str| -> Reply {
            Box::new(move |_, out| {
                let ask = [
                    ("confirm", "dm-UpdateJobSpec"),
                    ("func", "client-InputData"),
                ];
                send(out, &message(&ask));
                let sent = decode(out).unwrap().unwrap();
                let text = sent.get_str("data").unwrap();
                assert!(text.contains(part), "{text}");
                let said = [
                    ("code0", "285219082"),
                    ("fmt0", "Job j1 saved."),
                    ("func", "client-Message"),
                ];
                send(out, &message(&said));
            })
        };
        let fixes = |args: &'static [&'static str], some: bool| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some("user-fixes"));
                assert!(command
                    .args()
                    .iter()
                    .zip(args)
                    .all(|(a, b)| *a == b.as_bytes()));
                let row = [
                    ("code0", "369105135"),
                    ("fmt0", "%job% fixed by %change%"),
                    ("job", "j1"),
                    ("change", "change 7"),
                    ("func", "client-Message"),
                ];
                if some {
                    send(out, &message(&row));
                }
            })
        };
        let open = "Job:\tnew\n\nStatus:\topen\n\nDescription:\n\t<enter here>\n";
        let (port, server) = serve_all(vec![
            list("5001"),
            list("status=open one"),
            // The text of one.
            form(JOB),
            fixes(&["-j", "j1"], true),
            // Closed, then its description changed.
            form(JOB),
            saved("Status:\tclosed\n"),
            list("status=open one"),
            form(JOB),
            form(JOB),
            saved("Description:\n\tone\n\t  two\n\tthree\n"),
            list("status=open one"),
            // A new one.
            form(open),
            saved("Description:\n\tnew text\n"),
            list("status=open one"),
            // For a changelist.
            fixes(&["-c", "7"], true),
            list("status=open one"),
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-fix"));
                assert_eq!(command.args(), [&b"-d"[..], b"-c", b"7", b"j1"]);
                let said = [
                    ("code0", "301996270"),
                    ("fmt0", "Deleted fix j1 by change 7."),
                    ("func", "client-Message"),
                ];
                send(out, &message(&said));
            }),
            fixes(&["-c", "7"], false),
            list("status=open one"),
            // All fields, then gone.
            list("status=open one"),
            form(JOB),
            form(JOB),
            saved("User:\tbob\n"),
            list("status=open one"),
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-job"));
                assert_eq!(command.args(), [b"-d", b"j1"]);
                let said = [
                    ("code0", "301996271"),
                    ("fmt0", "Job j1 deleted."),
                    ("func", "client-Message"),
                ];
                send(out, &message(&said));
            }),
            list("status=open one"),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//depot/...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("{id}"))
                .center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        press(cx, "jobs");
        view.update_in(cx, |this, window, cx| {
            assert_eq!(this.status, "2 jobs");
            this.find.update(cx, |field, cx| {
                field.set_text("status=open one", window, cx)
            });
            let focus = this.find.read(cx).focus().clone();
            window.focus(&focus, cx);
        });
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(
            tree.contains("j1, one two, open, ann, 2026/12/31"),
            "{tree}"
        );

        press(cx, "row-0");
        view.read_with(cx, |this, _| {
            assert!(this.status.starts_with("Job j1, "), "{}", this.status)
        });

        press(cx, "job-status");
        view.read_with(cx, |this, _| assert_eq!(this.status, "Job j1 saved."));
        press(cx, "job-read");
        view.update_in(cx, |this, window, cx| {
            assert_eq!(this.job.read(cx).text(), "one\n  two");
            this.job.clone().update(cx, |field, cx| {
                field.set_text("one\n  two\nthree", window, cx)
            });
        });
        press(cx, "job-save");
        view.update_in(cx, |this, window, cx| {
            assert!(!this.failed && this.job_read.is_none(), "{}", this.status);
            this.job
                .clone()
                .update(cx, |field, cx| field.set_text("new text", window, cx));
        });
        press(cx, "job-save");

        view.update_in(cx, |this, _, cx| this.list_jobs(7, cx));
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert_eq!(this.listing.rows[0].rev, "yes"));
        press(cx, "job-fix");
        view.read_with(cx, |this, _| {
            assert!(
                this.listing.rows[0].rev.is_empty() && !this.failed,
                "{}",
                this.status
            );
        });
        view.update_in(cx, |this, _, cx| this.list_jobs(0, cx));
        cx.run_until_parked();
        press(cx, "job-form");
        view.update_in(cx, |this, window, cx| {
            let field = this.form.as_ref().expect(&this.status).text().clone();
            let text = field.read(cx).text().replace("\tann", "\tbob");
            field.update(cx, |field, cx| field.set_text(&text, window, cx));
        });
        press(cx, "form-save");
        view.read_with(cx, |this, _| assert_eq!(this.status, "Job j1 saved."));
        press(cx, "form-delete");
        press(cx, "form-delete");
        server.join().unwrap();
        view.read_with(cx, |this, _| assert_eq!(this.status, "Job j1 deleted."));
    }

    #[gpui::test]
    fn a_new_name_is_asked_for_where_the_file_is(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-rename-{}", std::process::id()));
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::write(base.join("src/a"), "work").unwrap();
        let root = base.to_str().unwrap().to_string();
        let workspace = || -> Reply {
            let form = format!("Client:\tws\n\nUpdate:\t2026/12/30\n\nRoot:\t{root}\n");
            Box::new(move |_, stream| {
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let open = |rows: &'static [(&'static str, &'static str)]| -> Vec<Reply> {
            vec![
                Box::new(|_, _| ()),
                Box::new(|_, _| ()),
                Box::new(move |_, stream| {
                    for (path, action) in rows {
                        let fields = [
                            ("depotFile", *path),
                            ("action", *action),
                            ("change", "default"),
                            ("func", "client-FstatInfo"),
                        ];
                        send(stream, &message(&fields));
                    }
                }),
            ]
        };
        let place = || -> Reply {
            let local = format!("{root}/src/a");
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-fstat"));
                let fields = [
                    ("depotFile", "//depot/src/a"),
                    ("clientFile", &*local),
                    ("func", "client-FstatInfo"),
                ];
                send(stream, &message(&fields));
            })
        };
        let mut replies = open(&[("//depot/gone", "delete"), ("//depot/src/a", "edit")]);
        replies.extend([workspace(), workspace(), place()]);
        // The dialog was closed, then opened again.
        replies.extend([workspace(), place(), workspace(), place()]);
        replies.push(Box::new(|command, stream| {
            assert_eq!(command.func(), Some("user-move"));
            assert_eq!(command.args(), [&b"./src/a"[..], b"./b"]);
            let said = [
                ("code0", "335550951"),
                ("fmt0", "//depot/b#1 - moved from //depot/src/a#1"),
                ("func", "client-Message"),
            ];
            send(stream, &message(&said));
        }));
        replies.extend(open(&[("//depot/b", "move/add")]));
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.contains(text), "{}", this.status);
                assert_eq!((this.failed, this.acting), (failed, false));
            });
        };
        click("open-files", cx);
        click("row-1", cx);
        click("rename", cx);
        says("Choose an open file that is not deleted", true, cx);
        click("row-2", cx);
        click("rename", cx);
        says("Let this window change files there?", false, cx);
        click("act", cx);
        says("Choose the new name", false, cx);
        let source = base.join("src");
        cx.simulate_new_path_selection(|folder| {
            assert_eq!(folder, source);
            None
        });
        cx.run_until_parked();
        says("Not moved", false, cx);
        click("rename", cx);
        cx.simulate_new_path_selection(|_| Some(base.join("b")));
        cx.run_until_parked();
        says("moved from //depot/src/a", false, cx);
        server.join().unwrap();
        assert_eq!(std::fs::read(base.join("b")).unwrap(), b"work");
        assert!(!source.join("a").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn changes_to_an_open_file_are_shown_without_a_question(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-changes-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("a"), "one\r\nmine\r\n").unwrap();
        let root = base.to_str().unwrap().to_string();
        let workspace = || -> Reply {
            let form = format!("Client:\tws\n\nUpdate:\t2026/12/30\n\nRoot:\t{root}\n");
            Box::new(move |_, stream| {
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let place = |local: String| -> Reply {
            Box::new(move |_, stream| {
                let fields = [
                    ("depotFile", "//depot/a"),
                    ("clientFile", &*local),
                    ("func", "client-FstatInfo"),
                ];
                send(stream, &message(&fields));
            })
        };
        let (port, server) = serve_all(vec![
            Box::new(|_, _| ()),
            Box::new(|_, _| ()),
            Box::new(|_, stream| {
                for (path, action) in [("//depot/a", "edit"), ("//depot/n", "add")] {
                    let fields = [
                        ("depotFile", path),
                        ("workRev", "#4"),
                        ("action", action),
                        ("change", "default"),
                        ("func", "client-FstatInfo"),
                    ];
                    send(stream, &message(&fields));
                }
            }),
            workspace(),
            place(format!("{root}/a")),
            Box::new(|command, stream| {
                assert_eq!(command.args()[1], b"//depot/a#4");
                let text = [("data", "one\ntwo\n"), ("func", "client-OutputText")];
                send(stream, &message(&text));
            }),
            // The server names a file outside; it is not even read.
            workspace(),
            place("/etc/hostname".into()),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click("open-files", cx);
        // A new file has nothing to compare with.
        view.update(cx, |this, _| this.cursor = 2);
        click("changes", cx);
        view.read_with(cx, |this, _| assert!(this.failed && this.running.is_none()));
        view.update(cx, |this, _| this.cursor = 1);
        click("changes", cx);
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.status,
                "Your changes to //depot/a#4: lines added 1, removed 1"
            );
            assert!(this.ask.is_none() && this.preview.is_some() && this.cursor == 1);
        });
        // They take the place of the changelist lines until they are closed.
        assert!(cx.debug_bounds("submit").is_none());
        click("changes", cx);
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert!(this.failed && this.preview.is_none(), "{}", this.status);
        });
        assert!(cx.debug_bounds("submit").is_some());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn a_conflict_is_resolved_and_a_version_lost_only_after_a_question(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-resolve-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let root = base.to_str().unwrap().to_string();
        let workspace = || -> Reply {
            let form = format!("Client:\tws\n\nUpdate:\t2026/12/30\n\nRoot:\t{root}\n");
            Box::new(move |_, stream| {
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let open = |unresolved: bool| -> Vec<Reply> {
            vec![
                Box::new(|_, _| ()),
                Box::new(|_, _| ()),
                Box::new(move |command, stream| {
                    assert_eq!(command.func(), Some("user-opened"));
                    let mut fields = vec![
                        ("depotFile", "//depot/a"),
                        ("workRev", "#2"),
                        ("action", "edit"),
                        ("change", "default change"),
                        ("func", "client-FstatInfo"),
                    ];
                    if unresolved {
                        fields.insert(0, ("unresolved", "1"));
                    }
                    send(stream, &message(&fields));
                }),
            ]
        };
        let resolve = |flag: &'static str, said: &'static [&'static str]| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-resolve"));
                assert_eq!(command.args(), [flag.as_bytes(), b"//depot/a"]);
                for text in said {
                    let said = [
                        ("code0", "318773565"),
                        ("fmt0", *text),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&said));
                }
            })
        };
        let mut replies = open(true);
        replies.push(workspace());
        for (flag, said, unresolved) in [
            (
                "-am",
                &["Diff chunks: 1", "//ws/a - resolve skipped."][..],
                true,
            ),
            (
                "-am",
                &["Non-text diff: 1", "//ws/a - resolve skipped."],
                true,
            ),
            ("-af", &["//ws/a - edit from //depot/a"], true),
            ("-at", &["//ws/a - copy from //depot/a"], true),
            ("-ay", &["//ws/a - ignored //depot/a"], true),
            ("-am", &[], true),
            ("-am", &["//ws/a - merge from //depot/a"], false),
        ] {
            replies.push(workspace());
            replies.push(resolve(flag, said));
            replies.extend(open(unresolved));
        }
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.contains(text), "{}", this.status);
                assert_eq!((this.failed, this.acting), (failed, false));
            });
        };
        click("open-files", cx);
        // Offered only for the file that needs it.
        assert!(cx.debug_bounds("merge").is_none());
        view.update(cx, |this, cx| {
            this.cursor = 1;
            cx.notify();
        });
        cx.run_until_parked();
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("needs resolving"), "{tree}");
        click("merge", cx);
        says("The server says this workspace is in", false, cx);
        click("act", cx);
        says("changed the same lines", true, cx);
        click("merge", cx);
        says("is not text", true, cx);
        click("merge-mark", cx);
        says("edit it, then submit", false, cx);
        // Each loss is asked about on its own.
        click("take-theirs", cx);
        says("Your changes are lost", false, cx);
        click("keep-mine", cx);
        says("undoes their change", false, cx);
        click("take-theirs", cx);
        says("Your changes are lost", false, cx);
        click("take-theirs", cx);
        says("as submitted by the others", false, cx);
        click("keep-mine", cx);
        click("keep-mine", cx);
        says("stays as it is here", false, cx);
        click("merge", cx);
        says("the server gave no answer", true, cx);
        click("merge", cx);
        says("now has both changes", false, cx);
        assert!(cx.debug_bounds("merge").is_none());
        server.join().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn a_shelf_is_replaced_or_deleted_only_after_a_question(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-shelf-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let root = base.to_str().unwrap().to_string();
        let workspace = || -> Reply {
            let form = format!("Client:\tws\n\nUpdate:\t2026/12/30\n\nRoot:\t{root}\n");
            Box::new(move |_, stream| {
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        // Changelist 7 with one open file, or only with its shelf.
        let open = |shelved: bool, file: bool| -> Vec<Reply> {
            let change = move |wanted: bool| -> Reply {
                Box::new(move |_, stream| {
                    let fields = [
                        ("code0", "352327887"),
                        ("fmt0", "%change%%description%"),
                        ("change", "Change 7"),
                        ("description", "fix"),
                        ("func", "client-Message"),
                    ];
                    if wanted {
                        send(stream, &message(&fields));
                    }
                })
            };
            vec![
                change(!shelved),
                change(shelved),
                Box::new(move |command, stream| {
                    assert_eq!(command.func(), Some("user-opened"));
                    let fields = [
                        ("depotFile", "//depot/a"),
                        ("action", "edit"),
                        ("change", "change 7"),
                        ("func", "client-FstatInfo"),
                    ];
                    if file {
                        send(stream, &message(&fields));
                    }
                }),
            ]
        };
        type Said = &'static [(&'static str, &'static str)];
        let shelf = |func: &'static str, args: &'static [&'static str], said: Said| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some(func));
                let args: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(command.args(), args);
                for (code, text) in said {
                    let said = [
                        ("code0", *code),
                        ("fmt0", *text),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&said));
                }
            })
        };
        let shelve = |args| {
            let said: Said = &[
                ("285219968", "Shelving files for change 7."),
                ("285219968", "edit //depot/a#1"),
                ("285219968", "Change 7 files shelved."),
            ];
            shelf("user-shelve", args, said)
        };
        let mut replies = open(false, true);
        replies.push(workspace());
        // Another window shelved it meanwhile: nothing is sent.
        replies.push(workspace());
        replies.extend(open(true, true));
        replies.extend(open(false, true));
        replies.push(workspace());
        replies.extend(open(false, true));
        replies.push(shelve(&["-c", "7"]));
        replies.extend(open(true, true));
        replies.push(workspace());
        replies.push(shelve(&["-r", "-c", "7"]));
        replies.extend(open(true, true));
        replies.push(workspace());
        replies.push(shelf(
            "user-unshelve",
            &["-s", "7", "-c", "7"],
            &[
                ("285219968", "//depot/b#1 - unshelved, opened for edit"),
                ("805379471", "//depot/a - not unshelved, already open"),
            ],
        ));
        replies.extend(open(true, false));
        replies.push(workspace());
        replies.push(shelf(
            "user-shelve",
            &["-d", "-c", "7"],
            &[("285219968", "Change 7 shelved files deleted.")],
        ));
        replies.extend(open(false, false));
        let (port, server) = serve_all(replies);

        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.contains(text), "{}", this.status);
                assert_eq!((this.failed, this.acting), (failed, false));
            });
        };
        click("open-files", cx);
        click("shelve", cx);
        says("The default changelist has no shelf", true, cx);
        click("row-1", cx);
        for id in ["unshelve", "unshelf"] {
            click(id, cx);
            says("This changelist has no shelf", true, cx);
        }
        click("shelve", cx);
        says("The server says this workspace is in", false, cx);
        click("act", cx);
        says("has a shelf by now", true, cx);
        click("shelve", cx);
        says("Change 7 files shelved.", false, cx);

        click("shelve", cx);
        says("Replace the shelf of Changelist 7: fix", false, cx);
        // Another button is another question.
        click("unshelf", cx);
        says("Delete the shelf of Changelist 7: fix?", false, cx);
        click("shelve", cx);
        says("Replace the shelf", false, cx);
        click("shelve", cx);
        says("Change 7 files shelved.", false, cx);

        click("unshelve", cx);
        says("already open · 1 file unshelved", true, cx);
        // Nothing is open now, but the shelf is still within reach.
        click("shelve", cx);
        says("This changelist has no open files", true, cx);
        click("unshelf", cx);
        click("unshelf", cx);
        says("Change 7 shelved files deleted.", false, cx);
        server.join().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn files_are_checked_out_and_reverted_only_with_consent(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-act-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let form = format!(
            "Client:\tws\n\nUpdate:\t2026/12/30\n\nRoot:\t{}\n",
            base.display()
        );
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let act = |func: &'static str, code: &'static str, text: &'static str| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some(func));
                assert_eq!(command.args(), [&b"//depot/7.txt"[..]]);
                let said = [("code0", code), ("fmt0", text), ("func", "client-Message")];
                send(stream, &message(&said));
            })
        };
        let fstat = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-fstat"));
                let fields = [
                    ("depotFile", "//depot/7.txt"),
                    ("headRev", "3"),
                    ("haveRev", "3"),
                    ("func", "client-FstatInfo"),
                ];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply { Box::new(|_, stream| send(stream, &file(7))) };
        let (port, server) = serve_all(vec![
            list(),
            workspace(),
            // Allowed: the folder is read again, then the file is opened.
            workspace(),
            fstat(),
            act("user-edit", "318773544", "opened"),
            list(),
            // A refusal is shown as such, next to a fresh list.
            workspace(),
            fstat(),
            act("user-edit", "805379477", "exclusive"),
            list(),
            workspace(),
            act("user-revert", "318773544", "reverted"),
            list(),
            list(),
            list(),
            workspace(),
            act(
                "user-sync",
                "318773589",
                "//depot/7.txt#4 - deleted as /ws/7.txt",
            ),
            workspace(),
            Box::new(|command, stream| {
                assert_eq!(command.args(), [&b"//..."[..]]);
                let text = "/ws/a has local changes and was not removed";
                let said = [
                    ("code0", "822220069"),
                    ("fmt0", text),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            }),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let press = |cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds("act").unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.starts_with(text), "{}", this.status);
                assert_eq!((this.failed, this.acting), (failed, false));
                assert_eq!(this.listing.rows.len(), 1);
            });
        };
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        press(cx);
        says("The server says this workspace is in", false, cx);
        press(cx);
        says("opened", false, cx);
        press(cx);
        says("exclusive", true, cx);

        // As in the list of open files. Moving away takes the question back.
        let open = |view: &Entity<Browser>, action: &str, cx: &mut gpui::VisualTestContext| {
            view.update(cx, |this, cx| {
                let row = &mut this.listing.rows[0];
                (row.kind, row.action) = (Kind::Open, action.into());
                cx.notify();
            });
            cx.run_until_parked();
        };
        open(&view, "move/add", cx);
        press(cx);
        says("//depot/7.txt was moved", true, cx);
        open(&view, "edit", cx);
        press(cx);
        says("Revert //depot/7.txt?", false, cx);
        cx.simulate_keystrokes("home");
        press(cx);
        says("Revert //depot/7.txt?", false, cx);
        press(cx);
        says("reverted", false, cx);

        // The button keeps the keyboard while the list is loaded again.
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert_eq!(this.status, "1 file"));
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        says("1 file", false, cx);

        // The newest of the file, then of everything below the listed folder.
        for (button, said) in [("sync", "1 file removed"), ("sync-all", "/ws/a has local")] {
            let at = cx.debug_bounds(button).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
            says(said, button == "sync-all", cx);
        }
        server.join().unwrap();

        // Another workspace has not been allowed, and its rows are not shown.
        view.update_in(cx, |this, window, cx| {
            this.act(
                forcecraft_client::workspace::Action::Edit,
                "//depot/7.txt".into(),
                cx,
            );
            assert!(this.writing());
            assert!(!this.may_close(cx) && this.may_close(cx));
            let user = this.fields.user.clone();
            user.update(cx, |user, cx| user.set_text("bob", window, cx));
        });
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert!(this.failed && !this.writing() && this.listing.rows.is_empty());
        });
        std::fs::remove_dir(&base).unwrap();
    }

    #[gpui::test]
    fn files_are_added_from_the_dialog_and_marked_for_delete(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-add-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let new = base.join("new");
        std::fs::write(&new, "new").unwrap();
        std::fs::create_dir_all(base.join("more")).unwrap();
        std::fs::write(base.join("more/n"), "new").unwrap();
        let form = format!(
            "Client:\tws\n\nUpdate:\t2026/12/30\n\nRoot:\t{}\n",
            base.display()
        );
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |_, stream| {
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let act = |func: &'static str, arg: &'static str, text: &'static str| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some(func));
                assert_eq!(command.args(), [arg.as_bytes()]);
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", text),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let list = || -> Reply { Box::new(|_, stream| send(stream, &file(7))) };
        let (port, server) = serve_all(vec![
            list(),
            workspace(),
            // The folder is allowed; the chosen files are still known.
            workspace(),
            act("user-add", "./new", "//depot/new#1 - opened for add"),
            list(),
            workspace(),
            act("user-add", "./more/n", "//depot/more/n#1 - opened for add"),
            list(),
            workspace(),
            Box::new(|_, stream| {
                let fields = [
                    ("depotFile", "//depot/7.txt"),
                    ("headRev", "3"),
                    ("haveRev", "3"),
                    ("func", "client-FstatInfo"),
                ];
                send(stream, &message(&fields));
            }),
            act("user-delete", "//depot/7.txt", "opened for delete"),
            list(),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |button: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(button).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let says = |text: &str, failed: bool, cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |this, _| {
                assert!(this.status.starts_with(text), "{}", this.status);
                assert_eq!((this.failed, this.choosing), (failed, false));
            });
        };
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();

        // One dialog at a time, and closing it changes nothing.
        click("add", cx);
        click("add", cx);
        cx.simulate_path_prompt_response(|_| None);
        assert!(!cx.did_prompt_for_paths());
        cx.run_until_parked();
        says("1 file", false, cx);

        click("add", cx);
        cx.simulate_path_prompt_response(|_| Some(vec![new.clone()]));
        cx.run_until_parked();
        says("The server says this workspace is in", false, cx);
        click("act", cx);
        says("1 file opened for add", false, cx);
        click("add-folder", cx);
        cx.simulate_path_prompt_response(|asked| {
            assert!(asked.directories && !asked.files);
            Some(vec![base.join("more")])
        });
        cx.run_until_parked();
        says("1 file opened for add", false, cx);
        click("delete", cx);
        says("opened for delete", false, cx);
        server.join().unwrap();

        // Files chosen for one workspace are never added to another.
        click("add", cx);
        view.update_in(cx, |this, window, cx| {
            let user = this.fields.user.clone();
            user.update(cx, |user, cx| user.set_text("bob", window, cx));
        });
        cx.simulate_path_prompt_response(|_| Some(vec![new.clone()]));
        cx.run_until_parked();
        says(CONNECTION_CHANGED, true, cx);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn a_workspace_is_edited_and_only_deleted_when_confirmed(cx: &mut TestAppContext) {
        use forcecraft_client::protocol::decode;
        use query::tests::message;
        const STORED: &str = "Client:\tws\n\nUpdate:\t2026/12/30\n\nRoot:\t/old\n\n\
            View:\n\t//depot/... //ws/...\n";
        let form = |stream: &mut std::net::TcpStream| {
            send(
                stream,
                &message(&[("data", STORED), ("func", "client-OutputData")]),
            );
        };
        let said = |stream: &mut std::net::TcpStream, code: &str, text: &str| {
            let fields = [("code0", code), ("fmt0", text), ("func", "client-Message")];
            send(stream, &message(&fields));
        };
        let (port, server) = query::tests::serve_all(vec![
            Box::new(move |_, stream| form(stream)),
            // Saving reads again first, then sends the form.
            Box::new(move |_, stream| form(stream)),
            Box::new(move |command, stream| {
                assert_eq!(command.args(), [&b"-i"[..]]);
                let ask = [
                    ("confirm", "dm-UpdateClientSpec"),
                    ("func", "client-InputData"),
                ];
                send(stream, &message(&ask));
                let sent = decode(stream).unwrap().unwrap();
                let text = sent.get_str("data").unwrap();
                assert!(text.contains("Root:\t/new\n"), "{text}");
                assert!(text.contains("\t//depot/x/... //ws/x/...\n"), "{text}");
                said(stream, "805705769", "Not yours.");
            }),
            Box::new(move |command, stream| {
                assert_eq!(command.args(), [&b"-d"[..], b"ws"]);
                said(stream, "301996260", "Client ws deleted.");
            }),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            (cfg.user, cfg.client) = ("ann".into(), "ws".into());
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            let at = cx.debug_bounds(id).expect(id).center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        view.update(cx, |this, cx| {
            this.found = Some(Found {
                server: Connection::of(&this.cfg).server,
                user: "ann".into(),
                names: vec!["other".into(), "ws".into()],
            });
            cx.notify();
        });
        click("edit-workspace", cx);
        // The root has the focus.
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("/new");
        click("add-mapping", cx);
        cx.simulate_input("//depot/x/... //ws/x/...");

        // Neither leaving nor listing files drops the changes unasked.
        cx.simulate_keystrokes("ctrl-r");
        click("close-workspace", cx);
        view.read_with(cx, |this, _| assert!(this.editor.is_some()));

        view.update(cx, |this, cx| {
            this.editor.as_mut().unwrap().armed = None;
            assert!(!this.may_close(cx) && this.may_close(cx));
        });

        click("save-workspace", cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Not yours.");
            assert!(this.failed && this.running.is_none());
            assert!(this.editor.as_ref().unwrap().changed);
        });

        // An edit between the two presses takes the question back.
        click("delete-workspace", cx);
        click("root", cx);
        cx.simulate_input("x");
        click("delete-workspace", cx);
        view.read_with(cx, |this, _| assert!(this.running.is_none()));
        click("delete-workspace", cx);
        server.join().unwrap();
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Client ws deleted.");
            assert!(this.editor.is_none() && !this.failed);
            assert_eq!(this.found.as_ref().unwrap().names, ["other"]);
        });
    }

    #[gpui::test]
    fn an_edit_elsewhere_does_not_cut_off_a_write(cx: &mut TestAppContext) {
        let (port, server) = serve(|_, stream| {
            let new = "Client:\tws\n\nRoot:\t/tmp\n";
            let fields = [("data", new), ("func", "client-OutputData")];
            send(stream, &query::tests::message(&fields));
        });
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        view.update_in(cx, |this, window, cx| this.open_editor(window, cx));
        cx.run_until_parked();
        server.join().unwrap();
        // A new workspace cannot be deleted, and needs a root before saving.
        assert!(cx.debug_bounds("delete-workspace").is_none());
        view.update_in(cx, |this, window, cx| {
            this.save_workspace(window, cx);
            assert!(this.writing());
            let user = this.fields.user.clone();
            user.update(cx, |user, cx| user.set_text("bob", window, cx));
        });
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert!(this.status.starts_with("Root:"), "{}", this.status);
            assert!(!this.writing() && this.editor.is_some());
        });
    }

    #[gpui::test]
    fn the_window_never_goes_around_its_proxy(cx: &mut TestAppContext) {
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let port = target.local_addr().unwrap().port();
        // Bound and closed again, so nothing answers there.
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|proxy| proxy.local_addr())
            .unwrap();
        let proxy = ProxyConfig::parse_optional(&format!("http://{closed}")).unwrap();
        assert!(proxy.is_some());
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), proxy, "//...".into(), window, cx)
        });
        for start in [Browser::load, Browser::discover] {
            view.update(cx, |this, cx| start(this, cx));
            cx.run_until_parked();
            view.read_with(cx, |this, _| assert!(this.failed && this.running.is_none()));
            assert!(target.accept().is_err());
        }
    }

    #[gpui::test]
    fn switching_drops_a_late_result(cx: &mut TestAppContext) {
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(1), None, "//...".into(), window, cx)
        });
        view.update_in(cx, |this, window, cx| {
            let mut other = this.known[0].clone();
            other.workspace = "other".into();
            this.known.push(other);
            this.source = this.known[0].clone();
            this.running = Some(CancelToken::new());
            this.switch(1, window, cx);
        });
        view.update(cx, |this, cx| {
            assert!(this.running.as_ref().unwrap().is_cancelled());
            let late = Listing {
                truncated: true,
                ..Listing::default()
            };
            this.finish(Ok(late), cx);
            assert_eq!(this.status, CONNECTION_CHANGED);
            assert!(this.running.is_none() && !this.listing.truncated);
        });
    }

    #[gpui::test]
    fn any_two_revisions_compare_older_first_and_authors_follow_the_revision(
        cx: &mut TestAppContext,
    ) {
        use query::tests::{message, serve_all, Reply};
        let print = |spec: &'static str, data: &'static str| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-print"));
                assert_eq!(command.args(), [&b"-q"[..], spec.as_bytes()]);
                let text = [("data", data), ("func", "client-OutputText")];
                send(stream, &message(&text));
            })
        };
        let (port, server) = serve_all(vec![
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-files"));
                let row = [
                    ("code0", "352327915"),
                    ("fmt0", "%depotFile%%depotRev%"),
                    ("depotFile", "//depot/a"),
                    ("depotRev", "#3"),
                    ("action", "edit"),
                    ("change", "change 9"),
                    ("type", "text"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            }),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-filelog"));
                for (rev, action, change) in [
                    ("#3", "edit", "change 9"),
                    ("#2", "edit", "change 7"),
                    ("#1", "add", "change 6"),
                ] {
                    let row = [
                        ("code0", "402725097"),
                        ("fmt0", "%depotRev%"),
                        ("depotRev", rev),
                        ("action", action),
                        ("change", change),
                        ("date", "2026/12/31"),
                        ("user", "ann"),
                        ("client", "ws"),
                        ("description", " 'why'"),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            }),
            print("//depot/a#1", "one\n"),
            print("//depot/a#3", "three\n"),
            print("//depot/a#1", "one\n"),
            print("//depot/a#2", "two\n"),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-annotate"));
                assert_eq!(command.args(), [&b"-q"[..], b"-i", b"-u", b"//depot/a#2"]);
                let text = [
                    ("data", "7: ann 2026/12/31 two\n8: bo 2026/12/31 three\n"),
                    ("func", "client-OutputText"),
                ];
                send(stream, &message(&text));
            }),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//depot/a".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "history");
        view.read_with(cx, |this, _| assert_eq!(this.listing.rows.len(), 3));

        // Mark the newer #3, then compare the older #1: the older stays left.
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });
        click(cx, "mark");
        view.update(cx, |this, cx| {
            this.cursor = 2;
            cx.notify();
        });
        click(cx, "compare-marked");
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.status,
                "//depot/a#3 against #1: lines added 1, removed 1"
            );
            assert!(this.preview.is_some());
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        let minus = tree.find("-one").unwrap_or(usize::MAX);
        let plus = tree.find("+three").unwrap_or(usize::MAX);
        assert!(minus < plus, "{tree}");

        // Mark the older #1 and choose #2: the older is still the left side.
        view.update(cx, |this, cx| {
            this.cursor = 2;
            cx.notify();
        });
        click(cx, "mark");
        view.update(cx, |this, cx| {
            this.cursor = 1;
            cx.notify();
        });
        click(cx, "compare-marked");
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.status,
                "//depot/a#2 against #1: lines added 1, removed 1"
            );
            assert!(this.preview.is_some());
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        let minus = tree.find("-one").unwrap_or(usize::MAX);
        let plus = tree.find("+two").unwrap_or(usize::MAX);
        assert!(minus < plus, "{tree}");

        // The line authors are for the shown revision, not the newest one.
        click(cx, "authors");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "//depot/a#2 with authors, 2 lines");
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(
            tree.contains("7  ann  2026/12/31  two") && tree.contains("8  bo   2026/12/31  three"),
            "{tree}"
        );
        server.join().unwrap();
    }

    #[gpui::test]
    fn history_integrates_only_the_chosen_revision_or_change(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-rev-int-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let form = format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n", base.display());
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                assert_eq!(command.args(), [&b"-o"[..], b"ws"]);
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let integrate = |args: Vec<&'static str>| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-integrate"));
                let args: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(command.args(), args);
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", "//new/a#1 - branch/sync from //depot/a#2"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let open = || -> Vec<Reply> {
            vec![
                Box::new(|command, _| {
                    assert_eq!(command.func(), Some("user-changes"));
                }),
                Box::new(|command, _| {
                    assert_eq!(command.func(), Some("user-changes"));
                }),
                Box::new(|command, _| {
                    assert_eq!(command.func(), Some("user-opened"));
                }),
            ]
        };
        let mut replies: Vec<Reply> = vec![
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-files"));
                let row = [
                    ("code0", "352327915"),
                    ("fmt0", "%depotFile%"),
                    ("depotFile", "//depot/a"),
                    ("depotRev", "#2"),
                    ("action", "edit"),
                    ("change", "change 7"),
                    ("type", "text"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            }),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-filelog"));
                for (rev, action, change) in [("#2", "edit", "change 7"), ("#1", "add", "change 6")]
                {
                    let row = [
                        ("code0", "402725097"),
                        ("fmt0", "%depotRev%"),
                        ("depotRev", rev),
                        ("action", action),
                        ("change", change),
                        ("date", "2026/12/31"),
                        ("user", "ann"),
                        ("client", "ws"),
                        ("description", " 'why'"),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            }),
            workspace(),
            workspace(),
            integrate(vec!["-n", "//depot/a#2", "//new/a"]),
            workspace(),
            integrate(vec!["-n", "//depot/a@7,7", "//new/a"]),
            workspace(),
            integrate(vec!["//depot/a@7,7", "//new/a"]),
        ];
        replies.extend(open());
        let (port, server) = serve_all(replies);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/a".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let target = |to: &'static str, cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |this, window, cx| {
                this.path
                    .update(cx, |field, cx| field.set_text(to, window, cx));
            });
            cx.run_until_parked();
        };
        view.update(cx, |this, cx| this.load(cx));
        cx.run_until_parked();
        click(cx, "history");

        // The chosen revision is requested, not the whole file.
        click(cx, "integrate-rev");
        view.read_with(cx, |this, _| {
            assert!(
                this.from.as_deref() == Some("//depot/a#2"),
                "{}",
                this.status
            );
            assert!(this.status.contains("//depot/a#2"), "{}", this.status);
        });
        target("//new/a", cx);
        click(cx, "integrate-here");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        click(cx, "act");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file new. Integrate into //new/a?");
            assert!(matches!(this.ask, Some(act::Ask::Integrate(_))));
        });
        click(cx, "integrate-stop");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Not integrated");
            assert!(this.from.is_none() && this.ask.is_none() && this.preview.is_none());
        });

        // The chosen change is limited to that change on the shown file.
        click(cx, "integrate-change");
        view.read_with(cx, |this, _| {
            assert!(
                this.from.as_deref() == Some("//depot/a@7,7"),
                "{}",
                this.status
            );
        });
        target("//new/a", cx);
        click(cx, "integrate-here");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file new. Integrate into //new/a?");
        });
        click(cx, "integrate-here");
        view.read_with(cx, |this, _| {
            assert!(
                this.status
                    .starts_with("1 file new. Look at the open files"),
                "{}",
                this.status
            );
            assert!(this.listed.is_none() && this.from.is_none() && !this.failed);
        });
        server.join().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn a_branch_spec_is_integrated_after_a_look_and_a_refusal(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-branch-int-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let form = format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n", base.display());
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let plan = |args: Vec<&'static str>| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-integrate"));
                let args: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(command.args(), args);
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", "//new/a#1 - branch/sync from //depot/a#1"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let refusal = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-integrate"));
                assert_eq!(command.args(), [&b"-n"[..], b"-b", b"missing"]);
                let said = [
                    ("code0", "822220069"),
                    (
                        "fmt0",
                        "Branch 'missing' unknown - use 'branch' command to create it.",
                    ),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let open = || -> Vec<Reply> {
            vec![
                Box::new(|command, _| assert_eq!(command.func(), Some("user-changes"))),
                Box::new(|command, _| assert_eq!(command.func(), Some("user-changes"))),
                Box::new(|command, _| assert_eq!(command.func(), Some("user-opened"))),
            ]
        };
        let mut replies: Vec<Reply> = vec![
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-files"));
                let row = [
                    ("code0", "352327915"),
                    ("fmt0", "%depotFile%"),
                    ("depotFile", "//depot/a"),
                    ("depotRev", "#2"),
                    ("action", "edit"),
                    ("change", "change 7"),
                    ("type", "text"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            }),
            workspace(),
            workspace(),
            plan(vec!["-n", "-b", "br"]),
            workspace(),
            refusal(),
            workspace(),
            plan(vec!["-n", "-b", "br", "-r"]),
            workspace(),
            plan(vec!["-b", "br", "-r"]),
        ];
        replies.extend(open());
        let (port, server) = serve_all(replies);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let branch = |text: &'static str, cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |this, window, cx| {
                this.branch
                    .update(cx, |field, cx| field.set_text(text, window, cx));
            });
            cx.run_until_parked();
        };
        view.update(cx, |this, cx| this.load(cx));
        cx.run_until_parked();
        branch("br", cx);
        click(cx, "integrate-branch");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        click(cx, "act");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file new. Integrate branch br?");
            assert!(matches!(this.ask, Some(act::Ask::Integrate(_))));
        });
        click(cx, "cancel-integration");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Not integrated");
            assert!(this.ask.is_none() && this.preview.is_none());
        });

        // A server refusal stays visible, with nothing pending.
        branch("missing", cx);
        click(cx, "integrate-branch");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("Branch 'missing' unknown"),
                "{}",
                this.status
            );
            assert!(this.ask.is_none() && this.preview.is_none());
        });

        branch("br", cx);
        click(cx, "integrate-branch-reverse");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file new. Integrate branch br backwards?");
        });
        click(cx, "confirm-integration");
        view.read_with(cx, |this, _| {
            assert!(
                this.status
                    .starts_with("1 file new. Look at the open files"),
                "{}",
                this.status
            );
            assert!(this.listed.is_none() && this.from.is_none() && !this.failed);
        });
        server.join().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn a_submitted_changelist_integrates_only_within_its_listed_scope(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-change-int-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let form = format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n", base.display());
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let integrate = |args: Vec<&'static str>| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-integrate"));
                let args: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(command.args(), args);
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", "//new/a#1 - branch/sync from //depot/a#1"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let replies: Vec<Reply> = vec![
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-changes"));
                let row = [
                    ("code0", "352327886"),
                    ("fmt0", "%change% by %user%"),
                    ("change", "Change 7"),
                    ("user", "ann"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            }),
            workspace(),
            workspace(),
            integrate(vec!["-n", "//depot/...@7,7", "//new/..."]),
            workspace(),
            integrate(vec!["//depot/...@7,7", "//new/..."]),
            Box::new(|command, _| assert_eq!(command.func(), Some("user-changes"))),
            Box::new(|command, _| assert_eq!(command.func(), Some("user-changes"))),
            Box::new(|command, _| assert_eq!(command.func(), Some("user-opened"))),
        ];
        let (port, server) = serve_all(replies);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "submitted");
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });
        click(cx, "integrate-changelist");
        view.read_with(cx, |this, _| {
            assert!(
                this.from.as_deref() == Some("//depot/...@7,7"),
                "{}",
                this.status
            );
        });
        view.update_in(cx, |this, window, cx| {
            this.path
                .update(cx, |field, cx| field.set_text("//new", window, cx));
        });
        cx.run_until_parked();
        click(cx, "integrate-here");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        click(cx, "act");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file new. Integrate into //new/...?");
        });
        click(cx, "integrate-here");
        view.read_with(cx, |this, _| {
            assert!(
                this.status
                    .starts_with("1 file new. Look at the open files"),
                "{}",
                this.status
            );
            assert!(this.listed.is_none() && this.from.is_none() && !this.failed);
        });
        server.join().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn streams_are_created_edited_and_deleted_in_the_window(cx: &mut TestAppContext) {
        use forcecraft_client::protocol::decode;
        use query::tests::{message, serve_all, Reply};
        let ws = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let form = "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/w\n\nStream:\t//st/dev\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = |rows: &'static [(&'static str, &'static str, &'static str)]| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-streams"));
                for (name, kind, parent) in rows {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let new_form = "# A ForceCraft Stream Specification.\n#\n\nStream:\t//st/new\n\nOwner:\tann\n\nName:\tnew\n\nParent:\tnone\n\nType:\tmainline\n\nDescription:\n\tCreated by ann.\n\nOptions:\tallsubmit unlocked notoparent nofromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let dev_form = "Stream:\t//st/dev\n\nUpdate:\t2027/01/01 00:00:00\n\nAccess:\t2027/01/01 00:00:00\n\nOwner:\tann\n\nName:\tdev\n\nParent:\t//st/main\n\nType:\tdevelopment\n\nDescription:\n\told line\n\nOptions:\tallsubmit unlocked toparent fromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let child_form = "# A ForceCraft Stream Specification.\n#\n\nStream:\t//st/child\n\nOwner:\tann\n\nName:\tchild\n\nParent:\t//st/main\n\nType:\tdevelopment\n\nDescription:\n\tCreated by ann.\n\nOptions:\tallsubmit unlocked toparent fromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let replies: Vec<Reply> = vec![
            ws(),
            list(&[
                ("//st/dev", "development", "//st/main"),
                ("//st/main", "mainline", "none"),
            ]),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(
                    command.args(),
                    [&b"-o"[..], b"-t", b"mainline", b"//st/new"]
                );
                let fields = [("data", new_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/new"]);
                let fields = [("data", new_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-i"[..]]);
                let ask = [
                    ("confirm", "dm-UpdateStreamSpec"),
                    ("func", "client-InputData"),
                ];
                send(stream, &message(&ask));
                let sent = decode(stream).unwrap().unwrap();
                let text = sent.get_str("data").unwrap();
                assert!(text.contains("Stream:\t//st/new\n"), "{text}");
                assert!(text.contains("Description:\n\tCreated now\n"), "{text}");
                let said = [
                    ("code0", "301996258"),
                    ("fmt0", "Stream //st/new saved."),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            }),
            ws(),
            list(&[
                ("//st/dev", "development", "//st/main"),
                ("//st/main", "mainline", "none"),
                ("//st/new", "mainline", "none"),
            ]),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", dev_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", dev_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-i"[..]]);
                let ask = [
                    ("confirm", "dm-UpdateStreamSpec"),
                    ("func", "client-InputData"),
                ];
                send(stream, &message(&ask));
                let sent = decode(stream).unwrap().unwrap();
                let text = sent.get_str("data").unwrap();
                assert!(text.contains("Description:\n\tchanged line\n"), "{text}");
                let said = [
                    ("code0", "805379470"),
                    (
                        "fmt0",
                        "Stream not saved: Parent stream '//st/none' doesn't exist.",
                    ),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            }),
            ws(),
            list(&[
                ("//st/dev", "development", "//st/main"),
                ("//st/main", "mainline", "none"),
                ("//st/new", "mainline", "none"),
            ]),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-d"[..], b"//st/dev"]);
                let said = [
                    ("code0", "301996260"),
                    ("fmt0", "Stream //st/dev deleted."),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            }),
            ws(),
            list(&[
                ("//st/main", "mainline", "none"),
                ("//st/new", "mainline", "none"),
            ]),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(
                    command.args(),
                    [
                        &b"-o"[..],
                        b"-t",
                        b"development",
                        b"-P",
                        b"//st/main",
                        b"//st/child"
                    ]
                );
                let fields = [("data", child_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
        ];
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "streams");
        view.read_with(cx, |this, _| assert_eq!(this.status, "2 streams"));

        // New stream: template, edit description, save.
        view.update_in(cx, |this, window, cx| {
            this.stream_new
                .update(cx, |field, cx| field.set_text("//st/new", window, cx));
        });
        click(cx, "new-stream");
        view.read_with(cx, |this, _| {
            assert!(this.stream_editor.is_some(), "{}", this.status);
            assert!(this.status.contains("New stream"), "{}", this.status);
        });
        click(cx, "stream-description");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("Created now");
        click(cx, "streams-save");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Stream //st/new saved.");
            assert!(this.stream_editor.is_none() && !this.failed);
            assert_eq!(this.listing.rows.len(), 3);
        });

        // Edit: a refusal keeps the panel and is visible.
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });
        click(cx, "edit-stream");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Stream opened");
            assert!(this.stream_editor.is_some());
        });
        click(cx, "stream-description");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("changed line");
        click(cx, "streams-save");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("Stream not saved"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_some());
        });

        // Delete asks once, then deletes and closes the panel.
        click(cx, "streams-delete");
        view.read_with(cx, |this, _| {
            assert!(
                !this.failed && this.status.contains("Delete stream //st/dev"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_some());
        });
        click(cx, "streams-delete");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Stream //st/dev deleted.");
            assert!(this.stream_editor.is_none() && !this.failed);
            assert_eq!(this.listing.rows.len(), 2);
        });

        // A child template names the chosen parent; closing drops nothing.
        view.update_in(cx, |this, window, cx| {
            this.cursor = 0;
            this.stream_new
                .update(cx, |field, cx| field.set_text("//st/child", window, cx));
            cx.notify();
        });
        click(cx, "new-child-stream");
        view.read_with(cx, |this, _| {
            assert!(this.stream_editor.is_some(), "{}", this.status);
        });
        click(cx, "streams-close");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Stream closed");
            assert!(this.stream_editor.is_none());
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn streams_copy_and_merge_after_a_look_and_refusal(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir().canonicalize().unwrap();
        let base = base.join(format!("fc-gpui-stream-ops-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let form = format!(
            "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n\nStream:\t//st/dev\n",
            base.display()
        );
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-streams"));
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let plan = |func: &'static str, args: Vec<&'static str>, line: &'static str| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some(func));
                let args: Vec<_> = args.iter().map(|arg| arg.as_bytes()).collect();
                assert_eq!(command.args(), args);
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", line),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let refusal = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-copy"));
                assert_eq!(command.args(), [&b"-n"[..], b"-S", b"//st/dev", b"-r"]);
                let said = [
                    ("code0", "822220069"),
                    (
                        "fmt0",
                        "Stream //st/dev needs 'merge' not 'copy' in this direction.",
                    ),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            })
        };
        let replies: Vec<Reply> = vec![
            workspace(),
            list(),
            workspace(),
            workspace(),
            plan(
                "user-copy",
                vec!["-n", "-S", "//st/dev", "-P", "//st/main"],
                "//st/main/a#1 - branch/sync from //st/dev/a#1",
            ),
            workspace(),
            refusal(),
            workspace(),
            plan(
                "user-merge",
                vec!["-n", "-S", "//st/dev"],
                "//st/main/a#1 - branch/sync from //st/dev/a#1",
            ),
            workspace(),
            plan(
                "user-merge",
                vec!["-n", "-S", "//st/dev", "-r"],
                "//st/dev/a#1 - branch/sync from //st/main/a#1",
            ),
            workspace(),
            plan(
                "user-merge",
                vec!["-S", "//st/dev", "-r"],
                "//st/dev/a#1 - integrate from //st/main/a#1",
            ),
            Box::new(|command, _| assert_eq!(command.func(), Some("user-changes"))),
            Box::new(|command, _| assert_eq!(command.func(), Some("user-changes"))),
            Box::new(|command, _| assert_eq!(command.func(), Some("user-opened"))),
        ];
        let (port, server) = serve_all(replies);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "streams");
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });
        // Copy to the chosen parent: preview, then cancel visibly.
        view.update_in(cx, |this, window, cx| {
            this.stream_parent
                .update(cx, |field, cx| field.set_text("//st/main", window, cx));
        });
        click(cx, "copy-to-parent");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        click(cx, "act");
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.status,
                "1 file new. Copy stream //st/dev to //st/main?"
            );
            assert!(matches!(this.ask, Some(act::Ask::Integrate(_))));
        });
        click(cx, "cancel-integration");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Not copied");
            assert!(this.ask.is_none() && this.preview.is_none());
        });

        // The server refuses the wrong direction; the reason stays visible.
        view.update_in(cx, |this, window, cx| {
            this.stream_parent
                .update(cx, |field, cx| field.set_text("", window, cx));
        });
        click(cx, "copy-from-parent");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("needs 'merge' not 'copy'"),
                "{}",
                this.status
            );
            assert!(this.ask.is_none() && this.preview.is_none());
        });

        // Merge to parent: preview and cancel without broadening.
        click(cx, "merge-to-parent");
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.status,
                "1 file new. Merge stream //st/dev to its parent?"
            );
        });
        click(cx, "cancel-integration");
        view.read_with(cx, |this, _| assert_eq!(this.status, "Not merged"));

        // Merge from parent: preview, confirm, and land on the open files.
        click(cx, "merge-from-parent");
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.status,
                "1 file new. Merge stream //st/dev from its parent?"
            );
        });
        click(cx, "confirm-integration");
        view.read_with(cx, |this, _| {
            assert!(
                this.status.starts_with("1 file") && this.status.contains("Look at the open files"),
                "{}",
                this.status
            );
            assert!(this.listed.is_none() && this.from.is_none() && !this.failed);
        });
        server.join().unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[gpui::test]
    fn a_moved_file_compares_against_its_old_name(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let print = |spec: &'static str, data: &'static str| -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-print"));
                assert_eq!(command.args(), [&b"-q"[..], spec.as_bytes()]);
                let text = [("data", data), ("func", "client-OutputText")];
                send(stream, &message(&text));
            })
        };
        let (port, server) = serve_all(vec![
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-files"));
                let row = [
                    ("code0", "352327915"),
                    ("fmt0", "%depotFile%"),
                    ("depotFile", "//depot/new"),
                    ("depotRev", "#2"),
                    ("action", "edit"),
                    ("change", "change 7"),
                    ("type", "text"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            }),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-filelog"));
                for row in [
                    vec![
                        ("code0", "402725097"),
                        ("fmt0", "%depotRev%"),
                        ("depotRev", "#2"),
                        ("action", "edit"),
                        ("change", "change 7"),
                        ("date", "2026/12/31"),
                        ("user", "ann"),
                        ("client", "ws"),
                        ("description", " 'why'"),
                        ("func", "client-Message"),
                    ],
                    vec![
                        ("code0", "402725097"),
                        ("fmt0", "%depotFile%"),
                        ("depotFile", "//depot/old"),
                        ("func", "client-Message"),
                    ],
                    vec![
                        ("code0", "402725097"),
                        ("fmt0", "%depotRev%"),
                        ("depotRev", "#1"),
                        ("action", "move/add"),
                        ("change", "change 6"),
                        ("date", "2026/12/31"),
                        ("user", "ann"),
                        ("client", "ws"),
                        ("description", " 'start'"),
                        ("func", "client-Message"),
                    ],
                ] {
                    send(stream, &message(&row));
                }
            }),
            print("//depot/old#1", "one\n"),
            print("//depot/new#2", "two\n"),
        ]);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//depot/new".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        view.update(cx, |this, cx| this.load(cx));
        cx.run_until_parked();
        click(cx, "history");
        view.read_with(cx, |this, _| {
            assert_eq!(this.listing.rows[1].path, "//depot/old");
        });
        click(cx, "mark");
        view.update(cx, |this, cx| {
            this.cursor = 1;
            cx.notify();
        });
        click(cx, "compare-marked");
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.status,
                "//depot/new#2 against //depot/old#1: lines added 1, removed 1"
            );
            assert!(this.preview.is_some());
        });
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(
            tree.contains("//depot/new#2 against //depot/old#1"),
            "{tree}"
        );
        server.join().unwrap();
    }

    #[gpui::test]
    fn saving_a_stream_changed_meanwhile_needs_no_write(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let ws = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let form = "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/w\n\nStream:\t//st/dev\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|_, stream| {
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let original = "Stream:\t//st/dev\n\nUpdate:\t2027/01/01 00:00:00\n\nAccess:\t2027/01/01 00:00:00\n\nOwner:\tann\n\nName:\tdev\n\nParent:\t//st/main\n\nType:\tdevelopment\n\nDescription:\n\told line\n\nOptions:\tallsubmit unlocked toparent fromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let elsewhere = original.replace("old line", "changed elsewhere");
        let replies: Vec<Reply> = vec![
            ws(),
            list(),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", original), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", elsewhere.as_str()), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
        ];
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "streams");
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });
        click(cx, "edit-stream");
        click(cx, "stream-description");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("local edit");
        click(cx, "streams-save");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed
                    && this.status.contains("was changed meanwhile")
                    && this.status.contains("Nothing saved"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_some() && this.running.is_none());
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn new_stream_paths_are_bounded_and_never_overwrite_existing_streams(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let ws = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let form = "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/w\n\nStream:\t//st/dev\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|_, stream| {
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let new_form = "# A ForceCraft Stream Specification.\n#\n\nStream:\t//st/new\n\nOwner:\tann\n\nName:\tnew\n\nParent:\tnone\n\nType:\tmainline\n\nDescription:\n\tCreated by ann.\n\nOptions:\tallsubmit unlocked notoparent nofromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let dev_form = "Stream:\t//st/dev\n\nUpdate:\t2027/01/01 00:00:00\n\nAccess:\t2027/01/01 00:00:00\n\nOwner:\tann\n\nName:\tdev\n\nParent:\t//st/main\n\nType:\tdevelopment\n\nDescription:\n\told line\n\nOptions:\tallsubmit unlocked toparent fromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let replies: Vec<Reply> = vec![
            ws(),
            list(),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(
                    command.args(),
                    [&b"-o"[..], b"-t", b"mainline", b"//st/dev"]
                );
                let fields = [("data", dev_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(
                    command.args(),
                    [&b"-o"[..], b"-t", b"mainline", b"//st/new"]
                );
                let fields = [("data", new_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", dev_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            ws(),
            list(),
        ];
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "streams");
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });

        // Flag-shaped names and parents are refused before any request.
        view.update_in(cx, |this, window, cx| {
            this.stream_new
                .update(cx, |field, cx| field.set_text("-d", window, cx));
        });
        click(cx, "new-child-stream");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("Stream:"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_none() && this.running.is_none());
        });

        // A flag-shaped selected parent is refused before any request too.
        view.update_in(cx, |this, window, cx| {
            this.stream_new
                .update(cx, |field, cx| field.set_text("//st/new", window, cx));
            this.listing.rows[0].path = "-d".into();
            cx.notify();
            let _ = window;
        });
        click(cx, "new-child-stream");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("Stream:"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_none() && this.running.is_none());
        });
        view.update(cx, |this, cx| {
            this.listing.rows[0].path = "//st/dev".into();
            cx.notify();
        });

        // The server's stored form proves the stream exists: refuse, no editor.
        view.update_in(cx, |this, window, cx| {
            this.stream_new
                .update(cx, |field, cx| field.set_text("//st/dev", window, cx));
        });
        click(cx, "new-stream");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed
                    && this.status.contains("exists")
                    && this.status.contains("Edit stream"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_none() && this.running.is_none());
        });

        // A genuinely new form edited to an existing path is refused before -i.
        view.update_in(cx, |this, window, cx| {
            this.stream_new
                .update(cx, |field, cx| field.set_text("//st/new", window, cx));
        });
        click(cx, "new-stream");
        view.read_with(cx, |this, _| assert!(this.stream_editor.is_some()));
        click(cx, "stream-path");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("//st/dev");
        click(cx, "streams-save");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("already exists"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_some() && this.running.is_none());
            assert_eq!(this.listing.rows.len(), 2);
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn stream_editor_pins_its_connection_and_shows_it(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let ws = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let form = "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/w\n\nStream:\t//st/dev\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|_, stream| {
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let dev_form = "Stream:\t//st/dev\n\nUpdate:\t2027/01/01 00:00:00\n\nAccess:\t2027/01/01 00:00:00\n\nOwner:\tann\n\nName:\tdev\n\nParent:\t//st/main\n\nType:\tdevelopment\n\nDescription:\n\told line\n\nOptions:\tallsubmit unlocked toparent fromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let replies: Vec<Reply> = vec![
            ws(),
            list(),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", dev_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
        ];
        let (port, server) = serve_all(replies);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            (cfg.user, cfg.client) = ("ann".into(), "ws".into());
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "streams");
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });
        click(cx, "edit-stream");
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(
            tree.contains(&format!("Edit stream //st/dev of ann on 127.0.0.1:{port}")),
            "{tree}"
        );
        click(cx, "streams-delete");
        view.read_with(cx, |this, _| {
            assert!(
                this.status
                    .contains("Delete stream //st/dev from ann on 127.0.0.1:"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_some() && this.running.is_none());
        });
        view.update_in(cx, |this, window, cx| {
            this.fields
                .user
                .update(cx, |field, cx| field.set_text("bob", window, cx));
        });
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert!(this.stream_editor.is_some()));
        click(cx, "streams-save");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("Connection changed"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_some() && this.running.is_none());
        });
        click(cx, "streams-delete");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed
                    && this.status.contains("Connection changed")
                    && this.status.contains("Nothing deleted"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_some());
        });
        view.update_in(cx, |this, window, cx| {
            this.fields
                .user
                .update(cx, |field, cx| field.set_text("ann", window, cx));
        });
        cx.run_until_parked();
        click(cx, "streams-close");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Stream closed");
            assert!(this.stream_editor.is_none());
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn all_editable_stream_fields_are_saved(cx: &mut TestAppContext) {
        use forcecraft_client::protocol::decode;
        use query::tests::{message, serve_all, Reply};
        let ws = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let form = "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/w\n\nStream:\t//st/dev\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|_, stream| {
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let dev_form = "Stream:\t//st/dev\n\nUpdate:\t2027/01/01 00:00:00\n\nAccess:\t2027/01/01 00:00:00\n\nOwner:\tann\n\nName:\tdev\n\nParent:\t//st/main\n\nType:\tdevelopment\n\nDescription:\n\told line\n\nOptions:\tallsubmit unlocked toparent fromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let replies: Vec<Reply> = vec![
            ws(),
            list(),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", dev_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", dev_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-i"[..]]);
                let ask = [
                    ("confirm", "dm-UpdateStreamSpec"),
                    ("func", "client-InputData"),
                ];
                send(stream, &message(&ask));
                let sent = decode(stream).unwrap().unwrap();
                let text = sent.get_str("data").unwrap();
                for part in [
                    "Stream:\t//st/dev\n",
                    "Name:\tnew title\n",
                    "Parent:\t//st/other\n",
                    "Type:\trelease\n",
                    "Options:\tallsubmit unlocked\n",
                    "ParentView:\tnoinherit\n",
                    "Paths:\n\tshare src/...\n",
                ] {
                    assert!(text.contains(part), "{part} missing from {text}");
                }
                let said = [
                    ("code0", "301996258"),
                    ("fmt0", "Stream //st/dev saved."),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            }),
            ws(),
            list(),
        ];
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let edit = |id: &'static str, text: &'static str, cx: &mut gpui::VisualTestContext| {
            click(cx, id);
            cx.simulate_keystrokes("ctrl-a");
            cx.simulate_input(text);
        };
        click(cx, "streams");
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });
        click(cx, "edit-stream");
        edit("stream-name", "new title", cx);
        edit("stream-parent", "//st/other", cx);
        edit("stream-kind", "release", cx);
        edit("stream-options", "allsubmit unlocked", cx);
        edit("stream-parent-view", "noinherit", cx);
        edit("stream-paths", "share src/...", cx);
        click(cx, "streams-save");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Stream //st/dev saved.");
            assert!(this.stream_editor.is_none() && !this.failed);
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn closing_a_changed_stream_asks_and_window_close_confirms(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let ws = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let form = "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/w\n\nStream:\t//st/dev\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|_, stream| {
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let new_form = "# A ForceCraft Stream Specification.\n#\n\nStream:\t//st/new\n\nOwner:\tann\n\nName:\tnew\n\nParent:\tnone\n\nType:\tmainline\n\nDescription:\n\tCreated by ann.\n\nOptions:\tallsubmit unlocked notoparent nofromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let template = || -> Reply {
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(
                    command.args(),
                    [&b"-o"[..], b"-t", b"mainline", b"//st/new"]
                );
                let fields = [("data", new_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let replies: Vec<Reply> = vec![ws(), list(), template(), template()];
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "streams");
        view.update_in(cx, |this, window, cx| {
            this.stream_new
                .update(cx, |field, cx| field.set_text("//st/new", window, cx));
        });
        click(cx, "new-stream");
        click(cx, "stream-description");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("changed once");
        click(cx, "streams-close");
        view.read_with(cx, |this, _| {
            assert!(this.stream_editor.is_some());
            assert!(
                this.status.contains("Changes are not saved"),
                "{}",
                this.status
            );
        });
        click(cx, "streams-close");
        view.read_with(cx, |this, _| {
            assert!(this.stream_editor.is_none());
            assert_eq!(this.status, "Stream closed");
        });

        click(cx, "new-stream");
        click(cx, "stream-description");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("changed twice");
        view.update(cx, |this, cx| {
            assert!(!this.may_close(cx));
        });
        view.read_with(cx, |this, _| {
            assert!(this.stream_editor.is_some());
            assert!(
                this.status.contains("Changes are not saved"),
                "{}",
                this.status
            );
        });
        view.update(cx, |this, cx| assert!(this.may_close(cx)));
        click(cx, "streams-close");
        view.read_with(cx, |this, _| assert!(this.stream_editor.is_none()));
        server.join().unwrap();
    }

    #[gpui::test]
    fn a_stream_delete_refusal_keeps_the_editor(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let ws = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let form = "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/w\n\nStream:\t//st/dev\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|_, stream| {
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let dev_form = "Stream:\t//st/dev\n\nUpdate:\t2027/01/01 00:00:00\n\nAccess:\t2027/01/01 00:00:00\n\nOwner:\tann\n\nName:\tdev\n\nParent:\t//st/main\n\nType:\tdevelopment\n\nDescription:\n\told line\n\nOptions:\tallsubmit unlocked toparent fromparent mergedown\n\nParentView:\tinherit\n\nPaths:\n\tshare ...\n";
        let replies: Vec<Reply> = vec![
            ws(),
            list(),
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-o"[..], b"//st/dev"]);
                let fields = [("data", dev_form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-stream"));
                assert_eq!(command.args(), [&b"-d"[..], b"//st/dev"]);
                let said = [
                    ("code0", "822220069"),
                    (
                        "fmt0",
                        "Stream '//st/dev' has child streams; cannot delete until they are removed.",
                    ),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            }),
            ws(),
            list(),
        ];
        let (port, server) = serve_all(replies);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "streams");
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });
        click(cx, "edit-stream");
        click(cx, "streams-delete");
        click(cx, "streams-delete");
        view.read_with(cx, |this, _| {
            assert!(
                this.failed && this.status.contains("has child streams"),
                "{}",
                this.status
            );
            assert!(this.stream_editor.is_some() && this.running.is_none());
            assert_eq!(this.listing.rows.len(), 2);
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn branch_folder_and_plan_steps_clear_on_edit_and_stop(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir();
        let form = format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n", base.display());
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let replies: Vec<Reply> = vec![
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-files"));
                let row = [
                    ("code0", "352327915"),
                    ("fmt0", "%depotFile%"),
                    ("depotFile", "//depot/a"),
                    ("depotRev", "#2"),
                    ("action", "edit"),
                    ("change", "change 7"),
                    ("type", "text"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            }),
            workspace(),
            workspace(),
            workspace(),
            workspace(),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-integrate"));
                assert_eq!(command.args(), [&b"-n"[..], b"-b", b"br"]);
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", "//new/a#1 - branch/sync from //depot/a#1"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            }),
        ];
        let (port, server) = serve_all(replies);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let branch = |text: &'static str, cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |this, window, cx| {
                this.branch
                    .update(cx, |field, cx| field.set_text(text, window, cx));
            });
        };
        view.update(cx, |this, cx| this.load(cx));
        cx.run_until_parked();

        branch("br", cx);
        click(cx, "integrate-branch");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        click(cx, "integrate-stop");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Not integrated");
            assert!(this.ask.is_none() && this.preview.is_none());
        });

        click(cx, "integrate-branch");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        branch("br2", cx);
        view.read_with(cx, |this, _| {
            assert!(this.ask.is_none() && this.preview.is_none());
            assert!(
                this.status.contains("Branch spec changed"),
                "{}",
                this.status
            );
        });
        assert!(cx.debug_bounds("integrate-stop").is_none());

        branch("br", cx);
        click(cx, "integrate-branch");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        click(cx, "act");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file new. Integrate branch br?");
            assert!(matches!(this.ask, Some(act::Ask::Integrate(_))));
        });
        branch("br3", cx);
        view.read_with(cx, |this, _| {
            assert!(this.ask.is_none() && this.preview.is_none());
            assert!(
                this.status.contains("Branch spec changed"),
                "{}",
                this.status
            );
        });
        assert!(cx.debug_bounds("confirm-integration").is_none());
        server.join().unwrap();
    }

    #[gpui::test]
    fn stream_folder_and_plan_steps_clear_on_edit_and_escape(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let base = std::env::temp_dir();
        let form = format!(
            "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n\nStream:\t//st/dev\n",
            base.display()
        );
        let workspace = || -> Reply {
            let form = form.clone();
            Box::new(move |command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            })
        };
        let list = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-streams"));
                for (name, kind, parent) in [
                    ("//st/dev", "development", "//st/main"),
                    ("//st/main", "mainline", "none"),
                ] {
                    let row = [
                        ("code0", "352328178"),
                        ("fmt0", "Stream %stream%"),
                        ("stream", name),
                        ("type", kind),
                        ("parent", parent),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let replies: Vec<Reply> = vec![
            workspace(),
            list(),
            workspace(),
            workspace(),
            workspace(),
            workspace(),
            workspace(),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-copy"));
                assert_eq!(
                    command.args(),
                    [&b"-n"[..], b"-S", b"//st/dev", b"-P", b"//st/main"]
                );
                let said = [
                    ("code0", "318773544"),
                    ("fmt0", "//st/main/a#1 - branch/sync from //st/dev/a#1"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&said));
            }),
        ];
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let parent = |text: &'static str, cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |this, window, cx| {
                this.stream_parent
                    .update(cx, |field, cx| field.set_text(text, window, cx));
            });
        };
        click(cx, "streams");
        view.update(cx, |this, cx| {
            this.cursor = 0;
            cx.notify();
        });

        click(cx, "copy-to-parent");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        click(cx, "integrate-stop");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Not copied");
            assert!(this.ask.is_none() && this.preview.is_none());
        });

        click(cx, "copy-to-parent");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        parent("//st/main", cx);
        view.read_with(cx, |this, _| {
            assert!(this.ask.is_none() && this.preview.is_none());
            assert!(
                this.status.contains("Parent stream changed"),
                "{}",
                this.status
            );
        });
        assert!(cx.debug_bounds("integrate-stop").is_none());

        click(cx, "copy-to-parent");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Not copied");
            assert!(this.ask.is_none() && this.preview.is_none());
        });

        click(cx, "copy-to-parent");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
        });
        click(cx, "act");
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.status,
                "1 file new. Copy stream //st/dev to //st/main?"
            );
            assert!(matches!(this.ask, Some(act::Ask::Integrate(_))));
        });
        parent("//st/main2", cx);
        view.read_with(cx, |this, _| {
            assert!(this.ask.is_none() && this.preview.is_none());
            assert!(
                this.status.contains("Parent stream changed"),
                "{}",
                this.status
            );
        });
        assert!(cx.debug_bounds("confirm-integration").is_none());
        server.join().unwrap();
    }

    #[gpui::test]
    fn editing_the_target_during_a_folder_question_clears_the_request(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let replies: Vec<Reply> = vec![
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-files"));
                let row = [
                    ("code0", "352327915"),
                    ("fmt0", "%depotFile%"),
                    ("depotFile", "//depot/a"),
                    ("depotRev", "#2"),
                    ("action", "edit"),
                    ("change", "change 7"),
                    ("type", "text"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            }),
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-client"));
                let base = std::env::temp_dir();
                let form = format!("Client:\tws\n\nUpdate:\tnow\n\nRoot:\t{}\n", base.display());
                let fields = [("data", &*form), ("func", "client-OutputData")];
                send(stream, &message(&fields));
            }),
        ];
        let (port, server) = serve_all(replies);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/...".into(), window, cx)
        });
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        let target = |text: &'static str, cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |this, window, cx| {
                this.path
                    .update(cx, |field, cx| field.set_text(text, window, cx));
            });
        };
        view.update(cx, |this, cx| this.load(cx));
        cx.run_until_parked();
        click(cx, "integrate");
        view.read_with(cx, |this, _| assert!(this.from.is_some()));
        target("//new/a", cx);
        click(cx, "integrate-here");
        view.read_with(cx, |this, _| {
            assert!(this.status.contains("workspace is in"), "{}", this.status);
            assert!(matches!(this.ask, Some(act::Ask::Folder(..))));
        });
        target("//new/b", cx);
        view.read_with(cx, |this, _| {
            assert!(this.ask.is_none() && this.preview.is_none());
            assert!(
                this.status.contains("Depot path changed"),
                "{}",
                this.status
            );
            assert!(this.from.is_some());
        });
        click(cx, "integrate-stop");
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "Not integrated");
            assert!(this.from.is_none() && this.ask.is_none());
        });
        server.join().unwrap();
    }

    #[gpui::test]
    fn branch_and_parent_edits_do_not_cancel_unrelated_refreshes(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(1), None, "//...".into(), window, cx)
        });
        view.update(cx, |this, cx| {
            let _ = this.occupy("Loading…", cx);
            assert_eq!(this.running_kind, act::RunningKind::Other);
        });
        view.update_in(cx, |this, window, cx| {
            this.branch
                .update(cx, |field, cx| field.set_text("br", window, cx));
        });
        view.read_with(cx, |this, _| {
            assert!(!this.running.as_ref().unwrap().is_cancelled());
            assert!(this.stale.is_none());
        });
        view.update(cx, |this, cx| {
            let row = Row {
                kind: Kind::Depot,
                path: "//depot/a".into(),
                rev: "#2".into(),
                ..Row::default()
            };
            this.listed = Some("//depot/...".into());
            this.finish(
                Ok(Listing {
                    rows: vec![row],
                    ..Listing::default()
                }),
                cx,
            );
        });
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "1 file");
            assert_eq!(this.listing.rows.len(), 1);
            assert!(this.running.is_none());
        });

        view.update(cx, |this, cx| {
            let _ = this.occupy("Loading…", cx);
        });
        view.update_in(cx, |this, window, cx| {
            this.stream_parent
                .update(cx, |field, cx| field.set_text("//st/main", window, cx));
        });
        view.read_with(cx, |this, _| {
            assert!(!this.running.as_ref().unwrap().is_cancelled());
            assert!(this.stale.is_none());
        });
        view.update(cx, |this, cx| {
            this.listed = None;
            this.finish(Ok(Listing::default()), cx);
        });
        view.read_with(cx, |this, _| {
            assert_eq!(this.status, "No open files");
            assert!(this.running.is_none());
        });

        view.update(cx, |this, cx| {
            let _ = this.occupy("Looking…", cx);
            this.running_kind = act::RunningKind::Branch;
        });
        view.update_in(cx, |this, window, cx| {
            this.branch
                .update(cx, |field, cx| field.set_text("br2", window, cx));
        });
        view.read_with(cx, |this, _| {
            assert!(this.running.as_ref().unwrap().is_cancelled());
            assert_eq!(this.stale, Some("Branch spec changed"));
        });
        view.update(cx, |this, _cx| {
            this.running = None;
            this.running_kind = act::RunningKind::Other;
            this.stale = None;
        });

        view.update(cx, |this, cx| {
            let _ = this.occupy("Looking…", cx);
            this.running_kind = act::RunningKind::Stream;
        });
        view.update_in(cx, |this, window, cx| {
            this.stream_parent
                .update(cx, |field, cx| field.set_text("//st/other", window, cx));
        });
        view.read_with(cx, |this, _| {
            assert!(this.running.as_ref().unwrap().is_cancelled());
            assert_eq!(this.stale, Some("Parent stream changed"));
        });
    }

    #[gpui::test]
    fn an_integration_source_clears_on_back_and_reload(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let files = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-files"));
                let row = [
                    ("code0", "352327915"),
                    ("fmt0", "%depotFile%"),
                    ("depotFile", "//depot/a"),
                    ("depotRev", "#2"),
                    ("action", "edit"),
                    ("change", "change 7"),
                    ("type", "text"),
                    ("func", "client-Message"),
                ];
                send(stream, &message(&row));
            })
        };
        let history = || -> Reply {
            Box::new(|command, stream| {
                assert_eq!(command.func(), Some("user-filelog"));
                for (rev, action, change) in [("#2", "edit", "change 7"), ("#1", "add", "change 6")]
                {
                    let row = [
                        ("code0", "402725097"),
                        ("fmt0", "%depotRev%"),
                        ("depotRev", rev),
                        ("action", action),
                        ("change", change),
                        ("date", "2026/12/31"),
                        ("user", "ann"),
                        ("client", "ws"),
                        ("description", " 'why'"),
                        ("func", "client-Message"),
                    ];
                    send(stream, &message(&row));
                }
            })
        };
        let replies: Vec<Reply> = vec![files(), history(), history(), files()];
        let (port, server) = serve_all(replies);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), None, "//depot/...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let at = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
        };
        view.update(cx, |this, cx| this.load(cx));
        cx.run_until_parked();
        click(cx, "history");
        click(cx, "integrate-rev");
        view.read_with(cx, |this, _| {
            assert_eq!(this.from.as_deref(), Some("//depot/a#2"));
        });
        click(cx, "back");
        view.read_with(cx, |this, _| {
            assert!(this.from.is_none());
            assert!(this.listed.as_deref() == Some("//depot/..."));
        });
        assert!(cx.debug_bounds("integrate-here").is_none());

        click(cx, "history");
        click(cx, "integrate-rev");
        view.read_with(cx, |this, _| {
            assert_eq!(this.from.as_deref(), Some("//depot/a#2"));
        });
        cx.simulate_keystrokes("ctrl-r");
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert!(this.from.is_none());
            assert!(this.listed.as_deref() == Some("//depot/..."));
            assert_eq!(this.listing.rows.len(), 1);
        });
        assert!(cx.debug_bounds("integrate-here").is_none());
        server.join().unwrap();
    }

    #[gpui::test]
    fn keys_do_what_the_buttons_do_and_never_answer_a_question(cx: &mut TestAppContext) {
        use query::tests::{message, serve_all, Reply};
        let asks = |func: &'static str, last: &'static str| -> Reply {
            Box::new(move |command, out| {
                assert_eq!(command.func(), Some(func));
                if !last.is_empty() {
                    assert_eq!(command.args().last(), Some(&last.as_bytes()));
                }
                if func == "user-files" {
                    send(out, &file(7));
                }
            })
        };
        let form = || -> Reply {
            Box::new(|command, out| {
                assert_eq!(command.func(), Some("user-client"));
                let form = "Client:\tws\n\nUpdate:\tnow\n\nRoot:\t/tmp\n";
                let fields = [("data", form), ("func", "client-OutputData")];
                send(out, &message(&fields));
            })
        };
        let (port, server) = serve_all(vec![
            asks("user-files", "//depot/..."),
            form(),
            asks("user-files", "//depot/..."),
            asks("user-labels", ""),
            asks("user-jobs", ""),
            asks("user-changes", "//depot/other/..."),
        ]);
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut cfg = test_config(port);
            cfg.client = "ws".into();
            Browser::new(cfg, None, "//depot/...".into(), window, cx)
        });
        let press = |cx: &mut gpui::VisualTestContext, key: &str| {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
        };
        // Nothing is chosen yet.
        for key in ["ctrl-e", "ctrl-shift-g", "ctrl-d", "ctrl-t", "f2", "ctrl-s"] {
            press(cx, key);
            view.read_with(cx, |this, _| {
                assert!(this.failed && this.running.is_none(), "{key}")
            });
        }
        press(cx, "f5");
        view.read_with(cx, |this, _| assert_eq!(this.status, "1 file"));
        // The folder is asked about, and the same key gives no answer.
        press(cx, "ctrl-e");
        view.read_with(cx, |this, _| {
            assert!(matches!(this.ask, Some(act::Ask::Folder(..))))
        });
        press(cx, "f1");
        view.read_with(cx, |this, _| {
            assert!(this.ask.is_none() && this.preview.is_some());
            assert!(this.status.starts_with("Keys"), "{}", this.status);
        });
        press(cx, "escape");
        view.read_with(cx, |this, _| assert!(this.preview.is_none()));
        // The list that is there, not the path that is being typed.
        view.update_in(cx, |this, window, cx| {
            let path = this.path.clone();
            path.update(cx, |path, cx| {
                path.set_text("//depot/other/...", window, cx)
            });
        });
        press(cx, "f5");
        view.read_with(cx, |this, _| {
            assert_eq!(this.listed.as_deref(), Some("//depot/..."))
        });
        press(cx, "ctrl-4");
        press(cx, "ctrl-6");
        press(cx, "ctrl-2");
        server.join().unwrap();
        press(cx, "ctrl-g");
        view.update_in(cx, |this, window, cx| {
            assert!(this.path.read(cx).focus().is_focused(window));
        });
    }

    #[gpui::test]
    fn the_theme_is_changed_and_kept(cx: &mut TestAppContext) {
        let dir = history::tests::Dir::new("theme-button");
        let file = dir.file();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut browser = Browser::new(test_config(1), None, "//...".into(), window, cx);
            browser.theme_file = file.clone();
            browser
        });
        for theme in [Theme::Light, Theme::System, Theme::Dark] {
            let at = cx.debug_bounds("theme").unwrap().center();
            cx.simulate_click(at, Modifiers::default());
            cx.run_until_parked();
            view.read_with(cx, |this, _| assert!(this.theme == theme && !this.failed));
            assert_eq!(Theme::load(&file), theme);
        }
        // Not kept, but still followed, and said.
        view.update(cx, |this, _| this.theme_file = PathBuf::new());
        let at = cx.debug_bounds("theme").unwrap().center();
        cx.simulate_click(at, Modifiers::default());
        view.read_with(cx, |this, _| {
            assert!(this.theme == Theme::Light && this.status.contains("not kept"));
        });
    }

    #[gpui::test]
    fn a_connection_is_remembered_only_when_asked(cx: &mut TestAppContext) {
        let dir = history::tests::Dir::new("window");
        let open = |workspace: &str, cx: &mut TestAppContext| {
            let (path, workspace) = (dir.file(), workspace.to_string());
            let (view, cx) = cx.add_window_view(|window, cx| {
                // Nothing listens here, and nothing may try to connect.
                let mut cfg = test_config(1);
                (cfg.user, cfg.client) = ("ann".into(), workspace);
                let mut browser = Browser::new(cfg, None, "//...".into(), window, cx);
                browser.history = path;
                browser.sync_history(None, cx);
                browser
            });
            cx.run_until_parked();
            (view, cx.clone())
        };
        cx.update(bind_keys);
        let (view, mut first) = open("ann-dev", cx);
        first.simulate_accessibility_activation();
        assert!(!dir.file().exists());

        first.simulate_keystrokes("tab tab enter");
        // Buttons act when the key is released.
        first.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        first.run_until_parked();
        view.read_with(&first, |this, _| {
            assert_eq!(this.remembered, this.known);
            assert!(!this.syncing && this.history_error.is_none());
        });
        let tree = first.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("Forget workspace ann-dev"), "{tree}");

        // A later start lists it, without choosing it or contacting anyone.
        let (view, mut second) = open("other", cx);
        view.read_with(&second, |this, cx| {
            assert_eq!(this.known.len(), 2);
            assert_eq!(this.remembered, this.known[1..]);
            assert_eq!(this.fields.read(cx), this.known[0]);
            assert!(this.running.is_none());
            assert_eq!(this.status, "Not loaded");
        });
        let forget = second.debug_bounds("history-1").unwrap().center();
        second.simulate_click(forget, Modifiers::default());
        second.run_until_parked();
        view.read_with(&second, |this, _| assert!(this.remembered.is_empty()));
        assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), "[]");

        // A failure is shown and changes nothing.
        std::fs::write(dir.file(), "not ours").unwrap();
        second.simulate_click(forget, Modifiers::default());
        second.run_until_parked();
        view.read_with(&second, |this, _| {
            assert!(this.history_error.is_some() && this.remembered.is_empty());
        });
        assert!(second.debug_bounds("history-error").is_some());
        assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), "not ours");
    }
}
