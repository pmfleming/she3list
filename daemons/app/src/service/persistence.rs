//! The service and its two databases: reading what the person chose, storing it, and
//! passing on what is wrong with either.
use super::*;
use crate::{
    persistence::{
        Databases, Look, comes_soon,
        question::{self, Open},
        reason,
    },
    settings::{Change, store as preferences},
};
use app_api::{
    PERSISTENCE_HISTORY,
    kept::{HistoryAnswer, HistoryQuestion},
    params::AnswerHistoryParams,
    refusals::{NotAnswered, NotChanged},
};
use shelllist_daemon_core::{
    persistence::{Choose, NotChosen},
    socket::Unknown,
};
use store::{NotDone, Ready};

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
    let why = preferences_unavailable(why);
    say(
        NotChanged::NotStored,
        format!("{why}; preferences cannot be saved"),
    )
}

/// A change that may or may not be stored. It must not be told as a refusal to do it.
fn unconfirmed(why: &str) -> anyhow::Error {
    refuse(
        Refused::<NotChanged>::Unknown(Unknown::Unconfirmed),
        format!(
            "outcome unknown: the preference may have been stored; what is shown in a moment \
             is what is stored: {why}"
        ),
    )
}

fn not_chosen(error: &NotDone) -> Refused<NotChosen> {
    tracing::info!(%error, "what a person chose was not carried out");
    Refused::Said(match error {
        NotDone::NotBroken => NotChosen::NotBroken,
        NotDone::Outdated => NotChosen::Outdated,
        NotDone::AlreadyAsked => NotChosen::AlreadyAsked,
        NotDone::NoSnapshot => NotChosen::NoSnapshot,
        NotDone::NotOffered => NotChosen::NotOffered,
        NotDone::StillBroken(_) => NotChosen::StillBroken,
        NotDone::Unavailable(_) => NotChosen::Unavailable,
    })
}

fn now_ms() -> i64 {
    i64::try_from(now_milliseconds()).unwrap_or(i64::MAX)
}

/// The open question about the history, as this process knows it.
#[derive(Default)]
pub(super) struct HistoryQuestions {
    known: Mutex<Known>,
    /// Changed only while `known` is held. Whoever asks for the state does not wait.
    told: StdMutex<Option<HistoryQuestion>>,
}

