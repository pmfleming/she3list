//! Why something sleeps is said in at most 8 words.
//!
//! The sentences are found where they are written: in what a panel gives to `.asleep(…)`
//! and `.off(…)`, in `asleep:` and `why:` of a struct, and in the functions and the
//! variables that these take them from.

#[path = "../../kit/tests/source/mod.rs"]
mod source;

use std::collections::{BTreeMap, BTreeSet};

use source::{Token, end_of, files, named, tokens};

/// So many words at most. A name that is filled in counts as one.
const MOST: usize = 8;

/// Where panels and the gallery write their sentences.
const FOLDERS: [&str; 4] = [
    "gallery/src",
    "panels/media/src",
    "panels/time-weather/src",
    "sample/src",
];

/// The functions that give a reason are called `why…`, and these.
const GIVE_ONE: [&str; 2] = ["doing", "enter"];

/// Sentences that were longer before there was the rule. None is added; one that is made
/// shorter is taken away here.
const LONGER: [&str; 3] = [
    "Set by hand: Alt W finds it by itself",
    "Type a name: what is found can be saved",
    "{} plays since a moment ago · press again to pause",
];

/// The sentences in the files of one folder, each with its file.
struct Search {
    code: Vec<(String, Vec<Token>)>,
    seen: BTreeSet<(usize, usize)>,
    found: BTreeMap<String, String>,
}

impl Search {
    /// Looks through `from..to` of a file, and through what the names in it stand for:
    /// variables that were made before `known`, and functions that give a reason.
    fn expression(&mut self, file: usize, (from, to): (usize, usize), known: usize) {
        if !self.seen.insert((file, from)) {
            return;
        }
        for at in from..to {
            let code = &self.code[file].1;
            let after = at.checked_sub(1).map(|at| &code[at]);
            let of_another = after == Some(&Token::Mark('.'));
            let called = code.get(at + 1) == Some(&Token::Mark('('));
            match &code[at] {
                Token::Text(text) => {
                    let name = self.code[file].0.clone();
                    self.found.insert(text.clone(), name);
                }
                Token::Word(word) if called => {
                    if word.starts_with("why") || GIVE_ONE.contains(&word.as_str()) {
                        self.function(&word.clone());
                    }
                }
                Token::Word(word) if !of_another => self.variable(file, &word.clone(), known),
                _ => {}
            }
        }
    }

    /// The function of this name, wherever in the folder it is.
    fn function(&mut self, name: &str) {
        for file in 0..self.code.len() {
            let code = &self.code[file].1;
            let begins = |at: &usize| code[*at].is("fn") && code[at + 1].is(name);
            let Some(at) = (0..code.len() - 1).find(begins) else {
                continue;
            };
            let body = end_of(code, at, &['{']) + 1;
            let end = end_of(code, body, &[]);
            self.expression(file, (body, end), body);
        }
    }

    /// The last variable of this name that was made before this place.
    fn variable(&mut self, file: usize, name: &str, before: usize) {
        let code = &self.code[file].1;
        for at in (0..before).rev() {
            let (is, ends) = match &code[at] {
                // Another function begins.
                Token::Word(word) if word == "fn" => return,
                Token::Word(word) if word == "let" => (Token::Mark('='), ';'),
                Token::Word(word) if word == "for" => (Token::Word("in".into()), '{'),
                _ => continue,
            };
            let Some(is) = (at..before).find(|it| code[*it] == is) else {
                continue;
            };
            if code[at..is].iter().any(|it| it.is(name)) {
                let end = end_of(code, is + 1, &[ends]);
                return self.expression(file, (is + 1, end), at);
            }
        }
    }
}

/// Every reason that is written in a folder, with its file.
fn reasons(folder: &str) -> BTreeMap<String, String> {
    let code = files(folder).into_iter();
    let code = code.filter(|(path, _)| !path.ends_with("tests.rs"));
    let mut search = Search {
        code: code
            .map(|(path, code)| (named(&path), tokens(&code)))
            .collect(),
        seen: BTreeSet::new(),
        found: BTreeMap::new(),
    };
    for file in 0..search.code.len() {
        for at in 1..search.code[file].1.len() - 2 {
            let code = &search.code[file].1;
            let (before, after) = (&code[at - 1], &code[at + 1]);
            let word = |words: &[&str]| words.iter().any(|it| code[at].is(it));
            let given = word(&["asleep", "off"])
                && *before == Token::Mark('.')
                && *after == Token::Mark('(');
            let held = word(&["asleep", "why"])
                && *after == Token::Mark(':')
                && code[at + 2] != Token::Mark(':');
            let set = word(&["asleep", "why"])
                && *before == Token::Mark('.')
                && *after == Token::Mark('=')
                && code[at + 2] != Token::Mark('=');
            if given || held || set {
                let end = end_of(code, at + 2, &[',', ';']);
                search.expression(file, (at + 2, end), at);
            }
        }
    }
    search.found
}

fn words(sentence: &str) -> usize {
    let says = |it: &&str| it.contains(|letter: char| letter.is_alphanumeric() || letter == '{');
    sentence.split_whitespace().filter(says).count()
}

/// The search itself must be able to find something, in each of the ways it has.
#[test]
fn the_search_finds_what_is_there() {
    let media = reasons("panels/media/src");
    let time_weather = reasons("panels/time-weather/src");
    let sample = reasons("sample/src");
    for (found, sentence) in [
        // In a function that gives reasons.
        (&media, "No player is open"),
        // Where it is given to a button.
        (&time_weather, "Save it first: Alt A"),
        // In the `why` of a command.
        (&sample, "Type all six figures first"),
    ] {
        assert!(
            found.contains_key(sentence),
            "the search no longer finds {sentence:?}. If the sentence is gone, take another \
             here; if it was moved, teach `Search` the way to it"
        );
    }
}

#[test]
fn a_reason_has_at_most_8_words() {
    let found: BTreeMap<_, _> = FOLDERS.iter().flat_map(|it| reasons(it)).collect();
    let long = |sentence: &str| words(sentence) > MOST;
    let new: Vec<String> = found
        .iter()
        .filter(|(sentence, _)| long(sentence) && !LONGER.contains(&sentence.as_str()))
        .map(|(sentence, file)| format!("{file}: {sentence:?} has {} words", words(sentence)))
        .collect();
    assert!(
        new.is_empty(),
        "why something sleeps is said in at most {MOST} words, and a name that is filled \
         in counts as one. Say these shorter where they are written:\n{}",
        new.join("\n")
    );
    for sentence in LONGER {
        assert!(
            long(sentence) && found.contains_key(sentence),
            "{sentence:?} is no longer written, or no longer too long: take it out of \
             LONGER in ui/gallery/tests/reasons.rs"
        );
    }
}
