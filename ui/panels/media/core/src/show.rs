//! What the panel shows, read from the record: how each row stands, what the large
//! button does, the line of time, and the sentence at the bottom. Whoever draws the
//! panel puts words and signs to it.

use crate::model::{Doing, Model, Next, Player, Service};
use crate::seam::{Buttons, Kind, PlayerId, Rules};
use crate::text::Text;
use crate::time::{next_second, seconds, share, step_of_marks};

/// What the owner can want.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Wish {
    /// Play, or pause: whichever the large button says.
    PlayOrPause,
    /// Pause everything.
    PauseAll,
    /// Ask how a player stands of which nobody knows.
    Check,
    /// The piece before.
    Previous,
    /// The next piece.
    Next,
    /// So many seconds on, or back if below 0.
    Hop(i64),
    /// Choose another place.
    Aim,
    /// Go to the place that was chosen.
    Jump,
    /// Show the window.
    Raise,
    /// Open the Audio panel at this player.
    Audio,
    /// Keep the chosen player on the bar, or let the bar follow.
    KeepHere,
    /// Let the bar follow, or keep the player that has it.
    FollowOrNot,
    /// The side buttons on the bar.
    Buttons(Buttons),
    /// Read all players anew.
    Read,
    /// Whether short sounds take the bar.
    ShortOnBar(bool),
    /// Up to how many seconds a sound is short.
    ShortUpTo(u32),
    /// Whether short sounds are shown.
    ShowShort(bool),
}

/// Why something cannot be done now.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Why {
    /// The daemon does not answer.
    Down,
    /// No player is open.
    NoPlayer,
    /// No player is chosen.
    NotChosen,
    /// Only short sounds are here, and they do not take the bar.
    OnlyShort,
    /// This player was closed.
    Closed(PlayerId),
    /// This player cannot be started from here.
    NoPlay(PlayerId),
    /// This player cannot be paused from here.
    NoPause(PlayerId),
    /// This player has no window to show.
    NoWindow(PlayerId),
    /// This player gives no piece before.
    NoPrevious(PlayerId),
    /// This player gives no next piece.
    NoNext(PlayerId),
    /// This player allows no other place.
    NoSeek(PlayerId),
    /// The length was not told, so there is no place to choose.
    NoLength,
    /// No place is being chosen.
    NoAim,
    /// It is at its end.
    AtEnd,
    /// It is at its start.
    AtStart,
    /// It is being paused already.
    Pausing,
    /// Something is under way.
    Busy(Doing),
    /// The players are being read.
    Reading,
    /// Nothing plays.
    Quiet,
    /// Nothing waits for an answer.
    NoDoubt,
    /// It was paused a moment ago; another press plays.
    JustPaused,
    /// It began a moment ago; another press pauses.
    JustPlayed(PlayerId),
    /// It has taken the bar a moment ago.
    JustTook(PlayerId),
    /// It came to its end a moment ago; another press plays it again.
    JustEnded(PlayerId),
}

