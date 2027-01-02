use super::{ApplicationAction, ApplicationService, ExecuteParams, QueryParams};
use crate::model::ApplicationIdentity;

#[tokio::test]
async fn query_waiting_for_settings_does_not_block_resource_publication() {
    use futures::{pin_mut, poll};

    let service = ApplicationService::build();
    let settings_update = service.settings.write().await;
    let query = service.query(QueryParams::default());
    pin_mut!(query);
    assert!(poll!(&mut query).is_pending());

    // A query blocked on settings must not retain a resources guard. Otherwise
    // a queued sampler write and a revision reader holding settings can form
    // a cycle with the next settings update.
    let resource_publication = service
        .resources
        .try_write()
        .expect("query must acquire settings before resources, just like revision and execute");
    drop(resource_publication);
    drop(settings_update);
    tokio::time::timeout(std::time::Duration::from_secs(1), query)
        .await
        .expect("query should finish after the settings update")
        .expect("query projection should succeed");
}

/// Two changes at the same time, again and again, and somebody who watches. He may hear of both
/// at once, but what he hears only grows, and the last number that he hears counts them both.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn whoever_watches_two_changes_at_the_same_time_hears_them_in_order() {
    use super::{StateRevision, tell};
    let changes = tokio::sync::watch::channel(StateRevision::beginning(1000)).0;
    let mut watcher = changes.subscribe();
    let watching = async {
        for _ in 0..1000 {
            let mut heard = watcher.borrow_and_update().applications();
            let both = heard + 2;
            let together = std::sync::Arc::new(tokio::sync::Barrier::new(2));
            for part in [
                (|now| &mut now.catalog) as fn(&mut StateRevision) -> &mut u64,
                |now| &mut now.runtime,
            ] {
                let (changes, together) = (changes.clone(), std::sync::Arc::clone(&together));
                tokio::spawn(async move {
                    together.wait().await;
                    tell(&changes, part);
                });
            }
            while heard != both {
                watcher.changed().await.unwrap();
                let now = watcher.borrow_and_update().applications();
                assert!(now > heard && now <= both, "{now} after {heard}");
                heard = now;
            }
        }
    };
    let limit = std::time::Duration::from_secs(30);
    let watched = tokio::time::timeout(limit, watching).await;
    watched.expect("every change is heard of");
}

/// Every change of any part, and every two of them together, make another number in each
/// stream that is about the part, and in no other. Many at the same time are all counted.
#[test]
fn a_number_grows_with_every_change_as_long_as_the_daemon_runs() {
    use super::{StateRevision, tell};
    type Part = fn(&mut StateRevision) -> &mut u64;
    const PARTS: [(Part, [u64; 3]); 4] = [
        (|now| &mut now.catalog, [1, 0, 1]),
        (|now| &mut now.windows, [0, 1, 0]),
        (|now| &mut now.settings, [1, 0, 1]),
        (|now| &mut now.runtime, [1, 0, 0]),
    ];
    let numbers = |now: StateRevision| [now.applications(), now.windows(), now.software()];
    let changes = tokio::sync::watch::channel(StateRevision::beginning(1000)).0;
    for (first, one) in PARTS {
        for (second, other) in PARTS {
            let before = numbers(*changes.borrow());
            tell(&changes, first);
            tell(&changes, second);
            let expected = std::array::from_fn(|at| before[at] + one[at] + other[at]);
            assert_eq!(numbers(*changes.borrow()), expected);
        }
    }
    let before = changes.borrow().applications();
    std::thread::scope(|threads| {
        for (part, _) in [PARTS[0], PARTS[2], PARTS[3]] {
            let changes = &changes;
            threads.spawn(move || (0..1000).for_each(|_| tell(changes, part)));
        }
    });
    assert_eq!(changes.borrow().applications(), before + 3000);
}

async fn gated_blocking_worker() -> (std::sync::mpsc::Sender<()>, tokio::task::JoinHandle<()>) {
    let (entered, started) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let job = tokio::task::spawn_blocking(move || {
        let _ = entered.send(());
        let _ = wait.recv_timeout(std::time::Duration::from_secs(3));
    });
    started.await.unwrap();
    (release, job)
}

