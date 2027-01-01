//! How the panel looks: signs, pictures and places for what the core tells.

use audio_core::gate::Gate as Stands;
use audio_core::model::{Doing, Goes, Thing};
use audio_core::seam::{Kind, Shape, ThingId};
use audio_core::show::{End, Pin, Why};
use audio_core::wish::Wish;
use frame::looks::{
    Block, CommandLook, Commands, EnterLook, FieldLook, HeadLook, HeadingLook, Line, ListLook,
    PageLook, StageLook,
};
use frame::{Looks, Meant, Pictured};
use gpui::{App, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div};
use kit::chart::{Drawing, Fitted, scaled, wide};
use kit::declare::{Described, Kind as Told};
use kit::fan::{Fan, FanData, Hold, Waves};
use kit::flow::{self, ColumnData, Flow, Seat, Stand};
use kit::head::Tile;
use kit::page::Stand as Places;
use kit::question::Piece;
use kit::reason::Reason;
use kit::row::{Fact, RowData, Work};
use kit::seam::{Grip, Reporter};
use kit::status::{Enter, Tone};
use kit::theme::palette;
use kit::tokens::Hue;
use kit::{Art, Sign};
use kit_core::core::engine::{Engine, Focus};
use kit_core::core::field::Field;
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, StateId, TabId};
use kit_core::core::input::Act;
use kit_core::core::say;
use kit_core::desk::words::string;

use crate::ids::*;
use crate::panel::{Audio, Item, Seen, called};
use crate::picture::{self, About, Column, Gate, Ink, Place, Scene};
use crate::said::{Hears, heading as heading_of};

/// What stands for a thing, and its colour.
fn portrait(kind: Kind, shape: Shape) -> (Art, Hue) {
    match shape {
        Shape::Computer => (Art::Laptop, Hue::Steel),
        Shape::Speaker => (Art::Speaker, Hue::Teal),
        Shape::Buds => (Art::Buds, Hue::Steel),
        Shape::Headphones => (Art::Headphones, Hue::Lilac),
        Shape::Monitor => (Art::Monitor, Hue::Teal),
        Shape::Plug => (Art::Jack, Hue::Clay),
        Shape::Microphone => (Art::Mic, Hue::Rose),
        Shape::HeadsetMicrophone => (Art::BudMic, Hue::Rose),
        Shape::Browser => (Art::Web, Hue::Sand),
        Shape::Player => (Art::Music, Hue::Sage),
        Shape::Cards => (Art::Cards, Hue::Lilac),
        Shape::Speech => (Art::Speech, Hue::Rose),
        Shape::Notices => (Art::Bell, Hue::Sand),
        Shape::Code => (Art::Code, Hue::Steel),
        Shape::Unknown => match kind {
            Kind::Output => (Art::Speaker, Hue::Steel),
            Kind::Microphone => (Art::Mic, Hue::Rose),
            Kind::Program => (Art::Unknown, Hue::Stone),
        },
    }
}

fn portrait_of(thing: &Thing) -> (Art, Hue) {
    portrait(thing.told.kind, thing.told.shape)
}

/// Sentences about one thing, those that there are.
fn all<const MANY: usize>(said: [Option<String>; MANY]) -> SharedString {
    let said = said.into_iter().flatten();
    said.collect::<Vec<_>>().join(" · ").into()
}

/// This level as the share of the loudness that was recorded. What is louder has all of it.
fn share(percent: u32) -> f32 {
    percent.min(100) as f32 / 100.
}

impl Audio {
    fn percent(level: Option<u32>) -> SharedString {
        level.map_or("–".into(), |it| format!("{it}%").into())
    }

    /// Does somebody listen to this microphone, or does this program listen?
    fn has_ear(&self, thing: &Thing) -> bool {
        match thing.told.kind {
            Kind::Microphone => !self.model.listening_to(thing.id).is_empty(),
            _ => thing.told.listens,
        }
    }

