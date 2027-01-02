use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use nm_api::events::{StatisticsProgress, StatisticsStep};
use nm_api::params::StatisticsWatchParams;
use nm_api::replies::StatisticsStarted;

use crate::daemon_runtime::{DaemonRuntime, End, Operation};
use crate::error::{DomainError, ErrorOperation, Rule, field_name};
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
            field_name!("interval_ms"),
            Rule::Range {
                least: MIN_INTERVAL_MS.into(),
                most: MAX_INTERVAL_MS.into(),
            },
            format!(
                "the interval must be between {MIN_INTERVAL_MS} and {MAX_INTERVAL_MS} milliseconds"
            ),
        )
        .into());
    }
    Ok(interval_ms)
}

pub(crate) fn start(
    runtime: &Arc<DaemonRuntime>,
    params: StatisticsWatchParams,
    owner: &str,
) -> Result<StatisticsStarted> {
    let interval_ms = interval_ms(params.interval_ms)?;
    let requested = params.device;
    let device = runtime.call(ErrorOperation::Statistics, move |nm| {
        nm.statistics_device(requested.as_deref())
    })?;
    let watch = Watch {
        device: device.clone(),
        interval_ms,
    };
    let first = watch.progress(StatisticsStep::Waiting);
    let request_id = runtime.begin("stats", owner, first, move |nm, operation| {
        watch.run(nm, operation);
    })?;
    Ok(StatisticsStarted {
        request_id,
        device_path: device.path,
        device_iface: device.interface,
        interval_ms,
    })
}

struct Watch {
    device: StatisticsDevice,
    interval_ms: u32,
}

impl Watch {
    fn progress(&self, step: StatisticsStep) -> StatisticsProgress {
        StatisticsProgress {
            device_path: self.device.path.clone(),
            device_iface: self.device.interface.clone(),
            interval_ms: self.interval_ms,
            step,
        }
    }

    fn run(&self, nm: &Nm, operation: &Operation<StatisticsProgress>) {
        let path = &self.device.path;
        let watched = nm
            .acquire_statistics_refresh(path, self.interval_ms)
            .and_then(|()| {
                let sampled = self.sample(nm, operation);
                nm.release_statistics_refresh(path);
                sampled
            });
        operation.tell(self.progress(match operation.end(watched) {
            // It ends only when it is cancelled.
            End::Done(()) | End::TooLate(()) | End::Cancelled => StatisticsStep::Cancelled,
            End::Failed(failure) => StatisticsStep::Failed(failure),
        }));
    }

    fn sample(&self, nm: &Nm, operation: &Operation<StatisticsProgress>) -> Result<()> {
        let interval = Duration::from_millis(u64::from(self.interval_ms));
        let cancellation = operation.cancellation();
        let mut previous: Option<DeviceStatisticsSample> = None;
        while !cancellation.load(Ordering::Relaxed) {
            let mut sample = nm.device_statistics(&self.device.path)?;
            if let Some(previous) = &previous {
                statistics_rates(previous, &mut sample);
            }
            operation.tell(self.progress(StatisticsStep::Sampled(sample.clone())));
            previous = Some(sample);
            if !sleep_until_cancelled(interval, cancellation) {
                break;
            }
        }
        Ok(())
    }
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
            let report = ErrorReport::from_error(&error, ErrorOperation::Initialize);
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
