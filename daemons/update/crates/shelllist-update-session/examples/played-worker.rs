//! The update worker as the tests of the daemon need it: it answers with the examples of the
//! api, or does what a file `orders` beside it says. It touches nothing else.
use std::{fs, io::Write as _, path::PathBuf, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Never, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{Asker, FrameLimits, serve_connection};
use tokio::{io::AsyncWriteExt as _, net::UnixStream};
use update_api::{
    UpdateReader, examples,
    generations::{GenerationPage, Generations},
    overview::Report,
    params::{GenerationParams, GenerationsParams, PolicyParams},
    reader::{self, Handler},
    refusals::{NoGenerations, NoPolicy, NotStarted, WhyNot},
    software::{PackagePolicy, Software},
};

struct Played {
    orders: String,
}

shelllist_daemon_tokio::serve_tables! {
    service: Played;
    daemon: UpdateReader;
    tables: [reader];
}

impl Played {
    fn refuses<E>(&self, why: E) -> Answer<(), E> {
        match self.orders.as_str() {
            "refuse" => Err(Refused::Said(why)),
            "invalid" => Err(Refused::Invalid {
                field: field_name!("query"),
                rule: Rule::Form,
            }),
            _ => Ok(()),
        }
    }
}

impl Handler for Played {
    type Caller = Asker;

    async fn report(&self, (): (), _: Asker) -> Answer<Report, Never> {
        let mut report = examples::report();
        report.system.pending_transaction = self.orders == "cut short";
        if self.orders == "cannot read root" {
            report.builds = None;
        }
        Ok(report)
    }
    async fn software(&self, (): (), _: Asker) -> Answer<Software, Never> {
        Ok(examples::software())
    }
    async fn may_restart(&self, (): (), _: Asker) -> Answer<(), NotStarted> {
        Err(Refused::Said(match self.orders.as_str() {
            "installing" => NotStarted::Running,
            "cut short" => NotStarted::Blocked(WhyNot::NeedsRecovery),
            "other next boot" => NotStarted::Blocked(WhyNot::OtherNextBoot),
            _ => return Ok(()),
        }))
    }
    async fn policy(&self, _: PolicyParams, _: Asker) -> Answer<Option<PackagePolicy>, NoPolicy> {
        self.refuses(NoPolicy::NotInstalled)?;
        Ok(Some(examples::package_policy()))
    }
    async fn generations(
        &self,
        _: GenerationsParams,
        _: Asker,
    ) -> Answer<Generations, NoGenerations> {
        self.refuses(NoGenerations::Changed)?;
        Ok(examples::generations())
    }
    async fn generation(
        &self,
        params: GenerationParams,
        _: Asker,
    ) -> Answer<GenerationPage, NoGenerations> {
        self.refuses(NoGenerations::NotKept)?;
        Ok(examples::generation_page(params.page))
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let program = std::env::current_exe()?;
    let beside = |name: &str| -> PathBuf { program.with_file_name(name) };
    // `cargo test` builds this; nobody else starts it without the one word.
    if args != ["read"] {
        return Ok(());
    }
    // Another one may be writing its line now.
    let mut started = fs::File::options();
    let mut started = started.create(true).append(true).open(beside("started"))?;
    started.write_all(format!("{}\n", std::process::id()).as_bytes())?;
    let orders = fs::read_to_string(beside("orders")).unwrap_or_default();
    let input = std::os::fd::AsFd::as_fd(&std::io::stdin()).try_clone_to_owned()?;
    let stream = std::os::unix::net::UnixStream::from(input);
    stream.set_nonblocking(true)?;
    let mut stream = UnixStream::from_std(stream)?;
    match orders.trim() {
        "end" => Ok(()),
        "other build" => {
            stream.write_all(&[0; 72]).await?;
            Ok(())
        }
        "silent" => {
            // It hears nothing of the end of its connection either.
            tokio::time::sleep(Duration::from_secs(60)).await;
            Ok(())
        }
        orders => {
            if orders == "slow" {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
            let played = Arc::new(Played {
                orders: orders.into(),
            });
            let never = std::future::pending();
            serve_connection(stream, played, FrameLimits::default(), never)
                .await
                .context("serve")
        }
    }
}
