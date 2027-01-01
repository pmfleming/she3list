//! The shell of the desktop: a bar on every monitor, and panels that open over it.
//!
//! ```text
//! she3list                 runs the shell, unless it runs already
//! she3list toggle media    asks the running one to open or close a panel
//! she3list open media
//! she3list close
//! she3list status          what it is doing, one `field: value` per line
//! she3list quit
//! ```
//!
//! The panels are `sample`, which is meant when none is named, `media`, `time-weather`,
//! `audio` and `battery`. It offers Hyprland a global shortcut for each: `she3list:panel` for
//! the first, and `she3list:` with their names for the others. Which keys press them is up to
//! Hyprland's configuration. Super O is meant for Audio:
//! `hl.bind("SUPER + O", hl.dsp.global("she3list:audio"))`.
//!
//! It takes the keyboard only with `SHE3LIST_KEYBOARD=take`. Without that, bars and
//! panels are only looked at: every key and press goes through them.
//!
//! All have made-up data. See [`panels`] for how a panel gets here and [`daemons`]
//! for where the real data will come from.

mod bar;
mod daemons;
mod link;
mod once;
mod panels;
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
        eprintln!("she3list runs already; `she3list toggle` opens a panel");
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
    let done = if words.is_empty() {
        run()
    } else if let Some(command) = Command::parse(&words.join(" ")) {
        ask(command)
    } else {
        let names = panels::NAMES.join("|");
        eprintln!("she3list [open [{names}]|toggle [{names}]|close|status|quit]");
        return ExitCode::from(2);
    };
    done.unwrap_or_else(|error| {
        eprintln!("she3list: {error:#}");
        ExitCode::FAILURE
    })
}
