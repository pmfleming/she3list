use std::{path::Path, time::Duration};

use anyhow::{Context, Result};
use chrono::{DateTime, Offset, Utc};
use chrono_tz::Tz;
use futures::{StreamExt, TryFutureExt};
use tokio::{
    io::AsyncReadExt,
    time::{Instant, sleep},
};

use crate::{
    model::{AcceptedLocation, LocationControl, TimezoneState},
    state::StateStore,
};

const BUS: &str = "org.freedesktop.timedate1";
const PATH: &str = "/org/freedesktop/timedate1";
const LOCATION: &str = "org.laufan.LocationTimezone";
const LOCATION_PATH: &str = "/org/laufan/LocationTimezone";
const STATUS: &str = "/run/location-timezone/status.json";

pub(crate) async fn monitor(store: StateStore) {
    loop {
        let result = match zbus::Connection::system().await {
            Ok(connection) => {
                monitor_connection(&connection, &store, Path::new(STATUS), Timing::default()).await
            }
            Err(error) => Err(error.into()),
        };
        if let Err(error) = result {
            let error = format!("{error:#}");
            store
                .update_timezone(TimezoneState {
                    location_error: Some(error.clone()),
                    error: Some(error),
                    accepted_location: store.read(|s| s.timezone.accepted_location.clone()).await,
                    ..TimezoneState::default()
                })
                .await;
        }
        sleep(Duration::from_secs(3)).await;
    }
}

#[derive(Clone, Copy)]
struct Timing {
    /// Status file poll for an authority that cannot signal changes.
    status: Duration,
    /// Slow safety poll once the authority signals its changes.
    fallback: Duration,
    /// Local offsets are recomputed on multiples of this, so on the minute.
    local: Duration,
    retry: Duration,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            status: Duration::from_secs(2),
            fallback: Duration::from_secs(60),
            local: Duration::from_secs(60),
            retry: Duration::from_secs(5),
        }
    }
}

