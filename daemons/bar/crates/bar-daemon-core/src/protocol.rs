use serde_json::{Value, json};

pub(crate) mod activity_wire;
pub(crate) mod battery_wire;
pub(crate) mod notification_wire;
pub(crate) mod read_wire;
pub(crate) mod session_controls;
pub(crate) mod sleep_wire;

use bar_api::{API, CallError, method_entry, replies::ErrorCode};
pub use bar_api::{NAME, STREAMS, VERSION, stream};

pub(crate) fn success(data: Value) -> Value {
    shelllist_daemon_core::success(API, data)
}

/// Why a method was refused.
pub(crate) struct Refusal {
    code: ErrorCode,
    message: String,
}

impl Refusal {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn reply(self) -> Value {
        bar_api::replies::error(self.code, self.message)
    }
}

/// The answer to a method that `bar-api` declares.
pub(crate) fn answer(result: Result<impl serde::Serialize, Refusal>) -> Value {
    match result {
        Ok(reply) => bar_api::replies::success(reply),
        Err(refusal) => refusal.reply(),
    }
}

/// The answer to a call that is no request of `bar-api`.
pub(crate) fn refuse(method: &str, error: CallError) -> Value {
    match error {
        CallError::UnknownMethod => unsupported_method(method),
        CallError::Params(error) if method.starts_with("location") => {
            bar_api::replies::error(ErrorCode::LocationError, error.to_string())
        }
        CallError::Params(error)
            if method.starts_with("displayLayout.") || method.starts_with("displayProfiles.") =>
        {
            bar_api::replies::error(ErrorCode::DisplayLayoutFailed, error.to_string())
        }
        CallError::Params(error) if method.starts_with("displayFocus.") => {
            bar_api::replies::error(ErrorCode::DisplayFocusFailed, error.to_string())
        }
        CallError::Params(error) if method.starts_with("agenda.") => {
            bar_api::replies::error(ErrorCode::AgendaError, error.to_string())
        }
        CallError::Params(error)
            if method.starts_with("audio.") || method.starts_with("battery.operation.") =>
        {
            bar_api::replies::error(ErrorCode::ValidationError, error.to_string())
        }
        CallError::Params(error) => bar_api::replies::error(
            ErrorCode::ValidationError,
            format!("{method} parameters are invalid: {error}"),
        ),
    }
}

/// Serialize typed wire DTOs at the protocol boundary, not in transport handlers.
pub(crate) fn serialized_success(data: impl serde::Serialize) -> Value {
    success(serde_json::to_value(data).expect("serializable bar reply"))
}

pub(crate) fn decode_request<T: serde::de::DeserializeOwned>(
    params: Value,
    method: &str,
) -> Result<T, Value> {
    serde_json::from_value(params).map_err(|value| {
        error(
            "validation-error",
            format!("{method} parameters are invalid: {value}"),
        )
    })
}
/// Malformed parameter text, reported before any method decodes it.
pub(crate) fn invalid_params_json(error: &serde_json::Error) -> Value {
    self::error("validation-error", format!("invalid params JSON: {error}"))
}

/// `decode_request` for parameters still in their JSON text: the request is
/// read straight from the text, never through a value tree. Replies match the
/// value path: malformed text first, then the typed error without a position.
pub(crate) fn decode_request_text<T: serde::de::DeserializeOwned>(
    params_json: &str,
    method: &str,
) -> Result<T, Value> {
    serde_json::from_str(params_json).map_err(|error| {
        if let Err(malformed) = serde_json::from_str::<serde::de::IgnoredAny>(params_json) {
            return invalid_params_json(&malformed);
        }
        let message = error.to_string();
        let position = format!(" at line {} column {}", error.line(), error.column());
        let message = message.strip_suffix(&position).unwrap_or(&message);
        self::error(
            "validation-error",
            format!("{method} parameters are invalid: {message}"),
        )
    })
}

