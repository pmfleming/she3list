//! Devices in the log. Their addresses and names, and the names of files, are the person's,
//! and the journal keeps what it gets.
use std::{
    fmt,
    hash::{BuildHasher, RandomState},
    io::{self, Write},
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
        while let Some((start, address)) = find_address(rest) {
            self.0.write_all(&rest[..start])?;
            write!(self.0, "{}", peer(address))?;
            rest = &rest[start + ADDRESS..];
        }
        self.0.write_all(rest)?;
        Ok(text.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// How long one is as text.
const ADDRESS: usize = 17;

/// As a person writes it, or as in a path of BlueZ.
fn find_address(text: &[u8]) -> Option<(usize, Address)> {
    let mut places = text.windows(ADDRESS).enumerate();
    places.find_map(|(start, text)| {
        let written = match text[2] {
            b':' => text.to_vec(),
            separator @ (b'_' | b'-') => text
                .iter()
                .map(|&byte| if byte == separator { b':' } else { byte })
                .collect(),
            _ => return None,
        };
        let address = std::str::from_utf8(&written).ok()?.parse().ok()?;
        Some((start, address))
    })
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
}
