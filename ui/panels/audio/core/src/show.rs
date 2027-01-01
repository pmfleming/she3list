//! What there is to see and to say, as facts. The panel puts them into words.

use crate::gate::Gate;
use crate::model::{Doing, Goes, Model, Service, Thing, is};
use crate::seam::{Kind, Setting, ThingId};
use crate::text::Text;

/// Why something cannot be done now.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Why {
    /// The sound service does not answer.
    Down,
    /// Nothing is chosen.
    Nothing,
    /// Everything is being read already.
    Reading,
    /// Something else is under way: [`Model::errand`].
    Busy,
    /// A microphone is being opened or shut.
    Turning,
    /// Every microphone is being shut already.
    Shutting,
    /// It is in use already.
    InUse,
    /// The daemon cannot do that yet.
    NotYet,
    /// Nothing is plugged in there.
    EmptySocket,
    /// The daemon has not come so far yet.
    Ahead,
    /// The daemon knows only steps.
    OnlySteps,
    /// It is a program. Alt E sends it.
    IsProgram,
    /// It is a microphone. Alt W opens and shuts it.
    IsMicrophone,
    /// It is not connected by Bluetooth.
    NotBluetooth,
    /// A program never is.
    ProgramNoBluetooth,
    /// Only programs are sent.
    OnlyPrograms,
    /// This one does not play.
    OnlyListens,
    /// There is no output.
    NoOutput,
    /// There is no microphone.
    NoMicrophone,
    /// Call quality is off in the settings, and with it the microphones of headsets.
    CallsOff,
    /// Its level is not known.
    NoLevel,
    /// The daemon tells no level of a microphone.
    NoMicrophoneLevel,
    /// It is not known whether it is muted.
    MuteUnknown,
    /// Its level was not confirmed. Alt K reads it.
    Unsure,
    /// It is at 0% already.
    AtNothing,
    /// It is at 100% or more already.
    AtMost,
    /// Nothing is in call quality.
    NoCall,
    /// There is no other microphone.
    NoOther,
    /// Nothing waits to be read.
    NothingUnsure,
    /// It is so already.
    Same,
    /// Something has just changed by itself.
    JustChanged,
    /// The microphone was shut a moment ago.
    ShutJustNow,
    /// It was muted a moment ago, by something else.
    MutedJustNow,
}

/// Something to say. The texts are names.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Word {
    /// Why something was not done.
    Why(Why),
    /// The sound service does not answer.
    Gone,
    /// It answers again.
    Back,
    /// Everything was read.
    Read,
    /// It could not be read.
    NotRead,
    /// A level holds.
    LevelIs {
        /// Of what.
        name: Text,
        /// So much.
        level: u32,
        /// It is an output or a program, and muted.
        muted: bool,
        /// It is a microphone, and stands so.
        gate: Option<Gate>,
        /// It was muted, and sounds again.
        again: bool,
    },
    /// A level was refused; it is this one.
    LevelRefused(Text, Option<u32>),
    /// This level was in the hand, and cannot be asked for now. It is not kept.
    LevelDropped(u32, Why),
    /// Nobody knows whether this level holds.
    LevelUnsure(Text, u32),
    /// Something else has muted this while its level was in the hand. The hand is empty now.
    MutedElsewhere(Text),
    /// Something else has set a level while the pointer held it. The pointer holds nothing now.
    LevelElsewhere {
        /// Of what.
        name: Text,
        /// So much it is now.
        level: u32,
    },
    /// A microphone is open; so many listen.
    Opened(Text, usize),
    /// So many microphones were shut; this was one of them.
    Shut(Text, usize),
    /// The microphone in use changed before it was opened, and the daemon says that it
    /// opened none.
    NothingOpened,
    /// Opening it (`true`) or shutting it was refused.
    GateRefused(Text, bool),
    /// Nobody knows whether it was opened (`true`) or shut.
    GateUnsure(Text, bool),
    /// It was read whether this microphone is open.
    GateIs(Text, bool),
    /// Something else has opened it.
    OpenedElsewhere(Text),
    /// Something else has shut it.
    ShutElsewhere(Text),
    /// The sound is on this output now.
    SoundOn {
        /// Its name.
        name: Text,
        /// Its level.
        level: Option<u32>,
        /// It is muted.
        muted: bool,
    },
    /// This microphone is in use now.
    ListensWith {
        /// Its name.
        name: Text,
        /// It is, or may be, open.
        open: bool,
        /// It has brought call quality.
        call: bool,
    },
    /// Music quality is back. `true` if the microphone is, or may be, open.
    MusicBack(bool),
    /// Something is muted or not any more.
    Muted {
        /// Its name.
        name: Text,
        /// It is muted.
        muted: bool,
        /// Its level.
        level: Option<u32>,
    },
    /// A program goes there now.
    Sent {
        /// Its name.
        name: Text,
        /// The output.
        to: Text,
        /// It follows; it does not stay there.
        follows: bool,
    },
    /// A setting stands so now.
    Setting(Setting, bool),
    /// Empty sockets are listed now, or not any more.
    Sockets(bool),
    /// This was refused. The names are those of the thing and of its goal.
    NotDone(Doing, Text, Text),
    /// Nobody knows whether this was done.
    NoAnswer(Doing, Text, Text),
    /// A device was connected. `true` if it has a microphone, and that is shut.
    Came(Text, bool),
    /// This headset drops to call quality, at once if `true`.
    BringsCalls(Text, bool),
}

