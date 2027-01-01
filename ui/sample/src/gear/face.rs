//! How the panel with a list looks.

use frame::looks::{
    Block, CommandLook, EnterLook, FieldLook, HeadLook, HeadingLook, Line, ListLook, PageLook,
    QuestionLook,
};
use frame::{Looks, Pictured};
use gpui::{App, SharedString};
use kit::because;
use kit::head::Tile;
use kit::list::Item;
use kit::page::{Gauge, Stand};
use kit::question::Piece;
use kit::reason::Reason;
use kit::row::{Fact, RowData, Work as Bar};
use kit::seam::Reporter;
use kit::status::Tone;
use kit::tokens::Hue;
use kit::{Art, Icon, Sign};
use kit_core::core::engine::Engine;
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, TabId};
use kit_core::core::input::Act;

use super::{Gear, KINDS, MANNERS, TRIAL};
use crate::ids::*;
use crate::sheet;

/// What was said, for the page of the messages.
const SAID: [(Tone, Sign, &str, &str); 7] = [
    (Tone::Ok, Sign::Check, "10:22", "The radio is back"),
    (Tone::Error, Sign::Warn, "10:20", "The radio stopped"),
    (
        Tone::Warn,
        Sign::Bolt,
        "10:05",
        "Reed TW-40: right one below 25%",
    ),
    (
        Tone::Error,
        Sign::Failed,
        "09:51",
        "Manner of Moss was not saved",
    ),
    (Tone::Ok, Sign::Bt, "08:34", "Fern joined"),
    (Tone::Ok, Sign::Phone, "08:12", "Slate 3 sent 2 files"),
    (Tone::Plain, Sign::Near, "08:01", "3 new things near by"),
];

impl Gear {
    fn art(&self, at: usize) -> Art {
        KINDS[self.things[at].kind as usize].0
    }

    fn tile(&self, at: usize) -> Piece {
        Piece::Tile(self.art(at).into(), self.things[at].hue)
    }

    /// A row; `plain` while nothing can be told of it.
    fn face(&self, at: usize, plain: bool) -> RowData {
        let it = &self.things[at];
        let mut row = RowData::new(at as u32, self.art(at), it.hue, it.name.clone());
        let percent = |level: i64| SharedString::from(format!("{level}%"));
        row.live = it.joined && !plain;
        row.away = it.away;
        let why = || self.words.because(because!("You shut it out"), []);
        row.locked = it.shut_out.then(why);
        row.lamp = row.live.then(|| (self.words.show("Joined"), Tone::Ok));
        row.tick = (self.many && !plain).then(|| self.picks.contains(&at));
        row.fact = match it.level {
            _ if it.shut_out => Fact::Sign(Sign::Ban, self.words.show("Shut out"), Tone::Error),
            _ if it.news > 0 && it.known && !plain => {
                let news = it.news.to_string();
                let says = self.words.fill("{} new files", &[&news]);
                Fact::Count(news.into(), says.into())
            }
            Some(level) => Fact::Level(level as f32 / 100., percent(level)),
            None => match it.step {
                Some(step) if !it.known && !plain => {
                    let said = self.words.fill("{} of 3", &[&step.to_string()]);
                    Fact::Text(said.into(), Tone::Plain)
                }
                _ => Fact::None,
            },
        };
        row.work = match it.step {
            _ if it.turning.is_some() => Some(Bar::Busy),
            Some(step) if !it.known && !plain => Some(Bar::Done(step as f32 / 3.)),
            _ => None,
        };
        row
    }

