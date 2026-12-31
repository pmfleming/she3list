//! The gate, driven as CI would drive it. Each must-fail case starts from a
//! workspace that passes and changes one thing.

use crate::common::Fixture;

#[test]
fn passes_when_everything_is_current() {
    let fixture = Fixture::new().ready();
    let text = fixture.tv(&["gate"]).succeeds();
    assert!(text.contains("pass  demo.double (T1 Tested)"), "{text}");
    assert!(text.contains("1 of 1 specifications pass"), "{text}");
}

#[test]
fn a_changed_statement_fails() {
    let fixture = Fixture::new().ready();
    fixture.edit("double x = 2 * x\"", "True\"");
    let text = fixture.tv(&["gate"]).fails_with("no valid signed approval");
    assert!(text.contains("stale: statement"), "{text}");

    // Running the tests again does not help; only a new signature does.
    fixture.tv(&["test"]).succeeds();
    fixture.tv(&["gate"]).fails_with("no valid signed approval");
    fixture.approve("demo.double", "owner").succeeds();
    fixture.tv(&["gate"]).succeeds();
}

#[test]
fn a_weaker_tier_or_promise_needs_a_new_signature() {
    let fixture = Fixture::new().ready();
    fixture.edit("gives twice the number.", "gives a number.");
    fixture.tv(&["gate"]).fails_with("no valid signed approval");
}

#[test]
fn changed_code_fails_until_it_is_checked_again() {
    let fixture = Fixture::new().ready();
    fixture.edit("add(x, x)", "add(x, x) + 0");
    fixture.tv(&["gate"]).fails_with("stale: code");
    fixture.tv(&["test"]).succeeds();
    fixture.tv(&["gate"]).succeeds();
}

#[test]
fn a_changed_callee_fails() {
    let fixture = Fixture::new().ready();
    fixture.edit("a.saturating_add(b)", "a.wrapping_add(b)");
    fixture.tv(&["gate"]).fails_with("stale: code");
    let text = fixture.tv(&["explain", "demo.double"]).succeeds();
    assert!(text.contains("- fn demo::add"), "{text}");
}

#[test]
fn an_unrelated_change_does_not_matter() {
    let fixture = Fixture::new().ready();
    fixture.edit("    7\n", "    // seven\n    3 + 4\n");
    fixture.tv(&["gate"]).succeeds();
}

#[test]
fn a_changed_toolchain_fails() {
    let fixture = Fixture::new().ready();
    fixture.write(
        "ws/rust-toolchain.toml",
        "[toolchain]\nchannel = \"1.95.0\"\n",
    );
    fixture.tv(&["gate"]).fails_with("stale: toolchain");
}

#[test]
fn a_missing_approval_fails() {
    let fixture = Fixture::new();
    fixture.tv(&["test"]).succeeds();
    fixture.tv(&["gate"]).fails_with("no valid signed approval");
}

#[test]
fn a_forged_approval_fails() {
    let fixture = Fixture::new().ready();
    // A real signature, but over another statement.
    fixture.edit("double x = 2 * x\"", "True\"");
    fixture.tv(&["test"]).succeeds();
    fixture.forge("UPDATE approval SET statement_hash = (SELECT statement_hash FROM spec)");
    fixture.tv(&["gate"]).fails_with("no valid signed approval");
    // No signature at all.
    fixture.forge("UPDATE approval SET signature = 'trust me'");
    fixture.tv(&["gate"]).fails_with("no valid signed approval");
}

#[test]
fn a_stranger_cannot_approve() {
    let fixture = Fixture::new().ready();
    let run = fixture.approve("demo.double", "stranger");
    assert_eq!(run.code, Some(2), "{}", run.text);
    assert!(run.text.contains("may not approve"), "{}", run.text);
    // Taking the owner off the list withdraws the approval.
    let stranger = fixture.read("stranger.pub");
    fixture.write("allowed_signers", &format!("owner {stranger}"));
    fixture.tv(&["gate"]).fails_with("no valid signed approval");
    std::fs::remove_file(fixture.path("allowed_signers")).expect("signers");
    fixture.tv(&["gate"]).fails_with("no allowed-signers file");
}

#[test]
fn a_forged_result_fails() {
    let fixture = Fixture::new().ready();
    fixture.edit("a.saturating_add(b)", "a.saturating_sub(b)");
    let run = fixture.tv(&["test"]);
    run.fails_with("1 failed");
    fixture
        .tv(&["gate"])
        .fails_with("tested evidence is failed");
    fixture.forge("UPDATE test SET result = 'passed'");
    let text = fixture
        .tv(&["gate"])
        .fails_with("test tests::doubles fails");
    assert!(
        !text.contains("tested evidence is"),
        "the forged row looks current: {text}"
    );
}

#[test]
fn a_stale_row_moved_to_the_current_hash_still_needs_a_passing_run() {
    let fixture = Fixture::new().ready();
    fixture.edit("a.saturating_add(b)", "a.saturating_sub(b)");
    fixture.tv(&["scan"]).succeeds();
    fixture.tv(&["gate"]).fails_with("stale: code");
    fixture.forge("UPDATE test SET code_hash = (SELECT code_hash FROM spec) WHERE spec_id <> ''");
    let text = fixture
        .tv(&["gate"])
        .fails_with("test tests::doubles fails");
    assert!(!text.contains("stale"), "{text}");
}

