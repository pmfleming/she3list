//! How `tv` reads the answer of an outside checker. Small scripts stand in for
//! `lean-check`; only this test program can supply them.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;

use tv::checker::{Checker, Request};
use tv::lean::LeanKernel;
use tv::scan::Scan;
use tv::tools::Tools;
use tv::workspace::Workspace;
use tv_policy::{Evidence, Hashes, RerunResult};

use crate::common::Fixture;

const LIB: &str = r#"
#[tv_contract::contract(id = "demo.one", promise = "P.", statement = "one = 1", tier = T4)]
pub fn one() -> u8 { 1 }
"#;

/// Answers with EXIT in its report about the request it got.
const REPORT: &str = r#"
sha() { sha256sum "$1" | cut -d' ' -f1; }
source=$(sed -n 's/.*"source_sha256": "\(.*\)".*/\1/p' "$2/request.json")
mkdir "$4"
cp "$2/request.json" "$2/lean/Spec.lean" "$4"
cp "$6" "$4/Proof.lean"
cat >"$4/result.json" <<JSON
{"schema": 2, "stage": "stage", "exit_code": $EXIT, "message": "because", "mutant": null,
 "sha256": {"request": "$(sha "$2/request.json")", "source": "$source",
            "spec": "$(sha "$2/lean/Spec.lean")", "proof": "$(sha "$6")"},
 "toolchain": $toolchain,
 "axioms_report": ["'demo.contract_demo_one' depends on axioms: [propext]"],
 "rests_on": [{"theorem": "demo.contract_demo_one", "modules": []}]}
JSON
"#;

fn check(fixture: &Fixture, script: &str) -> RerunResult {
    let script = format!(
        "#!/bin/sh\ntoolchain='{{\"flake_lock_sha256\": \"1\", \"program\": \"p\"}}'\n\
         if [ \"$1\" = --toolchain ]; then echo \"$toolchain\"; exit 0; fi\n{script}"
    );
    fixture.write("lean-check", &script);
    let path = fixture.path("lean-check");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let tools = Tools::fixed(HashMap::from([("lean-check", path)])).expect("tools");
    let checker = LeanKernel {
        tools: Rc::new(tools),
    };
    let workspace = Workspace::load(&fixture.path("ws")).expect("workspace");
    let scan = Scan::of(&workspace).expect("scan");
    let toolchain = checker.toolchain(&workspace, &scan).expect("toolchain");
    let now = scan.spec("demo.one").expect("the contract");
    let request = Request {
        id: now.spec.id.clone(),
        evidence: Evidence::KernelChecked,
        item: now.spec.item.clone(),
        statement: now.statement.clone(),
        hashes: Hashes {
            statement: now.spec.statement,
            code: now.spec.code,
            toolchain: tv_ledger::hashing::toolchain_hash(&toolchain),
        },
        proof: Some(b"theorem".to_vec()),
    };
    let run = checker
        .check(&workspace, &scan, &[request])
        .expect("a finished run");
    run.outcomes.into_iter().next().expect("an outcome").result
}

#[test]
fn only_a_complete_and_matching_report_is_an_answer() {
    let fixture = Fixture::with(LIB);
    let report = |exit: &str| REPORT.replace("$EXIT", exit);
    let passed = check(&fixture, &format!("{}exit 0", report("0")));
    assert!(
        matches!(&passed, RerunResult::Passed { axioms, .. } if axioms == &["propext"]),
        "{passed:?}"
    );
    let refused = check(&fixture, &format!("{}exit 1", report("1")));
    assert!(
        matches!(&refused, RerunResult::Failed(r) if r.contains("because")),
        "{refused:?}"
    );
    let unsupported = check(&fixture, &format!("{}exit 2", report("2")));
    assert!(
        matches!(unsupported, RerunResult::NotChecked(_)),
        "{unsupported:?}"
    );

    let other = |from: &str, to: &str| {
        let changed = report("0").replace(from, to);
        assert_ne!(changed, report("0"));
        format!("{changed}exit 0")
    };
    for (what, script) in [
        ("exit 3", format!("{}exit 3", report("3"))),
        (
            "exit 3, calls itself refused",
            format!("{}exit 3", report("1")),
        ),
        ("exit 0 without a report", "exit 0".to_owned()),
        (
            "exit 1 without a report",
            "echo oops >&2; exit 1".to_owned(),
        ),
        (
            "exit 0, reports a refusal",
            format!("{}exit 0", report("1")),
        ),
        ("exit 1, reports a proof", format!("{}exit 1", report("0"))),
        ("a signal", "kill -9 $$".to_owned()),
        ("another request", other("$2/request.json\")\"", "$6\")\"")),
        ("another source", other("\"$source\"", "\"0\"")),
        ("another statement", other("$2/lean/Spec.lean", "$6")),
        ("another proof", other("$(sha \"$6\")", "0")),
        ("another toolchain", other("$toolchain,", "{},")),
        (
            "other documents",
            other("cp \"$6\"", "echo x >\"$4/Proof.lean\" #"),
        ),
        ("a mutant", other("\"mutant\": null", "\"mutant\": \"x\"")),
        (
            "no axioms listed",
            other("contract_demo_one' dep", "other' dep"),
        ),
        (
            "nothing traced",
            other("\"demo.contract_demo_one\", ", "\"x\", "),
        ),
        (
            "an unknown module",
            other("[]}]", "[\"Demo.Models.m_x\"]}]"),
        ),
    ] {
        let result = check(&fixture, &script);
        assert!(
            matches!(result, RerunResult::ToolBroken(_)),
            "{what}: {result:?}"
        );
        // The checker's output is kept for a person; here nobody needs it.
        if let RerunResult::ToolBroken(reason) = result
            && let Some((_, kept)) = reason.rsplit_once("; see ")
        {
            let kept = std::path::Path::new(kept);
            let ours = kept
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("tv-check-"));
            assert!(ours && std::fs::remove_dir_all(kept).is_ok(), "{kept:?}");
        }
    }
}

