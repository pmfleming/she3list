//! NetworkManager asks for a secret, a person is asked, and the answer goes back. Every secret
//! here is made up, and each test ends with a look for them in the log.
use std::collections::{BTreeMap, HashMap};

use anyhow::{Context as _, Result, ensure};
use nm_api::{
    events::{ConnectStep, SecretEvent, SecretPrompt},
    params::{ConnectTargetParams, SecretProvideParams},
    refusals::{NotDelivered, Problem},
    replies::{PersistenceStatus, SecretAnswer},
    wifi::{CanAskSecrets, ProvideSecret, Secrets},
};
use shelllist_daemon_core::socket::{Refused, Secret};
use tokio::task::JoinHandle;
use zbus::OwnedObjectPath;

use super::{Peer, SECRET, Session, give, refuse, session, until, with, work::begin};
use crate::{
    daemon_secret::SECRET_AGENT_OBJECT_PATH,
    model::example_connect_target,
    nm::ConnectionSettings,
    test_support::{
        bus::TestBus,
        peer::Watching,
        workflows::{FakeNm, Outcome, PROFILE, saved_activation::saved_profile},
    },
    variant::value_map,
};

const SECURITY: &str = "802-11-wireless-security";
/// The daemon may ask a person, and the person wanted it.
const ASK: u32 = 0x1 | 0x4;
const PASSWORD: &str = "synthetic-password";

/// The answer to NetworkManager.
type Answered = JoinHandle<zbus::Result<ConnectionSettings>>;

fn taking_agents(
    script: impl IntoIterator<Item = Outcome>,
) -> impl FnOnce(&TestBus) -> Result<FakeNm> {
    |bus| {
        let fake = with(script)(bus)?;
        fake.take_agents()?;
        Ok(fake)
    }
}

impl Session<'_> {
    /// Waits until the daemon is the agent of NetworkManager.
    async fn agent(&self, peer: &mut Peer) -> Result<()> {
        until("the agent", || self.state().agent.is_some()).await?;
        while !give::<CanAskSecrets>(peer, &()).await?.registered {}
        Ok(())
    }

    /// NetworkManager asks for the secrets of a setting. With `kept` it keeps them itself.
    fn ask(&self, setting: &'static str, hints: &[&str], kept: bool) -> Result<Answered> {
        let mut settings = saved_profile(u32::from(!kept))?;
        // A plugin has names of its own for its secrets, and this one is asked each time.
        let data = HashMap::from([("gateway-code-flags", "2")]);
        settings.insert("vpn".into(), value_map([("data", data.into())])?);
        let hints: Vec<_> = hints.iter().map(ToString::to_string).collect();
        let (agent, bus) = self.agent_and_bus()?;
        Ok(tokio::spawn(async move {
            let path = OwnedObjectPath::try_from(PROFILE)?;
            let asked = (settings, path, setting, hints, ASK);
            agent_of(&bus, agent)
                .await?
                .call("GetSecrets", &asked)
                .await
        }))
    }

    /// NetworkManager does not need them any more.
    async fn withdraw(&self, setting: &str) -> Result<()> {
        let (agent, bus) = self.agent_and_bus()?;
        let which = (OwnedObjectPath::try_from(PROFILE)?, setting);
        let agent = agent_of(&bus, agent).await?;
        Ok(agent.call::<_, _, ()>("CancelGetSecrets", &which).await?)
    }

    fn agent_and_bus(&self) -> Result<(String, zbus::Connection)> {
        let agent = self.state().agent.clone().context("no agent")?;
        Ok((agent, self.fake.peer.server.inner().clone()))
    }
}

async fn agent_of(bus: &zbus::Connection, agent: String) -> zbus::Result<zbus::Proxy<'static>> {
    let interface = "org.freedesktop.NetworkManager.SecretAgent";
    zbus::Proxy::new(bus, agent, SECRET_AGENT_OBJECT_PATH, interface).await
}

/// Is asked from now on.
async fn watch(peer: &mut Peer) -> Result<Watching<Secrets>> {
    let mut asked = peer.watch::<Secrets>(&()).await?;
    let first = asked.state().await?;
    assert_eq!(first, SecretEvent::Watching { open: Vec::new() });
    Ok(asked)
}

