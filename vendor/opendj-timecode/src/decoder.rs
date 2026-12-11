//! The decoder: turns a stereo timecode signal into speed and position
//! (xwax's `timecoder.c` and Mixxx's `timecoder_mk2.c`).
//!
//! Per sample it high-passes out rumble, takes the derivative of both
//! channels and smooths it, measures how far the carrier's phase turned since
//! the last sample (which gives speed and direction through the speed
//! filter), and on each zero crossing of the secondary channel reads one bit
//! off the primary channel's peak. Once enough bits in a row agree with the
//! shift register, the last `bits` of them look up an absolute position.
//!
//! Nothing here allocates once the decoder is made, so [`Decoder::submit_f32`]
//! can run in the audio callback.

use std::f64::consts::PI;
use std::sync::Arc;

use crate::filters::{savgol_window_size, Differentiator, Ewma, Ring, Rms, Rumble, SavGol};
use crate::format::{Definition, SWITCH_PHASE, SWITCH_POLARITY, SWITCH_PRIMARY, TRAKTOR_MK2};
use crate::lut::{fwd, rev, Lookup};
use crate::pitch::{AlphaBeta, Kalman, KalmanCoeffs};

/// Time constant of the filter that follows each channel's zero level.
const ZERO_RC: f64 = 0.001;
/// Wave cycles the reference level averages its peaks over.
const REF_PEAKS_AVG: i32 = 48;
/// Bits that must agree with the shift register before a position counts.
/// Too few, and the deck jumps around while scratching.
const VALID_BITS: u32 = 24;
/// Polynomial order of the Savitzky-Golay filter on the derivative.
const SAVGOL_ORDER: usize = 3;
/// The Savitzky-Golay window still passes the carrier at this many times the
/// reference speed.
const SAVGOL_PASSBAND_PITCH: f64 = 4.0;
/// Below this level (dB full scale) the signal is taken as noise.
const NOISE_DB: f64 = -45.0;

/// The record's speed setting on the turntable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RecordSpeed {
    /// 33⅓ rpm, the reference speed.
    #[default]
    Rpm33,
    /// 45 rpm.
    Rpm45,
}

impl RecordSpeed {
    /// Speed relative to 33⅓ rpm, as xwax and Mixxx take it.
    pub fn factor(self) -> f64 {
        match self {
            RecordSpeed::Rpm33 => 1.0,
            RecordSpeed::Rpm45 => 1.35,
        }
    }
}

/// Which speed estimator the decoder uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpeedFilter {
    /// Mixxx 2.5.3's two-mode Kalman filter: steady while playing, quick
    /// while scratching.
    #[default]
    Kalman,
    /// xwax's original alpha-beta filter.
    AlphaBeta,
}

/// How the decoder is set up for one deck.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub sample_rate: u32,
    pub speed: RecordSpeed,
    /// Whether the input is at phono level (straight from a turntable, about
    /// 36 dB quieter) rather than line level (a CDJ, or a preamp).
    pub phono: bool,
    pub filter: SpeedFilter,
}

impl Settings {
    pub fn new(sample_rate: u32) -> Settings {
        Settings {
            sample_rate,
            speed: RecordSpeed::Rpm33,
            phono: false,
            filter: SpeedFilter::Kalman,
        }
    }
}

/// A position read off the record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    /// Milliseconds from the start of the timecode, at the reference speed.
    pub ms: i32,
    /// Seconds since this position was read (it is read once per cycle).
    pub age: f64,
}

/// Per-channel state.
#[derive(Clone, Debug)]
struct Channel {
    /// The wave is in the positive half of its cycle.
    positive: bool,
    /// The wave changed half this sample.
    swapped: bool,
    zero: i32,
    crossing_ticker: u32,
    rms: i32,
    rms_deriv: i32,
    deriv: i32,
    deriv_decoder: i32,
    delayline: Ring,
    delayline_deriv: Ring,
    ewma: Ewma,
    differentiator: Differentiator,
    rms_filter: Rms,
    rms_deriv_filter: Rms,
    savgol: SavGol,
    rumble: Rumble,
}

