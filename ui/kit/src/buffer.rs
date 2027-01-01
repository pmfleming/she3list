//! The text of a single-line field: plain data, no input rules.
//!
//! All offsets are UTF-8 byte offsets and always lie between characters. Offsets
//! that come from outside are moved to the nearest earlier such place.
//!
//! No component: it holds the text of a text field, without a window.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

use crate::declare::Typed;

/// What a secret shows for each letter.
pub(crate) const DOT: &str = "•";
const HISTORY: usize = 100;

/// How far a movement or deletion reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// One letter as a reader sees it, whatever it is made of.
    Letter,
    /// To the edge of the word.
    Word,
    /// To the start or end of the text.
    Edge,
}

/// Text, selection, composition and history.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Buffer {
    text: String,
    anchor: usize,
    head: usize,
    marked: Option<Range<usize>>,
    secret: bool,
    revealed: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Whether the next typed letter joins the last undo step.
    typing: bool,
}

/// A secret is never written to a log by accident.
impl std::fmt::Debug for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("Buffer");
        if !self.secret {
            out.field("text", &self.text);
        }
        out.field("secret", &self.secret)
            .field("selection", &(self.anchor..self.head))
            .field("marked", &self.marked)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: String,
    anchor: usize,
    head: usize,
}

impl Buffer {
    /// An empty buffer. A `secret` one keeps no history, shows dots and gives
    /// away neither its words nor its text.
    pub fn new(secret: bool) -> Self {
        Self {
            secret,
            ..Self::default()
        }
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether this holds a secret.
    pub fn is_secret(&self) -> bool {
        self.secret
    }

    /// The caret; the end of the selection that moves.
    pub fn caret(&self) -> usize {
        self.head
    }

    /// The selected part, empty when nothing is selected.
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// Whether the caret is at the start of the selection.
    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }

    /// The part an input method is still composing.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// The selected text, for the clipboard. Never of a secret.
    pub fn copy(&self) -> Option<&str> {
        let selection = self.selection();
        (!self.secret && !selection.is_empty()).then(|| &self.text[selection])
    }

    /// Replaces everything from outside, such as a new value from a daemon.
    /// The caret keeps its place as far as the new text allows.
    pub fn set_text(&mut self, text: &str) {
        let text = single_line(text);
        if text == self.text {
            return;
        }
        self.text = text;
        self.anchor = self.floor(self.anchor);
        self.head = self.floor(self.head);
        self.marked = None;
        self.undo.clear();
        self.redo.clear();
        self.typing = false;
    }

    /// Where a movement to the left ends.
    pub fn before(&self, step: Step) -> usize {
        let left = &self.text[..self.head];
        match step {
            Step::Letter => left.grapheme_indices(true).next_back().map_or(0, |it| it.0),
            Step::Word if !self.secret => {
                left.unicode_word_indices().next_back().map_or(0, |it| it.0)
            }
            Step::Word | Step::Edge => 0,
        }
    }

    /// Where a movement to the right ends.
    pub fn after(&self, step: Step) -> usize {
        let right = &self.text[self.head..];
        let length = match step {
            Step::Letter => right.graphemes(true).next().map_or(0, str::len),
            Step::Word if !self.secret => {
                let word = right.unicode_word_indices().next();
                word.map_or(right.len(), |(at, word)| at + word.len())
            }
            Step::Word | Step::Edge => right.len(),
        };
        self.head + length
    }

    /// Moves the caret; `extend` keeps the other end of the selection.
    pub fn place(&mut self, offset: usize, extend: bool) {
        self.head = self.floor(offset);
        if !extend {
            self.anchor = self.head;
        }
        self.typing = false;
    }

    /// Selects a range, leaving the caret at its end.
    pub fn select(&mut self, range: Range<usize>) {
        self.place(range.start, false);
        self.place(range.end, true);
    }