async fn prompt(asked: &mut Watching<Secrets>) -> Result<SecretPrompt> {
    match asked.state().await? {
        SecretEvent::Requested(prompt) => Ok(prompt),
        other => anyhow::bail!("{other:?}"),
    }
}

fn answer(prompt: &SecretPrompt, save: bool) -> SecretProvideParams {
    SecretProvideParams {
        request_id: prompt.request_id.clone(),
        save,
        password: Some(Secret::new(PASSWORD.into())),
        values: BTreeMap::new(),
        cancel: false,
    }
}

fn no_thanks(prompt: &SecretPrompt) -> SecretProvideParams {
    SecretProvideParams {
        password: None,
        cancel: true,
        ..answer(prompt, false)
    }
}

fn psk(settings: &ConnectionSettings) -> Option<String> {
    crate::variant::setting::<&str>(settings.get(SECURITY)?, "psk").map(str::to_owned)
}

#[test]
fn an_answer_reaches_networkmanager_and_nobody_else() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::an_answer_reaches_networkmanager_and_nobody_else"
        ),
        taking_agents([]),
        async |session| {
            let (mut peer, mut late) = (session.peer().await?, session.peer().await?);
            session.agent(&mut peer).await?;
            let mut asked = watch(&mut peer).await?;
            let answered = session.ask(SECURITY, &["psk"], true)?;
            let prompt = prompt(&mut asked).await?;
            assert_eq!(prompt.connection_path, PROFILE);
            assert_eq!(prompt.setting_name, SECURITY);
            assert_eq!(prompt.primary_secret_key.as_deref(), Some("psk"));
            ensure!(prompt.save_supported && prompt.save_required && !prompt.migration_required);
            ensure!(prompt.flag_details.allow_interaction && prompt.flag_details.user_requested);
            ensure!((1..=120_000).contains(&prompt.timeout_ms));

            // Who comes now was not asked, and who was asked is told again what is open.
            watch(&mut late).await?;
            let theirs = give::<ProvideSecret>(&mut late, &answer(&prompt, true)).await?;
            ensure!(!theirs.accepted, "{theirs:?}");
            assert_eq!(theirs.status, SecretAnswer::Unavailable);
            let mut again = peer.watch::<Secrets>(&()).await?;
            let SecretEvent::Watching { open } = again.state().await? else {
                anyhow::bail!("a watch begins with what is open");
            };
            assert_eq!(open.len(), 1);
            assert_eq!(open[0].request_id, prompt.request_id);

            // NetworkManager keeps this one, so "only this once" is refused and harms nothing.
            let refused = refuse::<ProvideSecret>(&mut peer, &answer(&prompt, false)).await?;
            assert_eq!(refused, Refused::Said(NotDelivered::SaveRequired));
            let taken = give::<ProvideSecret>(&mut peer, &answer(&prompt, true)).await?;
            ensure!(taken.accepted && taken.save_requested, "{taken:?}");
            assert_eq!(taken.persistence_status, PersistenceStatus::Pending);
            assert_eq!(psk(&answered.await??).as_deref(), Some(PASSWORD));
            let second = give::<ProvideSecret>(&mut peer, &answer(&prompt, true)).await?;
            assert_eq!(second.status, SecretAnswer::Unavailable);

            let delivered = SecretEvent::Delivered {
                request_id: prompt.request_id.clone(),
            };
            for watching in [&mut asked, &mut again] {
                assert_eq!(watching.state().await?, delivered);
            }
            // This NetworkManager does not say that it saved it.
            let SecretEvent::Persistence {
                request_id, stored, ..
            } = asked.state().await?
            else {
                anyhow::bail!("nothing about the saving");
            };
            assert_eq!((request_id, stored), (prompt.request_id, false));
            Ok(())
        },
    )
}