pub(crate) fn error(code: &str, message: impl Into<String>) -> Value {
    shelllist_daemon_core::error(API, shelllist_daemon_core::ApiError::new(code, message))
}
pub(crate) fn unsupported_method(method: &str) -> Value {
    error(
        "unsupported-method",
        format!("Unsupported bar-api method: {method}"),
    )
}

/// Complete ordered method registry for protocol version 1.
pub const METHODS: &[&str] = &[
    "search.catalog",
    "search.query",
    "search.release",
    "theme.configure",
    "theme.resolve",
    "bar.snapshot",
    "activity.queryRange",
    "activity.refresh",
    "agenda.list",
    "agenda.get",
    "agenda.create",
    "agenda.patch",
    "agenda.delete",
    "agenda.markers",
    "agenda.receipt",
    "agenda.schedule",
    "locations.search",
    "locations.add",
    "locations.remove",
    "location.status",
    "location.setManual",
    "location.returnToAutomatic",
    "location.detect",
    "location.resume",
    "todos.create",
    "todos.complete",
    "todos.delete",
    "workspace.focus",
    "workspace.context",
    "workspace.command",
    "workspace.create",
    "workspace.close",
    "workspace.placement.apply",
    "workspace.lease.release",
    "workspace.operation.get",
    "media.operation",
    "audio.adjust",
    "audio.setMuted",
    "audio.setInputMuted",
    "brightness.adjust",
    "brightness.set",
    "battery.history",
    "battery.operation.start",
    "battery.operation.status",
    "battery.operation.cancel",
    "battery.setThresholds",
    "battery.setProtection",
    "battery.chargeOnce",
    "battery.setChargingInhibited",
    "battery.startCalibration",
    "battery.cancelCalibration",
    "battery.setAlertPolicy",
    "powerProfile.set",
    "powerProfile.resumeAutomatic",
    "powerProfile.setBatteryAware",
    "powerProfile.setActionEnabled",
    "powerSleep.lock",
    "powerSleep.suspend",
    "powerSleep.hibernate",
    "powerSleep.setKeepAwake",
    "powerSleep.setPolicy",
    "powerSleep.idle",
    "powerSleep.cancelCritical",
    "powerSleep.setCriticalPolicy",
    "displayProfiles.set",
    "displayPolicy.set",
    "displayFocus.set",
    "displayFocus.reset",
    "displayLayout.preview",
    "displayLayout.confirm",
    "displayLayout.revert",
    "notifications.togglePanel",
    "notifications.toggleDnd",
    "notifications.setDnd",
    "notifications.setAppPolicy",
    "notifications.prepareDelete",
    "notifications.delete",
    "notifications.list",
    "notifications.queryHistory",
    "notifications.queryCenter",
    "notifications.dismiss",
    "notifications.setReading",
    "notifications.setSettings",
    "notifications.contextAction",
    "notifications.snoozeSharing",
    "notifications.clear",
    "notifications.clearGroup",
    "notifications.snooze",
    "notifications.invokeAction",
    "notifications.reply",
    "updates.refresh",
    "updates.queryHistory",
    "updates.getOverview",
    "updates.listGenerations",
    "updates.getGeneration",
    "updates.getPackagePolicy",
    "updates.setPackagePolicy",
    "updates.readLog",
    "updates.runAction",
];

/// Only declared policies participate in deadline enforcement during migration.
pub(crate) fn method_policy(name: &str) -> Option<shelllist_daemon_core::MethodPolicy> {
    if matches!(name, "search.catalog" | "search.query" | "search.release") {
        use shelllist_daemon_core::{ExecutionMode, MethodPolicy, Sensitivity};
        let mut policy =
            MethodPolicy::new(ExecutionMode::Read, Sensitivity::SensitiveRead, "search");
        policy.request_bytes = 32 * 1024 * 1024;
        return Some(policy);
    }
    if let Some(policy) = bar_api::method_policy(name) {
        return Some(policy);
    }
    match name {
        "workspace.context"
        | "workspace.command"
        | "workspace.create"
        | "workspace.close"
        | "workspace.placement.apply"
        | "workspace.lease.release"
        | "workspace.operation.get" => Some(crate::workspace::policy(name)),
        _ => None,
    }
}

