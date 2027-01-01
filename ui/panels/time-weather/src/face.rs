//! How the panel looks: signs, pictures and places for what the core tells.

use frame::looks::{
    Block, CommandLook, EnterLook, FieldLook, HeadLook, HeadingLook, Line, ListLook, PageLook,
    QuestionLook,
};
use frame::{Looks, Pictured};
use gpui::{App, SharedString};
use kit::because;
use kit::head::Tile as HeadTile;
use kit::page::Stand as Places;
use kit::question::Piece;
use kit::reason::Reason;
use kit::row::{Fact as RowFact, RowData, There};
use kit::seam::{Grip, Reporter};
use kit::status::{Enter, Tone};
use kit::tokens::Hue;
use kit::{Art, Sign};
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::Field;
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, StateId, TabId};
use kit_core::core::input::Act;
use kit_core::core::say;
use kit_core::desk::words::string;
use time_weather_core::date::{DAY, day_of, local, time_of};
use time_weather_core::find::{LETTERS, Net};
use time_weather_core::model::{City, Tab};
use time_weather_core::seam::{CityId, Light, Sky};
use time_weather_core::show::{Fact, Ring, Tile, degrees};
use time_weather_core::sky::{Weather, days, has_hours, weather};

use crate::ground::{COLD_INK, WARM_INK};
use crate::ids::*;
use crate::land::{Land, picture, warm_at};
use crate::panel::{Seen, TimeWeather};
use crate::said::{ahead, day_ahead, hour, warmth};
use crate::sight::{Sight, View};
use crate::wave::{Lane, Stop, Sun, Wave};

/// What stands for a city, on its row and over its page.
fn tile(of: Tile) -> (Sign, Hue) {
    match of {
        Tile::Here => (Sign::Target, Hue::Teal),
        Tile::Home => (Sign::Home, Hue::Sand),
        Tile::City => (Sign::Map, Hue::Steel),
        Tile::Found => (Sign::Plus, Hue::Steel),
    }
}

impl TimeWeather {
    fn row_look(&self, city: &City) -> RowData {
        let model = &self.model;
        let now = model.row(city);
        let (sign, hue) = tile(now.tile);
        let mut row = RowData::new(city.id.0, sign, hue, string(&city.told.name));
        let found = now.tile == Tile::Found;
        if found || model.has_twin(city) {
            row.note = self.voice().whereabouts(&city.told).into();
        }
        // What its picture, its ring and its sign say is the line under its name on its page.
        let stands = || SharedString::from(self.voice().under(city));
        if matches!(now.tile, Tile::Here | Tile::Home) {
            row.says = stands();
        }
        if now.tile == Tile::Here && city.told.home {
            row.signs = vec![(Sign::Home, stands(), Tone::Plain)];
        }
        row.ring = match now.ring {
            Ring::None => None,
            Ring::Asked => Some(Tone::Busy),
            Ring::Estimate => Some(Tone::Plain),
            Ring::Doubt => Some(Tone::Warn),
        }
        .map(|tone| (stands(), tone));
        let warm = now.air.and_then(|it| it.warm);
        let art = match now.air {
            Some(air) => picture(weather(air.code), air.light),
            None => Art::SkyUnknown,
        };
        let sky = now.air.map_or(Weather::Unknown, |air| weather(air.code));
        let sky = self.voice().sky(sky);
        row.fact = RowFact::There(There {
            air: (!found).then(|| (art, warm.map_or("–".into(), warmth).into())),
            sky: if found { String::new() } else { sky }.into(),
            ink: warm.and_then(|warm| match degrees(warm) {
                16.. => Some(WARM_INK),
                ..=0 => Some(COLD_INK),
                _ => None,
            }),
            time: now.time.map_or("–".into(), hour).into(),
            day: day_ahead(now.ahead).into(),
        });
        row
    }

