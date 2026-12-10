//! Library health: file-level problems that make tracks fail on players or
//! in other apps. Read-only; reads each file's headers and tags.
//!
//! Most checks come from investigating a real Rekordbox USB stick that a
//! Denon player couldn't import: accented names stored decomposed (NFD) on
//! disk while the library has them composed (NFC), macOS `._` files next to
//! tracks, files changed after export, duplicate entries.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use lofty::prelude::*;
use serde::Serialize;

use crate::audio::artwork::{self, ImageFormat};
use crate::audio::spectrum::SoundEntry;
use crate::model::{ParsedLibrary, Track};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The track is broken or won't be found.
    Error,
    /// Likely to cause problems on some players.
    Warning,
    /// Worth knowing; usually harmless.
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    MissingFile,
    EmptyFile,
    SizeChanged,
    PathEncoding,
    AppleDouble,
    RiskyCharacters,
    LongPath,
    UnsupportedFormat,
    HighResolution,
    OldTagVersion,
    NoArtwork,
    LargeArtwork,
    OddArtwork,
    ProgressiveArtwork,
    DuplicateEntry,
    DuplicateTrack,
    Unreadable,
    /// Lossless container, but the sound ends like an MP3's (sound check).
    FakeLossless,
    /// The sound ends at 19.5-20.7 kHz: a 320 kbps MP3 or a low-passed master.
    PossibleFakeLossless,
}

