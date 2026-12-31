use std::sync::Arc;

use crate::activity::notifications::{engine::NotificationEngine, service::NotificationService};
use crate::protocol::{
    self, Refusal,
    notification_wire::{
        bounded_limit, failed, native_required, no_action, not_found, not_snoozed, positive_id,
        unread,
    },
};
use bar_api::{
    NoParams,
    notifications::{
        self, ActionRequest, ContextActionRequest, DeleteConfirmation, DeleteRequest, DeleteScope,
        Deletion, DndRequest, GroupRequest, Method, NotificationRequest, Operation, PolicyRequest,
        ReadingRequest, ReplyRequest, SharingRequest, SnoozeRequest,
        center::{CenterPage, CenterQuery},
        history::{HistoryNotification, HistoryPage, HistoryQuery, HistoryRequest},
        settings::{NotificationState, SettingsPatch},
    },
    replies::ErrorCode,
};
use serde_json::Value;

pub(super) struct NotificationApi {
    notifications: Arc<NotificationService>,
}

impl NotificationApi {
    pub(super) fn new(notifications: Arc<NotificationService>) -> Self {
        Self { notifications }
    }

    pub(super) async fn dispatch(&self, method: &str, params: Value) -> Value {
        // The reads say that there is nothing to read before they look at the parameters.
        if let Some(Method::List | Method::QueryCenter | Method::QueryHistory) =
            Method::parse(method)
            && let Err(refusal) = self.engine()
        {
            return refusal.reply();
        }
        answer!(notifications, self, method, params)
    }

    fn engine(&self) -> Result<&Arc<NotificationEngine>, Refusal> {
        self.notifications
            .native_engine()
            .ok_or_else(native_required)
    }
}

const FAILED: ErrorCode = ErrorCode::NotificationOperationFailed;

impl notifications::Handler for NotificationApi {
    type Error = Refusal;

    async fn toggle_panel(&self, _: NoParams, _: Option<String>) -> Result<Operation, Refusal> {
        self.notifications
            .toggle_panel()
            .await
            .map_err(failed(FAILED))?;
        Ok(Operation::TogglePanel)
    }

    async fn toggle_dnd(&self, _: NoParams, _: Option<String>) -> Result<Operation, Refusal> {
        let enabled = self
            .notifications
            .toggle_dnd()
            .await
            .map_err(failed(FAILED))?;
        Ok(Operation::ToggleDnd { enabled })
    }

    async fn set_dnd(
        &self,
        request: DndRequest,
        _: Option<String>,
    ) -> Result<NotificationState, Refusal> {
        self.engine()?
            .set_dnd(request.enabled, request.until_unix_ms)
            .await
            .map_err(failed(FAILED))
    }

    async fn set_app_policy(
        &self,
        request: PolicyRequest,
        _: Option<String>,
    ) -> Result<NotificationState, Refusal> {
        self.engine()?
            .set_app_policy(request.app_key, request.policy)
            .await
            .map_err(failed(ErrorCode::NotificationPolicyFailed))
    }

    async fn prepare_delete(
        &self,
        request: DeleteScope,
        _: Option<String>,
    ) -> Result<DeleteConfirmation, Refusal> {
        self.engine()?
            .prepare_delete(request.app_key, request.selected)
            .await
            .map_err(failed(ErrorCode::NotificationDeleteFailed))
    }

    async fn delete(&self, request: DeleteRequest, _: Option<String>) -> Result<Deletion, Refusal> {
        let engine = self.engine()?;
        if request.cancel {
            engine.cancel_delete(&request.token).await;
            return Ok(Deletion::Cancelled { cancelled: true });
        }
        let deleted = engine
            .delete_confirmed(request.token)
            .await
            .map_err(failed(ErrorCode::NotificationDeleteFailed))?;
        Ok(Deletion::Deleted { deleted })
    }

