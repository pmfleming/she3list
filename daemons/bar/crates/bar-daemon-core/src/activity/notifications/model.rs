use serde::{Deserialize, Serialize};

pub(crate) use bar_api::notifications::{
    DeleteConfirmation,
    active::{ActiveNotification, NotificationAction, NotificationActiveState, NotificationHints},
    history::HistoryNotification,
    settings::NotificationState,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct IncomingNotification {
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<NotificationAction>,
    pub hints: NotificationHints,
    pub expire_timeout: i32,
}

#[cfg(test)]
pub(super) fn incoming(app: &str, summary: &str, body: &str) -> IncomingNotification {
    IncomingNotification {
        app_name: app.into(),
        app_icon: String::new(),
        summary: summary.into(),
        body: body.into(),
        actions: Vec::new(),
        hints: NotificationHints::default(),
        expire_timeout: 0,
    }
}

// Consume only due one-shot deadlines; absent/future deadlines remain intact.
pub(super) fn take_due(deadline: &mut Option<u64>, now: u64) -> bool {
    deadline.take_if(|until| *until <= now).is_some()
}

pub(super) fn expire_flag(enabled: &mut bool, deadline: &mut Option<u64>, now: u64) -> bool {
    let expired = take_due(deadline, now);
    *enabled &= !expired;
    expired
}

/// What the daemon does with a notification.
pub(crate) trait Record: Sized {
    fn next_deadline(&self) -> Option<u64>;
    /// Return (woke, expired). Waking and protocol expiry can happen together;
    /// a future snooze defers both protocol and popup expiry.
    fn advance(&mut self, now: u64) -> (bool, bool);
    fn app_key(&self) -> String;
    fn from_incoming(id: u32, incoming: IncomingNotification, now: u64) -> Self;
    fn replace_from(&mut self, incoming: IncomingNotification, now: u64);
}

impl Record for ActiveNotification {
    fn next_deadline(&self) -> Option<u64> {
        self.snoozed_until_unix_ms.or_else(|| {
            self.expires_unix_ms
                .into_iter()
                .chain(self.toast_expires_unix_ms)
                .min()
        })
    }

    fn advance(&mut self, now: u64) -> (bool, bool) {
        let woke = take_due(&mut self.snoozed_until_unix_ms, now);
        if self.snoozed_until_unix_ms.is_some() {
            return (false, false);
        }
        self.toast_visible &= !take_due(&mut self.toast_expires_unix_ms, now);
        (woke, self.expires_unix_ms.is_some_and(|until| until <= now))
    }

    fn app_key(&self) -> String {
        super::identity::app_key(
            &self.hints.desktop_entry,
            &self.app_name,
            self.id,
            self.created_unix_ms,
        )
    }

    fn from_incoming(id: u32, incoming: IncomingNotification, now: u64) -> Self {
        let toast_timeout = effective_timeout_ms(incoming.expire_timeout, incoming.hints.urgency);
        // Default, non-transient notifications persist in the center. Explicit
        // client expiry and transient notifications still close on timeout.
        let timeout = if incoming.expire_timeout < 0 && !incoming.hints.transient {
            None
        } else {
            toast_timeout
        };
        let expires_unix_ms = timeout.map(|timeout| now.saturating_add(timeout));
        let group_key = if !incoming.hints.desktop_entry.is_empty() {
            incoming.hints.desktop_entry.clone()
        } else if !incoming.app_name.is_empty() {
            incoming.app_name.clone()
        } else {
            "unknown".into()
        };
        let mut record = Self {
            id,
            identity_icon: super::identity::icon(&incoming.hints.desktop_entry, &incoming.app_name),
            context_actions: Vec::new(),
            interaction_blocked: false,
            app_name: incoming.app_name,
            app_icon: incoming.app_icon,
            summary: incoming.summary,
            body: incoming.body,
            actions: incoming.actions,
            hints: incoming.hints,
            created_unix_ms: now,
            updated_unix_ms: now,
            expires_unix_ms,
            toast_visible: true,
            dnd_bypass: false,
            toast_expires_unix_ms: toast_timeout.map(|timeout| now.saturating_add(timeout)),
            group_key,
            source_monitor: String::new(),
            snoozed_until_unix_ms: None,
        };
        record.context_actions = super::context_actions::extract(&record.summary, &record.body)
            .iter()
            .map(super::context_actions::Target::descriptor)
            .collect();
        record
    }

    fn replace_from(&mut self, incoming: IncomingNotification, now: u64) {
        let created = self.created_unix_ms;
        // Also an action-version fence: two replacements in one clock tick must
        // not let an old card execute a newly extracted target.
        let updated = now.max(self.updated_unix_ms.saturating_add(1));
        let source_monitor = std::mem::take(&mut self.source_monitor);
        *self = Self::from_incoming(self.id, incoming, updated);
        self.created_unix_ms = created;
        self.source_monitor = source_monitor;
    }
}

fn effective_timeout_ms(requested: i32, urgency: u8) -> Option<u64> {
    match requested {
        0 => None,
        value if value > 0 => Some(value as u64),
        _ if urgency >= 2 => None,
        _ => Some(5_000),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotificationSignal {
    Closed { id: u32, reason: u32 },
    ActionInvoked { id: u32, action_key: String },
    ActivationToken { id: u32, token: String },
    Replied { id: u32, text: String },
}

pub(crate) mod close_reason {
    pub(crate) const EXPIRED: u32 = 1;
    pub(crate) const DISMISSED: u32 = 2;
    pub(crate) const CLOSED_BY_CALL: u32 = 3;
    pub(crate) const UNDEFINED: u32 = 4;
}
