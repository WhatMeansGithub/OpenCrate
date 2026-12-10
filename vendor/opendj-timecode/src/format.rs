//! The timecode formats on control vinyl and CDs, from xwax's `timecoder.c`.
//!
//! Each format is a stereo sine carrier at `resolution` Hz (at the reference
//! speed). The two channels are a quarter cycle apart, so which one leads
//! gives the direction of travel. Once per cycle the peak of the primary
//! channel is louder or quieter, which spells out one bit of a long linear
//! feedback shift register (LFSR) sequence. The last `bits` bits read off
//! the record are unique along its whole length, so looking them up gives an
//! absolute position. Traktor Scratch MK2 instead shifts the carrier up or
//! down to carry its bits, with a 110-bit register.

/// Tone phase difference of 270 degrees, not 90: the record plays forwards
/// when the phase turns the other way.
pub(crate) const SWITCH_PHASE: u32 = 0x1;
/// The left channel is the primary (the one carrying the bits), not the right.
pub(crate) const SWITCH_PRIMARY: u32 = 0x2;
/// Bits are read on the negative half of the primary channel's cycle, not the
/// positive one (only while playing forwards).
pub(crate) const SWITCH_POLARITY: u32 = 0x4;
/// Traktor Scratch MK2's offset-modulated signal and 110-bit register.
pub(crate) const TRAKTOR_MK2: u32 = 0x8;

/// A control vinyl or CD timecode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    SeratoA,
    SeratoB,
    SeratoCd,
    TraktorA,
    TraktorB,
    TraktorMk2A,
    TraktorMk2B,
    TraktorMk2Cd,
    MixvibesV2,
    Mixvibes7Inch,
    PioneerA,
    PioneerB,
    AlgoriddimA,
    AlgoriddimB,
}

/// The constants that define one format.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Definition {
    pub name: &'static str,
    pub description: &'static str,
    /// Number of bits in the register.
    pub bits: u32,
    /// Carrier cycles (and so bits) per second at the reference speed.
    pub resolution: u32,
    pub flags: u32,
    /// Register value at timecode zero.
    pub seed: u128,
    /// The register's taps, excluding the end taps.
    pub taps: u128,
    /// Length of the timecode in cycles.
    pub length: u32,
    /// Last position (in cycles) worth trusting before the label.
    pub safe: u32,
    /// Threshold for zero crossings, in the 32-bit sample range.
    pub threshold: i32,
}

const fn mk2(high: u64, low: u64) -> u128 {
    ((high as u128) << 64) | low as u128
}

const THRESHOLD: i32 = 128 << 16;

impl Format {
    /// Every format, in xwax's order.
    pub const ALL: [Format; 14] = [
        Format::SeratoA,
        Format::SeratoB,
        Format::SeratoCd,
        Format::TraktorA,
        Format::TraktorB,
        Format::TraktorMk2A,
        Format::TraktorMk2B,
        Format::TraktorMk2Cd,
        Format::MixvibesV2,
        Format::Mixvibes7Inch,
        Format::PioneerA,
        Format::PioneerB,
        Format::AlgoriddimA,
        Format::AlgoriddimB,
    ];