    async fn list(
        &self,
        request: HistoryRequest,
        _: Option<String>,
    ) -> Result<Vec<HistoryNotification>, Refusal> {
        let limit = bounded_limit(&request)?;
        self.engine()?
            .history(request.before_history_id, limit)
            .await
            .map_err(failed(ErrorCode::NotificationHistoryFailed))
    }

    async fn query_center(
        &self,
        query: CenterQuery,
        _: Option<String>,
    ) -> Result<CenterPage, Refusal> {
        self.engine()?.query_center(query).await.map_err(unread)
    }

    async fn query_history(
        &self,
        query: HistoryQuery,
        _: Option<String>,
    ) -> Result<HistoryPage, Refusal> {
        self.engine()?.query_history(query).await.map_err(unread)
    }

    async fn dismiss(
        &self,
        request: NotificationRequest,
        _: Option<String>,
    ) -> Result<Operation, Refusal> {
        let id = positive_id(request.id)?;
        let dismissed = self.engine()?.dismiss(id).await.map_err(failed(FAILED))?;
        dismissed
            .then_some(Operation::Dismiss { id })
            .ok_or_else(|| not_found(id))
    }

    async fn snooze_sharing(
        &self,
        request: SharingRequest,
        _: Option<String>,
    ) -> Result<NotificationState, Refusal> {
        self.engine()?
            .snooze_sharing(request.generation, request.minutes)
            .await
            .map_err(failed(FAILED))
    }

    async fn context_action(
        &self,
        request: ContextActionRequest,
        _: Option<String>,
    ) -> Result<bool, Refusal> {
        self.engine()?
            .context_action(
                request.id,
                request.created_unix_ms,
                request.updated_unix_ms,
                &request.key,
            )
            .await
            .map_err(failed(FAILED))
    }

    async fn set_settings(
        &self,
        patch: SettingsPatch,
        _: Option<String>,
    ) -> Result<NotificationState, Refusal> {
        self.engine()?
            .set_settings(patch)
            .await
            .map_err(failed(FAILED))
    }

    async fn set_reading(
        &self,
        request: ReadingRequest,
        _: Option<String>,
    ) -> Result<bool, Refusal> {
        self.engine()?
            .set_reading(request.monitor, request.reading)
            .await
            .map_err(failed(FAILED))?;
        Ok(request.reading)
    }

    async fn clear(&self, _: NoParams, _: Option<String>) -> Result<Operation, Refusal> {
        let closed = self.engine()?.clear().await.map_err(failed(FAILED))?;
        Ok(Operation::Clear { closed })
    }

    async fn clear_group(
        &self,
        request: GroupRequest,
        _: Option<String>,
    ) -> Result<Operation, Refusal> {
        let group_key = request.group_key;
        if group_key.trim().is_empty() {
            return Err(Refusal::new(
                ErrorCode::ValidationError,
                "group_key must not be empty",
            ));
        }
        let closed = self
            .engine()?
            .clear_group(&group_key)
            .await
            .map_err(failed(FAILED))?;
        Ok(Operation::ClearGroup { group_key, closed })
    }

    async fn snooze(
        &self,
        request: SnoozeRequest,
        _: Option<String>,
    ) -> Result<Operation, Refusal> {
        let SnoozeRequest { id, until_unix_ms } = request;
        let id = positive_id(id)?;
        let snoozed = self
            .engine()?
            .snooze(id, until_unix_ms)
            .await
            .map_err(failed(FAILED))?;
        snoozed
            .then_some(Operation::Snooze { id, until_unix_ms })
            .ok_or_else(not_snoozed)
    }

    async fn invoke_action(
        &self,
        request: ActionRequest,
        _: Option<String>,
    ) -> Result<Operation, Refusal> {
        let id = positive_id(request.id)?;
        let action_key = request.action_key;
        let invoked = self
            .engine()?
            .invoke_action(id, &action_key, request.activation_token)
            .await
            .map_err(failed(FAILED))?;
        invoked
            .then_some(Operation::InvokeAction { id, action_key })
            .ok_or_else(no_action)
    }

