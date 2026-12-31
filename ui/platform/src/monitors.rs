//! What the monitors really look like.
//!
//! GPUI 0.3 divides the pixels of a monitor by its whole-number scale, so at
//! scale 1.25 it reports 960×600 where 1536×960 is right. It also keeps the name
//! of the connector private and does not know which monitor is focused. This
//! module asks Hyprland and joins the two lists. GPUI derives the UUID of a
//! display from the connector's name, which is the link between them.
//!
//! Without Hyprland the numbers are GPUI's, and [`Monitor::exact`] is false.
//!
//! Remove the size part when `ui/nested/scale.sh` reports that GPUI has the right
//! size.

use gpui::{
    App, AppContext as _, AsyncApp, Context, DisplayId, Entity, Global, Pixels, Point,
    SharedString, Size, Task, WeakEntity, point, px, size,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::events::listen;
use crate::hyprland::ipc::Hyprland;

/// A monitor.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    /// GPUI's name for it, to open windows there.
    pub display: DisplayId,
    /// The connector, such as `eDP-1`. Empty if unknown.
    pub name: SharedString,
    /// Its place among the others, in the units windows are measured in.
    pub position: Point<Pixels>,
    /// Its size in the same units.
    pub size: Size<Pixels>,
    /// How many of its dots make one such unit.
    pub scale: f32,
    /// Whether it has Hyprland's focus.
    pub focused: bool,
    /// Whether the numbers come from Hyprland.
    pub exact: bool,
}

/// All monitors. An entity, so that views can observe it.
pub struct Monitors {
    list: Vec<Monitor>,
    hyprland: Option<Hyprland>,
    reading: bool,
    again: bool,
    _events: Option<Task<()>>,
}

struct TheMonitors(Entity<Monitors>);
impl Global for TheMonitors {}

/// The monitors, kept up to date.
pub fn monitors(cx: &App) -> Entity<Monitors> {
    cx.global::<TheMonitors>().0.clone()
}

impl Monitors {
    /// Every monitor.
    pub fn list(&self) -> &[Monitor] {
        &self.list
    }

    /// The one with that display.
    pub fn get(&self, display: DisplayId) -> Option<&Monitor> {
        self.list.iter().find(|it| it.display == display)
    }

    /// The one the person is working on, or any.
    pub fn focused(&self) -> Option<&Monitor> {
        let mut focused = self.list.iter().filter(|it| it.focused);
        focused.next().or(self.list.first())
    }

    /// Reads them now, or once more if that is already under way.
    fn read(&mut self, cx: &mut Context<Self>) {
        // GPUI knows at once that a monitor came or went.
        let known: Vec<_> = self.list.iter().map(|it| it.display).collect();
        let now: Vec<_> = displays(cx).iter().map(|it| it.id).collect();
        if known != now {
            self.set(join(&displays(cx), &[], &self.list), cx);
        }
        if std::mem::replace(&mut self.reading, true) {
            self.again = true;
            return;
        }
        let Some(hyprland) = self.hyprland.clone() else {
            self.reading = false;
            return;
        };
        let answer = cx
            .background_executor()
            .spawn(async move { hyprland.monitors().await });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                match answer.and_then(|json| Ok(parse(&json)?)) {
                    Ok(seen) => this.set(join(&displays(cx), &seen, &[]), cx),
                    Err(error) => log::warn!("cannot read the monitors: {error:#}"),
                }
                if std::mem::take(&mut this.again) {
                    this.read(cx);
                }
            });
        })
        .detach();
    }

    fn set(&mut self, list: Vec<Monitor>, cx: &mut Context<Self>) {
        if self.list != list {
            self.list = list;
            cx.notify();
        }
    }
}

pub(crate) fn init(cx: &mut App) {
    follow(Hyprland::from_environment(), cx);
}

#[cfg(test)]
pub(crate) fn init_without_hyprland(cx: &mut App) {
    follow(None, cx);
}

fn follow(hyprland: Option<Hyprland>, cx: &mut App) {
    let events = hyprland.clone().map(|hyprland| {
        listen(
            cx,
            16,
            move |changes| hyprland.watch_monitors(changes),
            |(), cx| monitors(cx).update(cx, Monitors::read),
        )
    });
    let list = join(&displays(cx), &[], &[]);
    let entity = cx.new(|_| Monitors {
        list,
        hyprland,
        reading: false,
        again: false,
        _events: events,
    });
    entity.update(cx, Monitors::read);
    cx.set_global(TheMonitors(entity));
    cx.observe_displays(|_, cx| monitors(cx).update(cx, Monitors::read))
        .detach();
}

