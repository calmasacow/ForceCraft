//! The text of one revision, read-only, below the file list.

use crate::query::{self, Kind, Listing, Row};
use crate::shell::button;
use crate::{
    rgb, Bottom, Browser, PageDown, PageUp, Top, ACCENT, ADDED, BORDER, ERROR, MUTED, PANEL,
    SELECTION,
};
use forcecraft_client::net::CancelToken;
use forcecraft_client::query::Body;
use gpui::{
    actions, div, prelude::*, px, uniform_list, App, Context, Div, FocusHandle, KeyBinding,
    ListHorizontalSizingBehavior, Role, ScrollStrategy, SharedString, Stateful,
    UniformListScrollHandle, Window,
};
use std::ops::Range;

actions!(preview, [Up, Down, Show, Close]);

const FILES: &str = "FileList";
const PREVIEW: &str = "Preview";
const MAX_BYTES: usize = 1024 * 1024;
const MAX_LINES: usize = 20_000;
/// ponytail: longer lines are cut, since every row has one height. Wrapping
/// them needs a list with rows of different heights.
const MAX_LINE: usize = 1_000;

/// GPUI looks fonts up by their real name; `monospace` finds nothing.
const FONTS: [&str; 8] = [
    "Cascadia Mono",
    "Consolas",
    "Menlo",
    "Adwaita Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "Ubuntu Mono",
];

pub struct Preview {
    /// Path and revision.
    title: SharedString,
    /// Falls back to the window font when none of [`FONTS`] is installed.
    font: Option<&'static str>,
    lines: Vec<SharedString>,
    /// The lines start with a sign that says what happened to them.
    pub changes: bool,
    /// The longest line decides how far the text scrolls sideways.
    widest: usize,
    /// The line that was searched for.
    found: Option<usize>,
    visible: Range<usize>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
}

/// The lines to show, and whether anything was left out.
fn lines(body: &[u8]) -> Result<(Vec<SharedString>, bool), &'static str> {
    if body.contains(&0) {
        return Err("This file is not text, so it cannot be shown here");
    }
    let text = String::from_utf8_lossy(body);
    let mut cut = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if out.len() == MAX_LINES {
            cut = true;
            break;
        }
        let mut shown = String::new();
        for (ix, c) in line.chars().enumerate() {
            if ix == MAX_LINE {
                cut = true;
                shown.push('…');
                break;
            }
            match c {
                '\t' => shown.push_str("    "),
                c if c.is_control() => shown.push('\u{fffd}'),
                c => shown.push(c),
            }
        }
        out.push(shown.into());
    }
    Ok((out, cut))
}

