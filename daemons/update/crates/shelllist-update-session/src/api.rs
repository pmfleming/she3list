//! Update routes and their wire error vocabulary stay together.
use crate::{
    updates::{history, overview},
    worker,
};
use serde_json::Value;

pub async fn dispatch(method: &str, params: Value) -> Value {
    let (result, code) = match method {
        "updates.getPackagePolicy" => {
            (worker::package_policy(params).await, "package-policy-error")
        }
        "updates.setPackagePolicy" => (
            worker::set_package_policy(params).await,
            "package-policy-error",
        ),
        "updates.listGenerations" => (
            worker::generations(params, false).await,
            "generation-list-error",
        ),
        "updates.getGeneration" => (
            worker::generations(params, true).await,
            "generation-detail-error",
        ),
        "updates.getOverview" => (overview::get(params).await, "update-overview-error"),
        "updates.readLog" => (history::read_log(params).await, "update-log-error"),
        "updates.queryHistory" => (history::query(params).await, "update-history-error"),
        "updates.runAction" => (crate::actions::run(params).await, "update-action-error"),
        _ => return unsupported_method(method),
    };
    reply(result, code)
}

fn reply(result: anyhow::Result<Value>, code: &str) -> Value {
    match result {
        Ok(data) => success(data),
        Err(error) => self::error(
            if code == "update-history-error" && error.is::<history::StaleCursor>() {
                "update-history-cursor-stale"
            } else {
                code
            },
            error.to_string(),
        ),
    }
}

const IDENTITY: shelllist_daemon_core::ApiIdentity =
    shelllist_daemon_core::ApiIdentity::new("bar-api", shelllist_daemon_core::CONTRACT_VERSION);
pub(crate) fn success(data: Value) -> Value {
    shelllist_daemon_core::success(IDENTITY, data)
}
pub(crate) fn error(code: &str, message: impl Into<String>) -> Value {
    shelllist_daemon_core::error(
        IDENTITY,
        shelllist_daemon_core::ApiError::new(code, message),
    )
}
fn unsupported_method(method: &str) -> Value {
    error(
        "unsupported-method",
        format!("Unsupported bar-api method: {method}"),
    )
}

#[cfg(test)]
mod tests {
    use super::{dispatch, history::StaleCursor, reply};
    use serde_json::json;

    #[tokio::test]
    async fn read_routes_preserve_error_codes_and_reject_invalid_requests_before_effects() {
        let large = "x".repeat(16385);
        for (method, params, code) in [
            (
                "updates.getOverview",
                json!({"unexpected":true}),
                "update-overview-error",
            ),
            (
                "updates.readLog",
                json!({"unexpected":true}),
                "update-log-error",
            ),
            (
                "updates.getPackagePolicy",
                json!({"package":large}),
                "package-policy-error",
            ),
            (
                "updates.setPackagePolicy",
                json!({"package":large}),
                "package-policy-error",
            ),
            (
                "updates.listGenerations",
                json!({"generation":1}),
                "generation-list-error",
            ),
            (
                "updates.getGeneration",
                json!({}),
                "generation-detail-error",
            ),
        ] {
            let response = dispatch(method, params).await;
            assert_eq!(response["error"]["code"], code, "{method}");
        }
        assert_eq!(
            dispatch("updates.unknown", json!({})).await,
            crate::api::unsupported_method("updates.unknown")
        );
        assert_eq!(
            reply(Ok(json!({"history":{}})), "unused"),
            crate::api::success(json!({"history":{}}))
        );
        for (error, expected) in [
            (anyhow::anyhow!("invalid"), "update-history-error"),
            (StaleCursor.into(), "update-history-cursor-stale"),
        ] {
            assert_eq!(
                reply(Err(error), "update-history-error")["error"]["code"],
                expected
            );
        }
    }
}
