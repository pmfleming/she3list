//! The exact inputs of the three claim hashes.
//!
//! Each hash is the SHA-256 digest of a plain-text document that is also kept
//! in the ledger. A person can therefore read what a hash covers, and check it
//! with `sha256sum`.

use crate::hash::Digest;
use crate::tier::Tier;

const STATEMENT_HEADER: &str = "she3list-tv statement v1\n";
const RETIREMENT_HEADER: &str = "she3list-tv retirement v1\n";

/// Everything a human approves: which item, how strongly, in which words, and
/// the formal statement.
///
/// The statement comes last and runs to the end, and no earlier field can hold
/// a line break, so two different claims never give the same document.
pub fn statement(id: &str, item: &str, tier: Tier, promise: &str, statement: &str) -> String {
    format!(
        "{STATEMENT_HEADER}id: {}\nitem: {}\ntier: {}\npromise: {}\nstatement:\n{statement}",
        line(id),
        line(item),
        tier.code(),
        line(promise),
    )
}

/// What a human signs to withdraw an approved specification from the code.
pub fn retirement(id: &str) -> String {
    format!("{RETIREMENT_HEADER}id: {}\n", line(id))
}

/// The identifier a statement document speaks about.
pub fn statement_id(document: &str) -> Option<&str> {
    identifier(document, STATEMENT_HEADER)
}

/// The identifier a retirement document speaks about.
pub fn retirement_id(document: &str) -> Option<&str> {
    identifier(document, RETIREMENT_HEADER)
}

fn identifier<'a>(document: &'a str, header: &str) -> Option<&'a str> {
    let rest = document.strip_prefix(header)?.strip_prefix("id: ")?;
    rest.split_once('\n').map(|(id, _)| id)
}

/// One piece of source that the item uses, with the digest of its tokens.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CodePart {
    pub label: String,
    pub digest: Digest,
}

/// The item, everything it may call, and the external packages behind it.
/// The order of `parts` and `packages` does not matter.
pub fn code(item: &str, parts: &[CodePart], packages: &[String]) -> String {
    let mut lines: Vec<String> = parts
        .iter()
        .map(|part| format!("part {} {}\n", part.digest, line(&part.label)))
        .chain(packages.iter().map(|p| format!("package {}\n", line(p))))
        .collect();
    lines.sort();
    format!(
        "she3list-tv code v1\nitem: {}\n{}",
        line(item),
        lines.concat()
    )
}

/// The labels whose lines differ between two code documents.
pub fn code_differences(old: &str, new: &str) -> Vec<String> {
    fn only_in<'a>(a: &'a str, b: &str) -> impl Iterator<Item = &'a str> {
        let other: Vec<String> = b.lines().map(str::to_owned).collect();
        a.lines().filter(move |l| !other.iter().any(|o| o == l))
    }
    let mut labels: Vec<String> = only_in(old, new)
        .chain(only_in(new, old))
        .map(|l| match l.strip_prefix("part ") {
            Some(part) => part.split_once(' ').map_or(part, |(_, label)| label),
            None => l,
        })
        .map(str::to_owned)
        .collect();
    labels.sort();
    labels.dedup();
    labels
}

/// The tools and settings a checker ran with.
pub fn toolchain(checker: &str, entries: &[(String, String)]) -> String {
    let mut lines: Vec<String> = entries
        .iter()
        .map(|(key, value)| format!("{}: {}\n", line(key), line(value)))
        .collect();
    lines.sort();
    format!(
        "she3list-tv toolchain v1\nchecker: {}\n{}",
        line(checker),
        lines.concat()
    )
}

/// Keeps a value on one line. Backslashes are escaped too, so that different
/// values stay different.
fn line(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> String {
        statement("kit.a", "kit::a", Tier::T4, "It works.", "∀ x, a x = x")
    }

    #[test]
    fn every_statement_field_changes_the_document() {
        let variants = [
            statement("kit.b", "kit::a", Tier::T4, "It works.", "∀ x, a x = x"),
            statement("kit.a", "kit::b", Tier::T4, "It works.", "∀ x, a x = x"),
            statement("kit.a", "kit::a", Tier::T1, "It works.", "∀ x, a x = x"),
            statement("kit.a", "kit::a", Tier::T4, "It worked.", "∀ x, a x = x"),
            statement("kit.a", "kit::a", Tier::T4, "It works.", "∀ x, a x = x "),
        ];
        for variant in variants {
            assert_ne!(variant, sample());
        }
    }

    #[test]
    fn a_line_break_cannot_forge_another_field() {
        let forged = statement("kit.a", "kit::a\ntier: T4", Tier::T1, "P.", "s");
        let honest = statement("kit.a", "kit::a", Tier::T4, "P.", "s");
        assert_ne!(forged, honest);
        assert!(!forged.contains("\ntier: T4\n"));
        assert_ne!(line("a\nb"), line("a\\nb"));
    }

    #[test]
    fn identifiers_come_back_out() {
        assert_eq!(statement_id(&sample()), Some("kit.a"));
        assert_eq!(retirement_id(&retirement("kit.a")), Some("kit.a"));
        assert_eq!(retirement_id(&sample()), None);
        assert_eq!(statement_id(&retirement("kit.a")), None);
    }

    #[test]
    fn code_ignores_order_and_names_what_changed() {
        let part = |label: &str, n| CodePart {
            label: label.into(),
            digest: Digest([n; 32]),
        };
        let one = code("kit::a", &[part("a", 1), part("b", 2)], &["serde 1".into()]);
        let same = code("kit::a", &[part("b", 2), part("a", 1)], &["serde 1".into()]);
        let changed = code("kit::a", &[part("a", 1), part("b", 3)], &["serde 1".into()]);
        assert_eq!(one, same);
        assert_ne!(one, changed);
        assert_eq!(code_differences(&one, &changed), ["b"]);
    }
}
