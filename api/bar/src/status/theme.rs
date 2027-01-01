//! The colours of the shell, made from one.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The colour of every role, as `#rrggbb`, by its name in [`DEFAULT`]. There can never be
/// anything but colours in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ThemeRoles(pub BTreeMap<String, String>);

/// Every role, with its colour until a theme is set: a light one of the seed `#6750a4`.
pub const DEFAULT: [(&str, &str); 30] = [
    ("error", "#ba1a1a"),
    ("errorContainer", "#ffdad6"),
    ("onError", "#ffffff"),
    ("onErrorContainer", "#93000a"),
    ("onPrimary", "#ffffff"),
    ("onPrimaryContainer", "#4d3d75"),
    ("onSecondary", "#ffffff"),
    ("onSecondaryContainer", "#4a4458"),
    ("onSuccess", "#ffffff"),
    ("onSurface", "#1d1b20"),
    ("onSurfaceVariant", "#49454e"),
    ("onTertiary", "#ffffff"),
    ("onTertiaryContainer", "#633b48"),
    ("onWarning", "#ffffff"),
    ("outline", "#7a757f"),
    ("outlineVariant", "#cac4cf"),
    ("primary", "#65558f"),
    ("primaryContainer", "#e9ddff"),
    ("secondary", "#625b71"),
    ("secondaryContainer", "#e8def8"),
    ("success", "#3c6839"),
    ("surface", "#fdf7ff"),
    ("surfaceContainer", "#f2ecf4"),
    ("surfaceContainerHigh", "#ece6ee"),
    ("surfaceContainerHighest", "#e6e0e9"),
    ("surfaceContainerLow", "#f8f2fa"),
    ("surfaceContainerLowest", "#ffffff"),
    ("tertiary", "#7e5260"),
    ("tertiaryContainer", "#ffd9e3"),
    ("warning", "#78590c"),
];

impl Default for ThemeRoles {
    fn default() -> Self {
        let roles = DEFAULT.into_iter();
        Self(
            roles
                .map(|(role, colour)| (role.into(), colour.into()))
                .collect(),
        )
    }
}

impl JsonSchema for ThemeRoles {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ThemeRoles".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let colour = json!({"type": "string", "pattern": "^#[0-9a-fA-F]{6}$"});
        let names = DEFAULT.map(|(name, _)| name);
        let properties: Map<String, Value> = names
            .into_iter()
            .map(|name| (name.into(), colour.clone()))
            .collect();
        schemars::json_schema!({"type": "object", "properties": properties, "required": names, "additionalProperties": false})
    }
}

// The published schema has the name of this type and its `///`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThemeRequest {
    /// Opaque sRGB seed, exactly #rrggbb.
    #[schemars(regex(pattern = "^#[0-9a-fA-F]{6}$"))]
    pub seed: String,
    pub dark: bool,
}
