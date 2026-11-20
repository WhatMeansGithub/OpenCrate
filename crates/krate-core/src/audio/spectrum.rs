//! Fake-lossless detection: finds the frequency where a file's sound stops.
//!
//! Lossy encoders (MP3, AAC) throw away everything above a cutoff that
//! depends on the bit rate (about 16 kHz at 128 kbps, 19-20 kHz at 192-320).
//! If such a file is later saved as FLAC / WAV / AIFF the container is
//! lossless but the sound is not: the spectrum still ends in a sharp cliff.
//! A real lossless recording usually reaches the top of the range (or fades
//! out gently), so a cliff well below the top is the tell-tale sign.
//!
//! Read-only: this only looks at decoded samples. The result is a hint, not
//! proof (some masters are low-passed on purpose), so callers show it as
//! "likely" / "possible" and never change a file because of it.

use rustfft::{FftPlanner, num_complex::Complex};
use serde::Serialize;

/// FFT size. At 44.1 kHz one bin is 10.8 Hz.
const FRAME: usize = 4096;
/// Band width used for the cliff search.
const BAND_HZ: f32 = 200.0;
/// At most this many frames are analysed, spread evenly over the track.
const MAX_FRAMES: usize = 240;
/// Frames quieter than this (RMS, 0..1) are skipped: silence has no cliff.
const MIN_RMS: f32 = 0.003;
/// How far the level must fall at the cliff (dB).
const MIN_DROP_DB: f32 = 30.0;
/// Cutoffs below this are "likely" transcodes, up to `POSSIBLE_BELOW_HZ`
/// "possible"; at or above that the file is left alone.
const LIKELY_BELOW_HZ: f32 = 19_500.0;
const POSSIBLE_BELOW_HZ: f32 = 20_700.0;

/// Version of the detector's thresholds and method. Bump it when they change
/// so cached results (`sound_checks`) are worked out again.
pub const ALGORITHM: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// A sharp cliff at a typical lossy cutoff.
    Likely,
    /// A cliff a little higher up (a 320 kbps MP3 or a low-passed master).
    Possible,
    /// The sound reaches the top of the range (or has no clear cliff).
    Clean,
    /// Too quiet, too short, or the sample rate is too low to tell.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CutoffReport {
    pub verdict: Verdict,
    /// Where the sound ends, in Hz (`None` when there is no cliff).
    pub cutoff_hz: Option<f32>,
    /// How many dB the level falls at the cliff.
    pub drop_db: f32,
    pub sample_rate: u32,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Likely => "likely",
            Verdict::Possible => "possible",
            Verdict::Clean => "clean",
            Verdict::Unknown => "unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Verdict> {
        Some(match s {
            "likely" => Verdict::Likely,
            "possible" => Verdict::Possible,
            "clean" => Verdict::Clean,
            "unknown" => Verdict::Unknown,
            _ => return None,
        })
    }
}

/// A file's result, kept between runs. Valid while the file's size and
/// modified time and the detector's `algo` are unchanged.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundEntry {
    pub path_key: String,
    pub size: u64,
    pub mtime: i64,
    pub algo: i64,
    pub verdict: Verdict,
    pub cutoff_hz: Option<f32>,
    pub drop_db: f32,
}

/// What a cutoff usually means, for the user ("about 128 kbps MP3").
pub fn guess_source(cutoff_hz: f32) -> &'static str {
    // Measured with LAME: 128 kbps ends near 16.6 kHz, 192 near 18.8, 256
    // near 19.4 and 320 near 20 kHz.
    match cutoff_hz {
        c if c < 17_500.0 => "about 128 kbps MP3 (or a low-rate AAC)",
        c if c < 19_000.0 => "about 160-192 kbps MP3",
        c if c < 19_700.0 => "about 192-256 kbps MP3",
        _ => "a 256-320 kbps MP3 or a low-passed master",
    }
}

/// Analyse interleaved stereo 16-bit samples.
pub fn cutoff(samples: &[i16], sample_rate: u32) -> CutoffReport {
    let unknown = CutoffReport {
        verdict: Verdict::Unknown,
        cutoff_hz: None,
        drop_db: 0.0,
        sample_rate,
    };
    let nyquist = sample_rate as f32 / 2.0;
    // Need room above 20.7 kHz to see a cliff at all (44.1 kHz and up).
    if nyquist < POSSIBLE_BELOW_HZ + 1_000.0 {
        return unknown;
    }
    let (frames, _) = samples.as_chunks::<2>();
    let mono: Vec<f32> = frames
        .iter()
        .map(|f| (f[0] as f32 + f[1] as f32) / 65_536.0)
        .collect();
    if mono.len() < FRAME * 8 {
        return unknown;
    }

    let spectrum = match average_spectrum(&mono) {
        Some(s) => s,
        None => return unknown,
    };
    let bins_per_band = ((BAND_HZ / (sample_rate as f32 / FRAME as f32)).round() as usize).max(1);
    let bands: Vec<f32> = spectrum
        .chunks_exact(bins_per_band)
        .map(|c| 10.0 * (c.iter().sum::<f32>() / c.len() as f32 + 1e-20).log10())
        .collect();
    let band_hz = bins_per_band as f32 * sample_rate as f32 / FRAME as f32;

    match find_cliff(&bands, band_hz, nyquist) {
        Some((hz, drop_db)) => {
            let verdict = if hz < LIKELY_BELOW_HZ {
                Verdict::Likely
            } else if hz < POSSIBLE_BELOW_HZ {
                Verdict::Possible
            } else {
                Verdict::Clean
            };
            CutoffReport {
                verdict,
                cutoff_hz: Some(hz),
                drop_db,
                sample_rate,
            }
        }
        None => CutoffReport {
            verdict: Verdict::Clean,
            cutoff_hz: None,
            drop_db: 0.0,
            sample_rate,
        },
    }
}