/// What the panel shows at all.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Stage {
    /// Nothing is known yet.
    New,
    /// The sound service does not answer.
    Down,
    /// The things.
    Things,
}

/// The right end of a row.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum End {
    /// Its level, if it is known.
    Level(Option<u32>),
    /// A level that was asked for.
    Asked(u32),
    /// A level that was not confirmed.
    Unsure(Option<u32>),
    /// It is muted.
    Muted,
    /// It rests.
    Paused,
    /// A microphone, and how it stands.
    Gate(Gate),
    /// A socket, and it says that nothing is in it.
    Empty,
    /// It is being opened.
    Opening,
    /// It is being shut.
    Shutting,
}

/// How a program stays where it is.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Pin {
    /// It goes with the sound.
    None,
    /// It stays on one output.
    Stays,
    /// It waits for one that is not here.
    Waits,
}

/// What the line at the bottom says while nothing has just happened.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Bottom {
    /// Nothing is known yet.
    New,
    /// The sound service does not answer.
    Down,
    /// Something is under way: [`Model::errand`].
    Errand,
    /// A microphone opens (`true`) or all shut.
    Turning(bool),
    /// Everything is being read.
    Reading,
    /// This level of the chosen thing was asked for.
    Asking(u32),
    /// It is not known whether this microphone is open.
    UnsureGate(ThingId),
    /// It is not known whether a level holds. This is the last that was told.
    UnsureLevel(ThingId, Option<u32>),
    /// There is no output.
    NoOutput,
    /// Something went: [`Model::went`].
    Went,
    /// There is nothing at all.
    Empty,
    /// Nothing special. What the chosen thing does is said.
    Rest,
}

/// How a line sounds.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Colour {
    /// Plain.
    Plain,
    /// Something is under way.
    Busy,
    /// Something needs a look.
    Warn,
    /// Something is broken.
    Bad,
}

impl Bottom {
    /// Its colour.
    pub fn colour(self) -> Colour {
        match self {
            Bottom::New | Bottom::Empty | Bottom::Rest => Colour::Plain,
            Bottom::Errand | Bottom::Turning(_) | Bottom::Reading | Bottom::Asking(_) => {
                Colour::Busy
            }
            Bottom::UnsureGate(_) | Bottom::UnsureLevel(..) | Bottom::NoOutput | Bottom::Went => {
                Colour::Warn
            }
            Bottom::Down => Colour::Bad,
        }
    }
}

impl Model {
    /// What is shown at all.
    pub fn stage(&self) -> Stage {
        match self.service {
            Service::New => Stage::New,
            Service::Down => Stage::Down,
            Service::Well | Service::Lost(_) => Stage::Things,
        }
    }

