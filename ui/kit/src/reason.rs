//! Why something cannot be used now.
//!
//! A reason is made in one way: from a [`Because`], a sentence that is written out in the
//! source with `{}` where a name goes. [`because!`](crate::because) reads it while the
//! program is compiled, so a sentence that is too long, or has a place that does not stand
//! alone, does not compile, and neither does one that gets too few names. What sleeps holds
//! a [`Reason`], so nothing can sleep without one.
//!
//! What can only be known while the program runs, such as a name that is empty, is no
//! reason to stop a shell. Such a reason is drawn, and its [`Origin`] says that it is none.
//!
//! The compiler counts only the sentence of `because!`. Other words for it, see
//! [`Reason::in_words`], and a reason inside another one, see [`Reason::within`], are counted
//! where they are made, while the program runs: one that is too long has the [`Fault::Long`].
//! Nobody stops there. `frame::unsaid::nothing_unsaid` finds it, in a test that has the thing
//! that sleeps on the screen or in its panel, and a running shell logs it.
//!
//! A name counts as one word, however long it is: names are given by people. So a whole
//! sentence that is filled in as a name is counted as one, and nothing finds that. A reason
//! goes into another sentence with [`Reason::within`], which counts all of both.
//!
//! No component: it holds why something sleeps.

use std::fmt;

use gpui::SharedString;

/// So many words a reason has at most. A name that is filled in counts as one.
pub const MOST: usize = 8;

/// What a sentence is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Shape {
    /// Its words, each `{}` among them.
    words: usize,
    /// How many of them are `{}`.
    places: usize,
    /// A `{}` stands in a word, or a bracket by itself.
    broken: bool,
}

/// A letter or a digit of any language. GPUI's font has no others that are signs.
const fn is_letter(letter: char) -> bool {
    match letter {
        '\0'..='\x7f' => letter.is_ascii_alphanumeric(),
        'ª' | 'µ' | 'º' | '²' | '³' | '¹' | '¼'..='¾' => true,
        '\u{80}'..='\u{bf}' | '×' | '÷' => false,
        // Points, dashes, arrows, lines and pictures.
        '\u{2000}'..='\u{2bff}' | '\u{3000}'..='\u{303f}' | '\u{fe00}'..='\u{fe6f}' => false,
        '\u{feff}' | '\u{fffc}'..='\u{fffd}' => false,
        letter => !letter.is_whitespace(),
    }
}

/// The character that begins at `at`, and how long it is.
const fn letter_at(bytes: &[u8], at: usize) -> (char, usize) {
    let (first, long) = match bytes[at] {
        byte @ 0..0x80 => (byte as u32, 1),
        byte @ 0x80..0xe0 => (byte as u32 & 0x1f, 2),
        byte @ 0xe0..0xf0 => (byte as u32 & 0x0f, 3),
        byte => (byte as u32 & 0x07, 4),
    };
    let (mut code, mut next) = (first, 1);
    while next < long {
        code = code << 6 | bytes[at + next] as u32 & 0x3f;
        next += 1;
    }
    match char::from_u32(code) {
        Some(letter) => (letter, long),
        None => (char::REPLACEMENT_CHARACTER, long),
    }
}

/// Counts. White space of any kind ends a word, and so does a sign in the middle of one: in
/// "now/later" are two, and in "far-off" as well. Not an apostrophe, and not a sign between two
/// digits.
const fn shape(sentence: &str) -> Shape {
    let bytes = sentence.as_bytes();
    let (mut shape, mut at) = (
        Shape {
            words: 0,
            places: 0,
            broken: false,
        },
        0,
    );
    // Of what stands between two white spaces: has it letters, has it a place.
    let (mut letters, mut place) = (false, false);
    // The character before belongs to a word; it is a digit; a sign came after that digit.
    let (mut within, mut digit, mut after_digit) = (false, false, false);
    while at < bytes.len() {
        let (letter, long) = letter_at(bytes, at);
        at += long;
        if letter == '{' {
            let whole = at < bytes.len() && bytes[at] == b'}';
            shape.broken |= !whole || letters || place;
            if whole {
                at += 1;
                shape.places += 1;
                shape.words += 1;
                place = true;
            }
            (within, digit, after_digit) = (false, false, false);
        } else if letter.is_whitespace() {
            (letters, place) = (false, false);
            (within, digit, after_digit) = (false, false, false);
        } else if is_letter(letter) {
            let is_digit = letter.is_ascii_digit();
            if !within && !(after_digit && is_digit) {
                shape.words += 1;
            }
            shape.broken |= place;
            letters = true;
            (within, digit, after_digit) = (true, is_digit, false);
        } else {
            shape.broken |= letter == '}';
            let joins = matches!(letter, '\'' | '’');
            (within, after_digit) = (within && joins, digit && !joins);
            digit = false;
        }
    }
    shape
}

