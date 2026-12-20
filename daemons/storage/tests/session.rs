use serde_json::{Value, json};
use std::{
    process::{Command, Stdio},
    time::Duration,
};

#[test]
fn real_session_bus_contract() {
    let temporary = tempfile::tempdir().unwrap();
    let config = temporary.path().join("bus.conf");
    std::fs::write(&config, format!(r#"<busconfig><type>session</type><listen>unix:tmpdir={}</listen><policy context="default"><allow user="*"/><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>"#, temporary.path().display())).unwrap();
    let output = Command::new("dbus-run-session")
        .arg(format!("--config-file={}", config.display()))
        .arg("--")
        .arg(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "transport_child", "--nocapture"])
        .output()
        .expect("dbus-run-session required");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
#[tokio::test]
#[ignore = "invoked inside an isolated session bus by real_session_bus_contract"]
async fn transport_child() {
    let home = tempfile::tempdir().unwrap();
    let projects = home.path().join("Projects");
    std::fs::create_dir(&projects).unwrap();
    let config = home.path().join("config.json");
    std::fs::write(
        &config,
        serde_json::to_vec(
            &json!({"home":home.path(),"workspace_roots":[projects],"agent_scratch":null}),
        )
        .unwrap(),
    )
    .unwrap();
    struct Server(std::process::Child);
    impl Server {
        // A graceful stop, as systemd stops the service; killed if it hangs.
        fn stop(&mut self) -> Option<std::process::ExitStatus> {
            if let Ok(Some(status)) = self.0.try_wait() {
                return Some(status);
            }
            let pid = rustix::process::Pid::from_child(&self.0);
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
            for _ in 0..250 {
                if let Ok(Some(status)) = self.0.try_wait() {
                    return Some(status);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
            None
        }
    }
    impl Drop for Server {
        fn drop(&mut self) {
            self.stop();
        }
    }
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_storage-daemon"))
            .env("STORAGE_DAEMON_CONFIG", &config)
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let connection = zbus::Connection::session().await.unwrap();
    let proxy = zbus::Proxy::new(
        &connection,
        "org.laufan.StorageDaemon",
        "/org/laufan/StorageDaemon",
        "org.laufan.StorageDaemon1",
    )
    .await
    .unwrap();
    let mut initial = None;
    for _ in 0..100 {
        if let Ok(reply) = proxy
            .call::<_, _, String>("Call", &("storage.getState", "{}"))
            .await
        {
            initial = Some(reply);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let first: Value = serde_json::from_str(&initial.expect("service ready")).unwrap();
    assert_eq!(first["protocol"], "storage-api");
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["data"]["policy"]["shutdown_enabled"], false);
    async fn call(proxy: &zbus::Proxy<'_>, method: &str, params: Value) -> Value {
        let reply: String = proxy
            .call("Call", &(method, params.to_string()))
            .await
            .unwrap();
        serde_json::from_str(&reply).unwrap()
    }
    assert_eq!(
        call(&proxy, "storage.clean", json!({"revision":"invented"})).await["ok"],
        false
    );
    assert_eq!(
        call(&proxy, "storage.setPolicy", json!({"project_budget_gib":0})).await["ok"],
        false
    );
    assert_eq!(
        call(&proxy, "storage.scan", json!({"path":"/"})).await["ok"],
        false
    );
    assert_eq!(call(&proxy, "storage.scan", json!({})).await["ok"], true);
    let mut result = Value::Null;
    for _ in 0..100 {
        result = call(&proxy, "storage.getState", json!({})).await;
        if result["data"]["busy"] == "" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(result["data"]["snapshot"]["complete"], true);
    assert!(result["data"]["snapshot"]["revision"].is_string());
    assert!(result["data"]["history"].as_array().unwrap().is_empty());
    // Exercise the same shared JSONL bridge used by the QML backend.
    use std::io::{BufRead, Write};
    let mut bridge = Server(
        Command::new(env!("CARGO_BIN_EXE_storage-daemon"))
            .arg("client")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let output = bridge.0.stdout.take().unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in std::io::BufReader::new(output).lines() {
            if send.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    writeln!(
        bridge.0.stdin.as_mut().unwrap(),
        "{}",
        json!({"op":"call","id":"state","method":"storage.getState","params":{}})
    )
    .unwrap();
    let mut delivered = false;
    for _ in 0..8 {
        let line = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["id"] == "state" {
            assert_eq!(message["response"]["ok"], true, "{message}");
            delivered = true;
            break;
        }
    }
    assert!(delivered);
    drop(bridge);
    reader.join().unwrap();
    // Admission, unknown members and unsupported streams answer with codes.
    let code =
        |reply: String| serde_json::from_str::<Value>(&reply).unwrap()["error"]["code"].clone();
    let oversized = " ".repeat(1024 * 1024 + 1);
    let reply: String = proxy
        .call("Call", &("storage.getState", oversized))
        .await
        .unwrap();
    assert_eq!(code(reply), "request-too-large");
    let reply: String = proxy.call("Call", &("storage.delete", "{}")).await.unwrap();
    assert_eq!(code(reply), "unsupported-method");
    let reply: String = proxy.call("Subscribe", &(vec!["storage"],)).await.unwrap();
    assert_eq!(code(reply), "unsupported-stream");
    let reply: String = proxy.call("Cancel", &("request",)).await.unwrap();
    assert_eq!(code(reply), "request-not-found");
    // The service stops cleanly when systemd asks it to.
    assert!(server.stop().is_some_and(|status| status.success()));
}
