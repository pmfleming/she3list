//! Turns ledger rows into the facts that the pure rules judge.

use std::collections::HashMap;

use anyhow::Result;
use tv_ledger::{Dated, Ledger, Test};
use tv_policy::{ApprovalFact, ContentHash, Evidence, Hashes, Record, ToolchainHash, documents};

use crate::approval::Signers;
use crate::checker::Checker;
use crate::scan::{Scan, SpecNow};
use crate::workspace::Workspace;

/// Approvals whose signatures were checked just now.
#[derive(Default)]
pub struct Approvals {
    pub facts: Vec<ApprovalFact>,
    /// Identifiers with a validly approved statement, current or not.
    pub approved: Vec<String>,
    pub retired: Vec<String>,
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
            // covers the identifier in it.
            let hash = ContentHash::from(row.statement);
            if let Some(text) = ledger.document_text(hash).await? {
                if let Some(id) = documents::statement_id(&text) {
                    approvals.approved.push(id.to_owned());
                } else if let Some(id) = documents::retirement_id(&text) {
                    approvals.retired.push(id.to_owned());
                }
            }
        }
        Ok(approvals)
    }
}

/// The toolchain document of each kind of evidence, or why there is none.
pub struct Toolchains(HashMap<Evidence, Result<String, String>>);

impl Toolchains {
    pub fn of(checkers: &[Box<dyn Checker>], workspace: &Workspace) -> Self {
        let mut all = HashMap::new();
        for checker in checkers {
            let document = checker.toolchain(workspace).map_err(|e| format!("{e:#}"));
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

/// Every record about a specification that could still count. Results of tests
/// that were since removed, edited or unlinked are left out.
pub async fn records(
    ledger: &Ledger,
    scan: &Scan,
    tests: &[Dated<Test>],
    id: &str,
) -> Result<Vec<Record>> {
    let mut records: Vec<Record> = ledger
        .checks(id)
        .await?
        .iter()
        .map(|check| check.row.record())
        // Tests have a table of their own; a check row cannot stand in.
        .filter(|r| !matches!(r.evidence, Evidence::Tested | Evidence::ModelTested))
        .collect();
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