/// Mean power per FFT bin over up to `MAX_FRAMES` loud frames.
fn average_spectrum(mono: &[f32]) -> Option<Vec<f32>> {
    let fft = FftPlanner::<f32>::new().plan_fft_forward(FRAME);
    let window: Vec<f32> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAME as f32).cos())
        .collect();
    let total_frames = mono.len() / FRAME;
    let step = (total_frames as f32 / MAX_FRAMES as f32).max(1.0);
    let mut sum = vec![0.0f32; FRAME / 2];
    let mut used = 0usize;
    let mut buf = vec![Complex::new(0.0f32, 0.0); FRAME];
    let mut k = 0.0f32;
    while (k as usize) < total_frames {
        let start = k as usize * FRAME;
        k += step;
        let chunk = &mono[start..start + FRAME];
        let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
        if rms < MIN_RMS {
            continue;
        }
        for (i, b) in buf.iter_mut().enumerate() {
            *b = Complex::new(chunk[i] * window[i], 0.0);
        }
        fft.process(&mut buf);
        for (s, b) in sum.iter_mut().zip(&buf) {
            *s += b.norm_sqr();
        }
        used += 1;
    }
    // A handful of loud frames is too little to judge.
    if used < 8 {
        return None;
    }
    for s in &mut sum {
        *s /= used as f32;
    }
    Some(sum)
}

/// The biggest sudden fall in the band levels (dB) that leaves everything
/// above it low and roughly flat. Returns (frequency, drop) or `None`.
fn find_cliff(bands: &[f32], band_hz: f32, nyquist: f32) -> Option<(f32, f32)> {
    let ref_bands = (800.0 / band_hz).round().max(2.0) as usize;
    // Stop short of the very top: filters roll off near Nyquist anyway.
    let top = ((nyquist - 500.0) / band_hz) as usize;
    let top = top.min(bands.len());
    let first = (10_000.0 / band_hz) as usize + ref_bands;
    let mut best: Option<(usize, f32)> = None;
    for b in first..top.saturating_sub(3) {
        let below = mean(&bands[b - ref_bands..b]);
        let above = &bands[b..top];
        let high = percentile(above, 0.95);
        let drop = below - high;
        if drop < MIN_DROP_DB {
            continue;
        }
        // Above the cliff the level should stay flat (a noise floor), not
        // slope down gently like a natural roll-off.
        let spread = high - percentile(above, 0.05);
        if spread > 18.0 {
            continue;
        }
        if best.is_none_or(|(_, d)| drop > d) {
            best = Some((b, drop));
        }
    }
    best.map(|(b, d)| (b as f32 * band_hz, d))
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len() as f32
}

fn percentile(v: &[f32], p: f32) -> f32 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s[((s.len() - 1) as f32 * p) as usize]
}

/// Lossless containers worth checking (lossy files are lossy by definition).
/// ALAC in .m4a is left out for now: telling it from AAC needs the codec.
pub fn is_lossless_container(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "flac" | "wav" | "aif" | "aiff"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few seconds of "music": many steady sines every 97 Hz up to
    /// `top_hz` plus a tiny noise floor, so the whole range is filled.
    fn tone_comb(top_hz: f32, rate: u32, seconds: f32) -> Vec<i16> {
        let n = (rate as f32 * seconds) as usize;
        let count = (top_hz / 97.0) as usize;
        let mut rng = 0x1234_5678u32;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            (rng as f32 / u32::MAX as f32) - 0.5
        };
        let phases: Vec<f32> = (0..count).map(|_| next() * std::f32::consts::TAU).collect();
        // Random-phase sum: rms = amp * sqrt(count / 2); keep it near 0.1
        // so nothing clips (clipping would fill the empty top with noise).
        let amp = 0.14 / (count as f32).sqrt();
        let mut out = Vec::with_capacity(n * 2);
        for i in 0..n {
            let t = i as f32 / rate as f32;
            let mut v = 0.0f32;
            for (k, ph) in phases.iter().enumerate() {
                v += (std::f32::consts::TAU * 97.0 * (k + 1) as f32 * t + ph).sin();
            }
            let s = ((v * amp + next() * 0.0001) * 32_000.0) as i16;
            out.push(s);
            out.push(s);
        }
        out
    }

    #[test]
    fn cliff_at_16k_is_a_likely_transcode() {
        let r = cutoff(&tone_comb(16_000.0, 44_100, 3.0), 44_100);
        assert_eq!(r.verdict, Verdict::Likely, "{r:?}");
        let hz = r.cutoff_hz.unwrap();
        assert!((15_600.0..=16_400.0).contains(&hz), "{hz}");
    }

    #[test]
    fn full_range_is_clean() {
        let r = cutoff(&tone_comb(21_500.0, 44_100, 3.0), 44_100);
        assert_eq!(r.verdict, Verdict::Clean, "{r:?}");
    }

    #[test]
    fn short_or_quiet_audio_is_unknown() {
        assert_eq!(
            cutoff(&vec![0i16; 44_100 * 2 * 3], 44_100).verdict,
            Verdict::Unknown
        );
        assert_eq!(cutoff(&[100i16; 1000], 44_100).verdict, Verdict::Unknown);
    }

    #[test]
    fn low_sample_rate_is_unknown() {
        assert_eq!(
            cutoff(&tone_comb(9_000.0, 22_050, 3.0), 22_050).verdict,
            Verdict::Unknown
        );
    }
}
