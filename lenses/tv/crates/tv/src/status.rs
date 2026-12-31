//! `tv status` and `tv explain`: what the ledger says about the code as it is
//! now. Both only read. Neither is a verdict; that is the gate's job.

use std::collections::BTreeMap;
use std::fmt::Write;

use anyhow::{Context, Result};
use tv_ledger::{CheckResult, CheckSubject, Dated, Ledger, Test, TestResult};
use tv_policy::documents::Signed;
use tv_policy::{
    ContentHash, Evidence, EvidenceState, Record, Standing, Tier, TrustedModel, approved,
    current_models, documents, evidence_state, gate as rules, required_evidence, standing,
    unapproved_models,
};

use crate::approval::Signers;
use crate::cards;
use crate::checker::Checker;
use crate::evidence::{Approvals, Toolchains, records};
use crate::scan::{ModelNow, Scan, SpecNow};
use crate::workspace::Workspace;

/// What the ledger supports for each T4 item, for the review cards. The proof
/// tools are asked for their version only if the ledger holds a proof.
pub async fn proof_standings(
    workspace: &Workspace,
    ledger: &Ledger,
    signers: &Signers,
    mut checkers: Vec<Box<dyn Checker>>,
) -> Result<BTreeMap<String, Standing>> {
    let mut view = View::new(workspace, ledger, signers, &[]).await?;
    view.scan.specs.retain(|now| now.spec.tier == Tier::T4);
    let mut has_proof = false;
    for now in &view.scan.specs {
        has_proof |= !ledger.proofs(&now.spec.id).await?.is_empty();
    }
    if has_proof {
        checkers.retain(|c| c.provides().contains(&Evidence::KernelChecked));
        view.toolchains = Toolchains::of(&checkers, workspace, &view.scan);
    }
    let mut standings = BTreeMap::new();
    for now in &view.scan.specs {
        standings.insert(now.spec.id.clone(), view.assess(now).await?.standing);
    }
    Ok(standings)
}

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
    /// The evidence that the tier asks for. Only T0 asks for none.
    evidence: Option<(Evidence, Result<EvidenceState, String>)>,
    /// The hand-written models that the evidence rests on.
    models: Vec<TrustedModel>,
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
        let scan = Scan::of(workspace)?;
        Ok(Self {
            ledger,
            approvals: Approvals::verify(ledger, signers).await?,
            toolchains: Toolchains::of(checkers, workspace, &scan),
            scan,
            tests: ledger.tests().await?,
            signers,
        })
    }

    async fn assess(&self, now: &SpecNow) -> Result<Assessment> {
        let records = records(self.ledger, &self.scan, &self.tests, &now.spec.id).await?;
        let approved = approved(now.spec.statement, &self.approvals.facts);
        let mut models = Vec::new();
        let evidence = required_evidence(now.spec.tier).map(|evidence| {
            let state = self.toolchains.hashes(now, evidence).map(|hashes| {
                models = current_models(&hashes, &records);
                evidence_state(&hashes, evidence, &records)
            });
            (evidence, state)
        });
        let state = match &evidence {
            Some((_, Ok(state))) => *state,
            _ => EvidenceState::Missing,
        };
        let models_approved = unapproved_models(&models, &self.approvals.facts).is_empty();
        Ok(Assessment {
            approved,
            standing: standing(now.spec.tier, approved, models_approved, state),
            evidence,
            models,
            records,
        })
    }

    /// What a reader must know about each model that a result rests on.
    fn model_text(&self, model: &TrustedModel) -> String {
        let place = self
            .scan
            .model(&model.name)
            .map_or("no longer in the code", |now| now.location.as_str());
        let signed = if approved(model.hash, &self.approvals.facts) {
            "trusted by signature, not proved"
        } else {
            "NOT APPROVED, so the result does not count"
        };
        format!("the hand-written model {} ({place}): {signed}", model.name)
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
            match &found.evidence {
                Some((evidence, Ok(state))) => writeln!(out, "    {evidence}: {state}")?,
                Some((evidence, Err(reason))) => {
                    writeln!(out, "    {evidence}: missing ({reason})")?;
                }
                None => writeln!(out, "    evidence: none that could be checked")?,
            }
            for model in &found.models {
                writeln!(out, "    rests on {}", self.model_text(model))?;
            }
        }
        if self.scan.specs.is_empty() {
            writeln!(out, "There are no contracts in this workspace.")?;
        }

        writeln!(out, "\nSpecifications: {}", self.scan.specs.len())?;
        for (standing, count) in counts {
            writeln!(out, "    {standing}: {count}")?;
        }
        let unsigned = |m: &&ModelNow| !approved(m.model.hash, &self.approvals.facts);
        for model in self.scan.models.iter().filter(unsigned) {
            let name = &model.model.name;
            writeln!(
                out,
                "Problem: the hand-written model {name} ({}) is not approved.",
                model.location
            )?;
        }
        let cards = cards::all(&self.scan, self.ledger).await?;
        out.push_str(&cards::counts(&cards)?);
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
        } else if !self.approvals.statements(&now.spec.id).is_empty() {
            "missing: an earlier statement was approved, not this one"
        } else if !self.signers.path.is_file() {
            "missing: there is no allowed-signers file to verify signatures with"
        } else {
            "missing"
        }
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
            let approved = self.approvals.statements(id);
            let retired = |hash| self.approvals.retired.contains(hash);
            if !approved.is_empty() && approved.iter().all(retired) {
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
        if let Some((evidence, state)) = &found.evidence {
            match state {
                Ok(state) => writeln!(out, "Evidence, {evidence}: {state}.")?,
                Err(reason) => writeln!(out, "Evidence, {evidence}: missing ({reason}).")?,
            }
            if let Ok(EvidenceState::Stale { code: true, .. }) = state {
                self.explain_change(out, now, *evidence, &found.records)
                    .await?;
            }
        }
        for model in &found.models {
            writeln!(out, "It rests on {}.", self.model_text(model))?;
        }
        for (label, _) in &now.relies_on {
            writeln!(out, "The statement gets its meaning from {label}.")?;
        }
        writeln!(out, "\nStatement hash: {}", spec.statement)?;
        writeln!(out, "Code hash:      {}", spec.code)?;
        self.cards_and_documents(out, &spec.id).await
    }

    /// The review card of everything that supports an item, and the documents of
    /// its last check.
    async fn cards_and_documents(&self, out: &mut String, id: &str) -> Result<()> {
        writeln!(out, "\nSupported by:")?;
        let entries = cards::all(&self.scan, self.ledger).await?;
        for entry in &entries {
            if !entry.subject.specs.iter().any(|s| s == id) {
                continue;
            }
            let (kind, name) = (entry.subject.kind, &entry.subject.name);
            writeln!(
                out,
                "    {kind} {name} ({}, {}): {}",
                entry.category(),
                entry.state(),
                entry.explanation().unwrap_or("no explanation yet")
            )?;
        }
        let checks = self.ledger.checks(id).await?;
        if let Some(last) = checks.last() {
            writeln!(
                out,
                "\nDocuments of the last check (`tv document HASH` prints one):"
            )?;
            for (name, hash) in &last.row.documents {
                writeln!(out, "    {hash}  {name}")?;
            }
        }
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
            let what = match Signed::read(&text) {
                Some(signed) if signed.subject() == id => format!("the {}", signed.kind()),
                _ => continue,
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
            let row = &proof.row.1;
            let short = &row.document.to_string()[..12];
            let event = format!("proof {short} from {} was stored", row.location);
            events.push((proof.at, event));
        }
        for check in self.ledger.checks(id).await? {
            let row = &check.row;
            let result = match row.result {
                CheckResult::Passed => "passed",
                CheckResult::Failed => "failed",
                CheckResult::Unsupported => "could not handle it",
            };
            let mut event = format!("{} {} {result}", row.checker, row.checker_version);
            if let CheckSubject::Harness(name) = &row.subject {
                write!(event, ", harness {name}")?;
            }
            if row.evidence == Evidence::KernelChecked && row.result == CheckResult::Passed {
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
            let event = format!("{} test {} {result}", row.kind, row.name);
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