    pub(crate) fn row_look(&self, thing: &Thing) -> RowData {
        let model = &self.model;
        let (art, hue) = portrait_of(thing);
        let mut row = RowData::new(thing.id.0, art, hue, string(&thing.told.name));
        row.note = self.voice().apart(thing).into();
        let empty = thing.told.empty;
        row.live = model.is_used(thing.id);
        row.away = empty && !row.live && !model.may_hear(thing);
        let word = |word: &'static str| self.words.show(word);
        row.lamp = row.live.then(|| match empty {
            true => (word("Nothing plugged in"), Tone::Warn),
            false => (word("In use"), Tone::Ok),
        });
        let program = thing.told.kind == Kind::Program;
        let call =
            (thing.told.call && !program).then(|| (Sign::Call, word("Call quality"), Tone::Warn));
        let pin = (program && model.pin(thing) != Pin::None).then(|| {
            (
                Sign::Pin,
                self.voice().goes(thing, true).into(),
                Tone::Plain,
            )
        });
        let ear = self.has_ear(thing).then(|| {
            let says = match program {
                true => self.voice().listens(thing).into(),
                false => word("Somebody listens"),
            };
            (Sign::Ear, says, Tone::Plain)
        });
        row.signs = [call, pin, ear].into_iter().flatten().collect();
        let doing = model.errand.as_ref().map(|it| it.doing);
        let about = match doing {
            Some(
                Doing::Using(id) | Doing::Music(id) | Doing::Sending(id, _) | Doing::Muting(id, _),
            ) => id == thing.id,
            _ => false,
        };
        let turns = model.turning.is_some_and(|it| it.id == thing.id);
        row.work = (about || turns).then_some(Work::Busy);
        row.says = match model.end(thing) {
            End::Level(None) => word("Level not known"),
            End::Asked(_) => word("Asked for"),
            End::Unsure(_) => word("Not confirmed"),
            _ => SharedString::default(),
        };
        row.fact = match model.end(thing) {
            End::Level(level) => Fact::Text(Self::percent(level), Tone::Plain),
            End::Asked(level) => Fact::Text(Self::percent(Some(level)), Tone::Busy),
            End::Unsure(level) => {
                Fact::Text(format!("{}?", Self::percent(level)).into(), Tone::Warn)
            }
            End::Empty => Fact::Text(word("Nothing plugged in"), Tone::Plain),
            End::Muted => Fact::Told(Sign::Mute, word("Muted"), Tone::Plain),
            End::Paused => Fact::Told(Sign::Pause, word("Paused"), Tone::Plain),
            End::Gate(Stands::Open) => Fact::Told(Sign::Mic, word("Open"), Tone::Busy),
            End::Gate(Stands::Shut) => Fact::Told(Sign::MicOff, word("Shut"), Tone::Plain),
            End::Gate(Stands::Unsure) => Fact::Told(Sign::Mic, word("Open?"), Tone::Warn),
            End::Opening => Fact::Text(word("Opening"), Tone::Plain),
            End::Shutting => Fact::Text(word("Shutting"), Tone::Plain),
        };
        row
    }

    // ---- The picture ----

    /// A program on the picture of a device.
    fn program(&self, id: ThingId, chosen: &Thing) -> Option<Place> {
        let model = &self.model;
        let thing = model.thing(id)?;
        let (art, hue) = portrait_of(thing);
        let marked = model.look == Some(id);
        let mut seat = Seat {
            icon: art.into(),
            hue,
            live: false,
            name: string(&thing.told.name).into(),
            note: self.voice().apart(thing).into(),
            sign: None,
            value: SharedString::default(),
            tone: Tone::Plain,
            says: SharedString::default(),
            stand: Stand::Plain,
        };
        let (wire, jack, here);
        if chosen.told.kind == Kind::Microphone {
            here = model.hears(thing) == Some(chosen.id);
            let flow = match self.voice().hears(Some(chosen.id)) {
                Hears::You => Flow::Moving(Hue::Rose),
                Hears::Maybe => Flow::Unsure,
                Hears::Nothing => Flow::Still,
            };
            let loud = if flow == Flow::Still { 0.1 } else { 0.6 };
            wire = here.then_some((loud, flow));
            jack = if here { flow } else { Flow::Still };
            let does = match (here, flow, model.hears(thing)) {
                (true, Flow::Still, _) => self.words.say("Hears nothing"),
                (true, Flow::Unsure, _) => self.words.say("May hear you"),
                (true, ..) => self.words.say("Hears you"),
                (_, _, Some(at)) => self.words.fill("Uses {}", &[&self.voice().name(at)]),
                _ if self.voice().heard_by(thing) == Hears::Maybe => self.words.say("May hear you"),
                _ => self.words.say("No microphone"),
            };
            // It is written under the one with the marker, and the line says it of the others.
            match marked {
                true => seat.value = does.into(),
                false => seat.says = does.into(),
            }
            // Only those that hear you stand out.
            if !here || flow != Flow::Moving(Hue::Rose) {
                seat.stand = Stand::Aside;
            }
        } else {
            let at = model.place(thing);
            here = at == Some(chosen.id);
            let level = model.level(id);
            let moves = model.would_move(chosen.id).contains(&id);
            let flow = if here && model.sounds(thing) {
                Flow::Moving(hue)
            } else {
                Flow::Still
            };
            wire = match (here, moves) {
                (true, _) if flow == Flow::Still => Some((0.1, flow)),
                (true, _) => Some((level.map_or(0.1, share), flow)),
                (_, true) => Some((0.2, Flow::Meant)),
                _ => None,
            };
            jack = if moves { Flow::Meant } else { flow };
            let pin = model.pin(thing);
            let kept = pin != Pin::None;
            (seat.sign, seat.value) = if here && thing.told.paused {
                (Some(Sign::Pause), self.words.show("Paused"))
            } else if here && thing.told.muted == Some(true) {
                (Some(Sign::Mute), self.words.show("Muted"))
            } else if here && (level != Some(100) || marked) {
                (None, Self::percent(level))
            } else if !here && (kept || marked) {
                let name = match at {
                    Some(at) => self.voice().name(at),
                    None => self.words.say("No output"),
                };
                (kept.then_some(Sign::Pin), name.into())
            } else {
                (None, SharedString::default())
            };
            // What only its line, its colour or a pin shows.
            seat.says = all([
                (here && seat.value.is_empty()).then(|| Self::percent(level).to_string()),
                (!here).then(|| match at {
                    _ if pin == Pin::Stays => self.words.say("Stays there"),
                    _ if pin == Pin::Waits => self.voice().goes(thing, true),
                    Some(at) => self.words.fill("On {}", &[&self.voice().name(at)]),
                    None => self.words.say("No output"),
                }),
                moves.then(|| self.words.say("Would move here")),
            ]);
            if !here {
                seat.stand = Stand::Aside;
            }
        }
        if marked {
            seat.stand = Stand::Marked;
        }
        Some(Place { seat, wire, jack })
    }