impl Browser {
    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.cursor = ix.min(self.listing.rows.len().saturating_sub(1));
        self.ask = None;
        self.from = None;
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Asks for the text of the current row.
    fn show_text(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.listing.rows.get(self.cursor) else {
            return;
        };
        if self.running.is_some() || matches!(row.kind, Kind::Stream | Kind::Label) {
            return;
        }
        self.preview = None;
        let form = matches!(row.kind, Kind::Job | Kind::Submitted);
        let form = form.then(|| (row.kind == Kind::Job, row.path.clone()));
        let title = match row.kind {
            Kind::Job => format!("Job {}", row.path),
            Kind::Submitted => format!("Changelist {}", row.path),
            Kind::Open => format!("{}{} without your edits", row.path, row.rev),
            _ => format!("{}{}", row.path, row.rev),
        };
        let found = row.filetype.parse::<usize>().ok();
        let found = found.filter(|_| row.kind == Kind::Depot && !row.note.is_empty());
        let spec = match text_of(row) {
            _ if form.is_some() => String::new(),
            Ok(spec) => spec,
            Err(reason) => return self.refuse(reason, cx),
        };
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let (cancel, proxy) = (self.occupy("Reading…", cx), self.proxy.clone());
        let work = cx.background_spawn(async move {
            if let Some((job, name)) = form {
                let show = match job {
                    true => forcecraft_client::workspace::show_job,
                    false => forcecraft_client::workspace::show_change,
                };
                let text = show(&cfg, &name, &cancel, proxy.as_ref())?;
                return Ok(lines(text.as_bytes())?);
            }
            let read = |cancel: &CancelToken| {
                forcecraft_client::query::file(&cfg, &spec, MAX_BYTES, cancel, proxy.as_ref())
            };
            let Body { bytes, truncated } = read(&cancel)?;
            let (lines, cut) = lines(&bytes)?;
            Ok((lines, cut || truncated))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((lines, cut)) = this.settle(result, cx) {
                    this.show_lines(title, lines, cut, false, cx);
                    this.show_found(found, cx);
                }
            });
        })
        .detach();
    }

    /// Asks who last changed each line of the current revision.
    pub fn show_authors(&mut self, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let Some(row) = row.filter(|row| matches!(row.kind, Kind::Past | Kind::Depot)) else {
            return;
        };
        if self.running.is_some() {
            return;
        }
        self.preview = None;
        let title = format!("{}{} with authors", row.path, row.rev);
        let spec = match text_of(row) {
            Ok(spec) => spec,
            Err(reason) => return self.refuse(reason, cx),
        };
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let (cancel, proxy) = (self.occupy("Reading…", cx), self.proxy.clone());
        let work = cx.background_spawn(async move {
            let proxy = proxy.as_ref();
            let body = forcecraft_client::query::authors(&cfg, &spec, MAX_BYTES, &cancel, proxy)?;
            if body.bytes.is_empty() {
                return Err(format!("{spec} has no lines of text"));
            }
            let (lines, cut) = lines(&body.bytes)?;
            Ok((lines, cut || body.truncated))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some((lines, cut)) = this.settle(result, cx) {
                    this.show_lines(title, lines, cut, false, cx);
                }
            });
        })
        .detach();
    }

    /// Puts the revisions of the current file in the place of the list.
    pub fn show_history(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.listing.rows.get(self.cursor) else {
            return;
        };
        let file = matches!(row.kind, Kind::Depot | Kind::Open);
        // What a dialog starts may need the buttons the history hides.
        if self.running.is_some() || self.choosing || !file {
            return;
        }
        let path = row.path.clone();
        if !exact(&path) {
            let reason = "This name cannot be requested safely; use fcc filelog";
            return self.refuse(reason.into(), cx);
        }
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        self.moving = None;
        let (cancel, proxy) = (self.occupy("Reading the history…", cx), self.proxy.clone());
        let work = cx
            .background_spawn(async move { query::history(&cfg, &path, &cancel, proxy.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(new) = this.settle(result, cx) else {
                    return;
                };
                let status = match (new.rows.len(), new.truncated) {
                    (n, true) => format!("Newest {n} revisions; use fcc filelog for all"),
                    (1, _) => "1 revision".into(),
                    (n, _) => format!("{n} revisions"),
                };
                this.cover(new, this.listed.clone(), status, cx);
            });
        })
        .detach();
    }

    /// Puts `new` in the place of the list until it is closed.
    fn cover(
        &mut self,
        new: Listing,
        listed: Option<String>,
        status: String,
        cx: &mut Context<Self>,
    ) {
        let old = std::mem::replace(&mut self.listing, new);
        let listed = std::mem::replace(&mut self.listed, listed);
        self.behind
            .push((listed, old, std::mem::take(&mut self.cursor)));
        self.from = None;
        self.preview = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.say(status, cx);
    }

    /// Puts the files of the current changelist in the place of the list.
    pub fn show_change_files(&mut self, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let Some(row) = row.filter(|row| row.kind == Kind::Submitted) else {
            return;
        };
        if self.running.is_some() {
            return;
        }
        let number = row.path.clone();
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let (cancel, proxy) = (self.occupy("Reading the files…", cx), self.proxy.clone());
        let path = query::change_path(&number);
        let asked = path.clone();
        let work =
            cx.background_spawn(async move { query::list(&cfg, &asked, &cancel, proxy.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(new) = this.settle(result, cx) else {
                    return;
                };
                let status = match (new.rows.len(), new.truncated) {
                    (0, _) => {
                        let reason = "Changelist {} has no files, or none you may see";
                        return this.refuse(reason.replace("{}", &number), cx);
                    }
                    (n, true) => format!("First {n} files of changelist {number}"),
                    (1, _) => format!("1 file in changelist {number}"),
                    (n, _) => format!("{n} files in changelist {number}"),
                };
                this.cover(new, Some(path), status, cx);
            });
        })
        .detach();
    }

    /// Compares the current revision of a history or of a changelist with the
    /// one before it.
    pub fn show_revision_changes(&mut self, cx: &mut Context<Self>) {
        let rows = &self.listing.rows;
        let Some(new) = rows.get(self.cursor) else {
            return;
        };
        let past = new.kind == Kind::Past;
        if !past && (new.kind != Kind::Depot || self.behind.is_empty()) {
            return;
        }
        if self.running.is_some() {
            return;
        }
        self.preview = None;
        let guess = before(new);
        let old = match past {
            true => rows.get(self.cursor + 1),
            false => guess.as_ref(),
        };
        if past && old.is_none() && self.listing.truncated {
            let reason = "The revision before this one is not in the list; use fcc diff2";
            return self.refuse(reason.into(), cx);
        }
        let title = match old {
            Some(old) => against(new, old),
            None if past => format!("{}{}, the first revision", new.path, new.rev),
            None => format!("{}{}, a new file", new.path, new.rev),
        };
        let (old, new) = (old.cloned(), new.clone());
        self.compare(title, old.as_ref(), &new, cx);
    }

    /// The marked revision, if the list is the history it is from.
    pub fn marked(&self) -> Option<&Row> {
        let marked = self.marked.as_ref()?;
        self.listing.rows.contains(marked).then_some(marked)
    }

    /// Marks the current revision for [`Self::compare_marked`].
    pub fn mark(&mut self, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        if let Some(row) = row.filter(|row| row.kind == Kind::Past) {
            let status = format!(
                "{} is marked. Choose a revision to compare it with",
                row.rev
            );
            self.marked = Some(row.clone());
            self.say(status, cx);
        }
    }

    /// Compares the current revision with the marked one, the older one first.
    pub fn compare_marked(&mut self, cx: &mut Context<Self>) {
        let row = self.listing.rows.get(self.cursor);
        let (Some(row), Some(marked)) = (row.cloned(), self.marked().cloned()) else {
            return;
        };
        if self.running.is_some() || row == marked {
            return;
        }
        self.preview = None;
        // The revision numbers start again when a file is moved.
        let number = |row: &Row| row.change.trim_start_matches("change ").parse::<u32>().ok();
        let (old, new) = match number(&row) < number(&marked) {
            true => (row, marked),
            false => (marked, row),
        };
        self.compare(against(&new, &old), Some(&old), &new, cx);
    }

    fn compare(&mut self, title: String, old: Option<&Row>, new: &Row, cx: &mut Context<Self>) {
        let there = |row: &Row| !row.action.ends_with("delete");
        let spec = |row: Option<&Row>| row.filter(|row| there(row)).map(text_of).transpose();
        let (before, after) = match (spec(old), spec(Some(new))) {
            (Ok(before), Ok(after)) => (before, after),
            (Err(reason), _) | (_, Err(reason)) => return self.refuse(reason, cx),
        };
        let cfg = match self.fields.read(cx).config(&self.cfg) {
            Ok(cfg) => cfg,
            Err(reason) => return self.refuse(reason, cx),
        };
        let (cancel, proxy) = (self.occupy("Comparing…", cx), self.proxy.clone());
        let work = cx.background_spawn(async move {
            let (before, after) = (before.as_deref(), after.as_deref());
            forcecraft_client::query::differences(&cfg, before, after, &cancel, proxy.as_ref())
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(text) = this.settle(result, cx) {
                    this.show_changes(title, &text, cx);
                }
            });
        })
        .detach();
    }

    pub fn show_changes(&mut self, title: String, text: &str, cx: &mut Context<Self>) {
        match lines(text.as_bytes()) {
            Ok((lines, cut)) => self.show_lines(title, lines, cut, true, cx),
            Err(reason) => self.refuse(reason.into(), cx),
        }
    }

    /// Goes from a history or the files of a changelist back to the list it was
    /// asked from.
    pub fn close_history(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        if let Some((listed, files, cursor)) = self.behind.pop() {
            self.listed = listed;
            self.listing = files;
            self.from = None;
            self.preview = None;
            self.select(cursor, cx);
            self.say(format!("Back at the {}", self.back()), cx);
        }
    }

    /// What is listed below a history or the files of a changelist.
    pub fn back(&self) -> &'static str {
        let listed = match self.behind.last() {
            Some((listed, ..)) => listed,
            None => &self.listed,
        };
        let changes = listed.as_deref().and_then(query::changes_of);
        changes.map_or("files", |_| "changelists")
    }

    fn show_lines(
        &mut self,
        title: String,
        lines: Vec<SharedString>,
        cut: bool,
        changes: bool,
        cx: &mut Context<Self>,
    ) {
        let signs = |sign| lines.iter().filter(|line| line.starts_with(sign)).count();
        let status = match (lines.len(), cut) {
            (0, _) if changes => format!("{title}: no differences in the text"),
            (_, true) if changes => format!("Part of {title}; use fcc for all of it"),
            _ if changes => format!(
                "{title}: lines added {}, removed {}",
                signs('+'),
                signs('-')
            ),
            (0, _) => format!("{title} is empty"),
            (n, true) => format!("Part of {title}, {n} lines; use fcc print for all of it"),
            (1, _) => format!("{title}, 1 line"),
            (n, _) => format!("{title}, {n} lines"),
        };
        let widest = (0..lines.len()).max_by_key(|ix| lines[*ix].chars().count());
        let installed = cx.text_system().all_font_names();
        let known = |font: &&str| installed.iter().any(|name| name == font);
        self.preview = Some(Preview {
            font: FONTS.into_iter().find(known),
            title: title.into(),
            widest: widest.unwrap_or(0),
            lines,
            changes,
            found: None,
            visible: 0..0,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
        });
        // Keep the row in sight in the list that just became shorter.
        self.scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        self.say(status, cx);
    }

    /// Scrolls to the line with this number, counted from 1.
    fn show_found(&mut self, line: Option<usize>, cx: &mut Context<Self>) {
        let (Some(line), Some(preview)) = (line, &mut self.preview) else {
            return;
        };
        let ix = line.saturating_sub(1);
        if ix >= preview.lines.len() {
            let title = &preview.title;
            let status = format!("Line {line} of {title} is not in the part shown here");
            return self.say(status, cx);
        }
        preview.found = Some(ix);
        preview
            .scroll
            .scroll_to_item_strict(ix, ScrollStrategy::Center);
        let status = format!("{}, line {line}", preview.title);
        self.say(status, cx);
    }

    fn close_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        window.focus(&self.files.clone(), cx);
        cx.notify();
    }

    fn scroll_text(&mut self, to: impl Fn(&Range<usize>) -> (usize, ScrollStrategy)) {
        if let Some(preview) = &self.preview {
            let (ix, strategy) = to(&preview.visible);
            let last = preview.lines.len().saturating_sub(1);
            preview.scroll.scroll_to_item_strict(ix.min(last), strategy);
        }
    }
}

