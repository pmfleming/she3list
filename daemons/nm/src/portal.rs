//! Captive-portal decisions only. Browser execution and compositor intent belong to the UI.
use anyhow::Result;
use nm_api::events::{ConnectEvent, Data, Event};
use nm_api::params::{ClaimParams, CompleteParams, PortalMode, PrepareParams};
use nm_api::registry::Stream;
use nm_api::replies::{
    PortalChoice, PortalClaimed, PortalCompleted, PortalDecision, PortalIntent, RequestStatus,
};
use std::{
    path::Path,
    sync::{Mutex, OnceLock},
};

pub(crate) mod ledger;

use crate::{
    daemon_runtime::DaemonRuntime,
    error::{DomainError, ErrorOperation},
    model::{ConnectStatus, ConnectivityStatus, PrimaryConnectionIdentity},
};

pub(crate) fn invalid(message: &str) -> anyhow::Error {
    DomainError::validation(ErrorOperation::Connectivity, message).into()
}

pub(crate) fn now_ms() -> u64 {
    crate::cache::now_ms()
}

// Reject credentials, control characters, browser pseudo-schemes and parser repairs.
// NetworkManager's configured URL is not inherently safe to pass to a browser.
fn safe_url(value: &str) -> Option<String> {
    if value.len() > 4096
        || value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    // Preserve the portal probe rule: HTTPS cannot be intercepted safely.
    if !value.starts_with("http://") {
        return None;
    }
    let parsed = url::Url::parse(value).ok()?;
    if parsed.host_str().is_none() || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    Some(parsed.into())
}

pub(crate) fn episode(nm_owner: &str, status: &ConnectivityStatus) -> Result<String> {
    episode_context(nm_owner, status).map(|(episode, _)| episode)
}

fn episode_context<'a>(
    nm_owner: &str,
    status: &'a ConnectivityStatus,
) -> Result<(String, &'a PrimaryConnectionIdentity)> {
    let primary = status
        .primary_connection
        .as_ref()
        .ok_or_else(|| invalid("no primary connection"))?;
    if nm_owner.is_empty() || primary.path == "/" || primary.uuid.is_empty() {
        return Err(invalid("primary connection identity is unavailable"));
    }
    // NM's unique bus owner fences restarts; the active-object path fences reconnects.
    let episode = serde_json::to_string(&(nm_owner, &primary.path, &primary.uuid))?;
    Ok((episode, primary))
}

pub(crate) fn validate(
    params: &PrepareParams,
    nm_owner: &str,
    status: &ConnectivityStatus,
    proof: Option<&RequestStatus>,
    now: u64,
) -> Result<PortalIntent> {
    let (episode, current) = episode_context(nm_owner, status)?;
    if params.mode == PortalMode::Automatic {
        // The probe usually finishes after the link: the verdict must be current,
        // the proof only names the activation it has to belong to.
        let activated = proof
            .and_then(activated_by)
            .is_some_and(|(path, uuid)| path == current.path && uuid == current.uuid);
        if params.fallback || !status.captive_portal || !activated {
            return Err(invalid(
                "automatic portal launch requires this caller's successful connect on the current captive connection",
            ));
        }
    } else if params.connect_request_id.is_some() {
        return Err(invalid(
            "manual portal launch does not take a connect request",
        ));
    }
    Ok(PortalIntent {
        launch_id: crate::random::random_uuid_v4()?,
        episode,
        url: status
            .check_uri
            .as_deref()
            .and_then(safe_url)
            .unwrap_or_else(|| "http://neverssl.com/".into()),
        reason: params.mode,
        expires_at_ms: now.saturating_add(10_000),
    })
}

/// Path and UUID of the connection that a finished connect request activated.
fn activated_by(proof: &RequestStatus) -> Option<(String, String)> {
    let RequestStatus::Finished {
        stream: Stream::WifiConnect,
        event,
        ..
    } = proof
    else {
        return None;
    };
    let Data::WifiConnect(ConnectEvent::Succeeded { result, .. }) = Event::read(event).ok()??.data
    else {
        return None;
    };
    let active = result
        .active_connection
        .filter(|_| result.status == ConnectStatus::Connected)?;
    Some((active.path, active.uuid))
}

