use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Weak};

use anyhow::{Result, bail};
use nm_api::events::{Attempt, ConnectEvent, ConnectFailed, Data, Event};
use nm_api::params::ConnectTargetParams;
use nm_api::registry::Stream;
use nm_api::replies::Started;
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::application::{Application, ConnectOutcome, ConnectRequest, ConnectStep};
use crate::daemon_event::{publish, request_event, send, started};
use crate::daemon_runtime::{ConnectAttemptKey, DaemonRuntime, TaskKind};
use crate::error::{DomainError, ErrorCodeExt, ErrorOperation, ErrorReport};
use crate::model::{
    ConnectPhase, ConnectTargetIdentity, ConnectTargetIdentityExt, WepKeyType, WifiConnectTarget,
    WifiConnectTargetExt, connect_target_for_network_key,
};
use crate::nm::Nm;

/// Builds a request around an exact target, for callers that resolved the
/// network themselves rather than through an opaque network key.
pub(crate) fn connect_target_params(
    target: WifiConnectTarget,
    password: Option<String>,
    wep_key_type: Option<WepKeyType>,
) -> ConnectTargetParams {
    ConnectTargetParams {
        target: Some(target),
        password,
        wep_key_type,
        ..ConnectTargetParams::default()
    }
}

fn validated_identity(params: &ConnectTargetParams) -> Result<ConnectTargetIdentity> {
    match (&params.key, &params.target) {
        (Some(key), None) => {
            let target = connect_target_for_network_key(key, None)?;
            Ok(ConnectTargetIdentity::from_target(&target, Some(key)))
        }
        (None, Some(target)) => {
            target.validate()?;
            Ok(ConnectTargetIdentity::from_target(target, None))
        }
        (Some(_), Some(_)) => {
            bail!("connect request must provide either key or target, not both")
        }
        (None, None) => bail!("connect request must provide key or target"),
    }
}

fn attempt_key(
    params: &ConnectTargetParams,
    identity: &ConnectTargetIdentity,
) -> Result<ConnectAttemptKey> {
    let identity = identity.network_key.clone().unwrap_or_else(|| {
        format!(
            "{}:{}:{}",
            identity.ssid_hex,
            identity.device_iface.as_deref().unwrap_or_default(),
            identity.bssid.as_deref().unwrap_or_default()
        )
    });
    let supplied_credentials = params.password.is_some() || params.enterprise.is_some();
    let credential_material = serde_json::to_vec(params)?;
    Ok(ConnectAttemptKey::new(
        identity,
        &credential_material,
        supplied_credentials,
    ))
}

fn connect_request(params: ConnectTargetParams, nm: &Nm) -> Result<ConnectRequest> {
    if let Some(mut target) = params.target {
        if params.remember.is_some() {
            target.profile.remember = params.remember;
        }
        return Ok(ConnectRequest::single(
            target,
            params.password,
            params.wep_key_type,
        ));
    }
    let enterprise_identity = params.enterprise_identity.or_else(|| {
        params
            .enterprise
            .as_ref()
            .and_then(|enterprise| enterprise.identity.clone())
    });
    let mut request = Application::new(nm).connect_request_for_key(
        params.key.as_deref().unwrap_or_default(),
        params.password,
        params.wep_key_type,
        enterprise_identity,
    )?;
    for candidate in std::iter::once(&mut request.candidate).chain(&mut request.alternatives) {
        candidate.target.profile.remember = params.remember;
    }
    if let Some(enterprise) = params.enterprise {
        for candidate in std::iter::once(&mut request.candidate).chain(&mut request.alternatives) {
            let mut enterprise = enterprise.clone();
            enterprise.key_mgmt = enterprise
                .key_mgmt
                .or_else(|| candidate.target.enterprise.take()?.key_mgmt);
            candidate.target.enterprise = Some(enterprise);
        }
    }
    Ok(request)
}

