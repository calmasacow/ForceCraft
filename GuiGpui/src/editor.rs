//! The panel that creates, changes and deletes one workspace.

use crate::act::Ask;
use crate::path_input::{self, PathEvent, PathInput};
use crate::shell::{button, labelled, Connection};
use crate::{Browser, Found, BORDER, MUTED, PANEL};
use forcecraft_client::net::{CancelToken, ProxyConfig};
use forcecraft_client::session::Config;
use forcecraft_client::workspace::{self, Spec};
use gpui::{div, prelude::*, rgb, App, Context, Div, Entity, Role, Stateful, Window};

/// ponytail: every line is its own input and all are laid out. Use a
/// virtualized list or a multi-line input to lift this.
const MAX_LINES: usize = 200;

const WAITING: &str =
    "The server has not answered yet. Close the window again to stop waiting";

/// What a second press of the same button will do.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Armed {
    Delete,
    Close,
}

pub struct Editor {
    /// Where the workspace was read from. The connection fields may move on;
    /// this panel keeps writing to its own target.
    target: Connection,
    cfg: Config,
    spec: Spec,
    root: Entity<PathInput>,
    host: Entity<PathInput>,
    stream: Entity<PathInput>,
    description: Vec<Entity<PathInput>>,
    view: Vec<Entity<PathInput>>,
    pub changed: bool,
    pub armed: Option<Armed>,
    /// A write is under way, so the inputs are hidden and nothing can be lost.
    writing: bool,
}

type Input = Entity<PathInput>;

fn input(id: impl Into<String>, label: String, text: &str, cx: &mut Context<Browser>) -> Input {
    let input = cx.new(|cx| PathInput::new(id.into(), label, text.to_string(), cx));
    cx.subscribe(&input, Browser::editor_event).detach();
    input
}

fn mapping(ix: usize, text: &str, cx: &mut Context<Browser>) -> Input {
    input(
        format!("view-{ix}"),
        format!("Mapping {}", ix + 1),
        text,
        cx,
    )
}

impl Editor {
    fn new(cfg: Config, spec: Spec, cx: &mut Context<Browser>) -> Result<Self, String> {
        let too_large = [&spec.root, &spec.host, &spec.stream]
            .into_iter()
            .chain(&spec.description)
            .chain(&spec.view)
            .any(|text| text.len() > path_input::MAX_BYTES || text.contains(char::is_control));
        if spec.view.len().max(spec.description.len()) > MAX_LINES || too_large {
            return Err(format!(
                "Workspace {} is too large to edit here; use fcc client",
                cfg.client
            ));
        }
        let mut description: Vec<Input> = Vec::new();
        for (ix, text) in spec.description.iter().enumerate() {
            let label = format!("Description line {}", ix + 1);
            description.push(input(format!("description-{ix}"), label, text, cx));
        }
        if description.is_empty() {
            description.push(input("description-0", "Description line 1".into(), "", cx));
        }
        let mut view = Vec::new();
        for (ix, text) in spec.view.iter().enumerate() {
            view.push(mapping(ix, text, cx));
        }
        Ok(Self {
            target: Connection::of(&cfg),
            root: input("root", "Root directory".into(), &spec.root, cx),
            host: input("host", "Host".into(), &spec.host, cx),
            stream: input("stream", "Stream".into(), &spec.stream, cx),
            description,
            view,
            changed: false,
            armed: None,
            writing: false,
            cfg,
            spec,
        })
    }

    fn read(&self, cx: &App) -> Spec {
        let text = |input: &Input| input.read(cx).text().to_string();
        let mut spec = self.spec.clone();
        spec.root = text(&self.root);
        spec.host = text(&self.host);
        spec.stream = text(&self.stream);
        spec.description = self.description.iter().map(text).collect();
        spec.view = self.view.iter().map(text).collect();
        spec
    }
}

type Write = Box<dyn FnOnce(&CancelToken, Option<&ProxyConfig>) -> Result<String, String> + Send>;

