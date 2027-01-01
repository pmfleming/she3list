//! How the panel looks: signs, pictures and places for what the core tells.

use battery_core::draft::Draft;
use battery_core::model::{Kind, Page as Sheet, Row as Which};
use battery_core::seam::{Can, Does, Lid, Rest};
use battery_core::show::{ModeEnd, RestEnd};
use battery_core::used::Sums;
use frame::looks::{
    Block, CommandLook, EnterLook, FieldLook, HeadLook, HeadingLook, Line, ListLook, PageLook,
    Placed, QuestionLook, Stands,
};
use frame::{Looks, Meant};
use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Stateful, Styled as _, Window, div, px,
};
use kit::chart::{Chart, Drawing, Letters, Mark, measured};
use kit::declare::{Described, Kind as Is, Reports};
use kit::head::Tile as HeadTile;
use kit::lane::{self, Lane};
use kit::page::Stand as Places;
use kit::question::Piece;
use kit::reason::Reason;
use kit::row::{Ends, Fact, RowData, Work};
use kit::seam::{Grip, Part, Reporter, Spot as On};
use kit::status::Tone;
use kit::theme::palette;
use kit::tip::Tip;
use kit::tokens::{Hue, Palette};
use kit::vessel::{Grips, GripsData, Vessel};
use kit::{Art, Cell, Fill, Icon, Sign};
use kit_core::core::engine::Engine;
use kit_core::core::field::{Control, Field};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, StateId, TabId};
use kit_core::core::input::Act;
use kit_core::core::say;
use kit_core::desk::words::string;

use crate::board::{Cut, Spot, Told, WIDE, high_in, joined, struck, words};
use crate::ids::*;
use crate::levels::{Boxed, fill, mode_sign, numbers, places, rows, seat};
use crate::panel::{Battery, Pointed, does_at};
use crate::said::{LIDS, hour};
use crate::{band, energy, health, history, levels, sleep};

/// How high the tile of what is missing is, for so many of them.
fn lack_high(count: usize) -> f32 {
    count.div_ceil(3) as f32 * 44. + 24.
}

/// What stands for a way to sleep.
fn rest_look(rest: Rest) -> (Art, Sign, Hue) {
    match rest {
        Rest::Lock => (Art::Padlock, Sign::Lock, Hue::Steel),
        Rest::Suspend => (Art::Suspend, Sign::Moon, Hue::Lilac),
        Rest::Hibernate => (Art::Hibernate, Sign::Flake, Hue::Teal),
    }
}

impl Battery {
    /// The small battery as it is now.
    fn cell(&self) -> Icon {
        let model = &self.model;
        let charge = model.battery.as_ref();
        let percent = charge.map_or(0, |it| it.percent);
        let flow = charge.and_then(|it| it.flow).unwrap_or(0);
        Cell {
            percent: percent.min(100) as u8,
            fill: fill(model, percent),
            charges: flow >= battery_core::charge::STILL,
        }
        .into()
    }

    fn picture_of(&self, row: Which) -> (Icon, Hue) {
        match row {
            Which::Battery => (self.cell(), Hue::Sage),
            Which::Mode(mode) => {
                let (art, hue) = band::picture(mode);
                (art.into(), hue)
            }
            Which::Rest(rest) => {
                let (art, _, hue) = rest_look(rest);
                (art.into(), hue)
            }
        }
    }

