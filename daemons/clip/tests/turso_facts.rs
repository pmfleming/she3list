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

/// So a deletion says that the text may stay until something overwrites it, and a wipe makes a
/// new file. If the engine overwrites them one day, the README and the message can say so.
#[test]
fn the_engine_leaves_deleted_bytes_in_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("made-up.db");
    block_on(async {
        let (_database, connection) = connect(&path).await.unwrap();
        for sql in [
            "PRAGMA secure_delete=ON",
            "CREATE TABLE a(n INTEGER PRIMARY KEY, text TEXT)",
            "INSERT INTO a VALUES(1,'made-up-marker'),(2,'something else')",
            "DELETE FROM a WHERE n=1",
        ] {
            // A setting that the engine does not know is no error here.
            let done = connection.execute(sql, ()).await;
            assert!(done.is_ok() || sql.starts_with("PRAGMA"), "{sql}: {done:?}");
        }
        let checkpoint = connection.query("PRAGMA wal_checkpoint(TRUNCATE)", ());
        checkpoint.await.unwrap().next().await.unwrap();
    });
    let bytes = fs::read(&path).unwrap();
    assert!(bytes.windows(14).any(|it| it == b"made-up-marker"));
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
