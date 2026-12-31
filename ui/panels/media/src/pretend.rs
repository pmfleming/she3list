//! A made-up daemon with made-up players. It does what the real one does and also
//! what `SPECS.md` says the real one still lacks. Nothing in it has ever been played
//! by anybody: titles, names and pictures are invented here.

use frame::words::Words;
use kit::picture::Picture;
use kit_core::desk::words::letters;
use media_core::seam::{Ask, Buttons, Can, Kind, News, Reply, Rules, Spot, Told, Want};
use media_core::text::Text;
use media_core::time::{USUAL, place_at};

use crate::drawn;
use crate::source::Source;

/// How long a player takes to obey, in milliseconds.
const OBEYS: u64 = 520;
/// How long it takes to go to another place.
const JUMPS: u64 = 900;
/// How long reading all players takes.
const READS: u64 = 1500;
/// When the made-up day begins: ten to nine.
const MORNING: u32 = 530;

/// What the rules are before anybody changes them.
pub const RULES: Rules = Rules {
    short_on_bar: false,
    short_s: 10,
};

/// Everything a player can say it can do.
const ALL: Can = Can {
    play: true,
    pause: true,
    seek: true,
    next: true,
    previous: true,
    raise: true,
};
/// One piece and no others.
const ONE: Can = Can {
    next: false,
    previous: false,
    ..ALL
};

/// What a player can play.
#[derive(Clone)]
struct Piece {
    title: Text,
    artist: Text,
    album: Text,
    art: Text,
    /// In milliseconds.
    length: Option<u64>,
}

struct Fake {
    told: Told,
    pieces: Vec<Piece>,
    at: usize,
    /// The higher, the later it began. 0 for never.
    begun: u32,
}

impl Fake {
    fn place(&self, now: u64) -> Option<u64> {
        let spot = self.told.place?;
        Some(place_at(
            spot,
            self.told.speed,
            self.told.plays,
            self.told.length,
            now,
        ))
    }

    /// Puts it where it is, so that it can start or stop there.
    fn settle(&mut self, now: u64) {
        self.told.place = self.place(now).map(|at| Spot { at, seen: now });
    }

    fn go(&mut self, to: u64, now: u64) {
        let to = to.min(self.told.length.unwrap_or(u64::MAX));
        if self.told.place.is_some() {
            self.told.place = Some(Spot { at: to, seen: now });
        }
    }

    /// Takes up another of its pieces, at the start.
    fn turn(&mut self, on: bool, now: u64) {
        let count = self.pieces.len();
        self.at = (self.at + if on { 1 } else { count - 1 }) % count;
        self.show();
        self.go(0, now);
    }

    fn show(&mut self) {
        let piece = self.pieces[self.at].clone();
        self.told.title = piece.title;
        self.told.artist = piece.artist;
        self.told.album = piece.album;
        self.told.art = piece.art;
        self.told.length = piece.length;
    }

    /// When its piece comes to its end.
    fn ends(&self) -> Option<u64> {
        let (spot, length) = (self.told.place?, self.told.length?);
        let left = length.saturating_sub(spot.at) * 1000;
        let left = left.div_ceil(u64::from(self.told.speed.max(1)));
        self.told.plays.then(|| spot.seen + left)
    }
}

/// The made-up daemon.
pub struct Pretend {
    fakes: Vec<Fake>,
    kept: Option<Text>,
    rules: Rules,
    begun: u32,
    works: Vec<(u64, Ask)>,
    /// It takes requests and never answers.
    pub(crate) mute: bool,
}

/// The players it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    /// Music, with two pieces.
    Reed,
    /// A message in a browser.
    Chime,
    /// A film on a page, which tells neither its length nor its place.
    Clip,
    /// An episode, a little faster.
    Cast,
    /// A part of a book.
    Book,
    /// A stream.
    Radio,
    /// A film with a very long title.
    Reel,
}

impl Who {
    pub(crate) fn key(self) -> Text {
        letters(match self {
            Who::Reed => "reed",
            Who::Chime => "chime",
            Who::Clip => "clip",
            Who::Cast => "cast",
            Who::Book => "book",
            Who::Radio => "radio",
            Who::Reel => "reel",
        })
    }
}

impl Default for Pretend {
    fn default() -> Self {
        Self {
            fakes: Vec::new(),
            kept: None,
            rules: RULES,
            begun: 0,
            works: Vec::new(),
            mute: false,
        }
    }
}

impl Pretend {
    /// An ordinary morning: some music, a message that has rung, an episode.
    pub fn morning(words: &Words) -> Self {
        let mut all = Self::default();
        all.add(words, &[Who::Reed, Who::Chime, Who::Cast]);
        all.begin(Who::Cast);
        all.begin(Who::Reed);
        all
    }