    /// The first tab of a thing.
    fn first(&self) -> Vec<Block> {
        let it = self.it();
        let gauges = it.parts.map(|parts| {
            let arts = [Art::Bud, Art::Case, Art::BudRight];
            let gauges = parts.into_iter().zip(arts).map(|(level, art)| Gauge {
                share: level.map(|level| level as f32 / 100.),
                art,
                value: level.map_or("–".into(), |level| format!("{level}%").into()),
                name: None,
                hue: Hue::Sage,
            });
            Block::Gauges(gauges.collect())
        });
        let picture = || Block::Picked(vec![self.tile(self.here)], Vec::new());
        let fields = |ids: &[FieldId]| ids.iter().map(|id| Line::Field(*id)).collect::<Vec<_>>();
        let mut second = fields(&[KIND, SLEEPS, NAME]);
        second.push(Line::Read {
            sign: Sign::Bt,
            name: self.words.show("Number"),
            value: it.number.clone().into(),
            locked: Some(
                self.words
                    .because(because!("The thing brings its own number"), []),
            ),
            copy: Some(COPY),
        });
        vec![
            gauges.unwrap_or_else(picture),
            Block::Card(fields(&[TRUST, FIRST, MANNER, LEVEL])),
            Block::Card(second),
        ]
    }

    /// What there is to read about a thing.
    fn about(&self) -> Block {
        let it = self.it();
        let near = match it {
            _ if it.joined || !it.known => "Yes",
            _ if it.away => "No",
            _ => "–",
        };
        let read = |sign, name, value: &str, copy| Line::Read {
            sign,
            name: self.words.show(name),
            value: self.words.show(value),
            locked: None,
            copy,
        };
        Block::Card(vec![
            read(Sign::Target, "Near by", near, None),
            read(Sign::Pen, "First name", &it.name, None),
            read(Sign::Bt, "Number", &it.number, Some(COPY_INFO)),
            read(Sign::Laptop, "Radio", "workbench", None),
            read(
                Sign::Chip,
                "Maker's code",
                "made-up:v0000p0000d0001",
                Some(COPY_MODEL),
            ),
            read(Sign::Lines, "Can do", "Play · Listen", None),
        ])
    }

    fn said(&self) -> Vec<Block> {
        let lines = SAID.map(|(tone, sign, time, text)| Line::Log {
            sign,
            tone,
            time: self.words.show(time),
            text: self.words.show(text),
        });
        vec![Block::Card(lines.into()), Block::Shelf(vec![LOG_ALL])]
    }

    fn head(&self, tile: Tile, name: &str, state: &str, dot: Option<Tone>) -> Option<HeadLook> {
        Some(HeadLook {
            tile,
            name: self.words.show(name),
            state: Some((self.words.show(state), dot)),
        })
    }
}

impl Looks for Gear {
    fn reason(&self, why: Label) -> Option<Reason> {
        self.words.reason(why)
    }

    fn search_hint(&self) -> SharedString {
        self.words.show("Find a thing here")
    }

    fn field(&self, id: FieldId) -> FieldLook {
        let sign = match id {
            TRUST | ALL_TRUST | NEW_TRUST | TRUST_NEW => Sign::Shield,
            FIRST | LEVEL | ALL_LEVEL => Sign::Vol,
            MANNER | ALL_MANNER | TONE => Sign::Wave,
            KIND => Sign::Tag,
            SLEEPS | ALL_SLEEP | WAIT => Sign::Clock,
            NAME | NEW_NAME => Sign::Pen,
            CHARGE | POWER_UP => Sign::Bolt,
            QUIET => Sign::Moon,
            ADDRESS => Sign::Globe,
            PASS | CODE => Sign::Key,
            NOTE => Sign::File,
            CODEC => Sign::Chip,
            ONLY => Sign::Lines,
            SHUT_OUT => Sign::Ban,
            BEFORE => Sign::History,
            LOGIN => Sign::Power,
            REJOIN => Sign::Loop,
            OWN_NAME => Sign::Laptop,
            SEEN => Sign::Seen,
            SEEN_FOR | ASKING_FOR => Sign::Hour,
            ASKING => Sign::Join,
            _ => Sign::Tag,
        };
        let mut look = FieldLook::from(sign);
        match id {
            KIND => look.pictures = true,
            CHARGE => {
                look.forbidden = Some(40);
                look.ticks = vec![40, 60, 70, 80, 90, 100];
            }
            QUIET => look.ticks = vec![18, 20, 22, 24, 30, 34],
            CODE => {
                look.placeholder = "·  ·  ·  ·  ·  ·".into();
                look.centred = true;
            }
            ALL_LEVEL => {
                let level = |name, usual| self.words.number(name, usual);
                look.several = vec![level("some loudness", 35), level("other loudness", 55)];
            }
            _ => {}
        }
        look
    }

