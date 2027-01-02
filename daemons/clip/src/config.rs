use std::{
    env,
    path::{Path, PathBuf},
};

use shelllist_daemon_core::{XdgRoot, resolve_xdg_path, resolve_xdg_root};

use crate::editor::ImageEditorCommand;

/// Where the daemon keeps things and what it runs.
///
/// The session itself is not here: which bus, which compositor and `PATH` are the same
/// for every daemon of a session, and are read from the environment where they are used.
/// So is `INVOCATION_ID`, by which a program it opens gets out of its systemd unit.
///
/// The default has no folder at all, for tests of what needs none.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Holds the socket, and images while they are captured or edited. Without it the
    /// daemon does not start.
    pub runtime_dir: Option<PathBuf>,
    /// The database. Without it the daemon does not start.
    pub history: Option<PathBuf>,
    /// Says whether to record. Without it that is known only as long as the daemon runs.
    pub recording: Option<PathBuf>,
    /// Holds the thumbnails and may be deleted at any time. Without it there are none.
    pub cache_dir: Option<PathBuf>,
    /// Gets the images that are pasted as files. Without it they cannot be.
    pub generated_images: Option<PathBuf>,
    pub image_editor: ImageEditorCommand,
}

impl Config {
    pub fn from_environment() -> Self {
        let home = absolute("HOME");
        let data =
            absolute("XDG_DATA_HOME").or_else(|| home.as_ref().map(|it| it.join(".local/share")));
        Self {
            runtime_dir: env::var_os("XDG_RUNTIME_DIR").map(Into::into),
            history: data.map(|it| it.join("clip-daemon/history/history.db")),
            recording: resolve_xdg_path(XdgRoot::State, "clip-daemon", Path::new("recording")),
            cache_dir: resolve_xdg_root(XdgRoot::Cache).map(|it| it.join("clip-daemon")),
            generated_images: home.map(|it| it.join("Pictures/Screenshots/clipboard-history")),
            image_editor: image_editor(),
        }
    }
}

fn absolute(variable: &str) -> Option<PathBuf> {
    let path = env::var_os(variable).map(PathBuf::from);
    path.filter(|path| path.is_absolute())
}

fn image_editor() -> ImageEditorCommand {
    const VARIABLE: &str = "CLIP_DAEMON_IMAGE_EDITOR_COMMAND";
    let Some(value) = env::var_os(VARIABLE) else {
        return ImageEditorCommand::default();
    };
    value
        .into_string()
        .map_err(|_| "value is not UTF-8".to_owned())
        .and_then(|value| ImageEditorCommand::from_lines(&value))
        .unwrap_or_else(|error| {
            tracing::warn!(
                variable = VARIABLE,
                %error,
                "invalid image editor command; using the default adapter"
            );
            ImageEditorCommand::default()
        })
}