pub(crate) fn start_connect_target(
    runtime: &Arc<DaemonRuntime>,
    params: ConnectTargetParams,
    owner: Option<String>,
    emitter: SignalEmitter<'static>,
) -> Result<Started> {
    let requested_identity = validated_identity(&params).map_err(connect_validation_error)?;
    let target_ssid = requested_identity.ssid_bytes.clone();
    let attempt = runtime.begin_connect_attempt(
        attempt_key(&params, &requested_identity).map_err(connect_validation_error)?,
    )?;
    let target_display = crate::model::display_ssid(&target_ssid);
    let network_key = params.key.clone();
    let terminal_runtime = Arc::downgrade(runtime);
    let terminal_owner = owner.clone();
    let request_id = runtime.start_cancellable(
        "connect",
        TaskKind::Connect,
        owner,
        Some(target_ssid),
        move |nm, cancel_flag, request_id| match run_connect_worker(
            nm,
            request_id,
            params,
            cancel_flag,
            &emitter,
            &terminal_runtime,
            terminal_owner.as_deref(),
        ) {
            Ok(outcome) => {
                let (reason, succeeded) = match &outcome {
                    ConnectOutcome::Succeeded(_) => (None, true),
                    ConnectOutcome::Failed { result, .. } => (result.reason, false),
                    ConnectOutcome::Cancelled { .. } => (None, false),
                };
                attempt.finish(reason, succeeded);
            }
            Err(error) => {
                let report = ErrorReport::from_error(&error, ErrorOperation::Connect);
                attempt.finish(report.code.connect_reason(), false);
                emit_connect_failure(
                    &emitter,
                    request_id,
                    &requested_identity,
                    &report,
                    &terminal_runtime,
                    terminal_owner.as_deref(),
                );
            }
        },
    )?;
    tracing::info!(
        %request_id,
        ?network_key,
        ssid = %target_display,
        "accepted correlated Wi-Fi connection request"
    );
    Ok(started(
        Stream::WifiConnect,
        request_id,
        "Wi-Fi connection started; listen for Event('wifi.connect', event_json) signals",
    ))
}

fn connect_validation_error(error: anyhow::Error) -> anyhow::Error {
    DomainError::validation(ErrorOperation::Connect, &error)
        .with_cause(error)
        .into()
}

fn run_connect_worker(
    nm: &Nm,
    request_id: &str,
    params: ConnectTargetParams,
    cancel_flag: &AtomicBool,
    emitter: &SignalEmitter<'static>,
    terminal_runtime: &Weak<DaemonRuntime>,
    terminal_owner: Option<&str>,
) -> Result<ConnectOutcome> {
    let request = connect_request(params, nm)?;
    Application::new(nm).connect(&request, Some(cancel_flag), |step| {
        emit_connect_step(emitter, request_id, step, terminal_runtime, terminal_owner)
    })
}

fn emit_connect_step(
    emitter: &SignalEmitter<'static>,
    request_id: &str,
    step: &ConnectStep,
    terminal_runtime: &Weak<DaemonRuntime>,
    terminal_owner: Option<&str>,
) -> Result<()> {
    log_connect_step(request_id, step);
    let event = request_event(request_id, connect_event(step));
    // Publish recovery/portal proof before notifying clients that may immediately
    // prepare a portal intent or recover a missed event.
    let Some(runtime) = terminal_runtime.upgrade() else {
        return send(emitter, event);
    };
    if is_terminal(&event) {
        emit_retained_connect_terminal(&runtime, emitter, request_id, terminal_owner, event);
        return Ok(());
    }
    match runtime.store_connect_progress(request_id, terminal_owner, event) {
        Some(stored) => send(emitter, stored),
        None => Ok(()),
    }
}

fn is_terminal(event: &Event) -> bool {
    matches!(
        event.data,
        Data::WifiConnect(
            ConnectEvent::Succeeded { .. }
                | ConnectEvent::Failed(_)
                | ConnectEvent::Cancelled { .. }
        )
    )
}

/// Normal completion and worker failure must publish the same retained proof.
/// Delivery failure cannot overwrite it, and expired proof stays suppressed.
fn emit_retained_connect_terminal(
    runtime: &DaemonRuntime,
    emitter: &SignalEmitter<'static>,
    request_id: &str,
    owner: Option<&str>,
    event: Event,
) {
    let stored = runtime.store_terminal_result(request_id, owner.map(ToString::to_string), event);
    if let Some(stored) = stored
        && let Err(error) = send(emitter, stored)
    {
        tracing::warn!(%error, "could not deliver retained connection terminal");
    }
}

