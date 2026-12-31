//! The record of the panel, and what can be read from it at once.

use crate::aim::Aim;
use crate::seam::{Ask, Buttons, Can, Kind, PlayerId, Rules, Spot, Told, Want};
use crate::text::{Text, copy, same};
use crate::time::{USUAL, from_seconds, inside, least, place_at, seconds};

/// How long a player may take to answer, in milliseconds. The daemon gives up after
/// two seconds; this is for a daemon that says nothing at all.
pub const ANSWER_MS: u64 = 5000;
/// How long a message may take that shows what was already said to be done.
pub const SHOW_MS: u64 = 1500;
/// How long reading all players may take.
pub const READ_MS: u64 = 10_000;
/// For so long a key that was meant for before a change does nothing.
pub const GUARD_MS: u64 = 700;
/// So near to the place that was asked for a jump has landed.
pub const NEAR_MS: u64 = 2000;

/// One player.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Player {
    /// Its number.
    pub id: PlayerId,
    /// The daemon's name for it.
    pub key: Text,
    /// See [`Told::app`].
    pub app: Text,
    /// See [`Told::via`].
    pub via: Text,
    /// See [`Told::kind`].
    pub kind: Kind,
    /// See [`Told::title`].
    pub title: Text,
    /// See [`Told::artist`].
    pub artist: Text,
    /// See [`Told::album`].
    pub album: Text,
    /// See [`Told::art`].
    pub art: Text,
    /// It plays, as far as was told.
    pub plays: bool,
    /// See [`Told::length`].
    pub length: Option<u64>,
    /// See [`Told::place`].
    pub spot: Option<Spot>,
    /// See [`Told::speed`].
    pub speed: u32,
    /// See [`Told::can`].
    pub can: Can,
    /// See [`Told::buttons`].
    pub buttons: Buttons,
    /// It was closed and is only shown because it is the chosen one.
    pub closed: bool,
    /// Counts its pieces, so that what was meant for one is not done to another.
    pub piece: u32,
    /// Its place among those that began to play: the higher, the later. 0 for one
    /// that has never played.
    pub begun: u32,
    /// Something was asked of it and nobody knows whether it obeyed.
    pub doubt: Option<Doubt>,
}

/// The daemon, as far as the panel knows.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Service {
    /// It has not said anything yet.
    New,
    /// It answers.
    Well,
    /// It has gone silent.
    Silent {
        /// The minute of the day of its last message.
        minute: u32,
        /// When the panel learned of it.
        since: u64,
    },
    /// It does not answer.
    Down {
        /// When the panel learned of it.
        since: u64,
    },
}

/// Something that was asked and has not come to an end.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Doing {
    /// One or more players are paused.
    Pausing,
    /// A player is started.
    Starting,
    /// A player goes to this place, in milliseconds.
    Going(u64),
    /// A player goes so many seconds on or back.
    Stepping(i64),
    /// A player goes to the next piece, or to the one before.
    Turning(bool),
    /// A player is kept on the bar.
    Keeping,
    /// The bar is told to follow what plays.
    Following,
    /// The side buttons on the bar are set.
    Setting(Buttons),
    /// The rules of short sounds are set.
    Ruling(Rules),
    /// A player is asked how it stands.
    Checking,
}

/// A player's part in what is under way.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Part {
    /// The player; `None` if it is about none.
    pub player: Option<PlayerId>,
    /// The number of the request.
    pub ask: u32,
    /// The piece that it played.
    pub piece: u32,
    /// What became of it.
    pub fate: Fate,
}

/// What became of a request.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Fate {
    /// Nothing has come yet.
    Open,
    /// The daemon says it is done, but no message shows it yet.
    Said,
    /// A message shows it.
    Did,
    /// The player would not.
    Refused,
    /// No answer came.
    Mute,
    /// The player was closed.
    Closed,
    /// Another piece has begun.
    Other,
}

/// What is under way.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Errand {
    /// What.
    pub doing: Doing,
    /// Who takes part.
    pub parts: Vec<Part>,
    /// When it was asked.
    pub since: u64,
    /// When it ends at the latest.
    pub until: u64,
}

