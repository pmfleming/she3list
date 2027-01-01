use std::collections::BTreeMap;

pub(crate) mod store;

/// The launcher's categories. The workspace follows from the category. They are also in the
/// migration of the table of preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Shell,
    Browser,
    Code,
    Media,
    Text,
}

impl Category {
    pub(crate) const ALL: [Self; 5] = [
        Self::Shell,
        Self::Browser,
        Self::Code,
        Self::Media,
        Self::Text,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Browser => "browser",
            Self::Code => "code",
            Self::Media => "media",
            Self::Text => "text",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|it| it.name() == name)
    }

    pub fn workspace(self) -> i64 {
        match self {
            Self::Shell => 1,
            Self::Browser => 2,
            Self::Code => 3,
            Self::Media => 4,
            Self::Text => 5,
        }
    }
}

const CATEGORY_HINTS: &[(Category, &[&str])] = &[
    (Category::Browser, &["WebBrowser", "Network"]),
    (Category::Code, &["Development"]),
    (
        Category::Media,
        &["AudioVideo", "Audio", "Video", "Graphics"],
    ),
    (
        Category::Text,
        &["Office", "TextEditor", "WordProcessor", "Viewer"],
    ),
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct ApplicationSettings {
    /// `None`: never chosen, so the entry decides. `Some(None)`: the person wants none.
    pub category: Option<Option<Category>>,
    pub new_workspace: bool,
}

impl ApplicationSettings {
    /// The name of the category that the person chose, empty for none.
    pub fn category_name(&self) -> Option<&'static str> {
        self.category.map(|it| it.map_or("", Category::name))
    }

    pub fn workspace(&self) -> Option<i64> {
        self.category.flatten().map(Category::workspace)
    }
}

/// What a person changes: `None` leaves a field as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Change {
    pub category: Option<Option<Category>>,
    pub new_workspace: Option<bool>,
}

impl Change {
    pub fn new(
        category: Option<Option<String>>,
        new_workspace: Option<bool>,
    ) -> anyhow::Result<Self> {
        let parsed = |name: String| {
            let found = Category::from_name(&name);
            anyhow::ensure!(
                found.is_some() || name.is_empty(),
                "application category is invalid"
            );
            Ok(found)
        };
        Ok(Self {
            category: category.map(|it| it.map_or(Ok(None), parsed)).transpose()?,
            new_workspace,
        })
    }
}

#[derive(Debug, Clone)]
pub struct SettingsStore {
    applications: BTreeMap<String, ApplicationSettings>,
    pub revision: u64,
}

impl SettingsStore {
    pub(crate) fn from_entries(applications: BTreeMap<String, ApplicationSettings>) -> Self {
        Self {
            revision: crate::metrics::revision(&applications),
            applications,
        }
    }
    pub(crate) fn category_for<'a>(&'a self, id: &str, categories: &[String]) -> &'a str {
        self.for_application(id)
            .and_then(ApplicationSettings::category_name)
            .unwrap_or_else(|| inferred_category(categories))
    }
    pub fn for_application(&self, target_id: &str) -> Option<&ApplicationSettings> {
        self.applications.get(target_id)
    }

    #[cfg(test)]
    pub fn prepare_update(
        &self,
        target_id: String,
        category: String,
    ) -> anyhow::Result<(Self, ApplicationSettings)> {
        let change = Change::new(Some(Some(category)), None)?;
        Ok(self.changed(target_id, change))
    }

    pub fn changed(&self, target_id: String, change: Change) -> (Self, ApplicationSettings) {
        let mut next = self.clone();
        let settings = next.applications.entry(target_id).or_default();
        settings.category = change.category.or(settings.category);
        settings.new_workspace = change.new_workspace.unwrap_or(settings.new_workspace);
        let settings = settings.clone();
        next.revision = crate::metrics::revision(&next.applications);
        (next, settings)
    }
}

impl Default for SettingsStore {
    fn default() -> Self {
        Self::from_entries(BTreeMap::new())
    }
}

pub fn inferred_category(categories: &[String]) -> &'static str {
    CATEGORY_HINTS
        .iter()
        .find(|(_, hints)| {
            hints.iter().any(|hint| {
                categories
                    .iter()
                    .any(|category| category.eq_ignore_ascii_case(hint))
            })
        })
        .map_or(Category::Shell, |(category, _)| *category)
        .name()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_category_is_distinct_from_explicit_null() {
        let update: crate::service::UpdateSettingsParams =
            serde_json::from_str(r#"{"target_id":"a","new_workspace":true}"#).unwrap();
        assert_eq!(update.category, None);
        let clear: crate::service::UpdateSettingsParams =
            serde_json::from_str(r#"{"target_id":"a","category":null}"#).unwrap();
        assert_eq!(clear.category, Some(None));
        let store = SettingsStore::default();
        let change = Change::new(update.category, update.new_workspace).unwrap();
        let (store, settings) = store.changed("a".into(), change);
        assert_eq!(settings.category_name(), None);
        let change = Change::new(clear.category, None).unwrap();
        let (_, settings) = store.changed("a".into(), change);
        assert_eq!(settings.category_name(), Some(""));
        assert_eq!((settings.workspace(), settings.new_workspace), (None, true));
        assert!(Change::new(Some(Some("invalid".into())), None).is_err());
    }
}