pub(crate) fn prepare(
    runtime: &DaemonRuntime,
    owner: Option<&str>,
    params: PrepareParams,
) -> Result<PortalDecision> {
    let owner = owner.ok_or_else(|| invalid("portal launch requires a transport owner"))?;
    let proof = match (&params.mode, &params.connect_request_id) {
        (PortalMode::Automatic, Some(id)) if !id.is_empty() && id.len() <= 256 => {
            Some(runtime.request_status(id, Some(owner)))
        }
        (PortalMode::Automatic, _) => {
            return Err(invalid(
                "automatic portal launch requires a connect request",
            ));
        }
        _ => None,
    };
    let (nm_owner, status) =
        runtime.call_read(ErrorOperation::Connectivity, |nm| nm.portal_snapshot())?;
    let now = now_ms();
    let intent = validate(&params, &nm_owner, &status, proof.as_ref(), now)?;
    let fallback = params.fallback;
    let intent =
        runtime.with_portal_ledger(|ledger| ledger.reserve(intent, owner, fallback, now))?;
    match &intent {
        Some(intent) => tracing::info!(
            launch_id = %intent.launch_id,
            reason = ?intent.reason,
            url = %intent.url,
            fallback,
            captive_portal = status.captive_portal,
            connect_request_id = params.connect_request_id.as_deref(),
            "portal launch prepared"
        ),
        None => tracing::info!(
            reason = ?params.mode,
            connect_request_id = params.connect_request_id.as_deref(),
            "portal launch suppressed: this connection already had its automatic one"
        ),
    }
    Ok(PortalDecision {
        decision: if intent.is_some() {
            PortalChoice::Launch
        } else {
            PortalChoice::Suppressed
        },
        intent,
    })
}

/// A refused step explains a sign-in page that never opened.
pub(crate) fn log_refusal<T>(step: &str, result: Result<T>) -> Result<T> {
    result.inspect_err(|error| {
        tracing::warn!(step, error = %crate::error::err_chain(error), "portal launch refused");
    })
}

/// Opened when it is first needed; an error stays until the daemon starts again.
#[derive(Default)]
pub(crate) struct PortalLedger(OnceLock<Mutex<Result<ledger::Ledger, String>>>);

impl PortalLedger {
    pub(crate) fn with<T>(
        &self,
        path: Option<&Path>,
        action: impl FnOnce(&mut ledger::Ledger) -> Result<T>,
    ) -> Result<T> {
        let ledger = self.0.get_or_init(|| {
            let opened = path
                .ok_or_else(|| invalid("XDG_RUNTIME_DIR required for portal launch policy"))
                .and_then(|path| ledger::Ledger::open(path.to_owned()));
            Mutex::new(opened.map_err(|error| error.to_string()))
        });
        let mut guard = ledger
            .lock()
            .map_err(|_| invalid("portal ledger poisoned"))?;
        action(guard.as_mut().map_err(|e| invalid(e))?)
    }
}

pub(crate) fn claim(
    runtime: &DaemonRuntime,
    owner: Option<&str>,
    params: ClaimParams,
) -> Result<PortalClaimed> {
    let owner = owner.ok_or_else(|| invalid("portal claim requires a transport owner"))?;
    let (nm_owner, status) =
        runtime.call_read(ErrorOperation::Connectivity, |nm| nm.portal_snapshot())?;
    let episode = episode(&nm_owner, &status)?;
    let intent = runtime.with_portal_ledger(|ledger| {
        ledger.claim(
            &params.launch_id,
            owner,
            &episode,
            status.captive_portal,
            now_ms(),
        )
    })?;
    tracing::info!(launch_id = %intent.launch_id, reason = ?intent.reason, "portal launch claimed");
    Ok(PortalClaimed { intent })
}

pub(crate) fn complete(
    runtime: &DaemonRuntime,
    owner: Option<&str>,
    params: CompleteParams,
) -> Result<PortalCompleted> {
    let owner = owner.ok_or_else(|| invalid("portal completion requires a transport owner"))?;
    runtime
        .with_portal_ledger(|ledger| ledger.complete(&params.launch_id, owner, params.outcome))?;
    tracing::info!(launch_id = %params.launch_id, outcome = ?params.outcome, "portal launch completed");
    Ok(PortalCompleted {
        launch_id: params.launch_id,
        outcome: params.outcome,
    })
}