/// What is done after that.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub enum Next {
    /// Pause these.
    Pause(Vec<PlayerId>),
    /// Go to a place.
    Go {
        /// Who.
        player: PlayerId,
        /// In which of its pieces.
        piece: u32,
        /// The place, in milliseconds.
        to: u64,
    },
}

/// Nobody knows whether a player obeyed.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Doubt {
    /// It was to play (`true`), or to pause.
    pub play: bool,
    /// When it was asked.
    pub since: u64,
    /// When the panel gave up waiting. Its place stands still from then on.
    pub from: u64,
}

/// A change that a key may have been meant for before.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Guard {
    /// Who changed.
    pub player: PlayerId,
    /// It plays now.
    pub plays: bool,
    /// Its piece has come to its end.
    pub ended: bool,
    /// Until when.
    pub until: u64,
}

/// Reading all players anew.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Reading {
    /// The number of the request.
    pub ask: u32,
    /// When the panel gives up.
    pub until: u64,
    /// The daemon did not answer when it was asked.
    pub was_down: bool,
}

/// A window that was asked to the front. Nothing waits for that.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Raised {
    /// The number of the request.
    pub ask: u32,
    /// Whose window.
    pub player: PlayerId,
}

/// The record.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Model {
    /// The time of the last call, in milliseconds of a clock that only goes up.
    pub now: u64,
    /// The daemon.
    pub service: Service,
    /// The players, in the order of their rows.
    pub players: Vec<Player>,
    /// Who has the bar.
    pub bar: Option<PlayerId>,
    /// Who is kept there by hand.
    pub kept: Option<PlayerId>,
    /// The chosen player.
    pub chosen: Option<PlayerId>,
    /// What is under way.
    pub errand: Option<Errand>,
    /// What is next.
    pub next: Option<Next>,
    /// The last change.
    pub guard: Option<Guard>,
    /// Until then the bar has only just gone to another player.
    pub bar_guard: u64,
    /// The players are being read.
    pub reading: Option<Reading>,
    /// A window was asked to the front.
    pub raised: Option<Raised>,
    /// Another place is being chosen.
    pub aim: Option<Aim>,
    /// What short sounds are.
    pub rules: Rules,
    /// Short sounds are shown.
    pub show_short: bool,
    /// Words are looked for, which finds short sounds too.
    pub searching: bool,
    /// Who was chosen when the search ended. It stays in the list while it is chosen,
    /// even if it is a short sound and those are hidden.
    pub found: Option<PlayerId>,
    /// The number of the last player.
    pub last_player: u32,
    /// The number of the last request.
    pub last_ask: u32,
    /// The number of the last beginning.
    pub last_begun: u32,
}

impl Player {
    /// A new one, which has told nothing.
    pub(crate) fn new(id: PlayerId, key: &Text) -> Player {
        Player {
            id,
            key: copy(key),
            app: Vec::new(),
            via: Vec::new(),
            kind: Kind::Unknown,
            title: Vec::new(),
            artist: Vec::new(),
            album: Vec::new(),
            art: Vec::new(),
            plays: false,
            length: None,
            spot: None,
            speed: USUAL,
            can: nothing(),
            buttons: Buttons::Automatic,
            closed: false,
            piece: 0,
            begun: 0,
            doubt: None,
        }
    }

    /// Takes over what was told. Whether another piece has begun.
    pub(crate) fn take(&mut self, told: &Told) -> bool {
        let other = !same(&self.title, &told.title)
            || !same(&self.artist, &told.artist)
            || !same(&self.album, &told.album);
        self.app = copy(&told.app);
        self.via = copy(&told.via);
        self.kind = told.kind;
        self.title = copy(&told.title);
        self.artist = copy(&told.artist);
        self.album = copy(&told.album);
        self.art = copy(&told.art);
        self.plays = told.plays;
        self.length = match told.length {
            Some(length) if length > 0 => Some(length),
            _ => None,
        };
        self.spot = match told.place {
            Some(spot) => Some(Spot {
                at: inside(spot.at, self.length),
                seen: spot.seen,
            }),
            None => None,
        };
        self.speed = told.speed;
        self.can = told.can;
        self.buttons = told.buttons;
        if other {
            self.piece = self.piece.saturating_add(1);
        }
        other
    }