fn against(new: &Row, old: &Row) -> String {
    let name = if new.path == old.path { "" } else { &old.path };
    format!("{}{} against {name}{}", new.path, new.rev, old.rev)
}

/// The revision before that of `row`, unless the file was new with it.
fn before(row: &Row) -> Option<Row> {
    if matches!(
        row.action.as_str(),
        "add" | "branch" | "move/add" | "import"
    ) {
        return None;
    }
    let rev: u32 = row.rev.strip_prefix('#')?.parse().ok()?;
    let rev = rev.checked_sub(1).filter(|rev| *rev > 0)?;
    Some(Row {
        rev: format!("#{rev}"),
        action: "edit".into(),
        ..row.clone()
    })
}

/// The request for exactly the revision the list showed.
pub fn text_of(row: &Row) -> Result<String, String> {
    let Row { path, rev, .. } = row;
    let new = matches!(
        row.action.as_str(),
        "add" | "branch" | "move/add" | "import"
    );
    match row.kind {
        Kind::Change | Kind::Stream | Kind::Label | Kind::Job | Kind::Submitted => {
            return Err("Choose a file to see its text".into())
        }
        Kind::Open if new => {
            return Err(format!(
                "{path} is not submitted yet, so the server has no text"
            ));
        }
        _ => {}
    }
    if row.kind != Kind::Open && row.action.ends_with("delete") {
        return Err(format!("{path}{rev} is deleted, so it has no text"));
    }
    let number = rev.strip_prefix('#').unwrap_or_default();
    if number.parse::<u32>().is_err() || !exact(path) {
        return Err("This name cannot be requested safely; use fcc print".into());
    }
    query::depot_path(path).map(|path| format!("{path}{rev}"))
}

