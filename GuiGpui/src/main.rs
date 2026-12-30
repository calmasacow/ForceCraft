//! `forcecraft-gpui`: opt-in feasibility slice of a native GPUI client.
//!
//! Usage: `forcecraft-gpui [//depot/path/...]`
//!
//! Connection settings come from the same environment and settings files as
//! `fcc`. Nothing is sent until the user asks for a listing.

mod history;
mod path_input;
mod query;
mod shell;

use forcecraft_client::net::{CancelToken, ProxyConfig, CANCELLED};
use forcecraft_client::session::Config;
use gpui::{
    actions, div, prelude::*, px, rgb, size, uniform_list, App, Bounds, Context, Div, Entity,
    FocusHandle, FontWeight, KeyBinding, Role, ScrollStrategy, SharedString, TitlebarOptions,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use path_input::{PathEvent, PathInput};
use query::{Listing, Row};
use shell::{Connection, Fields};
use std::ops::Range;
use std::path::PathBuf;

actions!(
    forcecraft_gpui,
    [
        Load,
        Cancel,
        FocusNext,
        FocusPrevious,
        PageUp,
        PageDown,
        Top,
        Bottom
    ]
);

const BACKGROUND: u32 = 0x14171c;
const PANEL: u32 = 0x1b1f26;
const STRIPE: u32 = 0x181c22;
const HOVER: u32 = 0x262c36;
const BORDER: u32 = 0x2e3540;
const TEXT: u32 = 0xe4e8ee;
const MUTED: u32 = 0x9aa5b4;
const ACCENT: u32 = 0x7cc4ff;
const ERROR: u32 = 0xff9b8f;
const SELECTION: u32 = 0x2f5578;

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
    /// Connections to switch between: the first one, each remembered one and
    /// each that answered.
    known: Vec<Connection>,
    /// What the history file holds, as far as this window knows.
    remembered: Vec<Connection>,
    history: PathBuf,
    history_error: Option<SharedString>,
    /// Set while the history file is read or written; one change at a time.
    syncing: bool,
    /// The connection `listing` was requested from.
    source: Connection,
    path: Entity<PathInput>,
    /// The path `listing` was requested for; the editor may have moved on.
    listed: String,
    listing: Listing,
    status: SharedString,
    failed: bool,
    /// Set while the single worker is alive. A cancelled worker keeps the slot
    /// until it returns, so repeated clicks can never pile up threads.
    running: Option<CancelToken>,
    /// Set when an edit under the worker made its result unwanted; says why.
    stale: Option<&'static str>,
    visible: Range<usize>,
    scroll: UniformListScrollHandle,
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
        Self {
            cfg,
            proxy,
            fields,
            found: None,
            known: vec![first],
            remembered: Vec::new(),
            history: PathBuf::new(),
            history_error: None,
            syncing: false,
            source: Connection::default(),
            path,
            listed: String::new(),
            listing: Listing::default(),
            status: "Not loaded".into(),
            failed: false,
            running: None,
            stale: None,
            visible: 0..0,
            scroll: UniformListScrollHandle::new(),
            focus,
        }
    }

    fn path_event(&mut self, _: Entity<PathInput>, event: &PathEvent, cx: &mut Context<Self>) {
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
            self.listing = Listing::default();
            // Choosing one of the found workspaces keeps the others on offer.
            let now = self.fields.read(cx);
            self.found
                .take_if(|found| (&found.server, &found.user) != (&now.server, &now.user));
        }
        self.field_event(event, CONNECTION_CHANGED, cx);
    }

    fn field_event(&mut self, event: &PathEvent, changed: &'static str, cx: &mut Context<Self>) {
        self.failed = matches!(event, PathEvent::PasteRefused);
        self.status = match event {
            PathEvent::PasteRefused => format!(
                "Nothing pasted: a field holds one line of at most {} bytes",
                path_input::MAX_BYTES
            )
            .into(),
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

    fn refuse(&mut self, reason: String, cx: &mut Context<Self>) {
        self.failed = true;
        self.status = reason.into();
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let Ok(path) = query::depot_path(self.path.read(cx).text()) else {
            let reason = "Enter a depot path that starts with //, such as //depot/...";
            return self.refuse(reason.into(), cx);
        };
        let cancel = CancelToken::new();
        self.running = Some(cancel.clone());
        self.stale = None;
        self.source = Connection::of(&cfg);
        self.listed = path.clone();
        self.listing = Listing::default();
        self.failed = false;
        self.status = "Loading…".into();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        let proxy = self.proxy.clone();
        let work =
            cx.background_spawn(async move { query::list(&cfg, &path, &cancel, proxy.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            // The window may be gone by now; there is nothing left to update.
            let _ = this.update(cx, |this, cx| this.finish(result, cx));
        })
        .detach();
        cx.notify();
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
        let cancel = CancelToken::new();
        self.running = Some(cancel.clone());
        self.stale = None;
        self.found = None;
        self.failed = false;
        self.status = "Looking for workspaces…".into();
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
        }
    }

    /// Frees the worker slot. Returns the result only if it is still wanted.
    fn settle<T>(&mut self, result: Result<T, String>, cx: &mut Context<Self>) -> Option<T> {
        self.running = None;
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
        self.status = match (listing.rows.len(), listing.truncated, &listing.notice) {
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

    fn scroll_to(&self, ix: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        let last = self.listing.rows.len().saturating_sub(1);
        self.scroll.scroll_to_item_strict(ix.min(last), strategy);
        cx.notify();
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
    }

    fn table(&self, cx: &mut Context<Self>) -> Div {
        let count = self.listing.rows.len();
        // Rows stay readable while the path is edited, under their own path.
        let file = match count {
            0 => "File".into(),
            _ => format!("Files in {}", self.listed),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                cells([&file, "Rev", "Action", "Change", "Type"].map(SharedString::new))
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
                            None => "No files to show. Press Ctrl+R to load.",
                        }),
                )
            })
            .when(count > 0, |s| {
                s.child(
                    uniform_list("files", count, cx.processor(Self::rows))
                        .track_scroll(&self.scroll)
                        .flex_1()
                        .min_h_0(),
                )
            })
    }

    /// Builds only the rows the list asks for.
    fn rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Vec<gpui::Stateful<Div>> {
        // Measuring asks for one row; keep the range that was really shown.
        if range.len() > 1 {
            self.visible = range.clone();
        }
        range
            .filter_map(|ix| Some((ix, self.listing.rows.get(ix)?)))
            .map(|(ix, row)| {
                let Row {
                    path,
                    rev,
                    action,
                    change,
                    filetype,
                } = row.clone();
                let label = format!("{path}, {rev}, {action}, {change}, {filetype}");
                cells([path, rev, action, change, filetype].map(SharedString::from))
                    .id(ix)
                    .debug_selector(|| format!("row-{ix}"))
                    .role(Role::Row)
                    .aria_row_index(ix)
                    .aria_label(label)
                    .when(ix % 2 == 1, |s| s.bg(rgb(STRIPE)))
                    .hover(|s| s.bg(rgb(HOVER)))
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("browser")
            .role(Role::Application)
            .aria_label("ForceCraft depot browser")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Load, _, cx| this.load(cx)))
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
                            .child(self.header(cx))
                            .child(self.table(cx)),
                    ),
            )
            .child(
                div()
                    .id("status")
                    .role(Role::Status)
                    .aria_label(self.status.clone())
                    .px_4()
                    .py_2()
                    .bg(rgb(PANEL))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .text_sm()
                    .text_color(rgb(if self.failed { ERROR } else { MUTED }))
                    .child(self.status.clone()),
            )
    }
}

fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-r", Load, None),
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
            cx.new(|cx| {
                let mut browser = Browser::new(cfg, proxy, path, window, cx);
                browser.history = history;
                browser.sync_history(None, cx);
                browser
            })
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

    /// From a new window: past the one connection, its history button, its
    /// three fields and the workspace search.
    const TO_PATH: &str = "tab tab tab tab tab tab tab";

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
            assert_eq!(this.listed, "//depot/main/...");
        });

        // Rows on screen keep the path they came from; tab moves to the button.
        cx.simulate_keystrokes("end backspace tab x");
        view.read_with(cx, |this, cx| {
            assert_eq!(this.path.read(cx).text(), "//depot/main/..");
            assert_eq!(this.listed, "//depot/main/...");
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
        cx.simulate_keystrokes("tab tab tab end x");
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
        cx.simulate_keystrokes("tab tab tab tab tab ctrl-a backspace");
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
