//! No refusal repeats a secret, whatever was sent in its place. See `src/quiet.rs`.
use nm_api::{
    API, WireError, events,
    fixtures::frozen,
    methods::{self, Request},
    model::EnterpriseAuth,
    params::{
        ConnectTargetParams, HotspotStartParams, QrConnectParams, QrPayloadParams,
        SecretProvideParams,
    },
    read_result,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use shelllist_daemon_core::CallError;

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
            let named = field.is_empty() || refusal.contains(&format!("`{field}`"));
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

    let update = json!({"operation": "update", "path": PATH,
        "settings": {"password": "", "secrets": {"psk": ""}}});
    for (place, field) in [
        ("", ""),
        ("/settings", ""),
        ("/settings/password", "password"),
        ("/settings/secrets", "secrets"),
        ("/settings/secrets/psk", "secrets"),
    ] {
        refuse("wifi.profile.operation", &update, place, field);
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

/// Makes a list of every text with the made-up passphrase of the frozen messages.
fn enlist(value: &mut Value) {
    match value {
        Value::Object(map) => map.values_mut().for_each(enlist),
        Value::Array(list) => list.iter_mut().for_each(enlist),
        Value::String(text) if text.contains("ex4mple7pa5s") => *value = json!([text]),
        _ => {}
    }
}

/// A caller that cannot read a reply says why, perhaps in a log. The reply has the secret.
#[test]
fn nor_does_a_caller_repeat_one_that_it_cannot_read() {
    let mut seen = 0;
    for (name, text) in frozen() {
        if !text.contains("ex4mple7pa5s") {
            continue;
        }
        let mut reply: Value = serde_json::from_str(text).unwrap();
        enlist(&mut reply);
        let text = reply.to_string();
        let method = name.split(' ').nth(1).unwrap();
        let read = match method {
            _ if name.starts_with("event ") => events::Event::parse(&text).map(drop),
            "hotspot.status" => read_result::<methods::HotspotStatus>(API, &text).map(drop),
            "wifi.qr.render" => read_result::<methods::WifiQrRender>(API, &text).map(drop),
            "wifi.profile.operation" => {
                read_result::<methods::WifiProfileOperation>(API, &text).map(drop)
            }
            _ => panic!("{name}"),
        };
        let error = read.expect_err(name);
        assert!(matches!(error, WireError::Json(_)), "{name}: {error:?}");
        assert!(
            !error.to_string().contains("ex4mple7pa5s"),
            "{name}: {error}"
        );
        seen += 1;
    }
    assert!(seen > 0);
}