    /// Selects a range; with `backward` the caret is at its start.
    pub fn choose(&mut self, range: Range<usize>, backward: bool) {
        let (anchor, head) = if backward {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        self.place(anchor, false);
        self.place(head, true);
    }

    /// Shows a secret, or hides it again. It stays a secret for the clipboard and
    /// the history.
    pub fn reveal(&mut self, shown: bool) {
        self.revealed = shown;
    }

    /// Whether the letters are dots now.
    pub fn is_hidden(&self) -> bool {
        self.secret && !self.revealed
    }

    /// Selects the word, or the space between words, around `offset`.
    pub fn select_word(&mut self, offset: usize) {
        let offset = self.floor(offset);
        if self.secret {
            return self.select(0..self.text.len());
        }
        let words = self.text.split_word_bound_indices();
        let word = words
            .map(|(at, word)| at..at + word.len())
            .rfind(|word| word.start <= offset);
        self.select(word.unwrap_or(0..0));
    }

    /// Replaces `range`, or else the composition, or else the selection.
    pub fn insert(&mut self, range: Option<Range<usize>>, new: &str) {
        let new = single_line(new);
        let before = self.snapshot();
        let composing = self.marked.is_some();
        let letter = new.graphemes(true).count() == 1 && !new.trim().is_empty();
        let joined = letter && self.typing && self.selection().is_empty() && range.is_none();
        let at = self.replace(range, &new);
        self.place(at.end, false);
        // A composition was recorded when it began.
        if !composing && !joined {
            self.record(before);
        }
        self.typing = letter;
    }

    /// Shows text an input method has not committed yet. `caret` is relative to
    /// it, in UTF-16 units.
    pub fn compose(&mut self, range: Option<Range<usize>>, new: &str, caret: Option<Range<usize>>) {
        let new = single_line(new);
        let before = self.snapshot();
        let composing = self.marked.is_some();
        let at = self.replace(range, &new);
        let caret = caret.map_or(at.end..at.end, |caret| {
            at.start + utf8_offset(&new, caret.start)..at.start + utf8_offset(&new, caret.end)
        });
        self.select(caret);
        if !new.is_empty() {
            self.marked = Some(at);
        }
        if !composing {
            self.record(before);
        }
    }

    /// Keeps composed text as if it had been typed.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// Deletes the selection, or up to `to` when nothing is selected.
    /// Says whether anything changed.
    pub fn delete_to(&mut self, to: usize) -> bool {
        let to = self.floor(to);
        let range = match self.selection() {
            selection if selection.is_empty() => to.min(self.head)..to.max(self.head),
            selection => selection,
        };
        if range.is_empty() {
            return false;
        }
        self.insert(Some(range), "");
        true
    }

    /// Takes back the last change.
    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    /// Repeats what [`Buffer::undo`] took back.
    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(snapshot);
        true
    }

    /// What may be told of it.
    pub fn typed(&self) -> Typed {
        if self.secret {
            Typed::secret(&self.text)
        } else {
            Typed::Text(self.text.clone().into())
        }
    }

    /// What is drawn: the text, or a dot per letter.
    pub fn shown(&self) -> String {
        if self.is_hidden() {
            DOT.repeat(self.text.graphemes(true).count())
        } else {
            self.text.clone()
        }
    }

    /// The place in [`Buffer::shown`] of an offset in the text.
    pub fn to_shown(&self, offset: usize) -> usize {
        let offset = self.floor(offset);
        if self.is_hidden() {
            self.text[..offset].graphemes(true).count() * DOT.len()
        } else {
            offset
        }
    }

    /// The nearest edge of a letter for an offset in [`Buffer::shown`].
    pub fn from_shown(&self, shown: usize) -> usize {
        if self.is_hidden() {
            let letter = shown / DOT.len();
            let mut letters = self.text.grapheme_indices(true);
            return letters.nth(letter).map_or(self.text.len(), |it| it.0);
        }
        let shown = self.floor(shown);
        let mut letters = self.text.grapheme_indices(true);
        let inside = letters.find(|(at, letter)| (*at..at + letter.len()).contains(&shown));
        match inside {
            Some((at, letter)) if shown - at > letter.len() / 2 => at + letter.len(),
            Some((at, _)) => at,
            None => self.text.len(),
        }
    }

