//! The proof toolchain as `tv` uses it: finds the pinned programs, runs one on a
//! request, and makes sure that its report is about that request.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
use tempfile::TempDir;
use tv_ledger::hashing;
use tv_policy::{Verdict, documents, verdict};

use crate::request::{self, Manifest};
use crate::scan::{Scan, SpecNow};
use crate::workspace::{Package, Workspace};

/// The flake's folder, below any folder above the workspace.
const FLAKE: &str = "lenses/tv/toolchain";

/// The programs of the pinned flake. Each is built or found once.
#[derive(Default)]
pub struct Tools {
    flake: Option<PathBuf>,
    programs: RefCell<HashMap<&'static str, Program>>,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub path: PathBuf,
    /// What `--toolchain` prints: the lock file, every version, every tool.
    pub toolchain: Value,
}

impl Tools {
    /// `flake` is the folder of the toolchain's flake. Without one, it is looked
    /// for above the workspace.
    pub fn new(flake: Option<PathBuf>) -> Self {
        Self {
            flake,
            programs: RefCell::default(),
        }
    }

    /// Tools that are programs already. Only tests use this: `tv` always takes
    /// its tools from the flake.
    #[doc(hidden)]
    pub fn fixed(programs: HashMap<&'static str, PathBuf>) -> Result<Self> {
        let mut tools = HashMap::new();
        for (name, path) in programs {
            tools.insert(name, Program::new(path)?);
        }
        Ok(Self {
            flake: None,
            programs: RefCell::new(tools),
        })
    }

    pub fn program(&self, workspace: &Workspace, name: &'static str) -> Result<Program> {
        if let Some(program) = self.programs.borrow().get(name) {
            return Ok(program.clone());
        }
        let flake = match &self.flake {
            Some(flake) => flake.clone(),
            None => workspace
                .root
                .ancestors()
                .map(|d| d.join(FLAKE))
                .find(|d| d.join("flake.nix").is_file())
                .with_context(|| {
                    format!("there is no {FLAKE} above the workspace; name it with --toolchain")
                })?,
        };
        let flake = flake
            .canonicalize()
            .with_context(|| format!("there is no toolchain at {}", flake.display()))?;
        // The files on disk count, committed or not, and the lock file must
        // match them.
        let output = Command::new("nix")
            .args(["--extra-experimental-features", "nix-command flakes"])
            .args(["build", "--no-link", "--print-out-paths"])
            .arg("--no-update-lock-file")
            .arg(format!("path:{}#{name}", flake.display()))
            .stdin(Stdio::null())
            .output()
            .context("cannot run nix")?;
        ensure!(
            output.status.success(),
            "nix cannot build {name}:\n{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let path = String::from_utf8(output.stdout)?;
        let program = Program::new(Path::new(path.trim()).join("bin").join(name))?;
        self.programs.borrow_mut().insert(name, program.clone());
        Ok(program)
    }
}

impl Program {
    fn new(path: PathBuf) -> Result<Self> {
        let output = Command::new(&path)
            .arg("--toolchain")
            .stdin(Stdio::null())
            .output()
            .with_context(|| format!("cannot run {}", path.display()))?;
        ensure!(
            output.status.success(),
            "{} does not say what it is made of",
            path.display()
        );
        let toolchain = serde_json::from_slice(&output.stdout)?;
        Ok(Self { path, toolchain })
    }

    /// The toolchain document. `more` are settings of the workspace that can
    /// change a result.
    pub fn document(&self, checker: &str, more: Vec<(String, String)>) -> Result<String> {
        let mut entries = vec![("tv".to_owned(), env!("CARGO_PKG_VERSION").to_owned())];
        entries.extend(more);
        flatten("", &self.toolchain, &mut entries)?;
        ensure!(
            entries.iter().any(|(key, _)| key == "flake_lock_sha256"),
            "{} does not name the lock file it was built from",
            self.path.display()
        );
        Ok(documents::toolchain(checker, &entries))
    }

