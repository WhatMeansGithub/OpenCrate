//! MIDI addresses as the spec writes them: `"90 0B"`, `"B0 00+B0 20"`, `"E0"`.

use std::fmt;

/// One MIDI message a control sends or a light takes: status and number,
/// and for a 14-bit control the second (LSB) message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Midi {
    pub status: u8,
    pub number: u8,
    pub lsb: Option<(u8, u8)>,
}

impl Midi {
    pub fn new(status: u8, number: u8) -> Self {
        Self {
            status,
            number,
            lsb: None,
        }
    }

    /// Reads `"90 0B"`, `"B0 00+B0 20"` or `"E0"` (pitch bend has no number).
    pub fn parse(text: &str) -> Option<Self> {
        fn one(t: &str) -> Option<(u8, u8)> {
            let mut parts = t.split_whitespace();
            let status = u8::from_str_radix(parts.next()?, 16).ok()?;
            if !(0x80..0xF0).contains(&status) {
                return None;
            }
            let number = match parts.next() {
                Some(n) => u8::from_str_radix(n, 16).ok()?,
                None if status & 0xF0 == 0xE0 => 0,
                None => return None,
            };
            if number > 0x7F || parts.next().is_some() {
                return None;
            }
            Some((status, number))
        }
        let (first, second) = match text.split_once('+') {
            Some((a, b)) => (a, Some(b)),
            None => (text, None),
        };
        let (status, number) = one(first)?;
        let lsb = match second {
            Some(b) => Some(one(b)?),
            None => None,
        };
        Some(Self {
            status,
            number,
            lsb,
        })
    }

    /// The MIDI channel, 1 to 16.
    pub fn channel(&self) -> u8 {
        (self.status & 0x0F) + 1
    }

    /// Note On and Note Off of one note are the same control.
    pub fn same_control(&self, status: u8, number: u8) -> bool {
        let norm = |s: u8| {
            if s & 0xF0 == 0x80 {
                0x90 | (s & 0x0F)
            } else {
                s
            }
        };
        if self.status & 0xF0 == 0xE0 {
            return norm(status) == self.status;
        }
        norm(status) == norm(self.status) && number == self.number
    }
}

impl fmt::Display for Midi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.status & 0xF0 == 0xE0 && self.lsb.is_none() {
            return write!(f, "{:02X}", self.status);
        }
        write!(f, "{:02X} {:02X}", self.status, self.number)?;
        if let Some((s, n)) = self.lsb {
            write!(f, "+{s:02X} {n:02X}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for t in ["90 0B", "B0 00+B0 20", "E0", "9E 0F"] {
            assert_eq!(Midi::parse(t).unwrap().to_string(), t);
        }
        assert!(Midi::parse("70 00").is_none());
        assert!(Midi::parse("90").is_none());
        assert!(Midi::parse("90 80").is_none());
        assert!(Midi::parse("F0 00").is_none());
    }

    #[test]
    fn note_off_is_the_same_control() {
        let m = Midi::parse("90 0B").unwrap();
        assert!(m.same_control(0x80, 0x0B));
        assert!(!m.same_control(0x81, 0x0B));
        assert_eq!(m.channel(), 1);
    }
}
