//! The daemon as a library call: no binary, no signal. Each test runs itself again as a
//! child with nothing of the host in its environment, because the buses are found through
//! the environment, which belongs to the whole process. BlueZ, obexd and the keyring are made
//! up, on a private bus; there is no PipeWire.
//!
//! Most of these are about the end: what the daemon still does then, what its callers hear,
//! and that nothing of it is left. What it does for them before that is in `tests/socket`.
use std::time::Duration;

use bt_api::{
    bluetooth::{
        AudioChanged, CancelFile, Changed, Files, GetSnapshot, OperateDevice, OperationProgress,
        PairingPrompts, Power, Scans, SendFile, StartScan, StopScan, UpdateAdapter,
    },
    model::{Keyring, Seen},
    params::{
        AdapterChanges, AdapterUpdate, DeviceOperation, RequestParams, SetPowered, StopScan as Stop,
    },
    refusals::Trouble,
    requests::{FileState, Scan, ScanState, Stage},
};
use bt_daemon::RadioSwitch;
use shelllist_daemon_core::socket::{Ended, Refused, Unknown};
use tokio::{
    sync::oneshot,
    time::{sleep, timeout},
};

#[allow(dead_code)]
#[path = "../made_up/bluez.rs"]
mod bluez;
#[allow(dead_code)]
#[path = "../../src/keyring/made_up.rs"]
mod keyring;
#[allow(dead_code)]
#[path = "../made_up/obexd.rs"]
mod obexd;
#[allow(dead_code)]
#[path = "../../../../framework/crates/shelllist-daemon-tokio/tests/support/peer.rs"]
mod peer;
#[path = "../made_up/profiles.rs"]
mod profiles;
#[allow(dead_code)]
#[path = "../../src/test_bus.rs"]
mod test_bus;

mod world;

use world::{Daemon, Door, SOON, alone, alone_behind_a_door, ask, end_of, run, until};

/// What a caller hears of what was under way when the daemon stopped.
const UNCONFIRMED: Unknown = Unknown::Unconfirmed;

#[test]
fn the_library_runs_and_stops_without_the_binary() {
    alone(
        "the_library_runs_and_stops_without_the_binary",
        async |world| {
            let baseline = world.baseline().await;
            // Twice: the second one needs all that the first one held.
            let mut known = None;
            for _ in 0..2 {
                let daemon = Daemon::start(&world).await;
                // The identity was kept in the files of the first one.
                let lantern = daemon.lantern();
                assert_eq!(*known.get_or_insert(lantern.clone()), lantern);
                assert_eq!(
                    world.holders(),
                    [world.agent(), world.agent(), world.agent()]
                );
                daemon.stop(&world).await;
                assert!(world.holders().is_empty());
            }
            // A stop from before the start is not lost, and there is no start then.
            let stopped = run(world.config.clone(), std::future::ready(()));
            end_of(stopped).await.unwrap();
            world.nothing_is_left_of_a_start(&baseline).await;
        },
    );
}

/// The daemon has no name on the session bus: nothing there can start it or take its place.
#[test]
fn nobody_finds_the_daemon_on_the_bus() {
    alone("nobody_finds_the_daemon_on_the_bus", async |world| {
        let daemon = Daemon::start(&world).await;
        let bus = zbus::fdo::DBusProxy::new(&world.stranger).await.unwrap();
        let names = bus.list_names().await.unwrap();
        let ours = names.iter().find(|it| it.as_str().contains("laufan"));
        assert!(ours.is_none(), "{ours:?}");
        daemon.stop(&world).await;
    });
}

/// PipeWire is there and silent. The first daemon stops while it asks what devices there
/// are. The second one has given that up, and only waits for news.
#[test]
fn a_silent_pipewire_keeps_no_thread() {
    alone("a_silent_pipewire_keeps_no_thread", async |world| {
        let mut guests = world.silent_pipewire();
        let daemon = Daemon::start(&world).await;
        guests.wait_for(|it| it.now == 2).await.unwrap();
        daemon.stop(&world).await;

        let daemon = Daemon::start(&world).await;
        guests.wait_for(|it| it.now == 2).await.unwrap();
        guests.wait_for(|it| it.now == 1).await.unwrap();
        daemon.stop(&world).await;
    });
}

/// There is a keyring, and it never says a word. All else goes on, and the stop does not wait.
#[test]
fn a_silent_keyring_holds_nothing_up() {
    alone("a_silent_keyring_holds_nothing_up", async |world| {
        let store = keyring::Store::default();
        store.kept().silent = true;
        let _service = store.serve(world.connect()).await;
        let daemon = Daemon::start(&world).await;
        assert_eq!(daemon.snapshot.keyring, Keyring::Away);
        until("a word to the keyring", async || {
            store.done("OpenSession") > 0
        })
        .await;
        daemon.stop(&world).await;
    });
}