impl Browser {
    fn editor_event(&mut self, _: Input, event: &PathEvent, cx: &mut Context<Self>) {
        match event {
            PathEvent::PasteRefused => self.refuse(path_input::paste_refused(), cx),
            PathEvent::Edited => {
                if let Some(editor) = &mut self.editor {
                    editor.changed = true;
                    editor.armed = None;
                }
                self.say("Not saved yet", cx);
            }
        }
    }

    pub fn say(&mut self, status: impl Into<gpui::SharedString>, cx: &mut Context<Self>) {
        self.failed = false;
        self.status = status.into();
        cx.notify();
    }

    /// Reads the workspace named in the fields, or a template for a new one.
    pub fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() || self.editor.is_some() || self.stream_editor.is_some() {
            return;
        }
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let (cancel, proxy) = (
            self.occupy("Reading the workspace…", cx),
            self.proxy.clone(),
        );
        let work = cx.background_spawn(async move {
            let spec = workspace::read(&cfg, &cancel, proxy.as_ref())?;
            Ok((cfg, spec))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some((cfg, spec)) = this.settle(result, cx) else {
                    return;
                };
                let status = match spec.exists {
                    true => "Workspace opened",
                    false => "New workspace. Enter its root directory, then save",
                };
                match Editor::new(cfg, spec, cx) {
                    Ok(editor) => {
                        let focus = editor.root.read(cx).focus().clone();
                        window.focus(&focus, cx);
                        this.editor = Some(editor);
                        this.say(status, cx);
                    }
                    Err(reason) => this.refuse(reason, cx),
                }
            });
        })
        .detach();
    }

    pub fn save_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let (cfg, spec) = (editor.cfg.clone(), editor.read(cx));
        self.write(
            "Saving…",
            Box::new(move |cancel, proxy| workspace::save(&cfg, &spec, cancel, proxy)),
            true,
            window,
            cx,
        );
    }

    /// The first press only asks; an edit takes the question back.
    fn confirmed(&mut self, what: Armed, question: String, cx: &mut Context<Self>) -> bool {
        let Some(editor) = &mut self.editor else {
            return false;
        };
        if editor.armed == Some(what) {
            return true;
        }
        editor.armed = Some(what);
        self.say(question, cx);
        false
    }

    pub fn delete_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let cfg = editor.cfg.clone();
        let question = format!(
            "Delete workspace {} from the server? Files on disk stay. Press Confirm delete",
            cfg.client
        );
        if self.running.is_none() && self.confirmed(Armed::Delete, question, cx) {
            self.write(
                "Deleting…",
                Box::new(move |cancel, proxy| workspace::delete(&cfg, cancel, proxy)),
                false,
                window,
                cx,
            );
        }
    }

    pub fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if self.running.is_some() {
            return;
        }
        let question = "Changes are not saved. Press Discard changes to drop them";
        if !editor.changed || self.confirmed(Armed::Close, question.into(), cx) {
            self.editor = None;
            window.focus(&self.focus, cx);
            self.say("Workspace closed", cx);
        }
    }

    /// Asked before the window closes. A second attempt always succeeds.
    pub fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.acting && self.ask != Some(Ask::Close) {
            self.ask = Some(Ask::Close);
            self.say(WAITING, cx);
            return false;
        }
        let Some(editor) = &self.editor else {
            return self.streams_may_close(cx);
        };
        let question = match editor.writing {
            true => WAITING,
            false if editor.changed => "Changes are not saved. Close the window again to drop them",
            false => return true,
        };
        self.confirmed(Armed::Close, question.into(), cx)
    }

    fn write(
        &mut self,
        status: &'static str,
        write: Write,
        keeps: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if self.running.is_some() {
            return;
        }
        editor.writing = true;
        editor.armed = None;
        window.focus(&self.focus, cx);
        let (cancel, proxy) = (self.occupy(status, cx), self.proxy.clone());
        let work = cx.background_spawn(async move { write(&cancel, proxy.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(editor) = &mut this.editor {
                    editor.writing = false;
                }
                // After a failure the panel stays, with everything typed.
                let Some(answer) = this.settle(result, cx) else {
                    return;
                };
                if let Some(editor) = this.editor.take() {
                    this.after_write(editor.target, keeps);
                }
                this.say(answer, cx);
            });
        })
        .detach();
    }

    /// Keeps the list of found workspaces true without asking again.
    fn after_write(&mut self, target: Connection, exists: bool) {
        let Some(Found {
            server,
            user,
            names,
        }) = &mut self.found
        else {
            return;
        };
        if (&*server, &*user) != (&target.server, &target.user) {
            return;
        }
        names.retain(|name| *name != target.workspace);
        if exists {
            names.push(target.workspace);
            names.sort();
        }
    }

    /// True while a write runs: an edit elsewhere must not cut it off.
    pub fn writing(&self) -> bool {
        self.acting || self.editor.as_ref().is_some_and(|editor| editor.writing)
    }
}

