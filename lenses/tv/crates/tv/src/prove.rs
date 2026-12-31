//! `tv prove`: checks proofs and harnesses, and writes the results with every
//! document into the ledger.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use tv_ledger::{
    CategorySource, Check, CheckResult, CheckSubject, DocumentKind, Ledger, Proof, SubjectKind,
    hashing,
};
use tv_policy::{ContentHash, Evidence, Hashes, RerunResult, Tier, Verdict, categorise};

use crate::cards;
use crate::kani::{self, KaniBounded};
use crate::lean::{self, LeanKernel};
use crate::scan::{Scan, SpecNow};
use crate::tools::Program;
use crate::workspace::{Package, Workspace};

/// The folder with the proofs, looked for in the workspace and in the folders
/// above it, up to the root of the repository.
const PROOFS: &str = "proofs";
/// What tells it from another folder of that name: the Lean project's own file.
const LAKE_FILE: &str = "lakefile.toml";

/// What the root of a repository has: a folder, or a file in a worktree.
const REPOSITORY: &str = ".git";
/// The variable that names the folder with the proofs.
pub const PROOFS_VARIABLE: &str = "TV_PROOFS";

/// A folder with proofs that somebody has named, and how.
pub struct Named {
    pub folder: PathBuf,
    /// `--proofs`, or the variable.
    pub by: &'static str,
}

#[derive(Default)]
pub struct Summary {
    /// Specification, harness if any, and whether it passed with the reason.
    pub results: Vec<(String, Option<String>, Result<(), String>)>,
    /// Things that the person has to do or know.
    pub notes: Vec<String>,
}

impl Summary {
    pub fn passes(&self) -> bool {
        self.notes.is_empty()
            && !self.results.is_empty()
            && self.results.iter().all(|(_, _, r)| r.is_ok())
    }
}

pub struct Prover<'a> {
    pub workspace: &'a Workspace,
    pub ledger: &'a Ledger,
    pub lean: LeanKernel,
    pub kani: KaniBounded,
    /// The folder with the proofs. Without one, it is looked for.
    pub proofs: Option<Named>,
}

