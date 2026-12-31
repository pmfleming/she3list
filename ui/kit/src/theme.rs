//! The palette in use, and small helpers to draw with the tokens.

use gpui::{App, FontWeight, Global, Rgba, Styled};

use crate::tokens::{DARK, FAMILY, Palette, TextSpec};

struct Theme(&'static Palette);
impl Global for Theme {}

/// The colours to draw with.
pub fn palette(cx: &App) -> &'static Palette {
    cx.try_global::<Theme>().map_or(&DARK, |theme| theme.0)
}

/// Draws everything in another palette from the next frame on.
pub fn set_palette(palette: &'static Palette, cx: &mut App) {
    cx.set_global(Theme(palette));
    cx.refresh_windows();
}

/// `share` (0 to 1) of `colour` mixed into `ground`, as CSS `color-mix` does.
pub fn mix(colour: Rgba, share: f32, ground: Rgba) -> Rgba {
    let part = |a: f32, b: f32| a * share + b * (1. - share);
    Rgba {
        r: part(colour.r, ground.r),
        g: part(colour.g, ground.g),
        b: part(colour.b, ground.b),
        a: part(colour.a, ground.a),
    }
}

/// Sets a step of the type scale.
pub trait TextStyled: Styled + Sized {
    /// Size, line height and weight of `spec`, in the design's font.
    fn text(self, spec: TextSpec) -> Self {
        self.font_family(FAMILY)
            .text_size(spec.size)
            .line_height(spec.line)
            .font_weight(FontWeight(spec.weight))
    }
}
impl<T: Styled> TextStyled for T {}
