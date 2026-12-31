//! A scan: every contract and every test of a workspace, with current hashes.
//! It reads source files and Cargo's metadata, and writes nothing.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use tv_contract_syntax::{StatementSource, Verifies};
use tv_ledger::{DocumentKind, Ledger, Spec, hashing};
use tv_policy::{Category, ContentHash, TestKind, Tier, documents, fields};

use crate::closure::{Closure, Sources};
use crate::source::{FoundContract, Source};
use crate::workspace::{Package, Workspace};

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
            if source.contracts.is_empty() {
                continue;
            }
            let closure = Closure::new(workspace, &sources, package, target)?;
            for found in &source.contracts {
                match spec_now(workspace, package, &closure, found) {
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

    pub fn spec(&self, id: &str) -> Option<&SpecNow> {
        self.specs.iter().find(|s| s.spec.id == id)
    }

    /// Whether another scan found the same contracts, code and tests.
    pub fn same_as(&self, other: &Self) -> bool {
        let specs =
            |scan: &Self| -> Vec<Spec> { scan.specs.iter().map(|s| s.spec.clone()).collect() };
        specs(self) == specs(other)
            && self.target_hashes == other.target_hashes
            && self.problems == other.problems
    }

    /// Stores the specifications and the documents their hashes cover.
    pub async fn record(&self, ledger: &Ledger) -> Result<()> {
        for now in &self.specs {
            ledger
                .put_document(DocumentKind::Statement, now.statement_document.as_bytes())
                .await?;
            ledger
                .put_document(DocumentKind::Code, now.code_document.as_bytes())
                .await?;
        }
        let specs: Vec<Spec> = self.specs.iter().map(|s| s.spec.clone()).collect();
        ledger.record_scan(&specs).await
    }
}

fn spec_now(
    workspace: &Workspace,
    package: &Package,
    closure: &Closure<'_>,
    found: &FoundContract,
) -> Result<SpecNow> {
    let contract = &found.contract;
    let statement = match &contract.statement {
        StatementSource::Inline(text) => text.clone(),
        StatementSource::File(path) => read_statement(&package.directory, path)?,
    };
    let tier: Tier = contract.tier;
    let statement_document = documents::statement(
        &contract.id,
        &found.item,
        tier,
        &contract.promise,
        &statement,
    );
    let code_document = closure.document(&found.item, &found.subject)?;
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
    })
}

fn read_statement(directory: &Path, path: &str) -> Result<String> {
    let file = directory.join(path);
    let text = std::fs::read_to_string(&file)
        .with_context(|| format!("cannot read the statement {}", file.display()))?;
    fields::check_statement(&text).map_err(|m| anyhow::anyhow!("{path}: {m}"))?;
    Ok(text)
}
