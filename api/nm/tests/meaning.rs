//! What the types say beyond their fields.
use nm_api::{
    NmDaemon,
    events::{Attempt, ConnectStep, SecretEvent},
    examples,
    model::{EnterpriseAuth, Security, WepKeyType, WifiBand, WifiProfileUpdate},
    network::{self, StartHotspot},
    operations,
    params::{
        ConnectTargetParams, HotspotStartParams, LogLevel, ProfileOperationParams, QrConnectParams,
    },
    replies::{ProfileReply, StatusReading},
    wifi::{self, ConnectQr, ConnectTarget, Networks, ProvideSecret, Secrets},
};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    api::{Call, CallThen, Daemon, Watch, lost},
    socket::{CannotWrite, Refused, Secret, Unknown},
};

/// What may be dropped when the caller goes away, and what goes on.
#[test]
fn every_method_says_what_it_does() {
    use ExecutionMode::{Effect, Operation, Read};
    let said = |name: &str, policy: Option<MethodPolicy>, begins: bool| {
        let policy = policy.unwrap_or_else(|| panic!("{name}"));
        assert_eq!(policy.execution == Operation, begins, "{name}");
        // Names of networks, addresses and where somebody is.
        let reads = policy.execution == Read;
        assert_eq!(
            policy.sensitivity == Sensitivity::SensitiveRead,
            reads,
            "{name}"
        );
        (name.to_owned(), policy.execution)
    };
    let mut modes = Vec::new();
    modes.extend(
        wifi::Method::ALL
            .iter()
            .map(|it| said(it.name(), it.policy(), it.then().is_some())),
    );
    modes.extend(
        network::Method::ALL
            .iter()
            .map(|it| said(it.name(), it.policy(), it.then().is_some())),
    );
    modes.extend(
        operations::Method::ALL
            .iter()
            .map(|it| said(it.name(), it.policy(), false)),
    );
    assert_eq!(modes.len(), 40);

    let effects: Vec<&str> = modes
        .iter()
        .filter(|(_, mode)| *mode == Effect)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        effects,
        [
            "wifi.setEnabled",
            "wifi.disconnect",
            "wifi.profile.operation",
            "wifi.secret.provide",
            "radio.setWwanEnabled",
            "radio.setAirplaneMode",
            "network.portalPrepare",
            "network.portalClaim",
            "network.portalComplete",
            "network.activateProfile",
            "network.deactivate",
            "hotspot.stop",
            "vpn.disconnect",
            "operation.cancel",
        ]
    );
}

#[test]
fn what_becomes_of_an_operation_follows_its_answer() {
    assert_eq!(<ConnectTarget as CallThen>::Then::NAME, "wifi.connect");
    assert_eq!(<ConnectQr as CallThen>::Then::NAME, "wifi.connect");
    assert_eq!(<StartHotspot as CallThen>::Then::NAME, "hotspot");
}

#[test]
fn the_socket_is_that_of_the_network_daemon() {
    assert_eq!(NmDaemon::SOCKET, "nm-daemon");
    assert_eq!(NmDaemon::OPENING.name.as_str(), "nm-api");
}

const MADE_UP: &str = "made-up-passphrase";

fn secret() -> Option<Secret<String>> {
    Some(Secret::new(MADE_UP.into()))
}

/// Parameters, results and states with one in it. They go to logs and into panics.
#[test]
fn no_secret_is_printed() {
    let update = WifiProfileUpdate {
        password: secret(),
        secrets: [("psk".to_owned(), Secret::new(MADE_UP.into()))].into(),
        ..WifiProfileUpdate::default()
    };
    let printed = [
        format!(
            "{:?}",
            ConnectTargetParams {
                password: secret(),
                private_key_password: secret(),
                pin: secret(),
                ..ConnectTargetParams::default()
            }
        ),
        format!(
            "{:?}",
            HotspotStartParams {
                passphrase: secret(),
                ..HotspotStartParams::default()
            }
        ),
        format!(
            "{:?}",
            ProfileOperationParams::Update {
                path: examples::profile_path(),
                settings: Box::new(update),
            }
        ),
        format!("{:?}", examples::qr_payload()),
        format!(
            "{:?}",
            QrConnectParams {
                payload: examples::qr_payload().payload,
                remember: None,
                ifname: None,
            }
        ),
        format!("{:?}", examples::answer_to_prompt()),
        format!("{:?}", examples::shared_profile()),
        format!("{:?}", examples::hotspot()),
        format!("{:?}", examples::hotspot_started()),
    ];
    for text in printed {
        assert!(!text.contains(MADE_UP), "{text}");
    }
    // Who somebody is is no secret, and still nothing for a log.
    let login = EnterpriseAuth {
        identity: Some("somebody@example.org".into()),
        ..EnterpriseAuth::default()
    };
    assert_eq!(format!("{login:?}"), "EnterpriseAuth { .. }");
}