impl Prover<'_> {
    /// Checks the T3 and T4 items called `ids`, or all of them.
    pub async fn run(&self, ids: &[String]) -> Result<Summary> {
        let scan = Scan::of(self.workspace)?;
        ensure!(
            scan.problems.is_empty(),
            "the scan has problems, so nothing was checked:\n{}",
            scan.problems.join("\n")
        );
        for id in ids {
            let now = scan
                .spec(id)
                .with_context(|| format!("no contract has the identifier {id}"))?;
            ensure!(
                matches!(now.spec.tier, Tier::T3 | Tier::T4),
                "{id} claims {}, which `tv prove` does not check",
                now.spec.tier
            );
        }
        scan.record(self.ledger).await?;
        let mut folder = None;
        if scan
            .specs
            .iter()
            .any(|s| s.spec.tier == Tier::T4 && (ids.is_empty() || ids.contains(&s.spec.id)))
        {
            let (proofs, why) = self.proofs_folder()?;
            // Before anything is written there.
            println!("proofs: {} ({why})", proofs.display());
            folder = Some(proofs);
        }
        let mut summary = Summary::default();
        for package in self.workspace.members() {
            let of_tier = |tier: Tier| -> Vec<&SpecNow> {
                scan.specs
                    .iter()
                    .filter(|s| s.package == package.name && s.spec.tier == tier)
                    .filter(|s| ids.is_empty() || ids.contains(&s.spec.id))
                    .collect()
            };
            let (bounded, proved) = (of_tier(Tier::T3), of_tier(Tier::T4));
            if !bounded.is_empty() {
                self.bounded(&scan, package, &bounded, &mut summary).await?;
            }
            if let (false, Some(folder)) = (proved.is_empty(), &folder) {
                self.proved(&scan, package, &proved, folder, &mut summary)
                    .await?;
            }
        }
        ensure!(
            !summary.results.is_empty() || !summary.notes.is_empty(),
            "there is no contract that claims T3 or T4"
        );
        Ok(summary)
    }

    async fn proved(
        &self,
        scan: &Scan,
        package: &Package,
        specs: &[&SpecNow],
        proofs: &Path,
        summary: &mut Summary,
    ) -> Result<()> {
        let first = specs.first().context("there is nothing to prove")?;
        let library = tv_policy::lean::library_name(&first.crate_name);
        let folder = proofs.join(&library);
        let file = folder.join("Proof.lean");
        let proof = match std::fs::read(&file) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error).with_context(|| format!("cannot read {}", file.display()));
            }
        };
        let session = self
            .lean
            .run(self.workspace, scan, package, specs, proof.as_deref())?;
        self.unchanged(scan)?;
        if session.verdict == Verdict::Broken {
            bail!("tool broken, no verdict: {}", session.reason);
        }

        // A subset of the contracts would give an incomplete specification.
        let all = scan.specs.iter();
        let all = all.filter(|s| s.package == package.name && s.spec.tier == Tier::T4);
        if all.count() == specs.len() {
            publish(&session.out, &folder)?;
        }
        let Some(proof) = proof else {
            summary.notes.push(if session.verdict == Verdict::Refused {
                format!(
                    "{}: there is no proof yet. The statements are in {}; write {}",
                    package.name,
                    folder.join("Spec.lean").display(),
                    file.display()
                )
            } else {
                format!("{}: {}", package.name, session.reason)
            });
            return Ok(());
        };

        let program = self.lean.program(self.workspace)?;
        let toolchain = lean::toolchain(&program, scan)?;
        let documents = self.store(&session.out, &toolchain).await?;
        let document = self
            .ledger
            .put_document(DocumentKind::Proof, &proof)
            .await?;
        let location = location(&file, &folder);
        for now in specs {
            let hashes = hashes(now, &toolchain);
            let result = lean::outcome(&session, scan, now, hashes);
            let id = self
                .ledger
                .add_proof(&Proof {
                    spec_id: now.spec.id.clone(),
                    hashes,
                    document,
                    location: location.clone(),
                })
                .await?;
            self.record(
                now,
                Evidence::KernelChecked,
                CheckSubject::Proof(id),
                (lean::PROGRAM, &program),
                hashes,
                result,
                &documents,
                summary,
            )
            .await?;
            self.ledger
                .add_card(
                    SubjectKind::Proof,
                    &now.spec.id,
                    cards::proof_hash(now, document),
                    categorise(&now.spec.id, None),
                    CategorySource::Rule,
                )
                .await?;
        }
        Ok(())
    }

    async fn bounded(
        &self,
        scan: &Scan,
        package: &Package,
        specs: &[&SpecNow],
        summary: &mut Summary,
    ) -> Result<()> {
        let session = self.kani.run(self.workspace, scan, package, specs)?;
        self.unchanged(scan)?;
        if session.verdict == Verdict::Broken {
            bail!("tool broken, no verdict: {}", session.reason);
        }
        let program = self.kani.program(self.workspace)?;
        let toolchain = kani::toolchain(&program)?;
        let documents = self.store(&session.out, &toolchain).await?;
        for now in specs {
            let hashes = hashes(now, &toolchain);
            let harnesses = kani::harnesses(scan, now);
            if harnesses.is_empty() {
                let id = &now.spec.id;
                summary
                    .notes
                    .push(format!("{id}: no harness names this specification"));
            }
            for harness in harnesses {
                let result = kani::harness_result(&session, &harness.name, hashes);
                self.record(
                    now,
                    Evidence::BoundedChecked,
                    CheckSubject::Harness(harness.name.clone()),
                    (kani::PROGRAM, &program),
                    hashes,
                    result,
                    &documents,
                    summary,
                )
                .await?;
                let (category, source) = harness.category();
                self.ledger
                    .add_card(
                        SubjectKind::Harness,
                        &harness.subject(),
                        harness.hash,
                        category,
                        source,
                    )
                    .await?;
            }
        }
        summary
            .notes
            .extend(kani::other_problems(&session, scan, package));
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "one row of the ledger")]
    async fn record(
        &self,
        now: &SpecNow,
        evidence: Evidence,
        subject: CheckSubject,
        (checker, program): (&str, &Program),
        hashes: Hashes,
        result: RerunResult,
        documents: &[(String, ContentHash)],
        summary: &mut Summary,
    ) -> Result<()> {
        let harness = match &subject {
            CheckSubject::Harness(name) => Some(name.clone()),
            CheckSubject::Proof(_) => None,
        };
        let (result, axioms, models, detail) = match result {
            RerunResult::Passed { axioms, models, .. } => {
                (CheckResult::Passed, axioms, models, String::new())
            }
            RerunResult::Failed(reason) => (CheckResult::Failed, vec![], vec![], reason),
            RerunResult::NotChecked(reason) => (CheckResult::Unsupported, vec![], vec![], reason),
            RerunResult::ToolBroken(reason) => bail!("tool broken, no verdict: {reason}"),
        };
        let answer = if result == CheckResult::Passed {
            Ok(())
        } else {
            Err(detail.clone())
        };
        summary.results.push((now.spec.id.clone(), harness, answer));
        self.ledger
            .record_check(&Check {
                spec_id: now.spec.id.clone(),
                evidence,
                subject,
                checker: checker.to_owned(),
                checker_version: program.version(),
                hashes,
                result,
                axioms,
                models,
                detail,
                documents: documents.to_vec(),
            })
            .await
    }

    /// Stores what a run left behind, and the toolchain document.
    async fn store(&self, out: &Path, toolchain: &str) -> Result<Vec<(String, ContentHash)>> {
        self.ledger
            .put_document(DocumentKind::Toolchain, toolchain.as_bytes())
            .await?;
        let mut documents = Vec::new();
        for (name, path) in documents_in(out)? {
            let content = std::fs::read(&path)?;
            let hash = self.ledger.put_document(kind(&name), &content).await?;
            documents.push((name, hash));
        }
        Ok(documents)
    }

    fn unchanged(&self, scan: &Scan) -> Result<()> {
        ensure!(
            Scan::of(self.workspace)?.same_as(scan),
            "the source changed during the check; nothing was recorded"
        );
        Ok(())
    }

    /// Where the proofs are, and why there.
    fn proofs_folder(&self) -> Result<(PathBuf, String)> {
        let (folder, why) = match &self.proofs {
            Some(named) => (named.folder.clone(), format!("named by {}", named.by)),
            None => (
                self.found_proofs()?,
                String::from("found in this repository"),
            ),
        };
        let folder = folder
            .canonicalize()
            .with_context(|| format!("there are no proofs at {} ({why})", folder.display()))?;
        Ok((folder, why))
    }

    /// The workspace and the folders above it are searched, up to the root of
    /// the repository. Generated files are written there, so a folder of
    /// somebody else is never taken.
    fn found_proofs(&self) -> Result<PathBuf> {
        let workspace = &self.workspace.root;
        let root = workspace
            .ancestors()
            .find(|d| d.join(REPOSITORY).exists())
            .unwrap_or(workspace);
        workspace
            .ancestors()
            .take_while(|d| d.starts_with(root))
            .map(|d| d.join(PROOFS))
            .find(|d| d.join(LAKE_FILE).is_file())
            .with_context(|| {
                format!(
                    "there is no {PROOFS}/{LAKE_FILE} in the workspace, or above it in \
                     the same repository; name the folder with --proofs"
                )
            })
    }
}