    /// A place that the chosen program can go to.
    fn goal(&self, goal: Goes, chosen: &Thing) -> Place {
        let model = &self.model;
        let word = |word: &'static str| self.words.say(word);
        let now = model.goes(chosen);
        let sent = match model.errand.as_ref().map(|it| it.doing) {
            Some(Doing::Sending(id, goes)) if id == chosen.id => Some(goes),
            _ => None,
        };
        let aim = model.aim.or(sent).unwrap_or(now);
        let moves = aim != now;
        let is = goal == now;
        let at = model.place(chosen);
        let output = match goal {
            Goes::Follows => model.output,
            Goes::To(id) => Some(id),
            Goes::Away => None,
        };
        // Its place is not here, so it sounds on this one meanwhile.
        let meanwhile = now == Goes::Away && at.is_some() && goal != Goes::Away && output == at;
        let meanwhile = meanwhile && goal != Goes::Follows;
        let (_, hue) = portrait_of(chosen);
        let there = is && goal != Goes::Away && output.is_some();
        let sounds = model.sounds(chosen) && (there || meanwhile);
        let loud = model.level(chosen.id).map_or(0.1, share);
        let (wire, jack) = if moves && goal == aim {
            (Some((0.3, Flow::Meant)), Flow::Meant)
        } else if (is || meanwhile) && sounds && !moves {
            (Some((loud, Flow::Moving(hue))), Flow::Moving(hue))
        } else if is || meanwhile {
            // Where it is now keeps its colour while the marker looks elsewhere.
            let end = if sounds {
                Flow::Moving(hue)
            } else {
                Flow::Still
            };
            (Some((0.1, Flow::Still)), end)
        } else {
            (None, Flow::Still)
        };
        let marked = model.aim == Some(goal);
        let muted = output.is_some_and(|it| model.muted(it) == Some(true));
        let unsure = output.is_some_and(|it| model.is_level_unsure(it));
        let level = output.and_then(|it| model.level(it));
        let level = match unsure {
            true => format!("{}?", Self::percent(level)),
            false => Self::percent(level).to_string(),
        };
        let pin = (is && goal != Goes::Follows).then_some(Sign::Pin);
        let empty = output.is_some_and(|it| model.thing(it).is_some_and(|it| it.told.empty));
        // At rest only what waits, is silent or is not known. With the marker all of it.
        let value = match goal {
            Goes::Away if marked => Some((pin, word("Not here, it waits"))),
            Goes::Away => Some((Some(Sign::Clock), word("Waits"))),
            Goes::Follows if output.is_none() => Some((None, word("No output"))),
            Goes::Follows if marked => output.map(|it| (None, self.voice().name(it))),
            Goes::Follows => None,
            Goes::To(_) if empty => Some((pin, word("Nothing plugged in"))),
            Goes::To(_) if muted => Some((pin.or(Some(Sign::Mute)), word("Muted"))),
            Goes::To(id) if marked => {
                let more = match () {
                    () if meanwhile && chosen.told.paused => Some("here on resume"),
                    () if meanwhile => Some("plays here now"),
                    () if model.thing(id).is_some_and(|it| it.told.call) => Some("call quality"),
                    () => None,
                };
                let parts = [Some(level), more.map(word)];
                let parts: Vec<_> = parts.into_iter().flatten().collect();
                Some((pin, parts.join(" · ")))
            }
            Goes::To(_) => unsure.then_some((None, level)),
        };
        let (icon, hue, name, note) = match goal {
            Goes::Follows => (
                Sign::Follow.into(),
                Hue::Steel,
                word("Follows"),
                String::new(),
            ),
            Goes::Away => {
                let goal = chosen.told.goal.as_ref();
                let name = goal.map_or_else(String::new, |it| string(&it.name));
                // One that is here can be called the same.
                let twin = |it: &Thing| string(&it.told.name) == name;
                let note = match name == word("Follows") || model.things.iter().any(twin) {
                    true => word("Not here"),
                    false => String::new(),
                };
                (Art::Unknown.into(), Hue::Stone, name, note)
            }
            Goes::To(id) => {
                let thing = model.thing(id);
                let (art, hue) = thing.map_or((Art::Unknown, Hue::Stone), portrait_of);
                let name = thing.map_or_else(String::new, |it| string(&it.told.name));
                let note = thing.map_or_else(String::new, |it| self.voice().apart(it));
                (art.into(), hue, name, note)
            }
        };
        let (sign, value) = value.unwrap_or_default();
        let warns = unsure && !muted && matches!(goal, Goes::To(_));
        // What only its line, its colour or a sign shows.
        let waits = || match chosen.told.paused {
            true => word("Here on resume"),
            false => word("Plays here now"),
        };
        let says = all([
            (pin.is_some() && goal != Goes::Away).then(|| word("Stays there")),
            meanwhile.then(waits),
            warns.then(|| word("Not confirmed")),
            (moves && goal == aim && !marked).then(|| word("Asked for")),
        ]);
        let seat = Seat {
            icon,
            hue,
            live: matches!(goal, Goes::To(_)) && output == model.output,
            name: name.into(),
            note: note.into(),
            sign,
            value: value.into(),
            tone: if warns { Tone::Warn } else { Tone::Plain },
            says,
            stand: match () {
                () if moves && goal == aim => Stand::Marked,
                () if is => Stand::Chosen,
                () if goal == Goes::Away => Stand::Aside,
                () => Stand::Plain,
            },
        };
        Place { seat, wire, jack }
    }

