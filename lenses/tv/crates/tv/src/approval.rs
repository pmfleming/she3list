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

/// The hash a human signs: that of a statement or a retirement document.
pub fn document_hash(document: &str) -> StatementHash {
    let digest: Digest = tv_ledger::hashing::digest(document.as_bytes());
    StatementHash(digest)
}
