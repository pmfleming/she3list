//! What goes into the engine and what comes out of it.

use super::field::Failed;
use super::field::Value;
use super::find::Row;
use super::ids::{CommandId, FieldId, OptionId, RowId, StateId, TabId};
use super::ruler::Point;
use super::say::{Say, Tone};
use super::text::{Letter, Selection, Text};
use super::view::{Goto, Homes, View};

/// A key.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Key {
    /// A character, the space among them.
    Char(Letter),
    /// Enter
    Enter,
    /// Esc
    Escape,
    /// Tab
    Tab,
    /// Backspace
    Backspace,
    /// Del
    Delete,
    /// ↑
    Up,
    /// ↓
    Down,
    /// ←
    Left,
    /// →
    Right,
    /// Home
    Home,
    /// End
    End,
    /// Page up
    PageUp,
    /// Page down
    PageDown,
    /// F1 to F12
    F(u8),
    /// Shift, Alt, Ctrl or Meta by itself.
    Modifier,
    /// Any other.
    Other,
}

/// A key with what is held down beside it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Press {
    /// The key.
    pub key: Key,
    /// Shift is down.
    pub shift: bool,
    /// Ctrl is down.
    pub ctrl: bool,
    /// Alt is down.
    pub alt: bool,
    /// Meta is down.
    pub meta: bool,
}

/// Where on a field the hand has pressed.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Spot {
    /// Anywhere.
    Whole,
    /// On this option.
    Option(OptionId),
    /// On the minus sign of a number.
    Less,
    /// On the plus sign of a number.
    More,
    /// On this part of an address.
    Part(u32),
}

/// What the hand has pressed.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Target {
    /// A button.
    Command(CommandId),
    /// A tab.
    Tab(TabId),
    /// A row.
    Row(RowId),
    /// The tick box of a row.
    Tick(RowId),
    /// A field.
    Field(FieldId, Spot),
    /// Anything else that leads somewhere.
    Leads(Goto),
    /// Nothing that answers.
    Elsewhere,
}

/// What the pointer is on.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Pointed {
    /// A button.
    Command(CommandId),
    /// A tab.
    Tab(TabId),
    /// A field.
    Field(FieldId),
    /// Something with a sentence of its own.
    Own(super::ids::Label),
}

/// The hand on a line, a row of bits or a picture.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub struct Grip {
    /// Along the line.
    pub point: Point,
    /// Down from the top of the picture. The engine only passes it on.
    pub y: i32,
    /// How far above or below the line the hand is, in pixels.
    pub beyond: u32,
    /// The hand is on a picture that the panel reads by itself.
    pub picture: bool,
}

/// What a panel can ask of the engine, at any time but during a drawing.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Act {
    /// Go to a state, as a command would.
    Go(Goto),
    /// Draw a state in the place of this one.
    Show(StateId),
    /// Say something for so many milliseconds; `None` for the usual time.
    Say(Say, Tone, Option<u64>),
    /// Fold the page away, or open it.
    Fold(bool),
    /// Give a field a value.
    Put(FieldId, Value),
    /// Give a field a value and remember it as saved.
    Set(FieldId, Value),
    /// Remember a saved value of a row that is not shown.
    Remember(RowId, FieldId, Value),
    /// Open a field for editing (`true`), or put the marker on it.
    Edit(FieldId, bool),
    /// Save the open edit.
    Save,
    /// Tell that a field's value is wrong, or right again.
    Wrong(FieldId, bool),
    /// Tell that a save failed, or that this is over.
    Failed(FieldId, Option<Failed>),
    /// Hold a part of the panel's own picture.
    Hold(FieldId, u32),
    /// Put a command to sleep, or wake it.
    Sleep(CommandId, bool),
    /// Open a tab.
    Tab(TabId),
    /// Open or close the settings.
    Settings(Option<TabId>),
    /// The service is well again: the message goes. The sentence, if any, is
    /// said. The label is what the bar says at rest from now on, if this
    /// drawing's own sentence was the message.
    Settle(Option<Say>, Option<super::ids::Label>),
    /// The message goes, nothing is said.
    Quiet,
    /// A draft was dropped elsewhere: nothing may bring it back.
    Forget,
    /// The panel used the arrow it was handed.
    KeyUsed,
    /// What is in the hand is not to be saved when it is let go.
    Stay,
    /// The values on the page belong to this now.
    Context(Option<u32>),
    /// The panel's homes are these now.
    Homes(Homes),
    /// The rows changed where they stand.
    Rows(Vec<Row>),
    /// Everything changed where it stands, but an open edit, what is on its
    /// way and the choice of row stay. With `true` the bar changes too.
    Follow(Box<View>, bool),
    /// This row stays in a search.
    Keep(RowId),
    /// Look the search up again, if it had found nothing.
    Again,
    /// Forget everything and begin anew.
    Reset,
}

