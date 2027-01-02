//! What the owner wants: why it cannot be done now, or what is asked for it.

use crate::aim::{Aim, AimKey, moved};
use crate::model::{
    ANSWER_MS, Doing, Errand, Fate, Model, Next, Part, Player, READ_MS, Raised, Reading,
};
use crate::news::{Turn, holds};
use crate::seam::{PlayerId, Rules, Want};
use crate::show::{Main, Why, Wish, Word};
use crate::text::copy;
use crate::time::{from_seconds, least, seconds};

/// The least and the highest number of seconds a short sound may have.
pub const SHORT_S: (u32, u32) = (1, 60);

/// What a jump to a chosen place starts from.
struct Leap {
    /// Where the player is, in seconds, if that is known.
    now: Option<u64>,
    /// It is there already, or nobody has moved the aim.
    stays: bool,
    /// It is on its way to a place.
    goes: bool,
}

impl Model {
    /// The panel opens: a new order, and the first row is chosen.
    pub fn open(&mut self, now: u64) -> Turn {
        let turn = self.pass(now);
        self.searching = false;
        self.found = None;
        self.aim = None;
        self.drop_closed(false);
        self.sort();
        self.chosen = self.first_shown();
        turn
    }

    /// A row is chosen.
    pub fn choose(&mut self, id: PlayerId) {
        if self.is_chosen(id) || self.place_of(id).is_none() {
            return;
        }
        self.chosen = Some(id);
        self.aim = None;
        self.drop_closed(true);
        self.choose_one_that_is_shown();
    }

    /// Words are looked for, or no longer.
    pub fn search(&mut self, searching: bool) {
        if self.searching && !searching {
            self.found = self.chosen;
        }
        self.searching = searching;
        self.choose_one_that_is_shown();
    }

    /// What is under way keeps the next thing waiting.
    fn busy(&self) -> Option<Why> {
        match &self.errand {
            Some(errand) => Some(Why::Busy(errand.doing)),
            None => None,
        }
    }

    /// Why this cannot be done now. `None` if it can.
    pub fn why(&self, wish: Wish) -> Option<Why> {
        if let Wish::ShowShort(_) = wish {
            return None;
        }
        if let Wish::Read = wish {
            return match self.reading {
                Some(_) => Some(Why::Reading),
                None => self.busy(),
            };
        }
        if self.is_down() {
            return Some(Why::Down);
        }
        match wish {
            Wish::PauseAll => self.why_not_pause_all(),
            Wish::Check => {
                if self.doubted().is_none() {
                    Some(Why::NoDoubt)
                } else if self.reading.is_some() {
                    Some(Why::Reading)
                } else {
                    self.busy()
                }
            }
            Wish::ShortOnBar(_) | Wish::ShortUpTo(_) => self.busy(),
            Wish::FollowOrNot => {
                if !self.has_open_player() {
                    Some(Why::NoPlayer)
                } else if self.bar.is_none() {
                    Some(Why::OnlyShort)
                } else {
                    self.busy()
                }
            }
            _ => match self.here() {
                Some(p) => self.why_not_here(p, wish),
                None => Some(if self.players.is_empty() {
                    Why::NoPlayer
                } else {
                    Why::NotChosen
                }),
            },
        }
    }

    /// Why nothing can be paused.
    fn why_not_pause_all(&self) -> Option<Why> {
        if !self.stoppable().is_empty() {
            return None;
        }
        let loud = self.loud();
        let mut i = 0;
        while i < loud.len() {
            if let Some(id) = loud.get(i) {
                if !self.is_pausing(*id) {
                    return Some(Why::NoPause(*id));
                }
            }
            i = i.saturating_add(1);
        }
        Some(if loud.is_empty() {
            Why::Quiet
        } else {
            Why::Pausing
        })
    }

