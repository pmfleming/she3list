use std::path::PathBuf;

use anyhow::Result;
use tempfile::TempDir;
use tv_ledger::hashing::{code_hash, content_hash, statement_hash, toolchain_hash};
use tv_ledger::{
    CategorySource, Check, CheckResult, CheckSubject, DocumentKind, Ledger, Proof, ReviewState,
    Spec, SubjectKind, Test, TestLink, TestResult,
};
use tv_policy::{Category, Evidence, Hashes, TestKind, Tier, TrustedModel};

async fn ledger() -> Result<(TempDir, PathBuf, Ledger)> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("state/ledger.db");
    let ledger = Ledger::open(&path).await?;
    Ok((directory, path, ledger))
}

fn hashes(n: u8) -> Hashes {
    Hashes {
        statement: statement_hash(&format!("s{n}")),
        code: code_hash(&format!("c{n}")),
        toolchain: toolchain_hash(&format!("t{n}")),
    }
}

fn check(subject: CheckSubject, hashes: Hashes, result: CheckResult) -> Check {
    Check {
        spec_id: "kit.a".into(),
        evidence: Evidence::KernelChecked,
        subject,
        checker: "lean".into(),
        checker_version: "4".into(),
        hashes,
        result,
        axioms: vec!["propext".into(), "Quot.sound".into()],
        detail: "ok".into(),
        models: vec![TrustedModel {
            name: "alloc.vec.Vec.pop".into(),
            hash: hashes.statement,
        }],
        documents: vec![("result.json".into(), content_hash(b"{}"))],
    }
}

#[tokio::test]
async fn rows_survive_reopening() -> Result<()> {
    let (_directory, path, ledger) = ledger().await?;
    let spec = Spec {
        id: "kit.a".into(),
        item: "kit::a".into(),
        statement: hashes(1).statement,
        code: hashes(1).code,
        tier: Tier::T4,
        location: "src/lib.rs:3".into(),
    };
    ledger.record_scan(std::slice::from_ref(&spec)).await?;
    ledger.add_approval(spec.statement, "owner", "sig").await?;
    let document = ledger.put_document(DocumentKind::Proof, b"by simp").await?;
    let proof = Proof {
        spec_id: spec.id.clone(),
        hashes: hashes(1),
        document,
        location: "proofs/Kit/Proof.lean".into(),
    };
    let id = ledger.add_proof(&proof).await?;
    assert_eq!(ledger.add_proof(&proof).await?, id, "ingested once");
    let row = check(CheckSubject::Proof(id), hashes(1), CheckResult::Passed);
    ledger.record_check(&row).await?;
    drop(ledger);

    let ledger = Ledger::open(&path).await?;
    assert_eq!(ledger.specs().await?, [(spec, true)]);
    assert_eq!(ledger.approvals().await?[0].signature, "sig");
    assert_eq!(ledger.proofs("kit.a").await?[0].row, (id, proof));
    let checks = ledger.checks("kit.a").await?;
    assert_eq!(checks[0].row, row);
    assert!(
        checks[0].at.ends_with('Z') && checks[0].at.len() == 20,
        "{}",
        checks[0].at
    );
    assert!(ledger.document(document).await?.is_some());
    ledger.record_scan(&[]).await?;
    assert!(!ledger.specs().await?[0].1, "kept, but not in the code");
    Ok(())
}

#[tokio::test]
async fn only_one_process_holds_it() -> Result<()> {
    let (_directory, path, _ledger) = ledger().await?;
    assert!(Ledger::open(&path).await.is_err());
    Ok(())
}

#[tokio::test]
async fn an_altered_document_is_an_error() -> Result<()> {
    let (_directory, _path, ledger) = ledger().await?;
    let hash = ledger.put_document(DocumentKind::Proof, b"by simp").await?;
    ledger.forge("UPDATE document SET content = x'00'").await?;
    assert!(ledger.document(hash).await.is_err());
    Ok(())
}

#[tokio::test]
async fn a_check_must_match_its_proof() -> Result<()> {
    let (_directory, _path, ledger) = ledger().await?;
    let document = ledger.put_document(DocumentKind::Proof, b"by simp").await?;
    let id = ledger
        .add_proof(&Proof {
            spec_id: "kit.a".into(),
            hashes: hashes(1),
            document,
            location: "proofs/Kit/Proof.lean".into(),
        })
        .await?;
    let other = check(CheckSubject::Proof(id), hashes(2), CheckResult::Passed);
    assert!(ledger.record_check(&other).await.is_err());
    Ok(())
}

