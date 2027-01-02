//! What the session may ask, one function for each method.
use std::{path::Path, time::Duration};

use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Never, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{Asker, States, refusal};
use update_api::{
    actions::Begin,
    building::BuildSettings,
    generations::{GenerationPage, Generations},
    history::{HistoryPage, RunLog},
    overview::{Overview, UpdateState},
    params::{
        Action, GenerationParams, GenerationsParams, HistoryParams, LogParams, OpenParams,
        PolicyChange, PolicyParams,
    },
    policy, reader,
    refusals::{NoGenerations, NoHistory, NoLog, NoPolicy, NoWorker, NotSaved, NotStarted},
    runs::valid_run_id,
    session::{Changed, Handler},
    software::{PackagePolicy, Software},
};

use crate::{
    Config,
    state::StateStore,
    updates::{self, history, overview},
    worker::{self, PATIENCE},
};

/// Root has less than this to answer, and the caller waits longer.
const ROOT_PATIENCE: Duration = Duration::from_secs(5);

pub(crate) struct UpdateDaemon {
    pub config: Config,
    pub state: StateStore,
}

impl UpdateDaemon {
    fn worker(&self) -> &Path {
        &self.config.worker
    }

    async fn look(&self) -> UpdateState {
        updates::refresh(&self.state, &self.config.state_dir).await
    }
}

impl Handler for UpdateDaemon {
    type Caller = Asker;

    async fn refresh(&self, (): (), _: Asker) -> Answer<UpdateState, Never> {
        Ok(self.look().await)
    }

    async fn overview(&self, (): (), _: Asker) -> Answer<Overview, Never> {
        overview::get(&self.config).await.map_err(refusal)
    }

    async fn history(&self, params: HistoryParams, _: Asker) -> Answer<HistoryPage, NoHistory> {
        let page = history::query(&self.config, params).await;
        page.map_err(refusal)
    }

    async fn log(&self, params: LogParams, _: Asker) -> Answer<RunLog, NoLog> {
        let log = history::read_log(&self.config, params).await;
        log.map_err(refusal)
    }

    async fn generations(
        &self,
        params: GenerationsParams,
        _: Asker,
    ) -> Answer<Generations, NoGenerations> {
        let list = worker::ask::<reader::List>(self.worker(), params, PATIENCE).await;
        list.map_err(|why| why.said(NoGenerations::Worker))
    }

    async fn generation(
        &self,
        params: GenerationParams,
        _: Asker,
    ) -> Answer<GenerationPage, NoGenerations> {
        let page = worker::ask::<reader::Page>(self.worker(), params, PATIENCE).await;
        page.map_err(|why| why.said(NoGenerations::Worker))
    }

    async fn package_policy(
        &self,
        params: PolicyParams,
        _: Asker,
    ) -> Answer<Option<PackagePolicy>, NoPolicy> {
        let policy = worker::ask::<reader::Policy>(self.worker(), params, PATIENCE).await;
        policy.map_err(|why| why.said(NoPolicy::Worker))
    }

    async fn set_package_policy(
        &self,
        params: PolicyChange,
        _: Asker,
    ) -> Answer<PackagePolicy, NotSaved> {
        let system = &self.config.system;
        let set = worker::ask_root::<_, policy::Set>(
            update_api::UpdatePolicy,
            system.policy.clone(),
            system.owner,
            params,
            ROOT_PATIENCE,
        );
        set.await.map_err(|why| why.said(NotSaved::Worker))
    }

    async fn set_builds(&self, chosen: BuildSettings, _: Asker) -> Answer<BuildSettings, NotSaved> {
        let system = &self.config.system;
        let set = worker::ask_root::<_, policy::SetBuilds>(
            update_api::UpdatePolicy,
            system.policy.clone(),
            system.owner,
            chosen,
            ROOT_PATIENCE,
        );
        set.await.map_err(|why| why.said(NotSaved::Worker))
    }

    async fn run_action(&self, action: Action, _: Asker) -> Answer<(), NotStarted> {
        let system = &self.config.system;
        let asked = format!("{action:?}");
        let begin = worker::ask_root::<_, Begin>(
            update_api::UpdateActions,
            system.actions.clone(),
            system.owner,
            action,
            ROOT_PATIENCE,
        );
        begin
            .await
            .map_err(|why| why.said(NotStarted::Worker))
            .inspect(|()| tracing::info!(action = asked, "root has begun"))
    }

    async fn open(&self, params: OpenParams, _: Asker) -> Answer<(), Never> {
        if params.run_id.as_ref().is_some_and(|it| !valid_run_id(it)) {
            return Err(Refused::Invalid {
                field: field_name!("run_id"),
                rule: Rule::Form,
            });
        }
        let opened = updates::open(&self.config, &params).await;
        opened.map_err(refusal)
    }

    async fn software(&self, (): (), _: Asker) -> Answer<Software, NoWorker> {
        let software = worker::ask::<reader::Software>(self.worker(), (), PATIENCE).await;
        software.map_err(|why| why.any().said(|worker| worker))
    }

    /// Nobody begins with a state that nobody has looked at yet.
    async fn changed(&self, (): (), _: Asker) -> Answer<States<Changed>, Never> {
        if !self.state.is_known() {
            self.look().await;
        }
        States::of(self.state.subscribe())
    }
}