    fn option(&self, field: FieldId, option: OptionId) -> Option<Icon> {
        let at = option.0 as usize;
        match field {
            KIND => Some(KINDS.get(at)?.0.into()),
            MANNER | ALL_MANNER => MANNERS.get(at)?.1.map(Icon::from),
            _ => None,
        }
    }

    fn command(&self, id: CommandId) -> CommandLook {
        let sign = match id {
            LOOK | SCAN => Sign::Near,
            GEAR | OPTIONS => Sign::Gear,
            CLEAR | NONE => Sign::Cross,
            JOIN if self.many => {
                let picks = self.picks.iter().map(|at| &self.things[*at]);
                let mut ready = picks.filter(|it| it.known && !it.shut_out).peekable();
                if ready.peek().is_some() && ready.all(|it| it.joined) {
                    Sign::Btoff
                } else {
                    Sign::Bt
                }
            }
            JOIN => self.enter(self.here).0,
            SOUND => Sign::Vol,
            MIC => Sign::Mic,
            BLOCK => Sign::Ban,
            FORGET | YES if self.state != FORM && self.state != COUNTDOWN => Sign::Trash,
            FORGET => Sign::Trash,
            YES if self.state == FORM => Sign::Plus,
            YES => Sign::Check,
            NO if self.state == COUNTDOWN => Sign::Undo,
            NO => Sign::Cross,
            PICK => Sign::Some,
            FILES => Sign::Dir,
            MARK => Sign::Read,
            COPY | COPY_INFO | COPY_MODEL | COPY_ALL => Sign::Copy,
            REVEAL => Sign::Eye,
            ALL => Sign::All,
            LOG_ALL => Sign::LinesTo,
            AGAIN => Sign::Again,
            USUAL => Sign::Undo,
            HUSH => Sign::Belloff,
            START => Sign::Loop,
            TURN_ON | POWER => Sign::Power,
            _ => Sign::More,
        };
        let mut look = CommandLook::from(sign);
        look.danger = id == FORGET || (id == YES && self.state == CONFIRM);
        look.switch = id == POWER;
        look.on = match id {
            POWER => Some(!self.off && !self.down),
            BLOCK if self.many => Some(self.picks.iter().all(|at| self.things[*at].shut_out)),
            BLOCK => Some(self.it().shut_out && !self.empty),
            PICK if self.many => Some(self.picks.contains(&self.here)),
            _ => None,
        };
        look
    }

    fn tab(&self, id: TabId) -> Sign {
        match id {
            HOME => Sign::Home,
            SET | GENERAL => Sign::Tune,
            INFO => Sign::Info,
            MEETING => Sign::Bt,
            _ => Sign::History,
        }
    }

    fn row(&self, row: &Row) -> RowData {
        self.face(row.id.0 as usize, false)
    }

    fn list(&self, engine: &Engine) -> ListLook {
        let state = match engine.state() {
            PREFS => self.home(),
            SHEET => return ListLook::None,
            state => state,
        };
        let known = |known: bool| {
            let live = self
                .live()
                .filter(move |at| self.things[*at].known == known);
            live.collect::<Vec<_>>()
        };
        let headings = [("My own", known(true)), ("Near by", known(false))];
        match state {
            LOADING => ListLook::Stand(Stand::Bones(8)),
            EMPTY | DOWN => ListLook::Stand(Stand::Holes(6)),
            NOTHING => ListLook::Stand(Stand::Holes(3)),
            OFF => {
                let mut items = Vec::new();
                for (name, things) in headings {
                    items.push(Item::Heading(self.words.show(name), None));
                    let rows = things.into_iter().map(|at| Item::Row(self.face(at, true)));
                    items.extend(rows);
                }
                ListLook::Ghosts(items)
            }
            _ => {
                let headings = headings.map(|(name, things)| HeadingLook {
                    name: self.words.show(name),
                    count: Some(things.len().to_string().into()),
                    ..HeadingLook::default()
                });
                ListLook::Rows(headings.into())
            }
        }
    }

