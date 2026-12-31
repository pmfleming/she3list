//! A private JSONL socket in a temporary directory for in-process transport
//! tests; never the user's bar-daemon socket.
use serde_json::{Value, json};
use shelllist_daemon_tokio::{
    BasicCorrelation, JsonlListener, JsonlSocketConfig, LocalJsonlService,
};
use std::{os::unix::fs::PermissionsExt, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::oneshot,
    task::JoinHandle,
};

pub(super) struct TestSocket {
    root: tempfile::TempDir,
    stop: oneshot::Sender<()>,
    serving: JoinHandle<anyhow::Result<()>>,
}

impl TestSocket {
    pub(super) async fn serve<S: LocalJsonlService>(service: Arc<S>) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener =
            JsonlListener::bind(&std::fs::canonicalize(root.path()).unwrap(), "bar-daemon")
                .await
                .unwrap();
        let (stop, stopped) = oneshot::channel();
        let serving = tokio::spawn(listener.serve(
            service,
            BasicCorrelation,
            JsonlSocketConfig::default(),
            async {
                let _ = stopped.await;
            },
        ));
        Self {
            root,
            stop,
            serving,
        }
    }

    pub(super) async fn connect(&self) -> BufReader<UnixStream> {
        BufReader::new(
            UnixStream::connect(self.root.path().join("bar-daemon.sock"))
                .await
                .unwrap(),
        )
    }

    pub(super) async fn shutdown(self) {
        let _ = self.stop.send(());
        self.serving.await.unwrap().unwrap();
    }
}

/// One call over a connected peer; returns its `response` envelope.
pub(super) async fn call(peer: &mut BufReader<UnixStream>, method: &str, params: Value) -> Value {
    peer.get_mut()
        .write_all(
            format!(
                "{}\n",
                json!({"id":"test", "op":"call", "method":method, "params":params})
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut line = String::new();
    assert!(peer.read_line(&mut line).await.unwrap() > 0);
    serde_json::from_str::<Value>(&line).unwrap()["response"].clone()
}
