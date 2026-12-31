//! The picture of a page: where the sound comes from, the thing itself, its level, and
//! where the sound goes. It always goes from left to right.
//!
//! The level and the columns of programs or places are fields that lie on it, see
//! [`places`]. Everything else is one list of marks, made here by a plain function.

use gpui::Rgba;
use kit::chart::{From, Letters, Mark, Paint, Pen, Spot, Wide};
use kit::flow::{self, Flow, HIGH, Seat, cut, jack, wire};
use kit::theme::mix;
use kit::tokens::{Hue, Palette, radius};
use kit::{Art, Sign};
use kit_core::core::ids::FieldId;

use crate::ids::{HEARD, LEVEL, PLAYS, ROUTE};

/// How large the picture is.
pub const WIDTH: f32 = 551.;
/// See [`WIDTH`].
pub const HEIGHT: f32 = 626.;
/// The line in its middle, along which the sound goes.
pub const MIDDLE: f32 = 313.;
/// The columns begin this far from the top,
pub const TOP: f32 = 24.;
/// and are so high.
pub const COLUMN: f32 = 578.;
/// The square with the thing itself.
const TILE: f32 = 108.;

/// What the picture is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    /// An output: programs, the output, its level.
    Output,
    /// A microphone: the microphone, its level, a gate, programs.
    Microphone,
    /// A program: the program, its level, outputs.
    Program,
}

impl About {
    /// Where the square is.
    fn tile(self) -> f32 {
        match self {
            Self::Output => 240.,
            _ => 8.,
        }
    }

    /// Where the lines end at the seats, and where they come together.
    fn ends(self) -> (f32, f32) {
        match self {
            Self::Output => (198., 240.),
            Self::Microphone => (366., 316.),
            Self::Program => (341., 300.),
        }
    }

    /// The column: its field, its left edge and its width.
    pub fn column(self) -> (FieldId, f32, f32) {
        match self {
            Self::Output => (PLAYS, 8., 184.),
            Self::Microphone => (PLAYS, 372., 172.),
            Self::Program => (ROUTE, 354., 190.),
        }
    }

    /// The seats in the column: how far in, and their width. Those that can be picked
    /// keep away from the frame around it.
    pub fn seats(self) -> (f32, f32) {
        let (_, _, width) = self.column();
        match self {
            Self::Program => (4., width - 8.),
            _ => (0., width),
        }
    }

    /// The waves: their left edge and their width.
    pub fn level(self) -> (f32, f32) {
        match self {
            Self::Output => (352., 190.),
            Self::Microphone => (116., 170.),
            Self::Program => (118., 176.),
        }
    }
}

/// Where the fields lie on the picture: left, top, width and height.
pub fn places(about: About) -> Vec<(FieldId, [f32; 4])> {
    let (left, width) = about.level();
    let (column, from, wide) = about.column();
    let mut all = vec![
        (LEVEL, [left, TOP, width, kit::fan::HEIGHT]),
        (column, [from, TOP, wide, COLUMN]),
    ];
    let switch = match about {
        About::Output => Some(388.),
        About::Program => Some(150.),
        // The switch over the list opens and shuts it.
        About::Microphone => None,
    };
    all.extend(switch.map(|left| (HEARD, [left, 515., 112., 44.])));
    all
}

/// Is a place of the whole picture on the thing itself? With some room around it.
pub fn is_on_tile(about: About, (x, y): Spot) -> bool {
    let left = about.tile();
    x > left - 10. && x < left + TILE + 10. && (y - MIDDLE).abs() < 64.
}

/// The middle of a seat, as a place of the whole picture where its line begins.
pub fn end_of(about: About, count: usize, at: usize) -> Spot {
    (about.ends().0, flow::seat(count, at, MIDDLE))
}

/// A seat, and how it is joined to the thing.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// What sits there.
    pub seat: Seat,
    /// The line to it: how thick, in percent, and how it looks.
    pub wire: Option<(u32, Flow)>,
    /// The end of the line.
    pub jack: Flow,
}

/// Those of a list that are seen, and how many are not.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Column {
    /// The seats.
    pub places: Vec<Place>,
    /// "2 more ↑", if there are.
    pub before: String,
    /// "2 more ↓", if there are.
    pub after: String,
}

/// The colour of words under the thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// Something to know.
    Soft,
    /// Something is open.
    Bright,
    /// Something is worse than it could be.
    Warn,
}

/// The gate of a microphone.
#[derive(Debug, Clone, PartialEq)]
pub struct Gate {
    /// Is it open? `None` if nobody knows.
    pub open: Option<bool>,
    /// It is being opened or shut.
    pub turns: bool,
    /// Who listens hears nothing although it is open: it is at 0%.
    pub silent: bool,
    /// How it stands, in a word.
    pub word: String,
}

