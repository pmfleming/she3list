//! What `compositor-daemon` finds in the session, made up: the two sockets of the compositor with
//! one laptop screen, and what the buses say about who sits in front of it.
use std::{
    os::unix::fs::PermissionsExt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use anyhow::Result;
use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::{Notify, broadcast},
    task::JoinHandle,
};

use crate::support::Session;

pub const SIGNATURE: &str = "test";

/// The JSON is that of the compositor.
struct Screen {
    monitors: Value,
    workspaces: Value,
    /// `workspaces` as it is told. To write a long title takes a test longer than the daemon waits.
    told_workspaces: String,
    windows: Value,
    options: Map<String, Value>,
}

pub struct Desktop {
    screen: Mutex<Screen>,
    events: broadcast::Sender<String>,
    /// What changes something waits until it hears `released`.
    pub hold: AtomicBool,
    pub released: Notify,
    /// How often something was changed.
    pub changes: AtomicUsize,
    pub refuses: AtomicBool,
    pub inactive: AtomicBool,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.leave();
    }
}

/// The text between two others.
fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(before)?;
    rest.split(after).next()
}

impl Screen {
    fn new() -> Self {
        let options = [
            ("animations:enabled", json!(true)),
            ("input:follow_mouse", json!(1)),
            ("misc:mouse_move_focuses_monitor", json!(true)),
            ("input:follow_mouse_threshold", json!(0.0)),
        ];
        Self {
            monitors: json!([{
                "id": 0, "name": "eDP-1", "description": "Example panel", "make": "Example",
                "model": "Panel", "serial": "0001", "width": 1920, "height": 1200,
                "refreshRate": 60.0, "x": 0, "y": 0, "scale": 1.25, "transform": 0,
                "focused": true, "disabled": false, "reserved": [0, 40, 0, 0],
                "mirrorOf": "none", "availableModes": ["1920x1200@60.00Hz", "1920x1080@60.00Hz"],
                "activeWorkspace": {"id": 1, "name": "1"}, "specialWorkspace": {"id": 0, "name": ""},
            }]),
            workspaces: json!([workspace(1)]),
            told_workspaces: json!([workspace(1)]).to_string(),
            windows: json!([]),
            options: options
                .map(|(key, value)| (key.into(), value))
                .into_iter()
                .collect(),
        }
    }

    fn option(&self, name: &str) -> String {
        if name == "general:gaps_out" {
            return json!({"option": name, "css": "5 5 5 5"}).to_string();
        }
        let Some(value) = self.options.get(name) else {
            return "no such option".into();
        };
        let kind = match value {
            Value::Bool(_) => "bool",
            Value::Number(it) if it.is_f64() => "float",
            _ => "int",
        };
        json!({"option": name, kind: value, "set": true}).to_string()
    }

    fn read(&self, request: &str) -> String {
        match request {
            "j/monitors" | "j/monitors all" => self.monitors.to_string(),
            "j/workspaces" => self.told_workspaces.clone(),
            "j/clients" => self.windows.to_string(),
            "j/activewindow" => "{}".into(),
            "j/workspacerules" => "[]".into(),
            _ => match request.strip_prefix("j/getoption ") {
                Some(name) => self.option(name),
                None => panic!("unexpected request {request}"),
            },
        }
    }

    fn go(&mut self, id: i64) {
        self.monitors[0]["activeWorkspace"] = json!({"id": id, "name": id.to_string()});
        let all = self.workspaces.as_array_mut().unwrap();
        if all.iter().all(|it| it["id"] != id) {
            all.push(workspace(id));
            self.told_workspaces = self.workspaces.to_string();
        }
    }

