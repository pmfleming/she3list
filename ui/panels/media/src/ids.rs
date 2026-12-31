//! The panel's states, fields, tabs and commands. The engine knows them by these
//! numbers. A row has the number of its player.

use kit_core::core::ids::{CommandId, FieldId, StateId, TabId};

macro_rules! ids {
    ($kind:ident: $($name:ident = $id:literal, $doc:literal;)*) => {
        $(#[doc = $doc] pub const $name: $kind = $kind($id);)*
    };
}

ids!(StateId:
    MAIN = 0, "There are players.";
    EMPTY = 1, "No player is open.";
    HIDDEN = 2, "Only short sounds are here, and the settings hide them.";
    DOWN = 3, "The daemon does not answer.";
    NEW = 4, "Nothing is known yet.";
    NOTHING = 5, "The search has found nothing.";
    PREFS = 6, "The settings.";
);
ids!(TabId:
    PLAYER = 0, "What it plays.";
    ON_BAR = 1, "The player in the bar.";
    GENERAL = 2, "The settings.";
    MESSAGES = 3, "What the panel has said.";
);
ids!(FieldId:
    PLACE = 0, "The line of time.";
    KEEP = 1, "Whether the player is kept on the bar.";
    BUTTONS = 2, "What the bar's side buttons do for it.";
    FOLLOWS = 3, "Whether the bar follows what plays.";
    SHORT_BAR = 4, "Whether short sounds take the bar.";
    SHOW_SHORT = 5, "Whether the list shows them.";
    SHORT = 6, "How long a short sound may be.";
);
ids!(CommandId:
    LOOK = 0, "Reads the players again.";
    FOLLOW = 1, "The switch over the list: the bar follows, or keeps what it has.";
    GEAR = 2, "Opens the settings.";
    PLAY = 3, "Plays or pauses.";
    PREVIOUS = 4, "The piece before.";
    BACK = 5, "30 seconds back.";
    ON = 6, "30 seconds on.";
    NEXT = 7, "The next piece.";
    WINDOW = 8, "Shows the player's window.";
    AIM = 9, "Chooses another place, and then goes there.";
    AUDIO = 10, "Shows the player in the Audio panel.";
    KEEP_IT = 11, "Alt I, for the switch on the second tab.";
    AGAIN = 12, "Looks for players, or for the daemon, again.";
    OPTIONS = 13, "Opens the settings, where they hide all there is.";
    CLEAR = 14, "Empties the search.";
    STOP = 15, "Pauses everything.";
    CHECK = 16, "Asks how a player stands of which nobody knows.";
);
