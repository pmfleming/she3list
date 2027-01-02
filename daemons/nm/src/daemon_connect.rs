use std::sync::Arc;

use anyhow::Result;
use nm_api::clock::Revision;
use nm_api::events::{Attempt, ConnectFailed, ConnectProgress, ConnectStep};
use nm_api::params::ConnectTargetParams;
use nm_api::replies::Started;
use shelllist_daemon_core::api::Call as _;

use crate::application::{Application, ConnectOutcome, ConnectRequest};
use crate::auth::Credentials;
use crate::daemon_methods::one_network;
use crate::daemon_runtime::{ConnectAttemptKey, DaemonRuntime, Operation};
use crate::error::{
    DomainError, ErrorCode, ErrorCodeExt, ErrorOperation, ErrorReport, Rule, field_name,
};
use crate::model::{ConnectFailureReason, ConnectTargetIdentity, ConnectTargetIdentityExt};
use crate::nm::Nm;

fn validated_identity(params: &ConnectTargetParams) -> Result<ConnectTargetIdentity> {
    let (operation, key) = (ErrorOperation::Connect, params.key.as_deref());
    let target = one_network(operation, key, params.target.as_ref())?;
    let login = match key {
        Some(_) => &params.enterprise,
        None => &target.enterprise,
    };
    if login.is_none() && (params.private_key_password.is_some() || params.pin.is_some()) {
        let field = match key {
            Some(_) => field_name!("enterprise"),
            None => field_name!("target.enterprise"),
        };
        let message = "a private key password or a PIN needs the login that it is for";
        return Err(DomainError::validation(operation, field, Rule::Missing, message).into());
    }
    Ok(ConnectTargetIdentity::from_target(&target, key))
}

fn attempt_key(
    params: &ConnectTargetParams,
    identity: &ConnectTargetIdentity,
) -> Result<ConnectAttemptKey> {
    let identity = identity.network_key.clone().unwrap_or_else(|| {
        format!(
            "{}:{}:{}",
            identity.ssid_hex,
            identity.device_iface.as_deref().unwrap_or_default(),
            identity.bssid.as_deref().unwrap_or_default()
        )
    });
    let supplied_credentials = params.password.is_some()
        || params.private_key_password.is_some()
        || params.pin.is_some()
        || params.enterprise.is_some();
    let material = nm_api::wifi::ConnectTarget::write_params(params)?;
    Ok(ConnectAttemptKey::new(
        identity,
        material.bytes(),
        supplied_credentials,
    ))
}

pub(crate) fn connect_request(
    params: ConnectTargetParams,
    application: &Application<'_>,
) -> Result<ConnectRequest> {
    let credentials = Credentials {
        password: params.password,
        private_key_password: params.private_key_password,
        pin: params.pin,
        wep_key_type: params.wep_key_type,
    };
    if let Some(mut target) = params.target {
        if params.remember.is_some() {
            target.profile.remember = params.remember;
        }
        return Ok(ConnectRequest::single(target, credentials));
    }
    let enterprise_identity = params.enterprise_identity.or_else(|| {
        params
            .enterprise
            .as_ref()
            .and_then(|enterprise| enterprise.identity.clone())
    });
    let mut request = application.connect_request_for_key(
        params.key.as_deref().unwrap_or_default(),
        credentials,
        enterprise_identity,
    )?;
    for candidate in std::iter::once(&mut request.candidate).chain(&mut request.alternatives) {
        candidate.target.profile.remember = params.remember;
    }
    if let Some(enterprise) = params.enterprise {
        for candidate in std::iter::once(&mut request.candidate).chain(&mut request.alternatives) {
            let mut enterprise = enterprise.clone();
            enterprise.key_mgmt = enterprise
                .key_mgmt
                .or_else(|| candidate.target.enterprise.take()?.key_mgmt);
            candidate.target.enterprise = Some(enterprise);
        }
    }
    Ok(request)
}

