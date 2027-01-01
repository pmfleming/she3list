//! Scenes of the battery: its history with what comes, and the sliders that have more
//! than one handle.

use gpui::{
    AnyElement, App, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};
use kit::because;
use kit::chart::{Ahead, Area, Bars, Chart, ChartData, Joined, Looked, Margins, Mile, Present};
use kit::lane::{Aside, Handle, Handles, Lane, LaneData, Ruler, Shown};
use kit::question::{Picture, Piece};
use kit::seam::Reporter;
use kit::theme::{mix, palette};
use kit::tokens::battery::CRITICAL;
use kit::tokens::{Hue, radius};
use kit::vessel::{Grips, GripsData, Level, Stamp, UNIT, Vessel, VesselData, Zone, grips, unit_in};
use kit::{Art, Cell, Fill, Sign};

use crate::scenes::sheet;

const HIGH: f32 = 400.;

/// A made-up charge over six hours, that was off for a while.
fn history(id: u32, cx: &App) -> ChartData {
    let colours = palette(cx);
    let points = [
        (-6., 62.),
        (-5., 41.),
        (-4.2, 58.),
        (-3.4, 80.),
        (-2.6, 80.),
        (-2.6, 66.),
        (-1.4, 52.),
        (-0.6, 47.),
        (0., 38.),
    ];
    let bars = [
        (-6., -14.),
        (-5.5, -17.),
        (-4.5, 26.),
        (-4., 34.),
        (-3.5, 30.),
        (-2.5, -9.),
        (-2., -12.),
        (-1.5, -11.),
        (-1., -6.),
        (-0.5, -21.),
    ];
    let faded = |hue: Hue| gpui::Rgba {
        a: 0.62,
        ..hue.rgba()
    };
    ChartData {
        id,
        name: "How full it was".into(),
        value: "Between 38 and 80 %".into(),
        points: points.map(|(x, y)| (x, Some(y))).to_vec(),
        across: (-6., 0.),
        up: Some((0., 100.)),
        guides: vec![
            (100., "100%".into()),
            (50., SharedString::default()),
            (0., "0".into()),
        ],
        joined: Joined::Straight(colours.accent_over),
        margins: Some(Margins {
            left: 44.,
            top: 24.,
            right: 44.,
            foot: 38.,
            ahead: 94.,
        }),
        bars: Some(Bars {
            list: bars.map(|(x, flow)| (x, x + 0.5, flow)).to_vec(),
            most: 60.,
            inks: (faded(Hue::Sage), faded(Hue::Sand)),
            names: ("+60 W".into(), "−60".into()),
            share: 0.62,
        }),
        ticks: [(-5.5, "09:00"), (-4.5, ""), (-3.5, ""), (-1.5, "")]
            .map(|(at, name)| (at, name.into()))
            .to_vec(),
        present: Some(Present {
            name: "Now".into(),
            last: (0., 38.),
            ahead: Some(Ahead {
                end: (1.2, 0.),
                bends: Vec::new(),
                name: "15:42".into(),
                miles: vec![
                    mile((0.57, 20.), Sign::Low, Hue::Sand.rgba(), false),
                    mile((0.88, 10.), Sign::Critical, CRITICAL, false),
                    mile((1.07, 4.), Sign::Flake, Hue::Steel.rgba(), true),
                ],
            }),
        }),
        ..ChartData::default()
    }
}

fn mile(at: (f64, f64), sign: Sign, ink: gpui::Rgba, vain: bool) -> Mile {
    Mile {
        at,
        sign,
        ink,
        vain,
    }
}

/// A chart of what was and what comes: on one measure, and on two with somebody looking.
pub fn histories(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let one = history(1, cx);
    let far = history(2, cx);
    let present = far.present.clone().map(|present| Present {
        ahead: Some(Ahead {
            end: (9., 100.),
            bends: vec![(4., 80.), (6., 92.), (7.4, 97.)],
            name: "23:30".into(),
            miles: Vec::new(),
        }),
        ..present
    });
    let two = ChartData {
        name: "How full it was, and will be".into(),
        present,
        looked: Some(Looked {
            at: (-2.6, 66.),
            from: Some(80.),
        }),
        ..far
    };
    let ground = palette(cx).tile;
    let place = |data| {
        let place = div().flex_none().h(px(HIGH)).rounded(radius::CORNER);
        place.bg(ground).child(Chart::new(data, &none))
    };
    sheet(cx)
        .child(place(one))
        .child(place(two))
        .into_any_element()
}

fn level(charge: u32, row: f32, ink: gpui::Rgba) -> Level {
    Level {
        charge,
        row,
        ink,
        on: true,
        asked: false,
        editing: false,
    }
}

