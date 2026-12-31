//! Whether a layout from a form is possible. Reading it is `bar_api::displays::layout::Preview`.
use super::{Layout, Setting, mode};
use anyhow::{Context, Result, ensure};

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
                ensure!(
                    unchanged(a) && unchanged(b),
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
    use bar_api::displays::layout::Preview;
    use serde_json::{Value, json};

    fn setting(value: Value) -> serde_json::Result<Setting> {
        let preview = json!({"baseline": "", "outputs": [value]});
        serde_json::from_value(preview).map(|mut it: Preview| it.outputs.remove(0))
    }

    #[test]
    fn raw_drafts_preserve_numbers_and_reject_truncation_or_unknown_fields() {
        let base = json!({"name":"eDP-1","mode":"1920x1080@60","x":"-12","y":0,"scale":"1.25","transform":0,"enabled":true,"modes":[{"id":"untrusted"}],"width":999});
        let parsed = setting(base.clone()).unwrap();
        assert_eq!(parsed.x, -12);
        assert_eq!(parsed.scale, 1.25);
        for (key, value) in [
            ("x", json!("")),
            ("x", json!(1.5)),
            ("x", json!(32769)),
            ("scale", json!("Infinity")),
            ("enabled", json!(1)),
            ("mirror_of", json!(null)),
            ("unexpected", json!(true)),
        ] {
            let mut bad = base.clone();
            bad[key] = value;
            assert!(setting(bad).is_err());
        }
    }
    #[test]
    fn only_unchanged_observed_overlaps_are_permitted() {
        let a = setting(json!({"name":"eDP-1","mode":"1920x1080@60","x":0,"y":0,"scale":1,"transform":0,"enabled":true})).unwrap();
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
