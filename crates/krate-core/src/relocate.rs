//! Finding audio files that moved or were renamed, so the libraries can be
//! pointed at them again.
//!
//! A song is *missing* when its file isn't where a library says. We scan
//! the folders the user chose and compare each missing song with the files
//! found there. Only a match that is certain is ever ticked for the user:
//!
//! - **Certain**: exactly one file has the same size and, when both
//!   durations are known, the same duration (within a second); if a
//!   duration is unknown the file name must be the same too.
//! - **Probable**: the size is unknown or different (the file was re-tagged)
//!   but the file name and duration agree, or the size agrees and nothing
//!   else can be checked. Shown, never ticked.
//! - **Ambiguous**: several files fit. The user picks one, or none.
//!
//! Nothing here writes. The switch itself is `convert::switch_run`, which
//! backs up, checks the apps are closed and can be undone.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::Result;
use crate::convert::relink::{self, FileSwitch};
use crate::library::LocalTrack;
use crate::sync::identity::path_key;

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "mp4", "wav", "aif", "aiff", "flac"];
/// Durations this close count as the same (as in `sync::identity`).
const DURATION_TOLERANCE_MS: f64 = 1000.0;

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

/// The songs whose file isn't there, each location once.
pub fn missing(tracks: Vec<LocalTrack>) -> Vec<LocalTrack> {
    let mut seen = HashSet::new();
    tracks
        .into_iter()
        .filter(|t| !Path::new(&t.location).is_file())
        .filter(|t| seen.insert(path_key(&t.location)))
        .collect()
}

/// Folders worth searching: where most of the songs that *are* there live,
/// as the first four parts of their paths (`/Users/me/Music`,
/// `/Volumes/DJ/Music`), most songs first, at most `limit`, existing only.
pub fn suggest_folders(tracks: &[LocalTrack], limit: usize) -> Vec<String> {
    let mut counts: HashMap<PathBuf, usize> = HashMap::new();
    for t in tracks {
        let path = Path::new(&t.location);
        if !path.is_file() {
            continue;
        }
        let root: PathBuf = path.components().take(4).collect();
        // A file right under a short path has no folder of its own to suggest.
        if root.as_path() != path && root.is_dir() {
            *counts.entry(root).or_default() += 1;
        }
    }
    let mut list: Vec<(PathBuf, usize)> = counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    list.into_iter()
        .take(limit)
        .map(|(p, _)| p.to_string_lossy().into_owned())
        .collect()
}

/// The audio files found in the chosen folders.
#[derive(Debug, Default)]
pub struct Index {
    files: Vec<(PathBuf, u64)>,
    by_size: HashMap<u64, Vec<usize>>,
    by_name: HashMap<String, Vec<usize>>,
}

impl Index {
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    fn add(&mut self, path: PathBuf, size: u64) {
        let i = self.files.len();
        self.by_size.entry(size).or_default().push(i);
        if let Some(name) = stem_key(&path) {
            self.by_name.entry(name).or_default().push(i);
        }
        self.files.push((path, size));
    }
}

/// A file name without its extension, as a matching key.
fn stem_key(path: impl AsRef<Path>) -> Option<String> {
    let stem = path.as_ref().file_stem()?.to_string_lossy();
    let key: String = stem.nfc().collect::<String>().to_lowercase();
    (!key.is_empty()).then_some(key)
}

/// Walk `roots` (not following links; skipping hidden entries and
/// `._` AppleDouble files) and list their audio files. `progress` gets the
/// number found so far; `cancel` stops the walk early.
pub fn scan(roots: &[PathBuf], cancel: &AtomicBool, mut progress: impl FnMut(usize)) -> Index {
    let mut index = Index::default();
    let mut stack: Vec<PathBuf> = roots.to_vec();
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if hidden {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() && is_audio(&path) {
                index.add(path, meta.len());
                if index.len() % 500 == 0 {
                    progress(index.len());
                }
            }
        }
    }
    progress(index.len());
    index
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Certain,
    Probable,
    Ambiguous,
}

/// A file that might be the moved song.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    pub path: String,
    pub size: u64,
    pub duration_ms: Option<f64>,
    pub same_size: bool,
    pub same_name: bool,
}

/// A missing song and the file(s) it may have moved to. For `Certain` and
/// `Probable` there is exactly one candidate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Match {
    pub track: LocalTrack,
    pub confidence: Confidence,
    pub candidates: Vec<Candidate>,
}

/// How much a candidate agrees with the missing song.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strength {
    Certain,
    Probable,
}

/// A file's duration in ms (tags / headers only), if it can be read.
fn duration_ms(path: &Path) -> Option<f64> {
    use lofty::file::AudioFile;
    let file = lofty::read_from_path(path).ok()?;
    Some(file.properties().duration().as_secs_f64() * 1000.0)
}

