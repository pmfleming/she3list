//! Sparse, persistent overrides for Hyprland's global focus behaviour.
//! No preferences are changed until explicitly saved; unknown compositor options
//! are omitted instead of presenting guessed defaults as observed state.
use super::{
    HyprlandClient, NotChanged, POLICY_WRITE, ensure_enabled, layout,
    refusal::{need, no, not_ordered, not_seen, unconfirmed},
};
use crate::{
    activity::refusal::{Cause, check, kept, wrong},
    paths::{data_file, load_json_or_default, save_json_atomic},
    state::StateStore,
};
use anyhow::{Context, Result, ensure};
pub(crate) use bar_api::compositor::displays::focus::{State, Value, Values};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use shelllist_daemon_core::{XdgRoot, field_name, socket::Rule};
use std::{collections::BTreeMap, path::Path, time::Duration};

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Int(i64),
    Float(f64),
}
use Kind::{Bool, Float, Int};
const OPTIONS: &[(&str, Kind)] = &[
    ("input:follow_mouse", Int(3)),
    ("misc:mouse_move_focuses_monitor", Bool),
    ("input:mouse_refocus", Bool),
    ("input:follow_mouse_threshold", Float(1000.0)),
    ("input:follow_mouse_shrink", Int(300)),
    ("input:float_switch_override_focus", Int(2)),
    ("misc:always_follow_on_dnd", Bool),
    ("misc:layers_hog_keyboard_focus", Bool),
    ("input:special_fallthrough", Bool),
    ("binds:window_direction_monitor_fallback", Bool),
    ("binds:focus_preferred_method", Int(1)),
    ("binds:movefocus_cycles_fullscreen", Bool),
    ("binds:movefocus_cycles_groupfirst", Bool),
    ("misc:focus_on_activate", Bool),
    ("input:focus_on_close", Int(2)),
    ("misc:on_focus_under_fullscreen", Int(2)),
    ("misc:initial_workspace_tracking", Int(2)),
    ("cursor:no_warps", Bool),
    ("cursor:persistent_warps", Bool),
    ("cursor:warp_on_change_workspace", Int(2)),
    ("cursor:warp_on_toggle_special", Int(2)),
    ("binds:workspace_center_on", Int(1)),
    ("cursor:warp_back_after_non_mouse_input", Bool),
    ("binds:workspace_back_and_forth", Bool),
    ("binds:allow_workspace_cycles", Bool),
    ("binds:hide_special_on_workspace_change", Bool),
];

#[derive(Debug, Clone, Default, PartialEq)]
struct Document {
    saved: Values,
    previous: Values,
}

/// The same as it is in the file, where a value is as the compositor writes it.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    saved: BTreeMap<String, Json>,
    previous: BTreeMap<String, Json>,
}

impl Document {
    async fn load(path: &Path) -> Result<Self> {
        let file: Saved = load_json_or_default(path, "focus settings").await?;
        let read = |values: BTreeMap<String, Json>| {
            let read = |(key, json): (String, Json)| {
                let value = kind(&key)?.read(&json);
                let value = value.with_context(|| format!("Invalid value for {key}"))?;
                Ok((key, value))
            };
            values.into_iter().map(read).collect::<Result<Values>>()
        };
        Ok(Self {
            saved: read(file.saved).map_err(kept)?,
            previous: read(file.previous).map_err(kept)?,
        })
    }

    async fn save(&self, path: &Path) -> Result<()> {
        let (saved, previous) = (json(&self.saved), json(&self.previous));
        save_json_atomic(path, &Saved { saved, previous }).await
    }
}

/// For the compositor and the file.
fn json(values: &Values) -> BTreeMap<String, Json> {
    let json = |value: &Value| match *value {
        Value::Switch(value) => value.into(),
        Value::Whole(value) => value.into(),
        Value::Fraction(value) => value.into(),
    };
    let values = values.iter();
    values.map(|(key, it)| (key.clone(), json(it))).collect()
}

impl Kind {
    fn read(self, json: &Json) -> Option<Value> {
        let value = match self {
            Bool => Value::Switch(json.as_bool()?),
            Int(_) => Value::Whole(json.as_i64()?),
            Float(_) => Value::Fraction(json.as_f64()?),
        };
        self.allows(value).then_some(value)
    }

