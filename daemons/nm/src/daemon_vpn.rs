use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use nm_api::events::VpnProgress;
use nm_api::params::{VpnConnectParams, VpnSelectParams};
use nm_api::replies::Started;

use crate::application::Application;
use crate::daemon_methods::nonempty;
use crate::daemon_runtime::{DaemonRuntime, End, Operation};
use crate::error::{DomainError, ErrorOperation, Rule, field_name};
use crate::model::{SelectionKind, VpnSelector};

const DEFAULT_TIMEOUT_SECS: u64 = 45;
const MAX_TIMEOUT_SECS: u64 = 300;

/// With neither it is the first active VPN.
pub(crate) fn selector(params: VpnSelectParams) -> VpnSelector {
    VpnSelector {
        uuid: nonempty(params.uuid),
        path: nonempty(params.path),
    }
}

pub(crate) fn selector_and_timeout(params: VpnConnectParams) -> Result<(VpnSelector, Duration)> {
    let (uuid, path) = (params.uuid, params.path);
    let selector = selector(VpnSelectParams { uuid, path });
    SelectionKind::Vpn.validate(selector.uuid.as_deref(), selector.path.as_deref())?;
    let timeout = params.timeout.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if timeout == 0 || timeout > MAX_TIMEOUT_SECS {
        return Err(DomainError::validation(
            ErrorOperation::VpnOperation,
            field_name!("timeout"),
            Rule::Range {
                least: 1,
                most: MAX_TIMEOUT_SECS.cast_signed(),
            },
            format!("the timeout must be between 1 and {MAX_TIMEOUT_SECS} seconds"),
        )
        .into());
    }
    Ok((selector, Duration::from_secs(timeout)))
}

pub(crate) fn start(
    runtime: &Arc<DaemonRuntime>,
    params: VpnConnectParams,
    owner: &str,
) -> Result<Started> {
    let (selector, timeout) = selector_and_timeout(params)?;
    let first = VpnProgress::Preparing;
    let request_id = runtime.begin("vpn", owner, first, move |nm, operation| {
        run(nm, operation, &selector, timeout);
    })?;
    Ok(Started { request_id })
}

fn run(
    nm: &crate::nm::Nm,
    operation: &Operation<VpnProgress>,
    selector: &VpnSelector,
    timeout: Duration,
) {
    operation.tell(VpnProgress::Activating);
    let result = Application::new(nm)
        .connect_vpn(selector, timeout, Some(operation.cancellation()))
        .and_then(|result| nm.ensure_current_owner().map(|()| result));
    operation.tell(match operation.end(result) {
        End::Done(result) => VpnProgress::Connected(Box::new(result)),
        End::TooLate(result) => {
            let _ = Application::new(nm).disconnect_vpn(selector);
            tracing::info!(request_id = operation.id(), id = %result.vpn.id, "disconnected VPN that connected after cancellation");
            VpnProgress::Cancelled
        }
        End::Cancelled => VpnProgress::Cancelled,
        End::Failed(failure) => VpnProgress::Failed(failure),
    });
}

#[cfg(test)]
mod tests {
    use super::selector_and_timeout;
    use nm_api::events::VpnProgress;
    use nm_api::params::VpnConnectParams;

    #[test]
    fn late_cancellation_disconnects_the_vpn_without_deleting_its_profile() -> anyhow::Result<()> {
        use crate::test_support::workflows::{ACTIVE, FakeNm, Outcome, isolated};
        for rejected in [0, 301] {
            assert!(selector_and_timeout(connect("u", rejected)).is_err());
        }
        assert!(selector_and_timeout(connect("u", 300)).is_ok());
        isolated(
            concat!(
                module_path!(),
                "::late_cancellation_disconnects_the_vpn_without_deleting_its_profile"
            ),
            || {
                let fake = FakeNm::new([Outcome::CancelOnSuccess], true)?;
                let (selector, timeout) = selector_and_timeout(connect("test-vpn", 1))?;
                let (operation, told) = fake.operation(VpnProgress::Preparing)?;
                super::run(&fake.nm, &operation, &selector, timeout);
                assert_eq!(*told.borrow(), VpnProgress::Cancelled);
                let state = fake.state.lock().unwrap();
                assert_eq!(state.deactivated, [ACTIVE]);
                assert_eq!(state.deleted, 0);
                Ok(())
            },
        )
    }

    fn connect(uuid: &str, timeout: u64) -> VpnConnectParams {
        VpnConnectParams {
            uuid: Some(uuid.into()),
            timeout: Some(timeout),
            ..Default::default()
        }
    }
}