pub(crate) fn start(
    runtime: &Arc<DaemonRuntime>,
    params: ConnectTargetParams,
    owner: &str,
) -> Result<Started> {
    let target = validated_identity(&params)?;
    let attempt = runtime.begin_connect_attempt(attempt_key(&params, &target)?)?;
    let (ssid, network_key) = (target.ssid_bytes.clone(), params.key.clone());
    let shown = crate::model::display_ssid(&ssid);
    let first = ConnectProgress {
        revision: Revision::FIRST,
        target,
        step: ConnectStep::Accepted,
    };
    let request_id = runtime.start_connect(owner, ssid, first, move |nm, operation| {
        let (reason, succeeded) = run(nm, operation, params);
        attempt.finish(reason, succeeded);
    })?;
    tracing::info!(
        %request_id,
        ?network_key,
        ssid = %shown,
        "accepted correlated Wi-Fi connection request"
    );
    Ok(Started { request_id })
}

/// Gives what the next attempt on this network has to know: why it failed, or that it did not.
fn run(
    nm: &Nm,
    operation: &Operation<ConnectProgress>,
    params: ConnectTargetParams,
) -> (Option<ConnectFailureReason>, bool) {
    let application = Application::new(nm);
    let connected = connect_request(params, &application).and_then(|request| {
        operation.aim(request.identity());
        application.connect(&request, Some(operation.cancellation()), |now| {
            operation.step(ConnectStep::Connecting {
                phase: now.phase,
                candidate: now.candidate,
                previous_reason: now.previous_reason,
            });
        })
    });
    let mut turned_down = false;
    let told = match connected {
        Ok(ConnectOutcome::Succeeded(result)) => {
            operation.step(ConnectStep::Connected(Box::new(result)))
        }
        Ok(ConnectOutcome::Cancelled { wrong_password }) => {
            turned_down = wrong_password;
            operation.step(ConnectStep::Cancelled { timed_out: false })
        }
        Ok(ConnectOutcome::Failed { result, error }) => {
            turned_down = result.reason == WRONG_PASSWORD;
            operation.fail(|| ConnectFailed {
                reason: result.reason,
                failure: error.failure(),
                attempt: Attempt::Tried(Box::new(result)),
            })
        }
        Err(error) => before_an_access_point(operation, &error),
    };
    // What was told counts, and not what was found: a cancellation may have been first. Only a
    // password that was turned down stays so, and would be again.
    let found = WRONG_PASSWORD.filter(|_| turned_down);
    let Some(told) = told else {
        return (found, false);
    };
    log_end(operation.id(), &told);
    match told.step {
        ConnectStep::Connected(_) => (None, true),
        ConnectStep::Failed(failed) => (failed.reason, false),
        // Nobody knows what happened. A password looks wrong as well when NetworkManager and what
        // it logs in with go away together.
        ConnectStep::Lost => (None, false),
        _ => (found, false),
    }
}

const WRONG_PASSWORD: Option<ConnectFailureReason> = Some(ConnectFailureReason::WrongPassword);

/// It never reached one.
fn before_an_access_point(
    operation: &Operation<ConnectProgress>,
    error: &anyhow::Error,
) -> Option<ConnectProgress> {
    let report = ErrorReport::from_error(error, ErrorOperation::Connect);
    if report.code == ErrorCode::Cancelled {
        return operation.step(ConnectStep::Cancelled { timed_out: false });
    }
    let reason = report.code.connect_reason();
    let recovery_prompt = reason.and_then(crate::model::prompts::recovery);
    operation.fail(|| ConnectFailed {
        reason,
        failure: report.failure(),
        attempt: Attempt::NotTried {
            recovery_prompt: recovery_prompt.map(Box::new),
        },
    })
}

