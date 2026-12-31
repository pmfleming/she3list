//! What the panel needs to be told, and what it asks to be done. `../SPECS.md`,
//! section 2, has a table that says which message of the daemon stands behind each of
//! these. Nothing here is a wire format: whoever connects the daemon maps its messages
//! onto these types.

use crate::text::Text;

/// What time it is, twice.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Now {
    /// Milliseconds of a clock that only goes up. Waits are measured by it.
    pub ms: u64,
    /// Milliseconds since 1970 by the clock on the wall, UTC.
    pub utc: i64,
}

/// An output, a microphone or a program, by a number that the core gives it. It stays
/// while the thing does.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct ThingId(pub u32);

/// What a thing is.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Kind {
    /// Sound comes out of it.
    Output,
    /// It hears.
    Microphone,
    /// It plays, or it listens, or both.
    Program,
}

/// How a device is connected.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Link {
    /// Nobody knows, or it is a program.
    Unknown,
    /// It is a part of the computer.
    BuiltIn,
    /// By Bluetooth.
    Bluetooth,
    /// It is plugged into the round socket.
    Socket,
    /// By HDMI or `DisplayPort`.
    Display,
    /// By USB.
    Usb,
}

/// What a thing looks like. This only chooses its picture.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Shape {
    /// Nobody knows.
    Unknown,
    /// The loudspeaker of the computer.
    Computer,
    /// A loudspeaker.
    Speaker,
    /// Earbuds.
    Buds,
    /// Headphones.
    Headphones,
    /// A monitor.
    Monitor,
    /// Something in a socket.
    Plug,
    /// A microphone.
    Microphone,
    /// The microphone of a headset.
    HeadsetMicrophone,
    /// A program that shows the web.
    Browser,
    /// One that plays music.
    Player,
    /// One to learn with.
    Cards,
    /// One that reads aloud.
    Speech,
    /// Short sounds of the computer.
    Notices,
    /// One to write programs with.
    Code,
}

/// An output that a program is kept on.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Goal {
    /// Its key. It may not be here.
    pub key: Text,
    /// What it is called.
    pub name: Text,
}

/// What is told of one thing. An empty text means that nothing was told.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Told {
    /// What it is.
    pub kind: Kind,
    /// The daemon's name for it. Two things of one kind never have the same.
    pub key: Text,
    /// What it is called.
    pub name: Text,
    /// The whole technical name of a device; what a program plays.
    pub full: Text,
    /// What it looks like.
    pub shape: Shape,
    /// How it is connected.
    pub link: Link,
    /// It is a socket that says that nothing is in it. That is no proof: some cannot tell.
    /// Always `false` for a program.
    pub empty: bool,
    /// How loud it is, in percent, as it was told. Nothing says that it can be true: ask
    /// [`crate::level::known`].
    pub level: Option<i64>,
    /// Nothing is heard of it, or it hears nothing. `None` if nobody knows.
    pub muted: Option<bool>,
    /// The key of the microphone of this headset, or of the headset of this microphone.
    pub pair: Option<Text>,
    /// It is a headset in call quality, or its microphone.
    pub call: bool,
    /// It is a program that plays.
    pub plays: bool,
    /// It is a program that plays, but rests.
    pub paused: bool,
    /// It is a program that listens.
    pub listens: bool,
    /// The key of the output that it plays on now.
    pub at: Option<Text>,
    /// The key of the microphone that it listens to.
    pub hears: Option<Text>,
    /// The output it is kept on. Without one it goes where the sound goes.
    pub goal: Option<Goal>,
}

/// A setting of the sound service.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Setting {
    /// A headset goes into call quality when its microphone is wanted.
    Calls,
    /// What plays rests when its output goes.
    Pause,
    /// What takes over from a Bluetooth output is muted.
    MuteBluetooth,
    /// What takes over from an output with a cable is muted.
    MuteUnplugged,
}

/// How the settings stand. `None` for one that nobody told.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Settings {
    /// See [`Setting::Calls`].
    pub calls: Option<bool>,
    /// See [`Setting::Pause`].
    pub pause: Option<bool>,
    /// See [`Setting::MuteBluetooth`].
    pub mute_bluetooth: Option<bool>,
    /// See [`Setting::MuteUnplugged`].
    pub mute_unplugged: Option<bool>,
}

/// Everything there is to know.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct State {
    /// The devices that are connected, the sockets that say that they are empty, and the
    /// programs that play or listen. Who is missing is not here any more.
    pub things: Vec<Told>,
    /// The key of the output in use.
    pub output: Option<Text>,
    /// The key of the microphone in use.
    pub microphone: Option<Text>,
    /// The settings.
    pub settings: Settings,
    /// The daemon can do all that [`Want`] has. Today's knows the two devices in use,
    /// their mutes, and steps of the output's level.
    pub whole: bool,
}

/// What became of something that was asked.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Reply {
    /// It was done.
    Done,
    /// It was not done, and that is certain.
    Refused,
    /// No answer came in time. It may have been done.
    Unknown,
}

/// What the panel is told.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum News {
    /// Everything there is to know.
    Told(State),
    /// The sound service does not answer.
    Down,
    /// The answer to an [`Ask`].
    Answer {
        /// Its number.
        ask: u32,
        /// What became of it.
        reply: Reply,
    },
    /// So much is heard now by the microphone in use, in percent of all it can hear. Told
    /// only while a program listens to it.
    Heard(u32),
}

/// What the panel wants.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Want {
    /// Tell everything anew, then answer. About nothing.
    Read,
    /// Be so loud. Both are done in one step.
    Level {
        /// In percent, 0 to 100.
        to: u32,
        /// And be muted or not. `None` leaves that as it is.
        muted: Option<bool>,
    },
    /// Be so much louder, or quieter if below 0, and not muted. For a daemon that is not
    /// whole.
    Step(i64),
    /// Be muted, or not. Never asked of a microphone.
    Mute(bool),
    /// Shut every microphone. About nothing.
    Shut,
    /// Open this microphone, if it is still the one in use.
    Open,
    /// Use this device. A microphone is shut before it is used, and so is the one that was
    /// used before.
    Use,
    /// Send this program to the output with this key, or let it go where the sound goes.
    Send(Option<Text>),
    /// Change a setting. About nothing.
    Set(Setting, bool),
}

/// Something the panel asks to be done.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Ask {
    /// Its number, which comes back with the answer.
    pub number: u32,
    /// The key of the thing it is about; empty if it is about none.
    pub key: Text,
    /// What is wanted.
    pub want: Want,
}
