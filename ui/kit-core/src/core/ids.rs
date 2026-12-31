//! Names for things. All are plain numbers chosen by the panel.

macro_rules! id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq)]
        #[cfg_attr(feature = "desk", derive(Debug))]
        pub struct $name(pub u32);
    };
}

id!(
    /// One drawing of a panel: "main", "settings", "nothing found".
    StateId
);
id!(
    /// One thing in the list.
    RowId
);
id!(
    /// One editable setting.
    FieldId
);
id!(
    /// One tab of the page.
    TabId
);
id!(
    /// One command, whatever key it wears.
    CommandId
);
id!(
    /// One option of a choice.
    OptionId
);
id!(
    /// A kind of row, for "what the list shows".
    KindId
);
id!(
    /// A piece of text the panel owns. The engine never looks inside: it only
    /// passes labels on, so a sentence is always made when it is shown.
    Label
);