    fn page(&self, engine: &Engine) -> PageLook {
        let state = engine.state();
        let radio = || Tile::Icon(Art::Bt.into(), Hue::Sage);
        let laptop = || Piece::Plain(Art::Laptop.into());
        let nothing = |pieces, text| vec![Block::Nothing(pieces, text)];
        let (head, blocks) = match state {
            LOADING => (None, vec![Block::Bones]),
            EMPTY => (
                self.head(radio(), "Radio", "Nothing is here yet", None),
                nothing(
                    vec![laptop(), Piece::Link(Hue::Sage), Piece::Outline(Sign::Plus)],
                    None,
                ),
            ),
            NOTHING => (
                self.head(radio(), "Radio", "Not here", None),
                nothing(
                    vec![Piece::Outline(Sign::Search)],
                    Some(kit_core::desk::words::string(engine.search().0).into()),
                ),
            ),
            DOWN => (
                self.head(radio(), "Radio", "Broken off", Some(Tone::Error)),
                nothing(
                    vec![laptop(), Piece::Cut, Piece::Away(Art::Bt.into())],
                    None,
                ),
            ),
            OFF => (
                self.head(radio(), "Radio", "Not on", None),
                nothing(vec![Piece::Away(Art::Bt.into())], None),
            ),
            PREFS => {
                let gear = Tile::Icon(Sign::Gear.into(), Hue::Sage);
                let head = self.head(gear, "Radio", "Its settings", None);
                let card =
                    |ids: &[FieldId]| Block::Card(ids.iter().map(|id| Line::Field(*id)).collect());
                let blocks = match engine.view().open_tab {
                    Some(MESSAGES) => self.said(),
                    Some(MEETING) => vec![
                        card(&[OWN_NAME, SEEN, SEEN_FOR, ASKING, ASKING_FOR]),
                        card(&[TRUST_NEW]),
                    ],
                    _ => vec![
                        card(&[ONLY, SHUT_OUT, BEFORE]),
                        card(&[LOGIN, POWER_UP, REJOIN, WAIT]),
                    ],
                };
                (head, blocks)
            }
            _ if self.many => {
                let count = self.picks.len();
                let known = self
                    .picks
                    .iter()
                    .filter(|at| self.things[**at].known)
                    .count();
                let name = if count == 1 { "thing" } else { "things" };
                let state = match known {
                    0 => self.words.say("None is known"),
                    known => self.words.fill("{} known", &[&known.to_string()]),
                };
                let mut pieces: Vec<_> =
                    self.picks.iter().take(3).map(|at| self.tile(*at)).collect();
                if count > 3 {
                    pieces.push(Piece::More(format!("+{}", count - 3).into()));
                }
                let card = [ALL_TRUST, ALL_MANNER, ALL_LEVEL, ALL_SLEEP];
                (
                    Some(HeadLook {
                        tile: Tile::Number(count.to_string().into()),
                        name: self.words.show(name),
                        state: Some((state.into(), None)),
                    }),
                    vec![
                        Block::Picked(pieces, vec![ALL, NONE]),
                        Block::Card(card.map(Line::Field).into()),
                        Block::Shelf(vec![AGAIN, USUAL, COPY_ALL, HUSH]),
                    ],
                )
            }
            _ => {
                let it = self.it();
                let dot = match it {
                    _ if it.shut_out => Tone::Error,
                    _ if it.turning.is_some() => Tone::Busy,
                    _ if it.joined => Tone::Ok,
                    _ => Tone::Plain,
                };
                let tile = Tile::Icon(self.art(self.here).into(), it.hue);
                let head = self.head(tile, &it.name, self.word(self.here), Some(dot));
                let blocks = match engine.view().open_tab {
                    Some(SET) => {
                        let card = |ids: &[FieldId]| {
                            Block::Card(ids.iter().map(|id| Line::Field(*id)).collect())
                        };
                        vec![
                            card(&[CHARGE, QUIET]),
                            card(&[ADDRESS, PASS, NOTE, CODEC]),
                            card(&[TONE]),
                        ]
                    }
                    Some(INFO) => vec![self.about()],
                    _ => self.first(),
                };
                (head, blocks)
            }
        };
        PageLook { head, blocks }
    }

