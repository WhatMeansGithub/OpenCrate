//! Channel EQs modelled on real DJ mixers, so a set prepared in OpenCrate
//! sounds like it will on the mixer in the booth.
//!
//! A model combines two kinds of band:
//! - **Isolator bands** ("full kill"): the signal is split by crossover
//!   filters into lows / mids / highs, each with its own gain. The split
//!   sums back to the original (all-pass), so at 0 dB nothing changes.
//! - **EQ bands**: shelving or bell filters with a finite cut (e.g. -26 dB).
//!
//! The figures come from the manufacturers' manuals and spec sheets where
//! they publish them; `MixerModel::note` says what is approximate.
//!
//! Everything here runs on the audio thread: fixed-size arrays, no
//! allocation.

use std::f64::consts::PI;

/// How a band acts on the signal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BandKind {
    /// Below / between / above the model's crossover points.
    SplitLow,
    SplitMid,
    SplitHigh,
    /// Shelving filter turning at `hz`.
    LowShelf {
        hz: f64,
    },
    HighShelf {
        hz: f64,
    },
    /// Bell around `hz`.
    Peak {
        hz: f64,
        q: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandSpec {
    pub label: &'static str,
    pub kind: BandKind,
    /// Deepest cut in dB; `None` = full kill (-∞).
    pub cut_db: Option<f64>,
    pub boost_db: f64,
}

/// Crossover points for the isolator bands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Split {
    pub low_hz: f64,
    pub high_hz: f64,
    /// Filter order: 2 = 12 dB/oct, 3 = 18 dB/oct, 4 = 24 dB/oct.
    pub order: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixerModel {
    pub id: &'static str,
    pub name: &'static str,
    /// Where the figures come from.
    pub note: &'static str,
    pub split: Option<Split>,
    /// Top (highs) to bottom (lows), as the knobs sit on the mixer.
    pub bands: &'static [BandSpec],
}

/// Most bands a model has.
pub const MAX_BANDS: usize = 4;

const fn band(label: &'static str, kind: BandKind, cut_db: Option<f64>, boost_db: f64) -> BandSpec {
    BandSpec {
        label,
        kind,
        cut_db,
        boost_db,
    }
}

const PIONEER_3_BAND: &[BandSpec] = &[
    band("HI", BandKind::HighShelf { hz: 13_000.0 }, Some(-26.0), 6.0),
    band(
        "MID",
        BandKind::Peak {
            hz: 1_000.0,
            q: 0.7,
        },
        Some(-26.0),
        6.0,
    ),
    band("LOW", BandKind::LowShelf { hz: 70.0 }, Some(-26.0), 6.0),
];

pub const MODELS: &[MixerModel] = &[
    MixerModel {
        id: "djm-900nxs2",
        name: "Pioneer DJM-900NXS2",
        note: "3-band EQ, -26 to +6 dB. Pioneer doesn't publish the curves; turning points 70 Hz / 1 kHz / 13 kHz from the DJM-900 manual (approximate).",
        split: None,
        bands: PIONEER_3_BAND,
    },
    MixerModel {
        id: "djm-a9",
        name: "Pioneer DJM-A9",
        note: "3-band EQ, -26 to +6 dB, the same published figures as the DJM-900NXS2 (curves approximate).",
        split: None,
        bands: PIONEER_3_BAND,
    },
    MixerModel {
        id: "djm-v10",
        name: "Pioneer DJM-V10",
        note: "4-band EQ: HI/LOW full kill at 2 kHz / 200 Hz, HI MID / LOW MID -26 dB at 1.2 kHz / 400 Hz (service manual). Slopes approximate.",
        split: Some(Split {
            low_hz: 200.0,
            high_hz: 2_000.0,
            order: 2,
        }),
        bands: &[
            band("HI", BandKind::SplitHigh, None, 6.0),
            band(
                "HI MID",
                BandKind::Peak {
                    hz: 1_200.0,
                    q: 0.8,
                },
                Some(-26.0),
                6.0,
            ),
            band(
                "LOW MID",
                BandKind::Peak { hz: 400.0, q: 0.8 },
                Some(-26.0),
                6.0,
            ),
            band("LOW", BandKind::SplitLow, None, 6.0),
        ],
    },
    MixerModel {
        id: "euphonia",
        name: "AlphaTheta Euphonia (isolator)",
        note: "3-band full-kill isolator, crossovers 250 Hz / 3.5 kHz at 18 dB/oct, +6 dB boost (spec sheet).",
        split: Some(Split {
            low_hz: 250.0,
            high_hz: 3_500.0,
            order: 3,
        }),
        bands: &[
            band("HI", BandKind::SplitHigh, None, 6.0),
            band("MID", BandKind::SplitMid, None, 6.0),
            band("LOW", BandKind::SplitLow, None, 6.0),
        ],
    },
    MixerModel {
        id: "xone-92",
        name: "Allen & Heath Xone:92",
        note: "4-band EQ: HI/LO total kill above 2.5 kHz / below 250 Hz at 12 dB/oct, mids -30 dB at 2 kHz / 350 Hz, +6 dB boost (user guide).",
        split: Some(Split {
            low_hz: 250.0,
            high_hz: 2_500.0,
            order: 2,
        }),
        bands: &[
            band("HI", BandKind::SplitHigh, None, 6.0),
            band(
                "MID 1",
                BandKind::Peak {
                    hz: 2_000.0,
                    q: 0.7,
                },
                Some(-30.0),
                6.0,
            ),
            band(
                "MID 2",
                BandKind::Peak { hz: 350.0, q: 0.7 },
                Some(-30.0),
                6.0,
            ),
            band("LO", BandKind::SplitLow, None, 6.0),
        ],
    },
    MixerModel {
        id: "xone-96",
        name: "Allen & Heath Xone:96",
        note: "4-band EQ: HI/LO full kill at 3 kHz / 180 Hz (+6 dB), HI MID / LO MID +10/-27 dB at 1.1 kHz / 350 Hz (user guide). Slopes approximate.",
        split: Some(Split {
            low_hz: 180.0,
            high_hz: 3_000.0,
            order: 2,
        }),
        bands: &[
            band("HI", BandKind::SplitHigh, None, 6.0),
            band(
                "HI MID",
                BandKind::Peak {
                    hz: 1_100.0,
                    q: 0.7,
                },
                Some(-27.0),
                10.0,
            ),
            band(
                "LO MID",
                BandKind::Peak { hz: 350.0, q: 0.7 },
                Some(-27.0),
                10.0,
            ),
            band("LO", BandKind::SplitLow, None, 6.0),
        ],
    },
];

/// The model OpenCrate starts with.
pub const DEFAULT_MODEL: &str = "djm-900nxs2";

pub fn model(id: &str) -> Option<&'static MixerModel> {
    MODELS.iter().find(|m| m.id == id)
}

