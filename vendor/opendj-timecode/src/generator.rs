//! Synthetic timecode, for tests and for checking a setup without a record.
//!
//! The signal follows what the decoder reads: a quadrature carrier at the
//! format's resolution, with the primary channel's peak loud for a one and
//! quiet for a zero. Real records differ in level and shape, so this is a
//! test signal, not a replica. Traktor MK2's offset modulation isn't
//! generated.

use std::f64::consts::TAU;
use std::sync::Arc;

use crate::format::{Definition, SWITCH_PHASE, SWITCH_POLARITY, SWITCH_PRIMARY};
use crate::lut::Lookup;

/// Renders a timecode signal at a speed you set as you go.
pub struct Generator {
    lookup: Arc<Lookup>,
    def: Definition,
    sample_rate: f64,
    /// Position in carrier cycles.
    cycles: f64,
    /// Peak level of the carrier, full scale 1.0.
    pub level: f32,
    /// Level of a zero bit's peak relative to a one's.
    pub zero_ratio: f32,
    /// Level of white noise added, full scale 1.0.
    pub noise: f32,
    rng: u64,
}

impl Generator {
    /// A generator for the format of `lookup`, starting at its beginning.
    ///
    /// # Panics
    /// For Traktor MK2, which this doesn't generate.
    pub fn new(lookup: Arc<Lookup>, sample_rate: u32) -> Generator {
        let format = lookup.format();
        assert!(
            !format.is_traktor_mk2(),
            "Traktor MK2 timecode isn't generated"
        );
        Generator {
            def: format.def(),
            lookup,
            sample_rate: sample_rate as f64,
            cycles: 0.0,
            level: 0.5,
            zero_ratio: 0.6,
            noise: 0.0,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }

    /// Where the needle is, in milliseconds at the reference speed.
    pub fn position_ms(&self) -> f64 {
        self.cycles * 1000.0 / self.def.resolution as f64
    }

    /// Drops the needle at a position in milliseconds.
    pub fn set_position_ms(&mut self, ms: f64) {
        self.cycles = ms * self.def.resolution as f64 / 1000.0;
    }

    /// Renders interleaved stereo frames at `speed` times the reference
    /// speed (negative plays backwards).
    pub fn render(&mut self, speed: f64, out: &mut [f32]) {
        let step = speed * self.def.resolution as f64 / self.sample_rate;
        for frame in out.as_chunks_mut::<2>().0 {
            self.cycles += step;
            let (primary, secondary) = self.sample();
            let (l, r) = if self.def.flags & SWITCH_PRIMARY != 0 {
                (primary, secondary)
            } else {
                (secondary, primary)
            };
            frame[0] = l + self.next_noise();
            frame[1] = r + self.next_noise();
        }
    }

    /// Renders 16-bit frames, for feeding other decoders.
    pub fn render_i16(&mut self, speed: f64, out: &mut [i16]) {
        let mut buf = vec![0.0f32; out.len()];
        self.render(speed, &mut buf);
        for (o, x) in out.iter_mut().zip(buf) {
            *o = (x * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
        }
    }

    fn sample(&self) -> (f32, f32) {
        let phase = self.cycles.rem_euclid(1.0) * TAU;
        // Forwards, the primary leads the secondary by a quarter cycle (or
        // trails it, for formats that switch phase).
        let primary = phase.cos();
        let mut secondary = phase.sin();
        if self.def.flags & SWITCH_PHASE != 0 {
            secondary = -secondary;
        }
        // The bit of cycle n sits on the primary's peak at the start of the
        // cycle (or halfway through, for formats that read bits on the
        // negative half), and the cycle keeps that level from one zero
        // crossing of the primary to the one a cycle later, so reading
        // backwards finds the same bits.
        let shift = if self.def.flags & SWITCH_POLARITY != 0 {
            0.5
        } else {
            0.0
        };
        let n = (self.cycles - shift + 0.25).floor() as i64;
        let level = if self.bit(n) {
            1.0
        } else {
            self.zero_ratio as f64
        };
        (
            (primary * level) as f32 * self.level,
            secondary as f32 * self.level,
        )
    }

    /// The bit at cycle `n`: the newest bit of the register at that
    /// position.
    fn bit(&self, n: i64) -> bool {
        if n < 0 || n >= self.def.length as i64 {
            return true;
        }
        (self.lookup.at(n as u32) >> (self.def.bits - 1)) & 1 == 1
    }

    fn next_noise(&mut self) -> f32 {
        if self.noise == 0.0 {
            return 0.0;
        }
        // xorshift64*, so test signals are the same on every run.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let r = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((r >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * self.noise
    }
}
