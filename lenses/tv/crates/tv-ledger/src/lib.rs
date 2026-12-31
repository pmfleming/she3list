//! The verification ledger: one Turso database that records what was claimed,
//! what was checked and who approved it.
//!
//! The ledger records evidence and does not decide. Anyone who can write the
//! file can write any row, so nothing read from it is trusted on its own: a
//! document must match its hash, an approval must carry a valid signature, and
//! the gate runs every checker again.
#![forbid(unsafe_code)]

pub mod hashing;
mod rows;

use std::fmt::Display;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, anyhow, bail, ensure};
use turso::{Row, Value};
use tv_policy::{Category, ContentHash, Hashes, StatementHash, TrustedModel};

pub use rows::{
    Approval, CategorySource, Check, CheckResult, CheckSubject, Dated, Document, DocumentKind,
    Proof, ProofId, Review, ReviewState, Spec, SubjectKind, Test, TestLink, TestResult,
};

const SCHEMA: &str = include_str!("schema.sql");
const SCHEMA_VERSION: i64 = 2;
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";

/// An open ledger. One process at a time may hold it.
pub struct Ledger {
    connection: turso::Connection,
    _database: turso::Database,
    _lock: File,
}

fn text(value: impl Display) -> Value {
    Value::Text(value.to_string())
}

fn optional(value: Option<impl Display>) -> Value {
    value.map_or(Value::Null, text)
}

/// Typed access to the cells of one row. An unreadable cell is an error, never
/// a default.
struct Cells<'a>(&'a Row);

impl Cells<'_> {
    fn optional_text(&self, index: usize) -> Result<Option<String>> {
        match self.0.get_value(index)? {
            Value::Text(text) => Ok(Some(text)),
            Value::Null => Ok(None),
            other => bail!("the ledger holds {other:?} where text belongs"),
        }
    }

    fn text(&self, index: usize) -> Result<String> {
        self.optional_text(index)?
            .context("the ledger holds nothing where text belongs")
    }

    fn parse<T: FromStr>(&self, index: usize) -> Result<T> {
        let text = self.text(index)?;
        text.parse()
            .map_err(|_| anyhow!("the ledger holds an unknown value: {text:?}"))
    }

    fn integer(&self, index: usize) -> Result<i64> {
        match self.0.get_value(index)? {
            Value::Integer(number) => Ok(number),
            other => bail!("the ledger holds {other:?} where a number belongs"),
        }
    }

    fn blob(&self, index: usize) -> Result<Vec<u8>> {
        match self.0.get_value(index)? {
            Value::Blob(bytes) => Ok(bytes),
            other => bail!("the ledger holds {other:?} where a document belongs"),
        }
    }

    /// Statement, code and toolchain hashes in three neighbouring columns.
    fn hashes(&self, first: usize) -> Result<Hashes> {
        Ok(Hashes {
            statement: self.parse(first)?,
            code: self.parse(first + 1)?,
            toolchain: self.parse(first + 2)?,
        })
    }
}

fn trusted_model(line: &str) -> Result<TrustedModel> {
    let parsed = line
        .split_once(' ')
        .and_then(|(hash, name)| Some((hash.parse().ok()?, name.to_owned())));
    let (hash, name) = parsed.with_context(|| format!("the ledger holds no model in {line:?}"))?;
    Ok(TrustedModel { name, hash })
}

