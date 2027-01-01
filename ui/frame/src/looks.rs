//! How a panel's things look. The engine knows them as numbers and rules; a panel
//! says here which sign, picture and place each of them has.
//!
//! Every method has an answer already, so a panel says only what is special about
//! it. The defaults draw everything the engine shows: rows with their names, one
//! card with all fields, all commands under the name of the page.

use gpui::{App, ParentElement as _, SharedString, div};
use kit::button::{Button, ButtonData, Place as Seat};
use kit::declare::{Described, Kind, Reports};
use kit::head::Tile;
use kit::lines::{Figures, KeyPart, Known};
use kit::list::Item;
use kit::page::{Gauge, Stand};
use kit::picture::Cover;
use kit::question::Piece;
use kit::reason::Reason;
use kit::row::RowData;
use kit::seam::{Grip, Part, Reporter, Spot};
use kit::status::{Enter, Tone};
use kit::tiles::Strip;
use kit::tokens::{Hue, size};
use kit::{Icon, Sign};
use kit_core::core::engine::Engine;
use kit_core::core::field::{Control, Field};
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label, OptionId, TabId};
use kit_core::core::input::Act;
use kit_core::desk::Host;
use kit_core::desk::words::{Texts, string};

use crate::buttons;
use crate::meant::Meant;
use crate::pictured::Pictured;

/// How a field looks.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldLook {
    /// Its sign.
    pub sign: Sign,
    /// Its options are pictures; only the chosen one has its name beside them.
    pub pictures: bool,
    /// The same as wide as there is room and so high, without that name.
    pub signs: Option<u16>,
    /// How many lines of a long list are seen.
    pub lines: usize,
    /// Its text stands in the middle, as a short code does.
    pub centred: bool,
    /// Said while its text is empty.
    pub placeholder: SharedString,
    /// How wide the place of its name is, for a page whose names are longer than most.
    pub name: Option<f32>,
    /// Up to here a linked pair cannot go.
    pub forbidden: Option<i64>,
    /// Figures under a linked pair while it is edited.
    pub ticks: Vec<i64>,
    /// The values of several things, while they are not the same.
    pub several: Vec<i64>,
    /// How high its own picture is, if it draws one, see [`Looks::own`]. It has the
    /// whole line.
    pub height: f32,
    /// Its own picture reaches further out than the lines around it, with room for
    /// the ring.
    pub wide: bool,
    /// Its own picture has all the room of the page, see [`Block::Picture`], or the
    /// place it has on a [`Block::Stage`]. A switch there has its sign beside it and no
    /// name.
    pub page: bool,
    /// Its options are tiles with a small bar in each, see [`Looks::strip`].
    pub tiles: bool,
    /// The key that sets it from anywhere, shown beside a switch.
    pub key: SharedString,
}

impl Default for FieldLook {
    fn default() -> Self {
        Self {
            sign: Sign::Tag,
            pictures: false,
            signs: None,
            lines: 3,
            centred: false,
            placeholder: SharedString::default(),
            name: None,
            forbidden: None,
            ticks: Vec::new(),
            several: Vec::new(),
            height: 46.,
            wide: false,
            page: false,
            tiles: false,
            key: SharedString::default(),
        }
    }
}

impl From<Sign> for FieldLook {
    fn from(sign: Sign) -> Self {
        Self {
            sign,
            ..Self::default()
        }
    }
}

/// How a command looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLook {
    /// Its sign.
    pub sign: Sign,
    /// It removes something.
    pub danger: bool,
    /// It is at work now.
    pub busy: bool,
    /// It is drawn pressed, or not. The engine does not know of it: what it calls
    /// holding is a command that it presses and lets go by itself.
    pub on: Option<bool>,
    /// It is the switch in the line over the list, and `on` says how it stands:
    /// nobody can say, if it is `None`. Unless it sleeps, that is drawn as a warning.
    pub switch: bool,
    /// That switch shows its sign.
    pub signed: bool,
    /// It is not drawn now, in the head of the page or in the status line. Its key
    /// still works, and says why it does not if the command sleeps.
    pub hidden: bool,
    /// It stands out among its neighbours: Enter runs it now.
    pub accent: bool,
    /// What stands on it in the place of its key; nothing at all if it is empty.
    pub chip: Option<&'static str>,
    /// Why it looks as if it could not be used, although a press on it is taken: the
    /// panel answers that itself, with the same sentence.
    pub dim: Option<Reason>,
}

