//! A scan: every contract and every test of a workspace, with current hashes.
//! It reads source files and Cargo's metadata, and writes nothing.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tv_contract_syntax::{StatementSource, Verifies};
use tv_ledger::{CategorySource, DocumentKind, Ledger, Spec, hashing};
use tv_policy::documents::Part;
use tv_policy::{
    Category, ContentHash, TestKind, Tier, TrustedModel, categorise, documents, fields, lean,
};

use crate::closure::{Closure, Sources};
use crate::source::{FoundContract, Source};
use crate::workspace::{Package, Target, TargetKind, Workspace};

/// Where hand-written models are, below the root of the Cargo workspace. The
/// name of each file is Lean's name for the function, with `.lean`.
pub const MODELS: &str = "verification/models";

/// A specification as the code states it now.
#[derive(Clone, Debug)]
pub struct SpecNow {
    pub spec: Spec,
    pub promise: String,
    /// The formal statement alone.
    pub statement: String,
    /// What the statement hash covers.
    pub statement_document: String,
    /// What the code hash covers.
    pub code_document: String,
    /// The hand-written text that gives the statement its meaning: a Lean file
    /// with definitions, or the harnesses. A name and a text for each.
    pub relies_on: Vec<(String, String)>,
    /// The definitions file that the contract names.
    pub definitions: Option<String>,
    pub package: String,
    /// The name of the crate in paths, such as `kit_core`.
    pub crate_name: String,
}

/// A Kani harness as the source shows it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessNow {
    pub package: String,
    /// The name Kani prints.
    pub name: String,
    pub category: Option<Category>,
    pub specs: Vec<String>,
    pub hash: ContentHash,
}

impl HarnessNow {
    /// The category that its mark declares, or the one its name suggests.
    pub fn category(&self) -> (Category, CategorySource) {
        match self.category {
            Some(category) => (category, CategorySource::Declared),
            None => (categorise(&self.name, None), CategorySource::Rule),
        }
    }

    /// The name of the harness's review card.
    pub fn subject(&self) -> String {
        format!("{} {}", self.package, self.name)
    }
}

/// A hand-written Lean model of a library function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelNow {
    /// The name and the hash that a person signs.
    pub model: TrustedModel,
    pub text: String,
    /// What the hash covers.
    pub document: String,
    pub location: String,
}

/// A test as the source shows it now.
#[derive(Clone, Debug)]
pub struct TestNow {
    pub kind: TestKind,
    pub category: Option<Category>,
    /// The specifications it names.
    pub specs: Vec<String>,
    pub hash: ContentHash,
}

/// Package, target label and test name.
pub type TestKey = (String, String, String);

pub struct Scan {
    pub specs: Vec<SpecNow>,
    pub tests: HashMap<TestKey, TestNow>,
    pub harnesses: Vec<HarnessNow>,
    pub models: Vec<ModelNow>,
    /// Hash of all files of a target, for tests the scanner cannot locate.
    pub target_hashes: HashMap<(String, String), ContentHash>,
    /// Reasons why the scan cannot be trusted to be complete.
    pub problems: Vec<String>,
}

impl Scan {
    pub fn of(workspace: &Workspace) -> Result<Self> {
        let mut scan = Self {
            specs: Vec::new(),
            tests: HashMap::new(),
            harnesses: Vec::new(),
            models: Vec::new(),
            target_hashes: HashMap::new(),
            problems: Vec::new(),
        };
        let mut sources = Sources {
            targets: Vec::new(),
        };
        for (index, package) in workspace.packages.iter().enumerate() {
            for target in &package.targets {
                match Source::read(target) {
                    Ok(source) => sources.targets.push((index, target.clone(), source)),
                    Err(error) => scan.problems.push(format!("{error:#}")),
                }
            }
        }
        for (index, target, source) in &sources.targets {
            let package = &workspace.packages[*index];
            if !package.member {
                continue;
            }
            scan.problems.extend(source.problems.iter().cloned());
            scan.add_tests(package, &target.label(), source);
            for harness in &source.harnesses {
                scan.harnesses.push(HarnessNow {
                    package: package.name.clone(),
                    name: harness.name.clone(),
                    category: harness.category,
                    specs: harness.specs.clone(),
                    hash: harness.hash,
                });
            }
            if source.contracts.is_empty() {
                continue;
            }
            let closure = Closure::new(workspace, &sources, package, target)?;
            for found in &source.contracts {
                match spec_now(workspace, package, target, source, &closure, found) {
                    Ok(spec) => scan.specs.push(spec),
                    Err(error) => {
                        let id = &found.contract.id;
                        scan.problems.push(format!("{id}: {error:#}"));
                    }
                }
            }
        }
        scan.specs.sort_by(|a, b| a.spec.id.cmp(&b.spec.id));
        scan.check_identifiers();
        scan.check_harnesses(workspace)?;
        scan.read_models(workspace)?;
        Ok(scan)
    }