impl BandSpec {
    /// Gain in dB for a knob position (-1 = fully left, 0 = centre, 1 =
    /// fully right); `None` = silent (killed).
    pub fn knob_db(&self, knob: f64) -> Option<f64> {
        let knob = knob.clamp(-1.0, 1.0);
        if knob >= 0.0 {
            return Some(knob * self.boost_db);
        }
        match self.cut_db {
            Some(cut) => Some(-knob * cut),
            // Full kill: an audio taper that reaches silence at the end.
            None if knob <= -0.999 => None,
            None => Some(40.0 * (1.0 + knob).log10()),
        }
    }

    fn knob_gain(&self, knob: f64) -> f64 {
        self.knob_db(knob).map_or(0.0, |db| 10f64.powf(db / 20.0))
    }
}

/// A two-pole IIR filter (transposed direct form II), stereo.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    state: [[f64; 2]; 2],
}

impl Biquad {
    fn identity() -> Self {
        Biquad {
            b: [1.0, 0.0, 0.0],
            ..Default::default()
        }
    }

    /// Set coefficients (RBJ audio EQ cookbook form), keeping the state so
    /// changes don't click.
    fn set(&mut self, b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) {
        self.b = [b0 / a0, b1 / a0, b2 / a0];
        self.a = [a1 / a0, a2 / a0];
    }

