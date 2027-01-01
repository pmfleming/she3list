//! The made-up panel of the engine's checks gets a face.

use frame::Looks;
use frame::looks::{CommandLook, FieldLook, HeadLook, HeadingLook, ListLook, PageLook};
use kit::because;
use kit::head::Tile;
use kit::reason::Reason;
use kit::row::RowData;
use kit::tokens::Hue;
use kit::{Art, Sign};
use kit_core::core::engine::Engine;
use kit_core::core::field::Control;
use kit_core::core::find::Row;
use kit_core::core::ids::{CommandId, FieldId, Label};
use kit_core::desk::words::Texts as _;

use crate::garden::{COMMANDS, FIELDS, Garden};

impl Looks for Garden {
    fn reason(&self, why: Label) -> Option<Reason> {
        Some(Reason::in_words(because!("Not now"), &self.text(why), []))
    }

    fn field(&self, id: FieldId) -> FieldLook {
        FieldLook {
            ticks: if FIELDS[id.0 as usize] == "span" {
                vec![0, 100]
            } else {
                Vec::new()
            },
            ..Sign::Leaf.into()
        }
    }

    fn command(&self, id: CommandId) -> CommandLook {
        CommandLook {
            danger: COMMANDS[id.0 as usize] == "dig",
            ..Sign::Sun.into()
        }
    }

    fn row(&self, row: &Row) -> RowData {
        let name = self.names[row.id.0 as usize].clone();
        RowData::new(row.id.0, Art::Fan, Hue::Sage, name)
    }

    fn list(&self, engine: &Engine) -> ListLook {
        if engine.view().search.is_none() {
            return ListLook::None;
        }
        let heading = |name: &'static str| HeadingLook {
            name: name.into(),
            ..Default::default()
        };
        ListLook::Rows(vec![heading("Dry"), heading("Wet")])
    }

    fn page(&self, _: &Engine) -> PageLook {
        PageLook {
            head: Some(HeadLook {
                tile: Tile::Icon(Art::Fan.into(), Hue::Sage),
                name: self.names[self.row].clone().into(),
                state: None,
                lamp: None,
            }),
            ..PageLook::default()
        }
    }
}

/// Whether a control is a list of options, which has a selector of its own.
pub fn is_choice(control: &Control) -> bool {
    matches!(control, Control::Pick { .. })
}
