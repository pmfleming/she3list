//! Explicit per-output settings, with unknown telemetry kept distinct from off.
use super::{NotChanged, Output, Problem, need};
use anyhow::Result;
pub(crate) use bar_api::compositor::displays::{layout::Advanced, output::Options};

const ADVANCED: NotChanged = NotChanged::Impossible(Problem::Advanced);

/// What the display can do, and what it does.
pub(crate) trait AdvancedRules: Sized {
    fn wire(&self) -> shelllist_hyprland::monitor::Advanced<'_>;
    fn observed(o: &Output) -> Self;
    fn validate_for(&self, output: &Output) -> Result<()>;
    fn matches(&self, output: &Output) -> bool;
    fn restrict_to(&mut self, requested: &Self);
}

impl AdvancedRules for Advanced {
    fn wire(&self) -> shelllist_hyprland::monitor::Advanced<'_> {
        shelllist_hyprland::monitor::Advanced {
            vrr: self.vrr,
            bit_depth: self.bit_depth,
            color: self.color.as_deref(),
            sdr_brightness: self.sdr_brightness,
            sdr_saturation: self.sdr_saturation,
        }
    }
    fn observed(o: &Output) -> Self {
        let color = o
            .color_management_preset
            .as_deref()
            .filter(|v| {
                shelllist_hyprland::monitor::Advanced {
                    color: Some(v),
                    ..Default::default()
                }
                .validate()
                .is_ok()
            })
            .map(str::to_owned);
        // DRM format names describe channel depth; never infer support for
        // another format from resolution, manufacturer or a guessed EDID.
        let bit_depth = match o.current_format.as_deref() {
            Some("XRGB8888" | "ARGB8888" | "XBGR8888" | "ABGR8888") => Some(8),
            Some("XRGB2101010" | "ARGB2101010" | "XBGR2101010" | "ABGR2101010") => Some(10),
            _ => None,
        };
        Self {
            vrr: o.vrr,
            bit_depth,
            color,
            sdr_brightness: o
                .sdr_brightness
                .filter(|v| v.is_finite() && (0.1..=3.0).contains(v)),
            sdr_saturation: o
                .sdr_saturation
                .filter(|v| v.is_finite() && (0.0..=2.0).contains(v)),
        }
    }
    fn validate_for(&self, output: &Output) -> Result<()> {
        self.wire().validate()?;
        let actual = Self::observed(output);
        need!(
            self.vrr.is_none() || actual.vrr.is_some(),
            ADVANCED,
            "VRR readback unavailable"
        );
        need!(
            self.bit_depth.is_none() || actual.bit_depth.is_some(),
            ADVANCED,
            "Bit-depth readback unavailable"
        );
        need!(
            self.color.is_none() || actual.color.is_some(),
            ADVANCED,
            "Color readback unavailable"
        );
        need!(
            self.sdr_brightness.is_none() || actual.sdr_brightness.is_some(),
            ADVANCED,
            "SDR brightness readback unavailable"
        );
        need!(
            self.sdr_saturation.is_none() || actual.sdr_saturation.is_some(),
            ADVANCED,
            "SDR saturation readback unavailable"
        );
        let hardware = &output.hardware_details;
        need!(
            self.vrr != Some(true)
                || actual.vrr == Some(true)
                || hardware.vrr_capable == Some(true),
            ADVANCED,
            "Display does not report VRR support"
        );
        if self.color != actual.color {
            match self.color.as_deref() {
                Some("hdr" | "hdredid") => need!(
                    hardware.hdr == Some(true),
                    ADVANCED,
                    "Display does not report HDR support"
                ),
                Some("wide") => need!(
                    hardware.bt2020 == Some(true),
                    ADVANCED,
                    "Display does not report wide-color support"
                ),
                Some("edid") => need!(
                    hardware.chroma == Some(true),
                    ADVANCED,
                    "Display does not report EDID primaries"
                ),
                _ => {}
            }
        }
        Ok(())
    }
    fn matches(&self, output: &Output) -> bool {
        let actual = Self::observed(output);
        let close = |want: Option<f64>, got: Option<f64>| {
            want.is_none_or(|v| got.is_some_and(|a| (v - a).abs() < 0.001))
        };
        self.vrr.is_none_or(|v| actual.vrr == Some(v))
            && self.bit_depth.is_none_or(|v| actual.bit_depth == Some(v))
            && self
                .color
                .as_ref()
                .is_none_or(|v| actual.color.as_ref() == Some(v))
            && close(self.sdr_brightness, actual.sdr_brightness)
            && close(self.sdr_saturation, actual.sdr_saturation)
    }
    fn restrict_to(&mut self, requested: &Self) {
        if requested.vrr.is_none() {
            self.vrr = None;
        }
        if requested.bit_depth.is_none() {
            self.bit_depth = None;
        }
        if requested.color.is_none() {
            self.color = None;
        }
        if requested.sdr_brightness.is_none() {
            self.sdr_brightness = None;
        }
        if requested.sdr_saturation.is_none() {
            self.sdr_saturation = None;
        }
    }
}

pub(crate) fn options(output: &Output) -> Options {
    let actual = Advanced::observed(output);
    Options {
        vrr: [false, true]
            .into_iter()
            .filter(|v| {
                Advanced {
                    vrr: Some(*v),
                    ..Default::default()
                }
                .validate_for(output)
                .is_ok()
            })
            .collect(),
        bit_depth: [8, 10]
            .into_iter()
            .filter(|v| {
                Advanced {
                    bit_depth: Some(*v),
                    ..Default::default()
                }
                .validate_for(output)
                .is_ok()
            })
            .collect(),
        color: [
            "srgb", "dcip3", "dp3", "adobe", "wide", "edid", "hdr", "hdredid",
        ]
        .into_iter()
        .filter(|v| {
            Advanced {
                color: Some((*v).into()),
                ..Default::default()
            }
            .validate_for(output)
            .is_ok()
        })
        .map(str::to_owned)
        .collect(),
        sdr_brightness: actual.sdr_brightness.is_some(),
        sdr_saturation: actual.sdr_saturation.is_some(),
    }
}
