use std::sync::Arc;

use anyhow::Result;
use nm_api::params::{ConnectTargetParams, QrConnectParams, QrPayloadParams};
use nm_api::replies::{QrImage, Started, WifiQr};
use shelllist_daemon_core::socket::Secret;

use crate::daemon_runtime::DaemonRuntime;
use crate::error::{DomainError, ErrorOperation, Rule, field_name};
use crate::model::{InterfaceName, Ssid, WifiConnectTarget};
use crate::qr::{ParsedWifiQr, key_management_hint, parse_wifi_qr};

pub(crate) fn render(params: QrPayloadParams) -> Result<QrImage> {
    let payload = params.payload.reveal_secret();
    let qr_svg = Secret::new(crate::qr::render_share(payload)?);
    let ParsedWifiQr { code, password } = parse_wifi_qr(payload)?;
    Ok(QrImage {
        ssid: code.ssid,
        qr_payload: params.payload,
        qr_svg,
        password,
    })
}

pub(crate) fn parse(params: &QrPayloadParams) -> Result<WifiQr> {
    let code = parse_wifi_qr(params.payload.reveal_secret())?.code;
    tracing::info!(
        ssid_hex = %code.ssid_hex,
        auth = ?code.auth,
        hidden = code.hidden,
        has_password = code.has_password,
        "parsed a scanned Wi-Fi QR payload"
    );
    Ok(code)
}

pub(crate) fn start(
    runtime: &Arc<DaemonRuntime>,
    params: QrConnectParams,
    owner: &str,
) -> Result<Started> {
    let parsed = parse_wifi_qr(params.payload.reveal_secret())?;
    tracing::info!(
        ssid_hex = %parsed.code.ssid_hex,
        auth = ?parsed.code.auth,
        hidden = parsed.code.hidden,
        "connecting from a scanned Wi-Fi QR payload"
    );
    let mut connect = connect_params(parsed, params.ifname)?;
    connect.remember = params.remember;
    crate::daemon_connect::start(runtime, connect, owner)
}

/// Builds an exact connect target from the payload. QR codes identify a network
/// by SSID rather than by an access point, so a hidden payload is marked hidden
/// and the payload's authentication becomes the key-management hint.
fn connect_params(
    ParsedWifiQr { code, password }: ParsedWifiQr,
    ifname: Option<InterfaceName>,
) -> Result<ConnectTargetParams> {
    let ssid = Ssid::from_display(code.ssid).map_err(|error| {
        let (operation, field) = (ErrorOperation::QrOperation, field_name!("payload"));
        DomainError::validation(operation, field, Rule::Form, &error).with_cause(error.into())
    })?;
    let target = WifiConnectTarget {
        ssid,
        ap_path: None,
        bssid: None,
        ifname,
        device_path: None,
        connection_name: None,
        private: false,
        hidden: code.hidden,
        security: None,
        key_mgmt: key_management_hint(code.auth).map(ToString::to_string),
        enterprise: None,
        profile: Default::default(),
    };
    Ok(ConnectTargetParams {
        target: Some(target),
        password,
        wep_key_type: code.wep_key_type,
        ..ConnectTargetParams::default()
    })
}
