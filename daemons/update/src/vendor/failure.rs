//! Failed builds are keyed by immutable packaging inputs, not just a version.
use serde::{Deserialize, Serialize};
use update_api::software;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildFailure {
    pub fingerprint: String,
    pub derivation: Option<String>,
    pub error: String,
    pub deterministic: bool,
    pub first_failed_at: u64,
    pub last_failed_at: u64,
    pub attempts: u32,
    pub retry_at: Option<u64>,
}
impl BuildFailure {
    /// What the others need to know of it.
    pub fn report(self) -> software::BuildFailure {
        software::BuildFailure {
            derivation: self.derivation,
            error: self.error,
            deterministic: self.deterministic,
            first_failed_at: self.first_failed_at,
            last_failed_at: self.last_failed_at,
            attempts: self.attempts,
            retry_at: self.retry_at,
        }
    }
    pub fn blocked(&self, fingerprint: &str, now: u64) -> bool {
        self.fingerprint == fingerprint && self.retry_at.is_none_or(|at| now < at)
    }
    pub fn record(
        previous: Option<&Self>,
        fingerprint: String,
        error: &anyhow::Error,
        now: u64,
    ) -> Self {
        let text = format!("{error:#}");
        let prior = previous.filter(|p| p.fingerprint == fingerprint);
        let attempts = prior.map_or(1, |p| p.attempts.saturating_add(1));
        // Unknown failures retry conservatively. Only an explicit builder failure
        // without a transport/resource symptom suppresses until inputs change.
        let lower = text.to_lowercase();
        let transient = [
            "download",
            "fetch",
            "connection",
            "timed out",
            "timeout",
            "no space",
            "out of memory",
            "killed",
            "temporary",
            "http",
            "resolve host",
        ]
        .iter()
        .any(|s| lower.contains(s));
        let deterministic = lower.contains("builder failed with exit code") && !transient;
        let derivation = text
            .split(['\'', '"', ' ', '\n'])
            .find(|s| s.starts_with("/nix/store/") && s.ends_with(".drv"))
            .map(str::to_owned);
        Self {
            fingerprint,
            derivation,
            error: text.chars().take(8000).collect(),
            deterministic,
            first_failed_at: prior.map_or(now, |p| p.first_failed_at),
            last_failed_at: now,
            attempts,
            retry_at: (!deterministic).then(|| {
                now.saturating_add((900u64.saturating_mul(1u64 << attempts.min(7))).min(86400))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::BuildFailure;
    #[test]
    fn deterministic_blocks_only_same_inputs_and_unknown_failures_back_off() {
        let error = anyhow::anyhow!(
            "Cannot build '/nix/store/test.drv'. Reason: builder failed with exit code 1."
        );
        let f = BuildFailure::record(None, "a".into(), &error, 10);
        assert!(f.blocked("a", 999999));
        assert!(!f.blocked("b", 10));
        assert_eq!(f.derivation.as_deref(), Some("/nix/store/test.drv"));
        for message in [
            "connection failed",
            "unknown failure",
            "builder failed with exit code 1: download timed out",
        ] {
            let error = anyhow::anyhow!("{message}");
            let first = BuildFailure::record(None, "a".into(), &error, 10);
            let next = BuildFailure::record(Some(&first), "a".into(), &error, 20);
            assert!(!next.deterministic);
            assert!(next.retry_at > first.retry_at);
            assert!(!next.blocked("a", next.retry_at.unwrap()));
        }
    }
}
