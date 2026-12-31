//! The shell of the desktop: a bar on every monitor, and panels that open over it.
//!
//! ```text
//! she3list                 runs the shell, unless it runs already
//! she3list toggle          asks the running one to open or close its panel
//! she3list open|close
//! she3list status          what it is doing, one `field: value` per line
//! she3list quit
//! ```
//!
//! It offers Hyprland the global shortcut `she3list:panel`. Which keys press it is
//! up to Hyprland's configuration: `hl.dsp.global("she3list:panel")`.
//!
//! It takes the keyboard only with `SHE3LIST_KEYBOARD=take`. Without that, bars and
//! panels are only looked at: every key and press goes through them.
//!
//! The one panel so far is the sample with made-up data. See [`daemons`] for where
//! the real ones come from.

mod bar;
mod daemons;
mod link;
mod once;
mod shell;

use std::process::ExitCode;

use anyhow::Result;

use crate::link::Command;
use crate::once::{Place, claim};

/// The shell runs already. Not a success: whoever starts it as a service must not
/// take this for a shell that ended well.
const RUNS_ALREADY: u8 = 3;

fn run() -> Result<ExitCode> {
    let place = Place::from_environment()?;
    // Held until the process ends.
    let Some(_lock) = claim(&place.lock())? else {
        eprintln!("she3list runs already; `she3list toggle` opens its panel");
        return Ok(ExitCode::from(RUNS_ALREADY));
    };
    let socket = place.socket();
    let app = gpui_platform::application().with_assets(kit::assets::Assets);
    app.run({
        let socket = socket.clone();
        move |cx| shell::start(socket, cx)
    });
    let _ = std::fs::remove_file(socket);
    Ok(ExitCode::SUCCESS)
}

fn ask(command: Command) -> Result<ExitCode> {
    print!(
        "{}",
        link::ask(&Place::from_environment()?.socket(), command)?
    );
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("warn"));
    let words: Vec<String> = std::env::args().skip(1).collect();
    let done = match words.as_slice() {
        [] => run(),
        [word] => match Command::parse(word) {
            Some(command) => ask(command),
            None => {
                eprintln!("she3list [open|close|toggle|status|quit]");
                return ExitCode::from(2);
            }
        },
        _ => return ExitCode::from(2),
    };
    done.unwrap_or_else(|error| {
        eprintln!("she3list: {error:#}");
        ExitCode::FAILURE
    })
}
