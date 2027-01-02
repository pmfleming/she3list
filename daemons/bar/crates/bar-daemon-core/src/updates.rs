//! A click on the notification of an update. Everything else about updates is asked at the
//! socket of the update daemon.
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result};
use shelllist_daemon_core::{BlockingCaller, api::Daemon as _};
use update_api::{UpdateDaemon, params::OpenParams, session::Open};

/// Asks the update daemon to show this run, or what is pending when `run_id` is empty.
pub(crate) async fn open(run_id: &str, token: Option<String>) -> Result<()> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is required")?;
    let socket = Path::new(&runtime).join(format!("{}.sock", UpdateDaemon::SOCKET));
    open_at(socket, run_id, token).await
}

async fn open_at(socket: PathBuf, run_id: &str, token: Option<String>) -> Result<()> {
    // More than the 5 seconds that the launcher has.
    const PATIENCE: Duration = Duration::from_secs(6);
    let params = OpenParams {
        run_id: (!run_id.is_empty()).then(|| run_id.into()),
        activation_token: token,
    };
    let asking = move || {
        let mut updates = BlockingCaller::connect(UpdateDaemon, &socket, PATIENCE)?;
        anyhow::Ok(updates.call::<Open>(&params, PATIENCE)?)
    };
    let asked = tokio::task::spawn_blocking(asking).await?;
    asked.context("The updates are not shown")
}

#[cfg(test)]
mod tests {
    use super::*;
    use shelllist_daemon_core::{
        CannotConnect,
        api::Call as _,
        blocking_caller::NoAnswer,
        socket::{Body, Never, Opening, Refused},
    };
    use shelllist_daemon_tokio::frames::{
        Asker, Caller, FrameLimits, FrameListener, FrameService, ServedMethod, ServedStream,
        Watched,
    };
    use std::sync::{Arc, Mutex};

    /// An update daemon that only opens, and not without a token.
    #[derive(Default)]
    struct Updates(Mutex<Vec<OpenParams>>);

    impl FrameService for Updates {
        const OPENING: Opening = UpdateDaemon::OPENING;

        fn method(&self, method: u16) -> Option<ServedMethod> {
            (method == Open::NUMBER).then(|| ServedMethod::new(Open::NAME, None, None))
        }
        fn stream(&self, _: u16) -> Option<ServedStream> {
            None
        }
        async fn call(&self, _: Asker, _: u16, parameters: Body) -> Body {
            let asked = Open::read_params(&parameters).unwrap();
            let answer = match asked.activation_token {
                Some(_) => Ok(()),
                None => Err(Refused::Failed { ticket: 7 }),
            };
            self.0.lock().unwrap().push(asked);
            Open::write_answer(&answer).unwrap()
        }
        async fn watch(&self, _: &Caller, _: u16, _: &Body) -> Result<Watched, Body> {
            unreachable!()
        }
        async fn gone(&self, _: &Caller) {}
    }

    #[tokio::test]
    async fn a_click_asks_the_update_daemon_for_its_run_or_for_what_is_pending() {
        // Not in `TMPDIR`: the path of a socket may have 107 bytes only.
        let runtime = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let socket = runtime.path().join("update-daemon.sock");
        let error = open_at(socket.clone(), "", None).await.unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&CannotConnect::NotRunning));

        let listener = FrameListener::bind(runtime.path(), UpdateDaemon::SOCKET);
        let listener = listener.await.unwrap();
        let updates = Arc::new(Updates::default());
        let never = std::future::pending();
        let serving = listener.serve(Arc::clone(&updates), FrameLimits::default(), never);
        let serving = tokio::spawn(serving);
        let token = || Some("token".to_owned());
        open_at(socket.clone(), "run-1", token()).await.unwrap();
        open_at(socket.clone(), "", token()).await.unwrap();
        let error = open_at(socket, "run-2", None).await.unwrap_err();
        let refused = NoAnswer::<Never>::Refused(Refused::Failed { ticket: 7 });
        assert_eq!(error.downcast_ref(), Some(&refused));
        let asked = updates.0.lock().unwrap().clone();
        let asked: Vec<_> = asked.iter().map(|it| it.run_id.as_deref()).collect();
        assert_eq!(asked, [Some("run-1"), None, Some("run-2")]);
        serving.abort();
    }
}
