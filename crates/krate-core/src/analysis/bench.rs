//! Analysis benchmark: how close an analyser's tempo, beats, downbeats and
//! key come to a reference library's.
//!
//! Both sides are lists of [`TrackAnalysis`] (one JSON object per line), so
//! any analyser can be measured - a candidate engine's own command-line
//! tool, OpenCrate's analyser later, or another DJ app's library read with
//! [`from_library`]. Tracks are matched by file path.
//!
//! The measures are the usual ones in music research, plus what a DJ grid
//! needs:
//! - **Tempo:** exact (within 0.05 BPM), close (within 4%), and
//!   double / half tempo errors (within 4% of 2× or ½×).
//! - **Beats / downbeats:** F-measure with a ±70 ms window (the MIREX
//!   standard), and how many matched beats lie within 10 and 20 ms, which
//!   is what lining up two tracks needs. The signed median offset shows a
//!   constant shift (MP3 decoders disagree by up to ~50 ms, see
//!   `audio::mp3`), so results are also split by file type.
//! - **Key:** the MIREX weighted score: same key 1, a fifth apart 0.5,
//!   relative major/minor 0.3, parallel major/minor 0.2, else 0.
//!
//! The reference is only as good as its analysis: Rekordbox's own grids
//! have wrong downbeats too, so a "miss" can be the reference's.

use std::collections::HashMap;
use std::io::{BufRead, Write};

use serde::{Deserialize, Serialize};

use crate::convert::keys::engine_key_index;
use crate::convert::rekordbox_anlz::grid_beats;
use crate::model::{ParsedLibrary, Track};
use crate::sync::identity::path_key;
use crate::{Error, Result};

/// Beat matching window (ms), as in MIREX beat tracking.
pub const BEAT_WINDOW_MS: f64 = 70.0;

/// What an analyser found in one track. Times are milliseconds from the
/// start of the file, as decoded.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackAnalysis {
    pub location: String,
    #[serde(default)]
    pub bpm: Option<f64>,
    /// Every beat, in order.
    #[serde(default)]
    pub beats: Vec<f64>,
    /// The beats that start a bar; empty if the analyser doesn't say.
    #[serde(default)]
    pub downbeats: Vec<f64>,
    /// Any notation `convert::keys` reads ("Am", "F#", "8A", "1m", ...).
    #[serde(default)]
    pub key: Option<String>,
}

/// A library's analysis as the reference (or as a candidate): every track
/// with a beatgrid, its beats taken from the grid until the end of the track.
pub fn from_library(parsed: &ParsedLibrary) -> Vec<TrackAnalysis> {
    parsed
        .tracks
        .iter()
        .filter_map(|(_, t)| from_track(t))
        .collect()
}

fn from_track(t: &Track) -> Option<TrackAnalysis> {
    let duration = t.duration_ms?;
    if t.beatgrid.is_empty() {
        return None;
    }
    let beats = grid_beats(&t.beatgrid, duration);
    Some(TrackAnalysis {
        location: t.location.clone(),
        bpm: t.bpm.or_else(|| t.beatgrid.first().map(|m| m.bpm)),
        beats: beats.iter().map(|b| f64::from(b.time)).collect(),
        downbeats: beats
            .iter()
            .filter(|b| b.beat_number == 1)
            .map(|b| f64::from(b.time))
            .collect(),
        key: t.musical_key.clone().filter(|k| !k.trim().is_empty()),
    })
}

/// Read analyses written one JSON object per line (blank lines skipped).
pub fn read_jsonl(r: impl BufRead) -> Result<Vec<TrackAnalysis>> {
    let mut out = Vec::new();
    for (n, line) in r.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let a = serde_json::from_str(&line)
            .map_err(|e| Error::Unsupported(format!("line {}: {e}", n + 1)))?;
        out.push(a);
    }
    Ok(out)
}

pub fn write_jsonl(w: &mut impl Write, analyses: &[TrackAnalysis]) -> Result<()> {
    for a in analyses {
        writeln!(w, "{}", serde_json::to_string(a)?)?;
    }
    Ok(())
}

/// One track's scores. `None` where either side has nothing to compare.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TrackScore {
    pub location: String,
    /// Lower-case file extension ("mp3", "aiff", ...).
    pub format: String,
    pub reference_bpm: Option<f64>,
    pub estimated_bpm: Option<f64>,
    pub tempo: Option<Tempo>,
    pub beats: Option<Beats>,
    pub downbeats: Option<Beats>,
    pub key: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Tempo {
    /// Within 0.05 BPM.
    Exact,
    /// Within 4%.
    Close,
    /// Within 4% of double or half the tempo.
    DoubleOrHalf,
    Wrong,
}

