//! Genuine StatusNotifierItem with a com.canonical.dbusmenu menu, served on a
//! private session connection that also re-registers with each new watcher.
//!
//! Scope is exactly what the Updates item needs: a static one-entry menu, a
//! tooltip carrying the pending summary and XDG activation token hand-off.
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures::StreamExt;
use futures::future::BoxFuture;
use tokio::time::{Duration, Instant};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Str, fdo};

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const TITLE: &str = "Shelllist Updates";
/// Root (0) and its one entry; the menu never changes, so neither do the ids.
const OPEN_ID: i32 = 1;
const OPEN_LABEL: &str = "Open update history";

/// A token is only used for an event within this time of being provided.
const TOKEN_MAX_AGE: Duration = Duration::from_millis(100);
/// Hosts may send the token just after the event it belongs to.
const TOKEN_GRACE: Duration = Duration::from_millis(20);
const MAX_QUEUED_TOKENS: usize = 8;

/// Registration must never wait on a watcher that does not answer, and a
/// failed attempt is retried until the item is registered.
#[derive(Clone, Copy)]
struct Timing {
    /// Bounds every call this connection makes, including registration.
    call_timeout: Duration,
    /// First retry delay, doubled per failure up to `max_backoff`.
    backoff: Duration,
    max_backoff: Duration,
}
const TIMING: Timing = Timing {
    call_timeout: Duration::from_secs(5),
    backoff: Duration::from_secs(1),
    max_backoff: Duration::from_secs(60),
};

static INSTANCE: AtomicUsize = AtomicUsize::new(1);

type Launch = Arc<dyn Fn(Option<String>) -> BoxFuture<'static, ()> + Send + Sync>;

pub(super) struct Guard {
    connection: Option<Connection>,
    watcher: tokio::task::JoinHandle<()>,
    summary: Arc<Mutex<String>>,
    #[cfg(test)]
    name: String,
}
impl Drop for Guard {
    fn drop(&mut self) {
        // Cancellation of the monitor must remove the item, not leave a
        // detached tray service: closing the connection releases the name.
        self.watcher.abort();
        if let (Some(connection), Ok(runtime)) = (
            self.connection.take(),
            tokio::runtime::Handle::try_current(),
        ) {
            runtime.spawn(async move {
                let _ = connection.close().await;
            });
        }
    }
}
impl Guard {
    /// Always current, independent of whether a notification was dismissed.
    pub(super) async fn summarize(&self, summary: String) {
        {
            let mut current = self.summary.lock().unwrap();
            if *current == summary {
                return;
            }
            *current = summary;
        }
        let Some(connection) = &self.connection else {
            return;
        };
        let emitter = SignalEmitter::new(connection, ITEM_PATH).expect("static item path is valid");
        if let Err(error) = Item::new_tool_tip(&emitter).await {
            tracing::debug!(%error, "Could not announce the Updates tooltip");
        }
    }
}

pub(super) async fn start() -> anyhow::Result<Guard> {
    start_with(Arc::new(
        |token: Option<String>| -> BoxFuture<'static, ()> {
            Box::pin(async move {
                if let Err(error) = super::open("", token.as_deref()).await {
                    tracing::warn!(%error, "Could not open Updates");
                }
            })
        },
    ))
    .await
}

async fn start_with(launch: Launch) -> anyhow::Result<Guard> {
    start_timed(launch, TIMING).await
}