/// What the panel says when something has happened.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Word {
    /// Why something was not done.
    Why(Why),
    /// A player is paused; another one still plays, or may.
    Paused {
        /// Its title.
        name: Text,
        /// The second at which it stands.
        at: Option<u64>,
        /// Another one that still plays.
        still: Option<Text>,
    },
    /// So many are paused.
    PausedMany {
        /// How many.
        count: usize,
        /// One that still plays.
        still: Option<Text>,
    },
    /// A player plays.
    Plays {
        /// Its title.
        name: Text,
        /// Others that play too: how many, and the first of them.
        others: usize,
        /// The title of the first.
        other: Option<Text>,
    },
    /// Another piece is there, and paused.
    IsPaused(Text),
    /// A jump has landed.
    At {
        /// The title.
        name: Text,
        /// The second.
        at: u64,
    },
    /// It went on or back.
    Stepped {
        /// The title.
        name: Text,
        /// So many seconds.
        by: i64,
    },
    /// Another piece began by itself; what was meant for the one before is dropped.
    Began(Text),
    /// It was started in its own window.
    StartedElsewhere(Text),
    /// It was paused in its own window.
    PausedElsewhere(Text),
    /// It has come to its end.
    Ended(Text),
    /// A player was closed.
    Closed {
        /// The program.
        app: Text,
        /// It was kept on the bar, which follows again.
        follows: bool,
        /// Something that was begun is dropped.
        lost: bool,
    },
    /// This one is kept on the bar.
    Keeps(Text),
    /// The bar follows what plays; this one has it.
    Follows(Option<Text>),
    /// The side buttons on the bar are set.
    ButtonsAre(Buttons, bool),
    /// The rules of short sounds are set.
    RulesAre(Rules),
    /// Short sounds are shown, or not.
    ShowsShort(bool),
    /// The players were read.
    Read,
    /// The players were read, and there is none.
    ReadNone,
    /// The daemon answers again.
    Back,
    /// The daemon does not answer.
    Gone,
    /// No news has come since this minute.
    Silent(u32),
    /// Nobody knows whether this one obeyed.
    NotSure {
        /// Its title.
        name: Text,
        /// It was to play.
        play: bool,
    },
    /// The player would not.
    NotDone(Text),
    /// No answer came.
    NoAnswer,
    /// Enter, where the player is already.
    Stays(Option<u64>),
    /// The aim was given up.
    NothingJumped,
}

/// How a player stands.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Stand {
    /// It plays.
    Plays,
    /// It is paused.
    Paused,
    /// It is at its end.
    Ended,
    /// It played when news last came.
    Played,
    /// It was paused when news last came.
    WasPaused,
    /// Nobody knows.
    Doubted,
    /// It is being started.
    Starting,
    /// It is being paused.
    Pausing,
    /// It was closed.
    Closed,
}

/// The mark on the row that has the bar.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum OnBar {
    /// Another one has it.
    No,
    /// It has it, because it began last.
    Follows,
    /// It is kept there by hand.
    Kept,
}

/// A row.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct RowNow {
    /// How it stands.
    pub stand: Stand,
    /// It surely plays now.
    pub lit: bool,
    /// The second at which it is.
    pub place: Option<u64>,
    /// How many thousandths are played.
    pub share: Option<u32>,
    /// Something was asked of it.
    pub busy: bool,
    /// Whether it has the bar.
    pub bar: OnBar,
    /// It is a short sound.
    pub short: bool,
}

/// What the page is about.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Stage {
    /// Nothing is known yet.
    New,
    /// The daemon does not answer.
    Down,
    /// No player is open.
    Empty,
    /// There are only short sounds, and the settings hide them.
    Hidden(usize),
    /// There are players.
    Players,
}

/// What the large button does.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Main {
    /// Asks the daemon again.
    AskAgain,
    /// Looks for players again.
    LookAgain,
    /// Opens the settings, which hide what there is.
    Settings,
    /// Pauses.
    Pause,
    /// Pauses again: nobody knows whether it worked.
    PauseAgain,
    /// Plays.
    Play,
    /// Plays from the start.
    PlayAgain,
}

/// The large figures.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Figures {
    /// Nobody told the place.
    Unknown,
    /// The place; lit if it plays.
    Now(u64, bool),
    /// The place that is being chosen, and how far that is from here, if known.
    Aimed(u64, Option<i64>),
    /// The place that was asked for.
    Asked(u64),
}

/// The mark on the line of time.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Mark {
    /// Where the player is.
    Here,
    /// The place that is being chosen, in seconds.
    Aim(u64),
    /// The place that was asked for, in seconds.
    Asked(u64),
    /// There is none: the player is closed, or its place is not known.
    None,
}

/// The line of time.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct LineNow {
    /// The length in seconds; `None` for a line without an end.
    pub length: Option<u64>,
    /// Where the player is, in milliseconds.
    pub now: Option<u64>,
    /// The mark.
    pub mark: Mark,
    /// It surely plays.
    pub lit: bool,
    /// The seconds between two small marks.
    pub step: u64,
    /// It can be moved.
    pub moves: bool,
}

