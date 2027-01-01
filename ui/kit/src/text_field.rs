//! A single-line text field, because GPUI ships none.
//!
//! [`TextField`] connects a [`Buffer`] to focus, keys, the mouse, the clipboards
//! and input methods. It draws the text, the selection and the caret; the box
//! around it belongs to whoever shows it.
//!
//! It knows how to edit and nothing about when. It never takes the focus by
//! itself: a press is reported as [`TextFieldEvent::Pressed`] and the owner
//! decides. Enter, Escape, Tab, Up and Down are left to the owner too.
//!
//! `Line` is drawn by `TextField`.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement as _, IntoElement, KeyDownEvent, LayoutId, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    Render, ShapedLine, SharedString, Style, Styled as _, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, div, fill, point, px, relative, size,
};

use crate::buffer::{Buffer, Step};
use crate::declare::{Component, Declared, Described, Kind};
use crate::reason::Reason;
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{TextSpec, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<TextField>];

const CARET: Pixels = px(2.);

/// What a field reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFieldEvent {
    /// The person changed the text. Not sent for [`TextField::set_text`].
    Changed,
    /// The caret or the selection moved.
    Moved,
    /// The left button went down on the text. The caret is already there; the
    /// owner may now focus the field.
    Pressed,
}

/// A line of text that can be typed. Make one with `cx.new(|cx| TextField::new(cx))`.
pub struct TextField {
    focus: FocusHandle,
    buffer: Buffer,
    placeholder: SharedString,
    label: SharedString,
    spec: TextSpec,
    ink: Option<Hsla>,
    asleep: Option<Reason>,
    /// It is drawn, so that something can be typed into it.
    shown: bool,
    centred: bool,
    dragging: bool,
    /// At the last drawing. A field may move to a new window when its panel is
    /// reopened, so it cannot rely on the focus events of one window.
    was_focused: bool,
    layout: Option<(ShapedLine, Bounds<Pixels>)>,
    /// How far the text is scrolled left so the caret stays visible.
    scroll: Pixels,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl TextField {
    /// An empty field.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            was_focused: false,
            buffer: Buffer::default(),
            placeholder: SharedString::default(),
            label: SharedString::default(),
            spec: text::TEXT,
            ink: None,
            asleep: None,
            shown: true,
            centred: false,
            dragging: false,
            layout: None,
            scroll: px(0.),
        }
    }

    /// A field for a password: it shows dots, cannot be copied, has no undo and
    /// never talks to an input method.
    #[must_use]
    pub fn secret(mut self) -> Self {
        self.buffer = Buffer::new(true);
        self
    }

    /// Shown while the field is empty.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// The name assistive technology reads out.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// Another step of the type scale than `text`.
    #[must_use]
    pub fn spec(mut self, spec: TextSpec) -> Self {
        self.spec = spec;
        self
    }

    /// Stands in the middle of its place, for a short code.
    #[must_use]
    pub fn centred(mut self) -> Self {
        self.centred = true;
        self
    }

    /// The text and selection.
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// The text.
    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    /// Replaces the text from outside; reports nothing.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buffer.set_text(text);
        cx.notify();
    }

    /// Selects a range of bytes, `0..usize::MAX` for everything.
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.buffer.select(range);
        cx.emit(TextFieldEvent::Moved);
        cx.notify();
    }

    /// Selects a range of bytes from outside; with `backward` the caret is at its
    /// start. Reports nothing.
    pub fn choose(&mut self, range: Range<usize>, backward: bool, cx: &mut Context<Self>) {
        if (self.buffer.selection(), self.buffer.is_reversed()) != (range.clone(), backward) {
            self.buffer.choose(range, backward);
            cx.notify();
        }
    }

    /// Shows the letters of a secret, or hides them again.
    pub fn reveal(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.buffer.reveal(shown);
        cx.notify();
    }

    /// Does what a key does in this field, wherever the focus is. Says whether the
    /// key meant anything here.
    ///
    /// GPUI hands characters to the field that had the focus when the window was
    /// last drawn. When one key both opens a field and belongs into it, that would
    /// be the wrong one, so whoever decides where keys go calls this instead.
    pub fn take_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let stroke = &event.keystroke;
        if let Some(edit) = edit_for(&stroke.key, stroke.modifiers) {
            self.apply(edit, window, cx);
            return true;
        }
        let held = stroke.modifiers;
        match &stroke.key_char {
            Some(text) if !held.control && !held.alt && !held.platform => {
                let before = self.buffer.clone();
                self.replace_text_in_range(None, text, window, cx);
                self.buffer != before
            }
            _ => false,
        }
    }

    /// Puts `text` in the place of what is selected, as if it were typed.
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, text, window, cx);
    }

    /// Draws the text in another colour, such as that of a failure.
    pub fn set_ink(&mut self, ink: Option<Hsla>, cx: &mut Context<Self>) {
        if self.ink != ink {
            self.ink = ink;
            cx.notify();
        }
    }

    /// Why nothing can be typed now, if it cannot. It can still be read, selected and
    /// copied.
    pub fn set_asleep(&mut self, asleep: Option<Reason>, cx: &mut Context<Self>) {
        if self.asleep != asleep {
            self.asleep = asleep;
            cx.notify();
        }
    }

    /// Whether it is on the screen. Nothing is typed into a text that nobody sees.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }

    /// Whether something can be typed now.
    fn takes_text(&self) -> bool {
        self.shown && self.asleep.is_none()
    }

    fn moved(&mut self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_selection_changed(&self.focus);
        cx.emit(TextFieldEvent::Moved);
        cx.notify();
    }

    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus);
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let Some(edit) = edit_for(&stroke.key, stroke.modifiers) else {
            return;
        };
        cx.stop_propagation();
        self.apply(edit, window, cx);
    }

    fn apply(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.buffer.selection();
        match edit {
            Edit::Left(step, extend) => {
                let collapse = step == Step::Letter && !extend && !selection.is_empty();
                let before = self.buffer.before(step);
                self.buffer
                    .place(if collapse { selection.start } else { before }, extend);
                self.moved(window, cx);
            }
            Edit::Right(step, extend) => {
                let collapse = step == Step::Letter && !extend && !selection.is_empty();
                let after = self.buffer.after(step);
                self.buffer
                    .place(if collapse { selection.end } else { after }, extend);
                self.moved(window, cx);
            }
            Edit::All => {
                self.buffer.select(0..usize::MAX);
                self.moved(window, cx);
            }
            Edit::Copy => self.copy(cx),
            _ if !self.takes_text() => {}
            Edit::Cut => {
                self.copy(cx);
                // Nothing of a secret reaches the clipboard, so it stays.
                if self.buffer.copy().is_some() && self.buffer.delete_to(0) {
                    self.changed(window, cx);
                }
            }
            Edit::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.buffer.insert(None, &text);
                    self.changed(window, cx);
                }
            }
            Edit::DeleteLeft(step) => {
                if self.buffer.delete_to(self.buffer.before(step)) {
                    self.changed(window, cx);
                }
            }
            Edit::DeleteRight(step) => {
                if self.buffer.delete_to(self.buffer.after(step)) {
                    self.changed(window, cx);
                }
            }
            Edit::Undo => {
                if self.buffer.undo() {
                    self.changed(window, cx);
                }
            }
            Edit::Redo => {
                if self.buffer.redo() {
                    self.changed(window, cx);
                }
            }
        }
    }

    fn copy(&self, cx: &App) {
        if let Some(text) = self.buffer.copy() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    /// What is selected with the mouse can be pasted with the middle button.
    fn offer_primary(&self, cx: &App) {
        if let Some(text) = self.buffer.copy() {
            cx.write_to_primary(ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        match &self.layout {
            Some((line, bounds)) if !self.buffer.text().is_empty() => {
                let x = position.x - bounds.left() + self.scroll;
                self.buffer.from_shown(line.closest_index_for_x(x))
            }
            _ => 0,
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Otherwise GPUI would focus the field on its own, and what stands around
        // it would report the same press once more.
        window.prevent_default();
        cx.stop_propagation();
        let at = self.offset_at(event.position);
        match event.click_count {
            1 => self.buffer.place(at, event.modifiers.shift),
            2 => self.buffer.select_word(at),
            _ => self.buffer.select(0..usize::MAX),
        }
        self.dragging = event.click_count == 1;
        if event.click_count > 1 {
            self.offer_primary(cx);
        }
        self.moved(window, cx);
        cx.emit(TextFieldEvent::Pressed);
    }

    fn middle_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        if !self.takes_text() || !self.focus.is_focused(window) {
            return;
        }
        if let Some(text) = cx.read_from_primary().and_then(|item| item.text()) {
            self.buffer.place(self.offset_at(event.position), false);
            self.buffer.insert(None, &text);
            self.changed(window, cx);
        }
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return self.drop_drag(cx);
        }
        let at = self.offset_at(event.position);
        if at != self.buffer.caret() {
            self.buffer.place(at, true);
            self.moved(window, cx);
        }
    }

    fn drop_drag(&mut self, cx: &App) {
        if std::mem::take(&mut self.dragging) {
            self.offer_primary(cx);
        }
    }
}

/// What a key does to the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edit {
    Left(Step, bool),
    Right(Step, bool),
    All,
    Copy,
    Cut,
    Paste,
    DeleteLeft(Step),
    DeleteRight(Step),
    Undo,
    Redo,
}

