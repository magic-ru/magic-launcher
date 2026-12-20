//! Однострочный адрес. Смещения внутри поля — байты UTF-8,
//! на границе с системным вводом GPUI — кодовые единицы UTF-16.
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementInputHandler,
    EntityInputHandler, FocusHandle, Focusable, KeyBinding, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ShapedLine, TextAlign, TextRun, UTF16Selection, Window, actions,
    canvas, div, fill, point, prelude::*, px, rgb, size,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    magic_url,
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
        Copy,
        Cut,
        Paste
    ]
);

const CONTEXT: &str = "MagicUrlInput";
const TEXT: u32 = 0xfff3dc;
const SELECTION: u32 = 0x634924;
const ACCENT: u32 = 0xefb85d;

pub fn init(cx: &mut App) {
    let scope = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, scope),
        KeyBinding::new("delete", Delete, scope),
        KeyBinding::new("left", Left, scope),
        KeyBinding::new("right", Right, scope),
        KeyBinding::new("shift-left", SelectLeft, scope),
        KeyBinding::new("shift-right", SelectRight, scope),
        KeyBinding::new("home", Home, scope),
        KeyBinding::new("end", End, scope),
        KeyBinding::new("shift-home", SelectHome, scope),
        KeyBinding::new("shift-end", SelectEnd, scope),
        KeyBinding::new("ctrl-a", SelectAll, scope),
        KeyBinding::new("ctrl-c", Copy, scope),
        KeyBinding::new("ctrl-x", Cut, scope),
        KeyBinding::new("ctrl-v", Paste, scope),
        KeyBinding::new("shift-insert", Paste, scope),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-a", SelectAll, scope),
        KeyBinding::new("cmd-c", Copy, scope),
        KeyBinding::new("cmd-x", Cut, scope),
        KeyBinding::new("cmd-v", Paste, scope),
        KeyBinding::new("cmd-left", Home, scope),
        KeyBinding::new("cmd-right", End, scope),
        KeyBinding::new("cmd-shift-left", SelectHome, scope),
        KeyBinding::new("cmd-shift-right", SelectEnd, scope),
    ]);
}

pub struct UrlInput {
    focus: FocusHandle,
    text: String,
    anchor: usize,
    caret: usize,
    marked: Option<Range<usize>>,
    selecting: bool,
    scroll: Pixels,
    layout: Option<(Bounds<Pixels>, ShapedLine)>,
}

fn single_line(text: &str) -> &str {
    text.split(['\r', '\n', '\u{2028}', '\u{2029}'])
        .next()
        .unwrap_or_default()
}

fn byte_offset(text: &str, utf16: usize) -> usize {
    let mut remaining = utf16;
    for (index, ch) in text.char_indices() {
        if remaining < ch.len_utf16() {
            return index;
        }
        remaining -= ch.len_utf16();
    }
    text.len()
}

impl UrlInput {
    pub fn new(value: String, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: single_line(&value).to_owned(),
            anchor: 0,
            caret: 0,
            marked: None,
            selecting: false,
            scroll: px(0.),
            layout: None,
        }
    }

    pub fn value(&self) -> String {
        self.text.clone()
    }

    pub fn set_value(&mut self, text: String, cx: &mut Context<Self>) {
        self.text = single_line(&text).to_owned();
        self.anchor = 0;
        self.caret = 0;
        self.marked = None;
        self.selecting = false;
        self.scroll = px(0.);
        self.layout = None;
        cx.notify();
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        let start = self.text[..range.start].encode_utf16().count();
        start..start + self.text[range].encode_utf16().count()
    }

    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        byte_offset(&self.text, range.start)..byte_offset(&self.text, range.end.max(range.start))
    }

    fn select(&mut self, anchor: usize, caret: usize, window: &Window, cx: &mut Context<Self>) {
        self.anchor = anchor;
        self.caret = caret;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn move_to(&mut self, index: usize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        self.select(if extend { self.anchor } else { index }, index, window, cx);
    }

    fn adjacent(&self, right: bool) -> usize {
        let mut boundaries = self.text.grapheme_indices(true).map(|(i, _)| i);
        if right {
            boundaries
                .find(|&i| i > self.caret)
                .unwrap_or(self.text.len())
        } else {
            boundaries.rfind(|&i| i < self.caret).unwrap_or(0)
        }
    }

    fn arrow(&mut self, right: bool, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let range = self.selection();
        let index = if extend || range.is_empty() {
            self.adjacent(right)
        } else if right {
            range.end
        } else {
            range.start
        };
        self.move_to(index, extend, window, cx);
    }

    fn erase(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.anchor == self.caret {
            self.anchor = self.adjacent(forward);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn copy_selection(&self, cx: &mut Context<Self>) {
        if self.caret != self.anchor {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.text[self.selection()].to_owned(),
            ));
        }
    }

    fn hit(&self, point: Point<Pixels>) -> usize {
        match &self.layout {
            Some((bounds, line)) => line.closest_index_for_x(point.x - bounds.left() + self.scroll),
            None => self.caret,
        }
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        window.request_virtual_keyboard();
        self.selecting = event.click_count == 1;
        if self.selecting {
            self.move_to(self.hit(event.position), event.modifiers.shift, window, cx);
        } else {
            self.select(0, self.text.len(), window, cx);
        }
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.dragging() {
            self.move_to(self.hit(event.position), true, window, cx);
        }
    }

    fn replace(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        let target = range
            .map(|r| self.bytes(r))
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.selection());
        let value = single_line(text);
        self.text.replace_range(target.clone(), value);
        self.layout = None;
        self.marked = None;
        self.caret = target.start + value.len();
        self.anchor = self.caret;
        target.start..self.caret
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let run = TextRun {
            len: self.text.len(),
            font: window.text_style().font(),
            color: rgb(TEXT).into(),
            ..Default::default()
        };
        let line = window
            .text_system()
            .shape_line(self.text.clone().into(), px(13.), &[run], None);
        let cursor = line.x_for_index(self.caret);
        let visible = (bounds.size.width - px(2.)).max(px(0.));
        self.scroll = self
            .scroll
            .min(cursor)
            .max(cursor - visible)
            .min((line.width() - visible).max(px(0.)));
        let x = bounds.left() - self.scroll;
        let y = bounds.top();
        let focused = self.focus.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let rect = |range: Range<usize>, top: Pixels, height: Pixels| {
                let left = line.x_for_index(range.start);
                let width = (line.x_for_index(range.end) - left).max(px(1.));
                Bounds::new(point(x + left, y + top), size(width, height))
            };
            if focused {
                let color = if self.anchor == self.caret {
                    ACCENT
                } else {
                    SELECTION
                };
                window.paint_quad(fill(rect(self.selection(), px(3.), px(20.)), rgb(color)));
            }
            if let Some(range) = &self.marked {
                window.paint_quad(fill(rect(range.clone(), px(22.), px(1.)), rgb(ACCENT)));
            }
            let _ = line.paint(
                point(x, y),
                bounds.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        });
        self.layout = Some((bounds, line));
    }
}