/// How well one list of beats matches another.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Beats {
    /// F-measure within ±[`BEAT_WINDOW_MS`], 0-1.
    pub f_measure: f64,
    /// Matched beats (estimate minus reference), ms.
    pub offsets: Vec<f64>,
}

pub fn tempo(reference: f64, estimate: f64) -> Tempo {
    let near = |target: f64| (estimate - target).abs() <= target * 0.04;
    if (estimate - reference).abs() <= 0.05 {
        Tempo::Exact
    } else if near(reference) {
        Tempo::Close
    } else if near(reference * 2.0) || near(reference / 2.0) {
        Tempo::DoubleOrHalf
    } else {
        Tempo::Wrong
    }
}

/// Match `estimate` to `reference` (both sorted, ms) within the time both
/// cover: each reference beat takes the nearest unused estimated beat
/// within the window. Beats are much further apart than the window, so
/// this greedy matching finds the same pairs as an optimal one.
pub fn match_beats(reference: &[f64], estimate: &[f64]) -> Beats {
    let (Some(&e0), Some(&e1)) = (estimate.first(), estimate.last()) else {
        return Beats::default();
    };
    let (Some(&r0), Some(&r1)) = (reference.first(), reference.last()) else {
        return Beats::default();
    };
    // Only where both have beats: a grid runs from the very start of the
    // file, a beat tracker usually starts at the music.
    let from = r0.max(e0) - BEAT_WINDOW_MS;
    let to = r1.min(e1) + BEAT_WINDOW_MS;
    let inside = |b: &&f64| (from..=to).contains(*b);
    let reference: Vec<f64> = reference.iter().filter(inside).copied().collect();
    let estimate: Vec<f64> = estimate.iter().filter(inside).copied().collect();
    if reference.is_empty() || estimate.is_empty() {
        return Beats::default();
    }
    let mut used = vec![false; estimate.len()];
    let mut offsets = Vec::new();
    let mut j = 0;
    for &r in &reference {
        while j < estimate.len() && estimate[j] < r - BEAT_WINDOW_MS {
            j += 1;
        }
        let best = (j..estimate.len())
            .take_while(|&k| estimate[k] <= r + BEAT_WINDOW_MS)
            .filter(|&k| !used[k])
            .min_by(|&a, &b| (estimate[a] - r).abs().total_cmp(&(estimate[b] - r).abs()));
        if let Some(k) = best {
            used[k] = true;
            offsets.push(estimate[k] - r);
        }
    }
    let hits = offsets.len() as f64;
    let precision = hits / estimate.len() as f64;
    let recall = hits / reference.len() as f64;
    let f_measure = if hits == 0.0 {
        0.0
    } else {
        2.0 * precision * recall / (precision + recall)
    };
    Beats { f_measure, offsets }
}

/// A key as (tonic pitch class 0-11 with C = 0, minor).
fn tonic_and_mode(key: &str) -> Option<(i32, bool)> {
    let index = engine_key_index(key)?;
    // Engine's index: position on the circle of fifths ×2, +1 for minor
    // (whose position is its relative major's).
    let major_tonic = (index / 2 * 7).rem_euclid(12);
    let minor = index % 2 == 1;
    Some(if minor {
        ((major_tonic - 3).rem_euclid(12), true)
    } else {
        (major_tonic, false)
    })
}

/// MIREX key score: 1 same, 0.5 a fifth apart (same mode), 0.3 relative,
/// 0.2 parallel, else 0. `None` if either key can't be read.
pub fn key_score(reference: &str, estimate: &str) -> Option<f64> {
    let (rt, rm) = tonic_and_mode(reference)?;
    let (et, em) = tonic_and_mode(estimate)?;
    let up = (et - rt).rem_euclid(12);
    Some(if rm == em {
        match up {
            0 => 1.0,
            5 | 7 => 0.5,
            _ => 0.0,
        }
    } else if (rm && up == 3) || (!rm && up == 9) {
        // A minor ↔ C major: the relative key.
        0.3
    } else if up == 0 {
        0.2
    } else {
        0.0
    })
}

