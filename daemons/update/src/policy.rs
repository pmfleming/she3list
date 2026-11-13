//! Package eligibility is independent of host revisions and queued builds.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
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

/// A bounded Nix attribute path with no path-like components.
pub fn valid_attribute(attribute: &[String]) -> bool {
    !attribute.is_empty()
        && attribute.len() <= 8
        && attribute.iter().all(|s| identifier(s) && !s.contains('/'))
}

pub fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-:/".contains(&c))
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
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
    /// Package, source and architecture: a release never borrows another's age.
    fn identity(&self) -> [&str; 3] {
        [&self.package, &self.source, &self.architecture]
    }
    pub fn matches(&self, policy: &Policy) -> bool {
        self.identity() == [&*policy.package, &policy.source, &policy.architecture]
    }
    pub fn same_package(&self, other: &Self) -> bool {
        self.identity() == other.identity()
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
            valid_attribute(&self.attribute),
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
    Selected {
        candidate: Box<Candidate>,
        pinned: bool,
    },
    Waiting {
        eligible_at: u64,
    },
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
    let mut deadline: Option<u64> = None;
    for candidate in candidates.iter().filter(|c| c.matches(policy)) {
        candidate.validate()?;
        // A pin selects its exact release; otherwise age must reach the wait.
        let eligible = match (
            &policy.pin,
            candidate.available_since.checked_add(policy.wait_seconds),
        ) {
            (Some(pin), _) => candidate.release == *pin,
            (None, Some(at)) if at > now => {
                deadline = Some(deadline.map_or(at, |old| old.min(at)));
                false
            }
            (None, at) => at.is_some(),
        };
        if eligible && selected.is_none_or(|old| candidate.sequence > old.sequence) {
            selected = Some(candidate);
        }
    }
    Ok(match (selected, &policy.pin, deadline) {
        (Some(candidate), pin, _) => Selection::Selected {
            candidate: Box::new(candidate.clone()),
            pinned: pin.is_some(),
        },
        (None, Some(_), _) => Selection::PinUnavailable,
        (None, None, Some(eligible_at)) => Selection::Waiting { eligible_at },
        (None, None, None) => Selection::Unavailable,
    })
}

#[cfg(test)]
mod tests {
    use super::{Candidate, Lane, Selection, resolve};
    use crate::test_packages::{candidate, policy};
    fn version(selection: Selection) -> (String, bool) {
        match selection {
            Selection::Selected { candidate, pinned } => (candidate.version, pinned),
            other => panic!("not selected: {other:?}"),
        }
    }
    #[test]
    fn waiting_pins_lanes_and_identity_have_distinct_semantics() {
        let versions = vec![candidate("1.0", 11), candidate("2.0", 13)];
        for day in [11, 12, 13] {
            assert_eq!(
                resolve(&policy(), &versions, day * 86400).unwrap(),
                Selection::Waiting {
                    eligible_at: 14 * 86400
                }
            );
        }
        let at = |p: &_, day: u64| version(resolve(p, &versions, day * 86400).unwrap());
        assert_eq!(at(&policy(), 14), ("1.0".into(), false));
        assert_eq!(at(&policy(), 16), ("2.0".into(), false));
        let mut p = policy();
        p.pin = Some("1.0".into());
        assert_eq!(at(&p, 16), ("1.0".into(), true));
        p.pin = Some("missing".into());
        assert_eq!(
            resolve(&p, &versions, 16 * 86400).unwrap(),
            Selection::PinUnavailable
        );
        p.pin = None;
        p.lane = Lane::Ai;
        p.wait_seconds = 0;
        assert_eq!(at(&p, 13), ("2.0".into(), false));
        p.lane = Lane::Local;
        assert_eq!(
            resolve(&p, &versions, 13 * 86400).unwrap(),
            Selection::LocalSnapshot
        );
        // Source and architecture cannot borrow another provider's age.
        let mut other = policy();
        other.source = "unstable".into();
        assert_eq!(
            resolve(&other, &versions, 99 * 86400).unwrap(),
            Selection::Unavailable
        );
        let invalid = Candidate {
            attribute: vec!["a/b".into()],
            ..candidate("1.0", 11)
        };
        assert!(resolve(&policy(), &[invalid], 99 * 86400).is_err());
    }
}
