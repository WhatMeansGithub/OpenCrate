//! Which beat starts a bar, from how the sound changes.
//!
//! In dance music a new element (a drop, a break coming back, a new loop)
//! enters on beat one of a bar. For each of the four ways to group the
//! grid's beats into bars this adds up how much the spectrum changes at
//! those beats; the grouping with the most change is the likeliest. Checked
//! against Rekordbox's bar starts on 150 of the developer's tracks it was
//! right for 79%, the beat model's downbeats for 75%, and where both agreed
//! (74% of the tracks) for 89%; the two are combined (`super::analyse`).

use rustfft::{FftPlanner, num_complex::Complex};

use super::beats::SAMPLE_RATE;
use super::grid::Line;

const WINDOW: usize = 1024;
const STEP: usize = 512;
const BANDS: usize = 24;
/// Beats compared either side of a beat.
const SPAN: usize = 4;

/// Log-spectrum in [`BANDS`] bands, one per [`STEP`] samples.
fn band_frames(x: &[f32]) -> Vec<[f32; BANDS]> {
    let fft = FftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let window: Vec<f32> = (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos())
        .collect();
    let scale = 10.0 / window.iter().sum::<f32>();
    // Geometric band edges, 30 Hz to 10.5 kHz, as FFT bin numbers.
    let bin = |hz: f64| hz * WINDOW as f64 / f64::from(SAMPLE_RATE);
    let edges: Vec<usize> = (0..=BANDS)
        .map(|b| bin(30.0 * (10_500.0f64 / 30.0).powf(b as f64 / BANDS as f64)).round() as usize)
        .collect();
    let mut buf = vec![Complex::new(0f32, 0f32); WINDOW];
    let mut out = Vec::with_capacity(x.len() / STEP);
    for start in (0..x.len().saturating_sub(WINDOW)).step_by(STEP) {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = Complex::new(x[start + i] * window[i], 0.0);
        }
        fft.process(&mut buf);
        let mut frame = [0f32; BANDS];
        for (b, v) in frame.iter_mut().enumerate() {
            let (lo, hi) = (edges[b], edges[b + 1].max(edges[b] + 1));
            let sum: f32 = (lo..hi).map(|k| (buf[k].norm() * scale).ln_1p()).sum();
            *v = sum / (hi - lo) as f32;
        }
        out.push(frame);
    }
    out
}

/// How likely each of the four groupings is (they add up to 1), as the beat
/// (counted from `line.first`) that starts a bar; `None` if the track is
/// too short or too steady to tell. `x` is the mix at 22050 Hz.
pub fn phase_scores(x: &[f32], line: &Line) -> Option<[f64; 4]> {
    let frames = band_frames(x);
    let per_ms = f64::from(SAMPLE_RATE) / STEP as f64 / 1000.0;
    let beats: Vec<[f32; BANDS]> = (line.first..=line.last)
        .map(|i| {
            let from = (line.at(i) * per_ms) as usize;
            let to = ((line.at(i) + line.step_ms) * per_ms) as usize;
            let slice = frames.get(from..to.max(from + 1).min(frames.len()));
            let mut mean = [0f32; BANDS];
            if let Some(s) = slice.filter(|s| !s.is_empty()) {
                for f in s {
                    for (m, v) in mean.iter_mut().zip(f) {
                        *m += v / s.len() as f32;
                    }
                }
            }
            mean
        })
        .collect();
    if beats.len() < 8 * SPAN {
        return None;
    }
    let mean_of = |from: usize| {
        let mut m = [0f32; BANDS];
        for b in &beats[from..from + SPAN] {
            for (a, v) in m.iter_mut().zip(b) {
                *a += v / SPAN as f32;
            }
        }
        m
    };
    // How much the sound changes at each beat; only where it changes most
    // (a boundary is a peak: the change is spread over the neighbours too).
    let mut change = vec![0f64; beats.len()];
    for (k, c) in change
        .iter_mut()
        .enumerate()
        .take(beats.len() - SPAN)
        .skip(SPAN)
    {
        let (before, after) = (mean_of(k - SPAN), mean_of(k));
        let squares: f32 = before
            .iter()
            .zip(&after)
            .map(|(a, b)| (a - b) * (a - b))
            .sum();
        *c = f64::from(squares.sqrt());
    }
    let mut score = [0f64; 4];
    for k in 1..change.len() - 1 {
        if change[k] > change[k - 1] && change[k] >= change[k + 1] {
            score[k % 4] += change[k];
        }
    }
    let total: f64 = score.iter().sum();
    (total > 0.0).then(|| score.map(|s| s / total))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 60 s at 120 BPM: noise bursts on every beat, and a bright tone that
    /// comes and goes every 8 beats, starting on a beat with `phase`.
    fn track(phase: usize) -> Vec<f32> {
        let rate = SAMPLE_RATE as usize;
        let beat = rate / 2;
        let mut x = vec![0f32; rate * 60];
        let mut seed = 1u32;
        for (n, v) in x.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 16) as f32 / 32_768.0 - 1.0;
            let k = n / beat;
            let within = (n % beat) as f32 / beat as f32;
            *v += noise * 0.1 * (-within * 8.0).exp();
            if k >= phase + 8 && ((k - phase) / 8) % 2 == 1 {
                *v += (n as f32 * 0.9).sin() * 0.3;
            }
        }
        x
    }

    #[test]
    fn the_bar_start_is_where_new_sound_comes_in() {
        let line = Line {
            step_ms: 500.0,
            offset_ms: 0.0,
            first: 0,
            last: 118,
        };
        for phase in 0..4 {
            let s = phase_scores(&track(phase), &line).unwrap();
            let best = (0..4).max_by(|&a, &b| s[a].total_cmp(&s[b])).unwrap();
            assert_eq!(best, phase, "{s:?}");
        }
    }

    #[test]
    fn a_short_track_gives_no_answer() {
        let line = Line {
            step_ms: 500.0,
            offset_ms: 0.0,
            first: 0,
            last: 10,
        };
        assert!(phase_scores(&[0.0; 22_050], &line).is_none());
    }
}
