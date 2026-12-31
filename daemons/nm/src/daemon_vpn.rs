use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::Result;
use nm_api::events::{Phase, VpnEvent};
use nm_api::methods::Method;
use nm_api::params::{VpnConnectParams, VpnSelectParams};
use nm_api::registry::Stream;
use nm_api::replies::Started;
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::application::Application;
use crate::daemon_event::{Endings, OperationEvents, started};
use crate::daemon_runtime::{DaemonRuntime, TaskKind};
use crate::error::{DomainError, ErrorOperation};
use crate::model::{SelectionKind, VpnDisconnectResult, VpnSelector};

const DEFAULT_TIMEOUT_SECS: u64 = 45;
const MAX_TIMEOUT_SECS: u64 = 300;

const ENDINGS: Endings<VpnEvent> = Endings {
    operation: ErrorOperation::VpnOperation,
    failed: VpnEvent::Failed,
    cancelled: VpnEvent::Cancelled,
    cancellation_message: "VPN activation was cancelled",
};

fn selector(uuid: Option<String>, path: Option<String>) -> VpnSelector {
    VpnSelector {
        uuid: nonempty(uuid),
        path: nonempty(path),
    }
}

fn selector_and_timeout(params: VpnConnectParams) -> Result<(VpnSelector, Duration)> {
    let selector = selector(params.uuid, params.path);
    SelectionKind::Vpn.validate(selector.uuid.as_deref(), selector.path.as_deref())?;
    let timeout = params.timeout.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if timeout == 0 || timeout > MAX_TIMEOUT_SECS {
        return Err(DomainError::validation(
            ErrorOperation::VpnOperation,
            format!("timeout must be between 1 and {MAX_TIMEOUT_SECS} seconds"),
        )
        .with_detail("timeout", timeout)
        .into());
    }
    Ok((selector, Duration::from_secs(timeout)))
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

pub(crate) fn disconnect(
    runtime: &Arc<DaemonRuntime>,
    params: VpnSelectParams,
) -> Result<VpnDisconnectResult> {
    let selector = selector(params.uuid, params.path);
    runtime.call_application(Method::VpnDisconnect, move |application| {
        application.disconnect_vpn(&selector)
    })
}

pub(crate) fn start_connect(
    runtime: &Arc<DaemonRuntime>,
    params: VpnConnectParams,
    owner: Option<String>,
    emitter: SignalEmitter<'static>,
) -> Result<Started> {
    let (selector, timeout) = selector_and_timeout(params)?;
    let request_id = runtime.start_cancellable(
        "vpn",
        TaskKind::Vpn,
        owner,
        None,
        move |nm, cancellation, request_id| {
            run_vpn_worker(nm, request_id, &selector, timeout, cancellation, &emitter);
        },
    )?;
    Ok(started(
        Stream::Vpn,
        request_id,
        "VPN activation started; listen for Event('vpn', event_json) signals",
    ))
}

fn run_vpn_worker(
    nm: &crate::nm::Nm,
    request_id: &str,
    selector: &VpnSelector,
    timeout: Duration,
    cancellation: &AtomicBool,
    emitter: &SignalEmitter<'static>,
) {
    let events = OperationEvents::new(emitter, request_id);
    events.event(VpnEvent::Started {
        phase: Phase::Preparing,
        uuid: selector.uuid.clone(),
        path: selector.path.clone(),
    });
    events.event(VpnEvent::Progress {
        phase: Phase::Activating,
    });

    let result = Application::new(nm)
        .connect_vpn(selector, timeout, Some(cancellation))
        .and_then(|result| nm.ensure_current_owner().map(|()| result));
    let disconnect = |result: &crate::model::VpnActivationResult| {
        let _ = Application::new(nm).disconnect_vpn(selector);
        tracing::info!(%request_id, id = %result.vpn.id, "disconnected VPN that connected after cancellation");
    };
    events.finish(
        result,
        cancellation,
        disconnect,
        |result| VpnEvent::Succeeded {
            phase: Phase::Complete,
            result: Box::new(result),
        },
        &ENDINGS,
    );
}

#[cfg(test)]
mod tests {
    use super::selector_and_timeout;
    use nm_api::params::VpnConnectParams;

    #[test]
    fn late_cancellation_disconnects_the_vpn_without_deleting_its_profile() -> anyhow::Result<()> {
        use crate::test_support::workflows::{ACTIVE, FakeNm, Outcome, isolated};
        for rejected in [0, 301] {
            assert!(
                selector_and_timeout(connect(&format!(r#"{{"uuid":"u","timeout":{rejected}}}"#)))
                    .is_err()
            );
        }
        assert!(selector_and_timeout(connect(r#"{"uuid":"u","timeout":300}"#)).is_ok());
        isolated(
            concat!(
                module_path!(),
                "::late_cancellation_disconnects_the_vpn_without_deleting_its_profile"
            ),
            || {
                let fake = FakeNm::new([Outcome::CancelOnSuccess], true)?;
                let cancellation = fake.cancellation();
                let (selector, timeout) =
                    selector_and_timeout(connect(r#"{"uuid":"test-vpn","timeout":1}"#))?;
                let event = fake.terminal_event(|emitter| {
                    super::run_vpn_worker(
                        &fake.nm,
                        "late-vpn",
                        &selector,
                        timeout,
                        &cancellation,
                        &emitter,
                    )
                })?;
                assert_eq!(event["event"], "cancelled", "{event}");
                assert_eq!(event["request_id"], "late-vpn");
                let state = fake.state.lock().unwrap();
                assert_eq!(state.deactivated, [ACTIVE]);
                assert_eq!(state.deleted, 0);
                Ok(())
            },
        )
    }

    fn connect(json: &str) -> VpnConnectParams {
        serde_json::from_str(json).expect("connect params")
    }
}