/// How many words a sentence has. A `{}` is one, and a sign that stands alone is none.
pub const fn words(sentence: &str) -> usize {
    shape(sentence).words
}

/// How many `{}` a sentence has. For [`because!`](crate::because).
#[doc(hidden)]
pub const fn places(sentence: &str) -> usize {
    shape(sentence).places
}

/// A sentence that says why something cannot be used now, before its `NAMES` names are
/// filled in. [`because!`](crate::because) makes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Because<const NAMES: usize = 0>(&'static str);

impl<const NAMES: usize> Because<NAMES> {
    /// For [`because!`](crate::because), which calls it while the program is compiled.
    #[doc(hidden)]
    pub const fn read_by_the_macro(sentence: &'static str) -> Self {
        let Shape {
            words,
            places,
            broken,
        } = shape(sentence);
        assert!(
            !broken && places == NAMES,
            "a `{{}}` stands alone, with white space around it: say \"Wait: {{}}\", not \"Wait({{}})\""
        );
        assert!(
            words > places,
            "a reason has words of its own, not only names"
        );
        assert!(
            words <= MOST,
            "why something sleeps is said in at most 8 words: say it shorter"
        );
        Self(sentence)
    }

    /// The sentence with its `{}`.
    pub const fn sentence(self) -> &'static str {
        self.0
    }

    /// How many words it has. A name counts as one.
    pub const fn words(self) -> usize {
        words(self.0)
    }
}

/// A sentence that says why something cannot be used now. With more than 8 words it does
/// not compile:
///
/// ```compile_fail
/// kit::because!("This one has nine words and one too many");
/// ```
///
/// A name that is filled in later counts as one word, whatever it is, and stands alone:
///
/// ```
/// let because = kit::because!("{} is not joined");
/// assert_eq!(because.words(), 4);
/// ```
///
/// ```compile_fail
/// kit::because!("Wait({})");
/// ```
///
/// Names alone say nothing:
///
/// ```compile_fail
/// kit::because!("{} {}");
/// ```
///
/// It is not made into a reason without its names:
///
/// ```compile_fail
/// kit::reason::Reason::new(kit::because!("{} is not joined"), []);
/// ```
#[macro_export]
macro_rules! because {
    ($sentence:literal) => {{
        const SENTENCE: &str = $sentence;
        const NAMES: usize = $crate::reason::places(SENTENCE);
        #[allow(clippy::disallowed_methods, reason = "this is where it is called")]
        const BECAUSE: $crate::reason::Because<NAMES> =
            $crate::reason::Because::read_by_the_macro(SENTENCE);
        BECAUSE
    }};
}

/// Something that is filled into a sentence: a name, a number or a time. It counts as one word.
/// The text of a [`Reason`] is none, also not as a `String`: see [`Reason::within`].
pub trait Name {
    /// As it is said.
    fn name(&self) -> &str;
}

impl Name for &str {
    fn name(&self) -> &str {
        self
    }
}

impl Name for String {
    fn name(&self) -> &str {
        self
    }
}

/// Who says why something sleeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// The panel, or whoever else made the thing.
    Given,
    /// The engine itself, in the sentence that it answers a press with.
    Engine,
    /// Nobody. What is drawn stands in for the reason that is missing.
    Missing(Fault),
}

/// What is wrong with a reason that is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fault {
    /// It was not given.
    Untold,
    /// The sentence that was given was not made to be a reason.
    Plain,
    /// It has so many words.
    Long(usize),
    /// A name in it is empty.
    Nameless,
    /// It is said in other words, which do not have the same places for names.
    Places,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Untold => write!(f, "it has no reason"),
            Self::Plain => write!(f, "its reason was not made with `because!`"),
            Self::Long(words) => write!(f, "its reason has {words} words and may have {MOST}"),
            Self::Nameless => write!(f, "a name in its reason is empty"),
            Self::Places => write!(f, "the other words of its reason have other places"),
        }
    }
}

/// Why something cannot be used now, as it is said.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reason {
    text: SharedString,
    words: usize,
    /// It begins with a name, whose first letter stays as it is.
    named: bool,
    origin: Origin,
}