impl From<Sign> for CommandLook {
    fn from(sign: Sign) -> Self {
        Self {
            sign,
            danger: false,
            busy: false,
            on: None,
            switch: false,
            signed: false,
            hidden: false,
            accent: false,
            chip: None,
            dim: None,
        }
    }
}

/// What Enter does while the marker is on nothing that takes it. What it does and why it
/// cannot are one value, so that neither can be that of something else.
#[derive(Debug, Clone, PartialEq)]
pub enum EnterLook {
    /// It presses the main button: why it does not is the reason of that button. In another
    /// word than the name of the button, if there is a shorter one.
    Main(Option<SharedString>),
    /// It does this, whatever the main button does.
    Own(Enter),
    /// Nothing, and nothing is said of it.
    Nothing,
}

/// What stands over a group of rows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeadingLook {
    /// Its name.
    pub name: SharedString,
    /// What it says at its right end while nothing is looked for.
    pub count: Option<SharedString>,
    /// It stays when nothing is under it.
    pub keep: bool,
    /// What belongs under it is still being looked for.
    pub busy: bool,
    /// So many grey rows stand under it, for those that are not there yet.
    pub bones: u8,
    /// It never says how many rows follow.
    pub uncounted: bool,
}

/// What the list shows.
#[derive(Debug, Clone, PartialEq)]
pub enum ListLook {
    /// No list and no search: the panel is only a page.
    None,
    /// The engine's rows, under these headings.
    Rows(Vec<HeadingLook>),
    /// Rows that cannot be used now, as they were last seen.
    Ghosts(Vec<Item>),
    /// Shapes where rows would be.
    Stand(Stand),
}

/// What stands over the page.
#[derive(Debug, Clone, PartialEq)]
pub struct HeadLook {
    /// What stands for the thing.
    pub tile: Tile,
    /// Its name.
    pub name: SharedString,
    /// Its state.
    pub state: Option<SharedString>,
    /// A light before its state, in the colour of this tone.
    pub lamp: Option<Tone>,
}

/// A line of a card.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// A field. Left out while the engine does not show it.
    Field(FieldId),
    /// Something to read.
    Read {
        /// Its sign.
        sign: Sign,
        /// Its name.
        name: SharedString,
        /// What it is.
        value: SharedString,
        /// Why it can only be read, if it stands among fields that can be set: then it is as
        /// wide as they are and has a lock.
        locked: Option<Reason>,
        /// The command that copies it.
        copy: Option<CommandId>,
    },
    /// A message of the past.
    Log {
        /// What it is about.
        sign: Sign,
        /// How it sounds.
        tone: Tone,
        /// When it was.
        time: SharedString,
        /// What happened.
        text: SharedString,
    },
    /// The picture of a piece.
    Artwork {
        /// The picture, or the sign that stands for it.
        cover: Cover,
        /// The colour of the sign.
        hue: Hue,
        /// Whose it is, is gone.
        gone: bool,
        /// What it shows.
        name: SharedString,
    },
    /// What is known of a thing, side by side.
    Known(Vec<Known>),
    /// A time in large figures.
    Clock {
        /// The time.
        time: SharedString,
        /// How it stands.
        figures: Figures,
        /// A few words beside it.
        note: SharedString,
        /// The commands at its end.
        commands: Vec<CommandId>,
    },
    /// What some keys do.
    Keys {
        /// Its sign.
        sign: Sign,
        /// Its name.
        name: SharedString,
        /// The keys.
        keys: Vec<KeyPart>,
    },
}

