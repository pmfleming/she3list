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
        let data = HashMap::from([("gateway-code-flags", "2"), ("password-flags", "2")]);
        settings.insert("vpn".into(), value_map([("data", data.into())])?);
        // So have two of those of a company network.
        let flags = [
            ("password-flags", 2_u32.into()),
            ("private-key-password-flags", 2_u32.into()),
        ];
        settings.insert("802-1x".into(), value_map(flags)?);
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

/// `password` fills the first value of a prompt. An empty one is none, also when a form sends all
/// of its fields, and what was taken is given to NetworkManager.
#[test]
fn a_password_fills_the_value_that_is_empty() -> Result<()> {
    session(
        concat!(module_path!(), "::a_password_fills_the_value_that_is_empty"),
        taking_agents([]),
        async |session| {
            let mut peer = session.peer().await?;
            session.agent(&mut peer).await?;
            let mut asked = watch(&mut peer).await?;
            let empty = || Secret::new(String::new());
            let answered = session.ask(SECURITY, &["psk"], false)?;
            let prompt = prompt(&mut asked).await?;
            let blank = SecretProvideParams {
                password: Some(empty()),
                values: BTreeMap::from([("psk".into(), empty())]),
                ..answer(&prompt, false)
            };
            let refused = refuse::<ProvideSecret>(&mut peer, &blank).await?;
            assert_eq!(refused, Refused::Said(NotDelivered::Incomplete));
            let form = SecretProvideParams {
                values: blank.values,
                ..answer(&prompt, false)
            };
            let taken = give::<ProvideSecret>(&mut peer, &form).await?;
            assert_eq!(taken.status, SecretAnswer::Accepted);
            assert_eq!(psk(&answered.await??).as_deref(), Some(PASSWORD));
            Ok(())
        },
    )
}

/// The same with more than one value: the password fills only the first of them, and the others
/// have to be there.
#[test]
fn a_password_fills_only_the_first_of_the_values_that_are_empty() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_password_fills_only_the_first_of_the_values_that_are_empty"
        ),
        taking_agents([]),
        async |session| {
            let mut peer = session.peer().await?;
            session.agent(&mut peer).await?;
            let mut asked = watch(&mut peer).await?;
            for (setting, first, second) in [
                ("802-1x", "password", "private-key-password"),
                ("vpn", "gateway-code", "password"),
            ] {
                let answered = session.ask(setting, &[first, second], false)?;
                let open = prompt(&mut asked).await?;
                assert_eq!(open.secret_keys, [first, second]);
                assert_eq!(open.primary_secret_key.as_deref(), Some(first));
                let form = |one: &str, other: &str| SecretProvideParams {
                    values: BTreeMap::from([
                        (first.to_owned(), Secret::new(one.to_owned())),
                        (second.to_owned(), Secret::new(other.to_owned())),
                    ]),
                    ..answer(&open, false)
                };
                let refused = refuse::<ProvideSecret>(&mut peer, &form("", "")).await?;
                assert_eq!(refused, Refused::Said(NotDelivered::Incomplete));
                let second_value = "synthetic-second";
                let taken = give::<ProvideSecret>(&mut peer, &form("", second_value)).await?;
                assert_eq!(taken.status, SecretAnswer::Accepted);
                let given = answered.await??;
                let given = |name: &str| {
                    let setting = &given[setting];
                    if setting.contains_key("secrets") {
                        let all = crate::variant::value_string_map(&setting["secrets"])?;
                        return all.get(name).map(|it| (*it).to_owned());
                    }
                    crate::variant::setting::<&str>(setting, name).map(str::to_owned)
                };
                assert_eq!(given(first).as_deref(), Some(PASSWORD), "{setting}");
                assert_eq!(given(second).as_deref(), Some(second_value), "{setting}");
                let delivered = SecretEvent::Delivered {
                    request_id: open.request_id.clone(),
                };
                assert_eq!(asked.state().await?, delivered);
            }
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
            // The person says no. An answer of the other window comes too late.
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
            closed([&mut asked, &mut theirs], &first).await?;
            // NetworkManager withdraws its question.
            let answered = session.ask(SECURITY, &["psk"], true)?;
            let second = prompt(&mut asked).await?;
            session.withdraw(SECURITY).await?;
            ensure!(answered.await?.is_err(), "there was no answer");
            assert_eq!(prompt(&mut theirs).await?, second);
            closed([&mut asked, &mut theirs], &second).await?;

            // Another one can answer when the first one has gone.
            let answered = session.ask(SECURITY, &["psk"], false)?;
            let third = prompt(&mut asked).await?;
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

/// The next that is told of a prompt, by every connection that was asked.
async fn closed(asked: [&mut Watching<Secrets>; 2], prompt: &SecretPrompt) -> Result<()> {
    for watching in asked {
        let closed = SecretEvent::Cancelled {
            request_id: prompt.request_id.clone(),
            reason: None,
        };
        assert_eq!(watching.state().await?, closed);
    }
    Ok(())
}

/// One person says no, and nobody else is left with a prompt that leads nowhere.
#[test]
fn a_prompt_that_one_refuses_is_closed_for_all() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_prompt_that_one_refuses_is_closed_for_all"
        ),
        taking_agents([]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            session.agent(&mut peer).await?;
            let (mut asked, mut theirs) = (watch(&mut peer).await?, watch(&mut other).await?);
            let answered = session.ask(SECURITY, &["psk"], true)?;
            let open = prompt(&mut asked).await?;
            assert_eq!(prompt(&mut theirs).await?, open);
            give::<ProvideSecret>(&mut peer, &no_thanks(&open)).await?;
            ensure!(answered.await?.is_err(), "there was no answer");
            closed([&mut asked, &mut theirs], &open).await?;

            // Once is enough: what comes next is about the next prompt.
            let answered = session.ask(SECURITY, &["psk"], true)?;
            let next = prompt(&mut asked).await?;
            assert_eq!(prompt(&mut theirs).await?, next);
            session.withdraw(SECURITY).await?;
            ensure!(answered.await?.is_err(), "there was no answer");
            closed([&mut asked, &mut theirs], &next).await?;
            let answered = session.ask(SECURITY, &["psk"], true)?;
            let last = prompt(&mut asked).await?;
            assert_eq!(prompt(&mut theirs).await?, last);
            give::<ProvideSecret>(&mut other, &answer(&last, true)).await?;
            assert_eq!(psk(&answered.await??).as_deref(), Some(PASSWORD));
            Ok(())
        },
    )
}

