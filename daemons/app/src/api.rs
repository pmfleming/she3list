//! What the daemon does for each method and each stream: from the message to the service and
//! back.
//!
//! What a method refuses, the service says where it finds it out, see
//! [`refusal`](shelllist_daemon_tokio::frames::refusal). Here is which answer belongs to it.
use std::sync::Arc;

use app_api::{
    applications::{
        CatalogChanged, Changed, Execute, Handler, Operation, PersistenceChanged, ResourcesChanged,
        WindowsChanged,
    },
    kept::Kept,
    model::{
        ApplicationEnergyOverview, ApplicationPage, ApplicationResourceHistory, OperationResult,
        Settings,
    },
    params::{
        AnswerHistoryParams, CatalogParams, EnergyOverviewParams, ExecuteParams, OperationParams,
        QueryParams, ResourceHistoryParams, UpdateSettingsParams,
    },
    refusals::{NoEnergy, NoHistory, NoOperation, NotAnswered, NotBegun, NotChanged},
    software::Snapshot,
};
use shelllist_daemon_core::{
    persistence::{Choose, NotChosen},
    socket::{Answer, Never, Refused},
};
use shelllist_daemon_tokio::frames::{Asker, States, refusal};

use crate::{
    history::HistoryUnavailable,
    service::{ApplicationService, StateRevision},
};

/// The daemon as its callers meet it.
pub struct AppDaemon {
    pub(crate) applications: Arc<ApplicationService>,
}

impl Handler for AppDaemon {
    type Caller = Asker;

    async fn catalog(&self, params: CatalogParams, _: Asker) -> Answer<Snapshot, Never> {
        let catalog = self.applications.software_catalog(params.refresh).await;
        catalog.map_err(refusal)
    }

    async fn query(&self, params: QueryParams, _: Asker) -> Answer<ApplicationPage, Never> {
        self.applications.query(params).await.map_err(refusal)
    }

    async fn revision(&self, (): (), _: Asker) -> Answer<u64, Never> {
        Ok(self.applications.revision().await)
    }

    async fn history(
        &self,
        params: ResourceHistoryParams,
        _: Asker,
    ) -> Answer<ApplicationResourceHistory, NoHistory> {
        let page = self.applications.resource_history(params).await;
        page.map_err(|error| past(error, NoHistory::Unavailable))
    }

    async fn energy_overview(
        &self,
        params: EnergyOverviewParams,
        _: Asker,
    ) -> Answer<ApplicationEnergyOverview, NoEnergy> {
        let overview = self.applications.energy_overview(params).await;
        overview.map_err(|error| past(error, NoEnergy::Unavailable))
    }

    async fn refresh(&self, params: QueryParams, asker: Asker) -> Answer<ApplicationPage, Never> {
        self.applications.refresh().await;
        self.query(params, asker).await
    }

    async fn execute(
        &self,
        params: ExecuteParams,
        asker: Asker,
    ) -> Answer<OperationResult, NotBegun> {
        let owner = Some(asker.caller().id().to_owned());
        let begun = self.applications.execute_owned(params, owner).await;
        let accepted = begun.map_err(refusal)?;
        asker.follow::<Execute>(&accepted.id);
        Ok(accepted)
    }

    async fn operation_status(
        &self,
        params: OperationParams,
        asker: Asker,
    ) -> Answer<OperationResult, NoOperation> {
        let owner = Some(asker.caller().id());
        let status = self
            .applications
            .operation_status_owned(&params.operation_id, owner);
        status.await.ok_or(Refused::Said(NoOperation::NotKnown))
    }

    async fn cancel_operation(
        &self,
        params: OperationParams,
        asker: Asker,
    ) -> Answer<OperationResult, NoOperation> {
        let owner = Some(asker.caller().id());
        let cancelled = self
            .applications
            .cancel_operation_owned(&params.operation_id, owner);
        cancelled.await.ok_or(Refused::Said(NoOperation::NotKnown))
    }

    async fn persistence(&self, (): (), _: Asker) -> Answer<Kept, Never> {
        Ok(self.applications.kept())
    }

    async fn choose_persistence(&self, answer: Choose, _: Asker) -> Answer<Kept, NotChosen> {
        self.applications.choose_persistence(answer).await
    }

    async fn answer_history(
        &self,
        answer: AnswerHistoryParams,
        _: Asker,
    ) -> Answer<Kept, NotAnswered> {
        self.applications.answer_history(answer).await
    }

    async fn update_settings(
        &self,
        params: UpdateSettingsParams,
        _: Asker,
    ) -> Answer<Settings, NotChanged> {
        let target_id = params.target_id.clone();
        let changed = self.applications.update_settings(params).await;
        let (settings, autostart) = changed.map_err(refusal)?;
        Ok(Settings {
            target_id,
            category: settings.category_name().unwrap_or_default().into(),
            workspace_id: settings.workspace().map(|it| it.to_string()),
            new_workspace: settings.new_workspace,
            autostart,
        })
    }

    async fn changed(&self, (): (), _: Asker) -> Answer<States<Changed>, Never> {
        self.revisions(StateRevision::applications)
    }

    async fn windows_changed(&self, (): (), _: Asker) -> Answer<States<WindowsChanged>, Never> {
        self.revisions(StateRevision::windows)
    }

    async fn catalog_changed(&self, (): (), _: Asker) -> Answer<States<CatalogChanged>, Never> {
        self.revisions(StateRevision::software)
    }

    /// Whoever has this counts as watching, because the receiver of the readings is in it. It
    /// goes when the caller stops, and when its connection ends.
    async fn resources_changed(&self, (): (), _: Asker) -> Answer<States<ResourcesChanged>, Never> {
        States::of(self.applications.watch_resources())
    }

    async fn persistence_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<PersistenceChanged>, Never> {
        States::of(self.applications.subscribe_persistence())
    }

    async fn operation(&self, id: String, asker: Asker) -> Answer<States<Operation>, NoOperation> {
        self.steps(id, asker.caller().id()).await
    }
}

/// What became of a question about the past.
fn past<E: Send + Sync + 'static>(error: anyhow::Error, unavailable: E) -> Refused<E> {
    if let Some(why) = error.downcast_ref::<HistoryUnavailable>() {
        tracing::debug!(%why, "refused");
        return Refused::Said(unavailable);
    }
    refusal(error)
}