/// Time until the next multiple of `period` since the epoch. For a minute this
/// is the next minute boundary, where every offset change takes effect.
fn until_aligned(period: Duration, now: DateTime<Utc>) -> Duration {
    let period = period.as_millis().max(1);
    let now = u128::try_from(now.timestamp_millis()).unwrap_or_default();
    Duration::from_millis(u64::try_from(period - now % period).unwrap_or(1))
}
#[derive(Default)]
struct Retry {
    due: Option<Instant>,
    failures: u32,
}
impl Retry {
    fn ready(&self) -> bool {
        self.due.is_some_and(|due| due <= Instant::now())
    }
    fn completed(&mut self, success: bool, base: Duration) {
        if success {
            *self = Self::default();
        } else {
            let delay = base
                .saturating_mul(2_u32.pow(self.failures))
                .min(Duration::from_secs(300));
            self.failures = (self.failures + 1).min(16);
            self.due = Some(Instant::now() + delay);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct PublicStatus {
    message: Option<String>,
    revision: Option<u64>,
}

// Both readers retain verified values on failure and only retry when invalidated or due.
struct Cached<T> {
    value: T,
    error: Option<String>,
    retry: Retry,
    pending: bool,
}
impl<T> Cached<T> {
    fn new(value: T) -> Self {
        Self {
            value,
            error: None,
            retry: Retry::default(),
            pending: true,
        }
    }

    async fn refresh(
        &mut self,
        read: impl std::future::Future<Output = Result<T>>,
        base: Duration,
    ) -> bool {
        if !self.pending {
            return false;
        }
        let result = read.await;
        self.pending = false;
        self.retry.completed(result.is_ok(), base);
        match result {
            Ok(value) => {
                self.value = value;
                self.error = None;
            }
            Err(error) => {
                let message = format!("{error:#}");
                // Once per distinct failure: a retry loop must not flood the journal.
                if self.error.as_ref() != Some(&message) {
                    tracing::warn!(error = %message, "timezone or location read failed; retaining verified data");
                }
                self.error = Some(message);
            }
        }
        true
    }
}

/// What the authority last told this session. `status` is present when it
/// came from `GetState`, which also means the authority signals its changes.
#[derive(Clone, Debug, Default, PartialEq)]
struct LocationSnapshot {
    accepted: Option<AcceptedLocation>,
    control: Option<LocationControl>,
    status: Option<PublicStatus>,
}
impl LocationSnapshot {
    fn revision(&self) -> Option<u64> {
        self.control.as_ref().map(|control| control.revision)
    }
}

/// Snapshots read by a control call, handed to the monitor so it stays the
/// only writer of the timezone state.
fn controlled() -> &'static tokio::sync::watch::Sender<Option<LocationSnapshot>> {
    static LATEST: std::sync::OnceLock<tokio::sync::watch::Sender<Option<LocationSnapshot>>> =
        std::sync::OnceLock::new();
    LATEST.get_or_init(|| tokio::sync::watch::channel(None).0)
}

struct Observations {
    zone: Cached<Option<String>>,
    location: Cached<LocationSnapshot>,
    status: PublicStatus,
}
impl Observations {
    fn project(&self, now: DateTime<Utc>) -> TimezoneState {
        let mut state = self
            .zone
            .value
            .as_deref()
            .and_then(|name| state_for_timezone(name, now).ok())
            .unwrap_or_default();
        // Cached timezone data is useful for recovery, but a failed read is not verified.
        state.available &= self.zone.error.is_none();
        state.error = self.zone.error.clone();
        state.location_status = self.status().message.clone();
        state.location_error = self.location.error.clone();
        state.accepted_location = self.location.value.accepted.clone();
        state.location_control = self.location.value.control.clone();
        state
    }

    /// The authority's own status when it reports one, else the public file.
    fn status(&self) -> &PublicStatus {
        self.location.value.status.as_ref().unwrap_or(&self.status)
    }

    /// Whether the authority announces its changes, so polling can be slow.
    fn signalled(&self) -> bool {
        self.location.value.status.is_some() && self.location.error.is_none()
    }

    fn update_status(&mut self, next: PublicStatus) -> bool {
        if next == self.status {
            return false;
        }
        // Revisions catch accepted updates even if checking -> empty happened between polls.
        // A same-revision message change is presentation only; legacy messages still work.
        self.location.pending |= next.revision != self.status.revision || next.revision.is_none();
        let shown = !self.signalled();
        self.status = next;
        shown
    }

    /// Adopt a snapshot a control call read, unless a newer one is cached.
    fn adopt(&mut self, snapshot: LocationSnapshot) -> bool {
        if snapshot.revision() < self.location.value.revision() || snapshot == self.location.value {
            return false;
        }
        self.location.value = snapshot;
        self.location.error = None;
        true
    }

    /// The authority left the bus: what it said is no longer current.
    fn location_lost(&mut self) -> bool {
        self.location.value.control = None;
        self.location.value.status = None;
        self.location.error = Some("Location service is not running".into());
        true
    }
}

async fn monitor_connection(
    connection: &zbus::Connection,
    store: &StateStore,
    status_path: &Path,
    timing: Timing,
) -> Result<()> {
    // Subscribe before reading. No listener needs periodic service activation.
    let properties: zbus::Proxy<'_> = zbus::proxy::Builder::new(connection)
        .destination(BUS)
        .path(PATH)
        .interface("org.freedesktop.DBus.Properties")
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let mut changes = properties.receive_signal("PropertiesChanged").await?;
    let authority: zbus::Proxy<'_> = zbus::proxy::Builder::new(connection)
        .destination(LOCATION)
        .path(LOCATION_PATH)
        .interface(LOCATION)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let mut location_changes = authority.receive_signal("Changed").await?;
    let dbus = zbus::fdo::DBusProxy::new(connection).await?;
    let mut owners = dbus.receive_name_owner_changed().await?;
    let mut controlled = controlled().subscribe();
    let mut observed = Observations {
        status: location_status(status_path).await,
        zone: Cached::new(None),
        location: Cached::new(LocationSnapshot {
            accepted: store.read(|s| s.timezone.accepted_location.clone()).await,
            ..LocationSnapshot::default()
        }),
    };
    let mut dirty = true;
    let mut poll = Instant::now() + timing.status;
    loop {
        dirty |= observed
            .zone
            .refresh(read_timezone(connection).map_ok(Some), timing.retry)
            .await;
        dirty |= observed
            .location
            .refresh(read_location(connection), timing.retry)
            .await;
        if dirty {
            store.update_timezone(observed.project(Utc::now())).await;
            dirty = false;
        }
        tokio::select! {
            signal = changes.next() => {
                let signal = signal.context("timedate1 property stream ended")?;
                observed.zone.pending |= timezone_changed(&signal)?;
            }
            // One authorized read per announced change.
            signal = location_changes.next() => {
                signal.context("location change stream ended")?;
                observed.location.pending = true;
            }
            changed = controlled.changed() => {
                changed.context("location control channel ended")?;
                if let Some(snapshot) = controlled.borrow_and_update().clone() {
                    dirty |= observed.adopt(snapshot);
                }
            }
            signal = owners.next() => {
                let signal = signal.context("D-Bus owner stream ended")?;
                let args = signal.args()?;
                let name = args.name().as_str();
                // Idle timedated disappearance is normal, not an error or reason
                // to reactivate it. Re-read when an external caller starts it.
                if args.new_owner().as_ref().is_some() {
                    observed.zone.pending |= name == BUS;
                    observed.location.pending |= name == LOCATION;
                } else if name == LOCATION {
                    dirty |= observed.location_lost();
                }
            }
            () = sleep(until_aligned(timing.local, Utc::now())) => dirty = true,
            () = tokio::time::sleep_until(poll) => {
                dirty |= observed.update_status(location_status(status_path).await);
                observed.zone.pending |= observed.zone.retry.ready();
                observed.location.pending |= observed.location.retry.ready();
                poll = Instant::now()
                    + if observed.signalled() { timing.fallback } else { timing.status };
            }
        }
    }
}

fn timezone_changed(signal: &zbus::Message) -> Result<bool> {
    let (interface, changed, invalidated): (
        String,
        std::collections::HashMap<String, zbus::OwnedVariant>,
        Vec<String>,
    ) = signal.body().deserialize()?;
    Ok(interface == BUS
        && (changed.contains_key("Timezone") || invalidated.iter().any(|s| s == "Timezone")))
}

/// Only a missing method means an older authority; any other failure is a
/// failed read and is reported, not mistaken for a legacy service.
fn unknown_method(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|cause| match cause.downcast_ref::<zbus::Error>() {
            Some(zbus::Error::MethodError(name, ..)) => {
                name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod"
            }
            Some(zbus::Error::FDO(error)) => matches!(**error, zbus::fdo::Error::UnknownMethod(_)),
            _ => false,
        })
}

async fn read_location(connection: &zbus::Connection) -> Result<LocationSnapshot> {
    match location_call(connection, "GetState", None).await {
        Ok(json) => parse_state(&json),
        Err(error) if unknown_method(&error) => read_legacy_location(connection).await,
        Err(error) => Err(error),
    }
}

// Read the control revision on both sides of the accepted fix. An older service
// without GetControl remains supported; a torn snapshot is retried.
async fn read_legacy_location(connection: &zbus::Connection) -> Result<LocationSnapshot> {
    let control = match read_control(connection).await {
        Ok(control) => Some(control),
        Err(error) if unknown_method(&error) => None,
        Err(error) => return Err(error),
    };
    let accepted = accepted_location(connection).await?;
    if let Some(before) = &control {
        anyhow::ensure!(
            read_control(connection).await?.revision == before.revision,
            "Location changed during read"
        );
    }
    Ok(LocationSnapshot {
        accepted,
        control,
        status: None,
    })
}

fn parse_state(json: &str) -> Result<LocationSnapshot> {
    #[derive(serde::Deserialize)]
    struct Status {
        message: String,
        accepted_revision: Option<u64>,
    }
    #[derive(serde::Deserialize)]
    struct State {
        accepted: Option<AcceptedLocation>,
        control: LocationControl,
        status: Status,
    }
    anyhow::ensure!(json.len() <= 16384, "Location state response too large");
    let state: State = serde_json::from_str(json)?;
    if let Some(accepted) = &state.accepted {
        validate_accepted(accepted)?;
    }
    if let Some(place) = &state.control.effective_place {
        place.validate()?;
    }
    Ok(LocationSnapshot {
        accepted: state.accepted,
        control: Some(state.control),
        status: Some(public_status(
            &state.status.message,
            state.status.accepted_revision,
        )),
    })
}

pub(crate) async fn read_control(
    connection: &zbus::Connection,
) -> Result<crate::model::LocationControl> {
    let json = location_call(connection, "GetControl", None).await?;
    parse_control(&json)
}
fn parse_control(json: &str) -> Result<crate::model::LocationControl> {
    anyhow::ensure!(json.len() <= 8192, "Location control response too large");
    let result: crate::model::LocationControl = serde_json::from_str(json)?;
    if let Some(place) = &result.effective_place {
        place.validate()?;
    }
    Ok(result)
}
async fn location_call(
    connection: &zbus::Connection,
    method: &str,
    params: Option<String>,
) -> Result<String> {
    tokio::time::timeout(
        Duration::from_secs(if params.is_some() { 30 } else { 5 }),
        async {
            let proxy = zbus::Proxy::new(connection, LOCATION, LOCATION_PATH, LOCATION).await?;
            Ok::<_, anyhow::Error>(if let Some(params) = params {
                proxy.call(method, &(params,)).await?
            } else {
                proxy.call(method, &()).await?
            })
        },
    )
    .await
    .context("Location request timed out; read status before any retry")?
}
pub(crate) async fn location_control(
    store: &StateStore,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value> {
    let connection = zbus::Connection::system().await?;
    let value = if method == "location.status" {
        read_control(&connection).await?
    } else {
        let json = location_call(
            &connection,
            "SetLocationPolicy",
            Some(control_request(method, params)?),
        )
        .await?;
        let value = parse_control(&json)?;
        // The reply must not race the next snapshot: publish the outcome first.
        match read_location(&connection).await {
            Ok(snapshot) => publish_controlled(store, snapshot).await,
            Err(error) => tracing::warn!(%error, "location state unavailable after control"),
        }
        value
    };
    Ok(serde_json::json!({"location_control":value}))
}

/// Hand a freshly read snapshot to the monitor and wait (briefly) until the
/// published timezone state carries it.
async fn publish_controlled(store: &StateStore, snapshot: LocationSnapshot) {
    let mut events = store.subscribe_domains(&[crate::protocol::stream::TIMEZONE]);
    let revision = snapshot.revision();
    controlled().send_replace(Some(snapshot));
    let published = async {
        while store
            .read(|s| s.timezone.location_control.as_ref().map(|c| c.revision))
            .await
            < revision
        {
            if let Err(tokio::sync::broadcast::error::RecvError::Closed) = events.recv().await {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), published).await;
}

/// The authority's `SetLocationPolicy` argument for one activity method.
pub(crate) fn control_request(method: &str, params: serde_json::Value) -> Result<String> {
    #[derive(serde::Deserialize, serde::Serialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        request_id: String,
        revision: u64,
        place: Option<crate::location_place::Place>,
        // Manual and automatic stay implicit so older authorities accept them.
        #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
        intent: Option<&'static str>,
    }
    let mut request: Request = serde_json::from_value(params)?;
    match method {
        "location.setManual" => request
            .place
            .as_mut()
            .context("Manual location requires a place")?
            .validate()?,
        "location.returnToAutomatic" | "location.detect" | "location.resume" => {
            anyhow::ensure!(
                request.place.is_none(),
                "Only a manual location takes a place"
            );
            request.intent = match method {
                "location.detect" => Some("detect"),
                "location.resume" => Some("resume"),
                _ => None,
            };
        }
        _ => anyhow::bail!("Unknown location operation"),
    }
    Ok(serde_json::to_string(&request)?)
}

async fn accepted_location(connection: &zbus::Connection) -> Result<Option<AcceptedLocation>> {
    parse_accepted_location(&location_call(connection, "GetAccepted", None).await?)
}

fn parse_accepted_location(json: &str) -> Result<Option<AcceptedLocation>> {
    anyhow::ensure!(json.len() <= 4096, "accepted location response too large");
    let location: Option<AcceptedLocation> = serde_json::from_str(json)?;
    if let Some(fix) = &location {
        validate_accepted(fix)?;
    }
    Ok(location)
}

fn validate_accepted(fix: &AcceptedLocation) -> Result<()> {
    anyhow::ensure!(
        (-90.0..=90.0).contains(&fix.latitude)
            && (-180.0..=180.0).contains(&fix.longitude)
            && fix.verified_at.is_finite()
            && fix.verified_at > 0.0
            && fix.timezone.parse::<Tz>().is_ok()
            && fix
                .accuracy_meters
                .is_none_or(|a| a.is_finite() && a >= 0.0),
        "invalid accepted location"
    );
    Ok(())
}

async fn read_timezone(connection: &zbus::Connection) -> Result<String> {
    tokio::time::timeout(Duration::from_secs(5), async {
        let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(connection)
            .destination(BUS)
            .path(PATH)
            .interface(BUS)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        let name: String = proxy
            .get_property("Timezone")
            .await
            .context("read system timezone")?;
        name.parse::<Tz>().context("parse system timezone")?;
        Ok(name)
    })
    .await
    .context("system timezone read timed out")?
}

async fn location_status(path: &Path) -> PublicStatus {
    let Ok(file) = tokio::fs::File::open(path).await else {
        return PublicStatus::default();
    };
    let mut bytes = Vec::new();
    if file.take(4097).read_to_end(&mut bytes).await.is_err() {
        return PublicStatus::default();
    }
    parse_location_status(&bytes)
}

fn parse_location_status(bytes: &[u8]) -> PublicStatus {
    #[derive(serde::Deserialize)]
    struct Status {
        message: String,
        #[serde(default)]
        accepted_revision: Option<u64>,
    }
    if bytes.len() <= 4096
        && let Ok(status) = serde_json::from_slice::<Status>(bytes)
    {
        public_status(&status.message, status.accepted_revision)
    } else {
        PublicStatus {
            message: Some("Location status unavailable".into()),
            revision: None,
        }
    }
}

fn public_status(message: &str, revision: Option<u64>) -> PublicStatus {
    PublicStatus {
        message: (!message.trim().is_empty()).then(|| message.chars().take(300).collect()),
        revision,
    }
}

fn state_for_timezone(timezone: &str, instant: DateTime<Utc>) -> Result<TimezoneState> {
    let zone: Tz = timezone
        .parse()
        .with_context(|| format!("parse timezone {timezone}"))?;
    let now = instant.with_timezone(&zone);
    Ok(TimezoneState {
        available: true,
        timezone: timezone.into(),
        city: timezone
            .rsplit('/')
            .next()
            .unwrap_or(timezone)
            .replace('_', " "),
        abbreviation: now.format("%Z").to_string(),
        utc_offset_seconds: now.offset().fix().local_minus_utc(),
        timezone_region_ids: crate::timezone_regions::ids_for_offset(
            now.offset().fix().local_minus_utc(),
            instant,
        ),
        accepted_location: None,
        location_control: None,
        location_status: None,
        location_error: None,
        error: None,
    })
}

#[cfg(test)]
mod tests;
