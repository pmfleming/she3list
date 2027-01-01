//! The panel's states, rows, fields, tabs and commands. The engine knows them by these
//! numbers.

use battery_core::model::Row;
use battery_core::seam::{Mode, Rest};
use kit_core::core::ids::{CommandId, FieldId, RowId, StateId, TabId};

macro_rules! ids {
    ($kind:ident: $($name:ident = $id:literal, $doc:literal;)*) => {
        $(#[doc = $doc] pub const $name: $kind = $kind($id);)*
    };
}

ids!(StateId:
    MAIN = 0, "Something is known.";
    NEW = 1, "Nothing is known yet.";
    DOWN = 2, "The daemon does not answer.";
    NOTHING = 3, "No row has the words that are looked for.";
    PREFS = 4, "The settings.";
    CALIBRATE = 5, "The question before calibrating.";
    RESERVE = 6, "The question before the computer hibernates by itself.";
);
ids!(TabId:
    FIRST = 0, "History, power mode or sleep: what the row is about.";
    LEVELS = 1, "The limits and the levels.";
    USED = 2, "The energy by application.";
    HEALTH = 3, "What is left of the battery.";
    GENERAL = 4, "The settings.";
    MESSAGES = 5, "What the panel has said.";
);
ids!(FieldId:
    MOMENT = 0, "The history.";
    RANGE = 1, "How much of it is shown.";
    PACK = 2, "Whose limits are shown.";
    LIMITS = 3, "The two limits.";
    FULL = 4, "Tells when charging has reached its end.";
    LOW = 5, "The low level.";
    LOW_ON = 6, "Whether it counts.";
    LOW_DOES = 7, "What happens there.";
    CRITICAL = 8, "The critical level.";
    CRITICAL_ON = 9, "Whether it counts.";
    CRITICAL_DOES = 10, "What happens there.";
    RESERVE_AT = 11, "The level at which the computer hibernates.";
    RESERVE_ON = 12, "Whether it does.";
    WARN = 13, "How long it warns before.";
    PERIOD = 14, "Since when energy is added up.";
    APPS = 15, "The energy by application.";
    ADAPTIVE = 16, "The first of the four switches of the hardware.";
    TRICKLE = 17, "The second one.";
    SCREEN = 18, "The third one.";
    GRAPHICS = 19, "The last one.";
    ON_BATTERY = 20, "The idle times on battery.";
    SAME = 21, "Whether the same hold when plugged in.";
    PLUGGED = 22, "The idle times when plugged in.";
    LID = 23, "What closing the lid does.";
    FIRST_RANGE = 24, "What the history opens with.";
    FIRST_PERIOD = 25, "What the energy opens with.";
);
ids!(CommandId:
    LOOK = 0, "Reads everything again.";
    AWAKE = 1, "The switch over the list: the computer does not sleep.";
    GEAR = 2, "Opens the settings.";
    GO = 3, "The large button.";
    PROTECT = 4, "Alt B: the limits on or off.";
    USE = 5, "Alt M: uses the chosen mode.";
    LOCK = 6, "Alt L.";
    SUSPEND = 7, "Alt U.";
    HIBERNATE = 8, "Alt H.";
    ONCE = 9, "Charges to 100% once.";
    PAUSE = 10, "Pauses charging, or lets it go on.";
    MEASURE = 11, "Calibrates after a question; stops that; cancels hibernating.";
    FOLLOW = 12, "The levels switch the mode again.";
    TYPE = 13, "Opens a number for typing.";
    STOP = 14, "Alt X: stops what counts or calibrates.";
    AGAIN = 15, "Alt R: tries again what has failed.";
    LEAVE = 16, "Alt Z: leaves it.";
    AGAIN_HINT = 17, "Alt R, in the line at the bottom.";
    LEAVE_HINT = 18, "Alt Z, in the line at the bottom.";
    STOP_HINT = 19, "Alt C, in the line at the bottom.";
    AWAKE_TOO = 20, "Alt K, which does the same as Alt W.";
    YES = 21, "The act of a question.";
    NO = 22, "The way out of it.";
    CLEAR = 23, "Empties the search.";
);

/// All rows, by their numbers.
pub const ROWS: [Row; 7] = [
    Row::Battery,
    Row::Mode(Mode::Saver),
    Row::Mode(Mode::Balanced),
    Row::Mode(Mode::Performance),
    Row::Rest(Rest::Lock),
    Row::Rest(Rest::Suspend),
    Row::Rest(Rest::Hibernate),
];

/// Its place in [`ROWS`].
pub fn row_place(row: Row) -> usize {
    let at = ROWS.iter().position(|it| *it == row);
    at.unwrap_or(0)
}

/// The number of a row.
pub fn row_id(row: Row) -> RowId {
    RowId(row_place(row) as u32)
}

/// The row with this number.
pub fn row_of(id: RowId) -> Row {
    ROWS.get(id.0 as usize).copied().unwrap_or(Row::Battery)
}