    /// The seats that are seen.
    fn column(&self, chosen: &Thing) -> Column {
        let (items, seen) = self.window();
        let place = |item: &Item| match item {
            Item::Program(id) => self.program(*id, chosen),
            Item::Goal(goal) => Some(self.goal(*goal, chosen)),
        };
        let more = |count: usize, sentence: &str| match count {
            0 => String::new(),
            _ => self.words.fill(sentence, &[&count.to_string()]),
        };
        let marked = self.marked();
        let marker = items.iter().position(|it| marked == Some(*it));
        // The one with the marker is always among those that are seen.
        let marker = marker.and_then(|at| {
            let name = place(items.get(at)?)?.seat.whole_name();
            let (at, count) = (at.saturating_add(1).to_string(), items.len().to_string());
            Some(self.words.fill("At {}, {} of {}", &[&name, &at, &count]))
        });
        Column {
            places: (items.iter().skip(seen.from).take(seen.shown))
                .filter_map(place)
                .collect(),
            says: marker.unwrap_or_default(),
            before: more(seen.from, "{} more ↑"),
            after: more(seen.after, "{} more ↓"),
        }
    }

    /// What stands under a thing, only if there is something special.
    fn caption(&self, thing: &Thing) -> Vec<(Option<Sign>, String, Ink)> {
        let word = |word: &'static str| self.words.say(word);
        let mut lines = Vec::new();
        if thing.told.listens {
            let (text, ink) = match self.voice().heard_by(thing) {
                Hears::You => (word("Hears you"), Ink::Bright),
                Hears::Maybe => (word("May hear you"), Ink::Warn),
                Hears::Nothing => (String::new(), Ink::Soft),
            };
            lines.push((Some(Sign::Ear), text, ink));
        }
        if self.shows_music(thing) {
            lines.push((None, word("Call quality"), Ink::Warn));
        } else if thing.told.kind == Kind::Microphone && thing.told.pair.is_some() {
            lines.push((None, word("For calls"), Ink::Soft));
        }
        lines
    }

