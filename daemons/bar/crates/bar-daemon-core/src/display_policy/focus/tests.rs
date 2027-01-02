use super::*;
use crate::activity::refusal::refused;
use Value::{Fraction, Switch, Whole};
use anyhow::bail;
use shelllist_daemon_core::socket::{Refused, Unknown};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct Fake {
    values: RefCell<Values>,
    calls: RefCell<Vec<Values>>,
    reject: Cell<bool>,
    ignore: Cell<bool>,
    ineligible: Cell<bool>,
    resume: Option<StateStore>,
    obstruct_save: Option<std::path::PathBuf>,
}
impl Backend for Fake {
    async fn eligible(&self) -> Result<()> {
        if self.ineligible.get() {
            bail!("inactive session");
        }
        if let Some(store) = &self.resume {
            store.record_resume().await;
        }
        Ok(())
    }
    async fn values(&self) -> Result<Values> {
        Ok(self.values.borrow().clone())
    }
    async fn configure(&self, values: &Values) -> Result<()> {
        self.calls.borrow_mut().push(values.clone());
        if self.reject.get() {
            bail!("compositor rejected change");
        }
        if !self.ignore.get() {
            self.values.borrow_mut().extend(values.clone());
        }
        if let Some(path) = &self.obstruct_save {
            std::fs::create_dir_all(path)?;
        }
        Ok(())
    }
}
fn values<const N: usize>(values: [(&str, Value); N]) -> Values {
    values.map(|(key, value)| (key.into(), value)).into()
}
fn fake() -> Fake {
    Fake {
        values: RefCell::new(values([
            ("input:follow_mouse", Whole(1)),
            ("misc:mouse_move_focuses_monitor", Switch(true)),
            ("cursor:no_warps", Switch(false)),
        ])),
        ..Default::default()
    }
}

#[test]
fn only_known_options_with_values_of_their_kind_get_to_the_compositor() {
    for (key, value) in [
        ("exec", Whole(1)),
        ("input:follow_mouse\"] = 1 }); evil()", Whole(1)),
        ("input:follow_mouse", Switch(true)),
        ("input:follow_mouse", Whole(4)),
        ("input:follow_mouse", Whole(-1)),
        ("input:follow_mouse", Fraction(1.5)),
        ("cursor:no_warps", Whole(1)),
        ("input:follow_mouse_threshold", Fraction(-0.1)),
        ("input:follow_mouse_threshold", Fraction(1001.0)),
        ("input:follow_mouse_threshold", Fraction(f64::NAN)),
        ("input:follow_mouse_shrink", Whole(301)),
    ] {
        let refused = refused::<NotChanged>(command(&values([(key, value)])).unwrap_err());
        assert!(matches!(refused, Refused::Invalid { .. }), "{refused:?}");
    }
    assert!(command(&Values::new()).is_err());
    for (key, kind) in OPTIONS {
        let value = match kind {
            Bool => Switch(true),
            Int(max) => Whole(*max),
            Float(max) => Fraction(*max),
        };
        assert!(command(&values([(key, value)])).is_ok());
    }
    assert_eq!(
        command(&values([("cursor:no_warps", Switch(true))])).unwrap(),
        "hl.config({ [\"cursor.no_warps\"] = true })"
    );
    assert!(same(&Fraction(1.0), &Fraction(1.00001)));
}