/// Everything that can happen to the engine.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Input {
    /// A key was pressed.
    Key(Press),
    /// The search box holds this text now. `folded` is the same text in
    /// lower case.
    Search {
        /// The text.
        text: Text,
        /// The text in lower case.
        folded: Text,
        /// The chosen part.
        chosen: Selection,
    },
    /// The text box of the open field holds this text now.
    Typed {
        /// The text.
        text: Text,
        /// The chosen part.
        chosen: Selection,
    },
    /// The caret moved, in the search or in the open field.
    Chosen(Selection),
    /// The hand went into the search box.
    IntoSearch,
    /// The hand pressed something.
    Press(Target),
    /// The pointer is on something, or on nothing.
    Point(Option<Pointed>),
    /// The hand takes hold of a field.
    DragStart(FieldId, Grip),
    /// It moves.
    DragMove(Grip),
    /// It lets go.
    DragEnd,
    /// Alt went down or up.
    Alt(bool),
    /// Time went on.
    Tick,
    /// The answer to [`Effect::Show`].
    Drawn(Box<View>),
    /// The panel has done its part after an effect that asks for an answer:
    /// [`Effect::needs_answer`].
    Answered,
    /// The panel asks for something.
    Act(Act),
}

/// Everything the engine tells the panel.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Effect {
    /// Draw this state and answer with [`Input::Drawn`].
    Show(StateId),
    /// A state is drawn and the engine is ready in it.
    IsShown {
        /// The state now.
        now: StateId,
        /// The one before.
        was: StateId,
    },
    /// This message is laid over whatever is open. Begin the work.
    LaidOver(StateId),
    /// Save this. Answer with [`Input::Answered`].
    Save(FieldId, Value),
    /// A value was refused.
    Invalid(FieldId),
    /// An open edit was dropped.
    Discarded(FieldId),
    /// A failed save was dropped. Answer with [`Input::Answered`].
    Dropped(FieldId),
    /// Somebody else's value was kept. Answer with [`Input::Answered`].
    TheirsKept(FieldId),
    /// A draft, or a refused value that was still shown, is gone and the bar
    /// did not say so. See questions 1 to 3 in ENGINE.md.
    DraftLost(FieldId),
    /// A field is being edited now.
    Editing(FieldId),
    /// The value of a field changed, saved or not.
    Changed(FieldId, Value),
    /// A key for the panel's own picture.
    OwnKey {
        /// The picture.
        field: FieldId,
        /// The key.
        key: Key,
        /// Shift is down.
        shift: bool,
    },
    /// The hand is on the panel's own picture.
    Dragged {
        /// The picture.
        field: FieldId,
        /// Where.
        grip: Grip,
        /// It has just touched it.
        first: bool,
    },
    /// A row was chosen. Answer with [`Input::Answered`].
    Row(RowId),
    /// The tick box of a row was pressed.
    Tick(RowId),
    /// A tab was opened. Answer with [`Input::Answered`].
    Tab(TabId),
    /// Run this. Answer with [`Input::Answered`].
    Command {
        /// Which.
        id: CommandId,
        /// Whether it is pressed now, if it is one that holds.
        on: Option<bool>,
    },
    /// Look again, by F5. Answer with [`Input::Answered`].
    LookAgain,
    /// The log was asked for and the panel has none of its own.
    OpenLog,
    /// A sleeping command was asked.
    Refused(CommandId),
    /// Show or hide a secret.
    Reveal(FieldId, bool),
    /// A question was cancelled by Esc. Answer with [`Input::Answered`].
    Cancelled,
    /// A countdown ended. Answer with [`Input::Answered`].
    TimeUp,
    /// So many rows are shown after the search changed.
    Sifted(usize),
    /// Scroll the page by one step, down if true.
    ScrollPage(bool),
}

impl Effect {
    /// Does the engine stop after this until [`Input::Answered`] comes? What it
    /// does next depends on what the panel does first.
    pub fn needs_answer(&self) -> bool {
        matches!(
            self,
            Effect::Save(..)
                | Effect::Command { .. }
                | Effect::LookAgain
                | Effect::Row(_)
                | Effect::Tab(_)
                | Effect::Dropped(_)
                | Effect::TheirsKept(_)
                | Effect::Cancelled
                | Effect::TimeUp
        )
    }
}

/// What became of a key.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Handled {
    /// The engine has used it.
    Used,
    /// It belongs to the text box that has the marker.
    ToText,
    /// The engine has no use for it; the shell may have.
    ToShell,
    /// The engine waits for an answer of the panel. Nothing happened.
    NotNow,
}

/// What the engine waits for.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "desk", derive(Debug))]
pub enum Awaits {
    /// Anything.
    Nothing,
    /// A drawing of this state.
    Drawing(StateId),
    /// The panel's part of the effect told last.
    Answer,
}