    /// Is the way back to music quality on the page of this thing?
    fn shows_music(&self, thing: &Thing) -> bool {
        match thing.told.kind {
            Kind::Program => {
                let place = self.model.place(thing);
                let place = place.and_then(|id| self.model.thing(id));
                place.is_some_and(|it| it.told.call)
            }
            _ => thing.told.call,
        }
    }

    /// The way back to music quality, which stands under the words of the thing.
    fn music_on_it(&self, thing: &Thing) -> Option<(CommandId, [f32; 4])> {
        let lines = self.caption(thing).len();
        let (left, top) = (
            picture::heart(self.about()) - 70.,
            picture::under_caption(lines),
        );
        self.shows_music(thing)
            .then_some((MUSIC, [left, top, 140., 44.]))
    }

    pub(crate) fn scene_of(&self, thing: &Thing) -> Scene {
        let model = &self.model;
        let word = |word: &'static str| self.words.say(word);
        let about = self.about();
        let (art, hue) = portrait_of(thing);
        let column = self.column(thing).places;
        let whole = model.whole;
        let nobody = column.is_empty().then(|| match about {
            About::Output if whole => (Sign::Note, word("Nothing plays")),
            About::Output => (Sign::Note, word("Programs are not told")),
            About::Microphone if whole => (Sign::Ear, word("Nobody listens")),
            About::Microphone => (Sign::Ear, word("Who listens is not told")),
            About::Program => (Sign::Note, word("Plays nothing")),
        });
        let gate = (about == About::Microphone).then(|| {
            let turning = model.turning.filter(|it| it.id == thing.id);
            let (open, stands) = match model.gate(thing.id) {
                Stands::Open => (Some(true), "Open"),
                Stands::Shut => (Some(false), "Shut"),
                Stands::Unsure => (None, "Open?"),
            };
            Gate {
                open,
                turns: turning.is_some(),
                silent: model.level(thing.id) == Some(0),
                word: word(match turning.map(|it| it.open) {
                    Some(true) => "Opening",
                    Some(false) => "Shutting",
                    None => stands,
                }),
            }
        });
        let listens = whole
            && gate.as_ref().is_some_and(|it| it.open == Some(true))
            && model.is_used(thing.id)
            && !model.listening_to(thing.id).is_empty();
        let pull = self.pull.filter(|it| it.moved);
        Scene {
            about,
            art,
            hue,
            taken: pull.is_some_and(|it| it.is_over()),
            column,
            nobody,
            caption: self.caption(thing),
            gate,
            heard: listens.then(|| model.heard.map_or(0, |it| it.share)),
            pulled: pull.map(|it| (it.from, it.at)),
        }
    }

    pub(crate) fn fan(&self, thing: &Thing, id: FieldId) -> FanData {
        let model = &self.model;
        let microphone = thing.told.kind == Kind::Microphone;
        let level = model.level(thing.id);
        let muted = thing.told.muted == Some(true);
        let paused = thing.told.paused;
        // Whether a microphone is shut is known to nobody but `gate`.
        let shut = microphone && model.gate(thing.id) == Stands::Shut;
        let hand = model.hand.filter(|it| it.id == thing.id);
        let unsure = model.is_level_unsure(thing.id);
        let typed = hand.and_then(|it| it.typed);
        let name = [&self.voice().name(thing.id)[..]];
        FanData {
            id: id.0,
            name: self.words.fill("Level of {}", &name).into(),
            asleep: None,
            value: match (level, typed) {
                (_, Some(typed)) => Self::percent(Some(typed)),
                (Some(_), _) if unsure => format!("{}?", Self::percent(level)).into(),
                (Some(_), _) => Self::percent(level),
                (None, _) => self.words.show("Not known"),
            },
            hue: portrait_of(thing).1,
            share: level.map(share),
            waves: match () {
                () if shut || muted && !microphone || paused => Waves::Quiet,
                () if thing.told.call && thing.told.kind != Kind::Program => Waves::Poor,
                () => Waves::Plain,
            },
            hold: match () {
                () if unsure => Hold::Unsure,
                // In the hand it is what the hand says.
                () if hand.is_none() && model.wait(thing.id).is_some() => Hold::Asked,
                () => Hold::Known,
            },
            was: hand.map(|it| share(it.was)),
            typed: typed.map(share),
            sign: match () {
                () if muted && !microphone => Some(Sign::Mute),
                () if paused => Some(Sign::Pause),
                () => None,
            },
            says: all([
                shut.then(|| self.words.say("Shut")),
                (muted && !microphone).then(|| self.words.say("Muted")),
                paused.then(|| self.words.say("Paused")),
                (thing.told.call && thing.told.kind != Kind::Program)
                    .then(|| self.words.say("Call quality")),
                // Mostly that is why the field does not apply now, and then the reason says it.
                (unsure && model.why(Wish::Level) != Some(Why::Unsure))
                    .then(|| self.words.say("Not confirmed")),
            ]),
        }
    }