    /// Why this cannot be done with the chosen player.
    fn why_not_here(&self, p: &Player, wish: Wish) -> Option<Why> {
        let id = p.id;
        if let Wish::Audio = wish {
            return None;
        }
        if p.closed {
            return Some(Why::Closed(id));
        }
        match wish {
            Wish::PlayOrPause => {
                if self.is_loud(p) {
                    if !p.can.pause {
                        Some(Why::NoPause(id))
                    } else if self.is_pausing(id) {
                        Some(Why::Pausing)
                    } else {
                        None
                    }
                } else if !p.can.play {
                    Some(Why::NoPlay(id))
                } else {
                    self.busy()
                }
            }
            Wish::Raise => {
                if p.can.raise {
                    None
                } else {
                    Some(Why::NoWindow(id))
                }
            }
            Wish::Previous if !p.can.previous => Some(Why::NoPrevious(id)),
            Wish::Next if !p.can.next => Some(Why::NoNext(id)),
            Wish::Aim | Wish::Hop(_) | Wish::Jump if !p.can.seek => Some(Why::NoSeek(id)),
            Wish::Aim if p.length.is_none() => Some(Why::NoLength),
            Wish::Hop(by) => self.why_not_hop(p, by),
            Wish::Jump => self.why_not_jump(),
            _ => self.busy(),
        }
    }

    /// Why it cannot go on or back.
    fn why_not_hop(&self, p: &Player, by: i64) -> Option<Why> {
        if self.aim.is_some() {
            return None;
        }
        if self.goes_to(p).is_some() || self.steps(p).is_some() {
            return None;
        }
        if by > 0 && self.is_at_end(p) {
            return Some(Why::AtEnd);
        }
        if let (true, Some(0)) = (by < 0, self.place(p)) {
            return Some(Why::AtStart);
        }
        self.busy()
    }

    /// The seconds a player is on its way to go, when no place could be named.
    fn steps(&self, p: &Player) -> Option<i64> {
        match &self.errand {
            Some(errand) => match errand.doing {
                Doing::Stepping(by) if self.is_part_of_errand(p.id) => Some(by),
                _ => None,
            },
            None => None,
        }
    }

    /// Does what the owner wants, or says why not.
    pub fn wish(&mut self, now: u64, wish: Wish) -> Turn {
        let mut turn = self.pass(now);
        if let Some(why) = self.why(wish) {
            turn.says = Some(Word::Why(why));
            return turn;
        }
        match wish {
            Wish::PlayOrPause => self.play_or_pause(&mut turn),
            Wish::PauseAll => {
                let list = self.stoppable();
                self.pause_or_wait(list, &mut turn);
            }
            Wish::Check => {
                let player = self.doubted();
                self.errand(player, Doing::Checking, Want::Read, &mut turn);
            }
            Wish::Previous => {
                self.errand(
                    self.chosen,
                    Doing::Turning(false),
                    Want::Previous,
                    &mut turn,
                );
            }
            Wish::Next => self.errand(self.chosen, Doing::Turning(true), Want::Next, &mut turn),
            Wish::Hop(by) => self.hop(by, &mut turn),
            Wish::Aim => self.take_aim(),
            Wish::Jump => self.jump(&mut turn),
            Wish::Raise => {
                let ask = self.ask(self.chosen, Want::Raise);
                if let Some(player) = self.chosen {
                    self.raised = Some(Raised {
                        ask: ask.number,
                        player,
                    });
                }
                turn.asks.push(ask);
            }
            Wish::Audio => {
                let ask = self.ask(self.chosen, Want::Audio);
                turn.asks.push(ask);
            }
            Wish::KeepHere => {
                let mut kept = false;
                if let Some(id) = self.chosen {
                    kept = self.is_kept(id);
                }
                self.keep(if kept { None } else { self.chosen }, &mut turn);
            }
            Wish::FollowOrNot => self.follow_or_not(&mut turn),
            Wish::Buttons(buttons) => {
                let mut are = false;
                if let Some(p) = self.here() {
                    are = p.buttons == buttons;
                }
                if !are {
                    let doing = Doing::Setting(buttons);
                    self.errand(self.chosen, doing, Want::Buttons(buttons), &mut turn);
                }
            }
            Wish::Read => {
                let ask = self.ask(None, Want::Read);
                self.reading = Some(Reading {
                    ask: ask.number,
                    until: self.now.saturating_add(READ_MS),
                    was_down: self.is_down(),
                });
                turn.asks.push(ask);
            }
            Wish::ShortOnBar(short_on_bar) => {
                let rules = Rules {
                    short_on_bar,
                    short_s: self.rules.short_s,
                };
                self.errand(None, Doing::Ruling(rules), Want::Rules(rules), &mut turn);
            }
            Wish::ShortUpTo(short_s) => {
                let (min, max) = SHORT_S;
                let rules = Rules {
                    short_on_bar: self.rules.short_on_bar,
                    short_s: if short_s < min {
                        min
                    } else if short_s > max {
                        max
                    } else {
                        short_s
                    },
                };
                self.errand(None, Doing::Ruling(rules), Want::Rules(rules), &mut turn);
            }
            Wish::ShowShort(show) => {
                self.show_short = show;
                self.found = None;
                self.choose_one_that_is_shown();
                turn.say(Some(Word::ShowsShort(show)));
            }
        }
        turn
    }