/// Registration runs in the background, so a missing, slow or failing
/// watcher never delays the caller or removes the item for the session.
async fn start_timed(launch: Launch, timing: Timing) -> anyhow::Result<Guard> {
    let summary = Arc::new(Mutex::new(String::new()));
    let tokens = Arc::new(Tokens::default());
    let name = format!(
        "org.kde.StatusNotifierItem-{}-{}",
        std::process::id(),
        INSTANCE.fetch_add(1, Ordering::Relaxed)
    );
    let connection = zbus::connection::Builder::session()
        .serve_at(
            ITEM_PATH,
            Item {
                summary: summary.clone(),
                tokens: tokens.clone(),
                launch: launch.clone(),
            },
        )
        .serve_at(MENU_PATH, Menu { tokens, launch })
        .name(name.as_str())
        .method_timeout(timing.call_timeout)
        .build()
        .await?;
    // Subscribe before the first registration so a watcher appearing in
    // between is not missed.
    let owners = fdo::DBusProxy::new(&connection)
        .await?
        .receive_name_owner_changed_with_args(&[(0, WATCHER)])
        .await?;
    let watcher = tokio::spawn(keep_registered(
        connection.clone(),
        name.clone(),
        owners,
        timing,
    ));
    Ok(Guard {
        connection: Some(connection),
        watcher,
        summary,
        #[cfg(test)]
        name,
    })
}

/// Register now and with every new watcher. A failure other than "no
/// watcher" is retried with backoff; a new watcher retries at once.
/// Ends with the connection (closed streams end in zbus 6).
async fn keep_registered(
    connection: Connection,
    name: String,
    mut owners: fdo::NameOwnerChangedStream,
    timing: Timing,
) {
    let mut backoff = timing.backoff;
    loop {
        let error = match register(&connection, &name).await {
            Ok(()) => None,
            // No watcher yet: the shell may start after us; its owner
            // change registers the item.
            Err(zbus::Error::FDO(error))
                if matches!(
                    *error,
                    fdo::Error::ServiceUnknown(_) | fdo::Error::NameHasNoOwner(_)
                ) =>
            {
                None
            }
            Err(error) => Some(error),
        };
        let retry = match error {
            None => {
                backoff = timing.backoff;
                None
            }
            Some(error) => {
                tracing::warn!(%error, retry_in = ?backoff, "Could not register the Updates tray item");
                let retry = tokio::time::sleep(backoff);
                backoff = (backoff * 2).min(timing.max_backoff);
                Some(retry)
            }
        };
        // Wait for the retry delay, if any, or a new watcher, whichever is
        // first. A departing watcher cancels the retry: nothing to register
        // with until another one appears.
        let mut retry = retry.map(Box::pin);
        loop {
            let change = match &mut retry {
                Some(delay) => tokio::select! {
                    () = delay => break,
                    change = owners.next() => change,
                },
                None => owners.next().await,
            };
            let Some(change) = change else { return };
            let Ok(args) = change.args() else { continue };
            if args.new_owner().is_some() {
                backoff = timing.backoff;
                break;
            }
            retry = None;
        }
    }
}

async fn register(connection: &Connection, name: &str) -> zbus::Result<()> {
    connection
        .call_method(
            Some(WATCHER),
            "/StatusNotifierWatcher",
            Some(WATCHER),
            "RegisterStatusNotifierItem",
            &name,
        )
        .await
        .map(drop)
}

/// "6 pending · most behind 128 d · reboot needed", or the plain description.
pub(super) fn description(summary: &str) -> String {
    if summary.is_empty() {
        "Review recent system and AI-tool updates".into()
    } else {
        summary.into()
    }
}

