//! The Lean kernel check of T4 items, by `lean-check`.

use std::rc::Rc;

use anyhow::{Context, Result};
use tv_policy::lean::undeclared_definitions;
use tv_policy::{Evidence, Hashes, RerunResult, TrustedModel, Verdict};

use crate::checker::{Checker, Outcome, Request, Run};
use crate::scan::{Scan, SpecNow};
use crate::tools::{self, Program, Report, Session, Tools};
use crate::workspace::{Package, Workspace};

pub const PROGRAM: &str = "lean-check";

pub struct LeanKernel {
    pub tools: Rc<Tools>,
}

impl LeanKernel {
    pub fn program(&self, workspace: &Workspace) -> Result<Program> {
        self.tools.program(workspace, PROGRAM)
    }

    /// Checks one proof file for some specifications of one package.
    pub fn run(
        &self,
        workspace: &Workspace,
        scan: &Scan,
        package: &Package,
        specs: &[&SpecNow],
        proof: Option<&[u8]>,
    ) -> Result<Session> {
        let program = self.program(workspace)?;
        tools::run(&program, workspace, scan, package, specs, proof)
    }
}

/// The toolchain document. Hand-written models belong to it: changing one may
/// change any result.
pub fn toolchain(program: &Program, scan: &Scan) -> Result<String> {
    let models = scan.models.iter().map(|m| {
        let key = format!("hand-written model {}", m.model.name);
        (key, m.model.hash.to_string())
    });
    program.document("lean-kernel", models.collect())
}

/// What a finished run says about one specification.
pub fn outcome(session: &Session, scan: &Scan, now: &SpecNow, hashes: Hashes) -> RerunResult {
    let reason = session.reason.clone();
    match session.verdict {
        Verdict::Good => passed(session, scan, now, hashes)
            .unwrap_or_else(|error| RerunResult::ToolBroken(format!("{error:#}"))),
        Verdict::Refused if missing_only(session) => {
            let theorem = session.manifest.theorem(&now.spec.id);
            let proved = |r: &Report| r.proved.contains(&theorem);
            if session.report.as_ref().is_some_and(proved) {
                passed(session, scan, now, hashes)
                    .unwrap_or_else(|error| RerunResult::ToolBroken(format!("{error:#}")))
            } else {
                RerunResult::Failed("the proof file has no theorem for it".to_owned())
            }
        }
        Verdict::Refused => RerunResult::Failed(reason),
        Verdict::Unsupported => {
            RerunResult::NotChecked(format!("Lean cannot be given this code: {reason}"))
        }
        Verdict::Broken => RerunResult::ToolBroken(reason),
    }
}

/// Whether the run was refused for one reason only: some contracts have no
/// theorem. All others have passed every gate then.
fn missing_only(session: &Session) -> bool {
    session
        .report
        .as_ref()
        .is_some_and(|r| r.stage == "theorem-missing" && !r.proved.is_empty())
}

fn passed(session: &Session, scan: &Scan, now: &SpecNow, hashes: Hashes) -> Result<RerunResult> {
    let report = session.report.as_ref().context("there is no report")?;
    let theorem = session.manifest.theorem(&now.spec.id);
    let axioms = report
        .axioms_report
        .iter()
        .find_map(|line| axioms(line, &theorem))
        .with_context(|| format!("the report lists no axioms for {theorem}"))?;
    let rests_on = report
        .rests_on
        .iter()
        .find(|r| r.theorem == theorem)
        .with_context(|| format!("the report does not say what {theorem} rests on"))?;

    let mut definitions = Vec::new();
    let mut models: Vec<TrustedModel> = Vec::new();
    for module in &rests_on.modules {
        let units = &session.manifest.units;
        let unit = units
            .iter()
            .find(|u| u.module == *module)
            .with_context(|| format!("the report names the unknown module {module}"))?;
        if unit.kind == "model" {
            let model = scan
                .model(&unit.name)
                .with_context(|| format!("there is no model {}", unit.name))?;
            models.push(model.model.clone());
        } else {
            definitions.push(unit.name.clone());
        }
    }
    let hidden = undeclared_definitions(&definitions, now.definitions.as_deref());
    if !hidden.is_empty() {
        return Ok(RerunResult::Failed(format!(
            "the statement uses definitions from {}, which its contract does not name, so the \
             signature does not cover them",
            hidden.join(", ")
        )));
    }
    Ok(RerunResult::Passed {
        hashes,
        axioms,
        models,
    })
}

/// Reads a line of `#print axioms` if it is about `theorem`.
fn axioms(line: &str, theorem: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix(&format!("'{theorem}' "))?;
    if rest == "does not depend on any axioms" {
        return Some(Vec::new());
    }
    let list = rest
        .strip_prefix("depends on axioms: [")?
        .strip_suffix(']')?;
    Some(list.split(", ").map(str::to_owned).collect())
}

/// Items of one package that share a proof file.
struct Group<'a> {
    package: &'a Package,
    proof: &'a [u8],
    items: Vec<(&'a Request, &'a SpecNow)>,
}

impl Checker for LeanKernel {
    fn name(&self) -> &'static str {
        PROGRAM
    }

    fn provides(&self) -> &'static [Evidence] {
        &[Evidence::KernelChecked]
    }

    fn toolchain(&self, workspace: &Workspace, scan: &Scan) -> Result<String> {
        toolchain(&self.program(workspace)?, scan)
    }

    fn check(&self, workspace: &Workspace, scan: &Scan, requests: &[Request]) -> Result<Run> {
        let mut run = Run::default();
        // One run for all items of a package that share a proof file.
        let mut groups: Vec<Group<'_>> = Vec::new();
        for request in requests {
            let now = scan.spec(&request.id).context("an unknown item")?;
            let Some(proof) = &request.proof else {
                let reason = "the ledger holds no proof for this version of the item";
                run.outcomes.push(Outcome {
                    id: request.id.clone(),
                    evidence: request.evidence,
                    result: RerunResult::NotChecked(reason.to_owned()),
                });
                continue;
            };
            let package = workspace.package(&now.package)?;
            let same = |g: &&mut Group<'_>| g.package.id == package.id && g.proof == proof;
            match groups.iter_mut().find(same) {
                Some(group) => group.items.push((request, now)),
                None => groups.push(Group {
                    package,
                    proof,
                    items: vec![(request, now)],
                }),
            }
        }
        for group in groups {
            let specs: Vec<&SpecNow> = group.items.iter().map(|(_, now)| *now).collect();
            let session = self.run(workspace, scan, group.package, &specs, Some(group.proof))?;
            for (request, now) in group.items {
                run.outcomes.push(Outcome {
                    id: request.id.clone(),
                    evidence: request.evidence,
                    result: outcome(&session, scan, now, request.hashes),
                });
            }
        }
        Ok(run)
    }
}

#[cfg(test)]
mod tests {
    use super::axioms;

    #[test]
    fn reads_axiom_lists() {
        let none = "'k.contract_a' does not depend on any axioms";
        assert_eq!(axioms(none, "k.contract_a"), Some(vec![]));
        let two = "'k.contract_a' depends on axioms: [propext, sorryAx]";
        assert_eq!(
            axioms(two, "k.contract_a"),
            Some(vec!["propext".into(), "sorryAx".into()])
        );
        assert_eq!(axioms(two, "k.contract"), None);
        assert_eq!(axioms("'k.contract_a' is fine", "k.contract_a"), None);
    }
}
