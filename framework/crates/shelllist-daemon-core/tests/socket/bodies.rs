use std::{collections::BTreeMap, fmt, time::Duration};

use proptest::prelude::*;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use shelllist_daemon_core::socket::{Body, CannotRead, CannotWrite, Secret};

use crate::body;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Shape {
    Nothing,
    Text(String),
    Named { text: String, number: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Everything {
    text: String,
    perhaps: Option<String>,
    many: Vec<Shape>,
    by_name: BTreeMap<String, u32>,
    number: u64,
    signed: i32,
    part: f64,
    sign: char,
    yes: bool,
    time: Duration,
}

fn shapes() -> impl Strategy<Value = Shape> {
    prop_oneof![
        Just(Shape::Nothing),
        any::<String>().prop_map(Shape::Text),
        (any::<String>(), any::<i64>()).prop_map(|(text, number)| Shape::Named { text, number }),
    ]
}

fn everything() -> impl Strategy<Value = Everything> {
    (
        any::<(String, Option<String>, u64, i32, char, bool, Duration)>(),
        prop::collection::vec(shapes(), 0..5),
        prop::collection::btree_map(any::<String>(), any::<u32>(), 0..5),
        -1e300..1e300_f64,
    )
        .prop_map(
            |((text, perhaps, number, signed, sign, yes, time), many, by_name, part)| Everything {
                text,
                perhaps,
                many,
                by_name,
                number,
                signed,
                part,
                sign,
                yes,
                time,
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn a_value_is_read_as_it_was_written(value in everything()) {
        let written = Body::write(&value, u32::MAX).unwrap();
        prop_assert_eq!(written.read::<Everything>(), Ok(value.clone()));
        // The limit is the size itself, and not one byte less.
        prop_assert!(Body::write(&value, written.length()).is_ok());
        let error = Body::write(&value, written.length() - 1).unwrap_err();
        prop_assert_eq!(error, CannotWrite::TooLarge);
    }

    #[test]
    fn any_bytes_are_a_value_or_an_error(bytes in prop::collection::vec(any::<u8>(), 0..200)) {
        let _ = body(&bytes).read::<Everything>();
    }
}

#[test]
fn all_bytes_belong_to_the_value() {
    let written = Body::write(&("abc", 5_u8), 100).unwrap();
    let bytes = written.bytes();
    for cut in 0..bytes.len() {
        let read = body(&bytes[..cut]).read::<(String, u8)>();
        assert_eq!(read, Err(CannotRead::TooShort), "{cut}");
    }
    let longer = [bytes, &[0]].concat();
    assert_eq!(
        body(&longer).read::<(String, u8)>(),
        Err(CannotRead::TooLong)
    );
    assert_eq!(body(&[9]).read::<Shape>(), Err(CannotRead::Content));
    assert_eq!(body(&[2]).read::<bool>(), Err(CannotRead::Content));
}

/// So the promise "nothing else is accepted" holds for headers, and not for bodies.
#[test]
fn one_number_can_be_written_in_more_than_one_way() {
    assert_eq!(body(&[1]).read::<u32>(), Ok(1));
    assert_eq!(body(&[0x81, 0]).read::<u32>(), Ok(1));
}

#[test]
fn a_body_prints_only_its_size() {
    let written = Body::write("hunter2", 100).unwrap();
    assert_eq!(format!("{written:?} {written:#?}"), "<8 bytes> <8 bytes>");
}

/// Made up. No two neighbours of it occur in a sentence.
const SECRET: &str = "Zq9#Xk7!Vw3$Jh5%";

#[derive(Serialize, Deserialize)]
struct Sent {
    first: String,
    perhaps: Option<String>,
    many: Vec<String>,
    plain: Shape,
    named: Shape,
    by_name: BTreeMap<String, String>,
    hidden: Secret<String>,
    number: u32,
    last: String,
}

fn sent() -> Sent {
    let secret = || SECRET.to_owned();
    Sent {
        first: secret(),
        perhaps: Some(secret()),
        many: vec![secret(), secret()],
        plain: Shape::Text(secret()),
        named: Shape::Named {
            text: secret(),
            number: -1,
        },
        by_name: [(secret(), secret())].into(),
        hidden: Secret::new(secret()),
        number: 7,
        last: secret(),
    }
}

/// Whether two neighbouring bytes of the secret are in the text, as letters, as decimal
/// numbers or as digits.
fn leaks(text: &str) -> bool {
    SECRET.as_bytes().windows(2).any(|pair| {
        let [a, b] = pair.try_into().unwrap();
        [
            String::from_utf8(pair.to_vec()).unwrap(),
            format!("{a}, {b}"),
            format!("{a:02x}{b:02x}"),
        ]
        .iter()
        .any(|run| text.contains(run))
    })
}

/// The errors of reading these bytes as `T`, checked. Counts them.
fn errors<T: DeserializeOwned>(bytes: &[u8], seen: &mut BTreeMap<String, usize>) {
    let Err(error) = body(bytes).read::<T>() else {
        return;
    };
    let text = format!("{error} {error:?} {error:#?}");
    assert!(!leaks(&text), "{text}");
    assert!(std::error::Error::source(&error).is_none());
    *seen.entry(format!("{error:?}")).or_default() += 1;
}

/// Says in its own error what it was given, as careless types do.
#[derive(Debug)]
struct Careless;
impl<'de> Deserialize<'de> for Careless {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Err(serde::de::Error::custom(format!("what is {text}?")))
    }
}

#[expect(clippy::disallowed_types, reason = "no body of ours has it")]
#[test]
fn no_error_has_a_piece_of_its_input() {
    assert!(leaks("a k7!V b") && leaks("[90, 113]") && !leaks("the body ends too early"));
    let written = Body::write(&sent(), 10_000).unwrap();
    let whole = written.bytes();
    assert!(written.read::<Sent>().is_ok());
    let mut seen = BTreeMap::new();
    let mut try_all = |bytes: &[u8]| {
        errors::<Sent>(bytes, &mut seen);
        errors::<Careless>(bytes, &mut seen);
        errors::<Shape>(bytes, &mut seen);
        errors::<(bool, char)>(bytes, &mut seen);
        errors::<(Option<u8>, u64, String)>(bytes, &mut seen);
        errors::<serde_json::Value>(bytes, &mut seen);
    };
    for at in 0..whole.len() {
        // Cut short, and begun too late.
        try_all(&whole[..at]);
        try_all(&whole[at..]);
        // A wrong tag, length or letter.
        for byte in [0, 1, 2, 3, 0x7f, 0x80, 0xff] {
            let mut bytes = whole.to_vec();
            bytes[at] = byte;
            try_all(&bytes);
            // Too long.
            bytes.extend(SECRET.as_bytes());
            try_all(&bytes);
        }
    }
    let kinds: Vec<&str> = seen.keys().map(String::as_str).collect();
    assert_eq!(
        kinds,
        ["Content", "TooLong", "TooShort", "Type"],
        "every error was seen"
    );
}

#[test]
fn an_error_while_writing_has_nothing_of_the_value() {
    struct Careless;
    impl Serialize for Careless {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom(SECRET))
        }
    }
    struct Shown;
    impl fmt::Display for Shown {
        fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
            Err(fmt::Error)
        }
    }
    impl Serialize for Shown {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.collect_str(self)
        }
    }
    for error in [
        Body::write(&Careless, 100).unwrap_err(),
        Body::write(&Shown, 100).unwrap_err(),
        Body::write(&sent(), 20).unwrap_err(),
    ] {
        assert!(!leaks(&format!("{error} {error:?}")));
    }
}
