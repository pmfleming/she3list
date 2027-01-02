//! The displays for others, who never need to read a mode or to look up whom a mirror shows.
use super::{Output, Setting, advanced, connector, mode};
use crate::display_policy::rules::*;
use bar_api::compositor::displays::{
    layout::Advanced,
    output::{self, Mode},
};

fn parse(id: &str) -> Option<Mode> {
    let (width, height, rate) = mode(id)?;
    Some(Mode {
        id: id.into(),
        width,
        height,
        rate,
        size: format!("{width}x{height}"),
    })
}

pub(super) fn current_mode(output: &Output) -> String {
    let closest = output
        .available_modes
        .iter()
        .filter_map(|id| {
            let (width, height, rate) = mode(id)?;
            let difference = (rate - output.refresh_rate).abs();
            (width == output.width && height == output.height && difference < 0.1)
                .then_some((id, difference))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = closest {
        return id.clone();
    }
    let observed = Setting::observed_mode(output);
    if mode(&observed).is_some() {
        return observed;
    }
    if output.disabled
        && let Some(id) = output.available_modes.iter().find(|id| mode(id).is_some())
    {
        return id.clone();
    }
    // No invented geometry/mode when the compositor has no usable observation.
    String::new()
}

/// The displays as they are sent.
pub(crate) fn describe(outputs: Vec<Output>) -> Vec<output::Output> {
    let describe = |output: &Output| {
        let current_mode = current_mode(output);
        let mut modes: Vec<_> = output
            .available_modes
            .iter()
            .filter_map(|id| parse(id))
            .collect();
        if !modes.iter().any(|mode| mode.id == current_mode)
            && let Some(current) = parse(&current_mode)
        {
            modes.insert(0, current);
        }
        let hardware = &output.hardware_details;
        output::Output {
            id: output.id,
            name: output.name.clone(),
            description: output.description.clone(),
            make: output.make.clone(),
            model: output.model.clone(),
            serial: output.serial.clone(),
            width: output.width,
            height: output.height,
            disabled: output.disabled,
            focused: output.focused,
            scale: output.scale,
            refresh_rate: output.refresh_rate,
            x: output.x,
            y: output.y,
            transform: output.transform,
            hardware: output::Hardware {
                hdr: hardware.hdr,
                bt2020: hardware.bt2020,
                chroma: hardware.chroma,
                vrr_capable: hardware.vrr_capable,
            },
            advanced_observed: Advanced::observed(output),
            advanced_options: advanced::options(output),
            supported: connector(&output.name),
            internal: output.internal(),
            current_mode,
            modes,
            mirror_of: if output.disabled {
                String::new()
            } else {
                output
                    .mirror_source(&outputs)
                    .map_or(&output.mirror_of, |source| &source.name)
                    .clone()
            },
        }
    };
    outputs.iter().map(describe).collect()
}
