//! No refusal repeats a secret, whatever was sent in its place. See `src/quiet.rs`.
use nm_api::{
    fixtures::frozen,
    methods::Request,
    model::{
        EnterpriseAuth, HotspotShare, HotspotStartResult, ProfileEnterpriseUpdate,
        WifiProfileSecret, WifiSharePayload,
    },
    params::{
        ConnectTargetParams, HotspotStartParams, QrConnectParams, QrPayloadParams,
        SecretProvideParams,
    },
    replies::QrImage,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use shelllist_daemon_core::CallError;
use std::fmt::Debug;

/// Something of every kind that JSON has. `null` is the one whose text may be said.
fn values() -> [Value; 9] {
    [
        json!("sesame"),
        json!(r#"{"password":"sesame"}"#),
        json!(90_210_733),
        json!(-90_210_733),
        json!(90_210.733),
        json!(true),
        json!(["sesame"]),
        json!({"a": "sesame"}),
        Value::Null,
    ]
}

/// The refusals of these parameters, read in both ways. None if they are accepted.
fn refusals(method: &str, params: &Value) -> Vec<String> {
    let read = [
        Request::decode(method, params.clone()),
        Request::decode_text(method, &params.to_string()),
    ];
    let refusals = read.into_iter().filter_map(|read| match read {
        Ok(_) => None,
        Err(CallError::Params(error)) => Some(error.to_string()),
        Err(error) => panic!("{method}: {error:?}"),
    });
    refusals.collect()
}

fn silent(refusal: &str, about: &str) {
    for sent in ["sesame", "90210", "true"] {
        assert!(!refusal.contains(sent), "{about}: {refusal}");
    }
}

/// Puts each of [`values`] at this place, and wants most of them refused, by the name of
/// `field` if there is one.
fn refuse(method: &str, params: &Value, place: &str, field: &str) {
    let mut refused = 0;
    // An operation as a list begins with its name, which is no secret and is quoted.
    let operation = method == "wifi.profile.operation" && place.is_empty();
    for value in values() {
        if operation && value.is_array() {
            continue;
        }
        let mut params = params.clone();
        *params.pointer_mut(place).expect(place) = value.clone();
        for refusal in refusals(method, &params) {
            refused += 1;
            silent(&refusal, &format!("{method} {place} {value}"));
            let named = field.is_empty()
                || refusal.contains(&format!("`{field}`"))
                || refusal.starts_with("unknown field, ");
            assert!(named, "{method} {place} {value}: {refusal}");
        }
    }
    assert!(refused >= 10, "{method} {place}: only {refused} refused");
}

const PATH: &str = "/org/freedesktop/NetworkManager/Settings/1";

fn login() -> Value {
    // Each field of the login has a value here, a new one too.
    let mut login = json!(EnterpriseAuth::default());
    assert!(
        login
            .as_object()
            .unwrap()
            .contains_key("private_key_password")
    );
    login["password"] = json!("synthetic");
    login
}

#[test]
fn no_refusal_repeats_a_secret() {
    for method in ["wifi.qr.parse", "wifi.qr.render", "wifi.qr.connect"] {
        refuse(method, &json!({"payload": ""}), "", "");
        refuse(method, &json!({"payload": ""}), "/payload", "payload");
    }
    let hotspot = json!({"passphrase": null});
    refuse("hotspot.start", &hotspot, "", "");
    refuse("hotspot.start", &hotspot, "/passphrase", "passphrase");
    let answer = json!({"request_id": "a", "password": "", "values": {"psk": ""}});
    for (place, field) in [
        ("", ""),
        ("/password", "password"),
        ("/values", "values"),
        ("/values/psk", "values"),
    ] {
        refuse("wifi.secret.provide", &answer, place, field);
    }

    let key = json!({"key": "ssid-hex:61", "password": "", "enterprise": login()});
    let target = json!({"target": {"ssid": "a", "enterprise": login()}});
    let forget = json!({"operation": "forget", "target": {"ssid": "a", "enterprise": login()}});
    refuse("wifi.connectTarget", &key, "", "");
    refuse("wifi.connectTarget", &key, "/password", "password");
    refuse("wifi.connectTarget", &key, "/enterprise", "enterprise");
    for (method, params) in [
        ("wifi.connectTarget", &target),
        ("wifi.profile.operation", &forget),
    ] {
        refuse(method, params, "/target", "");
        refuse(method, params, "/target/enterprise", "enterprise");
    }
    for field in login().as_object().unwrap().keys() {
        let place = format!("/enterprise/{field}");
        refuse("wifi.connectTarget", &key, &place, field);
        let place = format!("/target{place}");
        refuse("wifi.connectTarget", &target, &place, field);
        refuse("wifi.profile.operation", &forget, &place, field);
    }

    let login = json!(ProfileEnterpriseUpdate::default());
    let update = json!({"operation": "update", "path": PATH,
        "settings": {"password": "", "secrets": {"psk": ""}, "advanced": {"enterprise": login}}});
    for (place, field) in [
        ("", ""),
        ("/settings", ""),
        ("/settings/password", "password"),
        ("/settings/secrets", "secrets"),
        ("/settings/secrets/psk", "secrets"),
        ("/settings/advanced", ""),
        ("/settings/advanced/enterprise", "enterprise"),
    ] {
        refuse("wifi.profile.operation", &update, place, field);
    }
    for field in login.as_object().unwrap().keys() {
        let place = format!("/settings/advanced/enterprise/{field}");
        refuse("wifi.profile.operation", &update, &place, field);
    }
}

/// A name and its value can be swapped, so the name of a field that there is not is not said.
#[test]
fn no_refusal_repeats_the_name_of_an_unknown_field() {
    let update = json!({"operation": "update", "path": PATH,
        "settings": {"advanced": {"enterprise": {}}}});
    let target = json!({"target": {"ssid": "a"}});
    for (method, params, place, said) in [
        ("wifi.qr.parse", json!({}), "", "expected `payload`"),
        ("wifi.qr.render", json!({}), "", "expected `payload`"),
        (
            "wifi.qr.connect",
            json!({}),
            "",
            "expected one of `payload`, `remember`, `ifname`",
        ),
        (
            "hotspot.start",
            json!({}),
            "",
            "expected one of `ssid`, `passphrase`, ",
        ),
        (
            "wifi.secret.provide",
            json!({}),
            "",
            "expected one of `request_id`, ",
        ),
        (
            "wifi.connectTarget",
            json!({}),
            "",
            "expected one of `remember`, ",
        ),
        (
            "wifi.connectTarget",
            target,
            "/target",
            "expected one of `ssid`, ",
        ),
        (
            "wifi.profile.operation",
            json!({"operation": "details"}),
            "",
            "expected `path`",
        ),
        (
            "wifi.profile.operation",
            update.clone(),
            "",
            "expected `path` or `settings`",
        ),
        (
            "wifi.profile.operation",
            update.clone(),
            "/settings",
            "expected one of ",
        ),
        (
            "wifi.profile.operation",
            update.clone(),
            "/settings/advanced",
            "expected one of ",
        ),
        (
            "wifi.profile.operation",
            update,
            "/settings/advanced/enterprise",
            "expected one of ",
        ),
    ] {
        let mut params = params;
        params.pointer_mut(place).expect(place)["sesame"] = json!("password");
        let refusals = refusals(method, &params);
        assert_eq!(refusals.len(), 2, "{method} {place}");
        for refusal in refusals {
            silent(&refusal, &format!("{method} {place}"));
            let said = format!("unknown field, {said}");
            assert!(refusal.contains(&said), "{method} {place}: {refusal}");
            let inner = place.rsplit_once("/").map_or("", |(_, name)| name);
            let named = inner != "enterprise" || refusal.starts_with("`enterprise`: ");
            assert!(named, "{method} {place}: {refusal}");
        }
    }
}

/// The same for a type of somebody else's, which refuses what it does not know.
#[test]
fn nor_does_what_is_read_quietly() {
    #[derive(Debug, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Login {
        #[serde(rename = "password")]
        _password: String,
    }
    let error = nm_api::read_quietly::<Login>(r#"{"sesame":"password"}"#, &[]).unwrap_err();
    let expected = "unknown field, expected `password` at line 1 column 9";
    assert_eq!(error.to_string(), expected);
}

/// These are no secrets, but they tell who somebody is and which machine it is, and a refusal
/// may end in a report of a bug.
#[test]
fn no_refusal_repeats_who_somebody_is() {
    let key = json!({"key": "ssid-hex:61", "enterprise_identity": null});
    let field = "enterprise_identity";
    refuse("wifi.connectTarget", &key, "/enterprise_identity", field);
    for field in [
        "mac_address",
        "cloned_mac_address",
        "permissions",
        "ipv4_dhcp_client_id",
        "ipv4_dhcp_hostname",
    ] {
        let update = json!({"operation": "update", "path": PATH,
            "settings": {"advanced": {field: null}}});
        let place = format!("/settings/advanced/{field}");
        refuse("wifi.profile.operation", &update, &place, field);
    }
}

/// A list names no fields. A secret that is one place off meets another type, so nothing in
/// a list is repeated.
#[test]
fn no_refusal_repeats_an_item_of_a_list() {
    fn each<T: Serialize + DeserializeOwned>(method: &str, params: Value) {
        let params = json!(serde_json::from_value::<T>(params).unwrap());
        let list: Vec<Value> = params.as_object().unwrap().values().cloned().collect();
        assert_eq!(refusals(method, &json!(list)), [""; 0], "{method}");
        for place in 0..list.len() {
            for value in values() {
                let mut list = list.clone();
                list[place] = value.clone();
                for refusal in refusals(method, &json!(list)) {
                    silent(&refusal, &format!("{method} {place} {value}"));
                }
            }
        }
    }
    each::<QrPayloadParams>("wifi.qr.parse", json!({"payload": ""}));
    each::<QrConnectParams>("wifi.qr.connect", json!({"payload": ""}));
    each::<HotspotStartParams>("hotspot.start", json!({}));
    each::<SecretProvideParams>("wifi.secret.provide", json!({"request_id": "a"}));
    each::<ConnectTargetParams>("wifi.connectTarget", json!({"remember": false}));
}

/// What is no secret is still quoted, as it always was.
#[test]
fn a_refusal_still_quotes_what_is_no_secret() {
    for (method, params, refusal) in [
        (
            "hotspot.start",
            r#"{"channel":"36"}"#,
            r#"invalid type: string "36", expected u32 at line 1 column 15"#,
        ),
        (
            "wifi.connectTarget",
            r#"{"key":"ssid-hex:61","wep_key_type":"word"}"#,
            "unknown variant `word`, expected `key` or `phrase` at line 1 column 42",
        ),
        (
            "wifi.secret.provide",
            r#"{"request_id":7}"#,
            "invalid type: integer `7`, expected a string at line 1 column 15",
        ),
        (
            "wifi.profile.operation",
            r#"{"operation":"set-casting","path":"/a","enabled":"on"}"#,
            r#"invalid type: string "on", expected a boolean"#,
        ),
    ] {
        let Err(CallError::Params(error)) = Request::decode_text(method, params) else {
            panic!("{method}");
        };
        assert_eq!(error.to_string(), refusal);
    }
}

#[test]
fn a_refusal_names_the_field_and_the_line() {
    let text =
        "{\"key\": \"ssid-hex:61\",\n \"enterprise\": {\"eap\": [\"peap\"],\n  \"pin\": 1234}}";
    let Err(CallError::Params(error)) = Request::decode_text("wifi.connectTarget", text) else {
        panic!("accepted");
    };
    assert_eq!(
        error.to_string(),
        "`enterprise`: `pin`: invalid type: integer, expected a string at line 3 column 13"
    );
}

/// Reads the object at this place of a frozen message as its type, with each of [`values`] in
/// the place of the object and of each of its fields.
fn unreadable<T: DeserializeOwned + Debug>(name: &str, place: &str) {
    let (_, text) = frozen().find(|(it, _)| *it == name).expect(name);
    let message: Value = serde_json::from_str(text).unwrap();
    let object = message.pointer(place).expect(place);
    let read = |object: &Value| serde_json::from_str::<T>(&object.to_string());
    read(object).expect("a message that can be read");

    let mut places = vec![(String::new(), "")];
    let fields = object.as_object().unwrap().keys();
    places.extend(fields.map(|field| (format!("/{field}"), field.as_str())));
    for (place, field) in places {
        let mut refused = 0;
        for value in values() {
            let mut object = object.clone();
            *object.pointer_mut(&place).unwrap() = value.clone();
            match read(&object) {
                Ok(read) => silent(&format!("{read:?}"), &format!("{name} {place} {value}")),
                Err(error) => {
                    refused += 1;
                    let error = error.to_string();
                    silent(&error, &format!("{name} {place} {value}"));
                    // An object with other fields is of the right kind.
                    let named = field.is_empty()
                        || error.contains(&format!("`{field}`"))
                        || error.starts_with("missing field ");
                    assert!(named, "{name} {place} {value}: {error}");
                }
            }
        }
        assert!(refused >= 4, "{name} {place}: only {refused} refused");
    }
}

/// A caller that cannot read a reply says why, perhaps in a log. The reply has the secret.
/// Each type is read by itself: of what `ProfileReply` reads, no error says anything.
#[test]
fn nor_does_a_caller_repeat_one_that_it_cannot_read() {
    let hotspot = "event hotspot succeeded fixture hotspot.stream";
    unreadable::<HotspotStartResult>(hotspot, "/data/result");
    unreadable::<HotspotShare>(hotspot, "/data/result/hotspot/share");
    unreadable::<QrImage>(
        "reply wifi.qr.render fixture wifi-qr.render",
        "/data/result",
    );
    let share = "reply wifi.profile.operation fixture wifi-profile.share";
    unreadable::<WifiSharePayload>(share, "/data/result");
    let reveal = "reply wifi.profile.operation fixture wifi-profile.reveal-secret";
    unreadable::<WifiProfileSecret>(reveal, "/data/result");
}
