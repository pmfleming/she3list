//! Package eligibility is independent of host revisions and queued builds.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

pub const STABLE_WAIT: u64 = 3 * 24 * 60 * 60;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Stable,
    Ai,
    Local,
    Component,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub package: String,
    pub source: String,
    pub architecture: String,
    pub lane: Lane,
    pub wait_seconds: u64,
    /// An explicit artifact selection, not a routine resolved input lock.
    pub pin: Option<String>,
}

impl Policy {
    pub fn validate(&self) -> Result<()> {
        for value in [&self.package, &self.source, &self.architecture] {
            ensure!(identifier(value), "invalid package policy identity");
        }
        ensure!(
            self.wait_seconds <= 366 * 86400,
            "waiting period exceeds one year"
        );
        if matches!(self.lane, Lane::Ai | Lane::Local) {
            ensure!(
                self.wait_seconds == 0,
                "AI and local sources have no waiting period"
            );
        }
        if self.lane == Lane::Local {
            ensure!(
                self.pin.is_none(),
                "local sources must follow the captured checkout"
            );
        }
        ensure!(
            self.pin.as_deref().is_none_or(identifier),
            "invalid pin identity"
        );
        Ok(())
    }
}

pub fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-:/".contains(&c))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgeBasis {
    PackagePublication,
    FirstObservation,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub package: String,
    pub source: String,
    pub architecture: String,
    pub version: String,
    /// Version/release artifact identity; unrelated Nixpkgs commits do not change it.
    pub release: String,
    pub available_since: u64,
    pub age_basis: AgeBasis,
    /// Monotonic order in the provider's observed package list, not semver guessing.
    pub sequence: u64,
    pub source_path: String,
    #[serde(default)]
    pub source_flake_ref: Option<String>,
    pub attribute: Vec<String>,
    pub derivation: String,
}

impl Candidate {
    pub fn matches(&self, policy: &Policy) -> bool {
        self.package == policy.package
            && self.source == policy.source
            && self.architecture == policy.architecture
    }

    pub fn validate(&self) -> Result<()> {
        for value in [
            &self.package,
            &self.source,
            &self.architecture,
            &self.release,
        ] {
            ensure!(identifier(value), "invalid candidate identity");
        }
        ensure!(
            !self.version.is_empty()
                && self.version.len() <= 160
                && !self.version.chars().any(char::is_control),
            "invalid version"
        );
        ensure!(
            store_path(&self.source_path)
                && store_path(&self.derivation)
                && self.derivation.ends_with(".drv"),
            "candidate requires exact store identities"
        );
        ensure!(
            self.source_flake_ref
                .as_ref()
                .is_none_or(|reference| reference
                    .starts_with(&format!("path:{}?narHash=sha256-", self.source_path))
                    && reference.len() <= 2048
                    && !reference.chars().any(char::is_control)),
            "invalid locked source reference"
        );
        ensure!(
            !self.attribute.is_empty()
                && self.attribute.len() <= 8
                && self
                    .attribute
                    .iter()
                    .all(|s| identifier(s) && !s.contains('/')),
            "invalid package attribute"
        );
        Ok(())
    }
}

