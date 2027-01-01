//! The battery: what it may be charged to, and the longer operations on it.
//!
//! What a change needs is asked and written down before the hardware is touched, so that a
//! daemon that starts again knows what it has to finish or to undo.
use bar_api::power::{
    battery::{
        AlertPolicyRequest, BatteryChanged, BatteryDeviceState, BatteryProfileAction,
        BatteryRequest, BatteryState, Changed, Handler, HistoryView, InhibitionRequest, NotChanged,
        ProtectionRequest, ThresholdOutcome, ThresholdRequest, Window,
    },
    operations::Change,
};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Never, Refused, Rule, Unknown},
};
use shelllist_daemon_tokio::frames::{Asker, States, refusal};

use super::PowerDaemon;
use crate::{
    battery::{
        self,
        config::{self, valid_thresholds},
        helper::ThresholdWriteResult,
        history_chart,
    },
    state::StateStore,
};

type Refusal = Refused<NotChanged>;

fn said(why: NotChanged, sentence: &str) -> Refusal {
    tracing::debug!(?why, sentence, "a change of the battery was refused");
    Refused::Said(why)
}

/// What was done to the battery is not known, and the journal says how that came.
fn unconfirmed(error: &anyhow::Error) -> Refusal {
    tracing::error!(
        error = format!("{error:#}"),
        "nobody knows what became of the battery"
    );
    Refused::Unknown(Unknown::Unconfirmed)
}

/// What the helper did not do, or did not confirm.
fn failed(error: anyhow::Error) -> Refusal {
    if battery::authorization::is_unknown(&error) {
        unconfirmed(&error)
    } else {
        refusal(error)
    }
}

/// Every level from 0 to 100, and the critical one not above the other.
fn check_levels(config: &config::BatteryConfig) -> Result<(), Refusal> {
    let percent = Rule::Range {
        least: 0,
        most: 100,
    };
    let (field, rule) = if config.warning_percent > 100 {
        (field_name!("warning_percent"), percent)
    } else if config.critical_percent > config.warning_percent {
        let other = field_name!("warning_percent");
        (field_name!("critical_percent"), Rule::Against { other })
    } else {
        return Ok(());
    };
    Err(Refused::Invalid { field, rule })
}

fn apply_policy(
    request: AlertPolicyRequest,
    config: &mut config::BatteryConfig,
) -> Result<(), Refusal> {
    if request == AlertPolicyRequest::default() {
        // Any of them would do, and a refusal names one.
        return Err(Refused::Invalid {
            field: field_name!("warning_percent"),
            rule: Rule::Missing,
        });
    }
    config.warning_percent = request.warning_percent.unwrap_or(config.warning_percent);
    config.critical_percent = request.critical_percent.unwrap_or(config.critical_percent);
    config.notify_when_full = request.notify_when_full.unwrap_or(config.notify_when_full);
    // Resolve legacy defaults before applying partial updates.
    let mut warning = config.warning_profile();
    let mut critical = config.critical_profile();
    if let Some(value) = request.auto_power_saver {
        let action = if value {
            BatteryProfileAction::PowerSaver
        } else {
            BatteryProfileAction::KeepCurrent
        };
        warning = action;
        critical = action;
    }
    config.warning_profile = Some(request.warning_profile.unwrap_or(warning));
    config.critical_profile = Some(request.critical_profile.unwrap_or(critical));
    config.auto_power_saver = config.policy().auto_power_saver;
    config.notify_warning = request.notify_warning.unwrap_or(config.notify_warning);
    config.notify_critical = request.notify_critical.unwrap_or(config.notify_critical);
    check_levels(config)
}

/// The methods, for whoever asks: a caller that waits, and an operation that may ask the person.
#[derive(Clone)]
pub(super) struct Battery {
    state: StateStore,
}

impl Battery {
    pub(super) const fn new(state: StateStore) -> Self {
        Self { state }
    }

    pub(super) async fn change(&self, change: Change) -> Answer<Changed, NotChanged> {
        match change {
            Change::SetThresholds(request) => self.set_thresholds(request).await,
            Change::SetProtection(request) => self.set_protection(request).await,
            Change::ChargeOnce(request) => self.charge_once(request).await,
            Change::SetChargingInhibited(request) => self.set_charging_inhibited(request).await,
            Change::StartCalibration(request) => self.start_calibration(request).await,
            Change::CancelCalibration(request) => self.cancel_calibration(request).await,
        }
    }

