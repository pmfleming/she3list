//! The switch.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Toggled, Window, div, px,
};

use crate::icons::{Sign, sign};
use crate::seam::{Part, Reporter};
use crate::theme::{TextStyled as _, palette};
use crate::tokens::{motion, size, space, text};

/// How a switch stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    /// Off.
    Off,
    /// On.
    On,
    /// On for some of what it governs.
    Mixed,
    /// Nobody can say.
    Unknown,
    /// Nobody can say, and that is a warning: it may be on. All of it is amber.
    Doubt,
}

/// The data of a switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchData {
    /// What a press reports: a field, or a command for the switch of a panel.
    pub part: Part,
    /// What it switches, for assistive technology.
    pub name: SharedString,
    /// How it stands.
    pub position: Position,
    /// It cannot be used now. It still reports presses.
    pub asleep: bool,
    /// The key that flips it, drawn in the knob.
    pub letter: Option<SharedString>,
    /// What it is about, drawn beside the knob.
    pub sign: Option<Sign>,
    /// Alt is held, so the letter lights up.
    pub lit: bool,
}

/// Draws a [`SwitchData`].
#[derive(IntoElement)]
pub struct Switch {
    data: SwitchData,
    reporter: Reporter,
}

impl Switch {
    /// A switch.
    pub fn new(data: SwitchData, reporter: &Reporter) -> Self {
        Self {
            data,
            reporter: reporter.clone(),
        }
    }
}

impl RenderOnce for Switch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui::{AnimationExt as _, SpringAnimation, SpringConfig};
        let colours = palette(cx);
        let data = self.data;
        let on = data.position == Position::On;
        let (ground, ring, knob, ink) = match data.position {
            _ if data.asleep => (
                gpui::rgba(0),
                colours.outline,
                colours.outline,
                colours.view,
            ),
            Position::On => (
                colours.accent,
                colours.accent,
                colours.on_accent,
                colours.accent_over,
            ),
            Position::Off | Position::Unknown => (
                colours.control,
                colours.ink_faint,
                colours.ink_faint,
                colours.view,
            ),
            Position::Doubt => (gpui::rgba(0), colours.warn, colours.warn, colours.view),
            Position::Mixed => (
                colours.control,
                colours.accent,
                colours.accent,
                colours.view,
            ),
        };
        let (knob, ink) = if data.lit && data.letter.is_some() && !data.asleep {
            (colours.accent_over, colours.on_accent)
        } else {
            (knob, ink)
        };
        let sided = data.position != Position::Unknown;
        let beside = data.sign.filter(|_| sided).map(|name| {
            let ink = match data.position {
                _ if data.asleep => colours.ink_faint,
                Position::On => colours.on_accent,
                Position::Doubt => colours.warn,
                _ => colours.ink,
            };
            let place = div()
                .absolute()
                .top(px(5.5))
                .child(sign(name, px(17.), ink));
            match data.position {
                Position::On => place.left(px(4.)),
                _ => place.right(px(4.)),
            }
        });
        // A letter needs the large knob.
        let large = on || data.letter.is_some();
        let (width, height) = match data.position {
            Position::Mixed => (size::KNOB_OFF, px(4.)),
            _ if large => (size::KNOB, size::KNOB),
            _ => (size::KNOB_OFF, size::KNOB_OFF),
        };
        let inner = size::SWITCH_WIDTH - space::HAIR * 2.;
        let edge = |knob| (size::SWITCH_HEIGHT - knob) / 2. - space::HAIR;
        let left = match data.position {
            Position::Off | Position::Doubt => edge(width),
            Position::On => inner - width - edge(width),
            Position::Mixed | Position::Unknown => (inner - width) / 2.,
        };
        // Settles in about the time the design gives a press.
        let speed = 6. / motion::PRESS.as_secs_f32();
        let spring = SpringConfig::new(speed * speed, 1.7 * speed, 1.);

        let shape = div()
            .id(SharedString::from(format!("switch-{:?}", data.part)))
            .debug_selector(|| format!("switch-{:?}", data.part))
            .role(Role::Switch)
            .aria_label(data.name)
            .aria_toggled(match data.position {
                Position::Off => Toggled::False,
                Position::On => Toggled::True,
                Position::Mixed | Position::Unknown | Position::Doubt => Toggled::Mixed,
            })
            .relative()
            .flex_none()
            .w(size::SWITCH_WIDTH)
            .h(size::SWITCH_HEIGHT)
            .rounded_full()
            .border_2()
            .border_color(ring)
            .bg(ground)
            .children(beside)
            .child(
                div()
                    .debug_selector(|| match data.part {
                        Part::Field(id, _) => format!("shows-{id}-{:?}", data.position),
                        part => format!("shows-{part:?}-{:?}", data.position),
                    })
                    .absolute()
                    .top((size::SWITCH_HEIGHT - height) / 2. - space::HAIR)
                    .w(width)
                    .h(height)
                    .rounded_full()
                    .bg(knob)
                    .text(text::KNOB)
                    .text_color(ink)
                    .text_center()
                    .children(data.letter.filter(|_| data.position != Position::Mixed))
                    .with_spring(
                        "knob",
                        SpringAnimation::new(spring).to(f32::from(left)),
                        |knob, left| knob.left(px(left)),
                    ),
            );
        // One with a letter stands over the list, where nothing is dashed.
        let shape = if data.asleep && matches!(data.part, Part::Field(..)) {
            shape.border_dashed()
        } else {
            shape
        };
        self.reporter.attach(shape, data.part)
    }
}