impl Channel {
    fn new(def: &Definition, speed: f64, sample_rate: u32) -> Channel {
        // Smooth the derivative as much as possible while still passing the
        // carrier at SAVGOL_PASSBAND_PITCH times the reference speed.
        let carrier = def.resolution as f64 * speed / sample_rate as f64;
        let window = savgol_window_size(SAVGOL_ORDER, SAVGOL_PASSBAND_PITCH * carrier);
        Channel {
            positive: false,
            swapped: false,
            zero: 0,
            crossing_ticker: 0,
            rms: i32::MAX / 2,
            rms_deriv: 0,
            deriv: i32::MAX / 2,
            deriv_decoder: 0,
            delayline: Ring::new(5),
            delayline_deriv: Ring::new(5),
            ewma: Ewma::adaptive(5e-2, def.resolution as f64, sample_rate as f64),
            differentiator: Differentiator::default(),
            rms_filter: Rms::new(1e-3),
            rms_deriv_filter: Rms::new(1e-3),
            savgol: SavGol::new(window, SAVGOL_ORDER),
            rumble: Rumble::new(sample_rate, 50.0 * (def.resolution as f64 / 1000.0)),
        }
    }

    /// Notes when the wave crosses its zero level (with hysteresis) and
    /// follows that level.
    #[inline]
    fn detect_zero_crossing(&mut self, v: i32, alpha: f64, threshold: i32) {
        self.crossing_ticker = self.crossing_ticker.wrapping_add(1);
        self.swapped = false;
        let (v64, zero, th) = (v as i64, self.zero as i64, threshold as i64);
        if v64 > zero + th && !self.positive {
            self.swapped = true;
            self.positive = true;
            self.crossing_ticker = 0;
        } else if v64 < zero - th && self.positive {
            self.swapped = true;
            self.positive = false;
            self.crossing_ticker = 0;
        }
        self.zero = (self.zero as f64 + alpha * (v64 - zero) as f64) as i32;
    }
}

/// One of Traktor MK2's two bit streams (the carrier's upper and lower
/// halves carry one each).
#[derive(Clone, Debug)]
struct Mk2Subcode {
    bitstream: u128,
    timecode: u128,
    bit: bool,
    valid_counter: u32,
    avg_reading: i32,
    avg_slope: i32,
    recent_bit_flip: bool,
    readings: Ring,
    ewma_reading: Ewma,
    ewma_slope: Ewma,
}

impl Mk2Subcode {
    fn new() -> Mk2Subcode {
        Mk2Subcode {
            bitstream: 0,
            timecode: 0,
            bit: false,
            valid_counter: 0,
            avg_reading: i32::MAX / 2,
            avg_slope: i32::MAX / 2,
            recent_bit_flip: false,
            readings: Ring::new(3),
            ewma_reading: Ewma::new(0.01),
            ewma_slope: Ewma::new(0.01),
        }
    }

    /// A bit flips when the offset jumps up (a one) or down (a zero) by more
    /// than a share of the signal level over the last two crossings.
    fn detect_bit_flip(&mut self, slope: [i32; 2], rms: i32, forwards: bool, mut one: bool) {
        if self.recent_bit_flip {
            self.recent_bit_flip = false;
            return;
        }
        let threshold = if forwards {
            rms as f64 / 1.5
        } else {
            one = !one;
            rms as f64 / 1.75
        };
        let (s0, s1) = (slope[0] as f64, slope[1] as f64);
        if self.bit == !one && s0 > threshold && s1 > threshold {
            self.bit = one;
            self.recent_bit_flip = true;
        } else if self.bit == one && s0 < -threshold && s1 < -threshold {
            self.bit = !one;
            self.recent_bit_flip = true;
        }
    }

    /// Steps the register and checks the bit stream still agrees with it.
    fn lfsr_verify(&mut self, def: &Definition, forwards: bool) -> bool {
        let bit = self.bit as u128;
        if forwards {
            self.timecode = fwd(self.timecode, def);
            self.bitstream = (self.bitstream >> 1).wrapping_add(bit << (def.bits - 1));
        } else {
            let mask = (1u128 << def.bits) - 1;
            self.timecode = rev(self.timecode, def);
            self.bitstream = ((self.bitstream << 1) & mask).wrapping_add(bit);
        }
        self.timecode == self.bitstream
    }

