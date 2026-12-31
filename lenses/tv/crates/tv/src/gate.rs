//! The CI gate. It reads the ledger, trusts none of it, and runs every checker
//! again. It changes nothing in the ledger.

use std::collections::HashMap;

use anyhow::Result;
use tv_ledger::Ledger;
use tv_policy::{
    Evidence, Hashes, Rerun, RerunResult, Tier, approved, gate as rules, required_evidence,
};

use crate::approval::Signers;
use crate::checker::{Checker, Request};
use crate::evidence::{Approvals, Toolchains, proof_in_force, records};
use crate::scan::Scan;
use crate::workspace::Workspace;

pub struct Item {
    pub id: String,
    pub tier: Tier,
    /// Empty if the item passes.
    pub blockers: Vec<String>,
}

pub struct Report {
    /// Failures that belong to no single item.
    pub problems: Vec<String>,
    pub items: Vec<Item>,
}

impl Report {
    /// The gate needs a positive count of checked items.
    pub fn passes(&self) -> bool {
        self.problems.is_empty()
            && !self.items.is_empty()
            && self.items.iter().all(|i| i.blockers.is_empty())
    }
}

pub async fn run(
    workspace: &Workspace,
    ledger: &Ledger,
    signers: &Signers,
    checkers: &[Box<dyn Checker>],
) -> Result<Report> {
    let scan = Scan::of(workspace)?;
    let mut problems = scan.problems.clone();
    if scan.specs.is_empty() {
        problems.push("there are no contracts, so nothing was checked".to_owned());
    }
    if !signers.path.is_file() {
        problems.push(format!(
            "there is no allowed-signers file at {}, so no approval can be verified",
            signers.path.display()
        ));
    }
    let approvals = Approvals::verify(ledger, signers).await?;
    let in_code: Vec<String> = scan.specs.iter().map(|s| s.spec.id.clone()).collect();
    for id in rules::unretired_removals(&approvals.approved, &approvals.retired, &in_code) {
        problems.push(format!(
            "{id} was approved but is no longer in the code; restore it, or sign its retirement \
             with `tv approve --retire {id}`"
        ));
    }

    for now in &scan.models {
        if !approved(now.model.hash, &approvals.facts) {
            let name = &now.model.name;
            problems.push(format!(
                "the hand-written model {name} ({}) has no valid signed approval for its current \
                 text; read it and sign it with `tv approve --model {name}`",
                now.location
            ));
        }
    }

    let toolchains = Toolchains::of(checkers, workspace, &scan);
    let requests = requests(ledger, &scan, &toolchains).await?;
    let mut results: HashMap<(String, Evidence), RerunResult> = HashMap::new();
    for checker in checkers {
        let mine: Vec<Request> = requests
            .iter()
            .filter(|r| checker.provides().contains(&r.evidence))
            .cloned()
            .collect();
        match checker.check(workspace, &scan, &mine) {
            Ok(run) => {
                problems.extend(run.problems);
                for outcome in run.outcomes {
                    let key = (outcome.id, outcome.evidence);
                    if results.insert(key, outcome.result).is_some() {
                        problems.push(format!("{} gave two results for one item", checker.name()));
                    }
                }
            }
            Err(error) => problems.push(format!("{} did not run: {error:#}", checker.name())),
        }
    }

    // A check that edits the source, or an edit during the run, would leave
    // results about something else.
    if !Scan::of(workspace)?.same_as(&scan) {
        problems.push("the source changed while the gate was running".to_owned());
    }

    let tests = ledger.tests().await?;
    let mut items = Vec::new();
    for now in &scan.specs {
        let id = &now.spec.id;
        let reruns: Vec<Rerun> = required_evidence(now.spec.tier)
            .into_iter()
            .map(|evidence| {
                let expected: Result<Hashes, String> = toolchains.hashes(now, evidence);
                let result = match (&expected, results.remove(&(id.clone(), evidence))) {
                    (Err(reason), _) => RerunResult::NotChecked(reason.clone()),
                    (Ok(_), Some(result)) => result,
                    (Ok(_), None) => {
                        RerunResult::NotChecked("the checker gave no result".to_owned())
                    }
                };
                Rerun {
                    evidence,
                    expected: expected.ok(),
                    result,
                }
            })
            .collect();
        let records = records(ledger, &scan, &tests, id).await?;
        let blockers = rules::item_blockers(
            now.spec.tier,
            now.spec.statement,
            &approvals.facts,
            &records,
            &reruns,
        );
        items.push(Item {
            id: id.clone(),
            tier: now.spec.tier,
            blockers: blockers.iter().map(ToString::to_string).collect(),
        });
    }
    Ok(Report { problems, items })
}

/// One request for each item and kind of evidence whose checker can run.
async fn requests(ledger: &Ledger, scan: &Scan, toolchains: &Toolchains) -> Result<Vec<Request>> {
    let mut requests = Vec::new();
    for now in &scan.specs {
        if let Some(evidence) = required_evidence(now.spec.tier) {
            let Ok(hashes) = toolchains.hashes(now, evidence) else {
                continue;
            };
            let mut proof = None;
            if evidence == Evidence::KernelChecked {
                // The proof must come from the ledger, so that what is checked
                // again is what was recorded.
                let proofs = ledger.proofs(&now.spec.id).await?;
                if let Some((_, row)) = proof_in_force(&proofs, &hashes) {
                    let document = ledger.document(row.document).await?;
                    proof = document.map(|d| d.content);
                }
            }
            requests.push(Request {
                id: now.spec.id.clone(),
                evidence,
                item: now.spec.item.clone(),
                statement: now.statement.clone(),
                hashes,
                proof,
            });
        }
    }
    Ok(requests)
}