pub fn render(editor: &Editor, busy: bool, cx: &mut Context<Browser>) -> Stateful<Div> {
    let heading = |text: &str| {
        div()
            .pt_2()
            .text_sm()
            .text_color(rgb(MUTED))
            .child(text.to_string())
    };
    let Connection {
        server,
        user,
        workspace,
    } = &editor.target;
    let verb = if editor.spec.exists { "Edit" } else { "New" };
    let title = format!("{verb} workspace {workspace} of {user} on {server}");
    let (deleting, closing) = (
        editor.armed == Some(Armed::Delete),
        editor.armed == Some(Armed::Close),
    );
    let streamed = !editor.stream.read(cx).text().trim().is_empty();
    let actions = div()
        .flex()
        .flex_none()
        .gap_3()
        .px_4()
        .py_3()
        .bg(rgb(PANEL))
        .border_t_1()
        .border_color(rgb(BORDER))
        .child(
            button("save-workspace", "Save workspace", !busy)
                .on_click(cx.listener(|this, _, window, cx| this.save_workspace(window, cx))),
        )
        .when(editor.spec.exists, |s| {
            let label = if deleting { "Confirm delete" } else { "Delete" };
            s.child(
                button("delete-workspace", label, !busy)
                    .on_click(cx.listener(|this, _, window, cx| this.delete_workspace(window, cx))),
            )
        })
        .child(
            button(
                "close-workspace",
                if closing { "Discard changes" } else { "Close" },
                !busy,
            )
            .on_click(cx.listener(|this, _, window, cx| this.close_editor(window, cx))),
        );
    let form = div()
        .id("workspace-form")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap_2()
        .px_4()
        .py_3()
        .overflow_y_scroll()
        .child(div().flex_none().child(title.clone()))
        .when(editor.writing, |s| {
            s.child(heading("Waiting for the server…"))
        })
        .when(!editor.writing, |s| {
            s.child(labelled("Root directory", &editor.root).flex_none())
                .child(labelled("Host (empty: any)", &editor.host).flex_none())
                .child(labelled("Stream (empty: none)", &editor.stream).flex_none())
                .child(heading("Description"))
                .children(editor.description.iter().cloned())
                .child(heading(if streamed {
                    "The stream decides the view when the workspace is saved."
                } else {
                    "View: depot path, then workspace path. Empty lines are dropped."
                }))
                .when(!streamed, |s| {
                    s.children(editor.view.iter().cloned()).when(
                        editor.view.len() < MAX_LINES,
                        |s| {
                            s.child(div().flex().flex_none().child(
                                button("add-mapping", "Add mapping", true).on_click(cx.listener(
                                    |this, _, window, cx| {
                                        let Some(editor) = &mut this.editor else {
                                            return;
                                        };
                                        let line = mapping(editor.view.len(), "", cx);
                                        let focus = line.read(cx).focus().clone();
                                        window.focus(&focus, cx);
                                        editor.view.push(line);
                                        cx.notify();
                                    },
                                )),
                            ))
                        },
                    )
                })
        });
    div()
        .id("workspace-editor")
        .role(Role::Form)
        .aria_label(title)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(form)
        .child(actions)
}
