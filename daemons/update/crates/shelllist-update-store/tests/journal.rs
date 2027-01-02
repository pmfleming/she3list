//! A process of its own: whether anybody listens is remembered for a whole process, and the
//! other tests open ledgers where nobody does.
use shelllist_update_store::{FILE_NAME, Store};
use std::{fs, io::Read as _, io::Seek as _};

/// Nobody hears of a failure that passed, unless the journal has it.
#[test]
fn each_opening_that_is_tried_again_is_in_the_journal() {
    let (root, mut journal) = (tempfile::tempdir().unwrap(), tempfile::tempfile().unwrap());
    let path = root.path().join(FILE_NAME);
    fs::write(&path, b"").unwrap();
    let writer = journal.try_clone().unwrap();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || writer.try_clone().unwrap())
        .init();
    assert!(Store::open(&path, false, false).is_err());
    let mut said = String::new();
    journal.rewind().unwrap();
    journal.read_to_string(&mut said).unwrap();
    let lines: Vec<_> = said.lines().collect();
    assert_eq!(lines.len(), 4, "five attempts: {said}");
    for line in lines {
        assert!(line.contains("the ledger is opened again"), "{line}");
        assert!(line.contains("nobody has begun it"), "{line}");
    }
}