fn log_connect_step(request_id: &str, step: &ConnectStep) {
    match step {
        ConnectStep::Started { .. } | ConnectStep::Progress { .. } => {}
        ConnectStep::Finished {
            outcome: ConnectOutcome::Succeeded(result),
            ..
        } => {
            let connectivity_state = result
                .connectivity
                .as_ref()
                .map_or("unavailable", |status| status.state.as_str());
            let connectivity_code = result.connectivity.as_ref().map(|status| status.code);
            tracing::info!(
                %request_id,
                ssid = %result.ssid,
                connectivity_state,
                ?connectivity_code,
                suggest_open_portal = result.suggest_open_portal,
                "emitting correlated Wi-Fi connection success"
            );
        }
        ConnectStep::Finished {
            outcome: ConnectOutcome::Failed { result, error },
            ..
        } => tracing::warn!(
            %request_id,
            ssid = %result.ssid,
            reason = ?result.reason,
            code = ?error.code,
            "emitting correlated Wi-Fi connection failure"
        ),
        ConnectStep::Cancelled { .. }
        | ConnectStep::Finished {
            outcome: ConnectOutcome::Cancelled { .. },
            ..
        } => {
            tracing::info!(%request_id, "emitting correlated Wi-Fi connection cancellation");
        }
    }
}

fn connect_event(step: &ConnectStep) -> ConnectEvent {
    match step {
        ConnectStep::Started {
            phase,
            target,
            message,
        } => ConnectEvent::Started {
            phase: *phase,
            target: (*target).clone(),
            message: message.to_string().into(),
        },
        ConnectStep::Progress {
            phase,
            target,
            message,
            candidate,
            previous_reason,
        } => ConnectEvent::Progress {
            phase: *phase,
            target: (*target).clone(),
            message: message.to_string().into(),
            candidate: candidate.cloned(),
            previous_reason: *previous_reason,
        },
        ConnectStep::Finished {
            phase,
            target,
            outcome: ConnectOutcome::Succeeded(result),
        } => ConnectEvent::Succeeded {
            phase: *phase,
            target: (*target).clone(),
            result: Box::new(result.clone()),
        },
        ConnectStep::Finished {
            phase,
            target,
            outcome: ConnectOutcome::Failed { result, error },
        } => {
            let mut failure = error.failure();
            failure.message = result.message.clone();
            ConnectEvent::Failed(Box::new(ConnectFailed {
                phase: *phase,
                target: (*target).clone(),
                reason: result.reason,
                failure,
                attempt: Attempt::Tried {
                    result: Box::new(result.clone()),
                },
            }))
        }
        ConnectStep::Cancelled {
            phase,
            target,
            message,
        }
        | ConnectStep::Finished {
            phase,
            target,
            outcome: ConnectOutcome::Cancelled { message },
        } => ConnectEvent::Cancelled {
            phase: *phase,
            target: (*target).clone(),
            message: message.clone().into(),
        },
    }
}