    /// Opens players. They stand still, and none has ever begun.
    pub(crate) fn add(&mut self, words: &Words, who: &[Who]) {
        self.fakes.extend(who.iter().map(|who| player(words, *who)));
    }

    pub(crate) fn close(&mut self, who: Who) {
        self.fakes.retain(|it| it.told.key != who.key());
    }

    fn of(&mut self, who: Who) -> &mut Told {
        let found = self.fakes.iter_mut().find(|it| it.told.key == who.key());
        &mut found.expect("only an open player is asked").told
    }

    /// It is the one that began last, though it stands still.
    pub(crate) fn begin(&mut self, who: Who) {
        self.begun += 1;
        let begun = self.begun;
        for fake in self.fakes.iter_mut().filter(|it| it.told.key == who.key()) {
            fake.begun = begun;
        }
    }

    /// It plays, from this second if there is one.
    pub(crate) fn play(&mut self, who: Who, at: Option<u64>) {
        self.begin(who);
        let told = self.of(who);
        told.plays = true;
        if let Some(at) = at {
            told.place = Some(Spot {
                at: at * 1000,
                seen: 0,
            });
        }
    }

    /// Its second piece, at this second.
    pub(crate) fn second(&mut self, who: Who, at: u64) {
        for fake in self.fakes.iter_mut().filter(|it| it.told.key == who.key()) {
            fake.turn(true, 0);
            fake.go(at * 1000, 0);
        }
    }

    pub(crate) fn without_picture(&mut self, who: Who) {
        self.of(who).art = Text::new();
    }

    pub(crate) fn keep(&mut self, who: Who) {
        self.kept = Some(who.key());
    }

    /// Who has the bar: the one that is kept there, else what plays and began last,
    /// else what began last, else the first. Short sounds are left out unless the
    /// rules let them in.
    fn bar(&self) -> Option<Text> {
        if self.kept.is_some() {
            return self.kept.clone();
        }
        let short = |it: &&Fake| match (it.told.kind, it.told.length) {
            (Kind::Unknown, Some(length)) => length / 1000 <= u64::from(self.rules.short_s),
            _ => false,
        };
        let may = |it: &&Fake| self.rules.short_on_bar || !short(it);
        let mut best: Option<&Fake> = None;
        for fake in self.fakes.iter().filter(may) {
            let rank = |it: &Fake| (it.told.plays, it.begun);
            if best.is_none_or(|best| rank(fake) > rank(best)) {
                best = Some(fake);
            }
        }
        best.map(|it| it.told.key.clone())
    }

    /// Everything about all players.
    pub(crate) fn told(&self) -> News {
        News::Told {
            players: self.fakes.iter().map(|it| it.told.clone()).collect(),
            bar: self.bar(),
            kept: self.kept.clone(),
        }
    }

    /// Does what was asked, and tells of it.
    fn obey(&mut self, ask: &Ask, now: u64) -> Vec<News> {
        let answer = |reply| News::Answer {
            ask: ask.number,
            reply,
        };
        let begun = self.begun + 1;
        let fake = self.fakes.iter_mut().find(|it| it.told.key == ask.key);
        match (ask.want, fake) {
            (Want::Read, _) => {}
            (Want::Follow, _) => self.kept = None,
            (Want::Rules(rules), _) => {
                self.rules = rules;
                return vec![News::Rules(rules), self.told(), answer(Reply::Done)];
            }
            (Want::Raise | Want::Audio, _) => return vec![answer(Reply::Done)],
            // It was closed meanwhile.
            (_, None) => return vec![answer(Reply::Refused)],
            (Want::Play, Some(fake)) => {
                if fake.told.length.is_some() && fake.place(now) >= fake.told.length {
                    fake.go(0, now);
                }
                fake.settle(now);
                fake.told.plays = true;
                (fake.begun, self.begun) = (begun, begun);
            }
            (Want::Pause, Some(fake)) => {
                fake.settle(now);
                fake.told.plays = false;
            }
            (Want::Next, Some(fake)) => fake.turn(true, now),
            (Want::Previous, Some(fake)) => fake.turn(false, now),
            (Want::Go { to, .. }, Some(fake)) => fake.go(to, now),
            (Want::Step(by), Some(fake)) => {
                if let Some(at) = fake.place(now) {
                    fake.go(at.saturating_add_signed(by * 1000), now);
                }
            }
            (Want::Keep, Some(_)) => self.kept = Some(ask.key.clone()),
            (Want::Buttons(buttons), Some(fake)) => fake.told.buttons = buttons,
        }
        vec![self.told(), answer(Reply::Done)]
    }