    async fn save_policy_change(
        &self,
        next_config: config::BatteryConfig,
    ) -> Answer<Changed, NotChanged> {
        save_config(&next_config).await?;
        self.changed(None).await
    }

    async fn apply_policy_change(
        &self,
        battery_id: &str,
        (start, end): (u8, u8),
        previous_config: config::BatteryConfig,
        mut next_config: config::BatteryConfig,
    ) -> Answer<Changed, NotChanged> {
        save_config(&next_config).await?;
        match battery::helper::set_thresholds(battery_id, start, end).await {
            Ok(result) => {
                let device = next_config.device_mut(battery_id);
                device.accepted_reported_start_percent = Some(result.actual_start_percent);
                device.accepted_reported_end_percent = Some(result.actual_end_percent);
                save_config(&next_config).await?;
                self.hardware_changed(battery_id, Some(result)).await
            }
            Err(error) => {
                if let Err(rollback) = config::save_config(&previous_config).await {
                    return Err(refusal(error.context(format!(
                        "battery configuration rollback also failed: {rollback}"
                    ))));
                }
                Err(failed(error))
            }
        }
    }

    // Caller still holds the effects lock: another action cannot install a
    // newer uncertainty fence between this confirmation and clearing it.
    async fn hardware_changed(
        &self,
        battery_id: &str,
        result: Option<ThresholdWriteResult>,
    ) -> Answer<Changed, NotChanged> {
        let mut runtime = load_runtime().await?;
        runtime
            .authorization_uncertain_batteries
            .retain(|id| id != battery_id);
        save_runtime(&runtime).await?;
        self.changed(result.map(|result| outcome(battery_id, &result)))
            .await
    }

    /// The change is made. When the battery cannot be read after it, nobody can say that it took.
    async fn changed(&self, operation: Option<ThresholdOutcome>) -> Answer<Changed, NotChanged> {
        let read = battery::refresh_state(&self.state).await;
        read.map_err(|error| unconfirmed(&error))?;
        Ok(Changed {
            battery: self.state.published::<BatteryChanged>().await.state,
            operation,
        })
    }

    async fn set_thresholds(&self, request: ThresholdRequest) -> Answer<Changed, NotChanged> {
        check_thresholds(request.start_percent, request.end_percent)?;
        if config::validate_battery_id(&request.battery_id).is_err() {
            return Err(Refused::Invalid {
                field: field_name!("battery_id"),
                rule: Rule::Form,
            });
        }

        let _guard = battery::lock_effects().await;
        let previous_config = editable_policy().await?;
        let mut next_config = previous_config.clone();
        let protection_active = {
            let device = next_config.device_mut(&request.battery_id);
            device.protected_start_percent = request.start_percent;
            device.protected_end_percent = request.end_percent;
            let active = device.manage_thresholds && device.protection_enabled;
            if active {
                device.accepted_reported_start_percent = None;
                device.accepted_reported_end_percent = None;
            }
            active
        };
        if protection_active {
            let thresholds = (request.start_percent, request.end_percent);
            self.apply_policy_change(
                &request.battery_id,
                thresholds,
                previous_config,
                next_config,
            )
            .await
        } else {
            self.save_policy_change(next_config).await
        }
    }

    async fn set_protection(&self, request: ProtectionRequest) -> Answer<Changed, NotChanged> {
        let requested_thresholds = optional_thresholds(request.start_percent, request.end_percent)?;
        let _guard = battery::lock_effects().await;
        let battery_id = requested_battery_id(request.battery_id.as_deref(), &self.state).await?;
        let previous_config = editable_policy().await?;
        let mut next_config = previous_config.clone();
        let device = next_config.device_mut(&battery_id);
        if let Some((start, end)) = requested_thresholds {
            device.protected_start_percent = start;
            device.protected_end_percent = end;
        }
        device.manage_thresholds = true;
        device.protection_enabled = request.enabled;
        let thresholds = device.desired_thresholds();
        device.accepted_reported_start_percent = None;
        device.accepted_reported_end_percent = None;
        self.apply_policy_change(&battery_id, thresholds, previous_config, next_config)
            .await
    }

