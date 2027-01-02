//! What the log of a database has to hold, so that an older one is not taken for it.
//!
//! Which file it is says nothing once somebody has copied another log over it. So the store
//! notes the last frame of the log after every commit, before it calls the change stored. The
//! sum in the head of a frame is made of everything before it in the log, and of two numbers
//! that are new each time the log begins again. So a log that has this frame at this place has
//! everything that was stored, and no older copy has it, of this log or of an earlier one.
//!
//! The note is written over in its place, with one call and usually without waiting for the
//! disk: it is for a process that is killed, and a power failure may take the last of them
//! back. An older note asks for less, so the right log always passes. What must not be taken
//! back is waited for: that the log is not empty any more, and that it may be.
//!
//! Only for a file of its own. In a shared one the log is that of several processes.
use crate::{
    engine::{self, Connection},
    error::EngineError,
    files::{self, Create, Layout, Mark},
    live::locked,
};
use std::{fmt, fs::File, io, os::unix::fs::FileExt, path::Path, str::FromStr, sync::Mutex};

/// The head of a frame: page, size of the database, two numbers of the log and two sums.
const HEAD: usize = 24;
/// What stands before the first frame.
const BEFORE: u64 = 32;
/// As long as the note always is. Less than the least that a disk writes at once.
const NOTE: usize = 512;

/// The last frame of a log, and where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    at: u64,
    head: [u8; HEAD],
}

impl Frame {
    /// The last one that this connection knows, which has just written or read.
    fn last(connection: &Connection) -> Result<Option<Self>, EngineError> {
        let Some((number, frame)) = engine::last_frame(connection)? else {
            return Ok(None);
        };
        let mut head = [0; HEAD];
        head.copy_from_slice(&frame[..HEAD]);
        let at = BEFORE + (number - 1) * frame.len() as u64;
        Ok(Some(Self { at, head }))
    }

