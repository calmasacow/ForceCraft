//! Checks out, reverts, deletes and gets the chosen file, gets a whole folder,
//! adds new files, shelves and unshelves, edits or submits a changelist.

use crate::integrate::{self, Request, Verb};
use crate::path_input::{self, PathEvent, PathInput};
use crate::preview::text_of;
use crate::query::{self, Kind, Listing, Row};
use crate::shell::{button, labelled, Connection};
use crate::streams;
use crate::{rgb, Browser, BORDER, PANEL};
use forcecraft_client::net::CANCELLED;
use forcecraft_client::session::Config;
use forcecraft_client::workspace::{
    self, Action, Edit, Form, Integrated, JobEdit, Resolve, Sheet, Shelf, Submission,
};
use gpui::{
    actions, div, prelude::*, App, Context, Div, Entity, KeyBinding, PathPromptOptions, Window,
};
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

actions!(forcecraft_act, [AskSubmit]);

const SUBMIT: &str = "Submit";

/// Connection settings kept with a stream write. Comparing the fields that
/// identify the connection is enough for the pending-question checks.
#[derive(Clone)]
pub struct Target(pub Config);

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target")
            .field("server", &self.0.addr.key())
            .field("user", &self.0.user)
            .field("workspace", &self.0.client)
            .finish()
    }
}

impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        self.0.addr.key() == other.0.addr.key()
            && self.0.user == other.0.user
            && self.0.client == other.0.client
            && self.0.cwd == other.0.cwd
    }
}

impl Eq for Target {}

/// What the running worker is doing, so a field edit only cancels the matching
/// integration instead of unrelated loads or refreshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunningKind {
    Other,
    Branch,
    Stream,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    File(Action, String),
    /// Into this changelist; 0 is the default one.
    Add(Vec<PathBuf>, u32),
    Shelf(Shelf, u32),
    Edit(Edit),
    /// Gets the description of a changelist into the field.
    Read(u32),
    Resolve(Resolve, String),
    /// Finds an open file on the disk, to ask for its new name.
    Place(String),
    Rename(String, PathBuf),
    /// Shows what the user did to an open file since this revision of it.
    Changes(String, String),
    /// An integration, copy or merge. Only a trial if `true`.
    Integrate(Request, bool),
    /// Saves a stream form on the connection it was read from.
    StreamSave {
        cfg: Target,
        original: streams::Spec,
        updated: streams::Spec,
    },
    /// Deletes a stream on the connection its form came from.
    StreamDelete {
        cfg: Target,
        name: String,
    },
    /// Takes back this submitted changelist. Only a trial if `true`.
    Undo(String, bool),
    /// Moves the workspace to this stream.
    Switch(String),
    /// Makes the workspace what this label holds.
    GetLabel(String),
    /// Puts files into a label: its name, then a file with its revision or a folder.
    Tag(String, String),
    /// Takes a file out of a label: its name, then the file.
    Untag(String, String),
    /// Saves this text in place of the form, on the connection it was read from.
    FormSave(Target, Sheet, String),
    /// Deletes this label or job.
    FormDelete(Form, String),
    /// Gets the description of this job into the field.
    ReadJob(String),
    Job(JobEdit),
    Submit(Submission),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Local edits are lost.
    Revert,
    /// The server named this folder; the user has not agreed to it yet.
    Folder(String, Task),
    /// A shelf is lost.
    Shelf(Shelf),
    /// One of two versions is lost.
    Resolve(Resolve),
    /// What would happen is on show; pressing confirm runs it.
    Integrate(Request),
    /// The changelist to take back; what would happen is on show.
    Undo(String),
    Switch,
    GetLabel,
    Tag,
    /// The label and the file that leaves it.
    Untag(String, String),
    /// A label or job is lost.
    Delete(Form, String),
    Submit,
    /// Closing the window while the server still has to answer.
    Close,
}

enum Step {
    /// Where the file of a [`Task::Place`] is.
    Place(PathBuf),
    Folder(String),
    /// The description a [`Task::Read`] asked for.
    Text(String),
    /// What a [`Task::Changes`] found.
    Changes(String),
    /// What a trial [`Task::Integrate`] or [`Task::Undo`] would do.
    Plan(Integrated),
    /// What the server said, and the list as it is afterwards. `None` if it is
    /// still the same.
    Done(Result<String, String>, Option<Result<Listing, String>>),
}