    /// Does nobody know whether it obeyed?
    pub fn is_doubted(&self) -> bool {
        self.doubt.is_some()
    }

    /// The length in whole seconds.
    pub fn length_s(&self) -> Option<u64> {
        match self.length {
            Some(length) => Some(seconds(length)),
            None => None,
        }
    }

    /// The last second a jump may lead to.
    pub fn last_second(&self) -> Option<u64> {
        match self.length {
            Some(length) => Some(seconds(length).saturating_sub(1)),
            None => None,
        }
    }
}

impl Player {
    /// A place to jump to, in milliseconds, that is not past the last second. The
    /// length may have changed since it was chosen.
    pub(crate) fn no_further(&self, to: u64) -> u64 {
        match self.last_second() {
            Some(last) => least(to, from_seconds(last)),
            None => to,
        }
    }
}

/// A player that can do nothing.
fn nothing() -> Can {
    Can {
        play: false,
        pause: false,
        seek: false,
        next: false,
        previous: false,
        raise: false,
    }
}

impl Model {
    /// A panel that has heard nothing yet.
    pub fn new(rules: Rules, show_short: bool) -> Model {
        Model {
            now: 0,
            service: Service::New,
            players: Vec::new(),
            bar: None,
            kept: None,
            chosen: None,
            errand: None,
            next: None,
            guard: None,
            bar_guard: 0,
            reading: None,
            raised: None,
            aim: None,
            rules,
            show_short,
            searching: false,
            found: None,
            last_player: 0,
            last_ask: 0,
            last_begun: 0,
        }
    }

