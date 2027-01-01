//! Devices in the log. Their addresses and names, and the names of files, are the person's,
//! and the journal keeps what it gets.
use std::{
    fmt,
    hash::{BuildHasher, RandomState},
    io::{self, Write},
    ops::Range,
    sync::OnceLock,
};

use bluer::Address;

/// A device in the log: always the same while the process runs, and nobody can tell the
/// address from it.
pub(crate) struct Peer(u32);

pub(crate) fn peer(address: Address) -> Peer {
    static SECRET: OnceLock<RandomState> = OnceLock::new();
    let hash = SECRET.get_or_init(RandomState::new).hash_one(address);
    Peer(hash as u32)
}

impl fmt::Display for Peer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "peer-{:08x}", self.0)
    }
}

/// Writes the log without the addresses that are still in it: BlueZ, obexd and PipeWire put
/// them into their errors. Each call of `write` has to bring whole lines.
pub struct WithoutAddresses<W>(pub W);

impl<W: Write> Write for WithoutAddresses<W> {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        let mut rest = text;
        while let Some((place, address)) = find_address(rest) {
            self.0.write_all(&rest[..place.start])?;
            write!(self.0, "{}", peer(address))?;
            rest = &rest[place.end..];
        }
        self.0.write_all(rest)?;
        Ok(text.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

fn find_address(text: &[u8]) -> Option<(Range<usize>, Address)> {
    (0..text.len()).find_map(|start| address_at(text, start))
}

/// As a person writes it, or as in a path of BlueZ: those are found in the middle of a word
/// too. Any other way to write one has to stand alone, because a time or the end of a UUID
/// looks much like it.
fn address_at(text: &[u8], start: usize) -> Option<(Range<usize>, Address)> {
    let mut address = [0; 6];
    let mut between = [None; 5];
    let mut end = start;
    for (index, byte) in address.iter_mut().enumerate() {
        if let Some(before) = index.checked_sub(1) {
            let (separator, length) = separator(&text[end..]);
            between[before] = separator;
            end += length;
        }
        hex::decode_to_slice(text.get(end..end + 2)?, std::slice::from_mut(byte)).ok()?;
        end += 2;
    }
    let same = between.iter().all(|it| *it == between[0]);
    let usual = same && matches!(between[0], Some(b':' | b'_' | b'-'));
    let before = text[..start].last();
    let alone = !before.is_some_and(|it| it.is_ascii_alphanumeric() || *it == b'-')
        && !text.get(end).is_some_and(u8::is_ascii_alphanumeric);
    let whole = same || !between.contains(&None);
    (usual || alone && whole).then_some((start..end, Address(address)))
}

/// What is between two bytes of an address, if anything, and how long that is as text.
fn separator(text: &[u8]) -> (Option<u8>, usize) {
    match text {
        // A colon in a URL.
        [b'%', b'3', b'A' | b'a', ..] => (Some(b':'), 3),
        [it @ (b':' | b'_' | b'-' | b'.' | b' '), ..] => (Some(*it), 1),
        _ => (None, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_address_is_written() {
        let lamp = Address([2, 0, 0, 0, 0, 0xfe]);
        let mut log = WithoutAddresses(Vec::new());
        let line = "no /org/bluez/hci0/dev_02_00_00_00_00_FE, 02:00:00:00:00:fe at 10:00:00:00\n";
        log.write_all(line.as_bytes()).unwrap();
        let (peer, log) = (peer(lamp), String::from_utf8(log.0).unwrap());
        assert_eq!(
            log,
            format!("no /org/bluez/hci0/dev_{peer}, {peer} at 10:00:00:00\n")
        );
    }

    /// Nobody is known to write one like this.
    #[test]
    fn nor_is_one_in_an_unusual_form() {
        let peer = peer(Address([2, 0, 0, 0, 0, 0xfe]));
        let written = |text: &str| {
            let mut log = WithoutAddresses(Vec::new());
            log.write_all(text.as_bytes()).unwrap();
            String::from_utf8(log.0).unwrap()
        };
        for form in [
            "0200000000FE",
            "02.00.00.00.00.fe",
            "02 00 00 00 00 FE",
            "02:00:00_00_00_FE",
            "02%3A00%3A00%3A00%3A00%3AFE",
        ] {
            assert_eq!(written(form), peer.to_string(), "{form}");
            let (line, expected) = (format!("no {form}, sorry"), format!("no {peer}, sorry"));
            assert_eq!(written(&line), expected);
        }
        // After a slash that is written in the same way.
        let path = written("dev%2F02%3a00%3a00%3a00%3a00%3afe");
        assert_eq!(path, format!("dev%2F{peer}"));
        // What looks a little like one, and is needed to read the log.
        for other in [
            "2027-01-01T10:52:33.123456Z",
            "2027-01-01 10:52:33",
            "operation-00001105-0000-1000-8000-0200000000fe",
            "device-7df53e55000b4f36ad7ba1d8e83c97a8",
            "1767264753123",
        ] {
            assert_eq!(written(other), other);
        }
    }
}
