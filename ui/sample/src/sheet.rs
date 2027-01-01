//! The frame explained on one page, in its own parts. Nothing on it can be pressed.

use frame::words::Words;
use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, Rgba, SharedString, Styled as _, div, px,
    relative,
};
use kit::because;
use kit::button::{Button, ButtonData, Place};
use kit::chip::Chip;
use kit::row::wave;
use kit::seam::{Part, Reporter};
use kit::sheet::{Sheet, SheetCard, said};
use kit::status::Tone;
use kit::switch::{Position, Switch, SwitchData};
use kit::theme::{TextStyled as _, mix, palette};
use kit::tokens::{self, Hue, radius, size, space, text};
use kit::{Art, Sign, art, sign};

/// Something with a word under it.
fn cell(words: &Words, thing: impl IntoElement, name: &str, cx: &App) -> gpui::Div {
    let ink = palette(cx).ink_soft;
    div()
        .flex()
        .flex_col()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .child(thing)
        .child(
            div()
                .text(tokens::TextSpec {
                    size: px(12.),
                    line: px(16.),
                    ..text::STATUS
                })
                .text_color(ink)
                .child(words.show(name)),
        )
}

fn line(gap: f32) -> gpui::Div {
    div().flex().items_center().gap(px(gap))
}

fn dot(colour: impl Into<Rgba>) -> gpui::Div {
    div().size(px(34.)).rounded_full().bg(colour.into())
}

/// Most of them show no name.
fn button(
    words: &Words,
    id: u32,
    name: &str,
    sign: Sign,
    key: &'static str,
    place: Place,
) -> (ButtonData, Place) {
    (ButtonData::new(id, sign, words.show(name)).key(key), place)
}

fn draw((data, place): (ButtonData, Place)) -> Button {
    Button::new(data, place, &Reporter::none())
}

fn switch(words: &Words, id: u32, name: &str, on: bool, key: Option<&'static str>) -> Switch {
    let data = SwitchData {
        part: Part::Command(id),
        name: words.show(name),
        position: if on { Position::On } else { Position::Off },
        asleep: None,
        key: key.map(SharedString::from),
        sign: None,
        lit: false,
    };
    Switch::new(data, &Reporter::none())
}

pub(crate) fn sheet(words: &Words, cx: &App) -> impl IntoElement + use<> {
    let card = |mark: &'static str, title: &str, content, said: Option<&str>| {
        SheetCard {
            mark: Some(mark.into()),
            title: words.show(title),
            content,
            text: said.map(|said| words.show(said)),
        }
        .into_any_element()
    };
    let left = vec![
        card(
            "1",
            "Over the list one line, all deeds on the page",
            top(words, cx),
            None,
        ),
        card(
            "2",
            "The one corner: 24",
            shapes(words, cx),
            Some(
                "Up to a height of 48 it makes pills and circles, and boxes beyond. What is \
                 round acts, what is a box holds. Nothing has another corner, but for what is \
                 being pressed: that has 10 meanwhile.",
            ),
        ),
        card(
            "5",
            "Lively, but nothing moves away",
            lively(words, cx),
            Some(
                "Each page has one loud thing, and that is what Enter does. Names are wide \
                 and heavy, figures are large. What is chosen is filled and has a mark; what \
                 is edited has a ring around it.",
            ),
        ),
    ];
    let right = vec![
        card(
            "3",
            "What the colours are for",
            colours(words, cx),
            Some(
                "Every panel has one soft hue for its gauges, and every kind of thing has one \
                 for its tile. Buttons, switches, marks and keys never have a hue: they are \
                 the same all over.",
            ),
        ),
        card(
            "4",
            "The line below: words, in one size",
            bars(words, cx),
            None,
        ),
        card(
            "+",
            "Every key is printed, and Alt lights it",
            keys(words, cx),
            Some(
                "A key has the colour of its button and fades with it. Ctrl Tab stands once, \
                 behind the tabs. Point at a button for its name.",
            ),
        ),
    ];
    Sheet {
        title: words.show("One corner, one colour, one line"),
        columns: vec![left, right],
    }
}

const SEATS: &str = "The search, the switch and the settings: nothing else is over a list. \
    Then the seats: idle, held, drops, asleep, pressed. They have a sign and a key and no word, \
    for the word comes when they are pointed at. What Enter does wears its sign.";

