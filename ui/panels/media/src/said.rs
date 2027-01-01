//! What the core tells, in words.

use frame::words::Words;
use kit::because;
use kit::reason::{Because, Name, Reason};
use kit_core::core::say::Tone;
use kit_core::desk::words::string;
use media_core::model::{Doing, Model, Player};
use media_core::news::Turn;
use media_core::seam::{Buttons, Kind, PlayerId, Rules};
use media_core::show::{Rest, Say, Stand, Why, Word};
use media_core::text::Text;
use media_core::time::parts_of;

/// A time as the owner reads and types it.
pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = parts_of(seconds);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A time of day, from the minute of the day.
pub fn hour(minute: u32) -> String {
    format!("{:02}:{:02}", minute / 60 % 24, minute % 60)
}

/// The panel's words and its record, which is all a sentence needs.
#[derive(Clone, Copy)]
pub struct Voice<'a> {
    pub words: &'a Words,
    pub model: &'a Model,
}

impl Voice<'_> {
    fn say(&self, text: &str) -> String {
        self.words.say(text)
    }

    fn because(&self, because: Because) -> Reason {
        self.words.because(because, [])
    }

    fn because_of<const NAMES: usize>(
        &self,
        because: Because<NAMES>,
        names: [&dyn Name; NAMES],
    ) -> Reason {
        self.words.because(because, names)
    }

    fn fill(&self, sentence: &str, parts: &[&str]) -> String {
        self.words.fill(sentence, parts)
    }

    /// What a player plays, or its own name if it does not say.
    pub fn name(&self, player: &Player) -> String {
        if player.title.is_empty() {
            string(&player.app)
        } else {
            string(&player.title)
        }
    }

    fn name_of(&self, id: PlayerId) -> String {
        self.model
            .player(id)
            .map_or_else(String::new, |it| self.name(it))
    }

    fn app_of(&self, id: PlayerId) -> String {
        let player = self.model.player(id);
        player.map_or_else(String::new, |it| string(&it.app))
    }

    /// The player, and the program it is in.
    pub fn service(&self, player: &Player) -> String {
        let app = string(&player.app);
        if player.via.is_empty() {
            app
        } else {
            self.fill("{} in {}", &[&app, &string(&player.via)])
        }
    }

    /// The kind of what it plays.
    pub fn kind(&self, player: &Player) -> String {
        self.say(match player.kind {
            _ if self.model.is_short(player) => "Short sound",
            Kind::Unknown => "Kind not told",
            Kind::Music => "Music",
            Kind::Podcast => "Podcast",
            Kind::Book => "Audiobook",
            Kind::Film => "Video",
        })
    }

    /// How it stands.
    pub fn stand(&self, player: &Player) -> String {
        self.say(match self.model.stand(player) {
            Stand::Plays => "Playing",
            Stand::Paused => "Paused",
            Stand::Ended => "At its end",
            Stand::Played => "Was playing",
            Stand::WasPaused => "Was paused",
            Stand::Doubted => "Not confirmed",
            Stand::Starting => "Starting",
            Stand::Pausing => "Pausing",
            Stand::Closed => "Closed",
        })
    }

    /// "30 s back"
    fn step(&self, by: i64) -> Reason {
        let far = by.unsigned_abs().to_string();
        let way = if by < 0 {
            because!("{} s back")
        } else {
            because!("{} s on")
        };
        self.because_of(way, [&far])
    }

    /// What is under way. It is also why something else has to wait.
    pub fn doing(&self, doing: Doing) -> Reason {
        let players: Vec<PlayerId> = match &self.model.errand {
            Some(errand) => errand.parts.iter().filter_map(|it| it.player).collect(),
            None => Vec::new(),
        };
        let name = players.first().map(|id| self.name_of(*id));
        let app = players.first().map(|id| self.app_of(*id));
        let (name, app) = (name.unwrap_or_default(), app.unwrap_or_default());
        match doing {
            Doing::Pausing => match players.len() {
                0 | 1 => self.because_of(because!("Pausing {}"), [&name]),
                2 => self.because(because!("Pausing both")),
                all => self.because_of(because!("Pausing all {}"), [&all.to_string()]),
            },
            Doing::Starting => self.because_of(because!("Starting {}"), [&name]),
            Doing::Going(to) => self.because_of(because!("Going to {}"), [&clock(to / 1000)]),
            Doing::Stepping(by) => self.step(by),
            Doing::Turning(true) => self.because_of(because!("Next in {}"), [&app]),
            Doing::Turning(false) => self.because_of(because!("Previous in {}"), [&app]),
            Doing::Keeping => self.because_of(because!("Keeping {}"), [&name]),
            Doing::Following => self.because(because!("Letting the bar follow")),
            Doing::Setting(_) => self.because(because!("Saving the bar buttons")),
            Doing::Ruling(_) => self.because(because!("Saving")),
            Doing::Checking => self.because_of(because!("Asking {}"), [&app]),
        }
    }

    /// Why something cannot be done.
    pub fn why(&self, why: Why) -> Reason {
        let of = |sentence, id| self.because_of(sentence, [&self.app_of(id)]);
        let named = |sentence, id| self.because_of(sentence, [&self.name_of(id)]);
        match why {
            Why::Down => self.because(because!("The media service does not answer")),
            Why::NoPlayer => self.because(because!("No player is open")),
            Why::NotChosen => self.because(because!("Nothing is selected")),
            Why::OnlyShort => self.because(because!("Only short sounds are here")),
            Why::Closed(id) => of(because!("{} was closed"), id),
            Why::NoPlay(id) => of(because!("{} cannot be started from here"), id),
            Why::NoPause(id) => of(because!("{} cannot be paused from here"), id),
            Why::NoWindow(id) => of(because!("{} has no window to show"), id),
            Why::NoPrevious(id) => of(because!("{} gives no previous"), id),
            Why::NoNext(id) => of(because!("{} gives no next"), id),
            Why::NoSeek(id) => of(because!("{} allows no other place"), id),
            Why::NoLength => self.because(because!("No length told, so no place to choose")),
            Why::NoAim => self.because(because!("Choose a place first: Alt T")),
            Why::AtEnd => self.because(because!("At its end already")),
            Why::AtStart => self.because(because!("At its start already")),
            Why::Pausing => self.because(because!("Pausing already")),
            Why::Busy(doing) => {
                let doing = self.doing(doing);
                self.words.within(doing, because!("Wait: {}"))
            }
            Why::Reading => self.because(because!("Looking already")),
            Why::Quiet => self.because(because!("Nothing plays")),
            Why::NoDoubt => self.because(because!("Nothing waits for an answer")),
            Why::JustPaused => self.because(because!("Paused just now · press again to play")),
            Why::JustPlayed(id) => named(because!("{} has just begun · press again to pause"), id),
            Why::JustEnded(id) => named(because!("{} has just ended · press again"), id),
            Why::JustTook(id) => named(because!("{} has just taken the bar"), id),
        }
    }

    /// Who else plays, after the end of a sentence.
    fn still(&self, sentence: String, still: Option<&Text>) -> String {
        let Some(name) = still else {
            return sentence;
        };
        let may = self.model.doubted().is_some();
        let more = if may {
            "{} · {} may still play"
        } else {
            "{} · {} still plays"
        };
        self.fill(more, &[&sentence, &string(name)])
    }

    /// Something that has happened, and how it sounds.
    pub fn word(&self, word: &Word) -> (String, Tone) {
        let with = |sentence, text: &Text| self.fill(sentence, &[&string(text)]);
        let good = |text| (text, Tone::Ok);
        let plain = |text| (text, Tone::Plain);
        let bad = |text| (text, Tone::Warn);
        match word {
            Word::Why(why) => (self.why(*why).text().to_string(), Tone::Why),
            Word::Paused { name, at, still } => {
                let name = string(name);
                let said = match at {
                    Some(at) => self.fill("{} paused at {}", &[&name, &clock(*at)]),
                    None => self.fill("{} paused", &[&name]),
                };
                good(self.still(said, still.as_ref()))
            }
            Word::PausedMany { count, still } => {
                let said = match count {
                    2 => self.say("Both paused"),
                    count => self.fill("All {} paused", &[&count.to_string()]),
                };
                good(self.still(said, still.as_ref()))
            }
            Word::Plays {
                name,
                others,
                other,
            } => {
                let name = string(name);
                good(match (others, other) {
                    (1, Some(other)) => {
                        self.fill("{} plays · {} plays too", &[&name, &string(other)])
                    }
                    (0, _) | (_, None) => self.fill("{} plays", &[&name]),
                    (others, _) => {
                        self.fill("{} plays · {} others too", &[&name, &others.to_string()])
                    }
                })
            }
            Word::IsPaused(name) => good(with("{} is paused", name)),
            Word::At { name, at } => good(self.fill("{} at {}", &[&string(name), &clock(*at)])),
            Word::Stepped { name, by } => {
                good(self.fill("{} · {}", &[&string(name), self.step(*by).text()]))
            }
            Word::Began(name) => plain(with("{} began · nothing jumped", name)),
            Word::StartedElsewhere(name) => plain(with("{} was started elsewhere", name)),
            Word::PausedElsewhere(name) => plain(with("{} was paused elsewhere", name)),
            Word::Ended(name) => plain(with("{} is at its end", name)),
            Word::Closed { app, follows, lost } => plain(with(
                match (follows, lost) {
                    (true, _) => "{} was closed · the bar follows again",
                    (false, true) => "{} was closed · nothing jumped",
                    (false, false) => "{} was closed",
                },
                app,
            )),
            Word::Keeps(name) => good(with("{} keeps the bar", name)),
            Word::Follows(name) => good(match name {
                Some(name) => with("The bar follows what plays · {}", name),
                None => self.say("The bar follows what plays"),
            }),
            Word::ButtonsAre(buttons, seconds) => good(self.say(match (buttons, seconds) {
                (Buttons::Automatic, true) => "Automatic: 30 seconds",
                (Buttons::Automatic, false) => "Automatic: tracks",
                (Buttons::Tracks, _) => "Always previous and next",
                (Buttons::Seconds, _) => "Always 30 seconds",
            })),
            Word::RulesAre(rules) => good(self.rules(*rules)),
            Word::ShowsShort(true) => good(self.say("Short sounds are shown")),
            Word::ShowsShort(false) => good(self.say("Short sounds are hidden")),
            Word::Read => good(self.say("Players read again")),
            Word::ReadNone => good(self.say("No player is open")),
            Word::Back => good(self.say("Media service is back")),
            Word::Gone => bad(self.say("Media service unavailable")),
            Word::Silent(minute) => {
                bad(self.fill("No news from the players since {}", &[&hour(*minute)]))
            }
            Word::NotSure { name, play } => bad(with(
                if *play {
                    "Starting {} was not confirmed"
                } else {
                    "Pausing {} was not confirmed"
                },
                name,
            )),
            Word::NotDone(app) if app.is_empty() => bad(self.say("It was not done")),
            Word::NotDone(app) => bad(with("{} did not do it", app)),
            Word::NoAnswer => bad(self.say("No answer came")),
            Word::Stays(Some(at)) => plain(self.fill("Stays at {}", &[&clock(*at)])),
            Word::Stays(None) | Word::NothingJumped => plain(self.say("Nothing jumped")),
        }
    }

    fn rules(&self, rules: Rules) -> String {
        let up_to = rules.short_s.to_string();
        let sentence = if rules.short_on_bar {
            "Short sounds take the bar · up to {} s"
        } else {
            "Short sounds leave the bar alone · up to {} s"
        };
        self.fill(sentence, &[&up_to])
    }

    /// The line at the bottom.
    pub fn bottom(&self, say: Say) -> String {
        match say {
            Say::Down => self.say("Media service unavailable"),
            Say::Doing(doing) => self.doing(doing).text().to_string(),
            Say::Reading => self.say("Looking for media players"),
            Say::MayPlay(id) => self.fill("{} may still play", &[&self.name_of(id)]),
            Say::Closed(id, at) => {
                let app = self.app_of(id);
                match at {
                    Some(at) => self.fill("{} was closed · it was at {}", &[&app, &clock(at)]),
                    None => self.fill("{} was closed", &[&app]),
                }
            }
            Say::ClosedOthers(id, first, others) => {
                let closed = self.fill("{} was closed", &[&self.app_of(id)]);
                let others = self.others(first, others, false);
                self.fill("{} · {}", &[&closed, &others])
            }
            Say::Silent(minute) => self.fill("No news since {} · F5 reads again", &[&hour(minute)]),
            Say::Others(first, others, too) => self.others(first, others, too),
            Say::Rest(rest) => self.rest(rest),
        }
    }

    fn others(&self, first: PlayerId, others: usize, too: bool) -> String {
        let name = self.name_of(first);
        let count = others.to_string();
        match (others, too) {
            (0 | 1, false) => self.fill("{} plays", &[&name]),
            (0 | 1, true) => self.fill("{} plays too", &[&name]),
            (_, false) => self.fill("{} play", &[&count]),
            (_, true) => self.fill("{} others play", &[&count]),
        }
    }

    fn rest(&self, rest: Rest) -> String {
        match rest {
            Rest::NoPlayer => self.say("No player is open"),
            Rest::Hidden(1) => self.say("1 short sound is hidden"),
            Rest::Hidden(count) => self.fill("{} short sounds are hidden", &[&count.to_string()]),
            Rest::Short => self.say("Short sound · does not take the bar by itself"),
            Rest::By(id) => self
                .model
                .player(id)
                .map_or_else(String::new, |it| self.by(it)),
            Rest::HasBar => self.say("Has the bar · it follows what plays"),
            Rest::KeepsBar => self.say("Keeps the bar until it closes"),
            Rest::OtherHas(id, true) => self.fill("{} keeps the bar", &[&self.name_of(id)]),
            Rest::OtherHas(id, false) => self.fill("{} has the bar", &[&self.name_of(id)]),
            Rest::BarEmpty => self.say("The bar is empty"),
        }
    }

    /// Who a piece is by, or where it plays if nobody told.
    fn by(&self, player: &Player) -> String {
        let told = [string(&player.artist), string(&player.album)];
        let told: Vec<_> = told.into_iter().filter(|it| !it.is_empty()).collect();
        if !told.is_empty() {
            return told.join(" · ");
        }
        let service = self.service(player);
        if player.length.is_some() {
            service
        } else {
            self.fill("{} · length not told", &[&service])
        }
    }

    /// What Alt X does.
    pub fn stop(&self, count: usize) -> String {
        match count {
            0 | 1 => self.say("pause"),
            2 => self.say("pause both"),
            count => self.fill("pause all {}", &[&count.to_string()]),
        }
    }

    /// What there is to say of the line of time while it has the marker.
    pub fn place(&self) -> String {
        match self.model.aim {
            None => self.say("Choose another place · or type it"),
            Some(aim) if aim.moved => self.fill("Aimed at {}", &[&clock(aim.to)]),
            Some(_) => self.say("Type 230 for 2:30"),
        }
    }

    /// What is said at the end of a turn. Some of it stands in the line at the bottom
    /// anyway, and only goes to the messages.
    pub fn turn(&self, turn: &Turn) -> Option<(String, Tone, bool)> {
        let word = turn.says.as_ref()?;
        let (text, tone) = self.word(word);
        let stands = matches!(word, Word::Gone | Word::Silent(_) | Word::NotSure { .. });
        Some((text, tone, !stands))
    }
}