    fn add_tests(&mut self, package: &Package, label: &str, source: &Source) {
        let target = (package.name.clone(), label.to_owned());
        self.target_hashes.insert(target, source.files_hash());
        for test in &source.tests {
            let mut specs: Vec<String> = Vec::new();
            for Verifies { id, .. } in &test.links {
                if !specs.contains(id) {
                    specs.push(id.clone());
                }
            }
            let key = (package.name.clone(), label.to_owned(), test.name.clone());
            let now = TestNow {
                kind: test.kind,
                category: test.links.iter().find_map(|l| l.category),
                specs,
                hash: test.hash,
            };
            // The same name twice means two `cfg` variants; only one is
            // compiled. Two different links would be ambiguous.
            if let Some(other) = self.tests.insert(key, now.clone())
                && other.specs != now.specs
            {
                self.problems.push(format!(
                    "{} has two tests called {} that name different specifications",
                    package.name, test.name
                ));
            }
        }
    }

    fn check_identifiers(&mut self) {
        for pair in self.specs.windows(2) {
            let (a, b) = (&pair[0].spec, &pair[1].spec);
            if a.id == b.id {
                self.problems.push(format!(
                    "the identifier {} is used twice, at {} and {}",
                    a.id, a.location, b.location
                ));
            }
        }
        // Dots become underscores in the name of a theorem.
        let mut theorems: Vec<(String, &str)> = self
            .specs
            .iter()
            .map(|s| (lean::theorem_name(&s.spec.id), s.spec.id.as_str()))
            .collect();
        theorems.sort();
        for pair in theorems.windows(2) {
            if pair[0].0 == pair[1].0 && pair[0].1 != pair[1].1 {
                self.problems.push(format!(
                    "the identifiers {} and {} differ only in dots and underscores",
                    pair[0].1, pair[1].1
                ));
            }
        }
        let mut unknown: Vec<String> = self
            .tests
            .iter()
            .flat_map(|((package, _, name), test)| {
                test.specs
                    .iter()
                    .filter(|id| !self.specs.iter().any(|s| s.spec.id == **id))
                    .map(move |id| {
                        format!("test {name} in {package} names {id}, which no contract has")
                    })
            })
            .collect();
        unknown.sort();
        self.problems.append(&mut unknown);
    }

    /// A harness is part of a claim, so it must be where Kani finds it with the
    /// code, and must name a contract that says "bounded-checked".
    fn check_harnesses(&mut self, workspace: &Workspace) -> Result<()> {
        for harness in &self.harnesses {
            for id in &harness.specs {
                let problem = match self.specs.iter().find(|s| s.spec.id == *id) {
                    None => "no contract has",
                    Some(now) if now.package != harness.package => "belongs to another package",
                    Some(now) if now.spec.tier != Tier::T3 => "does not claim T3",
                    Some(_) => continue,
                };
                self.problems.push(format!(
                    "harness {} names {id}, which {problem}",
                    harness.name
                ));
            }
        }
        // Kani reads flags from here, and some of them turn checks off. A flag
        // belongs into the harness, where the signature covers it.
        let mut manifests: BTreeSet<_> = BTreeSet::from([workspace.root.join("Cargo.toml")]);
        manifests.extend(workspace.members().map(|p| p.directory.join("Cargo.toml")));
        for path in manifests {
            let manifest: toml::Table = toml::from_str(&std::fs::read_to_string(&path)?)?;
            let set = ["package", "workspace"].iter().any(|table| {
                manifest
                    .get(*table)
                    .and_then(|t| t.get("metadata")?.get("kani"))
                    .is_some()
            });
            if set && !self.harnesses.is_empty() {
                self.problems.push(format!(
                    "{}: settings for Kani belong into the harnesses, where a signature covers \
                     them",
                    workspace.relative(&path)
                ));
            }
        }
        Ok(())
    }

    fn read_models(&mut self, workspace: &Workspace) -> Result<()> {
        let directory = workspace.root.join(MODELS);
        if !directory.is_dir() {
            return Ok(());
        }
        for entry in std::fs::read_dir(&directory)? {
            let path = entry?.path();
            match model_now(workspace, &path) {
                Ok(model) => self.models.push(model),
                Err(error) => {
                    let place = workspace.relative(&path);
                    self.problems.push(format!("{place}: {error:#}"));
                }
            }
        }
        self.models.sort_by(|a, b| a.model.cmp(&b.model));
        let module = |m: &ModelNow| lean::unit_module(lean::UnitKind::Model, &m.model.name);
        for pair in self.models.windows(2) {
            if module(&pair[0]) == module(&pair[1]) {
                self.problems.push(format!(
                    "the models {} and {} need more different names",
                    pair[0].model.name, pair[1].model.name
                ));
            }
        }
        Ok(())
    }

    pub fn model(&self, name: &str) -> Option<&ModelNow> {
        self.models.iter().find(|m| m.model.name == name)
    }

    pub fn spec(&self, id: &str) -> Option<&SpecNow> {
        self.specs.iter().find(|s| s.spec.id == id)
    }

    /// Whether another scan found the same contracts, code and tests.
    pub fn same_as(&self, other: &Self) -> bool {
        let specs =
            |scan: &Self| -> Vec<Spec> { scan.specs.iter().map(|s| s.spec.clone()).collect() };
        specs(self) == specs(other)
            && self.target_hashes == other.target_hashes
            && self.models == other.models
            && self.problems == other.problems
    }

