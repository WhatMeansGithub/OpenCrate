//! Beat and downbeat detection with the Beat This! model (CPJKU, MIT).
//!
//! Everything except running the neural network happens here, so it can be
//! tested and benchmarked without the model: the audio becomes mono at
//! 22050 Hz, then a log-mel spectrogram (50 frames per second, 128 bands,
//! matching the model's training preprocessing to within 0.0002), which is
//! fed to the model in 30-second chunks; peaks in its beat and downbeat
//! output are the beats. The model itself runs in the Analysis module (a
//! separate program, see [`BeatModel`]).
//!
//! Chunking and peak picking follow Beat This!'s own inference code
//! (`split_predict_aggregate`, `Postprocessor("minimal")`), plus one
//! addition: a peak is placed between frames by a parabola through its
//! neighbours, so beats aren't stuck on the model's 20 ms frame grid.

use rustfft::{FftPlanner, num_complex::Complex};

use crate::Result;

/// The model's audio rate.
pub const SAMPLE_RATE: u32 = 22_050;
/// Spectrogram frames per second (hop of 441 samples).
pub const FPS: f64 = 50.0;
pub const N_MELS: usize = 128;
/// Frames per model run (30 s).
pub const CHUNK: usize = 1500;
/// Frames at each end of a chunk whose output is discarded (the model
/// wasn't trained on its input's edges); chunks overlap by this much.
pub const BORDER: usize = 6;

const N_FFT: usize = 1024;
const HOP: usize = 441;

/// One spectrogram frame.
pub type Frame = [f32; N_MELS];

/// Runs the neural network: a chunk of exactly [`CHUNK`] frames in, beat
/// and downbeat logits (one per frame; > 0 means more likely than not) out.
pub trait BeatModel {
    fn run(&mut self, chunk: &[Frame]) -> Result<(Vec<f32>, Vec<f32>)>;
}

/// What the model found, in ms from the start of the decoded audio.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detected {
    pub beats: Vec<f64>,
    pub downbeats: Vec<f64>,
}

/// Beats and downbeats in 16-bit interleaved stereo at `rate`.
pub fn detect(model: &mut dyn BeatModel, stereo: &[i16], rate: u32) -> Result<Detected> {
    let spect = log_mel(&mono_22050(stereo, rate));
    let (beat, downbeat) = logits(model, &spect)?;
    let beats = peaks(&beat);
    // Each downbeat moves to the nearest beat, as Beat This! does.
    let mut downbeats: Vec<f64> = peaks(&downbeat)
        .iter()
        .filter_map(|&d| {
            beats
                .iter()
                .copied()
                .min_by(|a, b| (a - d).abs().total_cmp(&(b - d).abs()))
        })
        .collect();
    downbeats.dedup();
    Ok(Detected { beats, downbeats })
}

/// The stereo mix at 22050 Hz: a windowed-sinc low-pass at 10.5 kHz (the
/// spectrogram stops at 11 kHz), Blackman window ±16 output samples wide,
/// from a table of 256 fractional positions.
pub fn mono_22050(stereo: &[i16], rate: u32) -> Vec<f32> {
    let mono: Vec<f32> = stereo
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| (f32::from(c[0]) + f32::from(c[1])) / 65_536.0)
        .collect();
    if rate == SAMPLE_RATE || rate == 0 {
        return mono;
    }
    const PHASES: usize = 256;
    let ratio = f64::from(rate) / f64::from(SAMPLE_RATE);
    // Cycles per input sample.
    let cutoff = 10_500.0 / f64::from(rate);
    let half = (16.0 * ratio).ceil() as i64;
    let taps = (2 * half) as usize;
    let pi = std::f64::consts::PI;
    // table[p][j]: weight of input sample `c - half + 1 + j` for the output
    // at input position `c + p / PHASES`.
    let table: Vec<Vec<f32>> = (0..PHASES)
        .map(|p| {
            (0..taps)
                .map(|j| {
                    let d = p as f64 / PHASES as f64 + (half - 1 - j as i64) as f64;
                    if d.abs() >= half as f64 {
                        return 0.0;
                    }
                    let q = pi * (d / half as f64 + 1.0);
                    let window = 0.42 - 0.5 * q.cos() + 0.08 * (2.0 * q).cos();
                    let x = 2.0 * pi * cutoff * d;
                    let sinc = if x == 0.0 { 1.0 } else { x.sin() / x };
                    (2.0 * cutoff * sinc * window) as f32
                })
                .collect()
        })
        .collect();
    let n_out = (mono.len() as f64 / ratio) as usize;
    (0..n_out)
        .map(|n| {
            let t = n as f64 * ratio;
            let c = t.floor() as i64;
            let p = (((t - c as f64) * PHASES as f64).round() as usize).min(PHASES - 1);
            let first = c - half + 1;
            let row = &table[p];
            if first >= 0 && first + taps as i64 <= mono.len() as i64 {
                let s = &mono[first as usize..first as usize + taps];
                s.iter().zip(row).map(|(a, b)| a * b).sum()
            } else {
                (0..taps)
                    .filter_map(|j| {
                        let i = usize::try_from(first + j as i64).ok()?;
                        mono.get(i).map(|a| a * row[j])
                    })
                    .sum()
            }
        })
        .collect()
}

