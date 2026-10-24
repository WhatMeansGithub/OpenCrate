//! Writing beatgrids into Rekordbox's analysis (ANLZ) files, exactly the way
//! Rekordbox itself saves a grid edit (observed on Rekordbox 7 by comparing
//! a track's files before and after moving its grid):
//!
//! - `.DAT`: the PQTZ section (every beat: bar position, tempo, time) is
//!   rewritten; its flags word is kept.
//! - `.EXT`: the PQT2 section (an extended grid with per-beat analysis
//!   data OpenCrate can't recreate) is emptied to its 56-byte header, keeping
//!   only its version. Rekordbox does the same after a manual grid edit.
//! - Every other section is copied byte for byte.
//!
//! The database side (`contentFile` checksums, `AnalysisUpdated`) is in
//! `convert::rekordbox_db`.
//!
//! ANLZ files are big-endian: a `PMAI` file header (tag, header length,
//! file length), then sections, each starting with tag, header length and
//! section length.

use crate::model::BeatMarker;
use crate::{Error, Result};

/// One PQTZ beat: bar position (1-4), tempo in 1/100 BPM, time in ms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnlzBeat {
    pub beat_number: u16,
    pub tempo: u16,
    pub time: u32,
}

fn be32(b: &[u8], at: usize) -> Result<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| Error::Unsupported("analysis file is truncated".into()))
}

/// The sections of an ANLZ file: (tag, byte range).
fn sections(file: &[u8]) -> Result<Vec<([u8; 4], std::ops::Range<usize>)>> {
    if file.get(..4) != Some(b"PMAI") {
        return Err(Error::Unsupported("not a Rekordbox analysis file".into()));
    }
    let header = be32(file, 4)? as usize;
    let total = be32(file, 8)? as usize;
    if total != file.len() || header > file.len() {
        return Err(Error::Unsupported(
            "analysis file length doesn't match its header".into(),
        ));
    }
    let mut out = Vec::new();
    let mut at = header;
    while at < file.len() {
        let len = be32(file, at + 8)? as usize;
        if len < 12 || at + len > file.len() {
            return Err(Error::Unsupported("damaged analysis file section".into()));
        }
        let tag = [file[at], file[at + 1], file[at + 2], file[at + 3]];
        out.push((tag, at..at + len));
        at += len;
    }
    Ok(out)
}

/// `file` with the first section tagged `tag` replaced by `section`, and
/// the file length in the header updated.
fn replace_section(file: &[u8], tag: &[u8; 4], section: &[u8]) -> Result<Vec<u8>> {
    let all = sections(file)?;
    let (_, range) = all
        .iter()
        .find(|(t, _)| t == tag)
        .ok_or_else(|| Error::Unsupported("analysis section not found".into()))?;
    let mut out = Vec::with_capacity(file.len() - range.len() + section.len());
    out.extend_from_slice(&file[..range.start]);
    out.extend_from_slice(section);
    out.extend_from_slice(&file[range.end..]);
    let len = u32::try_from(out.len())
        .map_err(|_| Error::Unsupported("analysis file too large".into()))?;
    out[8..12].copy_from_slice(&len.to_be_bytes());
    Ok(out)
}

/// The PQTZ grid of a `.DAT` file: its flags word and beats (None without
/// a grid).
pub fn read_grid(dat: &[u8]) -> Result<Option<(u32, Vec<AnlzBeat>)>> {
    let Some((_, r)) = sections(dat)?.into_iter().find(|(t, _)| t == b"PQTZ") else {
        return Ok(None);
    };
    let s = &dat[r];
    let flags = be32(s, 16)?;
    let n = be32(s, 20)? as usize;
    if s.len() < 24 + n * 8 {
        return Err(Error::Unsupported(
            "damaged beatgrid in analysis file".into(),
        ));
    }
    let beats = (0..n)
        .map(|i| {
            let b = &s[24 + i * 8..32 + i * 8];
            AnlzBeat {
                beat_number: u16::from_be_bytes([b[0], b[1]]),
                tempo: u16::from_be_bytes([b[2], b[3]]),
                time: u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
            }
        })
        .collect();
    Ok(Some((flags, beats)))
}

fn pqtz(flags: u32, beats: &[AnlzBeat]) -> Vec<u8> {
    let mut s = Vec::with_capacity(24 + beats.len() * 8);
    s.extend_from_slice(b"PQTZ");
    s.extend_from_slice(&24u32.to_be_bytes());
    s.extend_from_slice(&(24 + beats.len() as u32 * 8).to_be_bytes());
    s.extend_from_slice(&0u32.to_be_bytes());
    s.extend_from_slice(&flags.to_be_bytes());
    s.extend_from_slice(&(beats.len() as u32).to_be_bytes());
    for b in beats {
        s.extend_from_slice(&b.beat_number.to_be_bytes());
        s.extend_from_slice(&b.tempo.to_be_bytes());
        s.extend_from_slice(&b.time.to_be_bytes());
    }
    s
}

/// The `.DAT` file with a new beatgrid (the old one's flags kept).
pub fn dat_with_grid(dat: &[u8], beats: &[AnlzBeat]) -> Result<Vec<u8>> {
    let (flags, _) = read_grid(dat)?
        .ok_or_else(|| Error::Unsupported("the analysis file has no beatgrid".into()))?;
    replace_section(dat, b"PQTZ", &pqtz(flags, beats))
}