    fn is_in(&self, log: &Path) -> io::Result<bool> {
        let mut head = [0; HEAD];
        match files::private_file(log, Create::Never)?.read_exact_at(&mut head, self.at) {
            Ok(()) => Ok(head == self.head),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// As a line of a record has it.
impl fmt::Display for Frame {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{} ", self.at)?;
        self.head
            .iter()
            .try_for_each(|byte| write!(out, "{byte:02x}"))
    }
}

impl FromStr for Frame {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (at, digits) = text.split_once(' ').ok_or(())?;
        if digits.len() != 2 * HEAD || !digits.is_ascii() {
            return Err(());
        }
        let mut head = [0; HEAD];
        for (index, byte) in head.iter_mut().enumerate() {
            let two = &digits[2 * index..2 * index + 2];
            *byte = u8::from_str_radix(two, 16).map_err(drop)?;
        }
        Ok(Self {
            at: at.parse().map_err(drop)?,
            head,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// The log is being emptied, or is empty. Until something is written again, a log that ends
    /// with this frame does no harm: the database has all of it.
    Emptied(Option<Frame>),
    /// The first commit since then is under way, and nobody knows its frames yet.
    Begun,
    /// The last commit ends with this one.
    Ends(Frame),
}

/// What is known of the log, and for which database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Known {
    state: State,
    /// How the database looked when the log was emptied last. Nothing but that writes into it,
    /// so if it looks different, somebody has put another one there. `None`: it is being
    /// written into.
    main: Option<Mark>,
}

/// What the log beside the database turns out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// It has everything that was stored.
    Whole,
    /// It is another one, or an older copy.
    Other,
    /// There is nothing in it, and nothing should be.
    Empty,
    /// There is nothing in it, and something was.
    Lost,
    /// The notes do not say: the first commit had just begun, another database is there, or an
    /// earlier version of the store had it last.
    Unknown,
}

/// The name of the line in `.engine` that says that the note is kept up to date. An earlier
/// version of the store writes that file anew, without it.
pub(crate) const NOTED: &str = "noted";

/// Look at the log beside a database that nobody has open.
pub(crate) fn look(layout: &Layout, main: Mark) -> io::Result<Found> {
    if layout.only.is_none() || files::read_line::<u8>(&layout.engine(), NOTED)?.is_none() {
        return Ok(Found::Unknown);
    }
    let Some(known) = read(layout)? else {
        return Ok(Found::Unknown);
    };
    if known.main.is_some_and(|known| known != main) {
        return Ok(Found::Unknown);
    }
    let log = &layout.log();
    let empty = files::length(log) == 0;
    Ok(match known.state {
        State::Begun => Found::Unknown,
        State::Emptied(_) if empty => Found::Empty,
        State::Ends(_) if empty => Found::Lost,
        State::Emptied(Some(frame)) | State::Ends(frame) if frame.is_in(log)? => Found::Whole,
        State::Emptied(_) | State::Ends(_) => Found::Other,
    })
}

fn read(layout: &Layout) -> io::Result<Option<Known>> {
    let note = &layout.written();
    let frame = files::read_line(note, "frame")?;
    let state = match files::read_line::<String>(note, "log")?.as_deref() {
        Some("emptied") => Some(State::Emptied(frame)),
        Some("begun") => Some(State::Begun),
        Some("ends") => frame.map(State::Ends),
        _ => None,
    };
    let main = files::read_line(note, "database")?;
    Ok(state.map(|state| Known { state, main }))
}

/// The note, held by the one process that has the database open.
#[derive(Debug)]
pub(crate) struct LogNote {
    file: File,
    /// `None`: nothing was written yet that this process knows of.
    known: Mutex<Option<Known>>,
}

impl LogNote {
    pub(crate) fn open(layout: &Layout) -> io::Result<Self> {
        Ok(Self {
            file: files::private_file(&layout.written(), Create::IfMissing)?,
            known: Mutex::new(None),
        })
    }

    fn write(&self, known: Known, wait: bool) -> io::Result<()> {
        if self.known() == Some(known) {
            return Ok(());
        }
        let (state, frame) = match known.state {
            State::Emptied(frame) => ("emptied", frame),
            State::Begun => ("begun", None),
            State::Ends(frame) => ("ends", Some(frame)),
        };
        let mut text = format!("log={state}\n");
        if let Some(frame) = frame {
            text += &format!("frame={frame}\n");
        }
        if let Some(main) = known.main {
            text += &format!("database={main}\n");
        }
        let mut note = [b'\n'; NOTE];
        note[..text.len()].copy_from_slice(text.as_bytes());
        // Until this has worked, nobody knows what is there.
        *locked(&self.known) = None;
        self.file.write_all_at(&note, 0)?;
        if wait {
            self.file.sync_data()?;
        }
        *locked(&self.known) = Some(known);
        Ok(())
    }

    fn known(&self) -> Option<Known> {
        *locked(&self.known)
    }

    fn main(&self) -> Option<Mark> {
        self.known().and_then(|known| known.main)
    }

    /// Before the log is emptied. From here on it may be empty.
    pub(crate) fn empties(&self, connection: &Connection) -> Result<(), EngineError> {
        let frame = match self.known().map(|known| known.state) {
            Some(State::Ends(frame)) => Some(frame),
            Some(State::Emptied(frame)) => frame,
            Some(State::Begun) | None => Frame::last(connection)?,
        };
        let state = State::Emptied(frame);
        Ok(self.write(Known { state, main: None }, true)?)
    }

    /// It is empty, and the database has everything.
    pub(crate) fn emptied(&self, main: Option<Mark>) -> io::Result<()> {
        let frame = match self.known().map(|known| known.state) {
            Some(State::Emptied(frame)) => frame,
            _ => None,
        };
        let state = State::Emptied(frame);
        self.write(Known { state, main }, false)
    }

    /// Before a `COMMIT`. If the first one is stored and the process is killed before it can
    /// say how the log ends, the log must not be taken for another one.
    pub(crate) fn begins(&self) -> io::Result<()> {
        match self.known().map(|known| known.state) {
            Some(State::Begun | State::Ends(_)) => Ok(()),
            Some(State::Emptied(_)) | None => {
                let main = self.main();
                let state = State::Begun;
                self.write(Known { state, main }, true)
            }
        }
    }

    /// The `COMMIT` has succeeded, and nobody has heard of it yet.
    pub(crate) fn ends(&self, connection: &Connection) -> Result<(), EngineError> {
        let first = self.known().map(|known| known.state) == Some(State::Begun);
        let (frame, main) = (Frame::last(connection)?, self.main());
        let state = frame.map_or(State::Emptied(None), State::Ends);
        Ok(self.write(Known { state, main }, first)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_read_as_it_was_written() {
        let mut head = [0; HEAD];
        head.iter_mut()
            .zip(7..)
            .for_each(|(byte, value)| *byte = value);
        let frame = Frame { at: u64::MAX, head };
        assert_eq!(frame.to_string().parse(), Ok(frame));
        for wrong in ["", "5", "5 00", "x 00", &"5 ".repeat(25)] {
            assert_eq!(wrong.parse::<Frame>(), Err(()), "{wrong}");
        }
    }

    /// Whatever is in it, the note has its length, so nothing of an older one is left.
    #[test]
    fn the_longest_note_has_room() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let layout = Layout {
            directory: root.path().to_owned(),
            only: Some("alpha"),
            copies: store_logic::recovery::Copies::Never,
            with_contents: false,
        };
        let most = u64::MAX;
        let main = format!("{most} {most} {most} {} {}", i64::MIN, i64::MIN);
        let known = Known {
            state: State::Ends(Frame {
                at: most,
                head: [0xff; HEAD],
            }),
            main: main.parse().ok(),
        };
        let note = LogNote::open(&layout)?;
        note.write(known, true)?;
        assert_eq!(read(&layout)?, Some(known));
        let state = State::Begun;
        note.write(Known { state, main: None }, false)?;
        assert_eq!(read(&layout)?, Some(Known { state, main: None }));
        assert_eq!(files::length(&layout.written()), NOTE as u64);
        Ok(())
    }
}
