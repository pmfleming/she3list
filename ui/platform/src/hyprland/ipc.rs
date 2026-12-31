//! Hyprland's sockets, for reading only.
//!
//! There is deliberately no way to send a command from here. In the she3list
//! workspace `shelllist-hyprland` is the full client, but it needs tokio; share
//! its types when this crate is merged, not its sockets.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail};
use async_net::unix::UnixStream;
use futures::channel::mpsc::Sender;
use futures::io::BufReader;
use futures::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, SinkExt as _};

const PATIENCE: Duration = Duration::from_secs(2);
const LONGEST_REPLY: u64 = 4 * 1024 * 1024;
const LONGEST_EVENT: u64 = 64 * 1024;
/// Between attempts to reach the event socket again.
const PAUSE: Duration = Duration::from_secs(5);

/// The sockets of one Hyprland.
#[derive(Debug, Clone)]
pub(crate) struct Hyprland {
    folder: PathBuf,
}

impl Hyprland {
    /// The one this program runs under, if any.
    pub(crate) fn from_environment() -> Option<Self> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
        let signature = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        let folder = PathBuf::from(runtime).join("hypr").join(signature);
        Some(Self { folder })
    }

    /// The reply to `j/monitors`.
    pub(crate) async fn monitors(&self) -> Result<Vec<u8>> {
        let ask = async {
            let mut socket = UnixStream::connect(self.folder.join(".socket.sock")).await?;
            socket.write_all(b"j/monitors").await?;
            let mut reply = Vec::new();
            socket.take(LONGEST_REPLY).read_to_end(&mut reply).await?;
            Ok(reply)
        };
        let give_up = async {
            async_io::Timer::after(PATIENCE).await;
            bail!("Hyprland does not answer")
        };
        futures_lite::future::or(ask, give_up).await
    }

    /// Sends `()` whenever something about the monitors may have changed, and
    /// after every new connection. Returns when nobody listens any more.
    pub(crate) async fn watch_monitors(self, mut changes: Sender<()>) {
        loop {
            let ended = self.watch_once(&mut changes).await;
            if changes.is_closed() {
                return;
            }
            log::warn!("lost Hyprland's events, trying again: {ended:?}");
            async_io::Timer::after(PAUSE).await;
        }
    }

    async fn watch_once(&self, changes: &mut Sender<()>) -> Result<()> {
        let socket = UnixStream::connect(self.folder.join(".socket2.sock")).await?;
        let mut lines = BufReader::new(socket);
        let mut line = Vec::new();
        loop {
            changes.send(()).await?;
            loop {
                line.clear();
                let mut limited = (&mut lines).take(LONGEST_EVENT);
                if limited.read_until(b'\n', &mut line).await? == 0 {
                    bail!("the event socket was closed");
                }
                if concerns_monitors(&line) {
                    break;
                }
            }
        }
    }
}

/// Whether an event line can change the list: a monitor came or went, the focus
/// moved to another one, or the configuration was read again.
fn concerns_monitors(line: &[u8]) -> bool {
    [
        &b"monitoradded>>"[..],
        b"monitorremoved>>",
        b"focusedmon>>",
        b"configreloaded>>",
    ]
    .iter()
    .any(|event| line.starts_with(event))
}

#[cfg(test)]
mod tests {
    use async_net::unix::UnixListener;
    use futures::StreamExt as _;
    use futures::channel::mpsc::channel;
    use futures_lite::future::{block_on, or, yield_now};

    use super::*;

    /// Not in `TMPDIR`: the path of a socket may have 107 bytes only.
    fn short_folder() -> tempfile::TempDir {
        tempfile::tempdir_in("/tmp").unwrap()
    }

    #[test]
    fn asks_and_reads_to_the_end() {
        let folder = short_folder();
        let listener = UnixListener::bind(folder.path().join(".socket.sock")).unwrap();
        let hyprland = Hyprland {
            folder: folder.path().into(),
        };
        let server = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 10];
            socket.read_exact(&mut request).await.unwrap();
            assert_eq!(&request, b"j/monitors");
            // In two parts, as a long reply arrives.
            socket.write_all(b"[").await.unwrap();
            yield_now().await;
            socket.write_all(b"]").await.unwrap();
        };
        let (reply, ()) = block_on(async { futures::join!(hyprland.monitors(), server) });
        assert_eq!(reply.unwrap(), b"[]");
    }

    #[test]
    fn silence_and_absence_are_errors() {
        let missing = Hyprland {
            folder: "/nonexistent".into(),
        };
        assert!(block_on(missing.monitors()).is_err());

        let folder = short_folder();
        let _silent = UnixListener::bind(folder.path().join(".socket.sock")).unwrap();
        let hyprland = Hyprland {
            folder: folder.path().into(),
        };
        let error = block_on(hyprland.monitors()).unwrap_err();
        assert_eq!(error.to_string(), "Hyprland does not answer");
    }

    #[test]
    fn only_monitor_events_count() {
        let folder = short_folder();
        let listener = UnixListener::bind(folder.path().join(".socket2.sock")).unwrap();
        let hyprland = Hyprland {
            folder: folder.path().into(),
        };
        let (sender, mut changes) = channel(8);
        let check = async {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert_eq!(changes.next().await, Some(()), "once at the start");
            socket
                .write_all(b"activewindow>>a,b\nmonitoraddedv2>>1,X\nmonitoradded>>X\n")
                .await
                .unwrap();
            assert_eq!(changes.next().await, Some(()));
            assert!(changes.try_recv().is_err());
        };
        block_on(or(hyprland.watch_monitors(sender), check));
    }
}
