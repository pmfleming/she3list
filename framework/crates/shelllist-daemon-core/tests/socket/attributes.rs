//! Why these attributes of serde are forbidden on types that cross the socket. A rule
//! over the sources of `api/` can point here.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::{Body, CannotRead, CannotWrite};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Skipping {
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<u8>,
    percent: u8,
    watts: u16,
}

#[test]
fn skip_serializing_if_takes_one_field_for_another_without_an_error() {
    let sent = Skipping {
        limit: None,
        percent: 0,
        watts: 300,
    };
    let read = Body::write(&sent, 100).unwrap().read::<Skipping>();
    // The zero of `percent` was read as "no limit", and the two bytes of `watts` as the
    // other two fields.
    let wrong = Skipping {
        limit: None,
        percent: 172,
        watts: 2,
    };
    assert_eq!(read, Ok(wrong));
}

#[test]
fn skip_serializing_if_may_also_be_noticed() {
    let sent = Skipping {
        limit: None,
        percent: 1,
        watts: 3,
    };
    let read = Body::write(&sent, 100).unwrap().read::<Skipping>();
    assert_eq!(read, Err(CannotRead::TooShort));
    let sent = Skipping {
        limit: Some(80),
        percent: 1,
        watts: 3,
    };
    let read = Body::write(&sent, 100).unwrap().read::<Skipping>();
    assert_eq!(read, Ok(sent), "a test with a value there proves nothing");
}

/// The same mistake, made for every value and not only for some.
#[test]
fn a_field_that_only_one_side_has_moves_the_others() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct NotWritten {
        #[serde(skip_serializing)]
        limit: u8,
        percent: u8,
        watts: u16,
    }
    let sent = NotWritten {
        limit: 9,
        percent: 1,
        watts: 300,
    };
    let read = Body::write(&sent, 100).unwrap().read::<NotWritten>();
    let wrong = NotWritten {
        limit: 1,
        percent: 172,
        watts: 2,
    };
    assert_eq!(read, Ok(wrong));
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct NotRead {
        #[serde(skip_deserializing)]
        limit: u8,
        percent: u8,
    }
    let sent = NotRead {
        limit: 9,
        percent: 1,
    };
    let read = Body::write(&sent, 100).unwrap().read::<NotRead>();
    assert_eq!(read, Err(CannotRead::TooLong));
}

#[test]
fn flatten_cannot_be_written() {
    #[derive(Debug, Serialize, Deserialize)]
    struct Inner {
        number: u8,
    }
    #[derive(Debug, Serialize, Deserialize)]
    struct Outer {
        #[serde(flatten)]
        inner: Inner,
    }
    let sent = Outer {
        inner: Inner { number: 1 },
    };
    assert_eq!(Body::write(&sent, 100).unwrap_err(), CannotWrite::Type);
    assert_eq!(
        crate::body(&[1]).read::<Outer>().unwrap_err(),
        CannotRead::Type
    );
}

#[test]
fn untagged_cannot_be_read() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(untagged)]
    enum Either {
        Number(u8),
        Text(String),
    }
    for sent in [Either::Number(1), Either::Text("a".into())] {
        let written = Body::write(&sent, 100).unwrap();
        assert_eq!(written.read::<Either>(), Err(CannotRead::Type));
    }
}

#[test]
fn tag_cannot_be_read() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind")]
    enum Inside {
        One { number: u8 },
    }
    let written = Body::write(&Inside::One { number: 1 }, 100).unwrap();
    assert_eq!(written.read::<Inside>(), Err(CannotRead::Type));
}

#[test]
fn tag_with_content_cannot_be_read() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "kind", content = "data")]
    enum Beside {
        One { number: u8 },
    }
    let written = Body::write(&Beside::One { number: 1 }, 100).unwrap();
    assert_eq!(written.read::<Beside>(), Err(CannotRead::Type));
}

#[expect(
    clippy::disallowed_types,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    reason = "why it is closed"
)]
#[test]
fn an_untyped_value_cannot_be_read() {
    let written = Body::write(&serde_json::json!("text"), 100).unwrap();
    assert_eq!(written.read::<serde_json::Value>(), Err(CannotRead::Type));
}

#[test]
fn a_list_of_nothing_claims_any_length_in_a_few_bytes() {
    let read = crate::body(&[0xff, 0xff, 0x03]).read::<Vec<()>>();
    assert_eq!(read.map(|list| list.len()), Ok(65_535));
}