    fn row_look(&self, which: Which) -> RowData {
        let model = &self.model;
        let voice = self.voice();
        let (icon, hue) = self.picture_of(which);
        let mut name = voice.row(which);
        let pack = voice.pack();
        if which == Which::Battery && !pack.is_empty() {
            name = format!("{name} · {pack}");
        }
        let mut row = RowData::new(row_id(which).0, icon, hue, name);
        let mut ends = Ends::default();
        let warns = |is| if is { Tone::Warn } else { Tone::Plain };
        let runs = match which {
            Which::Battery => {
                let (text, amber) = voice.battery_end();
                (ends.words, ends.tone) = (text.into(), warns(amber));
                if let Some(battery) = &model.battery {
                    ends.value = format!("{}%", battery.percent).into();
                    if battery.plugged {
                        row.marks.push(Sign::Plug);
                    }
                }
                if model.is_protected() {
                    row.marks.push(Sign::Shield);
                }
                model.is_busy(Kind::Battery)
            }
            Which::Mode(mode) => {
                let end = model.mode_end(mode);
                ends.words = voice.mode_end(mode).into();
                ends.tone = warns(matches!(end, ModeEnd::Limited(_) | ModeEnd::Held));
                ends.faint = matches!(end, ModeEnd::NotAvailable | ModeEnd::ComesAt(_));
                row.live = model.mode_on() == Some(mode);
                row.lamp = row.live.then_some(Tone::Ok);
                end == ModeEnd::Asked
            }
            Which::Rest(rest) => {
                let end = model.rest_end(rest);
                ends.words = voice.rest_end(rest).into();
                ends.tone = warns(matches!(
                    end,
                    RestEnd::Counts(_) | RestEnd::NotKnown | RestEnd::Blocked
                ));
                ends.faint = end == RestEnd::NotPossible;
                ends.key = match rest {
                    Rest::Lock => "L",
                    Rest::Suspend => "U",
                    Rest::Hibernate => "H",
                }
                .into();
                end == RestEnd::Asked
            }
        };
        row.fact = Fact::Ends(ends);
        row.work = runs.then_some(Work::Running);
        row
    }

    // ---- The pages ----

    fn head(&self, which: Which) -> HeadLook {
        let model = &self.model;
        let voice = self.voice();
        let (icon, hue) = self.picture_of(which);
        let mut name = voice.row(which);
        if let (Which::Battery, Some(battery)) = (which, &model.battery) {
            name = format!("{name} {}%", battery.percent);
        }
        let lamp = match which {
            Which::Battery if model.is_worrying() => Some(Tone::Warn),
            Which::Battery => {
                let plugged = model.battery.as_ref().is_some_and(|it| it.plugged);
                plugged.then_some(Tone::Ok)
            }
            Which::Mode(mode) => match model.mode_end(mode) {
                ModeEnd::Asked => Some(Tone::Busy),
                ModeEnd::Limited(_) => Some(Tone::Warn),
                ModeEnd::Held | ModeEnd::InUse => Some(Tone::Ok),
                _ => None,
            },
            Which::Rest(rest) => match model.rest_end(rest) {
                RestEnd::NotPossible => None,
                RestEnd::Asked => Some(Tone::Busy),
                RestEnd::Empty if model.dozes() => Some(Tone::Ok),
                _ => Some(Tone::Warn),
            },
        };
        // A light that says nothing is still there, so that no name moves.
        let lamp = lamp.or(Some(Tone::Plain));
        HeadLook {
            tile: HeadTile::Icon(icon, hue),
            name: name.into(),
            state: Some((voice.now_of(which).into(), lamp)),
        }
    }

    fn blocks(&self, which: Which) -> Vec<Block> {
        let only = |field, at| Placed {
            field,
            at,
            stands: Stands::Only,
        };
        let high = self.high.get();
        let placed = match (self.model.page, which) {
            (Sheet::Levels, _) => self.level_places(),
            (Sheet::Used, _) => match self.model.sums() {
                Sums::Known(_) => vec![
                    only(PERIOD, energy::PERIOD_AT),
                    only(APPS, energy::apps_at(high)),
                ],
                sums => return self.no_sums(sums),
            },
            (Sheet::Health, _) => {
                let battery = self.model.battery.as_ref();
                if battery.is_none_or(|it| it.packs.is_empty()) {
                    let piece = Piece::Large(Sign::Cell, Hue::Stone);
                    let says = self.words.show("Not available");
                    return vec![Block::Nothing(vec![piece], Some(says))];
                }
                Vec::new()
            }
            (_, Which::Battery) => {
                vec![
                    only(RANGE, history::RANGE_AT),
                    only(MOMENT, history::chart_at(high)),
                ]
            }
            (_, Which::Mode(_)) => {
                let tunes = [ADAPTIVE, TRICKLE, SCREEN, GRAPHICS];
                return vec![
                    Block::Board(band::high(high), Vec::new()),
                    Block::Card(tunes.map(Line::Field).into()),
                ];
            }
            (_, Which::Rest(_)) => {
                let voice = self.voice();
                vec![
                    only(ON_BATTERY, sleep::lane_at(voice, false)),
                    Placed {
                        stands: Stands::Line,
                        ..only(SAME, sleep::same_at(voice))
                    },
                    only(PLUGGED, sleep::lane_at(voice, true)),
                    only(LID, sleep::lid_at(voice)),
                ]
            }
        };
        vec![Block::Board(high, placed)]
    }

