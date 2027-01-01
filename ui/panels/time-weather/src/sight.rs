//! The large picture of the page: the wave of the day, the landscape of the weather, or
//! one sign where there is no weather yet.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};
use kit::Art;
use kit::chart::{Drawing, Fitted, scaled, wide};
use kit::declare::{Described, Kind, Reports};
use kit::reason::Reason;
use kit::seam::{Id, Part, Reporter, Spot};
use kit::theme::palette;

use crate::ground::{HEIGHT, Hit, SKY, WIDTH, art_at};
use crate::land::{self, Land};
use crate::wave::{self, Name, Wave};

/// What it shows.
#[derive(Debug, Clone, PartialEq)]
pub enum View {
    /// The time, and the sentence for "2 more".
    Wave(Box<Wave>, String),
    /// The weather.
    Land(Box<Land>),
    /// No weather yet.
    Sign(Art),
}

/// Where the names of the wave stand, for as long as nothing changes that they depend
/// on.
#[derive(Default)]
struct Placed {
    of: Option<Wave>,
    names: Vec<Name>,
}

/// What is remembered from one drawing to the next.
#[derive(Clone, Default)]
pub struct Memory {
    placed: Rc<RefCell<Placed>>,
    hits: Rc<RefCell<Vec<Hit>>>,
    /// By how much the picture is smaller than it was made. Nothing: not at all.
    shrunk: Rc<Cell<Option<f32>>>,
}

impl Memory {
    /// The place in the picture as it was made that is drawn at this one.
    pub fn made(&self, (x, y): (i32, i32)) -> (f32, f32) {
        let by = self.shrunk.get().unwrap_or(1.);
        (x as f32 / by, y as f32 / by)
    }

    /// The city that is drawn at a place.
    pub fn city(&self, (x, y): (f32, f32)) -> Option<u32> {
        let hits = self.hits.borrow();
        let hit = hits.iter().rev().find(|hit| hit.area.holds((x, y)));
        hit.map(|hit| hit.city)
    }

    fn names(&self, wave: &Wave, more: &str, wide: kit::chart::Wide) -> Vec<Name> {
        let mut placed = self.placed.borrow_mut();
        let key = wave.without_time();
        if placed.of.as_ref() != Some(&key) {
            placed.names = wave::names(wave, more, wide);
            placed.of = Some(key);
        }
        placed.names.clone()
    }
}

/// The picture.
#[derive(IntoElement)]
pub struct Sight {
    /// What it shows.
    pub view: View,
    /// What it remembers.
    pub memory: Memory,
    /// What it is called.
    pub name: SharedString,
    /// What it says to those who do not see it.
    pub says: SharedString,
    /// Why its field does not apply now.
    pub asleep: Option<Reason>,
    /// The field it belongs to and who is told of the hand, if it answers to it.
    pub field: Option<(Id, Reporter)>,
}

impl RenderOnce for Sight {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = *palette(cx);
        let long = |text: &str, letters| wide(text, letters, window);
        let mut hits = Vec::new();
        let marks = match &self.view {
            View::Wave(wave, more) => {
                let names = self.memory.names(wave, more, &long);
                let (marks, all) = wave::marks(wave, &names, &colours, &long);
                hits = all;
                marks
            }
            View::Land(land) => land::marks(land, &colours, &long),
            View::Sign(art) => vec![art_at(*art, (WIDTH / 2., HEIGHT / 2.), 184.)],
        };
        *self.memory.hits.borrow_mut() = hits;
        let said = Described::new(Kind::Picture {
            name: self.name,
            value: Some(self.says),
        })
        .asleep(self.asleep);
        let (said, hand) = match &self.field {
            Some((id, reporter)) => {
                let id = *id;
                let said = said
                    .reports(Reports::Press(Part::Field(id, Spot::Whole)))
                    .with_picture(id);
                let hand = said.track(reporter);
                (said, Some(hand))
            }
            None => (said, None),
        };
        let shrunk = self.memory.shrunk;
        let picture = Fitted::new((WIDTH, HEIGHT), move |by, _, _| {
            shrunk.set(Some(by));
            div()
                .relative()
                .size_full()
                .rounded(px(28. * by))
                .overflow_hidden()
                .bg(SKY)
                .child(Drawing::new(scaled(marks, by)))
                .children(hand)
                .into_any_element()
        });
        let hears = self.field.as_ref().map(|(_, reporter)| reporter);
        said.put_on(div().id("sight").size_full().child(picture), hears)
    }
}
