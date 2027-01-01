//! Wi-Fi QR payload generation and intake.
//!
//! Intake never logs the payload: a scanned code carries a passphrase.

use std::collections::BTreeMap;

use anyhow::Result;
use nm_api::replies::{WifiQr, WifiQrAuth};
use shelllist_daemon_core::socket::Secret;

use crate::error::{DomainError, ErrorOperation, Rule, field_name};
use crate::model::{WepKeyType, validate_ssid_bytes};

/// Maximum WPA passphrase length; longer values are a 64-character raw PSK.
const MAX_PASSPHRASE_CHARS: usize = 63;
const RAW_PSK_CHARS: usize = 64;
const MAX_WEP_KEY_CHARS: usize = 58;
const MAX_RENDERED: usize = 1024;

pub(crate) fn wifi_qr_payload(
    auth_type: &str,
    ssid: &str,
    password: Option<&str>,
    hidden: bool,
) -> String {
    let password = password
        .map(|password| format!(";P:{}", wifi_qr_value(password)))
        .unwrap_or_default();
    let hidden = if hidden { ";H:true" } else { "" };
    format!(
        "WIFI:T:{};S:{}{}{};;",
        auth_type,
        wifi_qr_value(ssid),
        password,
        hidden
    )
}

/// Render only bounded, validated Wi-Fi payloads. No subprocesses, files or logs.
pub(crate) fn render_share(payload: &str) -> Result<String> {
    if payload.len() > MAX_RENDERED {
        let most = MAX_RENDERED as u32;
        let rule = Rule::Length { least: 1, most };
        return Err(broken_payload(rule, "Wi-Fi QR payload is too large").into());
    }
    parse_wifi_qr(payload)?;
    let code = qrcode::QrCode::new(payload.as_bytes())?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(320, 320)
        .build())
}

#[cfg(test)]
mod render_tests {
    #[test]
    fn renders_validated_payloads_without_embedding_plaintext() {
        let payload = super::wifi_qr_payload("WPA", "Cafe;Guest", Some("pass:word1"), true);
        let svg = super::render_share(&payload).unwrap();
        assert!(svg.contains("<svg"));
        assert!(!svg.contains("pass:word1"));
        assert!(svg.len() < 200_000);
        assert!(super::render_share(&"x".repeat(1025)).is_err());
        assert!(super::render_share("not a Wi-Fi code").is_err());
        assert!(super::render_share("WIFI:T:nopass;S:Guest;;").is_ok());
    }
}

fn wifi_qr_value(value: &str) -> String {
    value
        .chars()
        .flat_map(|ch| match ch {
            '\\' | ';' | ',' | ':' | '"' => [Some('\\'), Some(ch)],
            ch => [None, Some(ch)],
        })
        .flatten()
        .collect()
}

/// A validated `WIFI:` payload, ready to hand to a connect request. It has no `Debug`: it
/// carries a password.
pub(crate) struct ParsedWifiQr {
    /// What may be shown and logged.
    pub(crate) code: WifiQr,
    pub(crate) password: Option<Secret<String>>,
}

pub(crate) fn key_management_hint(auth: WifiQrAuth) -> Option<&'static str> {
    match auth {
        WifiQrAuth::Open => None,
        WifiQrAuth::Wpa => Some("wpa-psk"),
        WifiQrAuth::Sae => Some("sae"),
        WifiQrAuth::Wep => Some("wep"),
    }
}