fn hz_to_mel(f: f64) -> f64 {
    // Slaney's scale: linear below 1 kHz, logarithmic above.
    let logstep = 6.4f64.ln() / 27.0;
    if f >= 1000.0 {
        15.0 + (f / 1000.0).ln() / logstep
    } else {
        f * 3.0 / 200.0
    }
}

fn mel_to_hz(m: f64) -> f64 {
    let logstep = 6.4f64.ln() / 27.0;
    if m >= 15.0 {
        1000.0 * (logstep * (m - 15.0)).exp()
    } else {
        m * 200.0 / 3.0
    }
}

/// Triangular mel filters from 30 Hz to 11 kHz, as torchaudio's
/// `melscale_fbanks(513, 30, 11000, 128, 22050, norm=None, mel_scale="slaney")`.
fn mel_bank() -> Vec<Frame> {
    let n_freqs = N_FFT / 2 + 1;
    let (lo, hi) = (hz_to_mel(30.0), hz_to_mel(11_000.0));
    let edges: Vec<f64> = (0..N_MELS + 2)
        .map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (N_MELS + 1) as f64))
        .collect();
    (0..n_freqs)
        .map(|k| {
            let f = f64::from(SAMPLE_RATE) / 2.0 * k as f64 / (n_freqs - 1) as f64;
            let mut row = [0f32; N_MELS];
            for (m, w) in row.iter_mut().enumerate() {
                let up = (f - edges[m]) / (edges[m + 1] - edges[m]);
                let down = (edges[m + 2] - f) / (edges[m + 2] - edges[m + 1]);
                *w = up.min(down).max(0.0) as f32;
            }
            row
        })
        .collect()
}

/// The model's input: `ln(1 + 1000 · mel)` of the magnitude spectrum
/// (Hann window of 1024, hop 441, centred frames with mirrored edges,
/// scaled by 1/√1024), as torchaudio's `MelSpectrogram` in Beat This!.
pub fn log_mel(x: &[f32]) -> Vec<Frame> {
    if x.len() < 2 {
        return Vec::new();
    }
    let bank = mel_bank();
    let pi = std::f64::consts::PI;
    let window: Vec<f32> = (0..N_FFT)
        .map(|n| (0.5 - 0.5 * (2.0 * pi * n as f64 / N_FFT as f64).cos()) as f32)
        .collect();
    let len = x.len() as i64;
    // Mirror at the ends without repeating the edge sample.
    let at = |i: i64| {
        let j = if i < 0 {
            -i
        } else if i >= len {
            2 * (len - 1) - i
        } else {
            i
        };
        x[j.clamp(0, len - 1) as usize]
    };
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N_FFT);
    let scale = 1.0 / (N_FFT as f32).sqrt();
    let mut buf = vec![Complex::new(0f32, 0f32); N_FFT];
    (0..1 + x.len() / HOP)
        .map(|t| {
            let start = (t * HOP) as i64 - (N_FFT / 2) as i64;
            for (n, b) in buf.iter_mut().enumerate() {
                *b = Complex::new(at(start + n as i64) * window[n], 0.0);
            }
            fft.process(&mut buf);
            let mut mel = [0f32; N_MELS];
            for (k, row) in bank.iter().enumerate() {
                let magnitude = buf[k].norm() * scale;
                if magnitude == 0.0 {
                    continue;
                }
                for (m, w) in mel.iter_mut().zip(row) {
                    *m += magnitude * w;
                }
            }
            mel.map(|v| (1000.0 * v).ln_1p())
        })
        .collect()
}

