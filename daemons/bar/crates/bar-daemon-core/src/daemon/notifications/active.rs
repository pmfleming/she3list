//! The notifications that are there now.
use bar_api::notifications::active::{
    ActionRequest, ContextActionRequest, GroupRequest, Handler, NotHandled,
    NotificationActiveChanged, NotificationRequest, ReplyRequest, SnoozeRequest,
};
use shelllist_daemon_core::socket::{Answer, Never};
use shelllist_daemon_tokio::frames::{Asker, States};

use super::NotificationDaemon;

impl Handler for NotificationDaemon {
    type Caller = Asker;

    async fn dismiss(&self, one: NotificationRequest, _: Asker) -> Answer<(), NotHandled> {
        self.change(|engine| async move { engine.dismiss(one.id).await })
            .await
    }

    async fn clear(&self, (): (), _: Asker) -> Answer<u32, NotHandled> {
        self.change(|engine| async move { engine.clear().await })
            .await
    }

    async fn clear_group(&self, group: GroupRequest, _: Asker) -> Answer<u32, NotHandled> {
        self.change(|engine| async move { engine.clear_group(&group.group_key).await })
            .await
    }

    async fn snooze(&self, one: SnoozeRequest, _: Asker) -> Answer<(), NotHandled> {
        self.change(|engine| async move { engine.snooze(one.id, one.until_unix_ms).await })
            .await
    }

    async fn invoke_action(&self, action: ActionRequest, _: Asker) -> Answer<(), NotHandled> {
        self.change(|engine| async move {
            let token = action.activation_token;
            engine
                .invoke_action(action.id, &action.action_key, token)
                .await
        })
        .await
    }

    async fn reply(&self, reply: ReplyRequest, _: Asker) -> Answer<(), NotHandled> {
        self.change(|engine| async move { engine.reply(reply.id, reply.text).await })
            .await
    }

    async fn context_action(
        &self,
        action: ContextActionRequest,
        _: Asker,
    ) -> Answer<bool, NotHandled> {
        self.change(|engine| async move {
            let (created, updated) = (action.created_unix_ms, action.updated_unix_ms);
            engine
                .context_action(action.id, created, updated, &action.key)
                .await
        })
        .await
    }

    async fn notification_active_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<NotificationActiveChanged>, Never> {
        self.state.watch().await
    }
}
