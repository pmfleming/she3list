//! The gate for proved items, with stand-ins for the Lean and Kani checkers.
//! Only this test program can supply them; the `tv` program cannot.

use std::cell::Cell;
use std::rc::Rc;

use crate::common::Fixture;
use anyhow::Result;
use tv::approval::Signers;
use tv::checker::{Checker, Outcome, Request, Run};
use tv::gate;
use tv::scan::Scan;
use tv::workspace::Workspace;
use tv_ledger::hashing::toolchain_hash;
use tv_ledger::{Check, CheckResult, CheckSubject, DocumentKind, Ledger, Proof};
use tv_policy::{Evidence, Hashes, RerunResult};

const LIB: &str = r#"
#[tv_contract::contract(
    id = "demo.one",
    promise = "It is one.",
    statement = "one = 1",
    tier = T4,
)]
pub fn one() -> u8 { 1 }
"#;

const PROOF: &[u8] = b"theorem one_spec : one = 1 := by decide";

/// What the stand-in for the kernel does with the item.
#[derive(Clone, Copy, PartialEq)]
enum Behaviour {
    Honest,
    ExtraAxiom,
    OtherVersion,
    Silent,
    Crash,
}

/// Gives every kind of evidence, but judges only the proof.
struct StandIn {
    behaviour: Behaviour,
    toolchain: &'static str,
    /// Whether the last request came with a proof.
    saw_proof: Rc<Cell<bool>>,
}

impl Checker for StandIn {
    fn name(&self) -> &'static str {
        "stand-in"
    }

    fn provides(&self) -> &'static [Evidence] {
        &Evidence::ALL
    }

    fn toolchain(&self, _: &Workspace) -> Result<String> {
        Ok(self.toolchain.to_owned())
    }

    fn check(&self, _: &Workspace, _: &Scan, requests: &[Request]) -> Result<Run> {
        anyhow::ensure!(self.behaviour != Behaviour::Crash, "out of memory");
        let mut run = Run::default();
        for request in requests {
            let kernel = request.evidence == Evidence::KernelChecked;
            let mut hashes = request.hashes;
            let mut axioms = Vec::new();
            if kernel {
                self.saw_proof.set(request.proof.is_some());
                match self.behaviour {
                    Behaviour::Silent => continue,
                    Behaviour::ExtraAxiom => axioms.push("sorryAx".to_owned()),
                    Behaviour::OtherVersion => hashes.toolchain = toolchain_hash("another"),
                    Behaviour::Honest | Behaviour::Crash => axioms.push("propext".to_owned()),
                }
            }
            let result = if kernel && request.proof.as_deref() != Some(PROOF) {
                RerunResult::Failed("the proof does not check".to_owned())
            } else {
                RerunResult::Passed { hashes, axioms }
            };
            run.outcomes.push(Outcome {
                id: request.id.clone(),
                evidence: request.evidence,
                result,
            });
        }
        Ok(run)
    }
}

struct Proved {
    fixture: Fixture,
}

impl Proved {
    /// An approved T4 item with a proof and passing checks in the ledger.
    async fn new() -> Result<Self> {
        let fixture = Fixture::with(LIB);
        fixture.approve("demo.one", "owner").succeeds();
        let proved = Self { fixture };
        proved.store(PROOF, &["propext"]).await?;
        Ok(proved)
    }

    async fn ledger(&self) -> Result<Ledger> {
        Ledger::open(&self.fixture.path("ledger.db")).await
    }

    async fn store(&self, proof: &[u8], axioms: &[&str]) -> Result<()> {
        let scan = Scan::of(&Workspace::load(&self.fixture.path("ws"))?)?;
        let ledger = self.ledger().await?;
        let spec = &scan.specs[0].spec;
        let hashes = Hashes {
            statement: spec.statement,
            code: spec.code,
            toolchain: toolchain_hash("tools 1"),
        };
        let document = ledger.put_document(DocumentKind::Proof, proof).await?;
        let proof = ledger
            .add_proof(&Proof {
                spec_id: spec.id.clone(),
                hashes,
                document,
            })
            .await?;
        // The two test-based kinds of evidence come from the test table.
        self.store_tests(&ledger, &hashes, &spec.id).await?;
        for evidence in [Evidence::BoundedChecked, Evidence::KernelChecked] {
            let kernel = evidence == Evidence::KernelChecked;
            ledger
                .record_check(&Check {
                    spec_id: spec.id.clone(),
                    evidence,
                    subject: if kernel {
                        CheckSubject::Proof(proof)
                    } else {
                        CheckSubject::Harness("one".into())
                    },
                    checker: "stand-in".into(),
                    checker_version: "1".into(),
                    hashes,
                    result: CheckResult::Passed,
                    axioms: if kernel {
                        axioms.iter().map(|a| (*a).to_owned()).collect()
                    } else {
                        vec![]
                    },
                    detail: String::new(),
                    document: None,
                })
                .await?;
        }
        Ok(())
    }

