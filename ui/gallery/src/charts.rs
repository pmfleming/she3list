//! Scenes of the charts, and of the rows of a search that adds places.

use gpui::{
    AnyElement, App, IntoElement as _, ParentElement as _, ScrollHandle, Styled as _, Window, div,
    px,
};
use kit::button::ButtonData;
use kit::chart::{
    Chart, ChartData, Curve, Drawing, From, Letters, Mark, Paint, Pen, Scale, bands, low_high,
    trace, under,
};
use kit::list::{Item, List};
use kit::row::{Fact, RowData, There};
use kit::seam::Reporter;
use kit::status::Tone;
use kit::theme::palette;
use kit::tokens::{Hue, radius};
use kit::{Art, Sign};

use crate::scenes::sheet;

/// A made-up value that goes up and down over a day.
fn course(at: u32) -> f64 {
    let turn = f64::from(at) / 24. * std::f64::consts::TAU;
    55. + 32. * (turn - 2.).sin() + 9. * (turn * 3.).cos()
}

fn day(known: impl Fn(u32) -> bool) -> Vec<(f64, Option<f64>)> {
    let hours = 0..=24;
    hours
        .map(|it| (f64::from(it), known(it).then(|| course(it))))
        .collect()
}

fn chart(id: u32, cx: &App) -> ChartData {
    let colours = palette(cx);
    ChartData {
        id,
        name: format!("Something over a day, {id}").into(),
        value: "Between 18 and 90".into(),
        points: day(|_| true),
        across: (0., 24.),
        up: Some((0., 100.)),
        least: 1.,
        guides: vec![(0., "0".into()), (50., "50".into()), (100., "100 %".into())],
        below: (0..=4)
            .map(|it| (f64::from(it * 6), format!("{:02}:00", it * 6).into()))
            .collect(),
        colours: vec![(20., colours.selection), (0., Hue::Clay.rgba())],
        filled: true,
        told: Vec::new(),
        marker: Some(17.5),
        ..ChartData::default()
    }
}

/// The chart that is ready to use.
pub fn charts(_: &mut Window, cx: &mut App) -> AnyElement {
    let none = Reporter::none();
    let number = |at: u32| (f64::from(at), format!("{:.0}", course(at)).into());
    let whole = ChartData {
        told: vec![number(12), number(1), number(13)],
        ..chart(1, cx)
    };
    let gaps = ChartData {
        points: day(|it| !(7..=9).contains(&it) && it < 20),
        marker: None,
        ..chart(2, cx)
    };
    let line = ChartData {
        filled: false,
        up: None,
        least: 40.,
        guides: Vec::new(),
        told: vec![number(12), number(1)],
        ..chart(3, cx)
    };
    let nothing = ChartData {
        points: day(|_| false),
        ..chart(4, cx)
    };
    let place = |data, height| {
        let ground = palette(cx).tile;
        let place = div().flex_none().h(px(height)).rounded(radius::CORNER);
        place.bg(ground).child(Chart::new(data, &none))
    };
    sheet(cx)
        .child(place(whole, 200.))
        .child(place(gaps, 170.))
        .child(place(line, 130.))
        .child(place(nothing, 90.))
        .into_any_element()
}

