//! The names and categories of NetworkManager's numeric reason codes.
use nm_api::model::VpnState;
pub(crate) use nm_api::model::{ReasonCategory, TypedReason};

type ReasonSpec = (&'static str, ReasonCategory);
use ReasonCategory as C;

const DEVICE_REASONS: &[ReasonSpec] = &[
    ("none", C::None),
    ("unknown", C::Unknown),
    ("now-managed", C::Lifecycle),
    ("now-unmanaged", C::Lifecycle),
    ("config-failed", C::Configuration),
    ("ip-config-unavailable", C::AddressAssignment),
    ("ip-config-expired", C::AddressAssignment),
    ("no-secrets", C::Authentication),
    ("supplicant-disconnect", C::Authentication),
    ("supplicant-config-failed", C::Configuration),
    ("supplicant-failed", C::Authentication),
    ("supplicant-timeout", C::Authentication),
    ("ppp-start-failed", C::Service),
    ("ppp-disconnect", C::Service),
    ("ppp-failed", C::Service),
    ("dhcp-start-failed", C::AddressAssignment),
    ("dhcp-error", C::AddressAssignment),
    ("dhcp-failed", C::AddressAssignment),
    ("shared-start-failed", C::Service),
    ("shared-failed", C::Service),
    ("autoip-start-failed", C::AddressAssignment),
    ("autoip-error", C::AddressAssignment),
    ("autoip-failed", C::AddressAssignment),
    ("modem-busy", C::Service),
    ("modem-no-dial-tone", C::Service),
    ("modem-no-carrier", C::Carrier),
    ("modem-dial-timeout", C::Service),
    ("modem-dial-failed", C::Service),
    ("modem-init-failed", C::Service),
    ("gsm-apn-failed", C::Configuration),
    ("gsm-registration-not-searching", C::Service),
    ("gsm-registration-denied", C::Authentication),
    ("gsm-registration-timeout", C::Service),
    ("gsm-registration-failed", C::Service),
    ("gsm-pin-check-failed", C::Authentication),
    ("firmware-missing", C::Hardware),
    ("removed", C::Lifecycle),
    ("sleeping", C::Lifecycle),
    ("connection-removed", C::Lifecycle),
    ("user-requested", C::UserRequested),
    ("carrier", C::Carrier),
    ("connection-assumed", C::None),
    ("supplicant-available", C::None),
    ("modem-not-found", C::Hardware),
    ("bluetooth-failed", C::Service),
    ("gsm-sim-not-inserted", C::Hardware),
    ("gsm-sim-pin-required", C::Authentication),
    ("gsm-sim-puk-required", C::Authentication),
    ("gsm-sim-wrong", C::Authentication),
    ("infiniband-mode", C::Configuration),
    ("dependency-failed", C::Dependency),
    ("br2684-failed", C::Service),
    ("modem-manager-unavailable", C::Service),
    ("ssid-not-found", C::Configuration),
    ("secondary-connection-failed", C::Dependency),
    ("dcb-fcoe-failed", C::Service),
    ("teamd-control-failed", C::Service),
    ("modem-failed", C::Hardware),
    ("modem-available", C::None),
    ("sim-pin-incorrect", C::Authentication),
    ("new-activation", C::Lifecycle),
    ("parent-changed", C::Dependency),
    ("parent-managed-changed", C::Dependency),
    ("ovsdb-failed", C::Service),
    ("ip-address-duplicate", C::AddressAssignment),
    ("ip-method-unsupported", C::Configuration),
    ("sriov-configuration-failed", C::Configuration),
    ("peer-not-found", C::Dependency),
    ("device-handler-failed", C::Service),
    ("unmanaged-by-default", C::Lifecycle),
    ("unmanaged-external-down", C::Lifecycle),
    ("unmanaged-link-not-init", C::Lifecycle),
    ("unmanaged-quitting", C::Lifecycle),
    ("unmanaged-sleeping", C::Lifecycle),
    ("unmanaged-user-conf", C::Lifecycle),
    ("unmanaged-user-explicit", C::Lifecycle),
    ("unmanaged-user-settings", C::Lifecycle),
    ("unmanaged-user-udev", C::Lifecycle),
    ("networking-off", C::Lifecycle),
    ("modem-no-operator-code", C::Service),
];

// VPN reasons 0..=11 intentionally share NetworkManager's active-connection
// vocabulary. Active connections add three device-realization reasons.
const ACTIVE_CONNECTION_REASONS: &[ReasonSpec] = &[
    ("unknown", C::Unknown),
    ("none", C::None),
    ("user-disconnected", C::UserRequested),
    ("device-disconnected", C::Dependency),
    ("service-stopped", C::Service),
    ("ip-config-invalid", C::AddressAssignment),
    ("connect-timeout", C::Service),
    ("service-start-timeout", C::Service),
    ("service-start-failed", C::Service),
    ("no-secrets", C::Authentication),
    ("login-failed", C::Authentication),
    ("connection-removed", C::Lifecycle),
    ("dependency-failed", C::Dependency),
    ("device-realize-failed", C::Hardware),
    ("device-removed", C::Lifecycle),
];

const VPN_REASON_COUNT: usize = 12;
const VPN_STATES: &[VpnState] = &[
    VpnState::Unknown,
    VpnState::Prepare,
    VpnState::NeedAuth,
    VpnState::Connect,
    VpnState::IpConfigGet,
    VpnState::Activated,
    VpnState::Failed,
    VpnState::Disconnected,
];

pub(crate) fn device_state_reason(code: u32) -> TypedReason {
    typed_reason(code, DEVICE_REASONS)
}

pub(crate) fn active_connection_state_reason(code: u32) -> TypedReason {
    typed_reason(code, ACTIVE_CONNECTION_REASONS)
}

pub(crate) fn vpn_state_reason(code: u32) -> TypedReason {
    typed_reason(code, &ACTIVE_CONNECTION_REASONS[..VPN_REASON_COUNT])
}

fn typed_reason(code: u32, specs: &[ReasonSpec]) -> TypedReason {
    let (name, category) = usize::try_from(code)
        .ok()
        .and_then(|index| specs.get(index))
        .copied()
        .unwrap_or(("unknown", C::Unknown));
    TypedReason {
        code,
        name: name.into(),
        category,
    }
}

pub(crate) fn vpn_state_name(code: u32) -> VpnState {
    usize::try_from(code)
        .ok()
        .and_then(|index| VPN_STATES.get(index))
        .copied()
        .unwrap_or(VpnState::Unknown)
}

/// How the daemon judges a reason.
pub(crate) trait TypedReasonExt {
    /// True when the transition was expected rather than a failure.
    fn expected(&self) -> bool;
}

impl TypedReasonExt for TypedReason {
    fn expected(&self) -> bool {
        matches!(self.category, C::None | C::UserRequested)
    }
}

#[cfg(test)]
#[test]
fn the_words_and_reasons_are_the_frozen_ones() {
    use crate::test_support::same_codes;
    let words = |reason: TypedReason| format!("{} {}", reason.name, reason.category);
    same_codes("codes VpnState", |it| vpn_state_name(it).to_string());
    same_codes("reasons DeviceReason", |code| {
        words(device_state_reason(code))
    });
    same_codes("reasons ActiveReason", |code| {
        words(active_connection_state_reason(code))
    });
    same_codes("reasons VpnReason", |code| words(vpn_state_reason(code)));
}
