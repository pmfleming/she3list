//! The service and its two databases: reading what the person chose, storing it, and
//! passing on what is wrong with either.
use super::*;
use crate::{
    persistence::{Databases, comes_soon, reason},
    settings::store as preferences,
};
use app_api::PERSISTENCE_HISTORY;
use shelllist_daemon_core::persistence::Choose;
use store::{NotDone, Ready, Unavailable, Why};

/// When something could not be read although the database is there.
const RETRY: Duration = Duration::from_secs(30);

fn preferences_unavailable(reason: impl std::fmt::Display) -> String {
    format!("preferences unavailable: {reason}")
}

fn read_error(error: store::ReadError) -> String {
    match error {
        store::ReadError::Unavailable(error) => reason(&error),
        other => other.to_string(),
    }
}

fn not_saved(why: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!(
        "{}; preferences cannot be saved",
        preferences_unavailable(why)
    )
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

/// What the shell is told: about the preferences, and beside it about the history.
pub(super) fn state(databases: &Databases) -> Persistence {
    Persistence {
        parts: databases
            .history
            .part(PERSISTENCE_HISTORY)
            .into_iter()
            .collect(),
        ..databases.preferences.state()
    }
}

impl ApplicationService {
    pub fn persistence(&self) -> Persistence {
        state(&self.databases)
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
            done = self.databases.preferences.choose(answer) => done,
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
        let error = self.databases.preferences.ready().err()?;
        (!comes_soon(&error)).then(|| preferences_unavailable(reason(&error)))
    }

    /// Whatever there is to do for the databases: tell the shell about them, and read the
    /// preferences if there may be others now. The history is read when somebody asks.
    /// `false`: try again later.
    pub(super) async fn settle_persistence(&self) -> bool {
        self.databases.preferences.unfence();
        self.databases.history.unfence();
        self.persistence_changes.send_if_modified(|last| {
            // In here, so that of two who tell it the last one has looked last.
            let state = self.persistence();
            let changed = *last != state;
            *last = state;
            changed
        });
        if self.databases.preferences.ready().is_err() {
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

    /// Read the preferences, if the database may hold others than those in memory. What it
    /// holds counts, also when that is less. The answer is the handle for a change of them.
    async fn load_stored(&self, read_from: &mut u64) -> Result<Ready, String> {
        let ready = self.databases.preferences.ready();
        let ready = ready.map_err(|error| reason(&error))?;
        if *read_from == ready.opening() {
            return Ok(ready);
        }
        let loaded = preferences::load(&self.databases.preferences)
            .await
            .map_err(read_error)?;
        let mut settings = self.settings.write().await;
        let changed = settings.revision != loaded.revision;
        *settings = Arc::new(loaded);
        drop(settings);
        *read_from = ready.opening();
        if changed {
            // The shell shows defaults until it hears of this.
            self.publish_state().await;
        }
        Ok(ready)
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
        self.databases.preferences.opened(ASKED_WAIT).await;
        let mut update = Arc::clone(&self.settings_updates).lock_owned().await;
        // A change of one field is made to what is stored, so that has to be known.
        let ready = self.load_stored(&mut update).await.map_err(not_saved)?;
        let (next, settings) =
            self.settings
                .read()
                .await
                .prepare_patch(target_id.clone(), category, new_workspace)?;
        let stored = settings.clone();
        let storage = Arc::clone(&self.databases.preferences);
        let software = Arc::clone(&self.software);
        let memory = Arc::clone(&self.settings);
        let catalog = Arc::clone(&*self.catalog.read().await);
        let revision = Arc::clone(&self.software_revision);
        // In a task of its own: a caller that goes away must not leave a preference on
        // disk that memory does not know.
        tokio::spawn(async move {
            let _update = update;
            preferences::put_preference(&storage, &ready, &target_id, &stored)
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
        tokio::join!(
            self.databases.preferences.opened(CLOSING_WAIT),
            self.databases.history.opened(CLOSING_WAIT),
        );
        self.settle_persistence().await;
        let mut history = self.history.lock().await;
        let mut saved = history.flush(true).await;
        if saved.is_err() {
            // A write with an unknown outcome is sent again to the reopened database.
            self.databases.history.opened(CLOSING_WAIT).await;
            saved = history.flush(true).await;
        }
        if let Err(error) = saved {
            tracing::warn!(%error, "final resource history could not be saved");
        }
        tokio::join!(
            self.databases.preferences.shutdown(CLOSING_WAIT),
            self.databases.history.shutdown(CLOSING_WAIT),
        );
    }
}

pub(super) async fn track(service: std::sync::Weak<ApplicationService>) {
    let Some(first) = service.upgrade() else {
        return;
    };
    let mut preferences = first.databases.preferences.changes();
    let mut history = first.databases.history.changes();
    drop(first);
    loop {
        for changes in [&mut preferences, &mut history].into_iter().flatten() {
            changes.borrow_and_update();
        }
        let Some(service) = service.upgrade() else {
            return;
        };
        let settled = service.settle_persistence().await;
        drop(service);
        tokio::select! {
            () = changed(&mut preferences) => {}
            () = changed(&mut history) => {}
            () = time::sleep(RETRY), if !settled => {}
        }
    }
}

/// Never, if there is no such database or nobody writes to it any more.
async fn changed(changes: &mut Option<watch::Receiver<u64>>) {
    let heard = match changes {
        Some(changes) => changes.changed().await.is_ok(),
        None => false,
    };
    if !heard {
        std::future::pending::<()>().await;
    }
}
