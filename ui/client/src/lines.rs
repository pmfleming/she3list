//! Bytes in, lines out. A line is one message.

use std::fmt;

/// Kept between lines. What a long line needed beyond it is given back.
const KEPT: usize = 64 * 1024;

/// Cuts what a socket gives into lines, and holds no more than one line and one read.
#[derive(Debug)]
pub struct Lines {
    bytes: Vec<u8>,
    /// Where the next line begins.
    start: usize,
    /// Up to here there is no line feed after `start`.
    searched: usize,
    longest: usize,
}

/// After either, nothing that follows can be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// More bytes than allowed without a line feed.
    TooLong,
    /// Not UTF-8.
    NotText,
}

impl fmt::Display for Unusable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TooLong => "a line longer than allowed",
            Self::NotText => "a line that is not text",
        })
    }
}

impl Lines {
    /// Lines may have `longest` bytes, without the line feed.
    #[must_use]
    pub const fn new(longest: usize) -> Self {
        Self {
            bytes: Vec::new(),
            start: 0,
            searched: 0,
            longest,
        }
    }

    /// Adds what was read. Take all lines out before the next one.
    pub fn push(&mut self, read: &[u8]) {
        self.bytes.drain(..self.start);
        self.searched -= self.start;
        self.start = 0;
        if self.bytes.is_empty() {
            self.bytes.shrink_to(KEPT);
        }
        self.bytes.extend_from_slice(read);
    }

    /// The next whole line, without its end.
    pub fn next(&mut self) -> Result<Option<&str>, Unusable> {
        let rest = &self.bytes[self.searched..];
        let Some(found) = rest.iter().position(|byte| *byte == b'\n') else {
            self.searched = self.bytes.len();
            // One more, for the carriage return of a line that has just the length.
            return if self.searched - self.start > self.longest + 1 {
                Err(Unusable::TooLong)
            } else {
                Ok(None)
            };
        };
        let end = self.searched + found;
        let line = &self.bytes[self.start..end];
        self.start = end + 1;
        self.searched = self.start;
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.len() > self.longest {
            return Err(Unusable::TooLong);
        }
        std::str::from_utf8(line)
            .map(Some)
            .map_err(|_| Unusable::NotText)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn all(lines: &mut Lines) -> Result<Vec<String>, Unusable> {
        let mut found = Vec::new();
        while let Some(line) = lines.next()? {
            found.push(line.to_owned());
        }
        Ok(found)
    }

    proptest! {
        /// Wherever the reads were cut, also inside a character.
        #[test]
        fn cuts_do_not_matter(
            texts in prop::collection::vec("[a-zé🦀\"{}]{0,40}", 0..12),
            cuts in prop::collection::vec(1_usize..30, 1..20),
        ) {
            let bytes: Vec<u8> = texts.iter().flat_map(|it| format!("{it}\n").into_bytes()).collect();
            let mut lines = Lines::new(200);
            let (mut rest, mut found) = (&bytes[..], Vec::new());
            for cut in cuts.iter().cycle() {
                if rest.is_empty() {
                    break;
                }
                let (now, later) = rest.split_at((*cut).min(rest.len()));
                lines.push(now);
                found.extend(all(&mut lines).unwrap());
                rest = later;
            }
            prop_assert_eq!(found, texts);
        }

        #[test]
        fn never_holds_more_than_a_line_and_a_read(reads in prop::collection::vec(
            prop::collection::vec(prop_oneof![9 => Just(b'x'), 1 => Just(b'\n')], 0..50), 0..40,
        )) {
            let mut lines = Lines::new(20);
            for read in reads {
                lines.push(&read);
                prop_assert!(lines.bytes.len() <= 21 + 50);
                if all(&mut lines).is_err() {
                    break;
                }
            }
        }
    }

    #[test]
    fn the_longest_line_is_just_allowed() {
        for (text, fine) in [
            ("1234\n", true),
            ("1234\r\n", true),
            ("12345\n", false),
            ("12345\r\n", false),
            ("123456", false),
        ] {
            let mut lines = Lines::new(4);
            lines.push(text.as_bytes());
            let found = all(&mut lines);
            assert_eq!(found.is_ok(), fine, "{text:?}");
            if fine {
                assert_eq!(found.unwrap(), ["1234"]);
            }
        }
        let mut lines = Lines::new(4);
        lines.push(b"\xff\n");
        assert_eq!(lines.next(), Err(Unusable::NotText));
    }

    #[test]
    fn the_room_of_a_long_line_is_given_back() {
        let mut lines = Lines::new(1 << 22);
        lines.push(&vec![b'x'; 1 << 21]);
        lines.push(b"\n");
        assert_eq!(all(&mut lines).unwrap().len(), 1);
        lines.push(b"");
        assert!(lines.bytes.capacity() <= KEPT);
    }
}
