//! What the panel needs to be told, and what it asks to be done. `../SPECS.md`,
//! section 2, has a table that says which message of the daemon stands behind each of
//! these. Nothing here is a wire format: whoever connects the daemon maps its messages
//! onto these types.

use crate::text::Text;

/// A player, by a number that the core gives it. It stays while the panel runs, also
/// when the player is closed and opened again under the same key.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct PlayerId(pub u32);

/// What kind of thing it plays.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Kind {
    /// The player does not say, and its page is none that the daemon knows.
    Unknown,
    /// Music.
    Music,
    /// An episode.
    Podcast,
    /// A part of a book that is read aloud.
    Book,
    /// A film.
    Film,
}

/// What the two side buttons on the bar do for a player.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Buttons {
    /// By the kind of what it plays.
    Automatic,
    /// From piece to piece.
    Tracks,
    /// 30 seconds back and on.
    Seconds,
}

/// What a player says it can do.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
#[allow(clippy::struct_excessive_bools, reason = "that is what a player tells")]
pub struct Can {
    /// Begin to play.
    pub play: bool,
    /// Pause.
    pub pause: bool,
    /// Go to another place.
    pub seek: bool,
    /// Go to the next piece.
    pub next: bool,
    /// Go to the piece before.
    pub previous: bool,
    /// Bring its window to the front.
    pub raise: bool,
}

/// A place in a piece and the moment it was read, both in milliseconds. The moment is
/// one of the panel's clock.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Spot {
    /// How far it had come.
    pub at: u64,
    /// When.
    pub seen: u64,
}

/// What is told of one player. An empty text means that nothing was told.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Told {
    /// The daemon's name for it.
    pub key: Text,
    /// What the owner knows it by: the program, or the service on a page in it.
    pub app: Text,
    /// The program that the service is open in, if it is one.
    pub via: Text,
    /// What it plays.
    pub kind: Kind,
    /// The title of the piece.
    pub title: Text,
    /// Who it is by.
    pub artist: Text,
    /// The album, the season, the book.
    pub album: Text,
    /// A name by which whoever draws the panel finds the picture.
    pub art: Text,
    /// It plays now.
    pub plays: bool,
    /// How long the piece is, in milliseconds.
    pub length: Option<u64>,
    /// How far it has come.
    pub place: Option<Spot>,
    /// In thousandths of the usual speed.
    pub speed: u32,
    /// What it can do.
    pub can: Can,
    /// What the side buttons on the bar do for it.
    pub buttons: Buttons,
}

/// What short sounds are and whether they may take the bar.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Rules {
    /// They take the bar and the media keys as any other piece does.
    pub short_on_bar: bool,
    /// A piece of unknown kind is one if it has at most this many seconds.
    pub short_s: u32,
}

/// What became of something that was asked.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Reply {
    /// The player took it.
    Done,
    /// It was not done, and that is certain.
    Refused,
    /// The player did not answer in time. It may have obeyed.
    Unknown,
}

/// What the panel is told.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum News {
    /// Everything there is to know about all players. Who is missing was closed.
    Told {
        /// The players, in any order.
        players: Vec<Told>,
        /// The key of the one that has the bar.
        bar: Option<Text>,
        /// The key of the one that is kept there by hand.
        kept: Option<Text>,
    },
    /// The rules of short sounds.
    Rules(Rules),
    /// No news comes any more. The last came at this minute of the day.
    Silent(u32),
    /// The daemon does not answer.
    Down,
    /// The answer to an [`Ask`].
    Answer {
        /// Its number.
        ask: u32,
        /// What became of it.
        reply: Reply,
    },
}

/// What the panel wants.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Want {
    /// Begin to play.
    Play,
    /// Pause.
    Pause,
    /// The next piece.
    Next,
    /// The piece before.
    Previous,
    /// Go to a place.
    Go {
        /// The place, in milliseconds.
        to: u64,
        /// The same as a step in whole seconds, counted from where the player is once
        /// it has done what was asked before. `None` if its place is not known.
        by: Option<i64>,
    },
    /// So many seconds on, or back if below 0.
    Step(i64),
    /// Bring its window to the front.
    Raise,
    /// Keep it on the bar.
    Keep,
    /// Let the bar follow what plays. About no player.
    Follow,
    /// The side buttons on the bar.
    Buttons(Buttons),
    /// Ask all players anew and tell everything, then answer. About no player.
    Read,
    /// The rules of short sounds. About no player.
    Rules(Rules),
    /// Open the Audio panel at this player. For the shell, not for the daemon.
    Audio,
}

/// Something the panel asks to be done.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Ask {
    /// Its number, which comes back with [`News::Answer`].
    pub number: u32,
    /// The key of the player it is about; empty if it is about none.
    pub key: Text,
    /// What is wanted.
    pub want: Want,
}
