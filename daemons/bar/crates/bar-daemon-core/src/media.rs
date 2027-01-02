use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

use anyhow::{Result, anyhow, bail};
use futures::StreamExt;
use tokio::{
    sync::{RwLock, mpsc},
    task::JoinSet,
    time::sleep,
};
use zbus::OwnedVariant;

use bar_api::status::media::{
    Action, Choice, MOST_ART, MOST_PLAYERS, MOST_TEXT, MediaControlMode, MediaPlayer, MediaState,
    ModeRequest, NotChosen, NotOperated, Operation, PlaybackStatus,
};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
};
use shelllist_daemon_tokio::frames::say;

use crate::{
    activity::refusal::{Cause, check},
    state::StateStore,
    text::cut,
    time::unix_ms as unix_time_ms,
};

mod browser_identity;
mod enrichment;
mod source;
#[expect(clippy::disallowed_methods, reason = "YouTube answers in JSON")]
mod youtube;

#[cfg(test)]
mod tests;

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
const MPRIS_OPERATION_TIMEOUT: Duration = Duration::from_secs(2);
// One player's whole snapshot (about 14 property reads). A frozen player must
// not hold back the others or the owner-change loop.
const PLAYER_READ_TIMEOUT: Duration = Duration::from_secs(3);
/// The furthest that a player is moved at once.
const DAY: i64 = 86_400;
const SECONDS: FieldName = field_name!("action.seconds");

/// What was read of a player. Who owned its name then is the business of this daemon alone.
#[derive(Debug, Clone, Default, PartialEq)]
struct Found {
    /// Empty when nobody knows.
    owner: String,
    player: MediaPlayer,
}

/// Which players a refresh must re-read.
enum Change {
    Player(String),
    All,
}

// Session-local policy, serialized with publication. No wall-clock guesses and
// no player selection effects: pins and overrides never invoke MPRIS playback.
#[derive(Default)]
struct MediaSelection {
    pinned: Option<String>,
    previous: HashMap<String, bool>,
    started: HashMap<String, u64>,
    modes: HashMap<String, MediaControlMode>,
    sequence: u64,
    initialized: bool,
}

impl MediaSelection {
    fn active(&self, players: &[MediaPlayer]) -> Option<String> {
        if let Some(id) = &self.pinned {
            return Some(id.clone());
        }
        let recent = |playing_only: bool| {
            players
                .iter()
                .filter(|p| {
                    self.started.contains_key(&p.id)
                        && (!playing_only || p.playback_status == PlaybackStatus::Playing)
                })
                .max_by_key(|p| self.started.get(&p.id).copied().unwrap_or_default())
        };
        recent(true)
            .or_else(|| {
                players
                    .iter()
                    .find(|p| p.playback_status == PlaybackStatus::Playing)
            })
            .or_else(|| recent(false))
            .or_else(|| select_active_player(players))
            .map(|p| p.id.clone())
    }

