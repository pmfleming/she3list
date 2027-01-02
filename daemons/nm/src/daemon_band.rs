use std::sync::Arc;

use anyhow::Result;
use nm_api::events::{BandProgress, BandStep};
use nm_api::params::BandSetParams;
use nm_api::replies::Started;

use crate::application::Application;
use crate::daemon_runtime::{DaemonRuntime, End, Operation};

pub(crate) fn start(
    runtime: &Arc<DaemonRuntime>,
    params: BandSetParams,
    owner: &str,
) -> Result<Started> {
    let first = progress(&params, BandStep::Preparing);
    let request_id = runtime.begin("band", owner, first, move |nm, operation| {
        run(nm, operation, &params);
    })?;
    Ok(Started { request_id })
}

fn progress(params: &BandSetParams, step: BandStep) -> BandProgress {
    BandProgress {
        path: params.path.as_str().into(),
        requested_band: params.band,
        step,
    }
}

fn run(nm: &crate::nm::Nm, operation: &Operation<BandProgress>, params: &BandSetParams) {
    operation.tell(progress(params, BandStep::Applying));
    let result = Application::new(nm)
        .select_band(
            params.path.as_str(),
            params.band,
            Some(operation.cancellation()),
        )
        .and_then(|result| nm.ensure_current_owner().map(|()| result));
    let step = match operation.end(result) {
        End::Done(result) => BandStep::Selected(Box::new(result)),
        End::TooLate(_) => BandStep::Cancelled { applied: true },
        End::Cancelled => BandStep::Cancelled { applied: false },
        End::Failed(failure) => BandStep::Failed(failure),
    };
    operation.tell(progress(params, step));
}