/// It is still what was sent on the other side.
#[test]
fn a_secret_crosses_the_socket() {
    let sent = ProvideSecret::write_params(&examples::answer_to_prompt()).unwrap();
    let read = ProvideSecret::read_params(&sent).unwrap();
    assert_eq!(read.values["psk"].reveal_secret(), MADE_UP);
    assert!(read.save && !read.cancel && read.password.is_none());
}

/// Two outcomes that a caller must not read as one: try again, or ask the person first.
#[test]
fn a_connect_that_failed_says_what_to_ask() {
    let ConnectStep::Failed(failed) = examples::not_connected().step else {
        panic!("an example that failed");
    };
    assert!(matches!(failed.attempt, Attempt::NotTried { .. }));
    let prompt = failed.recovery_prompt().unwrap();
    assert!(prompt.required_fields.iter().any(|it| it == "password"));
    assert!(
        ConnectStep::Cancelled { timed_out: false }.is_over() && !ConnectStep::Accepted.is_over()
    );
}

/// No Wi-Fi is not the same as not knowing.
#[test]
fn a_status_can_be_unavailable() {
    let mut observed = examples::observed();
    assert!(observed.status().is_some_and(|it| it.active));
    observed.what = StatusReading::Unavailable;
    assert!(observed.status().is_none());
    assert_eq!(observed.at.revision, 7);
}

/// A watch of the prompts begins with what is open, and that is how a caller that missed
/// something learns which to close.
#[test]
fn a_watch_of_the_prompts_begins_with_those_that_are_open() {
    let begun = SecretEvent::Watching {
        open: vec![examples::prompt()],
    };
    let sent = Secrets::write_state(&begun).unwrap();
    let read = Secrets::read_event(&sent).unwrap();
    assert_eq!(read, shelllist_daemon_core::socket::Event::State(begun));
}

/// They stand in the files of the daemon, in its log and on its command line.
#[test]
fn a_word_can_be_read_again() {
    for level in LogLevel::ALL {
        assert_eq!(LogLevel::parse(level.as_str()), Some(*level));
    }
    assert_eq!(WepKeyType::parse("phrase"), Some(WepKeyType::Phrase));
    assert_eq!(WepKeyType::parse("Phrase"), None);
    assert_eq!(Security::Wpa2Or3.to_string(), "WPA2/3");
    assert!(WifiBand::Auto < WifiBand::Ghz2_4);
}

#[test]
fn a_shared_profile_has_its_code_and_its_password() {
    let ProfileReply::Share(share) = examples::shared_profile() else {
        panic!("an example that is shared");
    };
    assert_eq!(share.password.unwrap().reveal_secret(), MADE_UP);
    assert!(share.qr_payload.unwrap().reveal_secret().contains(MADE_UP));
}

/// One byte decides, and whoever asked is told which of the two it was.
#[test]
fn an_answer_may_be_as_large_as_its_limit_and_not_a_byte_larger() {
    let most = Networks::MOST_ANSWER as usize;
    // With a long name already, so that the length of its length does not change.
    let reply = |name: usize| {
        let mut reply = examples::networks();
        reply.networks[0].access_point.mode = "a".repeat(name);
        Ok(reply)
    };
    let begun = most - 64 * 1024;
    let rest = most - Networks::write_answer(&reply(begun)).unwrap().length() as usize;

    let largest = Networks::write_answer(&reply(begun + rest)).unwrap();
    assert_eq!(largest.length() as usize, most);
    assert_eq!(
        Networks::read_answer(&largest).unwrap(),
        reply(begun + rest)
    );

    let error = Networks::write_answer(&reply(begun + rest + 1)).unwrap_err();
    assert_eq!(error, CannotWrite::TooLarge);
    assert_eq!(
        Networks::read_answer(&lost(error)).unwrap(),
        Err(Refused::Unknown(Unknown::TooLarge))
    );
}

/// As many networks as no radio sees, each with more access points and profiles than it has.
#[test]
fn the_longest_list_of_networks_is_far_below_its_limit() {
    let mut network = examples::network();
    network.access_points = vec![examples::access_point(); 16];
    network.profiles = vec![examples::saved(); 16];
    let mut reply = examples::networks();
    reply.networks = vec![network; 500];
    let length = Networks::write_answer(&Ok(reply)).unwrap().length();
    assert!(length < Networks::MOST_ANSWER / 2, "{length}");
}