fn hashes(now: &SpecNow, toolchain: &str) -> Hashes {
    Hashes {
        statement: now.spec.statement,
        code: now.spec.code,
        toolchain: hashing::toolchain_hash(toolchain),
    }
}

/// Where a proof is, for people: `proofs/FocusSample/Proof.lean`.
/// Without the folders above, which can hold the name of a user.
fn location(file: &Path, folder: &Path) -> String {
    let above = folder.parent().and_then(Path::parent);
    above
        .and_then(|above| file.strip_prefix(above).ok())
        .unwrap_or(file)
        .display()
        .to_string()
}

/// The files of a run that a person may want to read later. Copies of the
/// source and the intermediate form are left out: both follow from the code.
fn documents_in(out: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    for folder in ["", "log", "Definitions", "Models"] {
        let directory = out.join(folder);
        if !directory.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(&directory)? {
            let path = entry?.path();
            let name = path.strip_prefix(out)?.display().to_string();
            if path.is_file() && !name.ends_with(".llbc") {
                found.push((name, path));
            }
        }
    }
    found.sort();
    Ok(found)
}

fn kind(name: &str) -> DocumentKind {
    match name {
        "Model.lean" => DocumentKind::LeanModel,
        "Spec.lean" => DocumentKind::LeanSpecification,
        "Proof.lean" => DocumentKind::Proof,
        "request.json" => DocumentKind::CheckRequest,
        "result.json" => DocumentKind::CheckResult,
        "comparator.json" => DocumentKind::KernelTranscript,
        "axioms.txt" => DocumentKind::AxiomList,
        "kani.json" => DocumentKind::BoundedReport,
        name if name.ends_with(".lean") => DocumentKind::LeanSource,
        _ => DocumentKind::CheckLog,
    }
}

/// Puts the generated files into the folder with the proofs, so that a proof can
/// be written against them. Nothing reads them back.
fn publish(out: &Path, folder: &Path) -> Result<()> {
    let mut wanted = BTreeSet::new();
    for (name, path) in documents_in(out)? {
        if name.ends_with(".lean") && name != "Proof.lean" {
            let target = folder.join(&name);
            std::fs::create_dir_all(target.parent().unwrap_or(folder))?;
            std::fs::copy(&path, &target)
                .with_context(|| format!("cannot write {}", target.display()))?;
            wanted.insert(target);
        }
    }
    // A generated file that no contract needs any more would mislead.
    for generated in ["Definitions", "Models"] {
        let directory = folder.join(generated);
        if !directory.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(&directory)? {
            let path = entry?.path();
            let ours = || {
                std::fs::read_to_string(&path)
                    .is_ok_and(|text| text.starts_with(tv_policy::lean::GENERATED))
            };
            if !wanted.contains(&path) && path.is_file() && ours() {
                std::fs::remove_file(&path)?;
            }
        }
    }
    Ok(())
}
