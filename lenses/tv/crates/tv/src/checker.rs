//! What a checker is, and the ones that exist.
//!
//! To add one: implement [`Checker`] and put it in [`all`]. Every kind of
//! evidence needs exactly one checker; the gate fails for items whose evidence
//! has none.

use std::rc::Rc;

use anyhow::Result;
use tv_policy::{Evidence, Hashes, RerunResult};

use crate::cargo_tests::CargoTests;
use crate::kani::KaniBounded;
use crate::lean::LeanKernel;
use crate::scan::Scan;
use crate::tools::Tools;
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
    fn toolchain(&self, workspace: &Workspace, scan: &Scan) -> Result<String>;

    /// Runs the check from the current source. It never reads a stored result.
    ///
    /// The gate calls this also without requests, because a run can find
    /// problems that belong to no item, such as a failing test.
    fn check(&self, workspace: &Workspace, scan: &Scan, requests: &[Request]) -> Result<Run>;
}

/// Every checker. The proof tools are built from the pinned flake when an item
/// first needs them.
pub fn all(tools: &Rc<Tools>) -> Vec<Box<dyn Checker>> {
    vec![
        Box::new(CargoTests),
        Box::new(KaniBounded {
            tools: Rc::clone(tools),
        }),
        Box::new(LeanKernel {
            tools: Rc::clone(tools),
        }),
    ]
}