/// The `.EXT` file with its extended grid (PQT2) emptied, as Rekordbox
/// leaves it after a grid edit. Unchanged if it has no PQT2.
pub fn ext_with_grid_cleared(ext: &[u8]) -> Result<Vec<u8>> {
    let Some((_, r)) = sections(ext)?.into_iter().find(|(t, _)| t == b"PQT2") else {
        return Ok(ext.to_vec());
    };
    let version = be32(&ext[r], 16)?;
    let mut s = Vec::with_capacity(56);
    s.extend_from_slice(b"PQT2");
    s.extend_from_slice(&56u32.to_be_bytes());
    s.extend_from_slice(&56u32.to_be_bytes());
    s.extend_from_slice(&0u32.to_be_bytes());
    s.extend_from_slice(&version.to_be_bytes());
    // Padding, the two tempo beats, beat count and three unknown words: 0.
    s.resize(56, 0);
    replace_section(ext, b"PQT2", &s)
}

/// Every beat of `grid` from the start of the track up to `duration_ms`,
/// as Rekordbox stores them. Each marker's tempo runs until the next one;
/// the first marker's also back to the start. Bar positions count on from
/// each marker's beat number.
pub fn grid_beats(grid: &[BeatMarker], duration_ms: f64) -> Vec<AnlzBeat> {
    let markers: Vec<&BeatMarker> = grid.iter().filter(|m| m.bpm > 1.0).collect();
    let Some(first) = markers.first() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut push = |t: f64, bpm: f64, number: i64| {
        if t >= 0.0 && t <= duration_ms {
            out.push(AnlzBeat {
                beat_number: (number.rem_euclid(4) + 1) as u16,
                tempo: (bpm * 100.0).round().clamp(1.0, f64::from(u16::MAX)) as u16,
                time: t.round() as u32,
            });
        }
    };
    let step0 = 60_000.0 / first.bpm;
    let before = (first.position_ms / step0).floor() as i64;
    for k in (1..=before).rev() {
        let n = i64::from(first.beat_number) - 1 - k;
        push(first.position_ms - k as f64 * step0, first.bpm, n);
    }
    for (i, m) in markers.iter().enumerate() {
        let step = 60_000.0 / m.bpm;
        // Within a quarter beat of the next marker: that marker's beat (a
        // tempo that doesn't quite reach it), not a beat of its own.
        let end = markers
            .get(i + 1)
            .map_or(duration_ms - step * 0.01, |n| n.position_ms - step * 0.25);
        let mut k = 0i64;
        loop {
            let t = m.position_ms + k as f64 * step;
            if t >= end || t > duration_ms {
                break;
            }
            push(t, m.bpm, i64::from(m.beat_number) - 1 + k);
            k += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// "1 Luna Bay": its analysis files before and after moving the grid in
    /// Rekordbox 7 (copies in `test-libraries/`, not in git).
    fn fixture(side: &str, name: &str) -> Option<Vec<u8>> {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../test-libraries/rekordbox-grid-edit")
            .join(side)
            .join(name);
        std::fs::read(p).ok()
    }

    #[test]
    fn rewrites_files_exactly_like_rekordbox() {
        let (Some(dat0), Some(dat1), Some(ext0), Some(ext1)) = (
            fixture("before", "ANLZ0000.DAT"),
            fixture("after", "ANLZ0000.DAT"),
            fixture("before", "ANLZ0000.EXT"),
            fixture("after", "ANLZ0000.EXT"),
        ) else {
            eprintln!("no grid-edit fixture, skipping");
            return;
        };
        // Rekordbox's new beats, written into the old file: byte-identical.
        let (_, beats) = read_grid(&dat1).unwrap().unwrap();
        assert_eq!(dat_with_grid(&dat0, &beats).unwrap(), dat1);
        assert_eq!(ext_with_grid_cleared(&ext0).unwrap(), ext1);
        // Clearing twice changes nothing more.
        assert_eq!(ext_with_grid_cleared(&ext1).unwrap(), ext1);
    }

    #[test]
    fn grid_from_markers_matches_rekordbox_beats() {
        let Some(dat1) = fixture("after", "ANLZ0000.DAT") else {
            return;
        };
        let (_, theirs) = read_grid(&dat1).unwrap().unwrap();
        let first = theirs[0];
        let marker = BeatMarker {
            position_ms: f64::from(first.time),
            bpm: f64::from(first.tempo) / 100.0,
            beats_per_bar: 4,
            beat_number: first.beat_number as u8,
        };
        let ours = grid_beats(&[marker], 292_000.0);
        assert_eq!(ours.len(), theirs.len());
        for (a, b) in ours.iter().zip(&theirs) {
            assert_eq!((a.beat_number, a.tempo), (b.beat_number, b.tempo));
            // Rekordbox keeps the first beat with sub-ms precision.
            assert!(a.time.abs_diff(b.time) <= 1, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn grid_beats_start_at_zero_and_follow_tempo_changes() {
        let m = |ms: f64, bpm: f64, n: u8| BeatMarker {
            position_ms: ms,
            bpm,
            beats_per_bar: 4,
            beat_number: n,
        };
        let beats = grid_beats(&[m(700.0, 120.0, 1), m(2700.0, 60.0, 1)], 4800.0);
        let times: Vec<u32> = beats.iter().map(|b| b.time).collect();
        assert_eq!(times, [200, 700, 1200, 1700, 2200, 2700, 3700, 4700]);
        let numbers: Vec<u16> = beats.iter().map(|b| b.beat_number).collect();
        assert_eq!(numbers, [4, 1, 2, 3, 4, 1, 2, 3]);
        assert_eq!(beats[6].tempo, 6000);
    }

    #[test]
    fn refuses_damaged_files() {
        assert!(sections(b"PMAI").is_err());
        assert!(sections(b"XXXX\0\0\0\x0c\0\0\0\x0c").is_err());
        let mut f = b"PMAI\0\0\0\x0c\0\0\0\x18".to_vec();
        f.extend_from_slice(b"PQTZ\0\0\0\x18\0\0\0\xff"); // section longer than file
        assert!(sections(&f).is_err());
    }
}