#[derive(Default)]
struct Known {
    /// The opening of the preferences that `stored` was read from, as in
    /// [`ApplicationService::load_stored`].
    read_from: u64,
    stored: Option<Open>,
    open: Option<Open>,
}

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

    pub fn kept(&self) -> Kept {
        // In this order, so that nobody is told of a history that is in use and of a question
        // about it.
        let databases = self.persistence();
        let history = self.told_question();
        Kept { databases, history }
    }

    fn told_question(&self) -> Option<HistoryQuestion> {
        let told = self.history_question.told.lock();
        let told = told.unwrap_or_else(std::sync::PoisonError::into_inner);
        // It may be over, and nobody has looked at it yet.
        let open = |_: &_| {
            matches!(
                self.databases.history.look(),
                Look::Looking | Look::Unreadable(_)
            )
        };
        told.clone().filter(open)
    }

    pub fn subscribe_persistence(&self) -> watch::Receiver<Kept> {
        self.persistence_changes.subscribe()
    }

    /// Carry out what a person chose, and take over what is in the database then.
    ///
    /// Whoever stops waiting does not stop the work, and neither does the end of this
    /// process: the next one finishes it. But then nobody can say yet that it was done.
    pub async fn choose_persistence(&self, answer: Choose) -> Result<Kept, Refused<NotChosen>> {
        let mut stop = self.stop.subscribe();
        let done = tokio::select! {
            // First, so that the work has begun when the other one is looked at.
            biased;
            done = self.databases.preferences.choose(answer) => done.map_err(|error| not_chosen(&error)),
            // The state after the next start tells what became of it.
            () = wait_for_stop(&mut stop) => Err(Refused::Unknown(Unknown::Unconfirmed)),
        };
        self.settle_persistence().await;
        done.map(|()| self.kept())
    }

    /// Carry out what the person chose for a history that cannot be read. As with
    /// [`Self::choose_persistence`], the work goes on without whoever asked for it.
    pub async fn answer_history(
        &self,
        params: AnswerHistoryParams,
    ) -> Result<Kept, Refused<NotAnswered>> {
        let mut stop = self.stop.subscribe();
        let done = tokio::select! {
            biased;
            done = self.carry_out(params) => done,
            () = wait_for_stop(&mut stop) => Err(Refused::Unknown(Unknown::Unconfirmed)),
        };
        if let Err(refused) = &done {
            tracing::info!(?params, ?refused, "an answer about the history did nothing");
        }
        self.settle_persistence().await;
        done.map(|()| self.kept())
    }

    async fn carry_out(
        &self,
        AnswerHistoryParams { question, answer }: AnswerHistoryParams,
    ) -> Result<(), Refused<NotAnswered>> {
        let history = &self.databases.history;
        // The file can change under the store's question, and then it is looked at anew.
        for _ in 0..3 {
            // At a start nobody knows yet whether the question is still there.
            tokio::join!(
                self.databases.preferences.opened(ASKED_WAIT),
                history.opened(ASKED_WAIT),
            );
            let turn = history.answering().await;
            self.look_at_history().await;
            let Some(open) = self.told_question() else {
                return Err(Refused::Said(self.no_question(question)));
            };
            if open.since_ms != question {
                return Err(Refused::Said(NotAnswered::Another));
            }
            if answer == HistoryAnswer::Wait {
                return self.wait_for_history(question).await;
            }
            let Look::Unreadable(found) = history.look() else {
                continue;
            };
            tracing::warn!(why = ?found.why, "the person has chosen to begin an empty history");
            return match history.give_up(found.found_ms, &turn).await {
                Ok(true) => Ok(()),
                Ok(false) => Err(Refused::Said(NotAnswered::Readable)),
                Err(NotDone::Outdated | NotDone::NotBroken) => continue,
                Err(error) => {
                    tracing::warn!(%error, "the history did not begin empty");
                    Err(Refused::Said(match error {
                        NotDone::Unavailable(_) => NotAnswered::Unavailable,
                        _ => NotAnswered::NotDone,
                    }))
                }
            };
        }
        Err(Refused::Said(NotAnswered::NotDone))
    }

    /// Why a question that somebody has answered is not there any more.
    fn no_question(&self, question: i64) -> NotAnswered {
        let history = &self.databases.history;
        match history.look() {
            // The question is named after the time when it began.
            Look::Readable if history.replaced_ms().is_some_and(|at_ms| at_ms >= question) => {
                NotAnswered::BegunEmpty
            }
            Look::Readable => NotAnswered::Readable,
            _ => NotAnswered::Unavailable,
        }
    }

    /// Write down that the person waits. Only then is it so.
    async fn wait_for_history(&self, question: i64) -> Result<(), Refused<NotAnswered>> {
        let preferences = &self.databases.preferences;
        let mut known = self.history_question.known.lock().await;
        let open = known.open.clone();
        let Some(open) = open.filter(|open| open.since_ms == question) else {
            return Err(Refused::Said(NotAnswered::Another));
        };
        if open.waits_since_ms.is_some() {
            return Ok(());
        }
        let not_stored = |error: &dyn std::fmt::Display| {
            tracing::warn!(%error, "it cannot be written down that the person waits");
            Refused::Said(NotAnswered::NotStored)
        };
        let ready = preferences.ready().map_err(|error| not_stored(&error))?;
        let open = open.waiting(now_ms());
        // Until the end of this is known, what is stored has to be read again.
        known.read_from = 0;
        match question::keep(preferences, &ready, Some(&open)).await {
            Ok(()) => {}
            Err(store::WriteError::Uncertain(_)) => {
                return Err(Refused::Unknown(Unknown::Unconfirmed));
            }
            Err(error) => return Err(not_stored(&error)),
        }
        known.read_from = ready.opening();
        (known.stored, known.open) = (Some(open.clone()), Some(open));
        Ok(())
    }

    /// Find out whether there is a question about the history. `false`: try again later.
    async fn look_at_history(&self) -> bool {
        let (preferences, history) = (&self.databases.preferences, &self.databases.history);
        let mut known = self.history_question.known.lock().await;
        let known = &mut *known;
        let ready = preferences.ready();
        match &ready {
            Ok(ready) if known.read_from != ready.opening() => {
                match question::load(preferences).await {
                    Ok(stored) => {
                        known.open = Open::or_earlier(known.open.take(), stored.clone());
                        (known.stored, known.read_from) = (stored, ready.opening());
                    }
                    Err(error) => {
                        tracing::warn!(%error, "the question about the history could not be read");
                        return false;
                    }
                }
            }
            // The person may have answered before this start. They are not asked again until
            // that is known.
            Err(error) if known.read_from == 0 && comes_soon(error) => return true,
            _ => {}
        }
        let now = match history.look() {
            // The question stays while the daemon tries again.
            Look::Looking => return true,
            Look::Readable => {
                known.open = None;
                None
            }
            Look::Away => None,
            Look::Unreadable(found) => {
                known.open = Open::about(&found, known.open.take(), now_ms());
                known.open.as_ref().map(|open| open.told(&found))
            }
        };
        let told = self.history_question.told.lock();
        *told.unwrap_or_else(std::sync::PoisonError::into_inner) = now;
        true
    }

    /// Write down what the next start has to know of the question. `false`: try again later.
    async fn store_question(&self) -> bool {
        let preferences = &self.databases.preferences;
        let mut known = self.history_question.known.lock().await;
        let Ok(ready) = preferences.ready() else {
            return true;
        };
        // What another opening has is read first.
        if known.read_from != ready.opening() || known.stored == known.open {
            return true;
        }
        known.read_from = 0;
        if let Err(error) = question::keep(preferences, &ready, known.open.as_ref()).await {
            tracing::warn!(%error, "the question about the history could not be written down");
            return false;
        }
        known.read_from = ready.opening();
        known.stored = known.open.clone();
        true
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
        let looked = self.look_at_history().await;
        self.persistence_changes.send_if_modified(|last| {
            // In here, so that of two who tell it the last one has looked last.
            let state = self.kept();
            let changed = *last != state;
            *last = state;
            changed
        });
        // Nobody waits for the disk to hear of it.
        let settled = self.store_question().await && looked;
        if self.databases.preferences.ready().is_err() {
            return settled;
        }
        let read = self
            .load_stored(&mut *self.settings_updates.lock().await)
            .await;
        if let Err(error) = &read {
            tracing::warn!(error, "the preferences could not be read");
        }
        read.is_ok() && settled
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
            tell(&self.state_changes, |now| &mut now.settings);
        }
        Ok(ready)
    }

    /// Change one preference. It is acknowledged when it is on disk and refused when it
    /// cannot get there, never acknowledged and then lost. If nobody knows, the error is an
    /// [`unconfirmed`] one, and the caretaker reads what is there.
    pub(super) async fn store_preference(
        &self,
        target_id: String,
        category: Option<Option<String>>,
        new_workspace: Option<bool>,
    ) -> anyhow::Result<ApplicationSettings> {
        let change = Change::new(category, new_workspace)?;
        self.databases.preferences.opened(ASKED_WAIT).await;
        let mut update = Arc::clone(&self.settings_updates).lock_owned().await;
        // A change of one field is made to what is stored, so that has to be known.
        let ready = self.load_stored(&mut update).await.map_err(not_saved)?;
        let (next, settings) = (self.settings.read().await).changed(target_id.clone(), change);
        let storage = Arc::clone(&self.databases.preferences);
        let software = Arc::clone(&self.software);
        let memory = Arc::clone(&self.settings);
        let catalog = Arc::clone(&*self.catalog.read().await);
        let revision = Arc::clone(&self.software_revision);
        let changes = self.state_changes.clone();
        // In a task of its own: a caller that goes away must not leave a preference on
        // disk that memory does not know.
        tokio::spawn(async move {
            let _update = update;
            preferences::put_change(&storage, &ready, &target_id, change)
                .await
                .map_err(|error| match error {
                    store::WriteError::Unavailable(error) => not_saved(reason(&error)),
                    store::WriteError::Uncertain(why) => unconfirmed(&why),
                    other => not_saved(other),
                })?;
            let mut held = software.lock().await;
            let software_changed = held.as_mut().is_some_and(|cache| {
                let now = cache.current(&catalog, &next).revision;
                revision.swap(now, Ordering::AcqRel) != now
            });
            let settings_changed = memory.read().await.revision != next.revision;
            *memory.write().await = Arc::new(next);
            if settings_changed {
                tell(&changes, |now| &mut now.settings);
            }
            if software_changed {
                tell(&changes, |now| &mut now.catalog);
            }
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