/// Rate one candidate against a missing song; `None`: it doesn't fit.
fn rate(
    track: &LocalTrack,
    size: u64,
    duration: Option<f64>,
    same_name: bool,
) -> Option<(Strength, bool)> {
    let same_size = track.size == Some(size);
    let same_duration = match (track.duration_ms, duration) {
        (Some(a), Some(b)) => Some((a - b).abs() <= DURATION_TOLERANCE_MS),
        _ => None, // can't tell
    };
    if same_duration == Some(false) {
        return None;
    }
    let strength = match (same_size, same_duration, same_name) {
        (true, Some(true), _) => Strength::Certain,
        (true, None, true) => Strength::Certain,
        (true, None, false) => Strength::Probable,
        (false, Some(true), true) => Strength::Probable,
        (false, None, true) if track.size.is_none() => Strength::Probable,
        _ => return None,
    };
    Some((strength, same_size))
}

/// Match missing songs against the scanned files. `known` holds the path
/// keys of every location the libraries already have: such files are
/// never offered (they belong to another song). `cancel` stops early.
pub fn find_matches(
    missing: &[LocalTrack],
    index: &Index,
    known: &HashSet<String>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Vec<Match> {
    let mut durations: HashMap<usize, Option<f64>> = HashMap::new();
    let mut out = Vec::new();
    for (n, track) in missing.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        progress(n);
        let name = stem_key(&track.location);
        let mut ids: Vec<usize> = Vec::new();
        if let Some(size) = track.size
            && let Some(list) = index.by_size.get(&size)
        {
            ids.extend(list);
        }
        if let Some(list) = name.as_ref().and_then(|k| index.by_name.get(k)) {
            ids.extend(list);
        }
        ids.sort_unstable();
        ids.dedup();

        let mut rated: Vec<(Strength, Candidate)> = Vec::new();
        for i in ids {
            let (path, size) = &index.files[i];
            let text = path.to_string_lossy().into_owned();
            if known.contains(&path_key(&text)) {
                continue;
            }
            let duration = *durations.entry(i).or_insert_with(|| duration_ms(path));
            let same_name = name.is_some() && stem_key(path) == name;
            if let Some((strength, same_size)) = rate(track, *size, duration, same_name) {
                rated.push((
                    strength,
                    Candidate {
                        path: text,
                        size: *size,
                        duration_ms: duration,
                        same_size,
                        same_name,
                    },
                ));
            }
        }
        if rated.is_empty() {
            continue;
        }
        // Strongest first, then the shortest path (the least nested).
        rated.sort_by(|a, b| {
            let rank = |s: Strength| if s == Strength::Certain { 0 } else { 1 };
            rank(a.0)
                .cmp(&rank(b.0))
                .then(a.1.path.len().cmp(&b.1.path.len()))
        });
        let certain = rated
            .iter()
            .filter(|(s, _)| *s == Strength::Certain)
            .count();
        let (confidence, keep) = match (certain, rated.len()) {
            (1, _) => (Confidence::Certain, 1),
            (0, 1) => (Confidence::Probable, 1),
            _ => (Confidence::Ambiguous, rated.len().min(10)),
        };
        out.push(Match {
            track: track.clone(),
            confidence,
            candidates: rated.into_iter().take(keep).map(|(_, c)| c).collect(),
        });
    }
    out
}

/// One accepted move.
#[derive(Debug, Clone, Deserialize)]
pub struct Move {
    pub old_location: String,
    pub new_location: String,
}

/// The switches for accepted moves (and their reverses, for undo), and
/// `(old_location, why)` for moves that can't be made: the new file must
/// exist, be audio the app understands, and the old one must still be gone.
#[allow(clippy::type_complexity)]
pub fn switches(moves: &[Move]) -> (Vec<(FileSwitch, FileSwitch)>, Vec<(String, String)>) {
    let mut pairs = Vec::new();
    let mut refused = Vec::new();
    let mut seen = HashSet::new();
    for m in moves {
        let old = Path::new(&m.old_location);
        let new = Path::new(&m.new_location);
        let why = if !seen.insert(path_key(&m.old_location)) {
            Some("listed twice".to_string())
        } else if old.is_file() {
            Some("the old file is there again".to_string())
        } else if !new.is_file() {
            Some("the new file isn't there".to_string())
        } else {
            None
        };
        if let Some(why) = why {
            refused.push((m.old_location.clone(), why));
            continue;
        }
        match pair(&m.old_location, &m.new_location) {
            Ok(p) => pairs.push(p),
            Err(e) => refused.push((m.old_location.clone(), e.to_string())),
        }
    }
    (pairs, refused)
}

