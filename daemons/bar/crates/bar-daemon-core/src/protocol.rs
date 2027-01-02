use serde_json::{Value, json};

pub(crate) mod read_wire;
pub(crate) mod session_controls;

use bar_api::{API, CallError, method_entry, replies::ErrorCode};
pub use bar_api::{NAME, STREAMS, VERSION};

/// The streams of all five daemons.
pub mod stream {
    pub use bar_api::stream::*;
    use bar_api::{
        activity::{ActivityChanged, location::TimezoneChanged},
        compositor::{
            PreferencesChanged, WorkAreaChanged, displays::DisplaysChanged,
            workspaces::WorkspacesChanged,
        },
        notifications::{active::NotificationActiveChanged, settings::NotificationsChanged},
        power::{
            battery::BatteryChanged,
            profile::PowerProfileChanged,
            sleep::{PowerSleepChanged, SleepPolicyChanged},
        },
    };
    use shelllist_daemon_core::api::Watch;

    pub const ACTIVITY: &str = ActivityChanged::NAME;
    pub const TIMEZONE: &str = TimezoneChanged::NAME;
    pub const WORKSPACES: &str = WorkspacesChanged::NAME;
    pub const WORKAREA: &str = WorkAreaChanged::NAME;
    pub const COMPOSITOR: &str = PreferencesChanged::NAME;
    pub const DISPLAY_POLICY: &str = DisplaysChanged::NAME;
    pub const NOTIFICATIONS: &str = NotificationsChanged::NAME;
    pub const NOTIFICATION_ACTIVE: &str = NotificationActiveChanged::NAME;
    pub const BATTERY: &str = BatteryChanged::NAME;
    pub const POWER_PROFILE: &str = PowerProfileChanged::NAME;
    pub const POWER_SLEEP: &str = PowerSleepChanged::NAME;
    pub const SLEEP_POLICY: &str = SleepPolicyChanged::NAME;
}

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
    let CallError::Params(error) = error else {
        return unsupported_method(method);
    };
    invalid_params(method, &error)
}

fn invalid_params(method: &str, error: &serde_json::Error) -> Value {
    let message = format!("{method} parameters are invalid: {error}");
    bar_api::replies::error(ErrorCode::ValidationError, message)
}

/// Serialize typed wire DTOs at the protocol boundary, not in transport handlers.
pub(crate) fn serialized_success(data: impl serde::Serialize) -> Value {
    success(serde_json::to_value(data).expect("serializable bar reply"))
}

/// Malformed parameter text, reported before any method decodes it.
pub(crate) fn invalid_params_json(error: &serde_json::Error) -> Value {
    self::error("validation-error", format!("invalid params JSON: {error}"))
}

/// The parameters are read straight from their text, never through a value tree.
pub(crate) fn decode_request_text<T: serde::de::DeserializeOwned>(
    params_json: &str,
    method: &str,
) -> Result<T, Value> {
    serde_json::from_str(params_json).map_err(|error| invalid_params(method, &error))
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

/// Every method, in the order of the registry.
pub const METHODS: &[&str] = &[
    "search.catalog",
    "search.query",
    "search.release",
    "theme.configure",
    "theme.resolve",
    "bar.snapshot",
    "media.operation",
    "audio.adjust",
    "audio.setMuted",
    "audio.setInputMuted",
    "brightness.adjust",
    "brightness.set",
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
    bar_api::method_policy(name)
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

            method_entry("media.operation"),
            method_entry("audio.adjust"),
            method_entry("audio.setMuted"),
            method_entry("audio.setInputMuted"),
            method_entry("brightness.adjust"),
            method_entry("brightness.set"),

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
    use super::{METHODS, STREAMS, registry};
    use std::collections::BTreeSet;

    /// What has no type yet, see `api/bar/README.md`.
    const LATER: &[&str] = &["search.", "updates."];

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
}