    fn question(&self, engine: &Engine) -> QuestionLook {
        let laptop = Piece::Plain(Art::Laptop.into());
        let (picture, text) = match engine.state() {
            CONFIRM => {
                let of = self.dropped();
                let mut picture = vec![laptop, Piece::Cut];
                let shown = if of.len() == 3 { 3 } else { 2 };
                picture.extend(of.iter().take(shown).map(|at| self.tile(*at)));
                if of.len() > 3 {
                    picture.push(Piece::More(format!("+{}", of.len() - 2).into()));
                }
                (
                    picture,
                    self.words.fill("Drop {}?", &[&self.dropped_name()]),
                )
            }
            FORM => (
                vec![laptop, Piece::Link(Hue::Sage), self.tile(self.here)],
                self.words.fill("Meet {}", &[&self.it().name]),
            ),
            _ => {
                let (name, sign) = MANNERS[self.trial.1 as usize];
                let sign = sign.unwrap_or(Sign::Loop);
                (
                    vec![
                        self.tile(self.here),
                        Piece::Left(0, 0.),
                        Piece::Tile(sign.into(), Hue::Sage),
                    ],
                    self.words.fill("Stay with {}?", &[&self.words.say(name)]),
                )
            }
        };
        QuestionLook {
            picture,
            text: text.into(),
        }
    }

    fn seconds(&self) -> Option<u32> {
        Some(TRIAL)
    }

    fn enter(&self, engine: &Engine) -> EnterLook {
        let word = match engine.state() {
            OFF => "Turn on",
            DOWN => "Start",
            EMPTY => "Look",
            NOTHING if self.hidden().is_some() => "Settings",
            NOTHING => "Look",
            _ if self.many => {
                return EnterLook::Main(None);
            }
            _ => self.enter(self.here).1,
        };
        EnterLook::Main(Some(self.words.show(word)))
    }

    fn whole(&self, engine: &Engine, _: &Reporter, cx: &App) -> Option<Pictured> {
        let sheet = || Pictured::component(sheet::sheet(&self.words, cx));
        (engine.state() == SHEET).then(sheet)
    }

    fn strong(&self, engine: &Engine, said: &str) -> usize {
        let count = self.picks.len().to_string();
        let counts = engine.state() == SEVERAL && said.starts_with(&count);
        if counts { count.len() } else { 0 }
    }

    fn names(&self) -> Vec<String> {
        self.things.iter().map(|it| it.name.clone()).collect()
    }

    fn copied(&self, id: CommandId) -> Option<String> {
        match id {
            COPY | COPY_INFO => Some(self.it().number.clone()),
            COPY_MODEL => Some(self.words.say("made-up:v0000p0000d0001")),
            _ => None,
        }
    }

    fn clock(&mut self, now: u64) {
        self.now = now;
    }

    fn next_due(&self) -> Option<u64> {
        self.works.iter().map(|(due, _)| *due).min()
    }

    fn wake(&mut self, now: u64) -> Vec<Act> {
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.works)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.works = later;
        due.into_iter()
            .flat_map(|(_, work)| self.finish(work))
            .collect()
    }
}