    fn process(
        &mut self,
        reading: i32,
        def: &Definition,
        rms: i32,
        forwards: bool,
        positive: bool,
    ) {
        self.readings.push(reading);
        self.avg_reading = self.ewma_reading.process(reading);
        let slope0 = reading.wrapping_sub(self.readings.at(1));
        let slope1 = reading.wrapping_sub(self.readings.at(2));
        self.avg_slope = self.ewma_slope.process(slope0.wrapping_abs());
        self.detect_bit_flip([slope0, slope1], rms, forwards, !positive);
        if self.lfsr_verify(def, forwards) {
            self.valid_counter = self.valid_counter.wrapping_add(1);
        } else {
            self.timecode = self.bitstream;
            self.valid_counter = 0;
        }
    }
}

#[derive(Clone, Debug)]
struct Mk2 {
    upper: Mk2Subcode,
    lower: Mk2Subcode,
    bitstream: u128,
    timecode: u128,
}

#[derive(Clone, Copy, Debug)]
enum Filter {
    AlphaBeta(AlphaBeta),
    Kalman(Kalman),
}

/// Decodes one deck's timecode signal.
#[derive(Clone)]
pub struct Decoder {
    lookup: Arc<Lookup>,
    def: Definition,
    speed: f64,
    dt: f64,
    zero_alpha: f64,
    threshold: i32,

    primary: Channel,
    secondary: Channel,

    /// Phase turned since the last sample, in radians.
    dphi: f64,
    /// Carrier frequency, in Hz.
    freq: f64,
    /// Speed relative to the timecode's resolution (before the record speed).
    pitch: f64,
    forwards: bool,
    filter: Filter,

    ref_level: i32,
    bitstream: u128,
    timecode: u128,
    valid_counter: u32,
    /// Samples since a bit was read.
    timecode_ticker: u32,
    db: f64,

    mk2: Option<Box<Mk2>>,
}

impl Decoder {
    /// A decoder for the format of `lookup`. Making one allocates; do it away
    /// from the audio thread.
    pub fn new(lookup: Arc<Lookup>, settings: Settings) -> Decoder {
        let def = lookup.format().def();
        let speed = settings.speed.factor();
        let sample_rate = settings.sample_rate;
        let dt = 1.0 / sample_rate as f64;
        let mk2 = def.flags & TRAKTOR_MK2 != 0;
        let mut threshold = def.threshold;
        if settings.phono {
            threshold >>= 5; // about -36 dB
        }
        let filter = match settings.filter {
            SpeedFilter::AlphaBeta => Filter::AlphaBeta(AlphaBeta::new(dt)),
            SpeedFilter::Kalman if mk2 => Filter::Kalman(Kalman::new(
                dt,
                KalmanCoeffs { q: 1e-16, r: 1e-2 },
                KalmanCoeffs { q: 0.0135, r: 8e-6 },
                15.0,
            )),
            SpeedFilter::Kalman => Filter::Kalman(Kalman::new(
                dt,
                KalmanCoeffs { q: 1e-16, r: 1e-2 },
                KalmanCoeffs { q: 0.0235, r: 1e-5 },
                5.0,
            )),
        };
        Decoder {
            primary: Channel::new(&def, speed, sample_rate),
            secondary: Channel::new(&def, speed, sample_rate),
            lookup,
            def,
            speed,
            dt,
            zero_alpha: dt / (ZERO_RC + dt),
            threshold,
            dphi: 0.0,
            freq: 0.0,
            pitch: 0.0,
            forwards: true,
            filter,
            ref_level: i32::MAX,
            bitstream: 0,
            timecode: 0,
            valid_counter: 0,
            timecode_ticker: 0,
            db: f64::NEG_INFINITY,
            mk2: mk2.then(|| {
                Box::new(Mk2 {
                    upper: Mk2Subcode::new(),
                    lower: Mk2Subcode::new(),
                    bitstream: 0,
                    timecode: 0,
                })
            }),
        }
    }

    /// The lookup table this decoder reads positions from.
    pub fn lookup(&self) -> &Arc<Lookup> {
        &self.lookup
    }

    /// Decodes interleaved stereo frames of 16-bit samples.
    pub fn submit_i16(&mut self, pcm: &[i16]) {
        for frame in pcm.as_chunks::<2>().0 {
            self.process_frame((frame[0] as i32) << 16, (frame[1] as i32) << 16);
        }
    }