    async fn charge_once(&self, request: BatteryRequest) -> Answer<Changed, NotChanged> {
        let _guard = battery::lock_effects().await;
        let (battery_id, restore_start, restore_end) = self
            .state
            .read(|s| {
                require_power(&s.battery)?;
                let device = requested_device(request.battery_id.as_deref(), &s.battery)?;
                let (start, end) = restoration_thresholds(device)?;
                Ok::<_, Refusal>((device.id.clone(), start, end))
            })
            .await?;
        let previous_runtime = load_runtime().await?;
        require_idle(&previous_runtime)?;
        let mut runtime = config::BatteryRuntimeState::start_charge_once(
            crate::time::unix_ms(),
            battery_id.clone(),
            restore_start,
            restore_end,
        );
        runtime
            .authorization_uncertain_batteries
            .clone_from(&previous_runtime.authorization_uncertain_batteries);
        save_runtime(&runtime).await?;
        match battery::helper::set_thresholds(&battery_id, 0, 100).await {
            Ok(result) => self.hardware_changed(&battery_id, Some(result)).await,
            Err(error) => Err(rollback_runtime(&previous_runtime, error).await),
        }
    }

    async fn set_charging_inhibited(
        &self,
        request: InhibitionRequest,
    ) -> Answer<Changed, NotChanged> {
        let _guard = battery::lock_effects().await;
        let battery_id = requested_battery_id(request.battery_id.as_deref(), &self.state).await?;
        self.state
            .read(|s| require_behaviour(&s.battery, &battery_id, "inhibit-charge").map(|_| ()))
            .await?;
        let previous = load_runtime().await?;
        if request.enabled {
            start_charging_inhibition(&battery_id, &previous).await
        } else {
            stop_charging_inhibition(&battery_id, previous).await
        }?;
        self.hardware_changed(&battery_id, None).await
    }

    async fn start_calibration(&self, request: BatteryRequest) -> Answer<Changed, NotChanged> {
        let _guard = battery::lock_effects().await;
        let battery_id = requested_battery_id(request.battery_id.as_deref(), &self.state).await?;
        let (restore_start, restore_end) = self
            .state
            .read(|s| {
                require_power(&s.battery)?;
                let device = require_behaviour(&s.battery, &battery_id, "force-discharge")?;
                restoration_thresholds(device)
            })
            .await?;
        let previous = load_runtime().await?;
        begin_calibration(&battery_id, restore_start, restore_end, &previous).await?;
        self.hardware_changed(&battery_id, None).await
    }

    async fn cancel_calibration(&self, request: BatteryRequest) -> Answer<Changed, NotChanged> {
        let _guard = battery::lock_effects().await;
        let battery_id = requested_battery_id(request.battery_id.as_deref(), &self.state).await?;
        let mut runtime = load_runtime().await?;
        if runtime.operation != config::OperationKind::Calibration
            || runtime.operation_battery_id != battery_id
        {
            return Err(said(
                NotChanged::NotRunning,
                "the battery is not being calibrated",
            ));
        }
        // Persist cancellation before touching hardware. A failed restoration
        // must retry restoration on restart, never resume force-discharge.
        runtime.operation_phase = config::OperationPhase::Restoring;
        save_runtime(&runtime).await?;
        battery::helper::set_charge_behaviour(&battery_id, "auto")
            .await
            .map_err(failed)?;
        let (Some(start), Some(end)) = (
            runtime.operation_restore_start_percent,
            runtime.operation_restore_end_percent,
        ) else {
            return Err(refusal(anyhow::anyhow!(
                "calibration restoration thresholds are missing"
            )));
        };
        let result = battery::helper::set_thresholds(&battery_id, start, end)
            .await
            .map_err(failed)?;
        runtime
            .complete_calibration_restoration(
                result.actual_start_percent,
                result.actual_end_percent,
                result.verified,
            )
            .map_err(refusal)?;
        save_runtime(&runtime).await?;
        self.hardware_changed(&battery_id, None).await
    }