#[tokio::test]
async fn a_proof_that_is_recorded_again_is_back_in_force() -> Result<()> {
    let (_directory, _path, ledger) = ledger().await?;
    let mut ids = Vec::new();
    for text in ["one", "two", "one"] {
        let document = ledger
            .put_document(DocumentKind::Proof, text.as_bytes())
            .await?;
        let proof = Proof {
            spec_id: "kit.a".into(),
            hashes: hashes(1),
            document,
            location: "proofs/Kit/Proof.lean".into(),
        };
        ids.push(ledger.add_proof(&proof).await?);
    }
    assert_eq!(ids[0], ids[2]);
    let order: Vec<_> = ledger
        .proofs("kit.a")
        .await?
        .iter()
        .map(|p| p.row.0)
        .collect();
    assert_eq!(order, [ids[1], ids[0]]);
    Ok(())
}

#[tokio::test]
async fn the_latest_result_replaces_the_earlier_one() -> Result<()> {
    let (_directory, _path, ledger) = ledger().await?;
    let harness = || CheckSubject::Harness("h".into());
    for result in [CheckResult::Passed, CheckResult::Failed] {
        ledger
            .record_check(&check(harness(), hashes(1), result))
            .await?;
    }
    ledger
        .record_check(&check(harness(), hashes(2), CheckResult::Passed))
        .await?;
    let checks = ledger.checks("kit.a").await?;
    assert_eq!(checks.len(), 2, "one row per version");
    let first = checks.iter().find(|c| c.row.hashes == hashes(1));
    assert_eq!(first.map(|c| c.row.result), Some(CheckResult::Failed));
    Ok(())
}

#[tokio::test]
async fn unknown_values_are_errors() -> Result<()> {
    let (_directory, _path, ledger) = ledger().await?;
    let harness = CheckSubject::Harness("h".into());
    ledger
        .record_check(&check(harness, hashes(1), CheckResult::Passed))
        .await?;
    ledger
        .forge("UPDATE \"check\" SET result = 'probably'")
        .await?;
    assert!(ledger.checks("kit.a").await.is_err());
    Ok(())
}

#[tokio::test]
async fn a_review_outlives_a_new_run_and_a_changed_test_needs_a_new_one() -> Result<()> {
    let (_directory, _path, ledger) = ledger().await?;
    let log = ledger.put_document(DocumentKind::TestLog, b"log").await?;
    let test = |body: &str| Test {
        package: "kit".into(),
        target: "lib".into(),
        name: "tests::a".into(),
        kind: TestKind::Unit,
        link: Some(TestLink {
            spec_id: "kit.a".into(),
            statement: hashes(1).statement,
            code: hashes(1).code,
        }),
        toolchain: hashes(1).toolchain,
        test: tv_ledger::hashing::content_hash(body.as_bytes()),
        result: TestResult::Passed,
        log,
    };
    let run = |body: &str, category| [(test(body), category, CategorySource::Rule)];
    ledger
        .record_tests(&run("one", Category::Behaviour))
        .await?;
    let mut card = ledger.reviews().await?.remove(0);
    assert_eq!(card.state, ReviewState::Unreviewed);
    assert_eq!(card.subject_kind, SubjectKind::Test);

    card.state = ReviewState::Reviewed;
    assert!(
        ledger.update_card(&card).await.is_err(),
        "no reviewer named"
    );
    card.reviewer = Some("owner".into());
    card.category = Category::Invariant;
    card.category_source = CategorySource::Reviewer;
    ledger.update_card(&card).await?;
    card.reviewed_at = ledger.reviews().await?.remove(0).reviewed_at;
    assert!(card.reviewed_at.is_some());
    ledger
        .record_tests(&run("one", Category::Behaviour))
        .await?;
    assert_eq!(ledger.reviews().await?, [card]);
    assert_eq!(ledger.tests().await?.len(), 1);

    ledger
        .record_tests(&run("two", Category::Behaviour))
        .await?;
    let unreviewed = ledger
        .reviews()
        .await?
        .iter()
        .filter(|r| r.state == ReviewState::Unreviewed)
        .count();
    assert_eq!(unreviewed, 1);
    assert_eq!(ledger.tests().await?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn a_newer_schema_is_refused() -> Result<()> {
    let (_directory, path, ledger) = ledger().await?;
    ledger.forge("PRAGMA user_version = 99").await?;
    drop(ledger);
    assert!(Ledger::open(&path).await.is_err());
    Ok(())
}