fn top(words: &Words, cx: &App) -> Vec<AnyElement> {
    let colours = palette(cx);
    let search = div()
        .flex()
        .flex_1()
        .items_center()
        .h(size::SEARCH)
        .pl(px(16.))
        .pr(space::ITEM)
        .gap(px(11.))
        .rounded_full()
        .bg(colours.control)
        .child(sign(Sign::Search, size::SIGN_BUTTON, colours.ink_strong))
        .child(
            div()
                .flex_1()
                .text(text::SEARCH)
                .text_color(colours.ink_faint)
                .child(words.show("Find a thing here")),
        )
        .child(draw(button(
            words,
            1,
            "Look around",
            Sign::Near,
            "F5",
            Place::Search,
        )));
    let first = line(10.)
        .mx(px(-4.))
        .mt(px(2.))
        .pr(px(41.))
        .child(search)
        .child(switch(words, 2, "The radio", true, Some("W")))
        .child(draw(button(
            words,
            3,
            "Settings",
            Sign::Gear,
            "Alt ↵",
            Place::Head,
        )));
    let mut held = button(words, 5, "Held", Sign::Mic, "I", Place::Seat);
    held.0.on = Some(true);
    let mut drops = button(words, 6, "Drops", Sign::Trash, "D", Place::Seat);
    drops.0.danger = true;
    let mut asleep = button(words, 7, "Asleep", Sign::Ban, "B", Place::Seat);
    asleep.0.asleep = Some(words.because(because!("It is not near by"), []));
    let pressed = line(4.)
        .justify_center()
        .w(size::SEAT_WIDTH)
        .h(size::SEAT_HEIGHT)
        .rounded(radius::PRESSED)
        .bg(colours.control)
        .child(sign(Sign::Pin, size::SIGN_BUTTON, colours.ink))
        .child(Chip::new("P", colours.ink));
    let second = line(4.)
        .children(
            [
                button(words, 4, "Idle", Sign::Vol, "O", Place::Seat),
                held,
                drops,
                asleep,
            ]
            .map(draw),
        )
        .child(pressed)
        .child(div().flex_1())
        .child(
            div()
                .mr(px(8.))
                .child(draw(button(words, 8, "Join", Sign::Bt, "C", Place::Main)).enter(true)),
        );
    let row = line(11.)
        .h(px(52.))
        .px(space::ROW_GAP)
        .rounded(radius::CORNER)
        .bg(colours.chosen)
        .child(art(Art::Term, px(30.)))
        .child(
            div()
                .flex_1()
                .text(text::TEXT)
                .text_size(px(15.))
                .child(words.show("Up to two deeds on a row")),
        )
        .child(draw(button(words, 9, "Pin", Sign::Pin, "P", Place::Flat)))
        .child(draw(button(
            words,
            10,
            "Away",
            Sign::Cross,
            "Del",
            Place::Flat,
        )));
    vec![
        first.into_any_element(),
        second.into_any_element(),
        said(words.show(SEATS), cx).into_any_element(),
        row.into_any_element(),
    ]
}

fn shapes(words: &Words, cx: &App) -> Vec<AnyElement> {
    let ground = palette(cx).control;
    let shape = |width: f32, height: f32, name| {
        let shape = div()
            .w(px(width))
            .h(px(height))
            .rounded(radius::CORNER)
            .bg(ground);
        cell(words, shape, name, cx)
    };
    let shapes = div().flex().items_end().gap(px(10.)).children([
        shape(84., 64., "a card, a row"),
        shape(84., 52., "main 52"),
        shape(56., 44., "seat 44"),
        shape(64., 40., "field 40"),
        shape(52., 32., "switch"),
        shape(22., 22., "tick"),
        shape(18., 18., "key"),
    ]);
    vec![shapes.into_any_element()]
}

fn lively(words: &Words, cx: &App) -> Vec<AnyElement> {
    let colours = palette(cx);
    let share = div()
        .w(px(120.))
        .h(size::PROGRESS)
        .rounded_full()
        .bg(colours.track)
        .child(
            div()
                .h_full()
                .w(relative(0.62))
                .rounded_full()
                .bg(colours.accent),
        );
    let things = line(16.).children([
        cell(
            words,
            div().w(px(120.)).child(wave(77, colours.accent)),
            "at work: a wave",
            cx,
        ),
        cell(words, share, "so far: a line", cx),
        cell(
            words,
            switch(words, 21, "Switched on", true, None),
            "on: a large knob",
            cx,
        ),
        cell(
            words,
            switch(words, 22, "Switched off", false, None),
            "off",
            cx,
        ),
    ]);
    vec![things.into_any_element()]
}