    /// Decodes interleaved stereo frames of float samples (full scale ±1.0).
    pub fn submit_f32(&mut self, pcm: &[f32]) {
        for frame in pcm.as_chunks::<2>().0 {
            self.process_frame(to_i32(frame[0]), to_i32(frame[1]));
        }
    }

    /// Decodes one frame from separate left and right channels.
    #[inline]
    pub fn submit_frame(&mut self, left: f32, right: f32) {
        self.process_frame(to_i32(left), to_i32(right));
    }

    /// Speed relative to normal playback at the record speed; negative when
    /// the record turns backwards.
    pub fn pitch(&self) -> f64 {
        self.pitch / self.speed
    }

    /// Whether the record last turned forwards.
    pub fn forwards(&self) -> bool {
        self.forwards
    }

    /// Level of the secondary channel in dB full scale, for calibration and
    /// to tell when the needle is lifted.
    pub fn level_db(&self) -> f64 {
        self.db
    }

    /// Whether the speed filter is in its quick (scratching) mode.
    pub fn scratching(&self) -> bool {
        match self.filter {
            Filter::Kalman(k) => k.scratching(),
            Filter::AlphaBeta(_) => false,
        }
    }

    /// The last position worth trusting before the label, in milliseconds.
    pub fn safe_ms(&self) -> i32 {
        self.cycles_to_ms(self.def.safe)
    }

    /// The last position read, if enough bits in a row have checked out.
    pub fn position(&self) -> Option<Position> {
        if self.valid_counter <= VALID_BITS {
            return None;
        }
        let bits = match &self.mk2 {
            Some(mk2) => mk2.bitstream,
            None => self.bitstream,
        };
        let cycles = self.lookup.lookup(bits)?;
        Some(Position {
            ms: self.cycles_to_ms(cycles),
            age: self.timecode_ticker as f64 * self.dt,
        })
    }

    fn cycles_to_ms(&self, cycles: u32) -> i32 {
        (cycles as f64 * (1000.0 / (self.def.resolution as f64 * self.speed))) as i32
    }

    #[inline]
    fn process_frame(&mut self, left: i32, right: i32) {
        let (primary, secondary) = if self.def.flags & SWITCH_PRIMARY != 0 {
            (left, right)
        } else {
            (right, left)
        };
        self.process_carrier(primary, secondary);
        self.process_sample(primary, secondary);
    }

    /// Delay lines, rumble filter, smoothed derivative and levels.
    #[inline]
    fn process_carrier(&mut self, primary: i32, secondary: i32) {
        for (ch, x) in [
            (&mut self.primary, primary),
            (&mut self.secondary, secondary),
        ] {
            ch.delayline.push(x);
            let x = ch.rumble.process(x);
            let d = ch.differentiator.process(x);
            let d = ch.ewma.process(d);
            ch.deriv_decoder = d;
            ch.deriv = ch.savgol.process(d);
            ch.rms = ch.rms_filter.process(x);
            ch.rms_deriv = ch.rms_deriv_filter.process(ch.deriv);
        }
        self.db = 20.0 * (self.secondary.rms as f64 / i32::MAX as f64).log10();
        self.primary.delayline_deriv.push(self.primary.deriv);
        self.secondary.delayline_deriv.push(self.secondary.deriv);
    }

