//! What the parameters of a method mean, for the daemon and for the command line.
use std::sync::Arc;

use anyhow::Result;
use nm_api::params::{
    ActivateProfileParams, DeactivateParams, DiscoveryServicesParams, NetworksParams,
    ProfileOperationParams,
};
use nm_api::replies::{NetworksReply, ProfileReply};

use crate::application::Application;
use crate::daemon_runtime::DaemonRuntime;
use crate::discovery::ServiceQuery;
use crate::error::{DomainError, ErrorOperation, Rule, field_name};
use crate::model::{
    ActiveConnectionSelector, ProfileSelector, SelectionKind, WifiConnectTarget,
    WifiConnectTargetExt, connect_target_for_network_key,
};

pub(crate) fn service_query(params: DiscoveryServicesParams) -> Result<ServiceQuery> {
    ServiceQuery::new(
        params.service_type,
        params.name,
        params.interface_index,
        params.family,
    )
}

pub(crate) fn profile_selector(params: ActivateProfileParams) -> Result<ProfileSelector> {
    let selector = ProfileSelector {
        uuid: nonempty(params.uuid),
        path: nonempty(params.path),
        device: nonempty(params.device),
    };
    SelectionKind::Profile.validate(selector.uuid.as_deref(), selector.path.as_deref())?;
    Ok(selector)
}

pub(crate) fn active_selector(params: DeactivateParams) -> Result<ActiveConnectionSelector> {
    let selector = ActiveConnectionSelector {
        path: nonempty(params.path),
        uuid: nonempty(params.uuid),
    };
    SelectionKind::Active.validate(selector.uuid.as_deref(), selector.path.as_deref())?;
    Ok(selector)
}

pub(crate) fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

/// The network that a request names by `key` or describes in `target`: one of the two.
pub(crate) fn one_network(
    operation: ErrorOperation,
    key: Option<&str>,
    target: Option<&WifiConnectTarget>,
) -> Result<WifiConnectTarget> {
    let (field, rule, message) = match (key, target) {
        (Some(key), None) => return connect_target_for_network_key(operation, key, None),
        (None, Some(target)) => {
            target.validate(operation)?;
            return Ok(target.clone());
        }
        (Some(_), Some(_)) => (
            field_name!("target"),
            Rule::Against {
                other: field_name!("key"),
            },
            "a network is named by a key or described by a target, not both",
        ),
        (None, None) => (
            field_name!("key"),
            Rule::Missing,
            "a network needs a key or a target",
        ),
    };
    Err(DomainError::validation(operation, field, rule, message).into())
}

pub(crate) fn networks(
    runtime: &Arc<DaemonRuntime>,
    params: NetworksParams,
) -> Result<NetworksReply> {
    let background_scans = Arc::clone(runtime);
    runtime.call_read(ErrorOperation::Networks, move |nm| {
        Application::new(nm)
            .with_background_scans(&background_scans)
            .networks(&params)
    })
}

pub(crate) fn profile_operation(
    runtime: &Arc<DaemonRuntime>,
    params: ProfileOperationParams,
) -> Result<ProfileReply> {
    if let ProfileOperationParams::Forget {
        request_id,
        key,
        target,
    } = params
    {
        let operation = ErrorOperation::ProfileOperation;
        let target = one_network(operation, key.as_deref(), target.as_deref())?;
        let result = crate::forget::execute(runtime, request_id, target)?;
        return Ok(ProfileReply::Forgotten(result));
    }
    runtime.call(ErrorOperation::ProfileOperation, move |nm| {
        Application::new(nm).profile_operation(params)
    })
}

#[cfg(test)]
mod tests {
    use super::{
        ActivateProfileParams, DeactivateParams, ErrorOperation, active_selector,
        connect_target_for_network_key, one_network, profile_selector,
    };

    const PROFILE_PATH: &str = "/org/freedesktop/NetworkManager/Settings/1";

    #[test]
    fn blank_selectors_are_absent_and_forget_needs_exactly_one_target() {
        let selector = profile_selector(ActivateProfileParams {
            uuid: Some("  ".into()),
            path: Some(PROFILE_PATH.into()),
            device: Some(String::new()),
        })
        .unwrap();
        assert_eq!(selector.uuid, None);
        assert_eq!(selector.path.as_deref(), Some(PROFILE_PATH));
        assert_eq!(selector.device, None);
        assert!(profile_selector(ActivateProfileParams::default()).is_err());
        let blank = DeactivateParams {
            path: Some(" ".into()),
            uuid: Some("\t".into()),
        };
        assert!(active_selector(blank).is_err());

        const FORGET: ErrorOperation = ErrorOperation::ProfileOperation;
        let key = Some("ssid-hex:4578616d706c65|security:personal");
        let target = connect_target_for_network_key(FORGET, "ssid-hex:4c6162", None).unwrap();
        let target = Some(&target);
        assert_eq!(
            one_network(FORGET, key, None).unwrap().ssid.as_str(),
            "Example"
        );
        assert_eq!(
            one_network(FORGET, None, target).unwrap().ssid.as_str(),
            "Lab"
        );
        for (key, target) in [(key, target), (None, None), (Some("bad"), None)] {
            let error = one_network(FORGET, key, target).unwrap_err();
            let report = crate::error::ErrorReport::from_error(&error, ErrorOperation::Initialize);
            assert_eq!(report.code, crate::error::ErrorCode::ValidationError);
            assert_eq!(report.operation, FORGET);
        }
    }
}