impl Task {
    /// The connection of a form, which may not be the one in the fields any more.
    fn pinned(&self) -> Option<&Config> {
        match self {
            Self::StreamSave { cfg, .. }
            | Self::StreamDelete { cfg, .. }
            | Self::FormSave(cfg, ..) => Some(&cfg.0),
            _ => None,
        }
    }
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
            Kind::Change
            | Kind::Past
            | Kind::Stream
            | Kind::Label
            | Kind::Job
            | Kind::Submitted => self.refuse("Choose a file first".into(), cx),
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
    pub fn press_submit(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.listed.is_some() {
            return;
        }
        let confirmed = self.ask.take() == Some(Ask::Submit);
        let Some(Change {
            name,
            number: change,
            files,
            ..
        }) = changelist(self).filter(|change| !change.files.is_empty())
        else {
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
        if let Some(reason) = self.misplaced(change, &description) {
            return self.refuse(reason, cx);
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

    /// Asks first where a shelf would be lost.
    fn press_shelf(&mut self, what: Shelf, cx: &mut Context<Self>) {
        if self.running.is_some() || self.listed.is_some() {
            return;
        }
        let confirmed = self.ask.take() == Some(Ask::Shelf(what));
        let Some(change) = changelist(self) else {
            return;
        };
        if let Some(reason) = change.no_shelf(what) {
            return self.refuse(reason.into(), cx);
        }
        let name = &change.name;
        let question = match what {
            Shelf::Replace => format!("Replace the shelf of {name} with its open files?"),
            Shelf::Delete => format!("Delete the shelf of {name}? Open files stay as they are"),
            Shelf::Save | Shelf::Restore => String::new(),
        };
        if confirmed || question.is_empty() {
            return self.start(Task::Shelf(what, change.number), cx);
        }
        self.ask = Some(Ask::Shelf(what));
        self.say(question, cx);
    }

    /// Asks first where one version would be lost.
    fn press_resolve(&mut self, how: Resolve, cx: &mut Context<Self>) {
        if self.running.is_some() || self.listed.is_some() {
            return;
        }
        let confirmed = self.ask.take() == Some(Ask::Resolve(how));
        let Some(path) = unresolved(self) else {
            return self.refuse("This file needs no resolving".into(), cx);
        };
        let integrated = self.listing.rows[self.cursor].action == "integrate";
        let question = match how {
            Resolve::Mine if integrated => {
                format!("Keep {path} as it is here? The other changes are then passed over")
            }
            Resolve::Mine => {
                format!("Keep {path} as it is here? A submit then undoes their change")
            }
            Resolve::Theirs => format!("Replace {path} with their version? Your changes are lost"),
            Resolve::Merge | Resolve::Mark => String::new(),
        };
        if confirmed || question.is_empty() {
            return self.start(Task::Resolve(how, path), cx);
        }
        self.ask = Some(Ask::Resolve(how));
        self.say(question, cx);
    }

    /// Takes the chosen file along until the user has chosen its changelist.
    fn press_move(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.listed.is_some() {
            return;
        }
        self.ask = None;
        let row = self.listing.rows.get(self.cursor);
        if let Some(path) = self.moving.take() {
            if let Some(change) = changelist(self) {
                self.start(Task::Edit(Edit::Move(path, change.number)), cx);
            }
        } else if let Some(row) = row.filter(|row| row.kind == Kind::Open) {
            let path = row.path.clone();
            self.say(
                format!("Choose a changelist for {path}, then press Move here"),
                cx,
            );
            self.moving = Some(path);
        } else {
            self.refuse("Choose a file first".into(), cx);
        }
    }

    /// Takes a file or folder along until the user has named the target.
    fn press_from(&mut self, from: String, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.path.read(cx).focus().clone();
        window.focus(&path, cx);
        self.ask = None;
        self.say(
            format!("Put the target of {from} into Depot path, then press Integrate here"),
            cx,
        );
        self.from = Some(from);
    }

    /// First shows what would happen; the second press does it.
    fn press_integrate(&mut self, cx: &mut Context<Self>) {
        let Some(from) = self.from.clone().filter(|_| self.running.is_none()) else {
            return;
        };
        let ask = self.ask.take();
        self.preview = None;
        let to = match into(&from, self.path.read(cx).text()) {
            Ok(to) => to,
            Err(reason) => return self.refuse(reason, cx),
        };
        let request = match Request::files(from, to) {
            Ok(request) => request,
            Err(reason) => return self.refuse(reason, cx),
        };
        // The path may be another one by now.
        let trial = ask != Some(Ask::Integrate(request.clone()));
        self.start(Task::Integrate(request, trial), cx);
    }

    pub fn integration_pending(&self) -> bool {
        self.from.is_some()
            || matches!(
                &self.ask,
                Some(Ask::Integrate(_)) | Some(Ask::Folder(_, Task::Integrate(_, _)))
            )
    }

    pub fn stop_integration(&mut self, cx: &mut Context<Self>) {
        let said = match &self.ask {
            Some(Ask::Integrate(request)) | Some(Ask::Folder(_, Task::Integrate(request, _))) => {
                request.stop_message()
            }
            _ => "Not integrated",
        };
        self.from = None;
        self.ask = None;
        self.preview = None;
        self.say(said, cx);
    }

    pub(crate) fn branch_event(
        &mut self,
        _: Entity<PathInput>,
        event: &PathEvent,
        cx: &mut Context<Self>,
    ) {
        if self.writing() {
            return;
        }
        if matches!(event, PathEvent::PasteRefused) {
            return self.refuse(path_input::paste_refused(), cx);
        }
        let message = "Branch spec changed. Press Integrate branch to look again";
        if self.running.is_some() && self.running_kind == RunningKind::Branch {
            if let Some(token) = &self.running {
                token.cancel();
            }
            self.stale = Some("Branch spec changed");
            return;
        }
        let pending = match &self.ask {
            Some(Ask::Integrate(request)) | Some(Ask::Folder(_, Task::Integrate(request, _))) => {
                request.is_branch()
            }
            _ => false,
        };
        if pending {
            self.ask = None;
            self.preview = None;
        }
        self.say(message, cx);
    }

    pub(crate) fn parent_event(
        &mut self,
        _: Entity<PathInput>,
        event: &PathEvent,
        cx: &mut Context<Self>,
    ) {
        if self.writing() {
            return;
        }
        if matches!(event, PathEvent::PasteRefused) {
            return self.refuse(path_input::paste_refused(), cx);
        }
        let message = "Parent stream changed. Press copy or merge to look again";
        if self.running.is_some() && self.running_kind == RunningKind::Stream {
            if let Some(token) = &self.running {
                token.cancel();
            }
            self.stale = Some("Parent stream changed");
            return;
        }
        let pending = match &self.ask {
            Some(Ask::Integrate(request)) | Some(Ask::Folder(_, Task::Integrate(request, _))) => {
                request.is_stream()
            }
            _ => false,
        };
        if pending {
            self.ask = None;
            self.preview = None;
        }
        self.say(message, cx);
    }

    /// Starts a branch integration from the branch field, or confirms its plan.
    fn press_branch(&mut self, reverse: bool, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let name = self.branch.read(cx).text().trim().to_string();
        if name.is_empty() {
            return self.refuse("Enter a branch spec name first".into(), cx);
        }
        let request = match Request::branch(name, reverse) {
            Ok(request) => request,
            Err(reason) => return self.refuse(reason, cx),
        };
        if self.ask == Some(Ask::Integrate(request.clone())) {
            return self.start(Task::Integrate(request, false), cx);
        }
        self.preview = None;
        self.start(Task::Integrate(request, true), cx);
    }

    /// Starts a copy or merge between the chosen stream and its parent.
    fn press_stream_change(&mut self, verb: Verb, reverse: bool, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let row = self.listing.rows.get(self.cursor);
        let Some(stream) = row
            .filter(|row| row.kind == Kind::Stream)
            .map(|row| row.path.clone())
        else {
            return self.refuse("Choose a stream first".into(), cx);
        };
        let parent = self.stream_parent.read(cx).text().trim().to_string();
        let parent = (!parent.is_empty()).then_some(parent);
        let request = match Request::stream(verb, stream, parent, reverse) {
            Ok(request) => request,
            Err(reason) => return self.refuse(reason, cx),
        };
        if self.ask == Some(Ask::Integrate(request.clone())) {
            return self.start(Task::Integrate(request, false), cx);
        }
        self.preview = None;
        self.start(Task::Integrate(request, true), cx);
    }

    /// Runs a branch or stream plan that has been shown.
    pub fn confirm_integration(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(Ask::Integrate(request)) = self.ask.clone() else {
            return;
        };
        if request.is_branch() || request.is_stream() {
            self.start(Task::Integrate(request, false), cx);
        }
    }

    /// Takes the chosen revision of a history row, or of a shown changelist
    /// file, as the source to integrate.
    pub fn integrate_revision(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let Some(row) = row.filter(|row| {
            row.kind == Kind::Past || (row.kind == Kind::Depot && !self.behind.is_empty())
        }) else {
            return;
        };
        let rev = row.rev.clone();
        let number = rev.strip_prefix('#').unwrap_or_default();
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return self.refuse(
                "This revision cannot be integrated here; use fcc".into(),
                cx,
            );
        }
        self.press_from(format!("{}{rev}", row.path), window, cx);
    }

    /// Takes the change of a history row as the source to integrate, limited
    /// to that one change.
    pub fn integrate_history_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let Some(row) = row.filter(|row| row.kind == Kind::Past) else {
            return;
        };
        let Some(number) = row
            .change
            .strip_prefix("change ")
            .and_then(|n| n.parse::<u32>().ok())
        else {
            return self.refuse("This revision names no changelist; use fcc".into(), cx);
        };
        self.press_from(format!("{}@{number},{number}", row.path), window, cx);
    }

    /// Takes the chosen submitted changelist within the listed depot scope as
    /// the source to integrate, limited to that one change.
    pub fn integrate_changelist(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let Some(number) = row
            .filter(|row| row.kind == Kind::Submitted)
            .and_then(|row| row.path.parse::<u32>().ok())
        else {
            return self.refuse("Choose a submitted changelist first".into(), cx);
        };
        let Some((_, scope)) = self.listed.as_deref().and_then(query::changes_of) else {
            return self.refuse("List changelists for a depot path first".into(), cx);
        };
        if scope.contains(['#', '@']) {
            return self.refuse(
                "Depot path: list changelists for a path without a revision first".into(),
                cx,
            );
        }
        self.press_from(format!("{scope}@{number},{number}"), window, cx);
    }

    pub fn new_label(cx: &mut Context<Self>) -> Entity<PathInput> {
        let input = cx.new(|cx| PathInput::new("label", "New label", String::new(), cx));
        // What was asked no longer matches the name.
        cx.subscribe(&input, |this, _, _: &PathEvent, cx| {
            if this.running.is_none() {
                this.ask = None;
                cx.notify();
            }
        })
        .detach();
        input
    }

    /// Lets the user choose a label for `files`.
    fn press_label(&mut self, files: String, cx: &mut Context<Self>) {
        self.fill(Some(query::LABELS.into()), cx);
        // Not if the list could not be asked for.
        if self.running.is_some() {
            self.labelling = Some(files);
        }
    }

    fn press_tag(&mut self, cx: &mut Context<Self>) {
        let Some(files) = self.labelling.clone().filter(|_| self.running.is_none()) else {
            return;
        };
        let typed = self.label.read(cx).text().trim().to_string();
        let chosen = self.listing.rows.get(self.cursor);
        let known = |name: &str| self.listing.rows.iter().any(|row| row.path == name);
        let (name, new) = match (typed.is_empty(), chosen) {
            (false, _) => (typed.clone(), !known(&typed)),
            (true, Some(row)) => (row.path.clone(), false),
            (true, None) => return self.refuse("Type a name for a new label first".into(), cx),
        };
        if self.ask == Some(Ask::Tag) {
            return self.start(Task::Tag(name, files), cx);
        }
        let question = match new {
            true => format!("Make label {name} with {files}?"),
            false => {
                format!("Put {files} into label {name}? Other revisions of it leave the label")
            }
        };
        self.ask = Some(Ask::Tag);
        self.say(question, cx);
    }

    pub fn stop_labelling(&mut self, cx: &mut Context<Self>) {
        self.labelling = None;
        self.ask = None;
        self.say("Not labelled", cx);
    }

    /// Makes the workspace what the chosen label holds, after a question.
    fn press_get_label(&mut self, cx: &mut Context<Self>) {
        let Some(name) = label(self).filter(|_| self.running.is_none()) else {
            return;
        };
        if self.ask == Some(Ask::GetLabel) {
            return self.start(Task::GetLabel(name), cx);
        }
        let question = format!(
            "Make workspace {} what label {name} holds? Files that are not in it leave this \
             computer; open and changed ones stay",
            self.source.workspace
        );
        self.ask = Some(Ask::GetLabel);
        self.say(question, cx);
    }

    /// Lists the files of the chosen label.
    fn show_label(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = label(self).filter(|_| self.running.is_none()) else {
            return;
        };
        let path = format!("//...@{name}");
        let field = self.path.clone();
        field.update(cx, |field, cx| field.set_text(&path, window, cx));
        // After the edit was reported, or it would cancel this very request.
        cx.defer_in(window, |this, _, cx| {
            this.load(cx);
            this.in_label = Some(name).filter(|_| this.running.is_some());
        });
    }

    /// Takes the chosen file out of the label that is listed, after a question.
    fn press_untag(&mut self, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let row = row.filter(|row| row.kind == Kind::Depot && self.running.is_none());
        let (Some(label), Some(row)) = (self.in_label.clone(), row) else {
            return;
        };
        let file = row.path.clone();
        let ask = Ask::Untag(label.clone(), file.clone());
        if self.ask.as_ref() == Some(&ask) {
            return self.start(Task::Untag(label, file), cx);
        }
        self.ask = Some(ask);
        self.say(
            format!("Take {file} out of label {label}? The file stays"),
            cx,
        );
    }

    fn press_new_label(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.label.read(cx).text().trim().to_string();
        self.open_form(Form::Label, name, true, window, cx);
    }

    /// Shows the search field and goes there, or hides it.
    pub fn show_search(&mut self, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = show;
        let focus = match show {
            true => self.search.read(cx).focus().clone(),
            false => self.files.clone(),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Searches the folder in the path field for the text, or for files with it
    /// in their names.
    pub fn start_search(&mut self, names: bool, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let text = self.search.read(cx).text().to_string();
        // Spaces around a name are a slip, in a text they may be meant.
        let text = if names { text.trim() } else { &text };
        if text.trim().is_empty() || text.contains(char::is_control) {
            return self.refuse("Enter what to search for first".into(), cx);
        }
        if names && (text.contains(['#', '@', '%']) || text.contains("...")) {
            let reason = "File names: # @ % and ... cannot be searched for here; use fcc files";
            return self.refuse(reason.into(), cx);
        }
        let path = self.path.read(cx).text().trim().to_string();
        let (place, rev) = path.split_at(path.find(['#', '@']).unwrap_or(path.len()));
        let folder = place
            .strip_suffix("...")
            .or(place.strip_suffix('*'))
            .unwrap_or(place);
        let odd = folder.contains('*') || folder.contains("...") || !folder.ends_with('/');
        if odd || query::depot_path(&path).is_err() {
            let reason = "Depot path: enter the folder to search, such as //depot/main/...";
            return self.refuse(reason.into(), cx);
        }
        let scope = format!("{folder}...{rev}");
        self.fill(Some(query::search_path(names, &scope, text)), cx);
    }

    /// Lists the submitted changelists with files in the depot path, those in
    /// deeper folders too.
    pub fn list_changes(&mut self, cx: &mut Context<Self>) {
        let path = self.path.read(cx).text().trim().to_string();
        let path = match path.strip_suffix("/*") {
            Some(folder) => format!("{folder}/..."),
            None => path,
        };
        match query::depot_path(&path) {
            Ok(path) => {
                let user = self.whose.read(cx).text().trim().to_string();
                if user.contains(char::is_control) {
                    return self.refuse("User: not a name".into(), cx);
                }
                self.fill(Some(query::changes_path(&user, &path)), cx)
            }
            Err(reason) => self.refuse(format!("Depot path: {reason}"), cx),
        }
    }

    /// Shows what would be opened, then opens it when pressed again.
    fn press_undo(&mut self, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let Some(row) = row.filter(|row| row.kind == Kind::Submitted) else {
            return;
        };
        let number = row.path.clone();
        let trial = self.ask != Some(Ask::Undo(number.clone()));
        self.start(Task::Undo(number, trial), cx);
    }

    /// Lists the jobs that fit the field, for this changelist or none.
    pub fn list_jobs(&mut self, change: u32, cx: &mut Context<Self>) {
        let find = self.find.read(cx).text().trim().to_string();
        if find.contains(char::is_control) {
            return self.refuse("Find jobs: plain text only".into(), cx);
        }
        self.fill(Some(query::jobs_path(change, &find)), cx);
    }

    /// The same for the changelist the list is for already.
    pub fn find_jobs(&mut self, cx: &mut Context<Self>) {
        let listed = self.listed.as_deref().and_then(query::jobs_of);
        let change = listed.map_or(0, |(change, _)| change);
        self.list_jobs(change, cx);
    }

    pub fn new_job_text(text: String, cx: &mut Context<Self>) -> Entity<PathInput> {
        let input = cx.new(|cx| PathInput::new("job", "Job description", text, cx).long());
        cx.subscribe(&input, |this, input, _: &PathEvent, cx| {
            if input.read(cx).text().is_empty() {
                this.job_read = None;
            }
        })
        .detach();
        input
    }

    /// Makes a job of the text, or saves the text that was read from one.
    fn press_job(&mut self, cx: &mut Context<Self>) {
        let text = self.job.read(cx).text().trim_end().to_string();
        if text.trim().is_empty() {
            return self.refuse("Enter a description of the job first".into(), cx);
        }
        let edit = match self.job_read.clone() {
            Some((name, read)) => JobEdit::Describe(name, text, read),
            None => JobEdit::New(text),
        };
        self.start(Task::Job(edit), cx);
    }

    fn press_read_job(&mut self, cx: &mut Context<Self>) {
        let Some(row) = job(self) else { return };
        let name = row.path.clone();
        let text = self.job.read(cx).text();
        let read = self.job_read.as_ref().map_or("", |(_, text)| text);
        if !text.trim().is_empty() && text != read {
            return self.refuse("Save or empty the description field first".into(), cx);
        }
        self.start(Task::ReadJob(name), cx);
    }

    fn press_switch(&mut self, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let Some(row) = row.filter(|row| row.kind == Kind::Stream && row.change.is_empty()) else {
            return;
        };
        if self.running.is_some() {
            return;
        }
        let stream = row.path.clone();
        if self.ask == Some(Ask::Switch) {
            return self.start(Task::Switch(stream), cx);
        }
        let question = format!(
            "Move workspace {} to {stream}? Files here change when you get the newest",
            self.source.workspace
        );
        self.ask = Some(Ask::Switch);
        self.say(question, cx);
    }

    fn press_edit(&mut self, what: fn(u32, String) -> Edit, cx: &mut Context<Self>) {
        if self.running.is_some() || self.listed.is_some() {
            return;
        }
        self.ask = None;
        let Some(change) = changelist(self) else {
            return;
        };
        let text = self.description.read(cx).text().trim().to_string();
        let mut edit = what(change.number, text);
        if let Edit::Describe(number, text, read) = &mut edit {
            if let Some(reason) = self.misplaced(*number, text) {
                return self.refuse(reason, cx);
            }
            *read = self.read.as_ref().map(|(_, text)| text.clone());
        }
        let refused = match &edit {
            Edit::New(text) | Edit::Describe(_, text, _) if text.is_empty() => {
                Some("Enter a description first")
            }
            Edit::New(_) => None,
            _ if change.number == 0 => Some("Choose a numbered changelist first"),
            Edit::Delete(_) if !change.files.is_empty() => Some("This changelist has open files"),
            Edit::Delete(_) if change.shelved => Some("Delete the shelf of this changelist first"),
            _ => None,
        };
        match refused {
            Some(reason) => self.refuse(reason.into(), cx),
            None => self.start(Task::Edit(edit), cx),
        }
    }

    /// Why this text cannot go to that changelist: it was read from another.
    fn misplaced(&self, number: u32, text: &str) -> Option<String> {
        let (from, _) = self.read.as_ref()?;
        (*from != number && !text.is_empty())
            .then(|| format!("This is the description of changelist {from}; choose that one"))
    }

    /// Gets the description of the chosen changelist, all lines of it.
    fn press_read(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.listed.is_some() {
            return;
        }
        self.ask = None;
        let number = changelist(self).map_or(0, |change| change.number);
        if number == 0 {
            return self.refuse("Choose a numbered changelist first".into(), cx);
        }
        let text = self.description.read(cx).text();
        let read = self.read.as_ref().map_or("", |(_, text)| text);
        if !text.trim().is_empty() && text != read {
            return self.refuse("Save or empty the description field first".into(), cx);
        }
        self.start(Task::Read(number), cx);
    }

    /// The description field, which stands for no changelist yet.
    pub fn new_description(text: String, cx: &mut Context<Self>) -> Entity<PathInput> {
        let input = cx.new(|cx| PathInput::new("description", "Description", text, cx).long());
        cx.subscribe(&input, |this, input, event: &PathEvent, cx| {
            if input.read(cx).text().is_empty() {
                this.read = None;
            }
            if this.running.is_some() {
                return;
            }
            // What was asked no longer matches the text.
            let asked = this.ask.take().is_some();
            match event {
                PathEvent::PasteRefused => {
                    let max = path_input::MAX_TEXT;
                    let reason = format!("Nothing pasted: plain text of at most {max} bytes only");
                    this.refuse(reason, cx)
                }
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

    /// Lets the user choose new files, or folders of them, in the dialog of the
    /// system. Linux dialogs offer one or the other.
    fn choose(&mut self, folders: bool, cx: &mut Context<Self>) {
        if self.running.is_some() || self.choosing {
            return;
        }
        self.ask = None;
        // Chosen now: the list can move on while the dialog is open.
        let change = target(self);
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some("Add".into()),
        });
        self.after_dialog(
            chosen,
            "The system shows no file dialog; use fcc add",
            |_, _| (),
            move |paths| Task::Add(paths, change),
            cx,
        );
    }

    /// Lets the user choose a new name for the file `path`, which is at `local`.
    fn choose_name(&mut self, path: String, local: PathBuf, cx: &mut Context<Self>) {
        let folder = local.parent().unwrap_or(&local);
        let name = local.file_name().and_then(|name| name.to_str());
        let chosen = cx.prompt_for_new_path(folder, name);
        self.say("Choose the new name or folder", cx);
        self.after_dialog(
            chosen,
            "The system shows no file dialog; use fcc move",
            |this, cx| {
                if this.running.is_none() {
                    this.say("Not moved", cx);
                }
            },
            move |to| Task::Rename(path, to),
            cx,
        );
    }

    /// Runs what the user chose, unless the window has moved on meanwhile.
    fn after_dialog<T: 'static, E: 'static, C: 'static>(
        &mut self,
        chosen: impl Future<Output = Result<Result<Option<T>, E>, C>> + 'static,
        missing: &'static str,
        closed: fn(&mut Self, &mut Context<Self>),
        task: impl FnOnce(T) -> Task + 'static,
        cx: &mut Context<Self>,
    ) {
        self.choosing = true;
        let shown = self.fields.read(cx);
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| {
                this.choosing = false;
                cx.notify();
                let chosen = match chosen {
                    Ok(Ok(Some(chosen))) => chosen,
                    Ok(Ok(None)) => return closed(this, cx),
                    _ => return this.refuse(missing.into(), cx),
                };
                // The window can be used while the dialog is open.
                if this.running.is_some() {
                    return;
                }
                if this.fields.read(cx) != shown {
                    return this.refuse(crate::CONNECTION_CHANGED.into(), cx);
                }
                this.start(task(chosen), cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn press_rename(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.choosing {
            return;
        }
        match named(self) {
            Some(path) => self.start(Task::Place(path), cx),
            None => self.refuse("Choose an open file that is not deleted".into(), cx),
        }
    }

    pub fn press_changes(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.listing.rows.get(self.cursor) else {
            return;
        };
        if self.running.is_some() || row.kind != Kind::Open {
            return;
        }
        // Not under the name of another file.
        self.preview = None;
        if row.action.ends_with("delete") {
            let reason = format!("{} is open for delete, so there are no edits", row.path);
            return self.refuse(reason, cx);
        }
        match text_of(row) {
            Ok(_) => {
                let task = Task::Changes(row.path.clone(), row.rev.clone());
                self.start(task, cx);
            }
            Err(reason) => self.refuse(reason, cx),
        }
    }

    pub(crate) fn start(&mut self, task: Task, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let shown = self.fields.read(cx);
        let cfg = match task.pinned() {
            Some(cfg) => cfg.clone(),
            None => match shown.config(&self.cfg) {
                Ok(cfg) => cfg,
                Err(reason) => return self.refuse(reason, cx),
            },
        };
        let allowed = match &self.allowed {
            Some((to, root)) if *to == self.source => Some(root.clone()),
            _ => None,
        };
        let (status, counted) = match &task {
            Task::File(Action::Edit, _) => ("Checking out…", false),
            Task::File(Action::Delete, _) => ("Opening for delete…", false),
            Task::Add(..) => ("Adding…", true),
            Task::Read(_) => ("Reading the description…", false),
            Task::File(Action::Revert, _) => ("Reverting…", false),
            Task::File(Action::Sync, _) => ("Getting the newest…", true),
            Task::Shelf(Shelf::Restore, _) => ("Unshelving…", true),
            Task::Shelf(Shelf::Delete, _) => ("Deleting the shelf…", false),
            Task::Shelf(..) => ("Shelving…", true),
            Task::Edit(_) => ("Changing the changelist…", false),
            Task::Resolve(..) => ("Resolving…", false),
            Task::Place(_) => ("Looking for the file…", false),
            Task::Rename(..) => ("Moving…", false),
            Task::Changes(..) => ("Comparing…", false),
            Task::Integrate(request, true) => match request.is_stream() {
                true => ("Looking what would move between the streams…", false),
                false => ("Looking what is new there…", false),
            },
            Task::Integrate(request, _) if request.is_stream() => ("Copying or merging…", false),
            Task::Integrate(..) => ("Integrating…", false),
            Task::StreamSave { .. } => ("Saving the stream…", false),
            Task::StreamDelete { .. } => ("Deleting the stream…", false),
            Task::Undo(_, true) => ("Looking what that changes…", false),
            Task::Undo(..) => ("Undoing…", false),
            Task::Switch(_) => ("Switching…", false),
            Task::GetLabel(_) => ("Getting the files…", true),
            Task::Tag(..) => ("Labelling…", false),
            Task::Untag(..) => ("Taking it out of the label…", false),
            Task::FormSave(..) => ("Saving…", false),
            Task::FormDelete(..) => ("Deleting…", false),
            Task::ReadJob(_) => ("Reading the job…", false),
            Task::Job(_) => ("Changing the job…", false),
            Task::Submit(_) => ("Submitting…", true),
        };
        let (cancel, proxy) = (self.occupy(status, cx), self.proxy.clone());
        self.running_kind = match &task {
            Task::Integrate(request, _) if request.is_branch() => RunningKind::Branch,
            Task::Integrate(request, _) if request.is_stream() => RunningKind::Stream,
            _ => RunningKind::Other,
        };
        self.acting = true;
        self.moving = None;
        let (doing, listed) = (task.clone(), self.listed.clone());
        // Its files are shown where they can be resolved and submitted.
        let integrated = matches!(task, Task::Integrate(_, false) | Task::Undo(_, false));
        let seen = Arc::new(AtomicUsize::new(0));
        if counted {
            self.count(status, Arc::downgrade(&seen), cx);
        }
        let work = cx.background_spawn(async move {
            let proxy = proxy.as_ref();
            let root = match doing {
                // Touches no file here.
                Task::Edit(_)
                | Task::Read(_)
                | Task::Switch(_)
                | Task::Tag(..)
                | Task::Untag(..)
                | Task::FormSave(..)
                | Task::FormDelete(..)
                | Task::ReadJob(_)
                | Task::Job(_)
                | Task::StreamSave { .. }
                | Task::StreamDelete { .. } => String::new(),
                // Read every time: someone may have moved the workspace.
                _ => workspace::local_root(&workspace::read(&cfg, &cancel, proxy)?, &cfg.host)?,
            };
            if let Task::Read(change) = &doing {
                return workspace::read_description(&cfg, *change, &cancel, proxy).map(Step::Text);
            }
            if let Task::ReadJob(name) = &doing {
                return workspace::read_job(&cfg, name, &cancel, proxy).map(Step::Text);
            }
            // Only reads there, and shows it to the user alone.
            if let Task::Changes(path, rev) = &doing {
                return workspace::differences(&cfg, &root, path, rev, &cancel, proxy)
                    .map(Step::Changes);
            }
            if !root.is_empty() && allowed.as_ref() != Some(&root) {
                return Ok(Step::Folder(root));
            }
            if let Task::Place(path) = &doing {
                return workspace::locate(&cfg, &root, path, &cancel, proxy).map(Step::Place);
            }
            if let Task::Integrate(request, true) = &doing {
                return integrate::run(&cfg, &root, request, true, &cancel, proxy)
                    .map(Step::Plan);
            }
            let undo = |number: &str, trial| {
                workspace::undo(&cfg, &root, number, trial, &cancel, proxy)
            };
            if let Task::Undo(number, true) = &doing {
                return undo(number, true).map(Step::Plan);
            }
            let said = match &doing {
                Task::Undo(number, _) => undo(number, false).map(|done| {
                    let done = done.count();
                    format!("Changelist {number} undone here: {done}. Look at the open files, then submit")
                }),
                Task::Integrate(request, _) => {
                    integrate::run(&cfg, &root, request, false, &cancel, proxy)
                        .map(|done| format!("{}. Look at the open files, then submit", done.count()))
                }
                Task::StreamSave {
                    cfg,
                    original,
                    updated,
                } => streams::save(&cfg.0, original, updated, &cancel, proxy),
                Task::StreamDelete { cfg, name } => {
                    streams::delete(&cfg.0, name, &cancel, proxy)
                }
                Task::Place(_) | Task::Changes(..) | Task::Read(_) | Task::ReadJob(_) => {
                    unreachable!("answered above")
                }
                Task::Rename(path, to) => workspace::rename(&cfg, &root, path, to, &cancel, proxy),
                Task::File(action, path) => {
                    workspace::act(&cfg, &root, *action, path, &seen, &cancel, proxy)
                }
                Task::Add(paths, change) => {
                    workspace::add(&cfg, &root, paths, *change, &seen, &cancel, proxy)
                }
                Task::Shelf(what, change) => {
                    workspace::shelf(&cfg, &root, *what, *change, &seen, &cancel, proxy)
                }
                Task::Edit(what) => workspace::edit(&cfg, what, &cancel, proxy),
                Task::Switch(stream) => workspace::switch(&cfg, stream, &cancel, proxy)
                    .map(|said| format!("{said} Get the newest to change the files here")),
                Task::GetLabel(label) => {
                    workspace::get_label(&cfg, &root, label, &seen, &cancel, proxy)
                }
                Task::Tag(label, files) => {
                    workspace::tag(&cfg, label, files, false, &cancel, proxy)
                }
                Task::Untag(label, file) => {
                    workspace::tag(&cfg, label, file, true, &cancel, proxy)
                }
                Task::FormSave(_, read, text) => {
                    workspace::save_form(&cfg, read, text, &cancel, proxy)
                }
                Task::FormDelete(form, name) => {
                    workspace::delete_form(&cfg, *form, name, &cancel, proxy)
                }
                Task::Job(what) => workspace::edit_job(&cfg, what, &cancel, proxy),
                Task::Resolve(how, path) => {
                    workspace::resolve(&cfg, &root, *how, path, &cancel, proxy)
                }
                Task::Submit(what) => workspace::submit(&cfg, &root, what, &seen, &cancel, proxy),
            };
            let same = match doing {
                Task::File(action, _) => action == Action::Sync,
                Task::GetLabel(_) => true,
                Task::Submit(_) => said.as_ref().is_err_and(|error| error == CANCELLED),
                _ => false,
            };
            if same {
                return Ok(Step::Done(said, None));
            }
            // Also after a failure: part of it may have been done.
            let listing = match doing {
                Task::StreamSave { .. } | Task::StreamDelete { .. } => {
                    query::list(&cfg, query::STREAMS, &cancel, proxy)
                }
                _ => match listed.filter(|_| !integrated) {
                    Some(path) => query::list(&cfg, &path, &cancel, proxy),
                    None => query::open_files(&cfg, &cancel, proxy),
                },
            };
            Ok(Step::Done(said, Some(listing)))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.acting = false;
                this.ask = None;
                // The connection may have been edited; its rows are gone then.
                let target_same = task
                    .pinned()
                    .is_none_or(|cfg| Connection::of(cfg) == this.fields.read(cx));
                let same = this.fields.read(cx) == shown && target_same;
                match this.settle(result, cx) {
                    Some(Step::Folder(root)) if same => {
                        let question = format!(
                            "The server says this workspace is in {root}. \
                             Let this window change files there?"
                        );
                        this.ask = Some(Ask::Folder(root, task));
                        this.say(question, cx);
                    }
                    Some(Step::Place(local)) if same => {
                        if let Task::Place(path) = task {
                            this.choose_name(path, local, cx);
                        }
                    }
                    Some(Step::Changes(text)) if same => {
                        if let Task::Changes(path, rev) = task {
                            this.show_changes(format!("Your changes to {path}{rev}"), &text, cx);
                        }
                    }
                    Some(Step::Text(text)) if same => match task {
                        Task::Read(change) => this.show_description(change, text, cx),
                        Task::ReadJob(name) => this.show_job_text(name, text, cx),
                        _ => {}
                    },
                    Some(Step::Plan(plan)) if same => match task {
                        Task::Integrate(request, _) => this.show_plan(request, plan, cx),
                        Task::Undo(number, _) => this.show_undo(number, plan, cx),
                        _ => {}
                    },
                    Some(
                        Step::Folder(_)
                        | Step::Place(_)
                        | Step::Changes(_)
                        | Step::Text(_)
                        | Step::Plan(_),
                    ) => this.say(crate::CONNECTION_CHANGED, cx),
                    Some(Step::Done(said, listing)) => {
                        if let Some(listing) = listing.filter(|_| same) {
                            if integrated {
                                this.listed = None;
                                this.from = None;
                            }
                            this.relist(listing, cx);
                        }
                        if matches!(
                            task,
                            Task::StreamSave { .. } | Task::StreamDelete { .. }
                        ) && !target_same
                        {
                            return this.refuse(
                                "Connection changed while this stream was open. Close it and open it again"
                                    .into(),
                                cx,
                            );
                        }
                        let submit = matches!(task, Task::Submit(_));
                        match said {
                            Ok(said) => {
                                let used =
                                    matches!(task, Task::Edit(Edit::New(_) | Edit::Describe(..)));
                                if matches!(
                                    task,
                                    Task::StreamSave { .. } | Task::StreamDelete { .. }
                                ) {
                                    this.stream_editor = None;
                                }
                                if let Task::FormSave(_, read, _) = &task {
                                    this.form = None;
                                    if read.form == Form::Label {
                                        this.label = Self::new_label(cx);
                                    }
                                }
                                if matches!(task, Task::Tag(..)) {
                                    this.labelling = None;
                                    this.label = Self::new_label(cx);
                                }
                                if matches!(
                                    task,
                                    Task::Job(JobEdit::New(_) | JobEdit::Describe(..))
                                ) {
                                    this.job_read = None;
                                    this.job = Self::new_job_text(String::new(), cx);
                                }
                                if submit || used {
                                    this.read = None;
                                    this.description = Self::new_description(String::new(), cx);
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

    fn show_job_text(&mut self, name: String, text: String, cx: &mut Context<Self>) {
        if unusual(&text) {
            let reason = "This description is too long or unusual for this window; use fcc job";
            return self.refuse(reason.into(), cx);
        }
        self.job = Self::new_job_text(text.clone(), cx);
        self.say(
            format!("Edit the description of job {name}, then press Save job"),
            cx,
        );
        self.job_read = Some((name, text));
    }

    fn show_description(&mut self, change: u32, text: String, cx: &mut Context<Self>) {
        if unusual(&text) {
            let reason = "This description is too long or unusual for this window; use fcc change";
            return self.refuse(reason.into(), cx);
        }
        self.description = Self::new_description(text.clone(), cx);
        self.read = Some((change, text));
        self.say(
            format!("Edit the description of changelist {change}, then press Save description"),
            cx,
        );
    }

    fn show_plan(&mut self, request: Request, plan: Integrated, cx: &mut Context<Self>) {
        self.show_changes(request.title(), &plan.lines, cx);
        // Without the list there is nothing to agree to.
        if self.preview.is_some() {
            self.say(format!("{}. {}", plan.count(), request.ask_tail()), cx);
            self.ask = Some(Ask::Integrate(request));
        }
    }

    fn show_undo(&mut self, number: String, plan: Integrated, cx: &mut Context<Self>) {
        self.show_changes(format!("Undoing changelist {number}"), &plan.lines, cx);
        // Without the list there is nothing to agree to.
        if self.preview.is_some() {
            let question = format!("{}. Undo changelist {number} here?", plan.count());
            self.say(question, cx);
            self.ask = Some(Ask::Undo(number));
        }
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

/// The chosen open file, if it has a place on the disk to move from.
fn named(browser: &Browser) -> Option<String> {
    let row = browser.listing.rows.get(browser.cursor)?;
    (row.kind == Kind::Open && !row.action.contains("delete")).then(|| row.path.clone())
}

/// The chosen open file, if someone else submitted it meanwhile.
fn unresolved(browser: &Browser) -> Option<String> {
    let row = browser.listing.rows.get(browser.cursor)?;
    (row.kind == Kind::Open && !row.note.is_empty()).then(|| row.path.clone())
}

/// Whether the field cannot hold this description as it is.
fn unusual(text: &str) -> bool {
    let odd = |ch: char| ch.is_control() && !matches!(ch, '\n' | '\t');
    text.len() > path_input::MAX_TEXT || text.contains(odd)
}

struct Change {
    name: String,
    /// 0 is the default changelist.
    number: u32,
    shelved: bool,
    /// Depot path and action of each open file.
    files: Vec<(String, String)>,
}

impl Change {
    /// Why `what` cannot be done.
    fn no_shelf(&self, what: Shelf) -> Option<&'static str> {
        match what {
            Shelf::Save if self.number == 0 => {
                Some("The default changelist has no shelf; use a numbered one")
            }
            Shelf::Save | Shelf::Replace if self.files.is_empty() => {
                Some("This changelist has no open files")
            }
            Shelf::Restore | Shelf::Delete if !self.shelved => Some("This changelist has no shelf"),
            _ => None,
        }
    }
}

/// The changelist the chosen row belongs to.
fn changelist(browser: &Browser) -> Option<Change> {
    let rows = &browser.listing.rows;
    let head = rows
        .get(..=browser.cursor)?
        .iter()
        .rposition(|row| row.kind == Kind::Change)?;
    let files = rows[head + 1..]
        .iter()
        .take_while(|row| row.kind == Kind::Open)
        .map(|row| (row.path.clone(), row.action.clone()))
        .collect();
    let Row {
        path,
        change,
        filetype,
        ..
    } = &rows[head];
    let number = change.strip_prefix("change ");
    Some(Change {
        name: path.clone(),
        number: number.map_or(Some(0), |n| n.parse().ok())?,
        shelved: !filetype.is_empty(),
        files,
    })
}

/// The changelist new files go to: the chosen one, if a list of them is shown.
fn target(browser: &Browser) -> u32 {
    let shown = browser.listed.is_none() && browser.behind.is_empty();
    let change = changelist(browser).filter(|_| shown);
    change.map_or(0, |change| change.number)
}

/// Everything below the listed folder, also where the list stops at it.
fn folder(browser: &Browser) -> Option<String> {
    let listed = browser
        .listed
        .as_deref()
        .filter(|path| path.starts_with("//"))?;
    let folder = listed.strip_suffix("...").or(listed.strip_suffix('*'))?;
    folder.ends_with('/').then(|| format!("{folder}..."))
}

/// Where `from` goes if the user typed `text`: a file keeps its name in a folder.
fn into(from: &str, text: &str) -> Result<String, String> {
    let (path, _) = integrate::split_selector(from);
    let text = query::depot_path(text.trim())?;
    let folder = ["/...", "/*", "/"]
        .iter()
        .find_map(|end| text.strip_suffix(end));
    let to = match (path.strip_suffix("/..."), folder) {
        (Some(_), folder) => format!("{}/...", folder.unwrap_or(&text)),
        (None, Some(folder)) => format!("{folder}/{}", path.rsplit('/').next().unwrap_or(path)),
        (None, None) => text,
    };
    match to == path {
        true => Err("Put another file or folder into Depot path; it may be a new one".into()),
        false => Ok(to),
    }
}

fn target_buttons(browser: &Browser, cx: &mut Context<Browser>) -> Div {
    let idle = browser.running.is_none();
    let label = match browser.ask {
        Some(Ask::Integrate(..)) => "Confirm integrate",
        _ => "Integrate here",
    };
    let here = button("integrate-here", label, idle).on_click(cx.listener(
        |this, event: &gpui::ClickEvent, _, cx| {
            if this.ask.is_none() || event.click_count() < 2 {
                this.press_integrate(cx);
            }
        },
    ));
    let stop = button("integrate-stop", "Do not integrate", idle)
        .on_click(cx.listener(|this, _, _, cx| this.stop_integration(cx)));
    div().flex().items_end().gap_3().child(here).child(stop)
}

fn allow_integration_folder(browser: &Browser, cx: &mut Context<Browser>) -> Option<Div> {
    let Some(Ask::Folder(_, Task::Integrate(request, _))) = &browser.ask else {
        return None;
    };
    let idle = browser.running.is_none();
    let allow = button("act", "Allow this folder", idle).on_click(cx.listener(
        |this, event: &gpui::ClickEvent, _, cx| {
            if event.click_count() < 2 {
                this.press(cx);
            }
        },
    ));
    let mut row = div().flex().items_end().gap_3().child(allow);
    if browser.from.is_none() {
        let stop = button("integrate-stop", request.stop_label(), idle)
            .on_click(cx.listener(|this, _, _, cx| this.stop_integration(cx)));
        row = row.child(stop);
    }
    Some(row)
}

fn pending_integration(browser: &Browser, cx: &mut Context<Browser>) -> Option<Div> {
    let Some(Ask::Integrate(request)) = &browser.ask else {
        return None;
    };
    if !(request.is_branch() || request.is_stream()) {
        return None;
    }
    let idle = browser.running.is_none();
    let confirm = button("confirm-integration", request.confirm_label(), idle).on_click(
        cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
            if event.click_count() < 2 {
                this.confirm_integration(cx);
            }
        }),
    );
    let stop = button("cancel-integration", request.stop_label(), idle)
        .on_click(cx.listener(|this, _, _, cx| this.stop_integration(cx)));
    Some(div().flex().items_end().gap_3().child(confirm).child(stop))
}

/// The buttons for the chosen row and the listed folder.
pub fn bar(browser: &Browser, cx: &mut Context<Browser>) -> Div {
    let kind = browser.listing.rows.get(browser.cursor).map(|row| row.kind);
    let bar = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_2()
        .px_4()
        .py_2()
        .bg(rgb(PANEL))
        .border_t_1()
        .border_color(rgb(BORDER));
    // The file actions mean the newest revision, not the chosen one.
    if !browser.behind.is_empty() {
        let back = format!("Back to {}", browser.back());
        let back = button("back", back, browser.running.is_none());
        let history = button("history", "History", browser.running.is_none()).on_click(
            cx.listener(|this, _, window, cx| {
                window.focus(&this.files.clone(), cx);
                this.show_history(cx);
            }),
        );
        let compare = button(
            "compare",
            "Compare with previous",
            browser.running.is_none(),
        )
        .on_click(cx.listener(|this, _, _, cx| this.show_revision_changes(cx)));
        let authors = button(
            "authors",
            "Who changed each line",
            browser.running.is_none(),
        )
        .on_click(cx.listener(|this, _, _, cx| this.show_authors(cx)));
        let row = browser.listing.rows.get(browser.cursor);
        let marked = browser.marked().map(|marked| {
            let other = row.is_some_and(|row| row != marked);
            let words = format!("Compare with {}", marked.rev);
            button("compare-marked", words, other && browser.running.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.compare_marked(cx)))
        });
        let mark = button("mark", "Mark to compare", browser.running.is_none())
            .on_click(cx.listener(|this, _, _, cx| this.mark(cx)));
        let can_rev = row.is_some_and(|row| {
            (row.kind == Kind::Past || row.kind == Kind::Depot)
                && row
                    .rev
                    .strip_prefix('#')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        });
        let can_change = row.is_some_and(|row| {
            row.kind == Kind::Past
                && row
                    .change
                    .strip_prefix("change ")
                    .is_some_and(|n| n.parse::<u32>().is_ok())
        });
        let integrate_rev = button(
            "integrate-rev",
            "Integrate revision…",
            can_rev && browser.running.is_none(),
        )
        .on_click(cx.listener(|this, _, window, cx| this.integrate_revision(window, cx)));
        let integrate_change = button(
            "integrate-change",
            "Integrate its change…",
            can_change && browser.running.is_none(),
        )
        .on_click(cx.listener(|this, _, window, cx| this.integrate_history_change(window, cx)));
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap_3()
            .child(compare)
            .when(browser.past(), |s| s.child(mark))
            .children(marked)
            .child(authors)
            .child(integrate_rev)
            .child(integrate_change)
            .when(!browser.past(), |s| s.child(history))
            .child(back.on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.files.clone(), cx);
                this.close_history(cx);
            })));
        if browser.from.is_some() {
            controls = controls.child(target_buttons(browser, cx));
        }
        let bar = bar.child(controls);
        let bar = match allow_integration_folder(browser, cx) {
            Some(row) => bar.child(row),
            None => bar,
        };
        return match pending_integration(browser, cx) {
            Some(row) => bar.child(row),
            None => bar,
        };
    }
    if browser.listed.as_deref() == Some(query::STREAMS) {
        return bar.child(streams(browser, cx));
    }
    if browser.listed.as_deref() == Some(query::LABELS) {
        return bar.child(labels(browser, cx));
    }
    let changes = browser.listed.as_deref().and_then(query::changes_of);
    if changes.is_some() {
        let ready = browser.running.is_none() && kind == Some(Kind::Submitted);
        let files = button("change-files", "Show files", ready).on_click(cx.listener(
            |this, _, window, cx| {
                window.focus(&this.files.clone(), cx);
                this.show_change_files(cx);
            },
        ));
        let undo = match &browser.ask {
            Some(Ask::Folder(_, task)) if matches!(task, Task::Undo(..)) => "Allow this folder",
            Some(Ask::Undo(_)) => "Confirm undo",
            _ => "Undo changelist",
        };
        let undo = button("undo", undo, ready).on_click(cx.listener(
            |this, event: &gpui::ClickEvent, _, cx| match &this.ask {
                Some(_) if event.click_count() > 1 => {}
                Some(Ask::Folder(_, task)) if matches!(task, Task::Undo(..)) => this.press(cx),
                Some(Ask::Folder(..)) => {}
                _ => this.press_undo(cx),
            },
        ));
        let list = button("list-user", "List", browser.running.is_none())
            .on_click(cx.listener(|this, _, _, cx| this.list_changes(cx)));
        let integrate = button("integrate-changelist", "Integrate changelist…", ready)
            .on_click(cx.listener(|this, _, window, cx| this.integrate_changelist(window, cx)));
        let whose = labelled("User (empty: everyone)", &browser.whose);
        let line = div().flex().items_end().gap_3();
        let mut bar = bar.child(
            line.child(files)
                .child(undo)
                .child(integrate)
                .child(whose)
                .child(list),
        );
        if browser.from.is_some() {
            bar = bar.child(target_buttons(browser, cx));
        }
        bar = match allow_integration_folder(browser, cx) {
            Some(row) => bar.child(row),
            None => bar,
        };
        return match pending_integration(browser, cx) {
            Some(row) => bar.child(row),
            None => bar,
        };
    }
    if let Some((change, _)) = browser.listed.as_deref().and_then(query::jobs_of) {
        return bar.child(jobs(browser, change, cx));
    }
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
    let whole = folder.clone().filter(|all| all != "//...");
    let open = browser.listed.is_none() && kind.is_some();
    let change = changelist(browser);
    let filled = change.as_ref().is_some_and(|c| !c.files.is_empty());
    let number = change.as_ref().map_or(0, |c| c.number);
    let save = match change.as_ref().is_some_and(|c| c.shelved) {
        true => Shelf::Replace,
        false => Shelf::Save,
    };
    let shelves = [
        (save, "shelve", "Shelve", "Confirm shelve"),
        (Shelf::Restore, "unshelve", "Unshelve", ""),
        (Shelf::Delete, "unshelf", "Delete shelf", "Confirm delete"),
    ]
    .map(|(what, id, label, confirm)| {
        let asked = browser.ask == Some(Ask::Shelf(what));
        let ready = idle && change.as_ref().is_some_and(|c| c.no_shelf(what).is_none());
        button(id, if asked { confirm } else { label }, ready).on_click(cx.listener(
            move |this, event: &gpui::ClickEvent, _, cx| {
                if this.ask.is_none() || event.click_count() < 2 {
                    this.press_shelf(what, cx);
                }
            },
        ))
    });
    let resolves = [
        (Resolve::Merge, "merge", "Merge both changes", ""),
        (Resolve::Mark, "merge-mark", "Merge with conflict marks", ""),
        (Resolve::Mine, "keep-mine", "Keep mine", "Confirm keep mine"),
        (
            Resolve::Theirs,
            "take-theirs",
            "Take theirs",
            "Confirm take theirs",
        ),
    ]
    .map(|(how, id, label, confirm)| {
        let asked = browser.ask == Some(Ask::Resolve(how));
        button(id, if asked { confirm } else { label }, idle).on_click(cx.listener(
            move |this, event: &gpui::ClickEvent, _, cx| {
                if this.ask.is_none() || event.click_count() < 2 {
                    this.press_resolve(how, cx);
                }
            },
        ))
    });
    let submit = match browser.ask {
        Some(Ask::Submit) => "Confirm submit",
        _ => "Submit changelist",
    };
    let edit = |id, label, ready, what: fn(u32, String) -> Edit| {
        button(id, label, idle && ready)
            .on_click(cx.listener(move |this, _, _, cx| this.press_edit(what, cx)))
    };
    let moving = browser.moving.is_some();
    let place = button(
        "move",
        if moving {
            "Move here"
        } else {
            "Move to changelist…"
        },
        idle && (moving || kind == Some(Kind::Open)),
    )
    .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
        if this.moving.is_none() || event.click_count() < 2 {
            this.press_move(cx);
        }
    }));
    let empty = number > 0 && !filled && !change.as_ref().is_some_and(|c| c.shelved);
    let remove = edit("change-delete", "Delete changelist", empty, |n, _| {
        Edit::Delete(n)
    });
    let create = edit("change-new", "New changelist", true, |_, text| {
        Edit::New(text)
    });
    let describe = edit("change-text", "Save description", number > 0, |n, text| {
        Edit::Describe(n, text, None)
    });
    let read = button("change-read", "Edit description", idle && number > 0)
        .on_click(cx.listener(|this, _, _, cx| this.press_read(cx)));
    let here = target(browser) > 0;
    let line = || div().flex().items_end().gap_3();
    let buttons = line()
        .flex_wrap()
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
            button(
                "add",
                if here {
                    "Add files here…"
                } else {
                    "Add files…"
                },
                idle && !browser.choosing,
            )
            .on_click(cx.listener(|this, _, _, cx| this.choose(false, cx))),
        )
        .child(
            button(
                "add-folder",
                if here {
                    "Add folder here…"
                } else {
                    "Add folder…"
                },
                idle && !browser.choosing,
            )
            .on_click(cx.listener(|this, _, _, cx| this.choose(true, cx))),
        )
        .child(
            button("history", "History", ready && !asked && !browser.choosing).on_click(
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.files.clone(), cx);
                    this.show_history(cx);
                }),
            ),
        )
        .when(open, |s| {
            let ready = idle && !browser.choosing && named(browser).is_some();
            s.child(
                button(
                    "changes",
                    "Show my changes",
                    idle && kind == Some(Kind::Open),
                )
                .on_click(cx.listener(|this, _, _, cx| this.press_changes(cx))),
            )
            .children(shelves)
            .child(
                button("change-jobs", "Jobs…", idle && number > 0)
                    .on_click(cx.listener(move |this, _, _, cx| this.list_jobs(number, cx))),
            )
            .child(
                button("rename", "Rename or move…", ready)
                    .on_click(cx.listener(|this, _, _, cx| this.press_rename(cx))),
            )
        });
    let row = browser.listing.rows.get(browser.cursor);
    let one = row.map(|row| format!("{}{}", row.path, row.rev));
    let label = |id, text, files: Option<String>| {
        button(id, text, files.is_some()).on_click(cx.listener(move |this, _, _, cx| {
            if let Some(files) = files.clone() {
                this.press_label(files, cx);
            }
        }))
    };
    let label_file = label("label", "Label file…", one.filter(|_| file));
    let label_all = label("label-all", "Label whole folder…", whole.clone());
    let untag = browser.in_label.as_ref().map(|name| {
        let text = match browser.ask {
            Some(Ask::Untag(..)) => "Confirm take out".into(),
            _ => format!("Take out of label {name}"),
        };
        button("untag", text, file).on_click(cx.listener(
            |this, event: &gpui::ClickEvent, _, cx| {
                if this.ask.is_none() || event.click_count() < 2 {
                    this.press_untag(cx);
                }
            },
        ))
    });
    let from = button("integrate", "Integrate file…", file).on_click(cx.listener(
        |this, _, window, cx| {
            let row = this.listing.rows.get(this.cursor);
            if let Some(row) = row.filter(|row| row.kind == Kind::Depot) {
                this.press_from(row.path.clone(), window, cx);
            }
        },
    ));
    let from_all = button("integrate-all", "Integrate whole folder…", whole.is_some()).on_click(
        cx.listener(move |this, _, window, cx| {
            if let Some(folder) = whole.clone() {
                this.press_from(folder, window, cx);
            }
        }),
    );
    let folder_stop = match &browser.ask {
        Some(Ask::Folder(_, Task::Integrate(request, _))) if browser.from.is_none() => {
            Some(request.stop_label())
        }
        _ => None,
    };
    let buttons = match browser.from.is_some() {
        true => buttons.child(target_buttons(browser, cx)),
        // An open text needs the room more.
        false => buttons
            .when(folder_stop.is_some(), |s| {
                s.child(
                    button(
                        "integrate-stop",
                        folder_stop.unwrap_or("Do not integrate"),
                        idle,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.stop_integration(cx))),
                )
            })
            .when(browser.listed.is_some() && browser.preview.is_none(), |s| {
                s.child(from)
                    .child(from_all)
                    .child(label_file)
                    .child(label_all)
                    .children(untag)
            }),
    };
    let branch_controls = (browser.from.is_none()
        && browser.listed.is_some()
        && browser.preview.is_none())
    .then(|| {
        let branch = labelled("Branch spec", &browser.branch);
        let integrate = button("integrate-branch", "Integrate branch", idle)
            .on_click(cx.listener(|this, _, _, cx| this.press_branch(false, cx)));
        let reverse = button(
            "integrate-branch-reverse",
            "Integrate branch backwards",
            idle,
        )
        .on_click(cx.listener(|this, _, _, cx| this.press_branch(true, cx)));
        div()
            .flex()
            .items_end()
            .gap_3()
            .child(branch)
            .child(integrate)
            .child(reverse)
    });
    // Differences get the room of the lines below; closing them brings it back.
    let reading = browser.preview.as_ref().is_some_and(|text| text.changes) && !moving;
    let settle = open && unresolved(browser).is_some();
    let bar = bar.when(settle, |s| s.child(line().flex_wrap().children(resolves)));
    let bar = bar.child(buttons).when(open && !reading, |s| {
        let label = match number {
            0 => "Description (Ctrl+Enter submits)",
            _ => "Description (empty: keep the present one; Ctrl+Enter submits)",
        };
        s.child(
            line()
                .child(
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
                    button("submit", submit, idle && filled).on_click(cx.listener(
                        |this, event: &gpui::ClickEvent, _, cx| {
                            if this.ask.is_none() || event.click_count() < 2 {
                                this.press_submit(cx);
                            }
                        },
                    )),
                ),
        )
        .child(line().children([place, create, read, describe, remove]))
    });
    let bar = match branch_controls {
        Some(row) => bar.child(row),
        None => bar,
    };
    match pending_integration(browser, cx) {
        Some(row) => bar.child(row),
        None => bar,
    }
}

/// The field to search with, above the other buttons.
pub fn search(browser: &Browser, cx: &mut Context<Browser>) -> Div {
    let idle = browser.running.is_none();
    let find = |id, label, names| {
        button(id, label, idle)
            .on_click(cx.listener(move |this, _, _, cx| this.start_search(names, cx)))
    };
    div()
        .flex()
        .items_end()
        .gap_3()
        .px_4()
        .pt_2()
        .bg(rgb(crate::PANEL))
        .border_t_1()
        .border_color(rgb(crate::BORDER))
        .child(labelled(
            "Search the folder in the depot path",
            &browser.search,
        ))
        .child(find("search-text", "Find in text", false))
        .child(find("search-names", "Find in file names", true))
}

fn job(browser: &Browser) -> Option<&query::Row> {
    let row = browser.listing.rows.get(browser.cursor);
    row.filter(|row| row.kind == Kind::Job && browser.running.is_none())
}

/// The buttons for the chosen job, which this changelist may fix if it is not 0.
fn jobs(browser: &Browser, change: u32, cx: &mut Context<Browser>) -> Div {
    let idle = browser.running.is_none();
    let line = || div().flex().items_end().gap_3();
    let find = button("find-jobs", "Find", idle)
        .on_click(cx.listener(|this, _, _, cx| this.find_jobs(cx)));
    let find = line()
        .child(labelled(
            "Find jobs, such as: status=open crash",
            &browser.find,
        ))
        .child(find);
    let row = job(browser);
    let name = row.map(|row| row.path.clone());
    let edit = |id, text: String, what: Option<JobEdit>| {
        button(id, text, what.is_some()).on_click(cx.listener(
            move |this, event: &gpui::ClickEvent, _, cx| {
                // The second click of two would undo the first.
                if let Some(what) = what.clone().filter(|_| event.click_count() < 2) {
                    this.start(Task::Job(what), cx);
                }
            },
        ))
    };
    if change > 0 {
        let fixed = row.is_some_and(|row| !row.rev.is_empty());
        let text = match fixed {
            true => format!("Changelist {change} does not fix it"),
            false => format!("Changelist {change} fixes it"),
        };
        let fix = edit(
            "job-fix",
            text,
            name.map(|name| JobEdit::Fix(name, change, !fixed)),
        );
        let back = button("job-back", "Back to open files", idle)
            .on_click(cx.listener(|this, _, _, cx| this.fill(None, cx)));
        return div()
            .flex()
            .flex_col()
            .gap_2()
            .child(find)
            .child(line().child(fix).child(back));
    }
    let closed = row.is_some_and(|row| row.action == "closed");
    let (text, status) = if closed {
        ("Reopen job", "open")
    } else {
        ("Close job", "closed")
    };
    let status = edit(
        "job-status",
        text.into(),
        name.clone().map(|name| JobEdit::Status(name, status)),
    );
    let all = button("job-form", "Edit all fields…", row.is_some()).on_click(cx.listener(
        |this, _, window, cx| {
            if let Some(name) = job(this).map(|row| row.path.clone()) {
                this.open_form(Form::Job, name, false, window, cx);
            }
        },
    ));
    let delete = delete(browser, Form::Job, name, cx);
    let read = button("job-read", "Edit description", row.is_some())
        .on_click(cx.listener(|this, _, _, cx| this.press_read_job(cx)));
    let save = match &browser.job_read {
        Some((name, _)) => format!("Save job {name}"),
        None => "New job".into(),
    };
    let save =
        button("job-save", save, idle).on_click(cx.listener(|this, _, _, cx| this.press_job(cx)));
    let text = line()
        .child(labelled("Job description", &browser.job))
        .child(save);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(find)
        .child(line().child(status).child(read).child(all).child(delete))
        .child(text)
}

/// The name of the chosen label.
fn label(browser: &Browser) -> Option<String> {
    let row = browser.listing.rows.get(browser.cursor);
    row.filter(|row| row.kind == Kind::Label)
        .map(|row| row.path.clone())
}

/// The buttons for the chosen label, or for the files that are to go into one.
fn labels(browser: &Browser, cx: &mut Context<Browser>) -> Div {
    let idle = browser.running.is_none();
    let line = div().flex().items_end().gap_3();
    if browser.labelling.is_some() {
        let put = match browser.ask {
            Some(Ask::Tag) => "Confirm label",
            _ => "Put into label",
        };
        let put = button("tag", put, idle).on_click(cx.listener(
            |this, event: &gpui::ClickEvent, _, cx| {
                if this.ask.is_none() || event.click_count() < 2 {
                    this.press_tag(cx);
                }
            },
        ));
        let stop = button("tag-stop", "Do not label", idle)
            .on_click(cx.listener(|this, _, _, cx| this.stop_labelling(cx)));
        let name = labelled("New label (empty: the chosen one)", &browser.label);
        return line.child(name).child(put).child(stop);
    }
    let chosen = idle && label(browser).is_some();
    let show = button("label-files", "Show its files", chosen)
        .on_click(cx.listener(|this, _, window, cx| this.show_label(window, cx)));
    let get = match browser.ask {
        Some(Ask::Folder(..)) => "Allow this folder",
        Some(Ask::GetLabel) => "Confirm",
        _ => "Get its files",
    };
    let get = button("label-get", get, chosen).on_click(cx.listener(
        |this, event: &gpui::ClickEvent, _, cx| match this.ask {
            Some(_) if event.click_count() > 1 => {}
            Some(Ask::Folder(..)) => this.press(cx),
            _ => this.press_get_label(cx),
        },
    ));
    let edit =
        button("label-edit", "Edit label…", chosen).on_click(cx.listener(|this, _, window, cx| {
            if let Some(name) = label(this) {
                this.open_form(Form::Label, name, false, window, cx);
            }
        }));
    let delete = delete(browser, Form::Label, label(browser).filter(|_| idle), cx);
    let new = button("label-new", "New label…", idle)
        .on_click(cx.listener(|this, _, window, cx| this.press_new_label(window, cx)));
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(line.child(show).child(get).child(edit).child(delete))
        .child(
            div()
                .flex()
                .items_end()
                .gap_3()
                .child(labelled("Name of a new label", &browser.label))
                .child(new),
        )
}

/// The button that deletes this label or job when it is pressed twice.
fn delete(
    browser: &Browser,
    form: Form,
    name: Option<String>,
    cx: &mut Context<Browser>,
) -> gpui::Stateful<Div> {
    let text = match &browser.ask {
        Some(Ask::Delete(..)) => "Confirm delete".into(),
        _ => format!("Delete {}", form.word()),
    };
    button("form-delete", text, name.is_some()).on_click(cx.listener(
        move |this, event: &gpui::ClickEvent, _, cx| {
            if let Some(name) = name.clone().filter(|_| event.click_count() < 2) {
                this.press_delete(form, name, cx);
            }
        },
    ))
}

/// The buttons for the chosen stream and for the workspace.
fn streams(browser: &Browser, cx: &mut Context<Browser>) -> Div {
    let row = browser.listing.rows.get(browser.cursor);
    let idle = browser.running.is_none();
    let other = row.is_some_and(|row| row.kind == Kind::Stream && row.change.is_empty());
    let switch = match browser.ask {
        Some(Ask::Switch) => "Confirm switch",
        _ => "Switch workspace to this stream",
    };
    let switch = button("switch-stream", switch, idle && other).on_click(cx.listener(
        |this, event: &gpui::ClickEvent, _, cx| {
            if this.ask.is_none() || event.click_count() < 2 {
                this.press_switch(cx);
            }
        },
    ));
    let sync_folder = matches!(
        &browser.ask,
        Some(Ask::Folder(_, task)) if matches!(task, Task::File(Action::Sync, _))
    );
    let newest = match sync_folder {
        true => "Allow this folder",
        false => "Get newest of whole workspace",
    };
    let newest = button("sync-workspace", newest, idle).on_click(cx.listener(
        |this, event: &gpui::ClickEvent, _, cx| match &this.ask {
            Some(Ask::Folder(_, task))
                if event.click_count() < 2 && matches!(task, Task::File(Action::Sync, _)) =>
            {
                this.press(cx)
            }
            Some(Ask::Folder(..)) => {}
            _ => this.act(Action::Sync, "//...".into(), cx),
        },
    ));
    let chosen = row.is_some_and(|row| row.kind == Kind::Stream);
    let new_stream = button("new-stream", "New stream…", idle)
        .on_click(cx.listener(|this, _, window, cx| this.open_new_stream(false, window, cx)));
    let new_child = button("new-child-stream", "New child stream…", idle && chosen)
        .on_click(cx.listener(|this, _, window, cx| this.open_new_stream(true, window, cx)));
    let edit = button("edit-stream", "Edit stream…", idle && chosen)
        .on_click(cx.listener(|this, _, window, cx| this.open_stream_editor(window, cx)));
    let create_line = div()
        .flex()
        .items_end()
        .gap_3()
        .child(labelled("New stream path", &browser.stream_new))
        .child(new_stream)
        .child(new_child)
        .child(edit);
    let parent = labelled(
        "Parent override (empty: own parent)",
        &browser.stream_parent,
    );
    let copy_to = button("copy-to-parent", "Copy to parent", idle && chosen)
        .on_click(cx.listener(|this, _, _, cx| this.press_stream_change(Verb::Copy, false, cx)));
    let copy_from = button("copy-from-parent", "Copy from parent", idle && chosen)
        .on_click(cx.listener(|this, _, _, cx| this.press_stream_change(Verb::Copy, true, cx)));
    let merge_to = button("merge-to-parent", "Merge to parent", idle && chosen)
        .on_click(cx.listener(|this, _, _, cx| this.press_stream_change(Verb::Merge, false, cx)));
    let merge_from = button("merge-from-parent", "Merge from parent", idle && chosen)
        .on_click(cx.listener(|this, _, _, cx| this.press_stream_change(Verb::Merge, true, cx)));
    let transfer_line = div()
        .flex()
        .flex_wrap()
        .items_end()
        .gap_3()
        .child(parent)
        .child(copy_to)
        .child(copy_from)
        .child(merge_to)
        .child(merge_from);
    let bar = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().flex().gap_3().child(switch).child(newest))
        .child(create_line)
        .child(transfer_line);
    let bar = match allow_integration_folder(browser, cx) {
        Some(row) => bar.child(row),
        None => bar,
    };
    match pending_integration(browser, cx) {
        Some(row) => bar.child(row),
        None => bar,
    }
}

