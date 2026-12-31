//! For the tests of services: a real store that fails on demand.
//!
//! ```
//! # async fn service_works_without_its_store() {
//! use store::testing::{Fault, TestStore};
//! # let registration = store::Registration::new("demo", "demo", store::Overflow::Refuse);
//! let test = TestStore::unavailable(vec![registration]);
//! assert!(test.store.namespace("demo").ready().is_err());
//! // ... run the service with `test.store`; its live state must work ...
//! test.faults.clear(); // the database comes back
//! # }
//! ```
//!
//! And one whose database is damaged while the service uses it, to see what the
//! service tells the person and does with the answer:
//!
//! ```
//! # #[tokio::main] async fn main() {
//! use store::{Request, testing::TestStore};
//! # let registration = store::Registration::new("demo", "demo", store::Overflow::Refuse)
//! #     .migration("CREATE TABLE demo__all(id INTEGER PRIMARY KEY) STRICT;")
//! #     .limit(store::TableLimit::RefuseBeyond { table: "demo__all", max_rows: 10 });
//! # let long = std::time::Duration::from_secs(20);
//! let test = TestStore::new(vec![registration]);
//! let demo = test.store.namespace("demo");
//! demo.ready_within(long).await.unwrap();
//! test.store.snapshot().await.result.unwrap(); // or none, for the other case
//! let broken = test.break_database("demo").await;
//! assert!(demo.ready().is_err() && broken.offers(Request::RestoreSnapshot));
//! demo.recover(broken.found_ms, Request::RestoreSnapshot).await.unwrap();
//! assert!(demo.ready().is_ok());
//! # }
//! ```
pub use crate::faults::{Fault, Faults, damage_file};
use crate::{Broken, Files, Registration, Store, StoreConfig};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use store_logic::recovery::{Damage, on_damage};

pub struct TestStore {
    pub store: Store,
    pub faults: Faults,
    directory: PathBuf,
}

/// Short waits, so that tests are quick. No periodic snapshots.
pub fn quick_config(directory: impl Into<PathBuf>) -> StoreConfig {
    StoreConfig {
        retry: Duration::from_millis(50),
        poll: Duration::from_millis(50),
        snapshot_interval: None,
        several_in_one_process: true,
        ..StoreConfig::new(directory)
    }
}

impl TestStore {
    /// A working store in a temporary directory of its own.
    pub fn new(namespaces: Vec<Registration>) -> Self {
        Self::laid_out(Files::PerNamespace, namespaces)
    }

    /// The same with a layout of choice.
    pub fn laid_out(files: Files, namespaces: Vec<Registration>) -> Self {
        Self::with(files, namespaces, Faults::default())
    }

    /// A store whose database cannot be opened until the faults are cleared.
    pub fn unavailable(namespaces: Vec<Registration>) -> Self {
        let faults = Faults::default();
        faults.always(Fault::Open);
        Self::with(Files::PerNamespace, namespaces, faults)
    }

    pub fn with(files: Files, namespaces: Vec<Registration>, faults: Faults) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "store-test-{}-{}-{}",
            std::process::id(),
            crate::files::now_ms(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut config = quick_config(&directory).with_faults(&faults);
        config.files = files;
        Self {
            store: Store::start(config, namespaces),
            faults,
            directory,
        }
    }
}

impl TestStore {
    /// Put garbage in the place of this namespace's database while the store
    /// runs, and wait until the store has noticed.
    ///
    /// # Panics
    /// If the database is not open, or if nobody would be asked about it
    /// because the namespace starts empty by itself ([`crate::Copies::OnlyDamaged`],
    /// [`crate::Copies::Never`]); there, delete the file at [`crate::FileHealth::path`]
    /// and wait for [`crate::FileHealth::last_recovery`].
    pub async fn break_database(&self, namespace: &str) -> Broken {
        let handle = self.store.namespace(namespace);
        assert!(handle.ready().is_ok(), "the database is not open");
        let (shared, _) = self.store.place(namespace).expect("registered");
        let asks = on_damage(shared.layout.copies) == Damage::Ask;
        assert!(asks, "nobody is asked");
        let main = shared.layout.main();
        let garbage = crate::files::beside(&main, ".garbage");
        std::fs::write(&garbage, "not a database".repeat(1000)).expect("write");
        let _ = std::fs::remove_file(shared.layout.log());
        std::fs::rename(&garbage, &main).expect("replace");
        let mut changes = shared.changes.subscribe();
        let noticed = async {
            loop {
                changes.mark_unchanged();
                if let Some(broken) = handle.broken() {
                    return broken;
                }
                changes.changed().await.expect("the store runs");
            }
        };
        tokio::time::timeout(Duration::from_secs(30), noticed)
            .await
            .expect("the store notices")
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        // The writer may still be using the files; on Linux they live on until
        // it closes them.
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