/// What an older daemon saved is still read, also a whole number for a fraction.
#[tokio::test]
async fn the_file_has_the_values_as_the_compositor_writes_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("focus.json");
    let file = r#"{"saved":{"cursor:no_warps":true,"input:follow_mouse":2,
        "input:follow_mouse_threshold":1},"previous":{"input:follow_mouse_threshold":0.5}}"#;
    std::fs::write(&path, file).unwrap();
    let document = Document::load(&path).await.unwrap();
    let saved = values([
        ("cursor:no_warps", Switch(true)),
        ("input:follow_mouse", Whole(2)),
        ("input:follow_mouse_threshold", Fraction(1.0)),
    ]);
    assert_eq!(document.saved, saved);
    document.save(&path).await.unwrap();
    assert_eq!(Document::load(&path).await.unwrap(), document);

    // A wrong file is nothing that the caller of a method did.
    std::fs::write(&path, r#"{"saved":{"exec":1},"previous":{}}"#).unwrap();
    let wrong = refused::<NotChanged>(Document::load(&path).await.unwrap_err());
    assert!(matches!(wrong, Refused::Failed { .. }), "{wrong:?}");
}
#[tokio::test]
async fn sparse_preferences_are_verified_persistent_reapplied_and_restorable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("focus.json");
    let store = StateStore::default();
    let backend = fake();
    let original = backend.values.borrow().clone();
    let observed = reconcile(&backend, &store, &path).await.unwrap();
    assert_eq!(observed.values, original);
    assert!(
        backend.calls.borrow().is_empty(),
        "opening settings is read-only"
    );
    let patch = values([
        ("input:follow_mouse", Whole(0)),
        ("misc:mouse_move_focuses_monitor", Switch(false)),
    ]);
    let result = change(&backend, Some(patch.clone()), &store, &path)
        .await
        .unwrap();
    assert_eq!(result.saved, patch);
    assert_eq!(
        result.values["cursor:no_warps"],
        Switch(false),
        "unowned settings are untouched"
    );
    reconcile(&backend, &store, &path).await.unwrap();
    assert_eq!(
        backend.calls.borrow().len(),
        1,
        "working values are not rewritten"
    );
    *backend.values.borrow_mut() = original.clone(); // compositor config reload / restart
    reconcile(&backend, &store, &path).await.unwrap();
    assert_eq!(backend.calls.borrow().len(), 2);
    change(
        &backend,
        Some(values([("input:follow_mouse", Whole(2))])),
        &store,
        &path,
    )
    .await
    .unwrap();
    let reset = change(&backend, None, &store, &path).await.unwrap();
    assert_eq!(
        reset.values, original,
        "reset restores the values before the first override"
    );
    assert!(reset.saved.is_empty());
    let saved = Document::load(&path).await.unwrap();
    assert_eq!(saved, Document::default());
}
#[tokio::test]
async fn invalid_unsupported_unacknowledged_and_ineligible_changes_are_not_saved() {
    for failure in [
        "invalid",
        "unsupported",
        "rejected",
        "unacknowledged",
        "session",
        "sleep",
        "resume",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("focus.json");
        let store = StateStore::default();
        let mut backend = fake();
        let original = backend.values.borrow().clone();
        let mut patch = values([("input:follow_mouse", Whole(0))]);
        match failure {
            "invalid" => patch = values([("exec", Whole(1))]),
            "unsupported" => patch = values([("input:focus_on_close", Whole(1))]),
            "rejected" => backend.reject.set(true),
            "unacknowledged" => backend.ignore.set(true),
            "session" => backend.ineligible.set(true),
            "sleep" => store.record_sleep_preparation(true).await,
            "resume" => backend.resume = Some(store.clone()),
            _ => unreachable!(),
        }
        let result = change(&backend, Some(patch), &store, &path).await;
        let refused = refused::<NotChanged>(result.unwrap_err());
        match failure {
            "invalid" => assert!(matches!(refused, Refused::Invalid { .. })),
            "unsupported" => assert_eq!(refused, Refused::Said(NotChanged::NoCompositor)),
            "unacknowledged" => assert_eq!(refused, Refused::Said(NotChanged::NotShown)),
            "sleep" | "resume" => assert_eq!(refused, Refused::Said(NotChanged::Sleep)),
            // It is not put back either.
            "rejected" => assert_eq!(refused, Refused::Unknown(Unknown::Unconfirmed)),
            _ => assert!(matches!(refused, Refused::Failed { .. }), "{refused:?}"),
        }
        assert!(!path.exists(), "{failure} must not persist");
        assert_eq!(*backend.values.borrow(), original);
    }
}
#[tokio::test]
async fn failed_persistence_rolls_back_compositor_and_unsupported_saved_options_can_be_reset() {
    let dir = tempfile::tempdir().unwrap();
    let mut backend = fake();
    let store = StateStore::default();
    let original = backend.values.borrow().clone();
    // Obstruct the atomic rename only after the compositor has changed, so this
    // exercises rollback on persistence failure rather than a failed load.
    let blocker = dir.path().join("blocker");
    backend.obstruct_save = Some(blocker.clone());
    assert!(
        change(
            &backend,
            Some(values([("input:follow_mouse", Whole(0))])),
            &store,
            &blocker
        )
        .await
        .is_err()
    );
    assert_eq!(*backend.values.borrow(), original);
    assert_eq!(
        backend.calls.borrow().len(),
        2,
        "apply followed by rollback"
    );
    backend.calls.borrow_mut().clear();
    backend.obstruct_save = None;
    let path = dir.path().join("focus.json");
    let document = Document {
        saved: values([("input:focus_on_close", Whole(2))]),
        previous: values([("input:focus_on_close", Whole(0))]),
    };
    document.save(&path).await.unwrap();
    let state = reconcile(&backend, &store, &path).await.unwrap();
    assert!(state.error.is_some());
    assert!(!state.values.contains_key("input:focus_on_close"));
    assert!(backend.calls.borrow().is_empty());
    assert!(
        change(&backend, None, &store, &path)
            .await
            .unwrap()
            .saved
            .is_empty()
    );
}