    /// Does what the daemon tells it in the language of the compositor.
    fn run(&mut self, command: &str) {
        let number = |text: Option<&str>| text.and_then(|it| it.trim().parse::<i64>().ok());
        if let Some(rule) = command.split_once("hl.monitor({").map(|it| it.1) {
            let value = |key: &str| {
                let text = between(rule, &format!("{key} = "), ",");
                text.map(|it| it.trim_end_matches([' ', '}', ')']).trim_matches('"'))
            };
            let monitor = &mut self.monitors[0];
            assert_eq!(value("output"), monitor["name"].as_str());
            monitor["disabled"] = (value("disabled") == Some("true")).into();
            if let Some(scale) = value("scale") {
                monitor["scale"] = scale.parse::<f64>().unwrap().into();
            }
        }
        if let Some(options) = between(command, "hl.config({ ", " })") {
            for option in options.split(", ") {
                let (key, value) = option.split_once(" = ").unwrap();
                let key = key.trim_matches(['[', ']', '"']).replacen('.', ":", 1);
                let value = serde_json::from_str(value).unwrap();
                self.options.insert(key, value);
            }
        }
        let address = command.rsplit_once("'address:").map(|it| it.1);
        let address = address.and_then(|it| it.split('\'').next());
        let windows = self.windows.as_array_mut().unwrap();
        if command.contains("hl.dsp.window.close") {
            windows.retain(|it| it["address"].as_str() != address);
        }
        if let Some(id) = number(between(
            command,
            "hl.dsp.window.move({window=w,workspace=",
            ",",
        )) {
            for window in windows {
                if window["address"].as_str() == address {
                    window["workspace"] = json!({"id": id, "name": id.to_string()});
                }
            }
        }
        let plain = between(command, "hl.dsp.focus({ workspace = ", " ");
        let guarded = between(command, "hl.dsp.focus({workspace=", "}");
        if let Some(id) = number(plain.map(|it| it.trim_end_matches(','))).or(number(guarded)) {
            self.go(id);
        }
    }
}

fn workspace(id: i64) -> Value {
    json!({"id": id, "name": id.to_string(), "monitor": "eDP-1", "windows": 0})
}

fn changes(command: &str) -> bool {
    ["hl.monitor(", "hl.config(", "hl.dispatch("]
        .iter()
        .any(|it| command.contains(it))
}