/// How a field stands on a [`Block::Board`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stands {
    /// As a line of a card does, with its sign and its name.
    Line,
    /// Only what can be set. The ground says what it is.
    Only,
    /// It is a picture of the panel's own, see [`Looks::own`], drawn over the whole
    /// board, for several fields that share one picture. The marker is at this place.
    Free(f32, f32),
}

/// A field on a [`Block::Board`].
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The field. Left out while the engine does not show it.
    pub field: FieldId,
    /// Its left, its top, its width and its height. Of one that is [`Stands::Free`]
    /// this is what has to be seen when the marker comes to it.
    pub at: [f32; 4],
    /// How it stands there.
    pub stands: Stands,
}

/// A page that is one picture, so wide and so high. Where there is less room, all of it gets
/// smaller. What lies under the fields and the buttons is [`Looks::scene`].
#[derive(Debug, Clone, PartialEq)]
pub struct StageLook {
    /// How wide and how high it is.
    pub size: (f32, f32),
    /// The fields on it, each with its left, its top, its width and its height. They are
    /// pictures of the panel with [`FieldLook::page`], or switches with it.
    pub fields: Vec<(FieldId, [f32; 4])>,
    /// The commands whose button stands on it, at the top of its place and in the middle.
    /// Such a one has no other button on the page.
    pub buttons: Vec<(CommandId, [f32; 4])>,
}

/// The commands of a panel, for a picture that has buttons on it. Each comes with the name
/// that it has now, and with its reason if it sleeps: a picture does not say them itself.
pub struct Commands<'a> {
    pub(crate) data: &'a dyn Fn(CommandId) -> Option<ButtonData>,
    pub(crate) lit: bool,
    pub(crate) reporter: &'a Reporter,
}

impl Commands<'_> {
    /// What is drawn of this command, if the panel has it now.
    pub fn data(&self, id: CommandId) -> Option<ButtonData> {
        (self.data)(id)
    }

    /// Its button. Where the head of the page would have one too, [`CommandLook::hidden`]
    /// leaves that out.
    pub fn button(&self, id: CommandId, seat: Seat) -> Option<Button> {
        Some(Button::new(self.data(id)?, seat, self.reporter).lit(self.lit))
    }
}

/// A part of a page.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Lines on one ground.
    Card(Vec<Line>),
    /// Commands side by side.
    Shelf(Vec<CommandId>),
    /// Large figures side by side.
    Gauges(Vec<Gauge>),
    /// The page is one picture with fields and buttons on it, see [`StageLook`].
    Stage(StageLook),
    /// What is picked, with commands beside it.
    Picked(Vec<Piece>, Vec<CommandId>),
    /// The page has nothing but this picture and these words.
    Nothing(Vec<Piece>, Option<SharedString>),
    /// Grey shapes: it is not known yet.
    Bones,
    /// The page is this field, a picture with [`FieldLook::page`]. Nothing is scrolled.
    Picture(FieldId),
    /// The page is a picture that nothing can be done with, see [`Looks::still`].
    Still,
    /// Fields at places of their own, on a picture this high, see [`Looks::ground`]. It
    /// is scrolled if there is less room.
    Board(f32, Vec<Placed>),
}

/// What a page shows. The fields and the commands on it are the engine's.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageLook {
    /// What stands over it.
    pub head: Option<HeadLook>,
    /// Its parts, from the top. Empty for one card with every field.
    pub blocks: Vec<Block>,
}

/// The picture and the words of a question.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuestionLook {
    /// The picture. A [`Piece::Left`] gets the seconds of the engine's countdown.
    pub pieces: Vec<Piece>,
    /// The words.
    pub text: SharedString,
}

