//! What counts as evidence, and when it is stale.

use std::fmt;
use std::str::FromStr;

use crate::hash::{CodeHash, StatementHash, ToolchainHash};
use crate::tier::Tier;

/// A kind of evidence. Each has one checker that can produce it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Evidence {
    /// A linked test passes.
    Tested,
    /// A linked test that compares with a reference model passes.
    ModelTested,
    /// A bounded checker finds no violation within its bound.
    BoundedChecked,
    /// The Lean kernel accepts the proof.
    KernelChecked,
    /// The design model is checked.
    DesignChecked,
}

impl Evidence {
    pub const ALL: [Self; 5] = [
        Self::Tested,
        Self::ModelTested,
        Self::BoundedChecked,
        Self::KernelChecked,
        Self::DesignChecked,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tested => "tested",
            Self::ModelTested => "model-tested",
            Self::BoundedChecked => "bounded-checked",
            Self::KernelChecked => "kernel-checked",
            Self::DesignChecked => "design-checked",
        }
    }
}

impl fmt::Display for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Evidence {
    type Err = ();
    fn from_str(text: &str) -> Result<Self, ()> {
        Self::ALL.into_iter().find(|e| e.as_str() == text).ok_or(())
    }
}

/// The evidence a tier requires. A tier stands on its own: a higher tier makes
/// the lower ones unnecessary, so a proved item needs no test.
///
/// T0 is a property of a whole crate, not of one item, so an item that claims
/// only T0 has no evidence that could be checked, and the gate rejects it.
pub const fn required_evidence(tier: Tier) -> Option<Evidence> {
    match tier {
        Tier::T0 => None,
        Tier::T1 => Some(Evidence::Tested),
        Tier::T2 => Some(Evidence::ModelTested),
        Tier::T3 => Some(Evidence::BoundedChecked),
        Tier::T4 => Some(Evidence::KernelChecked),
        Tier::D => Some(Evidence::DesignChecked),
    }
}

/// The three hashes a check is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hashes {
    pub statement: StatementHash,
    pub code: CodeHash,
    pub toolchain: ToolchainHash,
}

/// An approval, after its signature has been verified or rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApprovalFact {
    pub statement: StatementHash,
    pub signature_valid: bool,
}

/// A recorded check or test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub evidence: Evidence,
    pub hashes: Hashes,
    pub passed: bool,
    /// Axioms the proof used; empty for anything but a kernel check.
    pub axioms: Vec<String>,
    /// Hand-written models that the statement rests on.
    pub models: Vec<TrustedModel>,
}

/// A hand-written Lean model of a library function that Aeneas does not know.
/// It is trusted, not proved, so it counts only while a person's signature
/// covers exactly this text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TrustedModel {
    /// Lean's name for the function, such as `alloc.vec.Vec.pop`.
    pub name: String,
    /// Digest of the [model document](crate::documents::model).
    pub hash: StatementHash,
}

/// The models that no valid signature covers.
pub fn unapproved_models<'a>(
    models: &'a [TrustedModel],
    approvals: &[ApprovalFact],
) -> Vec<&'a TrustedModel> {
    models
        .iter()
        .filter(|model| !approved(model.hash, approvals))
        .collect()
}

/// Lean's three standard axioms. `sorry`, `native_decide` and custom axioms
/// all show up as something else.
pub const STANDARD_AXIOMS: [&str; 3] = ["propext", "Classical.choice", "Quot.sound"];

pub fn axioms_are_standard(axioms: &[String]) -> bool {
    axioms.iter().all(|a| STANDARD_AXIOMS.contains(&a.as_str()))
}

impl Record {
    /// Whether the record reports success on the terms the paper allows.
    pub fn succeeded(&self) -> bool {
        self.passed
            && (self.evidence != Evidence::KernelChecked || axioms_are_standard(&self.axioms))
    }
}

/// What the ledger holds for one kind of evidence about one item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceState {
    /// A passing record for exactly the current hashes, and no failing one.
    Current,
    /// A failing record for exactly the current hashes.
    Failed,
    /// The nearest passing record is for other hashes. The flags say which.
    Stale {
        statement: bool,
        code: bool,
        toolchain: bool,
    },
    Missing,
}

impl fmt::Display for EvidenceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Current => f.write_str("current"),
            Self::Failed => f.write_str("failed"),
            Self::Missing => f.write_str("missing"),
            Self::Stale {
                statement,
                code,
                toolchain,
            } => {
                f.write_str("stale: ")?;
                let mut separator = "";
                for (changed, name) in [
                    (statement, "statement"),
                    (code, "code"),
                    (toolchain, "toolchain"),
                ] {
                    if changed {
                        write!(f, "{separator}{name}")?;
                        separator = " and ";
                    }
                }
                f.write_str(" changed since the last passing check")
            }
        }
    }
}