    async fn reply(&self, request: ReplyRequest, _: Option<String>) -> Result<Operation, Refusal> {
        let id = positive_id(request.id)?;
        let sent = self.engine()?.reply(id, &request.text).await;
        sent.then_some(Operation::Reply { id })
            .ok_or_else(|| not_found(id))
    }
}

#[cfg(test)]
mod tests {
    use super::{NotificationApi, NotificationEngine, NotificationService};
    use serde_json::json;

    #[tokio::test]
    async fn without_native_notifications_the_reads_do_not_look_at_their_parameters() {
        let api = NotificationApi::new(NotificationService::remote());
        for (method, code) in [
            ("notifications.list", "native-notifications-required"),
            ("notifications.queryCenter", "native-notifications-required"),
            (
                "notifications.queryHistory",
                "native-notifications-required",
            ),
            ("notifications.dismiss", "validation-error"),
        ] {
            let reply = api.dispatch(method, serde_json::Value::Null).await;
            assert_eq!(reply["error"]["code"], code, "{method}");
        }
    }

    #[tokio::test]
    async fn live_queries_match_projected_pages_without_mutating_notifications() {
        let fixture = crate::protocol::query_contract_fixture().await;
        let cases = &fixture["cases"];
        let records = serde_json::from_value(
            fixture["snapshot"]["data"]["snapshot"]["notification_active"]["notifications"].clone(),
        )
        .unwrap();
        let engine = NotificationEngine::catalog_fixture(records, "contract-epoch".into(), 7).await;
        let before = engine.active().await;
        let mut signals = engine.subscribe_signals();
        let api = NotificationApi::new(NotificationService::native(engine.clone()));
        let mut period_day = serde_json::Value::Null;
        for key in [
            "apps",
            "apps-next",
            "app",
            "app-next",
            "resolve",
            "apps-anchor",
            "apps-anchor-next",
            "search",
            "empty",
            "timeline",
            "timeline-next",
        ] {
            let case = &cases[key];
            let mut params = case["params"].clone();
            if key == "timeline-next" {
                params["period_day"] = period_day.clone();
            }
            let result = api.dispatch("notifications.queryCenter", params).await;
            let mut expected = case["success"].clone();
            if key.starts_with("timeline") {
                period_day = result["data"]["notification_center"]["period_day"].clone();
                assert_eq!(period_day, chrono::Local::now().date_naive().to_string());
                expected["data"]["notification_center"]["period_day"] = period_day.clone();
            }
            assert_eq!(result, expected, "{key}");
        }
        let mut cursor = serde_json::Value::Null;
        for key in ["history", "history-next"] {
            let mut params = cases[key]["params"].clone();
            params["cursor"] = cursor;
            let result = api.dispatch("notifications.queryHistory", params).await;
            cursor = result["data"]["notification_page"]["next_cursor"].clone();
            let actual_cursor: serde_json::Value =
                serde_json::from_str(cursor.as_str().unwrap()).unwrap();
            assert!(actual_cursor["expires"].as_u64().unwrap() > crate::time::unix_ms());
            let mut expected = cases[key]["success"].clone();
            let mut expected_cursor: serde_json::Value = serde_json::from_str(
                expected["data"]["notification_page"]["next_cursor"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap();
            expected_cursor["expires"] = actual_cursor["expires"].clone();
            assert_eq!(actual_cursor, expected_cursor);
            expected["data"]["notification_page"]["next_cursor"] = cursor.clone();
            assert_eq!(result, expected);
        }
        for (method, key) in [
            ("notifications.queryCenter", "centerRejected"),
            ("notifications.queryHistory", "historyRejected"),
            ("notifications.list", "listRejected"),
        ] {
            assert_eq!(
                api.dispatch(method, serde_json::Value::Null).await,
                fixture["errors"][key]
            );
        }
        assert_eq!(
            api.dispatch("notifications.queryCenter", json!({"view":"unknown"}))
                .await,
            fixture["errors"]["invalid"]
        );
        assert_eq!(
            api.dispatch(
                "notifications.queryCenter",
                json!({"view":"apps", "offset":50, "epoch":"old", "revision":"0"})
            )
            .await,
            fixture["errors"]["stale"]
        );
        assert_eq!(
            api.dispatch("notifications.list", json!({"before_history_id":0}))
                .await,
            fixture["errors"]["listInvalid"]
        );
        assert_eq!(
            api.dispatch("notifications.list", json!({})).await,
            crate::api::success(json!({"notification_history":[]}))
        );
        assert_eq!(engine.active().await, before);
        assert!(matches!(
            signals.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn live_mutations_match_fixtures_and_stale_actions_emit_no_signals() {
        use crate::{
            activity::notifications::model::{
                ActiveNotification, IncomingNotification, NotificationSignal,
            },
            state::StateStore,
        };
        let fixtures = crate::protocol::notification_contract_fixture().await;
        for (key, case) in fixtures["replies"].as_object().unwrap() {
            let engine = NotificationEngine::new(StateStore::default()).await;
            let record: ActiveNotification = serde_json::from_value(
                fixtures["snapshot"]["data"]["snapshot"]["notification_active"]["notifications"][0]
                    .clone(),
            )
            .unwrap();
            engine
                .notify(
                    0,
                    IncomingNotification {
                        app_name: record.app_name,
                        app_icon: record.app_icon,
                        summary: record.summary,
                        body: record.body,
                        actions: record.actions,
                        hints: record.hints,
                        expire_timeout: 0,
                    },
                )
                .await
                .unwrap();
            let api = NotificationApi::new(NotificationService::native(engine.clone()));
            let mut signals = engine.subscribe_signals();
            let method = case["method"].as_str().unwrap();
            let mut params = case["params"].clone();
            if ["delete", "cancelDelete"].contains(&key.as_str()) {
                let prepared = api.dispatch("notifications.prepareDelete", json!({})).await;
                params["token"] = prepared["data"]["delete_confirmation"]["token"].clone();
            }
            let response = api.dispatch(method, params.clone()).await;
            if key == "prepareDelete" {
                let challenge = &response["data"]["delete_confirmation"];
                assert_eq!(challenge["count"], 1);
                assert!(
                    challenge["token"]
                        .as_str()
                        .is_some_and(|token| !token.is_empty())
                );
                assert!(challenge["app_key"].is_null() && challenge["selected"].is_null());
                assert!(challenge["expires_unix_ms"].as_u64().unwrap() > 0);
            } else {
                assert_eq!(response, case["success"], "{key}");
            }
            if key == "invokeAction" {
                assert_eq!(
                    signals.try_recv().unwrap(),
                    NotificationSignal::ActionInvoked {
                        id: 1,
                        action_key: "open".into()
                    }
                );
                assert_eq!(
                    signals.try_recv().unwrap(),
                    NotificationSignal::Closed { id: 1, reason: 2 }
                );
            } else if key == "reply" {
                assert_eq!(
                    signals.try_recv().unwrap(),
                    NotificationSignal::Replied {
                        id: 1,
                        text: "Hello".into()
                    }
                );
            }
            if ["invokeAction", "reply"].contains(&key.as_str()) {
                assert!(
                    signals.try_recv().is_err(),
                    "one request must not emit duplicate application signals"
                );
            }
            if !case["rejected"].is_null() {
                assert_eq!(
                    api.dispatch(method, serde_json::Value::Null).await,
                    case["rejected"],
                    "{key} schema"
                );
            }
            if !case["stale"].is_null() {
                engine.dismiss(1).await.unwrap();
                while signals.try_recv().is_ok() {}
                assert_eq!(
                    api.dispatch(method, params).await,
                    case["stale"],
                    "{key} stale id"
                );
                assert!(
                    signals.try_recv().is_err(),
                    "stale IDs must not emit an application action/reply"
                );
            }
        }
    }
}
