//! The scanner and the commands that only read.

use crate::common::Fixture;
use tv::scan::Scan;
use tv::workspace::Workspace;

fn scan(fixture: &Fixture) -> Scan {
    let workspace = Workspace::load(&fixture.path("ws")).expect("workspace");
    Scan::of(&workspace).expect("scan")
}

/// A crate that uses its parts in ways a call graph can miss.
const PARTS: &str = r#"
use tv_contract::contract;
use shapes::area as size;
mod shapes;
mod limits { pub const LIMIT: u32 = 3; }

pub struct Meters(pub u32);
impl std::ops::Add for Meters {
    type Output = Self;
    fn add(self, other: Self) -> Self { Self(self.0 + other.0) }
}
impl Drop for Meters { fn drop(&mut self) { let _ = "dropped"; } }

macro_rules! hidden { () => { fn made_by_macro() -> u32 { 5 } } }
hidden!();

trait Scale { fn scale(&self) -> u32; }
impl Scale for u32 { fn scale(&self) -> u32 { *self * 10 } }

#[contract(id = "parts.total", promise = "It adds.", statement = "True", tier = T1)]
pub fn total(a: Meters, b: Meters) -> u32 {
    let sum = a + b;
    println!("{LIMIT}", LIMIT = limits::LIMIT);
    size(sum.0) + made_by_macro() + sum.0.scale() + include_str!("data.txt").len() as u32
}

#[contract(id = "parts.alone", promise = "It is alone.", statement = "True", tier = T1)]
pub fn alone() -> u32 { 1 }
"#;

const SHAPES: &str = "//! Shapes.\npub fn area(x: u32) -> u32 { x * x }\n\
    tv_contract::module_contract! { id = \"parts.shapes\", promise = \"Areas are squares.\", \
    statement_file = \"specs/shapes.lean\", tier = T1 }\n";

fn parts() -> Fixture {
    let fixture = Fixture::with(PARTS);
    fixture.write("ws/src/shapes.rs", SHAPES);
    fixture.write("ws/src/data.txt", "data");
    fixture.write("ws/specs/shapes.lean", "∀ x, area x = x * x\n");
    fixture
}

#[test]
fn finds_contracts_on_functions_and_modules() {
    let fixture = parts();
    let scan = scan(&fixture);
    assert_eq!(scan.problems, [""; 0]);
    let found: Vec<_> = scan
        .specs
        .iter()
        .map(|s| (s.spec.id.as_str(), s.spec.item.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("parts.alone", "demo::alone"),
            ("parts.shapes", "demo::shapes"),
            ("parts.total", "demo::total"),
        ]
    );
    let shapes = scan.spec("parts.shapes").expect("module contract");
    assert_eq!(shapes.statement, "∀ x, area x = x * x\n");
    assert!(shapes.spec.location.starts_with("src/shapes.rs:"));
}

#[test]
fn the_code_hash_covers_everything_the_item_uses() {
    let fixture = parts();
    let original = fixture.read("ws/src/lib.rs");
    let before = scan(&fixture);
    let hash = |scan: &Scan, id: &str| scan.spec(id).expect(id).spec.code;
    let changed = |what: &str| {
        let after = scan(&fixture);
        assert_ne!(
            hash(&after, "parts.total"),
            hash(&before, "parts.total"),
            "{what}"
        );
        assert_eq!(
            hash(&after, "parts.alone"),
            hash(&before, "parts.alone"),
            "{what}"
        );
    };
    for (what, from, to) in [
        ("an operator", "self.0 + other.0", "self.0 - other.0"),
        ("a destructor", "\"dropped\"", "\"gone\""),
        ("a constant", "LIMIT: u32 = 3", "LIMIT: u32 = 4"),
        ("a function from a macro", "{ 5 }", "{ 6 }"),
        ("a trait method", "*self * 10", "*self * 20"),
        (
            "a type",
            "pub struct Meters(pub u32)",
            "pub struct Meters(pub u64)",
        ),
        (
            "an attribute of a module",
            "mod limits {",
            "#[allow(unused)] mod limits {",
        ),
    ] {
        fixture.edit(from, to);
        changed(what);
        fixture.write("ws/src/lib.rs", &original);
    }
    fixture.write("ws/src/data.txt", "other data");
    changed("an included file");
    fixture.write("ws/src/data.txt", "data");
    fixture.write("ws/src/shapes.rs", &SHAPES.replace("x * x }", "x + x }"));
    changed("a renamed function in another file");
}

#[test]
fn a_statement_file_is_part_of_the_statement() {
    let fixture = parts();
    let before = scan(&fixture);
    fixture.write("ws/specs/shapes.lean", "True\n");
    let after = scan(&fixture);
    let hashes = |scan: &Scan| {
        let spec = &scan.spec("parts.shapes").expect("spec").spec;
        (spec.statement, spec.code)
    };
    assert_ne!(hashes(&before).0, hashes(&after).0);
    assert_eq!(hashes(&before).1, hashes(&after).1);
    std::fs::remove_file(fixture.path("ws/specs/shapes.lean")).expect("file");
    fixture
        .tv(&["scan"])
        .fails_with("cannot read the statement");
}