#[test]
fn query_snapshots_release_locks_but_abandoned_workers_retain_admission() {
    use futures::poll;
    use std::sync::Arc;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap()
        .block_on(async {
            let service = ApplicationService::build();
            let (release, gate) = gated_blocking_worker().await;
            let mut query = Box::pin(service.query(QueryParams::default()));
            assert!(
                poll!(query.as_mut()).is_pending(),
                "projection must yield to the blocking worker"
            );
            assert!(
                service.resources.try_write().is_ok(),
                "queued projection holds no resources lock"
            );
            assert!(
                service.settings.try_write().is_ok(),
                "queued projection holds no settings lock"
            );
            *service.windows.write().await = Arc::new(crate::hyprland::Snapshot {
                available: true,
                ..Default::default()
            });
            // A control/read operation can still observe state while the worker is held.
            service.revision().await;
            let mut abandoned = Box::pin(service.query(QueryParams::default()));
            assert!(poll!(abandoned.as_mut()).is_pending());
            drop(abandoned);
            assert_eq!(
                service.query_slots.available_permits(),
                0,
                "dropping read waiters must not admit unbounded detached blocking work"
            );
            let mut next = Box::pin(service.query(QueryParams::default()));
            assert!(poll!(next.as_mut()).is_pending());
            assert!(service.resources.try_write().is_ok());
            release.send(()).unwrap();
            gate.await.unwrap();
            assert!(
                !query.await.unwrap().hyprland_available,
                "publication cannot mutate the query's captured snapshot"
            );
            assert!(next.await.unwrap().hyprland_available);
            assert_eq!(service.query_slots.available_permits(), 2);
        });
}

#[test]
fn query_ranks_window_metadata_before_hydrating_only_selected_rows() {
    use super::query::page;
    use crate::{
        catalog::Catalog, hyprland::Snapshot, resources::ResourceSnapshot, settings::SettingsStore,
    };
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("editor.desktop"),
        "[Desktop Entry]\nType=Application\nName=Editor\nGenericName=Document editor\nComment=Edit café\nIcon=editor-icon\nKeywords=Writer;Note;\nStartupWMClass=EditWindow\nExec=true\nCategories=Development;\nActions=New;\n[Desktop Action New]\nName=New document\nExec=true\n",
    )
    .unwrap();
    let catalog = Catalog::from_paths(vec![directory.path().into()]);
    let windows: Vec<crate::hyprland::Client> = serde_json::from_value(serde_json::json!([
        {"address":"0x1", "pid":10, "workspace":{"id":1,"name":"1"}, "title":"needle document", "class":"Editor", "focusHistoryID":0},
        {"address":"0x2", "pid":20, "workspace":{"id":1,"name":"1"}, "title":"needle terminal", "class":"Terminal", "focusHistoryID":1}
    ])).unwrap();
    let snapshot = Snapshot {
        available: true,
        ..Default::default()
    };
    let (settings, _) = SettingsStore::default()
        .prepare_update("editor.desktop".into(), "code".into())
        .unwrap();
    let (settings, _) = settings
        .prepare_update("window-group:Terminal".into(), "browser".into())
        .unwrap();
    let resources = ResourceSnapshot::default();
    let query = |text: &str, limit, category: &str| {
        page(
            &catalog,
            &snapshot,
            &resources,
            &settings,
            &QueryParams {
                query: text.into(),
                category: category.into(),
                generation: 42,
                limit,
            },
            std::collections::HashMap::from([
                ("editor.desktop".into(), vec![&windows[0]]),
                ("window-group:Terminal".into(), vec![&windows[1]]),
            ]),
            0,
        )
    };
    let full = query("needle", 10, "");
    let limited = query("needle", 1, "");
    assert_eq!(full.applications.len(), 2);
    assert!(limited.has_more);
    assert_eq!(limited.generation, 42);
    assert_eq!(limited.applications[0], full.applications[0]);
    for (text, kind) in [
        (" needle ", "metadata"),
        ("CAFÉ", "metadata"),
        ("Editor", "exact-name"),
        ("editor.desktop", "exact-id"),
        ("wn", "acronym"),
        ("document desktop", "terms"),
    ] {
        let editor = &query(text, 10, "code").applications[0];
        assert_eq!(editor.match_kind, kind);
        assert_eq!(editor.desktop_actions, catalog.entries[0].actions);
        assert_eq!(
            editor.identity,
            ApplicationIdentity {
                id: "editor.desktop".into(),
                kind: "desktop-application".into(),
                name: "Editor".into(),
                generic_name: "Document editor".into(),
                comment: "Edit café".into(),
                icon: "editor-icon".into(),
                keywords: ["Writer", "Note"].map(Into::into).into(),
                categories: ["Development".into()].into(),
                category: "code".into(),
                default_workspace_id: Some("3".into()),
                startup_class: "EditWindow".into(),
                new_workspace: false,
                autostart: catalog.entries[0].autostart,
            }
        );
        assert_eq!(
            editor.revision,
            super::query::target_revision(
                "editor.desktop",
                catalog.by_id("editor.desktop"),
                &[&windows[0]],
                settings.for_application("editor.desktop"),
                true,
            )
        );
        assert!(editor.runtime.focused && editor.runtime.running);
        assert_eq!(editor.runtime.instances[0].title, "needle document");
        assert_eq!(editor.runtime.instances[0].id, "window-1");
    }
    let unmatched = &query("needle", 10, "shell").applications[0];
    assert_eq!(unmatched.identity.id, "window-group:Terminal");
    assert_eq!(unmatched.identity.keywords, ["needle terminal", "Terminal"]);
    assert_eq!(unmatched.identity.default_workspace_id, None);
    assert!(unmatched.desktop_actions.is_empty());
    assert_eq!(
        unmatched.revision,
        super::query::target_revision(
            &unmatched.identity.id,
            None,
            &[&windows[1]],
            settings.for_application(&unmatched.identity.id),
            true,
        )
    );
    let corpus = "Terminal Running window  window-group:Terminal  needle terminal Terminal needle terminal Terminal".to_lowercase();
    assert_eq!(
        unmatched.match_score,
        7_500 - corpus.find("needle").unwrap() as i64
    );
    assert!(query("no-such-match", 10, "").applications.is_empty());
}