/// Whether a valid signature covers the current statement.
pub fn approved(current: StatementHash, approvals: &[ApprovalFact]) -> bool {
    approvals
        .iter()
        .any(|a| a.signature_valid && a.statement == current)
}

/// The staleness rule for one kind of evidence.
pub fn evidence_state(current: &Hashes, evidence: Evidence, records: &[Record]) -> EvidenceState {
    let mut state = EvidenceState::Missing;
    let mut nearest = 4;
    for record in records.iter().filter(|r| r.evidence == evidence) {
        let statement = record.hashes.statement != current.statement;
        let code = record.hashes.code != current.code;
        let toolchain = record.hashes.toolchain != current.toolchain;
        let distance = u8::from(statement) + u8::from(code) + u8::from(toolchain);
        if distance == 0 && !record.succeeded() {
            return EvidenceState::Failed;
        }
        if record.succeeded() && distance < nearest {
            nearest = distance;
            state = if distance == 0 {
                EvidenceState::Current
            } else {
                EvidenceState::Stale {
                    statement,
                    code,
                    toolchain,
                }
            };
        }
    }
    state
}

/// The paper's definition of "proved": a signed approval for the current
/// statement hash, and a passing kernel check for the current code, statement
/// and toolchain hashes. Any stale hash means unproved. A proof about a
/// hand-written model also needs the signature on that model.
pub fn is_proved(current: &Hashes, approvals: &[ApprovalFact], records: &[Record]) -> bool {
    approved(current.statement, approvals)
        && evidence_state(current, Evidence::KernelChecked, records) == EvidenceState::Current
        && unapproved_models(&current_models(current, records), approvals).is_empty()
}

/// The hand-written models that the records for the current hashes rest on.
pub fn current_models(current: &Hashes, records: &[Record]) -> Vec<TrustedModel> {
    let mut models: Vec<TrustedModel> = records
        .iter()
        .filter(|record| record.hashes == *current)
        .flat_map(|record| record.models.iter().cloned())
        .collect();
    models.sort();
    models.dedup();
    models
}

/// What is shown for an item: one word from the paper's vocabulary, or that only
/// the signature is missing from a proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Standing {
    Proved,
    /// The kernel accepted the proof, but nobody approved the statement. It is
    /// not proved in the paper's sense, and the gate refuses it.
    AwaitingApproval,
    BoundedChecked,
    ModelTested,
    Tested,
    DesignChecked,
    Stale,
    Unproved,
}

impl fmt::Display for Standing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Proved => "proved",
            Self::AwaitingApproval => "proved by the kernel, awaiting the owner's approval",
            Self::BoundedChecked => "bounded-checked",
            Self::ModelTested => "model-tested",
            Self::Tested => "tested",
            Self::DesignChecked => "design-checked",
            Self::Stale => "stale",
            Self::Unproved => "unproved",
        })
    }
}

