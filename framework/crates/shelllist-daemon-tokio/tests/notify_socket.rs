//! Nothing that a daemon starts can speak to systemd in its name, and the daemon still can.
//!
//! Without the harness of the standard library, which starts a thread before any test: a
//! daemon takes the address before it has threads.
use std::{
    env,
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
    path::PathBuf,
    process::Command,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Body, Opening},
};
use shelllist_daemon_tokio::{
    Shutdown,
    frames::{
        Asker, Caller, FrameLimits, FrameListener, FrameService, ServedMethod, ServedStream,
        Watched,
    },
    notify_socket, take_notify_socket,
};

const KIND: &str = "NOTIFY_SOCKET_TEST_KIND";
const FOLDER: &str = "NOTIFY_SOCKET_TEST_FOLDER";
/// A whole minute passes at once when nobody has anything to do. This is for a busy machine.
const LONG: Duration = Duration::from_secs(30);
const SHORT: Duration = Duration::from_millis(500);

fn main() {
    match env::var(KIND).as_deref() {
        Ok("usual") => daemon(),
        Ok("threads before") => {
            let (_keep, kept) = mpsc::channel::<()>();
            let _other = thread::spawn(move || kept.recv());
            daemon_that_could_not_take_it();
        }
        Ok(other) => panic!("{other}"),
        Err(_) => {
            a_child_does_not_have_the_address_and_the_reset_still_arrives();
            println!("test a_child_does_not_have_the_address_and_the_reset_still_arrives ... ok");
            with_threads_nothing_is_changed_and_nothing_is_told();
            println!("test with_threads_nothing_is_changed_and_nothing_is_told ... ok");
        }
    }
}

// The daemon.

fn daemon() {
    let given = env::var_os("NOTIFY_SOCKET");
    assert!(given.is_some());
    take_notify_socket();
    assert_eq!(notify_socket(), given.as_deref());
    take_notify_socket();
    assert_eq!(notify_socket(), given.as_deref(), "a second call loses it");
    serve(|| assert_eq!(child_sees(), "nothing"));
}

fn daemon_that_could_not_take_it() {
    take_notify_socket();
    assert_eq!(notify_socket(), None);
    // It stays as it was.
    serve(|| assert_ne!(child_sees(), "nothing"));
}

fn child_sees() -> String {
    let mut shell = Command::new("sh");
    shell.args(["-c", "printf %s \"${NOTIFY_SOCKET-nothing}\""]);
    String::from_utf8(shell.output().unwrap().stdout).unwrap()
}

#[tokio::main(flavor = "current_thread", start_paused = true)]
async fn serve(started: impl FnOnce() + Send + 'static) {
    let shutdown = Shutdown::register().unwrap();
    let folder = PathBuf::from(env::var_os(FOLDER).unwrap());
    let listener = FrameListener::bind(&folder, "test").await.unwrap();
    thread::spawn(started).join().unwrap();
    let limits = FrameLimits::default();
    listener
        .serve(Arc::new(Nothing), limits, shutdown.wait())
        .await
        .unwrap();
}

struct Nothing;
impl FrameService for Nothing {
    const OPENING: Opening = sample_api::SampleDaemon::OPENING;
    fn method(&self, _: u16) -> Option<ServedMethod> {
        None
    }
    fn stream(&self, _: u16) -> Option<ServedStream> {
        None
    }
    async fn call(&self, _: Asker, _: u16, _: Body) -> Body {
        unreachable!()
    }
    async fn watch(&self, _: &Caller, _: u16, _: &Body) -> Result<Watched, Body> {
        unreachable!()
    }
}
// The tests.

struct Started {
    daemon: std::process::Child,
    systemd: UnixDatagram,
    folder: PathBuf,
}

impl Started {
    fn of(kind: &str) -> Self {
        let name = format!("notify-socket-{}-{}", std::process::id(), kind.len());
        let folder = env::temp_dir().join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::set_permissions(&folder, PermissionsExt::from_mode(0o700)).unwrap();
        let systemd = UnixDatagram::bind(folder.join("notify")).unwrap();
        let daemon = Command::new(env::current_exe().unwrap())
            .env(KIND, kind)
            .env(FOLDER, &folder)
            .env("NOTIFY_SOCKET", folder.join("notify"))
            .spawn()
            .unwrap();
        Self {
            daemon,
            systemd,
            folder,
        }
    }

    fn hears(&self, within: Duration) -> Option<Vec<u8>> {
        self.systemd.set_read_timeout(Some(within)).unwrap();
        let mut message = [0; 64];
        let length = self.systemd.recv(&mut message).ok()?;
        Some(message[..length].to_vec())
    }

    /// It has not ended by a failed assertion, and ends when it is asked to.
    fn ends(&mut self) {
        assert!(self.daemon.try_wait().unwrap().is_none(), "it has failed");
        let process = rustix::process::Pid::from_child(&self.daemon);
        rustix::process::kill_process(process, rustix::process::Signal::TERM).unwrap();
        assert!(self.daemon.wait().unwrap().success());
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn a_child_does_not_have_the_address_and_the_reset_still_arrives() {
    let mut started = Started::of("usual");
    assert_eq!(started.hears(LONG).unwrap(), b"RESTART_RESET=1");
    assert_eq!(started.hears(SHORT), None, "told twice");
    started.ends();
}

fn with_threads_nothing_is_changed_and_nothing_is_told() {
    let mut started = Started::of("threads before");
    let socket = started.folder.join("test.sock");
    let end = std::time::Instant::now() + LONG;
    while std::os::unix::net::UnixStream::connect(&socket).is_err() {
        assert!(std::time::Instant::now() < end, "it never served");
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(started.hears(SHORT), None);
    started.ends();
}
