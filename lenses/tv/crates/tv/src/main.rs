//! The `tv` command.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use tv::approval::{self, Signers};
use tv::evidence::Approvals;
use tv::kani::KaniBounded;
use tv::lean::LeanKernel;
use tv::prove::{Named, PROOFS_VARIABLE, Prover};
use tv::scan::{Scan, SpecNow};
use tv::status::{self, View};
use tv::tools::Tools;
use tv::workspace::Workspace;
use tv::{cards, checker, gate, record, request, runner};
use tv_ledger::{Ledger, ReviewState, SubjectKind};
use tv_policy::documents::{self, ApprovalFile};
use tv_policy::{Category, Standing, Tier};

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
    /// The folder with the flake of the proof tools
    /// [default: lenses/tv/toolchain below a folder above the workspace]
    #[arg(long, global = true, env = "TV_TOOLCHAIN", value_name = "DIRECTORY")]
    toolchain: Option<PathBuf>,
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
    /// Check proofs (T4) and bounded checks (T3), and record them with their documents
    Prove {
        /// Only these specifications
        ids: Vec<String>,
        /// The folder with the proofs [env: TV_PROOFS]
        /// [default: proofs in the workspace, or above it in the same repository]
        #[arg(long, value_name = "DIRECTORY")]
        proofs: Option<PathBuf>,
    },
    /// Check everything again; fail unless every specification passes
    Gate,
    /// Explain one specification, its evidence and its history
    Explain { id: String },
    /// Sign the current statement of a specification, or a hand-written model
    Approve(Approve),
    /// Keep signed approvals and retirements as text files
    #[command(subcommand)]
    Approvals(Transfer),
    /// List every proof, harness and test with its category and review
    Cards {
        /// Leave out what somebody reviewed
        #[arg(long)]
        unreviewed: bool,
    },
    /// Show the review card of one proof, harness or test, or fill it in
    Card(Card),
    /// Record that you read a card and what it is about
    Review {
        subject: String,
        /// Your name
        #[arg(long = "as", value_name = "NAME")]
        reviewer: String,
        /// Something is wrong with it
        #[arg(long)]
        flag: bool,
    },
    /// Print a document from the ledger by its hash
    Document { hash: String },
    /// Write what a checker needs into an empty folder, and check nothing
    Request {
        #[arg(value_parser = ["lean", "kani"])]
        check: String,
        directory: PathBuf,
        /// The package, if several have contracts for this checker
        #[arg(long)]
        package: Option<String>,
    },
    #[command(name = runner::SUBCOMMAND, hide = true)]
    RunTestProgram {
        executable: PathBuf,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        arguments: Vec<String>,
    },
}

#[derive(Subcommand)]
enum Transfer {
    /// Write each valid approval and retirement as one file
    Export { directory: PathBuf },
    /// Read them back; every signature must be valid, or nothing is read
    Import { directory: PathBuf },
}

#[derive(Args)]
struct Card {
    /// The name in `tv cards`, or the last part of it
    subject: String,
    /// What it covers, in plain language
    #[arg(long, value_name = "TEXT", requires = "by")]
    explain: Option<String>,
    /// Who wrote the explanation
    #[arg(long, value_name = "NAME", requires = "explain")]
    by: Option<String>,
    #[arg(long, value_parser = parse_category)]
    category: Option<Category>,
}

fn parse_category(text: &str) -> Result<Category, String> {
    text.parse().map_err(|()| {
        let all: Vec<&str> = Category::ALL.iter().map(|c| c.as_str()).collect();
        format!("the categories are {}", all.join(", "))
    })
}

#[derive(Args)]
struct Approve {
    /// The identifier, or with --model the name of the model
    id: String,
    /// The SSH private key to sign with
    #[arg(long, value_name = "FILE")]
    key: PathBuf,
    /// Your name in the allowed-signers file
    #[arg(long = "as", value_name = "NAME")]
    approver: String,
    /// Sign that the specification was removed from the code on purpose
    #[arg(long, conflicts_with = "model")]
    retire: bool,
    /// Sign a hand-written model instead of a specification
    #[arg(long)]
    model: bool,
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