    fn no_sums(&self, sums: &Sums) -> Vec<Block> {
        let says = match sums {
            Sums::Reading | Sums::Adding => "Adding it up",
            Sums::Nothing => "Nothing used yet",
            _ => "Not available",
        };
        let piece = Piece::Large(Sign::Ranks, Hue::Stone);
        vec![Block::Nothing(vec![piece], Some(self.words.show(says)))]
    }

    /// The fields beside the battery with its levels.
    fn level_places(&self) -> Vec<Placed> {
        let rows = rows(self.model.has_several(), self.high.get());
        let only = |field, y: f32, [x, up, w, h]: Spot| Placed {
            field,
            at: [x, y - up, w, h],
            stands: Stands::Only,
        };
        let free = |field, y: f32, to: f32| Placed {
            field,
            at: [202., y - 22., 330., to - y + 44.],
            stands: Stands::Free(202., y),
        };
        let line = |field, y: f32| Placed {
            field,
            at: [212., y - 22., 320., 44.],
            stands: Stands::Line,
        };
        const SWITCH: Spot = [480., 22., 52., 44.];
        const DOES: Spot = [250., 20., 282., 40.];
        let mut all = Vec::new();
        if self.model.has_several() {
            all.push(only(PACK, rows.pack, [250., 20., 282., 40.]));
        }
        all.extend([
            free(LIMITS, rows.stop, rows.resume),
            line(FULL, rows.full),
            free(LOW, rows.low, rows.low),
            only(LOW_ON, rows.low, SWITCH),
            only(LOW_DOES, rows.low_does, DOES),
            free(CRITICAL, rows.critical, rows.critical),
            only(CRITICAL_ON, rows.critical, SWITCH),
            only(CRITICAL_DOES, rows.critical_does, DOES),
            free(RESERVE_AT, rows.reserve, rows.reserve),
            only(RESERVE_ON, rows.reserve, SWITCH),
            line(WARN, rows.warn),
        ]);
        all
    }

    /// What cannot be used here.
    fn lacks(&self) -> Vec<(&'static str, Sign)> {
        let model = &self.model;
        if self.home() != MAIN {
            return Vec::new();
        }
        let battery = model.battery.is_some();
        let hibernates = model
            .sleep
            .as_ref()
            .is_none_or(|it| it.hibernate != Can::No);
        let limits = model.limits().is_some();
        let all = [
            (battery && model.modes.is_none(), "Power modes", Sign::Gauge),
            (!model.dozes(), "Automatic sleep", Sign::Moon),
            (!model.dozes(), "Lid", Sign::Laptop),
            (!hibernates, "Hibernating", Sign::Flake),
            (battery && !limits, "Charge limits", Sign::Shield),
            (battery && model.has_no_sums(), "Energy by app", Sign::Ranks),
        ];
        let all = all.into_iter().filter(|it| it.0);
        all.map(|(_, name, sign)| (name, sign)).collect()
    }

    fn general(&self) -> Vec<Block> {
        let mut blocks = Vec::new();
        let battery = self.model.battery.is_some() || self.home() != MAIN;
        if battery {
            blocks.push(Block::Card(vec![
                Line::Field(FIRST_RANGE),
                Line::Field(FIRST_PERIOD),
            ]));
        }
        let lacks = self.lacks().len();
        if lacks > 0 {
            blocks.push(Block::Board(lack_high(lacks), Vec::new()));
        } else if !battery {
            let piece = Piece::Large(Sign::Check, Hue::Stone);
            blocks.push(Block::Nothing(vec![piece], None));
        }
        blocks
    }

