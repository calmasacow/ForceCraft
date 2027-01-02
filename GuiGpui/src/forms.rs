//! The form of a label or job as text: every field the server knows, also the
//! ones an administrator has added to jobs.

use crate::act::{Ask, Target, Task};
use crate::path_input::{self, PathEvent, PathInput};
use crate::shell::{button, Connection};
use crate::{rgb, Browser, BORDER, MUTED, PANEL};
use forcecraft_client::workspace::{self, Form, Sheet};
use gpui::{div, prelude::*, Context, Div, Entity, Role, Stateful, Window};

pub struct Editor {
    /// The connection the form came from; saving writes to no other.
    cfg: Target,
    read: Sheet,
    text: Entity<PathInput>,
    /// The next close drops the changes.
    closing: bool,
}

impl Editor {
    #[cfg(test)]
    pub fn text(&self) -> &Entity<PathInput> {
        &self.text
    }

    fn changed(&self, cx: &gpui::App) -> bool {
        self.text.read(cx).text() != self.read.text
    }
}

impl Browser {
    /// No other form takes the place of the list.
    pub fn no_form(&self) -> bool {
        self.editor.is_none() && self.stream_editor.is_none() && self.form.is_none()
    }

    /// Opens the form of a label or job. `new` is for a label that must not exist.
    pub fn open_form(
        &mut self,
        form: Form,
        name: String,
        new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.running.is_some() || !self.no_form() {
            return;
        }
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let (cancel, proxy) = (self.occupy("Reading the form…", cx), self.proxy.clone());
        let word = form.word();
        let work = cx.background_spawn(async move {
            let read = workspace::read_form(&cfg, form, &name, &cancel, proxy.as_ref())?;
            match (new, read.exists) {
                (true, true) => Err(format!("There is a {word} {name}; choose it in the list")),
                (false, false) => Err(format!("The {word} {name} is gone; load the list again")),
                _ if read.text.len() > path_input::MAX_TEXT || odd(&read.text) => Err(format!(
                    "This form is too long or unusual for this window; use fcc {word}"
                )),
                _ => Ok((cfg, read)),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some((cfg, read)) = this.settle(result, cx) else {
                    return;
                };
                let text = cx.new(|cx| {
                    let label = format!("Form of {word} {}", read.name);
                    PathInput::new("form-text", label, read.text.clone(), cx).tall()
                });
                cx.subscribe(&text, Self::form_event).detach();
                window.focus(&text.read(cx).focus().clone(), cx);
                this.form = Some(Editor {
                    cfg: Target(cfg),
                    read,
                    text,
                    closing: false,
                });
                this.say("Edit the form, then save it", cx);
            });
        })
        .detach();
    }

    fn form_event(&mut self, _: Entity<PathInput>, event: &PathEvent, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        if let Some(editor) = &mut self.form {
            editor.closing = false;
        }
        match event {
            PathEvent::PasteRefused => {
                self.refuse("Nothing pasted: too long or unusual".into(), cx)
            }
            PathEvent::Edited => self.say("Not saved yet", cx),
        }
    }

    fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.form else { return };
        if self.running.is_some() {
            return;
        }
        if Connection::of(&editor.cfg.0) != self.fields.read(cx) {
            let reason = "This form came from another connection. Nothing saved; go back to it \
                          or close the form";
            return self.refuse(reason.into(), cx);
        }
        let text = editor.text.read(cx).text().to_string();
        let task = Task::FormSave(editor.cfg.clone(), editor.read.clone(), text);
        window.focus(&self.focus, cx);
        self.start(task, cx);
    }

    /// Asks first if changes would be lost. True: it is closed or may be.
    pub fn form_may_close(&mut self, question: &'static str, cx: &mut Context<Self>) -> bool {
        let Some(editor) = &self.form else {
            return true;
        };
        if editor.closing || !editor.changed(cx) {
            return true;
        }
        self.form.as_mut().unwrap().closing = true;
        self.say(question, cx);
        false
    }

    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = "Changes are not saved. Press Discard changes to drop them";
        if self.running.is_none() && self.form_may_close(question, cx) {
            self.form = None;
            window.focus(&self.files.clone(), cx);
            self.say("Closed", cx);
        }
    }

    /// Asks before it deletes the chosen label or job.
    pub fn press_delete(&mut self, form: Form, name: String, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let ask = Ask::Delete(form, name.clone());
        if self.ask.as_ref() == Some(&ask) {
            return self.start(Task::FormDelete(form, name), cx);
        }
        let more = match form {
            Form::Label => "? The files in it stay",
            Form::Job => "?",
        };
        self.ask = Some(ask);
        self.say(format!("Delete {} {name}{more}", form.word()), cx);
    }
}

fn odd(text: &str) -> bool {
    text.contains(|ch: char| ch.is_control() && !matches!(ch, '\n' | '\t'))
}

pub fn render(editor: &Editor, busy: bool, cx: &mut Context<Browser>) -> Stateful<Div> {
    let (word, name) = (editor.read.form.word(), &editor.read.name);
    let conn = Connection::of(&editor.cfg.0);
    let verb = if editor.read.exists { "Edit" } else { "New" };
    let title = format!("{verb} {word} {name} of {} on {}", conn.user, conn.server);
    let hint = match editor.read.form {
        Form::Label => {
            "Lines below a field start with a space. Options: locked keeps its files as they are"
        }
        Form::Job => "Lines below a field start with a space",
    };
    let close = if editor.closing {
        "Discard changes"
    } else {
        "Close"
    };
    let form = div()
        .id("form-body")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap_2()
        .px_4()
        .py_3()
        .overflow_y_scroll()
        .child(div().flex_none().child(title.clone()))
        .child(
            div()
                .flex_none()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(if busy {
                    "Waiting for the server…"
                } else {
                    hint
                }),
        )
        // What is typed while it is sent would be lost.
        .when(!busy, |s| {
            s.child(div().flex_none().child(editor.text.clone()))
        });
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
            button("form-save", format!("Save {word}"), !busy)
                .on_click(cx.listener(|this, _, window, cx| this.save_form(window, cx))),
        )
        .child(button("form-close", close, !busy).on_click(cx.listener(
            |this, event: &gpui::ClickEvent, window, cx| {
                // The second click of two would drop the changes.
                if event.click_count() < 2 {
                    this.close_form(window, cx)
                }
            },
        )));
    div()
        .id("form")
        .role(Role::Form)
        .aria_label(title)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(form)
        .child(actions)
}