    /// Where a player stands in the list.
    pub fn place_of(&self, id: PlayerId) -> Option<usize> {
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get(i) {
                if p.id == id {
                    return Some(i);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// A player.
    pub fn player(&self, id: PlayerId) -> Option<&Player> {
        match self.place_of(id) {
            Some(i) => self.players.get(i),
            None => None,
        }
    }

    /// The chosen player.
    pub fn here(&self) -> Option<&Player> {
        match self.chosen {
            Some(id) => self.player(id),
            None => None,
        }
    }

    /// The daemon does not answer.
    pub fn is_down(&self) -> bool {
        matches!(self.service, Service::Down { .. })
    }

    /// No news comes any more.
    pub fn is_silent(&self) -> bool {
        matches!(self.service, Service::Silent { .. })
    }

    /// The first player of which nobody knows whether it obeyed.
    pub fn doubted(&self) -> Option<PlayerId> {
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get(i) {
                if p.is_doubted() {
                    return Some(p.id);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// Is a player a short sound? Only one whose kind and length are what makes one.
    pub fn is_short(&self, p: &Player) -> bool {
        match (p.kind, p.length) {
            (Kind::Unknown, Some(length)) => seconds(length) <= self.rules.short_s as u64,
            _ => false,
        }
    }

    /// Does the list show it? What is chosen stays, whatever it is, if it was closed
    /// or found by a search.
    pub fn is_shown(&self, p: &Player) -> bool {
        if self.show_short || self.searching || !self.is_short(p) {
            return true;
        }
        self.is_chosen(p.id) && (p.closed || self.is_found(p.id))
    }

    /// Is it what the last search has found?
    fn is_found(&self, id: PlayerId) -> bool {
        match self.found {
            Some(found) => found == id,
            None => false,
        }
    }

    /// Is it the chosen one?
    pub fn is_chosen(&self, id: PlayerId) -> bool {
        match self.chosen {
            Some(chosen) => chosen == id,
            None => false,
        }
    }

    /// Does it have the bar?
    pub fn has_bar(&self, id: PlayerId) -> bool {
        match self.bar {
            Some(bar) => bar == id,
            None => false,
        }
    }

    /// Is it kept on the bar?
    pub fn is_kept(&self, id: PlayerId) -> bool {
        match self.kept {
            Some(kept) => kept == id,
            None => false,
        }
    }

    /// Does it surely play now? Not so if that is only remembered.
    pub fn surely_plays(&self, p: &Player) -> bool {
        p.plays && !p.closed && !self.is_silent() && !self.is_down() && !p.is_doubted()
    }

    /// The moment up to which its place counts on.
    fn known_until(&self, p: &Player) -> u64 {
        let mut until = self.now;
        match self.service {
            Service::Silent { since, .. } | Service::Down { since } if since < until => {
                until = since;
            }
            _ => {}
        }
        if let Some(d) = p.doubt {
            if d.from < until {
                until = d.from;
            }
        }
        until
    }

    /// Where a player is now, in milliseconds.
    pub fn place(&self, p: &Player) -> Option<u64> {
        match p.spot {
            Some(spot) => Some(place_at(
                spot,
                p.speed,
                p.plays && !p.closed,
                p.length,
                self.known_until(p),
            )),
            None => None,
        }
    }

    /// Has it played to its end?
    pub fn is_at_end(&self, p: &Player) -> bool {
        match (p.length, self.place(p)) {
            (Some(length), Some(place)) => place >= length,
            _ => false,
        }
    }

    /// Is this under way for a player?
    pub fn is_part_of_errand(&self, id: PlayerId) -> bool {
        match &self.errand {
            Some(errand) => has_part(errand, id),
            None => false,
        }
    }

    /// Is it being paused?
    pub fn is_pausing(&self, id: PlayerId) -> bool {
        match &self.errand {
            Some(errand) => matches!(errand.doing, Doing::Pausing) && has_part(errand, id),
            None => false,
        }
    }

    /// Is it being started?
    pub fn is_starting(&self, id: PlayerId) -> bool {
        match &self.errand {
            Some(errand) => matches!(errand.doing, Doing::Starting) && has_part(errand, id),
            None => false,
        }
    }

    /// The place it is on its way to, in milliseconds. Not once another piece has
    /// begun.
    pub fn goes_to(&self, p: &Player) -> Option<u64> {
        let Some(errand) = &self.errand else {
            return None;
        };
        let Doing::Going(to) = errand.doing else {
            return None;
        };
        let mut i = 0;
        while i < errand.parts.len() {
            if let Some(part) = errand.parts.get(i) {
                if is_about(part, p.id) && is_open(part) && part.piece == p.piece {
                    return Some(p.no_further(to));
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// What plays, may play or is being started: everything Alt X is about.
    pub fn loud(&self) -> Vec<PlayerId> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get(i) {
                if self.is_loud(p) {
                    out.push(p.id);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// Does it play, may it, or is it being started?
    pub fn is_loud(&self, p: &Player) -> bool {
        !p.closed && (p.plays || p.is_doubted() || self.is_starting(p.id))
    }

    /// Those of [`Model::loud`] that can be paused and are not being paused.
    pub fn stoppable(&self) -> Vec<PlayerId> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get(i) {
                if self.is_loud(p) && p.can.pause && !self.is_pausing(p.id) {
                    out.push(p.id);
                }
            }
            i = i.saturating_add(1);
        }
        out
    }

    /// Is any player open?
    pub fn has_open_player(&self) -> bool {
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get(i) {
                if !p.closed {
                    return true;
                }
            }
            i = i.saturating_add(1);
        }
        false
    }

    /// The first player the list shows.
    pub fn first_shown(&self) -> Option<PlayerId> {
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get(i) {
                if self.is_shown(p) {
                    return Some(p.id);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The marked player is always one that can be seen.
    pub(crate) fn choose_one_that_is_shown(&mut self) {
        let mut fine = false;
        if let Some(p) = self.here() {
            fine = self.is_shown(p);
        }
        if !fine {
            self.chosen = self.first_shown();
            self.aim = None;
        }
    }

    /// A new number for a request.
    pub(crate) fn ask_number(&mut self) -> u32 {
        self.last_ask = self.last_ask.wrapping_add(1);
        self.last_ask
    }

    /// A request, with the key of the player it is about.
    pub(crate) fn ask(&mut self, player: Option<PlayerId>, want: Want) -> Ask {
        let number = self.ask_number();
        let mut key = Vec::new();
        if let Some(id) = player {
            if let Some(p) = self.player(id) {
                key = copy(&p.key);
            }
        }
        Ask { number, key, want }
    }

    /// Makes the order of the rows, which then stays: what plays, what has the bar,
    /// the rest, and short sounds last.
    pub(crate) fn sort(&mut self) {
        let mut order: Vec<usize> = Vec::new();
        while order.len() < self.players.len() {
            let Some(next) = self.first_but(&order) else {
                return;
            };
            order.push(next);
        }
        let mut sorted = Vec::new();
        let mut i = 0;
        while i < order.len() {
            if let Some(place) = order.get(i) {
                self.move_out(*place, &mut sorted);
            }
            i = i.saturating_add(1);
        }
        self.players = sorted;
    }

    /// The player that belongs before all others that are not in `taken`.
    fn first_but(&self, taken: &[usize]) -> Option<usize> {
        let mut best: Option<usize> = None;
        let mut i = 0;
        while i < self.players.len() {
            if place_in(taken, i).is_none() {
                best = match best {
                    Some(b) if !self.stands_before(i, b) => Some(b),
                    _ => Some(i),
                };
            }
            i = i.saturating_add(1);
        }
        best
    }

    /// Moves a player to the end of another list. A blank one is left in its place.
    fn move_out(&mut self, place: usize, to: &mut Vec<Player>) {
        if let Some(p) = self.players.get_mut(place) {
            let mut out = Player::new(PlayerId(0), &Vec::new());
            core::mem::swap(p, &mut out);
            to.push(out);
        }
    }

    /// Does the player at `a` belong before the one at `b`?
    fn stands_before(&self, a: usize, b: usize) -> bool {
        match (self.players.get(a), self.players.get(b)) {
            (Some(x), Some(y)) => {
                let (rank_x, rank_y) = (self.rank(x), self.rank(y));
                if rank_x != rank_y {
                    rank_x < rank_y
                } else if x.begun != y.begun {
                    x.begun > y.begun
                } else {
                    x.id.0 < y.id.0
                }
            }
            _ => false,
        }
    }

    /// The group a player belongs to when the order is made.
    fn rank(&self, p: &Player) -> u32 {
        let group: u32 = if p.plays {
            0
        } else if self.has_bar(p.id) {
            1
        } else {
            2
        };
        if self.is_short(p) {
            group.saturating_add(8)
        } else {
            group
        }
    }

    /// Leaves out the closed players, but for the chosen one if `keep` is set.
    pub(crate) fn drop_closed(&mut self, keep: bool) {
        let mut left = Vec::new();
        let mut i = 0;
        while i < self.players.len() {
            let mut stays = false;
            if let Some(p) = self.players.get(i) {
                stays = !p.closed || (keep && self.is_chosen(p.id));
            }
            if stays {
                self.move_out(i, &mut left);
            }
            i = i.saturating_add(1);
        }
        self.players = left;
    }
}

/// Where a number stands in a list.
fn place_in(list: &[usize], wanted: usize) -> Option<usize> {
    let mut i = 0;
    while i < list.len() {
        if let Some(n) = list.get(i) {
            if *n == wanted {
                return Some(i);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// Is this part about that player?
pub(crate) fn is_about(part: &Part, id: PlayerId) -> bool {
    match part.player {
        Some(player) => player == id,
        None => false,
    }
}

/// Has it not come to an end yet?
pub(crate) fn is_open(part: &Part) -> bool {
    matches!(part.fate, Fate::Open | Fate::Said)
}

/// Does a player take part, and has not come to an end with it?
fn has_part(errand: &Errand, id: PlayerId) -> bool {
    let mut i = 0;
    while i < errand.parts.len() {
        if let Some(part) = errand.parts.get(i) {
            if is_about(part, id) && is_open(part) {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}
