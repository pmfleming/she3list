//! Runs `cargo test` and reports what every single test did.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use tv_ledger::TestResult;
use tv_policy::{Evidence, RerunResult, documents};

use crate::checker::{Checker, Outcome, Request, Run};
use crate::runner::{self, Program, Report};
use crate::scan::{Scan, TestKey};
use crate::workspace::{Package, Workspace, cargo};

pub struct CargoTests;

/// One run of a workspace's tests.
pub struct TestRun {
    pub results: Vec<(TestKey, TestResult)>,
    /// Everything Cargo and the tests printed.
    pub log: Vec<u8>,
    /// Failures of the run itself: a crash, a build error, a missing result.
    pub problems: Vec<String>,
}

#[derive(Deserialize)]
struct Message {
    reason: String,
    package_id: Option<String>,
    target: Option<MessageTarget>,
    executable: Option<PathBuf>,
    profile: Option<Profile>,
}

#[derive(Deserialize)]
struct Profile {
    test: bool,
}

#[derive(Deserialize)]
struct MessageTarget {
    name: String,
    src_path: PathBuf,
}

/// Runs a command, shows its output, and keeps a copy. Both streams share one
/// pipe, so the copy has them in the order they were written.
fn run_logged(mut command: Command, log: &mut Vec<u8>) -> Result<bool> {
    let (reader, writer) = std::io::pipe()?;
    command
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let mut child = command.spawn().context("cannot run cargo")?;
    // The command holds the write ends; reading ends only when they are gone.
    drop(command);
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        std::io::stderr().write_all(&line)?;
        log.append(&mut line);
    }
    Ok(child.wait()?.success())
}

/// Names of the targets that switch Rust's test harness off.
fn without_harness(package: &Package) -> Result<HashSet<String>> {
    let path = package.directory.join("Cargo.toml");
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let manifest: toml::Table = toml::from_str(&text)?;
    let mut names = HashSet::new();
    for section in ["lib", "bin", "test", "example"] {
        let tables = match manifest.get(section) {
            Some(toml::Value::Array(tables)) => tables.as_slice(),
            Some(table) => std::slice::from_ref(table),
            None => &[],
        };
        for table in tables {
            if table.get("harness").and_then(toml::Value::as_bool) == Some(false) {
                let name = table.get("name").and_then(toml::Value::as_str);
                names.insert(name.unwrap_or(&package.name).to_owned());
            }
        }
    }
    Ok(names)
}

/// `cargo test` for one package, in this checkout's own build directory.
///
/// One package at a time, because Cargo merges the features of all packages in one
/// call, and the tests would then run against code that nobody installs. And in the
/// package's folder, because Cargo reads `.cargo/config.toml` from there upwards.
fn cargo_test(workspace: &Workspace, package: &Package, selection: &str) -> Command {
    let mut command = cargo();
    command
        .args(["test", "--locked", "--package", &package.id, selection])
        .arg("--target-dir")
        .arg(workspace.build_directory())
        .current_dir(&package.directory);
    if let Some(profile) = &package.test_profile {
        command.args(["--profile", profile]);
    }
    command
}

/// Builds the test programs of a package and lists them.
fn build(
    workspace: &Workspace,
    package: &Package,
    log: &mut Vec<u8>,
) -> Result<Option<Vec<Program>>> {
    let output = cargo_test(workspace, package, "--tests")
        .args(["--no-run", "--message-format=json-render-diagnostics"])
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .context("cannot run cargo")?;
    std::io::stderr().write_all(&output.stderr)?;
    log.extend_from_slice(&output.stderr);
    if !output.status.success() {
        return Ok(None);
    }
    let mut programs = Vec::new();
    for line in output
        .stdout
        .split(|b| *b == b'\n')
        .filter(|l| l.starts_with(b"{"))
    {
        let message: Message = serde_json::from_slice(line)?;
        let (Some(id), Some(target), Some(executable)) =
            (message.package_id, message.target, message.executable)
        else {
            continue;
        };
        // Cargo also builds the plain programs that integration tests start.
        let is_test = message.profile.is_some_and(|p| p.test);
        if message.reason != "compiler-artifact" || !is_test {
            continue;
        }
        let known = package
            .targets
            .iter()
            .find(|t| t.source == target.src_path && t.name == target.name)
            .filter(|_| package.id == id)
            .with_context(|| format!("cargo built an unknown target {}", target.name))?;
        programs.push(Program {
            executable,
            package: package.name.clone(),
            target: known.label(),
            harness: !without_harness(package)?.contains(&target.name),
            target_name: target.name,
        });
    }
    Ok(Some(programs))
}

fn host() -> Result<String> {
    let output = Command::new("rustc").arg("-vV").output()?;
    let text = String::from_utf8(output.stdout)?;
    text.lines()
        .find_map(|l| l.strip_prefix("host: "))
        .map(str::to_owned)
        .context("rustc does not name its host")
}