/// The word for an item that claims `tier`, given the state of the evidence
/// that defines that tier. Without an approval nothing better than "unproved"
/// or "stale" is ever shown, except that a proof the kernel accepted says that it
/// waits for one. A proof that rests on an unapproved model stays "unproved",
/// because it may be about something else than the code.
pub fn standing(
    tier: Tier,
    approved: bool,
    models_approved: bool,
    state: EvidenceState,
) -> Standing {
    match (state, approved && models_approved, tier) {
        (EvidenceState::Stale { .. }, ..) => Standing::Stale,
        (EvidenceState::Current, true, Tier::T4) => Standing::Proved,
        (EvidenceState::Current, true, Tier::T3) => Standing::BoundedChecked,
        (EvidenceState::Current, true, Tier::T2) => Standing::ModelTested,
        (EvidenceState::Current, true, Tier::T1) => Standing::Tested,
        (EvidenceState::Current, true, Tier::D) => Standing::DesignChecked,
        (EvidenceState::Current, false, Tier::T4) if models_approved => Standing::AwaitingApproval,
        _ => Standing::Unproved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::Digest;

    fn hashes(statement: u8, code: u8, toolchain: u8) -> Hashes {
        Hashes {
            statement: StatementHash(Digest([statement; 32])),
            code: CodeHash(Digest([code; 32])),
            toolchain: ToolchainHash(Digest([toolchain; 32])),
        }
    }

    fn kernel(hashes: Hashes, passed: bool, axioms: &[&str]) -> Record {
        Record {
            evidence: Evidence::KernelChecked,
            hashes,
            passed,
            axioms: axioms.iter().map(|a| (*a).to_owned()).collect(),
            models: vec![],
        }
    }

    fn approval(statement: u8, signature_valid: bool) -> ApprovalFact {
        ApprovalFact {
            statement: hashes(statement, 0, 0).statement,
            signature_valid,
        }
    }

    #[test]
    fn proved_needs_both_rows_for_the_current_hashes() {
        let now = hashes(1, 1, 1);
        let good = kernel(now, true, &["propext"]);
        let proved = |a: &[ApprovalFact], r: &[Record]| is_proved(&now, a, r);

        assert!(proved(&[approval(1, true)], std::slice::from_ref(&good)));
        assert!(!proved(&[], std::slice::from_ref(&good)), "no approval");
        assert!(
            !proved(&[approval(1, false)], std::slice::from_ref(&good)),
            "bad signature"
        );
        assert!(
            !proved(&[approval(2, true)], std::slice::from_ref(&good)),
            "old statement"
        );
        assert!(!proved(&[approval(1, true)], &[]), "no check");
        assert!(
            !proved(&[approval(1, true)], &[kernel(now, false, &[])]),
            "failed check"
        );
        let mut tested = good.clone();
        tested.evidence = Evidence::Tested;
        assert!(
            !proved(&[approval(1, true)], &[tested]),
            "a test is not a proof"
        );
    }

    #[test]
    fn any_stale_hash_means_unproved() {
        let now = hashes(1, 1, 1);
        for bits in 1..8u8 {
            let (s, c, t) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let old = hashes(1 + u8::from(s), 1 + u8::from(c), 1 + u8::from(t));
            let records = [kernel(old, true, &[])];
            assert!(!is_proved(&now, &[approval(1, true)], &records));
            assert_eq!(
                evidence_state(&now, Evidence::KernelChecked, &records),
                EvidenceState::Stale {
                    statement: s,
                    code: c,
                    toolchain: t
                }
            );
        }
    }

    #[test]
    fn non_standard_axioms_do_not_count() {
        let now = hashes(1, 1, 1);
        for axiom in ["sorryAx", "Lean.ofReduceBool", "MyProject.trust_me"] {
            let records = [kernel(now, true, &["propext", axiom])];
            assert!(!is_proved(&now, &[approval(1, true)], &records), "{axiom}");
        }
    }

    #[test]
    fn one_failing_current_record_outweighs_a_passing_one() {
        let now = hashes(1, 1, 1);
        let mut records = vec![kernel(now, true, &[]), kernel(now, false, &[])];
        for _ in 0..2 {
            assert_eq!(
                evidence_state(&now, Evidence::KernelChecked, &records),
                EvidenceState::Failed
            );
            records.reverse();
        }
    }

    #[test]
    fn a_stale_failure_does_not_spoil_a_current_pass() {
        let now = hashes(1, 1, 1);
        let records = [kernel(hashes(1, 2, 1), false, &[]), kernel(now, true, &[])];
        assert_eq!(
            evidence_state(&now, Evidence::KernelChecked, &records),
            EvidenceState::Current
        );
    }

    #[test]
    fn a_tier_needs_its_own_evidence_and_no_other() {
        let evidence: Vec<_> = Tier::ALL
            .into_iter()
            .filter_map(required_evidence)
            .collect();
        assert_eq!(evidence, Evidence::ALL);
        assert_eq!(required_evidence(Tier::T0), None);
        assert_eq!(required_evidence(Tier::T4), Some(Evidence::KernelChecked));
    }

    #[test]
    fn a_proof_on_a_model_needs_the_signed_model() {
        let now = hashes(1, 1, 1);
        let mut record = kernel(now, true, &[]);
        record.models.push(TrustedModel {
            name: "alloc.vec.Vec.pop".into(),
            hash: hashes(9, 0, 0).statement,
        });
        let proved =
            |approvals: &[ApprovalFact]| is_proved(&now, approvals, std::slice::from_ref(&record));
        assert!(proved(&[approval(1, true), approval(9, true)]));
        assert!(!proved(&[approval(1, true)]), "unsigned model");
        assert!(
            !proved(&[approval(1, true), approval(9, false)]),
            "bad signature"
        );
        assert!(
            !proved(&[approval(1, true), approval(8, true)]),
            "changed model"
        );
    }

    #[test]
    fn nothing_unapproved_gets_a_good_word() {
        for tier in Tier::ALL {
            let waits = tier == Tier::T4;
            let expected = if waits {
                Standing::AwaitingApproval
            } else {
                Standing::Unproved
            };
            let current = EvidenceState::Current;
            assert_eq!(standing(tier, false, true, current), expected);
            // An unapproved model, with or without an approved statement.
            assert_eq!(standing(tier, false, false, current), Standing::Unproved);
            assert_eq!(standing(tier, true, false, current), Standing::Unproved);
        }
        assert_eq!(
            standing(Tier::T0, true, true, EvidenceState::Current),
            Standing::Unproved
        );
    }

    #[test]
    fn only_current_kernel_evidence_waits_for_approval() {
        let stale = EvidenceState::Stale {
            statement: false,
            code: true,
            toolchain: false,
        };
        for (state, expected) in [
            (EvidenceState::Missing, Standing::Unproved),
            (EvidenceState::Failed, Standing::Unproved),
            (stale, Standing::Stale),
        ] {
            assert_eq!(standing(Tier::T4, false, true, state), expected);
        }
    }
}
