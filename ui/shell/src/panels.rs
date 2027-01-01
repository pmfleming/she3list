//! The panels there are. A new one gets a line in [`Panels::new`], and with it a
//! button on the bar, a global shortcut and a name for `she3list open …`.

use frame::{FrameEvent, Looks, PanelView};
use gpui::{AnyWindowHandle, App, AppContext as _, Context, Entity, Pixels};
use kit::Sign;
use kit_core::core::engine::{Engine, Focus};
use platform::panel::Panel;
use platform::safety::KeyboardPermit;
use platform::surface::Spec;

/// A panel by its place in [`Panels`].
pub type Which = usize;

/// The names by which panels are asked for, in the order of [`Panels`].
pub const NAMES: [&str; 5] = ["sample", "media", "time-weather", "battery", "audio"];

/// What is fixed about a panel.
#[derive(Debug, Clone, Copy)]
pub struct About {
    /// Its shortcut, as Hyprland's configuration has it after `she3list:`.
    pub shortcut: &'static str,
    /// What the shortcut does, for whoever lists shortcuts.
    pub does: &'static str,
    /// What its button is called.
    pub button: &'static str,
    /// The sign on it.
    pub sign: Sign,
}

/// A panel of any kind. It lives on while it is closed, so that it opens at once.
trait AnyPanel {
    fn about(&self) -> About;
    fn width(&self, cx: &App) -> Pixels;
    fn open(
        &self,
        spec: fn(Pixels, Spot) -> Spec,
        spot: Spot,
        permit: Option<KeyboardPermit>,
        bars: Vec<AnyWindowHandle>,
        cx: &mut App,
    ) -> Entity<Panel>;
    fn stands(&self, cx: &App) -> Stands;
}

/// Where a panel is to open.
pub type Spot = Option<gpui::DisplayId>;

/// What the status tells of a panel's engine.
pub struct Stands {
    pub at: &'static str,
    pub rows: usize,
}

fn stands(engine: &Engine) -> Stands {
    let at = match engine.focus() {
        _ if engine.asks() => "question",
        _ if engine.edit().is_some() => "edit",
        Focus::Search => "search",
        Focus::List => "list",
        Focus::Field => "field",
    };
    let rows = engine.shown_rows();
    Stands { at, rows }
}

struct One<P: Looks> {
    about: About,
    view: Entity<PanelView<P>>,
    /// Told before it opens. It may want to begin anew.
    opens: fn(&mut PanelView<P>, &mut Context<PanelView<P>>),
}

impl<P: Looks> AnyPanel for One<P> {
    fn about(&self) -> About {
        self.about
    }

    fn width(&self, cx: &App) -> Pixels {
        self.view.read(cx).width()
    }

    fn open(
        &self,
        spec: fn(Pixels, Spot) -> Spec,
        spot: Spot,
        permit: Option<KeyboardPermit>,
        bars: Vec<AnyWindowHandle>,
        cx: &mut App,
    ) -> Entity<Panel> {
        self.view.update(cx, self.opens);
        let spec = spec(self.width(cx), spot);
        Panel::open(spec, permit, bars, self.view.clone(), cx)
    }

    fn stands(&self, cx: &App) -> Stands {
        stands(self.view.read(cx).engine())
    }
}

/// All of them.
pub struct Panels(Vec<Box<dyn AnyPanel>>);

/// `heard` hears what a panel tells the window it is in.
fn one<P: Looks>(
    which: Which,
    about: About,
    view: Entity<PanelView<P>>,
    opens: fn(&mut PanelView<P>, &mut Context<PanelView<P>>),
    heard: fn(Which, FrameEvent, &mut App),
    cx: &mut App,
) -> Box<dyn AnyPanel> {
    cx.subscribe(&view, move |_, event, cx| heard(which, *event, cx))
        .detach();
    Box::new(One { about, view, opens })
}

impl Panels {
    pub fn new(heard: fn(Which, FrameEvent, &mut App), cx: &mut App) -> Self {
        let sample = About {
            shortcut: "panel",
            does: "Open or close the sample panel",
            button: "The sample panel",
            sign: Sign::Bt,
        };
        let media = About {
            shortcut: "media",
            does: "Open or close the media panel",
            button: "Media",
            sign: Sign::Note,
        };
        let time_weather = About {
            shortcut: "time-weather",
            does: "Open or close the time and weather panel",
            button: "Time and weather",
            sign: Sign::Clock,
        };
        let sound = About {
            shortcut: "audio",
            does: "Open or close the audio panel",
            button: "Audio",
            sign: Sign::Vol,
        };
        let battery = About {
            shortcut: "battery",
            does: "Open or close the battery panel",
            button: "Battery",
            sign: Sign::Bolt,
        };
        let (gear, player) = (cx.new(sample::gear), cx.new(media::pretend));
        let sky = cx.new(time_weather::pretend);
        let charge = cx.new(battery::pretend);
        let waves = cx.new(audio::pretend);
        let all = [
            one(0, sample, gear, |_, _| {}, heard, cx),
            one(1, media, player, media::opened, heard, cx),
            one(2, time_weather, sky, time_weather::opened, heard, cx),
            one(3, battery, charge, battery::opened, heard, cx),
            one(4, sound, waves, audio::opened, heard, cx),
        ];
        // As many as there are names.
        let all: [_; NAMES.len()] = all;
        Self(all.into())
    }

    /// What is fixed about each, in the order of [`NAMES`].
    pub fn about(&self) -> Vec<About> {
        self.0.iter().map(|it| it.about()).collect()
    }

    /// Opens one of them.
    pub fn open(
        &self,
        which: Which,
        spec: fn(Pixels, Spot) -> Spec,
        spot: Spot,
        bars: Vec<AnyWindowHandle>,
        cx: &mut App,
    ) -> Entity<Panel> {
        let permit = KeyboardPermit::from_environment();
        self.0[which].open(spec, spot, permit, bars, cx)
    }

    /// How its engine stands.
    pub fn stands(&self, which: Which, cx: &App) -> Stands {
        self.0[which].stands(cx)
    }
}
