//! The keys for the whole window, the same as egui's where both can do a thing.
//! Each only does what a button does. None loses work: what asks before it does
//! so has no key for the answer.

use crate::act::Task;
use crate::query::{self, Kind};
use crate::shell::Connection;
use crate::Browser;
use forcecraft_client::workspace::Action;
use gpui::{actions, prelude::*, App, Context, Div, KeyBinding, Stateful};

actions!(
    forcecraft_keys,
    [
        Help, Refresh, GoTo, Submitted, Labels, Jobs, Streams, CheckOut, Newest, Changes, History,
        Submit, Rename
    ]
);

/// What F1 shows. A test holds it against the keys there are.
const LIST: &[(&str, &str)] = &[
    ("F1", "Show this list"),
    ("Escape", "Close it; stop what is running; go back"),
    ("Tab", "Next field, list or button"),
    ("Shift+Tab", "The one before"),
    ("", ""),
    ("Ctrl+1", "Open files, by changelist"),
    ("Ctrl+2", "Submitted changelists"),
    ("Ctrl+4", "Labels"),
    ("Ctrl+6", "Jobs"),
    ("Ctrl+7", "Streams"),
    ("Ctrl+G", "Go to the depot path"),
    ("Ctrl+R", "Load the files of the depot path"),
    ("Ctrl+F", "Search"),
    ("F5", "Load the present list again"),
    ("", ""),
    ("Ctrl+E", "Check out the chosen file"),
    ("Ctrl+Shift+G", "Get its newest revision"),
    ("Ctrl+D", "Show what changed in it"),
    ("Ctrl+T", "Its history"),
    ("F2", "Rename or move it"),
    ("Ctrl+S", "Submit the chosen changelist, after a question"),
    ("", ""),
    ("Enter", "Show the chosen file, or open the chosen entry"),
    ("Home", "Go to the first entry"),
    ("End", "Go to the last"),
    ("PageUp", "Go up by a page"),
    ("PageDown", "Go down by a page"),
];

/// Call before the keys of single fields and lists: at equal depth the last wins.
pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("f1", Help, None),
        KeyBinding::new("f5", Refresh, None),
        KeyBinding::new("ctrl-g", GoTo, None),
        KeyBinding::new("ctrl-1", crate::LoadOpen, None),
        KeyBinding::new("ctrl-2", Submitted, None),
        KeyBinding::new("ctrl-4", Labels, None),
        KeyBinding::new("ctrl-6", Jobs, None),
        KeyBinding::new("ctrl-7", Streams, None),
        KeyBinding::new("ctrl-e", CheckOut, None),
        KeyBinding::new("ctrl-shift-g", Newest, None),
        KeyBinding::new("ctrl-d", Changes, None),
        KeyBinding::new("ctrl-t", History, None),
        KeyBinding::new("ctrl-s", Submit, None),
        KeyBinding::new("f2", Rename, None),
    ]);
}

pub fn listen(root: Stateful<Div>, cx: &mut Context<Browser>) -> Stateful<Div> {
    root.on_action(cx.listener(|this, _: &Help, _, cx| this.show_keys(cx)))
        .on_action(cx.listener(|this, _: &Refresh, _, cx| this.refresh(cx)))
        .on_action(cx.listener(|this, _: &GoTo, window, cx| {
            let path = this.path.read(cx).focus().clone();
            window.focus(&path, cx);
        }))
        .on_action(cx.listener(|this, _: &Submitted, _, cx| {
            if this.running.is_none() {
                this.list_changes(cx)
            }
        }))
        .on_action(cx.listener(|this, _: &Labels, _, cx| this.fill(Some(query::LABELS.into()), cx)))
        .on_action(cx.listener(|this, _: &Jobs, _, cx| {
            if this.running.is_none() {
                this.list_jobs(0, cx)
            }
        }))
        .on_action(
            cx.listener(|this, _: &Streams, _, cx| this.fill(Some(query::STREAMS.into()), cx)),
        )
        .on_action(cx.listener(|this, _: &CheckOut, _, cx| this.on_file(Action::Edit, cx)))
        .on_action(cx.listener(|this, _: &Newest, _, cx| this.on_file(Action::Sync, cx)))
        .on_action(cx.listener(|this, _: &Changes, _, cx| this.changes_of_row(cx)))
        .on_action(cx.listener(|this, _: &History, window, cx| {
            if !this.ready(cx) {
                return;
            }
            let kind = this.listing.rows.get(this.cursor).map(|row| row.kind);
            if !matches!(kind, Some(Kind::Depot | Kind::Open)) {
                return this.refuse("Choose a file first".into(), cx);
            }
            window.focus(&this.files.clone(), cx);
            this.show_history(cx);
        }))
        .on_action(cx.listener(|this, _: &Submit, _, cx| {
            // Never the second answer: a held key would give both.
            if !this.ready(cx) || this.ask.is_some() {
                return;
            }
            if this.listed.is_some() || this.listing.rows.is_empty() {
                return this.refuse("List the open files first: Ctrl+1".into(), cx);
            }
            this.press_submit(cx);
        }))
        .on_action(cx.listener(|this, _: &Rename, _, cx| {
            if this.ready(cx) && !this.choosing {
                this.press_rename(cx);
            }
        }))
}

