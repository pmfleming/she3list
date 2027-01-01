//! What to ask a person who names a hidden network. The daemon sends the description with
//! its status, so that every caller asks the same. Labels, focus and the fields that are
//! not sent yet belong to the caller.
use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{Security, WepKeyType};

type Text = Cow<'static, str>;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Field {
    /// The name of the field in the call, for example `enterprise.identity`.
    pub key: Text,
    pub required: bool,
    /// The field takes a secret: do not show what is typed.
    pub password: bool,
    /// What stands in it at first. Never a secret.
    pub value: Text,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct SecurityChoice {
    pub id: Text,
    pub security: Security,
    pub key_mgmt: Text,
    pub wep_key_type: Option<WepKeyType>,
    pub enterprise: bool,
    pub required_fields: Vec<Text>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct HiddenPrompt {
    pub fields: Vec<Field>,
    pub security_modes: Vec<SecurityChoice>,
}