/// The switch to `new` and its reverse. The old file is gone, so both
/// describe the new file (a moved file is the same file; if it differs a
/// little, the libraries get the new file's facts, and undo only restores
/// the path).
fn pair(old: &str, new: &str) -> Result<(FileSwitch, FileSwitch)> {
    let facts = relink::file_facts(Path::new(new))?;
    let format = facts
        .format
        .ok_or_else(|| crate::Error::Unsupported(format!("unknown format: {new}")))?;
    let make = |from: &str, to: &str| FileSwitch {
        old_location: from.to_string(),
        new_location: to.to_string(),
        old_format: Some(format),
        new_format: format,
        bitrate_kbps: facts.bitrate_kbps,
        sample_rate_hz: facts.sample_rate_hz,
        bit_depth: facts.bit_depth,
        size_bytes: facts.size_bytes,
        old_mp3: facts.mp3.clone(),
        new_mp3: facts.mp3.clone(),
    };
    Ok((make(old, new), make(new, old)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A valid mono 8-bit WAV of `samples` samples at 8 kHz (a duration
    /// of samples / 8 ms), with `pad` extra bytes to vary its size.
    fn wav(samples: u32, pad: usize) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + samples + pad as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(8000u32.to_le_bytes());
        b.extend(8000u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(8u16.to_le_bytes());
        b.extend(b"data");
        b.extend((samples + pad as u32).to_le_bytes());
        b.extend(std::iter::repeat_n(128u8, samples as usize + pad));
        b
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn track(id: i64, location: &str, bytes: &[u8]) -> LocalTrack {
        LocalTrack {
            id,
            location: location.into(),
            title: "T".into(),
            artist: "A".into(),
            size: Some(bytes.len() as u64),
            duration_ms: Some(16_000.0),
        }
    }

    fn run(missing: &[LocalTrack], root: &Path, known: &[&str]) -> Vec<Match> {
        let stop = AtomicBool::new(false);
        let index = scan(&[root.to_path_buf()], &stop, |_| {});
        let known: HashSet<String> = known.iter().map(|k| path_key(k)).collect();
        find_matches(missing, &index, &known, &stop, |_| {})
    }

    #[test]
    fn a_moved_and_renamed_file_is_found_for_certain() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = wav(128_000, 0); // 16 s
        let moved = write(dir.path(), "new/place/other name.wav", &bytes);
        write(dir.path(), "new/place/different.wav", &wav(128_000, 7));
        let gone = track(1, "/old/place/song.wav", &bytes);
        let found = run(&[gone], dir.path(), &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].confidence, Confidence::Certain);
        assert_eq!(found[0].candidates[0].path, moved.to_string_lossy());
    }

    #[test]
    fn two_equal_files_are_ambiguous_and_known_files_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = wav(128_000, 0);
        let a = write(dir.path(), "a/song.wav", &bytes);
        write(dir.path(), "b/song.wav", &bytes);
        let gone = track(1, "/old/song.wav", &bytes);
        let found = run(std::slice::from_ref(&gone), dir.path(), &[]);
        assert_eq!(found[0].confidence, Confidence::Ambiguous);
        assert_eq!(found[0].candidates.len(), 2);
        // One of them already belongs to another song in the library.
        let found = run(&[gone], dir.path(), &[&a.to_string_lossy()]);
        assert_eq!(found[0].confidence, Confidence::Certain);
        assert!(found[0].candidates[0].path.ends_with("b/song.wav"));
    }

    #[test]
    fn a_retagged_file_with_the_same_name_is_only_probable() {
        let dir = tempfile::tempdir().unwrap();
        let before = wav(128_000, 0);
        write(dir.path(), "new/song.wav", &wav(128_000, 40));
        let gone = track(1, "/old/song.wav", &before);
        let found = run(&[gone], dir.path(), &[]);
        assert_eq!(found[0].confidence, Confidence::Probable);
        assert!(!found[0].candidates[0].same_size);
    }

    #[test]
    fn a_different_length_is_never_a_match() {
        let dir = tempfile::tempdir().unwrap();
        // Same name, much longer (about 30 s): another song.
        write(dir.path(), "new/song.wav", &wav(240_000, 0));
        let gone = track(1, "/old/song.wav", &wav(128_000, 0));
        assert!(run(&[gone], dir.path(), &[]).is_empty());
    }

    #[test]
    fn only_missing_songs_are_listed_once() {
        let dir = tempfile::tempdir().unwrap();
        let there = write(dir.path(), "here.wav", &wav(80, 0));
        let mk = |id, loc: &str| LocalTrack {
            id,
            location: loc.into(),
            title: String::new(),
            artist: String::new(),
            size: None,
            duration_ms: None,
        };
        let list = missing(vec![
            mk(1, &there.to_string_lossy()),
            mk(2, "/gone/a.mp3"),
            mk(3, "/GONE/a.mp3"),
        ]);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, 2);
    }

    #[test]
    fn switches_refuse_what_cant_be_done() {
        let dir = tempfile::tempdir().unwrap();
        let new = write(dir.path(), "new.wav", &wav(80, 0));
        let still = write(dir.path(), "still.wav", &wav(80, 0));
        let mv = |o: &str, n: &str| Move {
            old_location: o.into(),
            new_location: n.into(),
        };
        let new = new.to_string_lossy().into_owned();
        let (pairs, refused) = switches(&[
            mv("/old/a.wav", &new),
            mv("/old/b.wav", "/nowhere.wav"),
            mv(&still.to_string_lossy(), &new),
        ]);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.new_location, new);
        assert_eq!(pairs[0].1.old_location, new, "the reverse goes back");
        assert_eq!(refused.len(), 2);
    }
}