    /// The same in words.
    fn lacks_told(&self) -> Option<Told> {
        let lacks = self.lacks();
        let names = lacks.iter().map(|it| self.words.say(it.0));
        (!lacks.is_empty()).then(|| Told {
            at: [0., 0., WIDE, lack_high(lacks.len())],
            name: self.words.say("Not available here"),
            value: joined(names),
        })
    }

    /// The tile that says what is missing, each struck through.
    fn lack_marks(&self, colours: &Palette) -> Vec<Mark> {
        let lacks = self.lacks();
        let area = [0., 0., WIDE, lack_high(lacks.len())];
        let mut marks = vec![crate::board::tile(area, colours)];
        for (at, (name, sign)) in lacks.into_iter().enumerate() {
            let x = 18. + (at % 3) as f32 * 176.7;
            let y = 34. + (at / 3) as f32 * 44.;
            marks.push(Mark::Sign(sign, (x, y - 13.), 26., colours.ink_soft));
            marks.extend(struck((x, y - 13.), 26., (colours.ink, colours.tile)));
            let letters = Letters::new(15., 500.);
            let name = self.words.say(name);
            let from = kit::chart::From::Start;
            marks.push(words((x + 40., y + 5.), from, name, letters, colours.ink));
        }
        marks
    }

    /// What was said, the last on top.
    fn messages(&self) -> Vec<Block> {
        let lines = self.notes.iter().rev().map(|note| {
            let (sign, tone) = match note.tone {
                say::Tone::Ok => (Sign::Check, Tone::Ok),
                say::Tone::Warn => (Sign::Warn, Tone::Warn),
                say::Tone::Err => (Sign::Warn, Tone::Error),
                _ => (Sign::Info, Tone::Plain),
            };
            Line::Log {
                sign,
                tone,
                time: hour(note.minute).into(),
                text: note.text.clone().into(),
            }
        });
        let lines: Vec<_> = lines.collect();
        if lines.is_empty() {
            let nothing = self.words.show("Nothing was said yet");
            let piece = Piece::Outline(Sign::History);
            return vec![Block::Nothing(vec![piece], Some(nothing))];
        }
        vec![Block::Card(lines)]
    }

    /// A page that is about no row.
    fn nothing(&self, state: StateId, typed: String) -> PageLook {
        let (hue, says, lamp) = match state {
            DOWN => (
                Hue::Rose,
                "The power service does not answer",
                Some(Tone::Error),
            ),
            NOTHING => (Hue::Stone, "Nothing found", None),
            _ => (Hue::Stone, "Asking for the battery", None),
        };
        let text = (state == NOTHING).then(|| typed.into());
        let blocks = if state == NEW {
            vec![Block::Bones]
        } else {
            vec![Block::Nothing(vec![Piece::Large(Sign::Bolt, hue)], text)]
        };
        PageLook {
            head: Some(HeadLook {
                tile: HeadTile::Icon(Sign::Bolt.into(), hue),
                name: self.words.show("Battery"),
                state: Some((self.words.show(says), lamp)),
            }),
            blocks,
        }
    }

    /// The lid as the choice stands, also while the hand is on it.
    fn lid_shown(&self, engine: &Engine) -> Option<Lid> {
        self.model.times()?;
        let view = engine.view();
        let at = view.any_field(LID)?;
        match view.fields.get(at)?.control {
            Control::Pick {
                chosen: Some(it), ..
            } => Some(LIDS.get(it.0 as usize)?.0),
            _ => None,
        }
    }

    /// The place of the history that is looked at.
    fn moment(&self) -> Option<usize> {
        match (self.model.draft, self.pointed) {
            (Some(Draft::Moment(place)), _) => Some(place),
            (_, Some(Pointed::Moment(place))) => Some(place),
            _ => None,
        }
    }
}

/// A drawing with a size of its own.
fn drawn(marks: Vec<Mark>, (w, h): (f32, f32)) -> gpui::Div {
    let place = div().relative().flex_none().w(px(w)).h(px(h));
    place.child(Drawing::new(marks))
}