pub(super) fn close_missing(expected_revision: Option<u64>) -> ExecuteParams {
    ExecuteParams {
        expected_revision,
        ..ExecuteParams::of("missing-window-group", ApplicationAction::Close)
    }
}

#[test]
fn resource_sampling_is_active_only_after_recent_demand() {
    use super::{ACTIVE_READING, BACKGROUND_READING, DEMAND, ResourceSamplingPolicy};
    let now = std::time::Instant::now();
    let mut policy = ResourceSamplingPolicy::default();
    // Without any client demand the daemon samples once per minute: once per
    // energy bucket and once per point of the history.
    assert_eq!(policy.interval(now), BACKGROUND_READING);
    assert_eq!(BACKGROUND_READING, std::time::Duration::from_secs(60));
    policy.mark_demand(now);
    assert_eq!(policy.interval(now), ACTIVE_READING);
    assert_eq!(
        policy.interval(now + DEMAND - std::time::Duration::from_millis(1)),
        ACTIVE_READING
    );
    assert_eq!(policy.interval(now + DEMAND), BACKGROUND_READING);
}

#[tokio::test]
async fn demand_and_resume_interrupt_a_background_sampling_wait() {
    use futures::{pin_mut, poll};
    use std::time::{Duration, Instant};

    let service = ApplicationService::build();
    let (resume, mut resumes) = tokio::sync::watch::channel(0_u64);
    resumes.borrow_and_update();
    // Sampled three seconds ago: due at the active rate, not the background one.
    let last = Some(Instant::now() - Duration::from_secs(3));
    {
        let waiting = super::resource_sample_due(&service, last, &mut resumes);
        pin_mut!(waiting);
        assert!(poll!(&mut waiting).is_pending());
        // Opening the launcher must not wait for the next background sample.
        service.mark_resource_demand();
        assert!(!waiting.await, "demand re-evaluates the deadline");
    }
    assert!(
        tokio::time::timeout(
            Duration::from_secs(1),
            super::resource_sample_due(&service, last, &mut resumes)
        )
        .await
        .unwrap()
    );
    // Without demand, a resume still samples at once to reset counters.
    *service.resource_sampling.lock().unwrap() = super::ResourceSamplingPolicy::default();
    let just_sampled = Some(Instant::now());
    {
        let waiting = super::resource_sample_due(&service, just_sampled, &mut resumes);
        pin_mut!(waiting);
        assert!(poll!(&mut waiting).is_pending());
        resume.send_replace(1);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), waiting)
                .await
                .unwrap()
        );
    }
    service.shutdown().await;
}

/// To watch is to hold something: nobody has to say that they have stopped.
#[tokio::test]
async fn whoever_watches_is_read_for_and_recorded_for_until_they_are_gone() {
    use crate::rates::{ACTIVE_READING, BACKGROUND_READING, Rate};
    use futures::{pin_mut, poll};
    use std::time::{Duration, Instant};

    let service = ApplicationService::build();
    let now = Instant::now();
    assert_eq!(service.recording_rate(), Rate::Background);
    // A question is no watching: the launcher asks too.
    service.mark_resource_demand();
    assert_eq!(service.recording_rate(), Rate::Background);
    *service.resource_sampling.lock().unwrap() = super::ResourceSamplingPolicy::default();
    assert_eq!(service.resource_sample_interval(now), BACKGROUND_READING);

    let mut resumes = service.resumes.subscribe();
    service.resource_demand_changed.notified().await;
    let last = Some(now - Duration::from_secs(3));
    let waiting = super::resource_sample_due(&service, last, &mut resumes);
    let (first, second) = {
        pin_mut!(waiting);
        assert!(poll!(&mut waiting).is_pending());
        let first = service.watch_resources();
        assert!(!waiting.await, "whoever comes does not wait for a minute");
        (first, service.watch_resources())
    };
    assert_eq!(service.recording_rate(), Rate::Watched);
    assert_eq!(service.resource_sample_interval(now), ACTIVE_READING);
    drop(first);
    assert_eq!(service.recording_rate(), Rate::Watched);
    drop(second);
    assert_eq!(service.recording_rate(), Rate::Background);
    assert_eq!(service.resource_sample_interval(now), BACKGROUND_READING);
    service.shutdown().await;
}