    #[inline]
    fn process_sample(&mut self, primary: i32, secondary: i32) {
        let flags = self.def.flags;
        let mk2 = flags & TRAKTOR_MK2 != 0;
        let (pv, sv) = if mk2 {
            (self.primary.deriv_decoder, self.secondary.deriv_decoder)
        } else {
            (primary, secondary)
        };
        self.primary
            .detect_zero_crossing(pv, self.zero_alpha, self.threshold);
        self.secondary
            .detect_zero_crossing(sv, self.zero_alpha, self.threshold);

        if self.db > NOISE_DB {
            self.dphi = phase_difference(
                self.primary.delayline_deriv.at(0),
                self.secondary.delayline_deriv.at(0),
                self.primary.delayline_deriv.at(1),
                self.secondary.delayline_deriv.at(1),
            );
            let ddphi = match &mut self.filter {
                Filter::AlphaBeta(f) => {
                    f.observe(self.dphi);
                    f.v
                }
                Filter::Kalman(f) => {
                    f.update(self.dphi);
                    f.xk[1]
                }
            };
            self.freq = ddphi / (2.0 * PI);
            self.pitch = self.freq / self.def.resolution as f64;
        } else {
            self.freq = 0.0;
            self.pitch = 0.0;
        }

        let mut forwards = self.forwards;
        if self.freq > 0.0 {
            forwards = true;
        } else if self.freq < 0.0 {
            forwards = false;
        }
        if flags & SWITCH_PHASE != 0 {
            self.pitch = -self.pitch;
            self.freq = -self.freq;
            forwards = !forwards;
        }
        self.forwards = forwards;

        // The polarity switch only holds while playing forwards.
        let switch_polarity = flags & SWITCH_POLARITY != 0 && self.forwards;

        if mk2 {
            if self.secondary.swapped {
                let reading = self.secondary.delayline.at(2);
                self.mk2_process_timecode(reading);
            }
        } else if self.secondary.swapped && self.primary.positive == !switch_polarity {
            // Halved to avoid clipping.
            let m = (primary / 2)
                .wrapping_sub(self.primary.zero / 2)
                .wrapping_abs();
            self.process_bitstream(m);
        }

        self.timecode_ticker = self.timecode_ticker.wrapping_add(1);
    }

    /// Reads one bit from the primary channel's peak and checks it against
    /// the shift register.
    fn process_bitstream(&mut self, m: i32) {
        let b = (m > self.ref_level) as u128;
        let def = &self.def;
        // The bit stream is kept in the order the bits lie on the record,
        // whichever way it turns.
        if self.forwards {
            self.timecode = fwd(self.timecode, def);
            self.bitstream = (self.bitstream >> 1) + (b << (def.bits - 1));
        } else {
            let mask = (1u128 << def.bits) - 1;
            self.timecode = rev(self.timecode, def);
            self.bitstream = ((self.bitstream << 1) & mask) + b;
        }
        if self.timecode == self.bitstream {
            self.valid_counter = self.valid_counter.wrapping_add(1);
        } else {
            self.timecode = self.bitstream;
            self.valid_counter = 0;
        }
        self.timecode_ticker = 0;
        // Follow the level of the peaks.
        self.ref_level -= self.ref_level / REF_PEAKS_AVG;
        self.ref_level += m / REF_PEAKS_AVG;
    }

    fn mk2_process_timecode(&mut self, reading: i32) {
        let Some(mk2) = self.mk2.as_deref_mut() else {
            return;
        };
        let positive = self.secondary.positive;
        let sub = if positive {
            &mut mk2.upper
        } else {
            &mut mk2.lower
        };
        sub.process(
            reading,
            &self.def,
            self.secondary.rms,
            self.forwards,
            positive,
        );

        let best = if mk2.lower.valid_counter > mk2.upper.valid_counter {
            &mk2.lower
        } else {
            &mk2.upper
        };
        mk2.bitstream = best.bitstream;
        mk2.timecode = best.timecode;
        if mk2.timecode == mk2.bitstream {
            self.valid_counter = self.valid_counter.wrapping_add(1);
        } else {
            self.timecode = self.bitstream;
            self.valid_counter = 0;
        }
        self.timecode_ticker = 0;
        self.ref_level -= self.ref_level / REF_PEAKS_AVG;
        self.ref_level += self.secondary.rms_deriv.wrapping_abs() / REF_PEAKS_AVG;
    }
}

/// Full-scale float to the 32-bit range xwax works in (16-bit samples
/// shifted up by 16 bits land on the same values).
#[inline]
fn to_i32(x: f32) -> i32 {
    (x as f64 * 2_147_483_648.0).clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

/// Phase turned between two samples of the (derivative) carrier, taking the
/// primary and secondary channels as the real and imaginary parts.
#[inline]
fn phase_difference(cos0: i32, sin0: i32, cos1: i32, sin1: i32) -> f64 {
    // z0 * conj(z1) in 64-bit fixed point, as Mixxx's complex.h does.
    let (re0, im0) = (cos0 as i64, sin0 as i64);
    let (re1, im1) = (cos1 as i64, sin1.wrapping_neg() as i64);
    let re = re0.wrapping_mul(re1).wrapping_sub(im0.wrapping_mul(im1));
    let im = re0.wrapping_mul(im1).wrapping_add(re1.wrapping_mul(im0));
    (im as f64).atan2(re as f64)
}
