//! What the owner wants: why it cannot be done now, or what is asked for it.

use crate::find::Net;
use crate::model::{ANSWER_MS, Doing, Errand, Model};
use crate::news::Turn;
use crate::seam::{CityId, Now, Want};
use crate::show::{Why, Wish, Word};
use crate::text::Text;

impl Model {
    /// Why this cannot be done now. `None` if it can.
    pub fn why(&self, wish: Wish) -> Option<Why> {
        if wish == Wish::Read {
            return if self.reading.is_some() {
                Some(Why::Reading)
            } else {
                None
            };
        }
        if self.is_down() {
            return Some(Why::Down);
        }
        let about = match wish {
            Wish::Remove(id) => Some(id),
            _ => self.chosen,
        };
        let city = match about {
            Some(id) => self.city(id),
            None => None,
        };
        if city.is_none() && wish != Wish::Automatic && wish != Wish::Look {
            return Some(if self.find.net == Net::Looking {
                Why::Looking
            } else {
                Why::NoCity
            });
        }
        if wish == Wish::Now {
            return if self.shift.is_now() {
                Some(Why::IsNow)
            } else {
                None
            };
        }
        if let Some(errand) = &self.errand {
            return Some(Why::Busy(errand.doing));
        }
        if wish == Wish::Automatic {
            return self.why_not_automatic();
        }
        if wish == Wish::Look {
            return self.why_not_look();
        }
        let Some(city) = city else {
            return Some(Why::NoCity);
        };
        match wish {
            Wish::Save if city.told.saved => Some(Why::IsSaved(city.id)),
            Wish::Here if !city.told.saved => Some(Why::SaveFirst),
            Wish::Here => {
                if self.place.paused || self.place.doubt.is_some() {
                    Some(Why::Paused)
                } else if self.is_here(city.id) && self.place.by_hand {
                    Some(Why::IsByHand(city.id))
                } else if city.told.place.is_empty() {
                    Some(Why::NoPlace(city.id))
                } else {
                    None
                }
            }
            Wish::Remove(_) => {
                if !city.told.saved {
                    Some(Why::NotSaved)
                } else if city.told.home {
                    Some(Why::IsHome)
                } else if self.is_here(city.id) {
                    Some(Why::IsHere)
                } else if self.is_doubted(city.id) {
                    Some(Why::PerhapsHere)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Why the switch over the list cannot be moved.
    fn why_not_automatic(&self) -> Option<Why> {
        if !self.is_automatic() {
            return None;
        }
        match self.here() {
            Some(here) if here.told.saved => None,
            Some(here) => Some(Why::HereNotSaved(here.id)),
            None => Some(Why::NoCity),
        }
    }

    /// Why the place cannot be found once more.
    fn why_not_look(&self) -> Option<Why> {
        if self.place.paused || self.place.doubt.is_some() {
            Some(Why::Paused)
        } else if self.place.by_hand {
            Some(Why::ByHand)
        } else {
            None
        }
    }

    /// Does what the owner wants, or says why not.
    pub fn wish(&mut self, now: Now, wish: Wish) -> Turn {
        let mut turn = self.pass(now);
        if let Some(why) = self.why(wish) {
            turn.says = Some(Word::Why(why));
            return turn;
        }
        match wish {
            Wish::Now => self.back_to_now(),
            Wish::Read => self.read(&mut turn),
            Wish::Look => {
                let name = self.name_of_here();
                self.errand(None, name, Doing::Looking, Want::Look, &mut turn);
            }
            Wish::Automatic => {
                let here = if self.is_automatic() {
                    self.place.here
                } else {
                    None
                };
                let name = self.name_of_here();
                match here {
                    Some(id) => {
                        self.errand(Some(id), name, Doing::Holding(id), Want::Hold, &mut turn);
                    }
                    None => self.errand(None, name, Doing::Finding, Want::Find, &mut turn),
                }
            }
            Wish::Save => {
                if let Some(id) = self.chosen {
                    self.errand_for(id, Doing::Saving(id), Want::Save, &mut turn);
                }
            }
            Wish::Here => {
                if let Some(id) = self.chosen {
                    self.errand_for(id, Doing::Setting(id), Want::Here, &mut turn);
                }
            }
            Wish::Remove(id) => {
                self.errand_for(id, Doing::Removing(id), Want::Remove, &mut turn);
            }
        }
        turn
    }

    /// Begins something that is about one place.
    fn errand_for(&mut self, id: CityId, doing: Doing, want: Want, turn: &mut Turn) {
        let name = match self.city(id) {
            Some(city) => self.name_of(city),
            None => Vec::new(),
        };
        self.errand(Some(id), name, doing, want, turn);
    }

    /// Begins something.
    fn errand(
        &mut self,
        about: Option<CityId>,
        name: Text,
        doing: Doing,
        want: Want,
        turn: &mut Turn,
    ) {
        let ask = self.ask(about, want);
        self.errand = Some(Errand {
            doing,
            name,
            ask: ask.number,
            said: false,
            until: self.now.ms.saturating_add(ANSWER_MS),
        });
        turn.asks.push(ask);
    }
}
