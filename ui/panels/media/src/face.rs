//! How the panel looks: signs, pictures and places for what the core tells.

use frame::looks::{
    Block, CommandLook, EnterLook, FieldLook, HeadLook, HeadingLook, Line, ListLook, PageLook,
};
use frame::{Looks, Pictured};
use gpui::{App, SharedString};
use kit::because;
use kit::head::Tile;
use kit::lines::{Figures as Large, KeyPart, Known};
use kit::page::Stand as Places;
use kit::picture::Cover;
use kit::question::Piece;
use kit::reason::Reason;
use kit::row::{Fact, RowData, Work};
use kit::seam::Reporter;
use kit::seek::{self, Seek, SeekData, SeekMark};
use kit::status::Tone;
use kit::tiles::Strip;
use kit::tokens::Hue;
use kit::{Art, Sign};
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::Field;
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, StateId, TabId};
use kit_core::core::input::Act;
use kit_core::core::say;
use kit_core::desk::words::string;
use media_core::model::Player;
use media_core::seam::{Kind, PlayerId};
use media_core::show::{Figures, Keys, Main, Mark, OnBar, Stand, Why};
use media_core::time::USUAL;

use crate::ids::*;
use crate::panel::{Media, Seen, WAYS};
use crate::said::{clock, hour};

/// What stands for a player: by what it plays, for its own picture is not known.
fn art(player: &Player) -> (Art, Hue) {
    match player.kind {
        Kind::Music => (Art::Music, Hue::Sage),
        Kind::Film => (Art::Film, Hue::Rose),
        Kind::Podcast => (Art::Podcast, Hue::Clay),
        Kind::Book => (Art::Book, Hue::Lilac),
        Kind::Unknown => (Art::Web, Hue::Sand),
    }
}

/// Large seconds as a share of a line.
fn share(at: u64, length: u64) -> f32 {
    at as f32 / length.max(1) as f32
}

impl Media {
    fn cover(&self, player: &Player) -> Cover {
        if let Some(picture) = self.picture(player) {
            return Cover::Picture(picture);
        }
        Cover::Sign(match player.kind {
            _ if self.model.is_short(player) => Sign::Blip,
            Kind::Music => Sign::Note,
            Kind::Film => Sign::Film,
            Kind::Podcast => Sign::Mic,
            Kind::Book => Sign::Book,
            Kind::Unknown => Sign::Sound,
        })
    }

    fn sign_of_the_bar(&self) -> Sign {
        if self.model.kept.is_some() {
            Sign::Pin
        } else {
            Sign::Bar
        }
    }

    /// The three buttons of the bar, or what the three media keys do.
    fn buttons(keys: Keys) -> [(Sign, bool); 3] {
        let (back, on) = if keys.seconds {
            (Sign::Back30, Sign::On30)
        } else {
            (Sign::Prev, Sign::Next)
        };
        let middle = if keys.pauses { Sign::Pause } else { Sign::Play };
        [(back, keys.back), (middle, keys.middle), (on, keys.on)]
    }

    /// Why each of the three keys does nothing, if it does nothing: what its player does not
    /// allow, or that there is none.
    fn why_no_keys(&self, keys: Option<Keys>) -> [Option<Reason>; 3] {
        let on_bar = keys.zip(self.model.bar);
        let Some((keys, id)) = on_bar else {
            let why = match self.model.is_down() {
                true => self.voice().why(Why::Down),
                false => self.words.because(because!("No player has the bar"), []),
            };
            return [(); 3].map(|()| Some(why.clone()));
        };
        let whys = match keys.seconds {
            true => [Why::NoSeek(id), Why::NoSeek(id)],
            false => [Why::NoPrevious(id), Why::NoNext(id)],
        };
        let middle = match keys.pauses {
            true => Why::NoPause(id),
            false => Why::NoPlay(id),
        };
        [whys[0], middle, whys[1]].map(|why| Some(self.voice().why(why)))
    }

