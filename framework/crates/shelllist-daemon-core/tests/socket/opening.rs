use proptest::{array::uniform32, prelude::*};
use shelllist_daemon_core::socket::{
    ApiName, Fingerprint, MARK, Mismatch, NAME_BYTES, OPENING_BYTES, Opening,
};

const OURS: Opening = Opening {
    name: ApiName::new("bar-api"),
    fingerprint: Fingerprint::from_bytes([7; 32]),
};

prop_compose! {
    fn openings()(name in "[a-z0-9-]{1,32}", sum in any::<[u8; 32]>()) -> Opening {
        Opening { name: ApiName::new(&name), fingerprint: Fingerprint::from_bytes(sum) }
    }
}

/// Blocks with the right mark and names that are nearly right, because random bytes
/// would all fail at the mark.
fn blocks() -> impl Strategy<Value = [u8; OPENING_BYTES]> {
    let byte = prop_oneof![
        4 => Just(0),
        4 => prop::sample::select(b"az09-".to_vec()),
        1 => any::<u8>(),
    ];
    let ends = (1..=NAME_BYTES, any::<bool>());
    (uniform32(byte), ends, any::<[u8; 32]>(), 0..20_u8).prop_map(
        |(mut name, (end, tidy), sum, luck)| {
            if tidy {
                name[..end]
                    .iter_mut()
                    .filter(|byte| **byte == 0)
                    .for_each(|byte| *byte = b'x');
                name[end..].fill(0);
            }
            let mut block = [0; OPENING_BYTES];
            block[..8].copy_from_slice(&MARK);
            block[8..40].copy_from_slice(&name);
            block[40..].copy_from_slice(&sum);
            if luck == 0 {
                block[0] ^= 1;
            }
            block
        },
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2_000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn an_opening_is_read_as_it_was_written(opening in openings()) {
        prop_assert_eq!(Opening::decode(&opening.encode()), Ok(opening));
    }

    #[test]
    fn no_other_opening_is_accepted(block in blocks()) {
        if let Ok(opening) = Opening::decode(&block) {
            prop_assert_eq!(opening.encode(), block);
            // And it is one that can be made, with no zero inside its name.
            prop_assert_eq!(ApiName::new(opening.name.as_str()), opening.name);
        }
    }

    #[test]
    fn only_the_same_opening_goes_on(ours in openings(), theirs in openings()) {
        prop_assert_eq!(ours.check(&ours.encode()), Ok(()));
        prop_assert_eq!(ours.check(&theirs.encode()).is_ok(), ours == theirs);
    }
}

#[test]
fn the_random_blocks_are_of_both_sorts() {
    use proptest::{strategy::ValueTree, test_runner::TestRunner};
    let mut runner = TestRunner::deterministic();
    let accepted = (0..500)
        .filter(|_| {
            let block = blocks().new_tree(&mut runner).unwrap().current();
            Opening::decode(&block).is_ok()
        })
        .count();
    assert!((50..450).contains(&accepted), "{accepted} of 500");
}

#[test]
fn the_form_of_the_block() {
    let block = OURS.encode();
    assert_eq!(&block[..8], b"she3list");
    assert_eq!(&block[8..15], b"bar-api");
    assert_eq!(block[15..40], [0; 25]);
    assert_eq!(block[40..], [7; 32]);
}

#[test]
fn each_difference_has_its_case() {
    let whole = OURS.encode();
    assert_eq!(OURS.check(&whole), Ok(()));
    for at in 0..OPENING_BYTES {
        for bit in 0..8 {
            let mut block = whole;
            block[at] ^= 1 << bit;
            let expected = match at {
                0..8 => Mismatch::NotOurs,
                8..40 => Mismatch::OtherApi,
                _ => Mismatch::OtherBuild,
            };
            assert_eq!(OURS.check(&block), Err(expected), "bit {bit} of byte {at}");
        }
    }
    let line = br#"{"op":"call","id":"1","method":"m","params":null}"#;
    let mut block = [b' '; OPENING_BYTES];
    block[..line.len()].copy_from_slice(line);
    assert_eq!(OURS.check(&block), Err(Mismatch::NotOurs));
}

#[test]
fn a_mismatch_does_not_quote_the_other_side() {
    let mut sent = [0; OPENING_BYTES];
    sent[..8].copy_from_slice(&MARK);
    sent[8..23].copy_from_slice(b"hunter2-hunter2");
    let error = OURS.check(&sent).unwrap_err();
    assert_eq!(format!("{error} {error:?}"), "another api OtherApi");
}

#[test]
fn a_name_is_short_and_plain() {
    assert_eq!(ApiName::new("bar-api").as_str(), "bar-api");
    let longest = "a".repeat(NAME_BYTES);
    assert_eq!(ApiName::new(&longest).as_str(), longest);
    for bad in [
        "",
        "Bar",
        "bar api",
        "bar\0",
        "\0bar",
        "bär",
        &"a".repeat(33),
    ] {
        let made = std::panic::catch_unwind(|| ApiName::new(bad));
        assert!(made.is_err(), "{bad:?}");
    }
}

#[test]
fn a_fingerprint_goes_through_its_digits() {
    let sum = Fingerprint::from_bytes(std::array::from_fn(|at| (at * 9) as u8));
    assert_eq!(Fingerprint::from_hex(&sum.to_string()), sum);
    for bad in ["", "00", &"0G".repeat(32), &"AB".repeat(32)] {
        assert!(std::panic::catch_unwind(|| Fingerprint::from_hex(bad)).is_err());
    }
}