    async fn set_alert_policy(&self, request: AlertPolicyRequest) -> Answer<Changed, NotChanged> {
        let _guard = battery::lock_effects().await;
        let mut next_config = config::load_config().await.map_err(refusal)?;
        let requested_actions = [
            request
                .warning_profile
                .filter(|action| *action != next_config.warning_profile()),
            request
                .critical_profile
                .filter(|action| *action != next_config.critical_profile()),
        ];
        apply_policy(request, &mut next_config)?;
        // Keep-current is always valid, even if the profile service is offline.
        let unavailable = self
            .state
            .read(|s| {
                let mut profiles = requested_actions.into_iter().flatten();
                let known = &s.power_profile.profiles;
                s.power_profile.available
                    && profiles
                        .by_ref()
                        .filter_map(BatteryProfileAction::profile)
                        .any(|profile| !known.iter().any(|item| item.name == profile))
            })
            .await;
        if unavailable {
            return Err(said(
                NotChanged::NoProfile,
                "there is no such power profile",
            ));
        }
        self.save_policy_change(next_config).await
    }
}

impl Handler for PowerDaemon {
    type Caller = Asker;

    async fn battery_history(&self, window: Window, _: Asker) -> Answer<HistoryView, Never> {
        let history = battery::history_snapshot();
        let chart = history_chart::project(&history, window.hours());
        Ok(HistoryView {
            history,
            window,
            chart,
        })
    }

    async fn set_thresholds(
        &self,
        request: ThresholdRequest,
        _: Asker,
    ) -> Answer<Changed, NotChanged> {
        self.battery.set_thresholds(request).await
    }

    async fn set_protection(
        &self,
        request: ProtectionRequest,
        _: Asker,
    ) -> Answer<Changed, NotChanged> {
        self.battery.set_protection(request).await
    }

    async fn charge_once(&self, request: BatteryRequest, _: Asker) -> Answer<Changed, NotChanged> {
        self.battery.charge_once(request).await
    }

    async fn set_charging_inhibited(
        &self,
        request: InhibitionRequest,
        _: Asker,
    ) -> Answer<Changed, NotChanged> {
        self.battery.set_charging_inhibited(request).await
    }

    async fn start_calibration(
        &self,
        request: BatteryRequest,
        _: Asker,
    ) -> Answer<Changed, NotChanged> {
        self.battery.start_calibration(request).await
    }

    async fn cancel_calibration(
        &self,
        request: BatteryRequest,
        _: Asker,
    ) -> Answer<Changed, NotChanged> {
        self.battery.cancel_calibration(request).await
    }

    async fn set_alert_policy(
        &self,
        request: AlertPolicyRequest,
        _: Asker,
    ) -> Answer<Changed, NotChanged> {
        self.battery.set_alert_policy(request).await
    }

    async fn battery_changed(&self, (): (), _: Asker) -> Answer<States<BatteryChanged>, Never> {
        self.state.watch().await
    }
}

fn outcome(battery_id: &str, result: &ThresholdWriteResult) -> ThresholdOutcome {
    ThresholdOutcome {
        battery_id: battery_id.into(),
        start_percent: result.actual_start_percent,
        end_percent: result.actual_end_percent,
        verified: result.verified,
    }
}

async fn load_runtime() -> Result<config::BatteryRuntimeState, Refusal> {
    config::load_runtime().await.map_err(refusal)
}

async fn save_runtime(runtime: &config::BatteryRuntimeState) -> Result<(), Refusal> {
    config::save_runtime(runtime).await.map_err(refusal)
}

async fn save_config(config: &config::BatteryConfig) -> Result<(), Refusal> {
    config::save_config(config).await.map_err(refusal)
}

fn require_power(battery: &BatteryState) -> Result<(), Refusal> {
    if battery.plugged {
        return Ok(());
    }
    Err(said(
        NotChanged::NotPlugged,
        "the computer is not plugged in",
    ))
}

fn require_idle(runtime: &config::BatteryRuntimeState) -> Result<(), Refusal> {
    if runtime.has_durable_operation() {
        return Err(said(
            NotChanged::Occupied,
            "another durable battery operation is active",
        ));
    }
    Ok(())
}

fn restoration_thresholds(device: &BatteryDeviceState) -> Result<(u8, u8), Refusal> {
    let (start, end) = (
        device.protection.start_percent,
        device.protection.end_percent,
    );
    let unreadable = || said(NotChanged::NotSupported, "its thresholds cannot be read");
    start.zip(end).ok_or_else(unreadable)
}

fn require_behaviour<'a>(
    battery: &'a BatteryState,
    battery_id: &str,
    behaviour: &str,
) -> Result<&'a BatteryDeviceState, Refusal> {
    let device = requested_device(Some(battery_id), battery)?;
    let mut available = device.protection.available_behaviours.iter();
    if available.any(|value| value == behaviour) {
        return Ok(device);
    }
    Err(said(NotChanged::NotSupported, behaviour))
}

