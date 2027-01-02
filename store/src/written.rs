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
use std::{
    fmt,
    fs::File,
    io::{self, Write},
    os::unix::fs::FileExt,
    path::Path,
    str::FromStr,
    sync::{Mutex, OnceLock},
};

/// The head of a frame: page, size of the database, two numbers of the log and two sums.
const HEAD: usize = 24;
/// What stands before the first frame.
const BEFORE: u64 = 32;
/// Where the size of a page stands there.
const PAGE_SIZE: u64 = 8;
/// As long as the note always is. Less than the least that a disk writes at once.
const NOTE: usize = 512;

const DIGITS: &[u8; 16] = b"0123456789abcdef";

/// The last frame of a log, and where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    at: u64,
    head: [u8; HEAD],
}

impl Frame {
    /// The last one that this connection knows, which has just written or read.
    fn last(connection: &Connection, page_size: usize) -> Result<Option<Self>, EngineError> {
        let Some((number, frame)) = engine::last_frame(connection, page_size)? else {
            return Ok(None);
        };
        let mut head = [0; HEAD];
        head.copy_from_slice(&frame[..HEAD]);
        let at = BEFORE + (number - 1) * frame.len() as u64;
        Ok(Some(Self { at, head }))
    }

    /// Whether the log has it at its place, and has it whole. The engine reads nothing from a
    /// frame that is cut.
    fn is_in(&self, log: &Path) -> io::Result<bool> {
        let log = files::private_file(log, Create::Never)?;
        let (mut page, mut head) = ([0; 4], [0; HEAD]);
        let found = log
            .read_exact_at(&mut page, PAGE_SIZE)
            .and_then(|()| log.read_exact_at(&mut head, self.at));
        match found {
            Ok(()) => {
                let end = self.at + HEAD as u64 + u64::from(u32::from_be_bytes(page));
                Ok(head == self.head && log.metadata()?.len() >= end)
            }
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// As a line of a record has it.
impl fmt::Display for Frame {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        // This is written after every commit, and to format each byte by itself takes longer
        // than to write the note.
        let mut digits = [0; 2 * HEAD];
        for (two, byte) in digits.as_chunks_mut().0.iter_mut().zip(self.head) {
            *two = [byte >> 4, byte & 15].map(|digit| DIGITS[usize::from(digit)]);
        }
        write!(out, "{} ", self.at)?;
        out.write_str(str::from_utf8(&digits).map_err(|_| fmt::Error)?)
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
    /// No change is in it, and none should be.
    Empty,
    /// No change is in it, and there was one.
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
        State::Emptied(Some(frame)) | State::Ends(frame) if !empty && frame.is_in(log)? => {
            Found::Whole
        }
        State::Emptied(_) if empty || no_change_in(log)? => Found::Empty,
        State::Ends(_) if empty || no_change_in(log)? => Found::Lost,
        State::Emptied(_) | State::Ends(_) => Found::Other,
    })
}

/// Whether no change is stored in this log. The engine writes the beginning of a log, and the
/// pages of a large change, before the change is stored. If the process is killed then, they
/// stay, and nobody reads them.
///
/// The last frame of a change has the size of the database in its head, and the frames of a log
/// have the two numbers that stand in its beginning. What comes after another number is left
/// over from an earlier log.
fn no_change_in(log: &Path) -> io::Result<bool> {
    let log = files::private_file(log, Create::Never)?;
    let length = log.metadata()?.len();
    if length <= BEFORE {
        return Ok(true);
    }
    let mut begin = [0; BEFORE as usize];
    log.read_exact_at(&mut begin, 0)?;
    let page = u32::from_be_bytes([begin[8], begin[9], begin[10], begin[11]]);
    if begin[..3] != [0x37, 0x7f, 0x06] || !page.is_power_of_two() || page < 512 {
        // This is no log at all, so nobody knows.
        return Ok(false);
    }
    let frame = HEAD as u64 + u64::from(page);
    let mut at = BEFORE;
    while at + frame <= length {
        let mut head = [0; HEAD];
        log.read_exact_at(&mut head, at)?;
        if head[8..16] != begin[16..24] {
            break;
        }
        if head[4..8] != [0; 4] {
            return Ok(false);
        }
        at += frame;
    }
    Ok(true)
}

fn read(layout: &Layout) -> io::Result<Option<Known>> {
    let note = files::read_private_record(&layout.written())?;
    let line = |name| {
        let mut lines = note.iter();
        lines
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    };
    let frame = line("frame").and_then(|frame| frame.parse().ok());
    let state = match line("log") {
        Some("emptied") => Some(State::Emptied(frame)),
        Some("begun") => Some(State::Begun),
        Some("ends") => frame.map(State::Ends),
        _ => None,
    };
    let main = line("database").and_then(|main| main.parse().ok());
    Ok(state.map(|state| Known { state, main }))
}

/// The note, held by the one process that has the database open.
#[derive(Debug)]
pub(crate) struct LogNote {
    file: File,
    /// `None`: nothing was written yet that this process knows of.
    known: Mutex<Option<Known>>,
    /// How long a page is, asked once: to ask the engine costs more than all the rest.
    page_size: OnceLock<usize>,
}

impl LogNote {
    pub(crate) fn open(layout: &Layout) -> io::Result<Self> {
        Ok(Self {
            file: files::private_file(&layout.written(), Create::IfMissing)?,
            known: Mutex::new(None),
            page_size: OnceLock::new(),
        })
    }