/// Parses and validates a scanned `WIFI:` payload.
///
/// The payload is never included in errors or logs, because it carries a
/// passphrase; failures name the offending field instead.
pub(crate) fn parse_wifi_qr(payload: &str) -> Result<ParsedWifiQr> {
    let body = payload
        .strip_prefix("WIFI:")
        .or_else(|| payload.strip_prefix("wifi:"))
        .ok_or_else(|| qr_error("payload is not a WIFI: code", "payload"))?;
    let mut fields = split_fields(body)?;
    let ssid = fields
        .remove("S")
        .filter(|ssid| !ssid.is_empty())
        .ok_or_else(|| qr_error("payload has no SSID", "S"))?;
    let ssid_bytes = ssid.as_bytes().to_vec();
    // The SSID validation message names the constraint, not the payload.
    validate_ssid_bytes(&ssid_bytes).map_err(|error| qr_error(format!("{error}"), "S"))?;
    let auth_token = fields.remove("T").unwrap_or_default();
    let auth = parse_auth(&auth_token)?;
    let password = fields.remove("P").filter(|value| !value.is_empty());
    validate_password(auth, password.as_deref())?;
    let wep_key_type = (auth == WifiQrAuth::Wep)
        .then(|| wep_key_type_for(password.as_deref().unwrap_or_default()));
    let code = WifiQr {
        ssid_hex: crate::model::ssid_hex(&ssid_bytes),
        ssid,
        ssid_bytes,
        auth,
        auth_token,
        hidden: matches!(
            fields.get("H").map(String::as_str),
            Some("true") | Some("TRUE") | Some("True") | Some("1")
        ),
        has_password: password.is_some(),
        wep_key_type,
    };
    Ok(ParsedWifiQr {
        code,
        password: password.map(Secret::new),
    })
}

/// Splits `key:value;` fields, honouring MECARD backslash escapes and the
/// optional quoting older NetworkManager versions used for hex-looking values.
fn split_fields(body: &str) -> Result<BTreeMap<String, String>> {
    let mut fields = BTreeMap::new();
    let mut start = 0;
    let mut escaped = false;
    for (index, character) in body.char_indices() {
        match character {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            ';' => {
                insert_field(&mut fields, &body[start..index])?;
                start = index + 1;
            }
            _ => {}
        }
    }
    if escaped {
        return Err(qr_error("payload ends with a dangling escape", "payload"));
    }
    insert_field(&mut fields, &body[start..])?;
    Ok(fields)
}

fn insert_field(fields: &mut BTreeMap<String, String>, field: &str) -> Result<()> {
    if field.is_empty() {
        return Ok(());
    }
    let (key, value) = field
        .split_once(':')
        .ok_or_else(|| qr_error("payload contains a field without a key", "payload"))?;
    fields.insert(unescape(key), unescape(unquote(value)));
    Ok(())
}

/// Accept legacy wrapper quotes on intake only. New exports omit them: scanners
/// can interpret them literally (NetworkManager upstream b81dbe326556).
fn unquote(value: &str) -> &str {
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .filter(|value| value.chars().rev().take_while(|&ch| ch == '\\').count() % 2 == 0)
        .unwrap_or(value)
}

/// Decode escapes only after splitting fields and identifying wrapper quotes.
/// `split_fields` has already rejected dangling escapes.
fn unescape(value: &str) -> String {
    let mut decoded = String::with_capacity(value.len());
    let mut escaped = false;
    for character in value.chars() {
        if character == '\\' && !escaped {
            escaped = true;
        } else {
            decoded.push(character);
            escaped = false;
        }
    }
    decoded
}

fn parse_auth(token: &str) -> Result<WifiQrAuth> {
    match token.to_ascii_uppercase().as_str() {
        "" | "NOPASS" => Ok(WifiQrAuth::Open),
        "WPA2-EAP" => Err(qr_error(
            "enterprise Wi-Fi cannot be joined from a QR code",
            "T",
        )),
        "WPA" | "WPA2" => Ok(WifiQrAuth::Wpa),
        "SAE" | "WPA3" => Ok(WifiQrAuth::Sae),
        "WEP" => Ok(WifiQrAuth::Wep),
        _ => Err(qr_error("unsupported QR authentication type", "T")),
    }
}

