//! What the daemon does for each method and each stream: from the message to the service and
//! back. What a method refuses, the service says where it finds it out.
use clip_api::{
    clipboard::{Action, CaptureChanged, Handler, HistoryChanged, Interactive, Operation},
    model::{
        Capture, Challenge, Committed, Edit, EntryDetails, EntryThumbnail, History,
        HistoryRevision, OperationResult, OperationStatus, Search, Session, Settings,
        UpdatedSettings,
    },
    params::{
        ActionParams, DeleteEntriesParams, EditCancelParams, EditCommitParams, EntryParams,
        FileSelection, InteractiveScreenshot, OperationParams, PauseParams, PublishParams,
        PublishTextParams, QueryParams, ScreenshotRegion, SearchParams, SensitiveTextParams,
        SessionParams, SettingsUpdate, ThumbnailParams, WipeParams,
    },
    refusals::{
        NoEntry, NoHistory, NoOperation, NoPage, NoScreenshot, NoSession, NoThumbnail, NotActed,
        NotCancelled, NotDeleted, NotEditable, NotPublished, NotSaved, NotSwitched, NotUpdated,
        NotWiped,
    },
};
use shelllist_daemon_core::socket::{Answer, Never};
use shelllist_daemon_tokio::frames::{Asker, States};

use super::ClipDaemon;

impl Handler for ClipDaemon {
    type Caller = Asker;

    async fn session_begin(&self, (): (), asker: Asker) -> Answer<Session, Never> {
        Ok(self.api.session_begin(asker.caller().id()).await)
    }

    async fn session_end(&self, params: SessionParams, asker: Asker) -> Answer<Session, Never> {
        Ok(self.api.session_end(params, asker.caller().id()).await)
    }

    async fn session_hidden(
        &self,
        params: SessionParams,
        asker: Asker,
    ) -> Answer<Session, NoSession> {
        self.api.session_hidden(params, asker.caller().id()).await
    }

    async fn session_wait(
        &self,
        params: SessionParams,
        asker: Asker,
    ) -> Answer<Session, NoSession> {
        let waiting = self.api.session_wait(params, asker.caller().id());
        self.asked(waiting).await
    }

    async fn history_query(&self, params: QueryParams, asker: Asker) -> Answer<History, NoPage> {
        let page = self.api.history_query(params, asker.caller().id());
        self.asked(page).await
    }

    async fn history_search(&self, params: SearchParams, asker: Asker) -> Answer<Search, NoPage> {
        let page = self.api.history_search(params, asker.caller().id());
        self.asked(page).await
    }

    async fn history_revision(&self, (): (), _: Asker) -> Answer<HistoryRevision, NoHistory> {
        self.asked(self.api.history_revision()).await
    }

    async fn details(&self, params: EntryParams, _: Asker) -> Answer<EntryDetails, NoEntry> {
        self.asked(self.api.details(params)).await
    }

    async fn thumbnail(
        &self,
        params: ThumbnailParams,
        _: Asker,
    ) -> Answer<EntryThumbnail, NoThumbnail> {
        self.asked(self.api.thumbnail(params)).await
    }

    async fn action(
        &self,
        params: ActionParams,
        asker: Asker,
    ) -> Answer<OperationResult, NotActed> {
        let result = self
            .done(self.api.action(params, asker.caller().id()))
            .await?;
        if result.status == OperationStatus::Started {
            asker.follow::<Action>(&result.id);
        }
        Ok(result)
    }

    async fn delete_entries(
        &self,
        params: DeleteEntriesParams,
        _: Asker,
    ) -> Answer<OperationResult, NotDeleted> {
        self.done(self.api.delete_entries(params)).await
    }

    async fn edit_begin(&self, params: EntryParams, asker: Asker) -> Answer<Edit, NotEditable> {
        self.asked(self.api.edit_begin(params, asker.caller().id()))
            .await
    }

    async fn edit_commit(
        &self,
        params: EditCommitParams,
        asker: Asker,
    ) -> Answer<Committed, NotSaved> {
        self.done(self.api.edit_commit(params, asker.caller().id()))
            .await
    }

    async fn edit_cancel(&self, params: EditCancelParams, asker: Asker) -> Answer<bool, Never> {
        Ok(self.api.edit_cancel(params, asker.caller().id()).await)
    }

    async fn set_paused(&self, params: PauseParams, _: Asker) -> Answer<Capture, NotSwitched> {
        self.done(self.api.set_paused(params)).await
    }

    async fn screenshot(
        &self,
        params: ScreenshotRegion,
        _: Asker,
    ) -> Answer<OperationResult, Never> {
        self.done(self.api.screenshot(params)).await
    }

    async fn interactive(
        &self,
        params: InteractiveScreenshot,
        asker: Asker,
    ) -> Answer<OperationResult, NoScreenshot> {
        let result = self
            .done(self.api.interactive(params, asker.caller().id()))
            .await?;
        if result.status == OperationStatus::Started {
            asker.follow::<Interactive>(&result.id);
        }
        Ok(result)
    }

    async fn publish(
        &self,
        params: PublishParams,
        _: Asker,
    ) -> Answer<OperationResult, NotPublished> {
        self.done(self.api.publish(params)).await
    }

    async fn publish_text(
        &self,
        params: PublishTextParams,
        _: Asker,
    ) -> Answer<OperationResult, NotPublished> {
        self.done(self.api.publish_text(params)).await
    }

    async fn publish_sensitive(
        &self,
        params: SensitiveTextParams,
        _: Asker,
    ) -> Answer<OperationResult, Never> {
        self.done(self.api.publish_sensitive(params)).await
    }

    async fn publish_files(
        &self,
        params: FileSelection,
        _: Asker,
    ) -> Answer<OperationResult, NotPublished> {
        self.done(self.api.publish_files(params)).await
    }

    async fn get_settings(&self, (): (), _: Asker) -> Answer<Settings, Never> {
        self.asked(self.api.get_settings()).await
    }

    async fn update_settings(
        &self,
        params: SettingsUpdate,
        _: Asker,
    ) -> Answer<UpdatedSettings, NotUpdated> {
        self.done(self.api.update_settings(params)).await
    }

    async fn wipe_prepare(&self, (): (), asker: Asker) -> Answer<Challenge, Never> {
        Ok(self.api.wipe_prepare(asker.caller().id()).await)
    }

    async fn wipe_commit(
        &self,
        params: WipeParams,
        asker: Asker,
    ) -> Answer<OperationResult, NotWiped> {
        self.done(self.api.wipe_commit(params, asker.caller().id()))
            .await
    }

    async fn operation_status(
        &self,
        params: OperationParams,
        asker: Asker,
    ) -> Answer<OperationResult, NoOperation> {
        self.api
            .operation_status(&params.operation_id, asker.caller().id())
    }

    async fn cancel_operation(
        &self,
        params: OperationParams,
        asker: Asker,
    ) -> Answer<OperationResult, NotCancelled> {
        self.done(
            self.api
                .cancel_operation(&params.operation_id, asker.caller().id()),
        )
        .await
    }

    async fn history_changed(&self, (): (), _: Asker) -> Answer<States<HistoryChanged>, Never> {
        self.history_states().await
    }

    async fn capture_changed(&self, (): (), _: Asker) -> Answer<States<CaptureChanged>, Never> {
        States::of(self.api.watch_capture())
    }

    async fn operation(&self, id: String, asker: Asker) -> Answer<States<Operation>, NoOperation> {
        self.steps(&id, asker.caller().id())
    }
}