    fn tools(&self) -> Rc<Tools> {
        Rc::new(Tools::new(self.toolchain.clone()))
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
    let report = gate::run(
        &workspace,
        &ledger,
        &signers,
        &checker::all(&places.tools()),
    )
    .await?;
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

/// The document that `tv approve` signs. It comes from the code. Only a retirement
/// needs the ledger, and there only signatures that verify count.
async fn to_sign(
    places: &Places,
    signers: &Signers,
    scan: &Scan,
    request: &Approve,
) -> Result<String> {
    let id = &request.id;
    if request.model {
        let model = scan
            .model(id)
            .with_context(|| format!("there is no hand-written model {id}"))?;
        return Ok(model.document.clone());
    }
    match (scan.spec(id), request.retire) {
        (Some(now), false) => Ok(now.statement_document.clone()),
        (Some(_), true) => bail!("{id} is still in the code, so it cannot be retired"),
        (None, false) => bail!("no contract has the identifier {id}"),
        (None, true) => {
            let ledger = places.existing_ledger().await?;
            let statements = Approvals::verify(&ledger, signers).await?.statements(id);
            ensure!(
                !statements.is_empty(),
                "no statement of {id} was ever approved, so there is nothing to retire"
            );
            Ok(documents::retirement(id, &statements))
        }
    }
}

/// The document names definitions and harnesses by hash only. Whoever signs must
/// see their text.
fn show_meaning(now: &SpecNow) {
    for (label, text) in &now.relies_on {
        println!("The statement relies on {label}:\n");
        for line in text.trim_end().lines() {
            println!("    {line}");
        }
        println!();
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
    let document = to_sign(places, &signers, &scan, request).await?;
    let hash = approval::document_hash(&document);
    println!("{document}\n");
    if let (Some(now), false) = (scan.spec(id), request.model) {
        show_meaning(now);
    }
    println!("hash: {hash}");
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
    let file = ApprovalFile {
        hash,
        approver: request.approver.clone(),
        signature,
        document,
    };
    approval::store(&places.ledger().await?, &file).await?;
    let what = if request.retire {
        "The retirement of"
    } else {
        "Approved:"
    };
    println!("{what} {id} is signed by {}.", request.approver);
    Ok(PASS)
}

async fn prove(places: &Places, ids: &[String], proofs: Option<&Path>) -> Result<ExitCode> {
    let workspace = places.workspace()?;
    let ledger = places.ledger().await?;
    let tools = places.tools();
    let variable = std::env::var_os(PROOFS_VARIABLE).filter(|folder| !folder.is_empty());
    let named = match (proofs, variable) {
        (Some(folder), _) => Some(Named {
            folder: folder.to_owned(),
            by: "--proofs",
        }),
        (None, Some(folder)) => Some(Named {
            folder: folder.into(),
            by: PROOFS_VARIABLE,
        }),
        (None, None) => None,
    };
    let prover = Prover {
        workspace: &workspace,
        ledger: &ledger,
        lean: LeanKernel {
            tools: Rc::clone(&tools),
        },
        kani: KaniBounded { tools },
        proofs: named,
    };
    let summary = prover.run(ids).await?;
    for (id, harness, result) in &summary.results {
        let harness = harness
            .as_ref()
            .map_or(String::new(), |h| format!(", harness {h}"));
        match result {
            Ok(()) => println!("pass  {id}{harness}"),
            Err(reason) => println!("FAIL  {id}{harness}\n      - {reason}"),
        }
    }
    for note in &summary.notes {
        println!("note: {note}");
    }
    println!("{} results recorded", summary.results.len());
    Ok(if summary.passes() { PASS } else { fail() })
}

async fn transfer(places: &Places, transfer: &Transfer) -> Result<ExitCode> {
    let signers = places.signers()?;
    let (done, verb) = match transfer {
        Transfer::Export { directory } => {
            let ledger = places.existing_ledger().await?;
            let done = approval::export(&ledger, &signers, directory).await?;
            (done, "exported")
        }
        Transfer::Import { directory } => {
            let ledger = places.ledger().await?;
            let done = approval::import(&ledger, &signers, directory).await?;
            (done, "imported")
        }
    };
    for problem in &done.problems {
        println!("refused: {problem}");
    }
    for file in &done.files {
        println!("{verb}: {file}");
    }
    println!("{} approvals {verb}", done.files.len());
    Ok(if done.problems.is_empty() {
        PASS
    } else {
        fail()
    })
}

async fn standings(
    places: &Places,
    workspace: &Workspace,
    ledger: &Ledger,
) -> Result<BTreeMap<String, Standing>> {
    let checkers = checker::all(&places.tools());
    status::proof_standings(workspace, ledger, &places.signers()?, checkers).await
}

async fn card(places: &Places, card: &Card) -> Result<ExitCode> {
    let workspace = places.workspace()?;
    let scan = Scan::of(&workspace)?;
    let ledger = places.ledger().await?;
    let mut entries = cards::all(&scan, &ledger).await?;
    let name = cards::find(&entries, &card.subject)?.subject.name.clone();
    if card.explain.is_some() || card.category.is_some() {
        let subject = &cards::find(&entries, &card.subject)?.subject;
        let explanation = card.explain.as_deref().zip(card.by.as_deref());
        cards::fill(&ledger, subject, explanation, card.category).await?;
        entries = cards::all(&scan, &ledger).await?;
    }
    let entry = cards::find(&entries, &name)?;
    let standings = if entry.subject.kind == SubjectKind::Proof {
        standings(places, &workspace, &ledger).await?
    } else {
        BTreeMap::new()
    };
    print!("{}", cards::show(&scan, entry, &standings)?);
    Ok(PASS)
}

async fn review(places: &Places, subject: &str, reviewer: &str, flag: bool) -> Result<ExitCode> {
    let scan = Scan::of(&places.workspace()?)?;
    let ledger = places.ledger().await?;
    let entries = cards::all(&scan, &ledger).await?;
    let entry = cards::find(&entries, subject)?;
    let state = if flag {
        ReviewState::Flagged
    } else {
        ReviewState::Reviewed
    };
    cards::review(&ledger, &entry.subject, reviewer, state).await?;
    println!("{} is {state} by {reviewer}.", entry.subject.name);
    Ok(PASS)
}

fn write_request(
    places: &Places,
    check: &str,
    package: Option<&str>,
    directory: &Path,
) -> Result<ExitCode> {
    let workspace = places.workspace()?;
    let scan = Scan::of(&workspace)?;
    ensure!(
        scan.problems.is_empty(),
        "the scan has problems:\n{}",
        scan.problems.join("\n")
    );
    let tier = if check == "lean" { Tier::T4 } else { Tier::T3 };
    let fits = |s: &&SpecNow| s.spec.tier == tier && package.is_none_or(|p| p == s.package);
    let specs: Vec<&SpecNow> = scan.specs.iter().filter(fits).collect();
    let Some(first) = specs.first() else {
        bail!("there is no contract that claims {tier}");
    };
    ensure!(
        specs.iter().all(|s| s.package == first.package),
        "several packages have contracts for {check}; choose one with --package"
    );
    std::fs::create_dir_all(directory)?;
    ensure!(
        std::fs::read_dir(directory)?.next().is_none(),
        "{} is not empty",
        directory.display()
    );
    let package = workspace.package(&first.package)?;
    request::write(&workspace, &scan, package, &specs, directory)?;
    println!(
        "{} contracts of {} in {}",
        specs.len(),
        first.package,
        directory.display()
    );
    Ok(PASS)
}

async fn run(cli: Cli) -> Result<ExitCode> {
    let places = &cli.places;
    match &cli.command {
        Command::Scan { directory } => scan(places, directory.as_deref()).await,
        Command::Test => test(places).await,
        Command::Gate => run_gate(places).await,
        Command::Approve(request) => approve(places, request).await,
        Command::Prove { ids, proofs } => prove(places, ids, proofs.as_deref()).await,
        Command::Approvals(command) => transfer(places, command).await,
        Command::Cards { unreviewed } => {
            let workspace = places.workspace()?;
            let ledger = places.existing_ledger().await?;
            let entries = cards::all(&Scan::of(&workspace)?, &ledger).await?;
            let standings = standings(places, &workspace, &ledger).await?;
            print!("{}", cards::list(&entries, *unreviewed, &standings)?);
            Ok(PASS)
        }
        Command::Card(request) => card(places, request).await,
        Command::Review {
            subject,
            reviewer,
            flag,
        } => review(places, subject, reviewer, *flag).await,
        Command::Document { hash } => {
            let hash = hash
                .parse()
                .map_err(|_| anyhow::anyhow!("{hash} is not a whole hash"))?;
            let ledger = places.existing_ledger().await?;
            let document = ledger
                .document(hash)
                .await?
                .context("the ledger has no such document")?;
            std::io::stdout().write_all(&document.content)?;
            Ok(PASS)
        }
        Command::Request {
            check,
            directory,
            package,
        } => write_request(places, check, package.as_deref(), directory),
        Command::Status | Command::Explain { .. } => {
            let workspace = places.workspace()?;
            let ledger = places.existing_ledger().await?;
            let signers = places.signers()?;
            let view = View::new(
                &workspace,
                &ledger,
                &signers,
                &checker::all(&places.tools()),
            )
            .await?;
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
