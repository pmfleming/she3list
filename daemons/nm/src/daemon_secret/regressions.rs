use super::{
    ALLOW_INTERACTION, ConnectionSettings, PendingSecretRequest, REQUEST_NEW,
    SecretPersistenceOutcome, apply_password, apply_stored_values, persistence, provide,
    publish_prompt, resolve_secret_request, session, wait_for_secret_response, watch,
    with_pending_registry,
};
use crate::test_support::{TestPeer, workflows::isolated};
use anyhow::Result;
use nm_api::events::SecretEvent;
use nm_api::params::SecretProvideParams;
use shelllist_daemon_core::socket::Secret;
use std::sync::{
    Arc, Mutex,
    atomic::Ordering,
    mpsc::{self, Receiver, Sender},
};
use std::time::Duration;
use std::time::Instant;
use zbus::OwnedObjectPath;

fn request() -> PendingSecretRequest {
    PendingSecretRequest::new(
        OwnedObjectPath::try_from("/test/profile").unwrap(),
        "802-11-wireless-security",
        vec!["psk".into()],
        ALLOW_INTERACTION,
    )
}
fn settings(uuid: &str, password: bool) -> ConnectionSettings {
    let mut settings = ConnectionSettings::from([(
        "connection".into(),
        crate::variant::value_map([("uuid", uuid.into())]).unwrap(),
    )]);
    if password {
        apply_password(
            &mut settings,
            "802-11-wireless-security",
            "psk",
            "synthetic-password",
        )
        .unwrap();
    }
    settings
}

/// Whoever sees a prompt can answer it at once, and then it was open. Between the two there is
/// no moment in which an answer is taken from a prompt that is not told to anybody.
#[test]
fn an_answer_as_quick_as_can_be_is_for_a_prompt_that_is_open() -> Result<()> {
    const PROMPTS: usize = 2_000;
    isolated(
        concat!(
            module_path!(),
            "::an_answer_as_quick_as_can_be_is_for_a_prompt_that_is_open"
        ),
        || {
            let answers = std::thread::spawn(|| {
                let (begin, mut answered) = (Instant::now(), 0);
                while answered < PROMPTS && begin.elapsed() < Duration::from_secs(60) {
                    let seen = with_pending_registry(|it| it.requests.keys().next().cloned());
                    let Some(request_id) = seen else {
                        std::hint::spin_loop();
                        continue;
                    };
                    let answer = SecretProvideParams {
                        request_id,
                        save: false,
                        password: Some(Secret::new("synthetic-password".into())),
                        values: Default::default(),
                        cancel: false,
                    };
                    let taken = provide("frontend", answer).unwrap();
                    answered += usize::from(taken.accepted);
                }
                answered
            });
            let (_, _asked) = watch("frontend");
            for number in 0..PROMPTS {
                let request = Arc::new(request());
                let open = publish_prompt(&request, Vec::new());
                let open = open.map_err(|error| anyhow::anyhow!("prompt {number}: {error}"))?;
                open.receiver.recv_timeout(Duration::from_secs(5))?;
            }
            assert_eq!(answers.join().unwrap(), PROMPTS);
            Ok(())
        },
    )
}

/// Whoever begins to watch is asked for what comes after that, and can answer all that it is
/// shown. There is no moment in between.
#[test]
fn whoever_is_shown_a_prompt_can_answer_it() -> Result<()> {
    isolated(
        concat!(module_path!(), "::whoever_is_shown_a_prompt_can_answer_it"),
        || {
            let (_, _asked) = watch("frontend");
            let (ask, asks) = mpsc::channel::<Arc<PendingSecretRequest>>();
            let networkmanager = std::thread::spawn(move || {
                asks.into_iter().all(|request| {
                    wait_for_secret_response(&request, ConnectionSettings::new(), &mut None).is_ok()
                })
            });
            let (mut shown, mut not_shown) = (0, 0);
            for number in 0..20_000_u32 {
                let request = Arc::new(request());
                let answer = |owner: &str| {
                    let answer = SecretProvideParams {
                        request_id: request.id.clone(),
                        save: false,
                        password: Some(Secret::new("synthetic-password".into())),
                        values: Default::default(),
                        cancel: false,
                    };
                    provide(owner, answer).unwrap().accepted
                };
                ask.send(Arc::clone(&request))?;
                for _ in 0..number % 2_000 {
                    std::hint::spin_loop();
                }
                let (open, mut late) = watch("late");
                while !request.open.load(Ordering::Acquire) {
                    std::hint::spin_loop();
                }
                // It is open a moment before it is told, and both are done under this lock.
                with_pending_registry(|_| ());
                let heard = std::iter::from_fn(|| late.events.try_recv().ok());
                let heard = heard.filter(|event| matches!(&**event, SecretEvent::Requested(_)));
                let is_shown = heard.count() + open.len() > 0;
                let is_taken = answer("late");
                assert_eq!(is_taken, is_shown, "prompt {number}");
                assert!(is_taken || answer("frontend"), "prompt {number}");
                *(if is_shown { &mut shown } else { &mut not_shown }) += 1;
            }
            drop(ask);
            assert!(networkmanager.join().unwrap());
            assert!(shown > 0 && not_shown > 0, "{shown} and {not_shown}");
            Ok(())
        },
    )
}