/// There is no session bus. The daemon ends with an error, and leaves as little behind as
/// after a stop. It has not even begun to watch PipeWire: what would hold a thread there does
/// not depend on how fast that ends.
#[test]
fn a_start_that_fails_leaves_nothing() {
    alone_behind_a_door("a_start_that_fails_leaves_nothing", async |world| {
        let guests = world.silent_pipewire();
        let baseline = world.baseline().await;
        for _ in 0..3 {
            let failed = run(world.config.clone(), std::future::pending());
            let error = format!("{:#}", end_of(failed).await.unwrap_err());
            assert!(error.contains("connect to the session bus"), "{error}");
            world.nothing_is_left_of_a_start(&baseline).await;
        }
        // They come in one after the other: before this one there was nobody.
        let first = world.enters_pipewire().await;
        until("the guest", async || guests.borrow().ever > 0).await;
        assert_eq!(guests.borrow().ever, 1);
        drop(first);
        let _door = Door::new(&world, true);
        Daemon::start(&world).await.stop(&world).await;
    });
}

/// A second daemon ends at once, and the first one does not notice.
#[test]
fn there_is_one_daemon_at_a_time() {
    alone("there_is_one_daemon_at_a_time", async |world| {
        let mut daemon = Daemon::start(&world).await;
        let second = run(world.config.clone(), std::future::pending());
        assert!(end_of(second).await.is_err());
        ask::<GetSnapshot>(&mut daemon.caller, &()).await;
        assert!(world.lets_in().await);
        daemon.stop(&world).await;
    });
}

/// The session bus says nothing when the daemon stops.
#[test]
fn a_silent_bus_does_not_hold_up_a_stop() {
    alone_behind_a_door("a_silent_bus_does_not_hold_up_a_stop", async |world| {
        let mut door = Door::new(&world, false);
        let baseline = world.baseline().await;
        let (stop, stopped) = oneshot::channel::<()>();
        let run = run(world.config.clone(), async {
            let _ = stopped.await;
        });
        door.is_knocked_at().await;
        stop.send(()).unwrap();
        end_of(run).await.unwrap();
        world.nothing_is_left_of_a_start(&baseline).await;
    });
}

/// Nor does it keep the daemon waiting for ever.
#[test]
fn a_start_on_a_silent_bus_fails() {
    alone_behind_a_door("a_start_on_a_silent_bus_fails", async |world| {
        let _door = Door::new(&world, false);
        let baseline = world.baseline().await;
        let failed = run(world.config.clone(), std::future::pending());
        let error = format!("{:#}", end_of(failed).await.unwrap_err());
        assert!(error.contains("connect to the session bus"), "{error}");
        world.nothing_is_left_of_a_start(&baseline).await;
    });
}

/// The session bus goes away, and with it the keyring, and obexd with its files. The daemon
/// ends with an error, and whoever started it starts it again.
#[test]
fn a_daemon_without_its_bus_ends() {
    alone_behind_a_door("a_daemon_without_its_bus_ends", async |world| {
        let baseline = world.baseline().await;
        let door = Door::new(&world, true);
        let daemon = Daemon::start(&world).await;
        door.shut().await;
        let error = end_of(daemon.run).await.unwrap_err().to_string();
        drop(daemon.caller);
        assert_eq!(error, "the connection to the session bus is lost");
        world.nothing_is_left(&baseline).await;
    });
}

/// The daemon offers to receive files, and obexd does not answer that when it stops.
#[test]
fn a_silent_obexd_does_not_hold_up_a_stop() {
    alone("a_silent_obexd_does_not_hold_up_a_stop", async |world| {
        let baseline = world.baseline().await;
        world.desk.held.hold("RegisterAgent");
        let (stop, stopped) = oneshot::channel::<()>();
        let run = run(world.config.clone(), async {
            let _ = stopped.await;
        });
        world.is_held("RegisterAgent").await;
        stop.send(()).unwrap();
        end_of(run).await.unwrap();
        world.nothing_is_left_of_a_start(&baseline).await;
    });
}

/// Nor does it keep everybody else waiting. It counts when it comes.
#[test]
fn a_silent_obexd_does_not_hold_up_the_start() {
    alone("a_silent_obexd_does_not_hold_up_the_start", async |world| {
        world.desk.held.hold("RegisterAgent");
        let mut daemon = Daemon::start(&world).await;
        assert!(!daemon.receives_files().await);
        world.desk.held.release();
        until("the registration", async || daemon.receives_files().await).await;
        // It was asked once: a second time obexd refuses.
        assert_eq!(world.done("RegisterAgent"), 1);
        daemon.stop(&world).await;
    });
}

