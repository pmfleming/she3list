//! The seam: what the panel is told, and what it asks for. Whoever connects a daemon
//! turns its messages into [`News`] and each [`Ask`] into one of its methods;
//! `../../SPECS.md`, section 2, says which.

use crate::text::Text;

/// The time of a call.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Now {
    /// A count of milliseconds that only goes up. Waits are measured by it.
    pub ms: u64,
    /// Milliseconds since 1970 by the clock on the wall, which can be set.
    pub utc: i64,
    /// How many minutes the clock on the wall is ahead of UTC.
    pub offset: i32,
}

/// The number of a pack, which it keeps as long as it is there.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct PackId(pub u32);

/// A power mode.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum Mode {
    Saver,
    Balanced,
    Performance,
}

/// A point of the way that the daemon foretells.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Bend {
    /// So many seconds after the reading.
    pub seconds: u32,
    /// The charge then, in per cent.
    pub percent: u32,
}

/// What the daemon foretells.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Outlook {
    /// This charge is reached so many seconds after the reading.
    Ends {
        /// The charge at the end, in per cent.
        target: u32,
        /// How long it takes from the reading on.
        seconds: u32,
    },
    /// It does not know yet.
    Estimating,
    /// Nothing changes, or nobody can say.
    Nothing,
}

/// Between these two a battery is kept while it is plugged in.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Limits {
    /// They are on.
    pub on: bool,
    /// Below this it charges again.
    pub resume: u32,
    /// Here charging stops.
    pub stop: u32,
    /// What the battery keeps to now, if that is something else.
    pub holds: Option<(u32, u32)>,
}

/// How far a calibration has come.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Phase {
    /// It is being emptied.
    Draining,
    /// It is being filled.
    Charging,
}

/// One battery of the computer.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Pack {
    /// Its number.
    pub id: PackId,
    /// What the kernel calls it.
    pub key: Text,
    /// Who made it, and what it is. Empty if that is not known.
    pub maker: Text,
    /// Its serial number. Empty if that is not known.
    pub serial: Text,
    /// What is in it, in milliwatt hours.
    pub energy: Option<i64>,
    /// What it holds when it is full.
    pub full: Option<i64>,
    /// What it held when it was new.
    pub new: Option<i64>,
    /// How often it was emptied and filled.
    pub cycles: Option<u32>,
    /// `None` if it has no limits.
    pub limits: Option<Limits>,
    /// It is being charged to 100% this one time.
    pub once: bool,
    /// The owner has paused charging.
    pub paused: bool,
    /// Charging can be paused.
    pub may_pause: bool,
    /// It can be calibrated.
    pub may_calibrate: bool,
    /// It is being calibrated.
    pub calibrates: Option<Phase>,
}

/// What happens to the mode at a level.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Does {
    /// It stays; the owner is only told.
    Keep,
    /// This one is switched on.
    Use(Mode),
}

/// A low charge at which something happens.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Level {
    /// It counts.
    pub on: bool,
    /// The charge, in per cent.
    pub at: u32,
    /// What happens to the mode.
    pub does: Does,
}

/// The levels, and whether the owner is told at the other end.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Levels {
    /// Low.
    pub low: Level,
    /// Critical, not above low.
    pub critical: Level,
    /// Tell when it has charged.
    pub full: bool,
}

/// The battery as a whole.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Battery {
    /// How full it is, in per cent.
    pub percent: u32,
    /// The computer is plugged in.
    pub plugged: bool,
    /// Milliwatts, more than 0 for what goes in. `None` if nobody knows.
    pub flow: Option<i64>,
    /// The strongest flow there ever was, in or out, in milliwatts and never less than 0.
    /// The charger and the battery decide it. `None` if nobody has told it.
    pub strongest: Option<i64>,
    /// What comes.
    pub outlook: Outlook,
    /// The way there: its points between the reading and the end, in their order. Empty if
    /// none are told, and then the way is straight.
    pub way: Vec<Bend>,
    /// When all this was read, in milliseconds since 1970.
    pub read: i64,
    /// The time of the last point of its history. The history is asked for again when
    /// this changes.
    pub newest: i64,
    /// Its parts. There can be none, if nobody has told any, and more than are shown, see
    /// [`PACKS`](crate::model::PACKS).
    pub packs: Vec<Pack>,
    /// Its levels.
    pub levels: Levels,
}

/// Why a mode does not give all it could.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Cause {
    /// It is too hot.
    Hot,
    /// The computer is on somebody's lap.
    Lap,
    /// Something else.
    Other,
}

/// An application keeps a mode on.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Hold {
    /// Its name.
    pub app: Text,
    /// The mode.
    pub mode: Mode,
}

/// The four switches of the hardware.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Tune {
    /// The hardware follows the power mode.
    Adaptive,
    /// The battery is charged gently.
    Trickle,
    /// The screen takes less.
    Screen,
    /// The graphics chip follows the load.
    Graphics,
}

/// How each of the switches stands. `None` if this computer does not have it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "see Tune")]
pub struct Tunes {
    pub adaptive: Option<bool>,
    pub trickle: Option<bool>,
    pub screen: Option<bool>,
    pub graphics: Option<bool>,
}

/// The power modes.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Modes {
    /// The one that is on.
    pub on: Mode,
    /// The one the owner has picked.
    pub picked: Mode,
    /// The levels switch the mode.
    pub follows: bool,
    /// A level should have switched it and could not.
    pub stuck: bool,
    /// It is limited.
    pub limited: Option<Cause>,
    /// It is held.
    pub held: Option<Hold>,
    /// The switches.
    pub tunes: Tunes,
}

