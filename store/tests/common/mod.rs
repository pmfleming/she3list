#![allow(dead_code)]
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use store::{
    Broken, Files, NotDone, Overflow, Ready, Registration, Request, Store, StoreConfig, TableLimit,
    sql,
    testing::{TestStore, quick_config},
};

/// The files with tests about behaviour are compiled twice: by themselves for
/// the shared file, and as modules of `per_namespace.rs` for the other layout.
/// `copies.rs` is about what only that one can do.
pub fn files() -> Files {
    let module = module_path!();
    if module.starts_with("per_namespace") || module.starts_with("copies") {
        Files::PerNamespace
    } else {
        Files::Shared
    }
}

pub fn config(directory: &Path) -> StoreConfig {
    let mut config = quick_config(directory);
    config.files = files();
    config
}

pub fn test_store(namespaces: Vec<Registration>) -> TestStore {
    TestStore::laid_out(files(), namespaces)
}

/// The names of everything that belongs to a namespace's file begin with this.
pub fn stem(name: &str) -> String {
    match files() {
        Files::Shared => "she3list".into(),
        Files::PerNamespace => format!("she3list.{name}"),
    }
}

pub fn main_file(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{}.db", stem(name)))
}

/// When a snapshot was taken, by its name.
pub fn taken(snapshot: &Path, name: &str) -> i64 {
    let file = snapshot.file_stem().unwrap().to_str().unwrap();
    let stamp = file.strip_prefix(&format!("{}-", stem(name))).unwrap();
    stamp.parse().unwrap()
}

/// The finished snapshots of a namespace's file.
pub fn snapshots(root: &Path, name: &str) -> Vec<PathBuf> {
    let first = format!("{}-", stem(name));
    std::fs::read_dir(root.join("snapshots"))
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|end| end == "db"))
        .filter(|path| {
            let file = path.file_name().unwrap().to_string_lossy().into_owned();
            file.starts_with(&first)
        })
        .collect()
}

/// Fold the log into the database, so that damage to the file is damage to
/// the data.
pub fn fold(path: &Path) {
    use turso::core::{Database, DatabaseOpts, OpenOptions, SqliteDialect, UnixIO};
    let options = OpenOptions::new(std::sync::Arc::new(SqliteDialect))
        .db_opts(DatabaseOpts::new().with_multiprocess_wal(files() == Files::Shared));
    let io = std::sync::Arc::new(UnixIO::new().unwrap());
    let database = Database::open(io, path.to_str().unwrap(), options).unwrap();
    let connection = database.connect().unwrap();
    connection
        .prepare("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap()
        .run_collect_rows()
        .unwrap();
    assert_eq!(
        std::fs::metadata(format!("{}-wal", path.display()))
            .unwrap()
            .len(),
        0
    );
}

/// End a store and leave its database as it is after a kill: with the log that an
/// orderly end would have emptied, and without the notes that it was. All are still the
/// same files, and were written last when the store wrote them.
pub async fn end_as_if_killed(store: Store, main: &Path) {
    let log = std::fs::metadata(format!("{}-wal", main.display())).unwrap();
    assert!(log.len() > 0, "there is something in the log");
    end_as_if_killed_idle(store, main).await;
}

/// The same, also if nothing was written since the database was opened.
pub async fn end_as_if_killed_idle(store: Store, main: &Path) {
    let files = [
        main.to_owned(),
        format!("{}-wal", main.display()).into(),
        main.with_extension("engine"),
        main.with_extension("written"),
    ];
    let left = files.each_ref().map(|path| {
        let written = std::fs::metadata(path).ok()?.modified().ok()?;
        Some((std::fs::read(path).unwrap(), written))
    });
    assert!(store.shutdown(SOON).await);
    for (path, left) in files.iter().zip(left) {
        if let Some((contents, written)) = left {
            std::fs::write(path, contents).unwrap();
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(written).unwrap();
        }
    }
}

pub const SOON: Duration = Duration::from_secs(20);

/// A table that keeps everything it is given, up to a large limit.
pub fn notes(name: &'static str, overflow: Overflow) -> Registration {
    let (sql, table): (&'static str, &'static str) = match name {
        "alpha" => (
            "CREATE TABLE alpha__notes(id INTEGER PRIMARY KEY, body TEXT NOT NULL UNIQUE) STRICT;",
            "alpha__notes",
        ),
        "beta" => (
            "CREATE TABLE beta__notes(id INTEGER PRIMARY KEY, body TEXT NOT NULL UNIQUE) STRICT;",
            "beta__notes",
        ),
        other => panic!("no table for {other}"),
    };
    Registration::new(name, name, overflow)
        .migration(sql)
        .limit(TableLimit::RefuseBeyond {
            table,
            max_rows: 100_000,
        })
}

pub fn start(directory: &Path, namespaces: Vec<Registration>) -> Store {
    Store::start(config(directory), namespaces)
}

pub async fn ready(store: &Store, name: &str) -> Ready {
    store
        .namespace(name)
        .ready_within(SOON)
        .await
        .unwrap_or_else(|error| panic!("{name}: {error}; {:?}", store.health()))
}

/// Wait until the database of a namespace waits for a choice.
pub async fn broken(store: &Store, name: &str) -> Broken {
    let mut found = None;
    until("somebody has to choose", || {
        found = store.namespace(name).broken();
        found.is_some()
    })
    .await;
    found.unwrap()
}

pub async fn answer(
    store: &Store,
    name: &str,
    found_ms: i64,
    request: Request,
) -> Result<(), NotDone> {
    store.namespace(name).recover(found_ms, request).await
}

/// What a service does when the person has chosen.
pub async fn choose(store: &Store, name: &str, request: Request) -> Ready {
    let found = broken(store, name).await;
    let done = answer(store, name, found.found_ms, request).await;
    done.unwrap_or_else(|error| panic!("{name}: {request:?}: {error}"));
    store
        .namespace(name)
        .ready()
        .expect("ready when it is done")
}

pub async fn add(ready: &Ready, name: &str, body: &str) -> Result<(), store::WriteError> {
    let statement = sql!(format!("INSERT INTO {name}__notes(body) VALUES (?1)"), body);
    ready.write(vec![statement]).await.map(drop)
}

/// Store many rows in several transactions. On a busy computer a single one with all of them
/// may take longer than a transaction is allowed to (1 s).
pub async fn add_many(ready: &Ready, name: &str, bodies: impl Iterator<Item = String>) {
    let insert = format!("INSERT INTO {name}__notes(body) VALUES (?1)");
    let rows: Vec<_> = bodies.map(|body| sql!(insert.clone(), body)).collect();
    for part in rows.chunks(50) {
        ready.write(part.to_vec()).await.expect("store rows");
    }
}

pub async fn bodies(ready: &Ready, name: &str) -> Vec<String> {
    ready
        .query(sql!(format!("SELECT body FROM {name}__notes ORDER BY id")))
        .await
        .expect("read")
        .iter()
        .map(|row| row.text(0).expect("text").to_owned())
        .collect()
}

pub async fn until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + SOON;
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "never happened: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
