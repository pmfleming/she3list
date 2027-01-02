use super::*;
use crate::software::{self, Snapshot};

const SOFTWARE_REFRESH_INTERVAL: Duration = Duration::from_secs(60);
// Ticks and answers jitter by milliseconds; never skip a whole period.
const SOFTWARE_REFRESH_SLACK: Duration = Duration::from_secs(5);

/// Whether the periodic tracker should ask the update daemon. `attempted` is when it was
/// asked last, so a slow answer cannot push the next question past
/// the following tick; a recent explicit refresh still satisfies a tick.
fn software_refresh_due(attempted: Option<Instant>, now: Instant) -> bool {
    attempted.is_none_or(|started| {
        now.saturating_duration_since(started) + SOFTWARE_REFRESH_SLACK >= SOFTWARE_REFRESH_INTERVAL
    })
}

impl ApplicationService {
    pub async fn software_catalog(&self, refresh: bool) -> anyhow::Result<Snapshot> {
        if refresh {
            // An explicit request may wait for the update daemon; queries never do.
            self.refresh_software_observations(true).await;
        }
        Ok(Arc::unwrap_or_clone(self.software_view().await?.0))
    }

    /// Ask the update daemon without holding catalog, settings or software
    /// locks, so concurrent queries keep using the last observations.
    async fn refresh_software_observations(&self, forced: bool) {
        let _serialized = self.software_refresh.lock().await;
        let updates = {
            let held = self.software.lock().await;
            let Some(cache) = held.as_ref() else {
                return;
            };
            if !forced && !software_refresh_due(cache.attempted, Instant::now()) {
                return;
            }
            cache.updates.clone()
        };
        let started = Instant::now();
        let observed = software::ask(updates).await;
        if let Some(cache) = self.software.lock().await.as_mut() {
            // What it said before stays, and says that it is old.
            let observations = Arc::make_mut(&mut cache.observations);
            observations.error = match observed {
                Ok(said) => {
                    observations.said = Some(said);
                    None
                }
                Err(error) => Some(format!("{error:#}")),
            };
            cache.attempted = Some(started);
        }
    }

    /// Compose the catalog from the current observations. Nobody is asked, and no database.
    pub(super) async fn software_view(
        &self,
    ) -> anyhow::Result<(Arc<Snapshot>, Arc<Catalog>, Arc<SettingsStore>)> {
        // Preferences change in memory while this lock is held, so an older composition
        // never replaces a newer one.
        let mut held = Arc::clone(&self.software).lock_owned().await;
        let catalog = Arc::clone(&*self.catalog.read().await);
        let settings = Arc::clone(&*self.settings.read().await);
        if held.is_none() {
            // Only synthetic services omit persistent storage.
            let snapshot = software::compose(&catalog, &settings, &Default::default());
            return Ok((Arc::new(snapshot), catalog, settings));
        }
        let (mut snapshot, catalog, settings) = tokio::task::spawn_blocking(move || {
            let cache = held
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("software cache missing"))?;
            let snapshot = cache.current(&catalog, &settings);
            Ok::<_, anyhow::Error>((snapshot, catalog, settings))
        })
        .await??;
        let previous = self
            .software_revision
            .swap(snapshot.revision, Ordering::AcqRel);
        if previous != snapshot.revision {
            tell(&self.state_changes, |now| &mut now.catalog);
        }
        if let Some(reason) = self.catalog_trouble() {
            // The categories in it may not be those that the person chose.
            let snapshot = Arc::make_mut(&mut snapshot);
            snapshot.error = Some(match snapshot.error.take() {
                Some(error) => format!("{reason}; {error}"),
                None => reason,
            });
        }
        Ok((snapshot, catalog, settings))
    }
}

