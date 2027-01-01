//! What others have written is cut here, after a whole letter. The core has a bound for it
//! too, but knows only characters.

use battery_core::seam::News;
use battery_core::text::{LONGEST, Text};
use kit::letters::shortened;
use kit_core::desk::words::{letters, string};

fn cut(text: &mut Text) {
    if text.len() > LONGEST {
        *text = letters(&shortened(&string(text), LONGEST));
    }
}

/// Cuts every text of others that is too long.
pub fn cut_all(news: &mut News) {
    match news {
        News::Told(told) => {
            if let Some(battery) = &mut told.battery {
                for pack in &mut battery.packs {
                    cut(&mut pack.key);
                    cut(&mut pack.maker);
                    cut(&mut pack.serial);
                }
            }
            if let Some(held) = told.modes.as_mut().and_then(|it| it.held.as_mut()) {
                cut(&mut held.app);
            }
            if let Some(block) = &mut told.sleep.block {
                cut(&mut block.app);
                cut(&mut block.why);
            }
        }
        News::Used {
            used: battery_core::seam::Used::Apps { apps, .. },
            ..
        } => {
            for app in apps {
                cut(&mut app.name);
            }
        }
        _ => {}
    }
}