/// Whether a request for `path` means this one file.
fn exact(path: &str) -> bool {
    let odd = |c: char| matches!(c, '#' | '@' | '*' | char::REPLACEMENT_CHARACTER);
    query::depot_path(path).is_ok() && !path.contains(odd) && !path.contains("...")
}

/// Makes the file list a place to move and choose with the keyboard.
pub fn files(list: Div, browser: &Browser, cx: &mut Context<Browser>) -> Stateful<Div> {
    list.id("file-list")
        .key_context(FILES)
        .track_focus(&browser.files)
        .role(Role::Grid)
        .aria_label("Files")
        .on_action(
            cx.listener(|this, _: &Up, _, cx| this.select(this.cursor.saturating_sub(1), cx)),
        )
        .on_action(cx.listener(|this, _: &Down, _, cx| this.select(this.cursor + 1, cx)))
        .on_action(cx.listener(|this, _: &Show, _, cx| this.show_text(cx)))
        .border_2()
        .border_color(rgb(crate::BACKGROUND))
        .focus_visible(|s| s.border_color(rgb(ACCENT)))
}

pub fn choose(ix: usize, browser: &mut Browser, window: &mut Window, cx: &mut Context<Browser>) {
    window.focus(&browser.files.clone(), cx);
    browser.select(ix, cx);
    browser.show_text(cx);
}

