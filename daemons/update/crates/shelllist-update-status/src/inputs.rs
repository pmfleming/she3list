//! Configuration lock observations, never authorization or a claim of deployment.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InputVersions {
    pub available: bool,
    pub inputs: Vec<LockedInput>,
    pub queue: Option<InputQueue>,
    pub error: Option<String>,
    pub queue_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockedInput {
    pub name: String,
    pub reference: Option<String>,
    pub revision: Option<String>,
    /// Date of the locked source revision, not the date it was installed/pinned.
    pub revision_at: Option<u64>,
    pub policy: InputPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InputPolicy {
    Manual,
    FixedRevision,
    AtBuild,
    Delayed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputQueue {
    pub first_seen: u64,
    /// End of quarantine only. Baseline checks, AC power and builds still apply.
    pub eligible_at: u64,
    pub configuration_matches: Option<bool>,
}

impl InputQueue {
    pub fn valid(&self) -> bool {
        (1..253402300800).contains(&self.first_seen)
            && (self.first_seen..253402300800).contains(&self.eligible_at)
    }
}

impl InputVersions {
    pub fn valid(&self) -> bool {
        fn stamp(at: u64) -> bool {
            (1..253402300800).contains(&at)
        }
        fn field(value: &str, max: usize) -> bool {
            !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
        }
        self.inputs.len() <= 64
            && (self.available || self.inputs.is_empty())
            && self.inputs.iter().all(|input| {
                field(&input.name, 160)
                    && input.reference.as_deref().is_none_or(|s| field(s, 512))
                    && input.revision.as_deref().is_none_or(|s| field(s, 160))
                    && input.revision_at.is_none_or(stamp)
            })
            && self.queue.as_ref().is_none_or(InputQueue::valid)
            && [&self.error, &self.queue_error]
                .iter()
                .all(|s| s.as_ref().is_none_or(|s| s.len() <= 512))
    }
}

#[cfg(test)]
mod tests {
    use super::{InputPolicy, InputQueue, InputVersions, LockedInput};
    #[test]
    fn rejects_invalid_or_unbounded_pin_and_queue_evidence() {
        let mut value = InputVersions {
            available: true,
            inputs: vec![LockedInput {
                name: "nixpkgs".into(),
                reference: None,
                revision: None,
                revision_at: None,
                policy: InputPolicy::Delayed,
            }],
            ..Default::default()
        };
        assert!(value.valid());
        value.inputs[0].revision_at = Some(0);
        assert!(!value.valid());
        value.inputs[0].revision_at = Some(253402300800);
        assert!(!value.valid());
        value.inputs[0].revision_at = Some(100);
        value.queue = Some(InputQueue {
            first_seen: 200,
            eligible_at: 199,
            configuration_matches: None,
        });
        assert!(!value.valid());
        value.queue.as_mut().unwrap().eligible_at = 201;
        assert!(value.valid());
        value.inputs = vec![value.inputs[0].clone(); 65];
        assert!(!value.valid());
        value.inputs.truncate(1);
        value.inputs[0].name = "bad\nname".into();
        assert!(!value.valid());
    }
}