/// What GPUI knows of a display.
struct Seen {
    id: DisplayId,
    uuid: Option<Uuid>,
    position: Point<Pixels>,
    size: Size<Pixels>,
}

fn displays(cx: &App) -> Vec<Seen> {
    let displays = cx.displays().into_iter();
    let mut displays: Vec<_> = displays
        .map(|it| Seen {
            id: it.id(),
            uuid: it.uuid().ok(),
            position: it.bounds().origin,
            size: it.bounds().size,
        })
        .collect();
    displays.sort_by_key(|it| u64::from(it.id));
    displays
}

/// What Hyprland says of a monitor. Its reply has much more.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Told {
    name: String,
    width: f32,
    height: f32,
    x: f32,
    y: f32,
    scale: f32,
    #[serde(default)]
    transform: u8,
    #[serde(default)]
    focused: bool,
}

fn parse(json: &[u8]) -> serde_json::Result<Vec<Told>> {
    serde_json::from_slice(json)
}

impl Told {
    /// Dots divided by the scale; a quarter turn swaps the sides.
    fn size(&self) -> Size<Pixels> {
        let scale = if self.scale > 0. { self.scale } else { 1. };
        let (width, height) = match self.transform % 2 {
            1 => (self.height, self.width),
            _ => (self.width, self.height),
        };
        let side = |dots: f32| px((dots / scale).round());
        size(side(width), side(height))
    }
}

/// Joins both lists. A display Hyprland says nothing about keeps what was known
/// `before`, or gets GPUI's numbers.
fn join(displays: &[Seen], told: &[Told], before: &[Monitor]) -> Vec<Monitor> {
    let id_of = |name: &str| Uuid::new_v5(&Uuid::NAMESPACE_DNS, name.as_bytes());
    let one = |seen: &Seen| {
        let known = told.iter().find(|it| Some(id_of(&it.name)) == seen.uuid);
        if let Some(told) = known {
            return Monitor {
                display: seen.id,
                name: told.name.clone().into(),
                position: point(px(told.x), px(told.y)),
                size: told.size(),
                scale: told.scale,
                focused: told.focused,
                exact: true,
            };
        }
        let before = before.iter().find(|it| it.display == seen.id);
        before.cloned().unwrap_or_else(|| Monitor {
            display: seen.id,
            name: SharedString::default(),
            position: seen.position,
            size: seen.size,
            scale: 1.,
            focused: false,
            exact: false,
        })
    };
    displays.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped like Hyprland's reply; the values are made up.
    const REPLY: &str = r#"[
        {"id": 0, "name": "eDP-1", "make": "", "width": 1920, "height": 1200,
         "refreshRate": 60.0, "x": 0, "y": 0, "scale": 1.25, "transform": 0,
         "focused": false, "reserved": [0, 0, 0, 48], "disabled": false},
        {"id": 1, "name": "DP-3", "width": 2560, "height": 1440, "x": 1536,
         "y": -200, "scale": 1.0, "transform": 1, "focused": true}
    ]"#;

    fn seen(id: u64, name: Option<&str>) -> Seen {
        Seen {
            id: DisplayId::new(id),
            uuid: name.map(|name| Uuid::new_v5(&Uuid::NAMESPACE_DNS, name.as_bytes())),
            position: point(px(0.), px(0.)),
            size: size(px(960.), px(600.)),
        }
    }

    #[test]
    fn sizes_follow_scale_and_rotation() {
        let told = parse(REPLY.as_bytes()).unwrap();
        assert_eq!(told[0].size(), size(px(1536.), px(960.)));
        assert_eq!(told[1].size(), size(px(1440.), px(2560.)));
    }

    #[test]
    fn hyprland_wins_and_gpui_fills_the_gaps() {
        let told = parse(REPLY.as_bytes()).unwrap();
        let displays = [seen(5, Some("DP-3")), seen(6, Some("eDP-1")), seen(7, None)];
        let list = join(&displays, &told, &[]);
        let short: Vec<_> = list
            .iter()
            .map(|it| (&*it.name, f32::from(it.size.width), it.focused, it.exact))
            .collect();
        assert_eq!(
            short,
            [
                ("DP-3", 1440., true, true),
                ("eDP-1", 1536., false, true),
                ("", 960., false, false),
            ]
        );
        // Until Hyprland answers again, what it said before is kept.
        assert_eq!(join(&displays, &[], &list), list);
    }
}