/// Locking, and the two ways to sleep.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum Rest {
    Lock,
    Suspend,
    Hibernate,
}

/// Whether the computer can do something.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Can {
    /// It can.
    Yes,
    /// After a password.
    Asks,
    /// It cannot.
    No,
}

/// An application that blocks sleep.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Block {
    /// Its name.
    pub app: Text,
    /// Its reason.
    pub why: Text,
}

/// Hibernating by itself before the battery is empty.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Reserve {
    /// It does.
    pub on: bool,
    /// At this charge.
    pub at: u32,
    /// So many seconds after a warning.
    pub warn: u32,
}

/// What is told about sleeping.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Sleep {
    /// It can suspend.
    pub suspend: Can,
    /// It can hibernate.
    pub hibernate: Can,
    /// The owner keeps it awake.
    pub awake: bool,
    /// Who else does.
    pub block: Option<Block>,
    /// This is under way.
    pub doing: Option<Rest>,
    /// It waits for a password.
    pub password: bool,
    /// Hibernating by itself. `None` if it is not known how that is set.
    pub reserve: Option<Reserve>,
    /// So many seconds until it does.
    pub counts: Option<u32>,
    /// It was cancelled for this time.
    pub spared: bool,
}

/// Idle times, in minutes. 0 is never.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Span {
    /// The computer suspends after so long.
    pub suspend: u32,
    /// And hibernates so long after that. It counts for the lid too, also if it never
    /// suspends by itself.
    pub more: u32,
}

/// What closing the lid does.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum Lid {
    System,
    Nothing,
    Lock,
    Suspend,
    Hibernate,
    /// Suspends, and hibernates after [`Span::more`].
    Both,
}

/// Sleeping by itself.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Idle {
    /// The times on battery count when plugged in too.
    pub same: bool,
    /// On battery.
    pub battery: Span,
    /// When plugged in.
    pub plugged: Span,
    /// The lid.
    pub lid: Lid,
}

/// Everything that is known, told anew each time.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Told {
    /// `None` for a computer without one.
    pub battery: Option<Battery>,
    /// `None` if the power service does not answer.
    pub modes: Option<Modes>,
    /// Locking and sleeping.
    pub sleep: Sleep,
    /// The idle times as they are written down, `None` if nobody has them.
    pub idle: Option<Idle>,
    /// Somebody acts on them. If not, nothing sleeps by itself, whatever is written.
    pub dozes: bool,
}

/// A point of the history.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Point {
    /// When it was read, in milliseconds since 1970.
    pub at: i64,
    /// How long the computer had been in use until then, in milliseconds from any
    /// beginning.
    pub used: i64,
    /// The charge, in per cent.
    pub percent: u32,
    /// The flow, as in [`Battery::flow`].
    pub flow: Option<i64>,
    /// The computer was on all the time since the point before.
    pub follows: bool,
}

/// Since when energy is added up.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Period {
    /// Since the last charge.
    Charge,
    /// Seven days.
    Week,
}

/// How sure an estimate is.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[expect(missing_docs, reason = "the names say it")]
pub enum Sure {
    Low,
    Medium,
    High,
}

/// What an application has used.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct App {
    /// Its name.
    pub name: Text,
    /// Milliwatt hours.
    pub energy: i64,
}

/// The energy by application.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Used {
    /// It is known.
    Apps {
        /// All of it, in milliwatt hours. It may be more than those that are named.
        total: i64,
        /// How sure that is.
        sure: Sure,
        /// The applications.
        apps: Vec<App>,
    },
    /// It is not added up yet.
    Adding,
    /// Nobody knows it here.
    Failed,
}

/// How a request ended.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Reply {
    /// It was done, or taken on.
    Done,
    /// It was refused, and nothing has changed.
    Refused,
    /// Nobody knows.
    Unknown,
}

/// What the panel is told.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
#[expect(
    clippy::large_enum_variant,
    reason = "there is one at a time, and it is taken apart at once"
)]
pub enum News {
    /// Everything, anew.
    Told(Told),
    /// The history of seven days, the oldest first.
    Past {
        /// The request it answers.
        ask: u32,
        /// The points.
        points: Vec<Point>,
    },
    /// The energy by application.
    Used {
        /// The request it answers.
        ask: u32,
        /// What there is.
        used: Used,
    },
    /// The answer to any other request.
    Answer {
        /// Its number.
        ask: u32,
        /// How it ended.
        reply: Reply,
    },
    /// The daemon does not answer any more.
    Down,
}

/// What the panel asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Want {
    /// Everything is read again.
    Read,
    /// The history of seven days.
    Past,
    /// The energy by application.
    Used(Period),
    /// The limits are switched on or off.
    Protect(PackId, bool),
    /// These limits: resume and stop.
    Limits(PackId, u32, u32),
    /// It is charged to 100% this one time.
    Once(PackId),
    /// Charging is paused, or goes on.
    Pause(PackId, bool),
    /// Calibrating begins, or ends.
    Calibrate(PackId, bool),
    /// This mode.
    Mode(Mode),
    /// The levels switch the mode again.
    Follow,
    /// A switch of the hardware.
    Tune(Tune, bool),
    /// The levels.
    Levels(Levels),
    /// Hibernating by itself.
    Reserve(Reserve),
    /// Idle times and the lid.
    Idle(Idle),
    /// Locking or sleeping, now.
    Rest(Rest),
    /// Keep it awake, or not.
    Awake(bool),
    /// Do not hibernate this time.
    Spare,
}

/// A request. Its answer comes back with its number.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Ask {
    /// Its number.
    pub number: u32,
    /// What is wanted.
    pub want: Want,
}
