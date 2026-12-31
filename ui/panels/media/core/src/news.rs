//! What a message changes, and what the passing of time does.

use crate::aim::Aim;
use crate::model::{
    Doing, Doubt, Errand, Fate, GUARD_MS, Guard, Model, Moment, NEAR_MS, Next, Part, Player,
    SHOW_MS, Service, is_open,
};
use crate::seam::{Ask, News, PlayerId, Reply, Spot, Told};
use crate::show::{Word, by_seconds};
use crate::text::{Text, copy, same};
use crate::time::{inside, least, seconds};

/// What follows from a call: what is wanted of the outside, and what the panel says.
#[cfg_attr(feature = "desk", derive(Debug, Clone, PartialEq, Eq))]
pub struct Turn {
    /// To be asked, in this order.
    pub asks: Vec<Ask>,
    /// What there is to say.
    pub says: Option<Word>,
}

impl Turn {
    /// Nothing.
    pub(crate) fn new() -> Turn {
        Turn {
            asks: Vec::new(),
            says: None,
        }
    }

    /// Says something, unless there is something to say already.
    pub(crate) fn say(&mut self, word: Option<Word>) {
        if self.says.is_none() {
            self.says = word;
        }
    }
}

/// What a message did to a player.
#[derive(Clone, Copy)]
struct Change {
    player: PlayerId,
    /// It was not here before.
    new: bool,
    /// It played before.
    played: bool,
    /// Another piece has begun.
    other: bool,
    /// The panel had asked something of it.
    asked: bool,
    /// Nobody knew how it stood.
    doubted: bool,
}

