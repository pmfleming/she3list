//! The service and its database: reading it when it is there, storing what the person
//! chose, and passing on what is wrong with it.
use super::*;
use crate::{
    persistence::{comes_soon, reason},
    settings::store as preferences,
};
use shelllist_daemon_core::persistence::Choose;
use store::{NotDone, Unavailable, Why};

/// When something could not be read although the database is there.
const RETRY: Duration = Duration::from_secs(30);

fn catalog_unavailable(reason: impl std::fmt::Display) -> String {
    format!("software catalog store unavailable: {reason}")
}

fn read_error(error: store::ReadError) -> String {
    match error {
        store::ReadError::Unavailable(error) => reason(&error),
        other => other.to_string(),
    }
}

fn not_saved(why: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("{}; preferences cannot be saved", catalog_unavailable(why))
}

/// A change that may or may not be stored. It must not be told as a refusal.
#[derive(Debug)]
pub(crate) struct OutcomeUnknown(String);

impl std::fmt::Display for OutcomeUnknown {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "outcome unknown: the preference may have been stored; what is shown in a moment \
             is what is stored: {}",
            self.0
        )
    }
}

impl std::error::Error for OutcomeUnknown {}

impl ApplicationService {
    pub fn persistence(&self) -> Persistence {
        self.storage.state()
    }

    pub fn subscribe_persistence(&self) -> watch::Receiver<Persistence> {
        self.persistence_changes.subscribe()
    }

    /// Carry out what a person chose, and take over what is in the database then.
    ///
    /// Whoever stops waiting does not stop the work, and neither does the end of this
    /// process: the next one finishes it. But then nobody can say yet that it was done.
    pub async fn choose_persistence(&self, answer: Choose) -> Result<Persistence, NotDone> {
        let mut stop = self.stop.subscribe();
        let done = tokio::select! {
            // First, so that the work has begun when the other one is looked at.
            biased;
            done = self.storage.choose(answer) => done,
            () = wait_for_stop(&mut stop) => Err(NotDone::Unavailable(Unavailable {
                why: Why::Stopped,
                detail: "the daemon is stopping while the choice is being carried out; \
                         the state after its next start tells what became of it".into(),
            })),
        };
        self.settle_persistence().await;
        done.map(|()| self.persistence())
    }

    /// Why the preferences in the catalog may not be the person's, unless the database is
    /// only being opened.
    pub(super) fn catalog_trouble(&self) -> Option<String> {
        let error = self.storage.ready().err()?;
        (!comes_soon(&error)).then(|| catalog_unavailable(reason(&error)))
    }

    /// Whatever there is to do for the database: tell the shell about it, and read from it
    /// if it may hold something else now. `false`: try again later.
    pub(super) async fn settle_persistence(&self) -> bool {
        self.storage.unfence();
        self.persistence_changes.send_if_modified(|last| {
            // In here, so that of two who tell it the last one has looked last.
            let state = self.storage.state();
            let changed = *last != state;
            *last = state;
            changed
        });
        if self.storage.ready().is_err() {
            return true;
        }
        let read = self
            .load_stored(&mut *self.settings_updates.lock().await)
            .await;
        if let Err(error) = &read {
            tracing::warn!(error, "the preferences could not be read");
        }
        read.is_ok()
    }

    /// Read the preferences, if the database may hold others than those in memory. What it holds counts, also when that is less.
    async fn load_stored(&self, read_from: &mut u64) -> Result<(), String> {
        let generation = self.storage.generation();
        if *read_from == generation {
            return Ok(());
        }
        let loaded = preferences::load(&self.storage).await.map_err(read_error)?;
        let mut settings = self.settings.write().await;
        let changed = settings.revision != loaded.revision;
        *settings = Arc::new(loaded);
        drop(settings);
        *read_from = generation;
        if changed {
            // The shell shows defaults until it hears of this.
            self.publish_state().await;
        }
        Ok(())
    }

    /// Change one preference. It is acknowledged when it is on disk and refused when it
    /// cannot get there, never acknowledged and then lost. If nobody knows, the error is an
    /// [`OutcomeUnknown`], and the caretaker reads what is there.
    pub(super) async fn store_preference(
        &self,
        target_id: String,
        category: Option<Option<String>>,
        new_workspace: Option<bool>,
    ) -> anyhow::Result<ApplicationSettings> {
        self.storage.opened(ASKED_WAIT).await;
        let mut update = Arc::clone(&self.settings_updates).lock_owned().await;
        // A change of one field is made to what is stored, so that has to be known.
        self.load_stored(&mut update).await.map_err(not_saved)?;
        let (next, settings) =
            self.settings
                .read()
                .await
                .prepare_patch(target_id.clone(), category, new_workspace)?;
        let stored = settings.clone();
        let storage = Arc::clone(&self.storage);
        let software = Arc::clone(&self.software);
        let memory = Arc::clone(&self.settings);
        let catalog = Arc::clone(&*self.catalog.read().await);
        let revision = Arc::clone(&self.software_revision);
        // In a task of its own: a caller that goes away must not leave a preference on
        // disk that memory does not know.
        tokio::spawn(async move {
            let _update = update;
            preferences::put_preference(&storage, &target_id, &stored)
                .await
                .map_err(|error| match error {
                    store::WriteError::Unavailable(error) => not_saved(reason(&error)),
                    store::WriteError::Uncertain(why) => OutcomeUnknown(why).into(),
                    other => not_saved(other),
                })?;
            let mut held = software.lock().await;
            if let Some(cache) = held.as_mut() {
                let snapshot = cache.current(&catalog, &next);
                revision.store(snapshot.revision, Ordering::Release);
            }
            *memory.write().await = Arc::new(next);
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        Ok(settings)
    }

    /// The last thing the service does.
    pub(super) async fn save_everything(&self) {
        self.storage.opened(CLOSING_WAIT).await;
        self.settle_persistence().await;
        let mut history = self.history.lock().await;
        let mut saved = history.flush(true).await;
        if saved.is_err() {
            // A write with an unknown outcome is sent again to the reopened database.
            self.storage.opened(CLOSING_WAIT).await;
            saved = history.flush(true).await;
        }
        if let Err(error) = saved {
            tracing::warn!(%error, "final resource history could not be saved");
        }
        self.storage.shutdown(CLOSING_WAIT).await;
    }
}

pub(super) async fn track(service: std::sync::Weak<ApplicationService>) {
    let Some(first) = service.upgrade() else {
        return;
    };
    let mut changes = first.storage.changes();
    drop(first);
    loop {
        if let Some(changes) = &mut changes {
            changes.borrow_and_update();
        }
        let Some(service) = service.upgrade() else {
            return;
        };
        let settled = service.settle_persistence().await;
        drop(service);
        let changed = async {
            let heard = match &mut changes {
                Some(changes) => changes.changed().await.is_ok(),
                None => false,
            };
            if !heard {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            () = changed => {}
            () = time::sleep(RETRY), if !settled => {}
        }
    }
}