impl Desktop {
    /// The compositor and the session, before the daemon is started there.
    pub async fn serve(session: &Session) -> Result<Arc<Self>> {
        let desktop = Arc::new(Self {
            screen: Mutex::new(Screen::new()),
            events: broadcast::channel(16).0,
            hold: AtomicBool::default(),
            released: Notify::new(),
            changes: AtomicUsize::default(),
            refuses: AtomicBool::default(),
            inactive: AtomicBool::default(),
            tasks: Mutex::default(),
        });
        let folder = session.root.path().join("run/hypr").join(SIGNATURE);
        std::fs::create_dir_all(&folder)?;
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
        let commands = UnixListener::bind(folder.join(".socket.sock"))?;
        let events = UnixListener::bind(folder.join(".socket2.sock"))?;
        let weak = Arc::downgrade(&desktop);
        let answering = tokio::spawn(async move {
            while let Ok((stream, _)) = commands.accept().await {
                let Some(desktop) = weak.upgrade() else {
                    return;
                };
                tokio::spawn(desktop.answer(stream));
            }
        });
        let changed = desktop.events.clone();
        let telling = tokio::spawn(async move {
            while let Ok((mut stream, _)) = events.accept().await {
                let mut changed = changed.subscribe();
                tokio::spawn(async move {
                    while let Ok(line) = changed.recv().await {
                        if stream.write_all(line.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        *desktop.tasks.lock().unwrap() = vec![answering, telling];

        let server = session.connection.object_server();
        server.at("/org/freedesktop/login1", Manager).await?;
        let login = Login(Arc::clone(&desktop));
        server
            .at("/org/freedesktop/login1/session/auto", login)
            .await?;
        server.at("/org/freedesktop/systemd1", Units).await?;
        for name in ["org.freedesktop.login1", "org.freedesktop.systemd1"] {
            session.connection.request_name(name).await?;
        }
        Ok(desktop)
    }

    async fn answer(self: Arc<Self>, mut stream: UnixStream) {
        let mut request = String::new();
        let read = stream.read_to_string(&mut request).await;
        // Whoever asked may be gone before it has said what it wants.
        if read.is_err() || request.is_empty() {
            return;
        }
        if changes(&request) {
            self.changes.fetch_add(1, Ordering::SeqCst);
            if self.hold.load(Ordering::SeqCst) {
                self.released.notified().await;
            }
        }
        let reply = self.reply(&request);
        let _ = stream.write_all(reply.as_bytes()).await;
    }

    fn reply(&self, request: &str) -> String {
        let mut screen = self.screen.lock().unwrap();
        match request {
            "j/status" => return r#"{"configProvider":"lua"}"#.into(),
            "j/version" => return r#"{"version":"0.57.1"}"#.into(),
            _ if request.starts_with("eval assert(type(") => return "ok".into(),
            _ => {}
        }
        if let Some(command) = request.strip_prefix("eval ") {
            if self.refuses.load(Ordering::SeqCst) && changes(command) {
                return "error: not now".into();
            }
            screen.run(command);
            return "ok".into();
        }
        let Some(batch) = request.strip_prefix("[[BATCH]]") else {
            return screen.read(request);
        };
        let (done, reads) = match batch.strip_prefix("eval ") {
            Some(rest) => ("ok\n\n\n", rest.split_once(';').unwrap().1),
            None => ("", batch),
        };
        let replies: Vec<_> = reads.split(';').map(|it| screen.read(it)).collect();
        format!("{done}{}", replies.join("\n\n\n"))
    }

    /// A window comes to the workspace that is shown, as of this very process.
    pub fn open_window(&self, address: &str) {
        let mut screen = self.screen.lock().unwrap();
        let workspace = screen.monitors[0]["activeWorkspace"].clone();
        let window = json!({"address": address, "pid": std::process::id(), "mapped": true,
            "workspace": workspace, "class": "example", "title": "Example"});
        screen.windows.as_array_mut().unwrap().push(window);
        drop(screen);
        let _ = self
            .events
            .send(format!("openwindow>>{address},1,example,Example\n"));
    }

    pub fn windows(&self) -> usize {
        let screen = self.screen.lock().unwrap();
        screen.windows.as_array().unwrap().len()
    }

    pub fn scale(&self) -> f64 {
        self.screen.lock().unwrap().monitors[0]["scale"]
            .as_f64()
            .unwrap()
    }

    /// The user goes somewhere without the daemon.
    pub fn go(&self, id: i64) {
        self.screen.lock().unwrap().go(id);
        let _ = self.events.send(format!("workspacev2>>{id},{id}\n"));
    }

    /// The window that was there last, on every workspace, has another title.
    pub fn rename(&self, title: &str) {
        let mut screen = self.screen.lock().unwrap();
        for workspace in screen.workspaces.as_array_mut().unwrap() {
            workspace["lastwindowtitle"] = title.into();
        }
        screen.told_workspaces = screen.workspaces.to_string();
        drop(screen);
        let _ = self.events.send("windowtitle>>0x1\n".into());
    }

    /// Nobody answers there any more, and the daemon is not told.
    pub fn leave(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

struct Manager;

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Manager {
    fn get_session(&self, _id: &str) -> zbus::OwnedObjectPath {
        zbus::OwnedObjectPath::try_from("/org/freedesktop/login1/session/auto").unwrap()
    }

    #[zbus(property)]
    fn preparing_for_sleep(&self) -> bool {
        false
    }
}

struct Login(Arc<Desktop>);

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl Login {
    #[zbus(property)]
    fn id(&self) -> &str {
        "test"
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn active(&self) -> bool {
        !self.0.inactive.load(Ordering::SeqCst)
    }

    #[zbus(property)]
    fn remote(&self) -> bool {
        false
    }

    #[zbus(property, name = "Type")]
    fn kind(&self) -> &str {
        "wayland"
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.systemd1")]
enum NoUnit {
    #[zbus(error)]
    Bus(zbus::Error),
    NoSuchUnit(String),
}

struct Units;

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Units {
    fn get_unit(&self, name: &str) -> Result<zbus::OwnedObjectPath, NoUnit> {
        Err(NoUnit::NoSuchUnit(name.into()))
    }
}