    /// The heading over what the search has found in the world.
    fn heading(&self) -> HeadingLook {
        let find = &self.model.find;
        let nothing = self.state == NOTHING;
        let mut look = HeadingLook {
            keep: true,
            ..HeadingLook::default()
        };
        if find.words.len() < LETTERS || self.model.is_down() {
            look.keep = false;
            return look;
        }
        let name = match find.net {
            Net::Off | Net::Looking => {
                look.busy = true;
                if self.model.found.is_empty() {
                    look.bones = 3;
                }
                "Looking further"
            }
            Net::Some if self.model.found.is_empty() => {
                look.keep = false;
                return look;
            }
            Net::Some => {
                look.name = self.words.show("Not saved");
                look.count = Some(self.model.found.len().to_string().into());
                return look;
            }
            Net::None if nothing => "Nothing found",
            Net::None => "Nothing found further",
            Net::NoNetwork => "No network",
            Net::Failed => "The search failed",
        };
        look.uncounted = true;
        look.name = self.words.show(name);
        look
    }

    // ---- The pictures ----

    fn wave(&self, city: &City) -> Wave {
        let model = &self.model;
        let voice = self.voice();
        let told = &city.told;
        let (now, at) = (model.minute(), model.moment());
        let (lanes, lost) = model.lanes();
        let here = model.here();
        let stop = |id: &CityId| {
            let city = model.city(*id)?;
            Some(Stop {
                id: id.0,
                name: string(&city.told.name),
                region: if model.has_twin(city) {
                    string(&city.told.region)
                } else {
                    String::new()
                },
                here: model.is_here(*id),
                home: city.told.home,
                found: model.is_found(*id),
            })
        };
        let lane = |lane: &time_weather_core::show::Lane| {
            let first = lane.cities.first().and_then(|id| model.city(*id));
            let days = first.and_then(|it| model.days_ahead(&it.told, told, at));
            Lane {
                offset: lane.offset,
                stops: lane.cities.iter().filter_map(stop).collect(),
                time: hour(time_of(local(at, lane.offset))),
                day: day_ahead(days.unwrap_or(0)),
            }
        };
        let all = model.cities.iter().map(|it| it.told.clock);
        let all = all.chain([told.clock]).flatten().map(|it| it.offset);
        let reach = (all.clone().min().unwrap_or(0), all.max().unwrap_or(0));
        let lane_of = |id: Option<CityId>| {
            let id = id?;
            lanes.iter().position(|lane| lane.cities.contains(&id))
        };
        let shown = model.local(told, at);
        let day = shown.map(day_of);
        let sun = |day: i64| {
            let offset = told.clock?.offset;
            let Light::Day { up, down } = model.light_of(told, day) else {
                return None;
            };
            let time = |at| local(at, offset).saturating_sub(day.saturating_mul(DAY));
            Some(Sun {
                day,
                light: (time(up), time(down)),
                said: (
                    hour(time_of(local(up, offset))),
                    hour(time_of(local(down, offset))),
                ),
            })
        };
        let light = day.map_or(Light::Unknown, |day| model.light_of(told, day));
        let stays = match light {
            Light::Always => Some((true, self.words.say("No sunset"))),
            Light::Never => Some((false, self.words.say("No sunrise"))),
            _ => None,
        };
        let held = model.shown().at.is_some();
        let saved = model.cities.iter().filter(|it| it.told.saved).count();
        let until = told
            .clock
            .and_then(|clock| Some((clock.until?, clock.offset)));
        let until = until.filter(|(until, _)| *until < now + DAY);
        let beside = match until {
            // With many cities their names need the room.
            _ if held && saved > 7 => (Vec::new(), false),
            _ if held => (vec![voice.ahead_of_now(at - now)], false),
            Some((until, offset)) => {
                let time = hour(time_of(local(until, offset)));
                (vec![self.words.say("Clocks change"), time], true)
            }
            None => (Vec::new(), false),
        };
        let lost: Vec<_> = lost.iter().filter_map(|id| model.city(*id)).collect();
        let lost: Vec<_> = lost.into_iter().map(|it| voice.name(it)).collect();
        let far = here.and_then(|here| model.ahead(told, &here.told));
        let far = far.map(ahead).filter(|it| !it.is_empty());
        Wave {
            chosen: lane_of(Some(city.id)),
            here: lane_of(here.map(|it| it.id)),
            doubt: model.place.doubt.is_some(),
            lanes: lanes.iter().map(lane).collect(),
            reach,
            at,
            now: held.then_some(now),
            suns: day.map_or_else(Vec::new, |day| {
                (day - 1..=day + 2).filter_map(sun).collect()
            }),
            stays,
            clock: shown.map_or("–".into(), |shown| hour(time_of(shown))),
            date: day.map_or_else(String::new, |day| voice.date(day)),
            beside,
            lost: if lost.is_empty() {
                String::new()
            } else {
                self.words.fill("Clocks change · {}", &[&lost.join(", ")])
            },
            far: far
                .into_iter()
                .map(|far| match far.contains(':') {
                    true => far,
                    false => self.words.fill("{} h", &[&far]),
                })
                .collect(),
        }
    }