#[test]
fn unsafe_kani_settings_are_refused() {
    let fixture = Fixture::with(
        r#"
#[tv_contract::contract(id = "demo.two", promise = "P.", statement = "two = 2", tier = T3)]
pub fn two() -> u8 { 2 }
#[cfg(kani)]
#[tv_contract::verifies("demo.two")]
#[kani::proof]
fn holds() { assert_eq!(two(), 2); }
"#,
    );
    fixture.tv(&["scan"]).succeeds();
    let manifest = fixture.read("ws/Cargo.toml");
    let flags = "[package.metadata.kani.flags]\nno-unwinding-checks = true\n";
    fixture.write("ws/Cargo.toml", &format!("{manifest}{flags}"));
    fixture
        .tv(&["scan"])
        .fails_with("settings for Kani belong into the harnesses");
}

#[test]
fn a_model_counts_only_with_a_signature_on_its_current_text() {
    let fixture = Fixture::new().ready();
    let place = "ws/verification/models/alloc.vec.Vec.pop.lean";
    fixture.write(place, "def alloc.vec.Vec.pop := 1\n");
    let reason = "the hand-written model alloc.vec.Vec.pop (verification/models/\
                  alloc.vec.Vec.pop.lean) has no valid signed approval";
    fixture.tv(&["gate"]).fails_with(reason);
    let approve = |key: &str| {
        let key = fixture.path(key);
        let key = key.to_str().expect("UTF-8").to_owned();
        let name = "alloc.vec.Vec.pop";
        fixture.tv(&[
            "approve", name, "--model", "--key", &key, "--as", "owner", "--yes",
        ])
    };
    assert_eq!(approve("stranger").code, Some(2));
    fixture.tv(&["gate"]).fails_with(reason);
    approve("owner").succeeds();
    fixture.tv(&["gate"]).succeeds();
    fixture.write(place, "def alloc.vec.Vec.pop := 2\n");
    fixture.tv(&["gate"]).fails_with(reason);

    for (text, reason) in [
        ("axiom alloc.vec.Vec.pop : False", "`axiom` may not stand"),
        ("def x : False := sorry", "`sorry` may not stand"),
        ("-- nothing", "the file defines nothing"),
    ] {
        fixture.write(place, text);
        fixture.tv(&["scan"]).fails_with(reason);
    }
}

/// Some contracts have no theorem yet. Those that have one are proved, and only
/// a report that names a theorem as proved says so.
#[test]
fn a_missing_theorem_fails_only_its_own_contract() {
    let fixture = Fixture::with(LIB);
    let report = |proved: &str| {
        let text = REPORT
            .replace("$EXIT", "1")
            .replace("\"stage\": \"stage\"", "\"stage\": \"theorem-missing\"")
            .replace(
                "\"mutant\": null",
                &format!("\"mutant\": null, \"proved\": [{proved}]"),
            );
        format!("{text}exit 1")
    };
    let mine = check(&fixture, &report("\"demo.contract_demo_one\""));
    assert!(matches!(mine, RerunResult::Passed { .. }), "{mine:?}");
    let others = check(&fixture, &report("\"demo.contract_demo_two\""));
    assert!(
        matches!(&others, RerunResult::Failed(r) if r.contains("no theorem")),
        "{others:?}"
    );
    let none = check(&fixture, &report(""));
    assert!(matches!(none, RerunResult::Failed(_)), "{none:?}");
    // Refused at any other gate, the list means nothing.
    let refused = report("\"demo.contract_demo_one\"").replace("theorem-missing", "kernel");
    let refused = check(&fixture, &refused);
    assert!(matches!(refused, RerunResult::Failed(_)), "{refused:?}");
    // The report must still be about this proof.
    let other = report("\"demo.contract_demo_one\"").replace("$(sha \"$6\")", "0");
    let other = check(&fixture, &other);
    assert!(matches!(other, RerunResult::ToolBroken(_)), "{other:?}");
}