    /// Begins something that is about one player, or about none.
    fn errand(&mut self, player: Option<PlayerId>, doing: Doing, want: Want, turn: &mut Turn) {
        // All players are read, not only this one.
        let about = if matches!(want, Want::Read) {
            None
        } else {
            player
        };
        let ask = self.ask(about, want);
        let mut piece = 0;
        if let Some(id) = player {
            if let Some(p) = self.player(id) {
                piece = p.piece;
            }
        }
        let mut parts = Vec::new();
        parts.push(Part {
            player,
            ask: ask.number,
            piece,
            fate: Fate::Open,
        });
        self.errand = Some(Errand {
            doing,
            parts,
            since: self.now,
            until: self.now.saturating_add(ANSWER_MS),
        });
        turn.asks.push(ask);
    }

    /// Pauses these at once. Who cannot be paused is left out.
    pub(crate) fn pause(&mut self, list: &[PlayerId], turn: &mut Turn) {
        let mut parts = Vec::new();
        let mut i = 0;
        while i < list.len() {
            if let Some(id) = list.get(i) {
                let mut piece = None;
                if let Some(p) = self.player(*id) {
                    if p.can.pause && !p.closed {
                        piece = Some(p.piece);
                    }
                }
                if let Some(piece) = piece {
                    let ask = self.ask(Some(*id), Want::Pause);
                    parts.push(Part {
                        player: Some(*id),
                        ask: ask.number,
                        piece,
                        fate: Fate::Open,
                    });
                    turn.asks.push(ask);
                }
            }
            i = i.saturating_add(1);
        }
        if parts.is_empty() {
            return;
        }
        self.errand = Some(Errand {
            doing: Doing::Pausing,
            parts,
            since: self.now,
            until: self.now.saturating_add(ANSWER_MS),
        });
    }

    /// Pauses these now, or as soon as nothing else is under way.
    fn pause_or_wait(&mut self, list: Vec<PlayerId>, turn: &mut Turn) {
        if self.errand.is_none() {
            self.pause(&list, turn);
            return;
        }
        let mut all = list;
        if let Some(Next::Pause(before)) = &self.next {
            let mut i = 0;
            while i < before.len() {
                if let Some(id) = before.get(i) {
                    if !holds(&all, *id) {
                        all.push(*id);
                    }
                }
                i = i.saturating_add(1);
            }
        }
        self.next = Some(Next::Pause(all));
    }

    /// The large button.
    fn play_or_pause(&mut self, turn: &mut Turn) {
        let Some(id) = self.chosen else {
            return;
        };
        let stops = matches!(self.main(), Main::Pause | Main::PauseAgain);
        if let Some(guard) = self.guard {
            if guard.player == id && self.now < guard.until && guard.plays == stops {
                self.guard = None;
                turn.says = Some(Word::Why(if guard.plays {
                    Why::JustPlayed(id)
                } else if guard.ended {
                    Why::JustEnded(id)
                } else {
                    Why::JustPaused
                }));
                return;
            }
        }
        if !stops {
            self.errand(Some(id), Doing::Starting, Want::Play, turn);
            return;
        }
        let mut list = Vec::new();
        list.push(id);
        self.pause_or_wait(list, turn);
    }

    /// Keeps a player on the bar, or lets the bar follow.
    fn keep(&mut self, player: Option<PlayerId>, turn: &mut Turn) {
        match player {
            Some(_) => self.errand(player, Doing::Keeping, Want::Keep, turn),
            None => self.errand(None, Doing::Following, Want::Follow, turn),
        }
    }

