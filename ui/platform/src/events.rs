//! From work in the background to GPUI's thread.
//!
//! Everything asynchronous in the shell runs on GPUI's own executors: sockets
//! through `async-net` and `async-io`, which GPUI's Linux layer uses itself, and
//! D-Bus through zbus with its own small runtime. There is no tokio in the
//! shell; `ui/gallery/tests/no_tokio.rs` checks it.

use std::future::Future;

use futures::StreamExt as _;
use futures::channel::mpsc::{Sender, channel};
use gpui::{App, Task};

/// Runs `source` in the background and gives each message it sends to `each`, on
/// GPUI's thread and in order. About `waiting` messages queue up; then the source
/// waits, so a flood cannot fill the memory.
///
/// Dropping the task stops the source. Keep it as long as the messages matter.
pub fn listen<M: Send + 'static, F: Future<Output = ()> + Send + 'static>(
    cx: &App,
    waiting: usize,
    source: impl FnOnce(Sender<M>) -> F,
    mut each: impl FnMut(M, &mut App) + 'static,
) -> Task<()> {
    let (sender, mut messages) = channel(waiting);
    let source = cx.background_executor().spawn(source(sender));
    cx.spawn(async move |cx| {
        while let Some(message) = messages.next().await {
            cx.update(|cx| each(message, cx));
        }
        source.await;
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use futures::SinkExt as _;
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    async fn messages_arrive_in_order(cx: &mut TestAppContext) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let heard = seen.clone();
        let source = async |mut sender: Sender<u32>| {
            for number in 0..100 {
                sender.send(number).await.unwrap();
            }
        };
        cx.update(|cx| listen(cx, 2, source, move |it, _| heard.borrow_mut().push(it)))
            .await;
        assert_eq!(*seen.borrow(), (0..100).collect::<Vec<_>>());
    }

    #[gpui::test]
    fn dropping_the_task_stops_the_source(cx: &mut TestAppContext) {
        let alive = std::sync::Arc::new(());
        let held = alive.clone();
        let source = async move |_: Sender<()>| {
            let _held = held;
            std::future::pending::<()>().await;
        };
        let task = cx.update(|cx| listen(cx, 1, source, |(), _| {}));
        cx.run_until_parked();
        assert_eq!(std::sync::Arc::strong_count(&alive), 2);
        drop(task);
        cx.run_until_parked();
        assert_eq!(std::sync::Arc::strong_count(&alive), 1);
    }
}
