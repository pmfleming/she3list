//! The kit's icons and font, built into the program.
//!
//! No component: it holds the font and the pictures, as GPUI loads them.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

use crate::icons::LARGE;
use crate::{Art, Sign};

/// Give this to `Application::with_assets`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Assets;

fn icons() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    let signs = Sign::ALL.iter().map(|sign| (sign.path(), sign.bytes()));
    signs.chain(Art::ALL.iter().map(|art| (art.path(), art.bytes())))
}

/// The same picture with a size of its own, by which GPUI draws it.
fn enlarged(bytes: &[u8]) -> Vec<u8> {
    const TAG: &str = "<svg ";
    let text = String::from_utf8_lossy(bytes);
    let sized = format!("{TAG}width=\"96\" height=\"96\" ");
    text.replacen(TAG, &sized, 1).into_bytes()
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let (small, large) = match path.strip_prefix(LARGE) {
            Some(rest) => (rest, true),
            None => (path, false),
        };
        let found = icons().find(|(name, _)| *name == small);
        Ok(found.map(|(_, bytes)| {
            if large {
                Cow::Owned(enlarged(bytes))
            } else {
                Cow::Borrowed(bytes)
            }
        }))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let names = icons().map(|(name, _)| name);
        let names = names.filter(|name| name.starts_with(path));
        Ok(names.map(SharedString::new_static).collect())
    }
}

macro_rules! font {
    ($weight:literal) => {
        Cow::Borrowed(
            include_bytes!(concat!("../../../design/font/RobotoFlex-", $weight, ".ttf")).as_slice(),
        )
    };
}

/// One file per weight of the type scale, because GPUI draws a variable font in
/// its default weight only. See `design/font/instances.sh` for when to drop this.
pub(crate) fn load_font(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(vec![
        font!("400"),
        font!("450"),
        font!("500"),
        font!("600"),
        font!("620"),
        font!("650"),
        // The narrower and the wider letters, see `theme::TextStyled::stretch`.
        font!("400-92"),
        font!("400-84"),
        font!("400-80"),
        font!("400-76"),
        font!("400-72"),
        font!("620-106"),
        font!("620-92"),
        font!("620-84"),
        font!("620-76"),
        font!("620-70"),
        // As large as a clock.
        font!("530-large"),
    ])
}
