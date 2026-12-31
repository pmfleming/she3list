//! The gate's rule for one item.
//!
//! An item passes only when the ledger holds current evidence and a fresh run
//! of the checker agrees. Neither is enough alone: a stored row may be forged,
//! and a fresh pass without a current record means that nobody recorded what
//! was checked.

use std::fmt;

use crate::evidence::{
    ApprovalFact, Evidence, EvidenceState, Hashes, Record, TrustedModel, approved,
    axioms_are_standard, evidence_state, required_evidence, unapproved_models,
};
use crate::hash::StatementHash;
use crate::tier::Tier;

/// The result of running a checker again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RerunResult {
    Passed {
        /// The hashes the checker says it checked.
        hashes: Hashes,
        axioms: Vec<String>,
        /// Hand-written models that the statement rests on.
        models: Vec<TrustedModel>,
    },
    /// The check ran, and the answer is no.
    Failed(String),
    /// The checker timed out, does not exist, skipped the item, or cannot
    /// handle it. This says nothing about whether the claim holds.
    NotChecked(String),
    /// The checker itself is broken. This says nothing about the claim either.
    ToolBroken(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rerun {
    pub evidence: Evidence,
    /// The hashes this run was asked about. `None` if the checker's toolchain
    /// could not be determined.
    pub expected: Option<Hashes>,
    pub result: RerunResult,
}

/// A reason why an item does not pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocker {
    NotApproved,
    /// The tier requires no evidence that a checker could produce.
    NothingToCheck,
    Ledger(Evidence, EvidenceState),
    Rerun(Evidence, String),
    /// The result rests on a hand-written model that nobody signed as it is.
    ModelNotApproved(String),
}

impl fmt::Display for Blocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotApproved => f.write_str("no valid signed approval for the current statement"),
            Self::NothingToCheck => {
                f.write_str("the claimed tier names no evidence that this gate can check")
            }
            Self::Ledger(evidence, state) => write!(f, "{evidence} evidence is {state}"),
            Self::Rerun(evidence, reason) => {
                write!(
                    f,
                    "running the check for {evidence} evidence again: {reason}"
                )
            }
            Self::ModelNotApproved(name) => write!(
                f,
                "it rests on the hand-written model {name}, which has no valid signed approval \
                 for its current text"
            ),
        }
    }
}

/// Every reason why the item does not pass. An empty list is a pass.
pub fn item_blockers(
    tier: Tier,
    statement: StatementHash,
    approvals: &[ApprovalFact],
    records: &[Record],
    reruns: &[Rerun],
) -> Vec<Blocker> {
    let mut blockers = Vec::new();
    if !approved(statement, approvals) {
        blockers.push(Blocker::NotApproved);
    }
    let Some(evidence) = required_evidence(tier) else {
        blockers.push(Blocker::NothingToCheck);
        return blockers;
    };
    let Some(rerun) = reruns.iter().find(|r| r.evidence == evidence) else {
        blockers.push(Blocker::Rerun(evidence, "it was not run".to_owned()));
        return blockers;
    };
    if let Some(expected) = &rerun.expected {
        let state = evidence_state(expected, evidence, records);
        if state != EvidenceState::Current {
            blockers.push(Blocker::Ledger(evidence, state));
        }
    }
    if let Some(reason) = rerun_problem(rerun) {
        blockers.push(Blocker::Rerun(evidence, reason));
    }
    if let RerunResult::Passed { models, .. } = &rerun.result {
        let missing = unapproved_models(models, approvals);
        blockers.extend(
            missing
                .into_iter()
                .map(|model| Blocker::ModelNotApproved(model.name.clone())),
        );
    }
    blockers
}

fn rerun_problem(rerun: &Rerun) -> Option<String> {
    match (&rerun.result, &rerun.expected) {
        (RerunResult::Failed(reason), _) => Some(format!("it failed: {reason}")),
        (RerunResult::NotChecked(reason), _) => Some(format!("it was not checked: {reason}")),
        (RerunResult::ToolBroken(reason), _) => Some(format!("tool broken, no verdict: {reason}")),
        (RerunResult::Passed { .. }, None) => Some("its toolchain is unknown".to_owned()),
        (RerunResult::Passed { hashes, .. }, Some(expected)) if hashes != expected => {
            Some("the checker checked another version of the item".to_owned())
        }
        (RerunResult::Passed { axioms, .. }, _)
            if rerun.evidence == Evidence::KernelChecked && !axioms_are_standard(axioms) =>
        {
            Some(format!(
                "the proof uses axioms beyond Lean's three standard ones: {}",
                axioms.join(", ")
            ))
        }
        (RerunResult::Passed { .. }, Some(_)) => None,
    }
}

