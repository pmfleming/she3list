use anyhow::Result;
pub(crate) use bar_api::notifications::settings::{Settings, SettingsPatch};
use shelllist_daemon_core::{field_name, socket::Rule};

use crate::activity::refusal::check;

pub(crate) trait SettingsRules: Sized {
    fn validate(&self) -> Result<()>;
    fn patched(&self, patch: SettingsPatch) -> Result<Self>;
}

impl SettingsRules for Settings {
    fn validate(&self) -> Result<()> {
        check(
            (1..=30).contains(&self.history_days),
            field_name!("history_days"),
            Rule::Range { least: 1, most: 30 },
            "History retention must be 1–30 days",
        )?;
        check(
            self.code_expiry_seconds == 0 || (10..=300).contains(&self.code_expiry_seconds),
            field_name!("code_expiry_seconds"),
            Rule::Range {
                least: 10,
                most: 300,
            },
            "Code expiry must be Never or 10–300 seconds",
        )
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
        let days = |days| SettingsPatch {
            history_days: Some(days),
            ..SettingsPatch::default()
        };
        for wrong in [0, 31] {
            assert!(defaults.patched(days(wrong)).is_err());
        }
        for seconds in [1, 9, 301] {
            let patch = SettingsPatch {
                code_expiry_seconds: Some(seconds),
                ..SettingsPatch::default()
            };
            assert!(defaults.patched(patch).is_err());
        }
        let next = defaults.patched(days(1)).unwrap();
        assert_eq!(next.history_days, 1);
        assert!(next.countdown);
        assert_eq!(next.code_expiry_seconds, 0);
    }
}
