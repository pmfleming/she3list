//! Where the daemons will be connected. Nothing is here yet: the sample panel has
//! no daemon, its service is a clock (`ui/sample`), and the panels Media, Time and weather,
//! Audio and Battery have made-up ones (`media::Pretend`, `time_weather::Pretend`,
//! `audio::Pretend`, `battery::Pretend`).
//!
//! What belongs here is one `client_gpui::Daemon` for each daemon's socket, and for each
//! panel a source that holds a `client_gpui::Line`:
//!
//! * **Messages are types.** Each daemon has an `api` crate with what goes over its
//!   socket. The shell depends on those and never on a daemon. They must not bring
//!   tokio with them: `ui/gallery/tests/no_tokio.rs` checks this crate.
//! * **The connection** is `ui/client`. It reconnects by itself, and says when a daemon
//!   is gone. "Talking to a daemon" in `ui/README.md` has what a panel must handle.
//! * **What arrives** goes to the panel's own record, `PanelView::panel_mut`, and
//!   then to the engine as an act: `Act::Follow` when something changed under the
//!   person's hands, `Act::Show` for another state. A daemon that is gone is the
//!   panel's "down" state; a panel never waits for its daemon to open.
//! * **What the person did** comes out of the engine as effects, and the panel's
//!   `Host::hear` is where they are sent from. It gets the `Line`, whose methods do not
//!   wait, never the socket.
//!
//! The Media panel shows how the last two look. What it asks for goes to a
//! `media::Source`, which a client implements with that `Line` in it. What the
//! client hears is turned into `media_core::seam::News` and handed to `media::tell`.
//! `ui/panels/media/SPECS.md` says which message becomes what. It is the same for
//! `time_weather::Source` and `ui/panels/time-weather/SPECS.md`, for `audio::Source` and
//! `ui/panels/audio/SPECS.md`, and for `battery::Source` and `ui/panels/battery/SPECS.md`.
//!
//! `shell::start` is where the connections are started, and the `Shell` keeps them: they
//! live as long as it does, whether or not a panel is open.
