//! Players on the private bus, and a backlight and a keyboard in the folder of the test.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Result;

use crate::support::{Session, within};

/// What a player was asked to do, in this order.
pub type Done = Arc<Mutex<Vec<String>>>;

struct Root {
    name: &'static str,
    done: Done,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> &str {
        self.name
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        self.name == "First"
    }
    fn raise(&self) {
        self.done.lock().unwrap().push("raise".into());
    }
}

struct Player {
    status: &'static str,
    done: Done,
    /// What it plays, with a picture of its own.
    picture: String,
}

impl Player {
    fn note(&self, what: impl Into<String>) {
        self.done.lock().unwrap().push(what.into());
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    #[zbus(property)]
    fn playback_status(&self) -> &str {
        self.status
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<&str, zbus::Variant<'_>> {
        [("mpris:artUrl", &self.picture)]
            .into_iter()
            .filter(|(_, text)| !text.is_empty())
            .map(|(name, text)| (name, text.as_str().into()))
            .collect()
    }
    async fn play_pause(
        &mut self,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        self.note("play-pause");
        self.status = match self.status {
            "Playing" => "Paused",
            _ => "Playing",
        };
        Ok(self.playback_status_changed(&emitter).await?)
    }
    fn seek(&self, offset: i64) {
        self.note(format!("seek {offset}"));
    }
    /// It is at the end.
    fn next(&self) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::Failed("nothing follows".into()))
    }
    async fn previous(&self) {
        self.note("previous");
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    async fn stop(&self) {
        self.note("stopping");
        tokio::time::sleep(Duration::from_millis(500)).await;
        self.note("stop");
    }
}

async fn play(
    session: &Session,
    bus: &str,
    name: &'static str,
    player: Player,
) -> Result<zbus::Connection> {
    let root = Root {
        name,
        done: Arc::clone(&player.done),
    };
    let player = zbus::connection::Builder::address(session.address.as_str())
        .serve_at("/org/mpris/MediaPlayer2", root)
        .serve_at("/org/mpris/MediaPlayer2", player)
        .name(bus)
        .build()
        .await?;
    Ok(player)
}

pub struct Desktop {
    /// Each with its name on the bus.
    players: Vec<(String, zbus::Connection)>,
    pub done: Done,
    root: PathBuf,
}

pub const FIRST: &str = "org.mpris.MediaPlayer2.first";
pub const SECOND: &str = "org.mpris.MediaPlayer2.second";

impl Desktop {
    /// The first player plays, and only it can show its window.
    pub async fn serve(session: &Session) -> Result<Self> {
        let done = Done::default();
        let mut players = Vec::new();
        for (bus, name, status) in [(FIRST, "First", "Playing"), (SECOND, "Second", "Stopped")] {
            let player = Player {
                status,
                done: Arc::clone(&done),
                picture: String::new(),
            };
            players.push((bus.into(), play(session, bus, name, player).await?));
        }
        let desktop = Self {
            players,
            done,
            root: session.root.path().to_owned(),
        };
        let screen = desktop.root.join("backlight/screen");
        std::fs::create_dir_all(&screen)?;
        std::fs::write(screen.join("max_brightness"), "1000")?;
        std::fs::write(screen.join("brightness"), "500")?;
        let key = desktop.root.join("leds/input1::capslock");
        std::fs::create_dir_all(&key)?;
        std::fs::write(key.join("max_brightness"), "1")?;
        desktop.caps_lock(false)?;
        Ok(desktop)
    }

    /// More players come, each with a picture that is part of its address.
    pub async fn open_players(
        &mut self,
        session: &Session,
        count: usize,
        picture: &str,
    ) -> Result<()> {
        for number in 0..count {
            let player = Player {
                status: "Stopped",
                done: Arc::clone(&self.done),
                picture: picture.into(),
            };
            let bus = format!("org.mpris.MediaPlayer2.more{number}");
            let player = play(session, &bus, "More", player).await?;
            self.players.push((bus, player));
        }
        Ok(())
    }

    /// The players that are not `heard` say that something changed. On a busy machine one answers
    /// so late that the daemon goes on without it, until it hears of it again.
    pub async fn speak_up(&self, heard: impl Fn(&str) -> bool) -> Result<()> {
        for (bus, player) in &self.players {
            if !heard(bus) {
                let server = player.object_server();
                let shown = server
                    .interface::<_, Player>("/org/mpris/MediaPlayer2")
                    .await?;
                let emitter = shown.signal_emitter();
                shown.get().await.playback_status_changed(emitter).await?;
            }
        }
        Ok(())
    }

    /// The last player goes away.
    pub fn close_player(&mut self) {
        self.players.pop();
    }

    /// It was asked for exactly these.
    pub async fn does(&self, what: &[&str]) -> Result<()> {
        within(async || Ok((*self.done.lock().unwrap() == what).then_some(()))).await?;
        self.done();
        Ok(())
    }

    pub fn done(&self) -> Vec<String> {
        std::mem::take(&mut *self.done.lock().unwrap())
    }

    pub fn brightness(&self) -> Result<String> {
        Ok(std::fs::read_to_string(
            self.root.join("backlight/screen/brightness"),
        )?)
    }

    pub fn no_backlight(&self) -> Result<()> {
        Ok(std::fs::remove_dir_all(self.root.join("backlight/screen"))?)
    }

    pub fn caps_lock(&self, on: bool) -> Result<()> {
        let file = self.root.join("leds/input1::capslock/brightness");
        Ok(std::fs::write(file, if on { "1" } else { "0" })?)
    }
}
