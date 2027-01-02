//! What the types say beyond their fields.
use bt_api::{
    BtDaemon, MAX_ENDED_OPERATIONS, MOST_KEY_BYTES, MOST_NAME_BYTES,
    bluetooth::{
        GetRequests, GetSnapshot, Method, OperateDevice, PairingPrompts, StopScan, Stream,
    },
    examples,
    model::{LaunchState, ManagementPolicy, Seen},
    params::{DeviceOperation, PairingAnswer},
    refusals::{Fault, Trouble},
    requests::{
        Asks, FileState, MOST_COMING, MOST_ENDED, MOST_OPERATIONS, MOST_SEARCHES,
        MOST_SEARCHES_OF_ONE, MOST_SENT, Operation, Prompt, Prompts, Scan, ScanState, Stage,
    },
};
use shelllist_daemon_core::{
    ExecutionMode,
    api::{Call, CallThen, Daemon, Watch, lost},
    socket::{CannotWrite, Refused, Secret, Unknown},
};

#[test]
fn something_is_over_when_nothing_more_comes() {
    use Stage::*;
    let fault = Fault::Said(Trouble::Late);
    let under_way = [
        Queued,
        Running,
        PoweringOn,
        Pairing,
        Trusting,
        Connecting,
        ResolvingServices,
        WaitingForAudio,
        WaitingForKeyring,
    ];
    assert!(under_way.iter().all(|it| !it.is_over()));
    assert!(
        [Completed, Cancelled, Failed(fault)]
            .iter()
            .all(|it| it.is_over())
    );
    assert!(!ScanState::Searching.is_over() && ScanState::Failed(fault).is_over());
    assert!(!FileState::Asked { timeout_ms: 1 }.is_over());
    assert!(!FileState::Suspended.is_over() && FileState::Failed(fault).is_over());
}

/// What may be dropped when the caller goes away, and what goes on.
#[test]
fn every_method_says_what_it_does() {
    for method in Method::ALL {
        let policy = method.policy();
        let mode = policy
            .unwrap_or_else(|| panic!("{}", method.name()))
            .execution;
        let expected = match method {
            Method::StartScan | Method::OperateDevice | Method::SendFile => {
                ExecutionMode::Operation
            }
            Method::GetSnapshot
            | Method::OperationStatus
            | Method::GetFileService
            | Method::GetAudio
            | Method::GetRequests => ExecutionMode::Read,
            _ => ExecutionMode::Effect,
        };
        assert_eq!(mode, expected, "{}", method.name());
    }
}

/// To read what became of an operation begins nothing, and so nothing follows it.
#[test]
fn only_what_begins_something_is_followed() {
    for method in Method::ALL {
        let then = match method {
            Method::OperateDevice => Some(Stream::OperationProgress),
            Method::StartScan => Some(Stream::ScanProgress),
            Method::SendFile => Some(Stream::FileProgress),
            _ => None,
        };
        assert_eq!(method.then(), then, "{}", method.name());
    }
    assert_eq!(
        <OperateDevice as CallThen>::Then::NAME,
        "bluetooth.operation"
    );
}

#[test]
fn the_socket_is_that_of_the_bluetooth_daemon() {
    assert_eq!(BtDaemon::SOCKET, "bt-daemon");
    assert_eq!(BtDaemon::OPENING.name.as_str(), "bt-api");
}

/// A PIN gets into no log by way of `{:?}`, and across the socket all the same.
#[test]
fn a_number_of_a_pairing_is_sent_and_not_shown() {
    let answer = PairingAnswer {
        request_id: "pairing-1".into(),
        accept: true,
        value: Some(Secret::new("083491".into())),
    };
    let prompt = Prompt {
        request_id: "pairing-1".into(),
        device_key: "device-1".into(),
        asks: Asks::Confirmation {
            number: Secret::new("083491".into()),
        },
        timeout_ms: None,
    };
    for shown in [format!("{answer:?}"), format!("{prompt:?}")] {
        assert!(!shown.contains("083491"), "{shown}");
    }
    let prompts = Prompts {
        open: vec![prompt.into()],
        ended: vec![],
    };
    let sent = PairingPrompts::write_state(&prompts).unwrap();
    let shelllist_daemon_core::socket::Event::State(read) =
        PairingPrompts::read_event(&sent).unwrap()
    else {
        panic!("no state");
    };
    let Asks::Confirmation { number } = &read.open[0].asks else {
        panic!("another question");
    };
    assert_eq!(number.reveal_secret(), "083491");
}

