use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tempfile::TempDir;

fn network(id: &str) -> Network {
    Network {
        owner: ":1.2".into(),
        active: vec![id.into()],
        primary: id.into(),
    }
}
pub(super) fn fix(source: Source) -> Fix {
    Fix {
        latitude: 53.3498,
        longitude: -6.2603,
        timestamp: wall_time(),
        source,
        accuracy: 1000.0,
    }
}
fn zones() -> Zones {
    Zones::from_table("L Europe/Dublin Eire\n")
}
struct Fake {
    network: Mutex<Network>,
    zone: Mutex<String>,
    geo: Mutex<Fix>,
    ip_fix: Mutex<Fix>,
    geo_failed: AtomicBool,
    observe_delay: Duration,
    observe_calls: AtomicUsize,
    vpn: AtomicBool,
    vpn_on_observation: usize,
    geo_delay: Duration,
    geo_changes_network: AtomicBool,
    pending_geo: AtomicBool,
    geo_live: AtomicBool,
    geo_calls: AtomicUsize,
    pending_ip: AtomicBool,
    ip_live: AtomicBool,
    ip_calls: AtomicUsize,
    ip_unavailable: AtomicBool,
    limited: AtomicBool,
    cancel_on_ip: Mutex<Option<watch::Sender<Control>>>,
    calls: AtomicUsize,
    lost_reply: AtomicBool,
    wrong_readback: AtomicBool,
}
impl Default for Fake {
    fn default() -> Self {
        Self {
            network: Mutex::new(network("a")),
            zone: Mutex::new("America/Edmonton".into()),
            geo: Mutex::new(fix(Source::NonIp)),
            ip_fix: Mutex::new(fix(Source::Ip)),
            geo_failed: AtomicBool::new(false),
            observe_delay: Duration::ZERO,
            observe_calls: AtomicUsize::new(0),
            vpn: AtomicBool::new(false),
            vpn_on_observation: usize::MAX,
            geo_delay: Duration::ZERO,
            geo_changes_network: AtomicBool::new(false),
            pending_geo: AtomicBool::new(false),
            geo_live: AtomicBool::new(false),
            geo_calls: AtomicUsize::new(0),
            pending_ip: AtomicBool::new(false),
            ip_live: AtomicBool::new(false),
            ip_calls: AtomicUsize::new(0),
            ip_unavailable: AtomicBool::new(false),
            limited: AtomicBool::new(false),
            cancel_on_ip: Mutex::new(None),
            calls: AtomicUsize::new(0),
            lost_reply: AtomicBool::new(false),
            wrong_readback: AtomicBool::new(false),
        }
    }
}
struct Live<'a>(&'a AtomicBool);
impl Drop for Live<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}
impl Backend for Fake {
    async fn observe(&self) -> Result<Observation> {
        let calls = self.observe_calls.fetch_add(1, Ordering::SeqCst) + 1;
        if calls >= self.vpn_on_observation {
            self.vpn.store(true, Ordering::SeqCst);
        }
        if !self.observe_delay.is_zero() {
            tokio::time::sleep(self.observe_delay).await;
        }
        let blocked = self.vpn.load(Ordering::SeqCst).then_some(Blocked::Vpn);
        Ok(Observation {
            network: blocked
                .is_none()
                .then(|| self.network.lock().unwrap().clone()),
            sleeping: false,
            blocked,
            connectivity: 4,
            state: 70,
        })
    }
    async fn timezone(&self) -> Result<String> {
        Ok(self.zone.lock().unwrap().clone())
    }
    async fn set_timezone(&self, zone: &str) -> Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if !self.wrong_readback.load(Ordering::SeqCst) {
            *self.zone.lock().unwrap() = zone.into();
        }
        anyhow::ensure!(
            !self.lost_reply.load(Ordering::SeqCst),
            "reply lost after applying"
        );
        Ok(())
    }
    async fn geoclue(&self, _: f64) -> Result<Fix> {
        self.geo_calls.fetch_add(1, Ordering::SeqCst);
        self.geo_live.store(true, Ordering::SeqCst);
        let _live = Live(&self.geo_live);
        if !self.geo_delay.is_zero() {
            tokio::time::sleep(self.geo_delay).await;
        }
        if self.pending_geo.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        anyhow::ensure!(
            !self.geo_failed.load(Ordering::SeqCst),
            "GeoClue unavailable"
        );
        if self.geo_changes_network.load(Ordering::SeqCst) {
            *self.network.lock().unwrap() = network("changed");
        }
        let mut fix = self.geo.lock().unwrap().clone();
        fix.timestamp = wall_time();
        Ok(fix)
    }
    async fn ip(&self) -> http::LookupResult {
        assert!(self.geo_calls.load(Ordering::SeqCst) > 0);
        assert!(
            !self.geo_live.load(Ordering::SeqCst),
            "IP must follow GeoClue"
        );
        self.ip_calls.fetch_add(1, Ordering::SeqCst);
        self.ip_live.store(true, Ordering::SeqCst);
        let _live = Live(&self.ip_live);
        if self.pending_ip.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if let Some(sender) = self.cancel_on_ip.lock().unwrap().as_ref() {
            sender.send_modify(|c| {
                c.epoch += 1;
                c.shutdown = true;
            });
        }
        if self.limited.load(Ordering::SeqCst) {
            return http::LookupResult::Limited(Duration::from_secs(7200));
        }
        if self.ip_unavailable.load(Ordering::SeqCst) {
            return http::LookupResult::Unavailable;
        }
        let mut fix = self.ip_fix.lock().unwrap().clone();
        fix.timestamp = wall_time();
        http::LookupResult::Fix(fix)
    }
}
pub(super) async fn authority(backend: &impl Backend) -> (TempDir, Authority) {
    let dir = tempfile::tempdir().unwrap();
    let mut a = reopen(&dir, backend).await;
    a.schedule.observe(Some(network("a")), Instant::now());
    (dir, a)
}
async fn reopen(dir: &TempDir, backend: &impl Backend) -> Authority {
    Authority::new(
        Storage::new(dir.path().join("state"), dir.path().join("run")),
        zones(),
        backend,
    )
    .await
    .unwrap()
}
async fn check(a: &mut Authority, backend: &impl Backend) {
    let (_sender, mut control) = watch::channel(Control::default());
    a.check(backend, &mut control).await.unwrap();
}

