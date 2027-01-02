//! Whether the displays of a layout stand beside each other.
use super::{Layout, NotChanged, Problem, Setting, mode, need};
use anyhow::{Context, Result};

fn rect(setting: &Setting) -> Result<(i64, i64, i64, i64)> {
    let (w, h, _) = mode(&setting.mode).context("Invalid display mode")?;
    let (w, h) = if setting.transform % 2 == 1 {
        (h, w)
    } else {
        (w, h)
    };
    Ok((
        setting.x.into(),
        setting.y.into(),
        (f64::from(w) / setting.scale).round().max(1.0) as i64,
        (f64::from(h) / setting.scale).round().max(1.0) as i64,
    ))
}
fn independent(setting: &&Setting) -> bool {
    setting.enabled && setting.mirror_of.is_empty()
}

pub(super) fn validate_arrangement(next: &Layout, previous: &Layout) -> Result<()> {
    let independent: Vec<_> = next.outputs.iter().filter(independent).collect();
    for (index, a) in independent.iter().enumerate() {
        for b in &independent[index + 1..] {
            let (ax, ay, aw, ah) = rect(a)?;
            let (bx, by, bw, bh) = rect(b)?;
            if ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah {
                let unchanged = |current: &Setting| {
                    previous
                        .outputs
                        .iter()
                        .filter(|old| old.enabled && old.mirror_of.is_empty())
                        .find(|old| old.name == current.name)
                        .is_some_and(|old| rect(old).ok() == rect(current).ok())
                };
                need!(
                    unchanged(a) && unchanged(b),
                    NotChanged::Impossible(Problem::Overlap),
                    "{} overlaps {} · arrange displays before previewing",
                    a.name,
                    b.name
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_policy::refusal::settings_are_right;
    use bar_api::compositor::displays::layout::{Alignment, Relative, Side};
    use shelllist_daemon_core::socket::Refused;

    fn setting() -> Setting {
        Setting {
            name: "eDP-1".into(),
            mode: "1920x1080@60".into(),
            x: 0,
            y: 0,
            scale: 1.0,
            transform: 0,
            enabled: true,
            mirror_of: String::new(),
            identity: None,
            relative: None,
            match_connector: false,
            advanced: Default::default(),
        }
    }

    #[test]
    fn a_setting_that_no_display_can_have_is_refused_by_its_field() {
        let refused = |change: &dyn Fn(&mut Setting)| {
            let mut setting = setting();
            change(&mut setting);
            let error = settings_are_right(&[setting]).unwrap_err();
            match crate::activity::refusal::refused::<NotChanged>(error) {
                Refused::Invalid { field, .. } => format!("{field:?}"),
                other => panic!("{other:?}"),
            }
        };
        assert!(settings_are_right(&[setting()]).is_ok());
        assert!(settings_are_right(&[]).is_err());
        assert!(settings_are_right(&vec![setting(); 17]).is_err());
        assert_eq!(refused(&|it| it.name = "VGA".into()), "outputs.name");
        assert_eq!(refused(&|it| it.mode = "1920x1080".into()), "outputs.mode");
        assert_eq!(refused(&|it| it.x = 32_769), "outputs.x");
        assert_eq!(refused(&|it| it.y = i32::MIN), "outputs.y");
        for scale in [0.0, 4.1, f64::NAN, f64::INFINITY] {
            assert_eq!(refused(&|it| it.scale = scale), "outputs.scale");
        }
        assert_eq!(refused(&|it| it.transform = 8), "outputs.transform");
        assert_eq!(
            refused(&|it| it.mirror_of = "x\" }".into()),
            "outputs.mirror_of"
        );
        let far = Relative {
            reference: "DP-1".into(),
            side: Side::Left,
            alignment: Alignment::Start,
            gap: 4_097,
        };
        assert_eq!(
            refused(&|it| it.relative = Some(far.clone())),
            "outputs.relative.gap"
        );
        assert_eq!(
            refused(&|it| it.advanced.bit_depth = Some(9)),
            "outputs.advanced"
        );
    }
    #[test]
    fn only_unchanged_observed_overlaps_are_permitted() {
        let a = setting();
        let mut b = a.clone();
        b.name = "DP-1".into();
        let old = Layout {
            outputs: vec![a, b],
        };
        assert!(validate_arrangement(&old, &old).is_ok());
        let mut next = old.clone();
        next.outputs[1].x = 10;
        assert!(validate_arrangement(&next, &old).is_err());
        next.outputs[1].x = 1920;
        assert!(validate_arrangement(&next, &old).is_ok());
        next.outputs[1].x = 0;
        next.outputs[1].mirror_of = "eDP-1".into();
        assert!(validate_arrangement(&next, &old).is_ok());
    }
}