pub fn render(preview: &Preview, cx: &mut Context<Browser>) -> Stateful<Div> {
    let step = |by: fn(&Range<usize>) -> (usize, ScrollStrategy)| {
        move |this: &mut Browser, cx: &mut Context<Browser>| {
            this.scroll_text(by);
            cx.notify();
        }
    };
    let up = step(|seen| (seen.start.saturating_sub(1), ScrollStrategy::Top));
    let down = step(|seen| (seen.start + 1, ScrollStrategy::Top));
    let top = step(|_| (0, ScrollStrategy::Top));
    let bottom = step(|_| (usize::MAX, ScrollStrategy::Bottom));
    let page_up = step(|seen| (seen.start, ScrollStrategy::Bottom));
    let page_down = step(|seen| (seen.end.saturating_sub(1), ScrollStrategy::Top));
    div()
        .id("preview")
        .key_context(PREVIEW)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .border_t_1()
        .border_color(rgb(BORDER))
        .on_action(
            cx.listener(|this, _: &Close, window, cx| match this.running {
                Some(_) => this.cancel(cx),
                None => this.close_preview(window, cx),
            }),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_4()
                .px_4()
                .py_1()
                .bg(rgb(PANEL))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(preview.title.clone()),
                )
                .child(
                    button("close-preview", "Close text", true).on_click(
                        cx.listener(|this, _, window, cx| this.close_preview(window, cx)),
                    ),
                ),
        )
        .child(
            div()
                .id("preview-text")
                .debug_selector(|| "preview-text".into())
                .track_focus(&preview.focus)
                .role(Role::Document)
                .aria_label(preview.title.clone())
                .on_action(cx.listener(move |this, _: &Up, _, cx| up(this, cx)))
                .on_action(cx.listener(move |this, _: &Down, _, cx| down(this, cx)))
                .on_action(cx.listener(move |this, _: &Top, _, cx| top(this, cx)))
                .on_action(cx.listener(move |this, _: &Bottom, _, cx| bottom(this, cx)))
                .on_action(cx.listener(move |this, _: &PageUp, _, cx| page_up(this, cx)))
                .on_action(cx.listener(move |this, _: &PageDown, _, cx| page_down(this, cx)))
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .border_2()
                .border_color(rgb(crate::BACKGROUND))
                .focus_visible(|s| s.border_color(rgb(ACCENT)))
                .child(
                    uniform_list("lines", preview.lines.len(), cx.processor(text_rows))
                        .with_width_from_item(Some(preview.widest))
                        .with_horizontal_sizing_behavior(
                            ListHorizontalSizingBehavior::Unconstrained,
                        )
                        .track_scroll(&preview.scroll)
                        .flex_1()
                        .min_h_0(),
                ),
        )
}

