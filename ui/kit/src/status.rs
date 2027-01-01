//! The status line: what just happened, what Enter does, which keys help.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, Rgba,
    SharedString, Styled as _, Window, div, px, relative,
};

use crate::declare::{Component, Declared, Described, Kind};
use crate::reason::Reason;
use crate::theme::{TextStyled as _, measure, mix, palette};
use crate::tip::says_why;
use crate::tokens::{self, TextSpec, radius, size, space, text};

/// The components of this file.
pub(crate) const COMPONENTS: &[fn() -> Declared] = &[Declared::of::<Status>];

/// The room between the parts of the line.
const GAP: Pixels = space::ROW_GAP;
/// The room between a key and what it does.
const KEY_GAP: Pixels = px(5.);
/// The right edge.
const EDGE: Pixels = px(15.);

/// How the line sounds. The same tones as `kit-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    /// Nothing special.
    #[default]
    Plain,
    /// It worked.
    Ok,
    /// It waits, or needs a second look.
    Warn,
    /// It failed.
    Error,
    /// It is still at work.
    Busy,
    /// Why something cannot be done.
    Why,
}

/// What Enter does now.
#[derive(Debug, Clone, PartialEq)]
pub struct Enter {
    /// That, in a word or two.
    pub name: SharedString,
    /// Why it does nothing now.
    pub asleep: Option<Reason>,
}

/// The data of a status line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StatusData {
    /// The sentence, or as much of it as fits.
    pub text: SharedString,
    /// All of it, for assistive technology, when `text` is only a part.
    pub whole: Option<SharedString>,
    /// So many bytes at its beginning stand out.
    pub strong: usize,
    /// The size of its letters and how wide they are, in percent, when the usual
    /// ones do not fit. See [`sentence_fits`].
    pub fit: Option<(TextSpec, u32)>,
    /// Its tone.
    pub tone: Tone,
    /// See [`Enter`].
    pub enter: Option<Enter>,
    /// Other keys and what they do.
    pub hints: Vec<(SharedString, SharedString)>,
    /// The share of a countdown that is left, 0 to 1.
    pub share: Option<f32>,
    /// The words of a warning are amber too, not only their ground.
    pub amber: bool,
}

/// How wide a key is with what it does.
fn key_width(key: &str, does: &str, spec: TextSpec, window: &Window) -> Pixels {
    let bold = TextSpec {
        weight: text::HINT_KEY.weight,
        ..spec
    };
    let does = match does {
        "" => px(0.),
        does => KEY_GAP + measure(does, spec, 100, window),
    };
    measure(key, bold, 100, window) + does
}

/// Whether `words` stand whole in the status line of a panel `width` wide, beside
/// the keys of `data`, in these letters.
pub fn sentence_fits(
    words: &str,
    (spec, stretch): (TextSpec, u32),
    data: &StatusData,
    width: Pixels,
    window: &Window,
) -> bool {
    let hints = (data.hints.iter()).map(|(key, does)| key_width(key, does, text::HINT, window));
    let enter = (data.enter.iter()).map(|it| key_width("Enter", &it.name, text::STATUS, window));
    let keys: Pixels = hints
        .chain(enter)
        .fold(px(0.), |all, width| all + GAP + width);
    // The line around the panel, one on each side.
    let room = width - px(2.) - space::PAGE - EDGE - keys;
    measure(words, spec, stretch, window) <= room
}

/// What just happened, what Enter does, and which keys help. Draws a [`StatusData`].
#[derive(IntoElement)]
pub struct Status {
    data: StatusData,
    rounded_right: bool,
}

impl Status {
    /// A status line.
    pub fn new(data: StatusData) -> Self {
        Self {
            data,
            rounded_right: false,
        }
    }

    /// Rounds the lower right corner too, when no page stands beside the list.
    /// GPUI clips to rectangles only, so the window's corner must be drawn here.
    #[must_use]
    pub fn rounded_right(mut self, rounded: bool) -> Self {
        self.rounded_right = rounded;
        self
    }
}

