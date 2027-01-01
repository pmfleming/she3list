//! One of several, each drawn as it would look: large tiles with a small picture of
//! the bar in each of them.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};

use crate::choice::ring;
use crate::declare::{Component, Declared, Described, Kind, Reports, State};
use crate::icons::{Sign, sign};
use crate::picture::{Cover, round};
use crate::reason::Reason;
use crate::seam::{Id, Part, Reporter, Spot};
use crate::theme::{TextStyled as _, palette};
use crate::tip::says_why;
use crate::tokens::{radius, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Tiles>];

/// A piece as the bar shows it: its picture and the buttons beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    /// The picture.
    pub cover: Cover,
    /// The signs of the buttons, and whether each of them can be pressed.
    pub buttons: Vec<(Sign, bool)>,
}

/// One of the tiles.
#[derive(Debug, Clone, PartialEq)]
pub struct TileData {
    /// Reported as [`Spot::Option`].
    pub id: Id,
    /// Its name.
    pub name: SharedString,
    /// Its picture.
    pub strip: Strip,
    /// Why it cannot be chosen now. It still reports presses.
    pub asleep: Option<Reason>,
}

/// One of several, each drawn as it would look.
#[derive(IntoElement)]
pub struct Tiles {
    /// The field they belong to.
    pub id: Id,
    /// Its name, for assistive technology.
    pub name: SharedString,
    /// Why its field does not apply now. It still reports presses.
    pub asleep: Option<Reason>,
    /// The tiles in their order.
    pub tiles: Vec<TileData>,
    /// The chosen one.
    pub chosen: Option<Id>,
    /// It is being edited.
    pub editing: bool,
    /// Who hears of presses.
    pub reporter: Reporter,
}

impl Tiles {
    /// A tile fades by itself only while its field applies: else all of the field fades, and
    /// it would fade twice.
    fn fades(field: Option<&Reason>, tile: &TileData) -> bool {
        field.is_none() && tile.asleep.is_some()
    }
}

impl Component for Tiles {
    type Data = Self;
    const PURPOSE: &'static str = "One of several, each drawn as it would look.";
    const SCENES: &'static [&'static str] = &["clocks"];

    fn describe(data: &Self) -> Described {
        let tiles = data.tiles.iter().map(|tile| {
            let kind = Kind::Option {
                name: tile.name.clone(),
                chosen: data.chosen == Some(tile.id),
            };
            Described::new(kind)
                .asleep(data.asleep.as_ref().or(tile.asleep.as_ref()).cloned())
                .reports(Reports::Press(Part::Field(data.id, Spot::Option(tile.id))))
        });
        let kind = Kind::Choice {
            name: data.name.clone(),
        };
        Described::new(kind)
            .asleep(data.asleep.clone())
            .is(State::Editing, data.editing)
            .reports(Reports::Press(Part::Field(data.id, Spot::Whole)))
            .with(tiles)
    }
}

impl RenderOnce for Tiles {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self);
        let field = self.id;
        let tiles = self
            .tiles
            .into_iter()
            .zip(said.parts())
            .map(|(tile, said)| {
                let on = self.chosen == Some(tile.id);
                let fades = Self::fades(self.asleep.as_ref(), &tile);
                let (ground, over, ink) = if on {
                    (colours.chosen, colours.chosen, colours.on_chosen)
                } else {
                    (colours.control, colours.control_over, colours.ink_soft)
                };
                let buttons = tile.strip.buttons.into_iter().map(|(name, can)| {
                    sign(name, px(26.), colours.ink).opacity(if can { 1. } else { 0.3 })
                });
                let bar = div()
                    .flex()
                    .items_center()
                    .h(px(48.))
                    .pl(px(6.))
                    .pr(px(12.))
                    .gap(space::SMALL)
                    .rounded_full()
                    .bg(colours.view)
                    .child(round(
                        &tile.strip.cover,
                        px(37.),
                        colours.control,
                        colours.ink_soft,
                    ))
                    .children(buttons);
                let shape = div()
                    .id(("tile", field * 100 + tile.id))
                    .debug_selector(|| format!("option-{field}-{}", tile.id))
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h(px(128.))
                    .items_center()
                    .justify_center()
                    .gap(space::SMALL)
                    .rounded(radius::CORNER)
                    .bg(ground)
                    .hover(|style| style.bg(over))
                    .opacity(if fades { 0.45 } else { 1. })
                    .text(text::TEXT)
                    .text_color(ink)
                    .child(bar)
                    .child(tile.name)
                    .children(ring(
                        on && self.editing,
                        radius::CORNER,
                        colours.accent_over,
                    ));
                said.put_on(says_why(shape, said.asleep.as_ref()), Some(&self.reporter))
            });
        let group = div()
            .id(("tiles", field))
            .flex()
            .w_full()
            .my(px(5.))
            .gap(space::ITEM)
            .children(tiles);
        said.put_on(group, Some(&self.reporter))
    }
}

#[cfg(test)]
mod tests {
    use super::{Strip, TileData, Tiles};
    use crate::because;
    use crate::icons::Sign;
    use crate::picture::Cover;

    #[test]
    fn a_tile_fades_once() {
        let tile = |asleep: bool| TileData {
            id: 1,
            name: "Tracks".into(),
            strip: Strip {
                cover: Cover::Sign(Sign::Note),
                buttons: Vec::new(),
            },
            asleep: asleep.then(|| because!("It has no tracks").into()),
        };
        let off = because!("Nothing plays").into();
        assert!(Tiles::fades(None, &tile(true)));
        assert!(!Tiles::fades(None, &tile(false)));
        // The line of the field around them fades, and they with it.
        assert!(!Tiles::fades(Some(&off), &tile(true)));
        assert!(!Tiles::fades(Some(&off), &tile(false)));
    }
}