/// A call is still being answered when the daemon stops: obexd has not yet made the
/// session that `SendFile` asked for, and makes it during the stop. Nothing may go out
/// then that nobody watches, and the caller hears that nobody knows what became of it.
#[test]
fn a_file_is_not_sent_after_the_daemon_has_stopped() {
    alone(
        "a_file_is_not_sent_after_the_daemon_has_stopped",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            world.desk.held.hold("CreateSession");
            let file = daemon.a_file(&world);
            let mut sent = daemon.caller.ask::<SendFile>(&file).await.unwrap();
            world.is_held("CreateSession").await;
            world.desk.held.answer_later("CreateSession");
            daemon.stop.send(()).unwrap();
            let answer = sent.answer().await.unwrap();
            assert_eq!(answer, Err(Refused::Unknown(UNCONFIRMED)));
            end_of(daemon.run).await.unwrap();
            sleep(Duration::from_millis(500)).await;
            assert_eq!(world.asked(), ["CreateSession"]);
        },
    );
}

/// The same for a caller that has gone. What it asked for goes on without it when its
/// connection ends, but not when the daemon does.
#[test]
fn a_file_of_nobody_is_not_sent_after_the_daemon_has_stopped() {
    alone(
        "a_file_of_nobody_is_not_sent_after_the_daemon_has_stopped",
        async |world| {
            let daemon = Daemon::start(&world).await;
            world.desk.held.hold("CreateSession");
            let mut other = daemon.other(&world).await;
            let file = daemon.a_file(&world);
            other.ask::<SendFile>(&file).await.unwrap();
            world.is_held("CreateSession").await;
            drop(other);
            world.desk.held.answer_later("CreateSession");
            daemon.stop(&world).await;
            sleep(Duration::from_millis(500)).await;
            assert_eq!(world.asked(), ["CreateSession"]);
        },
    );
}

/// The caller goes while its file is being begun. It is begun all the same, and then ended:
/// nobody would hear of it or could stop it. What somebody else began goes on.
#[test]
fn what_begins_after_its_caller_has_gone_ends() {
    alone(
        "what_begins_after_its_caller_has_gone_ends",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            daemon.sends_a_file(&world).await;
            world.desk.held.hold("CreateSession");
            let mut other = daemon.other(&world).await;
            let file = daemon.a_file(&world);
            other.ask::<SendFile>(&file).await.unwrap();
            world.is_held("CreateSession").await;
            drop(other);
            sleep(Duration::from_millis(100)).await;
            world.desk.held.release();
            let expected = [
                "CreateSession",
                "SendFile",
                "CreateSession",
                "SendFile",
                "Cancel",
                "RemoveSession",
            ];
            until("its end", async || world.asked() == expected).await;
            let mut files = daemon.caller.watch::<Files>(&()).await.unwrap();
            let over = files.until(|it| it.iter().filter(|it| it.state.is_over()).count() == 1);
            assert_eq!(over.await.unwrap().len(), 2);
            daemon.stop(&world).await;
        },
    );
}

/// A file waits for what else is being done with its device when the daemon stops. obexd never
/// hears of it.
#[test]
fn a_file_that_waits_its_turn_is_not_sent_at_a_stop() {
    alone(
        "a_file_that_waits_its_turn_is_not_sent_at_a_stop",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            world.radio.held.hold("Connect");
            let connect = daemon.with_the_lantern(DeviceOperation::CONNECT);
            let mut connects = daemon.caller.ask::<OperateDevice>(&connect).await.unwrap();
            connects.answer().await.unwrap().unwrap();
            world.is_held("Connect").await;
            let file = daemon.a_file(&world);
            let mut sent = daemon.caller.ask::<SendFile>(&file).await.unwrap();
            let waiting = sent.answer().await.unwrap().unwrap();
            assert_eq!(waiting.state, FileState::Waiting);
            daemon.stop(&world).await;
            world.radio.held.release();
            sleep(Duration::from_millis(500)).await;
            assert!(world.asked().is_empty(), "{:?}", world.asked());
        },
    );
}

/// A file is on its way when the daemon stops. obexd is told, and its session removed.
#[test]
fn a_file_on_its_way_is_cancelled_at_a_stop() {
    alone("a_file_on_its_way_is_cancelled_at_a_stop", async |world| {
        let mut daemon = Daemon::start(&world).await;
        daemon.sends_a_file(&world).await;
        obexd::advance(&world.obexd, 1, "active", 500).await;
        daemon.stop(&world).await;
        let asked = world.asked();
        assert_eq!(
            asked,
            ["CreateSession", "SendFile", "Cancel", "RemoveSession"]
        );
    });
}

/// BlueZ searches for the daemon when that stops. It has said that it does not any more
/// before the daemon is gone.
#[test]
fn a_search_has_ended_when_the_daemon_has() {
    alone("a_search_has_ended_when_the_daemon_has", async |world| {
        let mut daemon = Daemon::start(&world).await;
        daemon.searches().await;
        world.radio.held.hold("StopDiscovery");
        world.radio.held.answer_later("StopDiscovery");
        daemon.stop(&world).await;
        assert!(world.done("StopDiscovery") > 0);
    });
}

