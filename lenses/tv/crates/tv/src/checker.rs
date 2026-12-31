//! What a checker is, and the ones that exist.
//!
//! To add one: implement [`Checker`] and put it in [`all`]. Every kind of
//! evidence needs exactly one checker; the gate fails for items whose evidence
//! has none.

use anyhow::{Result, bail};
use tv_policy::{Evidence, Hashes, RerunResult};

use crate::cargo_tests::CargoTests;
use crate::scan::Scan;
use crate::workspace::Workspace;

/// One item to check, exactly as the code states it now.
#[derive(Clone, Debug)]
pub struct Request {
    pub id: String,
    pub evidence: Evidence,
    /// The path of the function or module.
    pub item: String,
    pub statement: String,
    pub hashes: Hashes,
    /// For a kernel check: the proof that the ledger holds for these hashes.
    pub proof: Option<Vec<u8>>,
}

pub struct Outcome {
    pub id: String,
    pub evidence: Evidence,
    pub result: RerunResult,
}

#[derive(Default)]
pub struct Run {
    /// At most one per request. A request without an outcome counts as not
    /// checked.
    pub outcomes: Vec<Outcome>,
    /// Failures that belong to no single item. Any of these fails the gate.
    pub problems: Vec<String>,
}

pub trait Checker {
    fn name(&self) -> &'static str;

    /// The evidence this checker can give.
    fn provides(&self) -> &'static [Evidence];

    /// The toolchain document: every tool version and setting that could
    /// change a result. Its hash is the toolchain hash. An error means that the
    /// checker cannot run here.
    fn toolchain(&self, workspace: &Workspace) -> Result<String>;

    /// Runs the check from the current source. It never reads a stored result.
    fn check(&self, workspace: &Workspace, scan: &Scan, requests: &[Request]) -> Result<Run>;
}

/// STUB: the Lean kernel check of T4 items. The interface that will fill it is
/// in README.md, under "Checker commands".
pub struct LeanKernel;

/// STUB: the Kani bounded check of T3 items. The interface that will fill it is
/// in README.md, under "Checker commands".
pub struct KaniBounded;

impl Checker for LeanKernel {
    fn name(&self) -> &'static str {
        "lean-kernel"
    }

    fn provides(&self) -> &'static [Evidence] {
        &[Evidence::KernelChecked]
    }

    fn toolchain(&self, _: &Workspace) -> Result<String> {
        bail!("the Lean kernel checker is a stub")
    }

    fn check(&self, _: &Workspace, _: &Scan, _: &[Request]) -> Result<Run> {
        bail!("the Lean kernel checker is a stub")
    }
}

impl Checker for KaniBounded {
    fn name(&self) -> &'static str {
        "kani"
    }

    fn provides(&self) -> &'static [Evidence] {
        &[Evidence::BoundedChecked]
    }

    fn toolchain(&self, _: &Workspace) -> Result<String> {
        bail!("the Kani checker is a stub")
    }

    fn check(&self, _: &Workspace, _: &Scan, _: &[Request]) -> Result<Run> {
        bail!("the Kani checker is a stub")
    }
}

pub fn all() -> Vec<Box<dyn Checker>> {
    vec![
        Box::new(CargoTests),
        Box::new(KaniBounded),
        Box::new(LeanKernel),
    ]
}