/// It cannot be right, so whoever sent it hears that, and can send a whole one.
#[test]
fn an_answer_that_is_not_whole_leaves_the_prompt_open() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::an_answer_that_is_not_whole_leaves_the_prompt_open"
        ),
        taking_agents([]),
        async |session| {
            let mut peer = session.peer().await?;
            session.agent(&mut peer).await?;
            let mut asked = watch(&mut peer).await?;
            let answered = session.ask("vpn", &["gateway-code", "password"], false)?;
            let open = prompt(&mut asked).await?;
            assert_eq!(open.secret_keys, ["gateway-code", "password"]);
            let with = |values: &[(&str, &str)]| SecretProvideParams {
                password: None,
                values: values
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), Secret::new((*value).to_owned())))
                    .collect(),
                ..answer(&open, false)
            };
            for partial in [
                with(&[]),
                with(&[("gateway-code", PASSWORD)]),
                with(&[("gateway-code", PASSWORD), ("password", "")]),
                with(&[("gateway-code", PASSWORD), ("other", PASSWORD)]),
                // That is the first of the names, and the second is still not there.
                answer(&open, false),
            ] {
                let told = refuse::<ProvideSecret>(&mut peer, &partial).await?;
                assert_eq!(told, Refused::Said(NotDelivered::Incomplete));
                ensure!(!answered.is_finished(), "the prompt is over");
            }
            let whole = with(&[("gateway-code", PASSWORD), ("password", PASSWORD)]);
            let taken = give::<ProvideSecret>(&mut peer, &whole).await?;
            assert_eq!(taken.status, SecretAnswer::Accepted);
            let given = answered.await??;
            let given = crate::variant::value_string_map(&given["vpn"]["secrets"]);
            assert_eq!(given.context("no secrets")?.len(), 2);
            let delivered = SecretEvent::Delivered {
                request_id: open.request_id.clone(),
            };
            assert_eq!(asked.state().await?, delivered);
            Ok(())
        },
    )
}

/// It was whole, and cannot go to NetworkManager: no text on the bus has a zero byte. That
/// shows only afterwards.
#[test]
fn an_answer_that_cannot_be_used_closes_the_prompt_for_all() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::an_answer_that_cannot_be_used_closes_the_prompt_for_all"
        ),
        taking_agents([]),
        async |session| {
            let (mut peer, mut other) = (session.peer().await?, session.peer().await?);
            session.agent(&mut peer).await?;
            let (mut asked, mut theirs) = (watch(&mut peer).await?, watch(&mut other).await?);
            let answered = session.ask(SECURITY, &["psk"], false)?;
            let open = prompt(&mut asked).await?;
            assert_eq!(prompt(&mut theirs).await?, open);
            let odd = SecretProvideParams {
                password: Some(Secret::new("synthetic\0password".into())),
                ..answer(&open, false)
            };
            let taken = give::<ProvideSecret>(&mut peer, &odd).await?;
            assert_eq!(taken.status, SecretAnswer::Accepted);
            ensure!(answered.await?.is_err(), "there was no answer");
            closed([&mut asked, &mut theirs], &open).await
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