/// Returns machine-readable method and stream metadata.
pub fn registry() -> Value {
    json!({
        "protocol": NAME,
        "version": VERSION,
        "methods": [
            { "name": "search.catalog", "params": {"owner":"result-store-1", "revision":1, "items":[]}, "result":"owner,revision", "ownership":"transport-scoped; cleared on disconnect", "limits":{"catalogs_per_client":128,"items_per_catalog":20000,"bytes_per_client":4194304} },
            { "name": "search.query", "params": {"owner":"result-store-1", "revision":1,"generation":1,"query":""}, "result":"owner,revision,generation,keys" },
            { "name": "search.release", "params": {"owner":"result-store-1"}, "result":"owner" },
            method_entry("theme.configure"),
            method_entry("theme.resolve"),
            method_entry("bar.snapshot"),
            method_entry("activity.queryRange"),
            method_entry("activity.refresh"),
            method_entry("agenda.list"),
            method_entry("agenda.get"),
            method_entry("agenda.create"),
            method_entry("agenda.patch"),
            method_entry("agenda.delete"),
            method_entry("agenda.markers"),
            method_entry("agenda.receipt"),
            method_entry("agenda.schedule"),
            method_entry("locations.search"),
            method_entry("locations.add"),
            method_entry("locations.remove"),
            method_entry("location.status"),
            method_entry("location.setManual"),
            method_entry("location.returnToAutomatic"),
            method_entry("location.detect"),
            method_entry("location.resume"),
            method_entry("todos.create"),
            method_entry("todos.complete"),
            method_entry("todos.delete"),
            { "name": "workspace.focus", "params": { "workspace_id": 1, "on_current_monitor": false }, "result": "operation" },
            crate::workspace::contract::<Value>("workspace.context"),
            crate::workspace::contract::<crate::workspace::Command>("workspace.command"),
            crate::workspace::contract::<shelllist_daemon_core::workspace_wire::Create>("workspace.create"),
            crate::workspace::contract::<shelllist_daemon_core::workspace_wire::Close>("workspace.close"),
            crate::workspace::contract::<shelllist_daemon_core::workspace_wire::Placement>("workspace.placement.apply"),
            crate::workspace::contract::<shelllist_daemon_core::workspace_wire::Lease>("workspace.lease.release"),
            crate::workspace::contract::<shelllist_daemon_core::workspace_wire::Lookup>("workspace.operation.get"),
            method_entry("media.operation"),
            method_entry("audio.adjust"),
            method_entry("audio.setMuted"),
            method_entry("audio.setInputMuted"),
            method_entry("brightness.adjust"),
            method_entry("brightness.set"),
            method_entry("battery.history"),
            method_entry("battery.operation.start"),
            method_entry("battery.operation.status"),
            method_entry("battery.operation.cancel"),
            method_entry("battery.setThresholds"),
            method_entry("battery.setProtection"),
            method_entry("battery.chargeOnce"),
            method_entry("battery.setChargingInhibited"),
            method_entry("battery.startCalibration"),
            method_entry("battery.cancelCalibration"),
            method_entry("battery.setAlertPolicy"),
            method_entry("powerProfile.set"),
            method_entry("powerProfile.resumeAutomatic"),
            method_entry("powerProfile.setBatteryAware"),
            method_entry("powerProfile.setActionEnabled"),
            method_entry("powerSleep.lock"),
            method_entry("powerSleep.suspend"),
            method_entry("powerSleep.hibernate"),
            method_entry("powerSleep.setKeepAwake"),
            method_entry("powerSleep.setPolicy"),
            method_entry("powerSleep.idle"),
            method_entry("powerSleep.cancelCritical"),
            method_entry("powerSleep.setCriticalPolicy"),
            method_entry("displayProfiles.set"),
            method_entry("displayPolicy.set"),
            method_entry("displayFocus.set"),
            method_entry("displayFocus.reset"),
            method_entry("displayLayout.preview"),
            method_entry("displayLayout.confirm"),
            method_entry("displayLayout.revert"),
            method_entry("notifications.togglePanel"),
            method_entry("notifications.toggleDnd"),
            method_entry("notifications.setDnd"),
            method_entry("notifications.setAppPolicy"),
            method_entry("notifications.prepareDelete"),
            method_entry("notifications.delete"),
            method_entry("notifications.list"),
            method_entry("notifications.queryCenter"),
            method_entry("notifications.queryHistory"),
            method_entry("notifications.dismiss"),
            method_entry("notifications.snoozeSharing"),
            method_entry("notifications.contextAction"),
            method_entry("notifications.setSettings"),
            method_entry("notifications.setReading"),
            method_entry("notifications.clear"),
            method_entry("notifications.clearGroup"),
            method_entry("notifications.snooze"),
            method_entry("notifications.invokeAction"),
            method_entry("notifications.reply"),
            { "name": "updates.refresh", "params": {}, "result": "updates" },
            { "name": "updates.queryHistory", "params": { "query": "", "cursor": null, "run_id": null, "limit": 50, "lane": null, "outcome": null, "anchor_ids": [] }, "result": "history" },
            { "name": "updates.getOverview", "params": {}, "result": "overview" },
            {"name":"updates.listGenerations","params":{"offset":0,"revision":null,"query":"","page":""},"result":"generations"},
            {"name":"updates.getGeneration","params":{"generation":1,"page":"system","offset":0,"query":"","revision":null},"result":"generation"},
            {"name":"updates.getPackagePolicy","params":{"package":"","store_path":null},"result":"package_policy"},
            {"name":"updates.setPackagePolicy","params":{"package":"","source":"stable","pin":null,"expected_revision":0},"result":"package_policy"},
            { "name": "updates.readLog", "params": { "run_id": "boot-123-run" }, "result": "log" },
            { "name": "updates.runAction", "params": { "action": "check-ai-tools", "tool": null }, "result": "action" }
        ],
        "streams": STREAMS.iter().map(|name| stream_metadata(name)).collect::<Vec<_>>()
    })
}

