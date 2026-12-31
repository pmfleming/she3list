//! Source reduced to tokens: comments and layout do not count, everything the
//! compiler sees does.

use std::collections::BTreeSet;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};
use tv_ledger::hashing;
use tv_policy::Digest;

/// What one piece of source says, reduced to what hashing needs.
#[derive(Default)]
pub struct Summary {
    text: String,
    /// Every name the source mentions.
    pub names: BTreeSet<String>,
    /// Files the source includes at compile time.
    pub includes: Vec<Include>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Include {
    /// `include!`: the file is source itself.
    Source(String),
    /// `include_str!` or `include_bytes!`.
    Data(String),
    /// The path is computed, so the scanner cannot follow it.
    Unknown(String),
}

const KEYWORDS: &[&str] = &[
    "_", "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true",
    "type", "unsafe", "use", "where", "while",
];

pub fn plain(ident: &proc_macro2::Ident) -> String {
    let text = ident.to_string();
    text.strip_prefix("r#").map(str::to_owned).unwrap_or(text)
}

/// Whether the content of an attribute's brackets is a contract. Contracts are
/// covered by the statement hash and leave no trace in the program.
pub fn is_contract(attribute: &TokenStream) -> bool {
    last_segment(attribute).as_deref() == Some("contract")
}

/// The last word of the path an attribute starts with.
pub fn last_segment(attribute: &TokenStream) -> Option<String> {
    let mut last = None;
    for token in attribute.clone() {
        match token {
            TokenTree::Ident(ident) => last = Some(plain(&ident)),
            TokenTree::Punct(p) if p.as_char() == ':' => {}
            _ => break,
        }
    }
    last
}

impl Summary {
    pub fn of(tokens: TokenStream) -> Self {
        let mut summary = Self::default();
        summary.add(tokens);
        summary
    }

    pub fn digest(&self) -> Digest {
        hashing::digest(self.text.as_bytes())
    }

    /// Writes each token on a line of its own, with a mark for its kind. No
    /// token but a string or character literal can hold a line break, and
    /// `escape_debug` removes those.
    fn add(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let mut index = 0;
        while let Some(token) = tokens.get(index) {
            match token {
                TokenTree::Punct(p) if p.as_char() == '#' => {
                    if let Some(TokenTree::Group(group)) = tokens.get(index + 1)
                        && group.delimiter() == Delimiter::Bracket
                        && is_contract(&group.stream())
                    {
                        index += 2;
                        continue;
                    }
                    self.line('p', "#");
                }
                TokenTree::Punct(p) => {
                    let mark = if p.spacing() == Spacing::Joint {
                        'j'
                    } else {
                        'p'
                    };
                    self.line(mark, &p.as_char().to_string());
                }
                TokenTree::Ident(ident) => {
                    let name = plain(ident);
                    if name.starts_with("include") {
                        self.include(&name, &tokens[index + 1..]);
                    }
                    self.line('i', &ident.to_string());
                    // `r#type` is a name although `type` is a keyword.
                    if !KEYWORDS.contains(&ident.to_string().as_str()) {
                        self.names.insert(name);
                    }
                }
                TokenTree::Literal(literal) => {
                    let text = literal.to_string();
                    self.captured_names(&text);
                    self.line('l', &text.escape_debug().to_string());
                }
                TokenTree::Group(group) => {
                    let (open, close) = match group.delimiter() {
                        Delimiter::Parenthesis => ("(", ")"),
                        Delimiter::Brace => ("{", "}"),
                        Delimiter::Bracket => ("[", "]"),
                        Delimiter::None => ("<none>", "</none>"),
                    };
                    self.line('g', open);
                    self.add(group.stream());
                    self.line('g', close);
                }
            }
            index += 1;
        }
    }

    fn line(&mut self, mark: char, text: &str) {
        self.text.push(mark);
        self.text.push_str(text);
        self.text.push('\n');
    }

    /// `format!("{LIMIT}")` mentions `LIMIT` inside a string.
    fn captured_names(&mut self, literal: &str) {
        for piece in literal.split('{').skip(1) {
            let name: String = piece
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) {
                self.names.insert(name);
            }
        }
    }

    fn include(&mut self, name: &str, rest: &[TokenTree]) {
        let (Some(TokenTree::Punct(bang)), Some(TokenTree::Group(group))) =
            (rest.first(), rest.get(1))
        else {
            return;
        };
        if bang.as_char() != '!' {
            return;
        }
        let make = match name {
            "include" => Include::Source,
            "include_str" | "include_bytes" => Include::Data,
            _ => return,
        };
        self.includes
            .push(match syn::parse2::<syn::LitStr>(group.stream()) {
                Ok(path) => make(path.value()),
                Err(_) => Include::Unknown(format!("{name}!({})", group.stream())),
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(text: &str) -> Summary {
        Summary::of(text.parse().expect("tokens"))
    }

    #[test]
    fn layout_comments_and_contracts_do_not_count() {
        let base = summary("fn f(x: u8) -> u8 { x + 1 }").digest();
        for same in [
            "fn f(x: u8)\n  -> u8 { // why\n x + 1 }",
            "#[contract(id = \"a.b\")] fn f(x: u8) -> u8 { x + 1 }",
            "#[tv_contract::contract(id = \"a.b\")] fn f(x: u8) -> u8 { x + 1 }",
        ] {
            assert_eq!(summary(same).digest(), base, "{same}");
        }
    }

    #[test]
    fn anything_the_compiler_sees_counts() {
        let base = summary("fn f(x: u8) -> u8 { x + 1 }").digest();
        for other in [
            "fn f(x: u8) -> u8 { x + 2 }",
            "fn f(x: u8) -> u8 { x - 1 }",
            "fn f(x: u8) -> u8 { (x + 1) }",
            "#[inline] fn f(x: u8) -> u8 { x + 1 }",
            "/// Doc.\nfn f(x: u8) -> u8 { x + 1 }",
        ] {
            assert_ne!(summary(other).digest(), base, "{other}");
        }
        assert_ne!(summary("a \"b\"").digest(), summary("a 'b'").digest());
        assert_ne!(summary("\"\\n\" x").digest(), summary("\"\n\" x").digest());
        assert_ne!(summary("a && b").digest(), summary("a & &b").digest());
    }

    #[test]
    fn finds_names_and_includes() {
        let found = summary("fn f() { g(r#type, \"{LIMIT:?}\"); include_str!(\"a.txt\") }");
        for name in ["g", "type", "LIMIT"] {
            assert!(found.names.contains(name), "{name}");
        }
        assert!(!found.names.contains("fn"));
        assert_eq!(found.includes, [Include::Data("a.txt".into())]);
        let computed = summary("include!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"))");
        assert!(matches!(computed.includes[..], [Include::Unknown(_)]));
    }
}
