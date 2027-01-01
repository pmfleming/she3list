//! Which state is newer. A snapshot, an event and a reply can arrive in any order.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const MAX_REVISION: u64 = (1_u64 << 53) - 1;

// The name of a state. Within one epoch a higher revision is newer. The epoch changes
// when the daemon starts again, and then the state is new whatever its revision; when it
// changes for another reason, `previous_epoch` names the one before.
// A doc comment here would be in the published schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Publication {
    pub epoch: String,
    #[schemars(range(min = 1, max = 9007199254740991_u64))]
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_epoch: Option<String>,
}

/// The state of a stream with its name, as events and snapshots carry it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Published<T> {
    #[serde(rename = "_publication")]
    pub publication: Publication,
    #[serde(flatten)]
    pub state: T,
}

impl<T> std::ops::Deref for Published<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.state
    }
}

/// A state as it is sent, with sorted keys. The daemon gives no publication only in tests.
pub fn project(state: &impl Serialize, publication: Option<&Publication>) -> Value {
    let mut state = serde_json::to_value(state).expect("serializable bar state");
    if let Some(publication) = publication {
        state["_publication"] = json!(publication);
    }
    state.sort_all_objects();
    state
}
