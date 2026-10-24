//! Sliding a grid onto the sound's own onsets.
//!
//! The beat model is good to about 20 ms; a track with a soft-attack kick
//! can sit 40 ms or more off, which shows plainly on the waveform. This
//! measures, in the audio itself, where the energy jumps near the grid's
//! beats, and says how far to slide the grid. It is applied only when the
//! slide is clearly needed (see [`MIN_SHIFT_MS`]): against the developer's
//! Rekordbox grids, sliding every grid made little difference, sliding the
//! ones this far off brought 19 more of 191 tracks within 20 ms.

use rustfft::{FftPlanner, num_complex::Complex};

use super::beats::SAMPLE_RATE;

/// Window and step of the flux measure, in samples at 22050 Hz (23 ms, 1.5 ms).
const WINDOW: usize = 512;
const STEP: usize = 32;
/// The largest slide looked for, each way (ms), and its step.
const REACH_MS: i64 = 60;
const SEARCH_STEP_MS: i64 = 2;
/// Slides shorter than this are left alone (ms).
pub const MIN_SHIFT_MS: f64 = 25.0;
/// The window sees an onset this long before it happens (ms): added to the
/// slide found.
const WINDOW_LEAD_MS: f64 = 9.0;
/// The stretch of the track measured (ms): after the intro, a minute or so.
const FROM_MS: f64 = 20_000.0;
const SPAN_MS: f64 = 70_000.0;

/// Spectral flux of `x` (22050 Hz mono), one value per [`STEP`] samples:
/// how much the spectrum grew since the frame before.
fn flux(x: &[f32]) -> Vec<f32> {
    let fft = FftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let window: Vec<f32> = (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos())
        .collect();
    let mut previous = vec![0f32; WINDOW / 2 + 1];
    let mut out = Vec::with_capacity(x.len() / STEP);
    let mut buf = vec![Complex::new(0f32, 0f32); WINDOW];
    for centre in (0..x.len()).step_by(STEP) {
        for (i, b) in buf.iter_mut().enumerate() {
            let at = (centre + i).checked_sub(WINDOW / 2);
            let s = at.and_then(|p| x.get(p)).copied().unwrap_or(0.0);
            *b = Complex::new(s * window[i], 0.0);
        }
        fft.process(&mut buf);
        let mut sum = 0f32;
        for (k, p) in previous.iter_mut().enumerate() {
            let level = (buf[k].norm() * 100.0).ln_1p();
            sum += (level - *p).max(0.0);
            *p = level;
        }
        out.push(sum);
    }
    out
}

/// How far (ms, later is positive) to slide a grid of beats at
/// `first_ms + n * period_ms` so it sits on the audio's onsets, or 0 if
/// that's under [`MIN_SHIFT_MS`] or the track is too short to tell.
pub fn shift_ms(x: &[f32], first_ms: f64, period_ms: f64) -> f64 {
    if period_ms.is_nan() || period_ms <= 0.0 || x.len() < SAMPLE_RATE as usize * 30 {
        return 0.0;
    }
    let flux = flux(x);
    let frames_per_ms = f64::from(SAMPLE_RATE) / STEP as f64 / 1000.0;
    let end_ms = (x.len() as f64 / f64::from(SAMPLE_RATE) * 1000.0).min(FROM_MS + SPAN_MS);
    let n0 = ((FROM_MS - first_ms) / period_ms).ceil().max(0.0) as i64;
    let n1 = ((end_ms - first_ms) / period_ms).floor() as i64 - 2;
    let score = |shift: i64| -> f32 {
        (n0..=n1)
            .filter_map(|n| {
                let at = (first_ms + n as f64 * period_ms + shift as f64) * frames_per_ms;
                let i = usize::try_from(at as i64).ok()?;
                flux.get(i..i + 3)?.iter().copied().reduce(f32::max)
            })
            .sum()
    };
    let best = (-REACH_MS..=REACH_MS)
        .step_by(SEARCH_STEP_MS as usize)
        .map(|s| (s, score(s)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |(s, _)| s) as f64;
    if best.abs() >= MIN_SHIFT_MS {
        best + WINDOW_LEAD_MS
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 40 s of 120 BPM clicks (a decaying 100 Hz burst) starting at `first_ms`.
    fn clicks(first_ms: f64) -> Vec<f32> {
        let rate = f64::from(SAMPLE_RATE);
        let mut x = vec![0f32; (rate * 40.0) as usize];
        let mut t = first_ms;
        while t < 40_000.0 {
            let s0 = (t / 1000.0 * rate) as usize;
            for k in 0..2000 {
                if let Some(v) = x.get_mut(s0 + k) {
                    let age = k as f32 / rate as f32;
                    *v += (std::f32::consts::TAU * 100.0 * age).sin() * (-age * 60.0).exp();
                }
            }
            t += 500.0;
        }
        x
    }

    #[test]
    fn a_grid_early_by_forty_ms_is_moved_later() {
        let x = clicks(40.0);
        let moved = shift_ms(&x, 0.0, 500.0);
        assert!((moved - 40.0).abs() <= 6.0, "{moved}");
    }

    #[test]
    fn a_grid_on_the_onsets_stays() {
        let x = clicks(10.0);
        assert_eq!(shift_ms(&x, 0.0, 500.0), 0.0);
    }

    #[test]
    fn a_short_track_is_left_alone() {
        assert_eq!(shift_ms(&[0.0; 1000], 0.0, 500.0), 0.0);
    }
}
