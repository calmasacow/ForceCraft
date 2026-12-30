//! The depot folders, read one level at a time when they are opened.

use crate::{Browser, ACCENT, HOVER, MUTED, PANEL, SELECTION, TEXT};
use forcecraft_client::query::{self, Folders};
use gpui::{
    actions, div, prelude::*, px, rgb, uniform_list, App, Context, FocusHandle, KeyBinding, Role,
    ScrollStrategy, SharedString, Stateful, UniformListScrollHandle, Window,
};
use std::ops::Range;

actions!(tree, [Up, Down, First, Last, Open, Shut, Show]);

const CONTEXT: &str = "DepotTree";
/// Closing a folder frees its rows again.
const MAX_ROWS: usize = 50_000;

struct Folder {
    /// Starts with `//`; only the root ends with a slash.
    path: String,
    depth: usize,
    open: bool,
}

/// The visible rows, in display order. Closed folders keep nothing, so
/// opening one again asks the server again.
pub struct Tree {
    rows: Vec<Folder>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
}

impl Tree {
    pub fn new(cx: &App) -> Self {
        Self {
            rows: vec![Folder {
                path: "//".into(),
                depth: 0,
                open: false,
            }],
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Back to the unopened root, for another connection.
    pub fn reset(&mut self) {
        self.rows.truncate(1);
        self.rows[0].open = false;
        self.cursor = 0;
    }

    fn close(&mut self, ix: usize) {
        let depth = self.rows[ix].depth;
        let inside = self.rows[ix + 1..]
            .iter()
            .take_while(|row| row.depth > depth)
            .count();
        self.rows.drain(ix + 1..ix + 1 + inside);
        self.rows[ix].open = false;
        if self.cursor > ix {
            self.cursor = self.cursor.saturating_sub(inside).max(ix);
        }
    }

    /// Puts the answer under its folder, which may have moved or gone.
    fn insert(&mut self, parent: &str, names: Vec<String>) -> Result<(), String> {
        let Some(ix) = self.rows.iter().position(|row| row.path == parent) else {
            return Ok(());
        };
        self.close(ix);
        if self.rows.len() + names.len() > MAX_ROWS {
            return Err("Too many folders are open. Close some, then try again".into());
        }
        let depth = self.rows[ix].depth + 1;
        self.rows[ix].open = true;
        if self.cursor > ix {
            self.cursor += names.len();
        }
        let base = parent.trim_end_matches('/');
        let base = if base.is_empty() { "/" } else { base };
        let new = names.into_iter().map(|name| Folder {
            path: format!("{base}/{name}"),
            depth,
            open: false,
        });
        self.rows.splice(ix + 1..ix + 1, new);
        Ok(())
    }

    fn parent(&self, ix: usize) -> usize {
        let depth = self.rows[ix].depth;
        self.rows[..ix]
            .iter()
            .rposition(|row| row.depth < depth)
            .unwrap_or(ix)
    }
}

impl Browser {
    fn tree_to(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.tree.cursor = ix.min(self.tree.rows.len() - 1);
        self.tree
            .scroll
            .scroll_to_item(self.tree.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn tree_right(&mut self, cx: &mut Context<Self>) {
        let ix = self.tree.cursor;
        let row = &self.tree.rows[ix];
        if !row.open {
            return self.open_folder(cx);
        }
        // Into the first folder inside, if there is one.
        let inside = self.tree.rows.get(ix + 1);
        if inside.is_some_and(|next| next.depth > row.depth) {
            self.tree_to(ix + 1, cx);
        }
    }

    fn tree_left(&mut self, cx: &mut Context<Self>) {
        let ix = self.tree.cursor;
        if self.tree.rows[ix].open {
            self.tree.close(ix);
            cx.notify();
        } else {
            self.tree_to(self.tree.parent(ix), cx);
        }
    }

    fn tree_toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.tree_to(ix, cx);
        if self.tree.rows[ix].open {
            self.tree_left(cx);
        } else {
            self.open_folder(cx);
        }
    }

    /// Asks for the folders inside the current one.
    fn open_folder(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let parent = self.tree.rows[self.tree.cursor].path.clone();
        let (cancel, proxy) = (self.occupy("Opening the folder…", cx), self.proxy.clone());
        let asked = parent.clone();
        let work = cx
            .background_spawn(async move { query::folders(&cfg, &asked, &cancel, proxy.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(folders) = this.settle(result, cx) {
                    this.show_folders(&parent, folders, cx);
                }
            });
        })
        .detach();
    }

    fn show_folders(&mut self, parent: &str, (names, summary): Folders, cx: &mut Context<Self>) {
        let status = match (names.len(), summary.truncated, summary.notice) {
            (n, true, _) => format!("First {n} folders in {parent}; type the path of any other"),
            (0, _, Some(notice)) => notice,
            (0, ..) => format!("No folders in {parent}"),
            (1, ..) => format!("1 folder in {parent}"),
            (n, ..) => format!("{n} folders in {parent}"),
        };
        match self.tree.insert(parent, names) {
            Ok(()) => self.say(status, cx),
            Err(reason) => self.refuse(reason, cx),
        }
    }

    /// Lists the files directly inside the current folder.
    fn show_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.tree.cursor;
        let row = &self.tree.rows[ix];
        if row.depth == 0 {
            // Files live in depots, never beside them.
            return self.tree_toggle(ix, cx);
        }
        if self.running.is_some() {
            return;
        }
        if self.editor.is_none() {
            let path = format!("{}/*", row.path);
            let field = self.path.clone();
            field.update(cx, |field, cx| field.set_text(&path, window, cx));
        }
        // After the edit was reported, or it would cancel this very request.
        cx.defer_in(window, |this, _, cx| this.load(cx));
    }
}

pub fn render(browser: &Browser, cx: &mut Context<Browser>) -> Stateful<gpui::Div> {
    let tree = &browser.tree;
    div()
        .id("depot-tree")
        .debug_selector(|| "depot-tree".into())
        .key_context(CONTEXT)
        .track_focus(&tree.focus)
        .role(Role::Tree)
        .aria_label("Depot folders")
        .on_action(
            cx.listener(|this, _: &Up, _, cx| this.tree_to(this.tree.cursor.saturating_sub(1), cx)),
        )
        .on_action(cx.listener(|this, _: &Down, _, cx| this.tree_to(this.tree.cursor + 1, cx)))
        .on_action(cx.listener(|this, _: &First, _, cx| this.tree_to(0, cx)))
        .on_action(cx.listener(|this, _: &Last, _, cx| this.tree_to(usize::MAX, cx)))
        .on_action(cx.listener(|this, _: &Open, _, cx| this.tree_right(cx)))
        .on_action(cx.listener(|this, _: &Shut, _, cx| this.tree_left(cx)))
        .on_action(cx.listener(|this, _: &Show, window, cx| this.show_files(window, cx)))
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .border_2()
        .border_color(rgb(PANEL))
        .focus_visible(|s| s.border_color(rgb(ACCENT)))
        .child(
            uniform_list("folders", tree.rows.len(), cx.processor(rows))
                .track_scroll(&tree.scroll)
                .flex_1()
                .min_h_0(),
        )
}

/// Builds only the rows the list asks for.
fn rows(
    browser: &mut Browser,
    range: Range<usize>,
    window: &mut Window,
    cx: &mut Context<Browser>,
) -> Vec<Stateful<gpui::Div>> {
    let tree = &browser.tree;
    let focused = tree.focus.is_focused(window);
    range
        .filter_map(|ix| Some((ix, tree.rows.get(ix)?)))
        .map(|(ix, row)| {
            let name: SharedString = match row.depth {
                0 => "Depots".into(),
                _ => query::display(row.path.rsplit('/').next().unwrap_or_default()).into(),
            };
            let current = ix == tree.cursor;
            let open = row.open;
            div()
                .id(ix)
                .debug_selector(|| format!("folder-{ix}"))
                .role(Role::TreeItem)
                .aria_label(name.clone())
                .aria_level(row.depth + 1)
                .aria_expanded(open)
                .aria_selected(current)
                .when(current, |s| s.bg(rgb(SELECTION)))
                .when(current && focused, |s| s.aria_active_descendant())
                .when(!current, |s| s.hover(|s| s.bg(rgb(HOVER))))
                .flex()
                .items_center()
                .w_full()
                .h(px(26.))
                // Deep folders stay reachable in a narrow panel.
                .pl(px(6. + 14. * row.depth.min(9) as f32))
                .text_sm()
                .text_color(rgb(TEXT))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.tree.focus.clone(), cx);
                    this.tree_to(ix, cx);
                    this.show_files(window, cx)
                }))
                .child(
                    div()
                        .id(("toggle", ix))
                        .debug_selector(|| format!("toggle-{ix}"))
                        .flex_none()
                        .w(px(20.))
                        .text_lg()
                        .text_color(rgb(MUTED))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.tree.focus.clone(), cx);
                            this.tree_toggle(ix, cx)
                        }))
                        .child(if open { "▾" } else { "▸" }),
                )
                .child(div().flex_1().min_w_0().truncate().child(name))
        })
        .collect()
}