/// The same if the caller has ended the search, and BlueZ has not yet said so.
#[test]
fn a_search_that_was_just_ended_has_ended_too() {
    alone(
        "a_search_that_was_just_ended_has_ended_too",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            daemon.searches().await;
            world.radio.held.hold("StopDiscovery");
            let ended = ask::<StopScan>(&mut daemon.caller, &Stop::default()).await;
            assert_eq!(ended.scans[0].state, ScanState::Cancelled);
            world.is_held("StopDiscovery").await;
            world.radio.held.answer_later("StopDiscovery");
            daemon.stop(&world).await;
        },
    );
}

/// The daemon stops, and BlueZ is slow with what a caller leaves behind. Whoever watches is
/// told at once that it closes, nobody gets in any more, and nobody holds up the stop.
#[test]
fn a_daemon_that_stops_lets_nobody_in() {
    alone("a_daemon_that_stops_lets_nobody_in", async |world| {
        let baseline = world.baseline().await;
        let mut daemon = Daemon::start(&world).await;
        daemon.searches().await;
        let mut watched = daemon.caller.watch::<Changed>(&()).await.unwrap();
        watched.state().await.unwrap();
        world.radio.held.hold("Modalias");
        daemon.stop.send(()).unwrap();
        assert_eq!(watched.end().await.unwrap(), Ended::Closing);
        until("a closed door", async || !world.lets_in().await).await;
        assert!(
            world.home.join("bt-daemon.sock").exists(),
            "only at the end"
        );
        end_of(daemon.run).await.unwrap();
        drop(daemon.caller);
        let slow = ["what callers have left did not end"];
        world.only_that_was_broken_off(&baseline, &slow).await;
    });
}

/// BlueZ has not yet said that it searches when the daemon stops.
#[test]
fn a_search_that_does_not_begin_does_not_hold_up_a_stop() {
    alone(
        "a_search_that_does_not_begin_does_not_hold_up_a_stop",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            world.radio.held.hold("StartDiscovery");
            let search = daemon.a_search();
            let mut asked = daemon.caller.ask::<StartScan>(&search).await.unwrap();
            world.is_held("StartDiscovery").await;
            daemon.stop(&world).await;
            let answer = asked.answer().await.unwrap();
            assert_eq!(answer, Err(Refused::Unknown(UNCONFIRMED)));
        },
    );
}

/// BlueZ leaves a change and the farewell of the daemon without an answer. The next daemon
/// in the same process has the same adapter and the same services.
#[test]
fn what_bluez_does_not_answer_does_not_hold_up_the_next_daemon() {
    alone(
        "what_bluez_does_not_answer_does_not_hold_up_the_next_daemon",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            for method in ["Alias", "StopDiscovery", "UnregisterProfile"] {
                world.radio.held.hold(method);
            }
            let rename = |alias: &str| AdapterUpdate {
                key: daemon.study(),
                changes: AdapterChanges {
                    alias: Some(alias.into()),
                    ..Default::default()
                },
            };
            let (first, second) = (rename("Loft"), rename("Cellar"));
            daemon.searches().await;
            daemon.caller.ask::<UpdateAdapter>(&first).await.unwrap();
            world.is_held("Alias").await;
            let before = daemon.ended().await;
            // The second one is what bluer has asked for and still waits for.
            let slow = [
                "BlueZ did not answer",
                "tasks have outlived the stop of bt-daemon left=7 most=2",
            ];
            world.only_that_was_broken_off(&before, &slow).await;

            world.radio.held.forget();
            let mut next = Daemon::start(&world).await;
            assert_eq!(
                world.holders(),
                [world.agent(), world.agent(), world.agent()]
            );
            let reply = ask::<UpdateAdapter>(&mut next.caller, &second);
            let reply = timeout(SOON, reply).await.expect("the adapter is taken");
            assert_eq!(reply.after.unwrap().adapters[0].alias, "Cellar");
            next.stop(&world).await;
        },
    );
}

/// BlueZ takes the first setting of a patch while the daemon stops. The second one is not
/// sent any more: nobody would hear what became of it.
#[test]
fn a_patch_does_not_go_on_while_the_daemon_stops() {
    alone(
        "a_patch_does_not_go_on_while_the_daemon_stops",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            let patch = AdapterUpdate {
                key: daemon.study(),
                changes: AdapterChanges {
                    alias: Some("Loft".into()),
                    discoverable_timeout: Some(77),
                    ..Default::default()
                },
            };
            daemon.sends_a_file(&world).await;
            // The farewell to obexd takes its time.
            for method in ["Alias", "Cancel"] {
                world.radio.held.hold(method);
            }
            let mut patched = daemon.caller.ask::<UpdateAdapter>(&patch).await.unwrap();
            world.is_held("Alias").await;
            world.radio.held.answer_later("Alias");
            daemon.stop(&world).await;
            let answer = patched.answer().await.unwrap();
            assert_eq!(answer, Err(Refused::Unknown(UNCONFIRMED)));
            assert_eq!(world.setting("Alias").await, "Loft".into());
            assert_eq!(world.setting("DiscoverableTimeout").await, 180_u32.into());
        },
    );
}