/// Tokens from `ProvideXdgActivationToken`, each used by at most one event.
#[derive(Default)]
struct Tokens {
    queue: Mutex<VecDeque<(Instant, String)>>,
    arrived: tokio::sync::Notify,
}
impl Tokens {
    fn provide(&self, token: String) {
        let mut queue = self.queue.lock().unwrap();
        if queue.len() == MAX_QUEUED_TOKENS {
            queue.pop_front();
        }
        queue.push_back((Instant::now(), token));
        drop(queue);
        self.arrived.notify_waiters();
    }
    /// The oldest token provided from `TOKEN_MAX_AGE` before `event` up to
    /// `TOKEN_GRACE` after it. Older ones are discarded; later ones are kept
    /// for the next event.
    fn take(&self, event: Instant) -> Option<String> {
        let mut queue = self.queue.lock().unwrap();
        while let Some(&(provided, _)) = queue.front() {
            if provided > event + TOKEN_GRACE {
                return None;
            }
            let (_, token) = queue.pop_front()?;
            if event.saturating_duration_since(provided) <= TOKEN_MAX_AGE {
                return Some(token);
            }
        }
        None
    }
    /// A queued token, or one arriving within `TOKEN_GRACE` of the event.
    fn for_event(self: &Arc<Self>) -> BoxFuture<'static, Option<String>> {
        let event = Instant::now();
        let ready = self.take(event);
        let tokens = self.clone();
        Box::pin(async move {
            if ready.is_some() {
                return ready;
            }
            loop {
                let arrived = tokens.arrived.notified();
                tokio::pin!(arrived);
                arrived.as_mut().enable();
                // A token provided before `enable` is already queued.
                if let Some(token) = tokens.take(event) {
                    return Some(token);
                }
                if tokio::time::timeout_at(event + TOKEN_GRACE, arrived)
                    .await
                    .is_err()
                {
                    return None;
                }
            }
        })
    }
}

/// Resolve the event's token in the handler, launch without blocking the reply.
fn activate(tokens: &Arc<Tokens>, launch: &Launch) {
    let token = tokens.for_event();
    let launch = launch.clone();
    tokio::spawn(async move { launch(token.await).await });
}

type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

struct Item {
    summary: Arc<Mutex<String>>,
    tokens: Arc<Tokens>,
    launch: Launch,
}
#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    fn activate(&self, _x: i32, _y: i32) {
        activate(&self.tokens, &self.launch);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {}
    /// The host shows `Menu`; there is no self-rendered context menu.
    fn context_menu(&self, _x: i32, _y: i32) -> fdo::Result<()> {
        Err(fdo::Error::UnknownMethod(
            "Not supported, please use `menu`".into(),
        ))
    }
    fn scroll(&self, _delta: i32, _orientation: &str) {}
    fn provide_xdg_activation_token(&self, token: String) {
        self.tokens.provide(token);
    }

    #[zbus(property)]
    fn category(&self) -> &str {
        "SystemServices"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "shelllist-updates"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        TITLE
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(MENU_PATH).expect("static menu path is valid")
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        "shelllist-updates"
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmaps {
        Vec::new()
    }
    #[zbus(property)]
    fn overlay_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Pixmaps {
        Vec::new()
    }
    #[zbus(property)]
    fn attention_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Pixmaps {
        Vec::new()
    }
    #[zbus(property)]
    fn attention_movie_name(&self) -> &str {
        ""
    }
    /// `(sa(iiay)ss)`: icon name, icon pixmaps, title, description.
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Pixmaps, String, String) {
        let summary = self.summary.lock().unwrap();
        (
            String::new(),
            Vec::new(),
            TITLE.into(),
            description(&summary),
        )
    }

    #[zbus(signal)]
    async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn new_attention_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn new_overlay_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn new_icon_theme_path(
        emitter: &SignalEmitter<'_>,
        icon_theme_path: &str,
    ) -> zbus::Result<()>;
}

type Properties = HashMap<String, OwnedVariant>;

/// `(ia{sv}av)`: id, properties and the children's layouts as variants.
#[derive(serde::Serialize, zbus::Type)]
struct Layout {
    id: i32,
    properties: Properties,
    children: Vec<OwnedVariant>,
}