/// Everything on the picture but the fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// What it is about.
    pub about: About,
    /// Its picture.
    pub art: Art,
    /// Its colour.
    pub hue: Hue,
    /// The hand holds a program over it.
    pub taken: bool,
    /// The programs or places.
    pub column: Vec<Place>,
    /// What stands there if there are none.
    pub nobody: Option<(Sign, String)>,
    /// Words under the thing.
    pub caption: Vec<(Option<Sign>, String, Ink)>,
    /// The gate, of a microphone.
    pub gate: Option<Gate>,
    /// How much is heard, in percent.
    pub heard: Option<u32>,
    /// The line that the hand pulls.
    pub pulled: Option<(Spot, Spot)>,
}

/// How far down the words under the thing reach. A button can stand there.
pub fn under_caption(lines: usize) -> f32 {
    379. + 28. * lines as f32
}

/// The middle of the thing itself.
pub fn heart(about: About) -> f32 {
    about.tile() + TILE / 2.
}

fn soft(at: Spot, from: From, text: String, letters: Letters, ink: Rgba) -> Mark {
    Mark::Words {
        at,
        from,
        text: text.into(),
        letters,
        ink,
    }
}

/// What the picture is made of.
pub fn marks(scene: &Scene, colours: &Palette, wide: Wide) -> Vec<Mark> {
    let about = scene.about;
    let round = f32::from(radius::CORNER);
    let whole = [0., 0., WIDTH, HEIGHT];
    let mut marks = vec![Mark::Box(whole, round, Paint::Flat(colours.card))];
    let (out, into) = about.ends();
    let count = scene.column.len();
    if let Some(gate) = &scene.gate {
        // Up to the gate. Behind it the lines go to those who listen.
        let flow = through(gate);
        let level = if gate.open == Some(false) { 10 } else { 60 };
        marks.push(wire((276., MIDDLE), (316., MIDDLE), level, flow, colours));
    }
    for (at, place) in scene.column.iter().enumerate() {
        let end = (out, flow::seat(count, at, MIDDLE));
        if let Some((level, flow)) = place.wire {
            marks.push(wire(end, (into, MIDDLE), level, flow, colours));
        }
    }
    for (at, place) in scene.column.iter().enumerate() {
        let end = (out, flow::seat(count, at, MIDDLE));
        marks.extend(jack(end, place.jack, colours));
    }
    if let Some((from, to)) = scene.pulled {
        let pen = Pen::dashes(5., (3., 11.), colours.accent_over);
        marks.push(Mark::Line(vec![from, to], pen));
    }
    marks.extend(tile(scene, round, colours));
    if let Some((sign, words)) = &scene.nobody {
        marks.extend(nobody(about, *sign, words, colours));
    }
    if let Some(gate) = &scene.gate {
        marks.extend(gate_marks(gate, colours, wide));
    }
    marks.extend(caption(scene, colours, wide));
    if let Some(heard) = scene.heard {
        let area = |width| [126., 512., width, 4.];
        marks.push(Mark::Box(area(146.), 2., Paint::Flat(colours.control)));
        let share = heard.min(100) as f32 / 100.;
        if share > 0. {
            let sage = Paint::Flat(Hue::Sage.rgba());
            marks.push(Mark::Box(area((146. * share).max(4.)), 2., sage));
        }
    }
    marks
}

/// How what a gate lets through looks.
pub fn through(gate: &Gate) -> Flow {
    match gate.open {
        None => Flow::Unsure,
        Some(true) if !gate.silent => Flow::Lit(Hue::Rose),
        Some(_) => Flow::Still,
    }
}

/// The square with the thing itself.
fn tile(scene: &Scene, round: f32, colours: &Palette) -> Vec<Mark> {
    const ART: f32 = 70.;
    let left = scene.about.tile();
    let top = MIDDLE - TILE / 2.;
    let ground = mix(scene.hue.rgba(), 0.2, colours.view);
    let mut marks = vec![Mark::Box(
        [left, top, TILE, TILE],
        round,
        Paint::Flat(ground),
    )];
    let inner = (TILE - ART) / 2.;
    marks.push(Mark::Art(scene.art, (left + inner, top + inner), ART));
    if scene.taken {
        let around = [left - 5., top - 5., TILE + 10., TILE + 10.];
        marks.push(Mark::Frame(
            around,
            round + 5.,
            Pen::new(2., colours.accent_over),
        ));
    }
    marks
}

/// A dashed circle with a word under it, where nobody sits.
fn nobody(about: About, sign: Sign, words: &str, colours: &Palette) -> Vec<Mark> {
    const HALF: f32 = 32.;
    const SIGN: f32 = 28.;
    let (_, left, width) = about.column();
    let middle = match about {
        About::Output => 102.,
        About::Microphone => 462.,
        About::Program => left + width / 2.,
    };
    let at = (middle, MIDDLE);
    let pen = Pen::dashes(2., (4., 5.), colours.outline);
    let corner = (middle - SIGN / 2., MIDDLE - SIGN / 2.);
    let letters = Letters::new(13., 400.);
    let foot = (middle, MIDDLE + HALF + 8. + 13.5);
    vec![
        Mark::Circle(at, HALF - 1., pen),
        Mark::Sign(sign, corner, SIGN, colours.ink_faint),
        soft(foot, From::Middle, words.into(), letters, colours.ink_soft),
    ]
}

