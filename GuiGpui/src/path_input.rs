//! Text editor for the depot path, the connection fields and, with several
//! lines, the description of a changelist.

use crate::{rgb, ACCENT, BACKGROUND, BORDER, MUTED, SELECTION, TEXT};
use gpui::{
    actions, canvas, div, fill, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context,
    CursorStyle, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, KeyBinding,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Role, ShapedLine, SharedString,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use std::ops::Range;

actions!(
    path_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        Home,
        End,
        Up,
        Down,
        SelectUp,
        SelectDown,
        NewLine,
        SelectHome,
        SelectEnd,
        SelectAll,
        Cut,
        Copy,
        Paste
    ]
);

pub const CONTEXT: &str = "PathInput";
/// Also in the context of a field that takes several lines.
const LINES: &str = "Lines";
/// Keeps a stray paste from being laid out on every frame.
pub const MAX_BYTES: usize = 4096;
const CARET: Pixels = px(2.);
const LINE: Pixels = px(24.);
/// Of a field with several lines.
pub const MAX_TEXT: usize = 16 * 1024;

pub fn paste_refused() -> String {
    format!("Nothing pasted: a field holds one line of at most {MAX_BYTES} bytes")
}

#[derive(Clone)]
pub enum PathEvent {
    Edited,
    PasteRefused,
}

pub struct PathInput {
    id: SharedString,
    label: SharedString,
    text: String,
    /// Byte offsets. The selection runs from `anchor` to the caret at `head`.
    anchor: usize,
    head: usize,
    /// Text an input method is still composing.
    marked: Option<Range<usize>>,
    /// Takes several lines.
    long: bool,
    /// How many of them it shows at most; the caret scrolls to the others.
    most: usize,
    /// The lines as last painted, each with the offset of its first byte, and
    /// the window position of the first glyph. Empty once the text has changed.
    // ponytail: long lines scroll instead of wrapping.
    lines: Vec<(usize, ShapedLine)>,
    origin: Point<Pixels>,
    scroll: Point<Pixels>,
    focus: FocusHandle,
}

impl EventEmitter<PathEvent> for PathInput {}

impl PathInput {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        text: String,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            anchor: text.len(),
            head: text.len(),
            text,
            marked: None,
            long: false,
            most: 6,
            lines: Vec::new(),
            origin: Point::default(),
            scroll: Point::default(),
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Lets the field take several lines.
    pub fn long(mut self) -> Self {
        self.long = true;
        self
    }

