//! Named, bounded display profiles. Selection is pure; layout owns all effects.
use super::{
    Output,
    refusal::{need, no},
    rules::*,
};
use crate::activity::refusal::{check, wrong};
use anyhow::{Context as _, Result, ensure};
use bar_api::compositor::displays::NotChanged;
pub(crate) use bar_api::compositor::displays::{
    layout::{Layout, Setting},
    profiles::{Catalog, Context, Profile, Request},
};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
};
use std::collections::HashSet;

pub(crate) mod power;

const MOST_NAME: usize = 80;

/// Refuses a request that fits no catalog.
pub(super) fn request_is_right(request: &Request) -> Result<()> {
    let name_is_right = |name: &str, field: FieldName| {
        let sentence = "Use a profile name of 1–80 bytes without control characters";
        let (least, most) = (1, MOST_NAME as u32);
        let length = Rule::Length { least, most };
        let fits = (1..=MOST_NAME).contains(&name.len());
        check(fits, field.clone(), length, sentence)?;
        let plain = name == name.trim() && !name.chars().any(char::is_control);
        check(plain, field, Rule::Form, sentence)
    };
    match request {
        Request::Capture { name } => name_is_right(name, field_name!("name")),
        Request::Update {
            renamed, required, ..
        } => {
            name_is_right(renamed, field_name!("renamed"))?;
            let unique: HashSet<_> = required.iter().collect();
            check(
                unique.len() == required.len(),
                field_name!("required"),
                Rule::Repeated,
                "Duplicate required monitor",
            )
        }
        _ => Ok(()),
    }
}

fn no_profile() -> anyhow::Error {
    no(NotChanged::NoProfile, "Display profile no longer exists")
}
/// The profiles, edited and chosen from.
pub(crate) trait CatalogRules: Sized {
    fn get(&self, name: &str) -> Result<&Profile>;
    fn edit(&mut self, request: Request, current: Layout) -> Result<()>;
    fn select<'a>(&'a self, outputs: &[Output], context: &Context) -> Result<Option<&'a Profile>>;
}

impl CatalogRules for Catalog {
    fn get(&self, name: &str) -> Result<&Profile> {
        self.items
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(no_profile)
    }
    fn edit(&mut self, request: Request, current: Layout) -> Result<()> {
        match request {
            Request::Capture { name } => {
                need!(
                    self.items.len() < 32 && !self.items.iter().any(|p| p.name == name),
                    NotChanged::ProfileTaken,
                    "Profile already exists or the 32-profile limit was reached"
                );
                self.items.push(Profile {
                    name: name.clone(),
                    required: current.outputs.iter().map(|s| s.name.clone()).collect(),
                    layout: current,
                    priority: 0,
                    plugged: None,
                    lid_closed: None,
                });
                self.active = Some(name);
                self.automatic = false;
            }
            Request::Update {
                name,
                renamed,
                required,
                priority,
                plugged,
                lid_closed,
            } => {
                need!(
                    name == renamed || !self.items.iter().any(|p| p.name == renamed),
                    NotChanged::ProfileTaken,
                    "Duplicate profile name"
                );
                let profile = self
                    .items
                    .iter_mut()
                    .find(|p| p.name == name)
                    .ok_or_else(no_profile)?;
                let outputs = &profile.layout.outputs;
                if !required
                    .iter()
                    .all(|name| outputs.iter().any(|it| &it.name == name))
                {
                    let other = field_name!("name");
                    return Err(wrong(
                        field_name!("required"),
                        Rule::Against { other },
                        "Unknown required monitor",
                    ));
                }
                profile.name.clone_from(&renamed);
                profile.required = required;
                profile.priority = priority;
                profile.plugged = plugged;
                profile.lid_closed = lid_closed;
                if self.active.as_deref() == Some(&name) {
                    self.active = Some(renamed.clone());
                }
                if self.fallback.as_deref() == Some(&name) {
                    self.fallback = Some(renamed);
                }
            }
            Request::Remove { name } => {
                self.get(&name)?;
                self.items.retain(|p| p.name != name);
                if self.active.as_deref() == Some(&name) {
                    self.active = None;
                }
                if self.fallback.as_deref() == Some(&name) {
                    self.fallback = None;
                }
            }
            Request::Automatic { enabled } => self.automatic = enabled,
            Request::Fallback { name } => {
                if let Some(name) = &name {
                    self.get(name)?;
                }
                self.fallback = name;
            }
            Request::Preview { .. } => {
                anyhow::bail!("Profile preview must use the layout transaction")
            }
        }
        self.revision = self
            .revision
            .checked_add(1)
            .context("Profile revision exhausted")?;
        self.attempted = None;
        self.error = None;
        Ok(())
    }
    fn select<'a>(&'a self, outputs: &[Output], context: &Context) -> Result<Option<&'a Profile>> {
        let mut matches = Vec::new();
        for profile in &self.items {
            if self.fallback.as_deref() != Some(&profile.name)
                && profile.matches(outputs, context)?
            {
                matches.push(profile);
            }
        }
        matches.sort_by_key(|p| {
            std::cmp::Reverse((
                p.priority,
                p.required.len(),
                usize::from(p.plugged.is_some()) + usize::from(p.lid_closed.is_some()),
            ))
        });
        if matches.len() > 1 {
            let rank = |p: &Profile| {
                (
                    p.priority,
                    p.required.len(),
                    usize::from(p.plugged.is_some()) + usize::from(p.lid_closed.is_some()),
                )
            };
            ensure!(
                rank(matches[0]) != rank(matches[1]),
                "Display profiles {} and {} have equal priority and specificity",
                matches[0].name,
                matches[1].name
            );
        }
        if let Some(profile) = matches.first() {
            return Ok(Some(profile));
        }
        Ok(self
            .fallback
            .as_deref()
            .and_then(|name| self.items.iter().find(|p| p.name == name)))
    }
}
/// When a profile fits.
pub(crate) trait ProfileRules: Sized {
    fn binding(&self, output: &Output) -> Option<&str>;
    fn bound(setting: &Setting, output: &Output) -> bool;
    fn matches(&self, outputs: &[Output], context: &Context) -> Result<bool>;
    fn resolve(&self, outputs: &[Output]) -> Result<Layout>;
}

