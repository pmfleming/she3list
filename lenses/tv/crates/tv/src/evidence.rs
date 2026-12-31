//! Turns ledger rows into the facts that the pure rules judge.

use std::collections::{BTreeSet, HashMap};

use anyhow::Result;
use tv_ledger::{CheckSubject, Dated, Ledger, Proof, ProofId, Test};
use tv_policy::documents::Signed;
use tv_policy::{
    ApprovalFact, ContentHash, Evidence, Hashes, Record, StatementHash, ToolchainHash,
    required_evidence,
};

use crate::approval::Signers;
use crate::checker::Checker;
use crate::scan::{Scan, SpecNow};
use crate::workspace::Workspace;

/// Approvals whose signatures were checked just now.
#[derive(Default)]
pub struct Approvals {
    /// One for each approval row, in the order of the ledger.
    pub facts: Vec<ApprovalFact>,
    /// Statements with a valid signature, current or not, by identifier.
    pub approved: Vec<(String, StatementHash)>,
    /// Statements whose retirement has a valid signature.
    pub retired: Vec<StatementHash>,
}

impl Approvals {
    pub async fn verify(ledger: &Ledger, signers: &Signers) -> Result<Self> {
        let mut approvals = Self::default();
        for row in ledger.approvals().await? {
            let signature_valid = signers.verify(row.statement, &row.approver, &row.signature)?;
            approvals.facts.push(ApprovalFact {
                statement: row.statement,
                signature_valid,
            });
            if !signature_valid {
                continue;
            }
            // The document's hash is verified on reading, so the signature
            // covers everything in it.
            let hash = ContentHash::from(row.statement);
            let Some(text) = ledger.document_text(hash).await? else {
                continue;
            };
            match Signed::read(&text) {
                Some(Signed::Statement { id }) => approvals.approved.push((id, row.statement)),
                Some(Signed::Retirement { statements, .. }) => approvals.retired.extend(statements),
                Some(Signed::Model { .. }) | None => {}
            }
        }
        Ok(approvals)
    }

    /// Every statement of an item that was validly approved.
    pub fn statements(&self, id: &str) -> Vec<StatementHash> {
        self.approved
            .iter()
            .filter(|(other, _)| other == id)
            .map(|(_, hash)| *hash)
            .collect()
    }
}

/// The toolchain document of each kind of evidence, or why there is none.
pub struct Toolchains(HashMap<Evidence, Result<String, String>>);

impl Toolchains {
    /// Asks only the checkers that some item needs. The proof tools take time to
    /// build where they are not built yet.
    pub fn of(checkers: &[Box<dyn Checker>], workspace: &Workspace, scan: &Scan) -> Self {
        let needed: BTreeSet<Evidence> = scan
            .specs
            .iter()
            .filter_map(|now| required_evidence(now.spec.tier))
            .collect();
        let mut all = HashMap::new();
        for checker in checkers {
            if !checker.provides().iter().any(|e| needed.contains(e)) {
                continue;
            }
            let document = checker
                .toolchain(workspace, scan)
                .map_err(|e| format!("{e:#}"));
            for evidence in checker.provides() {
                all.insert(*evidence, document.clone());
            }
        }
        Self(all)
    }

    pub fn hash(&self, evidence: Evidence) -> Result<ToolchainHash, String> {
        match self.0.get(&evidence) {
            Some(Ok(document)) => Ok(tv_ledger::hashing::toolchain_hash(document)),
            Some(Err(reason)) => Err(reason.clone()),
            None => Err(format!("no checker gives {evidence} evidence yet")),
        }
    }

    pub fn hashes(&self, now: &SpecNow, evidence: Evidence) -> Result<Hashes, String> {
        Ok(Hashes {
            statement: now.spec.statement,
            code: now.spec.code,
            toolchain: self.hash(evidence)?,
        })
    }
}

/// Whether a recorded result belongs to a test as it is written now, and the
/// test still names the specification.
pub fn is_current_test(scan: &Scan, row: &Test) -> bool {
    let key = (row.package.clone(), row.target.clone(), row.name.clone());
    scan.tests.get(&key).is_some_and(|now| {
        now.hash == row.test
            && now.kind == row.kind
            && row
                .link
                .as_ref()
                .is_some_and(|link| now.specs.contains(&link.spec_id))
    })
}

/// The proof in force for exactly these hashes: the last one recorded.
pub fn proof_in_force<'p>(
    proofs: &'p [Dated<(ProofId, Proof)>],
    hashes: &Hashes,
) -> Option<&'p (ProofId, Proof)> {
    let mut newest_first = proofs.iter().rev().map(|dated| &dated.row);
    newest_first.find(|(_, proof)| proof.hashes == *hashes)
}

/// Every record about a specification that could still count. Results of tests
/// that were since removed, edited or unlinked are left out, and so are checks
/// of a proof that a later one replaced.
pub async fn records(
    ledger: &Ledger,
    scan: &Scan,
    tests: &[Dated<Test>],
    id: &str,
) -> Result<Vec<Record>> {
    let proofs = ledger.proofs(id).await?;
    let mut records = Vec::new();
    for check in ledger.checks(id).await? {
        let check = check.row;
        let replaced = match &check.subject {
            CheckSubject::Proof(proof) => {
                proof_in_force(&proofs, &check.hashes).is_none_or(|(id, _)| id != proof)
            }
            CheckSubject::Harness(_) => false,
        };
        // Tests have a table of their own, and a kernel check is always about a
        // proof; no other row can stand in.
        let fits = match check.evidence {
            Evidence::Tested | Evidence::ModelTested => false,
            Evidence::KernelChecked => matches!(check.subject, CheckSubject::Proof(_)),
            Evidence::BoundedChecked | Evidence::DesignChecked => true,
        };
        if fits && !replaced {
            records.extend(check.record());
        }
    }
    records.extend(
        tests
            .iter()
            .map(|dated| &dated.row)
            .filter(|t| t.link.as_ref().is_some_and(|l| l.spec_id == id))
            .filter(|t| is_current_test(scan, t))
            .flat_map(Test::records),
    );
    Ok(records)
}