#[test]
fn a_prompt_that_nobody_answers_is_closed() -> Result<()> {
    session(
        concat!(module_path!(), "::a_prompt_that_nobody_answers_is_closed"),
        taking_agents([]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            session.agent(&mut peer).await?;
            // Nobody is there to be asked.
            let error = session.ask(SECURITY, &["psk"], true)?.await?;
            let error = error.err().context("no one was asked")?.to_string();
            ensure!(error.contains("no frontend"), "{error}");

            let mut asked = watch(&mut peer).await?;
            let mut theirs = watch(&mut other).await?;
            // The person says no. The other window hears of it when it answers.
            let answered = session.ask("vpn", &["gateway-code"], false)?;
            let first = prompt(&mut asked).await?;
            ensure!(first.plugin_defined_secret_names, "{first:?}");
            assert_eq!(first.secret_keys, ["gateway-code"]);
            assert_eq!(prompt(&mut theirs).await?.request_id, first.request_id);
            let taken = give::<ProvideSecret>(&mut peer, &no_thanks(&first)).await?;
            assert_eq!(taken.status, SecretAnswer::Cancelled);
            ensure!(answered.await?.is_err(), "there was no answer");
            let late = give::<ProvideSecret>(&mut other, &answer(&first, false)).await?;
            assert_eq!(late.status, SecretAnswer::Unavailable);
            // NetworkManager withdraws its question.
            let answered = session.ask(SECURITY, &["psk"], true)?;
            let second = prompt(&mut asked).await?;
            session.withdraw(SECURITY).await?;
            ensure!(answered.await?.is_err(), "there was no answer");
            let closed = |now: &SecretEvent| matches!(now, SecretEvent::Cancelled { request_id, .. } if *request_id == second.request_id);
            asked.until(closed).await?;

            // Another one can answer when the first one has gone.
            let answered = session.ask(SECURITY, &["psk"], false)?;
            // That the prompt is closed may be told twice: it was withdrawn, and nobody waits for it.
            let new = |now: &SecretEvent| matches!(now, SecretEvent::Requested(_));
            let SecretEvent::Requested(third) = asked.until(new).await? else {
                anyhow::bail!("no prompt");
            };
            drop(peer);
            let refused = refuse::<ProvideSecret>(&mut other, &answer(&third, true)).await?;
            assert_eq!(refused, Refused::Said(NotDelivered::MigrationRequired));
            let taken = give::<ProvideSecret>(&mut other, &answer(&third, false)).await?;
            assert_eq!(taken.persistence_status, PersistenceStatus::NotRequested);
            assert_eq!(psk(&answered.await??).as_deref(), Some(PASSWORD));
            // To watch is to be asked, and who stopped is not asked any more.
            other.stop(theirs).await?;
            ensure!(session.ask(SECURITY, &["psk"], true)?.await?.is_err());
            Ok(())
        },
    )
}

/// The password of a connect goes to NetworkManager, and one that cannot be right is refused
/// without being repeated.
#[test]
fn the_password_of_a_connect_goes_to_networkmanager_alone() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::the_password_of_a_connect_goes_to_networkmanager_alone"
        ),
        |bus| {
            let fake = with([Outcome::Connected])(bus)?;
            fake.state.lock().unwrap().rsn_flags = 0x188;
            Ok(fake)
        },
        async |session| {
            let mut peer = session.peer().await?;
            let params = |password: &str| ConnectTargetParams {
                target: Some(example_connect_target(false)),
                password: Some(Secret::new(password.into())),
                ..ConnectTargetParams::default()
            };
            let (_, mut steps) = begin(&mut peer, &params(&SECRET.repeat(8))).await?;
            let last = steps.until(|now| now.step.is_over()).await?;
            ensure!(!format!("{last:?}").contains(SECRET), "{last:?}");
            let ConnectStep::Failed(failed) = last.step else {
                anyhow::bail!("{last:?}");
            };
            let Refused::Invalid { field, .. } = &failed.failure.why else {
                anyhow::bail!("{failed:?}");
            };
            assert_eq!(field.as_str(), "password");
            ensure!(session.state().activations.is_empty());

            let (_, mut steps) = begin(&mut peer, &params(PASSWORD)).await?;
            let last = steps.until(|now| now.step.is_over()).await?;
            ensure!(matches!(last.step, ConnectStep::Connected(_)), "{last:?}");
            ensure!(!format!("{last:?}").contains(SECRET), "{last:?}");
            let saved = psk(&session.state().settings);
            assert_eq!(saved.as_deref(), Some(PASSWORD));
            let without = ConnectTargetParams {
                password: None,
                ..params(PASSWORD)
            };
            // NetworkManager has it now, so none is needed.
            let refused = peer.call::<nm_api::wifi::ConnectTarget>(&without).await?;
            let asked_for = Err(Refused::Said(Problem::SecretRequired));
            ensure!(refused != asked_for, "{refused:?}");
            Ok(())
        },
    )
}
