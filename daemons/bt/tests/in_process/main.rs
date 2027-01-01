//! The daemon as a library call: no binary, no signal. Each test runs itself again as a
//! child with nothing of the host in its environment, because the buses are found through
//! the environment, which belongs to the whole process. BlueZ and obexd are made up, on a
//! private bus; there is no PipeWire.
use std::time::Duration;

use bt_api::{
    BUS_NAME, ClientMessage,
    methods::{GetObex, GetRequests, OperateDevice, Power, Scan, SendFile, UpdateAdapter},
    params::{
        AdapterChanges, AdapterUpdate, DeviceOperation, DeviceOperationParams, Param, ScanParams,
        SetPowered,
    },
};
use bt_daemon::RadioSwitch;
use serde_json::json;
use tokio::{
    sync::oneshot,
    time::{sleep, timeout},
};
use zbus::fdo::RequestNameFlags;

#[allow(dead_code)]
#[path = "../wire_text/bluez.rs"]
mod bluez;
#[allow(dead_code)]
#[path = "../wire_text/obexd.rs"]
mod obexd;
#[allow(dead_code)]
#[path = "../../src/test_bus.rs"]
mod test_bus;

mod known_bugs;
mod profiles;
mod world;

use world::{Daemon, Door, SOON, alone, alone_behind_a_door, ask, end_of, run, tell, until};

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

/// Somebody else has the name on the bus. The daemon ends with an error, and leaves as
/// little behind as after a stop. It has not even begun to watch PipeWire: what would hold
/// a thread there does not depend on how fast that ends.
#[test]
fn a_start_that_fails_leaves_nothing() {
    alone("a_start_that_fails_leaves_nothing", async |world| {
        let guests = world.silent_pipewire();
        let baseline = world.baseline().await;
        // For good: by default a name goes to the next who asks for it.
        let keep = RequestNameFlags::DO_NOT_QUEUE;
        let taken = world.stranger.request_name_with_flags(BUS_NAME, keep);
        taken.await.unwrap();
        for _ in 0..3 {
            let failed = run(world.config.clone(), std::future::pending());
            let error = format!("{:#}", end_of(failed).await.unwrap_err());
            assert!(error.contains("start bt-daemon D-Bus service"), "{error}");
            world.nothing_is_left_of_a_start(&baseline).await;
        }
        // They come in one after the other: before this one there was nobody.
        let first = world.enters_pipewire().await;
        until("the guest", async || guests.borrow().ever > 0).await;
        assert_eq!(guests.borrow().ever, 1);
        drop(first);
        world.stranger.release_name(BUS_NAME).await.unwrap();
        Daemon::start(&world).await.stop(&world).await;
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
        assert!(error.contains("start bt-daemon D-Bus service"), "{error}");
        world.nothing_is_left_of_a_start(&baseline).await;
    });
}

/// The session bus goes away. Nobody can reach the daemon there again, nor would it get its
/// name back: it ends with an error, and whoever started it starts it again.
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
        let receives = async |caller: &mut _| {
            let snapshot = ask::<GetObex>(caller, &json!({})).await.unwrap();
            snapshot.incoming_authorization
        };
        assert!(!receives(&mut daemon.caller).await);
        world.desk.held.release();
        until("the registration", async || {
            receives(&mut daemon.caller).await
        })
        .await;
        // It was asked once: a second time obexd refuses.
        let answered = world.desk.held.answered.lock().unwrap().clone();
        let registered = answered.iter().filter(|it| *it == "RegisterAgent");
        assert_eq!(registered.count(), 1);
        daemon.stop(&world).await;
    });
}

/// A call is still being answered when the daemon stops: obexd has not yet made the
/// session that `obex.send` asked for, and makes it during the stop. Nothing may go out
/// then that nobody watches.
#[test]
fn a_file_is_not_sent_after_the_daemon_has_stopped() {
    alone(
        "a_file_is_not_sent_after_the_daemon_has_stopped",
        async |world| {
            let daemon = Daemon::start(&world).await;
            world.desk.held.hold("CreateSession");
            let reply = world.ask_on_the_bus::<SendFile>(&daemon.a_file(&world));
            world.is_held("CreateSession").await;
            world.desk.held.answer_later("CreateSession");
            daemon.stop(&world).await;
            let reply = timeout(SOON, reply).await.expect("no end of the call");
            assert!(reply.unwrap().is_err(), "it was answered");
            sleep(Duration::from_millis(500)).await;
            assert_eq!(world.asked(), ["CreateSession"]);
        },
    );
}