/// A device pairs, and nobody has confirmed the number when the daemon stops. BlueZ is
/// told, and does not wait for a minute.
#[test]
fn a_prompt_is_cancelled_at_a_stop() {
    alone("a_prompt_is_cancelled_at_a_stop", async |world| {
        let mut daemon = Daemon::start(&world).await;
        let prompt = world.asks_to_confirm();
        until("the prompt", async || daemon.open_prompts().await == 1).await;
        daemon.stop(&world).await;
        let answer = timeout(SOON, prompt).await.expect("no end of the prompt");
        let answer = answer.unwrap().unwrap_err().to_string();
        assert!(answer.contains("org.bluez.Error.Canceled"), "{answer}");
    });
}

/// A device begins to pair while the daemon stops, which takes its time because BlueZ does
/// not say a word about a search. Nobody would see the question any more, so the device is
/// told at once, and not at the end of the stop.
#[test]
fn a_prompt_that_comes_during_a_stop_is_refused() {
    alone(
        "a_prompt_that_comes_during_a_stop_is_refused",
        async |world| {
            let baseline = world.baseline().await;
            let mut daemon = Daemon::start(&world).await;
            daemon.searches().await;
            world.radio.held.hold("Modalias");
            daemon.stop.send(()).unwrap();
            until("a closed door", async || !world.lets_in().await).await;
            // The stop waits for the search for three seconds.
            let answer = timeout(Duration::from_secs(2), world.asks_to_confirm());
            let answer = answer.await.expect("the prompt waits for the end");
            let answer = answer.unwrap().unwrap_err().to_string();
            assert!(answer.contains("org.bluez.Error.Canceled"), "{answer}");
            let stops = world.home.join("bt-daemon.sock").exists();
            assert!(stops, "the stop was over already");
            world.radio.held.release();
            end_of(daemon.run).await.unwrap();
            drop(daemon.caller);
            world.nothing_is_left(&baseline).await;
        },
    );
}

/// Whatever the daemon does for others is in progress at once when it stops: watches, a
/// search, a connection, a prompt, an offered file, a file on its way, and one whose
/// cancellation obexd has not confirmed.
#[test]
fn a_stop_in_the_middle_of_everything_leaves_nothing() {
    alone(
        "a_stop_in_the_middle_of_everything_leaves_nothing",
        async |world| {
            for _ in 0..2 {
                let mut daemon = Daemon::start(&world).await;
                let file = daemon.a_file(&world);
                let connection = daemon.with_the_lantern(DeviceOperation::CONNECT);
                let mut other = daemon.other(&world).await;
                let mut changed = other.watch::<Changed>(&()).await.unwrap();
                let mut sound = other.watch::<AudioChanged>(&()).await.unwrap();
                let mut prompts = other.watch::<PairingPrompts>(&()).await.unwrap();
                let mut scans = other.watch::<Scans>(&()).await.unwrap();
                let mut files = other.watch::<Files>(&()).await.unwrap();

                daemon.searches().await;
                let caller = &mut daemon.caller;
                // Before the connection: a file waits for what is done with its device.
                let sent = ask::<SendFile>(caller, &file).await;
                ask::<SendFile>(caller, &file).await;
                let connecting = ask::<OperateDevice>(caller, &connection).await;
                let steps = caller.watch::<OperationProgress>(&connecting.request_id);
                let mut steps = steps.await.unwrap();
                let prompt = world.asks_to_confirm();
                let offer = world.offers_a_file();
                steps
                    .until(|it| it.stage == Stage::Connecting)
                    .await
                    .unwrap();
                scans.until(|it: &Vec<Scan>| it.len() == 1).await.unwrap();
                prompts.until(|it| it.open.len() == 1).await.unwrap();
                files.until(|it| it.len() == 3).await.unwrap();
                assert_eq!(world.downloads(), 1);
                world.radio.held.hold("Cancel");
                let which = RequestParams {
                    request_id: sent.request_id,
                };
                ask::<CancelFile>(caller, &which).await;
                world.is_held("Cancel").await;

                let before = daemon.ended().await;
                assert_eq!(changed.end().await.unwrap(), Ended::Closing);
                assert_eq!(sound.end().await.unwrap(), Ended::Closing);
                assert_eq!(prompts.end().await.unwrap(), Ended::Closing);
                assert_eq!(scans.end().await.unwrap(), Ended::Closing);
                assert_eq!(files.end().await.unwrap(), Ended::Closing);
                assert_eq!(steps.end().await.unwrap(), Ended::Closing);
                drop(other);
                world.nothing_is_left(&before).await;
                assert_eq!(world.downloads(), 0);
                for answer in [prompt, offer] {
                    let answer = timeout(SOON, answer).await.expect("no end");
                    assert!(answer.unwrap().is_err(), "it was accepted");
                }
                world.radio.held.release();
            }
        },
    );
}