    /// Short, for people.
    pub fn version(&self) -> String {
        let versions = self.toolchain.get("versions").and_then(Value::as_object);
        let short = |v: &Value| v.as_str().map(|v| v.chars().take(12).collect::<String>());
        versions
            .into_iter()
            .flatten()
            .filter_map(|(name, version)| Some(format!("{name} {}", short(version)?)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// `{"versions": {"lean": "4"}}` gives `versions.lean: 4`.
fn flatten(prefix: &str, value: &Value, entries: &mut Vec<(String, String)>) -> Result<()> {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                let dot = if prefix.is_empty() { "" } else { "." };
                flatten(&format!("{prefix}{dot}{key}"), value, entries)?;
            }
        }
        Value::String(text) => entries.push((prefix.to_owned(), text.clone())),
        _ => bail!("the toolchain description holds something other than text at {prefix}"),
    }
    Ok(())
}

/// The part of `result.json` that `tv` reads.
#[derive(Debug, Deserialize)]
pub struct Report {
    schema: u32,
    pub stage: String,
    pub exit_code: i32,
    pub message: String,
    mutant: Option<String>,
    sha256: BTreeMap<String, String>,
    toolchain: Value,
    /// The theorems that passed every gate. A run that is refused because other
    /// contracts have no theorem names here those that are proved all the same.
    #[serde(default)]
    pub proved: Vec<String>,
    #[serde(default)]
    pub axioms_report: Vec<String>,
    #[serde(default)]
    pub rests_on: Vec<RestsOn>,
    #[serde(default)]
    pub harnesses: Vec<HarnessReport>,
}

impl Report {
    /// Whether the report calls anything proved or verified.
    fn says_yes(&self) -> bool {
        self.exit_code == 0 || !self.proved.is_empty()
    }
}

#[derive(Debug, Deserialize)]
pub struct RestsOn {
    pub theorem: String,
    pub modules: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct HarnessReport {
    pub name: String,
    outcome: HarnessOutcome,
    pub properties: u64,
    pub failed: Vec<String>,
    pub covers: Covers,
}

#[derive(Debug, Deserialize)]
struct HarnessOutcome {
    verdict: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Covers {
    pub total: u64,
    pub satisfied: u64,
}

impl HarnessReport {
    /// Why the harness does not count, if it does not.
    pub fn problem(&self) -> Option<String> {
        if self.outcome.verdict.as_deref() != Some("SUCCESS") || !self.failed.is_empty() {
            return Some(format!(
                "harness {} fails: {}",
                self.name,
                self.failed.join("; ")
            ));
        }
        if self.covers.total == 0 || self.covers.satisfied != self.covers.total {
            return Some(format!(
                "harness {} may be vacuous: {} of {} covers are reached",
                self.name, self.covers.satisfied, self.covers.total
            ));
        }
        None
    }
}

/// One finished run of a checker on one crate.
pub struct Session {
    pub verdict: Verdict,
    /// Why there is no good verdict, for people.
    pub reason: String,
    pub report: Option<Report>,
    pub manifest: Manifest,
    /// Everything the checker wrote.
    pub out: PathBuf,
    _directory: Option<TempDir>,
}

/// Runs a checker on some specifications of one package, from the current
/// source. An error means that nothing was checked.
pub fn run(
    program: &Program,
    workspace: &Workspace,
    scan: &Scan,
    package: &Package,
    specs: &[&SpecNow],
    proof: Option<&[u8]>,
) -> Result<Session> {
    let directory = tempfile::Builder::new().prefix("tv-check-").tempdir()?;
    let asked = directory.path().join("request");
    std::fs::create_dir(&asked)?;
    let manifest = request::write(workspace, scan, package, specs, &asked)?;
    same_code(&asked, &manifest, specs)?;

    let out = directory.path().join("out");
    let mut command = Command::new(&program.path);
    command
        .arg("--request")
        .arg(&asked)
        .arg("--out")
        .arg(&out)
        .stdin(Stdio::null());
    if let Some(proof) = proof {
        let file = directory.path().join("Proof.lean");
        std::fs::write(&file, proof)?;
        command.arg("--proof").arg(file);
    }
    if std::env::var_os("CHECK_CARGO_HOME").is_none()
        && let Some(home) = cargo_home()
    {
        command.env("CHECK_CARGO_HOME", home);
    }
    let output = command
        .output()
        .with_context(|| format!("cannot run {}", program.path.display()))?;
    let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();

    let report: Option<Report> = match std::fs::read(out.join("result.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(_) => None,
    };
    let mut answer = verdict(output.status.code(), report.as_ref().map(|r| r.exit_code));
    let mut reason = match &report {
        Some(report) => format!("{}: {}", report.stage, report.message),
        None => said,
    };
    if let (Some(report), true) = (&report, answer != Verdict::Broken)
        && let Err(error) = is_about(report, program, &asked, &manifest, proof)
            .and_then(|()| left_behind(report, &out))
    {
        answer = Verdict::Broken;
        reason = format!("{error:#}");
    }
    if matches!(answer, Verdict::Refused | Verdict::Unsupported)
        && let Some(line) = first_error(&out.join("log"))
    {
        reason = format!("{reason} ({line})");
    }
    let mut directory = Some(directory);
    if answer == Verdict::Broken
        && let Some(kept) = directory.take()
    {
        let kept = kept.keep();
        reason = format!("{reason}; see {}", kept.display());
    }
    Ok(Session {
        verdict: answer,
        reason,
        report,
        manifest,
        out,
        _directory: directory,
    })
}

fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cargo")))
}

/// Reads the copy with the same scanner as the repository, so that the code the
/// checker gets is the code that the hashes name.
fn same_code(asked: &Path, manifest: &Manifest, specs: &[&SpecNow]) -> Result<()> {
    let copy = Workspace::load(&asked.join("source").join(&manifest.crate_dir))?;
    let copy = Scan::of(&copy)?;
    for now in specs {
        let same = copy.spec(&now.spec.id).is_some_and(|other| {
            other.spec.statement == now.spec.statement && other.spec.code == now.spec.code
        });
        ensure!(same, "the copy of {} differs from the source", now.spec.id);
    }
    Ok(())
}

/// Whether the report is about this request, this proof and these tools.
fn is_about(
    report: &Report,
    program: &Program,
    asked: &Path,
    manifest: &Manifest,
    proof: Option<&[u8]>,
) -> Result<()> {
    let hash = |bytes: &[u8]| hashing::digest(bytes).to_string();
    let request = std::fs::read(asked.join(request::REQUEST))?;
    let mut expected = vec![
        ("request", hash(&request)),
        ("source", manifest.source_sha256.clone()),
    ];
    if !manifest.spec_sha256.is_empty() {
        expected.push(("spec", manifest.spec_sha256.clone()));
    }
    if let (Some(proof), true) = (proof, report.says_yes()) {
        expected.push(("proof", hash(proof)));
    }
    for (name, wanted) in expected {
        ensure!(
            report.sha256.get(name) == Some(&wanted),
            "the report names another {name} than the one that was given"
        );
    }
    ensure!(
        report.schema == 2 && report.mutant.is_none() && report.toolchain == program.toolchain,
        "the report comes from another tool or another run"
    );
    Ok(())
}

/// Whether the documents that a finished check left are the ones it reports about.
/// They go into the ledger next to its verdict.
fn left_behind(report: &Report, out: &Path) -> Result<()> {
    if !report.says_yes() {
        return Ok(());
    }
    for (name, file) in [
        ("request", "request.json"),
        ("model", "Model.lean"),
        ("spec", "Spec.lean"),
        ("proof", "Proof.lean"),
    ] {
        let Some(reported) = report.sha256.get(name) else {
            continue;
        };
        let content =
            std::fs::read(out.join(file)).with_context(|| format!("the check left no {file}"))?;
        ensure!(
            hashing::digest(&content).to_string() == *reported,
            "{file} is not the file that the report is about"
        );
    }
    Ok(())
}

/// The first line that says "error" in the logs, without the paths around it.
fn first_error(logs: &Path) -> Option<String> {
    for name in [
        "comparator-output",
        "spec",
        "guard",
        "aeneas",
        "charon",
        "kani",
    ] {
        let Ok(text) = std::fs::read_to_string(logs.join(format!("{name}.log"))) else {
            continue;
        };
        if let Some(line) = text.lines().find(|l| l.contains("error")) {
            let line = line.trim();
            return Some(line.chars().take(200).collect());
        }
    }
    None
}
