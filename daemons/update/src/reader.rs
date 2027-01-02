//! What the worker reads for one caller, as that caller's own user: `update-worker read`. It
//! changes nothing, and what only root may read stays unknown.
use crate::{config::Config, generations, policy_service, status, vendor};
use anyhow::Result;
use shelllist_daemon_core::socket::{Answer, Never};
use shelllist_daemon_tokio::frames::{Asker, FrameLimits, refusal, serve_connection};
use std::sync::Arc;
use tokio::net::UnixStream;
use update_api::{
    UpdateReader,
    generations::{GenerationPage, Generations},
    overview::Report,
    params::{GenerationParams, GenerationsParams, PolicyParams},
    reader::{self, Handler},
    refusals::{NoGenerations, NoPolicy, NotStarted},
    software::{PackagePolicy, Software},
};

pub async fn serve(config: Config, stream: UnixStream) -> Result<()> {
    let never = std::future::pending();
    let reader = Arc::new(Reader(Arc::new(config)));
    serve_connection(stream, reader, FrameLimits::default(), never).await
}

struct Reader(Arc<Config>);

shelllist_daemon_tokio::serve_tables! {
    service: Reader;
    daemon: UpdateReader;
    tables: [reader];
}

impl Reader {
    /// Reads files, and so not where others are answered.
    async fn files<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Config) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let config = self.0.clone();
        tokio::task::spawn_blocking(move || read(&config)).await?
    }
}

impl Handler for Reader {
    type Caller = Asker;

    async fn report(&self, (): (), _: Asker) -> Answer<Report, Never> {
        status::report(&self.0).await.map_err(refusal)
    }

    async fn software(&self, (): (), _: Asker) -> Answer<Software, Never> {
        let software = self.files(|config| {
            Ok(Software {
                applications: crate::application_releases::report(config),
                tools: vendor::tool_reports(config),
            })
        });
        software.await.map_err(refusal)
    }

    async fn may_restart(&self, (): (), _: Asker) -> Answer<(), NotStarted> {
        let may = self.files(crate::update::may_restart);
        may.await.map_err(refusal)
    }

    async fn policy(
        &self,
        params: PolicyParams,
        _: Asker,
    ) -> Answer<Option<PackagePolicy>, NoPolicy> {
        let policy = self.files(move |config| policy_service::view(config, &params));
        policy.await.map_err(refusal)
    }

    async fn generations(
        &self,
        params: GenerationsParams,
        _: Asker,
    ) -> Answer<Generations, NoGenerations> {
        let list = self.files(move |config| generations::list(config, &params));
        list.await.map_err(refusal)
    }

    async fn generation(
        &self,
        params: GenerationParams,
        _: Asker,
    ) -> Answer<GenerationPage, NoGenerations> {
        let page = generations::page(&self.0, &params).await;
        page.map_err(refusal)
    }
}
