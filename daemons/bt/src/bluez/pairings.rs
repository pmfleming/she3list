//! The pairings that BlueZ is busy with.
//!
//! Each has a task of its own. So one that is given up is not only told to end: the task waits
//! until BlueZ has answered, and nothing else is begun with the device before that.
use std::{
    collections::HashMap,
    pin::{Pin, pin},
    sync::Mutex,
    time::Duration,
};

use anyhow::Result;
use bt_api::refusals::Trouble;
use shelllist_daemon_tokio::{TaskGroup, frames::say};
use tokio::{
    sync::{oneshot, watch},
    time::timeout,
};

use super::{BluezDevice, bluez_result, snapshot::objects::path_of_device};

/// A person has to answer, and the prompt of that waits for a minute.
const LIMIT: Duration = Duration::from_secs(75);
/// How long BlueZ may take to end a pairing that is given up.
const CANCEL_LIMIT: Duration = Duration::from_secs(5);
/// BlueZ may not have begun the pairing yet, and then there is nothing to cancel.
const AGAIN: Duration = Duration::from_millis(250);

/// By device. Each is closed when its task has ended.
#[derive(Default)]
pub(super) struct Pairings(Mutex<HashMap<String, watch::Receiver<()>>>);

impl Pairings {
    /// Whoever drops this gives the pairing up. Then [`Self::settled`] says when that is done.
    pub(super) async fn pair(
        &self,
        tasks: &TaskGroup,
        bus: &zbus::Connection,
        device_key: &str,
        device: BluezDevice,
    ) -> Result<()> {
        let (wanted, given_up) = oneshot::channel::<()>();
        let (running, ended) = watch::channel(());
        let (answers, answer) = oneshot::channel();
        self.running().insert(device_key.to_owned(), ended);
        let bus = bus.clone();
        tasks.spawn("bluez-pairing", async move {
            // BlueZ asks the agent of whoever wants the pairing, and that is on the connection of
            // BlueR. So it is the one to ask for it.
            let mut pairing = pin!(device.pair());
            tokio::select! {
                answer = &mut pairing => {
                    let _ = answers.send(answer);
                    return;
                }
                _ = given_up => {}
            }
            if cancelled(&bus, &device, pairing.as_mut()).await {
                return;
            }
            tracing::warn!("BlueZ did not end a pairing that was given up; leaving it");
            // The device is free. To drop `pairing` now would have BlueR cancel once more, and by
            // then that may be the next one. So it stays until BlueZ has answered it.
            drop(running);
            let _ = pairing.await;
        });
        match timeout(LIMIT, answer).await {
            Ok(Ok(answer)) => bluez_result(answer, "pair Bluetooth device"),
            Ok(Err(_)) => Err(say(Trouble::BluezAway, "the pairing was broken off")),
            Err(_) => {
                drop(wanted);
                self.settled(device_key).await;
                Err(say(Trouble::Late, "pair Bluetooth device timed out"))
            }
        }
    }

    /// Returns when BlueZ has nothing more to do with a pairing of this device, or was given
    /// enough time for it.
    pub(super) async fn settled(&self, device_key: &str) {
        let running = self.running().get(device_key).cloned();
        let Some(mut running) = running else {
            return;
        };
        while running.changed().await.is_ok() {}
        self.running().retain(|_, it| it.has_changed().is_ok());
    }

    fn running(&self) -> std::sync::MutexGuard<'_, HashMap<String, watch::Receiver<()>>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Tells BlueZ to end `pairing` until it does, and whether it did in time.
async fn cancelled(
    bus: &zbus::Connection,
    device: &BluezDevice,
    mut pairing: Pin<&mut impl Future<Output = bluer::Result<()>>>,
) -> bool {
    let path = path_of_device(device.adapter_name(), device.address());
    let ended = timeout(CANCEL_LIMIT, async {
        loop {
            let cancel = async {
                let interface = Some("org.bluez.Device1");
                let _ = bus
                    .call_method(Some("org.bluez"), &*path, interface, "CancelPairing", &())
                    .await;
                tokio::time::sleep(AGAIN).await;
            };
            // Only this says that it is over, and not the answer to the other one.
            tokio::select! {
                _ = &mut pairing => return,
                () = cancel => {}
            }
        }
    });
    ended.await.is_ok()
}