    /// Offsets as input methods count them.
    pub fn to_utf16(&self, range: Range<usize>) -> Range<usize> {
        let units = |offset: usize| self.text[..self.floor(offset)].encode_utf16().count();
        units(range.start)..units(range.end)
    }

    /// The reverse of [`Buffer::to_utf16`], kept inside the text.
    pub fn from_utf16(&self, range: Range<usize>) -> Range<usize> {
        let start = utf8_offset(&self.text, range.start);
        start..utf8_offset(&self.text, range.end).max(start)
    }

    fn floor(&self, offset: usize) -> usize {
        self.text.floor_char_boundary(offset)
    }

    fn replace(&mut self, range: Option<Range<usize>>, new: &str) -> Range<usize> {
        let range = range
            .map(|range| self.floor(range.start)..self.floor(range.end))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let range = range.start..range.end.max(range.start);
        self.text.replace_range(range.clone(), new);
        self.marked = None;
        range.start..range.start + new.len()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: if self.secret {
                String::new()
            } else {
                self.text.clone()
            },
            anchor: self.anchor,
            head: self.head,
        }
    }

    fn record(&mut self, before: Snapshot) {
        if self.secret || before.text == self.text {
            return;
        }
        if self.undo.len() == HISTORY {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.text = snapshot.text;
        self.anchor = snapshot.anchor;
        self.head = snapshot.head;
        self.marked = None;
        self.typing = false;
    }
}

/// A field has one line, so line breaks become spaces; other control characters
/// cannot be seen and are dropped.
fn single_line(text: &str) -> String {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    let text = text.replace("\r\n", " ");
    let spaced = text.chars().map(|ch| match ch {
        '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
        ch => ch,
    });
    spaced.filter(|ch| !ch.is_control()).collect()
}