    pub(crate) fn def(self) -> Definition {
        let d =
            |name, description, resolution, flags, bits, seed, taps, length, safe, threshold| {
                Definition {
                    name,
                    description,
                    bits,
                    resolution,
                    flags,
                    seed,
                    taps,
                    length,
                    safe,
                    threshold,
                }
            };
        match self {
            Format::SeratoA => d(
                "serato_2a",
                "Serato 2nd Ed., side A",
                1000,
                0,
                20,
                0x59017,
                0x361e4,
                712_000,
                625_000,
                THRESHOLD,
            ),
            Format::SeratoB => d(
                "serato_2b",
                "Serato 2nd Ed., side B",
                1000,
                0,
                20,
                0x8f3c6,
                0x4f0d8,
                922_000,
                908_000,
                THRESHOLD,
            ),
            Format::SeratoCd => d(
                "serato_cd",
                "Serato CD",
                1000,
                0,
                20,
                0xd8b40,
                0x34d54,
                950_000,
                890_000,
                THRESHOLD,
            ),
            Format::TraktorA => d(
                "traktor_a",
                "Traktor Scratch, side A",
                2000,
                SWITCH_PRIMARY | SWITCH_POLARITY | SWITCH_PHASE,
                23,
                0x134503,
                0x041040,
                1_500_000,
                605_000,
                THRESHOLD,
            ),
            Format::TraktorB => d(
                "traktor_b",
                "Traktor Scratch, side B",
                2000,
                SWITCH_PRIMARY | SWITCH_POLARITY | SWITCH_PHASE,
                23,
                0x32066c,
                0x041040,
                2_110_000,
                907_000,
                THRESHOLD,
            ),
            Format::TraktorMk2A => d(
                "traktor_mk2_a",
                "Traktor Scratch MK2, side A",
                2500,
                TRAKTOR_MK2,
                110,
                mk2(0xc6007c63e, 0x3fc00c60f8c1f00),
                mk2(0x400000000040, 0x0000010800000001),
                1_845_000,
                1_795_000,
                THRESHOLD,
            ),
            Format::TraktorMk2B => d(
                "traktor_mk2_b",
                "Traktor Scratch MK2, side B",
                2500,
                TRAKTOR_MK2,
                110,
                mk2(0x1ff9f00003, 0xe73ff00f9fe0c7c1),
                mk2(0x400000000040, 0x0000010800000001),
                2_590_000,
                2_540_000,
                THRESHOLD,
            ),
            Format::TraktorMk2Cd => d(
                "traktor_mk2_cd",
                "Traktor Scratch MK2, CD",
                3000,
                TRAKTOR_MK2,
                110,
                mk2(0x7ce73, 0xe0e0fff1fc1cf8c1),
                mk2(0x400000000000, 0x1000010800000001),
                4_500_000,
                4_450_000,
                THRESHOLD,
            ),
            Format::MixvibesV2 => d(
                "mixvibes_v2",
                "MixVibes V2",
                1300,
                SWITCH_PHASE,
                20,
                0x22c90,
                0x00008,
                950_000,
                655_000,
                THRESHOLD,
            ),
            Format::Mixvibes7Inch => d(
                "mixvibes_7inch",
                "MixVibes 7\"",
                1300,
                SWITCH_PHASE,
                20,
                0x22c90,
                0x00008,
                312_000,
                238_000,
                THRESHOLD,
            ),
            Format::PioneerA => d(
                "pioneer_a",
                "Pioneer RekordBox DVS Control Vinyl, side A",
                1000,
                SWITCH_POLARITY,
                20,
                0x78370,
                0x7933a,
                635_000,
                614_000,
                THRESHOLD,
            ),
            Format::PioneerB => d(
                "pioneer_b",
                "Pioneer RekordBox DVS Control Vinyl, side B",
                1000,
                SWITCH_POLARITY,
                20,
                0xf7012,
                0x2ef1c,
                918_500,
                913_000,
                THRESHOLD,
            ),
            // xwax leaves the threshold of the two djay records at zero.
            Format::AlgoriddimA => d(
                "algoriddim_a",
                "Algoriddim djay PRO AI 12\", side A",
                1000,
                0,
                20,
                0x1ba77,
                0x1a0f1b,
                600_000,
                590_000,
                0,
            ),
            Format::AlgoriddimB => d(
                "algoriddim_b",
                "Algoriddim djay PRO AI 12\", side B",
                1000,
                0,
                20,
                0xe4606,
                0x1f1e7b,
                900_000,
                890_000,
                0,
            ),
        }
    }

    /// The name Mixxx and xwax use for this format, such as `serato_2a`.
    pub fn name(self) -> &'static str {
        self.def().name
    }

    /// A human-readable name, such as "Serato 2nd Ed., side A".
    pub fn description(self) -> &'static str {
        self.def().description
    }

    /// Looks a format up by its Mixxx/xwax name.
    pub fn from_name(name: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.name() == name)
    }

    /// Carrier frequency in Hz at the reference speed; also the number of
    /// positions per second.
    pub fn resolution(self) -> u32 {
        self.def().resolution
    }

    /// Length of the timecode in cycles.
    pub fn length(self) -> u32 {
        self.def().length
    }

    /// The last position, in cycles, before the timecode runs into the label.
    pub fn safe(self) -> u32 {
        self.def().safe
    }

    /// Whether this is a Traktor Scratch MK2 timecode.
    pub fn is_traktor_mk2(self) -> bool {
        self.def().flags & TRAKTOR_MK2 != 0
    }
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.description())
    }
}