    fn row_look(&self, player: &Player) -> RowData {
        let (art, hue) = art(player);
        let now = self.model.row(player);
        let mut row = RowData::new(player.id.0, art, hue, self.voice().name(player));
        row.live = now.lit;
        // The sign before the time says it, and the light of one that plays.
        row.says = self.voice().stand(player).into();
        row.lamp = now.lit.then(|| (row.says.clone(), Tone::Ok));
        row.gone = now.stand == Stand::Closed;
        row.signs = match now.bar {
            OnBar::No => Vec::new(),
            OnBar::Follows => vec![(Sign::Bar, self.words.show("In the bar"), Tone::Plain)],
            OnBar::Kept => vec![(Sign::Pin, self.words.show("Kept in the bar"), Tone::Plain)],
        };
        let sign = match now.stand {
            Stand::Closed => {
                row.fact = Fact::Text(self.voice().stand(player).into(), Tone::Warn);
                return row;
            }
            Stand::Doubted => Sign::Help,
            Stand::Played => Sign::Clock,
            Stand::Ended => Sign::Check,
            Stand::Plays | Stand::Pausing if player.plays => Sign::Playing,
            _ => Sign::Pause,
        };
        let tone = match now.stand {
            Stand::Doubted => Tone::Warn,
            _ if now.lit => Tone::Busy,
            _ => Tone::Plain,
        };
        let place = now.place.map_or("–".into(), clock);
        row.fact = Fact::Told(sign, place.into(), tone);
        row.work = match now.share {
            _ if now.busy => Some(Work::Busy),
            Some(share) if now.lit => Some(Work::Done(share as f32 / 1000.)),
            Some(share) => Some(Work::Stands(share as f32 / 1000.)),
            None => None,
        };
        row
    }

    /// Who the piece is by, and what else was told that is worth a word.
    fn known(&self, player: &Player) -> Line {
        let part = |sign, text: String, keeps| Known {
            sign,
            text: text.into(),
            keeps,
        };
        let mut known = Vec::new();
        for (sign, text) in [(Sign::Person, &player.artist), (Sign::Disc, &player.album)] {
            if !text.is_empty() {
                known.push(part(sign, string(text), false));
            }
        }
        if player.speed != USUAL && player.speed > 0 {
            let speed = f64::from(player.speed) / 1000.;
            known.push(part(Sign::Gauge, format!("{speed}×"), true));
        }
        Line::Known(known)
    }

    fn clock_line(&self, player: &Player) -> Line {
        let (time, figures, note) = match self.model.figures(player) {
            Figures::Unknown => ("—:—".into(), Large::Unknown, String::new()),
            Figures::Now(at, true) => (clock(at), Large::Moving, String::new()),
            Figures::Now(at, false) => (clock(at), Large::Still, String::new()),
            Figures::Asked(at) => (clock(at), Large::Asked, self.words.say("Asked for")),
            Figures::Aimed(at, far) => {
                let far = far.filter(|far| *far != 0).map(|far| {
                    let sign = if far < 0 { '−' } else { '+' };
                    format!("{sign}{}", clock(far.unsigned_abs()))
                });
                (clock(at), Large::Aimed, far.unwrap_or_default())
            }
        };
        Line::Clock {
            time: time.into(),
            figures,
            note: note.into(),
            commands: vec![AIM, AUDIO],
        }
    }

    /// The first tab: the piece.
    fn piece(&self, player: &Player) -> Vec<Block> {
        let (_, hue) = art(player);
        vec![Block::Card(vec![
            Line::Artwork {
                cover: self.cover(player),
                hue,
                gone: player.closed,
                name: self
                    .words
                    .fill("Picture of {}", &[&self.voice().name(player)])
                    .into(),
            },
            self.known(player),
            Line::Field(PLACE),
            self.clock_line(player),
        ])]
    }

    /// The first tab of the settings.
    fn general(&self) -> Vec<Block> {
        let card = |ids: [FieldId; 2]| Block::Card(ids.map(Line::Field).into());
        // Without a player on the bar the keys do nothing.
        let none = Keys {
            seconds: false,
            pauses: false,
            back: false,
            middle: false,
            on: false,
        };
        let work = self.model.keys();
        let whys = self.why_no_keys(work);
        let does = Self::buttons(work.unwrap_or(none));
        let mut keys = vec![KeyPart::Key("Super".into())];
        let names = ["Home", "End", "Insert"].into_iter();
        for ((key, (sign, works)), why) in names.zip(does).zip(whys) {
            keys.push(KeyPart::Key(key.into()));
            keys.push(KeyPart::Does(sign, why.filter(|_| !works)));
        }
        vec![
            card([FOLLOWS, SHORT_BAR]),
            card([SHOW_SHORT, SHORT]),
            Block::Card(vec![Line::Keys {
                sign: Sign::Key,
                name: self.words.show("Media keys"),
                keys,
            }]),
        ]
    }

