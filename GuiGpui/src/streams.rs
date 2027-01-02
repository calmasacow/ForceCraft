//! Stream specifications and the panel that creates, edits and deletes them.
//!
//! The server owns the stored stream. The window reads one form, keeps the
//! fields the user may change, checks that the stored stream did not change
//! meanwhile, and sends the changed form back.

use crate::path_input::{self, PathEvent, PathInput};
use crate::shell::{button, labelled, Connection};
use crate::{rgb, Browser, BORDER, MUTED, PANEL};
use forcecraft_client::net::{CancelToken, ProxyConfig};
use forcecraft_client::query::display;
use forcecraft_client::session::{Config, Outcome, RunFailure, Session};
use forcecraft_client::ui::Ui;
use gpui::{div, prelude::*, App, Context, Div, Entity, Role, Stateful, Window};
use std::ops::Range;

const MAX_FORM: usize = 64 * 1024;

/// A depot stream path that cannot be read as an option by the server.
pub(crate) fn valid_stream_path(name: &str) -> bool {
    name.starts_with("//")
        && name.len() > 2
        && name.trim() == name
        && !name.contains(char::is_whitespace)
        && !name.contains(char::is_control)
}

pub(crate) fn check_stream_path(name: &str) -> Result<(), String> {
    match valid_stream_path(name) {
        true => Ok(()),
        false => Err("Stream: enter a depot path such as //streams/dev".into()),
    }
}