fn edit_for(key: &str, modifiers: Modifiers) -> Option<Edit> {
    let Modifiers {
        control,
        alt,
        shift,
        platform,
        ..
    } = modifiers;
    if alt || platform {
        return None;
    }
    let step = if control { Step::Word } else { Step::Letter };
    Some(match (key, control) {
        ("left", _) => Edit::Left(step, shift),
        ("right", _) => Edit::Right(step, shift),
        ("home", _) => Edit::Left(Step::Edge, shift),
        ("end", _) => Edit::Right(Step::Edge, shift),
        ("delete", false) if shift => Edit::Cut,
        ("backspace", _) => Edit::DeleteLeft(step),
        ("delete", _) => Edit::DeleteRight(step),
        ("insert", false) if shift => Edit::Paste,
        ("insert", true) => Edit::Copy,
        ("a", true) => Edit::All,
        ("c", true) => Edit::Copy,
        ("x", true) => Edit::Cut,
        ("v", true) => Edit::Paste,
        ("z", true) if shift => Edit::Redo,
        ("z", true) => Edit::Undo,
        ("y", true) => Edit::Redo,
        _ => return None,
    })
}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for TextField {
    /// GPUI cannot tell an input method that a field holds a password. Saying no
    /// here switches the method off; plain keys still arrive through
    /// [`EntityInputHandler::replace_text_in_range`].
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.takes_text() && !self.buffer.is_secret()
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.buffer.is_secret() {
            return None;
        }
        let range = self.buffer.from_utf16(range);
        *actual = Some(self.buffer.to_utf16(range.clone()));
        Some(self.buffer.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.to_utf16(self.buffer.selection()),
            reversed: self.buffer.is_reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.select(self.buffer.from_utf16(range));
        self.moved(window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.to_utf16(0..usize::MAX).end)
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        Some(self.buffer.to_utf16(self.buffer.marked()?))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.marked().is_some() {
            self.buffer.unmark();
            self.changed(window, cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI offers Tab as text when nobody used the key.
        if matches!(text, "\t" | "\r" | "\n") {
            return;
        }
        if self.takes_text() {
            let range = range.map(|range| self.buffer.from_utf16(range));
            self.buffer.insert(range, text);
            self.changed(window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Hyprland passes on what an input method sends after it was switched off.
        if self.takes_text() && !self.buffer.is_secret() {
            let range = range.map(|range| self.buffer.from_utf16(range));
            self.buffer.compose(range, text, selected);
            self.changed(window, cx);
        }
    }

    /// Where the input method puts its candidate window.
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, place) = self.layout.as_ref()?;
        let range = self.buffer.from_utf16(range);
        let x = |offset| {
            let x = place.left() + line.x_for_index(self.buffer.to_shown(offset)) - self.scroll;
            x.clamp(bounds.left(), bounds.right())
        };
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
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
        let at = self.offset_at(point);
        Some(self.buffer.to_utf16(at..at).start)
    }
}

impl Component for TextField {
    type Data = Self;
    const PURPOSE: &'static str = "A line of text that can be typed.";
    const SCENES: &'static [&'static str] = &[
        "text-at-rest",
        "text-selected",
        "text-composing",
        "text-secret",
        "text-long",
    ];

    fn describe(data: &Self) -> Described {
        let kind = Kind::Text {
            name: data.label.clone(),
            value: data.buffer.typed(),
        };
        Described::new(kind).asleep(data.asleep.clone())
    }
}

impl Render for TextField {
    #[expect(
        clippy::disallowed_methods,
        reason = "it has to know between which letters the hand is, and gets the keys that the \
                  engine leaves to a text"
    )]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = cx.weak_entity();
        // It has no place, so the caret stays where it is.
        let pressed = move |cx: &mut App| {
            let _ = field.update(cx, |_, cx| cx.emit(TextFieldEvent::Pressed));
        };
        let text = div()
            .id("text")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .min_w_0()
            .text(self.spec)
            .text_color(self.ink.unwrap_or_else(|| palette(cx).ink.into()))
            // What it hears it tells its owner, as `TextFieldEvent`.
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::middle_down))
            .child(Line(cx.entity()));
        Self::said(self).put_on_text(text, pressed)
    }
}