impl Ledger {
    /// Opens the ledger, creating it and its directory if they do not exist.
    pub async fn open(path: &Path) -> Result<Self> {
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)
                .with_context(|| format!("cannot create {}", directory.display()))?;
        }
        let mut lock_path = PathBuf::from(path).into_os_string();
        lock_path.push(".lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .with_context(|| format!("cannot open the lock for {}", path.display()))?;
        lock.try_lock()
            .with_context(|| format!("another process holds the ledger {}", path.display()))?;

        let name = path.to_str().context("the ledger path is not UTF-8")?;
        let database = turso::Builder::new_local(name)
            .build()
            .await
            .with_context(|| format!("cannot open the ledger {name}"))?;
        let connection = database.connect()?;
        let ledger = Self {
            connection,
            _database: database,
            _lock: lock,
        };
        ledger.prepare().await?;
        Ok(ledger)
    }

    async fn prepare(&self) -> Result<()> {
        let rows = self.query("PRAGMA user_version", vec![]).await?;
        let version = Cells(rows.first().context("no schema version")?).integer(0)?;
        match version {
            SCHEMA_VERSION => {}
            0 => {
                self.connection.execute_batch(SCHEMA).await?;
                self.connection
                    .execute(format!("PRAGMA user_version = {SCHEMA_VERSION}"), ())
                    .await?;
            }
            other => bail!(
                "the ledger has schema version {other}; this program knows version {SCHEMA_VERSION}"
            ),
        }
        Ok(())
    }

    async fn query(&self, sql: &str, parameters: Vec<Value>) -> Result<Vec<Row>> {
        let mut rows = self.connection.query(sql, parameters).await?;
        let mut all = Vec::new();
        while let Some(row) = rows.next().await? {
            all.push(row);
        }
        Ok(all)
    }

    async fn execute(&self, sql: &str, parameters: Vec<Value>) -> Result<()> {
        self.connection.execute(sql, parameters).await?;
        Ok(())
    }

    // Documents

    /// Stores a document and returns its hash. Storing it twice is harmless.
    pub async fn put_document(&self, kind: DocumentKind, content: &[u8]) -> Result<ContentHash> {
        let hash = hashing::content_hash(content);
        self.execute(
            &format!(
                "INSERT INTO document (hash, kind, content, created_at) \
                 VALUES (?1, ?2, ?3, {NOW}) ON CONFLICT (hash, kind) DO NOTHING"
            ),
            vec![text(hash), text(kind), Value::Blob(content.to_vec())],
        )
        .await?;
        Ok(hash)
    }

    /// Reads a document. A document that no longer matches its hash is an
    /// error.
    pub async fn document(&self, hash: ContentHash) -> Result<Option<Document>> {
        let rows = self
            .query(
                "SELECT kind, content FROM document WHERE hash = ?1 ORDER BY kind",
                vec![text(hash)],
            )
            .await?;
        let mut found = None;
        for row in &rows {
            let document = Document {
                kind: Cells(row).parse(0)?,
                content: Cells(row).blob(1)?,
            };
            ensure!(
                hashing::content_hash(&document.content) == hash,
                "document {hash} in the ledger was altered: its content has another hash"
            );
            found.get_or_insert(document);
        }
        Ok(found)
    }

    /// Reads a document as text.
    pub async fn document_text(&self, hash: ContentHash) -> Result<Option<String>> {
        match self.document(hash).await? {
            Some(document) => String::from_utf8(document.content)
                .map(Some)
                .with_context(|| format!("document {hash} is not text")),
            None => Ok(None),
        }
    }

    // Specifications

    /// Records a scan. Specifications that are not in `specs` are kept and
    /// marked as no longer in the code.
    pub async fn record_scan(&self, specs: &[Spec]) -> Result<()> {
        let transaction = self.connection.unchecked_transaction().await?;
        self.execute("UPDATE spec SET in_code = 0", vec![]).await?;
        for spec in specs {
            self.execute(
                &format!(
                    "INSERT INTO spec (id, item, statement_hash, code_hash, tier, location, \
                     in_code, first_seen_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, {NOW}, {NOW}) \
                     ON CONFLICT (id) DO UPDATE SET item = excluded.item, \
                     statement_hash = excluded.statement_hash, code_hash = excluded.code_hash, \
                     tier = excluded.tier, location = excluded.location, in_code = 1, \
                     updated_at = excluded.updated_at"
                ),
                vec![
                    text(&spec.id),
                    text(&spec.item),
                    text(spec.statement),
                    text(spec.code),
                    text(spec.tier.code()),
                    text(&spec.location),
                ],
            )
            .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    /// Every specification ever scanned, with whether the last scan found it.
    pub async fn specs(&self) -> Result<Vec<(Spec, bool)>> {
        let rows = self
            .query(
                "SELECT id, item, statement_hash, code_hash, tier, location, in_code \
                 FROM spec ORDER BY id",
                vec![],
            )
            .await?;
        rows.iter()
            .map(|row| {
                let cells = Cells(row);
                let spec = Spec {
                    id: cells.text(0)?,
                    item: cells.text(1)?,
                    statement: cells.parse(2)?,
                    code: cells.parse(3)?,
                    tier: cells.parse(4)?,
                    location: cells.text(5)?,
                };
                Ok((spec, cells.integer(6)? != 0))
            })
            .collect()
    }

    // Approvals

    /// Stores a signature. The caller has verified it; readers verify it again.
    pub async fn add_approval(
        &self,
        statement: StatementHash,
        approver: &str,
        signature: &str,
    ) -> Result<()> {
        self.execute(
            &format!(
                "INSERT INTO approval (statement_hash, approver, signature, approved_at) \
                 VALUES (?1, ?2, ?3, {NOW}) ON CONFLICT (statement_hash, approver) DO UPDATE SET \
                 signature = excluded.signature, approved_at = excluded.approved_at"
            ),
            vec![text(statement), text(approver), text(signature)],
        )
        .await
    }

    pub async fn approvals(&self) -> Result<Vec<Approval>> {
        let rows = self
            .query(
                "SELECT statement_hash, approver, signature, approved_at FROM approval \
                 ORDER BY approved_at, statement_hash, approver",
                vec![],
            )
            .await?;
        rows.iter()
            .map(|row| {
                let cells = Cells(row);
                Ok(Approval {
                    statement: cells.parse(0)?,
                    approver: cells.text(1)?,
                    signature: cells.text(2)?,
                    approved_at: cells.text(3)?,
                })
            })
            .collect()
    }

    // Proofs

    /// Stores a proof and puts it in force: it comes last in [`Self::proofs`].
    pub async fn add_proof(&self, proof: &Proof) -> Result<ProofId> {
        ensure!(
            self.document(proof.document).await?.is_some(),
            "store the proof document before the proof"
        );
        ensure!(
            !proof.location.is_empty(),
            "a proof says where it came from"
        );
        let key = vec![
            text(&proof.spec_id),
            text(proof.hashes.statement),
            text(proof.hashes.code),
            text(proof.hashes.toolchain),
            text(proof.document),
        ];
        let mut row = key.clone();
        row.push(text(&proof.location));
        self.execute(
            &format!(
                "INSERT INTO proof (spec_id, statement_hash, code_hash, toolchain_hash, \
                 document_hash, location, seq, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, \
                 (SELECT COALESCE(MAX(seq), 0) + 1 FROM proof), {NOW}) \
                 ON CONFLICT (spec_id, statement_hash, code_hash, toolchain_hash, document_hash) \
                 DO UPDATE SET location = excluded.location, seq = excluded.seq"
            ),
            row,
        )
        .await?;
        let rows = self
            .query(
                "SELECT id FROM proof WHERE spec_id = ?1 AND statement_hash = ?2 \
                 AND code_hash = ?3 AND toolchain_hash = ?4 AND document_hash = ?5",
                key,
            )
            .await?;
        let row = rows.first().context("the proof was not stored")?;
        Ok(ProofId(Cells(row).integer(0)?))
    }

    /// The proofs of a specification. The last one for a set of hashes is the one
    /// in force.
    pub async fn proofs(&self, spec_id: &str) -> Result<Vec<Dated<(ProofId, Proof)>>> {
        let rows = self
            .query(
                "SELECT id, statement_hash, code_hash, toolchain_hash, document_hash, location, \
                 created_at FROM proof WHERE spec_id = ?1 ORDER BY seq",
                vec![text(spec_id)],
            )
            .await?;
        rows.iter()
            .map(|row| {
                let cells = Cells(row);
                let proof = Proof {
                    spec_id: spec_id.to_owned(),
                    hashes: cells.hashes(1)?,
                    document: cells.parse(4)?,
                    location: cells.text(5)?,
                };
                Ok(Dated {
                    at: cells.text(6)?,
                    row: (ProofId(cells.integer(0)?), proof),
                })
            })
            .collect()
    }

    // Checks

    /// Records a result. A later result for the same subject and the same
    /// hashes replaces the earlier one.
    pub async fn record_check(&self, check: &Check) -> Result<()> {
        let (proof, harness) = match &check.subject {
            CheckSubject::Proof(id) => {
                let known = self.proofs(&check.spec_id).await?;
                ensure!(
                    known
                        .iter()
                        .any(|p| p.row.0 == *id && p.row.1.hashes == check.hashes),
                    "the check and its proof are about different versions of {}",
                    check.spec_id
                );
                (Some(id.0), None)
            }
            CheckSubject::Harness(name) => (None, Some(name.as_str())),
        };
        ensure!(
            check
                .axioms
                .iter()
                .all(|a| !a.is_empty() && !a.contains('\n')),
            "an axiom name is empty or spans lines"
        );
        ensure!(
            check
                .documents
                .iter()
                .all(|(name, _)| !name.is_empty() && !name.contains('\n')),
            "a document of a check has no proper name"
        );
        let models: Vec<String> = check
            .models
            .iter()
            .map(|model| format!("{} {}", model.hash, model.name))
            .collect();
        ensure!(
            models.iter().all(|line| !line.contains('\n')),
            "the name of a model spans lines"
        );
        let subject = match proof {
            Some(id) => format!("proof {id}"),
            None => format!("harness {}", harness.unwrap_or_default()),
        };
        let key = hashing::fields_digest(&[
            &check.spec_id,
            check.evidence.as_str(),
            &subject,
            &check.checker,
            &check.hashes.statement.to_string(),
            &check.hashes.code.to_string(),
            &check.hashes.toolchain.to_string(),
        ]);
        let transaction = self.connection.unchecked_transaction().await?;
        self.execute(
            &format!(
                "INSERT INTO \"check\" (key, spec_id, evidence, proof_id, harness, checker, \
                 checker_version, statement_hash, code_hash, toolchain_hash, result, axioms, \
                 models, detail, checked_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, {NOW}) \
                 ON CONFLICT (key) DO UPDATE SET checker_version = excluded.checker_version, \
                 result = excluded.result, axioms = excluded.axioms, models = excluded.models, \
                 detail = excluded.detail, checked_at = excluded.checked_at"
            ),
            vec![
                text(key),
                text(&check.spec_id),
                text(check.evidence),
                proof.map_or(Value::Null, Value::Integer),
                optional(harness),
                text(&check.checker),
                text(&check.checker_version),
                text(check.hashes.statement),
                text(check.hashes.code),
                text(check.hashes.toolchain),
                text(check.result),
                text(check.axioms.join("\n")),
                text(models.join("\n")),
                text(&check.detail),
            ],
        )
        .await?;
        self.execute(
            "DELETE FROM check_document WHERE check_key = ?1",
            vec![text(key)],
        )
        .await?;
        for (name, hash) in &check.documents {
            self.execute(
                "INSERT INTO check_document (check_key, name, document_hash) VALUES (?1, ?2, ?3)",
                vec![text(key), text(name), text(hash)],
            )
            .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    async fn check_documents(&self, key: &str) -> Result<Vec<(String, ContentHash)>> {
        let rows = self
            .query(
                "SELECT name, document_hash FROM check_document WHERE check_key = ?1 ORDER BY name",
                vec![text(key)],
            )
            .await?;
        rows.iter()
            .map(|row| Ok((Cells(row).text(0)?, Cells(row).parse(1)?)))
            .collect()
    }

    /// The checks of a specification, oldest first.
    pub async fn checks(&self, spec_id: &str) -> Result<Vec<Dated<Check>>> {
        let rows = self
            .query(
                "SELECT evidence, proof_id, harness, checker, checker_version, statement_hash, \
                 code_hash, toolchain_hash, result, axioms, detail, checked_at, models, key \
                 FROM \"check\" WHERE spec_id = ?1 ORDER BY checked_at, key",
                vec![text(spec_id)],
            )
            .await?;
        let mut checks = Vec::new();
        for row in &rows {
            let cells = Cells(row);
            let subject = match cells.optional_text(2)? {
                Some(harness) => CheckSubject::Harness(harness),
                None => CheckSubject::Proof(ProofId(cells.integer(1)?)),
            };
            let check = Check {
                spec_id: spec_id.to_owned(),
                evidence: cells.parse(0)?,
                subject,
                checker: cells.text(3)?,
                checker_version: cells.text(4)?,
                hashes: cells.hashes(5)?,
                result: cells.parse(8)?,
                axioms: cells.text(9)?.lines().map(str::to_owned).collect(),
                detail: cells.text(10)?,
                models: cells
                    .text(12)?
                    .lines()
                    .map(trusted_model)
                    .collect::<Result<_>>()?,
                documents: self.check_documents(&cells.text(13)?).await?,
            };
            checks.push(Dated {
                at: cells.text(11)?,
                row: check,
            });
        }
        Ok(checks)
    }

    // Tests

    /// Records the results of a run, and makes sure that every test has a
    /// category. A later result for the same test and hashes replaces the
    /// earlier one; reviews are kept.
    pub async fn record_tests(&self, tests: &[(Test, Category, CategorySource)]) -> Result<()> {
        let transaction = self.connection.unchecked_transaction().await?;
        for (test, category, source) in tests {
            self.record_test(test).await?;
            self.add_card(
                SubjectKind::Test,
                &test.subject(),
                test.test,
                *category,
                *source,
            )
            .await?;
        }
        transaction.commit().await?;
        Ok(())
    }

    async fn record_test(&self, test: &Test) -> Result<()> {
        let link = test.link.as_ref();
        let spec_id = link.map(|l| l.spec_id.clone());
        let statement = link.map(|l| l.statement.to_string());
        let code = link.map(|l| l.code.to_string());
        let key = hashing::fields_digest(&[
            &test.package,
            &test.target,
            &test.name,
            spec_id.as_deref().unwrap_or_default(),
            statement.as_deref().unwrap_or_default(),
            code.as_deref().unwrap_or_default(),
            &test.toolchain.to_string(),
            &test.test.to_string(),
        ]);
        self.execute(
            &format!(
                "INSERT INTO test (key, package, target, name, kind, spec_id, statement_hash, \
                 code_hash, toolchain_hash, test_hash, result, log_hash, run_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, {NOW}) \
                 ON CONFLICT (key) DO UPDATE SET kind = excluded.kind, result = excluded.result, \
                 log_hash = excluded.log_hash, run_at = excluded.run_at"
            ),
            vec![
                text(key),
                text(&test.package),
                text(&test.target),
                text(&test.name),
                text(test.kind),
                optional(spec_id),
                optional(statement),
                optional(code),
                text(test.toolchain),
                text(test.test),
                text(test.result),
                text(test.log),
            ],
        )
        .await
    }

    /// Every recorded test result, oldest first.
    pub async fn tests(&self) -> Result<Vec<Dated<Test>>> {
        let rows = self
            .query(
                "SELECT package, target, name, kind, spec_id, statement_hash, code_hash, \
                 toolchain_hash, test_hash, result, log_hash, run_at \
                 FROM test ORDER BY run_at, key",
                vec![],
            )
            .await?;
        rows.iter()
            .map(|row| {
                let cells = Cells(row);
                let link = match cells.optional_text(4)? {
                    Some(spec_id) => Some(TestLink {
                        spec_id,
                        statement: cells.parse(5)?,
                        code: cells.parse(6)?,
                    }),
                    None => None,
                };
                let test = Test {
                    package: cells.text(0)?,
                    target: cells.text(1)?,
                    name: cells.text(2)?,
                    kind: cells.parse(3)?,
                    link,
                    toolchain: cells.parse(7)?,
                    test: cells.parse(8)?,
                    result: cells.parse(9)?,
                    log: cells.parse(10)?,
                };
                Ok(Dated {
                    at: cells.text(11)?,
                    row: test,
                })
            })
            .collect()
    }

    // Reviews

    /// Gives a proof, harness or test its card. An existing card keeps its explanation
    /// and review; its category changes only while nobody has reviewed it.
    pub async fn add_card(
        &self,
        kind: SubjectKind,
        subject: &str,
        hash: ContentHash,
        category: Category,
        source: CategorySource,
    ) -> Result<()> {
        self.execute(
            "INSERT INTO review (subject_kind, subject, subject_hash, category, category_source, \
             state) VALUES (?1, ?2, ?3, ?4, ?5, 'unreviewed') \
             ON CONFLICT (subject_kind, subject, subject_hash) DO UPDATE SET \
             category = excluded.category, category_source = excluded.category_source \
             WHERE review.state = 'unreviewed' AND review.category_source <> 'reviewer'",
            vec![
                text(kind),
                text(subject),
                text(hash),
                text(category),
                text(source),
            ],
        )
        .await
    }

    /// Replaces a card's explanation, category and review state.
    pub async fn update_card(&self, review: &Review) -> Result<()> {
        ensure!(
            review.state == ReviewState::Unreviewed || review.reviewer.is_some(),
            "a reviewed card names its reviewer"
        );
        let changed = self
            .connection
            .execute(
                format!(
                    "UPDATE review SET category = ?4, category_source = ?5, explanation = ?6, \
                     explained_by = ?7, state = ?8, reviewer = ?9, \
                     reviewed_at = CASE WHEN ?9 IS NULL THEN NULL ELSE {NOW} END \
                     WHERE subject_kind = ?1 AND subject = ?2 AND subject_hash = ?3"
                ),
                vec![
                    text(review.subject_kind),
                    text(&review.subject),
                    text(review.subject_hash),
                    text(review.category),
                    text(review.category_source),
                    optional(review.explanation.as_deref()),
                    optional(review.explained_by.as_deref()),
                    text(review.state),
                    optional(review.reviewer.as_deref()),
                ],
            )
            .await?;
        ensure!(changed == 1, "there is no card for {}", review.subject);
        Ok(())
    }

    pub async fn reviews(&self) -> Result<Vec<Review>> {
        let rows = self
            .query(
                "SELECT subject_kind, subject, subject_hash, category, category_source, \
                 explanation, explained_by, state, reviewer, reviewed_at FROM review \
                 ORDER BY subject_kind, subject, subject_hash",
                vec![],
            )
            .await?;
        rows.iter()
            .map(|row| {
                let cells = Cells(row);
                Ok(Review {
                    subject_kind: cells.parse(0)?,
                    subject: cells.text(1)?,
                    subject_hash: cells.parse(2)?,
                    category: cells.parse(3)?,
                    category_source: cells.parse(4)?,
                    explanation: cells.optional_text(5)?,
                    explained_by: cells.optional_text(6)?,
                    state: cells.parse(7)?,
                    reviewer: cells.optional_text(8)?,
                    reviewed_at: cells.optional_text(9)?,
                })
            })
            .collect()
    }

    /// Raw access for tests that forge rows, as an attacker with the file
    /// could.
    #[doc(hidden)]
    pub async fn forge(&self, sql: &str) -> Result<()> {
        self.connection.execute_batch(sql).await?;
        Ok(())
    }
}