/// The item's non-default dbusmenu properties, filtered as requested.
fn properties(id: i32, names: &[String]) -> Option<Properties> {
    let all: &[(&str, &'static str)] = match id {
        0 => &[("children-display", "submenu")],
        OPEN_ID => &[("label", OPEN_LABEL)],
        _ => return None,
    };
    Some(
        all.iter()
            .filter(|(name, _)| names.is_empty() || names.iter().any(|wanted| wanted == name))
            .map(|(name, value)| (name.to_string(), Str::from_static(value).into()))
            .collect(),
    )
}

fn unknown(what: &str) -> fdo::Error {
    fdo::Error::InvalidArgs(format!("{what} not found"))
}

struct Menu {
    tokens: Arc<Tokens>,
    launch: Launch,
}
impl Menu {
    /// `Ok(false)` for an unknown id; clicking the root is an error.
    fn handle(&self, id: i32, event_id: &str) -> fdo::Result<bool> {
        if properties(id, &[]).is_none() {
            return Ok(false);
        }
        if event_id == "clicked" {
            if id == 0 {
                return Err(fdo::Error::InvalidArgs(
                    "root menu item is not clickable".into(),
                ));
            }
            activate(&self.tokens, &self.launch);
        }
        Ok(true)
    }
}
#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> fdo::Result<(u32, Layout)> {
        let properties_of = |id| properties(id, &property_names).ok_or_else(|| unknown("parentId"));
        let children = if parent_id == 0 && recursion_depth != 0 {
            let child = zbus::Structure::from((
                OPEN_ID,
                properties_of(OPEN_ID)?,
                Vec::<OwnedVariant>::new(),
            ));
            vec![OwnedVariant::try_from(child)?]
        } else {
            Vec::new()
        };
        Ok((
            0,
            Layout {
                id: parent_id,
                properties: properties_of(parent_id)?,
                children,
            },
        ))
    }
    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, Properties)> {
        let ids = if ids.is_empty() {
            vec![0, OPEN_ID]
        } else {
            ids
        };
        ids.into_iter()
            .filter_map(|id| Some((id, properties(id, &property_names)?)))
            .collect()
    }
    fn get_property(&self, id: i32, name: String) -> fdo::Result<OwnedVariant> {
        properties(id, std::slice::from_ref(&name))
            .ok_or_else(|| unknown("id"))?
            .remove(&name)
            .ok_or_else(|| unknown("property"))
    }
    fn event(
        &self,
        id: i32,
        event_id: &str,
        _data: OwnedVariant,
        _timestamp: u32,
    ) -> fdo::Result<()> {
        if self.handle(id, event_id)? {
            Ok(())
        } else {
            Err(unknown("id"))
        }
    }
    fn event_group(&self, events: Vec<(i32, String, OwnedVariant, u32)>) -> fdo::Result<Vec<i32>> {
        if events.is_empty() {
            return Err(fdo::Error::InvalidArgs("Empty events".into()));
        }
        let mut not_found = Vec::new();
        for (id, event_id, _, _) in &events {
            if !self.handle(*id, event_id)? {
                not_found.push(*id);
            }
        }
        if not_found.len() == events.len() {
            return Err(fdo::Error::InvalidArgs(
                "None of the id in the events can be found".into(),
            ));
        }
        Ok(not_found)
    }
    /// Always false: the menu is static, so there is never an update to fetch.
    fn about_to_show(&self, id: i32) -> fdo::Result<bool> {
        properties(id, &[])
            .map(|_| false)
            .ok_or_else(|| unknown("id"))
    }
    fn about_to_show_group(&self, ids: Vec<i32>) -> fdo::Result<(Vec<i32>, Vec<i32>)> {
        let not_found: Vec<i32> = ids
            .iter()
            .copied()
            .filter(|&id| properties(id, &[]).is_none())
            .collect();
        if !ids.is_empty() && not_found.len() == ids.len() {
            return Err(fdo::Error::InvalidArgs(
                "None of the id in the group can be found".into(),
            ));
        }
        Ok((Vec::new(), not_found))
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(signal)]
    async fn items_properties_updated(
        emitter: &SignalEmitter<'_>,
        updated_props: Vec<(i32, Properties)>,
        removed_props: Vec<(i32, Vec<String>)>,
    ) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

#[cfg(test)]
#[path = "tray_tests.rs"]
mod tests;
