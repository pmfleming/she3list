//! `tv status` and `tv explain`: what the ledger says about the code as it is
//! now. Both only read. Neither is a verdict; that is the gate's job.

use std::collections::BTreeMap;
use std::fmt::Write;

use anyhow::{Context, Result};
use tv_ledger::{CheckResult, Dated, Ledger, Review, ReviewState, SubjectKind, Test, TestResult};
use tv_policy::evidence::defining_evidence;
use tv_policy::{
    ContentHash, Evidence, EvidenceState, Record, Standing, Tier, approved, documents,
    evidence_state, gate as rules, required_evidence, standing,
};

use crate::approval::Signers;
use crate::checker::Checker;
use crate::evidence::{Approvals, Toolchains, records};
use crate::scan::{Scan, SpecNow};
use crate::workspace::Workspace;

/// Everything both commands need.
pub struct View<'a> {
    ledger: &'a Ledger,
    scan: Scan,
    approvals: Approvals,
    toolchains: Toolchains,
    tests: Vec<Dated<Test>>,
    signers: &'a Signers,
}

struct Assessment {
    approved: bool,
    evidence: Vec<(Evidence, Result<EvidenceState, String>)>,
    standing: Standing,
    records: Vec<Record>,
}

const PROMISES: [(Tier, &str); 6] = [
    (
        Tier::T0,
        "its crate meets the baseline: no unsafe code, panic lints, overflow checks and audited dependencies",
    ),
    (Tier::T1, "tests that name it pass"),
    (
        Tier::T2,
        "it agrees with a reference model on generated inputs",
    ),
    (
        Tier::T3,
        "a bounded checker finds no violation for any input within a stated bound",
    ),
    (Tier::T4, "the Lean kernel accepts a proof for all inputs"),
    (Tier::D, "a model of the design is checked before coding"),
];

impl<'a> View<'a> {
    pub async fn new(
        workspace: &Workspace,
        ledger: &'a Ledger,
        signers: &'a Signers,
        checkers: &[Box<dyn Checker>],
    ) -> Result<Self> {
        Ok(Self {
            ledger,
            scan: Scan::of(workspace)?,
            approvals: Approvals::verify(ledger, signers).await?,
            toolchains: Toolchains::of(checkers, workspace),
            tests: ledger.tests().await?,
            signers,
        })
    }

    async fn assess(&self, now: &SpecNow) -> Result<Assessment> {
        let records = records(self.ledger, &self.scan, &self.tests, &now.spec.id).await?;
        let approved = approved(now.spec.statement, &self.approvals.facts);
        let evidence: Vec<_> = required_evidence(now.spec.tier)
            .iter()
            .map(|&evidence| {
                let state = self
                    .toolchains
                    .hashes(now, evidence)
                    .map(|hashes| evidence_state(&hashes, evidence, &records));
                (evidence, state)
            })
            .collect();
        let own = defining_evidence(now.spec.tier);
        let own_state = evidence
            .iter()
            .find(|(evidence, _)| Some(*evidence) == own)
            .and_then(|(_, state)| state.clone().ok())
            .unwrap_or(EvidenceState::Missing);
        Ok(Assessment {
            approved,
            standing: standing(now.spec.tier, approved, own_state),
            evidence,
            records,
        })
    }

    pub async fn status(&self) -> Result<String> {
        let mut out = String::new();
        let mut counts: BTreeMap<Standing, usize> = BTreeMap::new();
        for now in &self.scan.specs {
            let found = self.assess(now).await?;
            *counts.entry(found.standing).or_default() += 1;
            let spec = &now.spec;
            writeln!(out, "{}: {}", spec.id, found.standing)?;
            writeln!(out, "    claims   {}", spec.tier)?;
            writeln!(out, "    item     {} ({})", spec.item, spec.location)?;
            writeln!(
                out,
                "    approval {}",
                self.approval_text(now, found.approved)
            )?;
            for (evidence, state) in &found.evidence {
                match state {
                    Ok(state) => writeln!(out, "    {evidence}: {state}")?,
                    Err(reason) => writeln!(out, "    {evidence}: missing ({reason})")?,
                }
            }
        }
        if self.scan.specs.is_empty() {
            writeln!(out, "There are no contracts in this workspace.")?;
        }

        writeln!(out, "\nSpecifications: {}", self.scan.specs.len())?;
        for (standing, count) in counts {
            writeln!(out, "    {standing}: {count}")?;
        }
        self.test_counts(&mut out).await?;
        for id in self.removed() {
            writeln!(
                out,
                "Problem: {id} was approved but is no longer in the code."
            )?;
        }
        for problem in &self.scan.problems {
            writeln!(out, "Problem: {problem}")?;
        }
        writeln!(
            out,
            "\nThis is what the ledger records. Only `tv gate` checks it again."
        )?;
        Ok(out)
    }