/// One line of the log that Rust's test harness writes, such as
/// `ok codec::tests::empty` or `ignored: slow codec::tests::big`.
fn logged(line: &str) -> Option<(&str, TestResult)> {
    let (result, name) = line.rsplit_once(' ')?;
    let result = match result.split([' ', ':']).next()? {
        "ok" => TestResult::Passed,
        "failed" => TestResult::Failed,
        "ignored" => TestResult::Ignored,
        _ => return None,
    };
    Some((name, result))
}

/// Reads what the runner left behind for one program.
fn collect(directory: &Path, index: usize, program: &Program, run: &mut TestRun) -> Result<()> {
    let place = format!("{} {}", program.package, program.target);
    let Ok(report) = std::fs::read(runner::report_file(directory, index)) else {
        run.problems
            .push(format!("{place}: the test program did not finish"));
        return Ok(());
    };
    let report: Report = serde_json::from_slice(&report)?;
    let key = |name: &str| {
        (
            program.package.clone(),
            program.target.clone(),
            name.to_owned(),
        )
    };
    if !program.harness {
        let result = if report.success {
            TestResult::Passed
        } else {
            TestResult::Failed
        };
        run.results.push((key(&program.target_name), result));
        return Ok(());
    }
    let log = std::fs::read_to_string(runner::log_file(directory, index)).unwrap_or_default();
    let results: HashMap<&str, TestResult> = log.lines().filter_map(logged).collect();
    let mut failed = false;
    for name in &report.listed {
        match results.get(name.as_str()) {
            Some(result) => {
                failed |= *result == TestResult::Failed;
                run.results.push((key(name), *result));
            }
            None => run
                .problems
                .push(format!("{place}: {name} did not report a result")),
        }
    }
    if !report.success && !failed {
        run.problems.push(format!(
            "{place}: the test program failed outside its tests"
        ));
    }
    Ok(())
}

/// Reads the results of documentation tests from Cargo's output. rustdoc keeps
/// the output of the examples to itself, so these lines are intact; the counts
/// in the summaries are compared to make sure.
fn doc_results(package: &Package, output: &str, run: &mut TestRun) {
    let (mut found, mut promised) = (0, 0);
    for line in output.lines() {
        if let Some(summary) = line.strip_prefix("test result: ") {
            let counts = summary.split([';', '.']).filter_map(|part| {
                let (count, word) = part.trim().split_once(' ')?;
                matches!(word, "passed" | "failed" | "ignored")
                    .then(|| count.parse::<usize>().ok())?
            });
            promised += counts.sum::<usize>();
        } else if let Some(test) = line.strip_prefix("test ")
            && let Some((name, result)) = test.rsplit_once(" ... ")
        {
            let result = match result.split(',').next() {
                Some("ok") => TestResult::Passed,
                Some("FAILED") => TestResult::Failed,
                Some("ignored") => TestResult::Ignored,
                _ => continue,
            };
            // Drops notes such as ` - compile fail` after the line number.
            let end = name.find(')').map_or(name.len(), |i| i + 1);
            let key = (
                package.name.clone(),
                "doc".to_owned(),
                name[..end].to_owned(),
            );
            run.results.push((key, result));
            found += 1;
        }
    }
    if found != promised {
        run.problems.push(format!(
            "{}: the documentation tests report {promised} results, but {found} were read",
            package.name
        ));
    }
}

/// Runs all tests of the workspace. `tv` is the program Cargo starts as its
/// runner.
pub fn run(workspace: &Workspace, tv: &Path) -> Result<TestRun> {
    let mut run = TestRun {
        results: Vec::new(),
        log: Vec::new(),
        problems: Vec::new(),
    };
    // A JSON list of strings is also a TOML one.
    let runner = serde_json::to_string(&[
        tv.to_str().context("the path of tv is not UTF-8")?,
        runner::SUBCOMMAND,
    ])?;
    let runner = format!("target.{}.runner={runner}", host()?);
    for package in workspace.members() {
        run_package(workspace, package, &runner, &mut run)?;
    }
    Ok(run)
}

fn run_package(
    workspace: &Workspace,
    package: &Package,
    runner: &str,
    run: &mut TestRun,
) -> Result<()> {
    let name = &package.name;
    let (results, problems) = (run.results.len(), run.problems.len());
    let Some(programs) = build(workspace, package, &mut run.log)? else {
        run.problems
            .push(format!("{name}: the tests do not compile"));
        return Ok(());
    };

    let directory = tempfile::tempdir()?;
    std::fs::write(
        runner::programs_file(directory.path()),
        serde_json::to_vec(&programs)?,
    )?;
    let mut command = cargo_test(workspace, package, "--tests");
    command
        .args(["--no-fail-fast", "--config", runner])
        .env(runner::DIRECTORY, directory.path());
    let mut success = run_logged(command, &mut run.log)?;
    for (index, program) in programs.iter().enumerate() {
        collect(directory.path(), index, program, run)?;
    }

    if package.targets.iter().any(|t| t.doctest) {
        let mut command = cargo_test(workspace, package, "--doc");
        command.arg("--no-fail-fast");
        let start = run.log.len();
        success &= run_logged(command, &mut run.log)?;
        let output = String::from_utf8_lossy(&run.log[start..]).into_owned();
        doc_results(package, &output, run);
    }

    let failed = run.results[results..]
        .iter()
        .any(|(_, r)| *r == TestResult::Failed);
    if !success && !failed && run.problems.len() == problems {
        run.problems
            .push(format!("{name}: cargo test failed without naming a test"));
    }
    Ok(())
}

