use anyhow::Result;
pub(crate) use bar_api::notifications::settings::{Settings, SettingsPatch};

pub(crate) trait SettingsRules: Sized {
    fn validate(&self) -> Result<()>;
    fn patched(&self, patch: SettingsPatch) -> Result<Self>;
}

impl SettingsRules for Settings {
    fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            (1..=30).contains(&self.history_days),
            "History retention must be 1–30 days"
        );
        anyhow::ensure!(
            self.code_expiry_seconds == 0 || (10..=300).contains(&self.code_expiry_seconds),
            "Code expiry must be Never or 10–300 seconds"
        );
        Ok(())
    }
    fn patched(&self, patch: SettingsPatch) -> Result<Self> {
        let next = Self {
            countdown: patch.countdown.unwrap_or(self.countdown),
            code_expiry_seconds: patch
                .code_expiry_seconds
                .unwrap_or(self.code_expiry_seconds),
            history_days: patch.history_days.unwrap_or(self.history_days),
        };
        next.validate()?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patches_validate_bounds_without_overwriting_other_fields() {
        let defaults = Settings::default();
        for days in [0, 31] {
            assert!(
                defaults
                    .patched(
                        serde_json::from_value(serde_json::json!({"history_days": days})).unwrap()
                    )
                    .is_err()
            );
        }
        for seconds in [1, 9, 301] {
            assert!(
                defaults
                    .patched(
                        serde_json::from_value(serde_json::json!({"code_expiry_seconds": seconds}))
                            .unwrap()
                    )
                    .is_err()
            );
        }
        let next = defaults
            .patched(serde_json::from_value(serde_json::json!({"history_days": 1})).unwrap())
            .unwrap();
        assert_eq!(next.history_days, 1);
        assert!(next.countdown);
        assert_eq!(next.code_expiry_seconds, 0);
    }
}