fn format_of(location: &str) -> String {
    std::path::Path::new(location)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Score every reference track the estimate also has.
pub fn score(reference: &[TrackAnalysis], estimate: &[TrackAnalysis]) -> Vec<TrackScore> {
    let by_path: HashMap<String, &TrackAnalysis> = estimate
        .iter()
        .map(|e| (path_key(&e.location), e))
        .collect();
    reference
        .iter()
        .filter_map(|r| {
            let e = by_path.get(&path_key(&r.location))?;
            let both =
                |a: &[f64], b: &[f64]| (!a.is_empty() && !b.is_empty()).then(|| match_beats(a, b));
            Some(TrackScore {
                location: r.location.clone(),
                format: format_of(&r.location),
                reference_bpm: r.bpm,
                estimated_bpm: e.bpm,
                tempo: r.bpm.zip(e.bpm).map(|(r, e)| tempo(r, e)),
                beats: both(&r.beats, &e.beats),
                downbeats: both(&r.downbeats, &e.downbeats),
                key: r
                    .key
                    .as_deref()
                    .zip(e.key.as_deref())
                    .and_then(|(r, e)| key_score(r, e)),
            })
        })
        .collect()
}

/// Totals over a set of scored tracks (all, or one file type).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Summary {
    pub tracks: usize,
    pub tempo_scored: usize,
    pub tempo_exact: usize,
    pub tempo_close: usize,
    pub tempo_double_or_half: usize,
    pub beats_scored: usize,
    /// Mean beat F-measure.
    pub beat_f: f64,
    /// Share of matched beats within 10 / 20 ms.
    pub beats_within_10ms: f64,
    pub beats_within_20ms: f64,
    /// Median of all matched beats' signed offsets (estimate - reference).
    pub beat_median_offset_ms: f64,
    pub downbeats_scored: usize,
    pub downbeat_f: f64,
    pub keys_scored: usize,
    /// Mean MIREX key score.
    pub key_score: f64,
    pub keys_exact: usize,
}

pub fn summarize<'a>(scores: impl IntoIterator<Item = &'a TrackScore>) -> Summary {
    let mut s = Summary::default();
    let mut offsets: Vec<f64> = Vec::new();
    let (mut beat_f, mut downbeat_f, mut key) = (0.0, 0.0, 0.0);
    for t in scores {
        s.tracks += 1;
        if let Some(tempo) = t.tempo {
            s.tempo_scored += 1;
            match tempo {
                Tempo::Exact => s.tempo_exact += 1,
                Tempo::Close => s.tempo_close += 1,
                Tempo::DoubleOrHalf => s.tempo_double_or_half += 1,
                Tempo::Wrong => {}
            }
        }
        if let Some(b) = &t.beats {
            s.beats_scored += 1;
            beat_f += b.f_measure;
            offsets.extend(&b.offsets);
        }
        if let Some(b) = &t.downbeats {
            s.downbeats_scored += 1;
            downbeat_f += b.f_measure;
        }
        if let Some(k) = t.key {
            s.keys_scored += 1;
            key += k;
            if k == 1.0 {
                s.keys_exact += 1;
            }
        }
    }
    let mean = |sum: f64, n: usize| if n == 0 { 0.0 } else { sum / n as f64 };
    s.beat_f = mean(beat_f, s.beats_scored);
    s.downbeat_f = mean(downbeat_f, s.downbeats_scored);
    s.key_score = mean(key, s.keys_scored);
    let within = |ms: f64| {
        let n = offsets.iter().filter(|o| o.abs() <= ms).count();
        mean(n as f64, offsets.len())
    };
    s.beats_within_10ms = within(10.0);
    s.beats_within_20ms = within(20.0);
    offsets.sort_by(f64::total_cmp);
    s.beat_median_offset_ms = offsets.get(offsets.len() / 2).copied().unwrap_or(0.0);
    s
}

