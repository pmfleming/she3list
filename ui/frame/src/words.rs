//! The texts of a panel, which the engine knows by their labels.

use std::cell::Cell;
use std::collections::HashMap;

use gpui::SharedString;
use kit_core::core::ids::Label;

/// Words that are said instead of the panel's own. A picture of the same panel in
/// other words can be compared with it that way.
pub type Instead = HashMap<String, String>;

/// So many of the texts that are forgotten at some time are kept: far more than the engine
/// can show at once. Only when there are twice as many they are looked through.
const KEPT: usize = 500;

/// A text that the engine was given.
#[derive(Debug, Clone)]
struct Kept {
    text: String,
    /// When it was given or read last, by the count of [`Words`].
    used: Cell<u64>,
}

/// Every text the engine was given, by its label. No label is ever given to another text.
#[derive(Debug, Clone)]
pub struct Words {
    texts: HashMap<u32, Kept>,
    labels: HashMap<String, u32>,
    /// The label that the next text gets.
    next: u32,
    /// Counts what is given and read.
    count: Cell<u64>,
    /// The texts before this one are never forgotten. `None` if none is.
    stays: Option<u32>,
    instead: Instead,
}

impl Words {
    /// None yet.
    pub fn new(instead: Instead) -> Self {
        let mut words = Self {
            texts: HashMap::new(),
            labels: HashMap::new(),
            next: 0,
            count: Cell::new(0),
            stays: None,
            instead,
        };
        words.keep(String::new());
        words
    }

    /// From here on what was neither given nor read for long is forgotten. What was given
    /// until now stays. A panel needs this that is told sentences of others, or times.
    pub fn forget(&mut self) {
        self.stays = Some(self.next);
    }

    fn now(&self) -> u64 {
        self.count.set(self.count.get() + 1);
        self.count.get()
    }

    /// Forgets the texts that were used longest ago, if there are too many.
    fn tidy(&mut self) {
        let Some(stays) = self.stays else { return };
        if self.texts.len() < stays as usize + 2 * KEPT {
            return;
        }
        let others = self.texts.iter().filter(|it| *it.0 >= stays);
        let mut used: Vec<_> = others.map(|it| it.1.used.get()).collect();
        used.sort_unstable();
        let oldest = used[used.len() - KEPT];
        self.texts
            .retain(|label, it| *label < stays || it.used.get() >= oldest);
        let texts = &self.texts;
        self.labels.retain(|_, label| texts.contains_key(label));
    }

    /// How many texts are kept.
    pub fn count(&self) -> usize {
        self.texts.len()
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
        let used = Cell::new(self.now());
        if let Some(label) = self.labels.get(&text) {
            self.texts[label].used.set(used.get());
            return Label(*label);
        }
        self.tidy();
        let label = self.next;
        self.next += 1;
        self.labels.insert(text.clone(), label);
        self.texts.insert(label, Kept { text, used });
        Label(label)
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

    /// The text behind a label.
    pub fn text(&self, label: Label) -> String {
        let kept = self.texts.get(&label.0);
        kept.map_or_else(String::new, |it| {
            it.used.set(self.now());
            it.text.clone()
        })
    }

    /// A number with a name, so that it too can be another one.
    pub fn number(&self, name: &str, usual: i64) -> i64 {
        let instead = self.instead.get(name);
        instead.and_then(|it| it.parse().ok()).unwrap_or(usual)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_has_read_for_long_is_forgotten() {
        let mut words = Words::new(Instead::new());
        let rest = words.label("At rest");
        words.forget();
        let (line, old) = (words.label("Not saved"), words.label("Film 0"));
        for n in 1..100_000 {
            let label = words.sentence("Film {}", &[&n.to_string()]);
            assert_eq!(words.text(label), format!("Film {n}"));
            // This one stands in the line all the time.
            assert_eq!(words.text(line), "Not saved");
        }
        assert!(words.count() <= 2 * KEPT + 2, "{} texts", words.count());
        assert_eq!(
            (words.text(rest), words.text(Label(0))),
            ("At rest".into(), "".into())
        );
        assert_eq!(words.text(old), "");
        // The same text has the same label, and a forgotten one gets a new one.
        assert_eq!(words.label("Not saved"), line);
        let again = words.label("Film 0");
        assert!(again.0 > 99_000 && words.text(again) == "Film 0");
    }

    #[test]
    fn a_panel_that_does_not_ask_for_it_forgets_nothing() {
        let mut words = Words::new(Instead::new());
        let old = words.label("Film 0");
        for n in 1..5_000 {
            words.keep(format!("Film {n}"));
        }
        assert_eq!((words.text(old), words.count()), ("Film 0".into(), 5_001));
    }
}