/// The colour of the sentence at the bottom.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Colour {
    /// None.
    Plain,
    /// Something is under way.
    Busy,
    /// Something is not as it should be.
    Warn,
    /// Nothing works.
    Bad,
}

/// The sentence at the bottom.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Say {
    /// The daemon does not answer.
    Down,
    /// Something is under way.
    Doing(Doing),
    /// The players are read.
    Reading,
    /// This player may still play.
    MayPlay(PlayerId),
    /// The chosen player was closed; it stood at this second.
    Closed(PlayerId, Option<u64>),
    /// The chosen player was closed; so many others play, and this is the first.
    ClosedOthers(PlayerId, PlayerId, usize),
    /// No news since this minute of the day.
    Silent(u32),
    /// Others play: the first, how many, and whether the chosen one plays too.
    Others(PlayerId, usize, bool),
    /// Nothing special: see [`Rest`].
    Rest(Rest),
}

/// The sentence while there is nothing special to say.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Rest {
    /// No player is open.
    NoPlayer,
    /// So many short sounds are hidden.
    Hidden(usize),
    /// A short sound does not take the bar by itself.
    Short,
    /// Who the chosen piece is by. The narrow list says this.
    By(PlayerId),
    /// It has the bar.
    HasBar,
    /// It is kept on the bar.
    KeepsBar,
    /// Another one has the bar, or is kept there.
    OtherHas(PlayerId, bool),
    /// Nobody has it.
    BarEmpty,
}

/// The line at the bottom.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Bottom {
    /// What it says.
    pub say: Say,
    /// Its colour.
    pub colour: Colour,
    /// How many Alt X would pause, if the line offers it.
    pub stop: Option<usize>,
    /// The line offers Alt K.
    pub check: bool,
}

/// What the media keys and the side buttons do.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Keys {
    /// The outer ones go by 30 seconds.
    pub seconds: bool,
    /// The middle one pauses.
    pub pauses: bool,
    /// The first one works.
    pub back: bool,
    /// The middle one works.
    pub middle: bool,
    /// The last one works.
    pub on: bool,
}

/// Do the side buttons go by 30 seconds?
pub fn by_seconds(buttons: Buttons, kind: Kind) -> bool {
    match buttons {
        Buttons::Automatic => !matches!(kind, Kind::Music),
        Buttons::Tracks => false,
        Buttons::Seconds => true,
    }
}

impl Model {
    /// What the page is about.
    pub fn stage(&self) -> Stage {
        match self.service {
            Service::New => Stage::New,
            Service::Down { .. } => Stage::Down,
            _ => {
                if self.players.is_empty() {
                    Stage::Empty
                } else if self.first_shown().is_none() {
                    Stage::Hidden(self.players.len())
                } else {
                    Stage::Players
                }
            }
        }
    }

    /// How a player stands.
    pub fn stand(&self, p: &Player) -> Stand {
        if p.closed {
            Stand::Closed
        } else if p.is_doubted() {
            Stand::Doubted
        } else if self.is_starting(p.id) {
            Stand::Starting
        } else if self.is_pausing(p.id) {
            Stand::Pausing
        } else if self.is_silent() {
            if p.plays {
                Stand::Played
            } else {
                Stand::WasPaused
            }
        } else if p.plays {
            Stand::Plays
        } else if self.is_at_end(p) {
            Stand::Ended
        } else {
            Stand::Paused
        }
    }

    /// Whether a player has the bar.
    pub fn on_bar(&self, p: &Player) -> OnBar {
        if !self.has_bar(p.id) {
            OnBar::No
        } else if self.kept.is_some() {
            OnBar::Kept
        } else {
            OnBar::Follows
        }
    }

