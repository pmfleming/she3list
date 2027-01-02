//! How the focus follows the pointer: options of the compositor, by their names there.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Such as `input:follow_mouse`.
pub type Values = BTreeMap<String, Value>;

/// Each option has one kind, and another one is refused.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Switch(bool),
    Whole(i64),
    Fraction(f64),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub available: bool,
    /// What the compositor has. Options that it does not know are not here.
    pub values: Values,
    pub saved: Values,
    pub error: Option<String>,
}
