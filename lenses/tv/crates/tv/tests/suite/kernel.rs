//! The gate for proved items, with stand-ins for the Lean and Kani checkers.
//! Only this test program can supply them; the `tv` program cannot.

use std::cell::Cell;
use std::rc::Rc;

use crate::common::Fixture;
use anyhow::Result;
use tv::approval::Signers;
use tv::cards;
use tv::checker::{Checker, Outcome, Request, Run};
use tv::gate;
use tv::scan::Scan;
use tv::status::{View, proof_standings};
use tv::workspace::Workspace;
use tv_ledger::hashing::{statement_hash, toolchain_hash};
use tv_ledger::{Check, CheckResult, CheckSubject, DocumentKind, Ledger, Proof};
use tv_policy::{Evidence, Hashes, RerunResult, TrustedModel};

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
    models: Vec<TrustedModel>,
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

    fn toolchain(&self, _: &Workspace, _: &Scan) -> Result<String> {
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
                RerunResult::Passed {
                    hashes,
                    axioms,
                    models: self.models.clone(),
                }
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
        self.store_as(proof, axioms, CheckResult::Passed).await
    }

    async fn store_as(&self, proof: &[u8], axioms: &[&str], result: CheckResult) -> Result<()> {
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
                location: "proofs/Demo/Proof.lean".into(),
            })
            .await?;
        ledger
            .record_check(&Check {
                spec_id: spec.id.clone(),
                evidence: Evidence::KernelChecked,
                subject: CheckSubject::Proof(proof),
                checker: "stand-in".into(),
                checker_version: "1".into(),
                hashes,
                result,
                axioms: axioms.iter().map(|a| (*a).to_owned()).collect(),
                models: vec![],
                detail: String::new(),
                documents: vec![],
            })
            .await
    }

    /// What `tv status` and `tv cards` print.
    async fn shown(&self, toolchain: &'static str) -> Result<(String, String)> {
        let checkers = || -> Vec<Box<dyn Checker>> {
            vec![Box::new(StandIn {
                behaviour: Behaviour::Honest,
                toolchain,
                models: vec![],
                saw_proof: Rc::default(),
            })]
        };
        let workspace = Workspace::load(&self.fixture.path("ws"))?;
        let signers = Signers {
            path: self.fixture.path("allowed_signers"),
        };
        let ledger = self.ledger().await?;
        let view = View::new(&workspace, &ledger, &signers, &checkers()).await?;
        let status = view.status().await?;
        let standings = proof_standings(&workspace, &ledger, &signers, checkers()).await?;
        let entries = cards::all(&Scan::of(&workspace)?, &ledger).await?;
        Ok((status, cards::list(&entries, false, &standings)?))
    }

    async fn gate(&self, behaviour: Behaviour, toolchain: &'static str) -> Result<(String, bool)> {
        self.gate_with(behaviour, toolchain, vec![]).await
    }

    async fn gate_with(
        &self,
        behaviour: Behaviour,
        toolchain: &'static str,
        models: Vec<TrustedModel>,
    ) -> Result<(String, bool)> {
        let saw_proof = Rc::new(Cell::new(false));
        let checkers: Vec<Box<dyn Checker>> = vec![Box::new(StandIn {
            behaviour,
            toolchain,
            models,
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

#[tokio::test]
async fn a_current_proof_passes_and_every_weakness_fails() -> Result<()> {
    let proved = Proved::new().await?;
    let (text, saw_proof) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert_eq!(text, "", "no test is needed below a proof");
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
async fn a_proof_without_an_approval_is_shown_as_waiting_for_one() -> Result<()> {
    const WAITING: &str = "demo.one: proved by the kernel, awaiting the owner's approval";
    let proved = Proved {
        fixture: Fixture::with(LIB),
    };
    // Nothing proved it yet, so there is nothing to wait for.
    let (status, cards) = proved.shown("tools 1").await?;
    assert!(status.contains("demo.one: unproved"), "{status}");
    assert!(cards.contains("demo.one: unproved"), "{cards}");

    proved.store(PROOF, &["propext"]).await?;
    let (status, cards) = proved.shown("tools 1").await?;
    assert!(status.contains(WAITING), "{status}");
    assert!(cards.contains(WAITING), "{cards}");
    // It is a word for the reader only.
    let (text, _) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert!(text.contains("approval"), "{text}");
    let (status, cards) = proved.shown("tools 2").await?;
    assert!(status.contains("demo.one: stale"), "{status}");
    assert!(cards.contains("demo.one: stale"), "{cards}");

    proved.fixture.approve("demo.one", "owner").succeeds();
    let (status, cards) = proved.shown("tools 1").await?;
    assert!(status.contains("demo.one: proved\n"), "{status}");
    assert!(cards.contains("demo.one: proved\n"), "{cards}");
    Ok(())
}

#[tokio::test]
async fn a_stored_pass_does_not_replace_the_kernel() -> Result<()> {
    let proved = Proved::new().await?;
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
    let proved = Proved::new().await?;
    proved
        .store(PROOF, &["propext", "Lean.ofReduceBool"])
        .await?;
    let (text, _) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert!(text.contains("kernel-checked evidence is failed"), "{text}");
    Ok(())
}

#[tokio::test]
async fn changed_code_leaves_the_proof_stale() -> Result<()> {
    let proved = Proved::new().await?;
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

#[tokio::test]
async fn a_failed_attempt_counts_until_a_good_proof_replaces_it() -> Result<()> {
    let proved = Proved::new().await?;
    let bad = b"theorem one_spec : one = 1 := sorry";
    proved.store_as(bad, &[], CheckResult::Failed).await?;
    let (text, _) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert!(text.contains("kernel-checked evidence is failed"), "{text}");

    // An answer that is none is not a refutation, and not a pass either.
    proved.store_as(bad, &[], CheckResult::Unsupported).await?;
    let (text, _) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert!(
        text.contains("kernel-checked evidence is missing"),
        "{text}"
    );

    proved.store(PROOF, &["propext"]).await?;
    let (text, _) = proved.gate(Behaviour::Honest, "tools 1").await?;
    assert_eq!(text, "");
    Ok(())
}

#[tokio::test]
async fn an_unsigned_model_behind_a_proof_fails() -> Result<()> {
    let proved = Proved::new().await?;
    let model = TrustedModel {
        name: "alloc.vec.Vec.pop".into(),
        hash: statement_hash("def x := 1"),
    };
    let (text, _) = proved
        .gate_with(Behaviour::Honest, "tools 1", vec![model])
        .await?;
    assert!(
        text.contains("rests on the hand-written model alloc.vec.Vec.pop"),
        "{text}"
    );
    Ok(())
}

#[test]
fn the_proofs_are_looked_for_up_to_the_root_of_the_repository() {
    const NONE: &str = "there is no proofs/lakefile.toml in the workspace, or above it in";
    let fixture = Fixture::with(LIB);
    fixture.tv(&["prove"]).breaks_with(NONE);
    // Another folder of the same name is not taken for it.
    fixture.write("ws/proofs/notes.txt", "");
    fixture.tv(&["prove"]).breaks_with(NONE);
    // What lies above the repository belongs to somebody else, and so does what
    // lies above a workspace that is in no repository.
    fixture.write("proofs/lakefile.toml", "");
    fixture.tv(&["prove"]).breaks_with(NONE);
    fixture.write("ws/.git/HEAD", "");
    fixture.tv(&["prove"]).breaks_with(NONE);
    std::fs::remove_dir_all(fixture.path("ws/.git")).expect("the folder");

    let uses = |run: crate::common::Run, folder: &str, why: &str| {
        let folder = fixture.path(folder).canonicalize().expect("a folder");
        let text = run.breaks_with("toolchain");
        let line = format!("proofs: {} ({why})\n", folder.display());
        assert!(text.contains(&line), "{text}");
    };
    // A worktree has a file of that name instead of a folder.
    fixture.write(".git", "gitdir: elsewhere");
    let found = "found in this repository";
    uses(fixture.tv(&["prove"]), "proofs", found);
    // One that is named is used wherever it is and whatever is in it.
    fixture.write("elsewhere/notes.txt", "");
    fixture.write("other/notes.txt", "");
    let (elsewhere, other) = (fixture.path("elsewhere"), fixture.path("other"));
    let flag = ["prove", "--proofs", elsewhere.to_str().expect("UTF-8")];
    uses(fixture.tv(&flag), "elsewhere", "named by --proofs");
    let named = |arguments: &[&str], value: &std::ffi::OsStr| {
        fixture.tv_with(arguments, &[("TV_PROOFS", value)])
    };
    uses(
        named(&["prove"], other.as_os_str()),
        "other",
        "named by TV_PROOFS",
    );
    uses(
        named(&flag, other.as_os_str()),
        "elsewhere",
        "named by --proofs",
    );
    uses(named(&["prove"], "".as_ref()), "proofs", found);
    fixture
        .tv(&["prove", "--proofs", "missing"])
        .breaks_with("there are no proofs at missing (named by --proofs)");
    named(&["prove"], "missing".as_ref())
        .breaks_with("there are no proofs at missing (named by TV_PROOFS)");
}