impl Component for Status {
    type Data = StatusData;
    const PURPOSE: &'static str = "What just happened, what Enter does, and which keys help.";
    const SCENES: &'static [&'static str] = &["status"];

    fn describe(data: &StatusData) -> Described {
        // Its name is that of a sign on the keyboard, and what it does comes from the panel.
        let enter = data.enter.iter().map(|enter| {
            let kind = Kind::Key {
                name: format!("Enter: {}", enter.name).into(),
            };
            Described::new(kind).asleep(enter.asleep.clone())
        });
        let kind = Kind::Status {
            text: data.whole.clone().unwrap_or_else(|| data.text.clone()),
            tone: data.tone,
        };
        Described::new(kind).with(enter)
    }
}

impl RenderOnce for Status {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = palette(cx);
        let said = Self::said(&self.data);
        let data = self.data;
        let opaque = Rgba {
            a: 1.,
            ..colours.card
        };
        let (ground, ink) = match data.tone {
            Tone::Error => (
                mix(colours.error, tokens::mix::BAR_ERROR, opaque),
                colours.error_soft,
            ),
            Tone::Warn => (
                mix(colours.warn, tokens::mix::BAR_WARN, opaque),
                // Amber words belong to a countdown, unless a panel asks for them.
                if data.share.is_some() || data.amber {
                    colours.warn
                } else {
                    colours.ink_soft
                },
            ),
            Tone::Busy => (colours.card, colours.accent_over),
            Tone::Ok => (colours.card, colours.ok),
            Tone::Plain | Tone::Why => (colours.card, colours.ink_soft),
        };
        // One less than the window's corner: the line around it is outside.
        let corner = radius::CORNER - px(1.);
        let right = if self.rounded_right { corner } else { px(0.) };
        let key = |key: SharedString, does: SharedString, ink: Rgba, spec| {
            div()
                .flex()
                .flex_none()
                .gap(KEY_GAP)
                .text(spec)
                .child(
                    div()
                        .text_color(colours.ink)
                        .font_weight(gpui::FontWeight(text::HINT_KEY.weight))
                        .child(key),
                )
                .children((!does.is_empty()).then(|| div().text_color(ink).child(does)))
        };
        let (spec, stretch) = data.fit.unwrap_or((text::STATUS, 100));
        let strong = data.text.get(..data.strong).unwrap_or_default().to_owned();
        let rest = data.text.get(strong.len()..).unwrap_or_default().to_owned();
        let whole = data.whole.unwrap_or_else(|| data.text.clone());
        let line = div()
            .id("status")
            .debug_selector(|| "status".into())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(size::BAND)
            .pl(space::PAGE)
            .pr(EDGE)
            .gap(GAP)
            .rounded_bl(corner)
            .rounded_br(right)
            .border_t_1()
            .border_color(colours.hairline)
            .bg(ground)
            .children(data.share.map(|share| {
                div()
                    .absolute()
                    .top(px(-1.))
                    .bottom_0()
                    .left_0()
                    .w(relative(share.clamp(0., 1.)))
                    .rounded_bl(corner)
                    .border_t_2()
                    .border_color(colours.warn)
                    .bg(colours.warn.opacity(tokens::mix::BAR_DRAIN))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .debug_selector(|| format!("says-{whole}"))
                    .text(spec)
                    .stretch(stretch)
                    .text_color(ink)
                    .flex()
                    .children((!strong.is_empty()).then(|| {
                        div()
                            .flex_none()
                            .font_weight(gpui::FontWeight(600.))
                            .text_color(colours.accent_over)
                            .whitespace_nowrap()
                            .child(strong)
                    }))
                    .child(div().min_w_0().truncate().child(rest)),
            )
            .children(
                (data.hints.into_iter())
                    .map(|(name, does)| key(name, does, colours.ink_soft, text::HINT)),
            )
            .children(
                data.enter
                    .into_iter()
                    .zip(said.parts())
                    .map(|(enter, said)| {
                        let can = enter.asleep.is_none();
                        let shape = key(
                            "Enter".into(),
                            enter.name,
                            colours.accent_over,
                            text::STATUS,
                        )
                        .id("enter")
                        .opacity(if can { 1. } else { 0.45 });
                        said.put_on(says_why(shape, enter.asleep.as_ref()), None)
                    }),
            );
        said.put_on(line, None)
    }
}
