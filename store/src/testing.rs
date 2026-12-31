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
pub use crate::faults::{Fault, Faults, damage_file};
use crate::{Files, Registration, Store, StoreConfig};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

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

impl Drop for TestStore {
    fn drop(&mut self) {
        // The writer may still be using the files; on Linux they live on until
        // it closes them.
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
