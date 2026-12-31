//! The `tv` command.
#![forbid(unsafe_code)]

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use tv::approval::{self, Signers};
use tv::scan::Scan;
use tv::status::View;
use tv::workspace::Workspace;
use tv::{checker, gate, record, runner};
use tv_ledger::{DocumentKind, Ledger};
use tv_policy::documents;

/// Testing and Verification lens: specifications in the code, evidence in a
/// ledger, and a gate that checks everything again.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(flatten)]
    places: Places,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Places {
    /// The ledger database [default: $XDG_STATE_HOME/she3list-dev/ledger.db]
    #[arg(long, global = true, env = "TV_LEDGER", value_name = "FILE")]
    ledger: Option<PathBuf>,
    /// Who may approve, in ssh-keygen's allowed-signers format
    /// [default: $XDG_CONFIG_HOME/she3list-dev/allowed_signers]
    #[arg(long, global = true, env = "TV_ALLOWED_SIGNERS", value_name = "FILE")]
    allowed_signers: Option<PathBuf>,
    /// The Cargo workspace
    #[arg(long, global = true, default_value = ".", value_name = "DIRECTORY")]
    workspace: PathBuf,
}

#[derive(Subcommand)]
enum Command {
    /// Find every contract and record the specifications
    Scan {
        /// The Cargo workspace; the same as --workspace
        directory: Option<PathBuf>,
    },
    /// Show each specification's tier, its evidence, and what is stale or missing
    Status,
    /// Run cargo test and record every test
    Test,
    /// Check everything again; fail unless every specification passes
    Gate,
    /// Explain one specification, its evidence and its history
    Explain { id: String },
    /// Sign the current statement of a specification
    Approve(Approve),
    #[command(name = runner::SUBCOMMAND, hide = true)]
    RunTestProgram {
        executable: PathBuf,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        arguments: Vec<String>,
    },
}

#[derive(Args)]
struct Approve {
    id: String,
    /// The SSH private key to sign with
    #[arg(long, value_name = "FILE")]
    key: PathBuf,
    /// Your name in the allowed-signers file
    #[arg(long = "as", value_name = "NAME")]
    approver: String,
    /// Sign that the specification was removed from the code on purpose
    #[arg(long)]
    retire: bool,
    /// Do not ask for confirmation
    #[arg(long)]
    yes: bool,
}

/// A path below an XDG base directory.
fn base(variable: &str, fallback: &str, file: &str) -> Result<PathBuf> {
    // The specification says to ignore relative paths.
    let set = std::env::var_os(variable).map(PathBuf::from);
    let directory = match set.filter(|p| p.is_absolute()) {
        Some(directory) => directory,
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(fallback),
    };
    Ok(directory.join("she3list-dev").join(file))
}

impl Places {
    fn ledger_path(&self) -> Result<PathBuf> {
        match &self.ledger {
            Some(path) => Ok(path.clone()),
            None => base("XDG_STATE_HOME", ".local/state", "ledger.db"),
        }
    }

    async fn ledger(&self) -> Result<Ledger> {
        Ledger::open(&self.ledger_path()?).await
    }

    /// For commands that only read: a missing ledger is a mistake, not a
    /// reason to make an empty one.
    async fn existing_ledger(&self) -> Result<Ledger> {
        let path = self.ledger_path()?;
        ensure!(path.is_file(), "there is no ledger at {}", path.display());
        Ledger::open(&path).await
    }

    fn signers(&self) -> Result<Signers> {
        let path = match &self.allowed_signers {
            Some(path) => path.clone(),
            None => base("XDG_CONFIG_HOME", ".config", "allowed_signers")?,
        };
        Ok(Signers { path })
    }

    fn workspace(&self) -> Result<Workspace> {
        Workspace::load(&self.workspace)
    }
}

const PASS: ExitCode = ExitCode::SUCCESS;
/// The check ran and the answer is no.
fn fail() -> ExitCode {
    ExitCode::from(1)
}

async fn scan(places: &Places, directory: Option<&Path>) -> Result<ExitCode> {
    let workspace = Workspace::load(directory.unwrap_or(&places.workspace))?;
    let scan = Scan::of(&workspace)?;
    if !scan.problems.is_empty() {
        for problem in &scan.problems {
            eprintln!("problem: {problem}");
        }
        eprintln!("Nothing was recorded.");
        return Ok(fail());
    }
    scan.record(&places.ledger().await?).await?;
    for now in &scan.specs {
        println!(
            "{}  {}  {}",
            now.spec.tier.code(),
            now.spec.id,
            now.spec.location
        );
    }
    println!("{} specifications recorded", scan.specs.len());
    Ok(PASS)
}

