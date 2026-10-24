//! From detected beats to a DJ beatgrid.
//!
//! A beat tracker's output (e.g. a neural model's, which only knows beats
//! to within ~20 ms) becomes one straight grid, the way DJ apps store
//! them, in three steps:
//!
//! 1. [`fit`]: a constant tempo and phase through the beats, by least
//!    squares on (beat number, time). The beats are numbered with the
//!    current fit, starting with the first 16 and refitting as the span
//!    doubles, so a slightly wrong beat length can't shift the numbering of
//!    later beats; beats more than a quarter beat off the line (fills,
//!    breakdowns) are left out.
//! 2. [`bar_phase`]: which beat of the grid starts a bar, from where most
//!    detected downbeats fall.
//! 3. [`refine`] (needs the audio): each grid beat is moved to the
//!    strongest kick-drum attack within ±[`REFINE_WINDOW_MS`] and the line is
//!    refitted through those, weighted by how clear each attack is, which
//!    fixes the phase to the millisecond and any drift over a long track.

use crate::model::BeatMarker;

/// A straight grid: beat `i` (from `first` to `last`) is at
/// `offset_ms + i * step_ms`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub step_ms: f64,
    pub offset_ms: f64,
    pub first: i64,
    pub last: i64,
}

impl Line {
    pub fn bpm(&self) -> f64 {
        60_000.0 / self.step_ms
    }

    pub fn at(&self, i: i64) -> f64 {
        self.offset_ms + i as f64 * self.step_ms
    }

    pub fn beats(&self) -> Vec<f64> {
        (self.first..=self.last).map(|i| self.at(i)).collect()
    }

    /// The grid as the model stores it: one marker on its first beat.
    /// `bar_phase` is the beat (counted from `first`) that starts a bar.
    pub fn marker(&self, bar_phase: usize) -> BeatMarker {
        let number = (4 - bar_phase % 4) % 4 + 1;
        BeatMarker {
            position_ms: self.at(self.first),
            bpm: self.bpm(),
            beats_per_bar: 4,
            beat_number: number as u8,
        }
    }
}