/// The power of all adapters at once goes to the switch of the config, and no other.
#[test]
fn the_radio_switch_is_that_of_the_config() {
    alone(
        "the_radio_switch_is_that_of_the_config",
        async |mut world| {
            let radio = world.home.join("radios/hci0");
            std::fs::create_dir_all(&radio).unwrap();
            for (file, text) in [("type", "bluetooth\n"), ("soft", "0\n"), ("hard", "0\n")] {
                std::fs::write(radio.join(file), text).unwrap();
            }
            let device = world.home.join("rfkill");
            std::fs::write(&device, "").unwrap();
            world.config.radio_switch = Some(RadioSwitch {
                device: device.clone(),
                radios: world.home.join("radios"),
            });
            let mut daemon = Daemon::start(&world).await;
            assert!(daemon.snapshot.radio.rfkill_present);
            let mut switch = async |powered| {
                let all = SetPowered {
                    adapter_key: None,
                    powered,
                };
                ask::<Power>(&mut daemon.caller, &all).await;
                std::fs::read(&device).unwrap()
            };
            // The kind of all Bluetooth radios, "change all", and blocked.
            assert_eq!(switch(false).await, [0, 0, 0, 0, 2, 3, 1, 0]);
            std::fs::write(radio.join("soft"), "1\n").unwrap();
            assert_eq!(switch(true).await, [0, 0, 0, 0, 2, 3, 0, 0]);
            daemon.stop(&world).await;
        },
    );
}

/// A switch on the machine holds one radio off. That one cannot be switched on, and the other
/// can.
#[test]
fn a_radio_that_a_switch_holds_off_stays_off() {
    alone(
        "a_radio_that_a_switch_holds_off_stays_off",
        async |mut world| {
            let radios = world.home.join("radios");
            let sets = |number: u8, hard: &str| {
                let radio = radios.join(format!("rfkill{number}"));
                std::fs::create_dir_all(&radio).unwrap();
                let name = format!("hci{number}\n");
                for (file, text) in [
                    ("type", "bluetooth\n"),
                    ("name", &name),
                    ("soft", "0\n"),
                    ("hard", hard),
                ] {
                    std::fs::write(radio.join(file), text).unwrap();
                }
            };
            sets(0, "0\n");
            sets(1, "1\n");
            let device = world.home.join("rfkill");
            std::fs::write(&device, "").unwrap();
            world.config.radio_switch = Some(RadioSwitch {
                device,
                radios: radios.clone(),
            });
            let mut daemon = Daemon::start(&world).await;
            assert!(!daemon.snapshot.radio.hard_blocked);
            let (study, adapters) = (daemon.study(), daemon.snapshot.adapters.clone());
            let attic = adapters.iter().find(|it| it.key != study).unwrap();
            let held_off = Err(Refused::Said(Trouble::HardwareSwitch));
            let all = SetPowered {
                adapter_key: None,
                powered: true,
            };
            let mut asks = async |power: &SetPowered| {
                let mut asked = daemon.caller.ask::<Power>(power).await.unwrap();
                asked.answer().await.unwrap().map(|after| {
                    let adapters = after.expect("the state after it").adapters;
                    let on = adapters.into_iter().filter(|it| it.powered);
                    on.map(|it| it.key).collect::<Vec<_>>()
                })
            };
            assert_eq!(asks(&switch(&attic.key, true)).await, held_off);
            assert_eq!(asks(&switch(&study, false)).await, Ok(vec![]));
            assert_eq!(asks(&all).await, Ok(vec![study.clone()]));
            assert_eq!(asks(&switch(&study, false)).await, Ok(vec![]));
            sets(0, "1\n");
            assert_eq!(asks(&all).await, held_off);
            sets(0, "0\n");
            assert_eq!(asks(&switch(&study, true)).await, Ok(vec![study.clone()]));
            daemon.stop(&world).await;
        },
    );
}

fn switch(adapter: &str, powered: bool) -> SetPowered {
    SetPowered {
        adapter_key: Some(adapter.into()),
        powered,
    }
}

/// Whether the next daemon finds the first adapter on.
async fn is_on_after_the_next_start(world: &world::World, adapter: &str) -> bool {
    let next = Daemon::start(world).await;
    let adapters = &mut next.snapshot.adapters.iter();
    let powered = adapters.find(|it| it.key == adapter).unwrap().powered;
    next.stop(world).await;
    powered
}

