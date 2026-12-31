//! From the code to a kernel-checked proof and back: scan, approve, prove, gate,
//! with the real tools on the sample crates. Then one thing changes at a time,
//! and the gate must say no for that reason.
//!
//! These tests are ignored unless asked for; see `main.rs`.

use std::sync::OnceLock;

use crate::common::{Fixture, Run};

const PROOF: &str = include_str!("undo_proof.lean");
const PROOF_FILE: &str = "she3list-proofs/UndoSample/Proof.lean";
const MODEL: &str = "alloc.vec.Vec.pop";
const LOCK: &str = "lenses/tv/toolchain/flake.lock";
const UNDO: &str = "undo.newest_first";
const FRAMES: [&str; 2] = ["frame.round_trip", "frame.decode.canonical"];

fn approve_model(fixture: &Fixture) -> Run {
    let key = fixture.path("owner");
    let key = key.to_str().expect("UTF-8");
    fixture.tv(&[
        "approve", MODEL, "--model", "--key", key, "--as", "owner", "--yes",
    ])
}

/// Shows what the gate said, for the record of a run with `--nocapture`.
#[track_caller]
fn refused(fixture: &Fixture, case: &str, reasons: &[&str]) {
    let run = fixture.tv(&["gate"]);
    let text = run.fails_with("The gate fails.");
    for reason in reasons {
        assert!(text.contains(reason), "{case}: no {reason:?} in:\n{text}");
    }
    let said: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("FAIL") || l.trim_start().starts_with("- "))
        .collect();
    println!("MUST FAIL, {case}:\n    {}", said.join("\n    "));
}

/// Changes the pin of an input that none of our tools uses, so that nothing big
/// has to be built, and yet the lock file is another one.
fn change_the_pin(fixture: &Fixture) {
    let lock = fixture.read(LOCK);
    let mut lock: serde_json::Value = serde_json::from_str(&lock).expect("a lock file");
    let pin = &mut lock["nodes"]["fstar"]["locked"]["rev"];
    assert!(pin.is_string());
    *pin = "0".repeat(40).into();
    fixture.write(LOCK, &lock.to_string());
}

/// The undo sample: approved, proved and recorded. Built once.
fn undo() -> Fixture {
    static READY: OnceLock<Fixture> = OnceLock::new();
    READY
        .get_or_init(|| {
            let fixture = Fixture::sample("undo-sample");
            fixture.tv(&["scan"]).succeeds();
            fixture.approve(UNDO, "owner").succeeds();
            approve_model(&fixture).succeeds();
            fixture.write(PROOF_FILE, PROOF);
            fixture.tv(&["prove"]).succeeds();
            fixture
        })
        .copy()
}

