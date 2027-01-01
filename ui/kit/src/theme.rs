//! The palette in use, and small helpers to draw with the tokens.
//!
//! No component: it holds colours and letters, as GPUI takes them.

use gpui::{App, FontWeight, Global, Pixels, Rgba, SharedString, Styled, TextRun, Window, font};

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

    /// Letters that are `width` percent as wide. Goes after [`Self::text`]. The
    /// widths there are: for weight 400 92, 84, 80, 76 and 72; for weight 620 106,
    /// 92, 84, 76 and 70.
    fn stretch(self, width: u32) -> Self {
        self.font_family(family(width))
    }
}
impl<T: Styled> TextStyled for T {}

/// The name under which the letters of one width are loaded: GPUI cannot be asked
/// for a width, so each is a family of its own.
fn family(width: u32) -> SharedString {
    match width {
        100 => FAMILY.into(),
        width => format!("{FAMILY} {width}").into(),
    }
}

/// How wide `text` is on one line in `spec`, with letters `width` percent wide.
pub fn measure(text: &str, spec: TextSpec, width: u32, window: &Window) -> Pixels {
    let mut font = font(family(width));
    font.weight = FontWeight(spec.weight);
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::rgba(0).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = SharedString::from(text.to_owned());
    let line = window
        .text_system()
        .shape_line(text, spec.size, &[run], None);
    line.width()
}