/// The text itself.
struct Line(Entity<TextField>);

struct Drawn {
    line: ShapedLine,
    selection: Option<Bounds<Pixels>>,
    caret: Option<Bounds<Pixels>>,
    /// Where the text begins; left of the field when it is scrolled.
    start: Pixels,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Drawn;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Drawn {
        let colours = palette(cx);
        let field = self.0.read(cx);
        let focused = field.focus.is_focused(window);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let empty = field.buffer.text().is_empty();

        let shown = |range: Range<usize>| {
            field.buffer.to_shown(range.start)..field.buffer.to_shown(range.end)
        };
        let marked = field.buffer.marked().filter(|_| focused);
        let marked = shown(marked.unwrap_or(0..0));
        let selected = shown(field.buffer.selection());
        let text: SharedString = if empty {
            field.placeholder.clone()
        } else {
            field.buffer.shown().into()
        };
        let mut cuts = vec![0, marked.start, marked.end, selected.start, selected.end];
        cuts.push(text.len());
        cuts.retain(|cut| *cut <= text.len());
        cuts.sort_unstable();
        let runs: Vec<_> = cuts
            .windows(2)
            .filter(|cut| cut[0] < cut[1])
            .map(|cut| TextRun {
                len: cut[1] - cut[0],
                font: style.font(),
                color: if empty {
                    colours.ink_faint.into()
                } else if focused && selected.contains(&cut[0]) {
                    colours.on_selection.into()
                } else {
                    style.color
                },
                background_color: None,
                underline: marked.contains(&cut[0]).then_some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                }),
                strikethrough: None,
            })
            .collect();
        let line = window
            .text_system()
            .shape_line(text, font_size, &runs, None);

        let caret = if empty {
            px(0.)
        } else {
            line.x_for_index(field.buffer.to_shown(field.buffer.caret()))
        };
        let width = if empty { px(0.) } else { line.width() };
        let room = (bounds.size.width - CARET).max(px(0.));
        // Show the caret, and leave no gap at the end after a deletion.
        let scroll = field
            .scroll
            .min((width - room).max(px(0.)))
            .min(caret)
            .max(caret - room);
        // An untouched field shows its beginning.
        let scroll = if focused { scroll } else { px(0.) };
        let start = bounds.left() - scroll
            + if field.centred {
                let width = if empty { line.width() } else { width };
                ((room - width) / 2.).max(px(0.))
            } else {
                px(0.)
            };
        let selection = (focused && !empty && !selected.is_empty()).then(|| {
            Bounds::from_corners(
                point(start + line.x_for_index(selected.start), bounds.top()),
                point(start + line.x_for_index(selected.end), bounds.bottom()),
            )
        });
        let caret = (focused && field.takes_text()).then(|| {
            Bounds::new(
                point(start + caret, bounds.top()),
                size(CARET, bounds.size.height),
            )
        });
        self.0.update(cx, |field, _| {
            if field.was_focused && !focused {
                field.buffer.unmark();
                field.dragging = false;
            }
            field.was_focused = focused;
            field.scroll = scroll;
            let mut place = bounds;
            place.origin.x = start + scroll;
            field.layout = Some((line.clone(), place));
        });
        Drawn {
            line,
            selection,
            caret,
            start,
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "letters come from here, and the hand may select beyond the edge"
    )]
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        drawn: &mut Drawn,
        window: &mut Window,
        cx: &mut App,
    ) {
        let colours = palette(cx);
        let (focus, dragging) = {
            let field = self.0.read(cx);
            (field.focus.clone(), field.dragging)
        };
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        if dragging {
            // Listened to on the whole window: a drag goes on outside the field.
            let field = self.0.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                field.update(cx, |field, cx| {
                    if field.dragging {
                        field.drag(event, window, cx);
                    }
                });
            });
            let field = self.0.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, _, _, cx| {
                if event.button == MouseButton::Left {
                    field.update(cx, |field, cx| field.drop_drag(cx));
                }
            });
        }
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            if let Some(selection) = drawn.selection {
                window.paint_quad(fill(selection, colours.selection));
            }
            let origin = point(drawn.start, bounds.top());
            let height = window.line_height();
            // Fails only if a glyph cannot be drawn; the rest is still shown.
            let _ = drawn
                .line
                .paint(origin, height, TextAlign::Left, None, window, cx);
            if let Some(caret) = drawn.caret {
                window.paint_quad(fill(caret, colours.accent));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext, VisualTestContext};

    use super::*;
    use crate::because;

    struct Holder {
        field: Entity<TextField>,
        events: Vec<TextFieldEvent>,
    }

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().p(px(10.)).w(px(120.)).child(self.field.clone())
        }
    }

    fn show(
        cx: &mut TestAppContext,
        build: impl FnOnce(TextField) -> TextField,
    ) -> (Entity<Holder>, Entity<TextField>, &mut VisualTestContext) {
        let (holder, cx) = cx.add_window_view(|window, cx| {
            let field = cx.new(|cx| build(TextField::new(cx)));
            window.focus(&field.focus_handle(cx), cx);
            cx.subscribe(&field, |holder: &mut Holder, _, event, _| {
                holder.events.push(*event);
            })
            .detach();
            Holder {
                field,
                events: Vec::new(),
            }
        });
        // Focus is only lost or won in an active window.
        cx.update(|window, _| window.activate_window());
        let field = holder.read_with(cx, |holder, _| holder.field.clone());
        cx.run_until_parked();
        (holder, field, cx)
    }

    fn text(field: &Entity<TextField>, cx: &VisualTestContext) -> String {
        field.read_with(cx, |field, _| field.text().to_owned())
    }

    #[gpui::test]
    fn keys_edit_the_text(cx: &mut TestAppContext) {
        let (_, field, cx) = show(cx, |field| field);
        cx.simulate_input("hello world");
        cx.simulate_keystrokes("ctrl-shift-left ctrl-x home ctrl-v");
        assert_eq!(text(&field, cx), "worldhello ");
        cx.simulate_keystrokes("ctrl-z ctrl-z");
        assert_eq!(text(&field, cx), "hello world");
        cx.simulate_keystrokes("ctrl-y end ctrl-backspace");
        assert_eq!(text(&field, cx), "");
    }

    #[gpui::test]
    fn other_keys_pass_by(cx: &mut TestAppContext) {
        let (_, field, cx) = show(cx, |field| field);
        let passed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = passed.clone();
        cx.update(|_, cx| {
            cx.observe_keystrokes(move |event, _, _| {
                seen.borrow_mut().push(event.keystroke.key.clone());
            })
            .detach();
        });
        cx.simulate_keystrokes("enter escape tab up down alt-left");
        assert_eq!(text(&field, cx), "");
        assert_eq!(
            *passed.borrow(),
            ["enter", "escape", "tab", "up", "down", "left"]
        );
    }

    #[gpui::test]
    fn a_secret_stays_in_the_field(cx: &mut TestAppContext) {
        let (_, field, cx) = show(cx, TextField::secret);
        cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
        cx.simulate_input("s3cret");
        cx.simulate_keystrokes("ctrl-a ctrl-c ctrl-x ctrl-insert shift-delete");
        assert_eq!(text(&field, cx), "s3cret");
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(clipboard.as_deref(), Some("before"));
        cx.update(|window, cx| {
            field.update(cx, |field, cx| {
                assert!(!field.accepts_text_input(window, cx));
                assert_eq!(field.text_for_range(0..9, &mut None, window, cx), None);
                field.replace_and_mark_text_in_range(None, "x", None, window, cx);
            });
        });
        cx.simulate_keystrokes("ctrl-v");
        assert_eq!(text(&field, cx), "before", "pasting a password is allowed");
    }

    #[gpui::test]
    fn an_input_method_composes(cx: &mut TestAppContext) {
        let (holder, field, cx) = show(cx, |field| field);
        cx.update(|window, cx| {
            field.update(cx, |field, cx| {
                field.replace_and_mark_text_in_range(None, "にほん", Some(3..3), window, cx);
                assert_eq!(field.marked_text_range(window, cx), Some(0..3));
                field.replace_text_in_range(None, "日本", window, cx);
                assert_eq!(field.marked_text_range(window, cx), None);
            });
        });
        assert_eq!(text(&field, cx), "日本");
        let events = holder.read_with(cx, |holder, _| holder.events.clone());
        assert_eq!(events, [TextFieldEvent::Changed; 2]);
    }

    #[gpui::test]
    fn leaving_keeps_what_was_composed(cx: &mut TestAppContext) {
        let (_, field, cx) = show(cx, |field| field);
        cx.update(|window, cx| {
            field.update(cx, |field, cx| {
                field.replace_and_mark_text_in_range(None, "ab", None, window, cx);
            });
            window.blur(cx);
        });
        cx.run_until_parked();
        field.read_with(cx, |field, _| {
            assert_eq!((field.text(), field.buffer().marked()), ("ab", None));
        });
    }

    #[gpui::test]
    fn the_mouse_selects_but_does_not_focus(cx: &mut TestAppContext) {
        let (holder, field, cx) = show(cx, |field| field);
        cx.simulate_input("abcdef");
        cx.update(|window, cx| window.blur(cx));
        let bounds = field.read_with(cx, |field, _| field.layout.as_ref().unwrap().1);
        let start = bounds.origin + point(px(0.), px(5.));
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        // Far outside the field and the window.
        let end = start + point(px(900.), px(300.));
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        field.read_with(cx, |field, _| {
            assert_eq!(field.buffer().selection(), 0..6);
        });
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        assert!(!field.read_with(cx, |field, _| field.dragging));
        assert!(!cx.update(|window, cx| field.focus_handle(cx).is_focused(window)));
        let primary = cx.update(|_, cx| cx.read_from_primary().and_then(|item| item.text()));
        assert_eq!(primary.as_deref(), Some("abcdef"));
        let events = holder.read_with(cx, |holder, _| holder.events.clone());
        assert!(events.contains(&TextFieldEvent::Pressed));
    }

    #[gpui::test]
    fn long_text_follows_the_caret_and_closes_the_gap(cx: &mut TestAppContext) {
        let (_, field, cx) = show(cx, |field| field);
        let scroll = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            field.read_with(cx, |field, _| field.scroll)
        };
        cx.simulate_input(&"wide ".repeat(20));
        let end = scroll(cx);
        assert!(end > px(0.));
        cx.simulate_keystrokes("home");
        assert_eq!(scroll(cx), px(0.));
        cx.simulate_keystrokes("end");
        assert_eq!(scroll(cx), end);
        cx.simulate_keystrokes("backspace backspace backspace");
        assert!(scroll(cx) < end);
        cx.simulate_keystrokes("ctrl-a backspace");
        assert_eq!(scroll(cx), px(0.));
    }

    #[gpui::test]
    fn a_field_that_sleeps_can_be_copied_only(cx: &mut TestAppContext) {
        let (_, field, cx) = show(cx, |field| field);
        cx.update(|_, cx| {
            field.update(cx, |field, cx| {
                field.set_text("fixed", cx);
                field.set_asleep(Some(because!("Not now").into()), cx);
            });
        });
        cx.simulate_input("x");
        cx.simulate_keystrokes("ctrl-a ctrl-x backspace ctrl-v");
        assert_eq!(text(&field, cx), "fixed");
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(clipboard, None);
        cx.simulate_keystrokes("ctrl-c");
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(clipboard.as_deref(), Some("fixed"));
    }
}