async fn test(places: &Places) -> Result<ExitCode> {
    let workspace = places.workspace()?;
    let summary = record::run(&workspace, &places.ledger().await?).await?;
    println!(
        "{} passed, {} failed, {} ignored; {} name a specification",
        summary.passed, summary.failed, summary.ignored, summary.linked
    );
    for problem in &summary.problems {
        println!("problem: {problem}");
    }
    let good = summary.failed == 0 && summary.problems.is_empty();
    Ok(if good { PASS } else { fail() })
}

async fn run_gate(places: &Places) -> Result<ExitCode> {
    let workspace = places.workspace()?;
    let ledger = places.existing_ledger().await?;
    let signers = places.signers()?;
    let report = gate::run(&workspace, &ledger, &signers, &checker::all()).await?;
    for problem in &report.problems {
        println!("FAIL  {problem}");
    }
    for item in &report.items {
        if item.blockers.is_empty() {
            println!("pass  {} ({})", item.id, item.tier);
            continue;
        }
        println!("FAIL  {} ({})", item.id, item.tier);
        for blocker in &item.blockers {
            println!("      - {blocker}");
        }
    }
    let good = report
        .items
        .iter()
        .filter(|i| i.blockers.is_empty())
        .count();
    println!("{good} of {} specifications pass", report.items.len());
    println!(
        "Approvals were verified against {}.",
        signers.path.display()
    );
    println!("Not checked here: the T0 baseline (lints, overflow checks, dependency audit).");
    if report.passes() {
        println!("The gate passes.");
        Ok(PASS)
    } else {
        println!("The gate fails.");
        Ok(fail())
    }
}

async fn approve(places: &Places, request: &Approve) -> Result<ExitCode> {
    let id = &request.id;
    let signers = places.signers()?;
    ensure!(
        signers.path.is_file(),
        "there is no allowed-signers file at {}",
        signers.path.display()
    );
    // The document comes from the code, never from the ledger, so a forged row
    // cannot change what is signed.
    let scan = Scan::of(&places.workspace()?)?;
    ensure!(
        scan.problems.is_empty(),
        "the scan has problems:\n{}",
        scan.problems.join("\n")
    );
    let (kind, document) = match (scan.spec(id), request.retire) {
        (Some(now), false) => (DocumentKind::Statement, now.statement_document.clone()),
        (None, true) => {
            tv_policy::fields::check_id(id).map_err(anyhow::Error::msg)?;
            (DocumentKind::Retirement, documents::retirement(id))
        }
        (Some(_), true) => bail!("{id} is still in the code, so it cannot be retired"),
        (None, false) => bail!("no contract has the identifier {id}"),
    };
    let hash = approval::document_hash(&document);
    println!("{document}\n\nhash: {hash}");
    if approval::is_unprotected(&request.key)? {
        eprintln!(
            "warning: this key has no passphrase, so any program you run, agents included, can \
             sign with it"
        );
    }
    if !request.yes {
        print!("Type the identifier to sign this: ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer)?;
        ensure!(answer.trim() == id, "not signed");
    }
    let signature = approval::sign(&request.key, hash)?;
    ensure!(
        signers.verify(hash, &request.approver, &signature)?,
        "{} may not approve with this key, according to {}",
        request.approver,
        signers.path.display()
    );
    let ledger = places.ledger().await?;
    ledger.put_document(kind, document.as_bytes()).await?;
    ledger
        .add_approval(hash, &request.approver, &signature)
        .await?;
    println!("{id} is approved by {}.", request.approver);
    Ok(PASS)
}

async fn run(cli: Cli) -> Result<ExitCode> {
    let places = &cli.places;
    match &cli.command {
        Command::Scan { directory } => scan(places, directory.as_deref()).await,
        Command::Test => test(places).await,
        Command::Gate => run_gate(places).await,
        Command::Approve(request) => approve(places, request).await,
        Command::Status | Command::Explain { .. } => {
            let workspace = places.workspace()?;
            let ledger = places.existing_ledger().await?;
            let signers = places.signers()?;
            let view = View::new(&workspace, &ledger, &signers, &checker::all()).await?;
            let text = match &cli.command {
                Command::Explain { id } => view.explain(id).await?,
                _ => view.status().await?,
            };
            print!("{text}");
            Ok(PASS)
        }
        Command::RunTestProgram {
            executable,
            arguments,
        } => {
            let code = runner::run(executable, arguments)?;
            Ok(ExitCode::from(u8::try_from(code).unwrap_or(101)))
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    let result = runtime
        .map_err(anyhow::Error::from)
        .and_then(|runtime| runtime.block_on(run(cli)));
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            // Neither yes nor no; still a failure for CI.
            ExitCode::from(2)
        }
    }
}