/// Call after the window-wide bindings: at equal depth the last one wins.
pub fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("home", First, context),
        KeyBinding::new("end", Last, context),
        KeyBinding::new("right", Open, context),
        KeyBinding::new("left", Shut, context),
        KeyBinding::new("enter", Show, context),
    ]);
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn paths(tree: &Tree) -> Vec<&str> {
        tree.rows.iter().map(|row| &*row.path).collect()
    }

    #[gpui::test]
    fn folders_open_and_close_in_place(cx: &mut TestAppContext) {
        let mut tree = cx.update(|cx| Tree::new(cx));
        let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        tree.insert("//", names(&["depot", "other"])).unwrap();
        tree.insert("//depot", names(&["a", "b"])).unwrap();
        tree.cursor = 3;
        // Opening something above the cursor keeps the cursor on its folder.
        tree.insert("//depot/a", names(&["x"])).unwrap();
        assert_eq!(
            paths(&tree),
            [
                "//",
                "//depot",
                "//depot/a",
                "//depot/a/x",
                "//depot/b",
                "//other"
            ]
        );
        assert_eq!((tree.cursor, tree.parent(3), tree.parent(4)), (4, 2, 1));
        // An answer for a folder that is gone changes nothing.
        tree.insert("//depot/gone", names(&["y"])).unwrap();
        // The same answer again does not double the rows.
        tree.insert("//depot/a", names(&["x"])).unwrap();
        assert_eq!(tree.rows.len(), 6);

        tree.close(1);
        assert_eq!(paths(&tree), ["//", "//depot", "//other"]);
        assert_eq!(tree.cursor, 1);

        let many = |n| (0..n).map(|ix| ix.to_string()).collect::<Vec<_>>();
        assert!(tree.insert("//other", many(MAX_ROWS)).is_err());
        assert_eq!(tree.rows.len(), 3);
        tree.reset();
        assert!(paths(&tree) == ["//"] && !tree.rows[0].open && tree.cursor == 0);
    }
}
