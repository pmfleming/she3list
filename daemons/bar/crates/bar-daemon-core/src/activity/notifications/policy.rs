use anyhow::Result;

use super::model::{IncomingNotification, expire_flag};
pub(crate) use bar_api::notifications::settings::AppPolicy;
use shelllist_daemon_core::{
    field_name,
    socket::{Body, FieldName, Rule},
};

use crate::activity::refusal::{check, wrong};

// UTF-8 bytes, not characters. Keep both individual fields and the complete
// serialized payload bounded before cloning into snapshots or persisting.
const NAME_BYTES: usize = 1024;
const PATH_BYTES: usize = 4096;
const CATEGORY_BYTES: usize = 256;
const PAYLOAD_BYTES: u32 = 128 * 1024;

fn bounded_text(field: FieldName, name: &str, value: &str, maximum: usize) -> Result<()> {
    if value.len() <= maximum {
        return Ok(());
    }
    let most = maximum as u32;
    let sentence = format!("notification {name} exceeds {maximum}-byte size limit");
    Err(wrong(field, Rule::Length { least: 0, most }, sentence))
}

pub(crate) trait AppRules {
    fn expire(&mut self, now: u64) -> bool;
    fn silenced(&self, now: u64) -> bool;
    fn validate(&self) -> Result<()>;
}

impl AppRules for AppPolicy {
    fn expire(&mut self, now: u64) -> bool {
        expire_flag(&mut self.silent, &mut self.until_unix_ms, now)
    }
    fn silenced(&self, now: u64) -> bool {
        self.silent && self.until_unix_ms.is_none_or(|until| until > now)
    }
    fn validate(&self) -> Result<()> {
        let (now, until) = (crate::time::unix_ms(), self.until_unix_ms);
        let last = now.saturating_add(7 * 86_400_000);
        check(
            until.is_none_or(|until| until > now && until <= last),
            field_name!("policy.until_unix_ms"),
            Rule::Range {
                least: now as i64 + 1,
                most: last as i64,
            },
            "quiet period must end within the next seven days",
        )
    }
}

#[derive(Debug, Clone)]
pub(crate) struct NotificationPolicy {
    pub maximum_active: usize,
    pub maximum_summary_bytes: usize,
    pub maximum_body_bytes: usize,
    pub maximum_actions: usize,
}

impl Default for NotificationPolicy {
    fn default() -> Self {
        Self {
            maximum_active: 200,
            maximum_summary_bytes: 4 * 1024,
            maximum_body_bytes: 64 * 1024,
            maximum_actions: 64,
        }
    }
}

impl NotificationPolicy {
    pub(crate) fn validate(&self, notification: &IncomingNotification) -> Result<()> {
        check(
            notification.actions.len() <= self.maximum_actions,
            field_name!("notification.actions"),
            Rule::Length {
                least: 0,
                most: self.maximum_actions as u32,
            },
            "notification has too many actions",
        )?;
        let hints = &notification.hints;
        #[rustfmt::skip]
        let texts = [
            (field_name!("notification.summary"), "summary", &notification.summary, self.maximum_summary_bytes),
            (field_name!("notification.body"), "body", &notification.body, self.maximum_body_bytes),
            (field_name!("notification.app_name"), "app_name", &notification.app_name, NAME_BYTES),
            (field_name!("notification.app_icon"), "app_icon", &notification.app_icon, PATH_BYTES),
            (field_name!("notification.hints.category"), "category", &hints.category, CATEGORY_BYTES),
            (field_name!("notification.hints.desktop_entry"), "desktop_entry", &hints.desktop_entry, NAME_BYTES),
            (field_name!("notification.hints.image_path"), "image_path", &hints.image_path, PATH_BYTES),
            (field_name!("notification.hints.sound_name"), "sound_name", &hints.sound_name, NAME_BYTES),
            (field_name!("notification.hints.sound_file"), "sound_file", &hints.sound_file, PATH_BYTES),
        ];
        for (field, name, value, maximum) in texts {
            bounded_text(field, name, value, maximum)?;
        }
        for action in &notification.actions {
            let key = field_name!("notification.actions.key");
            check(
                !action.key.is_empty(),
                key.clone(),
                Rule::Empty,
                "notification action key cannot be empty",
            )?;
            bounded_text(key, "action key", &action.key, NAME_BYTES)?;
            let label = field_name!("notification.actions.label");
            bounded_text(label, "action label", &action.label, PATH_BYTES)?;
        }
        // The checks above bound this.
        check(
            Body::write(notification, PAYLOAD_BYTES).is_ok(),
            field_name!("notification"),
            Rule::Length {
                least: 0,
                most: PAYLOAD_BYTES,
            },
            "notification exceeds the total payload limit",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::{NotificationAction, incoming};
    use super::*;

    #[test]
    fn ingress_bounds_utf8_metadata_actions_and_encoded_payloads() {
        type Field = fn(&mut IncomingNotification) -> &mut String;
        let fields: [(Field, usize); 9] = [
            (|n| &mut n.app_name, NAME_BYTES),
            (|n| &mut n.app_icon, PATH_BYTES),
            (|n| &mut n.hints.category, CATEGORY_BYTES),
            (|n| &mut n.hints.desktop_entry, NAME_BYTES),
            (|n| &mut n.hints.image_path, PATH_BYTES),
            (|n| &mut n.hints.sound_name, NAME_BYTES),
            (|n| &mut n.hints.sound_file, PATH_BYTES),
            (|n| &mut n.actions[0].key, NAME_BYTES),
            (|n| &mut n.actions[0].label, PATH_BYTES),
        ];
        for (field, maximum) in fields {
            let mut n = incoming("test", "summary", "body");
            n.actions.push(NotificationAction {
                key: "key".into(),
                label: "label".into(),
            });
            *field(&mut n) = "é".repeat(maximum / 2);
            assert!(NotificationPolicy::default().validate(&n).is_ok());
            field(&mut n).push('x');
            assert!(NotificationPolicy::default().validate(&n).is_err());
        }
        let policy = NotificationPolicy::default();
        let mut n = incoming("test", "summary", &"x".repeat(policy.maximum_body_bytes));
        assert!(policy.validate(&n).is_ok());
        n.actions = vec![
            NotificationAction {
                key: "key".into(),
                label: "x".repeat(2048)
            };
            64
        ];
        let total = policy.validate(&n).unwrap_err().to_string();
        assert!(total.contains("total"), "{total}");
    }
}