pub fn bind_keys(cx: &mut App) {
    let context = format!("{SUBMIT} > {}", path_input::CONTEXT);
    cx.bind_keys([KeyBinding::new("ctrl-enter", AskSubmit, Some(&context))]);
}

#[cfg(test)]
#[test]
fn an_integration_target_is_a_file_or_folder_like_its_source() {
    for (from, text, to) in [
        ("//d/m/...", " //d/r ", "//d/r/..."),
        ("//d/m/...", "//d/r/*", "//d/r/..."),
        ("//d/m/...", "//d/r/...", "//d/r/..."),
        ("//d/m/a", "//d/r/", "//d/r/a"),
        ("//d/m/a", "//d/r/...", "//d/r/a"),
        ("//d/m/a", "//d/r/b", "//d/r/b"),
    ] {
        assert_eq!(into(from, text).unwrap(), to);
    }
    assert!(into("//d/m/...", "//d/m/*").is_err());
    assert!(into("//d/m/a", "//d/m/...").is_err());
    assert!(into("//d/m/a", "-f").is_err());
    // Selectors stay with the source and do not change the target name.
    assert_eq!(into("//d/m/a#2", "//d/r/").unwrap(), "//d/r/a");
    assert_eq!(into("//d/m/...@7,7", "//d/r").unwrap(), "//d/r/...");
    assert_eq!(into("//d/m/a@7,7", "//d/r/b").unwrap(), "//d/r/b");
}
