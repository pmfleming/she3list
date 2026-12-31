#![allow(dead_code)]
use std::{path::Path, time::Duration};
use store::{Overflow, Ready, Registration, Store, TableLimit, sql, testing::quick_config};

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
    Store::start(quick_config(directory), namespaces)
}

pub async fn ready(store: &Store, name: &str) -> Ready {
    store
        .namespace(name)
        .ready_within(SOON)
        .await
        .unwrap_or_else(|error| panic!("{name}: {error}; {:?}", store.health()))
}

pub async fn add(ready: &Ready, name: &str, body: &str) -> Result<(), store::WriteError> {
    let statement = sql!(format!("INSERT INTO {name}__notes(body) VALUES (?1)"), body);
    ready.write(vec![statement]).await.map(drop)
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
