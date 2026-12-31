//! Review cards.

use crate::common::Fixture;

#[test]
fn every_test_has_a_card_that_a_person_can_fill_in_and_review() {
    let fixture = Fixture::new().ready();
    let list = |fixture: &Fixture| fixture.tv(&["cards"]).succeeds();
    let text = list(&fixture);
    for line in [
        "test     behaviour             unreviewed, unexplained  demo lib tests::doubles",
        "test     round_trip            unreviewed, unexplained  demo lib tests::round_trip_of_nothing",
        "Tests: 2; 2 unreviewed, 0 flagged, 2 without an explanation",
    ] {
        assert!(text.contains(line), "no {line:?} in:\n{text}");
    }

    let card = ["review", "tests::doubles", "--as", "owner"];
    let run = fixture.tv(&card);
    assert_eq!(run.code, Some(2), "{}", run.text);
    assert!(run.text.contains("no explanation yet"), "{}", run.text);
    fixture
        .tv(&[
            "card",
            "tests::doubles",
            "--explain",
            "Doubles four and expects eight.",
            "--by",
            "an agent",
            "--category",
            "invariant",
        ])
        .succeeds();
    fixture.tv(&card).succeeds();
    let text = fixture.tv(&["card", "tests::doubles"]).succeeds();
    for part in [
        "Covers:      demo.double: Doubling a small number gives twice the number.",
        "Category:    invariant (chosen by",
        "Explanation: Doubles four and expects eight.",
        "written by an agent",
        "Review:      reviewed by owner on 20",
    ] {
        assert!(text.contains(part), "no {part:?} in:\n{text}");
    }
    let text = fixture.tv(&["cards", "--unreviewed"]).succeeds();
    assert!(!text.contains("tests::doubles"), "{text}");
    let text = fixture.tv(&["explain", "demo.double"]).succeeds();
    assert!(
        text.contains("(invariant, reviewed): Doubles four and expects eight."),
        "{text}"
    );

    // Running the tests again changes no card.
    fixture.tv(&["test"]).succeeds();
    assert!(list(&fixture).contains("invariant             reviewed by owner"));

    // A new explanation, or a changed test, needs a new look.
    fixture
        .tv(&["card", "tests::doubles", "--explain", "Other.", "--by", "x"])
        .succeeds();
    assert!(list(&fixture).contains("invariant             unreviewed  demo lib tests::doubles"));
    fixture.tv(&card).succeeds();
    fixture.edit("super::double(4), 8", "super::double(5), 10");
    let text = fixture.tv(&["card", "tests::doubles"]).succeeds();
    assert!(text.contains("Review:      unreviewed"), "{text}");
    assert!(
        text.contains("an earlier version was reviewed by owner"),
        "{text}"
    );
}

#[test]
fn proofs_and_harnesses_are_listed_before_anything_ran() {
    let fixture = Fixture::with(
        r#"
#[tv_contract::contract(id = "demo.one", promise = "P.", statement = "one = 1", tier = T4)]
pub fn one() -> u8 { 1 }
#[tv_contract::contract(id = "demo.two", promise = "P.", statement = "two = 2", tier = T3)]
pub fn two() -> u8 { 2 }
#[cfg(kani)]
mod proofs {
    #[tv_contract::verifies("demo.two", category = panic_freedom)]
    #[kani::proof]
    fn holds() { assert_eq!(super::two(), 2); }
}
"#,
    );
    fixture.tv(&["scan"]).succeeds();
    let text = fixture.tv(&["cards"]).succeeds();
    for line in [
        "proof    behaviour             unreviewed, unexplained  demo.one",
        "harness  panic_freedom         unreviewed, unexplained  demo proofs::holds",
    ] {
        assert!(text.contains(line), "no {line:?} in:\n{text}");
    }
}
