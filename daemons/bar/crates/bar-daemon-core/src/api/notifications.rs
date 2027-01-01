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
    use crate::{
        activity::notifications::{model::*, rules::*},
        examples::answered,
        state::StateStore,
    };
    use bar_api::{
        Call, NoParams,
        notifications::{
            self as wire, ActionRequest, DeleteRequest, DeleteScope, Deletion, DndRequest,
            GroupRequest, NotificationRequest, Operation, PolicyRequest, ReplyRequest,
            SnoozeRequest,
            center::{CenterPage, Preview},
            history::{HistoryPage, Position},
            settings::AppPolicy,
        },
        replies::ErrorCode,
    };
    use serde::{Serialize, de::DeserializeOwned};
    use serde_json::{Value, json};
    use std::sync::Arc;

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

    fn records() -> Vec<ActiveNotification> {
        let record = |id: u32| {
            let app_name = match id {
                1..=25 => "Example Chat".into(),
                _ => format!("Example App {id}"),
            };
            let summary = match id {
                1 | 2 => "Repeated".into(),
                _ => format!("Message {id}"),
            };
            let incoming = IncomingNotification {
                app_name,
                app_icon: String::new(),
                summary,
                body: "Example body".into(),
                actions: Vec::new(),
                hints: NotificationHints {
                    image_path: format!("/images/{id}.png"),
                    ..Default::default()
                },
                expire_timeout: 0,
            };
            let created = 1_700_000_000_000 + u64::from(id) * 1000;
            let mut record = ActiveNotification::from_incoming(id, incoming, created);
            record.identity_icon = format!("/icons/{id}.svg");
            record
        };
        (1..=76).map(record).collect()
    }

    /// 76 notifications, 25 of them of one app.
    struct Center {
        engine: Arc<NotificationEngine>,
        api: NotificationApi,
    }

    impl Center {
        async fn new() -> Self {
            let engine = NotificationEngine::catalog_fixture(records(), "epoch".into(), 7).await;
            let api = NotificationApi::new(NotificationService::native(engine.clone()));
            Self { engine, api }
        }
        async fn query(&self, params: Value) -> Result<CenterPage, ErrorCode> {
            let reply = self.api.dispatch("notifications.queryCenter", params).await;
            answered::<wire::QueryCenter>(&reply)
        }
        async fn history(&self, params: Value) -> Result<HistoryPage, ErrorCode> {
            let method = "notifications.queryHistory";
            let reply = self.api.dispatch(method, params).await;
            answered::<wire::QueryHistory>(&reply)
        }
    }

    fn ids(previews: &[Preview]) -> Vec<u32> {
        previews.iter().map(|it| it.id).collect()
    }

    /// At most three on the overview and five on a page, the newest first. A preview has
    /// the icon and the picture of its notification.
    #[tokio::test]
    async fn an_app_is_shown_in_pages_of_five_with_an_overview_of_three() {
        let center = Center::new().await;
        let before = center.engine.active().await;
        let mut signals = center.engine.subscribe_signals();
        let chat = before[0].app_key();
        let selected = Position {
            created: before[24].created_unix_ms,
            id: 25,
        };
        for (params, expected, chosen) in [
            (
                json!({"view": "app", "app_key": chat, "page": 1, "selected": selected}),
                [25, 24, 23, 22, 21],
                true,
            ),
            (
                json!({"view": "app", "app_key": chat, "page": 2}),
                [20, 19, 18, 17, 16],
                false,
            ),
            // A group leads to its app.
            (
                json!({"view": "app", "group_key": before[0].group_key}),
                [25, 24, 23, 22, 21],
                false,
            ),
        ] {
            let CenterPage::App {
                epoch,
                revision,
                app_key,
                count,
                total_count,
                pages,
                overview,
                entries,
                selected,
                ..
            } = center.query(params).await.unwrap()
            else {
                panic!("another view");
            };
            assert_eq!((epoch.as_str(), revision.as_str()), ("epoch", "7"));
            assert_eq!((&app_key, count, total_count, pages), (&chat, 25, 25, 5));
            assert_eq!(ids(&overview), [25, 24, 23]);
            assert_eq!(ids(&entries), expected);
            for preview in overview.iter().chain(&entries) {
                let of = before.iter().find(|it| it.id == preview.id).unwrap();
                assert_eq!(preview.identity_icon, of.identity_icon);
                assert_eq!(preview.hints.image_path, of.hints.image_path);
                assert_eq!(preview.hints.desktop_entry, of.hints.desktop_entry);
            }
            let selected = selected.map(|it| it.notification.id);
            assert_eq!(selected, chosen.then_some(25));
        }
        // To read changes nothing and tells no app anything.
        assert_eq!(center.engine.active().await, before);
        assert!(signals.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_apps_come_in_pages_of_one_revision() {
        let center = Center::new().await;
        let chat = center.engine.active().await[0].app_key();
        let apps = async |params| match center.query(params).await {
            Ok(CenterPage::Apps {
                apps,
                total_apps,
                next_offset,
                anchor_reached,
                query,
                ..
            }) => Ok((apps, total_apps, next_offset, anchor_reached, query)),
            Ok(other) => panic!("{other:?}"),
            Err(error) => Err(error),
        };
        let (first, total, next, ..) = apps(json!({"view": "apps"})).await.unwrap();
        assert_eq!((first.len(), total, next), (50, 52, Some(50)));
        assert_eq!(first[0].latest.id, 76, "the newest first");
        let next = json!({"view": "apps", "offset": 50, "epoch": "epoch", "revision": "7"});
        let (rest, _, next, ..) = apps(next).await.unwrap();
        assert_eq!((rest.len(), next), (2, None));
        let last = rest.last().unwrap();
        assert_eq!((&last.key, last.count, last.total_count), (&chat, 25, 25));
        assert_eq!(last.latest.id, 25);

        // The caller can go on until it finds the app that it showed before.
        let anchored = json!({"view": "apps", "app_anchor": chat});
        assert!(!apps(anchored).await.unwrap().3);
        let anchored = json!({"view": "apps", "offset": 50, "epoch": "epoch", "revision": "7", "app_anchor": chat});
        assert!(apps(anchored).await.unwrap().3);

        let (found, total, _, _, query) = apps(json!({"view": "apps", "query": "  REPEATED  "}))
            .await
            .unwrap();
        assert_eq!((total, query.as_str()), (1, "repeated"));
        assert_eq!((found[0].count, found[0].total_count), (2, 25));
        let (none, ..) = apps(json!({"view": "apps", "query": "no-match"}))
            .await
            .unwrap();
        assert!(none.is_empty());

        let stale = json!({"view": "apps", "offset": 50, "epoch": "old", "revision": "0"});
        assert_eq!(
            apps(stale).await.unwrap_err(),
            ErrorCode::HistoryCursorStale
        );
        let unknown = json!({"view": "unknown"});
        assert_eq!(
            apps(unknown).await.unwrap_err(),
            ErrorCode::HistoryQueryInvalid
        );
    }

    #[tokio::test]
    async fn a_timeline_goes_on_from_the_day_it_began_on() {
        let center = Center::new().await;
        let chat = center.engine.active().await[0].app_key();
        let timeline = async |params| match center.query(params).await.unwrap() {
            CenterPage::Timeline(timeline) => timeline,
            other => panic!("{other:?}"),
        };
        let mut params =
            json!({"view": "timeline", "app_key": chat, "date": "older", "period_groups": true});
        let first = timeline(params.clone()).await;
        let today = chrono::Local::now().date_naive().to_string();
        assert_eq!(first.period_day, today);
        // The newest three stand apart. Two that say the same are one row.
        assert_eq!(ids(first.recent.as_deref().unwrap()), [25, 24, 23]);
        assert_eq!((first.count, first.total_rows), (22, 21));
        assert_eq!((first.entries.len(), first.next_offset), (20, Some(20)));
        for (key, value) in [
            ("offset", json!(20)),
            ("epoch", json!(first.epoch)),
            ("revision", json!(first.revision)),
            ("period_day", json!(first.period_day)),
        ] {
            params[key] = value;
        }
        let rest = timeline(params).await;
        assert_eq!((rest.entries.len(), rest.next_offset), (1, None));
        assert_eq!(rest.entries[0].members.len(), 2);
    }

    #[tokio::test]
    async fn the_history_goes_on_from_its_cursor() {
        let center = Center::new().await;
        let mut cursor = None;
        for expected in [[25, 24], [23, 22]] {
            let params = json!({"query": "chat", "cursor": cursor, "anchor": null, "limit": 2});
            let page = center.history(params).await.unwrap();
            let ids: Vec<_> = page.records.iter().map(|it| it.notification.id).collect();
            assert_eq!(ids, expected);
            assert_eq!(
                (page.epoch.as_str(), page.revision.as_str()),
                ("epoch", "7")
            );
            assert_eq!(page.scope_limit, 5_000);
            for record in &page.records {
                // They are not in the history yet, and the page says nothing of popups.
                assert_eq!(record.history_id, None);
                assert!(!record.notification.toast_visible);
                assert!(!record.notification.dnd_bypass);
            }
            cursor = page.next_cursor;
            assert!(cursor.is_some());
        }
        let all = center.history(json!({"limit": 100})).await.unwrap();
        assert!(all.anchor_reached && all.next_cursor.is_none());

        let list = async |params| {
            let reply = center.api.dispatch("notifications.list", params).await;
            answered::<wire::List>(&reply)
        };
        assert_eq!(list(json!({})).await, Ok(vec![]));
        let invalid = list(json!({"before_history_id": 0})).await;
        assert_eq!(invalid, Err(ErrorCode::ValidationError));
    }

    /// A daemon with one notification of `Example Chat`, and what it tells the apps.
    async fn with_one() -> (Arc<NotificationEngine>, NotificationApi, ActiveNotification) {
        let engine = NotificationEngine::new(StateStore::default()).await;
        let action = |key: &str, label: &str| NotificationAction {
            key: key.into(),
            label: label.into(),
        };
        let incoming = IncomingNotification {
            app_name: "Example Chat".into(),
            app_icon: String::new(),
            summary: "A message".into(),
            body: "Example body".into(),
            actions: vec![action("open", "Open"), action("inline-reply", "Reply")],
            hints: NotificationHints::default(),
            expire_timeout: 0,
        };
        assert_eq!(engine.notify(0, incoming).await.unwrap(), 1);
        let record = engine.active().await.remove(0);
        let api = NotificationApi::new(NotificationService::native(engine.clone()));
        (engine, api, record)
    }

    async fn call<C: Call>(
        api: &NotificationApi,
        params: &C::Params,
    ) -> Result<C::Result, ErrorCode>
    where
        C::Params: Serialize,
        C::Result: DeserializeOwned,
    {
        answered::<C>(&api.dispatch(C::NAME, json!(params)).await)
    }

    const LATER: u64 = 4_102_444_800_000;

    #[tokio::test]
    async fn a_method_answers_with_what_it_did() {
        let (_, api, _) = with_one().await;
        let done = call::<wire::TogglePanel>(&api, &NoParams).await;
        assert_eq!(done, Ok(Operation::TogglePanel));
        let done = call::<wire::ToggleDnd>(&api, &NoParams).await;
        assert_eq!(done, Ok(Operation::ToggleDnd { enabled: true }));
        let dnd = DndRequest {
            enabled: false,
            until_unix_ms: None,
        };
        assert!(!call::<wire::SetDnd>(&api, &dnd).await.unwrap().dnd);
        let policy = PolicyRequest {
            app_key: "named:example chat".into(),
            policy: AppPolicy {
                silent: true,
                ..Default::default()
            },
        };
        let state = call::<wire::SetAppPolicy>(&api, &policy).await.unwrap();
        assert_eq!(state.app_policies[&policy.app_key], policy.policy);
        assert_eq!((state.count, state.history_revision), (1, 2));

        let snooze = SnoozeRequest {
            id: 1,
            until_unix_ms: LATER,
        };
        let done = call::<wire::Snooze>(&api, &snooze).await;
        let (id, until_unix_ms) = (1, LATER);
        assert_eq!(done, Ok(Operation::Snooze { id, until_unix_ms }));
        let done = call::<wire::Dismiss>(&api, &NotificationRequest { id }).await;
        assert_eq!(done, Ok(Operation::Dismiss { id }));

        let (_, api, _) = with_one().await;
        let done = call::<wire::Clear>(&api, &NoParams).await;
        assert_eq!(done, Ok(Operation::Clear { closed: 1 }));
        let (_, api, record) = with_one().await;
        let group_key = record.group_key;
        let group = GroupRequest {
            group_key: group_key.clone(),
        };
        let done = call::<wire::ClearGroup>(&api, &group).await;
        let closed = 1;
        assert_eq!(done, Ok(Operation::ClearGroup { group_key, closed }));
    }

    #[tokio::test]
    async fn to_delete_needs_the_token_of_what_would_be_deleted() {
        let (engine, api, _) = with_one().await;
        let prepare = async || {
            let asked = call::<wire::PrepareDelete>(&api, &DeleteScope::default()).await;
            let asked = asked.unwrap();
            assert_eq!(
                (asked.count, &asked.app_key, asked.selected),
                (1, &None, None)
            );
            assert!(!asked.token.is_empty() && asked.expires_unix_ms > 0);
            asked.token
        };
        let (token, cancel) = (prepare().await, true);
        let done = call::<wire::Delete>(&api, &DeleteRequest { token, cancel }).await;
        assert_eq!(done, Ok(Deletion::Cancelled { cancelled: true }));
        assert_eq!(engine.active().await.len(), 1);
        let (token, cancel) = (prepare().await, false);
        let request = DeleteRequest { token, cancel };
        let done = call::<wire::Delete>(&api, &request).await;
        assert_eq!(done, Ok(Deletion::Deleted { deleted: 1 }));
        assert!(engine.active().await.is_empty());
        let again = call::<wire::Delete>(&api, &request).await;
        assert_eq!(again, Err(ErrorCode::NotificationDeleteFailed));
    }

    /// The app hears once of an action and of a reply, and nothing of what comes too late.
    #[tokio::test]
    async fn an_app_hears_once_of_what_was_done_and_never_of_what_is_gone() {
        let (engine, api, _) = with_one().await;
        let mut signals = engine.subscribe_signals();
        let reply = ReplyRequest {
            id: 1,
            text: "Hello".into(),
        };
        let done = call::<wire::SendReply>(&api, &reply).await;
        assert_eq!(done, Ok(Operation::Reply { id: 1 }));
        let replied = NotificationSignal::Replied {
            id: 1,
            text: "Hello".into(),
        };
        assert_eq!(signals.try_recv().unwrap(), replied);
        assert!(signals.try_recv().is_err(), "once");

        let (engine, api, _) = with_one().await;
        let mut signals = engine.subscribe_signals();
        let action_key = String::from("open");
        let action = ActionRequest {
            id: 1,
            action_key: action_key.clone(),
            activation_token: None,
        };
        let done = call::<wire::InvokeAction>(&api, &action).await;
        let id = 1;
        assert_eq!(
            done,
            Ok(Operation::InvokeAction {
                id,
                action_key: action_key.clone()
            })
        );
        let invoked = NotificationSignal::ActionInvoked { id, action_key };
        assert_eq!(signals.try_recv().unwrap(), invoked);
        let closed = NotificationSignal::Closed { id, reason: 2 };
        assert_eq!(signals.try_recv().unwrap(), closed);
        assert!(signals.try_recv().is_err(), "once");

        let late = call::<wire::InvokeAction>(&api, &action).await;
        assert_eq!(late, Err(ErrorCode::NotificationActionNotFound));
        let late = call::<wire::SendReply>(&api, &reply).await;
        assert_eq!(late, Err(ErrorCode::NotificationNotFound));
        let late = call::<wire::Dismiss>(&api, &NotificationRequest { id }).await;
        assert_eq!(late, Err(ErrorCode::NotificationNotFound));
        let snooze = SnoozeRequest {
            id,
            until_unix_ms: LATER,
        };
        let late = call::<wire::Snooze>(&api, &snooze).await;
        assert_eq!(late, Err(ErrorCode::NotificationSnoozeFailed));
        assert!(signals.try_recv().is_err());
    }
}
