//! Whether this daemon answers on its socket, which is when it is ready.
//!
//! A daemon does not say this by waiting for its end: some do that from their first moment, and
//! are far from ready. A listener says it, for as long as it takes connections.
use std::{sync::LazyLock, time::Duration};

use tokio::{sync::watch, time::sleep};

/// How many listeners of this process take connections.
static LISTENERS: LazyLock<watch::Sender<usize>> = LazyLock::new(watch::Sender::default);

/// A listener takes connections until this is dropped.
pub(crate) struct Serving(());

impl Serving {
    pub(crate) fn begin() -> Self {
        LISTENERS.send_modify(|count| *count += 1);
        Self(())
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        LISTENERS.send_modify(|count| *count -= 1);
    }
}

/// Waits until the daemon is ready.
pub(crate) async fn begun() {
    let _ = LISTENERS.subscribe().wait_for(|count| *count > 0).await;
}

/// Waits until the daemon has been ready for `time` without a break.
pub(crate) async fn without_a_break(time: Duration) {
    let mut listeners = LISTENERS.subscribe();
    loop {
        let _ = listeners.wait_for(|count| *count > 0).await;
        tokio::select! {
            biased;
            _ = listeners.wait_for(|count| *count == 0) => {}
            () = sleep(time) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Serving, without_a_break};
    use std::time::Duration;
    use tokio::time::{Instant, sleep};

    const CHILD: &str = "SERVING_TEST_CHILD";

    /// Each listener of the process counts, so this one is without the other tests.
    #[test]
    fn a_break_begins_the_time_anew_and_two_listeners_are_one_daemon() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "serving::tests::listeners_that_come_and_go"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// Does nothing in an ordinary run.
    #[tokio::test(start_paused = true)]
    async fn listeners_that_come_and_go() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        let second = Duration::from_secs(1);
        let begun = Instant::now();
        let listeners = async {
            sleep(10 * second).await;
            let first = Serving::begin();
            sleep(40 * second).await;
            drop(first);
            sleep(10 * second).await;
            let second_one = Serving::begin();
            sleep(40 * second).await;
            let _third = Serving::begin();
            drop(second_one);
            std::future::pending::<()>().await;
        };
        tokio::select! {
            () = without_a_break(60 * second) => {}
            () = listeners => {}
        }
        // 10 and 40, 10 without any, and then 60.
        let after = begun.elapsed();
        assert!(after >= 120 * second && after < 121 * second, "{after:?}");
    }
}
