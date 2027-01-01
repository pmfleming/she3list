use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use nm_api::events::{BandChange, BandEvent, CancelCause, Phase};
use nm_api::methods::Method;
use nm_api::params::{BandSetParams, BandStatusParams};
use nm_api::registry::Stream;
use nm_api::replies::Started;
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::application::Application;
use crate::daemon_event::{OperationEvents, started};
use crate::daemon_runtime::{DaemonRuntime, TaskKind};
use crate::error::{ErrorCode, ErrorOperation, ErrorReport};
use crate::model::WifiBandStatus;

pub(crate) fn status(
    runtime: &Arc<DaemonRuntime>,
    params: BandStatusParams,
) -> Result<WifiBandStatus> {
    runtime.call_application(Method::WifiBandStatus, move |application| {
        application.band_status(params.path.as_str())
    })
}

pub(crate) fn start_set(
    runtime: &Arc<DaemonRuntime>,
    params: BandSetParams,
    owner: Option<String>,
    emitter: SignalEmitter<'static>,
) -> Result<Started> {
    let request_id = runtime.start_cancellable(
        "band",
        TaskKind::Band,
        owner,
        None,
        move |nm, cancellation, request_id| {
            run_band_worker(nm, request_id, &params, cancellation, &emitter);
        },
    )?;
    Ok(started(
        Stream::WifiBand,
        request_id,
        "Wi-Fi band selection started; listen for Event('wifi.band', event_json) signals",
    ))
}

fn run_band_worker(
    nm: &crate::nm::Nm,
    request_id: &str,
    params: &BandSetParams,
    cancellation: &AtomicBool,
    emitter: &SignalEmitter<'static>,
) {
    let events = OperationEvents::new(emitter, request_id);
    let change = |phase| BandChange {
        phase,
        path: params.path.as_str().into(),
        requested_band: params.band,
    };
    events.event(BandEvent::Started(change(Phase::Preparing)));
    events.event(BandEvent::Progress(change(Phase::Applying)));
    let result = Application::new(nm)
        .select_band(params.path.as_str(), params.band, Some(cancellation))
        .and_then(|result| nm.ensure_current_owner().map(|()| result));
    events.event(match result {
        Ok(_) if cancellation.load(Ordering::Relaxed) => BandEvent::Cancelled {
            change: change(Phase::Cancelled),
            message: "Wi-Fi band selection was cancelled".into(),
            cause: None,
        },
        Ok(result) => BandEvent::Succeeded {
            change: change(Phase::Complete),
            result,
        },
        Err(error) => {
            let failure = ErrorReport::from_error(&error, ErrorOperation::BandOperation).failure();
            if failure.code == ErrorCode::Cancelled {
                BandEvent::Cancelled {
                    change: change(Phase::Cancelled),
                    message: failure.message,
                    cause: Some(CancelCause {
                        code: failure.code,
                        details: failure.details,
                    }),
                }
            } else {
                BandEvent::Failed {
                    change: change(Phase::Failed),
                    failure,
                }
            }
        }
    });
}
