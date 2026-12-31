//! The exact inputs of the three claim hashes, and of everything else that a
//! human signs.
//!
//! Each hash is the SHA-256 digest of a plain-text document that is also kept
//! in the ledger. A person can therefore read what a hash covers, and check it
//! with `sha256sum`.

use crate::hash::{Digest, StatementHash};
use crate::tier::Tier;

const STATEMENT_HEADER: &str = "she3list-tv statement v2\n";
const RETIREMENT_HEADER: &str = "she3list-tv retirement v2\n";
const MODEL_HEADER: &str = "she3list-tv model v1\n";

/// Everything a human approves: which item, how strongly, in which words, the
/// formal statement, and every hand-written definition that gives the statement
/// its meaning.
///
/// The statement comes last and runs to the end, and no earlier field can hold
/// a line break, so two different claims never give the same document. The
/// order of `relies_on` does not matter.
pub fn statement(
    id: &str,
    item: &str,
    tier: Tier,
    promise: &str,
    relies_on: &[Part],
    statement: &str,
) -> String {
    let mut lines: Vec<String> = relies_on
        .iter()
        .map(|part| format!("relies on: {} {}\n", part.digest, line(&part.label)))
        .collect();
    lines.sort();
    format!(
        "{STATEMENT_HEADER}id: {}\nitem: {}\ntier: {}\npromise: {}\n{}statement:\n{statement}",
        line(id),
        line(item),
        tier.code(),
        line(promise),
        lines.concat(),
    )
}

/// What a human signs to withdraw approved statements from the code. It names
/// each statement, so an old retirement cannot cover a contract that was
/// written again and approved again.
pub fn retirement(id: &str, statements: &[StatementHash]) -> String {
    let mut lines: Vec<String> = statements
        .iter()
        .map(|hash| format!("statement: {hash}\n"))
        .collect();
    lines.sort();
    lines.dedup();
    format!("{RETIREMENT_HEADER}id: {}\n{}", line(id), lines.concat())
}

/// What a human signs to trust a hand-written model of a library function.
/// `text` runs to the end.
pub fn model(name: &str, text: &str) -> String {
    format!("{MODEL_HEADER}name: {}\ntext:\n{text}", line(name))
}

/// A signed document, by what it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signed {
    Statement {
        id: String,
    },
    Retirement {
        id: String,
        statements: Vec<StatementHash>,
    },
    Model {
        name: String,
    },
}

impl Signed {
    /// Reads the head of a document. `None` if it is not one that people sign.
    pub fn read(document: &str) -> Option<Self> {
        let field = |rest: &str, key: &str| -> Option<String> {
            let rest = rest.strip_prefix(key)?;
            rest.split_once('\n').map(|(value, _)| value.to_owned())
        };
        if let Some(rest) = document.strip_prefix(STATEMENT_HEADER) {
            let id = field(rest, "id: ")?;
            return Some(Self::Statement { id });
        }
        if let Some(rest) = document.strip_prefix(MODEL_HEADER) {
            let name = field(rest, "name: ")?;
            return Some(Self::Model { name });
        }
        let rest = document.strip_prefix(RETIREMENT_HEADER)?;
        let id = field(rest, "id: ")?;
        let statements = rest
            .lines()
            .skip(1)
            .map(|line| line.strip_prefix("statement: ")?.parse().ok())
            .collect::<Option<Vec<_>>>()?;
        Some(Self::Retirement { id, statements })
    }

    /// The identifier or name that the document speaks about.
    pub fn subject(&self) -> &str {
        match self {
            Self::Statement { id } | Self::Retirement { id, .. } => id,
            Self::Model { name } => name,
        }
    }

    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Statement { .. } => "statement",
            Self::Retirement { .. } => "retirement",
            Self::Model { .. } => "model",
        }
    }
}

const APPROVAL_HEADER: &str = "she3list-tv approval v1\n";
const SIGNATURE_START: &str = "-----BEGIN SSH SIGNATURE-----\n";
const SIGNATURE_END: &str = "-----END SSH SIGNATURE-----\n";

/// One approval as a text file that can be kept in a Git repository. It holds
/// only what the signature proves, so it has no date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalFile {
    pub hash: StatementHash,
    pub approver: String,
    pub signature: String,
    /// The signed document. It comes last and runs to the end.
    pub document: String,
}

impl ApprovalFile {
    /// `None` if a field could not be read back.
    pub fn write(&self) -> Option<String> {
        let kind = Signed::read(&self.document)?.kind();
        let text = format!(
            "{APPROVAL_HEADER}kind: {kind}\nhash: {}\napprover: {}\n{}document:\n{}\n",
            self.hash, self.approver, self.signature, self.document
        );
        (Self::read(&text).as_ref() == Some(self)).then_some(text)
    }