fn check_thresholds(start: u8, end: u8) -> Result<(), Refusal> {
    if valid_thresholds(start, end) {
        return Ok(());
    }
    Err(if end > 100 {
        Refused::Invalid {
            field: field_name!("end_percent"),
            rule: Rule::Range {
                least: 1,
                most: 100,
            },
        }
    } else {
        Refused::Invalid {
            field: field_name!("start_percent"),
            rule: Rule::Against {
                other: field_name!("end_percent"),
            },
        }
    })
}

fn optional_thresholds(start: Option<u8>, end: Option<u8>) -> Result<Option<(u8, u8)>, Refusal> {
    let missing = |field| Refused::Invalid {
        field,
        rule: Rule::Missing,
    };
    match (start, end) {
        (None, None) => Ok(None),
        (Some(start), Some(end)) => check_thresholds(start, end).map(|()| Some((start, end))),
        (None, Some(_)) => Err(missing(field_name!("start_percent"))),
        (Some(_), None) => Err(missing(field_name!("end_percent"))),
    }
}

async fn begin_calibration(
    battery_id: &str,
    restore_start: u8,
    restore_end: u8,
    previous: &config::BatteryRuntimeState,
) -> Result<(), Refusal> {
    require_idle(previous)?;
    let mut next = config::BatteryRuntimeState::start_calibration(
        crate::time::unix_ms(),
        battery_id.to_string(),
        restore_start,
        restore_end,
    );
    next.authorization_uncertain_batteries
        .clone_from(&previous.authorization_uncertain_batteries);
    save_runtime(&next).await?;
    if let Err(error) = battery::helper::set_thresholds(battery_id, 0, 100).await {
        return Err(rollback_runtime(previous, error).await);
    }
    if let Err(error) = battery::helper::set_charge_behaviour(battery_id, "force-discharge").await {
        let thresholds = (restore_start, restore_end);
        return Err(rollback_calibration(battery_id, thresholds, previous, error).await);
    }
    Ok(())
}

async fn rollback_runtime(previous: &config::BatteryRuntimeState, error: anyhow::Error) -> Refusal {
    if battery::authorization::is_unknown(&error) {
        // The writer persisted a no-replay fence. Preserve restoration data
        // rather than claiming a failed start could not have touched hardware.
        return unconfirmed(&error);
    }
    match config::save_runtime(previous).await {
        Ok(()) => refusal(error),
        // Then a word of the helper would say too little: the files tell of an operation
        // that did not begin.
        Err(rollback) => refusal(anyhow::anyhow!(
            "{error:#}; battery state rollback also failed: {rollback:#}"
        )),
    }
}

async fn rollback_calibration(
    battery_id: &str,
    (start, end): (u8, u8),
    previous: &config::BatteryRuntimeState,
    error: anyhow::Error,
) -> Refusal {
    if battery::authorization::is_unknown(&error) {
        return unconfirmed(&error);
    }
    let mut more = String::new();
    match battery::helper::set_thresholds(battery_id, start, end).await {
        Ok(result) if !result.verified => more.push_str(&format!(
            "; threshold rollback reported {}–{} instead of {start}–{end}",
            result.actual_start_percent, result.actual_end_percent
        )),
        Ok(_) => {}
        Err(cause) => {
            more.push_str(&format!("; threshold rollback also failed: {cause:#}"));
            if battery::authorization::is_unknown(&cause) {
                return unconfirmed(&anyhow::anyhow!("{error:#}{more}"));
            }
        }
    }
    if let Err(cause) = config::save_runtime(previous).await {
        more.push_str(&format!(
            "; calibration state rollback also failed: {cause:#}"
        ));
    }
    if more.is_empty() {
        refusal(error)
    } else {
        refusal(anyhow::anyhow!("{error:#}{more}"))
    }
}

async fn start_charging_inhibition(
    battery_id: &str,
    previous: &config::BatteryRuntimeState,
) -> Result<(), Refusal> {
    require_idle(previous)?;
    let mut next =
        config::BatteryRuntimeState::start_inhibit(crate::time::unix_ms(), battery_id.to_string());
    next.authorization_uncertain_batteries
        .clone_from(&previous.authorization_uncertain_batteries);
    save_runtime(&next).await?;
    if let Err(error) = battery::helper::set_charge_behaviour(battery_id, "inhibit-charge").await {
        return Err(rollback_runtime(previous, error).await);
    }
    Ok(())
}

