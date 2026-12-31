use super::{
    BUS, Cached, LOCATION, Observations, PATH, PublicStatus, Timing, control_request,
    monitor_connection, parse_accepted_location, parse_location_status, read_location,
    state_for_timezone,
};
use crate::{model::LocationSource, state::StateStore};
use chrono::{DateTime, Utc};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::time::sleep;

fn accepted_json(source: &str, latitude: f64) -> String {
    serde_json::json!({"timezone":"Europe/Dublin", "latitude":latitude, "longitude":-6.2,
        "verified_at":1000.0, "source":source, "accuracy_meters":26000.0})
    .to_string()
}

#[test]
fn metadata_is_forward_compatible_but_invalid_evidence_is_rejected() {
    for (source, expected) in [
        ("ip", LocationSource::Ip),
        ("non_ip", LocationSource::NonIp),
        ("", LocationSource::Unknown),
        ("unknown", LocationSource::Unknown),
        ("future_gps", LocationSource::Unknown),
    ] {
        assert_eq!(
            parse_accepted_location(&accepted_json(source, 53.3))
                .unwrap()
                .unwrap()
                .source,
            expected
        );
    }
    let mut legacy: serde_json::Value = serde_json::from_str(&accepted_json("ip", 53.3)).unwrap();
    legacy.as_object_mut().unwrap().remove("source");
    legacy.as_object_mut().unwrap().remove("accuracy_meters");
    let fix = parse_accepted_location(&legacy.to_string())
        .unwrap()
        .unwrap();
    assert_eq!(fix.source, LocationSource::Unknown);
    assert_eq!(fix.accuracy_meters, None);
    for (field, value) in [
        ("latitude", serde_json::json!(91)),
        ("longitude", serde_json::json!(-181)),
        ("timezone", serde_json::json!("invalid")),
        ("verified_at", serde_json::json!(0)),
        ("accuracy_meters", serde_json::json!(-1)),
        ("source", serde_json::json!(123)),
    ] {
        let mut json: serde_json::Value =
            serde_json::from_str(&accepted_json("future", 53.3)).unwrap();
        json[field] = value;
        assert!(
            parse_accepted_location(&json.to_string()).is_err(),
            "{field}"
        );
    }
}

#[test]
fn cached_zone_recomputes_dst_and_fractional_offset_locally() {
    let before = "2026-03-29T00:59:59Z".parse::<DateTime<Utc>>().unwrap();
    let after = "2026-03-29T01:00:00Z".parse::<DateTime<Utc>>().unwrap();
    for (zone, at, offset) in [
        ("Europe/Brussels", before, 3600),
        ("Europe/Brussels", after, 7200),
        ("Asia/Kathmandu", after, 20700),
    ] {
        assert_eq!(
            state_for_timezone(zone, at).unwrap().utc_offset_seconds,
            offset,
            "{zone} at {at}"
        );
    }
    assert!(state_for_timezone("invalid", after).is_err());
}

#[tokio::test(start_paused = true)]
async fn cached_reader_is_lazy_retains_verified_data_and_resets_bounded_backoff() {
    let mut cached = Cached::new("verified");
    let base = Duration::from_secs(2);
    for seconds in [2, 4, 8, 16, 32, 64, 128, 256, 300, 300] {
        assert!(
            cached
                .refresh(async { Err(anyhow::anyhow!("offline")) }, base)
                .await
        );
        assert_eq!(cached.value, "verified");
        assert_eq!(cached.error.as_deref(), Some("offline"));
        assert!(!cached.pending && !cached.retry.ready());
        assert!(
            !cached
                .refresh(async { panic!("idle reader was polled") }, base)
                .await
        );
        let delay = Duration::from_secs(seconds);
        assert_eq!(
            cached.retry.due.unwrap() - tokio::time::Instant::now(),
            delay
        );
        tokio::time::advance(delay).await;
        cached.pending = cached.retry.ready();
        assert!(cached.pending);
    }
    assert!(cached.refresh(async { Ok("updated") }, base).await);
    assert_eq!(cached.value, "updated");
    assert!(cached.error.is_none() && cached.retry.due.is_none());
    assert_eq!(cached.retry.failures, 0);
}

