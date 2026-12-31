//! The hand: presses, pointing and gestures. One gesture is one edit.

use super::{AWAY_PX, Effect, Engine, FieldId, Focus, Gesture, SPENT_MS, Say, Tone, Value};
use crate::core::field::{Choice, Control, Mark, Zone, moved_pair};
use crate::core::ids::OptionId;
use crate::core::input::{Grip, Pointed, Spot, Target};
use crate::core::plain::is;
use crate::core::ruler::{clamp, even, nearest, place};
use crate::core::view::{Chord, Role};

impl Engine {
    /// The hand has pressed something and let go of it.
    pub(super) fn pressed(&mut self, target: Target) {
        // The browser sends a click after a gesture; it means nothing.
        if self.now < self.spent_until {
            self.spent_until = 0;
            return;
        }
        let asks = self.asks();
        match target {
            Target::Command(id) => {
                let Some(place) = self.view.command_place(id) else {
                    return;
                };
                let Some(c) = self.view.commands.get(place) else {
                    return;
                };
                if self.in_question(c) == asks && self.command_seen(c, false) {
                    self.run_command(place);
                }
            }
            Target::Tab(id) if !asks && self.page_seen() => {
                let Some(place) = self.view.tab_place(id) else {
                    return;
                };
                if let Some(t) = self.view.tabs.get(place) {
                    if t.asleep.is_none() || t.key != Chord::None {
                        self.open_tab(place);
                    }
                }
            }
            Target::Row(id) if !asks => self.pick_row(id, Focus::List),
            Target::Tick(id) if !asks => self.tell(Effect::Tick(id)),
            Target::Field(id, spot) => {
                if let Some(place) = self.view.field_place(id, asks) {
                    if self.field_seen(place) {
                        self.press_field(place, spot);
                    }
                }
            }
            Target::Leads(goto) => self.go(goto),
            _ => {}
        }
    }

    /// Why a field cannot be used.
    fn why_not(&self, place: usize) -> Option<Say> {
        match self.view.fields.get(place) {
            Some(f) => Some(match f.why {
                Some(why) => Say::Own(why),
                None if f.saving => Say::Saving(f.name),
                None => Say::NotAvailable(f.name),
            }),
            None => None,
        }
    }

    /// Opens a field unless it is open already.
    fn enter_once(&mut self, place: usize) {
        if self.edit.is_none() || !is(self.field, place) {
            self.enter(place);
        }
    }

    /// A press on a field.
    fn press_field(&mut self, place: usize, spot: Spot) {
        if !self.is_ready(place) {
            if let Some(say) = self.why_not(place) {
                self.say(say, Tone::Plain);
            }
            return;
        }
        let Some(f) = self.view.fields.get(place) else {
            return;
        };
        let id = f.id;
        match &f.control {
            Control::Switch { .. } => self.flip(place),
            Control::Pick { options, .. } => {
                let Some(option) = option_at(options, spot) else {
                    self.enter_again(place, id);
                    return;
                };
                self.enter(place);
                self.put(place, Value::Pick(Some(option)));
                self.save_by_hand();
            }
            Control::Number {
                value,
                min,
                max,
                step,
            } => {
                let now = value.unwrap_or(0);
                let to = match spot {
                    Spot::Less => now.saturating_sub(*step),
                    Spot::More => now.saturating_add(*step),
                    _ => {
                        self.enter_again(place, id);
                        return;
                    }
                };
                let to = clamp(to, *min, *max);
                self.enter(place);
                self.put(place, Value::Number(Some(to)));
                self.save_by_hand();
            }
            Control::Address { .. } => {
                self.enter_once(place);
                if let (Spot::Part(part), Some(f)) = (spot, self.view.fields.get_mut(place)) {
                    f.control.hold(part);
                    f.fresh = true;
                }
            }
            Control::Words { .. } => {
                self.enter_once(place);
                if let Some(f) = self.view.fields.get_mut(place) {
                    f.fresh = false;
                }
            }
            Control::Slider { .. } | Control::Pair { .. } => self.enter_once(place),
            Control::Own { .. } => {}
        }
    }

    /// Opens a field that may be open already. The original then takes the
    /// present draft for the old value: question 14.
    fn enter_again(&mut self, place: usize, id: FieldId) {
        if is(self.field, place) && self.is_changed() && !self.asks() {
            self.tell(Effect::DraftLost(id));
        }
        self.enter(place);
    }

