//! Signed approvals.
//!
//! An approval is an SSH signature over the statement hash, made and checked by
//! `ssh-keygen`. The people who may sign are listed in an allowed-signers file,
//! which is not in the ledger. This is the mechanism Git uses for signed
//! commits.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use tv_ledger::{DocumentKind, Ledger};
use tv_policy::documents::{ApprovalFile, Signed};
use tv_policy::{Digest, StatementHash};

/// Keeps these signatures apart from any other use of the same key.
pub const NAMESPACE: &str = "she3list-tv-approval";

pub struct Signers {
    pub path: PathBuf,
}

/// The signed bytes: the hash in hexadecimal and a line feed.
fn message(hash: StatementHash) -> String {
    format!("{hash}\n")
}

fn ssh_keygen(arguments: &mut Command, input: &str) -> Result<std::process::Output> {
    let mut child = arguments
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run ssh-keygen")?;
    // ssh-keygen may stop before it reads the message; its exit status tells.
    let _ = child
        .stdin
        .take()
        .context("ssh-keygen has no input")?
        .write_all(input.as_bytes());
    Ok(child.wait_with_output()?)
}

/// Signs a hash. ssh-keygen asks on the terminal for a passphrase or a touch.
pub fn sign(key: &Path, hash: StatementHash) -> Result<String> {
    let output = ssh_keygen(
        Command::new("ssh-keygen")
            .args(["-Y", "sign", "-n", NAMESPACE, "-f"])
            .arg(key),
        &message(hash),
    )?;
    ensure!(
        output.status.success(),
        "ssh-keygen did not sign: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?)
}

/// Whether the private key is stored without a passphrase, so that any program
/// of this user can sign with it.
pub fn is_unprotected(key: &Path) -> Result<bool> {
    let output = ssh_keygen(
        Command::new("ssh-keygen")
            .args(["-y", "-P", "", "-f"])
            .arg(key),
        "",
    )?;
    // A key on a security token reads without a passphrase, but signs only
    // when touched.
    let public = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(output.status.success() && !public.starts_with("sk-"))
}

impl Signers {
    /// Whether `approver` is an allowed signer and signed this hash.
    pub fn verify(&self, hash: StatementHash, approver: &str, signature: &str) -> Result<bool> {
        if !self.path.is_file() {
            return Ok(false);
        }
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(signature.as_bytes())?;
        let output = ssh_keygen(
            Command::new("ssh-keygen")
                .args(["-Y", "verify", "-n", NAMESPACE, "-I", approver, "-f"])
                .arg(&self.path)
                .arg("-s")
                .arg(file.path()),
            &message(hash),
        )?;
        Ok(output.status.success())
    }
}

/// The hash a human signs: that of a statement, retirement or model document.
pub fn document_hash(document: &str) -> StatementHash {
    let digest: Digest = tv_ledger::hashing::digest(document.as_bytes());
    StatementHash(digest)
}

/// What `tv approvals export` or `import` did.
#[derive(Debug, Default)]
pub struct Transfer {
    /// The files, by name.
    pub files: Vec<String>,
    /// Approvals that were not exported, or reasons why nothing was imported.
    pub problems: Vec<String>,
}

const EXTENSION: &str = "approval";

/// Writes each valid approval, retirements and models included, as one text
/// file. Files of approvals that the ledger does not have are left alone.
pub async fn export(ledger: &Ledger, signers: &Signers, directory: &Path) -> Result<Transfer> {
    std::fs::create_dir_all(directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;
    let mut done = Transfer::default();
    for row in ledger.approvals().await? {
        let short = short(row.statement);
        if !signers.verify(row.statement, &row.approver, &row.signature)? {
            let reason = format!("{short} by {}: the signature is not valid", row.approver);
            done.problems.push(reason);
            continue;
        }
        let document = ledger.document_text(row.statement.into()).await?;
        let file = document.map(|document| ApprovalFile {
            hash: row.statement,
            approver: row.approver.clone(),
            signature: row.signature.clone(),
            document,
        });
        let Some((file, text)) = file.and_then(|file| Some((file.clone(), file.write()?))) else {
            let reason = format!("{short} by {}: there is no signed document", row.approver);
            done.problems.push(reason);
            continue;
        };
        let name = file_name(&file);
        std::fs::write(directory.join(&name), text)?;
        done.files.push(name);
    }
    done.files.sort();
    Ok(done)
}

/// Reads every approval file of a folder into the ledger, or none of them: one
/// file that does not verify means that somebody should look first.
pub async fn import(ledger: &Ledger, signers: &Signers, directory: &Path) -> Result<Transfer> {
    ensure!(
        signers.path.is_file(),
        "there is no allowed-signers file at {}",
        signers.path.display()
    );
    let mut done = Transfer::default();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory)
        .with_context(|| format!("cannot read {}", directory.display()))?
    {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != EXTENSION) {
            continue;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match verified(&path, signers) {
            Ok(file) => {
                done.files.push(name.into_owned());
                files.push(file);
            }
            Err(error) => done.problems.push(format!("{name}: {error:#}")),
        }
    }
    done.files.sort();
    done.problems.sort();
    ensure!(
        !done.files.is_empty() || !done.problems.is_empty(),
        "there are no approval files in {}",
        directory.display()
    );
    if !done.problems.is_empty() {
        done.files.clear();
        return Ok(done);
    }
    for file in files {
        store(ledger, &file).await?;
    }
    Ok(done)
}

fn verified(path: &Path, signers: &Signers) -> Result<ApprovalFile> {
    let text = std::fs::read_to_string(path).context("cannot read it")?;
    let file = ApprovalFile::read(&text).context("it is not a complete approval file")?;
    ensure!(
        document_hash(&file.document) == file.hash,
        "the document has another hash than the one that was signed"
    );
    ensure!(
        signers.verify(file.hash, &file.approver, &file.signature)?,
        "the signature is not one of {} according to {}",
        file.approver,
        signers.path.display()
    );
    Ok(file)
}

/// Stores an approval that the caller has verified.
pub async fn store(ledger: &Ledger, file: &ApprovalFile) -> Result<()> {
    let kind = match Signed::read(&file.document).context("this document cannot be signed")? {
        Signed::Statement { .. } => DocumentKind::Statement,
        Signed::Retirement { .. } => DocumentKind::Retirement,
        Signed::Model { .. } => DocumentKind::Model,
    };
    ledger.put_document(kind, file.document.as_bytes()).await?;
    ledger
        .add_approval(file.hash, &file.approver, &file.signature)
        .await
}

fn short(hash: StatementHash) -> String {
    hash.to_string().chars().take(12).collect()
}

/// The same approval always gets the same name.
fn file_name(file: &ApprovalFile) -> String {
    let plain = |text: &str| -> String {
        text.chars()
            .map(|c| match c {
                c if c.is_ascii_alphanumeric() => c,
                '.' | '_' | '-' => c,
                _ => '_',
            })
            .collect()
    };
    let signed = Signed::read(&file.document);
    let (kind, subject) = signed
        .as_ref()
        .map_or(("unknown", ""), |s| (s.kind(), s.subject()));
    format!(
        "{}.{kind}.{}.{}.{EXTENSION}",
        plain(subject),
        short(file.hash),
        plain(&file.approver)
    )
}
