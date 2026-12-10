//! Beatgrid editing. A grid is edited as a list of beats (time + which beat
//! of the bar), then stored compactly again as markers: one per stretch of
//! steady tempo, so a steady grid stays a single marker.
//!
//! The player's window has a small copy of the reading half (to show loop
//! lengths and the grid's tempo): `src/lib/features/player/grid.ts`.

use crate::model::BeatMarker;

const BEATS_PER_BAR: i64 = 4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beat {
    /// Position in ms.
    pub t: f64,
    /// Beat of the bar, 1-based (1 = downbeat).
    pub n: i64,
}

/// Round half up, as JavaScript's `Math.round` does (the rules were written
/// there; `f64::round` rounds halves away from zero instead).
pub(super) fn round_half_up(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn per_bar(m: &BeatMarker) -> i64 {
    if m.beats_per_bar == 0 {
        BEATS_PER_BAR
    } else {
        i64::from(m.beats_per_bar)
    }
}

/// Every beat of a grid until `duration_ms` (the first marker's tempo also
/// runs back to the start of the track).
pub fn expand_grid(grid: &[BeatMarker], duration_ms: f64) -> Vec<Beat> {
    let mut markers: Vec<&BeatMarker> = grid.iter().filter(|m| m.bpm > 1.0).collect();
    markers.sort_by(|a, b| a.position_ms.total_cmp(&b.position_ms));
    let mut beats = Vec::new();
    let Some(first) = markers.first() else {
        return beats;
    };
    let bpb = per_bar(first);
    let step0 = 60_000.0 / first.bpm;
    let before = (first.position_ms / step0).floor() as i64;
    for k in (1..=before).rev() {
        beats.push(Beat {
            t: first.position_ms - k as f64 * step0,
            n: (i64::from(first.beat_number) - 1 - k).rem_euclid(bpb) + 1,
        });
    }
    for (i, m) in markers.iter().enumerate() {
        let step = 60_000.0 / m.bpm;
        // Within a quarter beat of the next marker: that marker's beat (a
        // tempo that doesn't quite reach it), not a beat of its own.
        let end = match markers.get(i + 1) {
            Some(next) => next.position_ms - step * 0.25,
            None => duration_ms - step * 0.01,
        };
        let per = per_bar(m);
        for k in 0i64.. {
            let t = m.position_ms + k as f64 * step;
            // A NaN also stops, instead of looping for ever.
            if t >= end || t.is_nan() || end.is_nan() {
                break;
            }
            beats.push(Beat {
                t,
                n: (i64::from(m.beat_number) - 1 + k).rem_euclid(per) + 1,
            });
        }
    }
    beats
}

/// Beats back to markers: a new marker wherever the tempo changes.
pub fn to_markers(beats: &[Beat]) -> Vec<BeatMarker> {
    let mut out = Vec::new();
    // The marker being extended: (its first beat, step, beats so far).
    let mut run: Option<(f64, f64, f64)> = None;
    for (i, b) in beats.iter().enumerate() {
        let next = beats.get(i + 1);
        let step = match next {
            Some(next) => next.t - b.t,
            None => run.map_or(500.0, |r| r.1),
        };
        if let Some((t, run_step, count)) = run.as_mut() {
            *count += 1.0;
            // Still on the run's tempo: this beat is where the run predicts
            // and the gap to the next one is the same (within 0.5 ms).
            if (*t + *count * *run_step - b.t).abs() < 0.5
                && (next.is_none() || (step - *run_step).abs() < 0.5)
            {
                continue;
            }
        }
        if step <= 0.0 {
            continue;
        }
        run = Some((b.t, step, 0.0));
        out.push(BeatMarker {
            position_ms: round_half_up(b.t * 1000.0) / 1000.0,
            bpm: round_half_up(60_000.0 / step * 10_000.0) / 10_000.0,
            beats_per_bar: BEATS_PER_BAR as u8,
            beat_number: b.n as u8,
        });
    }
    out
}

/// Index of the beat nearest to `ms` (None if there are no beats).
pub fn nearest_beat(beats: &[Beat], ms: f64) -> Option<usize> {
    if beats.is_empty() {
        return None;
    }
    // The first beat at or after `ms` (the last one if there is none).
    let lo = beats.partition_point(|b| b.t < ms).min(beats.len() - 1);
    if lo > 0 && (beats[lo - 1].t - ms).abs() < (beats[lo].t - ms).abs() {
        return Some(lo - 1);
    }
    Some(lo)
}

/// Fractional beat number at `ms` (interpolated between beats, extrapolated
/// outside the grid); None without a grid.
pub fn beat_index_at(beats: &[Beat], ms: f64) -> Option<f64> {
    if beats.len() < 2 {
        return None;
    }
    let mut k = nearest_beat(beats, ms)?;
    if beats[k].t > ms {
        k = k.saturating_sub(1);
    }
    let k = k.min(beats.len() - 2);
    Some(k as f64 + (ms - beats[k].t) / (beats[k + 1].t - beats[k].t))
}

/// The position (ms) of fractional beat number `b` (see [`beat_index_at`]).
/// Needs at least two beats.
pub fn ms_at_beat_index(beats: &[Beat], b: f64) -> f64 {
    let k = (b.floor().max(0.0) as usize).min(beats.len() - 2);
    beats[k].t + (b - k as f64) * (beats[k + 1].t - beats[k].t)
}

/// Move the whole grid by `ms`.
pub fn shift_grid(beats: &[Beat], ms: f64) -> Vec<Beat> {
    beats
        .iter()
        .map(|b| Beat {
            t: b.t + ms,
            n: b.n,
        })
        .collect()
}

/// Put a downbeat (beat 1) exactly at `ms`: the nearest beat moves there,
/// the grid moves with it, and bars are counted from it.
pub fn set_downbeat(beats: &[Beat], ms: f64) -> Vec<Beat> {
    let Some(k) = nearest_beat(beats, ms) else {
        return Vec::new();
    };
    let d = ms - beats[k].t;
    beats
        .iter()
        .enumerate()
        .map(|(i, b)| Beat {
            t: b.t + d,
            n: (i as i64 - k as i64).rem_euclid(BEATS_PER_BAR) + 1,
        })
        .collect()
}

/// A steady grid at `bpm`, anchored on the beat nearest `anchor_ms` (which
/// keeps its place and bar position), covering the whole track.
pub fn steady_grid(beats: &[Beat], anchor_ms: f64, bpm: f64, duration_ms: f64) -> Vec<Beat> {
    let anchor = match nearest_beat(beats, anchor_ms) {
        Some(k) => beats[k],
        None => Beat { t: anchor_ms, n: 1 },
    };
    let step = 60_000.0 / bpm;
    let mut out = Vec::new();
    let first = -((anchor.t / step).floor() as i64);
    for i in first.. {
        let t = anchor.t + i as f64 * step;
        if t >= duration_ms || t.is_nan() || duration_ms.is_nan() {
            break;
        }
        out.push(Beat {
            t,
            n: (anchor.n - 1 + i).rem_euclid(BEATS_PER_BAR) + 1,
        });
    }
    out
}

/// The grid's tempo around `ms`: from the median of up to 8 beat intervals
/// on each side, so one odd interval (a marker moved by hand) doesn't change
/// it. Matches the audio engine's sync.
pub fn bpm_at(beats: &[Beat], ms: f64) -> Option<f64> {
    let k = nearest_beat(beats, ms)?;
    if beats.len() < 2 {
        return None;
    }
    let mut lens: Vec<f64> = (k.saturating_sub(8)..(beats.len() - 1).min(k + 9))
        .map(|j| beats[j + 1].t - beats[j].t)
        .filter(|len| *len > 0.0)
        .collect();
    if lens.is_empty() {
        return None;
    }
    lens.sort_by(f64::total_cmp);
    Some(60_000.0 / lens[lens.len() / 2])
}

/// The marker beat nearest to `ms` if one is within `max_ms`, else `ms`.
pub fn snap_to_beat(grid: &[BeatMarker], ms: f64, max_ms: f64) -> f64 {
    let mut best = ms;
    let mut best_dist = max_ms;
    for (k, m) in grid.iter().enumerate() {
        let step = 60_000.0 / m.bpm;
        let end = grid.get(k + 1).map_or(f64::INFINITY, |n| n.position_ms);
        let n = round_half_up((ms - m.position_ms) / step);
        let t = m.position_ms + n * step;
        if t >= m.position_ms && t < end && (t - ms).abs() <= best_dist {
            best = t;
            best_dist = (t - ms).abs();
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(position_ms: f64, bpm: f64) -> BeatMarker {
        BeatMarker {
            position_ms,
            bpm,
            beats_per_bar: 4,
            beat_number: 1,
        }
    }

    #[test]
    fn a_steady_grid_round_trips_as_one_marker() {
        let beats = expand_grid(&[marker(1000.0, 120.0)], 10_000.0);
        // Two beats before the first marker, counted backwards: 3, 4, 1...
        assert_eq!((beats[0].t, beats[0].n), (0.0, 3));
        assert_eq!((beats[2].t, beats[2].n), (1000.0, 1));
        let markers = to_markers(&beats);
        assert_eq!(markers.len(), 1);
        assert_eq!((markers[0].position_ms, markers[0].bpm), (0.0, 120.0));
    }

    #[test]
    fn tempo_changes_get_their_own_marker() {
        let beats = expand_grid(&[marker(0.0, 120.0), marker(4000.0, 100.0)], 8000.0);
        let markers = to_markers(&beats);
        assert_eq!(markers.len(), 2);
        assert_eq!((markers[1].position_ms, markers[1].bpm), (4000.0, 100.0));
        assert!((bpm_at(&beats, 7000.0).unwrap() - 100.0).abs() < 1e-9);
    }

    #[test]
    fn beat_numbers_between_and_outside_beats() {
        let beats = expand_grid(&[marker(0.0, 120.0)], 4000.0);
        assert_eq!(beat_index_at(&beats, 750.0), Some(1.5));
        assert_eq!(beat_index_at(&beats, -250.0), Some(-0.5));
        assert_eq!(ms_at_beat_index(&beats, 1.5), 750.0);
        assert_eq!(nearest_beat(&beats, 760.0), Some(2));
        assert_eq!(nearest_beat(&beats, 99_000.0), Some(beats.len() - 1));
    }

    #[test]
    fn downbeat_and_steady_grid() {
        let beats = expand_grid(&[marker(0.0, 120.0)], 4000.0);
        let moved = set_downbeat(&beats, 1100.0);
        assert_eq!((moved[2].t, moved[2].n), (1100.0, 1));
        assert_eq!(moved[0].n, 3);
        let steady = steady_grid(&beats, 1000.0, 60.0, 4000.0);
        assert_eq!(
            steady.iter().map(|b| b.t).collect::<Vec<_>>(),
            [0.0, 1000.0, 2000.0, 3000.0]
        );
    }

    #[test]
    fn snapping_to_marker_beats() {
        let grid = [marker(100.0, 120.0)];
        assert_eq!(snap_to_beat(&grid, 650.0, 120.0), 600.0);
        assert_eq!(snap_to_beat(&grid, 850.0, 120.0), 850.0);
        assert_eq!(snap_to_beat(&[], 850.0, 120.0), 850.0);
    }
}
