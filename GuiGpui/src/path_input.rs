//! Single-line editor for the depot path and the connection fields.

use crate::{ACCENT, BACKGROUND, BORDER, MUTED, SELECTION, TEXT};
use gpui::{
    actions, canvas, div, fill, point, prelude::*, px, rgb, size, App, Bounds, ClipboardItem,
    Context, CursorStyle, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Role, ShapedLine,
    SharedString, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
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
        SelectHome,
        SelectEnd,
        SelectAll,
        Cut,
        Copy,
        Paste
    ]
);

pub const CONTEXT: &str = "PathInput";
/// Keeps a stray paste from being laid out on every frame.
pub const MAX_BYTES: usize = 4096;
const CARET: Pixels = px(2.);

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
    /// The line as last painted, and the window position of its first glyph.
    line: Option<ShapedLine>,
    origin: Point<Pixels>,
    scroll: Pixels,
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
            line: None,
            origin: Point::default(),
            scroll: px(0.),
            focus: cx.focus_handle().tab_stop(true),
        }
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
    /// `None` when `new` does not fit on one bounded line.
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
        let too_long = self.text.len() - old.len() + new.len() > MAX_BYTES;
        if new.contains(char::is_control) || (too_long && !new.is_empty()) {
            return None;
        }
        let changed = self.text[old.clone()] != *new;
        self.text.replace_range(old.clone(), new);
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
        // The text may have changed since it was painted.
        self.line
            .as_ref()
            .filter(|line| *line.text == *self.text)
            .map_or(self.text.len(), |line| {
                line.closest_index_for_x(position.x - self.origin.x)
            })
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
        let mut runs = vec![
            run(marked.start, false),
            run(marked.len(), true),
            run(self.text.len() - marked.end, false),
        ];
        runs.retain(|run| run.len > 0);
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line =
            window
                .text_system()
                .shape_line(self.text.clone().into(), font_size, &runs, None);
        let caret = line.x_for_index(self.head);
        let room = bounds.size.width - CARET;
        self.scroll = self
            .scroll
            .min(line.width - room)
            .max(caret - room)
            .min(caret)
            .max(px(0.));
        self.origin = point(bounds.left() - self.scroll, bounds.top());
        self.line = Some(line);
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some(line) = &self.line else { return };
        let x = |ix| self.origin.x + line.x_for_index(ix);
        let bar =
            |left, width| Bounds::new(point(left, bounds.top()), size(width, bounds.size.height));
        let selection = self.selection();
        if !selection.is_empty() {
            let (left, right) = (x(selection.start), x(selection.end));
            window.paint_quad(fill(bar(left, right - left), rgb(SELECTION)));
        }
        let height = bounds.size.height;
        if let Err(error) = line.paint(self.origin, height, TextAlign::Left, None, window, cx) {
            eprintln!(
                "forcecraft-gpui: cannot draw the {} field: {error}",
                self.id
            );
        }
        if self.focus.is_focused(window) {
            window.paint_quad(fill(bar(x(self.head), CARET), rgb(TEXT)));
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
        let text = text.trim_end_matches(['\r', '\n']);
        if self.edit(None, text, window, cx).is_none() {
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
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.byte_range(range);
        let line = self.line.as_ref()?;
        let x = |ix| self.origin.x + line.x_for_index(ix);
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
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
        div()
            .id(self.id.clone())
            .debug_selector(|| self.id.to_string())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .role(Role::TextInput)
            .aria_label(self.label.clone())
            .aria_value(self.text.clone())
            .aria_keyshortcuts("Enter")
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
            .on_action(cx.listener(|this, _: &Home, window, cx| this.move_to(0, false, window, cx)))
            .on_action(cx.listener(|this, _: &End, window, cx| {
                this.move_to(this.text.len(), false, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &SelectHome, window, cx| this.move_to(0, true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectEnd, window, cx| {
                this.move_to(this.text.len(), true, window, cx)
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
                            input.update(cx, |this, cx| this.paint(bounds, window, cx));
                        },
                    )
                    .w_full()
                    .h(px(24.)),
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
            input.read_with(cx, |this, _| {
                let x = this.line.as_ref().unwrap().x_for_index(ix);
                point(this.origin.x + x, this.origin.y + px(5.))
            })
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
    fn a_long_path_scrolls_to_the_caret(cx: &mut TestAppContext) {
        let (input, cx) = open(&format!("//{}", "long/".repeat(200)), cx);
        cx.run_until_parked();
        let scroll = |cx: &VisualTestContext| input.read_with(cx, |this, _| this.scroll);
        assert!(scroll(cx) > px(0.));
        cx.simulate_keystrokes("home");
        assert_eq!(scroll(cx), px(0.));
    }
}