/// The same for a caller on the socket. What it asked for goes on without it when its
/// connection ends, but not when the daemon does.
#[test]
fn a_file_of_the_socket_is_not_sent_after_the_daemon_has_stopped() {
    alone(
        "a_file_of_the_socket_is_not_sent_after_the_daemon_has_stopped",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            world.desk.held.hold("CreateSession");
            let file = daemon.a_file(&world);
            let request = ClientMessage::call::<SendFile>("2", &file, None).unwrap();
            tell(&mut daemon.caller, &request).await;
            world.is_held("CreateSession").await;
            world.desk.held.answer_later("CreateSession");
            daemon.stop(&world).await;
            sleep(Duration::from_millis(500)).await;
            assert_eq!(world.asked(), ["CreateSession"]);
        },
    );
}

/// A file is on its way when the daemon stops. obexd is told, and its session removed. The
/// caller is on the bus: the files of the socket are cancelled when that closes.
#[test]
fn a_file_on_its_way_is_cancelled_at_a_stop() {
    alone("a_file_on_its_way_is_cancelled_at_a_stop", async |world| {
        let daemon = Daemon::start(&world).await;
        let sent = world.ask_on_the_bus::<SendFile>(&daemon.a_file(&world));
        assert!(sent.await.unwrap().unwrap().contains(r#""ok":true"#));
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
        let daemon = Daemon::start(&world).await;
        let search = ScanParams::Start {
            adapter_key: Some(daemon.study()),
            timeout_ms: 60_000,
        };
        let reply = world.ask_on_the_bus::<Scan>(&search).await.unwrap();
        assert!(reply.unwrap().contains(r#""ok":true"#));
        world.radio.held.hold("StopDiscovery");
        world.radio.held.answer_later("StopDiscovery");
        daemon.stop(&world).await;
        let answered = world.radio.held.answered.lock().unwrap().clone();
        assert!(answered.iter().any(|it| it == "StopDiscovery"));
    });
}

/// The same if the caller has ended the search, and BlueZ has not yet said so.
#[test]
fn a_search_that_was_just_ended_has_ended_too() {
    alone(
        "a_search_that_was_just_ended_has_ended_too",
        async |world| {
            let mut daemon = Daemon::start(&world).await;
            let search = ScanParams::Start {
                adapter_key: Some(daemon.study()),
                timeout_ms: 60_000,
            };
            ask::<Scan>(&mut daemon.caller, &search).await.unwrap();
            world.radio.held.hold("StopDiscovery");
            let end = ScanParams::Stop { request_id: None };
            ask::<Scan>(&mut daemon.caller, &end).await.unwrap();
            world.is_held("StopDiscovery").await;
            world.radio.held.answer_later("StopDiscovery");
            daemon.stop(&world).await;
        },
    );
}

/// The daemon stops, and BlueZ is slow with what a caller on the socket leaves behind. By
/// then nobody on the bus is answered any more, and the caller does not hold up the stop.
#[test]
fn a_daemon_that_stops_answers_nobody() {
    alone("a_daemon_that_stops_answers_nobody", async |world| {
        let baseline = world.baseline().await;
        let mut daemon = Daemon::start(&world).await;
        let search = ScanParams::Start {
            adapter_key: Some(daemon.study()),
            timeout_ms: 60_000,
        };
        ask::<Scan>(&mut daemon.caller, &search).await.unwrap();
        world.radio.held.hold("Modalias");
        daemon.stop.send(()).unwrap();
        until("a refusal", async || {
            let reply = world.ask_on_the_bus::<GetRequests>(&json!({}));
            reply.await.unwrap().is_err()
        })
        .await;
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
            let daemon = Daemon::start(&world).await;
            world.radio.held.hold("StartDiscovery");
            let search = ScanParams::Start {
                adapter_key: Some(daemon.study()),
                timeout_ms: 60_000,
            };
            let reply = world.ask_on_the_bus::<Scan>(&search);
            world.is_held("StartDiscovery").await;
            daemon.stop(&world).await;
            assert!(reply.await.unwrap().is_err(), "it was answered");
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
            let search = ScanParams::Start {
                adapter_key: Some(daemon.study()),
                timeout_ms: 60_000,
            };
            ask::<Scan>(&mut daemon.caller, &search).await.unwrap();
            let request = ClientMessage::call::<UpdateAdapter>("2", &first, None).unwrap();
            tell(&mut daemon.caller, &request).await;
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
            assert_eq!(reply.unwrap().snapshot.unwrap().adapters[0].alias, "Cellar");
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
            let sent = world.ask_on_the_bus::<SendFile>(&daemon.a_file(&world));
            assert!(sent.await.unwrap().unwrap().contains(r#""ok":true"#));
            // The farewell to obexd takes its time.
            for method in ["Alias", "Cancel"] {
                world.radio.held.hold(method);
            }
            let request = ClientMessage::call::<UpdateAdapter>("2", &patch, None).unwrap();
            tell(&mut daemon.caller, &request).await;
            world.is_held("Alias").await;
            world.radio.held.answer_later("Alias");
            daemon.stop(&world).await;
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
        until("the prompt", async || {
            let asked = ask::<GetRequests>(&mut daemon.caller, &json!({})).await;
            asked.unwrap().pairing.active.len() == 1
        })
        .await;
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
            let search = ScanParams::Start {
                adapter_key: Some(daemon.study()),
                timeout_ms: 60_000,
            };
            ask::<Scan>(&mut daemon.caller, &search).await.unwrap();
            world.radio.held.hold("Modalias");
            daemon.stop.send(()).unwrap();
            until("a refusal", async || {
                let reply = world.ask_on_the_bus::<GetRequests>(&json!({}));
                reply.await.unwrap().is_err()
            })
            .await;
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

/// Whatever the daemon does for others is in progress at once when it stops: subscriptions
/// on both ways in, a search, a connection, a prompt, an offered file, a file on its way,
/// and one whose cancellation obexd has not confirmed.
#[test]
fn a_stop_in_the_middle_of_everything_leaves_nothing() {
    alone(
        "a_stop_in_the_middle_of_everything_leaves_nothing",
        async |world| {
            for _ in 0..2 {
                let mut daemon = Daemon::start(&world).await;
                let file = daemon.a_file(&world);
                let search = ScanParams::Start {
                    adapter_key: Some(daemon.study()),
                    timeout_ms: 60_000,
                };
                let connection = DeviceOperationParams {
                    key: daemon.lantern(),
                    operation: DeviceOperation::Connect {
                        power_on: Param::default(),
                        trust: Param::default(),
                        wait_for_services: Param::default(),
                    },
                };
                let subscriber = daemon.subscriber(&world).await;
                let caller = &mut daemon.caller;
                ask::<Scan>(caller, &search).await.unwrap();
                ask::<OperateDevice>(caller, &connection).await.unwrap();
                let sent = ask::<SendFile>(caller, &file).await.unwrap();
                ask::<SendFile>(caller, &file).await.unwrap();
                let prompt = world.asks_to_confirm();
                let offer = world.offers_a_file();
                until("everything", async || {
                    let now = ask::<GetRequests>(caller, &json!({})).await.unwrap();
                    let connecting = now
                        .operations
                        .active
                        .iter()
                        .any(|it| it.stage == "connecting");
                    let (scans, prompts) = (now.scans.active.len(), now.pairing.active.len());
                    connecting && (scans, prompts, world.downloads()) == (1, 1, 1)
                })
                .await;
                world.radio.held.hold("Cancel");
                let request = json!({"op": "cancel", "id": "c", "request_id": sent.request_id});
                tell(caller, &request).await;
                world.is_held("Cancel").await;

                let before = daemon.ended().await;
                drop(subscriber);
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
                ask::<Power>(&mut daemon.caller, &all).await.unwrap();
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

/// BlueZ has switched an adapter off and ended a connection, and not yet said so when the
/// daemon stops. The next daemon does not bring back what the caller wanted gone.
#[test]
fn what_was_asked_before_a_stop_is_not_undone_by_the_next_start() {
    alone(
        "what_was_asked_before_a_stop_is_not_undone_by_the_next_start",
        async |world| {
            *world.radio.connects.lock().unwrap() = bluez::Connects::Well;
            let mut daemon = Daemon::start(&world).await;
            let (study, lantern) = (daemon.study(), daemon.lantern());
            let switch = |powered| SetPowered {
                adapter_key: Some(study.clone()),
                powered,
            };

            daemon.connects_the_lantern(&world).await;
            assert_eq!(world.remembered()["adapter_power"][&study], true);

            for method in ["Disconnect", "Powered"] {
                world.radio.held.hold(method);
            }
            let end = DeviceOperationParams {
                key: lantern,
                operation: DeviceOperation::Disconnect {},
            };
            ask::<OperateDevice>(&mut daemon.caller, &end)
                .await
                .unwrap();
            let request = ClientMessage::call::<Power>("2", &switch(false), None).unwrap();
            tell(&mut daemon.caller, &request).await;
            for method in ["Disconnect", "Powered"] {
                world.is_held(method).await;
            }
            daemon.stop(&world).await;
            world.radio.held.release();

            assert_eq!(world.remembered()["connected_device_keys"], json!([]));
            let next = Daemon::start(&world).await;
            let adapters = &mut next.snapshot.adapters.iter();
            assert!(!adapters.find(|it| it.key == study).unwrap().powered);
            next.stop(&world).await;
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
            let (study, lantern) = (daemon.study(), daemon.lantern());
            daemon.connects_the_lantern(&world).await;

            for method in ["Disconnect", "Powered"] {
                world.radio.held.hold(method);
            }
            for method in ["before Disconnect", "before Powered"] {
                world.radio.held.hold(method);
            }
            let end = DeviceOperationParams {
                key: lantern.clone(),
                operation: DeviceOperation::Disconnect {},
            };
            ask::<OperateDevice>(&mut daemon.caller, &end)
                .await
                .unwrap();
            let switch = |key: &str, powered| SetPowered {
                adapter_key: Some(key.into()),
                powered,
            };
            let off = world.ask_on_the_bus::<Power>(&switch(&study, false));
            for method in ["before Disconnect", "before Powered"] {
                world.is_held(method).await;
            }
            let nowhere = world.ask_on_the_bus::<Power>(&switch("nowhere", true));
            let refused = nowhere.await.unwrap().unwrap();
            assert!(refused.contains(r#""ok":false"#), "{refused}");
            let remembered = world.remembered();
            let power = &remembered["adapter_power"][&study];
            let kept = json!([power, remembered["connected_device_keys"]]);
            assert_eq!(kept, json!([false, []]));

            for method in ["Disconnect", "Powered"] {
                world.radio.held.answer(&format!("before {method}"));
                world.is_held(method).await;
            }
            daemon.stop(&world).await;
            world.radio.held.release();
            assert!(off.await.unwrap().is_err());

            assert_eq!(world.remembered(), remembered);
            let next = Daemon::start(&world).await;
            let adapters = &mut next.snapshot.adapters.iter();
            assert!(!adapters.find(|it| it.key == study).unwrap().powered);
            next.stop(&world).await;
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
            let switch = |powered| SetPowered {
                adapter_key: Some(study.clone()),
                powered,
            };
            ask::<Power>(&mut daemon.caller, &switch(true))
                .await
                .unwrap();
            let remembered = world.remembered();
            assert_eq!(remembered["adapter_power"][&study], true);

            world.radio.held.refuse("Powered");
            world.radio.held.hold("before Powered");
            let off = world.ask_on_the_bus::<Power>(&switch(false));
            world.is_held("before Powered").await;
            world.radio.held.hold("Modalias");
            world.radio.held.answer("before Powered");
            let refused = timeout(SOON, off).await.expect("no answer");
            let refused = refused.unwrap().unwrap();
            assert!(refused.contains(r#""ok":false"#), "{refused}");
            world.radio.held.refuse_nothing();
            world.radio.held.release();
            daemon.stop(&world).await;

            assert_eq!(world.remembered(), remembered);
            let next = Daemon::start(&world).await;
            let adapters = &mut next.snapshot.adapters.iter();
            assert!(adapters.find(|it| it.key == study).unwrap().powered);
            next.stop(&world).await;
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
            let on = SetPowered {
                adapter_key: Some(daemon.study()),
                powered: true,
            };
            ask::<Power>(&mut daemon.caller, &on).await.unwrap();
            let remembered = world.remembered();
            assert_eq!(remembered["adapter_power"].as_object().unwrap().len(), 2);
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

/// The same with a connection that somebody on the bus has asked for, and that needs the
/// power of the adapter first. The loss of the bus alone would end it too: that it ends at
/// once is shown by `an_operation_ends_as_soon_as_the_daemon_begins_to_stop` in the library.
#[test]
fn an_operation_does_not_go_on_while_the_daemon_stops() {
    alone(
        "an_operation_does_not_go_on_while_the_daemon_stops",
        async |world| {
            *world.radio.connects.lock().unwrap() = bluez::Connects::Well;
            let mut daemon = Daemon::start(&world).await;
            daemon.sends_a_file(&world).await;
            let off = SetPowered {
                adapter_key: Some(daemon.study()),
                powered: false,
            };
            ask::<Power>(&mut daemon.caller, &off).await.unwrap();

            world.radio.held.hold("Powered");
            let asked = world.ask_on_the_bus::<OperateDevice>(&daemon.a_connection());
            assert!(asked.await.unwrap().unwrap().contains(r#""ok":true"#));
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
