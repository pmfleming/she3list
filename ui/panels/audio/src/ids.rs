//! The panel's states, fields, tabs and commands. The engine knows them by these
//! numbers. A row has the number of its thing.

use kit_core::core::ids::{CommandId, FieldId, StateId, TabId};

macro_rules! ids {
    ($kind:ident: $($name:ident = $id:literal, $doc:literal;)*) => {
        $(#[doc = $doc] pub const $name: $kind = $kind($id);)*
    };
}

ids!(StateId:
    MAIN = 0, "There are devices or programs, or it is known that there are none.";
    NEW = 1, "Nothing is known yet.";
    DOWN = 2, "The sound service does not answer.";
    NOTHING = 3, "No row has the words that are looked for.";
    PREFS = 4, "The settings.";
);
ids!(TabId:
    SOUND = 0, "The picture.";
    GENERAL = 1, "The settings.";
    MESSAGES = 2, "What the panel has said.";
);
ids!(FieldId:
    LEVEL = 0, "How loud it is.";
    PLAYS = 1, "The programs beside a device.";
    ROUTE = 2, "Where a program goes.";
    HEARD = 3, "The switch under the waves: it is not muted.";
    CALLS = 4, "Call quality for earbuds.";
    PAUSE = 5, "Pause when the output goes.";
    MUTE_BLUETOOTH = 6, "Mute when a Bluetooth output goes.";
    MUTE_UNPLUGGED = 7, "Mute when an output is unplugged.";
);
ids!(CommandId:
    LOOK = 0, "Reads everything again.";
    GATE = 1, "The switch over the list: a microphone is open.";
    GEAR = 2, "Opens the settings.";
    GO = 3, "The large button.";
    USE = 4, "Alt O: uses the chosen device.";
    TAKE = 5, "Alt T: takes the level into the hand.";
    SEND = 6, "Alt E: chooses where the program goes.";
    AGAIN = 7, "Alt R: reads again.";
    QUIETER = 8, "A step quieter.";
    LOUDER = 9, "A step louder.";
    MUTE = 10, "Mutes, or lets it sound again.";
    BLUETOOTH = 11, "Opens the Bluetooth panel.";
    MIXER = 12, "Opens the full mixer.";
    MUSIC = 13, "Alt N: back to music quality.";
    CHECK = 14, "Alt K, in the line at the bottom: reads what was not confirmed.";
    CLEAR = 15, "Empties the search.";
);
