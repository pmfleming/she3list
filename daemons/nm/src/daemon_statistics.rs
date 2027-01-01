use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use nm_api::events::{StatisticsEvent, WatchedDevice};
use nm_api::params::StatisticsWatchParams;
use nm_api::registry::Stream;
use nm_api::replies::StatisticsStarted;
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::daemon_event::{OperationEvents, started};
use crate::daemon_runtime::{DaemonRuntime, TaskKind};
use crate::error::{DomainError, ErrorOperation, ErrorReport};
use crate::model::DeviceStatisticsSample;
use crate::nm::{Nm, StatisticsDevice, statistics_rates};

const MIN_INTERVAL_MS: u32 = 200;
const MAX_INTERVAL_MS: u32 = 60_000;
const DEFAULT_INTERVAL_MS: u32 = 1_000;

fn interval_ms(requested: Option<u32>) -> Result<u32> {
    let interval_ms = requested.unwrap_or(DEFAULT_INTERVAL_MS);
    if !(MIN_INTERVAL_MS..=MAX_INTERVAL_MS).contains(&interval_ms) {
        return Err(DomainError::validation(
            ErrorOperation::Statistics,
            format!(
                "interval_ms must be between {MIN_INTERVAL_MS} and {MAX_INTERVAL_MS} milliseconds"
            ),
        )
        .with_detail("interval_ms", interval_ms)
        .into());
    }
    Ok(interval_ms)
}

pub(crate) fn start_watch(
    runtime: &Arc<DaemonRuntime>,
    params: StatisticsWatchParams,
    owner: Option<String>,
    emitter: SignalEmitter<'static>,
) -> Result<StatisticsStarted> {
    let interval_ms = interval_ms(params.interval_ms)?;
    let requested = params.device;
    let device = runtime.call(ErrorOperation::Statistics, move |nm| {
        nm.statistics_device(requested.as_deref())
    })?;
    let worker_device = device.clone();
    let request_id = runtime.start_cancellable(
        "stats",
        TaskKind::Statistics,
        owner,
        None,
        move |nm, cancellation, request_id| {
            run_statistics_worker(
                nm,
                request_id,
                &worker_device,
                interval_ms,
                cancellation,
                &emitter,
            );
        },
    )?;
    Ok(StatisticsStarted {
        started: started(
            Stream::NetworkStatistics,
            request_id,
            "Device statistics watch started; listen for Event('network.statistics', event_json) signals",
        ),
        device_path: device.path,
        device_iface: device.interface,
        interval_ms,
    })
}

fn watched(device: &StatisticsDevice) -> WatchedDevice {
    WatchedDevice {
        device_path: device.path.clone(),
        device_iface: device.interface.clone(),
    }
}

fn run_statistics_worker(
    nm: &Nm,
    request_id: &str,
    device: &StatisticsDevice,
    interval_ms: u32,
    cancellation: &AtomicBool,
    emitter: &SignalEmitter<'static>,
) {
    let events = OperationEvents::new(emitter, request_id);
    let failed = |error: &anyhow::Error| StatisticsEvent::Failed {
        device: watched(device),
        failure: ErrorReport::from_error(error, ErrorOperation::Statistics).failure(),
    };
    if let Err(error) = nm.acquire_statistics_refresh(&device.path, interval_ms) {
        events.event(failed(&error));
        return;
    }
    events.event(StatisticsEvent::Started {
        device: watched(device),
        interval_ms,
    });

    let interval = Duration::from_millis(u64::from(interval_ms));
    let result = watch_statistics(nm, device, interval, cancellation, &events);
    nm.release_statistics_refresh(&device.path);
    events.event(match result {
        Ok(()) => StatisticsEvent::Cancelled {
            device: watched(device),
            message: "Device statistics watch stopped".into(),
        },
        Err(error) => failed(&error),
    });
}

fn watch_statistics(
    nm: &Nm,
    device: &StatisticsDevice,
    interval: Duration,
    cancellation: &AtomicBool,
    events: &OperationEvents<'_, '_>,
) -> Result<()> {
    let mut previous: Option<DeviceStatisticsSample> = None;
    while !cancellation.load(Ordering::Relaxed) {
        let mut sample = nm.device_statistics(&device.path)?;
        if let Some(previous) = &previous {
            statistics_rates(previous, &mut sample);
        }
        events.event(StatisticsEvent::Sample {
            device: watched(device),
            statistics: sample.clone(),
        });
        previous = Some(sample);
        if !sleep_until_cancelled(interval, cancellation) {
            break;
        }
    }
    Ok(())
}

/// Sleeps in short slices so cancellation is observed well before the next
/// sample would be due. Returns false when the watch was cancelled.
fn sleep_until_cancelled(interval: Duration, cancellation: &AtomicBool) -> bool {
    const SLICE: Duration = Duration::from_millis(100);
    let deadline = Instant::now() + interval;
    while Instant::now() < deadline {
        if cancellation.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(SLICE.min(deadline.saturating_duration_since(Instant::now())));
    }
    !cancellation.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::{DEFAULT_INTERVAL_MS, interval_ms, sleep_until_cancelled};
    use crate::error::{ErrorCode, ErrorOperation, ErrorReport};

    #[test]
    fn watch_intervals_are_bounded_and_cancellation_does_not_wait_for_them() {
        assert_eq!(interval_ms(None).unwrap(), DEFAULT_INTERVAL_MS);
        assert_eq!(interval_ms(Some(500)).unwrap(), 500);
        for rejected in [0, 199, 60_001] {
            let error = interval_ms(Some(rejected)).unwrap_err();
            let report = ErrorReport::from_error(&error, ErrorOperation::Unknown);
            assert_eq!(report.code, ErrorCode::ValidationError);
            assert_eq!(report.operation, ErrorOperation::Statistics);
        }

        let cancellation = AtomicBool::new(true);
        let started = std::time::Instant::now();
        assert!(!sleep_until_cancelled(
            Duration::from_secs(30),
            &cancellation
        ));
        assert!(started.elapsed() < Duration::from_secs(1));
        cancellation.store(false, Ordering::Relaxed);
    }
}
