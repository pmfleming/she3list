//! The texts of a panel, which the engine knows by their labels.

use std::collections::HashMap;

use gpui::SharedString;
use kit::reason::{Because, Reason};
use kit_core::core::ids::Label;

/// Words that are said instead of the panel's own. A picture of the same panel in
/// other words can be compared with it that way.
pub type Instead = HashMap<String, String>;

/// Every text the engine was given, by its label.
#[derive(Debug, Clone)]
pub struct Words {
    texts: Vec<String>,
    reasons: HashMap<u32, Reason>,
    instead: Instead,
}

impl Words {
    /// None yet.
    pub fn new(instead: Instead) -> Self {
        Self {
            texts: vec![String::new()],
            reasons: HashMap::new(),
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

    /// Why something cannot be used now, with these names in place of every `{}`.
    pub fn because(&self, because: Because, names: &[&str]) -> Reason {
        Reason::counted(self.fill(because.sentence(), names), because.words())
    }

    /// A label for a reason. Only such a label can be given as the reason of something
    /// that sleeps, see [`Words::reason`].
    pub fn keep_reason(&mut self, reason: Reason) -> Label {
        let label = self.keep(reason.to_string());
        self.reasons.insert(label.0, reason);
        label
    }

    /// A label for why something cannot be used now.
    pub fn why(&mut self, because: Because) -> Label {
        self.why_of(because, &[])
    }

    /// The same with names in it.
    pub fn why_of(&mut self, because: Because, names: &[&str]) -> Label {
        self.keep_reason(self.because(because, names))
    }

    /// The reason behind a label, if it was made to be one.
    pub fn reason(&self, label: Label) -> Option<Reason> {
        self.reasons.get(&label.0).cloned()
    }

    /// The text behind a label.
    pub fn text(&self, label: Label) -> String {
        let text = self.texts.get(label.0 as usize);
        text.cloned().unwrap_or_default()
    }

    /// A number with a name, so that it too can be another one.
    pub fn number(&self, name: &str, usual: i64) -> i64 {
        let instead = self.instead.get(name);
        instead.and_then(|it| it.parse().ok()).unwrap_or(usual)
    }
}