    fn last_frame(&self, connection: &Connection) -> Result<Option<Frame>, EngineError> {
        let page_size = match self.page_size.get() {
            Some(known) => *known,
            None => {
                let asked = engine::page_size(connection)?;
                *self.page_size.get_or_init(|| asked)
            }
        };
        Frame::last(connection, page_size)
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
        let mut note = [b'\n'; NOTE];
        let mut rest = &mut note[..];
        writeln!(rest, "log={state}")?;
        if let Some(frame) = frame {
            writeln!(rest, "frame={frame}")?;
        }
        if let Some(main) = known.main {
            writeln!(rest, "database={main}")?;
        }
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
            Some(State::Begun) | None => self.last_frame(connection)?,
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
        let (frame, main) = (self.last_frame(connection)?, self.main());
        let state = frame.map_or(State::Emptied(None), State::Ends);
        Ok(self.write(Known { state, main }, first)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_found_by_the_frame_that_ends_it() -> io::Result<()> {
        const NUMBERS: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
        let root = tempfile::tempdir()?;
        let path = root.path().join("log");
        let mut begin = [0; BEFORE as usize];
        begin[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
        begin[8..12].copy_from_slice(&512_u32.to_be_bytes());
        begin[16..24].copy_from_slice(&NUMBERS);
        let frame = |size: u8, numbers: [u8; 8]| {
            let mut frame = vec![0; HEAD + 512];
            frame[7] = size;
            frame[8..16].copy_from_slice(&numbers);
            frame
        };
        let (open, ends, older) = (frame(0, NUMBERS), frame(9, NUMBERS), frame(9, [0; 8]));
        let half = &ends[..300];
        for (name, log, nothing) in [
            ("cut in its beginning", begin[..20].to_vec(), true),
            ("only its beginning", begin.to_vec(), true),
            (
                "no change is finished",
                [&begin, &open[..], &open].concat(),
                true,
            ),
            (
                "one is half there",
                [&begin, &open[..], half].concat(),
                true,
            ),
            (
                "one of an earlier log",
                [&begin, &open[..], &older].concat(),
                true,
            ),
            (
                "one is finished",
                [&begin, &open[..], &ends].concat(),
                false,
            ),
            ("one and a part", [&begin, &ends[..], &open].concat(), false),
            ("something else", vec![b'x'; 2000], false),
        ] {
            std::fs::write(&path, log)?;
            files::private_file(&path, Create::IfMissing)?;
            assert_eq!(no_change_in(&path)?, nothing, "{name}");
        }
        Ok(())
    }

    /// What another version of the store reads, byte for byte.
    #[test]
    fn the_note_has_these_bytes() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let layout = Layout {
            directory: root.path().to_owned(),
            only: Some("alpha"),
            copies: store_logic::recovery::Copies::Never,
            with_contents: false,
        };
        let mut head = [0; HEAD];
        head[..4].copy_from_slice(&[0x01, 0xab, 0xf0, 0x0f]);
        head[HEAD - 1] = 0xff;
        let frame = Frame { at: 4152, head };
        let digits = "01abf00f00000000000000000000000000000000000000ff";
        let main = "12 34 56 78 90".parse::<Mark>().ok();
        assert!(main.is_some(), "the mark of a database");
        let note = LogNote::open(&layout)?;
        for (state, main, text) in [
            (
                State::Ends(frame),
                main,
                format!("log=ends\nframe=4152 {digits}\ndatabase=12 34 56 78 90\n"),
            ),
            (State::Begun, None, "log=begun\n".into()),
            (
                State::Emptied(Some(frame)),
                None,
                format!("log=emptied\nframe=4152 {digits}\n"),
            ),
            (State::Emptied(None), None, "log=emptied\n".into()),
        ] {
            note.write(Known { state, main }, false)?;
            let bytes = std::fs::read(layout.written())?;
            assert_eq!(bytes.len(), 512, "{text}");
            let (begin, rest) = bytes.split_at(text.len());
            assert_eq!(begin, text.as_bytes());
            assert!(rest.iter().all(|byte| *byte == b'\n'), "{text}");
        }
        Ok(())
    }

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

    /// It is read as it is written: not through a link, which anybody can have put there.
    #[test]
    fn a_link_in_the_place_of_the_note_is_not_followed() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let layout = Layout {
            directory: root.path().to_owned(),
            only: Some("alpha"),
            copies: store_logic::recovery::Copies::Never,
            with_contents: false,
        };
        files::write_record(&layout.engine(), &[(NOTED, "1".into())])?;
        let main = "1 1 1 1 1".parse::<Mark>();
        let main = main.map_err(|_| io::Error::other("no mark"))?;
        assert_eq!(look(&layout, main)?, Found::Unknown, "there is none");
        let elsewhere = root.path().join("elsewhere");
        std::fs::write(&elsewhere, "log=emptied\n")?;
        std::os::unix::fs::symlink(&elsewhere, layout.written())?;
        let Err(error) = look(&layout, main) else {
            panic!("it was read");
        };
        let place = layout.written().display().to_string();
        assert!(error.to_string().contains(&place), "{error}");
        Ok(())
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