fn check_parent_path(parent: &str) -> Result<(), String> {
    match valid_stream_path(parent) {
        true => Ok(()),
        false => Err("Parent stream: enter a depot path such as //st/main".into()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub stream: String,
    pub name: String,
    pub parent: String,
    pub kind: String,
    pub description: String,
    pub options: String,
    pub parent_view: String,
    pub paths: String,
    pub exists: bool,
    source: String,
}

fn key(line: &str) -> Option<&str> {
    let (key, _) = line.split_once(':')?;
    (!key.is_empty() && !key.starts_with('#') && !key.contains(char::is_whitespace)).then_some(key)
}

fn block(lines: &[&str], name: &str) -> Option<Range<usize>> {
    let start = lines.iter().position(|line| key(line) == Some(name))?;
    let more = lines[start + 1..]
        .iter()
        .take_while(|line| line.trim().is_empty() || line.starts_with([' ', '\t']))
        .count();
    Some(start..start + 1 + more)
}

fn without_help(text: &str) -> String {
    let start = text
        .lines()
        .take_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
        .count();
    text.lines()
        .skip(start)
        .flat_map(|line| [line, "\n"])
        .collect()
}

fn one_value(source: &str, name: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let Some(range) = block(&lines, name) else {
        return String::new();
    };
    lines[range.start]
        .split_once(':')
        .map(|(_, value)| value.trim().to_string())
        .unwrap_or_default()
}

fn values(source: &str, name: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let Some(range) = block(&lines, name) else {
        return Vec::new();
    };
    let first = lines[range.start]
        .split_once(':')
        .map(|(_, value)| value.trim().to_string())
        .unwrap_or_default();
    let mut all = Vec::new();
    if !first.is_empty() {
        all.push(first);
    }
    for line in &lines[range.start + 1..range.end] {
        let text = line.strip_prefix('\t').unwrap_or_else(|| line.trim_start());
        all.push(text.trim_end().to_string());
    }
    while all.last().is_some_and(|line| line.is_empty()) {
        all.pop();
    }
    all
}

fn multi_value(source: &str, name: &str) -> String {
    values(source, name).join("\n")
}

fn replace_field(text: &str, name: &str, new: &[String], list: bool) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    let body = match new {
        [] => String::new(),
        [one] if !list => format!("{name}:\t{one}\n"),
        many => format!("{name}:\n\t{}\n", many.join("\n\t")),
    };
    let range = block(&lines, name).unwrap_or(lines.len()..lines.len());
    lines.splice(range, (!body.is_empty()).then_some(body.as_str()));
    lines.join("\n").trim_end().to_string() + "\n"
}

fn without_fields(text: &str, skip: &[&str]) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let ranges: Vec<Range<usize>> = skip.iter().filter_map(|name| block(&lines, name)).collect();
    lines
        .iter()
        .enumerate()
        .filter(|(ix, _)| !ranges.iter().any(|range| range.contains(ix)))
        .map(|(_, line)| *line)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

impl Spec {
    fn parse(text: &str) -> Result<Self, String> {
        let source = without_help(text);
        let stream = one_value(&source, "Stream");
        if stream.is_empty() {
            return Err("The server sent a stream specification without a Stream field".into());
        }
        Ok(Self {
            stream,
            name: one_value(&source, "Name"),
            parent: one_value(&source, "Parent"),
            kind: one_value(&source, "Type"),
            description: multi_value(&source, "Description"),
            options: one_value(&source, "Options"),
            parent_view: one_value(&source, "ParentView"),
            paths: multi_value(&source, "Paths"),
            exists: !one_value(&source, "Update").is_empty(),
            source,
        })
    }

    fn version(&self) -> String {
        without_fields(&self.source, &["Update", "Access"])
    }

    fn check(&self, original: &Spec) -> Result<(), String> {
        if original.exists && self.stream != original.stream {
            return Err("Stream path cannot be changed here; use fcc stream".into());
        }
        check_stream_path(&self.stream)?;
        for (label, text) in [
            ("Name", self.name.as_str()),
            ("Parent", self.parent.as_str()),
            ("Type", self.kind.as_str()),
            ("Options", self.options.as_str()),
            ("ParentView", self.parent_view.as_str()),
        ] {
            if text.contains(char::is_control) {
                return Err(format!("{label}: control characters cannot be stored here"));
            }
        }
        let odd = |ch: char| ch.is_control() && !matches!(ch, '\n' | '\t');
        for (label, text) in [
            ("Description", self.description.as_str()),
            ("Paths", self.paths.as_str()),
        ] {
            if text.len() > path_input::MAX_TEXT || text.contains(odd) {
                return Err(format!("{label}: too long or contains control characters"));
            }
        }
        let form = self.render();
        if form.len() > MAX_FORM {
            return Err("This stream form is too large for this window; use fcc stream".into());
        }
        Ok(())
    }

    fn render(&self) -> String {
        let mut text = self.source.clone();
        let current_one = |name: &str| one_value(&self.source, name);
        let current_multi = |name: &str| multi_value(&self.source, name);
        let mut put_one = |name: &str, value: String| {
            if value != current_one(name) {
                text = replace_field(&text, name, &[value], false);
            }
        };
        put_one("Stream", self.stream.trim().to_string());
        put_one("Name", self.name.trim().to_string());
        put_one("Parent", self.parent.trim().to_string());
        put_one("Type", self.kind.trim().to_string());
        put_one("Options", self.options.trim().to_string());
        put_one("ParentView", self.parent_view.trim().to_string());
        drop(put_one);
        let description = self.description.trim_end_matches('\n').to_string();
        if description != current_multi("Description") {
            let lines: Vec<String> = match description.is_empty() {
                true => vec![String::new()],
                false => description.split('\n').map(String::from).collect(),
            };
            text = replace_field(&text, "Description", &lines, true);
        }
        let paths = self
            .paths
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if paths != current_multi("Paths") {
            let lines: Vec<String> = match paths.is_empty() {
                true => Vec::new(),
                false => paths.split('\n').map(String::from).collect(),
            };
            text = replace_field(&text, "Paths", &lines, true);
        }
        text
    }
}

#[derive(Default)]
struct Reply {
    said: Option<String>,
    refused: Option<String>,
}

impl Ui for Reply {
    fn line(&mut self, text: &str, error: bool) {
        let slot = if error {
            &mut self.refused
        } else {
            &mut self.said
        };
        slot.get_or_insert_with(|| display(text));
    }

    fn text(&mut self, _data: &[u8]) {}

    fn debug(&mut self, _text: &str) {}

    fn password(&mut self, _prompt: &str) -> Result<String, String> {
        Err("the server asked for a password; run `fcc login`, then try again".into())
    }
}

fn run(
    cfg: &Config,
    args: &[&str],
    write: bool,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<(Outcome, Option<String>), String> {
    let mut reply = Reply::default();
    let session =
        Session::open_with_proxy_and_cancel_report(cfg, &mut reply, Some(cancel.clone()), proxy)
            .map_err(RunFailure::message)?;
    let owned: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let result = session.run_cancellable("user-stream", &owned);
    let unknown = |error: String| match write {
        true => format!("{error}. The server may already have done it; look before trying again"),
        false => error,
    };
    match result {
        Ok(outcome) if outcome.error => {
            let refused = reply
                .refused
                .unwrap_or_else(|| "the server refused the request".into());
            Err(match reply.said.filter(|_| write) {
                Some(said) => format!("{refused} · {said}"),
                None => refused,
            })
        }
        Ok(_) if !write && cancel.is_cancelled() => Err(forcecraft_client::net::CANCELLED.into()),
        Ok(outcome) => Ok((outcome, reply.said)),
        Err(failure) => Err(unknown(failure.message())),
    }
}

fn form(
    cfg: &Config,
    args: &[&str],
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Spec, String> {
    let (outcome, _) = run(cfg, args, false, cancel, proxy)?;
    let text = outcome
        .spec
        .ok_or("The server sent no stream specification")?;
    Spec::parse(&text)
}

pub fn read(
    cfg: &Config,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Spec, String> {
    check_stream_path(name)?;
    form(cfg, &["-o", name], cancel, proxy)
}

pub fn template_mainline(
    cfg: &Config,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Spec, String> {
    check_stream_path(name)?;
    form(cfg, &["-o", "-t", "mainline", name], cancel, proxy)
}

pub fn template_child(
    cfg: &Config,
    parent: &str,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<Spec, String> {
    check_parent_path(parent)?;
    check_stream_path(name)?;
    form(
        cfg,
        &["-o", "-t", "development", "-P", parent, name],
        cancel,
        proxy,
    )
}

pub fn save(
    cfg: &Config,
    original: &Spec,
    updated: &Spec,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    updated.check(original)?;
    if original.exists {
        let now = read(cfg, &original.stream, cancel, proxy)?;
        if !now.exists {
            return Err(format!(
                "Stream {} is gone; nothing saved. Load the streams again",
                original.stream
            ));
        }
        if now.version() != original.version() {
            return Err(format!(
                "Stream {} was changed meanwhile. Nothing saved; open it again",
                original.stream
            ));
        }
    } else {
        let now = read(cfg, &updated.stream, cancel, proxy)?;
        if now.exists {
            return Err(format!(
                "Stream {} already exists; nothing saved. Select it and press Edit stream",
                updated.stream
            ));
        }
    }
    let mut cfg = cfg.clone();
    cfg.input_spec = Some(updated.render());
    let name = updated.stream.clone();
    let (_, said) = run(&cfg, &["-i"], true, cancel, proxy)?;
    Ok(said.unwrap_or_else(|| format!("Stream {name} saved.")))
}

pub fn delete(
    cfg: &Config,
    name: &str,
    cancel: &CancelToken,
    proxy: Option<&ProxyConfig>,
) -> Result<String, String> {
    check_stream_path(name)
        .map_err(|_| "Stream: this path cannot be deleted safely; use fcc".to_string())?;
    let (_, said) = run(cfg, &["-d", name], true, cancel, proxy)?;
    Ok(said.unwrap_or_else(|| format!("Stream {name} deleted.")))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Armed {
    Delete,
    Close,
}

pub struct Editor {
    /// The connection the form came from; saving keeps writing to it.
    pub cfg: Config,
    pub original: Spec,
    pub exists: bool,
    stream: Entity<PathInput>,
    name: Entity<PathInput>,
    parent: Entity<PathInput>,
    kind: Entity<PathInput>,
    description: Entity<PathInput>,
    options: Entity<PathInput>,
    parent_view: Entity<PathInput>,
    paths: Entity<PathInput>,
    pub changed: bool,
    pub armed: Option<Armed>,
}

type Input = Entity<PathInput>;

fn input(
    id: &'static str,
    label: &'static str,
    text: String,
    long: bool,
    cx: &mut Context<Browser>,
) -> Input {
    let field = cx.new(|cx| {
        let field = PathInput::new(id, label, text, cx);
        if long {
            field.long()
        } else {
            field
        }
    });
    cx.subscribe(&field, Browser::stream_event).detach();
    field
}

impl Editor {
    fn new(
        cfg: Config,
        spec: Spec,
        exists: bool,
        cx: &mut Context<Browser>,
    ) -> Result<Self, String> {
        let fields = [
            spec.stream.as_str(),
            spec.name.as_str(),
            spec.parent.as_str(),
            spec.kind.as_str(),
            spec.description.as_str(),
            spec.options.as_str(),
            spec.parent_view.as_str(),
            spec.paths.as_str(),
        ];
        if fields.iter().any(|text| {
            text.len() > path_input::MAX_TEXT
                || text
                    .chars()
                    .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
        }) {
            return Err(format!(
                "Stream {} is too large or unusual to edit here; use fcc stream",
                spec.stream
            ));
        }
        Ok(Self {
            stream: input("stream-path", "Stream path", spec.stream.clone(), false, cx),
            name: input("stream-name", "Short name", spec.name.clone(), false, cx),
            parent: input("stream-parent", "Parent", spec.parent.clone(), false, cx),
            kind: input("stream-kind", "Type", spec.kind.clone(), false, cx),
            description: input(
                "stream-description",
                "Description",
                spec.description.clone(),
                true,
                cx,
            ),
            options: input("stream-options", "Options", spec.options.clone(), false, cx),
            parent_view: input(
                "stream-parent-view",
                "Parent view",
                spec.parent_view.clone(),
                false,
                cx,
            ),
            paths: input("stream-paths", "Paths", spec.paths.clone(), true, cx),
            exists,
            changed: false,
            armed: None,
            cfg,
            original: spec,
        })
    }

    fn read(&self, cx: &App) -> Spec {
        let text = |field: &Input| field.read(cx).text().to_string();
        Spec {
            stream: text(&self.stream).trim().to_string(),
            name: text(&self.name).trim().to_string(),
            parent: text(&self.parent).trim().to_string(),
            kind: text(&self.kind).trim().to_string(),
            description: text(&self.description),
            options: text(&self.options).trim().to_string(),
            parent_view: text(&self.parent_view).trim().to_string(),
            paths: text(&self.paths),
            exists: self.exists,
            source: self.original.source.clone(),
        }
    }

    fn stream_changed(&self, cx: &App) -> String {
        self.stream.read(cx).text().trim().to_string()
    }
}

impl Browser {
    pub fn stream_event(&mut self, _: Input, event: &PathEvent, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        match event {
            PathEvent::PasteRefused => self.refuse(path_input::paste_refused(), cx),
            PathEvent::Edited => {
                if let Some(editor) = &mut self.stream_editor {
                    editor.changed = true;
                    editor.armed = None;
                }
                self.say("Not saved yet", cx);
            }
        }
    }

    fn stream_editor_input_allowed(&self) -> bool {
        self.running.is_none() && self.no_form()
    }

    pub fn open_new_stream(&mut self, child: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.stream_editor_input_allowed() {
            return;
        }
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let name = self.stream_new.read(cx).text().trim().to_string();
        if name.is_empty() {
            return self.refuse(
                "Enter the new stream path first, such as //streams/dev".into(),
                cx,
            );
        }
        if let Err(reason) = check_stream_path(&name) {
            return self.refuse(reason, cx);
        }
        let parent = child.then(|| {
            self.listing
                .rows
                .get(self.cursor)
                .filter(|row| row.kind == crate::query::Kind::Stream)
                .map(|row| row.path.clone())
        });
        let parent = match (child, parent) {
            (true, Some(Some(parent))) => Some(parent),
            (true, _) => return self.refuse("Choose the parent stream first".into(), cx),
            (false, _) => None,
        };
        if let Some(parent) = &parent {
            if let Err(reason) = check_stream_path(parent) {
                return self.refuse(reason, cx);
            }
        }
        let (cancel, proxy) = (
            self.occupy("Reading the stream form…", cx),
            self.proxy.clone(),
        );
        let work = cx.background_spawn(async move {
            match parent {
                Some(parent) => template_child(&cfg, &parent, &name, &cancel, proxy.as_ref()),
                None => template_mainline(&cfg, &name, &cancel, proxy.as_ref()),
            }
            .map(|spec| (cfg, spec))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some((cfg, spec)) = this.settle(result, cx) else {
                    return;
                };
                if spec.exists {
                    return this.refuse(
                        format!(
                            "Stream {} exists; select it and press Edit stream",
                            spec.stream
                        ),
                        cx,
                    );
                }
                match Editor::new(cfg, spec, false, cx) {
                    Ok(editor) => {
                        let focus = editor.stream.read(cx).focus().clone();
                        window.focus(&focus, cx);
                        this.stream_editor = Some(editor);
                        this.say("New stream: edit its fields, then save", cx);
                    }
                    Err(reason) => this.refuse(reason, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_stream_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.stream_editor_input_allowed() {
            return;
        }
        let row = self.listing.rows.get(self.cursor);
        let Some(path) = row
            .filter(|row| row.kind == crate::query::Kind::Stream)
            .map(|row| row.path.clone())
        else {
            return self.refuse("Choose a stream first".into(), cx);
        };
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let (cancel, proxy) = (self.occupy("Reading the stream…", cx), self.proxy.clone());
        let work = cx.background_spawn(async move {
            let spec = read(&cfg, &path, &cancel, proxy.as_ref())?;
            if !spec.exists {
                return Err(format!("Stream {path} is gone; load the streams again"));
            }
            Ok((cfg, spec))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some((cfg, spec)) = this.settle(result, cx) else {
                    return;
                };
                match Editor::new(cfg, spec, true, cx) {
                    Ok(editor) => {
                        let focus = editor.description.read(cx).focus().clone();
                        window.focus(&focus, cx);
                        this.stream_editor = Some(editor);
                        this.say("Stream opened", cx);
                    }
                    Err(reason) => this.refuse(reason, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn refuse_stream_target(&mut self, what: &str, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.stream_editor {
            editor.armed = None;
        }
        self.refuse(
            format!(
                "Connection changed while this stream was open. {what}; close it and open it again"
            ),
            cx,
        );
    }

    fn stream_target_changed(&self, cfg: &Config, cx: &App) -> bool {
        Connection::of(cfg) != self.fields.read(cx)
    }

    pub fn save_stream_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(editor) = &self.stream_editor else {
            return;
        };
        let target = editor.cfg.clone();
        if self.stream_target_changed(&target, cx) {
            return self.refuse_stream_target("Nothing saved", cx);
        }
        let Some(editor) = &mut self.stream_editor else {
            return;
        };
        editor.armed = None;
        let (cfg, original, updated) =
            (editor.cfg.clone(), editor.original.clone(), editor.read(cx));
        window.focus(&self.focus, cx);
        self.start(
            crate::act::Task::StreamSave {
                cfg: crate::act::Target(cfg),
                original,
                updated,
            },
            cx,
        );
    }

    fn confirmed_stream(&mut self, what: Armed, question: String, cx: &mut Context<Self>) -> bool {
        let Some(editor) = &mut self.stream_editor else {
            return false;
        };
        if editor.armed == Some(what) {
            return true;
        }
        editor.armed = Some(what);
        self.say(question, cx);
        false
    }

    pub fn delete_stream_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(editor) = &self.stream_editor else {
            return;
        };
        let target = editor.cfg.clone();
        if self.stream_target_changed(&target, cx) {
            return self.refuse_stream_target("Nothing deleted", cx);
        }
        let (cfg, name) = (editor.cfg.clone(), editor.stream_changed(cx));
        let conn = Connection::of(&cfg);
        let question = format!(
            "Delete stream {name} from {} on {}? Press Confirm delete",
            conn.user, conn.server
        );
        if self.confirmed_stream(Armed::Delete, question, cx) {
            if let Some(editor) = &mut self.stream_editor {
                editor.armed = None;
            }
            window.focus(&self.focus, cx);
            self.start(
                crate::act::Task::StreamDelete {
                    cfg: crate::act::Target(cfg),
                    name,
                },
                cx,
            );
        }
    }

    pub fn close_stream_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(editor) = &self.stream_editor else {
            return;
        };
        let changed = editor.changed;
        let question = "Changes are not saved. Press Discard changes to drop them";
        if !changed || self.confirmed_stream(Armed::Close, question.into(), cx) {
            self.stream_editor = None;
            window.focus(&self.files.clone(), cx);
            self.say("Stream closed", cx);
        }
    }

    pub fn streams_may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(editor) = &self.stream_editor else {
            let question = "Changes are not saved. Close the window again to drop them";
            return self.form_may_close(question, cx);
        };
        if !editor.changed {
            return true;
        }
        let question = "Changes are not saved. Close the window again to drop them";
        self.confirmed_stream(Armed::Close, question.into(), cx)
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
    let verb = if editor.exists { "Edit" } else { "New" };
    let shown = editor.stream_changed(cx);
    let shown = if shown.is_empty() {
        editor.original.stream.clone()
    } else {
        shown
    };
    let conn = Connection::of(&editor.cfg);
    let title = format!("{verb} stream {shown} of {} on {}", conn.user, conn.server);
    let (deleting, closing) = (
        editor.armed == Some(Armed::Delete),
        editor.armed == Some(Armed::Close),
    );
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
            button("streams-save", "Save stream", !busy)
                .on_click(cx.listener(|this, _, window, cx| this.save_stream_editor(window, cx))),
        )
        .when(editor.exists, |s| {
            let label = if deleting {
                "Confirm delete"
            } else {
                "Delete stream"
            };
            s.child(
                button("streams-delete", label, !busy).on_click(
                    cx.listener(|this, _, window, cx| this.delete_stream_editor(window, cx)),
                ),
            )
        })
        .child(
            button(
                "streams-close",
                if closing { "Discard changes" } else { "Close" },
                !busy,
            )
            .on_click(cx.listener(|this, _, window, cx| this.close_stream_editor(window, cx))),
        );
    let form = div()
        .id("stream-form")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap_2()
        .px_4()
        .py_3()
        .overflow_y_scroll()
        .child(div().flex_none().child(title.clone()))
        .when(busy, |s| s.child(heading("Waiting for the server…")))
        .when(!busy, |s| {
            s.when(!editor.exists, |s| {
                s.child(labelled("Stream path", &editor.stream).flex_none())
            })
            .when(editor.exists, |s| {
                s.child(heading(&format!("Stream path: {}", editor.original.stream)))
            })
            .child(labelled("Short name", &editor.name).flex_none())
            .child(labelled("Parent (none for mainline)", &editor.parent).flex_none())
            .child(labelled("Type", &editor.kind).flex_none())
            .child(heading("Description"))
            .child(editor.description.clone())
            .child(labelled("Options", &editor.options).flex_none())
            .child(labelled("Parent view", &editor.parent_view).flex_none())
            .child(heading(
                "Paths: one per line, such as share ... or exclude ...",
            ))
            .child(editor.paths.clone())
        });
    div()
        .id("stream-editor")
        .role(Role::Form)
        .aria_label(title)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(form)
        .child(actions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::tests::test_config;

    #[test]
    fn stream_paths_are_validated_before_any_request() {
        for good in ["//st/dev", "//streams/main"] {
            assert!(valid_stream_path(good), "{good}");
        }
        for bad in [
            "",
            "-d",
            "-t",
            "//",
            "//st/dev extra",
            "//st/dev\n",
            "//st/dev\t",
            " //st/dev",
            "//st/dev ",
            "st/dev",
        ] {
            assert!(!valid_stream_path(bad), "{bad:?}");
            assert!(check_stream_path(bad).is_err(), "{bad:?}");
        }
        let cfg = test_config(1);
        let cancel = CancelToken::new();
        assert!(template_mainline(&cfg, "-d", &cancel, None).is_err());
        assert!(template_child(&cfg, "//st/main", "-d", &cancel, None).is_err());
        assert!(read(&cfg, "-d", &cancel, None).is_err());
        assert!(delete(&cfg, "-d", &cancel, None).is_err());
        let parent = template_child(&cfg, "-d", "//st/new", &cancel, None).unwrap_err();
        assert!(parent.contains("Parent stream"), "{parent}");
        let child = template_child(&cfg, "//st/main", "-d", &cancel, None).unwrap_err();
        assert!(child.contains("Stream:"), "{child}");
        let delete = delete(&cfg, "//st/dev extra", &cancel, None).unwrap_err();
        assert!(delete.contains("cannot be deleted safely"), "{delete}");
    }
}
