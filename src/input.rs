//! A text field: one line (search, subject, addresses) or many (the message body).
//! GPUI ships no text field; this follows its `input` example, extended to wrapped lines.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, GlobalElementId,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    Pixels, Point, ScrollHandle, SharedString, Style, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, WrappedLine, actions, div, fill, hsla, point, prelude::*, px, relative,
    size,
};

actions!(
    input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        Enter,
        Paste,
        Cut,
        Copy,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DeleteWordLeft,
        DeleteWordRight,
        Undo,
        Redo,
    ]
);

const CONTEXT: &str = "Input";

pub fn bind_keys(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("enter", Enter, context),
        KeyBinding::new("ctrl-left", WordLeft, context),
        KeyBinding::new("ctrl-right", WordRight, context),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, context),
        KeyBinding::new("ctrl-delete", DeleteWordRight, context),
        KeyBinding::new("ctrl-z", Undo, context),
        KeyBinding::new("ctrl-shift-z", Redo, context),
        KeyBinding::new("ctrl-y", Redo, context),
    ]);
}

pub enum InputEvent {
    Change,
    /// Enter in a one-line field.
    Submit,
}

pub struct Input {
    pub focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    multiline: bool,
    selected: Range<usize>,
    /// The selection's moving end is its start.
    reversed: bool,
    /// Text an input method is still composing.
    marked: Option<Range<usize>>,
    /// The last frame's layout, one entry per line the user typed, for mouse and arrow keys.
    lines: Vec<WrappedLine>,
    /// Where the text is drawn: the field's place, moved left by `shift`.
    bounds: Option<Bounds<Pixels>>,
    line_height: Pixels,
    selecting: bool,
    /// For the scrolling container around a multiline field to track, so that the field can
    /// keep its cursor in view.
    pub scroll: ScrollHandle,
    /// The cursor the container was last scrolled to.
    revealed: usize,
    /// How far a one-line field's text is moved left to keep its cursor in view.
    shift: Pixels,
    /// Earlier texts with their selections; `redo` holds what undo took back.
    // shortcut: whole copies of the text, at most `HISTORY`; keep the edits instead if
    // texts get big.
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    /// Where typing left off: a letter typed right there joins the same undo step.
    typed: Option<usize>,
}

const HISTORY: usize = 200;

impl EventEmitter<InputEvent> for Input {}