struct DeferredReply {
    entered: Sender<()>,
    release: Arc<Mutex<Receiver<()>>>,
}
#[zbus::interface(name = "org.example.DeferredSecrets")]
impl DeferredReply {
    async fn get(&self) -> zbus::object_server::ResponseDispatchNotifier<String> {
        let entered = self.entered.clone();
        let release = self.release.clone();
        persistence::after_reply(
            "synthetic-password".into(),
            Arc::new(request()),
            Some(Box::new(move |_| {
                entered.send(()).unwrap();
                release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap();
                SecretPersistenceOutcome::Failed("synthetic save failure".into())
            })),
        )
    }
}
#[test]
fn dbus_reply_arrives_while_persistence_is_still_blocked() -> Result<()> {
    isolated(
        concat!(
            module_path!(),
            "::dbus_reply_arrives_while_persistence_is_still_blocked"
        ),
        || {
            let peer = TestPeer::new(":1.0", ":1.1");
            let (entered, started) = mpsc::channel();
            let (release, wait) = mpsc::channel();
            peer.server.object_server().at(
                "/test",
                DeferredReply {
                    entered,
                    release: Arc::new(Mutex::new(wait)),
                },
            )?;
            let proxy = crate::sync_dbus::Proxy::new(
                &peer.client,
                ":1.0",
                "/test",
                "org.example.DeferredSecrets",
            )?;
            let begin = Instant::now();
            let reply: String = proxy.call("Get", &())?;
            assert_eq!(reply, "synthetic-password");
            assert!(begin.elapsed() < Duration::from_secs(1));
            started.recv_timeout(Duration::from_secs(1))?;
            release.send(())?;
            Ok(())
        },
    )
}

#[test]
fn native_password_handoff_is_one_shot_owner_uuid_scoped_and_never_reuses_rejected_values()
-> Result<()> {
    isolated(
        concat!(
            module_path!(),
            "::native_password_handoff_is_one_shot_owner_uuid_scoped_and_never_reuses_rejected_values"
        ),
        || {
            let mut request = request();
            let full = settings("handoff", true);
            session::stage("", &request.connection_path, &full);
            request.nm_owner = Some(":1.other".into());
            assert!(session::take(&request, &full).is_empty());
            request.nm_owner = None;
            assert!(session::take(&request, &settings("different", false)).is_empty());
            let mut reply = settings("handoff", false);
            let supplied = session::take(&request, &reply);
            assert!(apply_stored_values(&request, &mut reply, supplied)?);
            assert!(session::take(&request, &full).is_empty());
            session::stage("", &request.connection_path, &full);
            request.flags = REQUEST_NEW;
            let request = Arc::new(request);
            assert!(
                resolve_secret_request(
                    &request,
                    settings("handoff", false),
                    |_, _| panic!("rejected password was looked up"),
                    |_, _| panic!("noninteractive request prompted")
                )
                .is_err()
            );
            assert!(session::take(&request, &full).is_empty());
            session::stage("", &request.connection_path, &full);
            session::clear(Some(&request.connection_path));
            assert!(session::take(&request, &full).is_empty());
            let mut temporary = settings("handoff", true);
            temporary
                .get_mut("802-11-wireless-security")
                .unwrap()
                .insert("psk-flags".into(), crate::variant::owned_value(2_u32)?);
            session::stage("", &request.connection_path, &temporary);
            assert!(
                session::take(&request, &temporary).is_empty(),
                "NOT_SAVED must not stage credentials"
            );
            Ok(())
        },
    )
}