async fn stop_charging_inhibition(
    battery_id: &str,
    mut runtime: config::BatteryRuntimeState,
) -> Result<(), Refusal> {
    if runtime.operation != config::OperationKind::Inhibit
        || runtime.operation_battery_id != battery_id
    {
        return Err(said(NotChanged::NotRunning, "charging is not inhibited"));
    }
    battery::helper::set_charge_behaviour(battery_id, "auto")
        .await
        .map_err(failed)?;
    runtime.clear_operation();
    save_runtime(&runtime).await
}

// Caller holds the battery effects lock through persistence and hardware writes.
async fn editable_policy() -> Result<config::BatteryConfig, Refusal> {
    let config = config::load_config().await.map_err(refusal)?;
    require_idle(&load_runtime().await?)?;
    Ok(config)
}

fn requested_device<'a>(
    requested: Option<&str>,
    battery: &'a BatteryState,
) -> Result<&'a BatteryDeviceState, Refusal> {
    let device = match requested {
        Some(id) => battery.devices.iter().find(|device| device.id == id),
        None => battery.devices.first(),
    };
    device.ok_or_else(|| said(NotChanged::NoBattery, "there is no such battery"))
}

async fn requested_battery_id(
    requested: Option<&str>,
    state: &StateStore,
) -> Result<String, Refusal> {
    state
        .read(|s| requested_device(requested, &s.battery).map(|device| device.id.clone()))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery::config::BatteryConfig;

    #[test]
    fn level_policy_partial_updates_preserve_independent_actions() {
        let mut config = BatteryConfig {
            auto_power_saver: false,
            ..Default::default()
        };
        let request = AlertPolicyRequest {
            warning_profile: Some(BatteryProfileAction::Balanced),
            notify_warning: Some(false),
            notify_when_full: Some(false),
            ..Default::default()
        };
        apply_policy(request, &mut config).unwrap();
        assert_eq!(config.warning_profile(), BatteryProfileAction::Balanced);
        assert_eq!(config.critical_profile(), BatteryProfileAction::KeepCurrent);
        assert!(!config.notify_warning && config.notify_critical && !config.notify_when_full);
        let request = AlertPolicyRequest {
            notify_critical: Some(false),
            ..Default::default()
        };
        apply_policy(request, &mut config).unwrap();
        assert_eq!(config.warning_profile(), BatteryProfileAction::Balanced);
        assert_eq!(config.critical_profile(), BatteryProfileAction::KeepCurrent);
        assert!(!config.notify_warning && !config.notify_critical);
        let request = AlertPolicyRequest {
            warning_profile: Some(BatteryProfileAction::KeepCurrent),
            critical_profile: Some(BatteryProfileAction::Performance),
            ..Default::default()
        };
        apply_policy(request, &mut config).unwrap();
        assert_eq!(config.warning_profile(), BatteryProfileAction::KeepCurrent);
        assert_eq!(config.critical_profile(), BatteryProfileAction::Performance);
        let levels = |warning, critical| AlertPolicyRequest {
            warning_percent: Some(warning),
            critical_percent: Some(critical),
            ..Default::default()
        };
        for (request, name) in [
            (AlertPolicyRequest::default(), "warning_percent"),
            (levels(5, 10), "critical_percent"),
            (levels(101, 10), "warning_percent"),
        ] {
            let Err(Refused::Invalid { field, .. }) = apply_policy(request, &mut config) else {
                panic!("{name}");
            };
            assert_eq!(field.as_str(), name);
        }
    }

    #[test]
    fn a_threshold_that_breaks_a_rule_is_named() {
        let field = |start, end| match optional_thresholds(start, end) {
            Err(Refused::Invalid { field, .. }) => field.as_str().to_owned(),
            other => format!("{other:?}"),
        };
        assert_eq!(field(Some(80), Some(80)), "start_percent");
        assert_eq!(field(Some(80), Some(101)), "end_percent");
        assert_eq!(field(Some(80), None), "end_percent");
        assert_eq!(field(None, Some(80)), "start_percent");
        assert_eq!(optional_thresholds(None, None).unwrap(), None);
        let given = optional_thresholds(Some(75), Some(80));
        assert_eq!(given.unwrap(), Some((75, 80)));
    }
}