fn log_end(request_id: &str, told: &ConnectProgress) {
    let ssid = crate::model::display_ssid(&told.target.ssid_bytes);
    match &told.step {
        ConnectStep::Connected(result) => tracing::info!(
            %request_id,
            %ssid,
            connectivity_state = result
                .connectivity
                .as_ref()
                .map_or("unavailable", |status| status.state.as_str()),
            connectivity_code = ?result.connectivity.as_ref().map(|status| status.code),
            suggest_open_portal = result.suggest_open_portal,
            "correlated Wi-Fi connection succeeded"
        ),
        ConnectStep::Failed(failed) => tracing::warn!(
            %request_id,
            %ssid,
            reason = ?failed.reason,
            why = ?failed.failure.why,
            "correlated Wi-Fi connection failed"
        ),
        ConnectStep::Cancelled { timed_out } => tracing::info!(
            %request_id,
            timed_out,
            "correlated Wi-Fi connection cancelled"
        ),
        ConnectStep::Lost => tracing::warn!(
            %request_id,
            %ssid,
            "correlated Wi-Fi connection lost NetworkManager"
        ),
        ConnectStep::Accepted | ConnectStep::Connecting { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, atomic::Ordering};

    use nm_api::events::{Attempt, ConnectProgress, ConnectStep};
    use nm_api::params::ConnectTargetParams;
    use nm_api::refusals::Problem;
    use shelllist_daemon_core::socket::{Refused, Secret};

    use super::{connect_request, run, validated_identity};
    use crate::application::Application;
    use crate::daemon_runtime::Operation;
    use crate::model::{
        ConnectFailureReason, EnterpriseAuth, Security, WifiConnectTarget, example_connect_target,
    };
    use crate::test_support::bus::TestBus;
    use crate::test_support::messages::connect_begun;
    use crate::test_support::workflows::{FakeNm, Outcome, isolated};

    #[test]
    fn target_validation_rejects_ambiguous_missing_and_invalid_selectors() -> anyhow::Result<()> {
        let mut params = ConnectTargetParams {
            target: Some(example_connect_target(false)),
            ..Default::default()
        };
        assert_eq!(validated_identity(&params)?.ssid_bytes, b"Example");
        params.key = Some("ssid-hex:4578616d706c65".into());
        assert!(validated_identity(&params).is_err());
        params.target = None;
        assert_eq!(validated_identity(&params)?.ssid_bytes, b"Example");
        for malformed in ["zz", "4", "457", "4é5"] {
            params.key = Some(format!("ssid-hex:{malformed}"));
            assert!(validated_identity(&params).is_err(), "{malformed}");
        }
        params.key = None;
        assert!(validated_identity(&params).is_err());
        Ok(())
    }

    /// What a connect tells from its beginning to its end.
    fn told(fake: &FakeNm, params: ConnectTargetParams) -> anyhow::Result<ConnectProgress> {
        let (operation, told) = fake.operation(connect_begun())?;
        let nm = fake.nm.scoped()?;
        run(&nm, &operation, params);
        let now = told.borrow().clone();
        // Whatever comes after the end is not told, and the end keeps its revision.
        assert!(
            operation
                .step(ConnectStep::Cancelled { timed_out: false })
                .is_none()
        );
        assert_eq!(*told.borrow(), now);
        Ok(now)
    }

    #[test]
    fn a_connect_tells_where_it_goes_and_how_it_ends() -> anyhow::Result<()> {
        isolated(
            concat!(
                module_path!(),
                "::a_connect_tells_where_it_goes_and_how_it_ends"
            ),
            || {
                let to = |target| ConnectTargetParams {
                    target: Some(target),
                    ..Default::default()
                };
                let fake = FakeNm::new([Outcome::Connected], false)?;
                let end = told(&fake, to(example_connect_target(false)))?;
                assert_eq!(end.target.ssid_bytes, b"Example");
                assert!(end.revision.get() > 2, "{end:?}");
                let ConnectStep::Connected(result) = end.step else {
                    panic!("{end:?}")
                };
                assert_eq!(result.ssid.as_str(), "Example");

                let fake = FakeNm::new([Outcome::NoSecrets], false)?;
                let end = told(&fake, to(example_connect_target(false)))?;
                let ConnectStep::Failed(failed) = end.step else {
                    panic!("{end:?}")
                };
                assert_eq!(
                    failed.failure.why,
                    Refused::Said(Problem::SecretUnavailable)
                );
                let Attempt::Tried(result) = &failed.attempt else {
                    panic!("{failed:?}")
                };
                assert_eq!(result.reason, failed.reason);

                // It never comes to an access point.
                let fake = FakeNm::new([], false)?;
                let end = told(
                    &fake,
                    ConnectTargetParams {
                        key: Some("ssid-hex:4c6162|security:personal".into()),
                        ..Default::default()
                    },
                )?;
                let ConnectStep::Failed(failed) = end.step else {
                    panic!("{end:?}")
                };
                assert_eq!(failed.failure.why, Refused::Said(Problem::NotFound));
                assert!(matches!(failed.attempt, Attempt::NotTried { .. }));

                let fake = FakeNm::new([Outcome::CancelOnSuccess], false)?;
                let end = told(&fake, to(example_connect_target(false)))?;
                assert_eq!(end.step, ConnectStep::Cancelled { timed_out: false });
                Ok(())
            },
        )
    }

    /// Whoever asked it to end, or a NetworkManager that is another one by now, was first. That
    /// is no failure of the network, and no success that a wrong password is forgotten for. And
    /// only the first of the two is a person who cancelled.
    #[test]
    fn a_connect_that_was_ended_first_says_by_whom_and_forgets_nothing() -> anyhow::Result<()> {
        isolated(
            concat!(
                module_path!(),
                "::a_connect_that_was_ended_first_says_by_whom_and_forgets_nothing"
            ),
            || {
                let cancelled = ConnectStep::Cancelled { timed_out: false };
                // It finds no such network, which is what is left of the reading.
                let elsewhere = || ConnectTargetParams {
                    key: Some("ssid-hex:4c6162|security:personal".into()),
                    ..Default::default()
                };
                let fake = FakeNm::new([], false)?;
                let (operation, told) = fake.operation(connect_begun())?;
                fake.cancellation().store(true, Ordering::Release);
                let nm = fake.nm.scoped()?;
                let end = run(&nm, &operation, elsewhere());
                assert_eq!(told.borrow().step, cancelled, "cancelled while it read");
                assert_eq!(end, (None, false));

                let bus = TestBus::new()?;
                let fake = FakeNm::on_bus(&bus, [Outcome::Connected])?;
                let nm = fake.nm.scoped()?;
                // The one that the operation began with still answers, and is not it any more.
                fake.peer.server.release_name(crate::nm::NM_DEST)?;
                let (operation, told) = Operation::alone(Arc::clone(&nm), connect_begun());
                let end = run(&nm, &operation, elsewhere());
                assert_eq!(told.borrow().step, ConnectStep::Lost);
                assert_eq!(end, (None, false));

                // The person was first, and it went after that.
                let (operation, told) = Operation::alone(Arc::clone(&nm), connect_begun());
                operation.cancellation().store(true, Ordering::Release);
                let end = run(&nm, &operation, elsewhere());
                assert_eq!(told.borrow().step, cancelled);
                assert_eq!(end, (None, false));

                let (operation, told) = Operation::alone(Arc::clone(&nm), connect_begun());
                let target = Some(example_connect_target(false));
                let params = ConnectTargetParams {
                    target,
                    ..Default::default()
                };
                let end = run(&nm, &operation, params);
                assert_eq!(told.borrow().step, ConnectStep::Lost, "connected too late");
                assert_eq!(end, (None, false), "nobody was told of a success");
                Ok(())
            },
        )
    }

    /// That a password was wrong is guessed from why the link ended, and with a NetworkManager
    /// that goes away it can end for the same reason.
    #[test]
    fn a_wrong_password_of_a_connect_that_was_lost_is_not_remembered() -> anyhow::Result<()> {
        isolated(
            concat!(
                module_path!(),
                "::a_wrong_password_of_a_connect_that_was_lost_is_not_remembered"
            ),
            || {
                let bus = TestBus::new()?;
                let fake = FakeNm::on_bus(&bus, [Outcome::WrongPassword])?;
                {
                    let mut state = fake.state.lock().unwrap();
                    (state.rsn_flags, state.gone_on_delete) = (0x188, true);
                }
                let nm = fake.nm.scoped()?;
                let (operation, told) = Operation::alone(Arc::clone(&nm), connect_begun());
                let params = ConnectTargetParams {
                    target: Some(WifiConnectTarget {
                        security: Some(Security::Wpa2Or3),
                        ..example_connect_target(false)
                    }),
                    password: Some(Secret::new("synthetic-password".into())),
                    ..Default::default()
                };
                let end = run(&nm, &operation, params);
                assert_eq!(told.borrow().step, ConnectStep::Lost);
                assert_eq!(end, (None, false));
                assert_eq!(fake.state.lock().unwrap().activations.len(), 1);
                Ok(())
            },
        )
    }

    /// The access point has turned the password down, and somebody ended the connect before that
    /// was told. It would turn the same one down again.
    #[test]
    fn a_wrong_password_is_remembered_however_the_connect_ended() -> anyhow::Result<()> {
        isolated(
            concat!(
                module_path!(),
                "::a_wrong_password_is_remembered_however_the_connect_ended"
            ),
            || {
                let fake = FakeNm::new([Outcome::WrongPassword], false)?;
                {
                    let mut state = fake.state.lock().unwrap();
                    (state.rsn_flags, state.cancelled_on_delete) = (0x188, true);
                }
                let (operation, told) = fake.operation(connect_begun())?;
                let params = ConnectTargetParams {
                    target: Some(WifiConnectTarget {
                        security: Some(Security::Wpa2Or3),
                        ..example_connect_target(false)
                    }),
                    password: Some(Secret::new("synthetic-password".into())),
                    ..Default::default()
                };
                let nm = fake.nm.scoped()?;
                let end = run(&nm, &operation, params);
                let cancelled = ConnectStep::Cancelled { timed_out: false };
                assert_eq!(told.borrow().step, cancelled);
                assert_eq!(end, (Some(ConnectFailureReason::WrongPassword), false));
                Ok(())
            },
        )
    }

    #[test]
    fn resolved_candidates_retain_enterprise_overrides() -> anyhow::Result<()> {
        let fake = FakeNm::new([], false)?;
        let networks = fake
            .nm
            .network_entries_for_access_points(fake.nm.list_all_access_points()?)?;
        let login = EnterpriseAuth {
            identity: Some("alice".into()),
            domain_suffix_match: Some("example.test".into()),
            ..Default::default()
        };
        let params = ConnectTargetParams {
            key: Some(networks[0].key.clone()),
            remember: Some(false),
            enterprise: Some(login),
            ..Default::default()
        };
        let request = connect_request(params, &Application::new(&fake.nm))?;
        let enterprise = request
            .candidate
            .target
            .enterprise
            .as_ref()
            .expect("enterprise options");
        assert_eq!(enterprise.identity.as_deref(), Some("alice"));
        assert_eq!(
            enterprise.domain_suffix_match.as_deref(),
            Some("example.test")
        );
        assert!(
            std::iter::once(&request.candidate)
                .chain(&request.alternatives)
                .all(|candidate| candidate.target.profile.remember == Some(false))
        );
        assert!(request.candidate.band.is_some());
        assert!(!request.alternatives.is_empty());
        for candidate in &request.alternatives {
            assert_eq!(candidate.target.enterprise.as_ref(), Some(enterprise));
        }
        Ok(())
    }
}