/// The frame codec: approved, checked with Kani and recorded. Built once.
fn frames() -> Fixture {
    static READY: OnceLock<Fixture> = OnceLock::new();
    READY
        .get_or_init(|| {
            let fixture = Fixture::sample("frame-codec");
            fixture.tv(&["scan"]).succeeds();
            for id in FRAMES {
                fixture.approve(id, "owner").succeeds();
            }
            fixture.tv(&["prove"]).succeeds();
            fixture
        })
        .copy()
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn a_proved_function_passes_and_its_documents_are_in_the_ledger() {
    let fixture = undo();
    let text = fixture.tv(&["gate"]).succeeds();
    assert!(
        text.contains("pass  undo.newest_first (T4 Proved)"),
        "{text}"
    );
    println!("MUST PASS, T4:\n{text}");

    let text = fixture.tv(&["status"]).succeeds();
    for part in [
        "undo.newest_first: proved",
        "kernel-checked: current",
        "rests on the hand-written model alloc.vec.Vec.pop (verification/models/\
         alloc.vec.Vec.pop.lean): trusted by signature, not proved",
    ] {
        assert!(text.contains(part), "no {part:?} in:\n{text}");
    }
    let text = fixture.tv(&["explain", UNDO]).succeeds();
    for part in [
        "It rests on the hand-written model alloc.vec.Vec.pop",
        "The statement gets its meaning from specs/undo.lean.",
        "from she3list-proofs/UndoSample/Proof.lean was stored",
        "proof undo.newest_first (behaviour, unreviewed)",
    ] {
        assert!(text.contains(part), "no {part:?} in:\n{text}");
    }

    // Every document is there, and is what its hash says.
    let document = |name: &str| -> String {
        let line = text.lines().find(|l| l.ends_with(&format!("  {name}")));
        let line = line.unwrap_or_else(|| panic!("no document {name} in:\n{text}"));
        let hash = line.split_whitespace().next().expect("hash");
        let content = fixture.tv(&["document", hash]).succeeds();
        let digest = tv_ledger::hashing::digest(content.as_bytes());
        assert_eq!(digest.to_string(), hash, "{name}");
        content
    };
    assert_eq!(document("Proof.lean"), PROOF);
    assert!(document("Model.lean").contains("@hand_model.alloc.vec.Vec.pop"));
    assert!(document("Spec.lean").contains("theorem contract_undo_newest_first"));
    assert!(document("axioms.txt").contains("contract_undo_newest_first"));
    assert!(document("comparator.json").contains("accepted"));
    assert!(document("log/charon.log").contains("undo-sample"));
    document("Definitions/m_specs_undo_lean.lean");
    document("Models/m_alloc_vec_Vec_pop.lean");

    // What was signed, what the kernel checked and what is in the repository
    // are the same bytes.
    let result: serde_json::Value = serde_json::from_str(&document("result.json")).expect("result");
    for (key, name) in [
        ("request", "request.json"),
        ("spec", "Spec.lean"),
        ("proof", "Proof.lean"),
        ("model", "Model.lean"),
    ] {
        let digest = tv_ledger::hashing::digest(document(name).as_bytes());
        assert_eq!(result["sha256"][key], digest.to_string(), "{name}");
    }
    let hashes = &result["contracts"][0];
    for key in ["statement_hash", "code_hash"] {
        let hash = hashes[key].as_str().expect("hash");
        assert!(text.contains(hash), "{key} {hash} in:\n{text}");
    }
    let lock = tv_ledger::hashing::digest(fixture.read(LOCK).as_bytes());
    assert_eq!(result["toolchain"]["flake_lock_sha256"], lock.to_string());
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn changed_code_fails_and_a_wrong_function_cannot_be_proved() {
    let fixture = undo();
    fixture.edit("Some(revision) => revision,", "Some(_) => current,");
    refused(
        &fixture,
        "changed function body",
        &["kernel-checked evidence is stale: code changed"],
    );
    fixture
        .tv(&["prove"])
        .fails_with("the proof does not compile");
    refused(
        &fixture,
        "wrong function, checked again",
        &[
            "kernel-checked evidence is failed",
            "it failed: proof-build",
        ],
    );
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn a_changed_statement_or_definition_or_pin_fails() {
    let fixture = undo();
    fixture.edit("without_newest stack\n", "without_newest stack ∧ True\n");
    let reasons = [
        "no valid signed approval for the current statement",
        "kernel-checked evidence is stale: statement",
    ];
    refused(&fixture, "changed statement", &reasons);

    // The words of the statement stay; what they mean changes.
    let fixture = undo();
    fixture.edit_file("specs/undo.lean", "stack.val.dropLast", "stack.val.tail");
    refused(&fixture, "changed definition", &reasons);

    let fixture = undo();
    change_the_pin(&fixture);
    refused(
        &fixture,
        "changed toolchain pin",
        &["kernel-checked evidence is stale: toolchain changed"],
    );
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn a_removed_approval_fails() {
    let fixture = undo();
    fixture.forge("DELETE FROM approval WHERE statement_hash = (SELECT statement_hash FROM spec)");
    refused(
        &fixture,
        "removed approval",
        &["no valid signed approval for the current statement"],
    );
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn sorry_fails_and_a_forged_row_does_not_help() {
    let fixture = undo();
    let start = PROOF.find("  intro stack").expect("the proof");
    let end = PROOF.find("\nend undo_sample").expect("the end");
    let sorry = format!("{}  sorry\n{}", &PROOF[..start], &PROOF[end..]);
    fixture.write(PROOF_FILE, &sorry);
    fixture.tv(&["prove"]).fails_with("FAIL  undo.newest_first");
    refused(
        &fixture,
        "proof with sorry",
        &["kernel-checked evidence is failed", "it failed: guard"],
    );

    fixture.forge("UPDATE \"check\" SET result = 'passed', detail = '', axioms = 'propext'");
    let text = fixture.tv(&["status"]).succeeds();
    assert!(text.contains("kernel-checked: current"), "{text}");
    refused(&fixture, "tampered check row", &["it failed: guard"]);

    // Recording the good proof again puts it back in force.
    fixture.write(PROOF_FILE, PROOF);
    fixture.tv(&["prove"]).succeeds();
    fixture.tv(&["gate"]).succeeds();

    fixture.forge("UPDATE document SET content = x'00' WHERE kind = 'proof'");
    let run = fixture.tv(&["gate"]);
    assert_eq!(run.code, Some(2), "{}", run.text);
    assert!(run.text.contains("was altered"), "{}", run.text);
    println!(
        "MUST FAIL, tampered proof document:\n    {}",
        run.text.trim()
    );
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn a_changed_model_fails_until_it_is_signed_and_proved_again() {
    let fixture = undo();
    let file = "verification/models/alloc.vec.Vec.pop.lean";
    fixture.edit_file(file, "takes the last", "removes the last");
    let missing = "the hand-written model alloc.vec.Vec.pop (verification/models/\
                   alloc.vec.Vec.pop.lean) has no valid signed approval";
    refused(
        &fixture,
        "changed hand-written model",
        &[missing, "stale: toolchain"],
    );
    // A new proof run does not replace the signature.
    fixture.tv(&["prove"]).succeeds();
    refused(
        &fixture,
        "unapproved hand-written model",
        &[
            missing,
            "it rests on the hand-written model alloc.vec.Vec.pop",
        ],
    );
    let text = fixture.tv(&["status"]).succeeds();
    assert!(text.contains("undo.newest_first: unproved"), "{text}");
    approve_model(&fixture).succeeds();
    fixture.tv(&["gate"]).succeeds();
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn exported_approvals_make_a_fresh_ledger_pass() {
    let fixture = undo();
    let folder = fixture.path("approvals");
    let folder = folder.to_str().expect("UTF-8");
    fixture.tv(&["approvals", "export", folder]).succeeds();
    std::fs::remove_file(fixture.path("ledger.db")).expect("ledger");

    // One tampered file: nothing is imported, and the gate still says no.
    let entries = std::fs::read_dir(folder).expect("folder");
    let mut names = entries.map(|e| e.expect("entry").file_name().into_string().expect("name"));
    let name = names.find(|n| n.starts_with(UNDO)).expect("the approval");
    let name = format!("approvals/{name}");
    let good = fixture.read(&name);
    fixture.write(&name, &good.replace("removes only that one", "more"));
    let text = fixture
        .tv(&["approvals", "import", folder])
        .fails_with("another hash than the one that was signed");
    println!("MUST FAIL, tampered approval file:\n    {}", text.trim());
    fixture.tv(&["prove"]).succeeds();
    refused(
        &fixture,
        "fresh ledger without approvals",
        &["no valid signed approval for the current statement"],
    );

    fixture.write(&name, &good);
    fixture.tv(&["approvals", "import", folder]).succeeds();
    let text = fixture.tv(&["gate"]).succeeds();
    println!("MUST PASS, imported approvals:\n{text}");
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn a_bounded_check_passes_and_every_change_fails() {
    let fixture = frames();
    let text = fixture.tv(&["gate"]).succeeds();
    assert!(text.contains("pass  frame.round_trip (T3"), "{text}");
    println!("MUST PASS, T3:\n{text}");
    let text = fixture.tv(&["explain", FRAMES[0]]).succeeds();
    for name in ["kani.json", "result.json", "log/kani.log"] {
        assert!(text.contains(&format!("  {name}\n")), "{name} in:\n{text}");
    }

    let statement = "no valid signed approval for the current statement";
    let fixture = frames();
    fixture.forge("DELETE FROM approval");
    refused(&fixture, "T3 removed approval", &[statement]);

    // A weaker harness is another claim.
    let fixture = frames();
    fixture.edit_file(
        "src/verification.rs",
        "None => assert!(header.body_len > MAX_BODY),",
        "None => {}",
    );
    refused(
        &fixture,
        "T3 changed harness",
        &[statement, "bounded-checked evidence is stale: statement"],
    );

    let fixture = frames();
    change_the_pin(&fixture);
    refused(
        &fixture,
        "T3 changed toolchain pin",
        &["bounded-checked evidence is stale: toolchain"],
    );
}

#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn a_wrong_function_fails_its_bounded_check() {
    let fixture = frames();
    fixture.edit("if body_len > MAX_BODY {", "if body_len > MAX_BODY + 1 {");
    refused(
        &fixture,
        "T3 changed function body",
        &["bounded-checked evidence is stale: code"],
    );
    fixture
        .tv(&["prove"])
        .fails_with("harness verification::decode_is_total_and_canonical fails");
    fixture.forge("UPDATE \"check\" SET result = 'passed', detail = ''");
    let text = fixture.tv(&["status"]).succeeds();
    assert!(text.contains("bounded-checked: current"), "{text}");
    refused(
        &fixture,
        "T3 tampered check row",
        &["it failed: harness verification::decode_is_total_and_canonical fails"],
    );
}

/// A crate whose proofs are about another build than the default one, and of
/// whose contracts only some have a theorem.
#[test]
#[ignore = "slow: runs the Nix-built proof tools"]
fn some_theorems_pass_while_others_are_missing() {
    let fixture = Fixture::sample("focus-sample");
    // Not translatable, so the run also shows that the feature is left out.
    fixture.edit_file(
        "Cargo.toml",
        "[lints.rust]",
        "[features]\ndefault = [\"extra\"]\nextra = []\n\n\
         [package.metadata.tv]\nprove-without-default-features = true\n\n[lints.rust]",
    );
    let lib = fixture.read("lenses/tv/examples/focus-sample/src/lib.rs");
    let float = "\n/// Not for Lean.\n#[cfg(feature = \"extra\")]\n\
                 pub fn half(x: f64) -> f64 {\n    x / 2.0\n}\n";
    fixture.write(
        "lenses/tv/examples/focus-sample/src/lib.rs",
        &format!("{lib}{float}"),
    );
    fixture.write(
        "she3list-proofs/FocusSample/Proof.lean",
        "import FocusSample.Model\nopen Aeneas Aeneas.Std Result\nnamespace focus_sample\n\n\
         theorem contract_focus_next_total : ∀ (cur len : Std.Usize),\n    \
         ∃ r, focus_next cur len = .ok r ∧ (0 < len.val → r.val < len.val) := by\n  \
         intro cur len\n  \
         have h : focus_next cur len ⦃ r => 0 < len.val → r.val < len.val ⦄ := by\n    \
         unfold focus_next\n    step*\n  \
         cases hr : focus_next cur len <;> simp_all\n\nend focus_sample\n",
    );
    let text = fixture
        .tv(&["prove"])
        .fails_with("the proof file has no theorem for it");
    assert!(text.contains("pass  focus.next.total"), "{text}");
    assert!(text.contains("FAIL  focus.next.forward"), "{text}");
    let text = fixture.tv(&["status"]).succeeds();
    assert!(text.contains("kernel-checked: current"), "{text}");
    println!("SOME PASS:\n{text}");
}
