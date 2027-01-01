use serde::{Deserialize, Serialize, de::DeserializeOwned};
use shelllist_daemon_core::{
    field_name,
    socket::{
        Answer, Body, CannotRead, Ended, Event, FieldName, Never, NotDone, Refused, Rule, Unknown,
    },
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum WrongPassphrase {
    Once,
    TooOften { wait_s: u32 },
}

fn comes_back<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) {
    let written = Body::write(value, 1000).unwrap();
    assert_eq!(written.read::<T>().as_ref(), Ok(value));
}

fn invalid(rule: Rule) -> Refused<WrongPassphrase> {
    let field = field_name!("start_percent");
    Refused::Invalid { field, rule }
}

/// Every refusal there is, and whether the daemon certainly did nothing.
fn all() -> Vec<(Refused<WrongPassphrase>, bool)> {
    let other = field_name!("end_percent");
    vec![
        (Refused::Said(WrongPassphrase::Once), false),
        (
            Refused::Said(WrongPassphrase::TooOften { wait_s: 3 }),
            false,
        ),
        (invalid(Rule::Missing), true),
        (invalid(Rule::Empty), true),
        (invalid(Rule::Length { least: 8, most: 63 }), true),
        (
            invalid(Rule::Range {
                least: -1,
                most: 100,
            }),
            true,
        ),
        (invalid(Rule::Form), true),
        (invalid(Rule::Repeated), true),
        (invalid(Rule::Against { other }), true),
        (Refused::NotDone(NotDone::Busy), true),
        (Refused::NotDone(NotDone::TooLarge { most: 1 << 20 }), true),
        (Refused::NotDone(NotDone::Stopping), true),
        (Refused::NotDone(NotDone::NotServed), true),
        (Refused::NotDone(NotDone::Unreadable), true),
        (Refused::Unknown(Unknown::Late), false),
        (Refused::Unknown(Unknown::TooLarge), false),
        (Refused::Unknown(Unknown::Unwritable), false),
        (Refused::Unknown(Unknown::Unconfirmed), false),
        (Refused::Unknown(Unknown::Broke { ticket: 7 }), false),
        (Refused::Failed { ticket: u64::MAX }, false),
    ]
}

#[test]
fn every_refusal_comes_back_and_says_whether_anything_happened() {
    for (refused, nothing) in all() {
        assert_eq!(refused.nothing_happened(), nothing, "{refused:?}");
        comes_back(&Ended::Refused(refused.clone()));
        comes_back::<Answer<u8, WrongPassphrase>>(&Err(refused));
    }
    comes_back::<Answer<u8, WrongPassphrase>>(&Ok(5));
}

#[test]
fn a_method_without_refusals_of_its_own_has_never() {
    comes_back::<Answer<(), Never>>(&Err(Refused::NotDone(NotDone::Busy)));
    let said = Body::write(&Err::<(), _>(Refused::Said(WrongPassphrase::Once)), 100).unwrap();
    assert_eq!(said.read::<Answer<(), Never>>(), Err(CannotRead::Content));
}

#[test]
fn events_and_ends_come_back() {
    comes_back(&Event::State("whole".to_owned()));
    comes_back(&Event::<String>::Missed(3));
    for end in [Ended::<Never>::Stopped, Ended::Finished, Ended::Closing] {
        comes_back(&end);
    }
}

#[test]
fn the_name_of_a_field_comes_only_from_a_literal_or_the_socket() {
    let name = field_name!("addresses.0.prefix_length");
    assert_eq!(format!("{name:?}"), "addresses.0.prefix_length");
    comes_back(&name);
    for bad in ["", "hunter 2", "Hunter2", "hunter2!", &"a".repeat(65)] {
        let error = Body::write(bad, 100).unwrap().read::<FieldName>();
        assert_eq!(error, Err(CannotRead::Content), "{bad:?}");
    }
    #[expect(clippy::disallowed_methods, reason = "to see that JSON gives none")]
    let error = serde_json::from_str::<FieldName>(r#""hunter2""#).unwrap_err();
    assert!(!error.to_string().contains("hunter2"), "{error}");
}

#[test]
fn an_answer_says_whether_it_is_a_result_without_its_types() {
    let result: Answer<Vec<String>, WrongPassphrase> = Ok(vec!["a".into()]);
    assert!(Body::write(&result, 100).unwrap().is_result());
    assert!(
        Body::write(&Ok::<(), Refused<Never>>(()), 1)
            .unwrap()
            .is_result()
    );
    for (refused, _) in all() {
        let refusal: Answer<(), _> = Err(refused);
        assert!(!Body::write(&refusal, 1000).unwrap().is_result());
    }
    assert!(!Body::default().is_result());
    assert!(!Body::write(&7_u8, 1).unwrap().is_result());
}