/// The byte offset of UTF-16 offset `units`, inside the text and never inside a
/// character.
fn utf8_offset(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, ch) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += ch.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn buffer(text: &str) -> Buffer {
        let mut buffer = Buffer::default();
        buffer.insert(None, text);
        buffer
    }

    #[test]
    fn the_caret_moves_by_whole_letters() {
        let mut b = buffer("a👩‍👩‍👧é");
        b.place(b.before(Step::Letter), false);
        b.place(b.before(Step::Letter), false);
        assert_eq!(b.caret(), 1);
        assert_eq!(b.after(Step::Letter), "a👩‍👩‍👧".len());
    }

    #[test]
    fn a_composition_is_replaced_then_committed_and_undone_as_one() {
        let mut b = buffer("ab");
        b.place(1, false);
        b.compose(None, "に", Some(1..1));
        b.compose(None, "にほん", Some(3..3));
        assert_eq!((b.text(), b.marked()), ("aにほんb", Some(1..10)));
        b.insert(None, "日本");
        assert_eq!((b.text(), b.marked(), b.caret()), ("a日本b", None, 7));
        assert!(b.undo());
        assert_eq!((b.text(), b.caret()), ("ab", 1));
        assert!(b.redo());
        assert_eq!(b.text(), "a日本b");
    }

    #[test]
    fn a_cancelled_composition_leaves_the_text() {
        let mut b = buffer("ab");
        b.compose(None, "に", None);
        b.compose(None, "", None);
        assert_eq!((b.text(), b.marked()), ("ab", None));
    }

    #[test]
    fn a_word_typed_is_one_undo_step() {
        let mut b = Buffer::default();
        for letter in ["o", "n", "e", " ", "t", "w", "o"] {
            b.insert(None, letter);
        }
        b.undo();
        assert_eq!(b.text(), "one ");
        b.undo();
        b.undo();
        assert_eq!(b.text(), "");
        assert!(!b.undo());
    }

    #[test]
    fn a_secret_keeps_and_shows_nothing() {
        let mut b = Buffer::new(true);
        b.insert(None, "two words");
        assert_eq!(b.shown(), "•••••••••");
        assert_eq!((b.before(Step::Word), b.before(Step::Letter)), (0, 8));
        b.select_word(1);
        assert_eq!((b.selection(), b.copy()), (0..9, None));
        assert!(!b.undo());
        assert!(!format!("{b:?}{:?}", b.undo).contains("two"));
    }

    #[test]
    fn pasted_lines_become_one() {
        assert_eq!(single_line("a\r\nb\tc\u{7}\n"), "a b c");
    }

    #[test]
    fn double_press_at_the_end_takes_the_last_word() {
        let mut b = buffer("one two");
        b.select_word(7);
        assert_eq!(b.copy(), Some("two"));
    }

    #[derive(Debug, Clone)]
    enum Act {
        Insert(Option<Range<usize>>, String),
        Compose(String, Option<Range<usize>>),
        Unmark,
        Place(usize, bool),
        Delete(Step),
        Word(usize),
        Undo,
        Redo,
        Set(String),
    }

    fn act() -> impl Strategy<Value = Act> {
        let text = "[a é👩‍👧\u{301}に\n]{0,4}";
        let range = (0..40usize, 0..40usize).prop_map(|(a, b)| a..b);
        let step = prop_oneof![Just(Step::Letter), Just(Step::Word), Just(Step::Edge)];
        prop_oneof![
            (proptest::option::of(range.clone()), text).prop_map(|(r, t)| Act::Insert(r, t)),
            (text, proptest::option::of(range)).prop_map(|(t, r)| Act::Compose(t, r)),
            Just(Act::Unmark),
            (0..40usize, any::<bool>()).prop_map(|(at, extend)| Act::Place(at, extend)),
            step.prop_map(Act::Delete),
            (0..40usize).prop_map(Act::Word),
            Just(Act::Undo),
            Just(Act::Redo),
            text.prop_map(Act::Set),
        ]
    }

    proptest! {
        /// Whatever arrives, in whatever order, every offset stays between two
        /// characters and the text stays one line.
        #[test]
        fn offsets_always_stay_valid(
            secret: bool,
            acts in proptest::collection::vec(act(), 0..30),
        ) {
            let mut b = Buffer::new(secret);
            for act in acts {
                match act {
                    Act::Insert(range, text) => b.insert(range, &text),
                    Act::Compose(text, caret) => b.compose(None, &text, caret),
                    Act::Unmark => b.unmark(),
                    Act::Place(at, extend) => b.place(at, extend),
                    Act::Delete(step) => { b.delete_to(b.before(step)); }
                    Act::Word(at) => b.select_word(at),
                    Act::Undo => { b.undo(); }
                    Act::Redo => { b.redo(); }
                    Act::Set(text) => b.set_text(&text),
                }
                let ends = [Some(b.selection()), b.marked()];
                for range in ends.into_iter().flatten() {
                    prop_assert!(b.text().get(range.clone()).is_some(), "{range:?} in {b:?}");
                    prop_assert_eq!(b.from_utf16(b.to_utf16(range.clone())), range.clone());
                    prop_assert!(b.shown().get(b.to_shown(range.start)..b.to_shown(range.end)).is_some());
                }
                prop_assert!(!b.text().contains(['\n', '\r']));
                prop_assert!(b.undo.len() <= HISTORY);
            }
        }

        /// Undoing everything gives the first text back, redoing all the last.
        #[test]
        fn undo_and_redo_are_inverses(texts in proptest::collection::vec("[a-c ]{1,3}", 1..20)) {
            let mut b = Buffer::default();
            for text in &texts {
                b.insert(None, text);
            }
            let last = b.text().to_owned();
            while b.undo() {}
            prop_assert_eq!(b.text(), "");
            while b.redo() {}
            prop_assert_eq!(b.text(), last);
        }
    }
}