impl ProfileRules for Profile {
    fn binding(&self, output: &Output) -> Option<&str> {
        self.layout
            .outputs
            .iter()
            .find(|s| Self::bound(s, output))
            .map(|s| s.name.as_str())
    }
    fn bound(setting: &Setting, output: &Output) -> bool {
        setting
            .identity
            .as_ref()
            .map_or(setting.name == output.name, |id| id.matches(output))
    }
    fn matches(&self, outputs: &[Output], context: &Context) -> Result<bool> {
        if self.plugged.is_some() && self.plugged != context.plugged
            || self.lid_closed.is_some() && self.lid_closed != context.lid_closed
        {
            return Ok(false);
        }
        for name in &self.required {
            let setting = self
                .layout
                .outputs
                .iter()
                .find(|s| &s.name == name)
                .context("Invalid required display in saved profile")?;
            let count = outputs.iter().filter(|o| Self::bound(setting, o)).count();
            ensure!(
                count <= 1,
                "Ambiguous required monitor in profile {}",
                self.name
            );
            if count == 0 {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn resolve(&self, outputs: &[Output]) -> Result<Layout> {
        let mut resolved = self.layout.connected(outputs)?;
        // Unknown connected displays retain their observed configuration.
        for setting in Layout::observed(outputs).outputs {
            if !resolved.outputs.iter().any(|s| s.name == setting.name) {
                resolved.outputs.push(setting);
            }
        }
        Ok(resolved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_requires_known_conditions_and_rejects_equal_rank() {
        let mut catalog = Catalog::default();
        catalog
            .edit(
                Request::Capture {
                    name: "Battery".into(),
                },
                Layout::default(),
            )
            .unwrap();
        catalog.items[0].plugged = Some(false);
        assert!(catalog.select(&[], &Context::default()).unwrap().is_none());
        let battery = Context {
            plugged: Some(false),
            lid_closed: None,
        };
        assert_eq!(
            catalog.select(&[], &battery).unwrap().unwrap().name,
            "Battery"
        );
        let mut duplicate = catalog.items[0].clone();
        duplicate.name = "Conflict".into();
        catalog.items.push(duplicate);
        assert!(catalog.select(&[], &battery).is_err());
        catalog.items[1].priority = 1;
        assert_eq!(
            catalog.select(&[], &battery).unwrap().unwrap().name,
            "Conflict"
        );
        catalog.fallback = Some("Conflict".into());
        assert_eq!(
            catalog
                .select(&[], &Context::default())
                .unwrap()
                .unwrap()
                .name,
            "Conflict"
        );
    }
}