impl Reason {
    /// The sentence with these names in place of its `{}`.
    pub fn new<const NAMES: usize>(because: Because<NAMES>, names: [&dyn Name; NAMES]) -> Self {
        Self::in_words(because, because.sentence(), names)
    }

    /// The same, but said in these words. A picture of the same panel in other words can be
    /// compared with it that way. They are counted too.
    pub fn in_words<const NAMES: usize>(
        because: Because<NAMES>,
        words: &str,
        names: [&dyn Name; NAMES],
    ) -> Self {
        let names = names.map(|it| it.name());
        let shape = shape(words);
        let fault = if shape.broken || shape.places != because_places(because) {
            Some(Fault::Places)
        } else if names.iter().any(|it| it.trim().is_empty()) {
            Some(Fault::Nameless)
        } else if shape.words > MOST {
            Some(Fault::Long(shape.words))
        } else {
            None
        };
        Self {
            text: fill(words, &names).into(),
            words: shape.words,
            named: words.starts_with('{'),
            origin: fault.map_or(Origin::Given, Origin::Missing),
        }
    }

    /// What the engine says by itself. For `ui/frame`, which alone knows its sentences.
    pub fn of_the_engine(sentence: &str, names: &[&str]) -> Self {
        let shape = shape(sentence);
        Self {
            text: fill(sentence, names).into(),
            words: shape.words,
            named: sentence.starts_with('{'),
            origin: match shape.words {
                0..=MOST => Origin::Engine,
                words => Origin::Missing(Fault::Long(words)),
            },
        }
    }

    /// What is drawn where a reason is missing. `text` stands in for it.
    pub fn missing(text: impl Into<SharedString>, fault: Fault) -> Self {
        let text = text.into();
        Self {
            words: words(&text),
            text,
            named: false,
            origin: Origin::Missing(fault),
        }
    }

    /// This reason inside another sentence. All words of both count.
    #[must_use]
    pub fn within(self, because: Because<1>) -> Self {
        self.within_words(because, because.sentence())
    }

    /// The same in other words, see [`Reason::in_words`].
    #[must_use]
    pub fn within_words(self, because: Because<1>, words: &str) -> Self {
        let inner = if self.named || words.starts_with('{') {
            self.text.to_string()
        } else {
            let mut letters = self.text.chars();
            let first = letters.next().into_iter().flat_map(char::to_lowercase);
            first.chain(letters).collect()
        };
        let outer = Self::in_words(because, words, [&inner]);
        let count = outer.words.saturating_sub(1) + self.words;
        Self {
            words: count,
            named: self.named && outer.named,
            origin: match (self.origin, outer.origin) {
                (origin @ Origin::Missing(_), _) | (_, origin @ Origin::Missing(_)) => origin,
                _ if count > MOST => Origin::Missing(Fault::Long(count)),
                (origin, _) => origin,
            },
            ..outer
        }
    }

    /// The sentence.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// How many words it has. A name counts as one.
    pub fn words(&self) -> usize {
        self.words
    }

    /// Who says it.
    pub fn origin(&self) -> Origin {
        self.origin
    }

    /// What is wrong with it, if it stands in for a reason that is missing.
    pub fn fault(&self) -> Option<Fault> {
        match self.origin {
            Origin::Missing(fault) => Some(fault),
            Origin::Given | Origin::Engine => None,
        }
    }
}

/// How many names a sentence takes.
const fn because_places<const NAMES: usize>(_: Because<NAMES>) -> usize {
    NAMES
}

/// The sentence with these names in its places. What is in a name is never a place.
fn fill(sentence: &str, names: &[&str]) -> String {
    let mut names = names.iter();
    let mut parts = sentence.split("{}");
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        text += names.next().copied().unwrap_or_default();
        text += part;
    }
    text
}

impl From<Because> for Reason {
    fn from(because: Because) -> Self {
        Self::new(because, [])
    }
}

#[cfg(test)]
#[expect(clippy::disallowed_methods, reason = "the origins are told apart here")]
mod tests {
    use super::{Fault, MOST, Origin, Reason, Shape, is_letter, shape, words};

    #[test]
    fn a_name_is_one_word_and_a_sign_is_none() {
        for (sentence, count) in [
            ("", 0),
            ("Not now", 2),
            ("  Not   now ", 2),
            ("Save it first: Alt A", 5),
            ("{} has just begun · press again", 6),
            ("Später – it's 8-bit", 4),
            ("Between 10-20 and 30‑40", 4),
            ("·", 0),
            ("{", 0),
            ("At 14:30, 2.5 more", 4),
        ] {
            assert_eq!(words(sentence), count, "{sentence:?}");
        }
    }

