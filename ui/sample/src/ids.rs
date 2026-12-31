//! The numbers by which the engine knows the panel's things.
#![allow(missing_docs, reason = "their names say what they are")]

use kit_core::core::ids::{CommandId, FieldId, StateId, TabId};

macro_rules! ids {
    ($kind:ident: $($name:ident)*) => { ids!(@ $kind 0; $($name)*); };
    (@ $kind:ident $at:expr; $name:ident $($rest:ident)*) => {
        pub const $name: $kind = $kind($at);
        ids!(@ $kind $at + 1; $($rest)*);
    };
    (@ $kind:ident $at:expr;) => {};
}

ids!(StateId: MAIN EDITING SEVERAL CONFIRM FORM COUNTDOWN PREFS LOADING REFRESHING
    STALE EMPTY NOTHING DOWN OFF SHEET SOLO LOG);

ids!(TabId: HOME SET INFO GENERAL MEETING MESSAGES);

ids!(FieldId: TRUST FIRST MANNER LEVEL KIND SLEEPS NAME CHARGE QUIET ADDRESS PASS NOTE
    CODEC TONE ALL_TRUST ALL_MANNER ALL_LEVEL ALL_SLEEP CODE NEW_NAME NEW_TRUST ONLY
    SHUT_OUT BEFORE LOGIN POWER_UP REJOIN WAIT OWN_NAME SEEN SEEN_FOR ASKING ASKING_FOR
    TRUST_NEW CURVE MODE STOP ALARM);

ids!(CommandId: LOOK POWER GEAR CLEAR JOIN SOUND MIC BLOCK FORGET PICK FILES MARK
    COPY COPY_INFO COPY_MODEL REVEAL ALL NONE AGAIN USUAL COPY_ALL HUSH YES NO SCAN
    START TURN_ON OPTIONS LOG_ALL BOOST MUTE UNDO);
