//! `tv test`: runs the tests and writes every result to the ledger.

use anyhow::{Result, ensure};
use tv_ledger::{CategorySource, DocumentKind, Ledger, Test, TestLink, TestResult};
use tv_policy::{Category, ContentHash, TestKind, categorise};

use crate::cargo_tests::{self, CargoTests, TestRun};
use crate::checker::Checker;
use crate::scan::{Scan, TestKey};
use crate::workspace::Workspace;

pub struct Summary {
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
    /// Tests that name a specification.
    pub linked: usize,
    pub problems: Vec<String>,
}

/// What is known about a test apart from its result.
pub struct Card {
    pub kind: TestKind,
    pub category: Category,
    pub source: CategorySource,
    pub hash: ContentHash,
    pub specs: Vec<String>,
}

pub fn card(scan: &Scan, key: &TestKey) -> Card {
    let (package, target, name) = key;
    if let Some(now) = scan.tests.get(key) {
        let (category, source) = match now.category {
            Some(category) => (category, CategorySource::Declared),
            None => (categorise(name, Some(now.kind)), CategorySource::Rule),
        };
        return Card {
            kind: now.kind,
            category,
            source,
            hash: now.hash,
            specs: now.specs.clone(),
        };
    }
    // A documentation test, a program with its own harness, or a test that a
    // macro generated. Its text cannot be located, so its card follows the
    // whole target.
    let (kind, home) = match target.as_str() {
        "doc" => (TestKind::Doc, "lib"),
        other => {
            let own_harness = other
                .split_once(':')
                .is_some_and(|(_, target)| target == name);
            let kind = if own_harness {
                TestKind::Custom
            } else if other.starts_with("test:") {
                TestKind::Integration
            } else {
                TestKind::Unit
            };
            (kind, other)
        }
    };
    let hash = scan
        .target_hashes
        .get(&(package.clone(), home.to_owned()))
        .copied()
        .unwrap_or_else(|| tv_ledger::hashing::content_hash(name.as_bytes()));
    Card {
        kind,
        category: categorise(name, Some(kind)),
        source: CategorySource::Rule,
        hash,
        specs: Vec::new(),
    }
}

pub async fn run(workspace: &Workspace, ledger: &Ledger) -> Result<Summary> {
    let scan = Scan::of(workspace)?;
    ensure!(
        scan.problems.is_empty(),
        "the scan has problems, so no result can be trusted:\n{}",
        scan.problems.join("\n")
    );
    let toolchain_document = CargoTests.toolchain(workspace, &scan)?;
    let TestRun {
        results,
        log,
        problems,
    } = cargo_tests::run(workspace, &cargo_tests::this_program()?)?;
    ensure!(
        Scan::of(workspace)?.same_as(&scan),
        "the source changed while the tests ran; nothing was recorded"
    );

    scan.record(ledger).await?;
    let toolchain = tv_ledger::hashing::toolchain_hash(&toolchain_document);
    ledger
        .put_document(DocumentKind::Toolchain, toolchain_document.as_bytes())
        .await?;
    let log = ledger.put_document(DocumentKind::TestLog, &log).await?;

    let mut summary = Summary {
        passed: 0,
        failed: 0,
        ignored: 0,
        linked: 0,
        problems,
    };
    let mut rows = Vec::new();
    for (key, result) in results {
        match result {
            TestResult::Passed => summary.passed += 1,
            TestResult::Failed => summary.failed += 1,
            TestResult::Ignored => summary.ignored += 1,
        }
        let card = card(&scan, &key);
        let mut links: Vec<Option<TestLink>> = card
            .specs
            .iter()
            .filter_map(|id| scan.spec(id))
            .map(|now| {
                Some(TestLink {
                    spec_id: now.spec.id.clone(),
                    statement: now.spec.statement,
                    code: now.spec.code,
                })
            })
            .collect();
        if links.is_empty() {
            links.push(None);
        } else {
            summary.linked += 1;
        }
        let (package, target, name) = key;
        for link in links {
            let test = Test {
                package: package.clone(),
                target: target.clone(),
                name: name.clone(),
                kind: card.kind,
                link,
                toolchain,
                test: card.hash,
                result,
                log,
            };
            rows.push((test, card.category, card.source));
        }
    }
    ledger.record_tests(&rows).await?;
    Ok(summary)
}