    fn land(&self, city: &City) -> Land {
        let model = &self.model;
        let voice = self.voice();
        let told = &city.told;
        let now = model.minute();
        let shown = model.shown();
        let head = model.head(told);
        let warm = match shown.at {
            Some(at) if shown.day.is_none() => warm_at(told, now, at),
            _ => head.warm,
        };
        let when = match (head.day, head.at) {
            (Some(day), _) => voice.weekday(day),
            (None, Some(at)) => voice.when(at),
            _ => String::new(),
        };
        let offset = told.clock.map_or(0, |it| it.offset);
        let today = day_of(local(now, offset));
        let fact = |fact: Fact| match fact {
            Fact::Feels(warm) => Some((Sign::Feels, warmth(warm))),
            Fact::Low(warm) => Some((Sign::Lowest, warmth(warm))),
            Fact::Wind(Some(wind)) => {
                let wind = self.words.fill("{} km/h", &[&wind.to_string()]);
                Some((Sign::Wind, wind))
            }
            Fact::Wind(None) => Some((Sign::Wind, "–".into())),
            Fact::Falls { snow, chance, much } => {
                let chance = chance.map(|it| format!("{it} %"));
                let much = much.map(|it| voice.falls(it));
                let parts = [chance, much].into_iter().flatten();
                let parts: Vec<_> = parts.filter(|it| !it.is_empty()).collect();
                let sign = if snow { Sign::Snow } else { Sign::Rain };
                (!parts.is_empty()).then(|| (sign, parts.join("  ")))
            }
        };
        let (first, second, third) = head.facts;
        let mut names = vec![self.words.say("Today")];
        names.extend((1..7).map(|on| voice.short_day(today + on)));
        Land {
            told: told.clone(),
            now,
            at: shown.at.filter(|_| shown.day.is_none()),
            day: shown.day,
            pointed: model.look.is_some(),
            large: warm.map_or_else(String::new, warmth),
            when,
            sky: voice.sky(weather(head.code)),
            art: picture(weather(head.code), head.light || head.day.is_some()),
            read: head
                .read
                .map_or_else(String::new, |read| hour(time_of(local(read, offset)))),
            facts: [first, second, third].map(|it| it.and_then(fact)),
            names,
        }
    }

    /// The picture of the open tab.
    fn sight(&self, field: Option<(&Field, &Reporter)>, asleep: Option<Reason>) -> Pictured {
        let Some(city) = self.model.this() else {
            return Pictured::nothing();
        };
        let voice = self.voice();
        let name = match (field, self.model.tab) {
            (Some((field, _)), _) => self.told_as(field),
            (None, Tab::Time) => self.words.show("The time there"),
            (None, Tab::Weather) => self.words.show("The weather there"),
        };
        let (view, says) = match (self.model.tab, &city.told.sky) {
            (Tab::Time, _) => (
                View::Wave(Box::new(self.wave(city)), self.words.say("{} more")),
                voice.clock_of(&city.told),
            ),
            (Tab::Weather, Sky::Read(_)) if !self.model.is_found(city.id) => {
                let land = self.land(city);
                let says = [land.when.clone(), land.large.clone(), land.sky.clone()];
                let says: Vec<_> = says.into_iter().filter(|it| !it.is_empty()).collect();
                (View::Land(Box::new(land)), says.join(", "))
            }
            (Tab::Weather, Sky::Waiting) => (
                View::Sign(Art::SkyWait),
                self.words.say("Its forecast is being read"),
            ),
            (Tab::Weather, _) if self.model.is_found(city.id) => (
                View::Sign(Art::SkyAdd),
                self.words.say("Weather comes with saving: Alt A"),
            ),
            (Tab::Weather, _) => (View::Sign(Art::SkyNone), self.words.say("No forecast yet")),
        };
        Sight {
            view,
            memory: self.memory.clone(),
            name,
            says: says.into(),
            asleep,
            field: field.map(|(field, reporter)| (field.id.0, reporter.clone())),
        }
        .pictured()
    }