fn stream_metadata(name: &str) -> Value {
    bar_api::events::registry(stream::find(name).expect("registered stream"))
}

#[cfg(test)]
mod tests {
    use super::{ErrorCode, METHODS, STREAMS, refuse, registry};
    use std::collections::BTreeSet;

    /// What has no type yet, see `api/bar/README.md`.
    const LATER: &[&str] = &["search.", "updates.", "workspace."];

    #[test]
    fn every_method_has_a_type_or_is_of_a_family_that_is_still_to_move() {
        for method in METHODS {
            let typed = bar_api::methods().any(|it| it == *method);
            let later = LATER.iter().any(|family| method.starts_with(family));
            assert_ne!(typed, later, "{method}");
        }
        let all: BTreeSet<_> = METHODS.iter().copied().collect();
        assert_eq!(all.len(), METHODS.len());
        assert!(bar_api::methods().all(|method| all.contains(method)));
    }

    #[test]
    fn the_registry_has_every_method_and_every_stream() {
        let registry = registry();
        let names = |key: &str| -> Vec<String> {
            let entries = registry[key].as_array().unwrap().iter();
            entries
                .map(|it| it["name"].as_str().unwrap().into())
                .collect()
        };
        let methods = names("methods");
        assert_eq!(methods.len(), METHODS.len());
        assert!(
            METHODS
                .iter()
                .all(|it| methods.iter().any(|name| name == it))
        );
        assert_eq!(names("streams"), STREAMS);
    }

    /// The daemon asks the system bus before it refuses these, so no test sends them.
    #[test]
    fn wrong_parameters_of_a_location_are_refused_with_its_code() {
        for method in bar_api::methods().filter(|it| it.starts_with("location.")) {
            let Err(error) = bar_api::check_params(method, "text".into()) else {
                assert_eq!(method, "location.status");
                continue;
            };
            let code = ErrorCode::LocationError.as_str();
            assert_eq!(refuse(method, error)["error"]["code"], code, "{method}");
        }
    }
}