/// The path of this program, for use as Cargo's runner.
pub fn this_program() -> Result<PathBuf> {
    std::env::current_exe().context("cannot find the path of tv")
}

fn version(program: &mut Command, argument: &str) -> Result<String> {
    let output = program.arg(argument).output()?;
    ensure!(output.status.success(), "{program:?} failed");
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

impl Checker for CargoTests {
    fn name(&self) -> &'static str {
        "cargo-test"
    }

    fn provides(&self) -> &'static [Evidence] {
        &[Evidence::Tested, Evidence::ModelTested]
    }

    fn toolchain(&self, workspace: &Workspace, _: &Scan) -> Result<String> {
        let mut entries = vec![
            (
                "rustc".to_owned(),
                version(&mut Command::new("rustc"), "-vV")?,
            ),
            ("cargo".to_owned(), version(&mut cargo(), "--version")?),
            ("tv".to_owned(), env!("CARGO_PKG_VERSION").to_owned()),
        ];
        let mut settings = BTreeSet::new();
        for name in ["rust-toolchain.toml", "rust-toolchain"] {
            settings.insert(workspace.root.join(name));
        }
        let packages = workspace.members().map(|p| &p.directory);
        for directory in packages.chain([&workspace.root]) {
            for name in [".cargo/config.toml", ".cargo/config"] {
                settings.insert(directory.join(name));
            }
        }
        for path in settings.iter().filter(|p| p.is_file()) {
            entries.push((workspace.relative(path), std::fs::read_to_string(path)?));
        }
        // Profiles decide, for example, whether arithmetic checks overflow.
        let manifest = std::fs::read_to_string(workspace.root.join("Cargo.toml"))?;
        let manifest: toml::Table = toml::from_str(&manifest)?;
        if let Some(profile) = manifest.get("profile") {
            entries.push(("profile".to_owned(), profile.to_string()));
        }
        for package in workspace.members() {
            if let Some(profile) = &package.test_profile {
                entries.push((format!("test-profile {}", package.name), profile.clone()));
            }
        }
        for name in ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"] {
            if let Ok(value) = std::env::var(name) {
                entries.push((name.to_owned(), value));
            }
        }
        Ok(documents::toolchain(self.name(), &entries))
    }

    fn check(&self, workspace: &Workspace, scan: &Scan, requests: &[Request]) -> Result<Run> {
        let tests = run(workspace, &this_program()?)?;
        let results: HashMap<&TestKey, TestResult> =
            tests.results.iter().map(|(key, r)| (key, *r)).collect();
        let mut problems = tests.problems;
        for ((package, target, name), result) in &tests.results {
            if *result == TestResult::Failed {
                problems.push(format!("{package} {target}: test {name} fails"));
            }
        }
        let outcomes = requests
            .iter()
            .map(|request| Outcome {
                id: request.id.clone(),
                evidence: request.evidence,
                result: linked_result(scan, &results, request),
            })
            .collect();
        Ok(Run { outcomes, problems })
    }
}

/// An item passes when at least one test names it and every such test passes.
fn linked_result(
    scan: &Scan,
    results: &HashMap<&TestKey, TestResult>,
    request: &Request,
) -> RerunResult {
    let model = request.evidence == Evidence::ModelTested;
    let mut linked: Vec<_> = scan
        .tests
        .iter()
        .filter(|(_, t)| t.specs.contains(&request.id))
        .filter(|(_, t)| !model || t.kind.compares_with_a_model())
        .map(|(key, _)| key)
        .collect();
    linked.sort();
    if linked.is_empty() {
        return RerunResult::NotChecked(if model {
            "no conformance or differential test names this specification".to_owned()
        } else {
            "no test names this specification".to_owned()
        });
    }
    for key in linked {
        match results.get(key) {
            Some(TestResult::Passed) => {}
            Some(TestResult::Failed) => {
                return RerunResult::Failed(format!("test {} fails", key.2));
            }
            Some(TestResult::Ignored) => {
                return RerunResult::NotChecked(format!("test {} is ignored", key.2));
            }
            None => return RerunResult::NotChecked(format!("test {} did not run", key.2)),
        }
    }
    RerunResult::Passed {
        hashes: request.hashes,
        axioms: Vec::new(),
        models: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_harness_log() {
        assert_eq!(logged("ok a::b"), Some(("a::b", TestResult::Passed)));
        assert_eq!(logged("failed a"), Some(("a", TestResult::Failed)));
        assert_eq!(logged("ignored a"), Some(("a", TestResult::Ignored)));
        assert_eq!(
            logged("ignored: needs a screen a::b"),
            Some(("a::b", TestResult::Ignored))
        );
        assert_eq!(logged("nonsense a"), None);
    }
}