#[test]
fn observation_projection_and_status_keep_availability_and_invalidation_distinct() {
    let mut observed = Observations {
        zone: Cached::new(Some("Europe/Dublin".into())),
        location: Cached::new(super::LocationSnapshot {
            accepted: parse_accepted_location(&accepted_json("ip", 53.3)).unwrap(),
            ..Default::default()
        }),
        status: parse_location_status(br#"{"message":"Checking","accepted_revision":1}"#),
    };
    observed.zone.error = Some("timezone offline".into());
    observed.location.error = Some("location offline".into());
    let now = "2026-10-20T12:00:00Z".parse().unwrap();
    let state = observed.project(now);
    assert!(!state.available);
    assert_eq!(state.error.as_deref(), Some("timezone offline"));
    assert_eq!(state.location_error.as_deref(), Some("location offline"));
    assert_eq!(state.accepted_location.unwrap().latitude, 53.3);
    observed.zone.error = None;
    let state = observed.project(now);
    assert!(state.available);
    // Status is information, not an error; a failed read keeps its reason.
    assert_eq!(state.error, None);
    assert_eq!(state.location_status.as_deref(), Some("Checking"));
    assert_eq!(state.location_error.as_deref(), Some("location offline"));
    observed.location.error = None;
    assert_eq!(observed.project(now).location_error, None);
    for (json, pending) in [
        (r#"{"message":"","accepted_revision":1}"#, false),
        (r#"{"message":"","accepted_revision":2}"#, true),
        (r#"{"message":""}"#, true),
    ] {
        observed.location.pending = false;
        assert!(observed.update_status(parse_location_status(json.as_bytes())));
        assert_eq!(observed.status.message, None);
        assert_eq!(observed.location.pending, pending);
        assert!(!observed.update_status(observed.status.clone()));
        assert_eq!(
            observed.location.pending, pending,
            "unchanged status preserves pending reads"
        );
    }
    assert_eq!(observed.status, PublicStatus::default());
    for bytes in [b"broken".to_vec(), vec![b' '; 4097]] {
        assert_eq!(
            parse_location_status(&bytes).message.as_deref(),
            Some("Location status unavailable")
        );
    }
}

#[derive(Default)]
struct Fixture {
    zone: Mutex<String>,
    accepted: Mutex<String>,
    zone_reads: AtomicUsize,
    accepted_reads: AtomicUsize,
    zone_fails: AtomicBool,
    accepted_fails: AtomicBool,
    control_revision: AtomicUsize,
    control_changes: AtomicBool,
    control_fails: AtomicBool,
    modern: AtomicBool,
    state_reads: AtomicUsize,
}
struct TimeService(Arc<Fixture>);
#[zbus::interface(name = "org.freedesktop.timedate1")]
impl TimeService {
    #[zbus(property)]
    fn timezone(&self) -> zbus::fdo::Result<String> {
        self.0.zone_reads.fetch_add(1, Ordering::SeqCst);
        if self.0.zone_fails.load(Ordering::SeqCst) {
            return Err(zbus::fdo::Error::Failed("temporary failure".into()));
        }
        Ok(self.0.zone.lock().unwrap().clone())
    }
}
struct LocationService(Arc<Fixture>);
#[zbus::interface(name = "org.laufan.LocationTimezone")]
impl LocationService {
    fn get_control(&self) -> zbus::fdo::Result<String> {
        if self.0.control_fails.load(Ordering::SeqCst) {
            return Err(zbus::fdo::Error::Failed("polkit timed out".into()));
        }
        let revision = self.0.control_revision.fetch_add(
            usize::from(self.0.control_changes.load(Ordering::SeqCst)),
            Ordering::SeqCst,
        );
        if revision == 0 {
            return Err(zbus::fdo::Error::UnknownMethod("legacy service".into()));
        }
        Ok(serde_json::json!({
            "available": true, "revision": revision,
            "manual": false, "paused": false, "uncertain": false,
        })
        .to_string())
    }
    fn get_accepted(&self) -> zbus::fdo::Result<String> {
        self.0.accepted_reads.fetch_add(1, Ordering::SeqCst);
        if self.0.accepted_fails.load(Ordering::SeqCst) {
            return Err(zbus::fdo::Error::Failed("temporary failure".into()));
        }
        Ok(self.0.accepted.lock().unwrap().clone())
    }
    fn get_state(&self) -> zbus::fdo::Result<String> {
        if !self.0.modern.load(Ordering::SeqCst) {
            return Err(zbus::fdo::Error::UnknownMethod("legacy service".into()));
        }
        self.0.state_reads.fetch_add(1, Ordering::SeqCst);
        let accepted: serde_json::Value =
            serde_json::from_str(&self.0.accepted.lock().unwrap()).unwrap();
        let revision = self.0.control_revision.load(Ordering::SeqCst);
        Ok(serde_json::json!({
            "accepted": accepted,
            "control": {"available": true, "revision": revision, "manual": false,
                "paused": false, "uncertain": false},
            "status": {"message": "Checking current location…", "accepted_revision": revision},
        })
        .to_string())
    }
    #[zbus(signal)]
    async fn changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        revision: u64,
    ) -> zbus::Result<()>;
}

async fn wait_for(store: &StateStore, expected_zone: &str, latitude: f64) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if store
                .read(|s| {
                    s.timezone.available
                        && s.timezone.timezone == expected_zone
                        && s.timezone
                            .accepted_location
                            .as_ref()
                            .is_some_and(|a| a.latitude == latitude)
                })
                .await
            {
                break;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
async fn changed(server: &zbus::Connection) {
    server
        .emit_signal(
            None::<&str>,
            PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(
                BUS,
                std::collections::HashMap::from([("Timezone", zbus::Variant::from("changed"))]),
                Vec::<String>::new(),
            ),
        )
        .await
        .unwrap();
}
async fn status(path: &Path, revision: u64, message: &str) {
    // Use the same atomic replacement shape as the production writer.
    let next = path.with_extension("next");
    tokio::fs::write(
        &next,
        serde_json::json!({"message":message,"accepted_revision":revision}).to_string(),
    )
    .await
    .unwrap();
    tokio::fs::rename(next, path).await.unwrap();
}

#[tokio::test]
async fn private_bus_monitor_is_idle_locally_and_recovers_updates_failures_and_owner_changes() {
    use tokio::io::AsyncBufReadExt;
    let mut daemon = tokio::process::Command::new("dbus-daemon")
        .args([
            concat!(
                "--config-file=",
                env!("CARGO_MANIFEST_DIR"),
                "/../../test_support/location-session.conf"
            ),
            "--nofork",
            "--print-address=1",
        ])
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let address = tokio::io::BufReader::new(daemon.stdout.take().unwrap())
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap();
    let fixture = Arc::new(Fixture::default());
    *fixture.zone.lock().unwrap() = "Europe/Dublin".into();
    *fixture.accepted.lock().unwrap() = accepted_json("ip", 53.3);
    let server = zbus::connection::Builder::address(address.as_str())
        .name(BUS)
        .name(LOCATION)
        .serve_at(PATH, TimeService(fixture.clone()))
        .serve_at(
            "/org/laufan/LocationTimezone",
            LocationService(fixture.clone()),
        )
        .build()
        .await
        .unwrap();
    let connection = zbus::connection::Builder::address(address.as_str())
        .build()
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("status.json");
    status(&path, 1, "").await;
    let store = StateStore::default();
    let monitor = {
        let store = store.clone();
        let path = path.clone();
        tokio::spawn(async move {
            monitor_connection(
                &connection,
                &store,
                &path,
                Timing {
                    status: Duration::from_millis(15),
                    fallback: Duration::from_secs(60),
                    local: Duration::from_millis(25),
                    retry: Duration::from_millis(30),
                },
            )
            .await
        })
    };
    wait_for(&store, "Europe/Dublin", 53.3).await;
    sleep(Duration::from_millis(50)).await;
    let counts = (
        fixture.zone_reads.load(Ordering::SeqCst),
        fixture.accepted_reads.load(Ordering::SeqCst),
    );
    sleep(Duration::from_millis(100)).await;
    assert_eq!(
        (
            fixture.zone_reads.load(Ordering::SeqCst),
            fixture.accepted_reads.load(Ordering::SeqCst)
        ),
        counts
    );
    // A message-only update is presentation, not a reason to re-authorize/read.
    status(&path, 1, "Pending confirmation").await;
    sleep(Duration::from_millis(50)).await;
    assert_eq!(fixture.accepted_reads.load(Ordering::SeqCst), counts.1);
    // Same outcome, same timezone, new accepted coordinates cannot be missed.
    *fixture.accepted.lock().unwrap() = accepted_json("future_gps", 54.0);
    status(&path, 2, "Pending confirmation").await;
    wait_for(&store, "Europe/Dublin", 54.0).await;
    assert_eq!(
        store
            .read(|s| s.timezone.accepted_location.as_ref().unwrap().source)
            .await,
        LocationSource::Unknown
    );
    assert_eq!(fixture.zone_reads.load(Ordering::SeqCst), counts.0);
    *fixture.zone.lock().unwrap() = "Asia/Kathmandu".into();
    changed(&server).await;
    wait_for(&store, "Asia/Kathmandu", 54.0).await;
    // Read failures retain accepted data and retry even without another revision.
    fixture.accepted_fails.store(true, Ordering::SeqCst);
    status(&path, 3, "").await;
    sleep(Duration::from_millis(60)).await;
    assert_eq!(
        store
            .read(|s| s.timezone.accepted_location.as_ref().unwrap().latitude)
            .await,
        54.0
    );
    *fixture.accepted.lock().unwrap() = accepted_json("non_ip", 55.0);
    fixture.accepted_fails.store(false, Ordering::SeqCst);
    wait_for(&store, "Asia/Kathmandu", 55.0).await;
    fixture.zone_fails.store(true, Ordering::SeqCst);
    changed(&server).await;
    sleep(Duration::from_millis(50)).await;
    assert!(!store.read(|s| s.timezone.available).await);
    fixture.zone_fails.store(false, Ordering::SeqCst);
    wait_for(&store, "Asia/Kathmandu", 55.0).await;
    // timedated may exit normally; no poll should reactivate it.
    server.release_name(BUS).await.unwrap();
    let reads = fixture.zone_reads.load(Ordering::SeqCst);
    sleep(Duration::from_millis(60)).await;
    assert_eq!(fixture.zone_reads.load(Ordering::SeqCst), reads);
    *fixture.zone.lock().unwrap() = "Europe/Brussels".into();
    server.request_name(BUS).await.unwrap();
    wait_for(&store, "Europe/Brussels", 55.0).await;
    server.release_name(LOCATION).await.unwrap();
    sleep(Duration::from_millis(30)).await;
    *fixture.accepted.lock().unwrap() = accepted_json("ip", 56.0);
    server.request_name(LOCATION).await.unwrap();
    wait_for(&store, "Europe/Brussels", 56.0).await;
    monitor.abort();
    let _ = monitor.await;
    fixture.control_revision.store(1, Ordering::SeqCst);
    let snapshot = read_location(&server).await.unwrap();
    assert_eq!(snapshot.accepted.unwrap().latitude, 56.0);
    assert_eq!(snapshot.control.unwrap().revision, 1);
    assert!(
        snapshot.status.is_none(),
        "a legacy authority does not signal"
    );
    fixture.control_changes.store(true, Ordering::SeqCst);
    assert_eq!(
        read_location(&server).await.unwrap_err().to_string(),
        "Location changed during read"
    );
}

#[test]
fn control_methods_name_their_intent_and_keep_older_requests_implicit() {
    let place = serde_json::json!({"name":"Dublin","country":"Ireland","region":"",
        "timezone":"Europe/Dublin","latitude":53.35,"longitude":-6.26});
    let ask = |method: &str, params: serde_json::Value| {
        use bar_api::activity::Request::{
            DetectLocation, ResumeLocation, ReturnToAutomaticLocation, SetManualLocation,
        };
        let request = match bar_api::activity::Request::decode(method, params) {
            Ok(
                SetManualLocation(request)
                | ReturnToAutomaticLocation(request)
                | DetectLocation(request)
                | ResumeLocation(request),
            ) => request,
            other => anyhow::bail!("{other:?}"),
        };
        control_request(bar_api::activity::Method::parse(method).unwrap(), request)
    };
    let request = |method: &str, place: serde_json::Value| {
        ask(
            method,
            serde_json::json!({"request_id":"r","revision":3,"place":place}),
        )
        .map(|json| serde_json::from_str::<serde_json::Value>(&json).unwrap())
    };
    let manual = request("location.setManual", place.clone()).unwrap();
    assert_eq!(manual["place"]["name"], "Dublin");
    assert!(manual.get("intent").is_none());
    let automatic = request("location.returnToAutomatic", serde_json::Value::Null).unwrap();
    assert!(automatic.get("intent").is_none());
    for (method, intent) in [("location.detect", "detect"), ("location.resume", "resume")] {
        assert_eq!(
            request(method, serde_json::Value::Null).unwrap()["intent"],
            intent
        );
        assert!(request(method, place.clone()).is_err());
    }
    assert!(request("location.setManual", serde_json::Value::Null).is_err());
    assert!(request("location.unknown", serde_json::Value::Null).is_err());
    assert!(
        ask(
            "location.detect",
            serde_json::json!({"request_id":"r","revision":3,"intent":"manual"})
        )
        .is_err(),
        "callers cannot name an intent directly"
    );
}

async fn private_bus(
    fixture: &Arc<Fixture>,
) -> (tokio::process::Child, zbus::Connection, zbus::Connection) {
    use tokio::io::AsyncBufReadExt;
    let mut daemon = tokio::process::Command::new("dbus-daemon")
        .args([
            concat!(
                "--config-file=",
                env!("CARGO_MANIFEST_DIR"),
                "/../../test_support/location-session.conf"
            ),
            "--nofork",
            "--print-address=1",
        ])
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let address = tokio::io::BufReader::new(daemon.stdout.take().unwrap())
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap();
    let server = zbus::connection::Builder::address(address.as_str())
        .name(BUS)
        .name(LOCATION)
        .serve_at(PATH, TimeService(fixture.clone()))
        .serve_at(super::LOCATION_PATH, LocationService(fixture.clone()))
        .build()
        .await
        .unwrap();
    let client = zbus::connection::Builder::address(address.as_str())
        .build()
        .await
        .unwrap();
    (daemon, server, client)
}

#[tokio::test]
async fn signalled_authority_is_read_once_per_change_and_invalidated_when_it_leaves() {
    let fixture = Arc::new(Fixture::default());
    *fixture.zone.lock().unwrap() = "Europe/Dublin".into();
    *fixture.accepted.lock().unwrap() = accepted_json("ip", 53.3);
    fixture.modern.store(true, Ordering::SeqCst);
    fixture.control_revision.store(4, Ordering::SeqCst);
    let (_daemon, server, connection) = private_bus(&fixture).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("status.json");
    status(&path, 4, "").await;
    let store = StateStore::default();
    let monitor = {
        let store = store.clone();
        tokio::spawn(async move {
            monitor_connection(
                &connection,
                &store,
                &path,
                Timing {
                    status: Duration::from_millis(15),
                    fallback: Duration::from_secs(60),
                    local: Duration::from_secs(60),
                    retry: Duration::from_millis(30),
                },
            )
            .await
        })
    };
    wait_for(&store, "Europe/Dublin", 53.3).await;
    let state = store.read(|s| s.timezone.clone()).await;
    assert_eq!(state.location_control.unwrap().revision, 4);
    assert_eq!(
        state.location_status.as_deref(),
        Some("Checking current location…"),
        "the authority's own status, not the file's"
    );
    // A signalling authority is not polled: no reads without a signal.
    sleep(Duration::from_millis(100)).await;
    let reads = fixture.state_reads.load(Ordering::SeqCst);
    assert_eq!(reads, 1);
    assert_eq!(fixture.accepted_reads.load(Ordering::SeqCst), 0);
    *fixture.accepted.lock().unwrap() = accepted_json("ip", 54.0);
    fixture.control_revision.store(5, Ordering::SeqCst);
    let emitter = zbus::object_server::SignalEmitter::new(&server, super::LOCATION_PATH).unwrap();
    LocationService::changed(&emitter, 5).await.unwrap();
    wait_for(&store, "Europe/Dublin", 54.0).await;
    assert_eq!(fixture.state_reads.load(Ordering::SeqCst), reads + 1);
    // Losing the authority clears what it said instead of showing it as current.
    server.release_name(LOCATION).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while store.read(|s| s.timezone.location_control.is_some()).await {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        store
            .read(|s| s.timezone.accepted_location.as_ref().map(|a| a.latitude))
            .await,
        Some(54.0),
        "the last accepted place is kept as last known"
    );
    assert_eq!(
        store
            .read(|s| s.timezone.location_error.clone())
            .await
            .as_deref(),
        Some("Location service is not running")
    );
    *fixture.accepted.lock().unwrap() = accepted_json("ip", 55.0);
    server.request_name(LOCATION).await.unwrap();
    wait_for(&store, "Europe/Dublin", 55.0).await;
    assert!(store.read(|s| s.timezone.location_control.is_some()).await);
    monitor.abort();
    let _ = monitor.await;
}

#[tokio::test]
async fn only_a_missing_method_means_a_legacy_authority() {
    let fixture = Arc::new(Fixture::default());
    *fixture.accepted.lock().unwrap() = accepted_json("ip", 53.3);
    fixture.control_revision.store(2, Ordering::SeqCst);
    let (_daemon, server, _client) = private_bus(&fixture).await;
    // A legacy authority without GetState still reads, fenced by GetControl.
    let snapshot = read_location(&server).await.unwrap();
    assert_eq!(snapshot.control.unwrap().revision, 2);
    // A transient GetControl failure is a failed read, not a legacy service:
    // otherwise the accepted fix would be shown without its control state.
    fixture.control_fails.store(true, Ordering::SeqCst);
    let error = read_location(&server).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("polkit timed out"),
        "{error:#}"
    );
    fixture.control_fails.store(false, Ordering::SeqCst);
    fixture.modern.store(true, Ordering::SeqCst);
    let snapshot = read_location(&server).await.unwrap();
    assert_eq!(
        snapshot.status.unwrap().message.as_deref(),
        Some("Checking current location…")
    );
    assert_eq!(fixture.accepted_reads.load(Ordering::SeqCst), 1);
}

#[test]
fn local_offsets_are_recomputed_on_the_minute_and_controls_are_adopted_in_order() {
    let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
    let minute = Duration::from_secs(60);
    assert_eq!(
        super::until_aligned(minute, at("2026-12-20T12:00:30.250Z")),
        Duration::from_millis(29_750)
    );
    assert_eq!(
        super::until_aligned(minute, at("2026-12-20T12:00:00Z")),
        minute
    );
    let control = |revision| crate::model::LocationControl {
        available: true,
        revision,
        manual: false,
        paused: false,
        uncertain: false,
        effective_place: None,
        operation_id: None,
        operation_status: None,
    };
    let mut observed = Observations {
        zone: Cached::new(Some("Europe/Dublin".into())),
        location: Cached::new(super::LocationSnapshot {
            control: Some(control(5)),
            ..Default::default()
        }),
        status: PublicStatus::default(),
    };
    let older = super::LocationSnapshot {
        control: Some(control(4)),
        ..Default::default()
    };
    assert!(
        !observed.adopt(older),
        "a late control reply never rolls back"
    );
    let newer = super::LocationSnapshot {
        control: Some(control(6)),
        ..Default::default()
    };
    observed.location.error = Some("offline".into());
    assert!(observed.adopt(newer.clone()));
    assert!(observed.location.error.is_none());
    assert!(!observed.adopt(newer), "unchanged");
}