    /// Reads a file. This checks its form only; the hash and the signature are
    /// the caller's to verify.
    pub fn read(text: &str) -> Option<Self> {
        let rest = text.strip_prefix(APPROVAL_HEADER)?;
        let (kind, rest) = rest.strip_prefix("kind: ")?.split_once('\n')?;
        let (hash, rest) = rest.strip_prefix("hash: ")?.split_once('\n')?;
        let (approver, rest) = rest.strip_prefix("approver: ")?.split_once('\n')?;
        let body = rest.strip_prefix(SIGNATURE_START)?;
        let (body, document) = body.split_once(SIGNATURE_END)?;
        let document = document.strip_prefix("document:\n")?.strip_suffix('\n')?;
        if Signed::read(document)?.kind() != kind {
            return None;
        }
        Some(Self {
            hash: hash.parse().ok()?,
            approver: approver.to_owned(),
            signature: format!("{SIGNATURE_START}{body}{SIGNATURE_END}"),
            document: document.to_owned(),
        })
    }
}

/// One piece of source, with the digest of its content.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Part {
    pub label: String,
    pub digest: Digest,
}
/// The item, everything it may call, and the external packages behind it.
/// The order of `parts` and `packages` does not matter.
pub fn code(item: &str, parts: &[Part], packages: &[String]) -> String {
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

    fn part(label: &str, n: u8) -> Part {
        Part {
            label: label.into(),
            digest: Digest([n; 32]),
        }
    }

    fn sample() -> String {
        statement(
            "kit.a",
            "kit::a",
            Tier::T4,
            "It works.",
            &[],
            "∀ x, a x = x",
        )
    }

    #[test]
    fn every_statement_field_changes_the_document() {
        let text = "∀ x, a x = x";
        let variants = [
            statement("kit.b", "kit::a", Tier::T4, "It works.", &[], text),
            statement("kit.a", "kit::b", Tier::T4, "It works.", &[], text),
            statement("kit.a", "kit::a", Tier::T1, "It works.", &[], text),
            statement("kit.a", "kit::a", Tier::T4, "It worked.", &[], text),
            statement(
                "kit.a",
                "kit::a",
                Tier::T4,
                "It works.",
                &[],
                "∀ x, a x = x ",
            ),
            statement(
                "kit.a",
                "kit::a",
                Tier::T4,
                "It works.",
                &[part("d", 1)],
                text,
            ),
            statement(
                "kit.a",
                "kit::a",
                Tier::T4,
                "It works.",
                &[part("d", 2)],
                text,
            ),
        ];
        for (index, variant) in variants.iter().enumerate() {
            assert_ne!(*variant, sample());
            assert!(!variants[..index].contains(variant));
        }
        let parts = [part("a", 1), part("b", 2)];
        let swapped = [part("b", 2), part("a", 1)];
        assert_eq!(
            statement("kit.a", "kit::a", Tier::T4, "P.", &parts, text),
            statement("kit.a", "kit::a", Tier::T4, "P.", &swapped, text)
        );
    }

    #[test]
    fn a_line_break_cannot_forge_another_field() {
        let forged = statement("kit.a", "kit::a\ntier: T4", Tier::T1, "P.", &[], "s");
        let honest = statement("kit.a", "kit::a", Tier::T4, "P.", &[], "s");
        assert_ne!(forged, honest);
        assert!(!forged.contains("\ntier: T4\n"));
        assert_ne!(line("a\nb"), line("a\\nb"));
    }

    #[test]
    fn signed_documents_say_what_they_are() {
        let hash = |n| StatementHash(Digest([n; 32]));
        let read = |text: &str| Signed::read(text);
        assert_eq!(
            read(&sample()),
            Some(Signed::Statement { id: "kit.a".into() })
        );
        assert_eq!(
            read(&retirement("kit.a", &[hash(2), hash(1), hash(2)])),
            Some(Signed::Retirement {
                id: "kit.a".into(),
                statements: vec![hash(1), hash(2)]
            })
        );
        assert_eq!(
            read(&model("alloc.pop", "def x := 1")),
            Some(Signed::Model {
                name: "alloc.pop".into()
            })
        );
        assert_eq!(read(&format!("{}more\n", retirement("kit.a", &[]))), None);
        assert_eq!(read(&code("kit::a", &[], &[])), None);
    }

    #[test]
    fn approval_files_read_back() {
        let file = ApprovalFile {
            hash: StatementHash(Digest([7; 32])),
            approver: "owner".into(),
            signature: format!("{SIGNATURE_START}abc\ndef\n{SIGNATURE_END}"),
            document: sample(),
        };
        let text = file.write().expect("a file");
        assert_eq!(ApprovalFile::read(&text), Some(file.clone()));
        for broken in [
            text.replace("kind: statement", "kind: model"),
            text.replace("she3list-tv approval v1", "she3list-tv approval v9"),
            text.trim_end().to_owned(),
            text.replace(SIGNATURE_END, ""),
        ] {
            assert_eq!(ApprovalFile::read(&broken), None, "{broken}");
        }
        let forged = ApprovalFile {
            approver: "owner\nhash: 1".into(),
            ..file
        };
        assert_eq!(forged.write(), None);
    }

    #[test]
    fn code_ignores_order_and_names_what_changed() {
        let one = code("kit::a", &[part("a", 1), part("b", 2)], &["serde 1".into()]);
        let same = code("kit::a", &[part("b", 2), part("a", 1)], &["serde 1".into()]);
        let changed = code("kit::a", &[part("a", 1), part("b", 3)], &["serde 1".into()]);
        assert_eq!(one, same);
        assert_ne!(one, changed);
        assert_eq!(code_differences(&one, &changed), ["b"]);
    }
}