/// A battery with its levels: as they are, with the places where the hand takes one of them,
/// and while others are asked for.
pub fn levels(_: &mut Window, cx: &mut App) -> AnyElement {
    let colours = *palette(cx);
    let zone = |from, to, ink, share, dark| Zone {
        from,
        to,
        ink,
        share,
        dark,
    };
    let sand = Hue::Sand.rgba();
    let steel = Hue::Steel.rgba();
    let one = VesselData {
        name: "Battery".into(),
        value: "64%".into(),
        unit: UNIT,
        charge: 64,
        limits: vec![
            level(80, 42., Hue::Teal.rgba()),
            level(70, 88., Hue::Sage.rgba()),
        ],
        alarms: vec![
            level(22, 326., sand),
            Level {
                editing: true,
                ..level(10, 424., CRITICAL)
            },
            level(8, 524., steel),
        ],
        zones: vec![
            zone(10, 22, sand, 0.5, 0.42),
            zone(0, 10, CRITICAL, 0.6, 0.5),
            zone(0, 8, steel, 0.4, 0.75),
            zone(70, 80, Hue::Teal.rgba(), 0.28, 0.),
        ],
        stamps: vec![
            Stamp {
                sign: Sign::Scales,
                from: 10,
                to: 22,
                aside: 0.,
            },
            Stamp {
                sign: Sign::Flake,
                from: 0,
                to: 8,
                aside: 24.,
            },
        ],
        shut: Some(80),
        holds: Vec::new(),
    };
    let asked = |level: Level| Level {
        asked: true,
        ..level
    };
    let off = |level: Level| Level { on: false, ..level };
    // The second one as on a low screen.
    let two = VesselData {
        name: "Battery on a low screen".into(),
        value: "88%".into(),
        unit: unit_in(459.),
        charge: 88,
        limits: vec![
            asked(level(75, 42., Hue::Teal.rgba())),
            asked(level(60, 88., Hue::Sage.rgba())),
        ],
        alarms: vec![
            off(level(20, 326., sand)),
            off(level(20, 424., CRITICAL)),
            off(level(4, 524., steel)),
        ],
        shut: Some(90),
        holds: vec![90, 85],
        ..VesselData::default()
    };
    // The one that is in the hand. Nothing is seen of what lies over it.
    let high = 600.;
    let critical = grips(&[80, 70, 22, 10, 8], UNIT).swap_remove(3);
    let critical = GripsData {
        id: 1,
        name: "Critical level".into(),
        value: "10%".into(),
        asleep: None,
        editing: true,
        seat: Area {
            left: 208.,
            top: 406.,
            right: 268.,
            bottom: 442.,
        },
        places: critical,
    };
    let place = |vessel| {
        let place = div().relative().flex_1().h(px(high));
        let place = place.rounded(radius::CORNER).bg(colours.tile);
        place.child(Vessel::new(vessel))
    };
    let one = place(one).child(Grips::new(critical, &Reporter::none()));
    let both = div().flex().gap(px(12.)).child(one).child(place(two));
    sheet(cx).child(both).into_any_element()
}

/// Lines of time with handles on them, and small batteries.
pub fn lanes(_: &mut Window, cx: &mut App) -> AnyElement {
    const RULER: Ruler = Ruler {
        stops: &[(0, 0.), (30, 30.), (120, 56.), (720, 89.)],
        last: (10_080, 97.),
    };
    let colours = *palette(cx);
    let part = |sign, hue: Hue, share| (sign, mix(hue.rgba(), share, colours.card));
    let handle = |at, name: &'static str| Handle {
        at,
        name: name.into(),
        invalid: false,
        editing: false,
    };
    let both = Handles {
        ruler: RULER,
        parts: [
            part(Sign::Cup, Hue::Sage, 0.34),
            part(Sign::Moon, Hue::Lilac, 0.52),
            part(Sign::Flake, Hue::Teal, 0.48),
        ],
        first: handle(30, "30 min"),
        second: Some(Handle {
            editing: true,
            ..handle(120, "2 h")
        }),
        aside: None,
    };
    let near = Handles {
        first: Handle {
            invalid: true,
            ..handle(690, "11:30 h")
        },
        second: Some(handle(0, "Never")),
        ..both.clone()
    };
    let never = Handles {
        first: handle(0, "Never"),
        second: None,
        aside: Some(Aside {
            signs: vec![Sign::Laptop, Sign::Flake],
            text: "1:30 h".into(),
            invalid: false,
        }),
        ..both.clone()
    };
    let lane = |id, name: &'static str, value: &'static str, shown| LaneData {
        id,
        name: name.into(),
        value: value.into(),
        asleep: None,
        sign: Sign::Cell,
        shown,
    };
    let off = LaneData {
        asleep: Some(because!("Only the lid does it").into()),
        ..lane(
            4,
            "Off",
            "30 min, 2 h",
            Shown::Handles(Box::new(both.clone())),
        )
    };
    let same = LaneData {
        asleep: Some(because!("Same as on battery").into()),
        sign: Sign::Plug,
        ..lane(5, "The same", "30 min, 2 h", Shown::Empty(Sign::Linked))
    };
    let all = [
        lane(
            1,
            "On battery",
            "30 min, 2 h",
            Shown::Handles(Box::new(both)),
        ),
        lane(2, "Late", "11:30 h", Shown::Handles(Box::new(near))),
        lane(3, "Never", "Never", Shown::Handles(Box::new(never))),
        off,
        same,
    ];
    let none = Reporter::none();
    let cell = |percent, fill, charges, name: &'static str| {
        let cell = Cell {
            percent,
            fill,
            charges,
        };
        Piece::Named(cell.into(), name.into())
    };
    let pieces = vec![
        cell(64, Fill::Good, false, "64%"),
        Piece::Into,
        cell(18, Fill::Low, true, "18%"),
        cell(4, Fill::Critical, false, "4%"),
        cell(50, Fill::Quiet, false, "50%"),
        Piece::Named(Art::Hibernate.into(), "60 s".into()),
    ];
    let card = div().flex().flex_col().p(px(12.)).gap(px(4.));
    let card = card.rounded(radius::CORNER).bg(colours.card);
    sheet(cx)
        .child(card.children(all.map(|it| Lane::new(it, &none))))
        .child(Picture { pieces, big: false })
        .into_any_element()
}