    /// A press that has changed a value saves it, but not in a question.
    fn save_by_hand(&mut self) {
        if !self.asks() {
            self.save();
        }
    }

    /// What the bar says for a button: its name, or why it sleeps.
    fn says_command(&self, id: crate::core::ids::CommandId) -> Option<Say> {
        let Some(i) = self.view.command_place(id) else {
            return None;
        };
        let Some(c) = self.view.commands.get(i) else {
            return None;
        };
        let look = self.view.bar.look;
        if c.role == Role::Look && look.asleep {
            return Some(match look.why {
                Some(why) => Say::Own(why),
                None => Say::StillLooking,
            });
        }
        if let (true, Some(why)) = (c.asleep, c.why) {
            return Some(Say::Own(why));
        }
        if let Some(h) = c.holding {
            if let (true, Some(on)) = (h.on, h.name_on) {
                return Some(Say::Own(on));
            }
        }
        Some(Say::Own(c.name))
    }

    /// The pointer is on something; the bar says what it is or does.
    pub(super) fn point(&mut self, at: Option<Pointed>) {
        if self.gesture.is_some() {
            return;
        }
        let say = match at {
            None => None,
            Some(Pointed::Own(label)) => Some(Say::Own(label)),
            Some(Pointed::Command(id)) => self.says_command(id),
            Some(Pointed::Tab(id)) => match self.view.tab_place(id) {
                Some(i) => match self.view.tabs.get(i) {
                    Some(t) => Some(Say::Own(t.asleep.unwrap_or(t.name))),
                    None => None,
                },
                None => None,
            },
            Some(Pointed::Field(id)) => match self.view.any_field(id) {
                Some(i) => match self.view.fields.get(i) {
                    Some(f) => Some(match (f.off, f.why) {
                        (true, Some(why)) => Say::Own(why),
                        (true, None) => Say::NotAvailable(f.name),
                        (false, _) => Say::Own(f.help.unwrap_or(f.name)),
                    }),
                    None => None,
                },
                None => None,
            },
        };
        self.pointed = match say {
            Some(say) => Some((say, Tone::Plain)),
            None => None,
        };
    }

    /// The hand takes hold of a field.
    pub(super) fn drag_start(&mut self, id: FieldId, grip: Grip) {
        self.gesture = None;
        self.spent_until = 0;
        let asks = self.asks();
        let Some(place) = self.view.field_place(id, asks) else {
            return;
        };
        if !self.field_seen(place) || !self.is_ready(place) {
            return;
        }
        let Some(own) = self.reads_itself(place, grip.picture) else {
            return;
        };
        self.enter_once(place);
        self.gesture = Some(Gesture {
            field: place,
            dead: false,
            away: false,
            stay: false,
            own,
            mark: None,
        });
        self.pointed = None;
        if own {
            self.tell(Effect::Dragged {
                field: id,
                grip,
                first: true,
            });
        } else {
            self.drag_move(grip);
        }
    }

    /// The hand moves.
    pub(super) fn drag_move(&mut self, grip: Grip) {
        let Some(g) = self.gesture else {
            return;
        };
        if g.dead {
            return;
        }
        let place = g.field;
        let Some(f) = self.view.fields.get(place) else {
            return;
        };
        if g.own {
            let effect = Effect::Dragged {
                field: f.id,
                grip,
                first: false,
            };
            self.tell(effect);
            return;
        }
        // The edit was saved or left meanwhile: question 15.
        if self.edit.is_none() || !is(self.field, place) {
            return;
        }
        let away = grip.beyond > AWAY_PX;
        let Some((new, mark)) = under_the_hand(&f.control, g.mark, grip.point) else {
            return;
        };
        if let Some(mark) = mark {
            self.hold_mark(place, mark);
        }
        if !self.slides(place) {
            self.put(place, new);
            return;
        }
        // Pulled far away, a slider shows its old value again.
        self.hold_away(away);
        match (away, self.value_before()) {
            (true, Some(before)) => self.put(place, before),
            _ => self.put(place, new),
        }
    }

    /// The value the open edit began with.
    fn value_before(&self) -> Option<Value> {
        match &self.edit {
            Some(e) => Some(e.before.clone()),
            None => None,
        }
    }

