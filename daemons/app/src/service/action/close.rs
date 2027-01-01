//! Close dispatch and observation are different outcomes. Observe the captured
//! compositor identities, never the client's filtered/paginated application list.
use crate::{
    hyprland::{self, Client, Snapshot},
    model::{CloseObservation, CloseStatus},
};
use std::{collections::HashSet, future::Future, time::Duration};

pub(super) trait Backend {
    async fn close(&self, address: &str) -> anyhow::Result<()>;
    async fn windows(&self) -> Snapshot;
}
pub(super) struct Compositor;
impl Backend for Compositor {
    async fn close(&self, address: &str) -> anyhow::Result<()> {
        hyprland::close(address).await
    }
    async fn windows(&self) -> Snapshot {
        Snapshot::load().await
    }
}

pub(super) async fn observe<F: Future<Output = ()>>(
    backend: &impl Backend,
    targets: &[&Client],
    mut publish: impl FnMut(CloseObservation) -> F,
    budget: Duration,
) -> CloseObservation {
    let mut result = CloseObservation {
        targeted_window_ids: targets
            .iter()
            .map(|v| hyprland::window_id(&v.address))
            .collect(),
        dispatched_window_ids: Vec::new(),
        remaining_window_ids: Vec::new(),
        status: CloseStatus::Dispatching,
        dispatch_error: None,
    };
    result.remaining_window_ids = result.targeted_window_ids.clone();
    // Admission/dispatch state is recoverable even if cancellation interrupts IPC.
    publish(result.clone()).await;
    for target in targets {
        if let Err(error) = backend.close(&target.address).await {
            result.dispatch_error = Some(error.to_string());
            break;
        }
        result
            .dispatched_window_ids
            .push(hyprland::window_id(&target.address));
        publish(result.clone()).await;
    }
    result.status = CloseStatus::Observing;
    publish(result.clone()).await;
    result.status = wait_for_close(backend, targets, &mut result, &mut publish, budget).await;
    result
}

async fn wait_for_close<F: Future<Output = ()>>(
    backend: &impl Backend,
    targets: &[&Client],
    result: &mut CloseObservation,
    publish: &mut impl FnMut(CloseObservation) -> F,
    budget: Duration,
) -> CloseStatus {
    let deadline = tokio::time::Instant::now() + budget;
    loop {
        let snapshot = backend.windows().await;
        if !snapshot.available {
            return CloseStatus::Unknown;
        }
        result.remaining_window_ids = remaining_windows(targets, &snapshot);
        if result.remaining_window_ids.is_empty() {
            return CloseStatus::Closed;
        }
        if tokio::time::Instant::now() >= deadline {
            return CloseStatus::StillOpen;
        }
        publish(result.clone()).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn remaining_windows(targets: &[&Client], snapshot: &Snapshot) -> Vec<String> {
    let live = snapshot
        .clients
        .iter()
        .map(|window| (window.address.as_str(), window.pid))
        .collect::<HashSet<_>>();
    targets
        .iter()
        .filter(|target| live.contains(&(target.address.as_str(), target.pid)))
        .map(|v| hyprland::window_id(&v.address))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Backend, Client, CloseStatus, Duration, Snapshot, observe};
    struct Fake {
        remaining: Vec<Client>,
        available: bool,
        fail: bool,
    }
    impl Backend for Fake {
        async fn close(&self, _: &str) -> anyhow::Result<()> {
            anyhow::ensure!(!self.fail, "IPC rejected");
            Ok(())
        }
        async fn windows(&self) -> Snapshot {
            Snapshot {
                available: self.available,
                clients: self.remaining.clone(),
                ..Default::default()
            }
        }
    }
    fn window(address: &str, pid: u32) -> Client {
        Client {
            address: address.into(),
            pid,
            ..Default::default()
        }
    }
    #[tokio::test]
    async fn observes_only_captured_targets_and_never_confuses_unavailable_with_closed() {
        let targets = [window("0xabc", 1), window("0xdef", 2)];
        for (remaining, available, fail, expected, remaining_ids) in [
            (
                vec![window("0xaaa", 2)],
                true,
                false,
                CloseStatus::Closed,
                vec![],
            ),
            (
                vec![window("0xabc", 2)],
                true,
                false,
                CloseStatus::Closed,
                vec![],
            ),
            (
                vec![window("0xdef", 2), window("0xdef", 2)],
                true,
                false,
                CloseStatus::StillOpen,
                vec!["window-def"],
            ),
            (
                targets.to_vec(),
                true,
                false,
                CloseStatus::StillOpen,
                vec!["window-abc", "window-def"],
            ),
            (
                vec![],
                false,
                false,
                CloseStatus::Unknown,
                vec!["window-abc", "window-def"],
            ),
            (
                targets.to_vec(),
                true,
                true,
                CloseStatus::StillOpen,
                vec!["window-abc", "window-def"],
            ),
        ] {
            let result = observe(
                &Fake {
                    remaining,
                    available,
                    fail,
                },
                &targets.iter().collect::<Vec<_>>(),
                |_| async {},
                Duration::ZERO,
            )
            .await;
            assert_eq!(result.status, expected);
            assert_eq!(result.targeted_window_ids, ["window-abc", "window-def"]);
            assert_eq!(result.remaining_window_ids, remaining_ids);
            assert_eq!(result.dispatch_error.is_some(), fail);
            assert_eq!(result.dispatched_window_ids.is_empty(), fail);
        }
    }
}
