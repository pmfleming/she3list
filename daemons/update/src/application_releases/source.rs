//! Explicit upstream identities, never inferred from a package name or version.
use super::catalogue;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(tag = "provider", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum Source {
    Github { repo: String, tag_prefix: String },
    Archive { project: String },
    Gnome { project: String },
    ChromeStable,
    VscodeStable,
    KernelStable,
    ElectrumStable,
    AndroidStudioStable,
}
impl Source {
    pub(crate) fn validate(&self) -> bool {
        match self {
            Self::Github { repo, tag_prefix } => {
                repo.split_once('/').is_some_and(|(owner, project)| {
                    [owner, project].into_iter().all(|part| {
                        !part.is_empty()
                            && part.len() <= 100
                            && ![".", ".."].contains(&part)
                            && part
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                    })
                }) && tag_prefix.len() <= 32
                    && tag_prefix
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            }
            Self::Archive { project } => catalogue::archive_url(project).is_some(),
            Self::Gnome { project } => catalogue::gnome_project(project),
            Self::ChromeStable
            | Self::VscodeStable
            | Self::KernelStable
            | Self::ElectrumStable
            | Self::AndroidStudioStable => true,
        }
    }
    pub(crate) fn url(&self) -> String {
        match self {
            Self::Github { repo, .. } => format!("https://api.github.com/repos/{repo}/releases/latest"),
            Self::Archive { project } => catalogue::archive_url(project).unwrap_or_default(),
            Self::Gnome { project } => format!("https://download.gnome.org/sources/{project}/cache.json"),
            Self::ChromeStable => "https://chromiumdash.appspot.com/fetch_releases?channel=Stable&platform=Linux&num=1".into(),
            Self::VscodeStable => "https://update.code.visualstudio.com/api/update/linux-x64/stable/latest".into(),
            Self::KernelStable => "https://www.kernel.org/releases.json".into(),
            Self::ElectrumStable => "https://download.electrum.org/".into(),
            Self::AndroidStudioStable => "https://dl.google.com/android/studio/patches/updates.xml".into(),
        }
    }
    pub(crate) fn parse(&self, bytes: &[u8]) -> Result<String> {
        ensure!(
            bytes.len() <= 2_000_000,
            "Release metadata exceeds size limit"
        );
        ensure!(self.validate(), "Invalid release source");
        if matches!(self, Self::ElectrumStable) {
            return catalogue::electrum(bytes);
        }
        if matches!(self, Self::AndroidStudioStable) {
            return catalogue::android_studio(bytes);
        }
        if let Self::Archive { project } = self {
            return catalogue::archive(project, bytes);
        }
        let value: Value = serde_json::from_slice(bytes)?;
        let version = match self {
            Self::Archive { .. } | Self::ElectrumStable | Self::AndroidStudioStable => {
                unreachable!("catalogue parsed above")
            }
            Self::Gnome { project } => return catalogue::gnome(project, &value),
            Self::KernelStable => {
                let version = value["latest_stable"]["version"]
                    .as_str()
                    .context("Missing latest stable kernel version")?;
                ensure!(
                    version.split('.').count() >= 2
                        && version.split('.').all(
                            |part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())
                        )
                        && value["releases"].as_array().is_some_and(|releases| releases
                            .iter()
                            .any(|release| release["version"] == version
                                && release["iseol"] == false
                                && matches!(
                                    release["moniker"].as_str(),
                                    Some("stable" | "mainline")
                                ))),
                    "Latest stable kernel is not a supported public release"
                );
                version
            }
            Self::Github { tag_prefix, .. } => {
                ensure!(
                    value["draft"] == false && value["prerelease"] == false,
                    "Upstream did not report a stable public release"
                );
                value["tag_name"]
                    .as_str()
                    .and_then(|tag| tag.strip_prefix(tag_prefix))
                    .context("Unexpected upstream release tag")?
            }
            Self::ChromeStable => {
                let rows = value.as_array().context("Invalid Chrome release list")?;
                ensure!(
                    rows.len() == 1
                        && rows[0]["channel"] == "Stable"
                        && rows[0]["platform"] == "Linux",
                    "Unexpected Chrome channel or platform"
                );
                rows[0]["version"]
                    .as_str()
                    .context("Missing Chrome version")?
            }
            Self::VscodeStable => value["productVersion"]
                .as_str()
                .context("Missing VS Code product version")?,
        };
        ensure!(valid_version(version), "Invalid upstream release version");
        Ok(version.into())
    }
}
pub(crate) fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 80
        && version.as_bytes()[0].is_ascii_digit()
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-_~".contains(&b))
}