impl IssueKind {
    pub fn severity(self) -> Severity {
        use IssueKind::*;
        match self {
            MissingFile | EmptyFile => Severity::Error,
            // Fine on this Mac, but breaks on USB sticks / Linux-based players.
            PathEncoding | SizeChanged | AppleDouble | RiskyCharacters | UnsupportedFormat
            | OldTagVersion | LargeArtwork | OddArtwork | DuplicateEntry | Unreadable
            | FakeLossless => Severity::Warning,
            LongPath | HighResolution | NoArtwork | ProgressiveArtwork | DuplicateTrack
            | PossibleFakeLossless => Severity::Info,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub kind: IssueKind,
    pub severity: Severity,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrackHealth {
    pub location: String,
    pub display: String,
    pub issues: Vec<Issue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct HealthReport {
    pub scanned: usize,
    /// Only tracks with at least one issue.
    pub tracks: Vec<TrackHealth>,
    pub counts: BTreeMap<IssueKind, usize>,
}

/// Formats CDJs and Denon players commonly play.
const PLAYABLE: &[&str] = &[
    "mp3", "m4a", "aac", "mp4", "wav", "aif", "aiff", "flac", "alac",
];
/// Artwork larger than this is wasteful on players.
const LARGE_ARTWORK_BYTES: usize = 1024 * 1024;
const LARGE_ARTWORK_PIXELS: u32 = 1500;
/// Paths longer than this cause trouble on some players and FAT32 tools.
const LONG_PATH: usize = 240;

/// Check every track. `progress(done, total)` is called as it goes.
pub fn check(library: &ParsedLibrary, progress: impl FnMut(usize, usize)) -> HealthReport {
    check_with(library, None, progress).0
}

/// Results of the sound check kept from earlier runs, by path key.
pub type SoundCache = HashMap<String, SoundEntry>;

/// Like [`check`]; with `sound` (the cache, possibly empty) the lossless files
/// (FLAC, WAV, AIFF) are also decoded and their spectrum looked at
/// (fake-lossless detection). That is much slower than the file checks, so
/// it's opt-in; a file whose size and modified time match the cache isn't
/// decoded again. Returns the report and the results worked out this time,
/// for the caller to keep.
pub fn check_with(
    library: &ParsedLibrary,
    sound: Option<&SoundCache>,
    mut progress: impl FnMut(usize, usize),
) -> (HealthReport, Vec<SoundEntry>) {
    let total = library.tracks.len();
    let mut report = HealthReport {
        scanned: total,
        ..Default::default()
    };

    // Library-level: duplicates.
    let mut by_location: HashMap<String, usize> = HashMap::new();
    let mut by_identity: HashMap<(String, String, i64), Vec<&str>> = HashMap::new();
    for (_, t) in &library.tracks {
        *by_location.entry(t.location.to_lowercase()).or_default() += 1;
        // Same artist + title, durations within ~2 s (bucketed). Clips under
        // 30 s (samples, one-shots) often share names; skip them.
        if !t.title.is_empty() && t.duration_ms.is_some_and(|d| d >= 30_000.0) {
            let secs = t
                .duration_ms
                .map(|d| (d / 2000.0).round() as i64)
                .unwrap_or(-1);
            by_identity
                .entry((
                    t.artist.trim().to_lowercase(),
                    t.title.trim().to_lowercase(),
                    secs,
                ))
                .or_default()
                .push(&t.location);
        }
    }

    // The file checks are independent per track: run them on all cores.
    // `progress` is an FnMut, so it is called from this thread only.
    let file_issues = crate::parallel::map_parallel_polled(
        &library.tracks,
        |(_, t)| {
            let mut issues = check_file(t);
            let mut fresh = None;
            if let Some(cache) = sound {
                let (more, entry) = sound_issues(t, cache);
                issues.extend(more);
                fresh = entry;
            }
            (issues, fresh)
        },
        |done| progress(done, total),
    );

    let mut reported_entry = std::collections::HashSet::new();
    let mut fresh_sound = Vec::new();
    for ((_, t), (mut issues, fresh)) in library.tracks.iter().zip(file_issues) {
        fresh_sound.extend(fresh);
        let key = t.location.to_lowercase();
        if by_location.get(&key).is_some_and(|n| *n > 1) && reported_entry.insert(key) {
            issues.push(issue(
                IssueKind::DuplicateEntry,
                format!("listed {} times", by_location[&t.location.to_lowercase()]),
            ));
        }
        if !t.title.is_empty() && t.duration_ms.is_some_and(|d| d >= 30_000.0) {
            let secs = t
                .duration_ms
                .map(|d| (d / 2000.0).round() as i64)
                .unwrap_or(-1);
            if let Some(others) = by_identity.get(&(
                t.artist.trim().to_lowercase(),
                t.title.trim().to_lowercase(),
                secs,
            )) {
                let distinct: Vec<&&str> = others
                    .iter()
                    .filter(|l| !l.eq_ignore_ascii_case(&t.location))
                    .collect();
                if let Some(other) = distinct.first() {
                    issues.push(issue(
                        IssueKind::DuplicateTrack,
                        format!("same track as {other}"),
                    ));
                }
            }
        }
        if !issues.is_empty() {
            for is in &issues {
                *report.counts.entry(is.kind).or_default() += 1;
            }
            report.tracks.push(TrackHealth {
                location: t.location.clone(),
                display: display(t),
                issues,
            });
        }
    }
    (report, fresh_sound)
}

fn issue(kind: IssueKind, detail: impl Into<String>) -> Issue {
    Issue {
        kind,
        severity: kind.severity(),
        detail: detail.into(),
    }
}

/// The sound check for one track: a lossless container whose spectrum ends
/// like a lossy file's. Files that can't be decoded give nothing (the file
/// checks already report those). A result kept in `cache` is reused while the
/// file's size and modified time are the same; otherwise the file is decoded
/// and the new result returned as the second value.
pub fn sound_issues(t: &Track, cache: &SoundCache) -> (Vec<Issue>, Option<SoundEntry>) {
    use crate::audio::{decode, spectrum};
    let path = Path::new(&t.location);
    if !spectrum::is_lossless_container(path) {
        return (Vec::new(), None);
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return (Vec::new(), None);
    };
    let key = crate::library::tags::path_key(&t.location);
    let mtime = crate::library::dupfiles::mtime_of(&meta);
    let kept = cache
        .get(&key)
        .filter(|c| c.size == meta.len() && c.mtime == mtime && c.algo == spectrum::ALGORITHM);
    let (entry, fresh) = match kept {
        Some(c) => (c.clone(), false),
        None => {
            let Ok(audio) = decode::decode(path) else {
                return (Vec::new(), None);
            };
            let r = spectrum::cutoff(&audio.samples, audio.sample_rate);
            let entry = SoundEntry {
                path_key: key,
                size: meta.len(),
                mtime,
                algo: spectrum::ALGORITHM,
                verdict: r.verdict,
                cutoff_hz: r.cutoff_hz,
                drop_db: r.drop_db,
            };
            (entry, true)
        }
    };
    let issues = match (entry.verdict, entry.cutoff_hz) {
        (spectrum::Verdict::Likely, Some(hz)) => vec![sound_issue(IssueKind::FakeLossless, hz)],
        (spectrum::Verdict::Possible, Some(hz)) => {
            vec![sound_issue(IssueKind::PossibleFakeLossless, hz)]
        }
        _ => Vec::new(),
    };
    (issues, fresh.then_some(entry))
}

fn sound_issue(kind: IssueKind, hz: f32) -> Issue {
    issue(
        kind,
        format!(
            "the sound ends at {:.1} kHz: looks like {}",
            hz / 1000.0,
            crate::audio::spectrum::guess_source(hz)
        ),
    )
}

/// All file-level checks for one track.
pub fn check_file(t: &Track) -> Vec<Issue> {
    let mut issues = Vec::new();
    let path = Path::new(&t.location);
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => {
            issues.push(issue(
                IssueKind::MissingFile,
                "the file isn't at this location",
            ));
            return issues;
        }
    };
    if meta.len() == 0 {
        issues.push(issue(IssueKind::EmptyFile, "the file is 0 bytes"));
        return issues;
    }
    if let Some(recorded) = t.file_size_bytes
        && recorded != meta.len()
    {
        issues.push(issue(
            IssueKind::SizeChanged,
            format!(
                "library says {} bytes, file is {} bytes (changed since import/export)",
                recorded,
                meta.len()
            ),
        ));
    }

    // Path checks.
    if let Some(actual) = stored_name_differs(path) {
        issues.push(issue(
            IssueKind::PathEncoding,
            format!("stored on disk as {actual:?}: the accents are encoded differently than in the library. This Mac finds it anyway, but on USB sticks Linux-based players (e.g. Denon) won't"),
        ));
    }
    if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
        let shadow = dir.join(format!("._{}", name.to_string_lossy()));
        if shadow.exists() {
            issues.push(issue(
                IssueKind::AppleDouble,
                "a hidden macOS “._” file sits next to it; players may try to read it as audio",
            ));
        }
    }
    let risky: String = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .filter(|c| {
            matches!(c, '?' | '*' | ':' | '"' | '<' | '>' | '|' | '\\')
                || c.is_control()
                || matches!(*c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{FEFF}')
        })
        .collect();
    if !risky.is_empty() {
        issues.push(issue(
            IssueKind::RiskyCharacters,
            format!("file name contains {risky:?}"),
        ));
    }
    if t.location.chars().count() > LONG_PATH {
        issues.push(issue(
            IssueKind::LongPath,
            format!("path is {} characters", t.location.chars().count()),
        ));
    }

    // Format.
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !PLAYABLE.contains(&ext.as_str()) {
        issues.push(issue(
            IssueKind::UnsupportedFormat,
            format!(".{ext} files don't play on most CDJs/Denon players"),
        ));
    }

    // Tag version: ID3v2.2 is a 20-year-old variant some players choke on.
    if let Ok(mut f) = std::fs::File::open(path) {
        let mut head = [0u8; 4];
        if std::io::Read::read_exact(&mut f, &mut head).is_ok()
            && &head[..3] == b"ID3"
            && head[3] == 2
        {
            issues.push(issue(
                IssueKind::OldTagVersion,
                "uses the old ID3v2.2 tag format",
            ));
        }
    }

    // Properties and artwork via lofty.
    match lofty::read_from_path(path) {
        Err(e) => issues.push(issue(
            IssueKind::Unreadable,
            format!("OpenCrate couldn't parse this file's tags ({e}). The audio is probably fine, but the tags may be malformed and some players' tag readers may struggle too"),
        )),
        Ok(file) => {
            let props = file.properties();
            let rate = props.sample_rate().unwrap_or(0);
            let depth = props.bit_depth().unwrap_or(0);
            if rate > 48_000 || depth > 24 {
                issues.push(issue(
                    IssueKind::HighResolution,
                    format!("{} Hz / {}-bit: older players only play up to 48 kHz / 24-bit", rate, depth),
                ));
            }
            let pictures: Vec<_> = file.tags().iter().flat_map(|t| t.pictures()).collect();
            if pictures.is_empty() {
                issues.push(issue(IssueKind::NoArtwork, "no embedded artwork"));
            }
            for p in pictures {
                let img = artwork::inspect(p.data());
                if img.bytes > LARGE_ARTWORK_BYTES || img.width > LARGE_ARTWORK_PIXELS || img.height > LARGE_ARTWORK_PIXELS {
                    issues.push(issue(
                        IssueKind::LargeArtwork,
                        format!("artwork is {}x{}, {} KB", img.width, img.height, img.bytes / 1024),
                    ));
                }
                let odd = match img.format {
                    ImageFormat::Png => Some("PNG"),
                    ImageFormat::Other => Some("an unrecognised image format"),
                    ImageFormat::Jpeg if img.cmyk => Some("a CMYK JPEG"),
                    ImageFormat::Jpeg => None,
                };
                if let Some(what) = odd {
                    issues.push(issue(IssueKind::OddArtwork, format!("artwork is {what}; some players only show standard JPEGs")));
                } else if img.progressive {
                    issues.push(issue(IssueKind::ProgressiveArtwork, "artwork is a progressive JPEG; a few older players don't show these"));
                }
            }
        }
    }
    issues
}

/// If the file's name on disk is stored with different bytes than `path`
/// (e.g. decomposed vs composed accents), return the stored name. macOS
/// file systems find the file either way, so we compare the directory
/// entry that refers to the same file (same inode).
#[cfg(unix)]
fn stored_name_differs(path: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let name = path.file_name()?.to_string_lossy().into_owned();
    if name.is_ascii() {
        return None; // ASCII has only one encoding
    }
    let target = std::fs::metadata(path).ok()?.ino();
    for entry in std::fs::read_dir(path.parent()?).ok()?.flatten() {
        if entry.metadata().ok().map(|m| m.ino()) == Some(target) {
            let stored = entry.file_name().to_string_lossy().into_owned();
            return (stored != name).then_some(stored);
        }
    }
    None
}

#[cfg(not(unix))]
fn stored_name_differs(_path: &Path) -> Option<String> {
    // NTFS stores names exactly as given; the library and disk agree.
    None
}

fn display(t: &Track) -> String {
    match (t.artist.is_empty(), t.title.is_empty()) {
        (false, false) => format!("{} - {}", t.artist, t.title),
        (true, false) => t.title.clone(),
        _ => Path::new(&t.location)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(location: &str) -> (String, Track) {
        (
            location.to_string(),
            Track {
                location: location.into(),
                title: "T".into(),
                artist: "A".into(),
                ..Default::default()
            },
        )
    }

    #[test]
    fn sound_check_reuses_a_kept_result_while_the_file_is_unchanged() {
        use crate::audio::spectrum::{ALGORITHM, Verdict};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("song.flac");
        // Not real audio: decoding it would fail, so a result can only come
        // from the cache.
        std::fs::write(&path, b"not really audio").unwrap();
        let location = path.to_string_lossy().into_owned();
        let (_, t) = track(&location);
        let meta = std::fs::metadata(&path).unwrap();
        let mut entry = SoundEntry {
            path_key: crate::library::tags::path_key(&location),
            size: meta.len(),
            mtime: crate::library::dupfiles::mtime_of(&meta),
            algo: ALGORITHM,
            verdict: Verdict::Likely,
            cutoff_hz: Some(16_000.0),
            drop_db: 50.0,
        };
        let mut cache = SoundCache::new();
        cache.insert(entry.path_key.clone(), entry.clone());

        let (issues, fresh) = sound_issues(&t, &cache);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, IssueKind::FakeLossless);
        assert!(fresh.is_none(), "nothing was decoded");

        // A changed file (size differs) is worked out again: here it can't be
        // decoded, so there is neither an issue nor a new result.
        entry.size += 1;
        cache.insert(entry.path_key.clone(), entry);
        assert_eq!(sound_issues(&t, &cache), (Vec::new(), None));
    }

    #[test]
    fn missing_empty_appledouble_and_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("empty.mp3");
        std::fs::write(&empty, b"").unwrap();
        let shadowed = tmp.path().join("song.ogg");
        std::fs::write(&shadowed, b"not really audio").unwrap();
        std::fs::write(tmp.path().join("._song.ogg"), b"mac metadata").unwrap();

        let lib = ParsedLibrary {
            tracks: vec![
                track("/definitely/not/here.mp3"),
                track(&empty.to_string_lossy()),
                track(&shadowed.to_string_lossy()),
                track(&shadowed.to_string_lossy()),
            ],
            playlists: vec![],
        };
        let report = check(&lib, |_, _| {});
        assert_eq!(report.counts.get(&IssueKind::MissingFile), Some(&1));
        assert_eq!(report.counts.get(&IssueKind::EmptyFile), Some(&1));
        assert_eq!(report.counts.get(&IssueKind::AppleDouble), Some(&2));
        assert_eq!(report.counts.get(&IssueKind::UnsupportedFormat), Some(&2));
        assert_eq!(report.counts.get(&IssueKind::DuplicateEntry), Some(&1));
    }

    #[test]
    fn parallel_check_matches_sequential_order_and_reports_progress() {
        let tmp = tempfile::tempdir().unwrap();
        let mut tracks = Vec::new();
        for i in 0..60 {
            let p = tmp.path().join(format!("t{i}.mp3"));
            if i % 3 == 0 {
                std::fs::write(&p, b"").unwrap(); // empty
            } else if i % 3 == 1 {
                std::fs::write(&p, b"x").unwrap(); // fine
            } // else: missing
            tracks.push(track(&p.to_string_lossy()));
        }
        let lib = ParsedLibrary {
            tracks,
            playlists: vec![],
        };
        let mut last = (0, 0);
        let report = check(&lib, |d, t| last = (d, t));
        assert_eq!(last, (60, 60));
        // Expected: per-track issues in library order.
        let expected: Vec<String> = lib
            .tracks
            .iter()
            .filter(|(_, t)| !check_file(t).is_empty())
            .map(|(_, t)| t.location.clone())
            .collect();
        let got: Vec<String> = report.tracks.iter().map(|t| t.location.clone()).collect();
        assert_eq!(got, expected);
    }
}