/// BlueZ has switched an adapter off and ended a connection, and not yet said so when the
/// daemon stops. The next daemon does not bring back what the caller wanted gone.
#[test]
fn what_was_asked_before_a_stop_is_not_undone_by_the_next_start() {
    alone(
        "what_was_asked_before_a_stop_is_not_undone_by_the_next_start",
        async |world| {
            *world.radio.connects.lock().unwrap() = bluez::Connects::Well;
            let mut daemon = Daemon::start(&world).await;
            let study = daemon.study();
            daemon.connects_the_lantern(&world).await;
            assert!(world.remembered().adapter_power[&study]);

            for method in ["Disconnect", "Powered"] {
                world.radio.held.hold(method);
            }
            let end = daemon.with_the_lantern(DeviceOperation::Disconnect);
            ask::<OperateDevice>(&mut daemon.caller, &end).await;
            let off = switch(&study, false);
            daemon.caller.ask::<Power>(&off).await.unwrap();
            for method in ["Disconnect", "Powered"] {
                world.is_held(method).await;
            }
            daemon.stop(&world).await;
            world.radio.held.release();

            assert!(world.remembered().connected_device_keys.is_empty());
            assert!(!is_on_after_the_next_start(&world, &study).await);
        },
    );
}

/// The same, but BlueZ has not begun with either when a request for something else is
/// refused, and the daemon looks at what BlueZ has.
#[test]
fn a_refused_request_does_not_bring_back_what_was_asked_away() {
    alone(
        "a_refused_request_does_not_bring_back_what_was_asked_away",
        async |world| {
            *world.radio.connects.lock().unwrap() = bluez::Connects::Well;
            let mut daemon = Daemon::start(&world).await;
            let study = daemon.study();
            daemon.connects_the_lantern(&world).await;

            for method in ["Disconnect", "Powered"] {
                world.radio.held.hold(method);
            }
            for method in ["before Disconnect", "before Powered"] {
                world.radio.held.hold(method);
            }
            let end = daemon.with_the_lantern(DeviceOperation::Disconnect);
            ask::<OperateDevice>(&mut daemon.caller, &end).await;
            let mut other = daemon.other(&world).await;
            let mut off = other.ask::<Power>(&switch(&study, false)).await.unwrap();
            for method in ["before Disconnect", "before Powered"] {
                world.is_held(method).await;
            }
            let nowhere = switch("nowhere", true);
            let nowhere = daemon.caller.call::<Power>(&nowhere).await.unwrap();
            assert_eq!(nowhere, Err(Refused::Said(Trouble::NotThere)));
            let remembered = world.remembered();
            assert!(!remembered.adapter_power[&study]);
            assert!(remembered.connected_device_keys.is_empty());

            for method in ["Disconnect", "Powered"] {
                world.radio.held.answer(&format!("before {method}"));
                world.is_held(method).await;
            }
            let before = daemon.ended().await;
            let answer = off.answer().await.unwrap();
            assert_eq!(answer, Err(Refused::Unknown(UNCONFIRMED)));
            drop(other);
            world.nothing_is_left(&before).await;
            world.radio.held.release();

            assert_eq!(world.remembered(), remembered);
            assert!(!is_on_after_the_next_start(&world, &study).await);
        },
    );
}

/// BlueZ refuses to switch an adapter off, and then does not say what it has. The caller
/// was told that it did not happen, and the next daemon does not do it either.
#[test]
fn a_refused_request_is_not_carried_out_by_the_next_start() {
    alone(
        "a_refused_request_is_not_carried_out_by_the_next_start",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            let study = daemon.study();
            ask::<Power>(&mut daemon.caller, &switch(&study, true)).await;
            let remembered = world.remembered();
            assert!(remembered.adapter_power[&study]);

            world.radio.held.refuse("Powered");
            world.radio.held.hold("before Powered");
            let off = switch(&study, false);
            let mut off = daemon.caller.ask::<Power>(&off).await.unwrap();
            world.is_held("before Powered").await;
            world.radio.held.hold("Modalias");
            world.radio.held.answer("before Powered");
            let refused = timeout(SOON, off.answer()).await.expect("no answer");
            let refused = refused.unwrap().unwrap_err();
            assert!(!matches!(refused, Refused::Unknown(_)), "{refused:?}");
            world.radio.held.refuse_nothing();
            world.radio.held.release();
            daemon.stop(&world).await;

            assert_eq!(world.remembered(), remembered);
            assert!(is_on_after_the_next_start(&world, &study).await);
        },
    );
}