/// Builds only the lines the list asks for.
fn text_rows(
    browser: &mut Browser,
    range: Range<usize>,
    _: &mut Window,
    _: &mut Context<Browser>,
) -> Vec<Stateful<Div>> {
    let Some(preview) = &mut browser.preview else {
        return Vec::new();
    };
    // Measuring asks for one row; keep the range that was really shown.
    if range.len() > 1 {
        preview.visible = range.clone();
    }
    range
        .filter_map(|ix| Some((ix, preview.lines.get(ix)?.clone())))
        .map(|(ix, line)| {
            div()
                .id(ix)
                .debug_selector(|| format!("line-{ix}"))
                .role(Role::Paragraph)
                .aria_label(line.clone())
                .flex()
                .h(px(20.))
                .px_4()
                .gap_4()
                .text_sm()
                .when_some(preview.font, |s, font| s.font_family(font))
                .whitespace_nowrap()
                .when(preview.found == Some(ix), |s| s.bg(rgb(SELECTION)))
                .when(preview.changes, |s| match line.as_bytes().first() {
                    Some(b'+') => s.text_color(rgb(ADDED)),
                    Some(b'-') => s.text_color(rgb(ERROR)),
                    Some(b'@') => s.text_color(rgb(ACCENT)),
                    _ => s,
                })
                // The heads of the changed parts have the numbers there.
                .when(!preview.changes, |s| {
                    s.child(
                        div()
                            .flex_none()
                            .w(px(48.))
                            .text_color(rgb(MUTED))
                            .child((ix + 1).to_string()),
                    )
                })
                .child(div().flex_none().child(line))
        })
        .collect()
}

/// Call after the window-wide bindings: at equal depth the last one wins.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", Up, Some(FILES)),
        KeyBinding::new("down", Down, Some(FILES)),
        KeyBinding::new("enter", Show, Some(FILES)),
        KeyBinding::new("up", Up, Some(PREVIEW)),
        KeyBinding::new("down", Down, Some(PREVIEW)),
        KeyBinding::new("escape", Close, Some(PREVIEW)),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_into_safe_bounded_lines() {
        let (shown, cut) = lines(b"a\tb\r\n\x1b[31mred\nlast").unwrap();
        assert_eq!(shown, ["a    b", "\u{fffd}[31mred", "last"]);
        assert!(!cut);
        assert_eq!(lines(b"").unwrap(), (vec![], false));
        assert!(lines(b"PNG\0\0").is_err());

        let (shown, cut) = lines("é".repeat(MAX_LINE + 1).as_bytes()).unwrap();
        assert!(cut && shown[0].chars().count() == MAX_LINE + 1);
        let (shown, cut) = lines("x\n".repeat(MAX_LINES + 1).as_bytes()).unwrap();
        assert!(cut && shown.len() == MAX_LINES);
    }

    #[test]
    fn only_an_exact_live_revision_is_requested() {
        let row = |path: &str, rev: &str, action: &str| Row {
            path: path.into(),
            rev: rev.into(),
            action: action.into(),
            ..Row::default()
        };
        assert_eq!(
            text_of(&row("//depot/a b.txt", "#3", "edit")).unwrap(),
            "//depot/a b.txt#3"
        );
        let open = |action: &str| Row {
            kind: Kind::Open,
            ..row("//depot/a", "#3", action)
        };
        assert!(text_of(&open("edit")).is_ok() && text_of(&open("delete")).is_ok());
        assert!(text_of(&open("add")).is_err() && text_of(&open("move/add")).is_err());
        for (path, rev, action) in [
            ("//depot/a", "#3", "delete"),
            ("//depot/a", "#3", "move/delete"),
            ("//depot/a", "", "edit"),
            ("//depot/a", "#head", "edit"),
            ("//depot/*", "#1", "edit"),
            ("//depot/...", "#1", "edit"),
            ("//depot/a#2", "#1", "edit"),
            ("//depot/a\u{fffd}", "#1", "edit"),
            ("-o", "#1", "edit"),
        ] {
            assert!(
                text_of(&row(path, rev, action)).is_err(),
                "{path}{rev} {action}"
            );
        }
    }
}
