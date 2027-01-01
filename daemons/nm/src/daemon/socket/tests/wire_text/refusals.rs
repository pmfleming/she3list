//! What a caller hears that asks wrongly. The parameters are sent as text over D-Bus:
//! a line on the socket is JSON as a whole, so broken or missing parameters are only
//! possible there, and the daemon reads both the same way.
use super::{Context, Duration, PROFILE, Result, Rig, Sent, Value, call, json, steady};
use crate::error::{DomainError, ErrorCode, ErrorOperation, ErrorReport, ErrorSource};
use crate::protocol::Method;

/// Sent to every method. The first ones are accepted by some of them.
const TEXTS: &[(&str, &str)] = &[
    ("empty text", ""),
    ("blank text", " \n\t"),
    ("no fields", "{}"),
    ("list", "[]"),
    ("longer list", "[1, 2, 3, 4, 5, 6, 7, 8, 9]"),
    ("null", "null"),
    ("number", "7"),
    ("unknown field", r#"{"no_such_field":1}"#),
    ("cut off", "{"),
    ("broken", "{\"a\": 1,\n  \"b\" oops}"),
    ("more after it", "{} {}"),
    ("words", "please"),
];

/// Wrong in a way that only one method can be asked.
const WRONG: &[(&str, &str, &str)] = &[
    ("wifi.setEnabled", "wrong type", r#"{"enabled":"yes"}"#),
    (
        "wifi.setEnabled",
        "broken on the second line",
        "{\"enabled\": true,\n  oops}",
    ),
    (
        "wifi.connectTarget",
        "broken on the third line",
        "{\"key\": \"ssid-hex:61\",\n\n \"password\" 1}",
    ),
    (
        "wifi.setEnabled",
        "twice",
        r#"{"enabled":true,"enabled":true}"#,
    ),
    ("radio.setWwanEnabled", "wrong type", r#"{"enabled":1}"#),
    ("radio.setAirplaneMode", "wrong type", r#"{"enabled":null}"#),
    (
        "network.portalPrepare",
        "unknown value",
        r#"{"mode":"later"}"#,
    ),
    (
        "network.portalPrepare",
        "wrong type",
        r#"{"mode":"manual","fallback":"no"}"#,
    ),
    ("network.portalClaim", "wrong type", r#"{"launch_id":7}"#),
    (
        "network.portalComplete",
        "missing field",
        r#"{"launch_id":"a"}"#,
    ),
    (
        "network.portalComplete",
        "unknown value",
        r#"{"launch_id":"a","outcome":"maybe"}"#,
    ),
    ("network.activateProfile", "wrong type", r#"{"uuid":7}"#),
    (
        "network.activateProfile",
        "blank",
        r#"{"uuid":" ","path":""}"#,
    ),
    ("network.deactivate", "wrong type", r#"{"path":{}}"#),
    (
        "network.statistics.watch",
        "wrong type",
        r#"{"interval_ms":-1}"#,
    ),
    (
        "network.statistics.watch",
        "too often",
        r#"{"interval_ms":199}"#,
    ),
    (
        "network.statistics.watch",
        "too seldom",
        r#"{"interval_ms":60001}"#,
    ),
    (
        "network.statistics.watch",
        "unknown device",
        r#"{"device":"missing0"}"#,
    ),
    ("hotspot.start", "unknown security", r#"{"security":"wep"}"#),
    ("hotspot.start", "unknown band", r#"{"band":"5 GHz"}"#),
    ("hotspot.start", "wrong type", r#"{"channel":"36"}"#),
    (
        "hotspot.start",
        "passphrase of the wrong type",
        r#"{"passphrase":["synthetic"]}"#,
    ),
    (
        "vpn.connect",
        "wrong type",
        r#"{"uuid":"a","timeout":"soon"}"#,
    ),
    ("vpn.connect", "no time", r#"{"uuid":"a","timeout":0}"#),
    ("vpn.connect", "too long", r#"{"uuid":"a","timeout":301}"#),
    ("vpn.disconnect", "wrong type", r#"{"uuid":false}"#),
    ("vpn.disconnect", "unknown", r#"{"uuid":"missing"}"#),
    ("wifi.qr.parse", "wrong type", r#"{"payload":["WIFI:"]}"#),
    ("wifi.qr.parse", "not a code", r#"{"payload":"not a code"}"#),
    (
        "wifi.qr.parse",
        "no name",
        r#"{"payload":"WIFI:T:WPA;P:synthetic;;"}"#,
    ),
    (
        "wifi.qr.parse",
        "enterprise",
        r#"{"payload":"WIFI:T:WPA2-EAP;S:Example;P:synthetic;;"}"#,
    ),
    (
        "wifi.qr.parse",
        "unknown kind",
        r#"{"payload":"WIFI:T:WPA9;S:Example;P:synthetic;;"}"#,
    ),
    (
        "wifi.qr.parse",
        "short password",
        r#"{"payload":"WIFI:T:WPA;S:Example;P:short;;"}"#,
    ),
    (
        "wifi.qr.parse",
        "no password",
        r#"{"payload":"WIFI:T:WPA;S:Example;;"}"#,
    ),
    (
        "wifi.qr.render",
        "not a code",
        r#"{"payload":"not a code"}"#,
    ),
    (
        "wifi.qr.connect",
        "not a code",
        r#"{"payload":"not a code"}"#,
    ),
    (
        "wifi.qr.connect",
        "bad interface",
        r#"{"payload":"WIFI:T:nopass;S:Guest;;","ifname":"has space"}"#,
    ),
    ("wifi.networks", "wrong type", r#"{"cached":"yes"}"#),
    ("wifi.networks", "negative", r#"{"refresh_timeout":-1}"#),
    (
        "wifi.networks",
        "both",
        r#"{"cached":true,"refresh_cache":true,"refresh_timeout":0}"#,
    ),
    (
        "wifi.networks",
        "too long",
        r#"{"refresh_timeout":18446744073709551615}"#,
    ),
    ("wifi.band.status", "bad path", r#"{"path":"not a path"}"#),
    ("wifi.band.status", "unknown", r#"{"path":"/missing"}"#),
    ("wifi.band.set", "missing field", r#"{"path":"/a"}"#),
    (
        "wifi.band.set",
        "unknown value",
        r#"{"path":"/a","band":"7"}"#,
    ),
    ("wifi.scan", "wrong type", r#"{"timeout":"soon"}"#),
    ("wifi.scan", "fraction", r#"{"timeout":1.5}"#),
    ("wifi.scan", "no time", r#"{"timeout":0}"#),
    (
        "wifi.scan",
        "too long",
        r#"{"timeout":18446744073709551615}"#,
    ),
    ("wifi.scan", "bad interface", r#"{"ifname":"a/b"}"#),
    (
        "wifi.scan",
        "long interface",
        r#"{"ifname":"sixteen-letters-"}"#,
    ),
    ("wifi.scan", "bad name", r#"{"ssids":[""]}"#),
    (
        "wifi.scan",
        "both spellings",
        r#"{"ssid":["a"],"ssids":["b"]}"#,
    ),
    (
        "wifi.connectTarget",
        "both",
        r#"{"key":"ssid-hex:61","target":{"ssid":"a"}}"#,
    ),
    ("wifi.connectTarget", "bad key", r#"{"key":"nothing"}"#),
    ("wifi.connectTarget", "odd key", r#"{"key":"ssid-hex:616"}"#),
    (
        "wifi.connectTarget",
        "unknown key type",
        r#"{"key":"ssid-hex:61","wep_key_type":"word"}"#,
    ),
    (
        "wifi.connectTarget",
        "password of the wrong type",
        r#"{"key":"ssid-hex:61","password":12345678}"#,
    ),
    ("wifi.connectTarget", "no name", r#"{"target":{}}"#),
    (
        "wifi.connectTarget",
        "empty name",
        r#"{"target":{"ssid":""}}"#,
    ),
    (
        "wifi.connectTarget",
        "other name",
        r#"{"target":{"ssid":"a","ssid_bytes":[98]}}"#,
    ),
    (
        "wifi.connectTarget",
        "bad address",
        r#"{"target":{"ssid":"a","bssid":"02:00"}}"#,
    ),
    (
        "wifi.connectTarget",
        "bad path",
        r#"{"target":{"ssid":"a","ap_path":"no/slash"}}"#,
    ),
    (
        "wifi.connectTarget",
        "path that ends in a slash",
        r#"{"target":{"ssid":"a","device_path":"/a/"}}"#,
    ),
    (
        "wifi.connectTarget",
        "empty path",
        r#"{"target":{"ssid":"a","ap_path":""}}"#,
    ),
    (
        "wifi.connectTarget",
        "path with two slashes",
        r#"{"target":{"ssid":"a","ap_path":"/a//b"}}"#,
    ),
    (
        "wifi.connectTarget",
        "path with a dash",
        r#"{"target":{"ssid":"a","ap_path":"/a-b"}}"#,
    ),
    (
        "wifi.connectTarget",
        "unknown field in the target",
        r#"{"target":{"ssid":"a","bssids":[]}}"#,
    ),
    (
        "wifi.connectTarget",
        "address as a hidden name",
        r#"{"target":{"ssid":"02:00:00:00:00:01","hidden":true}}"#,
    ),
    (
        "wifi.connectTarget",
        "wrong type in the login",
        r#"{"key":"ssid-hex:61","enterprise":{"eap":"peap"}}"#,
    ),
    (
        "wifi.profile.operation",
        "unknown value",
        r#"{"operation":"rename","path":"/a"}"#,
    ),
    (
        "wifi.profile.operation",
        "operation of the wrong type",
        r#"{"operation":1}"#,
    ),
    (
        "wifi.profile.operation",
        "missing path",
        r#"{"operation":"details"}"#,
    ),
    (
        "wifi.profile.operation",
        "bad path",
        r#"{"operation":"details","path":"a"}"#,
    ),
    (
        "wifi.profile.operation",
        "missing switch",
        r#"{"operation":"set-casting","path":"/a"}"#,
    ),
    (
        "wifi.profile.operation",
        "switch of the wrong type",
        r#"{"operation":"set-casting","path":"/a","enabled":"on"}"#,
    ),
    (
        "wifi.profile.operation",
        "unknown field in an operation",
        r#"{"operation":"details","path":"/a","enabled":true}"#,
    ),
    (
        "wifi.profile.operation",
        "missing settings",
        r#"{"operation":"update","path":"/a"}"#,
    ),
    (
        "wifi.profile.operation",
        "unknown setting",
        r#"{"operation":"update","path":"/a","settings":{"colour":1}}"#,
    ),
    (
        "wifi.profile.operation",
        "secret of the wrong type",
        r#"{"operation":"update","path":"/a","settings":{"secrets":{"psk":1}}}"#,
    ),
    (
        "wifi.profile.operation",
        "unknown band",
        r#"{"operation":"update","path":"/a","settings":{"advanced":{"band":"9"}}}"#,
    ),
    (
        "wifi.profile.operation",
        "forget nothing",
        r#"{"operation":"forget"}"#,
    ),
    (
        "wifi.profile.operation",
        "forget both",
        r#"{"operation":"forget","key":"ssid-hex:61","target":{"ssid":"a"}}"#,
    ),
    (
        "wifi.profile.operation",
        "forget unknown",
        r#"{"operation":"forget","request_id":"forget-1","key":"ssid-hex:61"}"#,
    ),
    (
        "wifi.profile.operation",
        "unknown profile",
        r#"{"operation":"details","path":"/missing"}"#,
    ),
    ("wifi.secret.capabilities", "unknown field", r#"{"a":1}"#),
    (
        "wifi.secret.provide",
        "wrong type",
        r#"{"request_id":"a","values":{"psk":1}}"#,
    ),
    (
        "wifi.secret.provide",
        "values as a list",
        r#"{"request_id":"a","values":["synthetic"]}"#,
    ),
    (
        "wifi.secret.provide",
        "not asked",
        r#"{"request_id":"a","password":"synthetic"}"#,
    ),
    (
        "wifi.secret.provide",
        "not asked, cancelled",
        r#"{"request_id":"a","cancel":true}"#,
    ),
    (
        "discovery.services",
        "unknown value",
        r#"{"service_type":"_http._tcp","family":"ipv5"}"#,
    ),
    (
        "discovery.services",
        "wrong type",
        r#"{"service_type":"_http._tcp","interface_index":2147483648}"#,
    ),
    (
        "discovery.services",
        "bad type",
        r#"{"service_type":"http"}"#,
    ),
    (
        "discovery.services",
        "negative interface",
        r#"{"service_type":"_http._tcp","interface_index":-1}"#,
    ),
    ("operation.status", "wrong type", r#"{"request_id":7}"#),
    // Of a secret only the field and the kind are said.
    ("wifi.qr.parse", "a number", r#"{"payload":12345678}"#),
    (
        "wifi.qr.render",
        "the code alone",
        r#""WIFI:T:WPA;S:Example;P:synthetic;;""#,
    ),
    (
        "wifi.connectTarget",
        "login as a text",
        r#"{"key":"ssid-hex:61","enterprise":"synthetic"}"#,
    ),
    (
        "wifi.connectTarget",
        "pin in the target",
        "{\"target\":{\"ssid\":\"a\",\n  \"enterprise\":{\"pin\":1234}}}",
    ),
    (
        "wifi.connectTarget",
        "target as a text",
        r#"{"target":"synthetic"}"#,
    ),
    (
        "wifi.profile.operation",
        "secrets as a text",
        r#"{"operation":"update","path":"/a","settings":{"secrets":"synthetic"}}"#,
    ),
    (
        "wifi.profile.operation",
        "settings as a text",
        r#"{"operation":"update","path":"/a","settings":"synthetic"}"#,
    ),
    (
        "wifi.secret.provide",
        "values as a text",
        r#"{"request_id":"a","values":"synthetic"}"#,
    ),
    (
        "wifi.secret.provide",
        "one place off",
        r#"["a", "synthetic", true]"#,
    ),
];

/// Accepted without parameters, and then something happens that takes time: see [`starts`].
const STARTS: &[&str] = &["wifi.scan", "network.statistics.watch", "hotspot.start"];

pub(super) fn record(sent: &mut Sent) -> Result<()> {
    let rig = Rig::new([])?;
    let mut keep = |method: &str, note: &str, reply: &str| {
        let ok = reply.contains(r#""ok":true"#);
        let kind = if ok { "reply" } else { "refusal" };
        sent.push((format!("{kind} {method} {note}"), steady(reply)));
    };
    for name in Method::ALL.iter().map(|method| method.name()) {
        for (note, text) in TEXTS {
            let accepted = ["empty text", "blank text", "no fields", "list"].contains(note);
            if accepted && STARTS.contains(&name) {
                continue;
            }
            keep(name, note, &call(&rig, name, text)?);
        }
    }
    for (method, note, text) in WRONG {
        keep(method, note, &call(&rig, method, text)?);
    }
    keep("no.such", "unknown", &call(&rig, "no.such", "{}")?);
    keep("", "no name", &call(&rig, "", "{}")?);
    let long = "x".repeat(33);
    keep(
        "wifi.connectTarget",
        "name of 33 bytes",
        &call(
            &rig,
            "wifi.connectTarget",
            &json!({"target":{"ssid":long}}).to_string(),
        )?,
    );
    keep(
        "wifi.profile.operation",
        "delete",
        &call(
            &rig,
            "wifi.profile.operation",
            &json!({"operation":"delete","path":PROFILE}).to_string(),
        )?,
    );
    starts(&rig, sent)?;
    codes(sent);
    rig.finish()
}

/// Empty text is no parameters for these too. What they started is given up at once.
fn starts(rig: &Rig, sent: &mut Sent) -> Result<()> {
    for method in STARTS {
        let reply = call(rig, method, "")?;
        sent.push((format!("reply {method} empty text"), steady(&reply)));
        let started: Value = serde_json::from_str(&reply)?;
        let id = started["data"]["result"]["request_id"]
            .as_str()
            .context("nothing started")?;
        let _: String = rig.dbus()?.call("Cancel", &(id,))?;
        let waiting = rig
            .runtime
            .wait_for_tasks(&[id.to_owned()], Duration::from_secs(5));
        assert!(waiting.is_empty(), "{waiting:?} did not end");
    }
    Ok(())
}

/// Every code, operation and source, in the envelope of a refusal.
fn codes(sent: &mut Sent) {
    use ErrorCode as C;
    use ErrorOperation as O;
    use ErrorSource as S;
    let mut keep = |code, operation, source| {
        let error = DomainError::new(code, operation, source, "What went wrong").into();
        let report = ErrorReport::from_error(&error, O::Unknown);
        let text = crate::output::api_error_value_for(&report).to_string();
        let words = json!([code, operation, source]).to_string();
        sent.push((format!("refusal every {words}"), text));
    };
    for code in [
        C::ValidationError,
        C::NetworkmanagerUnavailable,
        C::Conflict,
        C::AuthorizationRequired,
        C::NotFound,
        C::Timeout,
        C::OutcomeUnknown,
        C::Cancelled,
        C::SecretRequired,
        C::WrongPassword,
        C::PasswordUnavailable,
        C::UnsupportedAuth,
        C::DhcpFailed,
        C::ActivationFailed,
        C::SubprocessFailed,
        C::InternalError,
        C::Unknown,
    ] {
        keep(code, O::Unknown, S::Internal);
    }
    for operation in [
        O::Initialize,
        O::ParseRequest,
        O::ConnectSystemBus,
        O::CreateDbusProxy,
        O::Status,
        O::Connectivity,
        O::Discovery,
        O::Logs,
        O::Inventory,
        O::Statistics,
        O::HotspotOperation,
        O::VpnOperation,
        O::QrOperation,
        O::Networks,
        O::BandOperation,
        O::Scan,
        O::Connect,
        O::Disconnect,
        O::ProfileOperation,
        O::Subscribe,
        O::SecretOperation,
        O::SerializeResponse,
        O::EmitEvent,
        O::Unknown,
    ] {
        keep(C::Unknown, operation, S::Internal);
    }
    for source in [
        S::Validation,
        S::Dbus,
        S::Io,
        S::Subprocess,
        S::Serialization,
        S::NetworkManager,
        S::Cancellation,
        S::Internal,
    ] {
        keep(C::Unknown, O::Unknown, source);
    }
}
