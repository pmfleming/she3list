//! The panel's states, fields, tabs and commands. The engine knows them by these
//! numbers. A row has the number of its city.

use kit_core::core::ids::{CommandId, FieldId, StateId, TabId};

macro_rules! ids {
    ($kind:ident: $($name:ident = $id:literal, $doc:literal;)*) => {
        $(#[doc = $doc] pub const $name: $kind = $kind($id);)*
    };
}

ids!(StateId:
    MAIN = 0, "There are cities.";
    NEW = 1, "Nothing is known yet.";
    DOWN = 2, "The daemon does not answer.";
    NOTHING = 3, "No city in the list has the words that are looked for.";
    PREFS = 4, "The settings.";
    REMOVE = 5, "The question before a city goes.";
);
ids!(TabId:
    TIME = 0, "What time it is.";
    WEATHER = 1, "What the weather is like.";
    GENERAL = 2, "The settings.";
    MESSAGES = 3, "What the panel has said.";
);
ids!(FieldId:
    CLOCK = 0, "The picture of the time.";
    HOURS = 1, "The picture of the weather.";
    AUTO = 2, "Whether the owner's place is found by itself.";
);
ids!(CommandId:
    LOOK = 0, "Reads the forecasts again.";
    AUTOMATIC = 1, "The switch over the list: the place is found by itself, or stays.";
    GEAR = 2, "Opens the settings.";
    GO = 3, "The large button: moves the time, saves the place, or asks again.";
    MOVE = 4, "Alt T: opens the picture.";
    SAVE = 5, "Alt A: saves the place.";
    AGAIN = 6, "Alt R: asks the daemon again.";
    BACK_TO_NOW = 7, "The page shows now.";
    HERE = 8, "The chosen city becomes the owner's place.";
    FIND = 9, "Finds the owner's place once more.";
    DROP = 10, "Asks whether the city shall go.";
    YES = 11, "It shall.";
    NO = 12, "It stays.";
    CLEAR = 13, "Empties the search.";
    SAVE_HINT = 14, "Alt A, in the line at the bottom.";
    NOW_HINT = 15, "Alt N, in the line at the bottom.";
    WHERE = 16, "Alt L, which the old panel had: says what does that now.";
    RESUME = 17, "Alt U, the same.";
);

/// The plus on the row of a found city: this and the number of the city.
pub const ADD: u32 = 1_000_000;