impl EntityInputHandler for UrlInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes(range);
        *actual = Some(self.utf16(range.clone()));
        Some(self.text[range].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16(self.selection()),
            reversed: self.anchor > self.caret,
        })
    }
    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.bytes(range);
        self.select(range.start, range.end, window, cx);
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|r| self.utf16(r))
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range, text);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inserted = self.replace(range, text);
        if !inserted.is_empty() {
            if let Some(selected) = selected {
                let part = &self.text[inserted.clone()];
                self.anchor = inserted.start + byte_offset(part, selected.start);
                self.caret = inserted.start + byte_offset(part, selected.end);
            }
            self.marked = Some(inserted);
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = &self.layout.as_ref()?.1;
        let r = self.bytes(range);
        let x = bounds.left() - self.scroll;
        Some(Bounds::from_corners(
            point(x + line.x_for_index(r.start), bounds.top()),
            point(x + line.x_for_index(r.end), bounds.bottom()),
        ))
    }
    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range, bounds, window, cx)
            .into_iter()
            .collect()
    }
    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?.0.localize(&point)?;
        Some(self.text[..self.hit(point)].encode_utf16().count())
    }
}

impl Focusable for UrlInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for UrlInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .tab_index(0)
            .w_full()
            .min_w_0()
            .h(px(26.))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|me, _: &Left, w, c| me.arrow(false, false, w, c)))
            .on_action(cx.listener(|me, _: &Right, w, c| me.arrow(true, false, w, c)))
            .on_action(cx.listener(|me, _: &SelectLeft, w, c| me.arrow(false, true, w, c)))
            .on_action(cx.listener(|me, _: &SelectRight, w, c| me.arrow(true, true, w, c)))
            .on_action(cx.listener(|me, _: &Home, w, c| me.move_to(0, false, w, c)))
            .on_action(cx.listener(|me, _: &End, w, c| me.move_to(me.text.len(), false, w, c)))
            .on_action(cx.listener(|me, _: &SelectHome, w, c| me.move_to(0, true, w, c)))
            .on_action(cx.listener(|me, _: &SelectEnd, w, c| me.move_to(me.text.len(), true, w, c)))
            .on_action(cx.listener(|me, _: &SelectAll, w, c| me.select(0, me.text.len(), w, c)))
            .on_action(cx.listener(|me, _: &Backspace, w, c| me.erase(false, w, c)))
            .on_action(cx.listener(|me, _: &Delete, w, c| me.erase(true, w, c)))
            .on_action(cx.listener(|me, _: &Copy, _, c| me.copy_selection(c)))
            .on_action(cx.listener(|me, _: &Cut, w, c| {
                if me.anchor != me.caret {
                    me.copy_selection(c);
                    me.erase(false, w, c);
                }
            }))
            .on_action(cx.listener(|me, _: &Paste, w, c| {
                if let Some(text) = c.read_from_clipboard().and_then(|item| item.text()) {
                    me.replace_text_in_range(None, text.trim(), w, c);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|me, _, _, _| me.selecting = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|me, _, _, _| me.selecting = false),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &entity.read(cx).focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        entity.update(cx, |field, cx| field.paint(bounds, window, cx));
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_offsets_stay_on_character_boundaries() {
        for (u16pos, expected) in [(0, 0), (1, 2), (2, 2), (3, 6), (4, 7), (99, 7)] {
            assert_eq!(byte_offset("я🦀/", u16pos), expected);
        }
    }
    #[test]
    fn paste_stops_at_the_first_line() {
        assert_eq!(
            single_line("https://пример.рф/\r\nдругая строка"),
            "https://пример.рф/"
        );
    }
}