    fn allows(self, value: Value) -> bool {
        match (self, value) {
            (Bool, Value::Switch(_)) => true,
            (Int(most), Value::Whole(it)) => (0..=most).contains(&it),
            (Float(most), Value::Fraction(it)) => (0.0..=most).contains(&it),
            _ => false,
        }
    }
}

fn kind(key: &str) -> Result<Kind> {
    let known = OPTIONS.iter().find(|(name, _)| *name == key);
    let unknown = || wrong(field_name!("name"), Rule::Form, "Unknown focus setting");
    known.map(|(_, kind)| *kind).ok_or_else(unknown)
}
fn validate(values: &Values) -> Result<()> {
    for (key, value) in values {
        let kind = kind(key)?;
        let rule = match (kind, value) {
            (Int(most), Value::Whole(_)) => Rule::Range { least: 0, most },
            (Float(most), Value::Fraction(_)) => Rule::Range {
                least: 0,
                most: most as i64,
            },
            _ => Rule::Form,
        };
        let sentence = "Invalid value of a focus setting";
        check(kind.allows(*value), field_name!("value"), rule, sentence)?;
    }
    Ok(())
}
fn same(actual: &Value, desired: &Value) -> bool {
    match (actual, desired) {
        (Value::Fraction(a), Value::Fraction(b)) => (a - b).abs() < 0.0001,
        _ => actual == desired,
    }
}
fn parse(reply: &str) -> Result<Values> {
    let parts: Vec<_> = reply.split("\n\n\n").collect();
    ensure!(
        parts.len() == OPTIONS.len(),
        "Incomplete focus settings response"
    );
    let mut values = Values::new();
    for ((key, kind), part) in OPTIONS.iter().zip(parts) {
        let Ok(value) = serde_json::from_str::<Json>(part) else {
            continue;
        };
        if value["option"].as_str() != Some(key) {
            continue;
        }
        let observed = match kind {
            Bool => value
                .get("bool")
                .cloned()
                .or_else(|| match value["int"].as_i64() {
                    Some(0) => Some(Json::Bool(false)),
                    Some(1) => Some(Json::Bool(true)),
                    _ => None,
                }),
            Int(_) => value.get("int").cloned(),
            Float(_) => value.get("float").cloned(),
        };
        if let Some(observed) = observed.and_then(|json| kind.read(&json)) {
            values.insert((*key).into(), observed);
        }
    }
    ensure!(
        !values.is_empty(),
        "This compositor does not expose supported focus settings"
    );
    Ok(values)
}
fn command(values: &Values) -> Result<shelllist_hyprland::Lua> {
    validate(values)?;
    shelllist_hyprland::lua::configure(&json(values))
}

