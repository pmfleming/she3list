//! From the contracts to Lean: which text may stand in a statement or in a
//! hand-written file, and the exact files that a kernel check compiles.
//!
//! The text rules are a first line of defence. What decides is Lean itself: the
//! comparator, the axiom list, and the trace of what each statement rests on.

/// Words that end a statement, start another command, change how text is read,
/// or claim something without proof.
const COMMANDS: &[&str] = &[
    "abbrev",
    "admit",
    "attribute",
    "axiom",
    "class",
    "csimp",
    "declare_syntax_cat",
    "def",
    "elab",
    "elab_rules",
    "end",
    "example",
    "export",
    "extern",
    "implemented_by",
    "import",
    "inductive",
    "infix",
    "infixl",
    "infixr",
    "initialize",
    "builtin_initialize",
    "instance",
    "lemma",
    "macro",
    "macro_rules",
    "mutual",
    "namespace",
    "native_decide",
    "notation",
    "opaque",
    "open",
    "postfix",
    "prefix",
    "private",
    "run_cmd",
    "run_elab",
    "run_meta",
    "section",
    "set_option",
    "simproc",
    "sorry",
    "sorryAx",
    "structure",
    "syntax",
    "theorem",
    "universe",
    "unsafe",
    "variable",
    "_root_",
];

/// The commands that a hand-written file needs.
const DEFINITIONS: &[&str] = &[
    "abbrev",
    "class",
    "def",
    "inductive",
    "instance",
    "lemma",
    "mutual",
    "end",
    "open",
    "structure",
    "theorem",
    "variable",
    "universe",
];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '\'' | '!' | '?')
}

/// Every word that does not follow a full stop: `h.end` names a field.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !is_word(c) && c != '.')
        .filter_map(|path| path.split('.').next())
        .filter(|word| !word.is_empty())
}

/// Whether `text` mentions `name` as a word of its own, also inside a path.
pub fn mentions(text: &str, name: &str) -> bool {
    text.split(|c: char| !is_word(c)).any(|word| word == name)
}

/// A `#` that starts a command, unlike the one in `0#usize`.
fn has_hash_command(text: &str) -> bool {
    let mut before = ' ';
    text.chars().any(|c| {
        let found = c == '#' && !is_word(before);
        before = c;
        found
    })
}

/// Replaces comments, which nest, with spaces.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut depth = 0_usize;
    while let Some(c) = rest.chars().next() {
        let mut width = c.len_utf8();
        if rest.starts_with("/-") {
            depth += 1;
            width = 2;
            out.push(' ');
        } else if depth > 0 {
            if rest.starts_with("-/") {
                depth -= 1;
                width = 2;
            }
        } else if rest.starts_with("--") {
            width = rest.find('\n').unwrap_or(rest.len());
        } else {
            out.push(c);
        }
        rest = rest.get(width..).unwrap_or_default();
    }
    out
}

/// Whether a formal statement is one Lean proposition and nothing else.
pub fn check_statement(statement: &str) -> Result<(), String> {
    for token in [":=", "--", "/-", "\""] {
        if statement.contains(token) {
            return Err(format!(
                "a Lean statement is one proposition: it must not contain `{token}`"
            ));
        }
    }
    let word = words(statement).find(|word| COMMANDS.contains(word) || *word == "by");
    if let Some(word) = word {
        return Err(format!(
            "a Lean statement is one proposition: `{word}` belongs to a proof or a command"
        ));
    }
    if has_hash_command(statement) {
        return Err("a Lean statement must not hold a `#` command".to_owned());
    }
    Ok(())
}

/// Whether a hand-written file holds only definitions, and lemmas about them.
/// A definition cannot make Lean inconsistent; an axiom could.
pub fn check_unit(text: &str) -> Result<(), String> {
    let code = without_comments(text);
    if code.trim().is_empty() {
        return Err("the file defines nothing".to_owned());
    }
    if code.contains('"') {
        return Err("a text literal may not stand in a hand-written file".to_owned());
    }
    let word = words(&code).find(|word| COMMANDS.contains(word) && !DEFINITIONS.contains(word));
    if let Some(word) = word {
        return Err(format!(
            "`{word}` may not stand in a hand-written file: it holds definitions and proved \
             lemmas only"
        ));
    }
    if has_hash_command(&code) {
        return Err("a `#` command may not stand in a hand-written file".to_owned());
    }
    // `end` closes a `mutual` block. Any other would leave the namespace that
    // the file is placed in.
    let count = |wanted: &str| words(&code).filter(|word| *word == wanted).count();
    if count("end") != count("mutual") {
        return Err("`end` may only close a `mutual` block".to_owned());
    }
    Ok(())
}

/// The theorem that proves a contract: `kit.focus.next` gives
/// `contract_kit_focus_next`.
pub fn theorem_name(id: &str) -> String {
    format!("contract_{}", id.replace('.', "_"))
}

/// The library that holds a crate's model and proofs: `kit_core` gives
/// `KitCore`.
pub fn library_name(crate_name: &str) -> String {
    crate_name
        .split(['_', '-'])
        .flat_map(|word| {
            let mut chars = word.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            first.into_iter().chain(chars)
        })
        .collect()
}

/// What a hand-written file is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnitKind {
    /// Definitions that statements use. Part of what a statement says.
    Definitions,
    /// A model of a library function that Aeneas does not know.
    Model,
}

impl UnitKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Definitions => "definitions",
            Self::Model => "model",
        }
    }

    const fn folder(self) -> &'static str {
        match self {
            Self::Definitions => "Definitions",
            Self::Model => "Models",
        }
    }
}

/// The module of a hand-written file, without the library's name. Two names can
/// give the same module; the caller refuses that.
pub fn unit_module(kind: UnitKind, name: &str) -> String {
    let word: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("{}.m_{word}", kind.folder())
}