    /// The second one: what was said, the last on top.
    fn messages(&self) -> Vec<Block> {
        let lines = self.notes.iter().rev().map(|note| {
            let (sign, tone) = match note.tone {
                say::Tone::Ok => (Sign::Check, Tone::Ok),
                say::Tone::Warn | say::Tone::Err => (Sign::Warn, Tone::Warn),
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
            return vec![Block::Nothing(
                vec![Piece::Outline(Sign::History)],
                Some(nothing),
            )];
        }
        vec![Block::Card(lines)]
    }

    /// A page that is about no player.
    fn nothing(&self, state: StateId, looked_for: String) -> PageLook {
        let (sign, hue, name, says, lamp) = match state {
            NOTHING => (
                Sign::Search,
                Hue::Stone,
                "Nothing found",
                "No player has this",
                None,
            ),
            DOWN => (
                Sign::Note,
                Hue::Rose,
                "No media service",
                "It does not answer",
                Some(Tone::Error),
            ),
            NEW => (
                Sign::Note,
                Hue::Stone,
                "Media",
                "Looking for media players",
                None,
            ),
            HIDDEN => (
                Sign::Note,
                Hue::Stone,
                "Only short sounds",
                "The settings hide them",
                None,
            ),
            _ => (
                Sign::Note,
                Hue::Stone,
                "No player is open",
                "Nothing plays",
                None,
            ),
        };
        let large = if state == DOWN { Sign::Dead } else { sign };
        PageLook {
            head: Some(HeadLook {
                tile: Tile::Icon(sign.into(), hue),
                name: self.words.show(name),
                state: Some(self.words.show(says)),
                lamp,
            }),
            blocks: vec![Block::Nothing(
                vec![Piece::Large(large, hue)],
                (state == NOTHING).then(|| looked_for.into()),
            )],
        }
    }
}

impl Looks for Media {
    fn reason(&self, why: Label) -> Option<Reason> {
        self.words.reason(why)
    }

    fn search_hint(&self) -> SharedString {
        self.words.show("Search players")
    }

    fn field(&self, id: FieldId) -> FieldLook {
        let sign = match id {
            KEEP => Sign::Pin,
            BUTTONS | FOLLOWS => Sign::Bar,
            SHORT_BAR => Sign::Blip,
            SHOW_SHORT => Sign::Lines,
            _ => Sign::Clock,
        };
        let mut look = FieldLook::from(sign);
        match id {
            PLACE => (look.wide, look.height) = (true, seek::HEIGHT.into()),
            KEEP => look.key = "I".into(),
            FOLLOWS => look.key = "A".into(),
            BUTTONS => look.tiles = true,
            _ => {}
        }
        look
    }

    fn strip(&self, _: FieldId, option: OptionId) -> Option<Strip> {
        let player = self.model.here()?;
        let way = *WAYS.get(option.0 as usize)?;
        Some(Strip {
            cover: self.cover(player),
            buttons: Self::buttons(self.model.keys_of(player, way)).into(),
        })
    }

    fn command(&self, id: CommandId) -> CommandLook {
        let seen = self.seen.get();
        let bare = self.state == NOTHING || self.home() != MAIN;
        let sign = match id {
            LOOK | AGAIN if self.home() == DOWN && id == AGAIN => Sign::Restart,
            LOOK | AGAIN => Sign::Loop,
            FOLLOW => self.sign_of_the_bar(),
            GEAR | OPTIONS => Sign::Gear,
            PLAY => match self.model.main() {
                Main::Pause | Main::PauseAgain => Sign::Pause,
                _ => Sign::Play,
            },
            PREVIOUS => Sign::Prev,
            BACK => Sign::Back30,
            ON => Sign::On30,
            NEXT => Sign::Next,
            WINDOW => Sign::Open,
            AIM if self.model.aim.is_some() => Sign::Go,
            AIM => Sign::Aim,
            AUDIO => Sign::SoundTo,
            KEEP_IT => Sign::Pin,
            CLEAR => Sign::Cross,
            STOP => Sign::Pause,
            CHECK => Sign::Help,
            _ => Sign::More,
        };
        let mut look = CommandLook::from(sign);
        match id {
            FOLLOW => {
                // Nobody can say while the service does not answer.
                let known = self.home() != DOWN;
                look.on = known.then(|| self.model.kept.is_none());
                (look.switch, look.signed) = (true, true);
            }
            AIM if self.model.aim.is_some() => {
                (look.accent, look.chip) = (true, Some("↵"));
            }
            _ => {}
        }
        look.hidden = match id {
            // Beside a page that is about nothing its own button stands.
            PLAY => bare,
            // Drawn on the first tab, by the line of the clock.
            AIM | AUDIO => bare || seen.on_bar,
            KEEP_IT => true,
            STOP => {
                let bottom = self.model.bottom(seen.narrow, seen.apart);
                bottom.stop.is_none()
            }
            CHECK => !self.model.bottom(seen.narrow, seen.apart).check,
            _ => false,
        };
        look
    }

    fn tab(&self, id: TabId) -> Sign {
        match id {
            PLAYER => Sign::Note,
            ON_BAR => Sign::Bar,
            GENERAL => Sign::Tune,
            _ => Sign::History,
        }
    }

    fn row(&self, row: &Row) -> RowData {
        match self.model.player(PlayerId(row.id.0)) {
            Some(player) => self.row_look(player),
            None => RowData::new(row.id.0, Sign::Note, Hue::Stone, string(&row.name)),
        }
    }

    fn list(&self, engine: &Engine) -> ListLook {
        let state = engine.state();
        if state == NOTHING {
            return ListLook::Rows(Vec::new());
        }
        if self.home() != MAIN {
            return ListLook::Stand(Places::Holes(4));
        }
        let headings = [("Players", false), ("Short sounds", true)];
        let headings = headings.map(|(name, short)| {
            let open = self.model.players.iter().filter(|it| !it.closed);
            let count = open.filter(|it| self.model.is_short(it) == short).count();
            HeadingLook {
                name: self.words.show(name),
                count: Some(count.to_string().into()),
                ..HeadingLook::default()
            }
        });
        ListLook::Rows(headings.into())
    }

    fn page(&self, engine: &Engine) -> PageLook {
        let state = engine.state();
        let open = engine.view().open_tab;
        if state == PREFS {
            return PageLook {
                head: Some(HeadLook {
                    tile: Tile::Icon(Sign::Gear.into(), Hue::Sage),
                    name: self.words.show("Media"),
                    state: Some(self.words.show("Settings")),
                    lamp: None,
                }),
                blocks: match open {
                    Some(MESSAGES) => self.messages(),
                    _ => self.general(),
                },
            };
        }
        let Some(player) = self.here(state) else {
            let state = if state == NOTHING { state } else { self.home() };
            return self.nothing(state, string(engine.search().0));
        };
        let voice = self.voice();
        let stands = voice.stand(player);
        let lamp = match self.model.stand(player) {
            Stand::Closed | Stand::Doubted | Stand::Played | Stand::WasPaused => Tone::Warn,
            _ if player.plays => Tone::Ok,
            _ => Tone::Plain,
        };
        let (art, hue) = art(player);
        let says = format!("{stands} · {}", voice.service(player));
        PageLook {
            head: Some(HeadLook {
                tile: Tile::Icon(art.into(), hue),
                name: voice.name(player).into(),
                state: Some(says.into()),
                lamp: Some(lamp),
            }),
            blocks: match open {
                Some(ON_BAR) => vec![Block::Card(vec![Line::Field(KEEP), Line::Field(BUTTONS)])],
                _ => self.piece(player),
            },
        }
    }

    fn own(
        &self,
        _: &Engine,
        field: &Field,
        asleep: Option<Reason>,
        reporter: &Reporter,
        _: &App,
    ) -> Pictured {
        let Some(player) = self.model.here() else {
            return Pictured::nothing();
        };
        let line = self.model.line(player);
        let length = line.length.unwrap_or(0);
        let mut ticks = Vec::new();
        let mut at = line.step;
        while line.step > 0 && at < length {
            ticks.push(share(at, length));
            at += line.step;
        }
        let data = SeekData {
            id: field.id.0,
            name: self.words.text(field.name).into(),
            asleep,
            value: line.now.map_or("—".into(), |now| clock(now / 1000)).into(),
            length: line.length.map(|length| clock(length).into()),
            share: line.now.map(|now| share(now, length * 1000)),
            mark: match line.mark {
                Mark::None => SeekMark::None,
                Mark::Here => SeekMark::Here,
                Mark::Aim(to) => SeekMark::Aim(share(to, length)),
                Mark::Asked(to) => SeekMark::Asked(share(to, length)),
            },
            moving: line.lit,
            ticks,
        };
        Pictured::component(Seek::new(data, reporter))
    }

    fn enter(&self, engine: &Engine) -> EnterLook {
        let word = match self.model.main() {
            _ if engine.state() == NOTHING => "Clear",
            Main::AskAgain => "Ask again",
            Main::LookAgain => "Look again",
            Main::Settings => "Settings",
            Main::Pause => "Pause",
            Main::PauseAgain => "Pause again",
            Main::Play => "Play",
            Main::PlayAgain => "Play again",
        };
        EnterLook::Main(Some(self.words.show(word)))
    }

    fn amber(&self) -> bool {
        true
    }

    // The name of a film can be a whole sentence.
    fn brief(&self) -> bool {
        true
    }

    fn names(&self) -> Vec<String> {
        let players = self.model.players.iter();
        players.map(|it| self.voice().name(it)).collect()
    }

    fn seen(&self, engine: &Engine) {
        self.seen.set(Seen {
            narrow: !engine.page_seen(),
            apart: engine.focus() == Focus::Field,
            on_bar: engine.view().open_tab == Some(ON_BAR),
        });
    }

    fn clock(&mut self, now: u64) {
        self.at(now);
    }

    fn next_due(&self) -> Option<u64> {
        self.due()
    }

    fn wake(&mut self, now: u64) -> Vec<Act> {
        self.passes(now)
    }
}