trait Backend {
    async fn eligible(&self) -> Result<()>;
    async fn values(&self) -> Result<Values>;
    async fn configure(&self, values: &Values) -> Result<()>;
}
impl Backend for HyprlandClient {
    async fn eligible(&self) -> Result<()> {
        super::Backend::eligible(self).await
    }
    async fn values(&self) -> Result<Values> {
        let keys: Vec<_> = OPTIONS.iter().map(|(key, _)| *key).collect();
        let seen = self.options(&keys).await;
        seen.and_then(|reply| parse(&reply)).map_err(not_seen)
    }
    async fn configure(&self, values: &Values) -> Result<()> {
        let done = self.execute(&command(values)?).await;
        done.map_err(not_ordered)
    }
}
async fn guard<B: Backend>(backend: &B, store: &StateStore, generation: u64) -> Result<()> {
    backend.eligible().await?;
    need!(
        !super::sleep_interrupted(store, generation).await,
        NotChanged::Sleep,
        "Sleep interrupted focus settings"
    );
    Ok(())
}
async fn apply<B: Backend>(
    backend: &B,
    values: &Values,
    store: &StateStore,
    generation: u64,
) -> Result<Values> {
    guard(backend, store, generation).await?;
    backend.configure(values).await?;
    let observed = backend.values().await?;
    need!(
        values
            .iter()
            .all(|(key, value)| observed.get(key).is_some_and(|actual| same(actual, value))),
        NotChanged::NotShown,
        "Compositor has not applied the requested focus settings"
    );
    Ok(observed)
}
async fn change<B: Backend>(
    backend: &B,
    patch: Option<Values>,
    store: &StateStore,
    path: &Path,
) -> Result<State> {
    if let Some(values) = &patch {
        check(
            !values.is_empty(),
            field_name!("values"),
            Rule::Empty,
            "Choose at least one focus setting",
        )?;
        validate(values)?;
    }
    let mut doc = Document::load(path).await?;
    let generation = store.read(|s| s.power_sleep.resume_generation).await;
    guard(backend, store, generation).await?;
    let current = backend.values().await?;
    let requested = if let Some(values) = patch {
        for key in values.keys() {
            let unsupported = || {
                let sentence = "Focus setting is unsupported by this compositor";
                no(NotChanged::NoCompositor, sentence)
            };
            let previous = current.get(key).ok_or_else(unsupported)?;
            doc.previous.entry(key.clone()).or_insert(*previous);
        }
        doc.saved.extend(values.clone());
        values
    } else {
        // Unsupported settings can be forgotten too; never send them to IPC.
        let restore = doc
            .previous
            .iter()
            .filter(|(key, _)| current.contains_key(*key))
            .map(|(key, value)| (key.clone(), *value))
            .collect();
        doc = Document::default();
        restore
    };
    let rollback: Values = requested
        .keys()
        .filter_map(|key| current.get(key).map(|v| (key.clone(), *v)))
        .collect();
    let result = async {
        let values = if requested.is_empty() {
            current
        } else {
            apply(backend, &requested, store, generation).await?
        };
        doc.save(path).await?;
        Ok(State {
            available: true,
            values,
            saved: doc.saved,
            error: None,
        })
    }
    .await;
    if let Err(failure) = &result
        && !rollback.is_empty()
        && let Err(error) = apply(backend, &rollback, store, generation).await
    {
        let sentence =
            format!("{failure:#}; restoring previous focus settings also failed: {error:#}");
        return Err(Cause::Unconfirmed.because(sentence));
    }
    result
}

/// Without values, back to what the compositor had.
pub(crate) async fn action(
    patch: Option<Values>,
    store: &StateStore,
) -> Result<super::DisplayPolicyState> {
    ensure_enabled()?;
    let _guard = POLICY_WRITE.lock().await;
    layout::ensure_policy_change_allowed().await?;
    let focus = tokio::time::timeout(
        Duration::from_secs(8),
        change(
            &HyprlandClient::default(),
            patch,
            store,
            &data_file(XdgRoot::Config, "display-focus.json"),
        ),
    )
    .await
    .context("Focus settings request timed out")
    .map_err(unconfirmed)??;
    let mut state = store.read(|s| s.display_policy.clone()).await;
    state.focus = focus;
    store.update_display_policy(state.clone()).await;
    store.display_changed.notify_one();
    Ok(state)
}

async fn reconcile<B: Backend>(backend: &B, store: &StateStore, path: &Path) -> Result<State> {
    let doc = Document::load(path).await?;
    let mut values = backend.values().await?;
    let changed: Values = doc
        .saved
        .iter()
        .filter(|(key, value)| values.get(*key).is_some_and(|actual| !same(actual, value)))
        .map(|(key, value)| (key.clone(), *value))
        .collect();
    if !changed.is_empty() {
        let generation = store.read(|s| s.power_sleep.resume_generation).await;
        values = apply(backend, &changed, store, generation).await?;
    }
    let unsupported = doc.saved.keys().any(|key| !values.contains_key(key));
    Ok(State {
        available: true,
        values,
        saved: doc.saved,
        error: unsupported
            .then(|| "Some saved focus settings are unsupported by this compositor".into()),
    })
}
pub(super) async fn tick(backend: &HyprlandClient, store: &StateStore) -> State {
    match tokio::time::timeout(Duration::from_secs(5), async {
        // The durable trial may be newer than the published state after a
        // failed/timed-out preview. Never rely on UI telemetry for this gate.
        layout::ensure_policy_change_allowed().await?;
        reconcile(
            backend,
            store,
            &data_file(XdgRoot::Config, "display-focus.json"),
        )
        .await
    })
    .await
    {
        Ok(Ok(state)) => state,
        result => State {
            error: Some(match result {
                Ok(Err(error)) => format!("{error:#}"),
                _ => "Focus settings refresh timed out".into(),
            }),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests;