    // ---- The pages ----

    fn general(&self) -> Vec<Block> {
        let model = &self.model;
        let voice = self.voice();
        let place = model.place;
        let read = |sign, name: SharedString, value: String, why| Line::Read {
            sign,
            name,
            value: value.into(),
            locked: Some(self.words.because(why, [])),
            copy: None,
        };
        let known = model.here().filter(|_| self.home() == MAIN);
        let not_known = || self.words.say("Not known");
        let how = |here: &City| {
            let how = match model.place.doubt.and_then(|id| model.city(id)) {
                Some(doubt) => self.words.fill("{} not confirmed", &[&voice.name(doubt)]),
                None if place.by_hand => self.words.say("set by hand"),
                None if place.paused => self.words.say("automatic paused"),
                None if here.told.saved => self.words.say("found by itself"),
                None => self.words.say("not saved"),
            };
            format!("{} · {how}", voice.name(here))
        };
        let in_name = if place.doubt.is_some() {
            "You were in"
        } else {
            "You are in"
        };
        let sources = if place.by_hand {
            "Not asked, set by hand"
        } else if place.disagree {
            "GeoClue and IP disagree"
        } else {
            "Agree"
        };
        let first = Block::Card(vec![
            Line::Field(AUTO),
            read(
                Sign::Target,
                self.words.show(in_name),
                known.map_or_else(not_known, how),
                because!("Alt C on a city sets it"),
            ),
            read(
                Sign::Info,
                self.words.show("Sources"),
                known.map_or_else(not_known, |_| self.words.say(sources)),
                because!("Only says whether GeoClue and IP agree"),
            ),
        ]);
        if known.is_none() {
            return vec![first];
        }
        let cities = model.cities.iter().map(|city| {
            let (sign, _) = tile(model.tile(city));
            let zone = string(&city.told.zone).replace('_', " ");
            let value = format!("{zone} · {}", voice.utc(&city.told));
            let why = because!("The zone comes with the city");
            read(sign, voice.name(city).into(), value, why)
        });
        vec![first, Block::Card(cities.collect())]
    }

    /// What was said, the last on top.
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

    /// A page that is about no city.
    fn nothing(&self, state: StateId) -> PageLook {
        let net = self.model.find.net;
        let (sign, large, hue, name, says) = match state {
            DOWN => (
                Sign::Clock,
                Sign::Clock,
                Hue::Rose,
                "No time, no weather",
                "The service does not answer",
            ),
            NOTHING if net == Net::Looking => {
                (Sign::Search, Sign::Globe, Hue::Stone, "Looking", "")
            }
            NOTHING => (
                Sign::Search,
                Sign::Search,
                Hue::Stone,
                "No city found",
                match net {
                    Net::NoNetwork => "No network",
                    Net::Failed => "The search failed",
                    _ => "",
                },
            ),
            NEW => (
                Sign::Clock,
                Sign::Clock,
                Hue::Stone,
                "Time and weather",
                "Asking for your cities",
            ),
            _ => (Sign::Map, Sign::Map, Hue::Stone, "No city", ""),
        };
        let lamp = (state == DOWN).then_some(Tone::Error);
        let state = (state == NOTHING).then(|| string(&self.model.find.words).into());
        PageLook {
            head: Some(HeadLook {
                tile: HeadTile::Icon(sign.into(), hue),
                name: self.words.show(name),
                state: (!says.is_empty()).then(|| self.words.show(says)),
                lamp,
            }),
            blocks: vec![Block::Nothing(vec![Piece::Large(large, hue)], state)],
        }
    }