fn validate_password(auth: WifiQrAuth, password: Option<&str>) -> Result<()> {
    let length = password.map_or(0, |password| password.chars().count());
    let message = match (auth, password) {
        (WifiQrAuth::Open, None) => return Ok(()),
        (WifiQrAuth::Open, Some(_)) => "an open network payload must not carry a password",
        (_, None) => "payload has no password",
        (WifiQrAuth::Wpa | WifiQrAuth::Sae, Some(password))
            if (8..=MAX_PASSPHRASE_CHARS).contains(&length)
                || (length == RAW_PSK_CHARS && password.chars().all(|c| c.is_ascii_hexdigit())) =>
        {
            return Ok(());
        }
        (WifiQrAuth::Wpa | WifiQrAuth::Sae, Some(_)) => {
            "WPA passphrase must be 8-63 characters or a 64-character key"
        }
        (WifiQrAuth::Wep, Some(_)) if (1..=MAX_WEP_KEY_CHARS).contains(&length) => return Ok(()),
        (WifiQrAuth::Wep, Some(_)) => "WEP key length is not valid",
    };
    Err(qr_error(message, "P"))
}

/// WEP secrets are raw keys at the standard hex key lengths, and passphrases
/// otherwise.
fn wep_key_type_for(password: &str) -> WepKeyType {
    let length = password.chars().count();
    let hex = password.chars().all(|c| c.is_ascii_hexdigit());
    if (hex && matches!(length, 10 | 26 | 32 | 58)) || matches!(length, 5 | 13 | 16) {
        WepKeyType::Key
    } else {
        WepKeyType::Phrase
    }
}

fn qr_error(message: impl std::fmt::Display, field: &str) -> anyhow::Error {
    broken_payload(Rule::Form, message)
        .with_detail("field", field)
        .into()
}

fn broken_payload(rule: Rule, message: impl std::fmt::Display) -> DomainError {
    let field = field_name!("payload");
    DomainError::validation(ErrorOperation::QrOperation, field, rule, message)
}

#[cfg(test)]
mod tests {
    use super::{WifiQrAuth, key_management_hint, parse_wifi_qr, wifi_qr_payload};
    use crate::error::{ErrorCode, ErrorOperation, ErrorReport};
    use crate::model::WepKeyType;
    fn parse_error(payload: &str) -> ErrorReport {
        let error = parse_wifi_qr(payload).err().expect("rejected payload");
        ErrorReport::from_error(&error, ErrorOperation::Initialize)
    }