/// The model's output for the whole track: chunks of [`CHUNK`] frames that
/// overlap by [`BORDER`], zero-padded at the ends; the last chunk ends at
/// the end of the track; where chunks overlap, the earlier one counts.
pub fn logits(model: &mut dyn BeatModel, spect: &[Frame]) -> Result<(Vec<f32>, Vec<f32>)> {
    let len = spect.len() as i64;
    let (chunk, border) = (CHUNK as i64, BORDER as i64);
    let mut starts: Vec<i64> = (0..)
        .map(|i| -border + i * (chunk - 2 * border))
        .take_while(|&s| s < len - border)
        .collect();
    if len > chunk - 2 * border
        && let Some(last) = starts.last_mut()
    {
        *last = len - (chunk - border);
    }
    let mut beat = vec![-1000f32; spect.len()];
    let mut downbeat = vec![-1000f32; spect.len()];
    let mut input = vec![[0f32; N_MELS]; CHUNK];
    // Last chunk first, so earlier chunks overwrite the overlaps.
    for &start in starts.iter().rev() {
        for (t, frame) in input.iter_mut().enumerate() {
            let i = start + t as i64;
            *frame = if (0..len).contains(&i) {
                spect[i as usize]
            } else {
                [0.0; N_MELS]
            };
        }
        let (b, d) = model.run(&input)?;
        for t in BORDER..CHUNK - BORDER {
            let i = start + t as i64;
            if (0..len).contains(&i) && t < b.len() && t < d.len() {
                beat[i as usize] = b[t];
                downbeat[i as usize] = d[t];
            }
        }
    }
    Ok((beat, downbeat))
}