/// BlueZ has come back, and the daemon gives the first adapter its power again when it is
/// told to stop. The second one is not touched any more.
#[test]
fn a_recovery_does_not_go_on_while_the_daemon_stops() {
    alone(
        "a_recovery_does_not_go_on_while_the_daemon_stops",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            let on = switch(&daemon.study(), true);
            ask::<Power>(&mut daemon.caller, &on).await;
            assert_eq!(world.remembered().adapter_power.len(), 2);
            daemon.sends_a_file(&world).await;

            let before = world.done("Powered");
            world.radio.held.hold("Powered");
            world.bluez.release_name("org.bluez").await.unwrap();
            world.bluez.request_name("org.bluez").await.unwrap();
            world.is_held("Powered").await;
            daemon
                .stop_while(&world, async || {
                    world.radio.held.answer("Powered");
                    sleep(Duration::from_millis(300)).await;
                })
                .await;
            assert_eq!(world.done("Powered"), before + 1);
        },
    );
}

/// The same with a connection that somebody has asked for, and that needs the power of the
/// adapter first. The end of its caller alone would end it too: that it ends at once is shown
/// by `an_operation_ends_as_soon_as_the_daemon_begins_to_stop` in the library.
#[test]
fn an_operation_does_not_go_on_while_the_daemon_stops() {
    alone(
        "an_operation_does_not_go_on_while_the_daemon_stops",
        async |world| {
            *world.radio.connects.lock().unwrap() = bluez::Connects::Well;
            let mut daemon = Daemon::start(&world).await;
            daemon.sends_a_file(&world).await;
            let off = switch(&daemon.study(), false);
            ask::<Power>(&mut daemon.caller, &off).await;

            world.radio.held.hold("Powered");
            let connection = daemon.with_the_lantern(DeviceOperation::CONNECT);
            ask::<OperateDevice>(&mut daemon.caller, &connection).await;
            world.is_held("Powered").await;
            daemon
                .stop_while(&world, async || {
                    world.radio.held.answer("Powered");
                    sleep(Duration::from_millis(300)).await;
                })
                .await;
            assert_eq!(world.done("Connect"), 0);
        },
    );
}

/// The same with a connection that the daemon wants back by itself, a second after its
/// start.
#[test]
fn a_connection_does_not_come_back_while_the_daemon_stops() {
    alone(
        "a_connection_does_not_come_back_while_the_daemon_stops",
        async |world| {
            *world.radio.connects.lock().unwrap() = bluez::Connects::Well;
            let mut daemon = Daemon::start(&world).await;
            daemon.connects_the_lantern(&world).await;
            daemon.stop(&world).await;

            let mut daemon = Daemon::start(&world).await;
            daemon.sends_a_file(&world).await;
            sleep(Duration::from_millis(600)).await;
            daemon
                .stop_while(&world, async || {
                    let before = world.done("Connect");
                    sleep(Duration::from_millis(700)).await;
                    assert_eq!(world.done("Connect"), before);
                })
                .await;
        },
    );
}

/// The journal keeps what is in the log, and the devices and files are the person's. The
/// end of every other test looks at its log in the same way.
#[test]
fn the_log_does_not_say_whose_device_it_is() {
    alone("the_log_does_not_say_whose_device_it_is", async |world| {
        *world.radio.connects.lock().unwrap() = bluez::Connects::Well;
        let mut daemon = Daemon::start(&world).await;
        daemon.sends_a_file(&world).await;
        let offer = world.offers_a_file();
        daemon.connects_the_lantern(&world).await;
        until("a word about the connection", async || {
            let log = world.log.0.lock().unwrap();
            String::from_utf8_lossy(&log).contains("device connection changed")
        })
        .await;
        daemon.stop(&world).await;
        assert!(offer.await.unwrap().is_err());
    });
}

/// A device offers a file, and nobody has answered when the daemon stops. The place that
/// was kept for the file is free again, and the question has ended by itself.
#[test]
fn an_offered_file_leaves_nothing_at_a_stop() {
    alone("an_offered_file_leaves_nothing_at_a_stop", async |world| {
        let daemon = Daemon::start(&world).await;
        let offer = world.offers_a_file();
        until("the place for the file", async || world.downloads() == 1).await;
        daemon.stop(&world).await;
        assert_eq!(world.downloads(), 0);
        let answer = timeout(SOON, offer).await.expect("no end of the offer");
        assert!(answer.unwrap().is_err(), "it was accepted");
    });
}

/// BlueZ goes away and comes back. Whoever watches is told both, and the daemon stays.
#[test]
fn whoever_watches_hears_that_bluez_goes_and_comes() {
    alone(
        "whoever_watches_hears_that_bluez_goes_and_comes",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            let mut watched = daemon.caller.watch::<Changed>(&()).await.unwrap();
            for _ in 0..2 {
                watched
                    .until(|it| matches!(it.seen, Seen::There(_)))
                    .await
                    .unwrap();
                world.bluez.release_name("org.bluez").await.unwrap();
                watched.until(|it| it.seen == Seen::Away).await.unwrap();
                world.bluez.request_name("org.bluez").await.unwrap();
            }
            // To stop in the middle of a beginning is another story.
            watched
                .until(|it| matches!(it.seen, Seen::There(_)))
                .await
                .unwrap();
            daemon.stop(&world).await;
        },
    );
}