    /// The right end of a thing's row.
    pub fn end(&self, thing: &Thing) -> End {
        let id = thing.id;
        if thing.told.kind == Kind::Microphone {
            if let Some(turning) = self.turning {
                if turning.id == id {
                    return if turning.open {
                        End::Opening
                    } else {
                        End::Shutting
                    };
                }
            }
            let gate = self.gate(id);
            // One that is open is that before all else.
            if gate == Gate::Shut && thing.told.empty {
                return End::Empty;
            }
            return End::Gate(gate);
        }
        let muted = thing.told.muted == Some(true);
        if self.is_level_unsure(id) && !muted {
            return End::Unsure(self.told_level(id));
        }
        if thing.told.paused {
            End::Paused
        } else if muted {
            End::Muted
        } else {
            match self.wait(id) {
                Some(wait) if !self.is_held(id) => End::Asked(wait.level),
                _ if thing.told.empty && !self.is_held(id) => End::Empty,
                _ => End::Level(self.level(id)),
            }
        }
    }

    /// Is its level in the hand?
    pub fn is_held(&self, id: ThingId) -> bool {
        match &self.hand {
            Some(hand) => hand.id == id,
            None => false,
        }
    }

    /// See [`Pin`].
    pub fn pin(&self, thing: &Thing) -> Pin {
        match self.goes(thing) {
            Goes::Follows => Pin::None,
            Goes::To(_) => Pin::Stays,
            Goes::Away => Pin::Waits,
        }
    }

    /// Is something heard of this program where it is?
    pub fn sounds(&self, thing: &Thing) -> bool {
        thing.told.muted == Some(false)
            && !thing.told.paused
            && self.level(thing.id) != Some(0)
            && self.place(thing).is_some()
    }

    /// Would a change of the chosen thing's level be heard now?
    pub fn is_heard(&self, id: ThingId) -> bool {
        let Some(thing) = self.thing(id) else {
            return false;
        };
        match thing.told.kind {
            Kind::Program => match self.place(thing) {
                Some(place) => !thing.told.paused && self.muted(place) == Some(false),
                None => false,
            },
            Kind::Output => {
                let all = self.playing_on(id);
                let mut i = 0;
                while i < all.len() {
                    if let Some(one) = all.get(i) {
                        if self.muted(*one) == Some(false) {
                            return true;
                        }
                    }
                    i = i.saturating_add(1);
                }
                false
            }
            Kind::Microphone => false,
        }
    }

    /// The programs that would move to this output if it were used: they follow, or wait
    /// for it.
    pub fn would_move(&self, id: ThingId) -> Vec<ThingId> {
        let mut out = Vec::new();
        if self.kind(id) != Some(Kind::Output) || self.is_used(id) {
            return out;
        }
        let all = self.players();
        let mut i = 0;
        while i < all.len() {
            if let Some(one) = all.get(i) {
                if let Some(thing) = self.thing(*one) {
                    if !matches!(self.goes(thing), Goes::To(_)) && !is(self.place(thing), id) {
                        out.push(*one);
                    }
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// What the line at the bottom says: the first thing that holds.
    pub fn bottom(&self) -> Bottom {
        match self.stage() {
            Stage::New => return Bottom::New,
            Stage::Down => return Bottom::Down,
            Stage::Things => {}
        }
        if self.errand.is_some() {
            return Bottom::Errand;
        }
        if let Some(turning) = self.turning {
            return Bottom::Turning(turning.open);
        }
        if self.reading.is_some() {
            return Bottom::Reading;
        }
        if let Some(id) = self.chosen {
            if !self.is_held(id) {
                if let Some(wait) = self.wait(id) {
                    return Bottom::Asking(wait.level);
                }
            }
        }
        if let Some(id) = self.first_in_doubt() {
            return Bottom::UnsureGate(id);
        }
        if let Some(unsure) = self.unsure_levels.get(0) {
            return Bottom::UnsureLevel(unsure.id, self.told_level(unsure.id));
        }
        if self.listed().is_empty() {
            return Bottom::Empty;
        }
        if let Some(went) = &self.went {
            if self.is_told_here(went.output || went.microphone) {
                return Bottom::Went;
            }
        }
        if self.output.is_none() {
            return Bottom::NoOutput;
        }
        Bottom::Rest
    }

    /// What went concerns the devices in use and the programs, not a device that lies
    /// beside.
    fn is_told_here(&self, used: bool) -> bool {
        match self.this() {
            Some(thing) => thing.told.kind == Kind::Program || !used || self.is_used(thing.id),
            None => true,
        }
    }
}