/// The failure of an attempt that never reached an access point.
fn emit_connect_failure(
    emitter: &SignalEmitter<'static>,
    request_id: &str,
    target: &ConnectTargetIdentity,
    report: &ErrorReport,
    terminal_runtime: &Weak<DaemonRuntime>,
    terminal_owner: Option<&str>,
) {
    let reason = report.code.connect_reason();
    let event = request_event(
        request_id,
        ConnectEvent::Failed(Box::new(ConnectFailed {
            phase: ConnectPhase::Failed,
            target: target.clone(),
            reason,
            failure: report.failure(),
            attempt: Attempt::NotTried {
                recovery_prompt: reason
                    .and_then(crate::model::prompts::recovery)
                    .map(Box::new),
            },
        })),
    );
    if let Some(runtime) = terminal_runtime.upgrade() {
        emit_retained_connect_terminal(&runtime, emitter, request_id, terminal_owner, event);
    } else {
        publish(emitter, event);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ConnectOutcome, ConnectPhase, ConnectStep, ConnectTargetIdentity, connect_event,
        connect_request, connect_target_params, request_event, validated_identity,
    };
    use crate::error::{DomainError, ErrorOperation, ErrorReport};
    use crate::model::{
        ConnectEnginePath, ConnectFailureReason, ConnectResult, ConnectResultExt,
        ConnectTargetIdentityExt, WifiConnectTarget, example_connect_target,
    };
    use serde_json::json;

    #[test]
    fn target_validation_rejects_ambiguous_missing_and_invalid_selectors() -> anyhow::Result<()> {
        let mut params = connect_target_params(example_connect_target(false), None, None);
        assert_eq!(validated_identity(&params)?.ssid_bytes, b"Example");
        params.key = Some("ssid-hex:4578616d706c65".into());
        assert!(validated_identity(&params).is_err());
        params.target = None;
        assert_eq!(validated_identity(&params)?.ssid_bytes, b"Example");
        for malformed in ["zz", "4", "457", "4é5"] {
            params.key = Some(format!("ssid-hex:{malformed}"));
            assert!(validated_identity(&params).is_err(), "{malformed}");
        }
        params.key = None;
        assert!(validated_identity(&params).is_err());
        for invalid in [
            json!({"ssid": "Example", "bssid": "not-a-mac"}),
            json!({"ssid": "x".repeat(33), "ssid_bytes": vec![b'x'; 33]}),
        ] {
            assert!(serde_json::from_value::<WifiConnectTarget>(invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn connect_payloads_preserve_common_and_variant_specific_fields() {
        let target =
            ConnectTargetIdentity::from_target(&example_connect_target(false), Some("key"));
        let phase = ConnectPhase::Starting;
        let message = "message";
        let success =
            ConnectResult::connected("Example", "connected", ConnectEnginePath::Dbus, None);
        let failure = ConnectResult::failed(
            "Example",
            ConnectFailureReason::ValidationError,
            "bad target",
        );
        let error = ErrorReport::from_error(
            &DomainError::validation(ErrorOperation::Connect, "bad target").into(),
            ErrorOperation::Connect,
        );
        let success_data = json!({"result": success});
        let failure_data = json!({"result":failure,"reason":failure.reason,"message":failure.message,"code":error.code,"details":error.api_details()});
        let success = ConnectOutcome::Succeeded(success);
        let failure = ConnectOutcome::Failed {
            result: failure,
            error,
        };
        let cancelled = ConnectOutcome::Cancelled {
            message: message.into(),
        };
        for (name, event, mut expected) in [
            (
                "started",
                ConnectStep::Started {
                    phase,
                    target: &target,
                    message,
                },
                json!({"message":message}),
            ),
            (
                "progress",
                ConnectStep::Progress {
                    phase,
                    target: &target,
                    message,
                    candidate: None,
                    previous_reason: None,
                },
                json!({"message":message,"candidate":null,"previous_reason":null}),
            ),
            (
                "cancelled",
                ConnectStep::Cancelled {
                    phase,
                    target: &target,
                    message: message.into(),
                },
                json!({"message":message}),
            ),
            (
                "cancelled",
                ConnectStep::Finished {
                    phase,
                    target: &target,
                    outcome: &cancelled,
                },
                json!({"message":message}),
            ),
            (
                "succeeded",
                ConnectStep::Finished {
                    phase: ConnectPhase::Connected,
                    target: &target,
                    outcome: &success,
                },
                success_data,
            ),
            (
                "failed",
                ConnectStep::Finished {
                    phase: ConnectPhase::Failed,
                    target: &target,
                    outcome: &failure,
                },
                failure_data,
            ),
        ] {
            expected["target"] = json!(target);
            expected["phase"] = json!(match name {
                "succeeded" => ConnectPhase::Connected,
                "failed" => ConnectPhase::Failed,
                _ => phase,
            });
            let event = request_event("connect-test", connect_event(&event)).into_value();
            assert_eq!(event["request_id"], "connect-test");
            assert_eq!((&event["event"], &event["data"]), (&json!(name), &expected));
        }
    }

    #[test]
    fn resolved_candidates_retain_enterprise_overrides() -> anyhow::Result<()> {
        let fake = crate::test_support::workflows::FakeNm::new([], false)?;
        let networks = fake
            .nm
            .network_entries_for_access_points(fake.nm.list_all_access_points()?)?;
        let params = serde_json::from_value::<super::ConnectTargetParams>(json!({
            "key": networks[0].key,
            "remember": false,
            "enterprise": {"identity": "alice", "domain_suffix_match": "example.test"}
        }))?;
        let request = connect_request(params, &fake.nm)?;
        let enterprise = request
            .candidate
            .target
            .enterprise
            .as_ref()
            .expect("enterprise options");
        assert_eq!(enterprise.identity.as_deref(), Some("alice"));
        assert_eq!(
            enterprise.domain_suffix_match.as_deref(),
            Some("example.test")
        );
        assert!(
            std::iter::once(&request.candidate)
                .chain(&request.alternatives)
                .all(|candidate| candidate.target.profile.remember == Some(false))
        );
        assert!(request.candidate.band.is_some());
        assert!(!request.alternatives.is_empty());
        assert!(
            request
                .alternatives
                .iter()
                .all(|candidate| { json!(candidate.target.enterprise) == json!(enterprise) })
        );
        Ok(())
    }
}
