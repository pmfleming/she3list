pub(super) const MAX_OFFERS: usize = 64;
pub(super) const MAX_SEATS: usize = 16;

#[derive(Default)]
pub(super) struct OfferedMimes {
    choices: [Option<String>; 6],
    count: usize,
    bytes: usize,
    rejected: bool,
}

impl OfferedMimes {
    pub fn add(&mut self, value: String) {
        if self.rejected {
            return;
        }
        self.count += 1;
        self.bytes += value.len();
        self.rejected = rejects_selection(&value) || self.count > MAX_OFFERS || self.bytes > 8192;
        if self.rejected {
            return;
        }
        let Some(rank) = preference_rank(&value) else {
            return;
        };
        let replace = self.choices[rank]
            .as_ref()
            .is_none_or(|previous| previous.contains(';') && !value.contains(';'));
        if replace {
            self.choices[rank] = Some(value);
        }
    }

    pub fn next(&mut self) -> Option<String> {
        if self.rejected {
            None
        } else {
            self.choices.iter_mut().find_map(Option::take)
        }
    }
}

/// A sensitive marker or a malformed offer rejects the whole selection.
fn rejects_selection(value: &str) -> bool {
    matches!(
        value,
        "application/x-shelllist-sensitive" | "x-kde-passwordManagerHint"
    ) || value.is_empty()
        || value.len() > 96
        || value.bytes().any(|byte| !(b' '..=b'~').contains(&byte))
}

/// Preference slot, most preferred first; `None` is never captured. This
/// preserves the established preference/fallback contract without an SDK.
fn preference_rank(value: &str) -> Option<usize> {
    let essence = value.split(';').next().unwrap_or(value);
    match essence {
        "text/plain" | "UTF8_STRING" | "STRING" | "TEXT" => Some(0),
        value if value.starts_with("image/") => Some(1),
        value if value.starts_with("x-special/") => Some(2),
        "application/x-gnome-copied-files" => Some(2),
        "chromium/x-web-custom-data" => Some(3),
        value if value.starts_with("chromium/x-internal") => None,
        value if value.starts_with("text/") => Some(4),
        value if value.contains('/') && value.starts_with(|c: char| c.is_ascii_lowercase()) => {
            Some(5)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::OfferedMimes;

    #[test]
    fn overflow_never_truncates_away_sensitive_markers() {
        for marker in [
            "x-kde-passwordManagerHint",
            "application/x-shelllist-sensitive",
        ] {
            for count in [0, 1, 63, 64, 65] {
                let mut mimes = OfferedMimes::default();
                for _ in 0..count {
                    mimes.add("text/plain".into());
                }
                assert_eq!(mimes.next().is_some(), (1..=64).contains(&count));
                mimes.add("text/plain".into());
                mimes.add(marker.into());
                assert!(mimes.next().is_none());
            }
        }
        for bad in [
            String::new(),
            "a".repeat(97),
            "text/\u{7f}".into(),
            "text/plain\n".into(),
            "text/é".into(),
            "application/x-shelllist-sensitive".into(),
        ] {
            let mut mimes = OfferedMimes::default();
            mimes.add("text/plain".into());
            mimes.add(bad);
            assert!(mimes.next().is_none());
        }
    }

    #[test]
    fn daemon_chooser_passes_every_baseline_fixture() {
        let fixtures: serde_json::Value = serde_json::from_str(include_str!(
            "../../test_support/capture-mime-contract.json"
        ))
        .unwrap();
        for fixture in fixtures.as_array().unwrap() {
            let mut mimes = OfferedMimes::default();
            for mime in fixture["offers"].as_array().unwrap() {
                mimes.add(mime.as_str().unwrap().to_owned());
            }
            let selected: Vec<_> = std::iter::from_fn(|| mimes.next()).collect();
            assert_eq!(
                serde_json::json!(selected),
                fixture["expected"],
                "{}",
                fixture["name"]
            );
        }
    }
}
