//! Musical key of a track: a Rust port of libKeyFinder 2.2.8's pipeline
//! (Ibrahim Sha'ath; GPL-3, as OpenCrate), so no C++ build is needed.
//!
//! Steps, as in libKeyFinder:
//! 1. mono, low-passed (160-tap FIR, Hamming window) and downsampled to
//!    about 4 kHz: only the six octaves C1..B6 matter
//! 2. 16384-point FFT frames (Blackman window, hop 4096)
//! 3. each frame's spectrum → 72 semitone bands (a cosine-shaped kernel
//!    per band, close to a constant-Q transform)
//! 4. the average over all frames → compared (cosine similarity) with
//!    Krumhansl-style major / minor profiles in all 12 positions
//!
//! Measured against Rekordbox's keys the C++ original agrees on 58.7 %
//! (ROADMAP M3); a port should give the same answer for nearly every file
//! (`analysis_bench keys builtin`).

use std::f64::consts::PI;

use rustfft::{FftPlanner, num_complex::Complex};

const SEMITONES: usize = 12;
const OCTAVES: usize = 6;
const BANDS: usize = SEMITONES * OCTAVES;
const FFT_SIZE: usize = 16384;
const HOP: usize = FFT_SIZE / 4;
/// Width of a band's kernel, relative to a semitone.
const KERNEL_STRETCH: f64 = 0.8;
const LPF_ORDER: usize = 160;
/// Size of the FFT libKeyFinder designs its low-pass filter with.
const LPF_DESIGN_SIZE: usize = 2048;

/// Frequencies of the 72 bands: C1 (32.7 Hz) up to B6 (1975.5 Hz), equal
/// temperament around A4 = 440 Hz.
fn band_frequency(band: usize) -> f64 {
    // C1 is 45 semitones below A4.
    440.0 * 2f64.powf((band as f64 - 45.0) / 12.0)
}

const MAJOR_PROFILE: [f64; SEMITONES] = [
    7.239005026181452,
    3.503511667251587,
    3.584451775366494,
    2.845118164786763,
    5.818988921185499,
    4.55865057415321,
    2.4477885054550654,
    6.994731921468295,
    3.3910661367350485,
    4.556142566551435,
    4.073926666635236,
    4.459327573788869,
];

const MINOR_PROFILE: [f64; SEMITONES] = [
    7.002550450602844,
    3.143602790159967,
    4.359043197149625,
    5.404181207189341,
    3.6723442087930613,
    4.089711849177979,
    3.90791435991554,
    6.199602885623165,
    3.634246256252774,
    2.8724119107987556,
    5.354679997945427,
    3.8324203859504835,
];

const OCTAVE_WEIGHTS: [f64; OCTAVES] = [
    0.3999726755,
    0.5563442524830065,
    0.5249663634514354,
    0.6084754838427773,
    0.5989811567999999,
    0.49072435317960994,
];

/// Names in libKeyFinder's order (A, Am, Bb, Bbm, ...), spelled as
/// Rekordbox does (F# rather than Gb).
const NAMES: [&str; 24] = [
    "A", "Am", "Bb", "Bbm", "B", "Bm", "C", "Cm", "Db", "Dbm", "D", "Dm", "Eb", "Ebm", "E", "Em",
    "F", "Fm", "F#", "F#m", "G", "Gm", "Ab", "Abm",
];

/// The key of interleaved stereo 16-bit `samples` at `rate` Hz, as
/// "Am" / "F#" / "Db"...; `None` for silence or audio too short or too
/// slow-rate to analyse.
pub fn detect(samples: &[i16], rate: u32) -> Option<String> {
    let mono: Vec<f64> = samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| (f64::from(c[0]) + f64::from(c[1])) / 2.0 / 32768.0)
        .collect();
    let chroma = chroma_of(&mono, rate)?;
    classify(&chroma).map(|k| NAMES[k].to_string())
}