/// Approved identifiers that are no longer in the code and that nobody signed
/// off as retired. Deleting a contract must not be a way to pass. A retirement
/// counts for the statements it names, not for a later one with the same
/// identifier.
pub fn unretired_removals(
    approved: &[(String, StatementHash)],
    retired: &[StatementHash],
    in_code: &[String],
) -> Vec<String> {
    let mut removed: Vec<String> = approved
        .iter()
        .filter(|(id, hash)| !in_code.contains(id) && !retired.contains(hash))
        .map(|(id, _)| id.clone())
        .collect();
    removed.sort();
    removed.dedup();
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::{CodeHash, Digest, ToolchainHash};

    fn hashes(n: u8) -> Hashes {
        Hashes {
            statement: StatementHash(Digest([1; 32])),
            code: CodeHash(Digest([n; 32])),
            toolchain: ToolchainHash(Digest([1; 32])),
        }
    }

    fn blockers(record: Option<Hashes>, result: RerunResult) -> Vec<Blocker> {
        let records: Vec<Record> = record
            .into_iter()
            .map(|hashes| Record {
                evidence: Evidence::Tested,
                hashes,
                passed: true,
                axioms: vec![],
                models: vec![],
            })
            .collect();
        let approval = ApprovalFact {
            statement: hashes(1).statement,
            signature_valid: true,
        };
        let rerun = Rerun {
            evidence: Evidence::Tested,
            expected: Some(hashes(1)),
            result,
        };
        item_blockers(
            Tier::T1,
            hashes(1).statement,
            &[approval],
            &records,
            &[rerun],
        )
    }

    fn passed(hashes: Hashes) -> RerunResult {
        RerunResult::Passed {
            hashes,
            axioms: vec![],
            models: vec![],
        }
    }

    #[test]
    fn passes_only_with_a_current_row_and_a_fresh_pass() {
        assert_eq!(blockers(Some(hashes(1)), passed(hashes(1))), []);
        assert_eq!(blockers(None, passed(hashes(1))).len(), 1, "no row");
        assert_eq!(
            blockers(Some(hashes(2)), passed(hashes(1))).len(),
            1,
            "stale row"
        );
        let failed = RerunResult::Failed("x".into());
        assert_eq!(blockers(Some(hashes(1)), failed).len(), 1, "forged row");
        let crashed = RerunResult::NotChecked("x".into());
        assert_eq!(blockers(Some(hashes(1)), crashed).len(), 1, "crash");
        assert_eq!(
            blockers(Some(hashes(1)), passed(hashes(2))).len(),
            1,
            "wrong version"
        );
    }

    #[test]
    fn an_absent_rerun_or_an_empty_tier_blocks() {
        let approval = ApprovalFact {
            statement: hashes(1).statement,
            signature_valid: true,
        };
        for tier in Tier::ALL {
            assert!(
                !item_blockers(tier, hashes(1).statement, &[approval], &[], &[]).is_empty(),
                "{tier}"
            );
        }
    }

    #[test]
    fn a_broken_tool_is_not_a_refutation() {
        let found = blockers(Some(hashes(1)), RerunResult::ToolBroken("exit 3".into()));
        let text = found[0].to_string();
        assert!(text.contains("tool broken, no verdict: exit 3"), "{text}");
        assert!(!text.contains("failed"), "{text}");
    }

    #[test]
    fn an_unsigned_model_blocks() {
        let rests_on = TrustedModel {
            name: "alloc.vec.Vec.pop".into(),
            hash: StatementHash(Digest([9; 32])),
        };
        let found = blockers(
            Some(hashes(1)),
            RerunResult::Passed {
                hashes: hashes(1),
                axioms: vec![],
                models: vec![rests_on],
            },
        );
        assert_eq!(
            found,
            [Blocker::ModelNotApproved("alloc.vec.Vec.pop".into())]
        );
    }

    #[test]
    fn a_removed_contract_needs_a_retirement_of_that_statement() {
        let hash = |n| StatementHash(Digest([n; 32]));
        let approved = [
            ("a.a".to_owned(), hash(1)),
            ("a.b".to_owned(), hash(2)),
            ("a.b".to_owned(), hash(3)),
            ("a.c".to_owned(), hash(4)),
        ];
        let in_code = ["a.a".to_owned()];
        let removed = |retired: &[u8]| {
            let retired: Vec<_> = retired.iter().map(|n| hash(*n)).collect();
            unretired_removals(&approved, &retired, &in_code)
        };
        assert_eq!(removed(&[4]), ["a.b"]);
        assert_eq!(
            removed(&[4, 2]),
            ["a.b"],
            "a later statement is not covered"
        );
        assert!(removed(&[4, 2, 3]).is_empty());
    }
}
