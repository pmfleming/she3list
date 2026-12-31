//! The kit's icons and font, built into the program.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

use crate::{Art, Sign};

/// Give this to `Application::with_assets`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Assets;

fn icons() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    let signs = Sign::ALL.iter().map(|sign| (sign.path(), sign.bytes()));
    signs.chain(Art::ALL.iter().map(|art| (art.path(), art.bytes())))
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let found = icons().find(|(name, _)| *name == path);
        Ok(found.map(|(_, bytes)| Cow::Borrowed(bytes)))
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
    ])
}
