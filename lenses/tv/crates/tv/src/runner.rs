//! The program Cargo starts in place of each test program.
//!
//! It runs the test program with a log file of its own. The lines a test
//! program prints cannot be trusted: output of the tests, and of processes they
//! start, lands between them.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const DIRECTORY: &str = "TV_RUNNER_DIRECTORY";
pub const SUBCOMMAND: &str = "__run-test-program";

/// A test program that Cargo built.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Program {
    pub executable: PathBuf,
    pub package: String,
    /// The label of the Cargo target.
    pub target: String,
    pub target_name: String,
    /// Whether it uses Rust's own test harness.
    pub harness: bool,
}

/// What the runner saw.
#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    /// The tests the program says it has.
    pub listed: Vec<String>,
    pub success: bool,
}

pub fn programs_file(directory: &Path) -> PathBuf {
    directory.join("programs.json")
}

pub fn report_file(directory: &Path, index: usize) -> PathBuf {
    directory.join(format!("{index}.json"))
}

pub fn log_file(directory: &Path, index: usize) -> PathBuf {
    directory.join(format!("{index}.log"))
}

/// The names in the output of `--list --format terse`.
fn listed(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(str::to_owned)
        .collect()
}

/// Runs one test program and returns its exit code.
pub fn run(executable: &Path, arguments: &[String]) -> Result<i32> {
    let directory = PathBuf::from(std::env::var_os(DIRECTORY).context("no runner directory")?);
    let programs: Vec<Program> =
        serde_json::from_slice(&std::fs::read(programs_file(&directory))?)?;
    let index = programs
        .iter()
        .position(|p| p.executable == executable)
        .with_context(|| format!("unexpected test program {}", executable.display()))?;

    let mut command = Command::new(executable);
    command.args(arguments);
    let mut names = Vec::new();
    if programs[index].harness {
        let list = Command::new(executable)
            .args(["--list", "--format", "terse"])
            .output()?;
        names = listed(&String::from_utf8_lossy(&list.stdout));
        command.arg("--logfile").arg(log_file(&directory, index));
    }
    let status = command.status()?;
    let report = Report {
        listed: names,
        success: status.success(),
    };
    std::fs::write(report_file(&directory, index), serde_json::to_vec(&report)?)?;
    // A signal has no exit code.
    Ok(status.code().unwrap_or(101))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list() {
        assert_eq!(listed("a::b: test\nc: benchmark\n\n1 test\n"), ["a::b"]);
    }
}
