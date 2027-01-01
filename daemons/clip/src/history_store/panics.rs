//! What is said of a panic on the threads that work on the history. The message of one may quote
//! what was being worked on, which is the content of somebody's clipboard. So only where it
//! happened is told, and a message only if it is a part of the program.
use std::{
    any::Any,
    cell::RefCell,
    panic::{Location, set_hook, take_hook},
    sync::Once,
    thread,
};

/// The names of these threads begin with this.
const THREADS: &str = "clipboard-";

thread_local! {
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// From now on. The other threads panic as before.
pub(super) fn keep_quiet() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let others = take_hook();
        set_hook(Box::new(move |panic| {
            let thread = thread::current();
            let Some(name) = thread.name().filter(|it| it.starts_with(THREADS)) else {
                return others(panic);
            };
            let said = describe(panic.payload(), panic.location());
            eprintln!("The thread {name} panicked: {said}");
            LAST.set(Some(said));
        }));
    });
}

/// The last panic of this thread, which had this payload.
pub(super) fn said(payload: &(dyn Any + Send)) -> String {
    LAST.take().unwrap_or_else(|| describe(payload, None))
}

fn describe(payload: &(dyn Any + Send), location: Option<&Location<'_>>) -> String {
    let at = location.map_or_else(
        || "at an unknown place".into(),
        |it| {
            // The whole path is that of the computer where this was built.
            let mut parts: Vec<_> = it.file().rsplit('/').take(3).collect();
            parts.reverse();
            format!("at {}:{}", parts.join("/"), it.line())
        },
    );
    match payload.downcast_ref::<&'static str>() {
        Some(message) => {
            let message: String = message.chars().take(200).collect();
            format!("{message}, {at}")
        }
        None => at,
    }
}