fn store_path(path: &str) -> bool {
    path.strip_prefix("/nix/store/").is_some_and(|name| {
        name.len() > 33
            && name.as_bytes()[32] == b'-'
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+-._?=".contains(&c))
    })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Selection {
    Selected { candidate: Candidate, pinned: bool },
    Waiting { eligible_at: u64 },
    Unavailable,
    PinUnavailable,
    LocalSnapshot,
}

pub fn resolve(policy: &Policy, candidates: &[Candidate], now: u64) -> Result<Selection> {
    policy.validate()?;
    if policy.lane == Lane::Local {
        return Ok(Selection::LocalSnapshot);
    }
    let mut selected: Option<&Candidate> = None;
    let mut deadline = None;
    for candidate in candidates.iter().filter(|c| c.matches(policy)) {
        candidate.validate()?;
        if let Some(pin) = &policy.pin {
            if candidate.release == *pin
                && selected.is_none_or(|old| candidate.sequence > old.sequence)
            {
                selected = Some(candidate);
            }
            continue;
        }
        let eligible_at = candidate.available_since.checked_add(policy.wait_seconds);
        if eligible_at.is_some_and(|at| at <= now) {
            if selected.is_none_or(|old| candidate.sequence > old.sequence) {
                selected = Some(candidate);
            }
        } else if let Some(at) = eligible_at {
            deadline = Some(deadline.map_or(at, |old: u64| old.min(at)));
        }
    }
    Ok(if let Some(candidate) = selected {
        Selection::Selected {
            candidate: candidate.clone(),
            pinned: policy.pin.is_some(),
        }
    } else if policy.pin.is_some() {
        Selection::PinUnavailable
    } else if let Some(eligible_at) = deadline {
        Selection::Waiting { eligible_at }
    } else {
        Selection::Unavailable
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    pub fn candidate(version: &str, day: u64) -> Candidate {
        Candidate {
            package: "editor".into(),
            source: "stable".into(),
            architecture: "x86_64-linux".into(),
            version: version.into(),
            release: version.into(),
            available_since: day * 86400,
            age_basis: AgeBasis::PackagePublication,
            sequence: day,
            source_path: "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-source".into(),
            source_flake_ref: None,
            attribute: vec!["editor".into()],
            derivation: format!("/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-editor-{version}.drv"),
        }
    }
    pub fn policy() -> Policy {
        Policy {
            package: "editor".into(),
            source: "stable".into(),
            architecture: "x86_64-linux".into(),
            lane: Lane::Stable,
            wait_seconds: STABLE_WAIT,
            pin: None,
        }
    }
    #[test]
    fn november_11_to_14_with_daily_rebuilds_and_newer_arrivals() {
        let versions = vec![candidate("1.0", 11), candidate("2.0", 13)];
        for day in [11, 12, 13] {
            assert_eq!(
                resolve(&policy(), &versions, day * 86400).unwrap(),
                Selection::Waiting {
                    eligible_at: 14 * 86400
                }
            );
        }
        assert!(
            matches!(resolve(&policy(), &versions, 14 * 86400).unwrap(), Selection::Selected { candidate: Candidate { version, .. }, pinned: false } if version == "1.0")
        );
        assert!(
            matches!(resolve(&policy(), &versions, 16 * 86400).unwrap(), Selection::Selected { candidate: Candidate { version, .. }, .. } if version == "2.0")
        );
    }
    #[test]
    fn explicit_pin_ai_and_local_have_distinct_semantics() {
        let versions = vec![candidate("1.0", 11), candidate("2.0", 13)];
        let mut p = policy();
        p.pin = Some("1.0".into());
        assert!(
            matches!(resolve(&p, &versions, 16 * 86400).unwrap(), Selection::Selected { candidate: Candidate { version, .. }, pinned: true } if version == "1.0")
        );
        p.pin = Some("missing".into());
        assert_eq!(
            resolve(&p, &versions, 16 * 86400).unwrap(),
            Selection::PinUnavailable
        );
        p.pin = None;
        p.lane = Lane::Ai;
        p.wait_seconds = 0;
        assert!(
            matches!(resolve(&p, &versions, 13 * 86400).unwrap(), Selection::Selected { candidate: Candidate { version, .. }, .. } if version == "2.0")
        );
        p.lane = Lane::Local;
        assert_eq!(
            resolve(&p, &versions, 13 * 86400).unwrap(),
            Selection::LocalSnapshot
        );
    }
    #[test]
    fn source_and_architecture_cannot_borrow_age() {
        let mut p = policy();
        p.source = "unstable".into();
        assert_eq!(
            resolve(&p, &[candidate("1.0", 11)], 99 * 86400).unwrap(),
            Selection::Unavailable
        );
    }
}
