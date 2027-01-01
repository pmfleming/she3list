//! What this crate has through the macros alone.
use shelllist_daemon_core::{
    api::{Call, CallTo, Daemon},
    socket::Opening,
};

/// The build script gave the fingerprint, and the name is that of the crate.
#[test]
fn the_opening_is_of_this_crate() {
    let Opening { name, fingerprint } = sample_api::SampleDaemon::OPENING;
    assert_eq!(name.as_str(), "sample-api");
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let crates = [("sample-api", folder)];
    let made = shelllist_daemon_core::socket::fingerprint(&crates).unwrap();
    assert_eq!(fingerprint, made);
}

#[test]
fn two_tables_of_a_daemon_are_told_apart() {
    fn number<C: CallTo<sample_api::SampleDaemon>>() -> u16 {
        C::NUMBER
    }
    use sample_api::{lamp, safe};
    assert_eq!(number::<lamp::Set>(), 1);
    assert_eq!(number::<safe::Open>(), 0x100);
    assert_eq!(lamp::Method::from_number(safe::Open::NUMBER), None);
}
