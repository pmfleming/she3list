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
            tracing::info!(
                request_id = operation.id(),
                ssid = result.hotspot.ssid.as_deref().unwrap_or("unknown"),
                "giving up a hotspot that activated after cancellation"
            );
            nm.give_up_hotspot(&result.hotspot);
            HotspotProgress::Cancelled
        }
        End::Cancelled => HotspotProgress::Cancelled,
        End::Failed(failure) => HotspotProgress::Failed(failure),
    }));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use std::io::{Read as _, Seek as _};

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

    /// Nobody is told any more what is left of it, so the journal is. What the hotspot was called
    /// and where its profile is are known from its start, also when it has ended by itself.
    #[test]
    fn a_hotspot_that_came_too_late_leaves_nothing_or_a_warning() -> anyhow::Result<()> {
        use crate::test_support::workflows::{FakeNm, Outcome, isolated};
        isolated(
            concat!(
                module_path!(),
                "::a_hotspot_that_came_too_late_leaves_nothing_or_a_warning"
            ),
            || {
                let mut wrong = Vec::new();
                for (ends, keeps_connection, keeps_profile) in [
                    (false, false, false),
                    (false, false, true),
                    (false, true, false),
                    (true, false, false),
                    (true, false, true),
                ] {
                    let fake = FakeNm::new([Outcome::CancelOnSuccess], false)?;
                    {
                        let mut state = fake.state.lock().unwrap();
                        state.ends_once_seen = ends;
                        state.keeps_connections = keeps_connection;
                        state.keeps_profiles = keeps_profile;
                    }
                    let request = super::hotspot_request(HotspotStartParams {
                        ssid: Some("Test".into()),
                        passphrase: Some(Secret::new("synthetic-passphrase".into())),
                        ..Default::default()
                    });
                    let (operation, told) = fake.operation(Arc::new(HotspotProgress::Preparing))?;
                    let mut file = tempfile::tempfile()?;
                    let journal = tracing_subscriber::fmt()
                        .with_ansi(false)
                        .with_max_level(tracing::Level::TRACE)
                        .with_writer(Arc::new(file.try_clone()?))
                        .finish();
                    tracing::subscriber::with_default(journal, || {
                        super::run(&fake.nm, &operation, &request);
                    });
                    assert!(matches!(**told.borrow(), HotspotProgress::Cancelled));
                    let mut log = String::new();
                    file.rewind()?;
                    file.read_to_string(&mut log)?;
                    assert!(!log.contains("synthetic-passphrase"), "{log}");
                    let warns = log
                        .lines()
                        .any(|line| line.contains(" WARN ") && line.contains("not for this user"));
                    let did = (fake.state.lock().unwrap().deleted, warns);
                    let right = (
                        usize::from(!keeps_profile),
                        keeps_connection || keeps_profile,
                    );
                    // Whoever stops a hotspot after that is told, and takes it away in the end.
                    if keeps_profile {
                        let told = fake.nm.stop_hotspot().map(|stopped| stopped.status);
                        assert!(told.is_err(), "{told:?}");
                        fake.state.lock().unwrap().keeps_profiles = false;
                        fake.nm.stop_hotspot()?;
                        assert_eq!(fake.state.lock().unwrap().deleted, 1);
                    }
                    if did != right {
                        wrong.push(format!(
                            "ends by itself: {ends}, connection kept: {keeps_connection}, \
                             profile kept: {keeps_profile}: {did:?} instead of {right:?}"
                        ));
                    }
                }
                assert!(wrong.is_empty(), "{wrong:#?}");
                Ok(())
            },
        )
    }
}