/// The names that a picture has only in part, whole, for the pointer.
fn tips(cuts: Vec<Cut>) -> impl Iterator<Item = AnyElement> {
    let tip = |(at, (spot, text)): (usize, Cut)| Tip::over(("cut", at), spot, text.into());
    cuts.into_iter().enumerate().map(tip)
}

/// A drawing of the panel's own with what it says. That is put on it when it is drawn, and
/// not before: a page may have no room, or lie behind a question, and is not told then.
#[derive(IntoElement)]
struct Spoken {
    said: Described,
    shape: Stateful<Div>,
    /// Who hears of the hand on it, if it is a field.
    reporter: Option<Reporter>,
}

impl RenderOnce for Spoken {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let reporter = self.reporter.as_ref();
        let hand = reporter.map(|it| self.said.track(it));
        self.said.put_on(self.shape.children(hand), reporter)
    }
}

/// What a page says that only stands in its drawing, told where it is drawn.
fn told(all: Vec<Told>) -> impl Iterator<Item = AnyElement> {
    let one = |(at, it): (usize, Told)| {
        let [x, y, w, h] = it.at;
        let place = div().id(("told", at)).absolute().left(px(x)).top(px(y));
        let said = Described::new(Is::Picture {
            name: it.name.into(),
            value: Some(it.value.into()),
        });
        let spoken = Spoken {
            said,
            shape: place.w(px(w)).h(px(h)),
            reporter: None,
        };
        spoken.into_any_element()
    };
    all.into_iter().enumerate().map(one)
}

/// A picture that is a field: the hand takes it anywhere, and it says what it is.
fn dragged(kind: Is, id: FieldId, asleep: Option<Reason>, to: &Reporter, it: Div) -> AnyElement {
    let said = Described::new(kind)
        .asleep(asleep)
        .reports(Reports::Press(Part::Field(id.0, On::Whole)))
        .with_picture(id.0);
    let spoken = Spoken {
        said,
        shape: it.id(("own", id.0)),
        reporter: Some(to.clone()),
    };
    spoken.into_any_element()
}

impl Looks for Battery {
    fn reason(&self, why: Label) -> Option<Reason> {
        self.words.reason(why)
    }

    fn search_hint(&self) -> SharedString {
        self.words.show("Search power")
    }

    fn field(&self, id: FieldId) -> FieldLook {
        let mut look = FieldLook::from(match id {
            RANGE | FIRST_RANGE => Sign::History,
            PERIOD | FIRST_PERIOD => Sign::Days,
            PACK | LOW => Sign::Cell,
            FULL => Sign::Bell,
            WARN => Sign::Hour,
            ADAPTIVE => Sign::Tune,
            TRICKLE => Sign::Trickle,
            SCREEN => Sign::Screen,
            GRAPHICS => Sign::Cpu,
            SAME => Sign::Linked,
            LID => Sign::Laptop,
            _ => Sign::Levels,
        });
        look.signs = match id {
            LOW_DOES | CRITICAL_DOES => Some(34),
            LID => Some(44),
            _ => None,
        };
        look.name = matches!(id, FIRST_RANGE | FIRST_PERIOD).then_some(150.);
        look.height = match id {
            MOMENT => history::chart_at(self.high.get())[3],
            APPS => energy::apps_at(self.high.get())[3],
            ON_BATTERY | PLUGGED => lane::SIZE.1,
            _ => look.height,
        };
        look
    }

    fn option(&self, id: FieldId, option: OptionId) -> Option<Icon> {
        let sign = match id {
            LID => sleep::lid_sign(LIDS.get(option.0 as usize)?.0),
            LOW_DOES | CRITICAL_DOES => match does_at(option.0) {
                Does::Keep => Sign::Bell,
                Does::Use(mode) => mode_sign(mode),
            },
            _ => return None,
        };
        Some(sign.into())
    }

