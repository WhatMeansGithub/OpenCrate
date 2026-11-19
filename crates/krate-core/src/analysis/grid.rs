//! From detected beats to a DJ beatgrid.
//!
//! A beat tracker's output (e.g. a neural model's, which only knows beats
//! to within ~20 ms) becomes one straight grid, the way DJ apps store
//! them:
//!
//! 1. [`fit`]: a constant tempo and phase through the beats, by least
//!    squares on (beat number, time). The beats are numbered with the
//!    current fit, starting with the first 16 and refitting as the span
//!    doubles, so a slightly wrong beat length can't shift the numbering of
//!    later beats; beats more than a quarter beat off the line (fills,
//!    breakdowns) are left out.
//! 2. [`bar_phase`]: which beat of the grid starts a bar, from where most
//!    detected downbeats fall.
//!
//! Tried and dropped (2026-10-24, see ROADMAP M3): moving the grid onto
//! the kick drum's attacks (low-passed energy rise) made it worse against
//! Rekordbox's grids, even when starting from Rekordbox's own.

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

    /// The same grid with its tempo halved or doubled until it lies in
    /// `lo..=hi` BPM (the user's BPM range). Halving the tempo keeps every
    /// second beat; doubling it adds a beat between each pair. Beat numbers
    /// are re-counted, the offset stays. A tempo that no halving or doubling
    /// brings into the range (the ranges are just under a factor of two
    /// wide), or a tempo of zero, leaves the line as it is.
    pub fn folded_into(mut self, lo: f64, hi: f64) -> Line {
        if !(lo > 0.0 && hi >= lo * 1.5 && self.step_ms > 0.0) {
            return self;
        }
        // The loop is bounded: each pass halves or doubles the tempo.
        for _ in 0..16 {
            let bpm = self.bpm();
            if bpm > hi {
                if bpm / 2.0 < lo {
                    break;
                }
                // Halve the tempo: twice the step, every second beat.
                self.step_ms *= 2.0;
                self.first = (self.first as f64 / 2.0).ceil() as i64;
                self.last = (self.last as f64 / 2.0).floor() as i64;
            } else if bpm < lo {
                if bpm * 2.0 > hi {
                    break;
                }
                self.step_ms /= 2.0;
                self.first *= 2;
                self.last *= 2;
            } else {
                break;
            }
        }
        self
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
///
/// The fit grows outwards from a starting stretch of 16 beats. A slow or
/// noisy intro (the model's first beats can be off by a third of a beat)
/// sends one that starts at the beginning of the track to the wrong tempo
/// (Laguna Deepcast Tool: 142.3 instead of 137), so it's also tried from
/// a quarter, half and three quarters in; the line that most beats sit on
/// wins, the first one unless another clearly beats it.
pub fn fit(beats_ms: &[f64]) -> Option<Line> {
    let mut t: Vec<f64> = beats_ms.to_vec();
    t.sort_by(f64::total_cmp);
    if t.len() < 8 {
        return None;
    }
    let mut best = fit_from(&t, 0)?;
    for quarter in 1..4 {
        let seed = t.len() * quarter / 4;
        if t.len() - seed < 16 {
            break;
        }
        if let Some(other) = fit_from(&t, seed)
            && other.1 as f64 > best.1 as f64 * 1.1
        {
            best = other;
        }
    }
    Some(best.0)
}

/// [`fit`] growing from the 16 beats from `seed` on (beat numbers count
/// from that beat, so earlier ones are negative). Also returns how many
/// beats sit on the line.
fn fit_from(t: &[f64], seed: usize) -> Option<(Line, usize)> {
    let mut gaps: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let mut step = gaps[gaps.len() / 2];
    if step <= 0.0 {
        return None;
    }
    let mut offset = t[seed];
    let index = |x: f64, offset: f64, step: f64| ((x - offset) / step).round();
    let mut keep = vec![true; t.len()];
    let mut span = 16.0;
    loop {
        let points: Vec<(f64, f64, f64)> = t
            .iter()
            .zip(&keep)
            .filter(|&(&x, &k)| k && index(x, offset, step).abs() < span)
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
        let reach = index(t[t.len() - 1], offset, step).max(-index(t[0], offset, step));
        if span >= reach {
            break;
        }
        span *= 2.0;
    }
    // The straight line is settled on the beats that really are on it: fills
    // and the odd stray detection (up to a quarter beat off) tilted it
    // before (130.00 BPM came out as 130.05, 100 ms adrift by the end).
    for _ in 0..4 {
        let residual =
            |x: f64, offset: f64, step: f64| x - (offset + index(x, offset, step) * step);
        let mut r: Vec<f64> = t
            .iter()
            .zip(&keep)
            .filter(|&(_, &k)| k)
            .map(|(&x, _)| residual(x, offset, step).abs())
            .collect();
        if r.len() < 8 {
            break;
        }
        r.sort_by(f64::total_cmp);
        let limit = (r[r.len() / 2] * 3.0).clamp(15.0, step / 4.0);
        let points: Vec<(f64, f64, f64)> = t
            .iter()
            .filter(|&&x| residual(x, offset, step).abs() < limit)
            .map(|&x| (index(x, offset, step), x, 1.0))
            .collect();
        match weighted_line(&points) {
            Some((o, s)) if points.len() >= 8 && s > 0.0 => (offset, step) = (o, s),
            _ => break,
        }
        for (x, k) in t.iter().zip(keep.iter_mut()) {
            *k = residual(*x, offset, step).abs() < limit;
        }
    }
    let points: Vec<(f64, f64)> = t
        .iter()
        .zip(&keep)
        .filter(|&(_, &k)| k)
        .map(|(&x, _)| (index(x, offset, step), x))
        .collect();
    (offset, step) = snap_tempo(&points, offset, step);
    let kept: Vec<i64> = t
        .iter()
        .zip(&keep)
        .filter(|&(_, &k)| k)
        .map(|(&x, _)| index(x, offset, step) as i64)
        .collect();
    let line = Line {
        step_ms: step,
        offset_ms: offset,
        first: *kept.iter().min()?,
        last: *kept.iter().max()?,
    };
    Some((line, kept.len()))
}

/// Biggest drift (ms) between the start and the end of the track that a
/// rounded tempo may add (what Mixxx allows: 25 ms still sounds together).
const SNAP_DRIFT_MS: f64 = 25.0;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// Round the tempo to a whole BPM (else a half, else a quarter) when the
/// beats stay on that grid from start to end, as DJ apps do: tracks made
/// in a DAW are at whole tempos (85% of the developer's Rekordbox tempos
/// are), and a fit alone can be 0.02 off. Real fractional tempos (139.98)
/// stay, because the drift test fails. Returns `(offset, step)`.
fn snap_tempo(points: &[(f64, f64)], offset: f64, step: f64) -> (f64, f64) {
    let spread = |o: f64, s: f64| {
        let res: Vec<f64> = points.iter().map(|&(i, x)| x - (o + i * s)).collect();
        let n = (res.len() / 10).max(4).min(res.len());
        let drift = (median(res[..n].to_vec()) - median(res[res.len() - n..].to_vec())).abs();
        (drift, median(res.iter().map(|r| r.abs()).collect()))
    };
    if points.len() < 16 {
        return (offset, step);
    }
    let (_, base) = spread(offset, step);
    let bpm = 60_000.0 / step;
    for unit in [1.0, 2.0, 4.0] {
        let rounded = (bpm * unit).round() / unit;
        if rounded <= 0.0 {
            continue;
        }
        let s = 60_000.0 / rounded;
        let o = median(points.iter().map(|&(i, x)| x - i * s).collect());
        let (drift, typical) = spread(o, s);
        if drift <= SNAP_DRIFT_MS && typical <= base + 3.0 {
            return (o, s);
        }
    }
    (offset, step)
}

/// Step 2: how the detected downbeats vote for each of the four ways to
/// group the grid's beats into bars (as the beat, counted from
/// `line.first`, that starts a bar); fractions that add up to 1, or `None`
/// without any downbeat on the grid.
pub fn phase_votes(line: &Line, downbeats_ms: &[f64]) -> Option<[f64; 4]> {
    let mut votes = [0usize; 4];
    for &d in downbeats_ms {
        let i = ((d - line.offset_ms) / line.step_ms).round() as i64;
        if (line.first..=line.last).contains(&i) && (line.at(i) - d).abs() < line.step_ms / 4.0 {
            votes[(i - line.first).rem_euclid(4) as usize] += 1;
        }
    }
    let total: usize = votes.iter().sum();
    (total > 0).then(|| votes.map(|v| v as f64 / total as f64))
}

/// The grouping that puts the most detected downbeats on a bar line.
pub fn bar_phase(line: &Line, downbeats_ms: &[f64]) -> Option<usize> {
    let votes = phase_votes(line, downbeats_ms)?;
    (0..4).max_by(|&a, &b| votes[a].total_cmp(&votes[b]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_moves_half_and_double_tempos_into_the_range() {
        let line = |bpm: f64| Line {
            step_ms: 60_000.0 / bpm,
            offset_ms: 100.0,
            first: 0,
            last: 200,
        };
        // 70 BPM in a 98-195 range is really 140.
        let f = line(70.0).folded_into(98.0, 195.0);
        assert!((f.bpm() - 140.0).abs() < 1e-9);
        assert_eq!((f.first, f.last), (0, 400));
        assert!((f.at(2) - line(70.0).at(1)).abs() < 1e-9);
        // 170 BPM in 58-115 is 85, keeping every second beat.
        let f = line(170.0).folded_into(58.0, 115.0);
        assert!((f.bpm() - 85.0).abs() < 1e-9);
        assert_eq!((f.first, f.last), (0, 100));
        assert!((f.at(1) - line(170.0).at(2)).abs() < 1e-9);
        // Already inside: untouched. A range under a factor of two: untouched.
        assert_eq!(line(128.0).folded_into(78.0, 155.0), line(128.0));
        assert_eq!(line(200.0).folded_into(130.0, 190.0), line(200.0));
    }

    #[test]
    fn a_rounded_tempo_is_kept_only_when_the_beats_agree() {
        // 130.02 BPM detected for a track that is really 130: rounded.
        let beats = |bpm: f64| -> Vec<f64> {
            (0..600)
                .map(|k| 500.0 + k as f64 * 60_000.0 / bpm + ((k * 37) % 11) as f64 - 5.0)
                .collect()
        };
        assert!((fit(&beats(130.0)).unwrap().bpm() - 130.0).abs() < 0.0001);
        // 139.98 over 600 beats drifts 37 ms against 140.00: stays.
        let bpm = fit(&beats(139.98)).unwrap().bpm();
        assert!((bpm - 139.98).abs() < 0.01, "{bpm}");
    }

    #[test]
    fn a_messy_intro_does_not_decide_the_tempo() {
        // 137 BPM for 600 beats, but the first 24 detections wander by up
        // to a third of a beat (a slow, soft intro).
        let step = 60_000.0 / 137.0;
        let beats: Vec<f64> = (0..600)
            .map(|k| {
                let noise = ((k * 37) % 11) as f64 - 5.0;
                let wander = if k < 24 {
                    ((k * 7) % 5) as f64 * step / 12.0
                } else {
                    0.0
                };
                500.0 + k as f64 * step + noise + wander
            })
            .collect();
        let bpm = fit(&beats).unwrap().bpm();
        assert!((bpm - 137.0).abs() < 0.01, "{bpm}");
    }

    #[test]
    fn stray_beats_near_the_line_do_not_tilt_it() {
        // 130 BPM, 600 beats ±10 ms of noise; the first ones sit a fifth of
        // a beat late (a slow intro), so a plain fit would tilt the tempo.
        let step = 60_000.0 / 130.0;
        let beats: Vec<f64> = (0..600)
            .map(|k| {
                let noise = ((k * 37) % 21) as f64 - 10.0;
                let late = if k < 12 { step / 5.0 } else { 0.0 };
                500.0 + k as f64 * step + noise + late
            })
            .collect();
        let line = fit(&beats).unwrap();
        assert!((line.bpm() - 130.0).abs() < 0.005, "{}", line.bpm());
    }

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
}