    // ---- The pages ----

    /// How a thing stands, and the light before it.
    fn state_of(&self, thing: &Thing) -> (String, Option<Tone>) {
        let model = &self.model;
        let voice = self.voice();
        let word = |word: &'static str| self.words.say(word);
        if thing.told.kind == Kind::Program {
            if !thing.told.plays {
                return (word("Only listens"), None);
            }
            let lamp = match model.goes(thing) {
                Goes::Away => Some(Tone::Warn),
                Goes::Follows if model.output.is_none() => Some(Tone::Warn),
                _ if thing.told.paused => None,
                _ => Some(Tone::Ok),
            };
            return (voice.goes(thing, true), lamp);
        }
        let asked = match model.errand.as_ref().map(|it| it.doing) {
            Some(Doing::Using(id) | Doing::Music(id)) => id == thing.id,
            _ => false,
        };
        if asked {
            return (word("Asked for"), Some(Tone::Warn));
        }
        if !model.is_used(thing.id) {
            return match thing.told.empty {
                true => (word("Nothing plugged in"), None),
                false => (word("Not in use"), None),
            };
        }
        let output = thing.told.kind == Kind::Output;
        let unsure = if output {
            model.is_level_unsure(thing.id)
        } else {
            model.gate(thing.id) == Stands::Unsure
        };
        if unsure {
            return (word("In use · not confirmed"), Some(Tone::Warn));
        }
        if thing.told.empty {
            return (word("In use · nothing plugged in"), Some(Tone::Warn));
        }
        let since = model.went.as_ref();
        let since = since.filter(|it| if output { it.output } else { it.microphone });
        let state = match since {
            Some(went) => (self.words).fill("In use · since {} went", &[&string(&went.name)]),
            None => word("In use"),
        };
        (state, Some(Tone::Ok))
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
                time: format!("{:02}:{:02}", note.minute / 60 % 24, note.minute % 60).into(),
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

    /// A page that is about no thing.
    fn nothing(&self, state: StateId) -> PageLook {
        let (sign, large, hue, name, says) = match state {
            DOWN => (
                Sign::Vol,
                Sign::NoSound,
                Hue::Rose,
                "No sound service",
                "It does not answer",
            ),
            NOTHING => (
                Sign::Search,
                Sign::Search,
                Hue::Stone,
                "Nothing found",
                "No device and no program",
            ),
            NEW => (
                Sign::Vol,
                Sign::Vol,
                Hue::Stone,
                "Audio",
                "Asking for your audio devices",
            ),
            _ => (
                Sign::Vol,
                Sign::NoSound,
                Hue::Stone,
                "No device here",
                "No device and no program",
            ),
        };
        let lamp = (state == DOWN).then_some(Tone::Error);
        let words = (state == NOTHING).then(|| self.query.clone().into());
        PageLook {
            head: Some(HeadLook {
                tile: Tile::Icon(sign.into(), hue),
                name: self.words.show(name),
                state: Some(self.words.show(says)),
                lamp,
            }),
            blocks: vec![Block::Nothing(vec![Piece::Large(large, hue)], words)],
        }
    }

    /// What Enter does in the list, and why it cannot. Nothing is said of it while something
    /// else is under way: that passes.
    fn enter_does(&self) -> Option<(&'static str, Option<Reason>)> {
        let seen = self.seen.get();
        let Some((wish, _)) = self.main() else {
            return match self.state {
                NOTHING => Some(("Clear", None)),
                _ if self.home() == DOWN => Some(("Ask again", None)),
                _ if self.home() == NEW => None,
                _ => Some(("Read again", None)),
            };
        };
        if seen.narrow {
            return Some(("Open", None));
        }
        let why = self.long_why(wish);
        if why.is_none() && self.model.why(wish).is_some() {
            return None;
        }
        let word = match wish {
            Wish::Send => "Send",
            Wish::Level => "Set level",
            _ => "Use",
        };
        Some((word, why.map(|why| self.voice().why(why))))
    }
}

impl Looks for Audio {
    fn reason(&self, why: Label) -> Option<Reason> {
        self.words.reason(why)
    }