/// The marks a picture is made of, one kind beside the other.
pub fn marks(_: &mut Window, cx: &mut App) -> AnyElement {
    let colours = *palette(cx);
    let (one, two, three) = (Hue::Steel.rgba(), Hue::Sand.rgba(), Hue::Clay.rgba());
    let mut marks = Vec::new();
    // A line between points, and the points.
    let points: Vec<_> = [10., 14., 13., 40., 41., 20., 22.]
        .into_iter()
        .enumerate()
        .map(|(x, y)| (x as f64, y))
        .collect();
    let along = Scale::new((0., 6.), (20., 260.));
    let up = Scale::new((0., 50.), (130., 20.));
    let curve = Curve::new(points.clone()).expect("points that go on");
    let line = trace(&curve, &along, &up, (20., 260.));
    let steps = bands(&up, &[(35., three), (15., two), (0., one)]);
    marks.push(Mark::Fill(under(&line, 130.), steps));
    marks.push(Mark::Line(line, Pen::new(2., colours.ink_soft)));
    for (x, y) in &points {
        let spot = (along.at(*x), up.at(*y));
        marks.push(Mark::Disc(spot, 4., colours.ink));
    }
    // Bars from a low to a high value, all on one measure.
    let up = Scale::new((-10., 30.), (130., 20.));
    let days = [(-6., 2.), (0., 12.), (8., 21.), (12., 29.), (15., 15.)];
    for (at, (low, high)) in days.into_iter().enumerate() {
        let paint = bands(&up, &[(20., three), (5., two), (-10., one)]);
        let ends = (up.at(low), up.at(high));
        marks.push(low_high(300. + at as f32 * 34., 10., ends, paint));
    }
    // Kinds of lines.
    let pens = [
        Pen::new(2.5, colours.ink),
        Pen::dots(2., 7., colours.ink_faint),
        Pen::dashes(4., (30., 12.), one),
    ];
    for (at, pen) in pens.into_iter().enumerate() {
        let y = 160. + at as f32 * 16.;
        marks.push(Mark::Line(vec![(20., y), (260., y)], pen));
    }
    let drops = (0..12).map(|n| (300. + n as f32 * 14., 160. + (n % 3) as f32 * 14.));
    let drops = drops.map(|(x, y)| ((x + 2., y), (x - 1.6, y + 10.)));
    marks.push(Mark::Strokes(drops.collect(), Pen::new(3., one)));
    // Circles, boxes, words, signs.
    marks.push(Mark::Circle((40., 236.), 12., Pen::new(3., colours.accent)));
    marks.push(Mark::Circle(
        (80., 236.),
        12.,
        Pen::dashes(2., (4., 4.), two),
    ));
    let frame = [110., 216., 60., 40.];
    marks.push(Mark::Box(frame, 14., Paint::Flat(colours.control)));
    marks.push(Mark::Frame(frame, 14., Pen::new(2., two)));
    marks.push(Mark::Sign(Sign::Clock, (190., 224.), 24., colours.ink));
    marks.push(Mark::Art(Art::Sun, (226., 220.), 32.));
    let word = |x, from, text: &'static str| Mark::Words {
        at: (x, 241.),
        from,
        text: text.into(),
        letters: Letters::new(15., 500.),
        ink: colours.ink_soft,
    };
    marks.push(Mark::Line(
        vec![(380., 222.), (380., 250.)],
        Pen::new(1., colours.outline),
    ));
    marks.push(word(374., From::End, "to here"));
    marks.push(word(386., From::Start, "from here"));
    marks.push(Mark::Words {
        at: (20., 350.),
        from: From::Start,
        text: "12:47".into(),
        letters: Letters::large(100.),
        ink: colours.ink,
    });
    sheet(cx).child(Drawing::new(marks)).into_any_element()
}

/// The rows of a search that finds places here and elsewhere.
pub fn picker(_: &mut Window, cx: &mut App) -> AnyElement {
    type Air = Option<(Art, &'static str, &'static str)>;
    let there = |air: Air, time: &'static str, day: &'static str| {
        Fact::There(There {
            sky: air.map_or("", |it| it.1).into(),
            air: air.map(|(sky, _, warm)| (sky, warm.into())),
            ink: None,
            time: time.into(),
            day: day.into(),
        })
    };
    let place = |id, sign: Sign, hue, name: &'static str, fact| RowData {
        fact,
        ..RowData::new(id, sign, hue, name)
    };
    let rain = Some((Art::SkyRainDay, "Rain", "17°"));
    let night = Some((Art::SkyClearNight, "Clear", "−3°"));
    let unknown = Some((Art::SkyUnknown, "Not known", "–"));
    let saved = [
        place(1, Sign::Target, Hue::Teal, "Here", there(rain, "14:20", "")),
        RowData {
            ring: Some(("Being asked for".into(), Tone::Busy)),
            ..place(
                2,
                Sign::Home,
                Hue::Sand,
                "Asked for",
                there(night, "23:20", ""),
            )
        },
        RowData {
            ring: Some(("Only here for now".into(), Tone::Plain)),
            ..place(
                3,
                Sign::Map,
                Hue::Steel,
                "Not saved",
                there(unknown, "03:20", "+1"),
            )
        },
        RowData {
            ring: Some(("Perhaps here".into(), Tone::Warn)),
            note: "Region, Country".into(),
            ..place(4, Sign::Map, Hue::Steel, "Unsure", there(rain, "–", ""))
        },
    ];
    let found = [(5, "Found"), (6, "A long name that was found")].map(|(id, name)| RowData {
        adds: Some(ButtonData::new(
            100 + id,
            Sign::Plus,
            format!("Save {name}"),
        )),
        note: "Region, Country".into(),
        ..place(id, Sign::Plus, Hue::Steel, name, there(None, "22:20", "−1"))
    });
    let mut items: Vec<_> = saved.into_iter().map(Item::Row).collect();
    items.push(Item::Heading("Not saved".into(), Some("2".into())));
    items.extend(found.into_iter().map(Item::Row));
    items.push(Item::Looking("Looking further".into()));
    items.extend((0..3).map(Item::Bones));
    let list = List::new(items, &ScrollHandle::new(), &Reporter::none());
    let list = list.chosen(Some(5), false);
    sheet(cx).p_0().child(list).into_any_element()
}
