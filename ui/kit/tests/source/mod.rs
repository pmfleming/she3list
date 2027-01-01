//! Rust code as the tests read it that hold the rules of `ui/kit/WRITING.md`.
//!
//! It knows words, texts and brackets, which is enough for code that `cargo fmt` has laid
//! out. `ui/gallery/tests` uses it too.

#![allow(dead_code, unused_imports, reason = "each test program uses a part")]

pub mod outline;

use std::path::{Path, PathBuf};

pub use outline::Outline;

/// A piece of code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// A name, a keyword or a number.
    Word(String),
    /// What is between quotation marks.
    Text(String),
    /// Any other character.
    Mark(char),
    /// A line of a comment that documents what follows it.
    Doc(String),
}

impl Token {
    /// Whether it is this name.
    pub fn is(&self, word: &str) -> bool {
        matches!(self, Self::Word(it) if it == word)
    }

    /// Whether it is this name or this character.
    pub fn shows(&self, text: &str) -> bool {
        match self {
            Self::Word(it) => it == text,
            Self::Mark(it) => text.chars().eq([*it]),
            Self::Text(_) | Self::Doc(_) => false,
        }
    }

    /// The line of a comment that documents something.
    pub fn doc(&self) -> Option<&str> {
        match self {
            Self::Doc(line) => Some(line),
            _ => None,
        }
    }

    fn opens(&self) -> bool {
        matches!(self, Self::Mark('(' | '[' | '{'))
    }

    fn closes(&self) -> bool {
        matches!(self, Self::Mark(')' | ']' | '}'))
    }
}

/// The code without its comments.
pub fn tokens(code: &str) -> Vec<Token> {
    let mut found = documented(code);
    found.retain(|it| it.doc().is_none());
    found
}

/// The code with the comments that document something, and without the others.
pub fn documented(code: &str) -> Vec<Token> {
    let letters: Vec<char> = code.chars().collect();
    let is_word = |at: usize| {
        let letter = letters.get(at);
        letter.is_some_and(|it| it.is_alphanumeric() || *it == '_')
    };
    let mut found = Vec::new();
    let mut at = 0;
    while at < letters.len() {
        match (letters[at], letters.get(at + 1)) {
            ('/', Some('/')) => {
                let end = (at..letters.len()).find(|it| letters[*it] == '\n');
                let end = end.unwrap_or(letters.len());
                let line: String = letters[at..end].iter().collect();
                if let Some(line) = line.strip_prefix("///") {
                    found.push(Token::Doc(line.trim().to_owned()));
                }
                at = end;
            }
            ('r', Some('"' | '#')) if !is_word(at.wrapping_sub(1)) => {
                let quote = (at + 1..).find(|it| letters[*it] != '#').unwrap();
                let end: String = std::iter::once('"')
                    .chain((at + 1..quote).map(|_| '#'))
                    .collect();
                let rest: String = letters[quote + 1..].iter().collect();
                let text = rest.split(&end).next().unwrap().to_owned();
                at = quote + 1 + text.chars().count() + end.len();
                found.push(Token::Text(text));
            }
            ('"', _) => {
                let mut text = String::new();
                at += 1;
                while letters[at] != '"' {
                    if letters[at] == '\\' {
                        at += 1;
                        match letters[at] {
                            // The line goes on where the next one begins.
                            '\n' => {
                                while letters[at + 1].is_whitespace() {
                                    at += 1;
                                }
                            }
                            'n' => text.push('\n'),
                            other => text.push(other),
                        }
                    } else {
                        text.push(letters[at]);
                    }
                    at += 1;
                }
                at += 1;
                found.push(Token::Text(text));
            }
            ('\'', Some('\\')) => {
                let end = (at + 3..).find(|it| letters[*it] == '\'').unwrap();
                at = end + 1;
            }
            ('\'', _) if letters.get(at + 2) == Some(&'\'') => at += 3,
            (letter, _) if is_word(at) => {
                let mut word = String::from(letter);
                at += 1;
                while is_word(at) {
                    word.push(letters[at]);
                    at += 1;
                }
                found.push(Token::Word(word));
            }
            (letter, _) => {
                if !letter.is_whitespace() {
                    found.push(Token::Mark(letter));
                }
                at += 1;
            }
        }
    }
    found
}

