//! What the sources of an api on the socket must not have. For the test that
//! [`on_socket!`](crate::on_socket) writes; with the feature `rules`, which only tests turn on.
//!
//! The tests of each declaration find the same mistakes in every type that a method or a
//! stream really uses, wherever it comes from. These rules find them also in a type that
//! nothing uses yet, and say the line. They read words and not types, so that what stands
//! in a macro is read too.
//!
//! The strongest holder is neither: a crate without `serde_json` in its `Cargo.toml` cannot
//! use it. So once all of `src` is on the socket, the manifest is looked at as well.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use proc_macro2::{Delimiter, Group, Ident, TokenStream, TokenTree};

use crate::manifest::Manifest;

/// What `serde(…)` must not say, and why.
const ATTRIBUTES: [(&str, &str); 6] = [
    ("skip_serializing_if", ONE_SIDE),
    ("skip_serializing", ONE_SIDE),
    ("skip_deserializing", ONE_SIDE),
    ("flatten", "a body has no names of fields"),
    ("untagged", "nothing in a body says which variant it is"),
    (
        "tag",
        "an enum has a number in front, and the encoder cannot read a tag",
    ),
];
const ONE_SIDE: &str = "the other side still expects the field, and takes the next one for it";

/// Types whose length is read from the body.
const LISTS: [&str; 6] = [
    "Vec",
    "VecDeque",
    "LinkedList",
    "BinaryHeap",
    "HashSet",
    "BTreeSet",
];

/// What breaks a rule in these files and folders of a crate, each with its file and line.
pub fn broken(folder: &Path, sources: &[&str]) -> io::Result<Vec<String>> {
    let mut broken = Vec::new();
    for source in sources {
        let mut files = Vec::new();
        collect(folder.join(source), &mut files)?;
        if files.is_empty() {
            return Err(io::Error::other(format!("no Rust file in `{source}`")));
        }
        files.sort();
        for file in files {
            let name = file.strip_prefix(folder).unwrap_or(&file).display();
            let text = fs::read_to_string(&file)?;
            let found =
                in_source(&text).map_err(|error| io::Error::other(format!("{name}: {error}")))?;
            broken.extend(
                found
                    .iter()
                    .map(|(line, what)| format!("{name}:{line}: {what}")),
            );
        }
    }
    if sources.contains(&"src") {
        let manifest = Manifest::read(&fs::read_to_string(folder.join("Cargo.toml"))?);
        let json = (manifest.depends.iter()).any(|it| it.name.replace('-', "_") == "serde_json");
        if json {
            broken.push("Cargo.toml: no JSON is left here, so `serde_json` can go too".into());
        }
    }
    Ok(broken)
}

/// For [`on_socket!`](crate::on_socket).
///
/// # Panics
/// When a rule is broken.
#[track_caller]
pub fn assert_kept(folder: &str, sources: &[&str]) {
    let broken = broken(Path::new(folder), sources).expect("the sources can be read");
    assert!(broken.is_empty(), "\n{}\n", broken.join("\n"));
}

fn collect(path: PathBuf, files: &mut Vec<PathBuf>) -> io::Result<()> {
    if !path.is_dir() {
        if fs::metadata(&path)?.is_file() && path.extension().is_some_and(|it| it == "rs") {
            files.push(path);
        }
        return Ok(());
    }
    for entry in fs::read_dir(path)? {
        collect(entry?.path(), files)?;
    }
    Ok(())
}

/// The lines that break a rule, and how.
fn in_source(text: &str) -> Result<Vec<(usize, String)>, proc_macro2::LexError> {
    let mut found = Vec::new();
    look(text.parse()?, &mut found);
    Ok(found)
}

fn look(tokens: TokenStream, found: &mut Vec<(usize, String)>) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Ident(word) => {
                found.extend(word_of(word, &tokens[at + 1..]));
            }
            TokenTree::Group(group) => {
                if group.delimiter() == Delimiter::Bracket && is_only_nothing(group) {
                    found.push((line(token), OF_NOTHING.into()));
                }
                look(group.stream(), found);
            }
            _ => {}
        }
    }
}

const OF_NOTHING: &str =
    "a list of `()`: its values take no bytes, so a few bytes can claim any number of them";

fn line(token: &TokenTree) -> usize {
    token.span().start().line
}