    /// What Enter does in the list, and why it cannot: what `go` answers to it.
    fn enter_does(&self) -> Option<(&'static str, Option<Reason>)> {
        let seen = self.seen.get();
        let model = &self.model;
        let Some(city) = self.here(self.state) else {
            return match (self.state, model.find.net) {
                (NOTHING, Net::Looking) => None,
                (NOTHING, _) => Some(("Clear", None)),
                _ if self.home() == DOWN => Some(("Ask again", None)),
                _ => None,
            };
        };
        if seen.narrow {
            return Some(("Open", None));
        }
        if model.errand.is_some() {
            return None;
        }
        match (city.told.saved, model.tab) {
            (false, _) if seen.focus == Some(Focus::Search) => Some(("Choose", None)),
            (false, _) => Some(("Save", self.why_not_go())),
            (true, Tab::Weather) if !model.can_move() => None,
            (true, _) => Some(("Move time", self.why_not_go())),
        }
    }
}

impl Looks for TimeWeather {
    fn reason(&self, why: Label) -> Option<Reason> {
        self.words.reason(why)
    }

    fn search_hint(&self) -> SharedString {
        self.words.show("Search or add a city")
    }

    fn field(&self, id: FieldId) -> FieldLook {
        let mut look = FieldLook::from(match id {
            CLOCK => Sign::Clock,
            HOURS => Sign::Sky,
            _ => Sign::Compass,
        });
        look.page = id != AUTO;
        if id == AUTO {
            look.key = "W".into();
        }
        look
    }

    fn command(&self, id: CommandId) -> CommandLook {
        let bare = self.here(self.state).is_none();
        let down = self.home() == DOWN;
        let saved = self.model.this().is_some_and(|it| it.told.saved);
        let unsaved = self.model.this().is_some_and(|it| !it.told.saved);
        let sign = match id {
            LOOK => Sign::Loop,
            GO if down => Sign::Loop,
            GO if unsaved => Sign::Plus,
            GO | MOVE => Sign::Turn,
            AUTOMATIC => Sign::Compass,
            GEAR => Sign::Gear,
            SAVE | SAVE_HINT => Sign::Plus,
            BACK_TO_NOW | NOW_HINT => Sign::ToNow,
            HERE => Sign::Target,
            FIND => Sign::FindAgain,
            DROP | YES => Sign::Trash,
            NO | CLEAR => Sign::Cross,
            CommandId(ADD..) => Sign::Plus,
            _ => Sign::More,
        };
        let mut look = CommandLook::from(sign);
        let seen = self.seen.get();
        match id {
            AUTOMATIC => {
                look.on = (!down).then(|| self.model.is_automatic());
                (look.switch, look.signed) = (true, true);
            }
            GO => {
                look.chip = Some(match (down, unsaved) {
                    (true, _) => "R",
                    (_, true) => "A",
                    _ => "T",
                });
                look.dim = self.why_not_go().filter(|_| !bare);
            }
            DROP | YES => look.danger = true,
            _ => {}
        }
        look.hidden = match id {
            MOVE | SAVE | WHERE | RESUME => true,
            AGAIN | CommandId(ADD..) => true,
            SAVE_HINT => bare || !seen.narrow || saved || self.model.errand.is_some(),
            NOW_HINT => bare || seen.narrow || self.model.shift.is_now(),
            _ => false,
        };
        look
    }

    fn tab(&self, id: TabId) -> Sign {
        match id {
            TIME => Sign::Clock,
            WEATHER => Sign::Sky,
            GENERAL => Sign::Tune,
            _ => Sign::History,
        }
    }

    fn adds(&self, row: &Row) -> Option<CommandId> {
        let city = self.model.city(CityId(row.id.0))?;
        let found = self.model.tile(city) == Tile::Found;
        found.then(|| CommandId(ADD.saturating_add(city.id.0)))
    }

    fn row(&self, row: &Row) -> RowData {
        match self.model.city(CityId(row.id.0)) {
            Some(city) => self.row_look(city),
            None => RowData::new(row.id.0, Sign::Map, Hue::Stone, string(&row.name)),
        }
    }

