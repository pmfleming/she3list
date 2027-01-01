//! Lines of a page that cannot be set: something to read, a message, a note.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};

use crate::chip::Chip;
use crate::choice::ring;
use crate::declare::{Component, Declared, Described, Kind, State};
use crate::icons::{Sign, sign};
use crate::reason::Reason;
use crate::row::tone_colour;
use crate::status::Tone;
use crate::theme::{TextStyled as _, palette};
use crate::tip::says_why;
use crate::tokens::{radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[
    Declared::of::<ClockLine>,
    Declared::of::<KeysLine>,
    Declared::of::<KnownLine>,
    Declared::of::<LogLine>,
    Declared::of::<Note>,
    Declared::of::<ReadLine>,
];

/// A name and what it is, to be read.
#[derive(IntoElement)]
pub struct ReadLine {
    /// Its sign.
    pub sign: Sign,
    /// Its name.
    pub name: SharedString,
    /// What it is.
    pub value: SharedString,
    /// How wide the name's place is, [`size::FIELD_NAME`] beside fields.
    pub name_width: Pixels,
    /// Why it can only be read, if it stands among things that can be set. A lock says so.
    pub locked: Option<Reason>,
    /// Something at the right end, such as a button that copies it.
    pub end: Option<AnyElement>,
}

impl Component for ReadLine {
    type Data = Self;
    const PURPOSE: &'static str = "A name and what it is, to be read.";
    const SCENES: &'static [&'static str] = &["lines"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Words {
            name: Some(data.name.clone()),
            text: data.value.clone(),
        })
        .locked(data.locked.clone())
    }
}

impl RenderOnce for ReadLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        // Two lines on a page can have the same name.
        let id = SharedString::from(format!("read-{}-{}", self.name, self.value));
        let line = said.put_plain(
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .w_full()
                .min_h(size::FIELD)
                .gap(space::GAP)
                .text(text::TEXT)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .w(size::SEAT_MARK)
                        .child(sign(self.sign, size::SIGN, colours.ink_soft)),
                )
                .child(
                    div()
                        .flex_none()
                        .w(self.name_width)
                        .truncate()
                        .child(self.name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(colours.ink_strong)
                        .child(self.value),
                )
                .children(
                    self.locked
                        .is_some()
                        .then(|| sign(Sign::Lock, size::SIGN_SMALL, colours.ink_soft)),
                )
                .children(self.end),
        );
        says_why(line, said.locked.as_ref())
    }
}

/// A message of the past.
#[derive(IntoElement)]
pub struct LogLine {
    /// What it is about.
    pub sign: Sign,
    /// How it sounds.
    pub tone: Tone,
    /// When it was.
    pub time: SharedString,
    /// What happened.
    pub text: SharedString,
}

impl Component for LogLine {
    type Data = Self;
    const PURPOSE: &'static str = "A message of the past.";
    const SCENES: &'static [&'static str] = &["lines"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Words {
            name: None,
            text: format!("{}, {}", data.time, data.text).into(),
        })
        .is(State::Failed, data.tone == Tone::Error)
    }
}

impl RenderOnce for LogLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        let ink = match self.tone {
            Tone::Error => colours.error,
            tone => tone_colour(tone, colours),
        };
        said.put_plain(
            div()
                .flex()
                .flex_none()
                .items_center()
                .w_full()
                .h(size::SEAT_HEIGHT)
                .gap(space::GAP)
                .text(text::TEXT)
                .child(div().flex().flex_none().w(size::SEAT_MARK).child(sign(
                    self.sign,
                    size::SIGN,
                    ink,
                )))
                .child(
                    div()
                        .flex_none()
                        .w(px(44.))
                        .text_color(colours.ink_soft)
                        .child(self.time),
                )
                .child(div().flex_1().min_w_0().truncate().child(self.text)),
        )
    }
}

/// The box of a text of several lines. The editor for it comes with the first
/// panel that needs one; until then a line of text can stand in here.
#[derive(IntoElement)]
pub struct Note {
    /// The text, or what edits it.
    pub content: AnyElement,
    /// It is being edited.
    pub editing: bool,
}

impl Component for Note {
    type Data = Self;
    const PURPOSE: &'static str = "The box of a text of several lines.";
    const SCENES: &'static [&'static str] = &["lines"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Holder).is(State::Editing, data.editing)
    }
}

impl RenderOnce for Note {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        said.put_plain(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .mt(px(3.))
                .mb(px(6.))
                .min_h(px(62.))
                .px(px(17.))
                .py(px(11.))
                .rounded(radius::CORNER)
                .bg(colours.control)
                .text(text::STATUS)
                .line_height(px(18.))
                .child(self.content)
                .children(ring(self.editing, radius::CORNER, colours.accent_over)),
        )
    }
}

/// Something that is known of a thing: a sign and a few words.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    /// What kind of thing it is.
    pub sign: Sign,
    /// The words.
    pub text: SharedString,
    /// It is never cut. The others share what is left.
    pub keeps: bool,
}

/// What is known of a thing, side by side on one line.
#[derive(IntoElement)]
pub struct KnownLine(pub Vec<Known>);

impl Component for KnownLine {
    type Data = Self;
    const PURPOSE: &'static str = "What is known of a thing, side by side on one line.";
    const SCENES: &'static [&'static str] = &["clocks"];

    fn describe(data: &Self) -> Described {
        let words: Vec<_> = data.0.iter().map(|it| it.text.as_ref()).collect();
        Described::new(Kind::Words {
            name: None,
            text: words.join(", ").into(),
        })
    }
}