    fn snapshot(&mut self, mut players: Vec<MediaPlayer>) -> MediaState {
        let present = |id: &String| players.iter().any(|p| &p.id == id);
        self.previous.retain(|id, _| present(id));
        self.started.retain(|id, _| present(id));
        self.modes.retain(|id, _| present(id));
        if self.pinned.as_ref().is_some_and(|id| !present(id)) {
            self.pinned = None;
        }
        for player in &mut players {
            let playing = player.playback_status == PlaybackStatus::Playing;
            if self.initialized
                && playing
                && !self.previous.get(&player.id).copied().unwrap_or(false)
            {
                self.sequence = self.sequence.saturating_add(1);
                self.started.insert(player.id.clone(), self.sequence);
            }
            self.previous.insert(player.id.clone(), playing);
            player.control_mode = self.modes.get(&player.id).copied().unwrap_or_default();
        }
        self.initialized = !players.is_empty();
        MediaState {
            available: !players.is_empty(),
            active_player: self.active(&players),
            pinned_player: self.pinned.clone(),
            players,
            error: None,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct MediaService {
    selection: Arc<RwLock<MediaSelection>>,
    connection: Arc<RwLock<Option<zbus::Connection>>>,
}

impl MediaService {
    async fn connection(&self) -> Result<zbus::Connection> {
        if let Some(connection) = self.connection.read().await.clone() {
            return Ok(connection);
        }
        crate::bus::session().await
    }

    /// Gives the player that did it.
    pub(crate) async fn operate(&self, store: &StateStore, operation: Operation) -> Result<String> {
        let Operation { player_id, action } = operation;
        if let Action::Seek { seconds } = action {
            let (least, most) = (-DAY, DAY);
            let day = Rule::Range { least, most };
            let sentence = "a player is moved by a day at most";
            check((least..=most).contains(&seconds), SECONDS, day, sentence)?;
            check(seconds != 0, SECONDS, Rule::Form, "a player is moved by 0")?;
        }
        if let Some(id) = &player_id {
            let sentence = "this is no name of a player on the bus";
            check(
                is_player(id),
                field_name!("player_id"),
                Rule::Form,
                sentence,
            )?;
        }
        let chosen = match player_id {
            Some(id) => Some(id),
            None => store.read(|s| s.media.active_player.clone()).await,
        };
        let connection = self.connection().await?;
        let player = match chosen {
            Some(id) => id,
            None => first_player(&connection).await?,
        };
        operate(&connection, &player, action).await?;
        Ok(player)
    }

    pub(crate) async fn choose(&self, store: &StateStore, choice: Choice) -> Result<MediaState> {
        let mut selection = self.selection.write().await;
        let current = store.read(|s| s.media.clone()).await;
        selection.pinned = match choice {
            Choice::Player(id) => {
                is_there(&current.players, &id)?;
                Some(id)
            }
            Choice::Next => {
                let next = next_player_id(&current.players, current.active_player.as_deref());
                let sentence = "there is no other player to choose";
                Some(next.ok_or_else(|| say(NotChosen::NoOther, sentence))?)
            }
            Choice::Automatic => None,
        };
        let state = selection.snapshot(current.players);
        store.update_media(state.clone()).await;
        Ok(state)
    }

    pub(crate) async fn set_mode(
        &self,
        store: &StateStore,
        request: ModeRequest,
    ) -> Result<MediaState> {
        let mut selection = self.selection.write().await;
        let players = store.read(|s| s.media.players.clone()).await;
        is_there(&players, &request.player_id)?;
        if request.mode == MediaControlMode::Automatic {
            selection.modes.remove(&request.player_id);
        } else {
            selection.modes.insert(request.player_id, request.mode);
        }
        let state = selection.snapshot(players);
        store.update_media(state.clone()).await;
        Ok(state)
    }

    async fn publish(&self, store: &StateStore, players: Vec<MediaPlayer>) {
        let mut selection = self.selection.write().await;
        store.update_media(selection.snapshot(players)).await;
    }
}

pub(crate) async fn monitor(store: StateStore, service: MediaService) {
    loop {
        // Every call on this connection is bounded: an unresponsive player must
        // not stall the media domain.
        match zbus::connection::Builder::session()
            .method_timeout(crate::bus::TIMEOUT)
            .build()
            .await
        {
            Ok(connection) => {
                *service.connection.write().await = Some(connection.clone());
                if let Err(error) = monitor_connection(&connection, &store, &service).await {
                    tracing::warn!(%error, "MPRIS monitor disconnected");
                }
                *service.connection.write().await = None;
                service.publish(&store, Vec::new()).await;
            }
            Err(error) => {
                store
                    .update_media(MediaState {
                        error: Some(error.to_string()),
                        ..MediaState::default()
                    })
                    .await;
            }
        }
        sleep(Duration::from_secs(2)).await;
    }
}

async fn monitor_connection(
    connection: &zbus::Connection,
    store: &StateStore,
    service: &MediaService,
) -> Result<()> {
    let dbus = zbus::fdo::DBusProxy::new(connection).await?;
    let mut owner_changes = dbus.receive_name_owner_changed().await?;
    let (changes_tx, mut changes_rx) = mpsc::channel::<Change>(32);
    let mut watchers = JoinSet::new();
    let mut names = Vec::new();
    let mut players = BTreeMap::new();
    let mut enrichment = enrichment::Enrichment::from_environment();

    refresh(
        connection,
        store,
        service,
        &mut names,
        &mut players,
        &mut watchers,
        &changes_tx,
        &mut enrichment,
    )
    .await;
    loop {
        tokio::select! {
            signal = owner_changes.next() => {
                let Some(signal) = signal else { bail!("D-Bus owner-change stream ended"); };
                let args = signal.args()?;
                if args.name().as_str().starts_with(PREFIX) {
                    refresh(connection, store, service, &mut names, &mut players, &mut watchers, &changes_tx, &mut enrichment).await;
                }
            }
            changed = changes_rx.recv() => {
                let Some(changed) = changed else { bail!("MPRIS property watcher ended"); };
                // Coalesce a burst: re-read each signalling player once, not
                // every player once per queued signal.
                let dirty = drain_changes(changed, &mut changes_rx);
                refresh_players(connection, store, service, &names, &mut players, dirty.as_ref(), &mut enrichment, None).await;
            }
            completed = enrichment.tasks.join_next(), if !enrichment.tasks.is_empty() => {
                match completed {
                    Some(Ok(completed)) => {
                        refresh_players(connection, store, service, &names, &mut players, Some(&BTreeSet::new()), &mut enrichment, Some(completed)).await;
                        // Admit queued requests and let new owners use validated cached
                        // metadata on a fresh observation, never an old request ticket.
                        let _ = changes_tx.try_send(Change::All);
                    }
                    Some(Err(_)) => enrichment.task_failed(),
                    None => {}
                }
            }
        }
    }
}

/// `None` means every player; otherwise only the named ones.
fn drain_changes(first: Change, changes: &mut mpsc::Receiver<Change>) -> Option<BTreeSet<String>> {
    let mut dirty = BTreeSet::new();
    let mut change = Some(first);
    while let Some(next) = change {
        match next {
            Change::All => return None,
            Change::Player(name) => {
                dirty.insert(name);
            }
        }
        change = changes.try_recv().ok();
    }
    Some(dirty)
}

#[allow(clippy::too_many_arguments)]
async fn refresh(
    connection: &zbus::Connection,
    store: &StateStore,
    service: &MediaService,
    watched_names: &mut Vec<String>,
    players: &mut BTreeMap<String, Found>,
    watchers: &mut JoinSet<()>,
    changes_tx: &mpsc::Sender<Change>,
    enrichment: &mut enrichment::Enrichment,
) {
    match player_names(connection).await {
        Ok(next_names) => {
            if *watched_names != next_names {
                watchers.abort_all();
                for name in &next_names {
                    let connection = connection.clone();
                    let name = name.clone();
                    let tx = changes_tx.clone();
                    watchers.spawn(async move {
                        watch_properties(connection, name, tx).await;
                    });
                }
                *watched_names = next_names;
            }
            refresh_players(
                connection,
                store,
                service,
                watched_names,
                players,
                None,
                enrichment,
                None,
            )
            .await;
        }
        Err(error) => {
            store
                .update_media(MediaState {
                    error: Some(error.to_string()),
                    ..MediaState::default()
                })
                .await
        }
    }
}

/// Re-read `dirty` players (all when `None`) concurrently, each bounded, and
/// publish every watched player from the cache of last raw observations.
#[allow(clippy::too_many_arguments)]
async fn refresh_players(
    connection: &zbus::Connection,
    store: &StateStore,
    service: &MediaService,
    names: &[String],
    cache: &mut BTreeMap<String, Found>,
    dirty: Option<&BTreeSet<String>>,
    enrichment: &mut enrichment::Enrichment,
    completed: Option<enrichment::Completed>,
) {
    cache.retain(|name, _| names.contains(name));
    let reads = names
        .iter()
        .filter(|name| dirty.is_none_or(|dirty| dirty.contains(*name)))
        .map(|name| async move { (name, read_in_time(connection, name).await) });
    for (name, read) in futures::future::join_all(reads).await {
        match read {
            Ok(player) => {
                cache.insert(name.clone(), player);
            }
            Err(error) => {
                cache.remove(name);
                tracing::debug!(player = %name, %error, "MPRIS player unavailable during refresh")
            }
        }
    }
    let mut players: Vec<_> = cache.values().cloned().collect();
    players.sort_by(|Found { player: a, .. }, Found { player: b, .. }| {
        a.identity
            .to_lowercase()
            .cmp(&b.identity.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    keep_most(&mut players);
    enrichment.prepare(&mut players);
    if let Some(completed) = completed {
        enrichment.complete(completed, &mut players);
    }
    let players = players.into_iter().map(|found| found.player).collect();
    service.publish(store, players).await;
}

/// As many as are told. One that plays goes only when all of them do.
fn keep_most(players: &mut Vec<Found>) {
    let most = MOST_PLAYERS as usize;
    if players.len() > most {
        tracing::warn!(players = players.len(), most, "more players than are told");
    }
    while players.len() > most {
        let idle = players
            .iter()
            .rposition(|it| it.player.playback_status != PlaybackStatus::Playing);
        players.remove(idle.unwrap_or(most));
    }
}

async fn read_in_time(connection: &zbus::Connection, name: &str) -> Result<Found> {
    let read = tokio::time::timeout(PLAYER_READ_TIMEOUT, read_player(connection, name));
    read.await
        .unwrap_or_else(|_| Err(anyhow!("player did not answer in time")))
}

async fn player_names(connection: &zbus::Connection) -> Result<Vec<String>> {
    let proxy = zbus::fdo::DBusProxy::new(connection).await?;
    let mut names = proxy
        .list_names()
        .await?
        .into_iter()
        .map(|name| name.to_string())
        .filter(|name| name.starts_with(PREFIX))
        .collect::<Vec<_>>();
    names.sort();
    Ok(names)
}

async fn watch_properties(
    connection: zbus::Connection,
    name: String,
    changed: mpsc::Sender<Change>,
) {
    let Ok(properties_proxy) = zbus::Proxy::new(
        &connection,
        name.as_str(),
        PATH,
        "org.freedesktop.DBus.Properties",
    )
    .await
    else {
        return;
    };
    let Ok(player_proxy) =
        zbus::Proxy::new(&connection, name.as_str(), PATH, PLAYER_INTERFACE).await
    else {
        return;
    };
    let Ok(mut properties) = properties_proxy.receive_signal("PropertiesChanged").await else {
        return;
    };
    let Ok(mut seeks) = player_proxy.receive_signal("Seeked").await else {
        return;
    };
    loop {
        let received = tokio::select! {
            signal = properties.next() => signal.is_some(),
            signal = seeks.next() => signal.is_some(),
        };
        if !received || changed.send(Change::Player(name.clone())).await.is_err() {
            return;
        }
    }
}

async fn read_player(connection: &zbus::Connection, name: &str) -> Result<Found> {
    // Bind all reads to one unique owner. Missing ownership still permits the
    // baseline snapshot (including peer tests), but never online enrichment.
    let owner = if let Ok(dbus) = zbus::fdo::DBusProxy::new(connection).await {
        dbus.get_name_owner(name.try_into()?)
            .await
            .ok()
            .map(|owner| owner.to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let destination = if owner.is_empty() { name } else { &owner };
    let root = zbus::Proxy::new(connection, destination, PATH, ROOT_INTERFACE).await?;
    let player = zbus::Proxy::new(connection, destination, PATH, PLAYER_INTERFACE).await?;
    let mut identity = root
        .get_property::<String>("Identity")
        .await
        .unwrap_or_else(|_| name.trim_start_matches(PREFIX).to_string());
    let mut desktop_entry = root
        .get_property::<String>("DesktopEntry")
        .await
        .unwrap_or_default();
    if let Some(labels) = browser_identity::read(connection, name, &owner).await {
        identity = labels.identity;
        desktop_entry = labels.desktop_entry;
    }
    let playback_status = player.get_property::<String>("PlaybackStatus").await;
    let playback_status = playback_status.as_deref().unwrap_or_default();
    let metadata = player
        .get_property::<HashMap<String, OwnedVariant>>("Metadata")
        .await
        .unwrap_or_default();
    let length_us = property_i64(&metadata, "mpris:length")
        .unwrap_or_default()
        .max(0) as u64;
    let position_us = player
        .get_property::<i64>("Position")
        .await
        .unwrap_or_default()
        .max(0) as u64;
    let playback_rate = player.get_property::<f64>("Rate").await.unwrap_or(1.0);
    let source = source::resolve(
        property_string(&metadata, "xesam:url"),
        property_string(&metadata, "xesam:contentType"),
    );
    let text = |key| property_string(&metadata, key).unwrap_or_default();
    // Half an address leads nowhere.
    let art_url = text("mpris:artUrl");
    let art_url = if art_url.len() > MOST_ART as usize {
        ""
    } else {
        art_url
    };
    let player = MediaPlayer {
        id: name.to_string(),
        looked_up: Vec::new(),
        identity: cut(identity, MOST_TEXT),
        desktop_entry: cut(desktop_entry, MOST_TEXT),
        content_type: source.content_type,
        content_type_source: source.content_type_source,
        source: source.source,
        control_mode: MediaControlMode::Automatic,
        playback_status: status_of(playback_status),
        title: cut(text("xesam:title").into(), MOST_TEXT),
        artist: cut(
            property_strings(&metadata, "xesam:artist").join(", "),
            MOST_TEXT,
        ),
        album: cut(text("xesam:album").into(), MOST_TEXT),
        art_url: art_url.into(),
        length_us,
        position_us,
        position_observed_at_unix_ms: unix_time_ms(),
        playback_rate,
        can_raise: root.get_property("CanRaise").await.unwrap_or(false),
        can_control: player.get_property("CanControl").await.unwrap_or(false),
        can_play: player.get_property("CanPlay").await.unwrap_or(false),
        can_pause: player.get_property("CanPause").await.unwrap_or(false),
        can_seek: player.get_property("CanSeek").await.unwrap_or(false),
        can_next: player.get_property("CanGoNext").await.unwrap_or(false),
        can_previous: player.get_property("CanGoPrevious").await.unwrap_or(false),
    };
    Ok(Found { owner, player })
}

fn status_of(said: &str) -> PlaybackStatus {
    if said.eq_ignore_ascii_case("playing") {
        PlaybackStatus::Playing
    } else if said.eq_ignore_ascii_case("paused") {
        PlaybackStatus::Paused
    } else {
        PlaybackStatus::Stopped
    }
}

fn property_string<'a>(values: &'a HashMap<String, OwnedVariant>, key: &str) -> Option<&'a str> {
    values
        .get(key)
        .and_then(|value| <&str>::try_from(value).ok())
}

fn property_i64(values: &HashMap<String, OwnedVariant>, key: &str) -> Option<i64> {
    let value = values.get(key)?;
    i64::try_from(value).ok().or_else(|| {
        u64::try_from(value)
            .ok()
            .and_then(|value| i64::try_from(value).ok())
    })
}

fn property_strings<'a>(values: &'a HashMap<String, OwnedVariant>, key: &str) -> Vec<&'a str> {
    values
        .get(key)
        .and_then(|value| <&zbus::Array>::try_from(value).ok())
        .and_then(|array| {
            array
                .iter()
                .map(|value| value.downcast_ref::<&str>())
                .collect::<Result<_, _>>()
                .ok()
        })
        .unwrap_or_default()
}

fn next_player_id(players: &[MediaPlayer], current: Option<&str>) -> Option<String> {
    if players.len() < 2 {
        return None;
    }
    let next = players
        .iter()
        .position(|player| Some(player.id.as_str()) == current)
        .map_or(0, |index| (index + 1) % players.len());
    Some(players[next].id.clone())
}

fn select_active_player(players: &[MediaPlayer]) -> Option<&MediaPlayer> {
    players
        .iter()
        .find(|player| player.playback_status == PlaybackStatus::Playing)
        .or_else(|| {
            players.iter().find(|player| {
                player.desktop_entry.eq_ignore_ascii_case("spotify")
                    || player.identity.eq_ignore_ascii_case("spotify")
            })
        })
        .or_else(|| players.iter().find(|player| player.can_control))
        .or_else(|| players.first())
}

fn is_player(id: &str) -> bool {
    id.starts_with(PREFIX) && zbus::names::WellKnownName::try_from(id).is_ok()
}

fn is_there(players: &[MediaPlayer], id: &str) -> Result<()> {
    if players.iter().any(|player| player.id == id) {
        return Ok(());
    }
    let sentence = "the chosen player is not there any more";
    Err(say(NotChosen::NoPlayer, sentence))
}

/// For who asks before the daemon has looked itself.
async fn first_player(connection: &zbus::Connection) -> Result<String> {
    let names = player_names(connection).await?;
    let reads = names.iter().map(|name| read_in_time(connection, name));
    let read = futures::future::join_all(reads).await;
    let players: Vec<_> = read.into_iter().flatten().map(|it| it.player).collect();
    let first = select_active_player(&players);
    let first = first.ok_or_else(|| say(NotOperated::NoPlayer, "no player is there"))?;
    Ok(first.id.clone())
}

/// What a player did with a call that failed.
fn failed(error: zbus::Error) -> anyhow::Error {
    use zbus::fdo::Error as Said;
    let why = match &error {
        zbus::Error::FDO(said) => match &**said {
            Said::ServiceUnknown(_) | Said::NameHasNoOwner(_) => Some(NotOperated::NoPlayer),
            Said::UnknownMethod(_)
            | Said::UnknownObject(_)
            | Said::UnknownInterface(_)
            | Said::NotSupported(_) => Some(NotOperated::NotAble),
            Said::NoReply(_) | Said::Timeout(_) | Said::Disconnected(_) | Said::ZBus(_) => None,
            _ => Some(NotOperated::Rejected),
        },
        zbus::Error::MethodError(..) => Some(NotOperated::Rejected),
        _ => None,
    };
    let sentence = format!("the player did not do it: {error}");
    match why {
        Some(why) => say(why, sentence),
        None => Cause::Unconfirmed.because(sentence),
    }
}

async fn operate(connection: &zbus::Connection, player: &str, action: Action) -> Result<()> {
    let asked = async {
        let method = match action {
            Action::Raise => return raise_player(connection, player).await,
            Action::Seek { seconds } => {
                let offset = (seconds * 1_000_000,);
                return call_player(connection, player, "Seek", &offset).await;
            }
            Action::PlayPause => "PlayPause",
            Action::Play => "Play",
            Action::Pause => "Pause",
            Action::Stop => "Stop",
            Action::Next => "Next",
            Action::Previous => "Previous",
        };
        call_player(connection, player, method, &()).await
    };
    let asked = tokio::time::timeout(MPRIS_OPERATION_TIMEOUT, asked).await;
    asked.unwrap_or_else(|error| Err(Cause::Unconfirmed.after(error, "the player did not answer")))
}

// Raise belongs to the root interface, independently of playback CanControl.
// Browsers own the media-session -> tab mapping; never open the content URL or
// guess a window from a title (which could focus unrelated/private content).
async fn raise_player(connection: &zbus::Connection, player_id: &str) -> Result<()> {
    // Pin capability validation and activation to the same live owner. A
    // vanished name must not start a new process or target its replacement.
    let owner = if connection.is_bus() {
        let bus = zbus::fdo::DBusProxy::new(connection).await?;
        let owner = bus.get_name_owner(player_id.try_into()?).await;
        Some(owner.map_err(|error| failed(error.into()))?)
    } else {
        None
    };
    let destination = owner.as_ref().map_or(player_id, |owner| owner.as_str());
    let proxy = zbus::Proxy::new(connection, destination, PATH, ROOT_INTERFACE).await?;
    if !proxy
        .get_property::<bool>("CanRaise")
        .await
        .unwrap_or(false)
    {
        let sentence = "media player does not support showing its application";
        return Err(say(NotOperated::NotAble, sentence));
    }
    proxy.call_method("Raise", &()).await.map_err(failed)?;
    Ok(())
}

async fn call_player<B>(
    connection: &zbus::Connection,
    player_id: &str,
    method: &str,
    body: &B,
) -> Result<()>
where
    B: serde::ser::Serialize + zbus::DynamicType,
{
    let proxy = zbus::Proxy::new(connection, player_id, PATH, PLAYER_INTERFACE).await?;
    proxy.call_method(method, body).await.map_err(failed)?;
    Ok(())
}