/// How well each of the 24 keys fits (cosine similarity, [`NAMES`] order),
/// and the strength of each pitch class (A, Bb, ... summed over octaves).
/// For checking why a track got its key.
pub fn explain(samples: &[i16], rate: u32) -> Option<([f64; 24], [f64; 12])> {
    let mono: Vec<f64> = samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| (f64::from(c[0]) + f64::from(c[1])) / 2.0 / 32768.0)
        .collect();
    let chroma = chroma_of(&mono, rate)?;
    let mut classes = [0.0; 12];
    for (i, v) in chroma.iter().enumerate() {
        // Band 0 is C, three semitones above A.
        classes[(i % 12 + 9) % 12] += v;
    }
    Some((scores(&chroma), classes))
}

/// The averaged 72-band chromagram.
fn chroma_of(mono: &[f64], rate: u32) -> Option<[f64; BANDS]> {
    let frames = chroma_frames(mono, rate)?;
    let mut sum = [0.0f64; BANDS];
    for frame in &frames {
        for (s, v) in sum.iter_mut().zip(frame) {
            *s += v;
        }
    }
    for s in &mut sum {
        *s /= frames.len() as f64;
    }
    Some(sum)
}

/// The 72-band chromagram of every frame (for experiments).
pub fn chroma_frames_of(samples: &[i16], rate: u32) -> Option<Vec<[f64; BANDS]>> {
    let mono: Vec<f64> = samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| (f64::from(c[0]) + f64::from(c[1])) / 2.0 / 32768.0)
        .collect();
    chroma_frames(&mono, rate)
}

fn chroma_frames(mono: &[f64], rate: u32) -> Option<Vec<[f64; BANDS]>> {
    let last = band_frequency(BANDS - 1);
    let cutoff = last * 1.012;
    let downsample = (f64::from(rate) / 2.0 / (last * 1.10)).floor() as usize;
    if downsample == 0 || mono.is_empty() {
        return None;
    }
    let new_rate = rate as usize / downsample;
    // Frequencies must be below Nyquist, with enough resolution at the low end.
    if last > new_rate as f64 / 2.0
        || new_rate as f64 / FFT_SIZE as f64 > band_frequency(1) - band_frequency(0)
    {
        return None;
    }

    // libKeyFinder filters whole multiples of the factor first and the
    // few samples left over on their own at the end.
    let excess = mono.len() % downsample;
    let (main, tail) = mono.split_at(mono.len() - excess);
    let lpf = Lowpass::new(f64::from(rate), cutoff);
    let mut audio = lpf.filter_decimate(main, downsample);
    if !tail.is_empty() {
        audio.extend(lpf.filter_decimate(tail, downsample));
    }

    // Frames start every HOP samples; the last ones run into zeros.
    let whole = if audio.len() >= FFT_SIZE {
        1 + (audio.len() - FFT_SIZE) / HOP
    } else {
        0
    };
    let left = audio.len() - whole * HOP;
    let frames = whole + left.div_ceil(HOP);
    if frames == 0 {
        return None;
    }

    let window: Vec<f64> = (0..FFT_SIZE)
        .map(|n| {
            let x = n as f64 / (FFT_SIZE - 1) as f64;
            0.42 - 0.5 * (2.0 * PI * x).cos() + 0.08 * (4.0 * PI * x).cos()
        })
        .collect();
    let kernels = Kernels::new(new_rate as f64);
    let fft = FftPlanner::<f64>::new().plan_fft_forward(FFT_SIZE);
    let mut buffer = vec![Complex::new(0.0, 0.0); FFT_SIZE];
    let mut magnitude = vec![0.0f64; FFT_SIZE / 2 + 1];
    let mut out = Vec::with_capacity(frames);
    for frame in 0..frames {
        let start = frame * HOP;
        for (i, b) in buffer.iter_mut().enumerate() {
            let s = audio.get(start + i).copied().unwrap_or(0.0);
            *b = Complex::new(s * window[i], 0.0);
        }
        fft.process(&mut buffer);
        for (m, b) in magnitude.iter_mut().zip(&buffer) {
            *m = b.norm();
        }
        let mut bands = [0.0f64; BANDS];
        for (band, total) in bands.iter_mut().enumerate() {
            *total = kernels.apply(band, &magnitude);
        }
        out.push(bands);
    }
    Some(out)
}