async fn run_for(a: &mut Authority, backend: &impl Backend, seconds: u64, initial: Control) {
    let (sender, control) = watch::channel(initial);
    let stop = async {
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        sender.send_modify(|c| c.shutdown = true);
    };
    let (result, ()) = tokio::join!(a.run(backend, control), stop);
    result.unwrap();
}

fn manual_request(revision: u64, id: &str) -> super::control::Request {
    super::control::Request {
        request_id: id.into(),
        revision,
        place: Some(crate::location_place::Place {
            name: "Dublin".into(),
            country: "Ireland".into(),
            region: String::new(),
            timezone: "Europe/Dublin".into(),
            latitude: 53.3498,
            longitude: -6.2603,
        }),
        intent: None,
    }
}
#[tokio::test]
async fn manual_and_automatic_are_durable_and_do_not_replay() {
    let backend = Fake::default();
    let (dir, mut a) = authority(&backend).await;
    let (_sender, control) = watch::channel(Control::default());
    let request = manual_request(0, "manual-one");
    a.apply_control(&backend, &control, 1000, request.clone())
        .await
        .unwrap();
    assert!(a.state.manual);
    assert_eq!(a.state.accepted.as_ref().unwrap().source, Source::Manual);
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    a.apply_control(&backend, &control, 1000, request.clone())
        .await
        .unwrap();
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    assert!(
        a.apply_control(&backend, &control, 1001, request)
            .await
            .is_err()
    );
    let mut restarted = reopen(&dir, &backend).await;
    assert!(restarted.state.manual);
    let revision = restarted.state.accepted_revision;
    restarted
        .apply_control(
            &backend,
            &control,
            1000,
            super::control::Request {
                request_id: "automatic".into(),
                revision,
                place: None,
                intent: None,
            },
        )
        .await
        .unwrap();
    assert!(!restarted.state.manual);
    assert_eq!(
        restarted.state.accepted.as_ref().unwrap().source,
        Source::Manual,
        "retain last effective place until acquisition succeeds"
    );
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
}
fn intent_request(
    revision: u64,
    id: &str,
    intent: super::control::Intent,
) -> super::control::Request {
    super::control::Request {
        request_id: id.into(),
        revision,
        place: None,
        intent: Some(intent),
    }
}