fn gate_marks(gate: &Gate, colours: &Palette, wide: Wide) -> Vec<Mark> {
    const HALF: f32 = 32.;
    const AT: Spot = (316., MIDDLE);
    let (ground, ink, word) = match gate.open {
        Some(true) => (colours.accent, colours.on_accent, colours.accent_over),
        Some(false) => (colours.control, colours.ink_strong, colours.ink_strong),
        None => (colours.card, colours.warn, colours.warn),
    };
    // It is cut out of the lines.
    let mut marks = vec![
        Mark::Disc(AT, HALF + 5., colours.card),
        Mark::Disc(AT, HALF, ground),
    ];
    if gate.open.is_none() {
        marks.push(Mark::Circle(AT, HALF - 1.25, Pen::new(2.5, colours.warn)));
    }
    if gate.turns {
        marks.push(Mark::Circle(AT, HALF + 4., Pen::new(2., colours.accent)));
    }
    let sign = match gate.open {
        Some(false) => Sign::MicOff,
        _ => Sign::Mic,
    };
    let corner = (AT.0 - 16., AT.1 - 16.);
    marks.push(Mark::Sign(sign, corner, 32., ink));
    let letters = Letters::new(17., 620.);
    let long = wide(&gate.word, letters) + 14.;
    // The lines go on behind the word.
    let behind = [AT.0 - long / 2., 354., long, 24.];
    marks.push(Mark::Box(behind, 8., Paint::Flat(colours.card)));
    let foot = (AT.0, 372.);
    marks.push(soft(foot, From::Middle, gate.word.clone(), letters, word));
    marks
}

fn caption(scene: &Scene, colours: &Palette, wide: Wide) -> Vec<Mark> {
    const SIGN: f32 = 18.;
    let middle = heart(scene.about);
    let mut marks = Vec::new();
    for (line, (sign, words, ink)) in scene.caption.iter().enumerate() {
        let (ink, weight) = match ink {
            Ink::Soft => (colours.ink_soft, 400.),
            Ink::Bright => (colours.accent_over, 600.),
            Ink::Warn => (colours.warn, 600.),
        };
        let letters = Letters::new(14., weight);
        let words = cut(words, letters, 140., wide);
        let gap = if words.is_empty() { 0. } else { 6. };
        let before = sign.map_or(0., |_| SIGN + gap);
        let long = wide(&words, letters) + before;
        let left = middle - long / 2.;
        let top = under_caption(line);
        if let Some(sign) = sign {
            marks.push(Mark::Sign(*sign, (left, top + 1.), SIGN, ink));
        }
        let foot = (left + before, top + 15.);
        marks.push(soft(foot, From::Start, words, letters, ink));
    }
    marks
}

/// The seats of a column, which are drawn on its field.
pub fn column(column: &Column, area: (f32, f32), colours: &Palette, wide: Wide) -> Vec<Mark> {
    let middle = MIDDLE - TOP;
    let count = column.places.len();
    let mut marks: Vec<Mark> = (column.places.iter().enumerate())
        .flat_map(|(at, place)| {
            let at = flow::seat(count, at, middle);
            place.seat.marks(area, at, colours, wide)
        })
        .collect();
    let counts = [(&column.before, 0.), (&column.after, COLUMN - HIGH / 2.)];
    for (text, top) in counts {
        if !text.is_empty() {
            marks.push(flow::count(text.clone().into(), area, top, colours));
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No field lies on another one, and all are on the picture.
    #[test]
    fn every_field_has_a_place_of_its_own() {
        for about in [About::Output, About::Microphone, About::Program] {
            let all = places(about);
            for (at, (_, [x, y, wide, high])) in all.iter().enumerate() {
                assert!(*x >= 0. && x + wide <= WIDTH, "{about:?}");
                assert!(*y >= 0. && y + high <= HEIGHT, "{about:?}");
                for (_, [left, top, broad, tall]) in &all[at + 1..] {
                    let beside = x + wide <= *left || left + broad <= *x;
                    let under = y + high <= *top || top + tall <= *y;
                    assert!(beside || under, "{about:?}");
                }
            }
        }
    }

    /// The middle of the waves and that of the seats are on the line of the sound.
    #[test]
    fn everything_stands_around_one_line() {
        assert_eq!(TOP + kit::fan::MIDDLE, MIDDLE);
        assert_eq!(end_of(About::Output, 1, 0), (198., MIDDLE));
        assert!(is_on_tile(About::Output, (294., MIDDLE)));
        assert!(!is_on_tile(About::Output, (198., MIDDLE)));
    }
}
