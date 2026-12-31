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

/// `src/history_store/erase.rs` overwrites them instead. If the engine does it one day, that
/// file goes, and with it the setting `leave_deleted_bytes` and the column `residue`.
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

/// `src/history_store/erase.rs` reads files of this form and leaves all others as they are.
/// If the engine writes another one, deleted rows stay in the file until that file knows it;
/// its own tests say more.
#[test]
fn the_engine_writes_the_file_in_the_form_that_the_erasing_knows() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("made-up.db");
    let store = clip_daemon::history_store::HistoryStore::open(&path).unwrap();
    store.shutdown().unwrap();
    let bytes = fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    // Pages of 4096 bytes, versions 2 and 2, no reserved bytes, the shares of a long value.
    assert_eq!(bytes[16..24], [0x10, 0, 2, 2, 0, 64, 32, 32]);
    // Version 4 of the schema, no page moves by itself, UTF-8.
    assert_eq!(bytes[44..48], [0, 0, 0, 4]);
    assert_eq!(bytes[52..60], [0, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(bytes[64..68], [0; 4]);
    // The first page is a leaf or a node of the table of the schema.
    assert!(matches!(bytes[100], 0x05 | 0x0d));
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