    fn search_hint(&self) -> SharedString {
        self.words.show("Search sound")
    }

    fn field(&self, id: FieldId) -> FieldLook {
        let muted = self.model.this().and_then(|it| it.told.muted) == Some(true);
        let mut look = FieldLook::from(match id {
            LEVEL => Sign::Level,
            PLAYS => Sign::Note,
            ROUTE => Sign::Way,
            HEARD if muted => Sign::Mute,
            HEARD => Sign::Vol,
            CALLS => Sign::Call,
            PAUSE => Sign::Pause,
            MUTE_UNPLUGGED => Sign::Plug,
            SOCKETS => Sign::Eye,
            _ => Sign::Mute,
        });
        look.page = matches!(id, LEVEL | PLAYS | ROUTE | HEARD);
        look
    }

    fn command(&self, id: CommandId) -> CommandLook {
        let model = &self.model;
        let main = self.main().map(|(wish, _)| wish);
        let program = self
            .here(self.state)
            .filter(|it| it.told.kind == Kind::Program);
        let output = self
            .here(self.state)
            .filter(|it| it.told.kind == Kind::Output);
        let muted = self
            .here(self.state)
            .is_some_and(|it| it.told.kind != Kind::Microphone && it.told.muted == Some(true));
        let sign = match id {
            LOOK => Sign::Loop,
            GATE if model.is_open() == Some(false) => Sign::MicOff,
            GATE => Sign::Mic,
            GEAR => Sign::Gear,
            GO => match main {
                None => Sign::Restart,
                Some(Wish::Level) => Sign::Level,
                Some(_) if program.is_some() => Sign::Way,
                Some(_) if output.is_some() => Sign::Here,
                Some(_) => Sign::UseMic,
            },
            USE => Sign::Here,
            TAKE => Sign::Level,
            SEND => Sign::Way,
            AGAIN | CHECK => Sign::Restart,
            QUIETER => Sign::Quieter,
            LOUDER => Sign::Louder,
            MUTE if muted => Sign::Vol,
            MUTE => Sign::Mute,
            BLUETOOTH => Sign::Bt,
            MUSIC => Sign::MusicBack,
            CLEAR => Sign::Cross,
            _ => Sign::More,
        };
        let mut look = CommandLook::from(sign);
        match id {
            GATE => {
                (look.switch, look.signed) = (true, true);
                look.on = model.is_open();
                look.busy = model.turning.is_some();
            }
            GO => {
                look.chip = Some(match main {
                    None => "R",
                    Some(Wish::Send) => "E",
                    Some(Wish::Level) => "T",
                    Some(_) => "O",
                });
                let why = main.and_then(|wish| self.long_why(wish));
                look.dim = why.map(|why| self.voice().why(why));
            }
            MUTE if muted => look.on = Some(true),
            _ => {}
        }
        look.hidden = match id {
            // The large button is one of these, or their keys are enough.
            USE | TAKE | SEND | AGAIN => true,
            // It stands on the picture, or nowhere.
            MUSIC => true,
            CHECK => model.first_in_doubt().is_none() && model.unsure_levels.is_empty(),
            _ => false,
        };
        look
    }

    fn tab(&self, id: TabId) -> Sign {
        match id {
            SOUND => Sign::Vol,
            GENERAL => Sign::Tune,
            _ => Sign::History,
        }
    }

    fn row(&self, row: &Row) -> RowData {
        match self.model.thing(ThingId(row.id.0)) {
            Some(thing) => self.row_look(thing),
            None => RowData::new(row.id.0, Art::Unknown, Hue::Stone, string(&row.name)),
        }
    }

    fn list(&self, engine: &Engine) -> ListLook {
        match self.home() {
            NEW => return ListLook::Stand(Places::Bones(4)),
            DOWN => return ListLook::Stand(Places::Holes(4)),
            _ => {}
        }
        if engine.state() == NOTHING {
            return ListLook::Stand(Places::Holes(3));
        }
        if !self.model.whole {
            return ListLook::Rows(vec![HeadingLook::default()]);
        }
        let heading = |kind: Kind| {
            let listed = self.model.listed();
            let of = |it: &&ThingId| self.model.kind(**it) == Some(kind);
            let count = listed.iter().filter(of).count();
            HeadingLook {
                name: self.words.show(heading_of(kind, count)),
                count: Some(match self.model.rest.of(kind) {
                    0 => count.to_string().into(),
                    more => {
                        let all = count.saturating_add(more).to_string();
                        self.words
                            .fill("{} of {}", &[&count.to_string(), &all])
                            .into()
                    }
                }),
                // That there is no output is worth knowing.
                keep: kind == Kind::Output && count == 0,
                ..HeadingLook::default()
            }
        };
        ListLook::Rows(
            [Kind::Output, Kind::Microphone, Kind::Program]
                .map(heading)
                .into(),
        )
    }

