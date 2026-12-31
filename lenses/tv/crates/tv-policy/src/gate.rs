//! The gate's rule for one item.
//!
//! An item passes only when the ledger holds current evidence and a fresh run
//! of the checker agrees. Neither is enough alone: a stored row may be forged,
//! and a fresh pass without a current record means that nobody recorded what
//! was checked.

use std::fmt;

use crate::evidence::{
    ApprovalFact, Evidence, EvidenceState, Hashes, Record, approved, axioms_are_standard,
    evidence_state, required_evidence,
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
    },
    Failed(String),
    /// The checker crashed, timed out, does not exist yet or skipped the item.
    NotChecked(String),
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
    let required = required_evidence(tier);
    if required.is_empty() {
        blockers.push(Blocker::NothingToCheck);
    }
    for &evidence in required {
        let Some(rerun) = reruns.iter().find(|r| r.evidence == evidence) else {
            blockers.push(Blocker::Rerun(evidence, "it was not run".to_owned()));
            continue;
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
    }
    blockers
}

fn rerun_problem(rerun: &Rerun) -> Option<String> {
    match (&rerun.result, &rerun.expected) {
        (RerunResult::Failed(reason), _) => Some(format!("it failed: {reason}")),
        (RerunResult::NotChecked(reason), _) => Some(format!("it was not checked: {reason}")),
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
/// off as retired. Deleting a contract must not be a way to pass.
pub fn unretired_removals(
    approved: &[String],
    retired: &[String],
    in_code: &[String],
) -> Vec<String> {
    let mut removed: Vec<String> = approved
        .iter()
        .filter(|id| !in_code.contains(id) && !retired.contains(id))
        .cloned()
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
    fn a_removed_contract_needs_a_retirement() {
        let ids = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let approved = ids(&["a.a", "a.b", "a.b", "a.c"]);
        assert_eq!(
            unretired_removals(&approved, &ids(&["a.c"]), &ids(&["a.a"])),
            ["a.b"]
        );
    }
}