/// Is this player among them?
fn has(list: &[Change], id: PlayerId) -> bool {
    let mut i = 0;
    while i < list.len() {
        if let Some(c) = list.get(i) {
            if c.player == id {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}

/// Does a place that was told show that the jump has landed?
fn has_landed(spot: Spot, to: u64, since: u64) -> bool {
    let passed = spot.seen.saturating_sub(since);
    // As far as a player can have come since, at up to three times its speed.
    let most = to
        .saturating_add(NEAR_MS)
        .saturating_add(passed)
        .saturating_add(passed)
        .saturating_add(passed);
    spot.seen > since && spot.at.saturating_add(NEAR_MS) >= to && spot.at <= most
}

impl Model {
    /// Something was told.
    pub fn hear(&mut self, moment: Moment, news: &News) -> Turn {
        let mut turn = Turn::new();
        self.tick(moment);
        // The message goes before what is late: it may be what was waited for.
        match news {
            News::Told { players, bar, kept } => self.told(players, bar, kept, &mut turn),
            News::Rules(rules) => {
                self.rules = *rules;
                self.choose_one_that_is_shown();
            }
            News::Silent(minute) => {
                if matches!(self.service, Service::Well) {
                    self.service = Service::Silent {
                        minute: *minute,
                        since: self.moment.now,
                    };
                    turn.say(Some(Word::Silent(*minute)));
                }
            }
            News::Down => self.gone(&mut turn),
            News::Answer { ask, reply } => self.answered(*ask, *reply, &mut turn),
        }
        self.end_what_is_late(&mut turn);
        turn
    }

    /// The clock only goes up.
    fn tick(&mut self, moment: Moment) {
        if moment.now >= self.moment.now {
            self.moment = moment;
        }
    }

    /// Time has passed. What has taken too long comes to an end.
    pub fn pass(&mut self, moment: Moment) -> Turn {
        let mut turn = Turn::new();
        self.tick(moment);
        self.end_what_is_late(&mut turn);
        turn
    }

    /// Ends what has taken too long.
    fn end_what_is_late(&mut self, turn: &mut Turn) {
        let now = self.moment.now;
        let mut late = false;
        if let Some(errand) = &self.errand {
            late = errand.until <= now;
        }
        if late {
            self.too_late(turn);
        }
        let mut late = false;
        if let Some(reading) = self.reading {
            late = reading.until <= now;
        }
        if late {
            self.reading = None;
            turn.say(Some(Word::NoAnswer));
        }
    }

    /// The daemon does not answer: nothing that was begun can end.
    fn gone(&mut self, turn: &mut Turn) {
        if self.is_down() {
            return;
        }
        // What has been silent before stands still since then.
        let since = match self.service {
            Service::Silent { since, .. } => since,
            _ => self.moment.now,
        };
        self.service = Service::Down { since };
        self.errand = None;
        self.next = None;
        self.raised = None;
        self.aim = None;
        self.guard = None;
        turn.say(Some(Word::Gone));
    }

    /// All players, as they are now.
    fn told(&mut self, players: &[Told], bar: &Option<Text>, kept: &Option<Text>, turn: &mut Turn) {
        let was_silent = self.is_silent();
        let was_down = self.is_down();
        let first = was_down || matches!(self.service, Service::New);
        self.service = Service::Well;
        let mut changes: Vec<Change> = Vec::new();
        let mut i = 0;
        while i < players.len() {
            if let Some(told) = players.get(i) {
                self.told_of(told, &mut changes);
            }
            i = i.saturating_add(1);
        }
        let bar_before = self.bar;
        let kept_before = self.kept;
        let closed = self.close_all_but(&changes);
        self.bar = self.open_player(bar);
        self.kept = self.open_player(kept);
        if !first && self.bar.is_some() && !is_same(self.bar, bar_before) {
            self.bar_guard = self.moment.now.saturating_add(GUARD_MS);
        }

        let lost = self.drop_stale_aim();
        self.mark_errand();
        self.end_errand(turn);
        if !first {
            self.say_closed(&closed, kept_before, lost, turn);
            self.say_changes(&changes, lost, turn);
        }
        if was_down || was_silent {
            turn.say(Some(Word::Back));
        }
        self.drop_closed(!first);
        if first {
            self.sort();
        }
        self.choose_one_that_is_shown();
        self.go_on(turn);
    }

    /// One player of a message. A key that comes twice counts once.
    fn told_of(&mut self, told: &Told, changes: &mut Vec<Change>) {
        let mut new = false;
        let id = match self.with_key(&told.key) {
            Some(id) => id,
            None => {
                new = true;
                self.last_player = self.last_player.saturating_add(1);
                let id = PlayerId(self.last_player);
                self.players.push(Player::new(id, &told.key));
                id
            }
        };
        if has(changes, id) {
            return;
        }
        let asked = self.is_part_of_errand(id);
        let begun = self.last_begun.saturating_add(1);
        let mut begins = false;
        if let Some(place) = self.place_of(id) {
            if let Some(p) = self.players.get_mut(place) {
                let played = p.plays;
                // One that was closed comes back as a new one would.
                let new = new || p.closed;
                let doubted = p.is_doubted();
                let other = p.take(told);
                p.closed = false;
                p.settle_doubt();
                if p.plays && !played {
                    p.begun = begun;
                    begins = true;
                }
                changes.push(Change {
                    player: id,
                    new,
                    played,
                    other: other && !new,
                    asked,
                    doubted,
                });
            }
        }
        if begins {
            self.last_begun = begun;
        }
    }

    /// The player with this key, also a closed one.
    fn with_key(&self, key: &Text) -> Option<PlayerId> {
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get(i) {
                if same(&p.key, key) {
                    return Some(p.id);
                }
            }
            i = i.saturating_add(1);
        }
        None
    }

    /// The open player with this key.
    fn open_player(&self, key: &Option<Text>) -> Option<PlayerId> {
        let Some(key) = key else {
            return None;
        };
        let Some(id) = self.with_key(key) else {
            return None;
        };
        match self.player(id) {
            Some(p) if !p.closed => Some(id),
            _ => None,
        }
    }

    /// Who is not in the message was closed. Gives back those that were closed now.
    fn close_all_but(&mut self, there: &[Change]) -> Vec<PlayerId> {
        let mut closed = Vec::new();
        let mut i = 0;
        while i < self.players.len() {
            let mut place = None;
            if let Some(p) = self.players.get(i) {
                place = self.place(p);
            }
            let now = self.moment.now;
            if let Some(p) = self.players.get_mut(i) {
                if !p.closed && !has(there, p.id) {
                    p.closed = true;
                    // What was meant for it is not done if it is opened again.
                    p.piece = p.piece.saturating_add(1);
                    p.plays = false;
                    p.doubt = None;
                    p.spot = match place {
                        Some(at) => Some(Spot { at, seen: now }),
                        None => None,
                    };
                    closed.push(p.id);
                }
            }
            i = i.saturating_add(1);
        }
        closed
    }

    /// A place that was being chosen in a piece that is gone is chosen no longer.
    fn drop_stale_aim(&mut self) -> bool {
        let Some(aim) = self.aim else {
            return false;
        };
        let mut last = None;
        if let Some(p) = self.player(aim.player) {
            if !p.closed && p.piece == aim.piece && p.can.seek {
                last = p.last_second();
            }
        }
        self.aim = match last {
            Some(last) => Some(Aim {
                to: least(aim.to, last),
                ..aim
            }),
            None => None,
        };
        last.is_none()
    }

    /// Looks at everyone who takes part in what is under way.
    fn mark_errand(&mut self) {
        let mut taken = self.errand.take();
        if let Some(errand) = &mut taken {
            let mut i = 0;
            while i < errand.parts.len() {
                if let Some(part) = errand.parts.get_mut(i) {
                    if is_open(part) {
                        part.fate = self.fate(errand.doing, errand.since, part);
                    }
                }
                i = i.saturating_add(1);
            }
        }
        self.errand = taken;
    }

    /// What a message shows about one part.
    fn fate(&self, doing: Doing, since: u64, part: &Part) -> Fate {
        let Some(id) = part.player else {
            return part.fate;
        };
        let Some(p) = self.player(id) else {
            return Fate::Closed;
        };
        if p.closed {
            return Fate::Closed;
        }
        let other = p.piece != part.piece;
        // If nobody knew before how it stood, what the message says may be older than
        // the request.
        let stale = p.is_doubted() && matches!(part.fate, Fate::Open);
        match doing {
            Doing::Pausing if !p.plays && !stale => Fate::Did,
            Doing::Starting if p.plays && !stale => Fate::Did,
            Doing::Turning(_) if other => Fate::Did,
            // The first press of many players goes to the start of the same piece.
            Doing::Turning(false) => match p.spot {
                Some(spot) if has_landed(spot, 0, since) => Fate::Did,
                _ => part.fate,
            },
            Doing::Going(_) | Doing::Stepping(_) if other => Fate::Other,
            Doing::Going(to) => match p.spot {
                Some(spot) if has_landed(spot, to, since) => Fate::Did,
                _ => part.fate,
            },
            Doing::Stepping(_) => match p.spot {
                Some(spot) if spot.seen > since => Fate::Did,
                _ => part.fate,
            },
            _ => part.fate,
        }
    }

    /// The answer to a request.
    fn answered(&mut self, ask: u32, reply: Reply, turn: &mut Turn) {
        if let Some(raised) = self.raised {
            if raised.ask == ask {
                self.raised = None;
                if !matches!(reply, Reply::Done) {
                    if let Some(p) = self.player(raised.player) {
                        turn.say(Some(Word::NotDone(copy(&p.app))));
                    }
                }
                return;
            }
        }
        if let Some(reading) = self.reading {
            if reading.ask == ask {
                self.reading = None;
                self.has_read(reply, reading.was_down, turn);
                return;
            }
        }
        let now = self.moment.now;
        let mut taken = self.errand.take();
        let mut all_said = true;
        if let Some(errand) = &mut taken {
            let mut i = 0;
            while i < errand.parts.len() {
                if let Some(part) = errand.parts.get_mut(i) {
                    if part.ask == ask && is_open(part) {
                        part.fate = self.fate_of_answer(errand.doing, reply, part);
                    }
                    if matches!(part.fate, Fate::Open) {
                        all_said = false;
                    }
                }
                i = i.saturating_add(1);
            }
            let soon = now.saturating_add(SHOW_MS);
            if all_said && soon < errand.until {
                errand.until = soon;
            }
        }
        self.errand = taken;
        self.end_errand(turn);
        self.go_on(turn);
    }

    /// What an answer means for the part it belongs to.
    fn fate_of_answer(&self, doing: Doing, reply: Reply, part: &Part) -> Fate {
        let mut plays = None;
        if let Some(id) = part.player {
            if let Some(p) = self.player(id) {
                plays = Some(p.plays);
            }
        }
        match reply {
            Reply::Refused => Fate::Refused,
            Reply::Unknown => Fate::Mute,
            Reply::Done => match doing {
                // Told already, by a message that could not be trusted alone.
                Doing::Pausing if matches!(plays, Some(false)) => Fate::Did,
                Doing::Starting if matches!(plays, Some(true)) => Fate::Did,
                // A message has to show these.
                Doing::Pausing
                | Doing::Starting
                | Doing::Going(_)
                | Doing::Stepping(_)
                | Doing::Turning(_) => Fate::Said,
                _ => Fate::Did,
            },
        }
    }

    /// The players were asked anew.
    fn has_read(&mut self, reply: Reply, was_down: bool, turn: &mut Turn) {
        if !matches!(reply, Reply::Done) || self.is_down() {
            turn.say(Some(Word::NoAnswer));
            return;
        }
        self.end_doubts();
        self.drop_closed(false);
        self.choose_one_that_is_shown();
        // That it is back was said when its message came.
        if !was_down {
            turn.say(Some(if self.players.is_empty() {
                Word::ReadNone
            } else {
                Word::Read
            }));
        }
    }

    /// Every player has said how it stands.
    fn end_doubts(&mut self) {
        let mut i = 0;
        while i < self.players.len() {
            if let Some(p) = self.players.get_mut(i) {
                p.doubt = None;
            }
            i = i.saturating_add(1);
        }
    }

    /// What is under way has taken too long.
    fn too_late(&mut self, turn: &mut Turn) {
        let mut taken = self.errand.take();
        if let Some(errand) = &mut taken {
            let mut i = 0;
            while i < errand.parts.len() {
                if let Some(part) = errand.parts.get_mut(i) {
                    if is_open(part) {
                        part.fate = self.fate_when_late(errand.doing, errand.since, *part);
                    }
                }
                i = i.saturating_add(1);
            }
        }
        self.errand = taken;
        self.end_errand(turn);
        self.go_on(turn);
    }

    /// No message has shown it. If the daemon said that a jump was done, the place
    /// that was asked for is taken as the new one.
    fn fate_when_late(&mut self, doing: Doing, since: u64, part: Part) -> Fate {
        if !matches!(part.fate, Fate::Said) {
            return Fate::Mute;
        }
        let now = self.moment.now;
        let mut place = None;
        if let Some(id) = part.player {
            place = self.place_of(id);
        }
        let Some(place) = place else {
            return Fate::Closed;
        };
        let Some(p) = self.players.get_mut(place) else {
            return Fate::Closed;
        };
        // A place that was read since is the truth, wherever it is.
        let mut told = false;
        if let Some(spot) = p.spot {
            told = spot.seen > since;
        }
        match doing {
            Doing::Going(to) => {
                if !told {
                    p.spot = Some(Spot {
                        at: inside(to, p.length),
                        seen: now,
                    });
                }
                Fate::Did
            }
            Doing::Stepping(_) => Fate::Did,
            // There may be no next piece.
            Doing::Turning(_) => Fate::Did,
            _ => Fate::Mute,
        }
    }

    /// Ends what is under way once everyone has come to an end with it.
    fn end_errand(&mut self, turn: &mut Turn) {
        let Some(errand) = self.errand.take() else {
            return;
        };
        let mut i = 0;
        while i < errand.parts.len() {
            if let Some(part) = errand.parts.get(i) {
                if is_open(part) {
                    self.errand = Some(errand);
                    return;
                }
            }
            i = i.saturating_add(1);
        }
        self.begin_doubts(&errand);
        let word = self.word_of(&errand);
        turn.say(word);
    }

    /// Nobody knows about those that did not answer.
    fn begin_doubts(&mut self, errand: &Errand) {
        let play = match errand.doing {
            Doing::Pausing => false,
            Doing::Starting => true,
            _ => return,
        };
        let since = errand.since;
        let from = self.moment.now;
        let mut i = 0;
        while i < errand.parts.len() {
            if let Some(part) = errand.parts.get(i) {
                let doubt = match part.fate {
                    Fate::Mute => Some(Doubt { play, since, from }),
                    Fate::Did => None,
                    // It would not: what was not known before is not known now.
                    _ => {
                        i = i.saturating_add(1);
                        continue;
                    }
                };
                if let Some(id) = part.player {
                    if let Some(place) = self.place_of(id) {
                        if let Some(p) = self.players.get_mut(place) {
                            p.doubt = doubt;
                        }
                    }
                }
            }
            i = i.saturating_add(1);
        }
    }

    /// What is said at the end.
    fn word_of(&mut self, errand: &Errand) -> Option<Word> {
        if matches!(errand.doing, Doing::Pausing) {
            return self.word_of_pause(errand);
        }
        let Some(part) = errand.parts.get(0) else {
            return None;
        };
        let mut place = None;
        if let Some(id) = part.player {
            place = self.place_of(id);
        }
        match part.fate {
            Fate::Closed => return None,
            Fate::Refused => {
                let mut app = Vec::new();
                if let Some(place) = place {
                    if let Some(p) = self.players.get(place) {
                        app = copy(&p.app);
                    }
                }
                return Some(Word::NotDone(app));
            }
            Fate::Mute if !matches!(errand.doing, Doing::Starting) => {
                return Some(Word::NoAnswer);
            }
            _ => {}
        }
        match errand.doing {
            Doing::Following => {
                let mut name = None;
                if let Some(id) = self.bar {
                    name = self.title_of(id);
                }
                return Some(Word::Follows(name));
            }
            Doing::Ruling(rules) => {
                self.rules = rules;
                self.choose_one_that_is_shown();
                return Some(Word::RulesAre(rules));
            }
            _ => {}
        }
        if let Doing::Checking = errand.doing {
            self.end_doubts();
        }
        let Some(place) = place else {
            return None;
        };
        let Some(p) = self.players.get(place) else {
            return None;
        };
        let name = copy(&p.title);
        match errand.doing {
            Doing::Starting => {
                if matches!(part.fate, Fate::Mute) {
                    return Some(Word::NotSure { name, play: true });
                }
                Some(self.word_plays(p))
            }
            Doing::Going(_) => {
                if matches!(part.fate, Fate::Other) {
                    return Some(Word::Began(name));
                }
                match self.place(p) {
                    Some(at) => Some(Word::At {
                        name,
                        at: seconds(at),
                    }),
                    None => None,
                }
            }
            Doing::Stepping(by) => {
                if matches!(part.fate, Fate::Other) {
                    return Some(Word::Began(name));
                }
                Some(Word::Stepped { name, by })
            }
            Doing::Turning(_) | Doing::Checking => {
                if p.plays {
                    Some(Word::Plays {
                        name,
                        others: 0,
                        other: None,
                    })
                } else {
                    Some(Word::IsPaused(name))
                }
            }
            Doing::Keeping => Some(Word::Keeps(name)),
            Doing::Setting(buttons) => Some(Word::ButtonsAre(buttons, by_seconds(buttons, p.kind))),
            _ => None,
        }
    }

    /// A player plays, and who else does.
    fn word_plays(&self, p: &Player) -> Word {
        let loud = self.loud();
        let mut others: usize = 0;
        let mut other = None;
        let mut i = 0;
        while i < loud.len() {
            if let Some(id) = loud.get(i) {
                if *id != p.id {
                    others = others.saturating_add(1);
                    if other.is_none() {
                        other = self.title_of(*id);
                    }
                }
            }
            i = i.saturating_add(1);
        }
        Word::Plays {
            name: copy(&p.title),
            others,
            other,
        }
    }

    /// What is said when one or more were paused.
    fn word_of_pause(&self, errand: &Errand) -> Option<Word> {
        let mut paused: usize = 0;
        let mut first = None;
        let mut worst = None;
        let mut i = 0;
        while i < errand.parts.len() {
            if let Some(part) = errand.parts.get(i) {
                if let Some(id) = part.player {
                    if let Some(p) = self.player(id) {
                        match part.fate {
                            Fate::Did => {
                                paused = paused.saturating_add(1);
                                if first.is_none() {
                                    first = Some(p);
                                }
                            }
                            Fate::Refused => worst = Some(Word::NotDone(copy(&p.app))),
                            Fate::Mute => {
                                worst = Some(Word::NotSure {
                                    name: copy(&p.title),
                                    play: false,
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
            i = i.saturating_add(1);
        }
        // What did not work is more important than what did.
        if worst.is_some() {
            return worst;
        }
        let mut still = None;
        let loud = self.loud();
        if let Some(id) = loud.get(0) {
            still = self.title_of(*id);
        }
        let Some(p) = first else {
            return None;
        };
        if paused > 1 {
            return Some(Word::PausedMany {
                count: paused,
                still,
            });
        }
        Some(Word::Paused {
            name: copy(&p.title),
            at: match self.place(p) {
                Some(place) => Some(seconds(place)),
                None => None,
            },
            still,
        })
    }

    /// The title of what a player plays.
    pub(crate) fn title_of(&self, id: PlayerId) -> Option<Text> {
        match self.player(id) {
            Some(p) => Some(copy(&p.title)),
            None => None,
        }
    }

    /// Says that a player was closed: the chosen one, or the one that was kept on the
    /// bar. Of others only the row goes.
    fn say_closed(
        &mut self,
        closed: &[PlayerId],
        kept: Option<PlayerId>,
        lost: bool,
        turn: &mut Turn,
    ) {
        let mut i = 0;
        while i < closed.len() {
            if let Some(id) = closed.get(i) {
                let follows = is_same(kept, Some(*id));
                if follows || self.is_chosen(*id) {
                    if let Some(p) = self.player(*id) {
                        turn.say(Some(Word::Closed {
                            app: copy(&p.app),
                            follows,
                            lost: lost && self.is_chosen(*id),
                        }));
                    }
                }
            }
            i = i.saturating_add(1);
        }
    }

    /// Says what has changed by itself, and keeps a key that was meant for before from
    /// undoing it.
    fn say_changes(&mut self, changes: &[Change], lost: bool, turn: &mut Turn) {
        let until = self.moment.now.saturating_add(GUARD_MS);
        let mut i = 0;
        while i < changes.len() {
            if let Some(change) = changes.get(i) {
                let mut word = None;
                let mut guard = None;
                if let Some(p) = self.player(change.player) {
                    // Of the others only the rows change.
                    let turned = p.plays != change.played && self.is_chosen(p.id);
                    let ended = !p.plays && self.is_at_end(p);
                    if turned && !change.asked && !change.doubted {
                        guard = Some(Guard {
                            player: p.id,
                            plays: p.plays,
                            ended,
                            until,
                        });
                    }
                    let name = copy(&p.title);
                    if lost && change.other && self.is_chosen(p.id) {
                        word = Some(Word::Began(name));
                    } else if lost && self.is_chosen(p.id) {
                        word = Some(Word::NothingJumped);
                    } else if turned && change.doubted {
                        word = Some(if p.plays {
                            self.word_plays(p)
                        } else {
                            Word::IsPaused(name)
                        });
                    } else if turned && !change.asked && !change.new {
                        word = Some(if p.plays {
                            Word::StartedElsewhere(name)
                        } else if ended {
                            Word::Ended(name)
                        } else {
                            Word::PausedElsewhere(name)
                        });
                    }
                }
                if guard.is_some() {
                    self.guard = guard;
                }
                turn.say(word);
            }
            i = i.saturating_add(1);
        }
    }

    /// Does what was waiting, once nothing is under way.
    fn go_on(&mut self, turn: &mut Turn) {
        if self.errand.is_some() {
            return;
        }
        let Some(next) = self.next.take() else {
            return;
        };
        match next {
            Next::Pause(wanted) => {
                let able = self.stoppable();
                let mut list = Vec::new();
                let mut i = 0;
                while i < able.len() {
                    if let Some(id) = able.get(i) {
                        if holds(&wanted, *id) {
                            list.push(*id);
                        }
                    }
                    i = i.saturating_add(1);
                }
                self.pause(&list, turn);
            }
            Next::Go { player, piece, to } => {
                let mut same_piece = false;
                let mut word = None;
                let mut to = to;
                if let Some(p) = self.player(player) {
                    to = p.no_further(to);
                    same_piece = !p.closed && p.piece == piece && p.can.seek && p.length.is_some();
                    if !p.closed && !same_piece {
                        word = Some(Word::Began(copy(&p.title)));
                    }
                }
                if same_piece {
                    self.go(player, to, turn);
                } else {
                    turn.say(word);
                }
            }
        }
    }
}

impl Player {
    /// Ends the doubt if what was told now is about later, or is what was wanted.
    fn settle_doubt(&mut self) {
        let Some(doubt) = self.doubt else {
            return;
        };
        let mut later = false;
        if let Some(spot) = self.spot {
            later = spot.seen > doubt.since;
        }
        if later || self.plays == doubt.play {
            self.doubt = None;
        }
    }
}

/// Are both the same player, or both none?
fn is_same(a: Option<PlayerId>, b: Option<PlayerId>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x == y,
        (None, None) => true,
        _ => false,
    }
}

/// Is a player in this list?
pub(crate) fn holds(list: &[PlayerId], id: PlayerId) -> bool {
    let mut i = 0;
    while i < list.len() {
        if let Some(x) = list.get(i) {
            if *x == id {
                return true;
            }
        }
        i = i.saturating_add(1);
    }
    false
}
