use std::{cell::Cell, error::Error, fmt, panic, rc::Rc};

use serde::{Deserialize, Serialize};
use shelllist_daemon_core::socket::{Body, CannotRead, Secret};
use zeroize::Zeroize;

const SECRET: &str = "Zq9#Xk7!Vw3$Jh5%";

#[derive(Debug, Serialize, Deserialize)]
struct Connect {
    network: String,
    passphrase: Secret<String>,
    key: Option<Secret<Vec<u8>>>,
}

fn connect() -> Connect {
    Connect {
        network: "made-up".into(),
        passphrase: Secret::new(SECRET.into()),
        key: Some(Secret::new(SECRET.into())),
    }
}

fn assert_hidden(text: &str) {
    for pair in SECRET.as_bytes().windows(2) {
        let run = str::from_utf8(pair).unwrap();
        assert!(!text.contains(run), "{run:?} in {text}");
        let run = format!("{}, {}", pair[0], pair[1]);
        assert!(!text.contains(&run), "{run:?} in {text}");
    }
}

#[test]
fn printing_shows_only_the_size() {
    let short = format!("{:?}", connect());
    assert_eq!(
        short,
        r#"Connect { network: "made-up", passphrase: <16 bytes>, key: Some(<16 bytes>) }"#
    );
    assert_hidden(&format!("{:#?}", connect()));
}

#[test]
fn a_panic_shows_only_the_size() {
    let payload = panic::catch_unwind(|| panic!("cannot connect: {:?}", connect())).unwrap_err();
    let message = payload.downcast_ref::<String>().unwrap();
    assert!(message.contains("<16 bytes>"), "{message}");
    assert_hidden(message);
}

#[test]
fn a_chain_of_errors_shows_only_the_size() {
    #[derive(Debug)]
    struct Refused(Connect);
    impl fmt::Display for Refused {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(formatter, "refused: {:?}", self.0)
        }
    }
    impl Error for Refused {}
    #[derive(Debug)]
    struct Outer(Refused);
    impl fmt::Display for Outer {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("no connection")
        }
    }
    impl Error for Outer {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }
    let outer = Outer(Refused(connect()));
    let mut next: Option<&dyn Error> = Some(&outer);
    let mut links = 0;
    while let Some(error) = next {
        assert_hidden(&format!("{error} {error:?} {error:#?}"));
        next = error.source();
        links += 1;
    }
    assert_eq!(links, 2);
}

#[test]
fn a_secret_crosses_the_socket_as_its_content() {
    let written = Body::write(&connect(), 100).unwrap();
    let plain = Body::write(&("made-up", SECRET, Some(SECRET.as_bytes().to_vec())), 100).unwrap();
    assert_eq!(written.bytes(), plain.bytes());
    let read: Connect = written.read().unwrap();
    assert_eq!(read.passphrase.reveal_secret(), SECRET);
    assert_eq!(read.key.unwrap().reveal_secret(), SECRET.as_bytes());
}

#[expect(clippy::disallowed_methods, reason = "to see that JSON gets no secret")]
#[test]
fn another_format_neither_writes_nor_reads_it() {
    let error = serde_json::to_string(&connect()).unwrap_err();
    assert_hidden(&error.to_string());
    let line = format!(r#"{{"network":"n","passphrase":"{SECRET}","key":null}}"#);
    let error = serde_json::from_str::<Connect>(&line).unwrap_err();
    assert_hidden(&format!("{error} {error:?}"));
}

#[expect(clippy::disallowed_methods, reason = "to see that JSON gets no secret")]
#[test]
fn the_door_is_closed_again_after_every_use() {
    struct Breaks;
    impl Serialize for Breaks {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            panic!("in the middle");
        }
    }
    assert!(Body::write(&connect(), 3).is_err());
    assert!(serde_json::to_string(&connect()).is_err());
    assert!(panic::catch_unwind(|| Body::write(&Breaks, 100)).is_err());
    assert!(serde_json::to_string(&connect()).is_err());
    let read = Body::write(&1_u8, 1).unwrap().read::<Connect>();
    assert_eq!(read.unwrap_err(), CannotRead::TooShort);
    assert!(serde_json::to_string(&connect()).is_err());
}

#[test]
fn a_secret_is_wiped_when_it_is_dropped() {
    struct Watched(Vec<u8>, Rc<Cell<usize>>);
    impl AsRef<[u8]> for Watched {
        fn as_ref(&self) -> &[u8] {
            &self.0
        }
    }
    impl Zeroize for Watched {
        fn zeroize(&mut self) {
            self.0.zeroize();
            self.1.set(self.1.get() + 1);
        }
    }
    let wiped = Rc::new(Cell::new(0));
    let secret = Secret::new(Watched(SECRET.into(), wiped.clone()));
    assert_eq!(wiped.get(), 0);
    drop(secret);
    assert_eq!(wiped.get(), 1);
}
