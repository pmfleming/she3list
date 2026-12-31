//! The program that links the store chooses its memory allocator. If the store,
//! or something that it depends on, chose one too, this would not compile.
use std::alloc::System;

#[global_allocator]
static OWN: System = System;

#[test]
fn the_program_chooses_its_allocator() {
    let root = tempfile::tempdir().unwrap();
    let store = store::Store::start(store::testing::quick_config(root.path()), vec![]);
    assert!(store.health().namespaces.is_empty());
}