    fn command(&self, id: CommandId) -> CommandLook {
        let model = &self.model;
        let paused = model.this().is_some_and(|it| it.paused);
        let stops = self.stops();
        let protected = model.is_protected();
        let row = self.here(self.state);
        let sign = match id {
            LOOK => Sign::Loop,
            GO => match row {
                None => Sign::Loop,
                Some(Which::Battery) if protected => Sign::ShieldOff,
                Some(Which::Battery) => Sign::Shield,
                Some(Which::Mode(mode)) => mode_sign(mode),
                Some(Which::Rest(rest)) => rest_look(rest).1,
            },
            AWAKE | AWAKE_TOO => Sign::Cup,
            GEAR => Sign::Gear,
            ONCE => Sign::ChargeFull,
            PAUSE if paused => Sign::Play,
            PAUSE => Sign::Pause,
            MEASURE if stops => Sign::Cross,
            MEASURE => Sign::Calibrate,
            FOLLOW => Sign::Auto,
            TYPE => Sign::Hash,
            AGAIN_HINT => Sign::Undo,
            STOP_HINT | LEAVE_HINT | NO | CLEAR => Sign::Cross,
            YES if self.state == RESERVE => Sign::Flake,
            YES => Sign::Calibrate,
            _ => Sign::More,
        };
        let mut look = CommandLook::from(sign);
        match id {
            AWAKE => {
                let known = model.sleep.is_some() && !model.is_down();
                let on = model.sleep.as_ref().is_some_and(|it| it.awake);
                look.on = known.then_some(on);
                (look.switch, look.signed) = (true, true);
            }
            GO => {
                look.chip = Some(match row {
                    None => "R",
                    Some(Which::Battery) => "B",
                    Some(Which::Mode(_)) => "M",
                    // Its key stands on the row, where it always works.
                    Some(Which::Rest(_)) => "",
                });
            }
            LOOK => look.busy = model.is_busy(Kind::Read),
            MEASURE => look.danger = stops,
            _ => {}
        }
        look.hidden = match id {
            USE | PROTECT | LOCK | SUSPEND | HIBERNATE | STOP | AGAIN | LEAVE | AWAKE_TOO => true,
            STOP_HINT | AGAIN_HINT | LEAVE_HINT => !self.is_hinted(id),
            _ => false,
        };
        look
    }

    fn tab(&self, id: TabId) -> Sign {
        match id {
            FIRST => match self.model.row {
                Which::Battery => Sign::Look,
                Which::Mode(_) => Sign::Gauge,
                Which::Rest(_) => Sign::Moon,
            },
            LEVELS => Sign::Levels,
            USED => Sign::Ranks,
            HEALTH => Sign::Health,
            GENERAL => Sign::Tune,
            _ => Sign::History,
        }
    }

    fn row(&self, row: &Row) -> RowData {
        self.row_look(row_of(row.id))
    }

    fn list(&self, engine: &Engine) -> ListLook {
        match self.home() {
            NEW => return ListLook::Stand(Places::Bones(7)),
            DOWN => return ListLook::Stand(Places::Holes(3)),
            _ if engine.state() == NOTHING => return ListLook::Stand(Places::Holes(3)),
            _ => {}
        }
        let heading = |name| HeadingLook {
            name: self.words.show(name),
            // Both have as many, always.
            count: Some("3".into()),
            ..HeadingLook::default()
        };
        ListLook::Rows(vec![
            HeadingLook::default(),
            heading("Power mode"),
            heading("Lock and sleep"),
        ])
    }

    fn page(&self, engine: &Engine) -> PageLook {
        let state = engine.state();
        if state == PREFS {
            let bare = self.home() == MAIN && self.model.battery.is_none();
            return PageLook {
                head: Some(HeadLook {
                    tile: HeadTile::Icon(Sign::Gear.into(), Hue::Sage),
                    name: self.words.show(if bare { "Power" } else { "Battery" }),
                    state: Some((self.words.show("Settings"), None)),
                }),
                blocks: match engine.view().open_tab {
                    Some(MESSAGES) => self.messages(),
                    _ => self.general(),
                },
            };
        }
        let Some(row) = self.here(state) else {
            let state = if self.home() == MAIN {
                NOTHING
            } else {
                self.home()
            };
            return self.nothing(state, string(engine.search().0));
        };
        PageLook {
            head: Some(self.head(row)),
            blocks: self.blocks(row),
        }
    }

