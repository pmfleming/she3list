//! What this daemon works around in the engine. When one of these tests fails, the engine
//! can do it now, and the work-around may go.
use futures_lite::future::block_on;
use std::{fs, path::Path};

async fn connect(path: &Path) -> turso::Result<(turso::Database, turso::Connection)> {
    let database = turso::Builder::new_local(path.to_str().unwrap())
        .with_io(turso::IoBackend::Syscall)
        .build()
        .await?;
    let connection = database.connect()?;
    Ok((database, connection))
}

/// `src/history_store/upgrade.rs` reads such a file in another way.
#[test]
fn the_engine_does_not_open_a_file_with_an_index_it_was_not_built_with() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("history.db");
    let made = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test_support/history-v2/history.db.gz"
    );
    let mut packed = flate2::read::GzDecoder::new(fs::File::open(made).unwrap());
    std::io::copy(&mut packed, &mut fs::File::create(&path).unwrap()).unwrap();
    let refused = block_on(async {
        let (_database, connection) = connect(&path).await?;
        connection
            .query("SELECT count(*) FROM entries", ())
            .await
            .map(drop)
    });
    let refused = refused
        .expect_err("the engine reads an old history now")
        .to_string();
    assert!(refused.contains("fts"), "{refused}");
}