    /// Whatever stands between two words, they are two.
    #[test]
    fn words_cannot_be_hidden() {
        for between in [
            "\u{a0}", "\u{202f}", "\u{3000}", "\n", ".", "/", "—", "…", "|", "-", "\u{2011}",
        ] {
            let sentence = ["word"; 9].join(between);
            assert_eq!(words(&sentence), 9, "{between:?}");
        }
    }

    #[test]
    fn a_place_stands_alone() {
        for (sentence, broken) in [
            ("{} is off", false),
            ("Wait: {}", false),
            ("{}: wait", false),
            ("Wait for ({})", false),
            ("Wait({})", true),
            ("{}{} is off", true),
            ("{}'s is off", true),
            ("{ is off", true),
            ("It } is off", true),
            ("{0} is off", true),
        ] {
            assert_eq!(shape(sentence).broken, broken, "{sentence:?}");
        }
        let three = shape("{} or {} or {}");
        assert_eq!((three.words, three.places), (5, 3));
        assert_eq!(shape(""), Shape::default());
    }

    /// The compiler cannot ask Rust what a letter is. Beyond the letters that the design's
    /// font has, a sign can be taken for a letter, and then it counts as a word.
    #[test]
    fn letters_are_what_rust_takes_for_letters() {
        for letter in '\0'..'\u{250}' {
            assert_eq!(is_letter(letter), letter.is_alphanumeric(), "{letter:?}");
        }
        for letter in ('\u{250}'..'\u{2000}').filter(|it| it.is_alphanumeric()) {
            assert!(is_letter(letter), "{letter:?}");
        }
        for sign in "·–—−→↵…×÷“”‘’‹›°±\u{a0}\u{2009}\u{feff}".chars() {
            assert!(!is_letter(sign), "{sign:?}");
        }
    }

    #[test]
    fn names_are_filled_in_once() {
        let long = "Moss by the window on the left";
        let reason = Reason::new(because!("{} is not joined"), [&long]);
        assert_eq!(reason.text().as_ref(), format!("{long} is not joined"));
        assert_eq!((reason.words(), reason.origin()), (4, Origin::Given));
        let both = Reason::new(because!("{} versus {}"), [&"{} Road", &"Sea"]);
        assert_eq!(both.text().as_ref(), "{} Road versus Sea");
    }

    #[test]
    fn an_empty_name_is_no_reason() {
        for name in ["", " ", "\u{a0}"] {
            let reason = Reason::new(because!("{} is off"), [&name]);
            assert_eq!(reason.fault(), Some(Fault::Nameless), "{name:?}");
        }
    }

    /// Two short sentences can be a long one together.
    #[test]
    fn a_reason_in_a_reason_is_counted_whole() {
        let inner = || Reason::new(because!("{} is not joined"), [&"Moss"]);
        let both = inner().within(because!("Wait: {}"));
        assert_eq!(both.text().as_ref(), "Wait: Moss is not joined");
        assert_eq!((both.words(), both.origin()), (5, Origin::Given));
        let quiet = Reason::from(because!("Pausing both")).within(because!("Wait: {}"));
        assert_eq!(quiet.text().as_ref(), "Wait: pausing both");
        let long = inner().within(because!("It has to wait for now: {}"));
        assert_eq!((long.words(), long.fault()), (10, Some(Fault::Long(10))));
        let none = Reason::new(because!("{} is off"), [&""]).within(because!("Wait: {}"));
        assert_eq!(none.fault(), Some(Fault::Nameless));
    }

    #[test]
    fn other_words_are_counted_too() {
        let because = because!("{} is off");
        let said = |words| Reason::in_words(because, words, [&"Moss"]);
        assert_eq!(said("Off is {}").text().as_ref(), "Off is Moss");
        assert_eq!(said("It is off").fault(), Some(Fault::Places));
        let long = said("{} is off since a long while, as it seems");
        assert_eq!(long.fault(), Some(Fault::Long(10)));
    }

    #[test]
    fn what_the_engine_says_is_not_the_panels() {
        let said = Reason::of_the_engine("{} is not available", &["Play"]);
        assert_eq!(said.text().as_ref(), "Play is not available");
        assert_eq!((said.words(), said.origin()), (4, Origin::Engine));
        let long = Reason::of_the_engine("one two three four five six seven eight nine", &[]);
        assert_eq!(long.fault(), Some(Fault::Long(MOST + 1)));
    }
}