/// How every generated file starts.
pub const GENERATED: &str = "-- Generated from ";

/// A hand-written file as Lean compiles it. `namespace` is the crate's.
pub fn unit_file(kind: UnitKind, library: &str, namespace: &str, text: &str) -> String {
    let (import, namespace) = match kind {
        UnitKind::Definitions => (format!("public import {library}.Model\n"), namespace),
        UnitKind::Model => (String::new(), "hand_model"),
    };
    format!(
        "{GENERATED}a hand-written file in the project repository. Do not edit.\n\
         module\n\
         public import Aeneas\n{import}\
         @[expose] public section\n\
         open Aeneas Aeneas.Std Result ControlFlow Error\n\
         noncomputable section\n\
         namespace {namespace}\n\n{}\n\nend {namespace}\n",
        text.trim()
    )
}

/// A contract as the specification file needs it.
#[derive(Clone, Copy, Debug)]
pub struct Claim<'a> {
    pub id: &'a str,
    pub promise: &'a str,
    pub statement: &'a str,
}

/// The specification file: one theorem for each contract, without a proof.
/// `modules` are the [definition modules](unit_module) that statements use.
pub fn specification(
    library: &str,
    namespace: &str,
    modules: &[String],
    claims: &[Claim<'_>],
) -> String {
    let mut out = format!(
        "{GENERATED}the contracts in the Rust source. Do not edit.\n\
         -- Every `sorry` stands for a proof that Proof.lean must supply.\n\
         import {library}.Model\n"
    );
    for module in modules {
        out.push_str(&format!("import {library}.{module}\n"));
    }
    out.push_str(&format!(
        "open Aeneas Aeneas.Std Result ControlFlow Error\nnamespace {namespace}\n"
    ));
    for claim in claims {
        // A promise is free text, so it must not be able to end the comment.
        let promise = claim.promise.replace("-/", "- /").replace("/-", "/ -");
        out.push_str(&format!(
            "\n/-- {}: {promise} -/\ntheorem {} :\n    {} :=\n  sorry\n",
            claim.id,
            theorem_name(claim.id),
            claim.statement.trim()
        ));
    }
    out.push_str(&format!("\nend {namespace}\n"));
    out
}

/// The definition files that a statement turned out to use although its
/// contract does not name them. Their text would escape the signature.
pub fn undeclared_definitions<'a>(used: &'a [String], declared: Option<&str>) -> Vec<&'a str> {
    used.iter()
        .map(String::as_str)
        .filter(|name| Some(*name) != declared)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_is_one_proposition() {
        for good in [
            "∀ (cur len : Std.Usize), ∃ r, focus_next cur len = .ok r",
            "∀ s, s.end = 0#usize ∧ by_id s",
        ] {
            assert_eq!(check_statement(good), Ok(()), "{good}");
        }
        for bad in [
            "True := trivial",
            "True := by trivial\ntheorem other : False",
            "True -- a remark",
            "True /- a remark -/",
            "by decide",
            "True\nend x\naxiom y : False",
            "True\n#eval 1",
            "(sorry : Prop)",
            "f \"x\"",
        ] {
            assert!(check_statement(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hand_written_files_only_define() {
        for good in [
            "def pop (n : Nat) := n -- drops the axiom of choice",
            "/- an axiom /- nested -/ sorry -/ def a := 1",
            "mutual\ndef a := 1\ndef b := 2\nend",
            "structure P where\n  x : Nat\ntheorem t : 1 = 1 := by decide",
        ] {
            assert_eq!(check_unit(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "-- only a remark",
            "axiom a : False",
            "def a : False := sorry",
            "/- -/ axiom a : False",
            "/-- text -- -/ axiom a : False",
            "def a := 1\nend hand_model\ndef b := 2",
            "notation \"x\" => 1",
            "macro_rules | x => y",
            "@[extern] def a := 1",
            "def _root_.x := 1",
            "#eval 1",
            "set_option autoImplicit true",
        ] {
            assert!(check_unit(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn mentions_whole_words_in_paths() {
        assert!(mentions("focus.next len = 1", "next"));
        assert!(mentions("(next len)", "next"));
        assert!(!mentions("next' len = nextly", "next"));
    }

    #[test]
    fn names() {
        assert_eq!(
            theorem_name("kit.focus.next_row"),
            "contract_kit_focus_next_row"
        );
        assert_eq!(library_name("kit_core"), "KitCore");
        assert_eq!(library_name("frame-codec"), "FrameCodec");
        assert_eq!(
            unit_module(UnitKind::Model, "alloc.vec.Vec.pop"),
            "Models.m_alloc_vec_Vec_pop"
        );
    }

    #[test]
    fn a_specification_holds_every_claim_and_no_proof() {
        let claim = |id| Claim {
            id,
            promise: "It ends -/ the comment.",
            statement: "\n    f = 1\n  ",
        };
        let text = specification(
            "Kit",
            "kit",
            &["Definitions.m_x".into()],
            &[claim("a.b"), claim("a.c")],
        );
        assert!(text.contains("import Kit.Model\nimport Kit.Definitions.m_x\n"));
        assert!(text.contains("theorem contract_a_b :\n    f = 1 :=\n  sorry\n"));
        assert_eq!(text.matches("sorry\n").count(), 2);
        assert_eq!(text.matches("-/").count(), 2, "{text}");
    }

    #[test]
    fn a_used_definition_must_be_declared() {
        let used = ["specs/a.lean".to_owned(), "specs/b.lean".to_owned()];
        assert_eq!(
            undeclared_definitions(&used, Some("specs/a.lean")),
            ["specs/b.lean"]
        );
        assert_eq!(undeclared_definitions(&used, None).len(), 2);
    }
}