pub(super) async fn track(service: std::sync::Weak<ApplicationService>) {
    let mut interval = time::interval(SOFTWARE_REFRESH_INTERVAL);
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let Some(service) = service.upgrade() else {
            return;
        };
        // The only periodic question; queries compose from its observations.
        service.refresh_software_observations(false).await;
        if let Err(error) = service.software_view().await {
            tracing::warn!(%error, "software catalog refresh failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::testing::Fixture;
    use update_api::software::{Applications, Installed, Inventory, Package, Software};

    async fn stored_service(applications: &std::path::Path) -> (Arc<ApplicationService>, Fixture) {
        let directory = Arc::new(tempfile::tempdir().unwrap());
        let fixture = Fixture::preferences(directory).await;
        let service = ApplicationService::build_with(fixture.databases());
        let catalog = crate::catalog::Catalog::from_paths(vec![applications.into()]);
        *service.catalog.write().await = Arc::new(catalog);
        (service, fixture)
    }

    #[tokio::test]
    async fn launcher_and_catalog_share_durable_category_and_version_records() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("editor.desktop"), "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\nCategories=Development;\n").unwrap();
        let (service, _fixture) = stored_service(directory.path()).await;
        let package = Package {
            scope: "system".into(),
            name: "editor".into(),
            version: Some("1.2".into()),
            desktop_ids: vec!["editor.desktop".into()],
            ..Package::default()
        };
        let inventory = Inventory {
            active_system: "/nix/store/abc-system".into(),
            observed_at: 100,
            packages: vec![Installed {
                package,
                release: None,
            }],
            total: 1,
        };
        let observations = software::Observations {
            said: Some(Software {
                applications: Applications::Known(inventory),
                tools: Vec::new(),
            }),
            error: None,
        };
        let mut cache = software::Cache::new(Some("/nonexistent".as_ref()));
        cache.observations = Arc::new(observations);
        cache.attempted = Some(Instant::now());
        *service.software.lock().await = Some(cache);
        let query = || QueryParams {
            query: String::new(),
            category: String::new(),
            generation: 1,
            limit: 100,
        };
        let page = service.query(query()).await.unwrap();
        let catalog = service.software_catalog(false).await.unwrap();
        assert_eq!(
            page.applications[0].software.as_ref(),
            Some(&catalog.entries[0])
        );
        service
            .update_settings(super::super::UpdateSettingsParams {
                target_id: "editor.desktop".into(),
                category: Some(Some("text".into())),
                new_workspace: Some(true),
                autostart: None,
            })
            .await
            .unwrap();
        let page = service.query(query()).await.unwrap();
        let catalog = service.software_catalog(false).await.unwrap();
        assert_eq!(page.applications[0].identity.category, "text");
        assert_eq!(
            page.applications[0].software.as_ref(),
            Some(&catalog.entries[0])
        );
        assert_eq!(catalog.entries[0].category, "text");
        assert_eq!(
            catalog.entries[0].installations[0]
                .declared_version
                .as_deref(),
            Some("1.2")
        );
        assert_eq!(service.revision().await, page.revision);
        service.shutdown().await;
    }

    #[test]
    fn the_update_daemon_is_asked_at_every_tick_however_long_it_takes() {
        let started = Instant::now();
        assert!(software_refresh_due(None, started));
        // A tick arrives one period after the previous run started, even when
        // that run took seconds; jitter must not skip a whole period.
        for elapsed in [60_000, 59_990, 56_000] {
            assert!(software_refresh_due(
                Some(started),
                started + Duration::from_millis(elapsed)
            ));
        }
        // A recent explicit refresh satisfies the next tick.
        assert!(!software_refresh_due(
            Some(started),
            started + Duration::from_secs(10)
        ));
    }

    /// Nobody is looked for in whatever folder this was started in.
    #[tokio::test]
    async fn without_a_folder_for_sockets_nobody_is_asked_and_the_versions_are_not_known() {
        let directory = tempfile::tempdir().unwrap();
        let (service, _fixture) = stored_service(directory.path()).await;
        *service.software.lock().await = Some(software::Cache::new(None));
        let catalog = service.software_catalog(true).await.unwrap();
        assert!(!catalog.inventory_available);
        let why = catalog.error.unwrap();
        assert!(why.contains("XDG_RUNTIME_DIR names no folder"), "{why}");
        service.shutdown().await;
    }

    #[tokio::test]
    async fn queries_and_catalog_reads_never_ask_the_update_daemon() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=Editor\nExec=editor\n",
        )
        .unwrap();
        let (service, _fixture) = stored_service(directory.path()).await;
        // Never attempted: a query path that asks would wait for it inline.
        *service.software.lock().await = Some(software::Cache::new(Some(directory.path())));
        let query = QueryParams {
            query: String::new(),
            category: String::new(),
            generation: 1,
            limit: 100,
        };
        service.query(query).await.unwrap();
        service.software_catalog(false).await.unwrap();
        {
            let held = service.software.lock().await;
            let cache = held.as_ref().unwrap();
            assert!(cache.attempted.is_none());
            assert!(cache.observations.error.is_none());
        }
        // Only the background tracker (or an explicit refresh) asks.
        service.refresh_software_observations(false).await;
        let held = service.software.lock().await;
        let cache = held.as_ref().unwrap();
        assert!(cache.attempted.is_some());
        assert!(cache.observations.error.is_some());
        drop(held);
        service.shutdown().await;
    }
}