/// The cosine-shaped kernels turning FFT bins into the 72 bands.
struct Kernels {
    first_bin: Vec<usize>,
    weights: Vec<Vec<f64>>,
}

impl Kernels {
    fn new(rate: f64) -> Self {
        let q = KERNEL_STRETCH * (2f64.powf(1.0 / SEMITONES as f64) - 1.0);
        let mut first_bin = Vec::with_capacity(BANDS);
        let mut weights = Vec::with_capacity(BANDS);
        for band in 0..BANDS {
            let centre = band_frequency(band) * FFT_SIZE as f64 / rate;
            let width = centre * q;
            let begin = centre - width / 2.0;
            let end = begin + width;
            let first = begin.ceil() as usize;
            let mut w: Vec<f64> = (first..=end.floor() as usize)
                .map(|bin| 1.0 - (2.0 * PI * (bin as f64 - begin) / width).cos())
                .collect();
            let total: f64 = w.iter().sum();
            for x in &mut w {
                *x = *x / total * band_frequency(band);
            }
            first_bin.push(first);
            weights.push(w);
        }
        Self { first_bin, weights }
    }

    fn apply(&self, band: usize, magnitude: &[f64]) -> f64 {
        self.weights[band]
            .iter()
            .enumerate()
            .map(|(j, w)| magnitude[self.first_bin[band] + j] * w)
            .sum()
    }
}

/// libKeyFinder's low-pass: an ideal (rectangular) response cut at
/// `cutoff`, as a 161-tap FIR with a Hamming window, scaled to unit gain.
struct Lowpass {
    coefficients: Vec<f64>,
}

impl Lowpass {
    fn new(rate: f64, cutoff: f64) -> Self {
        let n = LPF_DESIGN_SIZE;
        let point = cutoff / rate;
        let tau = 0.5 / point;
        // Bins 0..n/2 at or below the cutoff pass; the inverse transform of
        // that is a sum of cosines.
        let passing = (1..n / 2)
            .take_while(|&k| k as f64 / n as f64 <= point)
            .count();
        let centre = LPF_ORDER / 2;
        let taps = LPF_ORDER + 1;
        let mut coefficients: Vec<f64> = (0..taps)
            .map(|i| {
                let index = (n - centre + i) % n;
                let mut v = tau;
                for k in 1..=passing {
                    v += 2.0 * tau * (2.0 * PI * (k * index) as f64 / n as f64).cos();
                }
                let hamming = 0.54 - 0.46 * (2.0 * PI * i as f64 / (taps - 1) as f64).cos();
                v / n as f64 * hamming
            })
            .collect();
        // Everything is divided by the gain once, here.
        let gain: f64 = coefficients.iter().sum();
        for c in &mut coefficients {
            *c /= gain;
        }
        Self { coefficients }
    }

    /// Every `factor`-th output of the filter (the first at 0), the signal
    /// taken as zero outside its ends and the filter's delay removed.
    fn filter_decimate(&self, x: &[f64], factor: usize) -> Vec<f64> {
        let delay = LPF_ORDER / 2;
        (0..x.len())
            .step_by(factor)
            .map(|out| {
                self.coefficients
                    .iter()
                    .enumerate()
                    .map(|(k, c)| {
                        // Tap k looks at input out - delay + k.
                        (out + k)
                            .checked_sub(delay)
                            .and_then(|i| x.get(i))
                            .map_or(0.0, |v| v * c)
                    })
                    .sum::<f64>()
            })
            .collect()
    }
}

