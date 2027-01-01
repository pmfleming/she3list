use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::Result;
use nm_api::events::ScanEvent;
use nm_api::params::ScanParams;
use nm_api::registry::Stream;
use nm_api::replies::Started;
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::application::{Application, PreparedScanRequest, ScanRequest, ScanStep};
use crate::daemon_event::{Endings, OperationEvents, request_event, send, started};
use crate::daemon_runtime::{DaemonRuntime, TaskKind};
use crate::error::ErrorOperation;
use crate::generated::SCAN_DEFAULT_TIMEOUT;
use crate::nm::Nm;

const ENDINGS: Endings<ScanEvent> = Endings {
    operation: ErrorOperation::Scan,
    failed: ScanEvent::Failed,
    cancelled: ScanEvent::Cancelled,
    cancellation_message: "Wi-Fi scan was cancelled",
};

pub(crate) fn start_scan(
    runtime: &Arc<DaemonRuntime>,
    params: ScanParams,
    owner: Option<String>,
    emitter: SignalEmitter<'static>,
) -> Result<Started> {
    let request = scan_request(params).prepare()?;
    let request_owner = owner.clone();
    let request_id = runtime.start_cancellable(
        "scan",
        TaskKind::Scan,
        owner,
        None,
        move |nm, cancellation, request_id| {
            if let Err(error) = run_scan_events(nm, request_id, request, cancellation, &emitter) {
                OperationEvents::new(&emitter, request_id).error(&error, &ENDINGS);
            }
        },
    )?;
    tracing::info!(%request_id, owner = ?request_owner, trigger = "explicit", "accepted Wi-Fi scan request");
    Ok(started(
        Stream::WifiScan,
        request_id,
        "Wi-Fi scan started; listen for Event('wifi.scan', event_json) signals",
    ))
}

fn scan_request(params: ScanParams) -> ScanRequest {
    ScanRequest {
        timeout: Duration::from_secs(params.timeout.unwrap_or(SCAN_DEFAULT_TIMEOUT.as_secs())),
        strict: params.strict,
        cache: params.cache,
        ifname: params.ifname,
        ssids: params.ssids,
    }
}

fn run_scan_events(
    nm: &Nm,
    request_id: &str,
    request: PreparedScanRequest,
    cancellation: &AtomicBool,
    emitter: &SignalEmitter<'static>,
) -> Result<()> {
    let application = Application::new(nm);
    application
        .scan_prepared(request, Some(cancellation), |step| {
            nm.ensure_current_owner()?;
            emit_scan_step(&application, emitter, request_id, step)
        })
        .map(|_| ())
}

fn emit_scan_step(
    application: &Application<'_>,
    emitter: &SignalEmitter<'static>,
    request_id: &str,
    step: &ScanStep,
) -> Result<()> {
    let event = match step {
        ScanStep::Status { message } => ScanEvent::Status {
            message: (*message).into(),
        },
        ScanStep::Warning { error } => ScanEvent::Warning(error.failure()),
        ScanStep::Snapshot {
            networks_found,
            access_points,
        } => {
            let snapshot = application.network_snapshot(access_points.to_vec())?;
            ScanEvent::Snapshot {
                scanning: false,
                networks_found: *networks_found,
                networks: snapshot.networks,
                snapshot: snapshot.snapshot,
            }
        }
        ScanStep::Complete { networks_found } => ScanEvent::Complete {
            timed_out: false,
            networks_found: *networks_found,
        },
    };
    send(emitter, request_event(request_id, event))?;
    match step {
        ScanStep::Warning { error } => {
            tracing::warn!(%request_id, code = ?error.code, message = %error.message, "emitted Wi-Fi scan warning");
        }
        ScanStep::Complete { networks_found } => {
            tracing::info!(%request_id, networks_found, "emitted terminal Wi-Fi scan event");
        }
        _ => {}
    }
    Ok(())
}
