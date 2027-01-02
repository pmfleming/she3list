//! `update-ledger`, which the rebuild scripts start, as the process that it is.
use std::{
    fs,
    io::{BufRead as _, BufReader, Read as _},
    process::{Command, Stdio},
};

/// Another process is at the ledger for a moment: the import waits for it, and says so.
#[tokio::test]
async fn an_import_that_has_to_open_the_ledger_again_says_so() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("history.jsonl"), "")?;
    let ledger = root.path().join("manual-turso-v1.db");
    let other = turso::Builder::new_local(ledger.to_str().unwrap())
        .with_io(turso::IoBackend::Syscall)
        .experimental_multiprocess_wal(true)
        .build()
        .await?;
    let holding = other.connect()?;
    holding.execute("BEGIN IMMEDIATE", ()).await?;
    let mut import = Command::new(env!("CARGO_BIN_EXE_update-ledger"))
        .arg("import-manual")
        .arg(root.path())
        .stderr(Stdio::piped())
        .spawn()?;
    // It says it at the first try that fails, or ends without a word.
    let mut stderr = BufReader::new(import.stderr.take().unwrap());
    let mut said = String::new();
    stderr.read_line(&mut said)?;
    holding.execute("ROLLBACK", ()).await?;
    stderr.read_to_string(&mut said)?;
    let ended = import.wait()?;
    assert!(
        said.contains("the ledger is opened again"),
        "{ended}: {said:?}"
    );
    assert!(ended.success(), "{said}");
    Ok(())
}
