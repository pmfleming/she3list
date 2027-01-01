//! The texts of a panel, which the engine knows by their labels.

use std::collections::HashMap;

use gpui::SharedString;
use kit::reason::{Because, Name, Reason};
use kit_core::core::ids::Label;

/// Words that are said instead of the panel's own. A picture of the same panel in
/// other words can be compared with it that way.
pub type Instead = HashMap<String, String>;

/// A text that has a label.
#[derive(Debug, Clone, PartialEq)]
enum Text {
    /// Any words.
    Plain(String),
    /// Why something cannot be used now. It never shares its label with other words, also
    /// if they are the same.
    Why(Reason),
}

/// Every text the engine was given, by its label.
#[derive(Debug, Clone)]
pub struct Words {
    texts: Vec<Text>,
    instead: Instead,
}

impl Words {
    /// None yet.
    pub fn new(instead: Instead) -> Self {
        Self {
            texts: vec![Text::Plain(String::new())],
            instead,
        }
    }

    /// The text as it is said.
    pub fn say(&self, text: &str) -> String {
        let instead = self.instead.get(text);
        instead.map_or(text, String::as_str).to_owned()
    }

    /// The same for a component.
    pub fn show(&self, text: &str) -> SharedString {
        self.say(text).into()
    }

    /// A sentence with something in place of every `{}`.
    pub fn fill(&self, sentence: &str, parts: &[&str]) -> String {
        let mut out = self.say(sentence);
        for part in parts {
            out = out.replacen("{}", part, 1);
        }
        out
    }

    /// A label for a text that is said already.
    pub fn keep(&mut self, text: String) -> Label {
        self.label_of(Text::Plain(text))
    }

    fn label_of(&mut self, text: Text) -> Label {
        let at = self.texts.iter().position(|it| *it == text);
        let at = at.unwrap_or_else(|| {
            self.texts.push(text);
            self.texts.len() - 1
        });
        Label(at as u32)
    }

    /// A label for a text.
    pub fn label(&mut self, text: &str) -> Label {
        let text = self.say(text);
        self.keep(text)
    }

    /// A label for a sentence with something in it.
    pub fn sentence(&mut self, sentence: &str, parts: &[&str]) -> Label {
        let text = self.fill(sentence, parts);
        self.keep(text)
    }

    /// Why something cannot be used now, with these names in place of its `{}`.
    pub fn because<const NAMES: usize>(
        &self,
        because: Because<NAMES>,
        names: [&dyn Name; NAMES],
    ) -> Reason {
        Reason::in_words(because, &self.say(because.sentence()), names)
    }

    /// A reason inside another sentence, see [`Reason::within`].
    pub fn within(&self, reason: Reason, because: Because<1>) -> Reason {
        reason.within_words(because, &self.say(because.sentence()))
    }

    /// A label for a reason. Only such a label can be given as the reason of something
    /// that sleeps, see [`Words::reason`].
    pub fn keep_reason(&mut self, reason: Reason) -> Label {
        self.label_of(Text::Why(reason))
    }

    /// A label for why something cannot be used now.
    pub fn why(&mut self, because: Because) -> Label {
        self.why_of(because, [])
    }

    /// The same with names in it.
    pub fn why_of<const NAMES: usize>(
        &mut self,
        because: Because<NAMES>,
        names: [&dyn Name; NAMES],
    ) -> Label {
        self.keep_reason(self.because(because, names))
    }

    /// The reason behind a label, if it was made to be one.
    pub fn reason(&self, label: Label) -> Option<Reason> {
        match self.texts.get(label.0 as usize)? {
            Text::Why(reason) => Some(reason.clone()),
            Text::Plain(_) => None,
        }
    }

    /// The text behind a label.
    pub fn text(&self, label: Label) -> String {
        match self.texts.get(label.0 as usize) {
            Some(Text::Plain(text)) => text.clone(),
            Some(Text::Why(reason)) => reason.text().to_string(),
            None => String::new(),
        }
    }

    /// A number with a name, so that it too can be another one.
    pub fn number(&self, name: &str, usual: i64) -> i64 {
        let instead = self.instead.get(name);
        instead.and_then(|it| it.parse().ok()).unwrap_or(usual)
    }
}

#[cfg(test)]
mod tests {
    use kit::because;
    use kit::reason::Fault;

    use super::{Instead, Words};

    fn words(instead: &[(&str, &str)]) -> Words {
        let pairs = instead.iter().map(|(a, b)| ((*a).into(), (*b).into()));
        Words::new(pairs.collect())
    }

    /// The same words can be a name in one place and a reason in another.
    #[test]
    fn a_label_is_no_reason_because_a_reason_says_the_same() {
        let mut words = words(&[]);
        let name = words.label("Off now");
        let why = words.why(because!("Off now"));
        assert_ne!(name, why);
        assert_eq!(words.text(name), words.text(why));
        assert!(words.reason(name).is_none());
        assert!(words.reason(why).is_some());
        assert_eq!(why, words.why(because!("Off now")));
    }

    #[test]
    fn two_reasons_with_one_text_keep_their_own_count() {
        let mut words = words(&[]);
        let named = words.why_of(because!("{} plays"), [&"The old film"]);
        let whole = words.why(because!("The old film plays"));
        let count = |label| words.reason(label).map(|it| it.words());
        assert_eq!((count(named), count(whole)), (Some(2), Some(4)));
    }

    #[test]
    fn a_reason_in_other_words_is_counted_in_those() {
        let long = "One two three four five six seven eight nine";
        let words = words(&[("Not now", long), ("Wait: {}", "Later: {}")]);
        let not_now = words.because(because!("Not now"), []);
        assert_eq!(not_now.text().as_ref(), long);
        assert_eq!(not_now.fault(), Some(Fault::Long(9)));
        let both = words.within(because!("Nothing plays").into(), because!("Wait: {}"));
        assert_eq!(both.text().as_ref(), "Later: nothing plays");
        assert_eq!(both.fault(), None);
        assert_eq!(Words::new(Instead::new()).text(super::Label(9)), "");
    }
}