/// Where the piece that begins at `from` ends: before the first of `ends` that is in no
/// bracket, or before the bracket that closes around it.
pub fn end_of(tokens: &[Token], from: usize, ends: &[char]) -> usize {
    let mut depth = 0;
    for (at, token) in tokens.iter().enumerate().skip(from) {
        if depth == 0 && matches!(token, Token::Mark(it) if ends.contains(it)) {
            return at;
        }
        if token.opens() {
            depth += 1;
        } else if token.closes() {
            if depth == 0 {
                return at;
            }
            depth -= 1;
        }
    }
    tokens.len()
}

/// Whether the code goes on with these names and characters at this place.
pub fn reads(tokens: &[Token], at: usize, texts: &[&str]) -> bool {
    let here = tokens.get(at..at + texts.len());
    here.is_some_and(|here| here.iter().zip(texts).all(|(it, text)| it.shows(text)))
}

/// The code without what is only there for its tests.
pub fn without_tests(tokens: &[Token]) -> Vec<Token> {
    let test = ["#", "[", "cfg", "(", "test", ")", "]"];
    let mut kept = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if reads(tokens, at, &test) {
            let body = end_of(tokens, at + test.len(), &['{', ';']);
            at = match tokens.get(body) {
                Some(Token::Mark('{')) => end_of(tokens, body + 1, &[]) + 1,
                _ => body + 1,
            };
        } else {
            kept.push(tokens[at].clone());
            at += 1;
        }
    }
    kept
}

/// Code as it is written in one line.
pub fn line(tokens: &[Token]) -> String {
    let mut line = String::new();
    for (at, token) in tokens.iter().enumerate() {
        // The comma after the last one, which `cargo fmt` puts there.
        if *token == Token::Mark(',') && tokens.get(at + 1).is_none_or(Token::closes) {
            continue;
        }
        let before = at.checked_sub(1).map(|at| &tokens[at]);
        let arrow = *token == Token::Mark('-') && tokens.get(at + 1) == Some(&Token::Mark('>'));
        let apart = match before {
            Some(Token::Mark(',' | ';' | '+' | '{')) => true,
            // After `at:`, but not after `gpui::`.
            Some(Token::Mark(':')) => {
                *token != Token::Mark(':') && tokens[at - 2] != Token::Mark(':')
            }
            Some(Token::Word(_)) => matches!(token, Token::Word(_)),
            // After `->`, but not after `Vec<u8>`.
            Some(Token::Mark('>')) => !matches!(token, Token::Mark('>' | ',' | ')')),
            _ => false,
        };
        if apart || arrow || matches!(token, Token::Mark('+' | '{' | '}')) {
            line.push(' ');
        }
        match token {
            Token::Word(word) => line += word,
            Token::Text(text) => line += &format!("{text:?}"),
            Token::Mark(mark) => line.push(*mark),
            Token::Doc(_) => {}
        }
    }
    line
}

/// The folder `ui`.
pub fn ui() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.parent().unwrap().to_owned()
}

/// A file as the failures name it, from the top of the repository.
pub fn named(path: &Path) -> String {
    let within = path.strip_prefix(ui()).unwrap();
    format!("ui/{}", within.display())
}

/// Every Rust file in a folder below `ui`, with its code, in the order of their names.
pub fn files(folder: &str) -> Vec<(PathBuf, String)> {
    fn read(folder: &Path, found: &mut Vec<(PathBuf, String)>) {
        let entries = std::fs::read_dir(folder);
        let entries = entries.unwrap_or_else(|error| panic!("{}: {error}", folder.display()));
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read(&path, found);
            } else if path.extension().is_some_and(|it| it == "rs") {
                let code = std::fs::read_to_string(&path).unwrap();
                found.push((path, code));
            }
        }
    }
    let mut found = Vec::new();
    read(&ui().join(folder), &mut found);
    found.sort();
    found
}