    /// Stores the specifications and the documents their hashes cover.
    pub async fn record(&self, ledger: &Ledger) -> Result<()> {
        for now in &self.specs {
            for (_, text) in &now.relies_on {
                ledger
                    .put_document(DocumentKind::Definitions, text.as_bytes())
                    .await?;
            }
            ledger
                .put_document(DocumentKind::Statement, now.statement_document.as_bytes())
                .await?;
            ledger
                .put_document(DocumentKind::Code, now.code_document.as_bytes())
                .await?;
        }
        for model in &self.models {
            ledger
                .put_document(DocumentKind::Model, model.document.as_bytes())
                .await?;
        }
        let specs: Vec<Spec> = self.specs.iter().map(|s| s.spec.clone()).collect();
        ledger.record_scan(&specs).await
    }
}

fn spec_now(
    workspace: &Workspace,
    package: &Package,
    target: &Target,
    source: &Source,
    closure: &Closure<'_>,
    found: &FoundContract,
) -> Result<SpecNow> {
    let contract = &found.contract;
    let tier: Tier = contract.tier;
    let statement = match &contract.statement {
        StatementSource::Inline(text) => text.clone(),
        StatementSource::File(path) => read_statement(&package.directory, path)?,
    };
    if tier == Tier::T4 {
        check_lean_statement(target, found, &statement)?;
    }

    // The claim speaks about every function that it names, not only about the
    // one that carries it.
    let mut mentioned = words(&statement);
    let mut relies_on = Vec::new();
    if let Some(path) = &contract.definitions {
        let file = package.directory.join(path);
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("cannot read the definitions {}", file.display()))?;
        lean::check_unit(&text).map_err(|m| anyhow::anyhow!("{path}: {m}"))?;
        mentioned.extend(words(&text));
        relies_on.push((path.clone(), text));
    }
    let harnesses: Vec<usize> = source
        .harnesses
        .iter()
        .filter(|h| h.specs.contains(&contract.id))
        .map(|h| h.piece)
        .collect();
    if !harnesses.is_empty() {
        let (pieces, names) = closure.harness_code(&harnesses);
        for piece in pieces {
            ensure!(
                piece.summary.includes.is_empty(),
                "{} includes a file, so a signature would not cover all of it",
                piece.label
            );
            let text = piece.kani.clone().unwrap_or_default();
            relies_on.push((piece.label.clone(), text));
        }
        mentioned.extend(names);
    }
    let parts: Vec<Part> = relies_on
        .iter()
        .map(|(label, text)| Part {
            label: label.clone(),
            digest: hashing::digest(text.as_bytes()),
        })
        .collect();
    let statement_document = documents::statement(
        &contract.id,
        &found.item,
        tier,
        &contract.promise,
        &parts,
        &statement,
    );
    let code_document = closure.document(&found.item, &found.subject, &mentioned)?;
    Ok(SpecNow {
        spec: Spec {
            id: contract.id.clone(),
            item: found.item.clone(),
            statement: hashing::statement_hash(&statement_document),
            code: hashing::code_hash(&code_document),
            tier,
            location: format!("{}:{}", workspace.relative(&found.file), found.line),
        },
        promise: contract.promise.clone(),
        statement,
        statement_document,
        code_document,
        relies_on,
        definitions: contract.definitions.clone(),
        package: package.name.clone(),
        crate_name: target.crate_name(),
    })
}

/// A statement for the kernel is one proposition about the item it stands on.
fn check_lean_statement(target: &Target, found: &FoundContract, statement: &str) -> Result<()> {
    ensure!(
        target.kind == TargetKind::Lib,
        "only code in a library can be proved"
    );
    lean::check_statement(statement).map_err(anyhow::Error::msg)?;
    // The root of the crate has no name that a statement could mention.
    if let Some((_, name)) = found.item.rsplit_once("::") {
        ensure!(
            lean::mentions(statement, name),
            "the statement never mentions {name}"
        );
    }
    Ok(())
}

fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn read_statement(directory: &Path, path: &str) -> Result<String> {
    let file = directory.join(path);
    let text = std::fs::read_to_string(&file)
        .with_context(|| format!("cannot read the statement {}", file.display()))?;
    fields::check_statement(&text).map_err(|m| anyhow::anyhow!("{path}: {m}"))?;
    Ok(text)
}

fn model_now(workspace: &Workspace, path: &Path) -> Result<ModelNow> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str()?.strip_suffix(".lean"))
        .context("only files called after a Lean name, with `.lean`, belong here")?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '\'');
    ensure!(
        name.chars().all(plain),
        "this is not the name of a function"
    );
    let text = std::fs::read_to_string(path).context("cannot read it")?;
    lean::check_unit(&text).map_err(anyhow::Error::msg)?;
    let document = documents::model(name, &text);
    Ok(ModelNow {
        model: TrustedModel {
            name: name.to_owned(),
            hash: hashing::statement_hash(&document),
        },
        text,
        document,
        location: workspace.relative(path),
    })
}
