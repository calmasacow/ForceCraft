//! `forcecraft-gpui`: opt-in feasibility slice of a native GPUI client.
//!
//! Usage: `forcecraft-gpui [//depot/path/...]`
//!
//! Connection settings come from the same environment and settings files as
//! `fcc`. Nothing is sent until the user asks for a listing.

mod path_input;
mod query;

use forcecraft_client::net::{CancelToken, CANCELLED};
use forcecraft_client::session::Config;
use gpui::{
    actions, div, prelude::*, px, rgb, size, uniform_list, App, Bounds, Context, Div, Entity,
    FocusHandle, FontWeight, KeyBinding, Role, ScrollStrategy, SharedString, TitlebarOptions,
    UniformListScrollHandle, Window, WindowBounds, WindowOptions,
};
use path_input::{PathEvent, PathInput};
use query::{Listing, Row};
use std::ops::Range;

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

struct Browser {
    cfg: Config,
    path: Entity<PathInput>,
    /// The path `listing` was requested for; the editor may have moved on.
    listed: String,
    listing: Listing,
    status: SharedString,
    failed: bool,
    /// Set while the single worker is alive. A cancelled worker keeps the slot
    /// until it returns, so repeated clicks can never pile up threads.
    running: Option<CancelToken>,
    /// The path was edited under the worker, so its result is not wanted.
    stale: bool,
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
    fn new(cfg: Config, path: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let path = cx.new(|cx| PathInput::new(path, cx));
        cx.subscribe(&path, Self::path_event).detach();
        Self {
            cfg,
            path,
            listed: String::new(),
            listing: Listing::default(),
            status: "Not loaded".into(),
            failed: false,
            running: None,
            stale: false,
            visible: 0..0,
            scroll: UniformListScrollHandle::new(),
            focus,
        }
    }

    fn path_event(&mut self, _: Entity<PathInput>, event: &PathEvent, cx: &mut Context<Self>) {
        self.failed = matches!(event, PathEvent::PasteRefused);
        self.status = match event {
            PathEvent::PasteRefused => format!(
                "Nothing pasted: a path is one line of at most {} bytes",
                path_input::MAX_BYTES
            )
            .into(),
            PathEvent::Edited => {
                if let Some(token) = &self.running {
                    token.cancel();
                    self.stale = true;
                }
                PATH_CHANGED.into()
            }
        };
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Ok(path) = query::depot_path(self.path.read(cx).text()) else {
            self.failed = true;
            self.status = "Enter a depot path that starts with //, such as //depot/...".into();
            cx.notify();
            return;
        };
        let cancel = CancelToken::new();
        self.running = Some(cancel.clone());
        self.stale = false;
        self.listed = path.clone();
        self.listing = Listing::default();
        self.failed = false;
        self.status = "Loading…".into();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        let cfg = self.cfg.clone();
        let work = cx.background_spawn(async move { query::list(&cfg, &path, &cancel) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            // The window may be gone by now; there is nothing left to update.
            let _ = this.update(cx, |this, cx| this.finish(result, cx));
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

    fn finish(&mut self, result: Result<Listing, String>, cx: &mut Context<Self>) {
        self.running = None;
        // The worker may have succeeded just before the edit cancelled it.
        if std::mem::take(&mut self.stale) {
            self.failed = false;
            self.status = PATH_CHANGED.into();
            cx.notify();
            return;
        }
        match result {
            Ok(listing) => {
                self.status = match (listing.rows.len(), listing.truncated, &listing.notice) {
                    (n, true, _) => format!("First {n} files; narrow the path to see the rest"),
                    (0, _, Some(notice)) => notice.clone(),
                    (n, _, Some(notice)) => format!("{n} files · {notice}"),
                    (1, ..) => "1 file".into(),
                    (n, ..) => format!("{n} files"),
                }
                .into();
                self.listing = listing;
            }
            Err(error) => {
                self.failed = error != CANCELLED;
                self.status = error.into();
            }
        }
        cx.notify();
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
            .items_center()
            .gap_4()
            .px_4()
            .py_3()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div().flex_1().min_w_0().child(self.path.clone()).child(
                    div()
                        .truncate()
                        .pt_1()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(format!(
                            "{} on {} · {}",
                            self.cfg.user,
                            self.cfg.addr.key(),
                            self.cfg.client
                        )),
                ),
            )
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
            .aria_label("ForceCraft depot files")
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
            .child(self.header(cx))
            .child(self.table(cx))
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
fn startup() -> Result<(Config, String), String> {
    let mut args = std::env::args().skip(1);
    let path = query::depot_path(&args.next().unwrap_or_else(|| "//...".into()))?;
    if args.next().is_some() {
        return Err("usage: forcecraft-gpui [//depot/path/...]".into());
    }
    let cwd = std::env::current_dir().map_err(|e| format!("current directory: {e}"))?;
    let settings = forcecraft_client::config::load_settings(&cwd);
    Ok((query::connection(&settings)?, path))
}

fn main() {
    let (cfg, path) = startup().unwrap_or_else(|error| {
        eprintln!("forcecraft-gpui: {error}");
        std::process::exit(2);
    });
    gpui_platform::application().run(move |cx| {
        bind_keys(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1000.), px(680.)),
                cx,
            ))),
            window_min_size: Some(size(px(640.), px(320.))),
            titlebar: Some(TitlebarOptions {
                title: Some("ForceCraft (GPUI preview)".into()),
                ..Default::default()
            }),
            app_id: Some("forcecraft-gpui".into()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            cx.new(|cx| Browser::new(cfg, path, window, cx))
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

    #[gpui::test]
    fn a_click_loads_and_only_visible_rows_are_built(cx: &mut TestAppContext) {
        let (port, server) = serve(|_, stream| (0..1000).for_each(|ix| send(stream, &file(ix))));
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Browser::new(test_config(port), "//...".into(), window, cx)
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
            Browser::new(test_config(port), "//...".into(), window, cx)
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
            Browser::new(test_config(port), "//...".into(), window, cx)
        });
        cx.simulate_accessibility_activation();
        cx.simulate_keystrokes("tab ctrl-a");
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
            Browser::new(test_config(port), "//...".into(), window, cx)
        });
        cx.simulate_keystrokes("tab");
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
}