impl Browser {
    /// Whether the rows are on show and the worker is free.
    fn ready(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.no_form() {
            self.refuse("Save or close the form first".into(), cx);
        }
        self.no_form() && self.running.is_none()
    }

    /// Checks out or gets the chosen file of a depot list. Never one of a history
    /// or a changelist: the newest revision is meant, not the one on show.
    fn on_file(&mut self, action: Action, cx: &mut Context<Self>) {
        if !self.ready(cx) {
            return;
        }
        let row = self.listing.rows.get(self.cursor);
        match row.filter(|row| row.kind == Kind::Depot && self.behind.is_empty()) {
            Some(row) => self.start(Task::File(action, row.path.clone()), cx),
            None => self.refuse("Choose a file in a list of depot files first".into(), cx),
        }
    }

    fn changes_of_row(&mut self, cx: &mut Context<Self>) {
        if !self.ready(cx) {
            return;
        }
        // Differences may take the place of a plan; it cannot be agreed to then.
        self.ask = None;
        let kind = self.listing.rows.get(self.cursor).map(|row| row.kind);
        match kind {
            Some(Kind::Open) => self.press_changes(cx),
            _ if !self.behind.is_empty() => self.show_revision_changes(cx),
            _ => self.refuse(
                "Choose an open file, or a file of a history or changelist first".into(),
                cx,
            ),
        }
    }

    /// Loads the present list again, whatever the path field says by now.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        if self.source == Connection::default() {
            return self.load(cx);
        }
        let (label, list) = (
            self.in_label.clone(),
            match self.behind.first() {
                Some((list, ..)) => list.clone(),
                None => self.listed.clone(),
            },
        );
        self.fill(list, cx);
        if self.running.is_some() {
            self.in_label = label;
        }
    }

    pub fn show_keys(&mut self, cx: &mut Context<Self>) {
        if !self.no_form() {
            return self.refuse("Save or close the form first".into(), cx);
        }
        // A plan that is not on show any more must not be agreed to.
        self.ask = None;
        let line = |(key, what): &(&str, &str)| format!("{key:<14}{what}\n");
        let text: String = LIST.iter().map(line).collect();
        self.show_changes("Keys".into(), &text, cx);
        self.say("Keys. Escape closes the list", cx);
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use gpui::{Keystroke, OperatingSystem, TestAppContext};

    #[gpui::test]
    fn every_key_of_the_window_is_listed_and_every_listed_key_is_there(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::bind_keys(cx);
            let keys = cx.key_bindings();
            let keys = keys.borrow();
            let bound = |wide: bool| -> Vec<String> {
                keys.bindings()
                    .filter(|binding| !wide || binding.predicate().is_none())
                    .map(|binding| {
                        binding.keystrokes()[0]
                            .inner()
                            .unparse(OperatingSystem::Linux)
                    })
                    .collect()
            };
            let listed: Vec<String> = LIST
                .iter()
                .filter(|(key, _)| !key.is_empty())
                .map(|(key, _)| key.to_lowercase().replace('+', "-"))
                // Leaked for a test: the error borrows the text for good.
                .map(|key| Keystroke::parse(key.leak()).unwrap())
                .map(|key| key.unparse(OperatingSystem::Linux))
                .collect();
            for key in &listed {
                assert!(bound(false).contains(key), "{key} does nothing");
            }
            for key in bound(true).iter().filter(|key| *key != "ctrl-o") {
                assert!(listed.contains(key), "{key} is not listed");
            }
        });
    }
}