/// Peaks in `logits`: the highest within ±3 frames (±60 ms) and above 0;
/// of adjacent peaks only the first. In ms, placed between frames by a
/// parabola through the peak and its neighbours.
pub fn peaks(logits: &[f32]) -> Vec<f64> {
    let n = logits.len();
    let mut frames: Vec<usize> = (0..n)
        .filter(|&i| {
            logits[i] > 0.0 && (i.saturating_sub(3)..(i + 4).min(n)).all(|j| logits[j] <= logits[i])
        })
        .collect();
    frames.dedup_by(|b, a| *b == *a + 1);
    frames
        .iter()
        .map(|&i| {
            let mut x = i as f64;
            if i > 0 && i + 1 < n {
                let (a, b, c) = (
                    f64::from(logits[i - 1]),
                    f64::from(logits[i]),
                    f64::from(logits[i + 1]),
                );
                let bend = a - 2.0 * b + c;
                if bend < 0.0 {
                    x += (0.5 * (a - c) / bend).clamp(-0.5, 0.5);
                }
            }
            x / FPS * 1000.0
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mel_scale_round_trips_and_filters_cover_the_range() {
        for f in [30.0, 440.0, 1000.0, 5000.0, 11_000.0] {
            assert!((mel_to_hz(hz_to_mel(f)) - f).abs() < 1e-9);
        }
        let bank = mel_bank();
        assert_eq!(bank.len(), 513);
        // Every band gets some frequencies, and nothing above 11 kHz counts.
        for m in 0..N_MELS {
            assert!(bank.iter().any(|row| row[m] > 0.0), "band {m} empty");
        }
        let above = (11_000.0 / 11_025.0 * 512.0) as usize + 1;
        assert!(
            bank[above..]
                .iter()
                .all(|row| row.iter().all(|w| *w == 0.0))
        );
    }

    #[test]
    fn resampling_keeps_a_tone_and_its_level() {
        // 1 s of 1 kHz at 44.1 kHz → 22050 samples of the same tone.
        let stereo: Vec<i16> = (0..44_100)
            .flat_map(|n| {
                let v = ((2.0 * std::f64::consts::PI * 1000.0 * n as f64 / 44_100.0).sin()
                    * 16_000.0) as i16;
                [v, v]
            })
            .collect();
        let y = mono_22050(&stereo, 44_100);
        assert_eq!(y.len(), 22_050);
        for n in [1000usize, 5000, 20_000] {
            let want = (2.0 * std::f64::consts::PI * 1000.0 * n as f64 / 22_050.0).sin() * 16_000.0
                / 32_768.0;
            assert!(
                (f64::from(y[n]) - want).abs() < 0.002,
                "{n}: {} vs {want}",
                y[n]
            );
        }
    }

    #[test]
    fn spectrogram_puts_a_tone_in_its_band() {
        let x: Vec<f32> = (0..22_050)
            .map(|n| (2.0 * std::f64::consts::PI * 440.0 * n as f64 / 22_050.0).sin() as f32)
            .collect();
        let spect = log_mel(&x);
        assert_eq!(spect.len(), 1 + 22_050 / 441);
        let frame = &spect[25];
        let loudest = (0..N_MELS)
            .max_by(|&a, &b| frame[a].total_cmp(&frame[b]))
            .unwrap();
        let bank = mel_bank();
        let bin = (440.0 / 22_050.0 * 1024.0_f64).round() as usize;
        let band = (0..N_MELS)
            .max_by(|&a, &b| bank[bin][a].total_cmp(&bank[bin][b]))
            .unwrap();
        assert!(loudest.abs_diff(band) <= 1, "{loudest} vs {band}");
    }

    /// A fake model whose beat logit is high every 25 frames (120 BPM) and
    /// whose downbeat logit is high every 100, in absolute frame numbers -
    /// so wrong chunk stitching shows as missing or shifted beats.
    struct Metronome {
        /// Absolute frame of each chunk's first frame, read from its input.
        calls: usize,
    }

    impl BeatModel for Metronome {
        fn run(&mut self, chunk: &[Frame]) -> Result<(Vec<f32>, Vec<f32>)> {
            self.calls += 1;
            // The test spectrogram stores each frame's number in band 0
            // (+1, so padding, which is 0, can be told apart).
            let logit = |every: i64| -> Vec<f32> {
                chunk
                    .iter()
                    .map(|f| {
                        let i = f[0] as i64 - 1;
                        if i >= 0 && i % every == 0 { 5.0 } else { -5.0 }
                    })
                    .collect()
            };
            Ok((logit(25), logit(100)))
        }
    }

    #[test]
    fn chunks_are_stitched_without_gaps_or_shifts() {
        // 100 s = 5000 frames: four chunks.
        let spect: Vec<Frame> = (0..5000)
            .map(|i| {
                let mut f = [0f32; N_MELS];
                f[0] = (i + 1) as f32;
                f
            })
            .collect();
        let mut model = Metronome { calls: 0 };
        let (beat, downbeat) = logits(&mut model, &spect).unwrap();
        assert_eq!(model.calls, 4);
        let beats = peaks(&beat);
        assert_eq!(beats.len(), 200);
        assert!(
            beats
                .iter()
                .enumerate()
                .all(|(k, &t)| (t - k as f64 * 500.0).abs() < 1e-9)
        );
        assert_eq!(peaks(&downbeat).len(), 50);
    }

    #[test]
    fn peaks_are_placed_between_frames() {
        // A peak at frame 10 leaning towards 11: a quarter frame later.
        let mut l = vec![-5f32; 30];
        (l[9], l[10], l[11]) = (1.0, 3.0, 2.0);
        let p = peaks(&l);
        assert_eq!(p.len(), 1);
        // Vertex at 10 + 0.5 * (1 - 2) / (1 - 6 + 2) = 10 + 1/6.
        assert!((p[0] - (10.0 + 1.0 / 6.0) * 20.0).abs() < 1e-9, "{}", p[0]);
        // Below 0: no beat.
        assert!(peaks(&[-1.0, -0.5, -1.0]).is_empty());
    }
}