    /// A piece has come to its end: the next one begins, or it stands still there.
    fn end_pieces(&mut self, now: u64) -> bool {
        let mut any = false;
        for fake in &mut self.fakes {
            if fake.ends().is_none_or(|end| end > now) {
                continue;
            }
            any = true;
            if fake.told.can.next {
                fake.turn(true, now);
            } else {
                fake.settle(now);
                fake.told.plays = false;
            }
        }
        any
    }
}

impl Source for Pretend {
    fn ask(&mut self, now: u64, ask: Ask) {
        if self.mute {
            return;
        }
        let takes = match ask.want {
            Want::Go { .. } | Want::Step(_) => JUMPS,
            Want::Read => READS,
            _ => OBEYS,
        };
        self.works.push((now + takes, ask));
    }

    fn minute(&self, now: u64) -> u32 {
        MORNING + (now / 60_000) as u32
    }

    fn picture(&self, name: &str) -> Option<Picture> {
        drawn::picture(name)
    }

    fn due(&self) -> Option<u64> {
        let works = self.works.iter().map(|(due, _)| *due);
        works.chain(self.fakes.iter().filter_map(Fake::ends)).min()
    }

    fn pass(&mut self, now: u64) -> Vec<News> {
        let works = std::mem::take(&mut self.works);
        let (due, later): (Vec<_>, Vec<_>) = works.into_iter().partition(|(due, _)| *due <= now);
        self.works = later;
        let mut news: Vec<_> = (due.iter())
            .flat_map(|(_, ask)| self.obey(ask, now))
            .collect();
        if self.end_pieces(now) {
            news.push(self.told());
        }
        news
    }
}

fn player(words: &Words, who: Who) -> Fake {
    let said = |text: &str| letters(&words.say(text));
    let at = |name, usual| Some(words.number(name, usual) as u64 * 1000);
    let piece = |title, artist, album, art, length| Piece {
        title: said(title),
        artist: said(artist),
        album: said(album),
        art: letters(art),
        length,
    };
    // The program, the one it is open in, the kind, its pieces, and where it is.
    let (app, via, kind, pieces, place) = match who {
        Who::Reed => (
            "Reedpipe",
            "",
            Kind::Music,
            vec![
                piece(
                    "Paper Lanterns",
                    "Salt Harbour",
                    "Low Tide Letters",
                    "lanterns",
                    at("reed length", 287),
                ),
                piece(
                    "Gravel Road",
                    "The Understudies",
                    "",
                    "road",
                    at("second length", 193),
                ),
            ],
            at("reed place", 71),
        ),
        Who::Chime => (
            "Lantern",
            "",
            Kind::Unknown,
            vec![piece("New message", "", "", "", at("chime length", 3))],
            at("chime length", 3),
        ),
        Who::Clip => (
            "Clipyard",
            "Lantern",
            Kind::Film,
            vec![piece(
                "Why do garden gates squeak only on Tuesdays?",
                "The Shed Channel",
                "",
                "gate",
                None,
            )],
            None,
        ),
        Who::Cast => (
            "Burrow Casts",
            "",
            Kind::Podcast,
            vec![piece(
                "Where the ferry stops",
                "Slow Ground",
                "Second year",
                "ferry",
                at("cast length", 3105),
            )],
            at("cast place", 1512),
        ),
        Who::Book => (
            "Longshelf",
            "",
            Kind::Book,
            vec![piece(
                "Chapter 4: The orchard",
                "N. Quill",
                "The Tin Weathervane",
                "vane",
                at("book length", 2218),
            )],
            at("book place", 1390),
        ),
        Who::Radio => (
            "Lantern",
            "",
            Kind::Unknown,
            vec![piece("Dune Radio", "", "", "", None)],
            at("radio place", 2515),
        ),
        Who::Reel => (
            "Reelhouse",
            "Lantern",
            Kind::Film,
            vec![piece(
                "Along the old canal by lamplight: who dug it, who paid for it, and why \
                 nobody has ever counted the bridges twice (whole film, with subtitles)",
                "The Towpath Film Club with the Friends of Lock Nineteen",
                "",
                "canal",
                at("reel length", 13_320),
            )],
            at("reel place", 3905),
        ),
    };
    let can = match who {
        Who::Reed => ALL,
        Who::Radio => Can { seek: false, ..ONE },
        _ => ONE,
    };
    let mut fake = Fake {
        told: Told {
            key: who.key(),
            app: said(app),
            via: said(via),
            kind,
            title: Text::new(),
            artist: Text::new(),
            album: Text::new(),
            art: Text::new(),
            plays: false,
            length: None,
            place: place.map(|at| Spot { at, seen: 0 }),
            speed: if who == Who::Cast { 1200 } else { USUAL },
            can,
            buttons: Buttons::Automatic,
        },
        pieces,
        at: 0,
        begun: 0,
    };
    fake.show();
    fake
}