/// Cosine similarity of the chromagram with each of the 24 keys' profiles
/// (index = tonic semitones above A × 2, +1 for minor).
fn scores(chroma: &[f64; BANDS]) -> [f64; 24] {
    let input_norm: f64 = chroma.iter().map(|v| v * v).sum();
    let mut out = [0.0; 24];
    if input_norm <= 0.0 {
        return out;
    }
    for tonic in 0..SEMITONES {
        for (mode, profile) in [&MAJOR_PROFILE, &MINOR_PROFILE].into_iter().enumerate() {
            let (mut dot, mut norm) = (0.0, 0.0);
            for (octave, weight) in OCTAVE_WEIGHTS.iter().enumerate() {
                for note in 0..SEMITONES {
                    // Band 0 of an octave is C, three semitones above A; the
                    // profile starts at its tonic, `tonic` semitones above A.
                    let degree = (note + 3 + SEMITONES - tonic) % SEMITONES;
                    let p = weight * profile[degree];
                    dot += chroma[octave * SEMITONES + note] * p;
                    norm += p * p;
                }
            }
            out[tonic * 2 + mode] = dot / (norm.sqrt() * input_norm.sqrt());
        }
    }
    out
}

/// Best of the 24 keys; `None` if nothing matches (silence).
fn classify(chroma: &[f64; BANDS]) -> Option<usize> {
    let all = scores(chroma);
    let mut best: Option<(usize, f64)> = None;
    for (i, &score) in all.iter().enumerate() {
        if score > best.map_or(0.0, |b| b.1) {
            best = Some((i, score));
        }
    }
    best.map(|b| b.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stereo 16-bit audio of notes sounding together (with two overtones).
    fn chord(freqs: &[f64], seconds: f64, rate: u32) -> Vec<i16> {
        let n = (seconds * f64::from(rate)) as usize;
        (0..n)
            .flat_map(|i| {
                let t = i as f64 / f64::from(rate);
                let v: f64 = freqs
                    .iter()
                    .map(|f| {
                        (2.0 * PI * f * t).sin()
                            + 0.5 * (2.0 * PI * 2.0 * f * t).sin()
                            + 0.25 * (2.0 * PI * 3.0 * f * t).sin()
                    })
                    .sum();
                let s = (v / (freqs.len() as f64 * 2.0) * 20000.0) as i16;
                [s, s]
            })
            .collect()
    }

    #[test]
    fn band_frequencies_match_libkeyfinders_table() {
        assert!((band_frequency(0) - 32.703_195_662_574_8).abs() < 1e-6);
        assert!((band_frequency(33) - 220.0).abs() < 1e-9);
        assert!((band_frequency(45) - 440.0).abs() < 1e-9);
        assert!((band_frequency(71) - 1_975.533_205_024_5).abs() < 1e-6);
    }

    #[test]
    fn finds_the_key_of_triads() {
        // A minor: A C E. C major: C E G. F# minor: F# A C#.
        let cases: [(&[f64], &str); 3] = [
            (&[220.0, 261.63, 329.63], "Am"),
            (&[261.63, 329.63, 392.0], "C"),
            (&[185.0, 220.0, 277.18], "F#m"),
        ];
        for rate in [44100, 48000] {
            for (notes, key) in cases {
                assert_eq!(
                    detect(&chord(notes, 20.0, rate), rate).as_deref(),
                    Some(key)
                );
            }
        }
    }

    #[test]
    fn silence_and_tiny_input_have_no_key() {
        assert_eq!(detect(&vec![0; 2 * 44100 * 5], 44100), None);
        assert_eq!(detect(&[], 44100), None);
    }

    #[test]
    fn the_low_pass_has_unit_gain_and_cuts_high_tones() {
        let lpf = Lowpass::new(44100.0, 2000.0);
        let sum: f64 = lpf.coefficients.iter().sum();
        assert!((sum - 1.0).abs() < 1e-9);
        let tone = |f: f64| -> Vec<f64> {
            (0..4000)
                .map(|i| (2.0 * PI * f * i as f64 / 44100.0).sin())
                .collect()
        };
        let peak = |v: Vec<f64>| v[200..3700].iter().fold(0.0f64, |m, x| m.max(x.abs()));
        assert!(peak(lpf.filter_decimate(&tone(500.0), 1)) > 0.9);
        assert!(peak(lpf.filter_decimate(&tone(8000.0), 1)) < 0.05);
    }
}
