//! The work of the methods that take more than one call of the application.
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use nm_api::methods::Method;
use nm_api::params::{
    ActivateProfileParams, DeactivateParams, DiscoveryServicesParams, NetworksParams,
    ProfileOperationParams, RequestStatusParams,
};
use nm_api::replies::{DoneStatus, NetworksReply, ProfileReply, RequestStatus};

use crate::application::{Application, NetworksRequest, ProfileOperation, ProfileOperationResult};
use crate::daemon_runtime::DaemonRuntime;
use crate::discovery::ServiceQuery;
use crate::error::{DomainError, ErrorOperation};
use crate::model::{
    ActiveConnectionSelector, DiscoverySnapshot, NetworkDeactivateResult, ProfileActivationResult,
    ProfileSelector, SelectionKind, WifiConnectTarget, connect_target_for_network_key,
};

pub(crate) fn request_status(
    runtime: &DaemonRuntime,
    params: &RequestStatusParams,
    owner: Option<&str>,
) -> Result<RequestStatus> {
    if params.request_id.trim().is_empty() {
        return Err(DomainError::validation(
            ErrorOperation::Status,
            "request_id must not be empty",
        )
        .into());
    }
    Ok(runtime.request_status(&params.request_id, owner))
}

pub(crate) fn discover_services(
    runtime: &Arc<DaemonRuntime>,
    params: DiscoveryServicesParams,
) -> Result<DiscoverySnapshot> {
    let query = ServiceQuery::new(
        params.service_type,
        params.name,
        params.interface_index,
        params.family,
    )?;
    runtime.call_application(Method::DiscoveryServices, move |application| {
        application.discover_services(&query)
    })
}

pub(crate) fn activate_profile(
    runtime: &Arc<DaemonRuntime>,
    params: ActivateProfileParams,
) -> Result<ProfileActivationResult> {
    let selector = profile_selector(params)?;
    runtime.call_application(Method::NetworkActivateProfile, move |application| {
        application.activate_network_profile(&selector)
    })
}

pub(crate) fn deactivate(
    runtime: &Arc<DaemonRuntime>,
    params: DeactivateParams,
) -> Result<NetworkDeactivateResult> {
    let selector = active_selector(params)?;
    runtime.call_application(Method::NetworkDeactivate, move |application| {
        application.deactivate_network_connection(&selector)
    })
}

fn profile_selector(params: ActivateProfileParams) -> Result<ProfileSelector> {
    let selector = ProfileSelector {
        uuid: nonempty(params.uuid),
        path: nonempty(params.path),
        device: nonempty(params.device),
    };
    SelectionKind::Profile.validate(selector.uuid.as_deref(), selector.path.as_deref())?;
    Ok(selector)
}

fn active_selector(params: DeactivateParams) -> Result<ActiveConnectionSelector> {
    let selector = ActiveConnectionSelector {
        path: nonempty(params.path),
        uuid: nonempty(params.uuid),
    };
    SelectionKind::Active.validate(selector.uuid.as_deref(), selector.path.as_deref())?;
    Ok(selector)
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

pub(crate) fn networks(
    runtime: &Arc<DaemonRuntime>,
    params: NetworksParams,
) -> Result<NetworksReply> {
    let background_scans = Arc::clone(runtime);
    runtime.call_read(ErrorOperation::Networks, move |nm| {
        let application = Application::new(nm);
        let result = application
            .with_background_scans(&background_scans)
            .networks(NetworksRequest::new(
                params.cached,
                params.refresh_cache,
                Duration::from_secs(
                    params
                        .refresh_timeout
                        .unwrap_or(crate::generated::SCAN_DEFAULT_TIMEOUT.as_secs()),
                ),
            ))?;
        Ok(NetworksReply {
            networks: result.networks,
            snapshot: result.snapshot,
        })
    })
}

pub(crate) fn profile_operation(
    runtime: &Arc<DaemonRuntime>,
    params: ProfileOperationParams,
) -> Result<ProfileReply> {
    use ProfileOperationParams as Params;
    let operation = match params {
        Params::Details { path } => ProfileOperation::Details { path },
        Params::Update { path, settings } => ProfileOperation::Update { path, settings },
        Params::RevealSecret { path } => ProfileOperation::RevealSecret { path },
        Params::Delete { path } => ProfileOperation::Delete { path },
        Params::Forget {
            request_id,
            key,
            target,
        } => {
            let target = forget_target(key, target)?;
            let result = crate::forget::execute(runtime, request_id, target)?;
            return Ok(ProfileReply::Forgotten(result));
        }
        Params::SetRemember { path, enabled } => ProfileOperation::SetRemember { path, enabled },
        Params::SetAutoconnect { path, enabled } => {
            ProfileOperation::SetAutoconnect { path, enabled }
        }
        Params::SetCasting { path, enabled } => ProfileOperation::SetCasting { path, enabled },
        Params::SetMacRandomization { path, randomized } => {
            ProfileOperation::SetMacRandomization { path, randomized }
        }
        Params::Share { path } => ProfileOperation::Share { path },
        Params::SetSendHostname { path, enabled } => {
            ProfileOperation::SetSendHostname { path, enabled }
        }
    };
    let result = runtime.call(ErrorOperation::ProfileOperation, move |nm| {
        Application::new(nm).profile_operation(operation)
    })?;
    Ok(match result {
        ProfileOperationResult::Updated { message } => ProfileReply::Done {
            status: DoneStatus::Ok,
            message: message.into(),
        },
        ProfileOperationResult::Details(details) => ProfileReply::Details(details),
        ProfileOperationResult::Secret(secret) => ProfileReply::Secret(secret),
        ProfileOperationResult::Share(payload) => ProfileReply::Share(payload),
    })
}

fn forget_target(
    key: Option<String>,
    target: Option<Box<WifiConnectTarget>>,
) -> Result<Box<WifiConnectTarget>> {
    let result = match (key, target) {
        (Some(key), None) => connect_target_for_network_key(&key, None).map(Box::new),
        (None, Some(target)) => Ok(target),
        (Some(_), Some(_)) => Err(anyhow::anyhow!(
            "forget request must provide either key or target, not both"
        )),
        (None, None) => Err(anyhow::anyhow!("forget request must provide key or target")),
    };
    result.map_err(|error| {
        DomainError::validation(ErrorOperation::ProfileOperation, &error)
            .with_cause(error)
            .into()
    })
}

#[cfg(test)]
mod tests {
    use super::{
        ActivateProfileParams, DeactivateParams, ErrorOperation, active_selector,
        connect_target_for_network_key, forget_target, profile_selector,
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

        let key = || Some("ssid-hex:4578616d706c65|security:personal".to_string());
        let target = || connect_target_for_network_key("ssid-hex:4c6162", None).ok();
        assert_eq!(forget_target(key(), None).unwrap().ssid.as_str(), "Example");
        assert_eq!(
            forget_target(None, target().map(Box::new))
                .unwrap()
                .ssid
                .as_str(),
            "Lab"
        );
        for (key, target) in [(key(), target()), (None, None), (Some("bad".into()), None)] {
            let error = forget_target(key, target.map(Box::new)).unwrap_err();
            let report =
                crate::error::ErrorReport::from_error(&error, ErrorOperation::ProfileOperation);
            assert_eq!(report.code, crate::error::ErrorCode::ValidationError);
        }
    }
}
