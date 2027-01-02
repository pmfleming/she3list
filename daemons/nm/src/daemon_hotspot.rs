use std::sync::Arc;

use anyhow::Result;
use nm_api::events::HotspotProgress;
use nm_api::params::HotspotStartParams;
use nm_api::replies::Started;

use crate::application::Application;
use crate::daemon_runtime::{DaemonRuntime, End, Operation};
use crate::model::{HotspotSecurity, WifiBand};
use crate::nm::HotspotRequest;

/// The passphrase is never logged.
pub(crate) fn hotspot_request(params: HotspotStartParams) -> HotspotRequest {
    HotspotRequest {
        ssid: params.ssid.filter(|ssid| !ssid.is_empty()),
        passphrase: params
            .passphrase
            .filter(|value| !value.reveal_secret().is_empty()),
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
    owner: &str,
) -> Result<Started> {
    let request = hotspot_request(params);
    let first = Arc::new(HotspotProgress::Preparing);
    let request_id = runtime.begin("hotspot", owner, first, move |nm, operation| {
        run(nm, operation, &request);
    })?;
    Ok(Started { request_id })
}

fn run(nm: &crate::nm::Nm, operation: &Operation<Arc<HotspotProgress>>, request: &HotspotRequest) {
    operation.tell(Arc::new(HotspotProgress::Activating));
    let result = Application::new(nm)
        .start_hotspot(request, Some(operation.cancellation()))
        .and_then(|result| nm.ensure_current_owner().map(|()| result));
    operation.tell(Arc::new(match operation.end(result) {
        End::Done(result) => HotspotProgress::Started(Box::new(result)),
        End::TooLate(result) => {
            // A late success must not leave a cancelled hotspot broadcasting.
            let stopped = Application::new(nm).stop_hotspot();
            tracing::info!(
                request_id = operation.id(),
                ssid = result.hotspot.ssid.as_deref().unwrap_or("unknown"),
                stopped = stopped.is_ok(),
                "stopped hotspot that activated after cancellation"
            );
            HotspotProgress::Cancelled
        }
        End::Cancelled => HotspotProgress::Cancelled,
        End::Failed(failure) => HotspotProgress::Failed(failure),
    }));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nm_api::events::HotspotProgress;
    use nm_api::params::HotspotStartParams;
    use shelllist_daemon_core::socket::Secret;

    #[test]
    fn late_cancellation_stops_the_hotspot_and_tells_that_it_is_cancelled() -> anyhow::Result<()> {
        use crate::test_support::workflows::{ACTIVE, FakeNm, Outcome, isolated};
        isolated(
            concat!(
                module_path!(),
                "::late_cancellation_stops_the_hotspot_and_tells_that_it_is_cancelled"
            ),
            || {
                let fake = FakeNm::new([Outcome::CancelOnSuccess], false)?;
                let request = super::hotspot_request(HotspotStartParams {
                    ssid: Some("Test".into()),
                    passphrase: Some(Secret::new("test password".into())),
                    ..Default::default()
                });
                let (operation, told) = fake.operation(Arc::new(HotspotProgress::Preparing))?;
                super::run(&fake.nm, &operation, &request);
                assert!(matches!(**told.borrow(), HotspotProgress::Cancelled));
                let state = fake.state.lock().unwrap();
                assert_eq!(state.deactivated, [ACTIVE]);
                assert_eq!(state.deleted, 1);
                Ok(())
            },
        )
    }
}
