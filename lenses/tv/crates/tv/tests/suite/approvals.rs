//! Retirements, and approvals as files.

use crate::common::{Fixture, Run};

fn retire(fixture: &Fixture, key: &str) -> Run {
    let key = fixture.path(key);
    let key = key.to_str().expect("UTF-8");
    fixture.tv(&[
        "approve",
        "--retire",
        "demo.double",
        "--key",
        key,
        "--as",
        "owner",
        "--yes",
    ])
}

/// A workspace that passes, whose only approved contract was then replaced.
fn removed() -> Fixture {
    let fixture = Fixture::new().ready();
    let text = fixture.read("ws/src/lib.rs");
    let text = text.replace("\"demo.double\"", "\"demo.other\"");
    fixture.write("ws/src/lib.rs", &text);
    fixture.approve("demo.other", "owner").succeeds();
    fixture.tv(&["test"]).succeeds();
    fixture
}

const REMOVED: &str = "demo.double was approved but is no longer in the code";

#[test]
fn only_a_valid_signature_of_the_owner_retires_a_contract() {
    let fixture = removed();
    fixture.tv(&["gate"]).fails_with(REMOVED);

    // A stranger's key is refused, and leaves nothing behind.
    let run = retire(&fixture, "stranger");
    assert_eq!(run.code, Some(2), "{}", run.text);
    assert!(run.text.contains("may not approve"), "{}", run.text);
    fixture.tv(&["gate"]).fails_with(REMOVED);

    retire(&fixture, "owner").succeeds();
    fixture.tv(&["gate"]).succeeds();
    // The same document without a signature, or with the one of another
    // document, retires nothing.
    let of_retirement = "statement_hash IN (SELECT hash FROM document WHERE kind = 'retirement')";
    for signature in [
        "''",
        "'trust me'",
        "(SELECT signature FROM approval WHERE statement_hash = (SELECT statement_hash FROM spec \
         WHERE id = 'demo.other'))",
    ] {
        fixture.forge(&format!(
            "UPDATE approval SET signature = {signature} WHERE {of_retirement}"
        ));
        fixture.tv(&["gate"]).fails_with(REMOVED);
    }
}

#[test]
fn a_retirement_covers_only_what_was_approved_before_it() {
    let fixture = removed();
    let without = fixture.read("ws/src/lib.rs");
    retire(&fixture, "owner").succeeds();
    fixture.tv(&["gate"]).succeeds();

    // The contract returns in another form, is approved, and disappears again.
    let back = without
        .replace("\"demo.other\"", "\"demo.double\"")
        .replace("gives twice", "always gives twice");
    fixture.write("ws/src/lib.rs", &back);
    fixture.approve("demo.double", "owner").succeeds();
    fixture.write("ws/src/lib.rs", &without);
    fixture.tv(&["gate"]).fails_with(REMOVED);
    retire(&fixture, "owner").succeeds();
    fixture.tv(&["gate"]).succeeds();
}

#[test]
fn nothing_that_was_never_approved_can_be_retired() {
    let fixture = removed();
    fixture.forge("DELETE FROM approval");
    let run = retire(&fixture, "owner");
    assert_eq!(run.code, Some(2), "{}", run.text);
    assert!(run.text.contains("was ever approved"), "{}", run.text);
}

#[test]
fn approvals_survive_a_new_ledger() {
    let fixture = removed();
    retire(&fixture, "owner").succeeds();
    let text = fixture.tv(&["approvals", "export", "approvals"]).succeeds();
    assert!(text.contains("3 approvals exported"), "{text}");
    let folder = fixture.path("ws/approvals");
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .expect("folder")
        .map(|e| e.expect("entry").path())
        .collect();
    files.sort();
    let names: Vec<_> = files
        .iter()
        .map(|f| f.file_name().expect("name").to_string_lossy().into_owned())
        .collect();
    assert!(names[0].starts_with("demo.double.retirement."), "{names:?}");
    assert!(names[1].starts_with("demo.double.statement."), "{names:?}");
    assert!(names[2].starts_with("demo.other.statement."), "{names:?}");
    let before: Vec<String> = files
        .iter()
        .map(|f| std::fs::read_to_string(f).expect("file"))
        .collect();

    // Only the results have to be found out again.
    std::fs::remove_file(fixture.path("ledger.db")).expect("ledger");
    fixture.tv(&["approvals", "import", "approvals"]).succeeds();
    fixture
        .tv(&["gate"])
        .fails_with("tested evidence is missing");
    fixture.tv(&["test"]).succeeds();
    fixture.tv(&["gate"]).succeeds();

    // A second export gives the same files.
    fixture.tv(&["approvals", "export", "approvals"]).succeeds();
    let after: Vec<String> = files
        .iter()
        .map(|f| std::fs::read_to_string(f).expect("file"))
        .collect();
    assert_eq!(before, after);
}

#[test]
fn one_bad_approval_file_stops_the_import() {
    let fixture = removed();
    fixture.tv(&["approvals", "export", "approvals"]).succeeds();
    let folder = fixture.path("ws/approvals");
    let entries = std::fs::read_dir(&folder).expect("folder");
    let name = entries
        .map(|e| e.expect("entry").file_name().into_string().expect("name"))
        .find(|n| n.starts_with("demo.other"))
        .expect("the approval");
    let name = format!("ws/approvals/{name}");
    let good = fixture.read(&name);
    let hash = |text: &str| tv_ledger::hashing::digest(text.as_bytes()).to_string();
    let document = good.split_once("document:\n").expect("document").1;
    let document = document.strip_suffix('\n').expect("end");
    let weaker = document.replace("gives twice", "gives");
    let forged = good
        .replace(document, &weaker)
        .replace(&hash(document), &hash(&weaker));
    std::fs::remove_file(fixture.path("ledger.db")).expect("ledger");

    for (text, reason) in [
        (good.replace("gives twice", "gives"), "another hash"),
        // The hash fits the text, but nobody signed that hash.
        (forged, "the signature is not one of owner"),
        (
            good.replace("approver: owner", "approver: someone"),
            "the signature is not one of someone",
        ),
        (good.replace("kind: statement", "kind: model"), "complete"),
        (good[..good.len() / 2].to_owned(), "complete"),
    ] {
        assert_ne!(text, good);
        fixture.write(&name, &text);
        let text = fixture
            .tv(&["approvals", "import", "approvals"])
            .fails_with(reason);
        assert!(text.contains("0 approvals imported"), "{text}");
    }
    // Not even the good file next to it was taken.
    let text = fixture.tv(&["status"]).succeeds();
    assert!(!text.contains("signed for the current"), "{text}");
    fixture.write(&name, &good);
    fixture.tv(&["approvals", "import", "approvals"]).succeeds();

    // An invalid row is not exported.
    fixture.forge("UPDATE approval SET signature = 'trust me'");
    fixture
        .tv(&["approvals", "export", "approvals"])
        .fails_with("the signature is not valid");
}
