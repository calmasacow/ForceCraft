//! Checks out, reverts and gets the chosen file, or gets a whole folder.

use crate::query::{self, Kind, Listing};
use crate::shell::button;
use crate::{Browser, BORDER, PANEL};
use forcecraft_client::workspace::{self, Action};
use gpui::{div, prelude::*, rgb, Context, Div};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Local edits are lost.
    Revert,
    /// The server named this folder; the user has not agreed to it yet.
    Folder(String, Action, String),
    /// Closing the window while the server still has to answer.
    Close,
}

enum Step {
    Folder(String),
    /// What the server said, and the list as it is afterwards. A sync does not
    /// change the list.
    Done(Result<String, String>, Option<Result<Listing, String>>),
}

impl Browser {
    fn press(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let ask = self.ask.take();
        if let Some(Ask::Folder(root, action, path)) = ask {
            self.allowed = Some((self.source.clone(), root));
            return self.act(action, path, cx);
        }
        let Some(row) = self.listing.rows.get(self.cursor) else {
            return;
        };
        let path = row.path.clone();
        match row.kind {
            Kind::Change => self.refuse("Choose a file first".into(), cx),
            Kind::Depot => self.act(Action::Edit, path, cx),
            // The server would revert one half and leave the other open.
            Kind::Open if row.action.starts_with("move/") => {
                let reason = format!("{path} was moved; use fcc revert for both of its names");
                self.refuse(reason, cx)
            }
            Kind::Open if ask == Some(Ask::Revert) => self.act(Action::Revert, path, cx),
            Kind::Open => {
                let question = match row.action.as_str() {
                    "add" => format!("Stop adding {path}? The file stays on disk"),
                    _ => format!("Revert {path}? Your changes to it are lost"),
                };
                self.ask = Some(Ask::Revert);
                self.say(question, cx);
            }
        }
    }

    pub fn act(&mut self, action: Action, path: String, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let shown = self.fields.read(cx);
        let cfg = match shown.config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let allowed = match &self.allowed {
            Some((to, root)) if *to == self.source => Some(root.clone()),
            _ => None,
        };
        let status = match action {
            Action::Edit => "Checking out…",
            Action::Revert => "Reverting…",
            Action::Sync => "Getting the newest…",
        };
        let (cancel, proxy) = (self.occupy(status, cx), self.proxy.clone());
        self.acting = true;
        let (file, listed) = (path.clone(), self.listed.clone());
        let seen = Arc::new(AtomicUsize::new(0));
        if action == Action::Sync {
            self.count(Arc::downgrade(&seen), cx);
        }
        let work = cx.background_spawn(async move {
            let proxy = proxy.as_ref();
            // Read every time: someone may have moved the workspace.
            let root = workspace::local_root(&workspace::read(&cfg, &cancel, proxy)?, &cfg.host)?;
            if allowed.as_ref() != Some(&root) {
                return Ok(Step::Folder(root));
            }
            let said = workspace::act(&cfg, &root, action, &file, &seen, &cancel, proxy);
            if action == Action::Sync {
                return Ok(Step::Done(said, None));
            }
            // Also after a failure: part of it may have been done.
            let listing = match listed {
                Some(path) => query::list(&cfg, &path, &cancel, proxy),
                None => query::open_files(&cfg, &cancel, proxy),
            };
            Ok(Step::Done(said, Some(listing)))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.acting = false;
                this.ask = None;
                // The connection may have been edited; its rows are gone then.
                let same = this.fields.read(cx) == shown;
                match this.settle(result, cx) {
                    Some(Step::Folder(root)) if same => {
                        let question = format!(
                            "The server says this workspace is in {root}. \
                             Let this window change files there?"
                        );
                        this.ask = Some(Ask::Folder(root, action, path));
                        this.say(question, cx);
                    }
                    Some(Step::Folder(_)) => this.say(crate::CONNECTION_CHANGED, cx),
                    Some(Step::Done(said, listing)) => {
                        if let Some(listing) = listing.filter(|_| same) {
                            this.relist(listing, cx);
                        }
                        match said {
                            Ok(said) => this.say(said, cx),
                            Err(error) => this.refuse(error, cx),
                        }
                    }
                    None => {}
                }
            });
        })
        .detach();
    }

    /// Shows how many files a sync has seen, until its worker is gone.
    fn count(&self, seen: std::sync::Weak<AtomicUsize>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let Some(files) = seen.upgrade().map(|seen| seen.load(Ordering::Relaxed)) else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let wanted = this.running.as_ref().is_some_and(|t| !t.is_cancelled());
                if this.acting && wanted && this.ask.is_none() && files > 0 {
                    this.say(format!("Getting the newest… {files} files"), cx);
                }
            });
        })
        .detach();
    }

    /// Shows the new rows with the same file chosen. Without an answer the old
    /// rows go, since they may be wrong now.
    fn relist(&mut self, listing: Result<Listing, String>, cx: &mut Context<Self>) {
        let old = self.listing.rows.get(self.cursor).map(|r| r.path.clone());
        let near = self.cursor;
        self.clear_rows();
        self.finish(listing, cx);
        let rows = &self.listing.rows;
        let same = rows.iter().position(|row| Some(&row.path) == old.as_ref());
        self.cursor = same.unwrap_or(near.min(rows.len().saturating_sub(1)));
    }
}

/// Everything below the listed folder, also where the list stops at it.
fn folder(browser: &Browser) -> Option<String> {
    let listed = browser.listed.as_deref()?;
    let folder = listed.strip_suffix("...").or(listed.strip_suffix('*'))?;
    folder.ends_with('/').then(|| format!("{folder}..."))
}

/// The buttons for the chosen row and the listed folder.
pub fn bar(browser: &Browser, cx: &mut Context<Browser>) -> Div {
    let kind = browser.listing.rows.get(browser.cursor).map(|row| row.kind);
    let label = match (&browser.ask, kind) {
        (Some(Ask::Folder(..)), _) => "Allow this folder",
        (Some(Ask::Revert), _) => "Confirm revert",
        (_, Some(Kind::Open)) => "Revert",
        _ => "Check out",
    };
    let ready = browser.running.is_none() && kind.is_some_and(|k| k != Kind::Change);
    let idle = browser.running.is_none();
    let file = idle && kind == Some(Kind::Depot);
    let folder = folder(browser).filter(|_| idle);
    div()
        .flex()
        .flex_none()
        .gap_3()
        .px_4()
        .py_2()
        .bg(rgb(PANEL))
        .border_t_1()
        .border_color(rgb(BORDER))
        .child(button("act", label, ready).on_click(cx.listener(
            |this, event: &gpui::ClickEvent, _, cx| {
                // A double click must not answer the question it just raised.
                if this.ask.is_none() || event.click_count() < 2 {
                    this.press(cx);
                }
            },
        )))
        .when(browser.listed.is_some(), |s| {
            s.child(
                button("sync", "Get newest", file).on_click(cx.listener(|this, _, _, cx| {
                    let row = this.listing.rows.get(this.cursor);
                    if let Some(row) = row.filter(|row| row.kind == Kind::Depot) {
                        this.act(Action::Sync, row.path.clone(), cx);
                    }
                })),
            )
            .child(
                button("sync-all", "Get newest of whole folder", folder.is_some()).on_click(
                    cx.listener(move |this, _, _, cx| {
                        if let Some(folder) = folder.clone() {
                            this.act(Action::Sync, folder, cx);
                        }
                    }),
                ),
            )
        })
}
