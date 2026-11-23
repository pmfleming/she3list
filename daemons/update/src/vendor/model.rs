use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeMap, path::PathBuf, str::FromStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Claude,
    Codex,
    Antigravity,
    Pi,
    T3,
}
impl Tool {
    pub const ALL: [Self; 5] = [
        Self::Claude,
        Self::Codex,
        Self::Antigravity,
        Self::Pi,
        Self::T3,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Pi => "pi",
            Self::T3 => "t3",
        }
    }
    pub fn command(self) -> &'static str {
        match self {
            Self::Antigravity => "agy",
            _ => self.name(),
        }
    }
}
impl std::fmt::Display for Tool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}
impl FromStr for Tool {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|tool| tool.name() == s)
            .ok_or_else(|| anyhow::anyhow!("unknown tool: {s}"))
    }
}
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u64; 3]);
impl FromStr for Version {
    type Err = anyhow::Error;
    fn from_str(value: &str) -> Result<Self> {
        let mut parts = value.split('.');
        let [Some(major), Some(minor), Some(patch), None] =
            [parts.next(), parts.next(), parts.next(), parts.next()]
        else {
            bail!("not a stable three-component release version: {value}");
        };
        ensure!(
            [major, minor, patch]
                .iter()
                .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())),
            "not a stable three-component release version: {value}"
        );
        Ok(Self([major.parse()?, minor.parse()?, patch.parse()?]))
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub url: String,
    pub hash: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub tool: Tool,
    pub version: String,
    pub source: String,
    pub assets: BTreeMap<String, Asset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npm_integrities: Option<BTreeMap<String, String>>,
}
impl Release {
    pub fn fingerprint(&self, config: &VendorConfig) -> Result<String> {
        let mut inputs = json!({"nixpkgs":config.nixpkgs,"recipe":config.recipe});
        if self.tool == Tool::Pi {
            inputs["extensions"] = json!(config.extensions);
        }
        crate::encoding::fingerprint(&json!([inputs, self]))
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VendorConfig {
    pub nixpkgs: PathBuf,
    pub recipe: PathBuf,
    pub extensions: PathBuf,
    pub ca_bundle: PathBuf,
    pub bootstrap: BTreeMap<Tool, PathBuf>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolPhase {
    #[default]
    NeverChecked,
    Checking,
    Building,
    Available,
    Current,
    Activated,
    Held,
    Failed,
}
impl ToolPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NeverChecked => "never-checked",
            Self::Checking => "checking",
            Self::Building => "building",
            Self::Available => "available",
            Self::Current => "current",
            Self::Activated => "activated",
            Self::Held => "held",
            Self::Failed => "failed",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hold {
    pub since: u64,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolState {
    pub tool: Tool,
    #[serde(default)]
    pub phase: ToolPhase,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    #[serde(default)]
    pub latest_first_seen: Option<u64>,
    // Recomputed from receipts on each read; never trust a saved comparison.
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<String>,
    pub latest_release: Option<Release>,
    #[serde(default)]
    pub origin: String,
    pub profile: Option<PathBuf>,
    pub last_activation: Option<u64>,
    pub last_successful_check: Option<u64>,
    pub last_attempt: Option<u64>,
    pub finished_at: Option<u64>,
    pub hold: Option<Hold>,
    #[serde(default)]
    pub stale: bool,
    pub error: Option<String>,
    #[serde(default)]
    pub build_failure: Option<super::failure::BuildFailure>,
}
impl ToolState {
    pub fn empty(tool: Tool) -> Self {
        Self {
            tool,
            phase: ToolPhase::NeverChecked,
            installed_version: None,
            latest_version: None,
            latest_first_seen: None,
            comparison: None,
            latest_release: None,
            origin: "bootstrap".into(),
            profile: None,
            last_activation: None,
            last_successful_check: None,
            last_attempt: None,
            finished_at: None,
            hold: None,
            stale: true,
            error: None,
            build_failure: None,
        }
    }
    pub(super) fn fail(&mut self, error: impl std::fmt::Display) {
        self.phase = ToolPhase::Failed;
        self.error = Some(format!("{error:#}").chars().take(8000).collect());
    }
    fn needs_attention(&self) -> bool {
        self.stale || matches!(self.phase, ToolPhase::Failed | ToolPhase::Held)
    }
    pub(super) fn incident(&self) -> Option<String> {
        if !self.needs_attention() {
            return None;
        }
        let detail = if let Some(failure) = &self.build_failure {
            format!("build:{}", failure.fingerprint)
        } else if let Some(hold) = &self.hold {
            format!("hold:{}", hold.since)
        } else if self.phase == ToolPhase::Failed {
            let summary: String = self
                .error
                .as_deref()
                .and_then(|error| error.lines().next())
                .unwrap_or("unknown")
                .chars()
                .take(256)
                .collect();
            format!("failure:{summary}")
        } else {
            "stale".into()
        };
        Some(format!("{}:{detail}", self.tool))
    }
    pub fn problem(&self) -> Option<String> {
        self.needs_attention().then(|| {
            format!(
                "{}: {}",
                self.tool,
                self.error
                    .as_deref()
                    .unwrap_or("no successful release check recently")
            )
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Update(Vec<Tool>, bool),
    /// Apply exact releases already observed by a check.
    Apply(BTreeMap<Tool, String>),
    Stale,
    Rollback(Tool),
    Resume(Tool),
    Retry(Tool),
    Status(bool),
}
impl Operation {
    pub fn parse(args: &[String]) -> Result<Self> {
        let Some((command, rest)) = args.split_first() else {
            bail!("missing ai-tools command");
        };
        match (command.as_str(), rest) {
            ("update" | "check", []) => Ok(Self::Update(Tool::ALL.to_vec(), command == "check")),
            ("update" | "check", [tool]) => Ok(Self::Update(
                if tool == "all" {
                    Tool::ALL.to_vec()
                } else {
                    vec![tool.parse()?]
                },
                command == "check",
            )),
            ("stale", []) => Ok(Self::Stale),
            ("rollback", [tool]) => Ok(Self::Rollback(tool.parse()?)),
            ("resume", [tool]) => Ok(Self::Resume(tool.parse()?)),
            ("retry", [tool]) => Ok(Self::Retry(tool.parse()?)),
            ("status", []) => Ok(Self::Status(false)),
            ("status", [flag]) if flag == "--json" => Ok(Self::Status(true)),
            _ => bail!("unexpected ai-tools command or arguments"),
        }
    }
}