    /// A row.
    pub fn row(&self, p: &Player) -> RowNow {
        let place = self.place(p);
        RowNow {
            stand: self.stand(p),
            lit: self.surely_plays(p),
            place: match place {
                Some(place) => Some(seconds(place)),
                None => None,
            },
            share: match place {
                Some(place) if !p.closed => share(place, p.length),
                _ => None,
            },
            busy: self.is_part_of_errand(p.id),
            bar: self.on_bar(p),
            short: self.is_short(p),
        }
    }

    /// What the large button does.
    pub fn main(&self) -> Main {
        if self.is_down() {
            return Main::AskAgain;
        }
        let Some(p) = self.here() else {
            return match self.stage() {
                Stage::Hidden(_) => Main::Settings,
                _ => Main::LookAgain,
            };
        };
        if p.is_doubted() {
            Main::PauseAgain
        } else if self.is_loud(p) {
            Main::Pause
        } else if self.is_at_end(p) {
            Main::PlayAgain
        } else {
            Main::Play
        }
    }

    /// The large figures.
    pub fn figures(&self, p: &Player) -> Figures {
        let place = self.place(p);
        if let Some(aim) = self.aim {
            if aim.player == p.id {
                let far = match place {
                    Some(place) if !self.is_silent() && !p.is_doubted() => {
                        Some((aim.to as i64).saturating_sub(seconds(place) as i64))
                    }
                    _ => None,
                };
                return Figures::Aimed(aim.to, far);
            }
        }
        if let Some(to) = self.goes_to(p) {
            return Figures::Asked(seconds(to));
        }
        match place {
            Some(place) => Figures::Now(seconds(place), self.surely_plays(p)),
            None => Figures::Unknown,
        }
    }

    /// The line of time.
    pub fn line(&self, p: &Player) -> LineNow {
        let length = p.length_s();
        let mut mark = match self.goes_to(p) {
            Some(to) => Mark::Asked(seconds(to)),
            None => {
                if p.closed || p.spot.is_none() || length.is_none() {
                    Mark::None
                } else {
                    Mark::Here
                }
            }
        };
        if let Some(aim) = self.aim {
            if aim.player == p.id {
                mark = Mark::Aim(aim.to);
            }
        }
        // While another place is meant, one that is only remembered would mislead.
        let hide = !matches!(mark, Mark::Here | Mark::None) && (self.is_silent() || p.is_doubted());
        LineNow {
            length,
            now: if hide { None } else { self.place(p) },
            mark,
            lit: self.surely_plays(p),
            step: match length {
                Some(length) => step_of_marks(length),
                None => 0,
            },
            moves: p.can.seek && !p.closed && length.is_some(),
        }
    }

    /// What the media keys do now: for the player that has the bar.
    pub fn keys(&self) -> Option<Keys> {
        if self.is_down() {
            return None;
        }
        match self.bar {
            Some(id) => match self.player(id) {
                Some(p) => Some(self.keys_of(p, p.buttons)),
                None => None,
            },
            None => None,
        }
    }

    /// What the buttons on the bar would do for a player, if they were set so.
    pub fn keys_of(&self, p: &Player, buttons: Buttons) -> Keys {
        let seconds = by_seconds(buttons, p.kind);
        let pauses = p.plays || p.is_doubted();
        Keys {
            seconds,
            pauses,
            back: if seconds { p.can.seek } else { p.can.previous },
            middle: if pauses { p.can.pause } else { p.can.play },
            on: if seconds { p.can.seek } else { p.can.next },
        }
    }