    fn question(&self, _: &Engine) -> QuestionLook {
        let model = &self.model;
        let voice = self.voice();
        let cell = |percent: u32, fill: Fill| {
            let cell = Cell {
                percent: percent.min(100) as u8,
                fill,
                charges: false,
            };
            Piece::Named(cell.into(), format!("{percent}%").into())
        };
        let now = model.battery.as_ref().map_or(0, |it| it.percent);
        if self.state == CALIBRATE {
            return QuestionLook {
                picture: vec![
                    cell(now, Fill::Good),
                    Piece::Into,
                    cell(1, Fill::Critical),
                    Piece::Into,
                    cell(100, Fill::Good),
                ],
                text: voice
                    .about_pack("Calibrate the battery?", "Calibrate {}?")
                    .into(),
            };
        }
        let reserve = model.reserve();
        let (at, warn) = reserve.map_or((0, 0), |it| (it.at, it.warn));
        let after = voice.fill("{} s", &[&warn.to_string()]);
        QuestionLook {
            picture: vec![
                cell(at, Fill::Critical),
                Piece::Into,
                Piece::Named(Art::Hibernate.into(), after.into()),
            ],
            text: voice
                .fill("Hibernate by itself at {}%?", &[&at.to_string()])
                .into(),
        }
    }

    fn own(
        &self,
        _: &Engine,
        field: &Field,
        asleep: Option<Reason>,
        reporter: &Reporter,
        cx: &App,
    ) -> AnyElement {
        let colours = palette(cx);
        let wide = measured(cx);
        let voice = self.voice();
        let id = field.id;
        let name = self.words.text(field.name).into();
        let value: SharedString = match &field.control {
            Control::Own { value, .. } => string(value).into(),
            _ => SharedString::default(),
        };
        match id {
            MOMENT => {
                let data = history::chart(voice, self.moment(), colours);
                let [_, _, w, h] = history::chart_at(voice.high);
                let place = div().flex_none().w(px(w)).h(px(h));
                place.child(Chart::new(data, reporter)).into_any_element()
            }
            APPS => {
                let Sums::Known(sum) = self.model.sums() else {
                    return gpui::Empty.into_any_element();
                };
                let place = match (self.model.draft, self.pointed) {
                    (Some(Draft::App(place)), _) => Some(place),
                    (_, Some(Pointed::App(place))) => Some(place),
                    _ => None,
                };
                let (marks, cuts) = energy::rows(voice, sum, place, colours, &wide);
                let [_, _, w, h] = energy::apps_at(voice.high);
                // All of it, or what is looked at.
                let value = match place.and_then(|place| sum.lines.get(place)) {
                    Some(line) => voice.usage(line, sum.total),
                    None => {
                        let rows = sum.lines.iter().take(sum.rows);
                        let rows = rows.map(|it| voice.usage(it, sum.total));
                        rows.collect::<Vec<_>>().join("; ")
                    }
                };
                let value = Some(value.into());
                let place = drawn(marks, (w, h));
                let place = dragged(Is::Picture { name, value }, id, asleep, reporter, place);
                let both = div().relative().child(place);
                both.children(tips(cuts)).into_any_element()
            }
            ON_BATTERY | PLUGGED => {
                let plugged = id == PLUGGED;
                let data = sleep::lane(voice, plugged, (id.0, name, value, asleep), colours);
                Lane::new(data, reporter).into_any_element()
            }
            _ => {
                let how = Boxed {
                    off: field.off,
                    open: self.open == Some(id),
                    saving: self.is_saving(id),
                };
                let editing = how.open;
                let marks = numbers(voice, id, how, colours);
                let places = places(&self.model, id, voice.high).into_iter();
                let data = GripsData {
                    id: id.0,
                    name,
                    value,
                    asleep,
                    editing,
                    seat: seat(&self.model, id, voice.high),
                    places: places.map(|it| it.1).collect(),
                    whole: (WIDE, voice.high),
                };
                drawn(marks, (WIDE, voice.high))
                    .child(Grips::new(data, reporter))
                    .into_any_element()
            }
        }
    }

