use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use nm_api::events::{HotspotEvent, Phase};
use nm_api::params::HotspotStartParams;
use nm_api::registry::Stream;
use nm_api::replies::Started;
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::application::Application;
use crate::daemon_event::{Endings, OperationEvents, started};
use crate::daemon_runtime::{DaemonRuntime, TaskKind};
use crate::error::ErrorOperation;
use crate::model::{HotspotSecurity, WifiBand};
use crate::nm::HotspotRequest;

const ENDINGS: Endings<HotspotEvent> = Endings {
    operation: ErrorOperation::HotspotOperation,
    failed: HotspotEvent::Failed,
    cancelled: HotspotEvent::Cancelled,
    cancellation_message: "Hotspot start was cancelled",
};

/// The passphrase only ever arrives over the protected D-Bus/JSON transport and is never
/// logged.
fn hotspot_request(params: HotspotStartParams) -> HotspotRequest {
    HotspotRequest {
        ssid: params.ssid.filter(|ssid| !ssid.is_empty()),
        passphrase: params.passphrase.filter(|value| !value.is_empty()),
        security: params.security.unwrap_or(HotspotSecurity::WpaPsk),
        band: params.band.unwrap_or(WifiBand::Auto),
        channel: params.channel.filter(|channel| *channel > 0),
        hidden: params.hidden,
        device: params.device.filter(|device| !device.is_empty()),
    }
}

pub(crate) fn start(
    runtime: &Arc<DaemonRuntime>,
    params: HotspotStartParams,
    owner: Option<String>,
    emitter: SignalEmitter<'static>,
) -> Result<Started> {
    let request = hotspot_request(params);
    let request_id = runtime.start_cancellable(
        "hotspot",
        TaskKind::Hotspot,
        owner,
        None,
        move |nm, cancellation, request_id| {
            run_hotspot_worker(nm, request_id, &request, cancellation, &emitter);
        },
    )?;
    Ok(started(
        Stream::Hotspot,
        request_id,
        "Hotspot start requested; listen for Event('hotspot', event_json) signals",
    ))
}

fn run_hotspot_worker(
    nm: &crate::nm::Nm,
    request_id: &str,
    request: &HotspotRequest,
    cancellation: &AtomicBool,
    emitter: &SignalEmitter<'static>,
) {
    let events = OperationEvents::new(emitter, request_id);
    events.event(HotspotEvent::Started {
        phase: Phase::Preparing,
    });
    events.event(HotspotEvent::Progress {
        phase: Phase::Activating,
    });

    let result = Application::new(nm)
        .start_hotspot(request, Some(cancellation))
        .and_then(|result| nm.ensure_current_owner().map(|()| result));
    // A late success must not leave a cancelled hotspot broadcasting.
    let stop = |result: &crate::model::HotspotStartResult| {
        let stopped = Application::new(nm).stop_hotspot();
        tracing::info!(
            %request_id,
            ssid = result.hotspot.ssid.as_deref().unwrap_or("unknown"),
            stopped = stopped.is_ok(),
            "stopped hotspot that activated after cancellation"
        );
    };
    events.finish(
        result,
        cancellation,
        stop,
        |result| HotspotEvent::Succeeded {
            phase: Phase::Complete,
            result: Box::new(result),
        },
        &ENDINGS,
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn late_cancellation_stops_the_hotspot_and_emits_only_cancelled() -> anyhow::Result<()> {
        use crate::test_support::workflows::{ACTIVE, FakeNm, Outcome, isolated};
        isolated(
            concat!(
                module_path!(),
                "::late_cancellation_stops_the_hotspot_and_emits_only_cancelled"
            ),
            || {
                let fake = FakeNm::new([Outcome::CancelOnSuccess], false)?;
                let cancellation = fake.cancellation();
                let request = super::hotspot_request(serde_json::from_str(
                    r#"{"ssid":"Test","passphrase":"test password"}"#,
                )?);
                let event = fake.terminal_event(|emitter| {
                    super::run_hotspot_worker(
                        &fake.nm,
                        "late-hotspot",
                        &request,
                        &cancellation,
                        &emitter,
                    )
                })?;
                assert_eq!(event["event"], "cancelled");
                assert_eq!(event["request_id"], "late-hotspot");
                let state = fake.state.lock().unwrap();
                assert_eq!(state.deactivated, [ACTIVE]);
                assert_eq!(state.deleted, 1);
                Ok(())
            },
        )
    }
}