/// One byte decides, and whoever asked is told which of the two it was.
#[test]
fn an_answer_may_be_as_large_as_its_limit_and_not_a_byte_larger() {
    let most = GetSnapshot::MOST_ANSWER as usize;
    // With a long name already, so that the length of its length does not change.
    let answer = |name: usize| {
        let mut snapshot = examples::snapshot();
        snapshot.devices[0].identity.name = "a".repeat(name);
        let mut state = examples::bluetooth();
        state.seen = Seen::There(snapshot.into());
        Ok(state)
    };
    let begun = most - 64 * 1024;
    let rest = most - GetSnapshot::write_answer(&answer(begun)).unwrap().length() as usize;

    let largest = GetSnapshot::write_answer(&answer(begun + rest)).unwrap();
    assert_eq!(largest.length() as usize, most);
    assert_eq!(
        GetSnapshot::read_answer(&largest).unwrap(),
        answer(begun + rest)
    );

    let error = GetSnapshot::write_answer(&answer(begun + rest + 1)).unwrap_err();
    assert_eq!(error, CannotWrite::TooLarge);
    assert_eq!(
        GetSnapshot::read_answer(&lost(error)).unwrap(),
        Err(Refused::Unknown(Unknown::TooLarge))
    );
}

/// Every list as long and every text in it as large as the daemon lets them be.
#[test]
fn the_longest_lists_are_far_below_the_limit() {
    /// As many operations as one caller may have at once.
    const ACTIVE: usize = MOST_OPERATIONS;
    let key = || "k".repeat(MOST_KEY_BYTES);
    let mut all = examples::requests();
    let operation = |it: &Operation| Operation {
        device_key: key(),
        ..it.clone()
    };
    all.operations.active = vec![operation(&all.operations.active[0]); ACTIVE];
    all.operations.recent = vec![operation(&all.operations.recent[0]); MAX_ENDED_OPERATIONS];
    let stopped = examples::scans_stopped();
    let scan = |it: &Scan| Scan {
        adapter_key: Some(key()),
        ..it.clone()
    };
    all.scans = vec![scan(&stopped.scans[0]); MOST_SEARCHES + MOST_ENDED];
    for file in &mut all.files {
        file.device_key = key();
        file.device_name = Some("n".repeat(MOST_NAME_BYTES));
        // As long as a file system has them.
        file.file_name = "f".repeat(255);
    }
    all.files = vec![all.files[0].clone(); MOST_SENT + MOST_COMING + MOST_ENDED];
    all.pairing.open = vec![all.pairing.open[0].clone(); ACTIVE];
    all.pairing.ended = vec![all.pairing.ended[0].clone(); MOST_ENDED];
    let scans = all.scans[..MOST_SEARCHES_OF_ONE].to_vec();
    let most = GetRequests::MOST_ANSWER;
    let length = GetRequests::write_answer(&Ok(all)).unwrap().length();
    assert!(length < most / 4, "{length} of {most}");

    // With as many devices as nobody has. They are there once.
    let mut stopped = stopped;
    stopped.scans = scans;
    let after = std::sync::Arc::make_mut(stopped.after.as_mut().unwrap());
    after.devices = vec![examples::device(); 500];
    let most = StopScan::MOST_ANSWER;
    let length = StopScan::write_answer(&Ok(stopped)).unwrap().length();
    assert!(length < most / 4, "{length} of {most}");
}

/// What a person decides is asked for in so many words, and never by leaving it out.
#[test]
fn nothing_is_trusted_by_saying_nothing() {
    let DeviceOperation::Connect { trust, .. } = DeviceOperation::CONNECT else {
        panic!("not a connection");
    };
    assert!(!trust);
    assert_eq!(
        ManagementPolicy::default().launch_state,
        LaunchState::Remember
    );
}