#[test]
fn intents_are_optional_and_only_manual_takes_a_place() {
    use super::control::{Intent, Request};
    let legacy: Request =
        serde_json::from_str(r#"{"request_id":"a","revision":1,"place":null}"#).unwrap();
    assert_eq!(legacy.intent().unwrap(), Intent::Automatic);
    assert_eq!(
        serde_json::to_string(&legacy).unwrap(),
        r#"{"request_id":"a","revision":1,"place":null}"#,
        "receipts written without an intent keep their shape"
    );
    assert_eq!(manual_request(1, "m").intent().unwrap(), Intent::Manual);
    let detect: Request =
        serde_json::from_str(r#"{"request_id":"d","revision":1,"place":null,"intent":"detect"}"#)
            .unwrap();
    assert_eq!(detect.intent().unwrap(), Intent::Detect);
    for intent in [Intent::Automatic, Intent::Detect, Intent::Resume] {
        let mut request = manual_request(1, "x");
        request.intent = Some(intent);
        assert!(request.intent().is_err(), "{intent:?} with a place");
    }
    let mut request = intent_request(1, "x", Intent::Manual);
    assert!(request.intent().is_err(), "manual without a place");
    request.intent = Some(Intent::Resume);
    assert!(request.intent().is_ok());
}

#[tokio::test]
async fn detect_rearms_a_completed_check_with_fresh_evidence_only_in_automatic() {
    use super::control::Intent;
    let backend = Fake::default();
    let (_dir, mut a) = authority(&backend).await;
    check(&mut a, &backend).await;
    assert!(
        !a.schedule
            .ready(Instant::now() + Duration::from_secs(86400))
    );
    let (_sender, control) = watch::channel(Control::default());
    let revision = a.state.accepted_revision;
    let before = wall_time();
    a.apply_control(
        &backend,
        &control,
        1000,
        intent_request(revision, "detect", Intent::Detect),
    )
    .await
    .unwrap();
    assert_eq!(a.state.accepted_revision, revision + 1);
    assert!(a.schedule.ready(Instant::now()), "check runs now");
    assert!(a.schedule.network_since.unwrap() >= before.floor());
    // A lost reply is answered from the receipt, not by detecting twice.
    a.apply_control(
        &backend,
        &control,
        1000,
        intent_request(revision, "detect", Intent::Detect),
    )
    .await
    .unwrap();
    assert_eq!(a.state.accepted_revision, revision + 1);
    a.apply_control(
        &backend,
        &control,
        1000,
        manual_request(revision + 1, "pin"),
    )
    .await
    .unwrap();
    let error = a
        .apply_control(
            &backend,
            &control,
            1000,
            intent_request(a.state.accepted_revision, "again", Intent::Detect),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("manually"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn resume_accepts_the_system_timezone_and_clears_every_pause() {
    use super::control::Intent;
    for (paused, write_pending, manual) in [
        (true, false, false),
        (false, true, false),
        (true, true, true),
    ] {
        let backend = Fake::default();
        let (dir, mut a) = authority(&backend).await;
        check(&mut a, &backend).await;
        *backend.zone.lock().unwrap() = "Asia/Tokyo".into();
        a.state.paused = paused;
        a.state.write_pending = write_pending;
        a.state.manual = manual;
        a.storage.save(&a.state).await.unwrap();
        let (_sender, control) = watch::channel(Control::default());
        let revision = a.state.accepted_revision;
        for intent in [Intent::Detect, Intent::Automatic] {
            assert!(
                a.apply_control(
                    &backend,
                    &control,
                    1000,
                    intent_request(revision, "x", intent)
                )
                .await
                .is_err(),
                "{intent:?} while paused"
            );
        }
        let calls = backend.calls.load(Ordering::SeqCst);
        a.apply_control(
            &backend,
            &control,
            1000,
            intent_request(revision, "resume", Intent::Resume),
        )
        .await
        .unwrap();
        assert_eq!(backend.calls.load(Ordering::SeqCst), calls, "no write");
        let saved = reopen(&dir, &backend).await.state;
        assert!(!saved.paused && !saved.write_pending && !saved.manual);
        assert_eq!(saved.expected_timezone.as_deref(), Some("Asia/Tokyo"));
        assert_eq!(saved.accepted_revision, revision + 1);
        assert_eq!(a.baseline, "Asia/Tokyo");
        assert!(a.schedule.ready(Instant::now() + Duration::from_secs(10)));
    }
}

#[tokio::test]
async fn queued_manual_cancels_inflight_automatic_acquisition() {
    let backend = Fake::default();
    backend.pending_geo.store(true, Ordering::SeqCst);
    let (_dir, mut a) = authority(&backend).await;
    a.schedule.due = Some(Instant::now());
    let (sender, receiver) = watch::channel(Control::default());
    let (commands, queue) = tokio::sync::mpsc::channel(1);
    a.commands = Some(queue);
    let submit = async {
        while !backend.geo_live.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        let (reply, received) = tokio::sync::oneshot::channel();
        commands
            .send(super::control::Command {
                uid: 1000,
                request: manual_request(0, "interrupt"),
                reply,
            })
            .await
            .unwrap();
        sender.send_modify(|c| c.epoch += 1);
        received.await.unwrap().unwrap();
        sender.send_modify(|c| c.shutdown = true);
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(a.run(&backend, receiver), submit)
    })
    .await
    .unwrap();
    result.unwrap();
    assert!(a.state.manual);
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    assert!(!backend.geo_live.load(Ordering::SeqCst));
}

#[test]
fn invalid_stale_future_and_unresolved_evidence_are_retry_not_disagreement() {
    let z = zones();
    let now = wall_time();
    let start = now - 1.0;
    for source in [Source::Ip, Source::NonIp, Source::Unknown] {
        for scenario in [
            "old",
            "future",
            "nan",
            "negative_accuracy",
            "latitude",
            "longitude",
            "boundary",
        ] {
            let mut geo = fix(source);
            match scenario {
                "old" => geo.timestamp = start.floor() - 1.0,
                "future" => geo.timestamp = now + 6.0,
                "nan" => geo.accuracy = f64::NAN,
                "negative_accuracy" => geo.accuracy = -1.0,
                "latitude" => geo.latitude = 91.0,
                "longitude" => geo.longitude = f64::INFINITY,
                _ => {
                    geo.latitude = 90.0;
                    geo.longitude = 180.0;
                }
            }
            assert!(
                matches!(
                    z.decide(&geo, Some(&fix(Source::Ip)), start, now),
                    Err(Decision::Retry(_))
                ),
                "{scenario}"
            );
        }
    }
    let mut geo = fix(Source::NonIp);
    geo.timestamp = start.floor(); // GeoClue whole-second quantisation.
    assert!(z.decide(&geo, Some(&fix(Source::Ip)), start, now).is_ok());
    assert!(matches!(
        z.decide(&geo, Some(&fix(Source::Ip)), start, now + 301.0),
        Err(Decision::Retry(_))
    ));
    let mut ip = fix(Source::Ip);
    ip.timestamp = geo.timestamp - 121.0;
    assert!(matches!(
        z.decide(&geo, Some(&ip), start - 130.0, now),
        Err(Decision::Retry(_))
    ));
    ip = fix(Source::Unknown);
    assert!(matches!(
        z.decide(&geo, Some(&ip), start, now),
        Err(Decision::Retry(_))
    ));
}

#[test]
fn recent_evidence_is_reusable_within_network_epoch_but_not_across_it() {
    let zones = zones();
    // Zone-index startup can exceed the evidence's five-second future tolerance
    // under instrumentation. Both fixes must use the same observation instant.
    let now = 1_790_000_000.0;
    let mut ip = fix(Source::Ip);
    ip.timestamp = now;
    let mut geo = fix(Source::NonIp);
    geo.timestamp = now - 30.0;
    assert!(zones.decide(&geo, Some(&ip), now - 60.0, now).is_ok());
    assert!(!geo.usable_geoclue(now - 10.0, now));
    geo.timestamp = now - 91.0;
    assert!(!geo.usable_geoclue(now - 120.0, now));
    geo.source = Source::Ip;
    assert!(geo.usable_geoclue(now - 120.0, now));
    let mut schedule = Schedule::default();
    schedule.observe(Some(network("a")), Instant::now());
    let since = schedule.network_since;
    schedule.retry(Instant::now(), Duration::ZERO);
    schedule.observe(Some(network("a")), Instant::now());
    schedule.rearm();
    assert_eq!(schedule.network_since, since);
    schedule.observe(None, Instant::now());
    assert!(schedule.network_since.is_none());
}

#[tokio::test]
async fn ip_fallback_skips_independent_lookup_even_during_its_cooldown() {
    let backend = Fake::default();
    backend.geo.lock().unwrap().source = Source::Ip;
    backend.geo.lock().unwrap().accuracy = 300_000.0;
    backend.pending_ip.store(true, Ordering::SeqCst);
    let (_dir, mut a) = authority(&backend).await;
    a.state.ip_not_before = wall_time() + 7200.0;
    check(&mut a, &backend).await;
    assert_eq!(backend.ip_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    let accepted = a.storage.load().unwrap().accepted.unwrap();
    assert_eq!(accepted.source, Source::Ip);
    assert_eq!(accepted.accuracy_meters, Some(300_000.0));
    assert_eq!(accepted.timezone, "Europe/Dublin");
}

#[tokio::test]
async fn non_ip_and_unknown_require_confirmation_and_same_zone_updates_location_without_write() {
    for source in [Source::NonIp, Source::Unknown] {
        let backend = Fake::default();
        backend.geo.lock().unwrap().source = source;
        *backend.zone.lock().unwrap() = "Eire".into();
        let (_dir, mut a) = authority(&backend).await;
        check(&mut a, &backend).await;
        assert_eq!(backend.ip_calls.load(Ordering::SeqCst), 1);
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
        assert_eq!(a.state.accepted.as_ref().unwrap().source, source);
        assert_eq!(a.state.accepted.as_ref().unwrap().timezone, "Europe/Dublin");
        assert!(
            !a.schedule
                .ready(Instant::now() + Duration::from_secs(86400))
        );
    }
}

#[tokio::test]
async fn failed_invalid_or_interrupted_geoclue_does_not_spend_ip_request() {
    for scenario in ["failure", "invalid", "network"] {
        let backend = Fake::default();
        match scenario {
            "failure" => backend.geo_failed.store(true, Ordering::SeqCst),
            "invalid" => backend.geo.lock().unwrap().accuracy = -1.0,
            _ => backend.geo_changes_network.store(true, Ordering::SeqCst),
        }
        let (_dir, mut a) = authority(&backend).await;
        check(&mut a, &backend).await;
        assert_eq!(backend.ip_calls.load(Ordering::SeqCst), 0);
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
        assert!(a.schedule.ready(Instant::now() + Duration::from_secs(31)));
    }
    let backend = Fake::default();
    backend.geo.lock().unwrap().source = Source::Ip;
    backend.geo_changes_network.store(true, Ordering::SeqCst);
    let (_dir, mut a) = authority(&backend).await;
    check(&mut a, &backend).await;
    assert_eq!(
        backend.calls.load(Ordering::SeqCst),
        0,
        "IP exemption does not bypass network fence"
    );
}

#[tokio::test(start_paused = true)]
async fn both_acquisition_stages_are_bounded_and_cancel_on_network_sleep_reload_shutdown() {
    for ip_stage in [false, true] {
        for scenario in [
            "timeout",
            "network",
            "sleep",
            "reload",
            "shutdown",
            "sleep_cycle",
        ] {
            let backend = Fake::default();
            if ip_stage {
                backend.pending_ip.store(true, Ordering::SeqCst);
            } else {
                backend.pending_geo.store(true, Ordering::SeqCst);
            }
            let (_dir, mut a) = authority(&backend).await;
            let (sender, mut control) = watch::channel(Control::default());
            let interrupt = async {
                if scenario == "timeout" {
                    return;
                }
                let live = if ip_stage {
                    &backend.ip_live
                } else {
                    &backend.geo_live
                };
                while !live.load(Ordering::SeqCst) {
                    tokio::task::yield_now().await;
                }
                if scenario == "network" {
                    *backend.network.lock().unwrap() = network("b");
                } else {
                    sender.send_modify(|c| {
                        c.epoch += 1;
                        c.sleeping = scenario == "sleep";
                        c.shutdown = scenario == "shutdown";
                        if scenario == "reload" {
                            c.reload += 1;
                        }
                    });
                }
            };
            let (result, ()) = tokio::join!(a.check(&backend, &mut control), interrupt);
            result.unwrap();
            assert!(!backend.geo_live.load(Ordering::SeqCst));
            assert!(!backend.ip_live.load(Ordering::SeqCst));
            assert_eq!(backend.calls.load(Ordering::SeqCst), 0, "{scenario}");
            assert_eq!(
                backend.ip_calls.load(Ordering::SeqCst),
                usize::from(ip_stage)
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn vpn_blocks_start_confirmation_inflight_acquisition_and_final_write() {
    let backend = Fake::default();
    backend.vpn.store(true, Ordering::SeqCst);
    let (_dir, mut a) = authority(&backend).await;
    run_for(&mut a, &backend, 15, Control::default()).await;
    assert_eq!(backend.geo_calls.load(Ordering::SeqCst), 0);
    assert!(
        std::fs::read_to_string(&a.storage.status_path)
            .unwrap()
            .contains("VPN active")
    );
    for (source, observation, ip_calls) in [
        (Source::Ip, 1, 0),
        (Source::NonIp, 1, 0),
        (Source::NonIp, 2, 1),
    ] {
        let backend = Fake {
            vpn_on_observation: observation,
            ..Fake::default()
        };
        backend.geo.lock().unwrap().source = source;
        let (_dir, mut a) = authority(&backend).await;
        check(&mut a, &backend).await;
        assert_eq!(backend.ip_calls.load(Ordering::SeqCst), ip_calls);
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
    }
    let backend = Fake {
        vpn_on_observation: 1,
        ..Fake::default()
    };
    backend.pending_geo.store(true, Ordering::SeqCst);
    let (_dir, mut a) = authority(&backend).await;
    let before = Instant::now();
    check(&mut a, &backend).await;
    assert_eq!(before.elapsed(), Duration::from_secs(5));
    assert!(!backend.geo_live.load(Ordering::SeqCst));
    assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn slow_network_observation_does_not_block_lookup_control_or_deadline() {
    for scenario in ["lookup", "control", "deadline"] {
        let backend = Fake {
            observe_delay: Duration::from_secs(5),
            geo_delay: Duration::from_secs(6),
            ..Fake::default()
        };
        backend.geo.lock().unwrap().source = Source::Ip;
        backend
            .pending_geo
            .store(scenario != "lookup", Ordering::SeqCst);
        let (_dir, mut a) = authority(&backend).await;
        let (sender, mut control) = watch::channel(Control::default());
        let begin = Instant::now();
        let interrupt = async {
            tokio::time::sleep(Duration::from_secs(4)).await;
            assert_eq!(backend.observe_calls.load(Ordering::SeqCst), 0);
            tokio::time::sleep(Duration::from_secs(2)).await;
            if scenario == "control" {
                sender.send_modify(|c| c.shutdown = true);
            }
        };
        let (result, ()) = tokio::join!(a.acquire(&backend, &mut control, wall_time()), interrupt);
        let result = result.unwrap();
        assert_eq!(result.is_ok(), scenario == "lookup");
        let seconds = if scenario == "deadline" { 90 } else { 6 };
        assert_eq!(begin.elapsed(), Duration::from_secs(seconds), "{scenario}");
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn ip_failure_retries_and_persisted_cooldown_does_not_block_later_geoclue_ip() {
    let backend = Fake::default();
    backend.ip_unavailable.store(true, Ordering::SeqCst);
    let (dir, mut a) = authority(&backend).await;
    check(&mut a, &backend).await;
    assert!(a.schedule.ready(Instant::now() + Duration::from_secs(30)));
    assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
    backend.limited.store(true, Ordering::SeqCst);
    // The cooldown is kept in wall time, which the paused clock does not hold
    // still: compare with the times around the check, however long it took.
    let (before, began) = (wall_time(), Instant::now());
    check(&mut a, &backend).await;
    let cooldown = a.storage.load().unwrap().ip_not_before;
    assert!((before + 7200.0..=wall_time() + 7200.0).contains(&cooldown));
    // The retry waits for the rest of the cooldown, less what passed since.
    let passed = Duration::from_secs_f64((wall_time() - before).max(0.0));
    let retry = a.schedule.due.unwrap() - began;
    assert!(retry >= Duration::from_secs(7200) - passed);
    let calls = backend.geo_calls.load(Ordering::SeqCst);
    run_for(&mut a, &backend, 600, Control::default()).await;
    assert_eq!(backend.geo_calls.load(Ordering::SeqCst), calls);
    a.schedule.observe(None, Instant::now());
    a.schedule.observe(Some(network("a")), Instant::now());
    assert!(!a.schedule.ready(Instant::now() + Duration::from_secs(300)));
    a.schedule.observe(Some(network("b")), Instant::now());
    assert!(a.schedule.ready(Instant::now() + Duration::from_secs(10)));
    let mut a = reopen(&dir, &backend).await;
    a.schedule.observe(Some(network("a")), Instant::now());
    check(&mut a, &backend).await;
    assert_eq!(
        backend.ip_calls.load(Ordering::SeqCst),
        2,
        "restart cannot bypass 429"
    );
    backend.geo.lock().unwrap().source = Source::Ip;
    run_for(
        &mut a,
        &backend,
        40,
        Control {
            reload: 1,
            epoch: 1,
            ..Control::default()
        },
    )
    .await;
    assert_eq!(backend.ip_calls.load(Ordering::SeqCst), 2);
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    assert!(a.storage.load().unwrap().ip_not_before > wall_time());
}

#[tokio::test]
async fn ready_reply_racing_shutdown_persists_429_but_never_applies_a_fix() {
    for limited in [false, true] {
        let backend = Fake::default();
        backend.limited.store(limited, Ordering::SeqCst);
        let (_dir, mut a) = authority(&backend).await;
        let (sender, mut control) = watch::channel(Control::default());
        *backend.cancel_on_ip.lock().unwrap() = Some(sender);
        a.check(&backend, &mut control).await.unwrap();
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
        assert_eq!(
            a.storage.load().unwrap().ip_not_before > wall_time(),
            limited
        );
        assert!(a.state.accepted.is_none());
        assert!(!a.state.write_pending);
    }
}

#[tokio::test]
async fn legacy_provider_cooldown_is_preserved_but_not_repopulated() {
    let backend = Fake::default();
    let (dir, mut a) = authority(&backend).await;
    let deadline = wall_time() + 7200.0;
    a.state.wifi_not_before = deadline;
    a.storage.save(&a.state).await.unwrap();
    let mut a = reopen(&dir, &backend).await;
    a.schedule.observe(Some(network("a")), Instant::now());
    check(&mut a, &backend).await;
    assert_eq!(backend.geo_calls.load(Ordering::SeqCst), 0);
    assert_eq!(a.state.wifi_not_before, deadline);
}

#[test]
fn retries_preserve_backoff_across_flicker_but_completed_checks_stay_idle() {
    let mut s = Schedule::default();
    let mut now = Instant::now();
    s.observe(Some(network("a")), now);
    assert!(!s.ready(now + Duration::from_secs(9)));
    now += Duration::from_secs(10);
    for delay in [30, 60, 120, 240, 300, 300] {
        assert!(s.ready(now));
        s.retry(now, Duration::ZERO);
        s.observe(None, now);
        assert!(!s.ready(now + Duration::from_secs(10000)));
        s.observe(Some(network("a")), now + Duration::from_secs(1));
        now += Duration::from_secs(delay);
        assert!(!s.ready(now - Duration::from_secs(1)));
    }
    s.retry(now, Duration::from_secs(7200));
    assert!(!s.ready(now + Duration::from_secs(7199)));
    assert!(s.ready(now + Duration::from_secs(7200)));
    s.complete();
    s.observe(None, now);
    s.observe(Some(network("a")), now);
    assert!(!s.ready(now + Duration::from_secs(86400)));
    s.observe(Some(network("b")), now);
    assert!(s.ready(now + Duration::from_secs(10)));
}

#[tokio::test(start_paused = true)]
async fn disagreement_manual_override_and_uncertain_write_keep_previous_accepted_state() {
    for scenario in ["disagreement", "manual", "lost_reply", "wrong_readback"] {
        let backend = Fake::default();
        let (dir, mut a) = authority(&backend).await;
        check(&mut a, &backend).await;
        let previous = a.state.accepted.as_ref().unwrap().verified_at;
        *backend.zone.lock().unwrap() = "America/Edmonton".into();
        if scenario != "manual" {
            a.baseline = "America/Edmonton".into();
        }
        match scenario {
            "disagreement" => {
                backend.geo.lock().unwrap().latitude = 54.6056;
                backend.geo.lock().unwrap().longitude = -112.803852;
            }
            "lost_reply" => backend.lost_reply.store(true, Ordering::SeqCst),
            "wrong_readback" => backend.wrong_readback.store(true, Ordering::SeqCst),
            _ => {}
        }
        check(&mut a, &backend).await;
        assert_eq!(a.state.accepted.as_ref().unwrap().verified_at, previous);
        let uncertain = matches!(scenario, "lost_reply" | "wrong_readback");
        assert_eq!(a.state.write_pending, uncertain);
        assert_eq!(a.state.paused, scenario != "disagreement");
        assert_eq!(
            backend.calls.load(Ordering::SeqCst),
            1 + usize::from(uncertain)
        );
        assert!(
            !a.schedule
                .ready(Instant::now() + Duration::from_secs(86400))
        );
        if uncertain {
            let mut restarted = reopen(&dir, &backend).await;
            let before = backend.geo_calls.load(Ordering::SeqCst);
            run_for(&mut restarted, &backend, 30, Control::default()).await;
            assert_eq!(backend.geo_calls.load(Ordering::SeqCst), before);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn startup_detects_offline_override_and_reload_acknowledgement_survives_restart() {
    for legacy in [false, true] {
        let backend = Fake::default();
        let (dir, mut a) = authority(&backend).await;
        check(&mut a, &backend).await;
        if legacy {
            a.state.expected_timezone = None;
            a.state.accepted.as_mut().unwrap().timezone = "Eire".into();
            a.storage.save(&a.state).await.unwrap();
        }
        *backend.zone.lock().unwrap() = "Eire".into();
        assert!(!reopen(&dir, &backend).await.state.paused);
        *backend.zone.lock().unwrap() = "America/Edmonton".into();
        let mut restarted = reopen(&dir, &backend).await;
        assert!(restarted.storage.load().unwrap().paused);
        let before = backend.geo_calls.load(Ordering::SeqCst);
        run_for(&mut restarted, &backend, 30, Control::default()).await;
        assert_eq!(backend.geo_calls.load(Ordering::SeqCst), before);
        // Stop before the debounced lookup: acknowledgement alone must persist.
        run_for(
            &mut restarted,
            &backend,
            1,
            Control {
                reload: 1,
                ..Control::default()
            },
        )
        .await;
        let restarted = reopen(&dir, &backend).await;
        assert!(!restarted.state.paused);
        assert_eq!(
            restarted.state.expected_timezone.as_deref(),
            Some("America/Edmonton")
        );
        assert_eq!(backend.geo_calls.load(Ordering::SeqCst), before);
    }
}

#[tokio::test]
async fn legacy_state_migrates_and_failed_persistence_blocks_timezone_effects() {
    let backend = Fake::default();
    let (dir, mut a) = authority(&backend).await;
    std::fs::write(&a.storage.state_path, r#"{"ip_calls":40,"budget_day":"old","ip_not_before":9999999999,"paused":true,"accepted":{"timezone":"Europe/Dublin","latitude":53.3,"longitude":-6.2,"verified_at":1000}}"#).unwrap();
    let state = a.storage.load().unwrap();
    a.storage.save(&state).await.unwrap();
    assert!(state.paused);
    assert_eq!(state.accepted.as_ref().unwrap().source, Source::Unknown);
    assert_eq!(state.accepted.as_ref().unwrap().accuracy_meters, None);
    assert!(
        !std::fs::read_to_string(&a.storage.state_path)
            .unwrap()
            .contains("ip_calls")
    );
    std::fs::remove_file(&a.storage.state_path).unwrap();
    std::fs::create_dir(&a.storage.state_path).unwrap();
    let (_sender, mut control) = watch::channel(Control::default());
    assert!(a.check(&backend, &mut control).await.is_err());
    assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
    std::fs::remove_dir(&a.storage.state_path).unwrap();
    std::os::unix::fs::symlink(dir.path().join("other"), &a.storage.state_path).unwrap();
    assert!(a.storage.load().is_err());
}

#[tokio::test]
async fn durable_files_retain_private_coordinates_and_public_status_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let backend = Fake::default();
    let (_dir, mut a) = authority(&backend).await;
    check(&mut a, &backend).await;
    assert_eq!(
        std::fs::metadata(&a.storage.state_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(&a.storage.status_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    assert_eq!(
        std::fs::read_to_string(&a.storage.status_path).unwrap(),
        r#"{"accepted_revision":1,"message":""}"#
    );
}

#[tokio::test(start_paused = true)]
async fn network_signals_replace_five_second_polling() {
    let now = Instant::now();
    assert_eq!(
        super::next_observation(now, false, None),
        now + super::NETWORK_POLL
    );
    assert_eq!(
        super::next_observation(now, true, None),
        now + super::NETWORK_FALLBACK
    );
    assert_eq!(
        super::next_observation(now, true, Some(now + Duration::from_secs(10))),
        now + Duration::from_secs(10),
        "a scheduled check is not delayed by the fallback"
    );
    assert_eq!(
        super::next_observation(now, true, Some(now)),
        now + Duration::from_secs(1),
        "an overdue schedule never spins"
    );

    let backend = Fake::default();
    let (_dir, mut a) = authority(&backend).await;
    let (changes, receiver) = watch::channel(0_u64);
    a.network_changes = Some(receiver);
    let driver = async {
        tokio::time::sleep(Duration::from_secs(300)).await;
        let idle = backend.observe_calls.load(Ordering::SeqCst);
        let checks = backend.geo_calls.load(Ordering::SeqCst);
        *backend.network.lock().unwrap() = network("b");
        changes.send_modify(|count| *count += 1);
        tokio::time::sleep(Duration::from_secs(20)).await;
        (idle, checks, backend.geo_calls.load(Ordering::SeqCst))
    };
    let ((), (idle, checks, after)) =
        tokio::join!(run_for(&mut a, &backend, 330, Control::default()), driver);
    assert!(checks >= 1, "the first network is still checked");
    assert!(
        idle <= 12,
        "observed {idle} times in five mostly idle minutes"
    );
    assert!(
        after > checks,
        "a signalled network change is checked without waiting for the fallback"
    );
}

#[tokio::test(start_paused = true)]
async fn every_visible_transition_bumps_the_revision() {
    // A manual timezone change and an unverified write pause the authority.
    for scenario in ["manual", "wrong_readback"] {
        let backend = Fake::default();
        let (_dir, mut a) = authority(&backend).await;
        check(&mut a, &backend).await;
        let revision = a.state.accepted_revision;
        *backend.zone.lock().unwrap() = "America/Edmonton".into();
        if scenario == "wrong_readback" {
            a.baseline = "America/Edmonton".into();
            backend.wrong_readback.store(true, Ordering::SeqCst);
        }
        check(&mut a, &backend).await;
        assert!(a.state.paused, "{scenario}");
        assert_eq!(a.state.accepted_revision, revision + 1, "{scenario}");
        assert_eq!(a.storage.load().unwrap().accepted_revision, revision + 1);
    }
    // A change found at startup pauses once, not on every restart.
    let backend = Fake::default();
    let (dir, mut a) = authority(&backend).await;
    check(&mut a, &backend).await;
    let revision = a.state.accepted_revision;
    *backend.zone.lock().unwrap() = "America/Edmonton".into();
    assert_eq!(
        reopen(&dir, &backend).await.state.accepted_revision,
        revision + 1
    );
    let mut restarted = reopen(&dir, &backend).await;
    assert_eq!(restarted.state.accepted_revision, revision + 1);
    // An administrative reload clears it visibly too.
    run_for(
        &mut restarted,
        &backend,
        1,
        Control {
            reload: 1,
            ..Control::default()
        },
    )
    .await;
    let saved = restarted.storage.load().unwrap();
    assert!(!saved.paused);
    assert_eq!(saved.accepted_revision, revision + 2);
    assert!(
        std::fs::read_to_string(&restarted.storage.status_path)
            .unwrap()
            .contains(&format!("\"accepted_revision\":{}", revision + 2))
    );
}

#[tokio::test(start_paused = true)]
async fn resume_from_sleep_and_a_cleared_block_rearm_a_completed_check() {
    let backend = Fake::default();
    backend.geo.lock().unwrap().source = Source::Ip;
    let (_dir, mut a) = authority(&backend).await;
    check(&mut a, &backend).await;
    let idle = Instant::now() + Duration::from_secs(86400);
    assert!(!a.schedule.ready(idle));
    let woken = Control {
        epoch: 2,
        wake: 1,
        ..Control::default()
    };
    a.reconcile_control(&backend, woken).await.unwrap();
    assert!(a.schedule.ready(Instant::now() + Duration::from_secs(10)));
    // A manual pin is not re-checked after resume.
    a.schedule.complete();
    a.state.manual = true;
    a.reconcile_control(&backend, Control { wake: 2, ..woken })
        .await
        .unwrap();
    assert!(!a.schedule.ready(idle));
    a.state.manual = false;

    // The same network identity before and after a VPN is checked again.
    let checks = backend.geo_calls.load(Ordering::SeqCst);
    let wake = Control { wake: 2, ..woken };
    backend.vpn.store(true, Ordering::SeqCst);
    run_for(&mut a, &backend, 6, wake).await;
    assert_eq!(backend.geo_calls.load(Ordering::SeqCst), checks);
    backend.vpn.store(false, Ordering::SeqCst);
    run_for(&mut a, &backend, 20, wake).await;
    assert_eq!(backend.geo_calls.load(Ordering::SeqCst), checks + 1);
    // Without a wake or a block, the completed check stays idle.
    run_for(&mut a, &backend, 120, wake).await;
    assert_eq!(backend.geo_calls.load(Ordering::SeqCst), checks + 1);
}

#[tokio::test]
async fn a_chosen_place_near_a_border_resolves_at_its_own_point() {
    let z = zones();
    let at = |latitude: f64, longitude: f64| z.point(latitude, longitude);
    // Letterkenny (Ireland) towards Derry (Northern Ireland): find a point on
    // the Irish side within a few centimetres of the border.
    let (mut dublin, mut london) = ((54.95, -7.73), (54.9966, -7.3086));
    assert_eq!(at(dublin.0, dublin.1).as_deref(), Some("Europe/Dublin"));
    assert_eq!(at(london.0, london.1).as_deref(), Some("Europe/London"));
    for _ in 0..40 {
        let middle = ((dublin.0 + london.0) / 2.0, (dublin.1 + london.1) / 2.0);
        if at(middle.0, middle.1).as_deref() == Some("Europe/Dublin") {
            dublin = middle;
        } else {
            london = middle;
        }
    }
    let mut fix = fix(Source::Ip);
    (fix.latitude, fix.longitude) = dublin;
    assert!(z.at(&fix).is_none(), "automatic evidence keeps its margin");

    let backend = Fake::default();
    let (_dir, mut a) = authority(&backend).await;
    let (_sender, control) = watch::channel(Control::default());
    let mut request = manual_request(0, "border");
    let place = request.place.as_mut().unwrap();
    (place.latitude, place.longitude) = dublin;
    a.apply_control(&backend, &control, 1000, request.clone())
        .await
        .unwrap();
    assert!(a.state.manual);
    assert_eq!(*backend.zone.lock().unwrap(), "Europe/Dublin");
    // The place's own zone must still match its coordinates.
    let mut wrong = request;
    wrong.request_id = "wrong".into();
    wrong.revision = a.state.accepted_revision;
    wrong.place.as_mut().unwrap().timezone = "Europe/London".into();
    let error = a
        .apply_control(&backend, &control, 1000, wrong)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("disagree"), "{error}");
}