    fn lowpass1(&mut self, hz: f64, rate: f64) {
        let k = (PI * hz / rate).tan();
        self.set(k, k, 0.0, k + 1.0, k - 1.0, 0.0);
    }
    fn highpass1(&mut self, hz: f64, rate: f64) {
        let k = (PI * hz / rate).tan();
        self.set(1.0, -1.0, 0.0, k + 1.0, k - 1.0, 0.0);
    }
    fn lowpass2(&mut self, hz: f64, q: f64, rate: f64) {
        let (cos, alpha) = Self::cos_alpha(hz, q, rate);
        self.set(
            (1.0 - cos) / 2.0,
            1.0 - cos,
            (1.0 - cos) / 2.0,
            1.0 + alpha,
            -2.0 * cos,
            1.0 - alpha,
        );
    }
    fn highpass2(&mut self, hz: f64, q: f64, rate: f64) {
        let (cos, alpha) = Self::cos_alpha(hz, q, rate);
        self.set(
            (1.0 + cos) / 2.0,
            -(1.0 + cos),
            (1.0 + cos) / 2.0,
            1.0 + alpha,
            -2.0 * cos,
            1.0 - alpha,
        );
    }
    fn peak(&mut self, hz: f64, q: f64, db: f64, rate: f64) {
        let a = 10f64.powf(db / 40.0);
        let (cos, alpha) = Self::cos_alpha(hz, q, rate);
        self.set(
            1.0 + alpha * a,
            -2.0 * cos,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos,
            1.0 - alpha / a,
        );
    }
    fn shelf(&mut self, hz: f64, db: f64, high: bool, rate: f64) {
        let a = 10f64.powf(db / 40.0);
        // Shelf slope S = 1 (the steepest without overshoot).
        let (cos, _) = Self::cos_alpha(hz, 1.0, rate);
        let w = 2.0 * PI * hz / rate;
        let alpha = w.sin() / 2.0 * 2f64.sqrt();
        let sq = 2.0 * a.sqrt() * alpha;
        let s = if high { -1.0 } else { 1.0 };
        self.set(
            a * ((a + 1.0) - s * (a - 1.0) * cos + sq),
            s * 2.0 * a * ((a - 1.0) - s * (a + 1.0) * cos),
            a * ((a + 1.0) - s * (a - 1.0) * cos - sq),
            (a + 1.0) + s * (a - 1.0) * cos + sq,
            -s * 2.0 * ((a - 1.0) + s * (a + 1.0) * cos),
            (a + 1.0) + s * (a - 1.0) * cos - sq,
        );
    }
    fn cos_alpha(hz: f64, q: f64, rate: f64) -> (f64, f64) {
        let w = 2.0 * PI * hz.min(rate * 0.45) / rate;
        (w.cos(), w.sin() / (2.0 * q))
    }