    fn removed(&self) -> Vec<String> {
        let in_code: Vec<String> = self.scan.specs.iter().map(|s| s.spec.id.clone()).collect();
        rules::unretired_removals(&self.approvals.approved, &self.approvals.retired, &in_code)
    }

    fn approval_text(&self, now: &SpecNow, approved: bool) -> &'static str {
        if approved {
            "signed for the current statement"
        } else if self.approvals.approved.contains(&now.spec.id) {
            "missing: an earlier statement was approved, not this one"
        } else if !self.signers.path.is_file() {
            "missing: there is no allowed-signers file to verify signatures with"
        } else {
            "missing"
        }
    }

    /// Tests by category, and how many cards nobody has reviewed. Only cards of
    /// tests as they are written now count.
    async fn test_counts(&self, out: &mut String) -> Result<()> {
        let reviews = self.ledger.reviews().await?;
        let mut latest: BTreeMap<String, &Dated<Test>> = BTreeMap::new();
        for test in &self.tests {
            latest.insert(test.row.subject(), test);
        }
        let mut categories: BTreeMap<&str, usize> = BTreeMap::new();
        let (mut unreviewed, mut unexplained, mut uncategorised) = (0, 0, 0);
        for (subject, test) in &latest {
            match find_card(&reviews, SubjectKind::Test, subject, test.row.test) {
                Some(card) => {
                    *categories.entry(card.category.as_str()).or_default() += 1;
                    unreviewed += usize::from(card.state == ReviewState::Unreviewed);
                    unexplained += usize::from(card.explanation.is_none());
                }
                None => uncategorised += 1,
            }
        }
        writeln!(out, "Recorded tests: {}", latest.len())?;
        for (category, count) in categories {
            writeln!(out, "    {category}: {count}")?;
        }
        if uncategorised > 0 {
            writeln!(out, "    without a category: {uncategorised}")?;
        }
        writeln!(
            out,
            "    unreviewed: {unreviewed}, unexplained: {unexplained}"
        )?;
        Ok(())
    }

    pub async fn explain(&self, id: &str) -> Result<String> {
        let mut out = String::new();
        if let Some(now) = self.scan.spec(id) {
            self.explain_current(&mut out, now).await?;
        } else {
            let specs = self.ledger.specs().await?;
            let (spec, _) = specs
                .iter()
                .find(|(spec, _)| spec.id == id)
                .with_context(|| format!("neither the code nor the ledger knows {id}"))?;
            writeln!(out, "{id} is no longer in the code.")?;
            writeln!(
                out,
                "It was last seen on {} at {}.",
                spec.item, spec.location
            )?;
            if self.approvals.retired.iter().any(|r| r == id) {
                writeln!(out, "Its retirement was signed.")?;
            }
        }
        self.history(&mut out, id).await?;
        Ok(out)
    }

    async fn explain_current(&self, out: &mut String, now: &SpecNow) -> Result<()> {
        let found = self.assess(now).await?;
        let spec = &now.spec;
        writeln!(out, "{}\n", spec.id)?;
        writeln!(out, "Promise: {}", now.promise)?;
        writeln!(out, "It is made by {} ({}).\n", spec.item, spec.location)?;
        writeln!(out, "Formal statement:")?;
        for line in now.statement.trim_matches('\n').lines() {
            writeln!(out, "    {line}")?;
        }
        let meaning = PROMISES
            .iter()
            .find(|(tier, _)| *tier == spec.tier)
            .map_or("", |(_, text)| text);
        writeln!(out, "\nIt claims {}: {meaning}.", spec.tier)?;
        writeln!(out, "The ledger supports: {}.\n", found.standing)?;
        writeln!(
            out,
            "Approval: {}.",
            self.approval_text(now, found.approved)
        )?;
        for (evidence, state) in &found.evidence {
            match state {
                Ok(state) => writeln!(out, "Evidence, {evidence}: {state}.")?,
                Err(reason) => writeln!(out, "Evidence, {evidence}: missing ({reason}).")?,
            }
            if let Ok(EvidenceState::Stale { code: true, .. }) = state {
                self.explain_change(out, now, *evidence, &found.records)
                    .await?;
            }
        }
        writeln!(out, "\nStatement hash: {}", spec.statement)?;
        writeln!(out, "Code hash:      {}", spec.code)?;
        Ok(())
    }

    /// Names what changed since the last passing check.
    async fn explain_change(
        &self,
        out: &mut String,
        now: &SpecNow,
        evidence: Evidence,
        records: &[Record],
    ) -> Result<()> {
        let last = records
            .iter()
            .rev()
            .find(|r| r.evidence == evidence && r.succeeded());
        let Some(last) = last else { return Ok(()) };
        let hash = ContentHash::from(last.hashes.code);
        if let Some(old) = self.ledger.document_text(hash).await? {
            writeln!(out, "    Changed since then:")?;
            for label in documents::code_differences(&old, &now.code_document) {
                writeln!(out, "    - {label}")?;
            }
        }
        Ok(())
    }

    async fn history(&self, out: &mut String, id: &str) -> Result<()> {
        let mut events: Vec<(String, String)> = Vec::new();
        for (row, fact) in self
            .ledger
            .approvals()
            .await?
            .iter()
            .zip(&self.approvals.facts)
        {
            let hash = ContentHash::from(row.statement);
            let Some(text) = self.ledger.document_text(hash).await? else {
                continue;
            };
            let what = if documents::statement_id(&text) == Some(id) {
                "the statement"
            } else if documents::retirement_id(&text) == Some(id) {
                "the retirement"
            } else {
                continue;
            };
            let verb = if fact.signature_valid {
                "signed"
            } else {
                "has a row for, without a valid signature,"
            };
            let short = &row.statement.to_string()[..12];
            let event = format!("{} {verb} {what} {short}", row.approver);
            events.push((row.approved_at.clone(), event));
        }
        for proof in self.ledger.proofs(id).await? {
            let short = proof.row.1.document.to_string()[..12].to_owned();
            events.push((proof.at, format!("proof {short} was stored")));
        }
        for check in self.ledger.checks(id).await? {
            let row = &check.row;
            let result = match row.result {
                CheckResult::Passed => "passed",
                CheckResult::Failed => "failed",
            };
            let mut event = format!("{} {} {result}", row.checker, row.checker_version);
            if row.evidence == Evidence::KernelChecked {
                let axioms = match row.axioms.as_slice() {
                    [] => "no axioms".to_owned(),
                    axioms => format!("the axioms {}", axioms.join(", ")),
                };
                write!(event, ", using {axioms}")?;
            }
            if !row.detail.is_empty() {
                write!(event, ": {}", row.detail)?;
            }
            events.push((check.at, event));
        }
        let reviews = self.ledger.reviews().await?;
        for test in &self.tests {
            if test.row.link.as_ref().is_none_or(|l| l.spec_id != id) {
                continue;
            }
            let row = &test.row;
            let result = match row.result {
                TestResult::Passed => "passed",
                TestResult::Failed => "failed",
                TestResult::Ignored => "was ignored",
            };
            let mut event = format!("{} test {} {result}", row.kind, row.name);
            if let Some(card) = find_card(&reviews, SubjectKind::Test, &row.subject(), row.test) {
                write!(event, " ({}, {})", card.category, card.state)?;
            }
            events.push((test.at.clone(), event));
        }
        events.sort();
        writeln!(out, "\nHistory:")?;
        if events.is_empty() {
            writeln!(out, "    Nothing is recorded yet.")?;
        }
        for (at, event) in events {
            writeln!(out, "    {at}  {event}")?;
        }
        Ok(())
    }
}

fn find_card<'r>(
    reviews: &'r [Review],
    kind: SubjectKind,
    subject: &str,
    hash: ContentHash,
) -> Option<&'r Review> {
    reviews
        .iter()
        .find(|r| r.subject_kind == kind && r.subject == subject && r.subject_hash == hash)
}
