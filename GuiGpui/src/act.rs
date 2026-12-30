//! Checks out, reverts, deletes and gets the chosen file, gets a whole folder,
//! adds new files, or submits a changelist.

use crate::path_input::{self, PathEvent, PathInput};
use crate::query::{self, Kind, Listing, Row};
use crate::shell::{button, labelled};
use crate::{Browser, BORDER, PANEL};
use forcecraft_client::net::CANCELLED;
use forcecraft_client::workspace::{self, Action, Submission};
use gpui::{
    actions, div, prelude::*, rgb, App, Context, Div, Entity, KeyBinding, PathPromptOptions,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

actions!(forcecraft_act, [AskSubmit]);

const SUBMIT: &str = "Submit";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    File(Action, String),
    Add(Vec<PathBuf>),
    Submit(Submission),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Local edits are lost.
    Revert,
    /// The server named this folder; the user has not agreed to it yet.
    Folder(String, Task),
    Submit,
    /// Closing the window while the server still has to answer.
    Close,
}

enum Step {
    Folder(String),
    /// What the server said, and the list as it is afterwards. `None` if it is
    /// still the same.
    Done(Result<String, String>, Option<Result<Listing, String>>),
}

impl Browser {
    fn press(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let ask = self.ask.take();
        if let Some(Ask::Folder(root, task)) = ask {
            self.allowed = Some((self.source.clone(), root));
            return self.start(task, cx);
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
                    "delete" => format!("Keep {path}? Any changes to it are lost"),
                    _ => format!("Revert {path}? Your changes to it are lost"),
                };
                self.ask = Some(Ask::Revert);
                self.say(question, cx);
            }
        }
    }

    /// Asks before it submits the changelist of the chosen row.
    fn press_submit(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.listed.is_some() {
            return;
        }
        let confirmed = self.ask.take() == Some(Ask::Submit);
        let Some((name, change, files)) = changelist(self) else {
            return self.refuse("This changelist has no open files".into(), cx);
        };
        if self.listing.truncated {
            return self.refuse(
                "Too many open files to show them all; use fcc submit".into(),
                cx,
            );
        }
        let description = self.description.read(cx).text().trim().to_string();
        if change == 0 && description.is_empty() {
            return self.refuse("Enter a description first".into(), cx);
        }
        if confirmed {
            let submission = Submission {
                change,
                description,
                files,
            };
            return self.start(Task::Submit(submission), cx);
        }
        let count = match files.len() {
            1 => "1 file".into(),
            n => format!("{n} files"),
        };
        self.ask = Some(Ask::Submit);
        self.say(format!("Submit {count} of {name}?"), cx);
    }

    /// An empty description field.
    pub fn new_description(cx: &mut Context<Self>) -> Entity<PathInput> {
        let input = cx.new(|cx| PathInput::new("description", "Description", String::new(), cx));
        cx.subscribe(&input, |this, _, event: &PathEvent, cx| {
            if this.running.is_some() {
                return;
            }
            // What was asked no longer matches the text.
            let asked = this.ask.take().is_some();
            match event {
                PathEvent::PasteRefused => this.refuse(path_input::paste_refused(), cx),
                PathEvent::Edited if asked || this.failed => this.say("Not submitted yet", cx),
                PathEvent::Edited => {}
            }
        })
        .detach();
        input
    }

    pub fn act(&mut self, action: Action, path: String, cx: &mut Context<Self>) {
        self.start(Task::File(action, path), cx);
    }

    /// Lets the user choose new files in the dialog of the system.
    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.choosing {
            return;
        }
        self.choosing = true;
        self.ask = None;
        let shown = self.fields.read(cx);
        // ponytail: files only, since Linux dialogs offer files or folders.
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| {
                this.choosing = false;
                cx.notify();
                let paths = match chosen {
                    Ok(Ok(Some(paths))) => paths,
                    Ok(Ok(None)) => return,
                    _ => {
                        let reason = "The system shows no file dialog; use fcc add";
                        return this.refuse(reason.into(), cx);
                    }
                };
                // The window can be used while the dialog is open.
                if this.running.is_some() {
                    return;
                }
                if this.fields.read(cx) != shown {
                    return this.refuse(crate::CONNECTION_CHANGED.into(), cx);
                }
                this.start(Task::Add(paths), cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn start(&mut self, task: Task, cx: &mut Context<Self>) {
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
        let (status, counted) = match &task {
            Task::File(Action::Edit, _) => ("Checking out…", false),
            Task::File(Action::Delete, _) => ("Opening for delete…", false),
            Task::Add(_) => ("Adding…", true),
            Task::File(Action::Revert, _) => ("Reverting…", false),
            Task::File(Action::Sync, _) => ("Getting the newest…", true),
            Task::Submit(_) => ("Submitting…", true),
        };
        let (cancel, proxy) = (self.occupy(status, cx), self.proxy.clone());
        self.acting = true;
        let (doing, listed) = (task.clone(), self.listed.clone());
        let seen = Arc::new(AtomicUsize::new(0));
        if counted {
            self.count(status, Arc::downgrade(&seen), cx);
        }
        let work = cx.background_spawn(async move {
            let proxy = proxy.as_ref();
            // Read every time: someone may have moved the workspace.
            let root = workspace::local_root(&workspace::read(&cfg, &cancel, proxy)?, &cfg.host)?;
            if allowed.as_ref() != Some(&root) {
                return Ok(Step::Folder(root));
            }
            let said = match &doing {
                Task::File(action, path) => {
                    workspace::act(&cfg, &root, *action, path, &seen, &cancel, proxy)
                }
                Task::Add(paths) => workspace::add(&cfg, &root, paths, &seen, &cancel, proxy),
                Task::Submit(what) => workspace::submit(&cfg, &root, what, &seen, &cancel, proxy),
            };
            let same = match doing {
                Task::File(action, _) => action == Action::Sync,
                Task::Add(_) => false,
                Task::Submit(_) => said.as_ref().is_err_and(|error| error == CANCELLED),
            };
            if same {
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
                        this.ask = Some(Ask::Folder(root, task));
                        this.say(question, cx);
                    }
                    Some(Step::Folder(_)) => this.say(crate::CONNECTION_CHANGED, cx),
                    Some(Step::Done(said, listing)) => {
                        if let Some(listing) = listing.filter(|_| same) {
                            this.relist(listing, cx);
                        }
                        let submit = matches!(task, Task::Submit(_));
                        match said {
                            Ok(said) => {
                                if submit {
                                    this.description = Self::new_description(cx);
                                }
                                this.say(said, cx)
                            }
                            Err(error) if submit && error == CANCELLED => {
                                this.say("Stopped; nothing submitted", cx)
                            }
                            Err(error) => this.refuse(error, cx),
                        }
                    }
                    None => {}
                }
            });
        })
        .detach();
    }

    /// Shows how many files the worker has seen, until it is gone.
    fn count(
        &self,
        status: &'static str,
        seen: std::sync::Weak<AtomicUsize>,
        cx: &mut Context<Self>,
    ) {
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
                    this.say(format!("{status} {files} files"), cx);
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

/// The changelist the chosen row belongs to: its name, its number and its files.
fn changelist(browser: &Browser) -> Option<(String, u32, Vec<(String, String)>)> {
    let rows = &browser.listing.rows;
    let head = rows
        .get(..=browser.cursor)?
        .iter()
        .rposition(|row| row.kind == Kind::Change)?;
    let files: Vec<&Row> = rows[head + 1..]
        .iter()
        .take_while(|row| row.kind == Kind::Open)
        .collect();
    let number = files.first()?.change.strip_prefix("change ");
    let number = number.map_or(Some(0), |n| n.parse().ok())?;
    let files = files
        .iter()
        .map(|row| (row.path.clone(), row.action.clone()));
    Some((rows[head].path.clone(), number, files.collect()))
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
    let asked = matches!(browser.ask, Some(Ask::Folder(..)));
    let ready = browser.running.is_none() && (asked || kind.is_some_and(|k| k != Kind::Change));
    let idle = browser.running.is_none();
    let file = idle && kind == Some(Kind::Depot);
    let folder = folder(browser).filter(|_| idle);
    let open = browser.listed.is_none() && kind.is_some();
    let submit = match browser.ask {
        Some(Ask::Submit) => "Confirm submit",
        _ => "Submit changelist",
    };
    div()
        .flex()
        .flex_none()
        .items_end()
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
            .child(
                button("delete", "Mark for delete", file).on_click(cx.listener(
                    |this, _, _, cx| {
                        let row = this.listing.rows.get(this.cursor);
                        if let Some(row) = row.filter(|row| row.kind == Kind::Depot) {
                            this.act(Action::Delete, row.path.clone(), cx);
                        }
                    },
                )),
            )
        })
        .child(
            button("add", "Add files…", idle && !browser.choosing)
                .on_click(cx.listener(|this, _, _, cx| this.choose(cx))),
        )
        .when(open, |s| {
            let label = match changelist(browser) {
                Some((_, number, _)) if number > 0 => "Description (empty: keep the present one)",
                _ => "Description",
            };
            s.child(
                labelled(label, &browser.description)
                    .key_context(SUBMIT)
                    // Never the second answer: a held key would give both.
                    .on_action(cx.listener(|this, _: &AskSubmit, _, cx| {
                        if this.ask.is_none() {
                            this.press_submit(cx);
                        }
                    })),
            )
            .child(
                button("submit", submit, idle && changelist(browser).is_some()).on_click(
                    cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                        if this.ask.is_none() || event.click_count() < 2 {
                            this.press_submit(cx);
                        }
                    }),
                ),
            )
        })
}

pub fn bind_keys(cx: &mut App) {
    let context = format!("{SUBMIT} > {}", path_input::CONTEXT);
    cx.bind_keys([KeyBinding::new("enter", AskSubmit, Some(&context))]);
}