impl RenderOnce for KnownLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        let parts = self.0.into_iter().map(|known| {
            let part = div()
                .flex()
                .items_center()
                .gap(px(9.))
                .child(sign(known.sign, size::SIGN, colours.ink_faint))
                .child(div().min_w_0().truncate().child(known.text));
            if known.keeps {
                part.flex_none()
            } else {
                part.flex_initial().min_w(px(64.))
            }
        });
        said.put_plain(
            div()
                .flex()
                .flex_none()
                .w_full()
                .mt(px(10.))
                .h(px(24.))
                .gap(px(22.))
                .text(text::NAMES)
                .text_color(colours.ink)
                .children(parts),
        )
    }
}

/// How large figures stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Figures {
    /// They move on.
    Moving,
    /// They stand still.
    #[default]
    Still,
    /// Nobody knows them.
    Unknown,
    /// They are being chosen.
    Aimed,
    /// They were asked for.
    Asked,
}

/// A time in large figures, a few words beside it, and buttons at the end.
#[derive(IntoElement)]
pub struct ClockLine {
    /// The time.
    pub time: SharedString,
    /// See [`Figures`].
    pub figures: Figures,
    /// The words. May be empty.
    pub note: SharedString,
    /// The buttons.
    pub buttons: Vec<AnyElement>,
}

impl Component for ClockLine {
    type Data = Self;
    const PURPOSE: &'static str =
        "A time in large figures, a few words beside it, and buttons at the end.";
    const SCENES: &'static [&'static str] = &["clocks"];

    fn describe(data: &Self) -> Described {
        Described::new(Kind::Words {
            name: None,
            text: if data.note.is_empty() {
                data.time.clone()
            } else {
                format!("{}, {}", data.time, data.note).into()
            },
        })
        .is(State::Editing, data.figures == Figures::Aimed)
    }
}

impl RenderOnce for ClockLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        let ink = match self.figures {
            Figures::Moving => colours.ink,
            Figures::Still => colours.ink_soft,
            Figures::Unknown => colours.ink_faint,
            Figures::Aimed => colours.accent_over,
            Figures::Asked => colours.selection,
        };
        let spec = match self.figures {
            Figures::Unknown => text::FIGURES_NONE,
            _ => text::FIGURES,
        };
        said.put_plain(
            div()
                .flex()
                .flex_none()
                .items_center()
                .w_full()
                .mt(px(7.))
                .mb(px(10.))
                .h(text::FIGURES.line)
                .gap(space::GAP)
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| format!("figures-{}", self.time))
                        .text(spec)
                        .text_color(ink)
                        .whitespace_nowrap()
                        .child(self.time),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_end()
                        .text(text::TEXT)
                        .text_color(colours.ink_soft)
                        .child(self.note),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .mr(px(-4.))
                        .gap(space::ITEM)
                        .children(self.buttons),
                ),
        )
    }
}

/// A part of a line that tells what keys do.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyPart {
    /// A key.
    Key(SharedString),
    /// What it does, and why it cannot now.
    Does(Sign, Option<Reason>),
}

/// A name, and keys with the signs of what they do.
#[derive(IntoElement)]
pub struct KeysLine {
    /// Its sign.
    pub sign: Sign,
    /// Its name.
    pub name: SharedString,
    /// The keys.
    pub parts: Vec<KeyPart>,
}

impl Component for KeysLine {
    type Data = Self;
    const PURPOSE: &'static str = "A name, and keys with the signs of what they do.";
    const SCENES: &'static [&'static str] = &["clocks"];

    fn describe(data: &Self) -> Described {
        let mut keys: Vec<&str> = Vec::new();
        // What a key does has no name here, only a sign. It is called after the key.
        let mut asleep = Vec::new();
        for part in &data.parts {
            match part {
                KeyPart::Key(key) => keys.push(key),
                KeyPart::Does(_, None) => {}
                KeyPart::Does(_, Some(why)) => {
                    let kind = Kind::Words {
                        name: keys.last().map(|key| (*key).to_owned().into()),
                        text: SharedString::default(),
                    };
                    asleep.push(Described::new(kind).asleep(Some(why.clone())));
                }
            }
        }
        Described::new(Kind::Words {
            name: Some(data.name.clone()),
            text: keys.join(", ").into(),
        })
        .with(asleep)
    }
}

impl RenderOnce for KeysLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = Self::said(&self);
        let colours = palette(cx);
        let parts = self.parts.into_iter().map(|part| match part {
            KeyPart::Key(key) => Chip::new(key, colours.ink_soft).into_any_element(),
            KeyPart::Does(name, asleep) => div()
                .mr(px(9.))
                .opacity(if asleep.is_none() { 1. } else { 0.3 })
                .child(sign(name, px(18.), colours.ink))
                .into_any_element(),
        });
        said.put_plain(
            div()
                .flex()
                .flex_none()
                .items_center()
                .w_full()
                .min_h(size::FIELD)
                .gap(space::GAP)
                .text(text::TEXT)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_center()
                        .w(size::SEAT_MARK)
                        .child(sign(self.sign, size::SIGN, colours.ink_soft)),
                )
                .child(div().flex_1().min_w_0().truncate().child(self.name))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .mr(space::GAP)
                        .gap(space::SMALL)
                        .children(parts),
                ),
        )
    }
}