#[test]
fn a_contract_the_scanner_cannot_read_is_a_problem() {
    let contract = r#"contract(id = "a.b", promise = "P.", statement = "s", tier = T1)"#;
    for (source, reason) in [
        (
            format!("macro_rules! m {{ () => {{ #[{contract}] fn f() {{}} }} }}"),
            "hidden in a macro",
        ),
        (
            format!("#[cfg_attr(all(), {contract})] fn f() {{}}"),
            "`cfg_attr`",
        ),
        (
            format!("#[cfg(test)] mod t {{ #[{contract}] fn f() {{}} }}"),
            "contract on test code",
        ),
        (
            "use tv_contract::contract as c;".to_owned(),
            "must not be renamed",
        ),
        (
            format!("#[{contract}] struct S;"),
            "not a function or module",
        ),
        (
            format!("#[{contract}] fn f() {{}} #[{contract}] fn g() {{}}"),
            "used twice",
        ),
        (
            "#[contract(id = \"a.b\")] fn f() {}".to_owned(),
            "the contract is not valid",
        ),
        ("mod missing;".to_owned(), "no file for `mod missing`"),
        (
            "#[verifies(\"a.b\")] #[test] fn t() {}".to_owned(),
            "which no contract has",
        ),
        ("#[verifies(\"a.b\")] fn t() {}".to_owned(), "is not a test"),
        (
            format!("#[{contract}] fn f() {{ include!(concat!(\"a\", \"b\")) }}"),
            "cannot follow",
        ),
    ] {
        let fixture = Fixture::with(&source);
        fixture.tv(&["scan"]).fails_with(reason);
        assert!(
            !fixture.path("ledger.db").exists(),
            "nothing is recorded: {source}"
        );
    }
}

#[test]
fn every_test_is_recorded_with_a_category() {
    let fixture = Fixture::new();
    fixture.write(
        "ws/tests/outer.rs",
        "macro_rules! cases { ($($n:ident)*) => { $(#[test] fn $n() {})* } }\n\
         cases!(one never_panics);\n",
    );
    let manifest = fixture.read("ws/Cargo.toml");
    fixture.write(
        "ws/Cargo.toml",
        &format!(
            "{}[[test]]\nname = \"own\"\nharness = false\n",
            manifest.replace("doctest = false\n", "")
        ),
    );
    // A program that integration tests can start, and a test program with its
    // own harness.
    fixture.write("ws/src/main.rs", "fn main() {}\n#[test]\nfn starts() {}\n");
    fixture.write("ws/tests/own.rs", "fn main() {}\n");
    let lib = fixture.read("ws/src/lib.rs");
    fixture.write(
        "ws/src/lib.rs",
        &format!("{lib}\n/// ```\n/// assert!(true);\n/// ```\npub fn d() {{}}\n"),
    );
    fixture.approve("demo.double", "owner").succeeds();
    let text = fixture.tv(&["test"]).succeeds();
    assert!(
        text.contains("7 passed, 0 failed, 0 ignored; 1 name a specification"),
        "{text}"
    );
    let text = fixture.tv(&["status"]).succeeds();
    for line in [
        "demo.double: tested",
        "tested: current",
        "signed for the current statement",
        "Tests: 7; 7 unreviewed, 0 flagged, 7 without an explanation",
        "behaviour: 5",
        "panic_freedom: 1",
        "round_trip: 1",
    ] {
        assert!(text.contains(line), "no {line:?} in:\n{text}");
    }
}

#[test]
fn explain_tells_the_whole_story() {
    let fixture = Fixture::new().ready();
    let text = fixture.tv(&["explain", "demo.double"]).succeeds();
    for part in [
        "Promise: Doubling a small number gives twice the number.",
        "∀ x, x < 128 → double x = 2 * x",
        "It claims T1 Tested: tests that name it pass.",
        "The ledger supports: tested.",
        "owner signed the statement",
        "unit test tests::doubles passed",
        "test demo lib tests::doubles (behaviour, unreviewed): no explanation yet",
    ] {
        assert!(text.contains(part), "no {part:?} in:\n{text}");
    }
    let run = fixture.tv(&["explain", "demo.nothing"]);
    assert_eq!(run.code, Some(2), "{}", run.text);
}

#[test]
fn a_statement_hash_can_be_checked_by_hand() {
    let fixture = Fixture::new();
    let scan = scan(&fixture);
    let now = scan.spec("demo.double").expect("spec");
    assert_eq!(
        now.statement_document,
        "she3list-tv statement v2\nid: demo.double\nitem: demo::double\ntier: T1\n\
         promise: Doubling a small number gives twice the number.\nstatement:\n\
         ∀ x, x < 128 → double x = 2 * x"
    );
    assert_eq!(
        tv_ledger::hashing::content_hash(now.statement_document.as_bytes()).0,
        now.spec.statement.0
    );
}

#[test]
fn which_build_is_proved_is_part_of_the_code_hash() {
    let fixture = Fixture::new();
    let manifest = fixture.read("ws/Cargo.toml");
    let before = scan(&fixture);
    assert!(before.problems.is_empty(), "{:?}", before.problems);
    let set = |line: &str| {
        let text = format!("{manifest}[package.metadata.tv]\n{line}\n");
        fixture.write("ws/Cargo.toml", &text);
    };
    set("prove-without-default-features = true");
    let after = scan(&fixture);
    assert_ne!(before.specs[0].spec.code, after.specs[0].spec.code);
    assert_eq!(
        before.specs[0].spec.statement,
        after.specs[0].spec.statement
    );
    set("prove-without-default-features = false");
    let same = scan(&fixture);
    assert_eq!(before.specs[0].spec.code, same.specs[0].spec.code);

    set("prove-without-defaults = true");
    let run = fixture.tv(&["scan"]);
    assert_eq!(run.code, Some(2), "{}", run.text);
    let reason = "package.metadata.tv has no setting prove-without-defaults";
    assert!(run.text.contains(reason), "{}", run.text);
}
