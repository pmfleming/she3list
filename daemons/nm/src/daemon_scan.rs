use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use nm_api::events::ScanProgress;
use nm_api::params::ScanParams;
use nm_api::replies::Started;

use crate::application::{Application, PreparedScanRequest, ScanRequest};
use crate::daemon_runtime::{DaemonRuntime, End, Operation};
use crate::generated::SCAN_DEFAULT_TIMEOUT;
use crate::nm::Nm;

pub(crate) fn start(
    runtime: &Arc<DaemonRuntime>,
    params: ScanParams,
    owner: &str,
) -> Result<Started> {
    let request = scan_request(params).prepare()?;
    let first = ScanProgress::Scanning { warning: None };
    let request_id = runtime.begin("scan", owner, first, move |nm, operation| {
        run(nm, operation, request);
    })?;
    tracing::info!(%request_id, owner, trigger = "explicit", "accepted Wi-Fi scan request");
    Ok(Started { request_id })
}

pub(crate) fn scan_request(params: ScanParams) -> ScanRequest {
    ScanRequest {
        timeout: Duration::from_secs(params.timeout.unwrap_or(SCAN_DEFAULT_TIMEOUT.as_secs())),
        strict: params.strict,
        cache: params.cache,
        ifname: params.ifname,
        ssids: params.ssids,
    }
}

fn run(nm: &Nm, operation: &Operation<ScanProgress>, request: PreparedScanRequest) {
    let request_id = operation.id();
    let application = Application::new(nm);
    let mut warning = None;
    let scanned = application
        .scan_prepared(request, Some(operation.cancellation()), |error| {
            tracing::warn!(%request_id, code = %error.code, message = %error.message, "NetworkManager did not scan");
            warning = Some(error.failure());
            operation.tell(ScanProgress::Scanning {
                warning: warning.clone(),
            });
        })
        .and_then(|seen| {
            nm.ensure_current_owner()?;
            Ok((seen.len(), application.network_snapshot(seen)?))
        });
    operation.tell(match operation.end(scanned) {
        End::Done((access_points, seen)) => {
            tracing::info!(%request_id, access_points, "Wi-Fi scan complete");
            ScanProgress::Complete {
                warning,
                access_points,
                networks: seen.networks,
                snapshot: seen.snapshot,
            }
        }
        End::TooLate(_) | End::Cancelled => ScanProgress::Cancelled,
        End::Failed(failure) => ScanProgress::Failed(failure),
    });
}