    async fn store_tests(&self, ledger: &Ledger, hashes: &Hashes, id: &str) -> Result<()> {
        use tv_ledger::{CategorySource, Test, TestLink, TestResult};
        use tv_policy::{Category, TestKind};
        let scan = Scan::of(&Workspace::load(&self.fixture.path("ws"))?)?;
        let log = ledger.put_document(DocumentKind::TestLog, b"").await?;
        let rows: Vec<_> = scan
            .tests
            .iter()
            .map(|((package, target, name), now)| {
                let test = Test {
                    package: package.clone(),
                    target: target.clone(),
                    name: name.clone(),
                    kind: TestKind::Conformance,
                    link: Some(TestLink {
                        spec_id: id.to_owned(),
                        statement: hashes.statement,
                        code: hashes.code,
                    }),
                    toolchain: hashes.toolchain,
                    test: now.hash,
                    result: TestResult::Passed,
                    log,
                };
                (test, Category::Conformance, CategorySource::Declared)
            })
            .collect();
        ledger.record_tests(&rows).await
    }

    async fn gate(&self, behaviour: Behaviour, toolchain: &'static str) -> Result<(String, bool)> {
        let saw_proof = Rc::new(Cell::new(false));
        let checkers: Vec<Box<dyn Checker>> = vec![Box::new(StandIn {
            behaviour,
            toolchain,
            saw_proof: Rc::clone(&saw_proof),
        })];
        let workspace = Workspace::load(&self.fixture.path("ws"))?;
        let signers = Signers {
            path: self.fixture.path("allowed_signers"),
        };
        let ledger = self.ledger().await?;
        let report = gate::run(&workspace, &ledger, &signers, &checkers).await?;
        let mut lines = report.problems.clone();
        lines.extend(report.items.iter().flat_map(|i| i.blockers.clone()));
        assert_eq!(report.passes(), lines.is_empty());
        Ok((lines.join("\n"), saw_proof.get()))
    }
}

/// The conformance test that T2 to T4 need.
const TEST: &str = r#"
#[tv_contract::verifies("demo.one", kind = conformance)]
#[test]
fn agrees() { assert_eq!(demo::one(), 1); }
"#;

async fn proved() -> Result<Proved> {
    let proved = Proved::new().await?;
    proved.fixture.write("ws/tests/model.rs", TEST);
    proved.store(PROOF, &["propext"]).await?;
    Ok(proved)
}

#[tokio::test]
async fn a_current_proof_passes_and_every_weakness_fails() -> Result<()> {
    let proved = proved().await?;
    let (text, saw_proof) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert_eq!(text, "");
    assert!(saw_proof, "the checker gets the stored proof");

    for (behaviour, toolchain, reason) in [
        (
            Behaviour::ExtraAxiom,
            "tools 1",
            "axioms beyond Lean's three",
        ),
        (
            Behaviour::OtherVersion,
            "tools 1",
            "another version of the item",
        ),
        (Behaviour::Silent, "tools 1", "the checker gave no result"),
        (Behaviour::Crash, "tools 1", "out of memory"),
        (Behaviour::Honest, "tools 2", "stale: toolchain"),
    ] {
        let (text, _) = proved.gate(behaviour, toolchain).await?;
        assert!(text.contains(reason), "no {reason:?} in:\n{text}");
    }
    Ok(())
}

#[tokio::test]
async fn a_stored_pass_does_not_replace_the_kernel() -> Result<()> {
    let proved = proved().await?;
    // A newer proof of the same version that the ledger calls passed.
    proved
        .store(b"theorem one_spec : one = 1 := sorry", &["propext"])
        .await?;
    let (text, _) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert!(text.contains("the proof does not check"), "{text}");
    Ok(())
}

#[tokio::test]
async fn a_recorded_extra_axiom_fails() -> Result<()> {
    let proved = proved().await?;
    proved
        .store(PROOF, &["propext", "Lean.ofReduceBool"])
        .await?;
    let (text, _) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert!(text.contains("kernel-checked evidence is failed"), "{text}");
    Ok(())
}

#[tokio::test]
async fn changed_code_leaves_the_proof_stale() -> Result<()> {
    let proved = proved().await?;
    proved.fixture.edit("{ 1 }", "{ 2 - 1 }");
    let (text, saw_proof) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert!(
        text.contains("kernel-checked evidence is stale: code"),
        "{text}"
    );
    assert!(
        !saw_proof,
        "a proof of older code is not offered to the checker"
    );
    Ok(())
}