    #[inline]
    fn run(&mut self, x: f64, ch: usize) -> f64 {
        let s = &mut self.state[ch];
        let y = self.b[0] * x + s[0];
        s[0] = self.b[1] * x - self.a[0] * y + s[1];
        s[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// A low- or high-pass of the model's order, as up to two biquads.
#[derive(Debug, Clone, Copy, Default)]
struct Pass {
    sections: [Biquad; 2],
    count: usize,
}

impl Pass {
    fn new(hz: f64, order: u8, high: bool, rate: f64) -> Self {
        let mut p = Pass {
            count: 2,
            ..Default::default()
        };
        let [a, b] = &mut p.sections;
        let q = std::f64::consts::FRAC_1_SQRT_2;
        match (order, high) {
            // Linkwitz-Riley 12 dB/oct: two first-order sections.
            (2, false) => (a.lowpass1(hz, rate), b.lowpass1(hz, rate)),
            (2, true) => (a.highpass1(hz, rate), b.highpass1(hz, rate)),
            // Butterworth 18 dB/oct: first order + second order (Q = 1).
            (3, false) => (a.lowpass1(hz, rate), b.lowpass2(hz, 1.0, rate)),
            (3, true) => (a.highpass1(hz, rate), b.highpass2(hz, 1.0, rate)),
            // Linkwitz-Riley 24 dB/oct: two Butterworth second-order sections.
            (_, false) => (a.lowpass2(hz, q, rate), b.lowpass2(hz, q, rate)),
            (_, true) => (a.highpass2(hz, q, rate), b.highpass2(hz, q, rate)),
        };
        p
    }

    #[inline]
    fn run(&mut self, mut x: f64, ch: usize) -> f64 {
        for s in &mut self.sections[..self.count] {
            x = s.run(x, ch);
        }
        x
    }
}

/// One crossover point: low and high outputs that sum to an all-pass.
#[derive(Debug, Clone, Copy, Default)]
struct Crossover {
    low: Pass,
    high: Pass,
    /// 12 dB/oct Linkwitz-Riley needs the high side inverted to sum flat.
    high_sign: f64,
}

impl Crossover {
    fn new(hz: f64, order: u8, rate: f64) -> Self {
        Crossover {
            low: Pass::new(hz, order, false, rate),
            high: Pass::new(hz, order, true, rate),
            high_sign: if order == 2 { -1.0 } else { 1.0 },
        }
    }
    #[inline]
    fn split(&mut self, x: f64, ch: usize) -> (f64, f64) {
        (self.low.run(x, ch), self.high_sign * self.high.run(x, ch))
    }
}

/// A deck's EQ: the current model, knob positions and filter state.
pub struct Eq {
    model: &'static MixerModel,
    rate: f64,
    /// Knob positions (-1..1) per band, as set by the user.
    knobs: [f64; MAX_BANDS],
    /// Isolator band gains (linear), smoothed towards the knobs.
    split_gain: [f64; 3],
    split_target: [f64; 3],
    /// dB of each EQ (shelf/bell) band, smoothed.
    filter_db: [f64; MAX_BANDS],
    filters: [Biquad; MAX_BANDS],
    /// lows | rest at `low_hz`, then mids | highs at `high_hz`, plus a
    /// copy of the second split for the lows so all bands stay in phase.
    xo: Option<[Crossover; 3]>,
    /// How much of the isolator is heard (0 = knobs centred, passed
    /// through). The crossovers keep levels but shift phases, which raises
    /// the peaks of loud tracks above full scale for no audible gain.
    xo_mix: f64,
}

impl Eq {
    pub fn new(model: &'static MixerModel, rate: f64) -> Self {
        let mut eq = Eq {
            model,
            rate,
            knobs: [0.0; MAX_BANDS],
            split_gain: [1.0; 3],
            split_target: [1.0; 3],
            filter_db: [0.0; MAX_BANDS],
            filters: [Biquad::identity(); MAX_BANDS],
            xo: None,
            xo_mix: 0.0,
        };
        eq.set_model(model);
        eq
    }

    /// Switch mixer model; knobs keep their positions.
    pub fn set_model(&mut self, model: &'static MixerModel) {
        self.model = model;
        self.xo = model.split.map(|s| {
            [
                Crossover::new(s.low_hz, s.order, self.rate),
                Crossover::new(s.high_hz, s.order, self.rate),
                Crossover::new(s.high_hz, s.order, self.rate),
            ]
        });
        self.filters = [Biquad::identity(); MAX_BANDS];
        self.filter_db = [f64::NAN; MAX_BANDS]; // recompute on the next block
        self.update_targets();
        self.split_gain = self.split_target;
        self.xo_mix = if self.split_flat() { 0.0 } else { 1.0 };
    }

    fn split_flat(&self) -> bool {
        self.split_gain == [1.0; 3] && self.split_target == [1.0; 3]
    }

    pub fn set_knob(&mut self, band: usize, knob: f64) {
        if band < MAX_BANDS {
            self.knobs[band] = knob.clamp(-1.0, 1.0);
            self.update_targets();
        }
    }

    pub fn reset(&mut self) {
        self.knobs = [0.0; MAX_BANDS];
        self.update_targets();
    }

    fn update_targets(&mut self) {
        self.split_target = [1.0; 3];
        for (spec, knob) in self.model.bands.iter().zip(self.knobs) {
            let slot = match spec.kind {
                BandKind::SplitLow => 0,
                BandKind::SplitMid => 1,
                BandKind::SplitHigh => 2,
                _ => continue,
            };
            self.split_target[slot] = spec.knob_gain(knob);
        }
    }

    /// Smooth the gains one step and refresh the shelf/bell coefficients.
    fn step_filters(&mut self) {
        for (i, spec) in self.model.bands.iter().enumerate() {
            let target = spec.knob_db(self.knobs[i]).unwrap_or(-60.0);
            let db = self.filter_db[i];
            let next = if db.is_nan() || (target - db).abs() < 0.05 {
                target
            } else {
                db + (target - db) * 0.35
            };
            if next == db {
                continue;
            }
            self.filter_db[i] = next;
            let rate = self.rate;
            match spec.kind {
                BandKind::LowShelf { hz } => self.filters[i].shelf(hz, next, false, rate),
                BandKind::HighShelf { hz } => self.filters[i].shelf(hz, next, true, rate),
                BandKind::Peak { hz, q } => self.filters[i].peak(hz, q, next, rate),
                _ => self.filters[i] = Biquad::identity(),
            }
        }
    }

    /// Process interleaved stereo in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        self.step_filters();
        let frames = (buf.len() / 2).max(1) as f64;
        let start = self.split_gain;
        let mut end = start;
        for (e, t) in end.iter_mut().zip(self.split_target) {
            *e += (t - *e) * 0.5;
            if (t - *e).abs() < 1e-4 {
                *e = t;
            }
        }
        let bands = self.model.bands.len();
        // Blend the isolator in or out over a few blocks (the filters keep
        // running either way, so there's nothing to start up).
        let wet_start = self.xo_mix;
        let wet_end = if self.split_flat() {
            (wet_start - 0.25).max(0.0)
        } else {
            (wet_start + 0.25).min(1.0)
        };
        self.xo_mix = wet_end;
        for (n, frame) in buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            // Gains glide across the block (no zipper noise).
            let t = n as f64 / frames;
            let g: [f64; 3] = std::array::from_fn(|k| start[k] + (end[k] - start[k]) * t);
            for (ch, sample) in frame.iter_mut().enumerate() {
                let mut x = *sample as f64;
                if let Some(xo) = &mut self.xo {
                    let (low, rest) = xo[0].split(x, ch);
                    let (mid, high) = xo[1].split(rest, ch);
                    let (l1, l2) = xo[2].split(low, ch);
                    let split = g[0] * (l1 + l2) + g[1] * mid + g[2] * high;
                    x += (wet_start + (wet_end - wet_start) * t) * (split - x);
                }
                for f in &mut self.filters[..bands] {
                    x = f.run(x, ch);
                }
                *sample = x as f32;
            }
        }
        self.split_gain = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 44_100.0;

    /// Level (RMS) of a sine at `hz` after the EQ, relative to before.
    fn response(eq: &mut Eq, hz: f64) -> f64 {
        let n = 44_100;
        let mut buf: Vec<f32> = (0..n)
            .flat_map(|i| {
                let v = (2.0 * PI * hz * i as f64 / RATE).sin() as f32 * 0.5;
                [v, v]
            })
            .collect();
        for chunk in buf.chunks_mut(1024) {
            eq.process(chunk);
        }
        // Skip the first half while filters and gains settle.
        let tail = &buf[n..];
        let rms =
            (tail.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / tail.len() as f64).sqrt();
        rms / (0.5 / 2f64.sqrt())
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-9).log10()
    }

    #[test]
    fn centred_knobs_never_raise_the_peaks() {
        for m in MODELS {
            let mut eq = Eq::new(m, RATE);
            // A full-scale square wave, the worst case for phase shifts.
            let mut buf: Vec<f32> = (0..44_100)
                .flat_map(|i| {
                    let v = if (i / 100) % 2 == 0 { 1.0 } else { -1.0 };
                    [v, v]
                })
                .collect();
            for chunk in buf.chunks_mut(512) {
                eq.process(chunk);
            }
            let peak = buf.iter().fold(0.0f32, |p, s| p.max(s.abs()));
            assert!(peak <= 1.0001, "{}: {peak}", m.id);
        }
    }

    #[test]
    fn every_model_is_flat_with_knobs_centred() {
        for m in MODELS {
            let mut eq = Eq::new(m, RATE);
            for hz in [40.0, 300.0, 1_000.0, 5_000.0, 12_000.0] {
                let r = db(response(&mut eq, hz));
                assert!(r.abs() < 0.2, "{} at {hz} Hz: {r:.2} dB", m.id);
            }
        }
    }

    #[test]
    fn isolator_kills_its_band_and_leaves_the_others() {
        let m = model("euphonia").unwrap();
        let mut eq = Eq::new(m, RATE);
        eq.set_knob(2, -1.0); // LOW
        assert!(db(response(&mut eq, 50.0)) < -40.0);
        assert!(db(response(&mut eq, 8_000.0)).abs() < 0.5);
    }

    #[test]
    fn pioneer_low_cut_stops_at_minus_26() {
        let m = model("djm-900nxs2").unwrap();
        let mut eq = Eq::new(m, RATE);
        eq.set_knob(2, -1.0);
        let low = db(response(&mut eq, 25.0));
        assert!((-27.0..-22.0).contains(&low), "{low}");
        eq.set_knob(2, 1.0);
        let boosted = db(response(&mut eq, 25.0));
        assert!((5.0..6.5).contains(&boosted), "{boosted}");
    }

    #[test]
    fn knob_taper() {
        let kill = band("X", BandKind::SplitLow, None, 6.0);
        assert_eq!(kill.knob_db(0.0), Some(0.0));
        assert_eq!(kill.knob_db(1.0), Some(6.0));
        assert_eq!(kill.knob_db(-1.0), None);
        assert!(kill.knob_db(-0.5).unwrap() < -10.0);
        let eq = band("Y", BandKind::Peak { hz: 1e3, q: 1.0 }, Some(-26.0), 6.0);
        assert_eq!(eq.knob_db(-1.0), Some(-26.0));
    }
}
