//! Service integration: all mutations (including todos.*) use one Turso owner.
use super::ActivityService;
use crate::activity::{
    agenda, agenda_adapter,
    agenda_projection::{Projection, date},
    agenda_store::model::*,
    model::TodoItem,
    refusal::{Cause, check},
};
use anyhow::{Context, Result, ensure};
use bar_api::activity::agenda::{
    CatalogInfo, Item, ListRequest, ListResult, MarkersRequest, MarkersResult, NotRead,
    SourceDiagnostics,
};
use chrono::Utc;
use shelllist_daemon_core::{field_name, socket::Rule};
use shelllist_daemon_tokio::frames::say;
use std::sync::atomic::Ordering;

fn unavailable() -> anyhow::Error {
    Cause::Unavailable.because("Agenda store unavailable")
}
fn missing(sentence: &'static str) -> anyhow::Error {
    say(NotChanged::NotFound, sentence)
}
fn no_task() -> anyhow::Error {
    say(NotChanged::OtherKind, "item is not a task")
}

impl ActivityService {
    pub(crate) async fn shutdown(&self) -> Result<()> {
        let _guard = self.todo_guard.lock().await;
        let store = self.data.read().await.agenda_store.clone();
        // A failure of one store must not leave the other open.
        let agenda = match store {
            Some(store) => store.shutdown().await,
            None => Ok(()),
        };
        let locations = match &self.location_store {
            Some(store) => store.shutdown().await,
            None => Ok(()),
        };
        agenda.and(locations)
    }
    #[cfg(test)]
    pub(crate) async fn data_snapshot_for_test(&self) -> Snapshot {
        self.data
            .read()
            .await
            .agenda_store
            .as_ref()
            .unwrap()
            .snapshot()
            .await
            .unwrap()
    }
    pub(crate) async fn agenda_context(&self) -> Result<(Projection<chrono_tz::Tz>, String)> {
        self.agenda_context_at(Utc::now()).await
    }
    async fn agenda_context_at(
        &self,
        now: chrono::DateTime<Utc>,
    ) -> Result<(Projection<chrono_tz::Tz>, String)> {
        let name = self.state.read(|s| s.timezone.timezone.clone()).await;
        let system = || {
            std::env::var("TZ")
                .ok()
                .or_else(|| iana_time_zone::get_timezone().ok())
        };
        let zone: chrono_tz::Tz = name.parse().ok().or_else(|| system()?.trim_start_matches(':').parse().ok()).ok_or_else(|| {
            Cause::NoTimezone.because("System timezone unavailable; agenda projection is fenced until a valid IANA zone is known")
        })?;
        Ok((
            Projection {
                today: now.with_timezone(&zone).date_naive(),
                zone,
            },
            zone.name().into(),
        ))
    }
    pub(crate) async fn agenda_info(&self) -> Option<CatalogInfo> {
        self.agenda_info_at(Utc::now()).await
    }
    pub(super) async fn agenda_info_at(&self, now: chrono::DateTime<Utc>) -> Option<CatalogInfo> {
        let (p, timezone) = self.agenda_context_at(now).await.ok()?;
        let data = self.data.read().await;
        Some(CatalogInfo {
            catalog_revision: data.agenda_snapshot.as_ref()?.catalog_revision,
            import_revision: data.import_revision,
            today: p.today.to_string(),
            timezone,
        })
    }
    async fn cached_catalog(
        &self,
        p: &Projection<chrono_tz::Tz>,
        zone: &str,
    ) -> Result<(
        std::sync::Arc<agenda::Catalog>,
        u64,
        String,
        SourceDiagnostics,
    )> {
        let mut data = self.data.write().await;
        let diagnostics = data.source_diagnostics();
        let snapshot = data.readable_agenda()?;
        if let Some(c) = &data.agenda_catalog
            && c.revision == snapshot.catalog_revision
            && c.import_revision == data.import_revision
            && c.today == p.today
            && c.timezone == zone
        {
            return Ok((
                c.catalog.clone(),
                c.revision,
                c.imports.clone(),
                diagnostics,
            ));
        }
        let mut imports = data
            .events_by_source
            .values()
            .flatten()
            .map(agenda_adapter::imported)
            .collect::<Result<Vec<_>>>()?;
        imports.sort_by(|a, b| a.id.cmp(&b.id));
        for item in &mut imports {
            item.revision = snapshot.catalog_revision.max(1);
        }
        let digest = agenda::fingerprint(&imports);
        ensure!(
            imports.len() <= 10000,
            "imported agenda catalog exceeds 10000 records"
        );
        let mut items = snapshot.items.clone();
        items.extend(imports);
        let mut ids = std::collections::HashSet::new();
        ensure!(
            items.iter().all(|i| ids.insert(&i.id)),
            "agenda import identity collision"
        );
        let mut bytes = 0usize;
        for item in &items {
            bytes = bytes
                .checked_add(serde_json::to_vec(item)?.len())
                .context("agenda catalog size overflow")?;
            ensure!(
                bytes <= 100 * 1024 * 1024,
                "combined agenda catalog exceeds 100 MiB"
            );
        }
        let revision = snapshot.catalog_revision;
        let catalog = std::sync::Arc::new(agenda::Catalog::new(items, p));
        data.agenda_catalog = Some(agenda::CachedCatalog {
            revision,
            import_revision: data.import_revision,
            today: p.today,
            timezone: zone.into(),
            imports: digest.clone(),
            catalog: catalog.clone(),
        });
        Ok((catalog, revision, digest, diagnostics))
    }
    pub(super) async fn accept_calendar_imports(
        &self,
        imports: std::collections::HashMap<String, Vec<crate::activity::model::ActivityEvent>>,
    ) -> Result<()> {
        let _guard = self.todo_guard.lock().await;
        let data = self.data.read().await;
        if data.events_by_source == imports {
            return Ok(());
        }
        let snapshot = data
            .agenda_snapshot
            .as_ref()
            .context("Agenda store unavailable")?;
        let mut ids: std::collections::HashSet<_> =
            snapshot.items.iter().map(|i| i.id.clone()).collect();
        let mut bytes = 4096usize;
        for item in &snapshot.items {
            bytes = bytes.saturating_add(serde_json::to_vec(item)?.len());
        }
        let mut count = 0;
        for event in imports.values().flatten() {
            count += 1;
            let item = agenda_adapter::imported(event)?;
            ensure!(
                ids.insert(item.id.clone()),
                "agenda import identity collision"
            );
            bytes = bytes.saturating_add(serde_json::to_vec(&item)?.len());
            ensure!(
                count <= 10000 && bytes <= 100 * 1024 * 1024,
                "combined agenda import exceeds 10000 imported records or 100 MiB catalog budget"
            );
        }
        drop(data);
        let store = self.writable_agenda().await?;
        // Only actual source changes write a revision. Midnight/zone projection
        // changes never touch the durable store or stored endpoints.
        let revision = store.invalidate_catalog().await?;
        let mut data = self.data.write().await;
        data.agenda_snapshot
            .as_mut()
            .context("Agenda cache unavailable")?
            .catalog_revision = revision;
        data.events_by_source = imports;
        data.import_revision += 1;
        Ok(())
    }
    pub(crate) async fn agenda_list(&self, request: ListRequest) -> Result<ListResult> {
        let (p, zone) = self.agenda_context().await?;
        let (catalog, revision, imports, diagnostics) = self.cached_catalog(&p, &zone).await?;
        let mut result = agenda::list(&catalog, revision, &imports, &p, &zone, request)?;
        result.diagnostics = diagnostics;
        Ok(result)
    }
    pub(crate) async fn agenda_markers(&self, request: MarkersRequest) -> Result<MarkersResult> {
        let (p, zone) = self.agenda_context().await?;
        let (catalog, revision, _, diagnostics) = self.cached_catalog(&p, &zone).await?;
        let mut result = agenda::markers(&catalog, revision, &p, &zone, request)?;
        result.diagnostics = diagnostics;
        Ok(result)
    }
    pub(crate) async fn agenda_get(&self, id: &str) -> Result<Item> {
        identifier(id, field_name!("id"))?;
        let (p, zone) = self.agenda_context().await?;
        let (catalog, revision, _, _) = self.cached_catalog(&p, &zone).await?;
        let item =
            (catalog.get(id)).ok_or_else(|| say(NotRead::NotFound, "agenda item not found"))?;
        Ok(Item {
            item: item.clone(),
            catalog_revision: revision,
        })
    }
    // Caller holds todo_guard. Recovery has one accepted-snapshot/publication
    // boundary shared by receipt reconciliation and missed-delta catchup.
    async fn reload_agenda_snapshot(
        &self,
        store: &crate::activity::agenda_store::Store,
    ) -> Result<()> {
        let snapshot = store.snapshot().await?;
        self.data.write().await.agenda_snapshot = Some(snapshot);
        self.publish_state(None).await;
        Ok(())
    }
    pub(crate) async fn agenda_receipt(&self, id: String) -> Result<Option<MutationResult>> {
        identifier(&id, field_name!("request_id"))?;
        let _guard = self.todo_guard.lock().await;
        let store = {
            let data = self.data.read().await;
            data.readable_agenda()?;
            data.agenda_store.clone().ok_or_else(unavailable)?
        };
        let receipt = store.receipt(id).await?;
        let cached_revision = self
            .data
            .read()
            .await
            .agenda_snapshot
            .as_ref()
            .map_or(0, |s| s.catalog_revision);
        if receipt
            .as_ref()
            .is_some_and(|r| r.catalog_revision > cached_revision)
        {
            // Explicit recovery after an uncertain commit reconciles accepted
            // reads too. Never replay the write or alter its historical receipt.
            self.reload_agenda_snapshot(&store).await?;
        }
        Ok(receipt)
    }
    fn legacy_request(&self) -> String {
        format!(
            "legacy-{}-{}",
            crate::time::unix_ms_i64(),
            self.todo_sequence.fetch_add(1, Ordering::Relaxed)
        )
    }
    /// Takes over what the store has done. It is done, also when this fails.
    async fn accept_agenda(&self, result: MutationResult) -> Result<MutationResult> {
        self.follow_agenda(&result).await.map_err(|error| {
            Cause::Unconfirmed.after(
                error,
                "agenda changed but not read again; resolve by receipt",
            )
        })?;
        Ok(result)
    }
    async fn follow_agenda(&self, result: &MutationResult) -> Result<()> {
        let (cached_revision, store) = {
            let data = self.data.read().await;
            (
                data.agenda_snapshot
                    .as_ref()
                    .map_or(0, |s| s.catalog_revision),
                data.agenda_store.clone(),
            )
        };
        if result.catalog_revision > cached_revision.saturating_add(1) {
            // A missing completion must not leave an incremental cache gap.
            let store = store.context("Agenda store unavailable")?;
            return self.reload_agenda_snapshot(&store).await;
        }
        let changed = self.data.write().await.apply_agenda_result(result)?;
        if changed {
            self.publish_state(None).await;
        }
        Ok(())
    }
    async fn check_agenda_capacity(&self, replacing: Option<&str>, extra: usize) -> Result<()> {
        let data = self.data.read().await;
        let snapshot = data.agenda_snapshot.as_ref().ok_or_else(unavailable)?;
        let mut bytes = extra.saturating_add(4096); // reserved record metadata growth
        for item in snapshot
            .items
            .iter()
            .filter(|i| Some(i.id.as_str()) != replacing)
        {
            bytes = bytes.saturating_add(serde_json::to_vec(item)?.len());
        }
        for event in data.events_by_source.values().flatten() {
            bytes =
                bytes.saturating_add(serde_json::to_vec(&agenda_adapter::imported(event)?)?.len());
        }
        within(
            bytes <= 100 * 1024 * 1024,
            "combined agenda catalog exceeds 100 MiB; remove records or sources before retrying",
        )
    }
    pub(crate) async fn agenda_create(
        &self,
        request_id: String,
        item: NewItem,
    ) -> Result<MutationResult> {
        let _guard = self.todo_guard.lock().await;
        let store = self.writable_agenda().await?;
        if store.receipt(request_id.clone()).await?.is_none() {
            self.check_agenda_capacity(None, serde_json::to_vec(&item)?.len())
                .await?;
        }
        let result = store.create(request_id, item).await?;
        self.accept_agenda(result).await
    }
    pub(crate) async fn agenda_patch(
        &self,
        request_id: String,
        id: String,
        revision: u64,
        patch: ItemPatch,
    ) -> Result<MutationResult> {
        let _guard = self.todo_guard.lock().await;
        let store = self.writable_agenda().await?;
        if store.receipt(request_id.clone()).await?.is_none() {
            let mut candidate = store.get(id.clone()).await?.ok_or_else(|| {
                missing("agenda item not found or imported calendar is read-only")
            })?;
            if let Some(v) = &patch.title {
                candidate.title = v.clone();
            }
            if let Some(v) = &patch.notes {
                candidate.notes = v.clone();
            }
            if let Some(v) = &patch.links {
                candidate.links = v.clone();
            }
            if let Some(v) = &patch.schedule {
                candidate.schedule = v.clone();
            }
            if let Some(v) = &patch.event {
                candidate.event = Some(v.clone());
            }
            if let Some(v) = &patch.task {
                candidate.task = Some(v.clone());
            }
            self.check_agenda_capacity(Some(&id), serde_json::to_vec(&candidate)?.len())
                .await?;
        }
        let result = store.patch(request_id, id, revision, patch).await?;
        self.accept_agenda(result).await
    }
    pub(crate) async fn agenda_delete(
        &self,
        request_id: String,
        id: String,
        revision: u64,
    ) -> Result<MutationResult> {
        let _guard = self.todo_guard.lock().await;
        let store = self.writable_agenda().await?;
        let result = store.delete(request_id, id, revision).await?;
        self.accept_agenda(result).await
    }
    pub(crate) async fn create_todo(
        &self,
        title: String,
        due_unix_ms: Option<i64>,
        due_date: Option<String>,
        priority: u8,
    ) -> Result<TodoItem> {
        check(
            !title.trim().is_empty(),
            field_name!("title"),
            Rule::Empty,
            "todo title cannot be empty",
        )?;
        check(
            priority <= 9,
            field_name!("priority"),
            Rule::Range { least: 0, most: 9 },
            "todo priority must be between 0 and 9",
        )?;
        check(
            due_date.is_none() || due_unix_ms.is_none(),
            field_name!("due_date"),
            Rule::Against {
                other: field_name!("due_unix_ms"),
            },
            "todo due date and instant are incompatible",
        )?;
        check(
            due_date.as_deref().is_none_or(|day| date(day).is_ok()),
            field_name!("due_date"),
            Rule::Form,
            "invalid civil date",
        )?;
        check(
            due_unix_ms.is_none_or(|at| chrono::DateTime::from_timestamp_millis(at).is_some()),
            field_name!("due_unix_ms"),
            Rule::Form,
            "invalid instant",
        )?;
        let schedule = if due_unix_ms.is_some() {
            let (_, timezone) = self.agenda_context().await?;
            Schedule {
                mode: ScheduleMode::Timed,
                end_unix_ms: due_unix_ms,
                timezone: Some(timezone),
                ..Schedule::default()
            }
        } else {
            Schedule {
                end_date: due_date,
                ..Schedule::default()
            }
        };
        let result = self
            .agenda_create(
                self.legacy_request(),
                NewItem {
                    kind: ItemKind::Task,
                    title: title.trim().into(),
                    notes: String::new(),
                    links: vec![],
                    schedule,
                    task: Some(TaskDetails {
                        priority: priority.into(),
                        ..TaskDetails::default()
                    }),
                    event: None,
                },
            )
            .await?;
        agenda_adapter::todo(result.item.as_ref().context("missing created task")?)
            .context("missing task details")
    }
    pub(crate) async fn complete_todo(&self, id: &str, completed: bool) -> Result<TodoItem> {
        let _guard = self.todo_guard.lock().await;
        let store = self.writable_agenda().await?;
        let record = store
            .get(id.into())
            .await?
            .ok_or_else(|| missing("todo was not found"))?;
        let mut task = record.task.ok_or_else(no_task)?;
        task.completed = completed;
        task.completed_unix_ms = completed.then(crate::time::unix_ms_i64);
        let result = store
            .patch(
                self.legacy_request(),
                id.into(),
                record.revision,
                ItemPatch {
                    task: Some(task),
                    ..ItemPatch::default()
                },
            )
            .await?;
        let result = self.accept_agenda(result).await?;
        agenda_adapter::todo(result.item.as_ref().context("missing task")?)
            .context("missing task details")
    }
    pub(crate) async fn delete_todo(&self, id: &str) -> Result<()> {
        let _guard = self.todo_guard.lock().await;
        let store = self.writable_agenda().await?;
        let record = store
            .get(id.into())
            .await?
            .ok_or_else(|| missing("todo was not found"))?;
        if record.kind != ItemKind::Task {
            return Err(no_task());
        }
        let result = store
            .delete(self.legacy_request(), id.into(), record.revision)
            .await?;
        self.accept_agenda(result).await?;
        Ok(())
    }
}

#[cfg(test)]
mod shutdown_tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_agenda_store_does_not_leave_the_locations_open() {
        let root = tempfile::tempdir().unwrap();
        let activity = ActivityService::with_paths(
            crate::state::StateStore::default(),
            root.path().join("config.json"),
            root.path().join("todos.json"),
        )
        .await;
        let agenda = activity.data.read().await.agenda_store.clone().unwrap();
        // Its worker has ended, so the next request to it fails.
        agenda.shutdown().await.unwrap();
        assert_eq!(
            activity.shutdown().await.unwrap_err().to_string(),
            "agenda worker closed"
        );
        let locations = activity.location_store.as_ref().unwrap();
        assert_eq!(
            locations.shutdown().await.unwrap_err().to_string(),
            "location store worker closed"
        );
    }
}