/// What is wrong at a word, with what comes after it.
fn word_of(word: &Ident, rest: &[TokenTree]) -> Vec<(usize, String)> {
    let at = word.span().start().line;
    if word == "serde_json" {
        return vec![(at, "`serde_json`: nothing on the socket is JSON".into())];
    }
    if word == "serde"
        && let Some(TokenTree::Group(said)) = rest.first()
    {
        return said
            .stream()
            .into_iter()
            .filter_map(|token| {
                let (name, why) = ATTRIBUTES
                    .iter()
                    .find(|(name, _)| matches!(&token, TokenTree::Ident(it) if it == name))?;
                Some((line(&token), format!("`{name}`: {why}")))
            })
            .collect();
    }
    if LISTS.iter().any(|list| word == list) {
        // `Vec<()>`, and `Vec::<()>` where a value is made.
        let mut rest = rest.iter().filter(|it| !is(it, ':'));
        let opens = rest.next().is_some_and(|it| is(it, '<'));
        let nothing = rest.next().is_some_and(is_nothing);
        let ends = rest.next().is_some_and(|it| is(it, '>') || is(it, ','));
        if opens && nothing && ends {
            return vec![(at, OF_NOTHING.into())];
        }
    }
    Vec::new()
}

fn is(token: &TokenTree, sign: char) -> bool {
    matches!(token, TokenTree::Punct(it) if it.as_char() == sign)
}

fn is_nothing(token: &TokenTree) -> bool {
    matches!(token, TokenTree::Group(group)
        if group.delimiter() == Delimiter::Parenthesis && group.stream().is_empty())
}

/// `[()]`, a slice of nothing.
fn is_only_nothing(group: &Group) -> bool {
    let mut inside = group.stream().into_iter();
    inside.next().is_some_and(|it| is_nothing(&it)) && inside.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These types cross the socket inside the messages of a daemon, and no api crate reads
    /// their source.
    #[test]
    fn the_messages_of_the_core_keep_the_rules() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        let sources = ["src/persistence.rs", "src/workspace_wire.rs"];
        let mut broken = broken(folder, &sources).unwrap();
        // The compositor daemon still takes the second one as JSON, and a test there reads it.
        broken.retain(|it| !(it.contains("workspace_wire") && it.contains("serde_json")));
        assert!(broken.is_empty(), "\n{}\n", broken.join("\n"));
    }

    fn words(source: &str) -> Vec<(usize, String)> {
        let found = in_source(source).unwrap().into_iter();
        let word = |what: &str| what.split(':').next().unwrap().replace('`', "");
        found.map(|(line, what)| (line, word(&what))).collect()
    }

    #[test]
    fn each_rule_finds_its_mistake_however_it_is_written() {
        let broken = [
            (
                "#[serde(skip_serializing_if = \"Option::is_none\")]",
                "skip_serializing_if",
            ),
            ("#[serde(default, flatten)]", "flatten"),
            (
                "#[serde(untagged, rename_all = \"kebab-case\")]",
                "untagged",
            ),
            ("#[serde(tag = \"kind\", content = \"data\")]", "tag"),
            ("#[serde(skip_serializing)]", "skip_serializing"),
            ("#[serde(skip_deserializing)]", "skip_deserializing"),
            ("#[cfg_attr(feature = \"a\", serde(flatten))]", "flatten"),
            (
                "macro_rules! a { () => { #[serde(tag = \"t\")] enum A {} } }",
                "tag",
            ),
            ("make! { #[serde(untagged)] enum A {} }", "untagged"),
            ("struct A { b: Option<serde_json::Value> }", "serde_json"),
            ("use serde_json as other;", "serde_json"),
            ("struct A { b: Vec<()> }", "a list of ()"),
            (
                "type A = std::collections::VecDeque< ( ) >;",
                "a list of ()",
            ),
            ("struct A { b: Box<[()]> }", "a list of ()"),
        ];
        for (source, word) in broken {
            let source = format!("// one line\n{source}");
            assert_eq!(words(&source), [(2, word.to_owned())], "{source}");
        }
    }

    #[test]
    fn what_only_looks_like_a_mistake_is_none() {
        let kept = "
            //! No `#[serde(flatten)]`, no `serde_json::Value`, no `Vec<()>`.
            use serde::{Deserialize, Serialize};
            /// Not #[serde(untagged)].
            #[derive(Serialize, Deserialize)]
            #[serde(rename = \"tag\", rename_all = \"kebab-case\", deny_unknown_fields)]
            struct A { tag: u8, flatten: Vec<u8>, #[serde(skip, default)] untagged: () }
            fn a() -> Result<(), [(); 3]> { let text = \"serde_json\"; tag(text) }
            type B = (Event<()>, Vec<((), u8)>, [u8; 3]);
        ";
        assert_eq!(words(kept), []);
    }
}