/// A plain-text report: all tracks, then per file type.
pub fn report(scores: &[TrackScore], reference_tracks: usize) -> String {
    let mut out = String::new();
    let pct = |n: usize, of: usize| {
        if of == 0 {
            0.0
        } else {
            100.0 * n as f64 / of as f64
        }
    };
    let section = |out: &mut String, name: &str, s: &Summary| {
        out.push_str(&format!("\n{name}: {} tracks\n", s.tracks));
        if s.tempo_scored > 0 {
            out.push_str(&format!(
                "  Tempo      exact {:5.1}%   within 4% {:5.1}%   double/half {:5.1}%\n",
                pct(s.tempo_exact, s.tempo_scored),
                pct(s.tempo_exact + s.tempo_close, s.tempo_scored),
                pct(s.tempo_double_or_half, s.tempo_scored),
            ));
        }
        if s.beats_scored > 0 {
            out.push_str(&format!(
                "  Beats      F {:.3}   within 10 ms {:5.1}%   within 20 ms {:5.1}%   median offset {:+.1} ms\n",
                s.beat_f,
                100.0 * s.beats_within_10ms,
                100.0 * s.beats_within_20ms,
                s.beat_median_offset_ms,
            ));
        }
        if s.downbeats_scored > 0 {
            out.push_str(&format!("  Downbeats  F {:.3}\n", s.downbeat_f));
        }
        if s.keys_scored > 0 {
            out.push_str(&format!(
                "  Key        score {:.3}   exact {:5.1}%\n",
                s.key_score,
                pct(s.keys_exact, s.keys_scored),
            ));
        }
    };
    out.push_str(&format!(
        "{} of {} reference tracks have an estimate\n",
        scores.len(),
        reference_tracks
    ));
    section(&mut out, "All", &summarize(scores));
    let mut formats: Vec<&str> = scores.iter().map(|s| s.format.as_str()).collect();
    formats.sort_unstable();
    formats.dedup();
    if formats.len() > 1 {
        for f in formats {
            let name = if f.is_empty() { "(no extension)" } else { f };
            section(
                &mut out,
                &name.to_uppercase(),
                &summarize(scores.iter().filter(|s| s.format == f)),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(from: f64, step: f64, n: usize) -> Vec<f64> {
        (0..n).map(|k| from + k as f64 * step).collect()
    }

    #[test]
    fn tempo_classes() {
        assert_eq!(tempo(128.0, 128.04), Tempo::Exact);
        assert_eq!(tempo(128.0, 126.0), Tempo::Close);
        assert_eq!(tempo(128.0, 64.2), Tempo::DoubleOrHalf);
        assert_eq!(tempo(87.0, 174.0), Tempo::DoubleOrHalf);
        assert_eq!(tempo(128.0, 140.0), Tempo::Wrong);
    }

    #[test]
    fn beats_match_within_the_window_where_both_cover() {
        let reference = grid(0.0, 500.0, 20);
        // Starts at the music (beat 4), 5 ms late, one beat missing.
        let mut estimate = grid(2005.0, 500.0, 16);
        estimate.remove(5);
        let b = match_beats(&reference, &estimate);
        assert_eq!(b.offsets.len(), 15);
        assert!(b.offsets.iter().all(|o| (*o - 5.0).abs() < 1e-9));
        // 15 hits of 16 reference beats in range, 15 estimated.
        let f = 2.0 * (15.0 / 15.0) * (15.0 / 16.0) / (15.0 / 15.0 + 15.0 / 16.0);
        assert!((b.f_measure - f).abs() < 1e-9);
        // Half a beat off: nothing matches.
        assert_eq!(
            match_beats(&reference, &grid(250.0, 500.0, 19)).f_measure,
            0.0
        );
    }

    #[test]
    fn key_scores() {
        assert_eq!(key_score("Am", "8A"), Some(1.0));
        assert_eq!(key_score("Am", "Em"), Some(0.5));
        assert_eq!(key_score("Am", "Dm"), Some(0.5));
        assert_eq!(key_score("Am", "C"), Some(0.3));
        assert_eq!(key_score("C", "Am"), Some(0.3));
        assert_eq!(key_score("Am", "A"), Some(0.2));
        assert_eq!(key_score("F#m", "Gbm"), Some(1.0));
        assert_eq!(key_score("Am", "F#"), Some(0.0));
        assert_eq!(key_score("Am", "?"), None);
    }

    #[test]
    fn a_library_scores_perfectly_against_itself() {
        use crate::model::BeatMarker;
        let track = Track {
            location: "/music/a.mp3".into(),
            duration_ms: Some(10_000.0),
            bpm: Some(120.0),
            musical_key: Some("Am".into()),
            beatgrid: vec![BeatMarker {
                position_ms: 250.0,
                bpm: 120.0,
                beats_per_bar: 4,
                beat_number: 2,
            }],
            ..Track::default()
        };
        let lib = ParsedLibrary {
            tracks: vec![("1".into(), track)],
            playlists: Vec::new(),
        };
        let reference = from_library(&lib);
        assert_eq!(reference[0].beats.len(), 20);
        assert_eq!(reference[0].downbeats[0], 1750.0);
        let mut text = Vec::new();
        write_jsonl(&mut text, &reference).unwrap();
        let estimate = read_jsonl(text.as_slice()).unwrap();
        let s = summarize(&score(&reference, &estimate));
        assert_eq!((s.tempo_exact, s.key_score), (1, 1.0));
        assert_eq!(
            (s.beat_f, s.downbeat_f, s.beats_within_10ms),
            (1.0, 1.0, 1.0)
        );
    }
}