#[test]
fn a_test_that_is_ignored_unlinked_or_gone_fails() {
    let fixture = Fixture::new().ready();
    let good = fixture.read("ws/src/lib.rs");
    fixture.edit(
        "#[test]\n    fn doubles",
        "#[test]\n    #[ignore]\n    fn doubles",
    );
    fixture.tv(&["test"]).succeeds();
    fixture.tv(&["gate"]).fails_with("is ignored");
    fixture.write("ws/src/lib.rs", &good);
    fixture.edit("    #[tv_contract::verifies(\"demo.double\")]\n", "");
    fixture.tv(&["test"]).succeeds();
    fixture
        .tv(&["gate"])
        .fails_with("no test names this specification");
}

#[test]
fn a_crash_or_a_build_error_fails() {
    let fixture = Fixture::new().ready();
    fixture.write(
        "ws/tests/crash.rs",
        "#[test]\nfn stops() { std::process::abort() }\n",
    );
    fixture.tv(&["gate"]).fails_with("did not report a result");
    fixture.write(
        "ws/tests/crash.rs",
        "#[test]\nfn quits() { std::process::exit(0) }\n",
    );
    fixture.tv(&["gate"]).fails_with("did not report a result");
    fixture.write("ws/tests/crash.rs", "#[test]\nfn broken() { nothing() }\n");
    fixture.tv(&["gate"]).fails_with("the tests do not compile");
}

#[test]
fn nothing_to_check_fails() {
    let fixture = Fixture::with("#[test]\nfn fine() {}\n");
    fixture.tv(&["test"]).succeeds();
    fixture.tv(&["gate"]).fails_with("nothing was checked");
}

#[test]
fn a_removed_contract_fails_until_its_retirement_is_signed() {
    let fixture = Fixture::new().ready();
    let text = fixture.read("ws/src/lib.rs");
    let (start, end) = (text.find("#[contract("), text.find("pub fn double"));
    let (Some(start), Some(end)) = (start, end) else {
        panic!("the fixture has changed");
    };
    let other = r#"#[contract(id = "demo.other", promise = "It holds.", statement = "True", tier = T1)]
"#;
    let text = format!("{}{other}{}", &text[..start], &text[end..]);
    fixture.write(
        "ws/src/lib.rs",
        &text.replace("\"demo.double\"", "\"demo.other\""),
    );
    fixture.approve("demo.other", "owner").succeeds();
    fixture.tv(&["test"]).succeeds();
    fixture
        .tv(&["gate"])
        .fails_with("demo.double was approved but is no longer in the code");
    let key = fixture.path("owner");
    let key = key.to_str().expect("UTF-8");
    let retire = [
        "approve",
        "--retire",
        "demo.double",
        "--key",
        key,
        "--as",
        "owner",
        "--yes",
    ];
    fixture.tv(&retire).succeeds();
    fixture.tv(&["gate"]).succeeds();
}

#[test]
fn an_item_without_its_evidence_fails_at_every_tier() {
    for (tier, reason) in [
        ("T2", "no conformance or differential test"),
        // Without the pinned tools nothing can be proved, and the gate says so.
        ("T3", "there is no lenses/tv/toolchain above the workspace"),
        ("T4", "there is no lenses/tv/toolchain above the workspace"),
        ("T0", "names no evidence that this gate can check"),
        ("D", "no checker gives design-checked evidence yet"),
    ] {
        let fixture = Fixture::new();
        fixture.edit("tier = T1", &format!("tier = {tier}"));
        fixture.ready().tv(&["gate"]).fails_with(reason);
    }
}

#[test]
fn a_missing_ledger_is_an_error() {
    let run = Fixture::new().tv(&["gate"]);
    assert_eq!(run.code, Some(2), "{}", run.text);
    assert!(run.text.contains("there is no ledger"), "{}", run.text);
}

#[test]
fn a_shared_build_directory_does_not_mix_two_checkouts() {
    let shared = tempfile::tempdir().expect("directory");
    // The broken checkout is older than anything the good one builds, which is
    // when Cargo takes the good one's test program for its own.
    let mut broken = Fixture::new();
    broken.edit("a.saturating_add(b)", "a.saturating_sub(b)");
    broken.target = Some(shared.path().to_owned());
    let mut good = Fixture::new();
    good.target = Some(shared.path().to_owned());
    // Cargo's file names depend on the dependencies too, so both use the same.
    let macros = good.path("tv-contract");
    for fixture in [&good, &broken] {
        let manifest = fixture.read("ws/Cargo.toml");
        let path = macros.to_str().expect("UTF-8");
        fixture.write("ws/Cargo.toml", &manifest.replace("../tv-contract", path));
    }
    good.tv(&["test"]).succeeds();
    broken.tv(&["test"]).fails_with("1 failed");
}

#[test]
fn a_package_can_name_the_profile_of_its_tests() {
    let lib = "#[test] fn quick() { assert!(!cfg!(debug_assertions)); }";
    let fixture = Fixture::with(lib);
    fixture.tv(&["test"]).fails_with("1 failed");
    let manifest = fixture.read("ws/Cargo.toml");
    let profile = "[profile.quick]\ninherits = \"dev\"\ndebug-assertions = false\n";
    let with = |setting: &str| {
        let text = format!("{manifest}[package.metadata.tv]\n{setting} = \"quick\"\n{profile}");
        fixture.write("ws/Cargo.toml", &text);
        fixture.tv(&["test"])
    };
    with("test-profile").succeeds();
    let misspelt = with("test-profil");
    assert_ne!(misspelt.code, Some(0));
    assert!(misspelt.text.contains("test-profil"), "{}", misspelt.text);
}
