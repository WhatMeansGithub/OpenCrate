//! The shift register that spells out a timecode, and the lookup table from
//! register value to position (xwax's `lut.c`, `lut_mk2.c` and the LFSR
//! functions of `timecoder.c` and `timecoder_mk2.c`).
//!
//! The table is built once per format, away from the audio thread, and can
//! be shared by every deck's decoder through an [`Arc`](std::sync::Arc).

use crate::format::{Definition, Format};

/// Parity of the tapped bits.
#[inline]
fn lfsr(code: u128, taps: u128) -> u128 {
    ((code & taps).count_ones() & 1) as u128
}

/// One step forwards: the new bit enters at the most significant end.
#[inline]
pub(crate) fn fwd(current: u128, def: &Definition) -> u128 {
    let l = lfsr(current, def.taps | 1);
    (current >> 1) | (l << (def.bits - 1))
}

/// One step backwards: the new bit enters at the least significant end.
#[inline]
pub(crate) fn rev(current: u128, def: &Definition) -> u128 {
    let mask = (1u128 << def.bits) - 1;
    let l = lfsr(current, (def.taps >> 1) | (1u128 << (def.bits - 1)));
    ((current << 1) & mask) | l
}

const HASH_BITS: u32 = 16;
const NO_SLOT: u32 = u32::MAX;

/// Hash of a register value for the lookup table. xwax hashes the short
/// registers by their low bits and the MK2's 110 bits by mixing them.
#[inline]
fn hash(timecode: u128, mk2: bool) -> usize {
    if !mk2 {
        return (timecode as u32 & ((1 << HASH_BITS) - 1)) as usize;
    }
    let low = timecode as u64;
    let high = (timecode >> 64) as u64;
    let mut h = (low ^ (low >> 16) ^ (low >> 32) ^ (low >> 48)) as u16;
    h ^= (high ^ (high << 5) ^ (high >> 3)) as u16;
    h ^= (h >> 7) ^ (h << 9);
    h as usize
}

/// The keys, kept narrow for the formats whose registers fit in 32 bits.
enum Keys {
    Short(Vec<u32>),
    Long(Vec<u128>),
}

/// Lookup from register value to position for one format.
pub struct Lookup {
    format: Format,
    keys: Keys,
    /// Next slot with the same hash.
    next: Vec<u32>,
    /// Hash to first slot.
    table: Box<[u32]>,
}

impl Lookup {
    /// Builds the table for a format by running its register from the seed
    /// for the whole length of the timecode. This takes from a few tens of
    /// milliseconds (Serato) to about a second (Traktor MK2 CD) and up to
    /// about 90 MB; do it away from the audio thread.
    pub fn build(format: Format) -> Lookup {
        let def = format.def();
        let mk2 = format.is_traktor_mk2();
        let length = def.length as usize;
        let mut keys = if mk2 {
            Keys::Long(Vec::with_capacity(length))
        } else {
            Keys::Short(Vec::with_capacity(length))
        };
        let mut lookup = Lookup {
            format,
            keys: Keys::Short(Vec::new()),
            next: Vec::with_capacity(length),
            table: vec![NO_SLOT; 1 << HASH_BITS].into_boxed_slice(),
        };
        let mut current = def.seed;
        for n in 0..def.length {
            let h = hash(current, mk2);
            lookup.next.push(lookup.table[h]);
            lookup.table[h] = n;
            match &mut keys {
                Keys::Short(k) => k.push(current as u32),
                Keys::Long(k) => k.push(current),
            }
            let next = fwd(current, &def);
            debug_assert_eq!(rev(next, &def), current, "LFSR is not symmetric");
            current = next;
        }
        lookup.keys = keys;
        lookup
    }

    /// The format this table is for.
    pub fn format(&self) -> Format {
        self.format
    }

    /// The position, in cycles, of a register value, or `None` if it isn't
    /// on the record.
    pub fn lookup(&self, timecode: u128) -> Option<u32> {
        let mk2 = matches!(self.keys, Keys::Long(_));
        let mut slot = self.table[hash(timecode, mk2)];
        while slot != NO_SLOT {
            let matches = match &self.keys {
                Keys::Short(k) => {
                    timecode <= u32::MAX as u128 && k[slot as usize] == timecode as u32
                }
                Keys::Long(k) => k[slot as usize] == timecode,
            };
            if matches {
                return Some(slot);
            }
            slot = self.next[slot as usize];
        }
        None
    }

    /// The register value at a position, for generating test signals.
    pub(crate) fn at(&self, position: u32) -> u128 {
        match &self.keys {
            Keys::Short(k) => k[position as usize] as u128,
            Keys::Long(k) => k[position as usize],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_position_looks_up_to_itself() {
        for format in [Format::SeratoA, Format::PioneerB, Format::MixvibesV2] {
            let lut = Lookup::build(format);
            for n in (0..format.length()).step_by(997) {
                assert_eq!(lut.lookup(lut.at(n)), Some(n), "{format:?} at {n}");
            }
            assert_eq!(lut.lookup(0), None);
        }
    }

    #[test]
    fn registers_step_back_to_where_they_were() {
        for format in Format::ALL {
            let def = format.def();
            let mut c = def.seed;
            for _ in 0..1000 {
                let n = fwd(c, &def);
                assert_eq!(rev(n, &def), c, "{format:?}");
                c = n;
            }
        }
    }
}