/// How a panel looks, beside what the engine asks of it.
pub trait Looks: Host + Texts + 'static {
    /// The reason behind a label. A panel answers with [`Words::reason`], which knows the
    /// sentences that were made to be one.
    ///
    /// [`Words::reason`]: crate::words::Words::reason
    fn reason(&self, why: Label) -> Option<Reason>;

    /// Said in the empty search.
    fn search_hint(&self) -> SharedString {
        "Search".into()
    }

    /// How a field looks.
    fn field(&self, _: FieldId) -> FieldLook {
        FieldLook::default()
    }

    /// The picture of an option.
    fn option(&self, _: FieldId, _: OptionId) -> Option<Icon> {
        None
    }

    /// The bar as it would look with an option, for a field with
    /// [`FieldLook::tiles`].
    fn strip(&self, _: FieldId, _: OptionId) -> Option<Strip> {
        None
    }

    /// How a command looks.
    fn command(&self, _: CommandId) -> CommandLook {
        Sign::More.into()
    }

    /// The sign of a tab.
    fn tab(&self, _: TabId) -> Sign {
        Sign::Tag
    }

    /// The command that the tile of a row is, for a thing that is not in the list yet: a
    /// press on it adds the thing. Its name and why it sleeps are those of the command.
    fn adds(&self, _: &Row) -> Option<CommandId> {
        None
    }

    /// How a row looks. Its buttons and what its tile does are added from the engine's
    /// commands.
    fn row(&self, row: &Row) -> RowData {
        RowData::new(row.id.0, Sign::Tag, Hue::Steel, string(&row.name))
    }

    /// What the list shows.
    fn list(&self, engine: &Engine) -> ListLook {
        if engine.view().search.is_none() && engine.view().rows.is_empty() {
            ListLook::None
        } else {
            ListLook::Rows(Vec::new())
        }
    }

    /// What the page shows.
    fn page(&self, _: &Engine) -> PageLook {
        PageLook::default()
    }

    /// The question that is open.
    fn question(&self, engine: &Engine) -> QuestionLook {
        QuestionLook {
            pieces: Vec::new(),
            text: match engine.view().question {
                Some(question) => self.text(question.says).into(),
                None => SharedString::default(),
            },
        }
    }

    /// The seconds a countdown started with, if the engine joined it later.
    fn seconds(&self) -> Option<u32> {
        None
    }

    /// How much is left of a countdown that the panel counts by itself, 0 to 1, for a
    /// status line with the engine's `told`.
    fn left(&self) -> Option<f32> {
        None
    }

    /// What a field of the panel's own kind is called where assistive technology is told of it,
    /// see [`Looks::own`]. That is its name, unless something else on the screen has the same.
    /// The sentences in the status line have its name in any case.
    fn told_as(&self, field: &Field) -> SharedString {
        self.text(field.name).into()
    }

    /// A field of the panel's own kind, [`FieldLook::height`] high. It comes with what it
    /// says of itself: [`Looks::told_as`], the reason if the field does not apply now, and
    /// its value. Nothing around it says them. How one is made stands in
    /// `ui/kit/WRITING.md`, under "A panel's own picture".
    fn own(
        &self,
        _: &Engine,
        field: &Field,
        asleep: Option<Reason>,
        reporter: &Reporter,
        _: &App,
    ) -> Pictured {
        let value = match &field.control {
            Control::Own { value, .. } => string(value),
            _ => String::new(),
        };
        let value = SharedString::from(value);
        let kind = Kind::Picture {
            name: self.told_as(field),
            value: Some(value.clone()),
        };
        let says = Described::new(kind)
            .asleep(asleep)
            .reports(Reports::Press(Part::Field(field.id.0, Spot::Whole)));
        Pictured::new(says, Some(reporter), |_, _, _| div().child(value))
    }

    /// The picture of a page with [`Block::Still`].
    fn still(&self, _: &Engine, _: &App) -> Pictured {
        Pictured::nothing()
    }

    /// What lies under the fields and the buttons of a page with [`Block::Stage`]. It gets
    /// the room of the whole picture, which may be smaller than it was meant.
    fn scene(&self, _: &Engine, _: &Commands, _: &App) -> Pictured {
        Pictured::nothing()
    }

    /// What lies under the fields of a page with [`Block::Board`]: the cards, the words
    /// and the pictures.
    fn ground(&self, _: &Engine, _: &Reporter, _: &App) -> Pictured {
        Pictured::nothing()
    }

    /// The pointer is over a picture that is a field, there, or over none any more. It
    /// does not come while the hand holds something. `true` if the panel looks different
    /// now. A key ends it too.
    fn over(&mut self, _: Option<(FieldId, Grip)>) -> bool {
        false
    }

    /// What acting on this would ask for, in any words: they are only compared. When they
    /// become others and it was not the owner who did that, then what the owner looks at is
    /// gone, even if it has the same place and name, and [`Self::lost`] comes. They must not
    /// change with the time alone.
    ///
    /// For a button no words at all say that a press on it does no harm, whatever it was meant
    /// for: it only reads, asks first, or ends something. Without an answer of the panel a
    /// button of the page asks for something about the chosen row.
    fn asks(&self, engine: &Engine, meant: Meant) -> String {
        match meant {
            Meant::Button(id) => buttons::about_a_row(engine, id),
            _ => String::new(),
        }
    }

    /// This is not there any more, or would do something else, and it was not the owner who
    /// changed that. A key was pressed that was meant for it. A panel that gives an answer
    /// keeps the key: nothing is done with it, and the answer says why. The engine gets it
    /// otherwise.
    ///
    /// An F key and a letter with Alt or Ctrl do not come here: they name what they are for.
    /// Every other key does, Tab and Ctrl+Enter too, for as long as [`Meant`] says.
    ///
    /// The first press on a button that does something else since less than two seconds comes
    /// here as well. It is kept in any case, and without an answer the frame says why.
    fn lost(&mut self, _: Meant) -> Option<Vec<Act>> {
        None
    }

    /// What Enter does, with why it cannot.
    fn enter(&self, _: &Engine) -> EnterLook {
        EnterLook::Main(None)
    }

    /// A picture that takes the place of the whole page, for a panel that is
    /// neither a list nor a page of fields.
    fn whole(&self, _: &Engine, _: &Reporter, _: &App) -> Option<Pictured> {
        None
    }

    /// How many bytes at the beginning of the status line stand out.
    fn strong(&self, _: &Engine, _: &str) -> usize {
        0
    }

    /// The words of a warning are amber, not only the ground under them.
    fn amber(&self) -> bool {
        false
    }

    /// A name over a page that needs more than two lines is cut. Else its letters get
    /// smaller.
    fn brief(&self) -> bool {
        false
    }

    /// Names of things that may stand in the status line. When it is too long, a
    /// name is cut before what happened to it.
    fn names(&self) -> Vec<String> {
        Vec::new()
    }

    /// A part of the status line that may go before a name is cut.
    fn is_least(&self, _: &str) -> bool {
        false
    }

    /// What a command with the engine's role "copy" copies.
    fn copied(&self, _: CommandId) -> Option<String> {
        None
    }

    /// The engine as it is drawn next. For a panel whose sentences depend on what is
    /// seen, such as whether the page is folded away: they are asked for without the
    /// engine at hand.
    fn seen(&self, _: &Engine) {}

    /// How much height the body of a page has, before it is drawn. For a panel whose
    /// pictures get smaller on a low screen, so that the controls stay in sight. What
    /// is higher scrolls.
    fn room(&self, _high: f32) {}

    /// What time it is, before anything happens. In the engine's time.
    fn clock(&mut self, _now: u64) {}

    /// When the panel itself has something to say, in the engine's time.
    fn next_due(&self) -> Option<u64> {
        None
    }

    /// What it says now. Called when time has passed.
    fn wake(&mut self, _now: u64) -> Vec<Act> {
        Vec::new()
    }
}

/// The width of a name beside something to read.
pub(crate) const READ_NAME: gpui::Pixels = gpui::px(116.);
/// The same among fields.
pub(crate) const FIELD_NAME: gpui::Pixels = size::FIELD_NAME;