impl Input {
    pub fn new(
        cx: &mut Context<Self>,
        placeholder: impl Into<SharedString>,
        multiline: bool,
    ) -> Self {
        Input {
            focus: cx.focus_handle(),
            text: String::new(),
            placeholder: placeholder.into(),
            multiline,
            selected: 0..0,
            reversed: false,
            marked: None,
            lines: Vec::new(),
            bounds: None,
            line_height: px(0.),
            selecting: false,
            scroll: ScrollHandle::new(),
            revealed: 0,
            shift: px(0.),
            undo: Vec::new(),
            redo: Vec::new(),
            typed: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text from outside, without a `Change`; the cursor goes to the end.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = text.to_owned();
        self.selected = text.len()..text.len();
        // Text from outside is read from its start: no scrolling to the cursor.
        self.revealed = text.len();
        self.marked = None;
        // Another text altogether: its history is not this one's.
        self.undo.clear();
        self.redo.clear();
        self.typed = None;
        self.lines.clear();
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        self.typed = None;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        cx.notify();
    }

    // shortcut: steps per character, so an emoji built from several takes several presses;
    // use grapheme clusters if that bothers.
    fn previous(&self, offset: usize) -> usize {
        self.text[..offset]
            .char_indices()
            .next_back()
            .map_or(0, |(at, _)| at)
    }

    fn next(&self, offset: usize) -> usize {
        self.text[offset..]
            .chars()
            .next()
            .map_or(self.text.len(), |c| offset + c.len_utf8())
    }

    /// Where `index` is drawn, from the field's top left.
    fn position(&self, index: usize) -> Point<Pixels> {
        let (mut start, mut top) = (0, px(0.));
        for line in &self.lines {
            if index <= start + line.len() {
                let within = line
                    .position_for_index(index - start, self.line_height)
                    .unwrap_or_default();
                return point(within.x, top + within.y);
            }
            start += line.len() + 1;
            top += line.size(self.line_height).height;
        }
        point(px(0.), top)
    }

    /// The index drawn nearest to `at`, counted from the field's top left.
    fn index_at(&self, at: Point<Pixels>) -> usize {
        if at.y < px(0.) {
            return 0;
        }
        let (mut start, mut top) = (0, px(0.));
        for line in &self.lines {
            let height = line.size(self.line_height).height;
            if at.y < top + height {
                let within = point(at.x, at.y - top);
                let index = match line.closest_index_for_position(within, self.line_height) {
                    Ok(index) | Err(index) => index,
                };
                return start + index;
            }
            start += line.len() + 1;
            top += height;
        }
        self.text.len()
    }

    /// The index `rows` rows below the cursor (above, when negative), at the same height of line.
    fn vertical(&self, rows: f32) -> usize {
        let from = self.position(self.cursor());
        self.index_at(point(
            from.x,
            from.y + self.line_height * rows + self.line_height / 2.,
        ))
    }

    fn row_edge(&self, x: Pixels) -> usize {
        let from = self.position(self.cursor());
        self.index_at(point(x, from.y + self.line_height / 2.))
    }

    fn mouse_index(&self, position: Point<Pixels>) -> usize {
        match self.bounds {
            Some(bounds) if !self.text.is_empty() => self.index_at(position - bounds.origin),
            _ => 0,
        }
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected.is_empty() {
            true => self.move_to(self.previous(self.cursor()), cx),
            false => self.move_to(self.selected.start, cx),
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected.is_empty() {
            true => self.move_to(self.next(self.cursor()), cx),
            false => self.move_to(self.selected.end, cx),
        }
    }

    // In a one-line field Up and Down belong to whatever holds it, such as a list of suggestions.
    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        match self.multiline {
            true => self.move_to(self.vertical(-1.), cx),
            false => cx.propagate(),
        }
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        match self.multiline {
            true => self.move_to(self.vertical(1.), cx),
            false => cx.propagate(),
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous(self.cursor()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next(self.cursor()), cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(-1.), cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(1.), cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(word_before(&self.text, self.cursor()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(word_after(&self.text, self.cursor()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(word_before(&self.text, self.cursor()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(word_after(&self.text, self.cursor()), cx);
    }

    // Like Backspace and Delete, a selection goes instead of a word.
    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected.is_empty() {
            self.select_to(word_before(&self.text, self.cursor()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected.is_empty() {
            self.select_to(word_after(&self.text, self.cursor()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.step(true, window, cx);
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.step(false, window, cx);
    }

    /// One step back in the history, or forward again.
    fn step(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = match back {
            true => (&mut self.undo, &mut self.redo),
            false => (&mut self.redo, &mut self.undo),
        };
        let Some((text, selected)) = from.pop() else {
            return;
        };
        to.push((
            std::mem::replace(&mut self.text, text),
            std::mem::replace(&mut self.selected, selected),
        ));
        self.reversed = false;
        self.marked = None;
        self.typed = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(InputEvent::Change);
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.text.len(), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.row_edge(px(0.)), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.row_edge(px(1e6)), cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        match self.multiline {
            true => self.replace_text_in_range(None, "\n", window, cx),
            false => cx.emit(InputEvent::Submit),
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.previous(self.cursor()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.next(self.cursor()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            let chosen = self.text[self.selected.clone()].to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(chosen));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            self.copy(&Copy, window, cx);
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let index = self.mouse_index(event.position);
        if event.click_count == 2 {
            // Not `selecting`: the mouse moving a hair would shrink the word again.
            let word = word_at(&self.text, index);
            self.move_to(word.start, cx);
            self.select_to(word.end, cx);
            return;
        }
        self.selecting = true;
        match event.modifiers.shift {
            true => self.select_to(index, cx),
            false => self.move_to(index, cx),
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.mouse_index(event.position), cx);
        }
    }

    fn to_utf16(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }

    fn from_utf16(&self, offset: usize) -> usize {
        byte_at_utf16(&self.text, offset)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.to_utf16(range.start)..self.to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.from_utf16(range.start)..self.from_utf16(range.end)
    }

    /// Puts `new_text` over `range` and answers where it starts.
    fn put(&mut self, range: Range<usize>, new_text: &str) -> (usize, usize) {
        let new_text = match self.multiline {
            true => new_text.replace('\r', ""),
            false => new_text.replace(['\n', '\r'], " "),
        };
        // Letters typed one after another undo together, a word at a time; so does text an
        // input method is still composing.
        let joins = range.is_empty()
            && self.typed == Some(range.start)
            && new_text.chars().count() == 1
            && !new_text.contains(char::is_whitespace);
        if !joins && self.marked.is_none() {
            if self.undo.len() == HISTORY {
                self.undo.remove(0);
            }
            self.undo.push((self.text.clone(), self.selected.clone()));
        }
        self.redo.clear();
        self.text.replace_range(range.clone(), &new_text);
        self.typed = Some(range.start + new_text.len());
        (range.start, new_text.len())
    }
}

impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = self.range_from_utf16(&range_utf16);
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let (start, len) = self.put(range, new_text);
        self.selected = start + len..start + len;
        self.reversed = false;
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(InputEvent::Change);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let (start, len) = self.put(range, new_text);
        self.marked = (len > 0).then_some(start..start + len);
        self.selected = match new_selected_range_utf16 {
            Some(chosen) => {
                let from = self.to_utf16(start);
                self.range_from_utf16(&(from + chosen.start..from + chosen.end))
            }
            None => start + len..start + len,
        };
        self.reversed = false;
        window.notify_text_input_changed(&self.focus);
        cx.emit(InputEvent::Change);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let (from, to) = (self.position(range.start), self.position(range.end));
        Some(Bounds::from_corners(
            bounds.origin + from,
            bounds.origin + point(to.x, to.y + self.line_height),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.to_utf16(self.mouse_index(point)))
    }
}

impl Render for Input {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .child(TextElement { input: cx.entity() })
    }
}

/// Draws the text, the selection and the cursor.
struct TextElement {
    input: Entity<Input>,
}

struct Painted {
    /// Where the text starts: left of the field when a one-line field is scrolled.
    origin: Point<Pixels>,
    lines: Vec<WrappedLine>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
}

impl TextElement {
    /// The text as drawn (the placeholder when empty) and how it is styled.
    fn shown(&self, window: &Window, cx: &App) -> (SharedString, Vec<TextRun>, Pixels) {
        let input = self.input.read(cx);
        let style = window.text_style();
        let (text, color) = match input.text.is_empty() {
            true => (input.placeholder.clone(), style.color.opacity(0.5)),
            false => (SharedString::from(input.text.clone()), style.color),
        };
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match input.marked.clone().filter(|_| !input.text.is_empty()) {
            Some(marked) => vec![
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.len(),
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: text.len() - marked.end,
                    ..run
                },
            ],
            None => vec![run],
        };
        (text, runs, style.font_size.to_pixels(window.rem_size()))
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Painted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let line_height = window.line_height();
        if !self.input.read(cx).multiline {
            style.size.height = line_height.into();
            return (window.request_layout(style, [], cx), ());
        }
        // As tall as its wrapped text.
        let (text, runs, font_size) = self.shown(window, cx);
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.unwrap_or(match available.width {
                gpui::AvailableSpace::Definite(width) => width,
                _ => px(1e6),
            });
            let lines = window
                .text_system()
                .shape_text(text.clone(), font_size, &runs, Some(width), None)
                .unwrap_or_default();
            let height = lines
                .iter()
                .map(|line| line.size(line_height).height)
                .fold(px(0.), |sum, height| sum + height);
            size(width, height.max(line_height))
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Painted {
        let (text, runs, font_size) = self.shown(window, cx);
        let line_height = window.line_height();
        let color = window.text_style().color;
        let multiline = self.input.read(cx).multiline;
        let wrap = multiline.then_some(bounds.size.width);
        // Shaped twice, once to draw and once for the field to find positions in; the text
        // system caches the layout, so the second costs little.
        let shape = |window: &mut Window| -> Vec<WrappedLine> {
            window
                .text_system()
                .shape_text(text.clone(), font_size, &runs, wrap, None)
                .map(|lines| lines.into_iter().collect())
                .unwrap_or_default()
        };
        let (lines, kept) = (shape(window), shape(window));
        let origin = self.input.update(cx, |input, _| {
            // The placeholder is no text: positions come from the (empty) text itself.
            input.lines = match input.text.is_empty() {
                true => Vec::new(),
                false => kept,
            };
            input.line_height = line_height;
            let cursor = input.position(input.cursor());
            if !multiline {
                let shown = cursor.x - input.shift;
                input.shift -= nudge(shown, shown + px(2.), px(0.), bounds.size.width);
            } else if input.cursor() != input.revealed {
                input.revealed = input.cursor();
                let view = input.scroll.bounds();
                let top = bounds.origin.y + cursor.y;
                let by = nudge(top, top + line_height, view.top(), view.bottom());
                // No height: nothing tracks the handle.
                if view.size.height > px(0.) && by != px(0.) {
                    let offset = input.scroll.offset();
                    input.scroll.set_offset(point(offset.x, offset.y + by));
                    // This frame is already laid out; the next one shows the new place.
                    window.on_next_frame(|window, _| window.refresh());
                }
            }
            let origin = point(bounds.origin.x - input.shift, bounds.origin.y);
            input.bounds = Some(Bounds::new(origin, bounds.size));
            origin
        });
        let input = self.input.read(cx);
        let at = |index| origin + input.position(index);
        let cursor = fill(
            Bounds::new(at(input.cursor()), size(px(1.5), line_height)),
            color,
        );
        // One quad per row the selection touches.
        // shortcut: walks the selection a character at a time; fine for a mail, slow for a book.
        let mut selection: Vec<PaintQuad> = Vec::new();
        let mut row: Option<(Point<Pixels>, Pixels)> = None;
        let mut index = input.selected.start;
        while index < input.selected.end {
            let (from, next) = (at(index), input.next(index));
            let to = at(next);
            let end = if to.y == from.y {
                to.x
            } else {
                from.x + px(4.)
            };
            row = match row {
                Some((start, _)) if start.y == from.y => Some((start, end)),
                finished => {
                    selection.extend(finished.map(|row| highlight(row, line_height)));
                    Some((from, end))
                }
            };
            index = next;
        }
        selection.extend(row.map(|row| highlight(row, line_height)));
        Painted {
            origin,
            lines,
            cursor: input.selected.is_empty().then_some(cursor),
            selection,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        painted: &mut Painted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.input.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(Bounds::new(painted.origin, bounds.size), self.input.clone()),
            cx,
        );
        // Text scrolled out of a one-line field stays out of sight.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in painted.selection.drain(..) {
                window.paint_quad(quad);
            }
            let line_height = window.line_height();
            let mut origin = painted.origin;
            for line in &painted.lines {
                let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
                origin.y += line.size(line_height).height;
            }
            if focus.is_focused(window)
                && let Some(cursor) = painted.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
    }
}

fn highlight((start, end): (Point<Pixels>, Pixels), line_height: Pixels) -> PaintQuad {
    fill(
        Bounds::from_corners(start, point(end, start.y + line_height)),
        hsla(0.6, 0.7, 0.55, 0.3),
    )
}

/// The start of the word at or before `offset`.
fn word_before(text: &str, offset: usize) -> usize {
    let before = text[..offset].trim_end_matches(|c: char| !c.is_alphanumeric());
    before.trim_end_matches(char::is_alphanumeric).len()
}

/// The end of the word at or after `offset`.
fn word_after(text: &str, offset: usize) -> usize {
    let after = text[offset..].trim_start_matches(|c: char| !c.is_alphanumeric());
    text.len() - after.trim_start_matches(char::is_alphanumeric).len()
}

/// The word `offset` lies in or against; empty between other characters.
fn word_at(text: &str, offset: usize) -> Range<usize> {
    let start = text[..offset].trim_end_matches(char::is_alphanumeric).len();
    let rest = text[offset..].trim_start_matches(char::is_alphanumeric);
    start..text.len() - rest.len()
}

/// How far to move something lying at `from..to` to bring it within `low..high`.
fn nudge(from: Pixels, to: Pixels, low: Pixels, high: Pixels) -> Pixels {
    if from < low {
        low - from
    } else if to > high {
        high - to
    } else {
        px(0.)
    }
}

/// Input methods count in UTF-16 units; Rust strings in bytes.
fn byte_at_utf16(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        if units >= offset {
            return at;
        }
        units += c.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use gpui::px;

    #[test]
    fn nudges_only_what_is_out_of_view() {
        let nudge = |from, to| super::nudge(px(from), px(to), px(100.), px(200.));
        assert_eq!(nudge(120., 140.), px(0.));
        assert_eq!(nudge(90., 110.), px(10.));
        assert_eq!(nudge(190., 210.), px(-10.));
    }

    #[test]
    fn words_end_where_letters_do() {
        let text = "één, twee  drie";
        assert_eq!(super::word_before(text, text.len()), 13);
        assert_eq!(super::word_before(text, 13), 7);
        assert_eq!(super::word_before(text, 2), 0);
        assert_eq!(super::word_after(text, 0), 5);
        assert_eq!(super::word_after(text, 5), 11);
        assert_eq!(super::word_after(text, text.len()), text.len());
    }

    #[test]
    fn a_double_click_takes_the_whole_word() {
        let text = "één, twee";
        assert_eq!(super::word_at(text, 2), 0..5);
        assert_eq!(super::word_at(text, 7), 7..text.len());
        assert_eq!(super::word_at(text, 6), 6..6);
    }

    #[test]
    fn utf16_offsets_land_on_characters() {
        let text = "aé😀b";
        // a = 1 unit, é = 1, 😀 = 2, b = 1; in bytes 1, 2, 4, 1.
        assert_eq!(super::byte_at_utf16(text, 0), 0);
        assert_eq!(super::byte_at_utf16(text, 2), 3);
        assert_eq!(super::byte_at_utf16(text, 4), 7);
        assert_eq!(super::byte_at_utf16(text, 99), text.len());
    }
}