    fn page(&self, engine: &Engine) -> PageLook {
        let state = engine.state();
        if state == PREFS {
            return PageLook {
                head: Some(HeadLook {
                    tile: Tile::Icon(Sign::Gear.into(), Hue::Steel),
                    name: self.words.show("Audio"),
                    state: Some(self.words.show("Settings")),
                    lamp: None,
                }),
                blocks: if Self::shows_messages(engine.view().open_tab) {
                    self.messages()
                } else {
                    let all = [CALLS, PAUSE, MUTE_BLUETOOTH, MUTE_UNPLUGGED, SOCKETS];
                    vec![Block::Card(all.map(Line::Field).into())]
                },
            };
        }
        let Some(thing) = self.here(state) else {
            return self.nothing(match state {
                NOTHING => NOTHING,
                _ if self.home() != MAIN => self.home(),
                _ => MAIN,
            });
        };
        let (art, hue) = portrait_of(thing);
        let (says, lamp) = self.state_of(thing);
        PageLook {
            head: Some(HeadLook {
                tile: Tile::Icon(art.into(), hue),
                name: self.voice().name(thing.id).into(),
                state: Some(says.into()),
                lamp,
            }),
            blocks: vec![Block::Stage(StageLook {
                size: (picture::WIDTH, picture::HEIGHT),
                fields: picture::places(self.about()),
                buttons: self.music_on_it(thing).into_iter().collect(),
            })],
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
        let Some(thing) = self.model.this() else {
            return Pictured::nothing();
        };
        if field.id == LEVEL {
            let (_, width) = self.about().level();
            let data = FanData {
                // What is in the hand keeps the name that it was taken by.
                name: self.told_as(field),
                asleep,
                ..self.fan(thing, field.id)
            };
            return Pictured::component(Fan::new(data, width, reporter));
        }
        let column = self.column(thing);
        let (_, _, width) = self.about().column();
        let data = ColumnData {
            id: field.id.0,
            name: self.told_as(field),
            asleep,
            places: column.places.into_iter().map(|it| it.seat).collect(),
            before: column.before.into(),
            after: column.after.into(),
            says: column.says.into(),
        };
        let column = flow::Column::new(data, width, reporter);
        Pictured::component(column.inset(self.about().inset()))
    }

    fn scene(&self, _: &Engine, _: &Commands, _: &App) -> Pictured {
        let Some(thing) = self.model.this() else {
            return Pictured::nothing();
        };
        let scene = self.scene_of(thing);
        let name = [&self.voice().name(thing.id)[..]];
        let said = Described::new(Told::Picture {
            name: self.words.fill("Picture of {}", &name).into(),
            value: scene.words().map(Into::into),
        });
        let draw = move |by: f32, window: &mut Window, cx: &mut App| {
            let marks = picture::marks(&scene, palette(cx), &|text, letters| {
                wide(text, letters, window)
            });
            Drawing::new(scaled(marks, by)).into_any_element()
        };
        let picture = Fitted::new((picture::WIDTH, picture::HEIGHT), draw);
        Pictured::new(said, None, move |_, _, _| div().size_full().child(picture))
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

    // A device can have a very long name.
    fn brief(&self) -> bool {
        true
    }

    fn names(&self) -> Vec<String> {
        // What tells two of one name apart can be as long as a name.
        let things = self.model.things.iter();
        things
            .flat_map(|it| [string(&it.told.name), self.voice().apart(it)])
            .collect()
    }

    fn seen(&self, engine: &Engine) {
        self.seen.set(Seen {
            narrow: !engine.page_seen(),
            focus: Some(engine.focus()),
            field: engine.field_id().filter(|_| engine.focus() == Focus::Field),
            called: engine.marked().map(called),
            editing: engine.edit().is_some(),
        });
    }

    fn asks(&self, _: &Engine, meant: Meant) -> String {
        self.would_ask(meant)
    }

    fn lost(&mut self, meant: Meant) -> Option<Vec<Act>> {
        self.came_late(meant)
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