    #[test]
    fn exported_payloads_match_independent_interoperability_vectors() {
        for (auth, ssid, password, hidden, expected) in [
            (
                "WPA",
                "CAFE",
                Some("ABCD1234"),
                false,
                "WIFI:T:WPA;S:CAFE;P:ABCD1234;;",
            ),
            (
                "WPA",
                "deadbeef",
                Some("0123456789abcdef"),
                true,
                "WIFI:T:WPA;S:deadbeef;P:0123456789abcdef;H:true;;",
            ),
            ("nopass", "CAFE", None, false, "WIFI:T:nopass;S:CAFE;;"),
            (
                "WPA",
                "Café;Guest",
                Some(r#"pass:word1\,\""#),
                true,
                r#"WIFI:T:WPA;S:Café\;Guest;P:pass\:word1\\\,\\\";H:true;;"#,
            ),
            (
                "WPA",
                r#""CAFE""#,
                Some(r#""ABCD1234""#),
                false,
                r#"WIFI:T:WPA;S:\"CAFE\";P:\"ABCD1234\";;"#,
            ),
            (
                "SAE",
                "Home",
                Some("éééééééé"),
                false,
                "WIFI:T:SAE;S:Home;P:éééééééé;;",
            ),
            (
                "WEP",
                "Old",
                Some("abcdef0123"),
                false,
                "WIFI:T:WEP;S:Old;P:abcdef0123;;",
            ),
            (
                "WEP",
                "Old",
                Some("a longer phrase"),
                false,
                "WIFI:T:WEP;S:Old;P:a longer phrase;;",
            ),
        ] {
            assert_eq!(wifi_qr_payload(auth, ssid, password, hidden), expected);
            let parsed = parse_wifi_qr(expected).unwrap();
            assert_eq!(parsed.code.ssid, ssid);
            let given = parsed
                .password
                .as_ref()
                .map(|it| it.reveal_secret().as_str());
            assert_eq!(given, password);
            assert_eq!(parsed.code.hidden, hidden);
            match parsed.code.auth {
                WifiQrAuth::Sae => assert_eq!(key_management_hint(parsed.code.auth), Some("sae")),
                WifiQrAuth::Wep => {
                    assert_eq!(key_management_hint(parsed.code.auth), Some("wep"));
                    assert_eq!(
                        parsed.code.wep_key_type,
                        Some(if password == Some("abcdef0123") {
                            WepKeyType::Key
                        } else {
                            WepKeyType::Phrase
                        })
                    );
                }
                _ => {}
            }
            assert_eq!(parsed.code.has_password, password.is_some());
        }
        let raw_psk = "0123456789abcdef".repeat(4);
        assert_eq!(
            wifi_qr_payload("WPA", "CAFE", Some(&raw_psk), false),
            format!("WIFI:T:WPA;S:CAFE;P:{raw_psk};;")
        );
        // Independent intake vectors, including legacy forms never exported.
        for (payload, ssid) in [
            ("WIFI:T:nopass;S:Café", "Café"),
            ("WIFI:;;T:nopass;;;S:Guest;;;;", "Guest"),
            (r"WIFI:T:nopass;S:Café\;Guest;;", "Café;Guest"),
            (r"WIFI:T:nopass;S:Path\\;;", r"Path\"),
            (r"WIFI:T:nopass;S:key\:value;;", "key:value"),
            ("WIFI:S:Old;S:New;T:nopass;;", "New"),
            (r#"WIFI:T:nopass;S:"CAFE";;"#, "CAFE"),
            (r#"WIFI:T:nopass;S:\"CAFE\";;"#, r#""CAFE""#),
            ("WIFI:T:nopass;S:a:b;;", "a:b"),
        ] {
            let parsed = parse_wifi_qr(payload).unwrap();
            assert_eq!(parsed.code.ssid, ssid);
            assert!(parsed.password.is_none());
        }
    }

    #[test]
    fn invalid_payloads_return_typed_errors_without_echoing_secrets() {
        for (password, valid) in [
            ("a".repeat(7), false),
            ("a".repeat(8), true),
            ("a".repeat(63), true),
            ("a".repeat(64), true),
            ("g".repeat(64), false),
            ("a".repeat(65), false),
        ] {
            assert_eq!(
                parse_wifi_qr(&wifi_qr_payload("WPA", "Cafe", Some(&password), false)).is_ok(),
                valid
            );
        }
        for (payload, field) in [
            ("not-a-qr-code", "payload"),
            ("WIFI:T:WPA;P:correcthorse;;", "S"),
            ("WIFI:T:WPA-EAP;S:Campus;P:correcthorse;;", "T"),
            ("WIFI:T:WPA2-EAP;S:Campus;P:correcthorse;;", "T"),
            ("WIFI:T:WPA;S:Home;;", "P"),
            ("WIFI:T:nopass;S:Guest;P:unexpected;;", "P"),
            ("WIFI:T:WPA;S:Home;P:short;;", "P"),
            ("WIFI:T:WPA;S:Home;P:hunter2;;", "P"),
            ("WIFI:S:Home;nokey;;", "payload"),
            ("WIFI:T:WPA;S:Home;P:correcthorse;\\", "payload"),
        ] {
            let report = parse_error(payload);
            assert_eq!(report.code, ErrorCode::ValidationError, "{payload}");
            assert_eq!(report.operation, ErrorOperation::QrOperation, "{payload}");
            assert_eq!(report.field(), Some("payload"), "{payload}");
            assert_eq!(report.detail("field"), Some(field), "{payload}");
            let diagnostic = format!("{} {:?}", report.message, report.details);
            assert!(!diagnostic.contains("hunter2"));
            assert!(!diagnostic.contains("correcthorse"));
        }
    }
}