    /// The switch over the list keeps the player that is seen on the bar. If that has
    /// just become another one, the first press only says so.
    fn follow_or_not(&mut self, turn: &mut Turn) {
        if self.kept.is_some() {
            self.keep(None, turn);
            return;
        }
        if let Some(bar) = self.bar {
            if self.now < self.bar_guard {
                self.bar_guard = 0;
                turn.says = Some(Word::Why(Why::JustTook(bar)));
                return;
            }
            self.keep(Some(bar), turn);
        }
    }

    /// 30 seconds on or back. While a place is being chosen, only that moves.
    fn hop(&mut self, by: i64, turn: &mut Turn) {
        if self.aim.is_some() {
            self.aim_key(AimKey::By(by));
            return;
        }
        let mut from = None;
        let mut stepped = None;
        let mut last = None;
        let mut player = None;
        if let Some(p) = self.here() {
            player = Some(p.id);
            last = p.last_second();
            stepped = self.steps(p);
            from = match (self.goes_to(p), self.place(p)) {
                (Some(to), _) if last.is_some() => Some(to),
                (None, Some(place)) if last.is_some() && !self.is_silent() && !p.is_doubted() => {
                    Some(place)
                }
                _ => None,
            };
        }
        let Some(id) = player else {
            return;
        };
        if let (Some(from), None) = (from, stepped) {
            let mut to = moved(seconds(from), by);
            if let Some(last) = last {
                to = least(to, last);
            }
            self.go(id, from_seconds(to), turn);
            return;
        }
        let all = match stepped {
            Some(before) => before.saturating_add(by),
            None => by,
        };
        self.errand(Some(id), Doing::Stepping(all), Want::Step(by), turn);
    }

    /// Why the chosen place cannot be asked for. It waits for its turn behind what is under
    /// way, but a pause that waits already is more important.
    fn why_not_jump(&self) -> Option<Why> {
        let Some(aim) = &self.aim else {
            return Some(Why::NoAim);
        };
        let from = self.leap(aim);
        if !from.stays && !from.goes && matches!(self.next, Some(Next::Pause(_))) {
            return self.busy();
        }
        None
    }

    /// What a jump to this place starts from.
    fn leap(&self, aim: &Aim) -> Leap {
        let mut now = None;
        let mut known = false;
        let mut goes = false;
        if let Some(p) = self.player(aim.player) {
            goes = self.goes_to(p).is_some();
            if let Some(place) = self.place(p) {
                now = Some(seconds(place));
            }
            known = !self.is_silent() && !p.is_doubted();
        }
        let same = match now {
            Some(now) => known && !goes && now == aim.to,
            None => false,
        };
        Leap {
            now,
            stays: same || !aim.moved,
            goes,
        }
    }

    /// Enter or Tab while a place is chosen.
    fn jump(&mut self, turn: &mut Turn) {
        let Some(aim) = self.aim.take() else {
            return;
        };
        let from = self.leap(&aim);
        if from.stays {
            turn.say(Some(Word::Stays(from.now)));
            return;
        }
        let to = from_seconds(aim.to);
        // On its way to another place it goes to this one instead.
        if self.errand.is_some() && !from.goes {
            self.next = Some(Next::Go {
                player: aim.player,
                piece: aim.piece,
                to,
            });
            return;
        }
        self.go(aim.player, to, turn);
    }

    /// Asks a player to go to a place, in milliseconds.
    pub(crate) fn go(&mut self, id: PlayerId, to: u64, turn: &mut Turn) {
        let mut from = None;
        let mut name = None;
        if let Some(p) = self.player(id) {
            // Where it will be once it has done what was asked before.
            from = match self.goes_to(p) {
                Some(before) => Some(before),
                None => self.place(p),
            };
            name = Some(copy(&p.title));
        }
        let mut by = None;
        if let Some(from) = from {
            let far = (to as i64).saturating_sub(from as i64);
            // Rounded to whole seconds.
            let half = if far < 0 { -500 } else { 500 };
            by = far.saturating_add(half).checked_div(1000);
        }
        if let (Some(0), Some(name)) = (by, name) {
            turn.say(Some(Word::At {
                name,
                at: seconds(to),
            }));
            return;
        }
        self.errand(Some(id), Doing::Going(to), Want::Go { to, by }, turn);
    }
}