/// Least squares fit of `y = offset + slope * x`, with weights.
fn weighted_line(points: &[(f64, f64, f64)]) -> Option<(f64, f64)> {
    let w: f64 = points.iter().map(|p| p.2).sum();
    if points.len() < 2 || w <= 0.0 {
        return None;
    }
    let mx = points.iter().map(|p| p.2 * p.0).sum::<f64>() / w;
    let my = points.iter().map(|p| p.2 * p.1).sum::<f64>() / w;
    let sxx: f64 = points.iter().map(|p| p.2 * (p.0 - mx).powi(2)).sum();
    let sxy: f64 = points.iter().map(|p| p.2 * (p.0 - mx) * (p.1 - my)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let slope = sxy / sxx;
    Some((my - slope * mx, slope))
}

/// Step 1: a straight grid through detected beats (ms, any order).
pub fn fit(beats_ms: &[f64]) -> Option<Line> {
    let mut t: Vec<f64> = beats_ms.to_vec();
    t.sort_by(f64::total_cmp);
    if t.len() < 8 {
        return None;
    }
    let mut gaps: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let mut step = gaps[gaps.len() / 2];
    if step <= 0.0 {
        return None;
    }
    let mut offset = t[0];
    let index = |x: f64, offset: f64, step: f64| ((x - offset) / step).round();
    let mut keep = vec![true; t.len()];
    let mut span = 16.0;
    loop {
        let points: Vec<(f64, f64, f64)> = t
            .iter()
            .zip(&keep)
            .filter(|&(&x, &k)| k && index(x, offset, step) < span)
            .map(|(&x, _)| (index(x, offset, step), x, 1.0))
            .collect();
        if points.len() >= 4
            && let Some((o, s)) = weighted_line(&points)
            && s > 0.0
        {
            (offset, step) = (o, s);
        }
        for (x, k) in t.iter().zip(keep.iter_mut()) {
            let i = index(*x, offset, step);
            *k = (x - (offset + i * step)).abs() < step / 4.0;
        }
        let last = index(t[t.len() - 1], offset, step);
        if span >= last {
            break;
        }
        span *= 2.0;
    }
    let kept: Vec<i64> = t
        .iter()
        .zip(&keep)
        .filter(|&(_, &k)| k)
        .map(|(&x, _)| index(x, offset, step) as i64)
        .collect();
    Some(Line {
        step_ms: step,
        offset_ms: offset,
        first: *kept.iter().min()?,
        last: *kept.iter().max()?,
    })
}

/// Step 2: of the four ways to group the grid's beats into bars, the one
/// that puts the most detected downbeats on a bar line, as the beat
/// (counted from `line.first`) that starts a bar. `None` without any.
pub fn bar_phase(line: &Line, downbeats_ms: &[f64]) -> Option<usize> {
    let mut votes = [0usize; 4];
    for &d in downbeats_ms {
        let i = ((d - line.offset_ms) / line.step_ms).round() as i64;
        if (line.first..=line.last).contains(&i) && (line.at(i) - d).abs() < line.step_ms / 4.0 {
            votes[(i - line.first).rem_euclid(4) as usize] += 1;
        }
    }
    let best = (0..4).max_by_key(|&p| votes[p])?;
    (votes[best] > 0).then_some(best)
}

/// How far (ms) [`refine`] may move the grid: covers a beat tracker's
/// error and an MP3 decoder that drops the encoder delay (up to ~50 ms).
pub const REFINE_SHIFT_MS: f64 = 60.0;

/// How far [`refine`] may change the tempo, as a fraction (±0.04%, about
/// ±0.05 BPM at 128).
pub const REFINE_TEMPO: f64 = 0.0004;

/// Kick-drum attack strength, one value per millisecond: the mono mix,
/// low-passed (two biquads at 150 Hz) to the kick's range, its energy over
/// the last [`KICK_SMOOTH_MS`] (one cycle of a 60 Hz kick is 16 ms, so a
/// shorter window wobbles with the wave itself) on a log scale, and how
/// much that rose over the last [`KICK_RISE_MS`] (falls count as 0).
pub fn kick_onsets(stereo: &[i16], sample_rate: u32) -> Vec<f32> {
    let rate = f64::from(sample_rate);
    let mut filters = [Biquad::lowpass(150.0, rate), Biquad::lowpass(150.0, rate)];
    let per_ms = (rate / 1000.0).max(1.0);
    let mut energy = Vec::with_capacity((stereo.len() as f64 / 2.0 / per_ms) as usize + 1);
    let (mut sum, mut n, mut next) = (0.0f64, 0usize, per_ms);
    for (k, frame) in stereo.chunks_exact(2).enumerate() {
        let mut x = (f64::from(frame[0]) + f64::from(frame[1])) / 65_536.0;
        for f in &mut filters {
            x = f.run(x);
        }
        sum += x * x;
        n += 1;
        if (k + 1) as f64 >= next {
            energy.push((sum / n as f64 + 1e-10).ln() as f32);
            (sum, n) = (0.0, 0);
            next += per_ms;
        }
    }
    // `energy` holds each millisecond's log energy; smooth in the linear
    // domain over the window, then back to log.
    let linear: Vec<f64> = energy.iter().map(|e| f64::from(*e).exp()).collect();
    let mut smooth = vec![0.0f32; linear.len()];
    let mut acc = 0.0;
    for i in 0..linear.len() {
        acc += linear[i];
        if i >= KICK_SMOOTH_MS {
            acc -= linear[i - KICK_SMOOTH_MS];
        }
        smooth[i] = (acc.max(0.0) / KICK_SMOOTH_MS as f64 + 1e-10).ln() as f32;
    }
    let mut rise = vec![0.0f32; smooth.len()];
    for i in KICK_RISE_MS..smooth.len() {
        rise[i] = (smooth[i] - smooth[i - KICK_RISE_MS]).max(0.0);
    }
    rise
}

/// Energy window (ms) of [`kick_onsets`].
pub const KICK_SMOOTH_MS: usize = 10;
/// Rise span (ms) of [`kick_onsets`].
pub const KICK_RISE_MS: usize = 3;

/// Step 3: the grid moved onto the kick attacks in `onsets` (from
/// [`kick_onsets`]): of all grids within ±[`REFINE_SHIFT_MS`] and
/// ±[`REFINE_TEMPO`] of `line`, the one whose beats land on the most kick
/// energy, summed over every beat (single attacks are noisy; hundreds of
/// them together aren't). Tempo changes pivot on the middle beat, so they
/// don't move the grid as a whole.
pub fn refine(line: &Line, onsets: &[f32]) -> Line {
    if onsets.len() < 2 || line.last <= line.first {
        return *line;
    }
    let at = |ms: f64| -> f64 {
        if ms < 0.0 || ms >= (onsets.len() - 1) as f64 {
            return 0.0;
        }
        let i = ms.floor() as usize;
        let f = ms - i as f64;
        f64::from(onsets[i]) * (1.0 - f) + f64::from(onsets[i + 1]) * f
    };
    let mid = (line.first + line.last) / 2;
    let centre = line.at(mid);
    let mut best = (f64::MIN, centre, line.step_ms);
    const TEMPO_STEPS: i32 = 20;
    for j in -TEMPO_STEPS..=TEMPO_STEPS {
        let step = line.step_ms * (1.0 + REFINE_TEMPO * f64::from(j) / f64::from(TEMPO_STEPS));
        // Half-millisecond steps.
        let shifts = (REFINE_SHIFT_MS * 2.0) as i32;
        for d in -shifts..=shifts {
            let c = centre + f64::from(d) * 0.5;
            let score: f64 = (line.first..=line.last)
                .map(|i| at(c + (i - mid) as f64 * step))
                .sum();
            if score > best.0 {
                best = (score, c, step);
            }
        }
    }
    let (_, c, step) = best;
    Line {
        step_ms: step,
        offset_ms: c - mid as f64 * step,
        ..*line
    }
}

/// A second-order low-pass (RBJ cookbook, Q = 1/√2).
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn lowpass(hz: f64, rate: f64) -> Self {
        let w = 2.0 * std::f64::consts::PI * hz / rate;
        let alpha = w.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let cos = w.cos();
        let a0 = 1.0 + alpha;
        let b1 = (1.0 - cos) / a0;
        Biquad {
            b: [b1 / 2.0, b1, b1 / 2.0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_survives_a_rough_beat_length_on_long_tracks() {
        // 700 beats at 128.02 BPM on a 20 ms raster, two missed, one fill.
        let step = 60_000.0 / 128.02;
        let mut beats: Vec<f64> = (0..700)
            .map(|k| ((300.0 + k as f64 * step) / 20.0).round() * 20.0)
            .collect();
        beats.remove(400);
        beats.remove(100);
        beats.push(300.0 + 250.5 * step);
        let line = fit(&beats).unwrap();
        assert!((line.bpm() - 128.02).abs() < 0.01, "{}", line.bpm());
        assert_eq!((line.first, line.last), (0, 699));
        assert!((line.at(699) - (300.0 + 699.0 * step)).abs() < 5.0);
    }

    #[test]
    fn bars_start_where_most_downbeats_fall() {
        let line = Line {
            step_ms: 500.0,
            offset_ms: 100.0,
            first: 0,
            last: 63,
        };
        // Downbeats on beats 2, 6, 10, ... and one stray on beat 3.
        let mut downbeats: Vec<f64> = (0..16).map(|b| line.at(2 + 4 * b) + 8.0).collect();
        downbeats.push(line.at(3));
        assert_eq!(bar_phase(&line, &downbeats), Some(2));
        // The first beat is then beat 3 of its bar.
        assert_eq!(line.marker(2).beat_number, 3);
        assert_eq!(line.marker(0).beat_number, 1);
        assert_eq!(bar_phase(&line, &[]), None);
    }

    #[test]
    fn refine_moves_the_grid_onto_the_kicks() {
        // Kicks (short 60 Hz bursts) every 468.75 ms (128 BPM) from 1000 ms.
        let rate = 44_100u32;
        let step = 468.75;
        let mut stereo = vec![0i16; 2 * rate as usize * 20];
        let mut k = 0.0;
        while 1000.0 + k * step < 19_500.0 {
            let start = ((1000.0 + k * step) / 1000.0 * f64::from(rate)) as usize;
            for n in 0..(rate as usize / 10) {
                let env = (-(n as f64) / (f64::from(rate) * 0.03)).exp();
                let v = (env
                    * (2.0 * std::f64::consts::PI * 60.0 * n as f64 / f64::from(rate)).sin()
                    * 20_000.0) as i16;
                stereo[2 * (start + n)] = v;
                stereo[2 * (start + n) + 1] = v;
            }
            k += 1.0;
        }
        // A grid 45 ms late (as with an MP3 decoded without its encoder
        // delay) with a slightly wrong tempo.
        let rough = Line {
            step_ms: step * 1.0003,
            offset_ms: 1045.0,
            first: 0,
            last: (k as i64) - 1,
        };
        let onsets = kick_onsets(&stereo, rate);
        let fine = refine(&rough, &onsets);
        // Within a few ms of the kicks' start (the attack is detected a
        // little after the very first sample), on the right tempo.
        assert!((fine.at(0) - 1000.0).abs() < 4.0, "{}", fine.at(0));
        assert!((fine.step_ms - step).abs() < 0.05, "{}", fine.step_ms);
    }
}
