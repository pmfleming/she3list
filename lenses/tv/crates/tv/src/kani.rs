//! The bounded check of T3 items, by `kani-check`.

use std::rc::Rc;

use anyhow::{Context, Result};
use tv_policy::{Evidence, Hashes, RerunResult, Verdict};

use crate::checker::{Checker, Outcome, Request, Run};
use crate::scan::{HarnessNow, Scan, SpecNow};
use crate::tools::{self, HarnessReport, Program, Session, Tools};
use crate::workspace::{Package, Workspace};

pub const PROGRAM: &str = "kani-check";

pub struct KaniBounded {
    pub tools: Rc<Tools>,
}

impl KaniBounded {
    pub fn program(&self, workspace: &Workspace) -> Result<Program> {
        self.tools.program(workspace, PROGRAM)
    }

    /// Runs every harness of one package.
    pub fn run(
        &self,
        workspace: &Workspace,
        scan: &Scan,
        package: &Package,
        specs: &[&SpecNow],
    ) -> Result<Session> {
        let program = self.program(workspace)?;
        tools::run(&program, workspace, scan, package, specs, None)
    }
}

pub fn toolchain(program: &Program) -> Result<String> {
    program.document("kani", Vec::new())
}

/// The harnesses that check a specification.
pub fn harnesses<'s>(scan: &'s Scan, now: &SpecNow) -> Vec<&'s HarnessNow> {
    scan.harnesses
        .iter()
        .filter(|h| h.package == now.package && h.specs.contains(&now.spec.id))
        .collect()
}

/// What a finished run says about one harness.
pub fn harness_result(session: &Session, name: &str, hashes: Hashes) -> RerunResult {
    let reason = session.reason.clone();
    let found: Option<&HarnessReport> = session
        .report
        .as_ref()
        .and_then(|r| r.harnesses.iter().find(|h| h.name == name));
    match (session.verdict, found) {
        (Verdict::Broken, _) => RerunResult::ToolBroken(reason),
        (Verdict::Unsupported, _) => {
            RerunResult::NotChecked(format!("Kani cannot check this code: {reason}"))
        }
        (Verdict::Good | Verdict::Refused, Some(harness)) => match harness.problem() {
            None => RerunResult::Passed {
                hashes,
                axioms: Vec::new(),
                models: Vec::new(),
            },
            Some(problem) => RerunResult::Failed(problem),
        },
        (Verdict::Refused, None) => RerunResult::Failed(reason),
        (Verdict::Good, None) => RerunResult::NotChecked(format!("Kani did not run {name}")),
    }
}

/// An item passes when at least one harness names it and every such harness
/// passes.
pub fn outcome(session: &Session, scan: &Scan, now: &SpecNow, hashes: Hashes) -> RerunResult {
    let harnesses = harnesses(scan, now);
    if harnesses.is_empty() {
        return RerunResult::NotChecked("no harness names this specification".to_owned());
    }
    harnesses
        .iter()
        .map(|h| harness_result(session, &h.name, hashes))
        .find(|r| !matches!(r, RerunResult::Passed { .. }))
        .unwrap_or(RerunResult::Passed {
            hashes,
            axioms: Vec::new(),
            models: Vec::new(),
        })
}

/// Harnesses that fail without belonging to an item. Like a failing test, one
/// fails the gate.
pub fn other_problems(session: &Session, scan: &Scan, package: &Package) -> Vec<String> {
    let linked = |name: &str| {
        scan.harnesses
            .iter()
            .any(|h| h.package == package.name && h.name == name && !h.specs.is_empty())
    };
    session
        .report
        .iter()
        .flat_map(|r| &r.harnesses)
        .filter(|h| !linked(&h.name))
        .filter_map(HarnessReport::problem)
        .map(|problem| format!("{}: {problem}", package.name))
        .collect()
}

impl Checker for KaniBounded {
    fn name(&self) -> &'static str {
        PROGRAM
    }

    fn provides(&self) -> &'static [Evidence] {
        &[Evidence::BoundedChecked]
    }

    fn toolchain(&self, workspace: &Workspace, _: &Scan) -> Result<String> {
        toolchain(&self.program(workspace)?)
    }

    fn check(&self, workspace: &Workspace, scan: &Scan, requests: &[Request]) -> Result<Run> {
        let mut run = Run::default();
        for package in workspace.members() {
            let mut items = Vec::new();
            for request in requests {
                let now = scan.spec(&request.id).context("an unknown item")?;
                if now.package == package.name {
                    items.push((request, now));
                }
            }
            if items.is_empty() {
                continue;
            }
            let specs: Vec<&SpecNow> = items.iter().map(|(_, now)| *now).collect();
            let session = self.run(workspace, scan, package, &specs)?;
            for (request, now) in items {
                run.outcomes.push(Outcome {
                    id: request.id.clone(),
                    evidence: request.evidence,
                    result: outcome(&session, scan, now, request.hashes),
                });
            }
            run.problems.extend(other_problems(&session, scan, package));
        }
        Ok(run)
    }
}