#[cfg(test)]
mod tests {
    use super::ledger::Mode;
    use super::{episode, safe_url, validate};
    use crate::model::{ConnectivityStatus, ConnectivityStatusExt, PrimaryConnectionIdentity};
    use crate::test_support::messages::connect_succeeded;
    use nm_api::events::{ConnectEvent, Data};
    use nm_api::params::PrepareParams;
    use nm_api::registry::Stream;
    use nm_api::replies::RequestStatus;

    pub(super) fn status() -> ConnectivityStatus {
        ConnectivityStatus::from_nm_code(2).with_portal_context(
            Some("http://probe.example/check".into()),
            true,
            true,
            Some(PrimaryConnectionIdentity {
                path: "/active/1".into(),
                uuid: "profile-one".into(),
                id: "Cafe".into(),
                connection_type: "802-11-wireless".into(),
                type_name: None,
                device_iface: Some("wlan0".into()),
            }),
        )
    }
    fn params(mode: Mode) -> PrepareParams {
        PrepareParams {
            mode,
            connect_request_id: (mode == Mode::Automatic).then(|| "connect-1".into()),
            fallback: false,
        }
    }
    fn proof(status: &ConnectivityStatus) -> RequestStatus {
        proof_with(status.primary_connection.clone())
    }
    fn proof_with(active: Option<Box<PrimaryConnectionIdentity>>) -> RequestStatus {
        let mut event = connect_succeeded("connect-1");
        let Data::WifiConnect(ConnectEvent::Succeeded { result, .. }) = &mut event.data else {
            unreachable!()
        };
        result.active_connection = active;
        RequestStatus::Finished {
            request_id: "connect-1".into(),
            stream: Stream::WifiConnect,
            event: event.into_value(),
            operation_revision: 3,
        }
    }
    #[test]
    fn automatic_proof_and_episode_identity_follow_the_current_network_not_its_label() {
        let mut status = status();
        let p = params(Mode::Automatic);
        assert!(validate(&p, ":1.4", &status, Some(&proof(&status)), 100).is_ok());
        assert!(validate(&p, ":1.4", &status, None, 100).is_err());
        let mut stale = status.primary_connection.clone().unwrap();
        stale.path = "/active/2".into();
        let stale = proof_with(Some(stale));
        assert!(validate(&p, ":1.4", &status, Some(&stale), 100).is_err());
        let unidentified = proof_with(None);
        assert!(validate(&p, ":1.4", &status, Some(&unidentified), 100).is_err());
        let mut full = status.clone();
        full.captive_portal = false;
        assert!(validate(&p, ":1.4", &full, Some(&proof(&status)), 100).is_err());

        let first = episode(":1.4", &status).unwrap();
        status.primary_connection.as_mut().unwrap().id = "Renamed".into();
        assert_eq!(first, episode(":1.4", &status).unwrap());
        assert_ne!(first, episode(":1.5", &status).unwrap());
        status.primary_connection.as_mut().unwrap().path = "/active/2".into();
        assert_ne!(first, episode(":1.4", &status).unwrap());
        for mode in [Mode::Automatic, Mode::Manual] {
            assert!(validate(&params(mode), "", &status, Some(&proof(&status)), 100).is_err());
        }
        let reject = |current: &ConnectivityStatus| {
            assert!(episode(":1.4", current).is_err());
            for mode in [Mode::Automatic, Mode::Manual] {
                assert!(
                    validate(&params(mode), ":1.4", current, Some(&proof(current)), 100).is_err()
                );
            }
        };
        status.primary_connection.as_mut().unwrap().path = "/".into();
        reject(&status);
        status.primary_connection.as_mut().unwrap().path = "/active/2".into();
        status.primary_connection.as_mut().unwrap().uuid.clear();
        reject(&status);
        status.primary_connection = None;
        reject(&status);
    }
    #[test]
    fn url_policy_never_forwards_browser_pseudo_schemes_or_credentials() {
        for value in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://example.org/probe",
            "--app=x",
            "http://u:p@host/",
            "http://a\\b/",
            "http://host/\n",
            "data:text/plain,a",
        ] {
            assert!(safe_url(value).is_none(), "{value}");
        }
        assert_eq!(
            safe_url("http://example.org/a?b=c").unwrap(),
            "http://example.org/a?b=c"
        );
        let mut status = status();
        status.check_uri = Some("file:///etc/passwd".into());
        let intent = validate(&params(Mode::Manual), ":1.4", &status, None, 100).unwrap();
        assert_eq!(intent.url, "http://neverssl.com/");
        assert_eq!(intent.expires_at_ms, 10_100);
    }
}