    /// Does the panel read the hand on this field by itself? `None` if a
    /// field of this kind cannot be dragged.
    fn reads_itself(&self, place: usize, picture: bool) -> Option<bool> {
        let Some(f) = self.view.fields.get(place) else {
            return None;
        };
        match &f.control {
            Control::Own { .. } => Some(true),
            Control::Slider { .. } | Control::Pair { .. } | Control::Address { .. } => {
                Some(picture)
            }
            _ => {
                if picture {
                    Some(true)
                } else {
                    None
                }
            }
        }
    }

    /// Remembers whether the hand is too far away.
    fn hold_away(&mut self, away: bool) {
        if let Some(g) = &mut self.gesture {
            g.away = away;
        }
    }

    /// Remembers which mark is in the hand.
    fn hold_mark(&mut self, place: usize, mark: Mark) {
        if let Some(g) = &mut self.gesture {
            g.mark = Some(mark);
        }
        if let Some(f) = self.view.fields.get_mut(place) {
            f.control.hold(match mark {
                Mark::Lower => 0,
                Mark::Upper => 1,
            });
        }
    }

    /// The hand lets go.
    pub(super) fn drag_end(&mut self) {
        let Some(g) = self.gesture.take() else {
            return;
        };
        self.spent_until = self.now.saturating_add(SPENT_MS);
        if g.stay || g.dead || self.edit.is_none() || !is(self.field, g.field) {
            return;
        }
        if g.away {
            self.drop_edit();
            return;
        }
        if g.own && !self.acts_at(g.field) && !self.is_changed() {
            self.edit = None;
        } else if !is(self.zone_at(g.field), Zone::Question) {
            self.save();
        }
    }

    /// Is the field at this place a slider?
    fn slides(&self, place: usize) -> bool {
        match self.view.fields.get(place) {
            Some(f) => matches!(f.control, Control::Slider { .. }),
            None => false,
        }
    }
}

/// The option under the hand, if it can be chosen.
fn option_at(options: &[Choice], spot: Spot) -> Option<OptionId> {
    let Spot::Option(option) = spot else {
        return None;
    };
    let mut i = 0;
    while i < options.len() {
        if let Some(o) = options.get(i) {
            if o.id == option && !o.asleep {
                return Some(option);
            }
        }
        i = i.saturating_add(1);
    }
    None
}

/// How far a value stands from a point on the ruler.
fn place_apart(stops: &[crate::core::ruler::Stop], v: i64, at: i128) -> i128 {
    let p = place(stops, v);
    if p > at {
        p.saturating_sub(at)
    } else {
        at.saturating_sub(p)
    }
}

/// The value a field gets when the hand is at this point of its line, and the
/// mark of a pair that is in the hand. `held` is the mark that was taken
/// before.
fn under_the_hand(
    control: &Control,
    held: Option<Mark>,
    point: crate::core::ruler::Point,
) -> Option<(Value, Option<Mark>)> {
    match control {
        Control::Slider {
            min,
            max,
            step,
            stops,
            ..
        } => {
            if stops.is_empty() {
                Some((Value::Amount(even(point, *min, *max, *step)), None))
            } else {
                Some((
                    Value::Amount(nearest(stops, point, *min, *max, *step)),
                    None,
                ))
            }
        }
        Control::Address { parts, .. } => {
            let mut parts = *parts;
            if let Some(p) = parts.get_mut(4) {
                // Between 0 and 32.
                *p = Some(point.share(32) as u32);
            }
            Some((Value::Address(parts), None))
        }
        Control::Pair {
            lower,
            upper,
            min,
            max,
            gap,
            stops,
            ..
        } => {
            let to = nearest(stops, point, *min, *max, 1);
            let mark = match held {
                Some(m) => m,
                None => nearer_mark(stops, *lower, *upper, point.percent()),
            };
            let (a, b) = moved_pair((*lower, *upper), mark, to, (*min, *max), *gap);
            Some((Value::Pair(a, b), Some(mark)))
        }
        _ => None,
    }
}

/// The mark of a pair that stands nearer to a point; the upper one if both
/// are as near.
fn nearer_mark(stops: &[crate::core::ruler::Stop], lower: i64, upper: i64, at: i128) -> Mark {
    if place_apart(stops, lower, at) < place_apart(stops, upper, at) {
        Mark::Lower
    } else {
        Mark::Upper
    }
}