fn colours(words: &Words, cx: &App) -> Vec<AnyElement> {
    let colours = palette(cx);
    let shown = |colour: Rgba, name| cell(words, dot(colour), name, cx);
    let first = line(10.)
        .child(shown(colours.accent, "acts · is set"))
        .child(shown(colours.chosen, "where you are"))
        .child(shown(colours.control, "a control"))
        .child(div().w(px(14.)))
        .child(shown(colours.ok, "in use"))
        .child(shown(colours.warn, "waits"))
        .child(shown(colours.error, "broken"));
    let hues = [
        (Hue::Sage, "The radio"),
        (Hue::Teal, "sea"),
        (Hue::Steel, "iron"),
        (Hue::Lilac, "herb"),
        (Hue::Rose, "dusk"),
        (Hue::Clay, "brick"),
        (Hue::Sand, "Vents"),
    ];
    let second = line(10.).children(hues.map(|(hue, name)| shown(hue.rgba(), name)));
    vec![first.into_any_element(), second.into_any_element()]
}

/// The line below a list, in each of its moods.
fn bars(words: &Words, cx: &App) -> Vec<AnyElement> {
    let colours = palette(cx);
    let say = |text: &str| words.show(text);
    let bar = |when: &str, says: &str, tone: Tone, keys: &[(&str, &str)], enter: Option<&str>| {
        let ink = match tone {
            Tone::Error => colours.error_soft,
            Tone::Warn => colours.warn,
            _ => colours.ink,
        };
        let key = |name: SharedString, does: SharedString, ink: Rgba| {
            line(5.)
                .flex_none()
                .child(
                    div()
                        .font_weight(gpui::FontWeight(650.))
                        .text_color(colours.ink)
                        .child(name),
                )
                .children((!does.is_empty()).then(|| div().text_color(ink).child(does)))
        };
        line(14.)
            .relative()
            .h(px(38.))
            .mx(-space::PAGE)
            .pl(space::ROW_GAP)
            .pr(px(10.))
            .border_t_1()
            .border_color(colours.hairline)
            .text(text::STATUS)
            .children((tone == Tone::Warn).then(|| {
                div()
                    .absolute()
                    .left_0()
                    .top(px(-1.))
                    .bottom_0()
                    .w(relative(0.7))
                    .border_t_2()
                    .border_color(colours.warn)
                    .bg(mix(colours.warn, tokens::mix::BAR_DRAIN, colours.card))
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(68.))
                    .text_size(px(12.))
                    .text_color(colours.ink_faint)
                    .child(say(when)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(ink)
                    .child(say(says)),
            )
            .children(
                keys.iter()
                    .map(|(name, does)| key(say(name), say(does), colours.ink_soft)),
            )
            .children(enter.map(|does| key("Enter".into(), say(does), colours.accent_over)))
            .into_any_element()
    };
    let edits = [("← →", ""), ("Enter", "save"), ("Esc", "drop")];
    let failed = [("Alt R", "retry"), ("Alt Z", "drop")];
    let all = vec![
        bar(
            "resting",
            "Known · Left 64% · Right 58%",
            Tone::Plain,
            &[],
            Some("Join"),
        ),
        bar(
            "a field",
            "It sounds while you move it",
            Tone::Plain,
            &edits,
            None,
        ),
        bar("broken", "Manner not saved", Tone::Error, &failed, None),
        bar(
            "asking",
            "Moss must be met again before it can join",
            Tone::Plain,
            &[],
            None,
        ),
        bar(
            "a trial",
            "Goes back to Free in 12 s",
            Tone::Warn,
            &[],
            None,
        ),
        bar(
            "service",
            "The radio stopped at 10:20",
            Tone::Error,
            &[],
            Some("Start"),
        ),
    ];
    let all = div().flex().flex_col().mb(-space::GAP).children(all);
    vec![all.into_any_element()]
}

fn keys(words: &Words, cx: &App) -> Vec<AnyElement> {
    let colours = palette(cx);
    let chip = |key: &'static str| Chip::new(key, colours.ink_soft);
    let tip = line(10.)
        .h(px(28.))
        .px(space::GAP)
        .rounded(px(12.))
        .bg(colours.tip)
        .text(text::TIP)
        .text_color(colours.on_tip)
        .child(words.show("Drop Moss"))
        .child(div().opacity(0.7).child("Alt D"));
    let keys = line(14.)
        .child(chip("D"))
        .child(chip("D").lit(true))
        .child(chip("Ctrl Tab"))
        .child(chip("F5"))
        .child(tip);
    vec![keys.into_any_element()]
}