    /// The line at the bottom. `apart`: the large button cannot be pressed with
    /// Enter now, so the line offers Alt X also where Enter would do the same.
    /// `narrow`: only the list is seen.
    pub fn bottom(&self, narrow: bool, apart: bool) -> Bottom {
        if self.is_down() && self.reading.is_none() {
            return Bottom {
                say: Say::Down,
                colour: Colour::Bad,
                stop: None,
                check: false,
            };
        }
        let stoppable = self.stoppable();
        let mut stop = None;
        let alone = match stoppable.get(0) {
            Some(first) => stoppable.len() == 1 && self.is_chosen(*first),
            None => true,
        };
        let same_as_enter =
            alone && !apart && matches!(self.main(), Main::Pause | Main::PauseAgain);
        if !stoppable.is_empty() && !same_as_enter {
            stop = Some(stoppable.len());
        }
        if let Some(errand) = &self.errand {
            if matches!(self.next, Some(Next::Pause(_))) {
                stop = None;
            }
            return Bottom {
                say: Say::Doing(errand.doing),
                colour: Colour::Busy,
                stop,
                check: false,
            };
        }
        if self.reading.is_some() {
            return Bottom {
                say: Say::Reading,
                colour: Colour::Busy,
                stop,
                check: self.doubted().is_some(),
            };
        }
        if let Some(player) = self.doubted() {
            return Bottom {
                say: Say::MayPlay(player),
                colour: Colour::Warn,
                stop,
                check: true,
            };
        }
        let (others, first) = self.others();
        let mut colour = Colour::Warn;
        let say = match (self.here(), self.service, first) {
            (Some(p), _, Some(first)) if p.closed => Say::ClosedOthers(p.id, first, others),
            (Some(p), _, None) if p.closed => Say::Closed(
                p.id,
                match self.place(p) {
                    Some(place) => Some(seconds(place)),
                    None => None,
                },
            ),
            (_, Service::Silent { minute, .. }, _) => Say::Silent(minute),
            (here, _, Some(first)) => {
                colour = Colour::Plain;
                let too = match here {
                    Some(p) => self.is_loud(p),
                    None => false,
                };
                Say::Others(first, others, too)
            }
            _ => {
                colour = Colour::Plain;
                Say::Rest(self.rest(narrow))
            }
        };
        Bottom {
            say,
            colour,
            stop,
            check: false,
        }
    }

    /// Those that play beside the chosen one: how many, and the first.
    pub fn others(&self) -> (usize, Option<PlayerId>) {
        let loud = self.loud();
        let mut count: usize = 0;
        let mut first = None;
        let mut i = 0;
        while i < loud.len() {
            if let Some(id) = loud.get(i) {
                if !self.is_chosen(*id) {
                    count = count.saturating_add(1);
                    if first.is_none() {
                        first = Some(*id);
                    }
                }
            }
            i = i.saturating_add(1);
        }
        (count, first)
    }

    /// The sentence while there is nothing special to say.
    fn rest(&self, narrow: bool) -> Rest {
        let Some(p) = self.here() else {
            return match self.stage() {
                Stage::Hidden(count) => Rest::Hidden(count),
                _ => Rest::NoPlayer,
            };
        };
        if self.is_short(p) && !self.rules.short_on_bar && !self.has_bar(p.id) {
            return Rest::Short;
        }
        if narrow {
            return Rest::By(p.id);
        }
        match self.bar {
            None => Rest::BarEmpty,
            Some(bar) if bar == p.id => {
                if self.kept.is_some() {
                    Rest::KeepsBar
                } else {
                    Rest::HasBar
                }
            }
            Some(bar) => Rest::OtherHas(bar, self.kept.is_some()),
        }
    }

    /// When something is due by itself: the shown second of a player changes, or
    /// something has taken too long.
    pub fn due(&self) -> Option<u64> {
        let mut due = None;
        if let Some(errand) = &self.errand {
            due = sooner(due, Some(errand.until));
        }
        if let Some(reading) = self.reading {
            due = sooner(due, Some(reading.until));
        }
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get(i) {
                if let (true, Some(spot)) = (self.surely_plays(p), p.spot) {
                    let next = next_second(spot, p.speed, p.length, self.moment.now);
                    due = sooner(due, next);
                }
            }
            i = i.saturating_add(1);
        }
        due
    }
}

/// The earlier one of two moments.
fn sooner(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(x), Some(y)) => {
            if x < y {
                a
            } else {
                b
            }
        }
        (Some(_), None) => a,
        _ => b,
    }
}