    fn ground(&self, engine: &Engine, _: &Reporter, cx: &App) -> AnyElement {
        let colours = palette(cx);
        let wide = measured(cx);
        let voice = self.voice();
        if engine.state() == PREFS {
            let place = div().relative().size_full();
            let place = place.child(Drawing::new(self.lack_marks(colours)));
            let told = told(self.lacks_told().into_iter().collect());
            return place.children(told).into_any_element();
        }
        let Some(row) = self.here(engine.state()) else {
            return gpui::Empty.into_any_element();
        };
        let mut cuts = Vec::new();
        let mut keep = |(marks, cut)| {
            cuts = cut;
            marks
        };
        let mut says = Vec::new();
        let mut vessel = None;
        let marks = match (self.model.page, row) {
            (Sheet::Levels, _) => {
                vessel = levels::vessel(voice).map(Vessel::new);
                levels::ground(voice, colours)
            }
            (Sheet::Used, _) => match self.model.sums() {
                Sums::Known(sum) => {
                    says.push(energy::told(voice, sum));
                    energy::ground(voice, sum, colours, &wide)
                }
                _ => Vec::new(),
            },
            (Sheet::Health, _) => {
                says = health::told(voice);
                keep(health::ground(voice, colours, &wide))
            }
            (_, Which::Battery) => {
                let held = matches!(self.model.draft, Some(Draft::Moment(_)));
                history::ground(voice, self.moment(), held, colours, &wide)
            }
            (_, Which::Mode(mode)) => {
                says.extend(band::told(voice));
                band::ground(voice, mode, colours, &wide)
            }
            (_, Which::Rest(_)) => {
                says.extend(sleep::told(voice));
                let lid = self.lid_shown(engine);
                keep(sleep::ground(voice, lid, colours, &wide))
            }
        };
        let place = div().relative().size_full().child(Drawing::new(marks));
        let place = place.children(vessel).children(told(says));
        place.children(tips(cuts)).into_any_element()
    }

    fn over(&mut self, over: Option<(FieldId, Grip)>) -> bool {
        self.points(over)
    }

    fn enter(&self, _: &Engine) -> EnterLook {
        // Beside the ways out of a failure there is no room for it.
        let offers = self.state != PREFS && self.is_hinted(AGAIN_HINT);
        match self.here(self.state) {
            Some(_) if offers => EnterLook::Nothing,
            Some(row) => EnterLook::Main(Some(self.voice().enter(row).into())),
            None if self.state == NOTHING => EnterLook::Main(Some(self.words.show("Clear"))),
            None if self.home() == DOWN => EnterLook::Main(Some(self.words.show("Ask again"))),
            None => EnterLook::Nothing,
        }
    }

    fn left(&self) -> Option<f32> {
        let count = self.model.count?;
        let left = self.model.counts()?;
        Some(left as f32 / count.all.max(1) as f32)
    }

    fn names(&self) -> Vec<String> {
        let model = &self.model;
        let voice = self.voice();
        let packs = model.battery.iter().flat_map(|it| &it.packs);
        let mut names: Vec<_> = packs
            .flat_map(|it| [string(&it.key), string(&it.maker), string(&it.serial)])
            .collect();
        names.extend(voice.blocker().map(|it| it.0));
        names.push(voice.holder());
        names.retain(|it| !it.is_empty());
        names
    }

    fn room(&self, high: f32) {
        self.high.set(high_in(high));
    }

    fn seen(&self, engine: &Engine) {
        self.look_at(engine);
    }

    fn clock(&mut self, now: u64) {
        self.at(now);
    }

    fn asks(&self, engine: &Engine, meant: Meant) -> String {
        self.would_ask(engine, meant)
    }

    fn lost(&mut self, meant: Meant) -> Option<Vec<Act>> {
        Some(vec![self.says_lost(meant)])
    }

    fn next_due(&self) -> Option<u64> {
        self.due()
    }

    fn wake(&mut self, now: u64) -> Vec<Act> {
        self.passes(now)
    }
}