    fn list(&self, engine: &Engine) -> ListLook {
        match self.home() {
            NEW => return ListLook::Stand(Places::Bones(5)),
            DOWN => return ListLook::Stand(Places::Holes(3)),
            _ => {}
        }
        let heading = self.heading();
        if engine.state() == NOTHING && !heading.keep {
            return ListLook::Stand(Places::Holes(3));
        }
        ListLook::Rows(vec![HeadingLook::default(), heading])
    }

    fn page(&self, engine: &Engine) -> PageLook {
        let state = engine.state();
        if state == PREFS {
            return PageLook {
                head: Some(HeadLook {
                    tile: HeadTile::Icon(Sign::Gear.into(), Hue::Sage),
                    name: self.words.show("Time and weather"),
                    state: Some(self.words.show("Settings")),
                    lamp: None,
                }),
                blocks: match engine.view().open_tab {
                    Some(MESSAGES) => self.messages(),
                    _ => self.general(),
                },
            };
        }
        let Some(city) = self.here(state) else {
            return self.nothing(match state {
                NOTHING => NOTHING,
                _ if self.home() != MAIN => self.home(),
                _ => MAIN,
            });
        };
        let voice = self.voice();
        let (sign, hue) = match self.model.tile(city) {
            Tile::Found => (Sign::Map, Hue::Steel),
            other => tile(other),
        };
        let field = match self.model.tab {
            Tab::Time => CLOCK,
            Tab::Weather => HOURS,
        };
        let has = engine.view().field_place(field, false).is_some();
        PageLook {
            head: Some(HeadLook {
                tile: HeadTile::Icon(sign.into(), hue),
                name: voice.name(city).into(),
                state: Some(voice.under(city).into()),
                lamp: None,
            }),
            blocks: vec![if has {
                Block::Picture(field)
            } else {
                Block::Still
            }],
        }
    }

    fn question(&self, _: &Engine) -> QuestionLook {
        let city = self.asked.and_then(|id| self.model.city(id));
        let hue = city.map_or(Hue::Steel, |it| tile(self.model.tile(it)).1);
        let name = city.map_or_else(String::new, |it| self.voice().name(it));
        QuestionLook {
            pieces: vec![
                Piece::Tile(Sign::Map.into(), hue),
                Piece::Into,
                Piece::Plain(Art::Bin.into()),
            ],
            text: self.words.fill("Remove {}?", &[&name]).into(),
        }
    }

    /// The tab has the same name as the field under it.
    fn told_as(&self, field: &Field) -> SharedString {
        match field.id {
            CLOCK => self.words.show("Time there"),
            _ => self.words.text(field.name).into(),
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
        self.sight(Some((field, reporter)), asleep)
    }

    fn still(&self, _: &Engine, _: &App) -> Pictured {
        self.sight(None, None)
    }

    fn over(&mut self, over: Option<(FieldId, Grip)>) -> bool {
        self.points(over)
    }

    fn enter(&self, _: &Engine) -> EnterLook {
        match self.enter_does() {
            None => EnterLook::Nothing,
            Some((word, asleep)) => EnterLook::Own(Enter {
                name: self.words.show(word),
                asleep,
            }),
        }
    }

    fn amber(&self) -> bool {
        true
    }

    // A place can have a very long name.
    fn brief(&self) -> bool {
        true
    }

    fn names(&self) -> Vec<String> {
        let cities = self.model.cities.iter().chain(&self.model.found);
        cities.map(|it| self.voice().name(it)).collect()
    }

    fn seen(&self, engine: &Engine) {
        let rows = engine.view().rows.iter().filter(|row| !row.hidden);
        self.seen.set(Seen {
            narrow: !engine.page_seen(),
            focus: Some(engine.focus()),
            editing: engine.edit().is_some(),
            saved: rows.clone().filter(|row| row.heading == 0).count(),
            all: rows.count(),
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

/// Is there anything to move along on the Weather tab?
pub(crate) fn has_weather(city: &City, now: time_weather_core::date::Minute) -> bool {
    has_hours(&city.told, now) || !days(&city.told, now).is_empty()
}