    /// Lets it take several lines and show a whole form, from the top.
    pub fn tall(mut self) -> Self {
        (self.long, self.most) = (true, 24);
        (self.anchor, self.head) = (0, 0);
        self
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces everything, as if the user had typed it.
    pub fn set_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        self.marked = None;
        (self.anchor, self.head) = (0, self.text.len());
        self.edit(None, text, window, cx);
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    // ponytail: steps by code point, so a combining mark is its own step. Use
    // grapheme boundaries once the crate may depend on unicode-segmentation.
    fn previous(&self) -> usize {
        let before = self.text[..self.head].chars().next_back();
        self.head - before.map_or(0, char::len_utf8)
    }

    fn next(&self) -> usize {
        let after = self.text[self.head..].chars().next();
        self.head + after.map_or(0, char::len_utf8)
    }

    fn move_to(&mut self, head: usize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        self.head = head;
        if !extend {
            self.anchor = head;
        }
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    /// The only place that changes the text. Returns the inserted range, or
    /// `None` when `new` does not fit.
    fn edit(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let old = range_utf16
            .map(|range| self.byte_range(range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let max = if self.long { MAX_TEXT } else { MAX_BYTES };
        let too_long = self.text.len() - old.len() + new.len() > max;
        let odd = |ch: char| ch.is_control() && !(self.long && matches!(ch, '\n' | '\t'));
        if new.contains(odd) || (too_long && !new.is_empty()) {
            return None;
        }
        let changed = self.text[old.clone()] != *new;
        self.text.replace_range(old.clone(), new);
        self.lines.clear();
        self.marked = None;
        let inserted = old.start..old.start + new.len();
        (self.anchor, self.head) = (inserted.end, inserted.end);
        window.notify_text_input_changed(&self.focus);
        if changed {
            cx.emit(PathEvent::Edited);
        }
        cx.notify();
        Some(inserted)
    }

    /// Deletes the selection, or the text between the caret and `to`.
    fn erase(&mut self, to: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection().is_empty() {
            self.anchor = to;
        }
        self.edit(None, "", window, cx);
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if !self.selection().is_empty() {
            let text = self.text[self.selection()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        let row = ((position.y - self.origin.y) / LINE).max(0.) as usize;
        let last = self.lines.len().saturating_sub(1);
        self.lines
            .get(row.min(last))
            .map_or(self.text.len(), |(start, line)| {
                start + line.closest_index_for_x(position.x - self.origin.x)
            })
    }

    /// Where the caret is painted before the byte `ix`: its top left corner.
    fn spot(&self, ix: usize) -> Option<Point<Pixels>> {
        let row = self.lines.iter().rposition(|(start, _)| *start <= ix)?;
        let (start, line) = &self.lines[row];
        Some(self.origin + point(line.x_for_index(ix - start), LINE * row as f32))
    }

    /// The place of the caret `rows` lines further down, or at the end there.
    fn beside(&self, rows: f32) -> usize {
        let Some(at) = self.spot(self.head) else {
            return self.head;
        };
        let to = at.y + LINE * (rows + 0.5);
        if to < self.origin.y {
            0
        } else if to > self.origin.y + LINE * self.lines.len() as f32 {
            self.text.len()
        } else {
            self.index_at(point(at.x, to))
        }
    }

    fn line_start(&self) -> usize {
        self.text[..self.head].rfind('\n').map_or(0, |ix| ix + 1)
    }

    fn line_end(&self) -> usize {
        let end = self.text[self.head..].find('\n');
        end.map_or(self.text.len(), |ix| self.head + ix)
    }

    fn to_utf16(&self, range: Range<usize>) -> Range<usize> {
        let units = |ix: usize| self.text[..ix].encode_utf16().count();
        units(range.start)..units(range.end)
    }

    fn byte_range(&self, range: Range<usize>) -> Range<usize> {
        let byte = |target: usize| {
            let mut units = 0;
            let mut chars = self.text.char_indices();
            chars
                .find(|(_, ch)| {
                    let found = units >= target;
                    units += ch.len_utf16();
                    found
                })
                .map_or(self.text.len(), |(ix, _)| ix)
        };
        let start = byte(range.start);
        start..byte(range.end).max(start)
    }

    /// Shapes the text and scrolls just enough to keep the caret in view.
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &Window) {
        let style = window.text_style();
        let marked = self.marked.clone().unwrap_or(0..0);
        let run = |len, underlined: bool| TextRun {
            len,
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: underlined.then(|| UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            strikethrough: None,
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let mut start = 0;
        let mut lines = Vec::new();
        for text in self.text.split('\n') {
            let inside = |ix: usize| ix.clamp(start, start + text.len()) - start;
            let (from, to) = (inside(marked.start), inside(marked.end));
            let mut runs = vec![
                run(from, false),
                run(to - from, true),
                run(text.len() - to, false),
            ];
            runs.retain(|run| run.len > 0);
            // A tab has no width of its own; the offsets stay the same.
            let shown = text.replace('\t', " ").into();
            let system = window.text_system();
            lines.push((start, system.shape_line(shown, font_size, &runs, None)));
            start += text.len() + 1;
        }
        self.lines = lines;
        self.origin = Point::default();
        let caret = self.spot(self.head).unwrap_or_default();
        let width = self.lines.iter().map(|(_, line)| line.width);
        let width = width.fold(px(0.), Pixels::max);
        let fit = |scroll: Pixels, all: Pixels, caret: Pixels, room: Pixels| {
            scroll
                .min(all - room)
                .max(caret - room)
                .min(caret)
                .max(px(0.))
        };
        let height = LINE * self.lines.len() as f32;
        self.scroll = point(
            fit(self.scroll.x, width, caret.x, bounds.size.width - CARET),
            fit(self.scroll.y, height, caret.y + LINE, bounds.size.height).min(caret.y),
        );
        self.origin = bounds.origin - self.scroll;
    }

    fn paint(&self, window: &mut Window, cx: &mut App) {
        let bar = |at, width| fill(Bounds::new(at, size(width, LINE)), rgb(SELECTION));
        let selection = self.selection();
        for (row, (start, line)) in self.lines.iter().enumerate() {
            let at = self.origin + point(px(0.), LINE * row as f32);
            let end = start + line.text.len();
            if !selection.is_empty() && selection.start <= end && selection.end >= *start {
                let x = |ix: usize| line.x_for_index(ix.clamp(*start, end) - start);
                let (left, right) = (x(selection.start), x(selection.end));
                // Shows that the line ending is selected too.
                let more = if selection.end > end { px(6.) } else { px(0.) };
                window.paint_quad(bar(at + point(left, px(0.)), right - left + more));
            }
            if let Err(error) = line.paint(at, LINE, TextAlign::Left, None, window, cx) {
                eprintln!(
                    "forcecraft-gpui: cannot draw the {} field: {error}",
                    self.id
                );
            }
        }
        if let Some(at) = self
            .spot(self.head)
            .filter(|_| self.focus.is_focused(window))
        {
            window.paint_quad(fill(Bounds::new(at, size(CARET, LINE)), rgb(TEXT)));
        }
    }
}

impl EntityInputHandler for PathInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.byte_range(range);
        *adjusted = Some(self.to_utf16(range.clone()));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.to_utf16(self.selection()),
            reversed: self.head < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = item.text() else { return };
        // Copying a whole line usually brings its line ending along.
        let mut text = text.trim_end_matches(['\r', '\n']).to_string();
        if self.long {
            text = text.replace("\r\n", "\n");
        }
        if self.edit(None, &text, window, cx).is_none() {
            cx.emit(PathEvent::PasteRefused);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(range, text, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(inserted) = self.edit(range, text, window, cx) else {
            return;
        };
        if let Some(selected) = selected {
            // Relative to the inserted text, in UTF-16 units.
            let base = self.to_utf16(0..inserted.start).end;
            let selected = self.byte_range(base + selected.start..base + selected.end);
            self.anchor = selected.start.min(inserted.end);
            self.head = selected.end.min(inserted.end);
        }
        self.marked = (!inserted.is_empty()).then_some(inserted);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.byte_range(range);
        let (from, to) = (self.spot(range.start)?, self.spot(range.end)?);
        Some(Bounds::from_corners(from, to + point(px(0.), LINE)))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.to_utf16(0..self.index_at(position)).end)
    }
}

impl Render for PathInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (layout, input) = (cx.entity(), cx.entity());
        let rows = self.text.split('\n').count();
        let (role, context, keys, rows) = match self.long {
            true => (
                Role::MultilineTextInput,
                format!("{CONTEXT} {LINES}"),
                "Control+Enter",
                rows.clamp(2, self.most),
            ),
            false => (Role::TextInput, CONTEXT.to_string(), "Enter", 1),
        };
        div()
            .id(self.id.clone())
            .debug_selector(|| self.id.to_string())
            .key_context(context.as_str())
            .track_focus(&self.focus)
            .role(role)
            .aria_label(self.label.clone())
            .aria_value(self.text.clone())
            .aria_keyshortcuts(keys)
            .on_action(cx.listener(|this, _: &Backspace, window, cx| {
                this.erase(this.previous(), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &Delete, window, cx| this.erase(this.next(), window, cx)),
            )
            .on_action(cx.listener(|this, _: &Left, window, cx| {
                let selection = this.selection();
                let to = if selection.is_empty() {
                    this.previous()
                } else {
                    selection.start
                };
                this.move_to(to, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Right, window, cx| {
                let selection = this.selection();
                let to = if selection.is_empty() {
                    this.next()
                } else {
                    selection.end
                };
                this.move_to(to, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| {
                this.move_to(this.previous(), true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| {
                this.move_to(this.next(), true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Home, window, cx| {
                this.move_to(this.line_start(), false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &End, window, cx| {
                this.move_to(this.line_end(), false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectHome, window, cx| {
                this.move_to(this.line_start(), true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectEnd, window, cx| {
                this.move_to(this.line_end(), true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Up, window, cx| {
                this.move_to(this.beside(-1.), false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Down, window, cx| {
                this.move_to(this.beside(1.), false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectUp, window, cx| {
                this.move_to(this.beside(-1.), true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SelectDown, window, cx| {
                this.move_to(this.beside(1.), true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewLine, window, cx| {
                this.edit(None, "\n", window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                this.anchor = 0;
                this.move_to(this.text.len(), true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Cut, window, cx| {
                this.copy(cx);
                this.edit(None, "", window, cx);
            }))
            .on_action(cx.listener(|this, _: &Paste, window, cx| {
                if let Some(item) = cx.read_from_clipboard() {
                    this.paste(item, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    let to = this.index_at(event.position);
                    this.move_to(to, event.modifiers.shift, window, cx)
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                // A drag that began elsewhere has moved the focus there.
                if event.dragging() && this.focus.is_focused(window) {
                    this.move_to(this.index_at(event.position), true, window, cx)
                }
            }))
            .cursor(CursorStyle::IBeam)
            .px_2()
            .py_1()
            .rounded_md()
            .border_2()
            .border_color(rgb(BORDER))
            .bg(rgb(BACKGROUND))
            .hover(|s| s.border_color(rgb(MUTED)))
            .focus(|s| s.border_color(rgb(ACCENT)))
            .child(
                div().overflow_hidden().child(
                    canvas(
                        move |bounds, window, cx| {
                            layout.update(cx, |this, _| this.layout(bounds, window))
                        },
                        move |bounds, _, window, cx| {
                            let focus = input.read(cx).focus.clone();
                            let handler = ElementInputHandler::new(bounds, input.clone());
                            window.handle_input(&focus, handler, cx);
                            input.update(cx, |this, cx| this.paint(window, cx));
                        },
                    )
                    .w_full()
                    .h(LINE * rows as f32),
                ),
            )
    }
}

/// Call after the window-wide bindings: at equal depth the last one wins.
pub fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("enter", NewLine, Some(LINES)),
        KeyBinding::new("up", Up, Some(LINES)),
        KeyBinding::new("down", Down, Some(LINES)),
        KeyBinding::new("shift-up", SelectUp, Some(LINES)),
        KeyBinding::new("shift-down", SelectDown, Some(LINES)),
    ]);
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

    fn open<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<PathInput>, &'a mut VisualTestContext) {
        cx.update(bind_keys);
        let text = text.to_string();
        cx.add_window_view(|window, cx| {
            let input = PathInput::new("path", "Depot path", text, cx);
            window.focus(&input.focus, cx);
            input
        })
    }

    #[track_caller]
    fn check(input: &Entity<PathInput>, cx: &VisualTestContext, text: &str, selected: &str) {
        input.read_with(cx, |this, _| {
            assert_eq!(this.text, text);
            assert_eq!(&this.text[this.selection()], selected);
        });
    }

    #[gpui::test]
    fn keys_edit_and_select_whole_characters(cx: &mut TestAppContext) {
        let (input, cx) = open("//é/😀", cx);
        cx.simulate_keystrokes("backspace");
        check(&input, cx, "//é/", "");
        cx.simulate_keystrokes("left shift-left");
        check(&input, cx, "//é/", "é");
        cx.simulate_input("dev");
        check(&input, cx, "//dev/", "");
        cx.simulate_keystrokes("shift-end delete home shift-right shift-right");
        check(&input, cx, "//dev", "//");
        // Left and right leave a selection at its near edge.
        cx.simulate_keystrokes("right shift-home");
        check(&input, cx, "//dev", "//");
        cx.simulate_keystrokes("end backspace home backspace ctrl-a");
        check(&input, cx, "//de", "//de");
        cx.simulate_keystrokes("delete delete backspace");
        check(&input, cx, "", "");
    }

    #[gpui::test]
    fn clipboard_text_stays_on_one_bounded_line(cx: &mut TestAppContext) {
        let (input, cx) = open("//depot/a", cx);
        cx.simulate_keystrokes("shift-left ctrl-x");
        check(&input, cx, "//depot/", "");
        // Copying nothing must not empty the clipboard.
        cx.simulate_keystrokes("ctrl-c ctrl-v ctrl-v");
        check(&input, cx, "//depot/aa", "");

        cx.write_to_clipboard(ClipboardItem::new_string("//new/...\r\n".into()));
        cx.simulate_keystrokes("ctrl-a ctrl-v");
        check(&input, cx, "//new/...", "");

        for refused in ["//a\n//b".to_string(), "x".repeat(MAX_BYTES)] {
            cx.write_to_clipboard(ClipboardItem::new_string(refused));
            let mut events = cx.events(&input);
            cx.simulate_keystrokes("ctrl-v");
            assert!(matches!(events.try_recv(), Ok(PathEvent::PasteRefused)));
            check(&input, cx, "//new/...", "");
        }
    }

    #[gpui::test]
    fn an_input_method_can_compose_text(cx: &mut TestAppContext) {
        let (input, cx) = open("//😀/", cx);
        cx.update(|window, cx| {
            input.update(cx, |this, cx| {
                this.replace_and_mark_text_in_range(None, "にほ", Some(1..1), window, cx);
                assert_eq!(this.marked_text_range(window, cx), Some(5..7));
                let selected = this.selected_text_range(false, window, cx).unwrap();
                assert_eq!(selected.range, 6..6);
                this.replace_text_in_range(None, "日本", window, cx);
                assert_eq!(this.marked_text_range(window, cx), None);
            })
        });
        check(&input, cx, "//😀/日本", "");
    }

    #[gpui::test]
    fn the_mouse_places_the_caret_and_selects(cx: &mut TestAppContext) {
        let (input, cx) = open("//depot/main", cx);
        let at = |cx: &VisualTestContext, ix| {
            input.read_with(cx, |this, _| this.spot(ix).unwrap() + point(px(0.), px(5.)))
        };
        let (from, to) = (at(cx, 2), at(cx, 7));
        assert!(from.x < to.x);
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        check(&input, cx, "//depot/main", "depot");
        cx.simulate_click(from, Modifiers::default());
        check(&input, cx, "//depot/main", "");
    }

    #[gpui::test]
    fn a_long_field_takes_lines(cx: &mut TestAppContext) {
        let (input, cx) = open("one", cx);
        input.update(cx, |this, cx| {
            this.long = true;
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.simulate_input("three");
        cx.simulate_keystrokes("home enter up");
        cx.simulate_input("two");
        check(&input, cx, "one\ntwo\nthree", "");
        cx.simulate_keystrokes("shift-home");
        check(&input, cx, "one\ntwo\nthree", "two");
        cx.simulate_keystrokes("down up up up shift-down");
        check(&input, cx, "one\ntwo\nthree", "one\n");
        cx.simulate_keystrokes("down down down end backspace");
        check(&input, cx, "one\ntwo\nthre", "");
        cx.write_to_clipboard(ClipboardItem::new_string("a\r\n\tb\r\n".into()));
        cx.simulate_keystrokes("ctrl-a ctrl-v");
        check(&input, cx, "a\n\tb", "");

        // A click lands on the line under it, and the caret stays in view.
        let at = input.read_with(cx, |this, _| this.spot(1).unwrap());
        cx.simulate_click(at + point(px(40.), px(5.)), Modifiers::default());
        cx.simulate_input("x");
        check(&input, cx, "ax\n\tb", "");
        for _ in 0..9 {
            cx.simulate_keystrokes("enter");
        }
        cx.run_until_parked();
        let down = |cx: &VisualTestContext| input.read_with(cx, |this, _| this.scroll.y);
        assert_eq!(down(cx), LINE * 4.);
        cx.simulate_keystrokes("ctrl-a left");
        assert_eq!(down(cx), px(0.));
    }

    #[gpui::test]
    fn a_long_path_scrolls_to_the_caret(cx: &mut TestAppContext) {
        let (input, cx) = open(&format!("//{}", "long/".repeat(200)), cx);
        cx.run_until_parked();
        let scroll = |cx: &VisualTestContext| input.read_with(cx, |this, _| this.scroll.x);
        assert!(scroll(cx) > px(0.));
        cx.simulate_keystrokes("home");
        assert_eq!(scroll(cx), px(0.));
    }
}
