//! Reading music files into [`Track`]s, for OpenCrate's own library
//! (files dropped into the app). Read-only: nothing in a file is changed.
//!
//! The tags come from the file itself (what Rekordbox and Engine DJ would
//! read on their own import); a file whose tags can't be parsed strictly is
//! read again in lofty's relaxed mode, and one that can't be read at all
//! still gets a track named after its file, so it shows up (and can be
//! fixed in Tidy) instead of silently vanishing.

use std::path::{Path, PathBuf};

use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::ItemKey;

use crate::model::Track;

/// File types OpenCrate adds (those DJ players play).
pub const EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac"];

pub(crate) fn is_music(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Music files in `paths`: the files themselves and everything inside the
/// folders (any depth), sorted by path. Hidden files and macOS `._`
/// companions are skipped, and links aren't followed.
pub fn music_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in paths {
        collect(p, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

fn collect(path: &Path, out: &mut Vec<PathBuf>) {
    let hidden = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with('.'));
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if hidden || meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for e in entries.flatten() {
                collect(&e.path(), out);
            }
        }
    } else if is_music(path) {
        out.push(path.to_path_buf());
    }
}

/// Music from what the user picked, in the groups it should be added in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The playlist these files go into (a picked folder's name), if any.
    pub playlist: Option<String>,
    pub files: Vec<PathBuf>,
}

/// `picked` files and folders as groups of music files. With
/// `folders_as_playlists`, each picked folder becomes a playlist named
/// after it (holding everything inside, subfolders too); loose files, and
/// folders when it's off, are added to the library only (as one group).
/// Groups without music are left out.
pub fn groups(picked: &[PathBuf], folders_as_playlists: bool) -> Vec<Group> {
    let mut out = Vec::new();
    let mut loose: Vec<PathBuf> = Vec::new();
    for p in picked {
        if folders_as_playlists && p.is_dir() {
            let files = music_files(std::slice::from_ref(p));
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !files.is_empty() && !name.is_empty() {
                out.push(Group {
                    playlist: Some(name),
                    files,
                });
            }
        } else {
            loose.push(p.clone());
        }
    }
    let files = music_files(&loose);
    if !files.is_empty() {
        out.push(Group {
            playlist: None,
            files,
        });
    }
    out
}

/// "MP3 File" etc., as the other readers name them.
pub(crate) fn kind_name(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => "MP3 File",
        "m4a" | "aac" => "M4A File",
        "flac" => "FLAC File",
        "wav" => "WAV File",
        "aif" | "aiff" => "AIFF File",
        _ => "",
    }
    .to_string()
}

/// Copy `from` into `dir` (made if needed) and return the copy's path:
/// music brought in from somewhere that won't stay (a USB stick). The copy
/// keeps the file's name; a file already there with the same name and size
/// is the same song and is reused, a different one keeps both (" (2)").
/// Nothing is ever overwritten, and `from` is only read. The copy is made
/// under a temporary name, synced and checked for its size before it gets
/// its real name.
pub fn copy_into(from: &Path, dir: &Path) -> crate::Result<PathBuf> {
    use std::io::Write;
    let size = std::fs::metadata(from)?.len();
    std::fs::create_dir_all(dir)?;
    let name = from
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "track".into());
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    let mut n = 1;
    let to = loop {
        let candidate = if n == 1 {
            dir.join(&name)
        } else {
            dir.join(format!("{stem} ({n}){ext}"))
        };
        match std::fs::metadata(&candidate) {
            Err(_) => break candidate,
            Ok(m) if m.len() == size => return Ok(candidate),
            Ok(_) => n += 1,
        }
    };
    let tmp = to.with_extension("opencrate-copy");
    let mut src = std::fs::File::open(from)?;
    let mut dst = std::fs::File::create(&tmp)?;
    let copied = std::io::copy(&mut src, &mut dst)?;
    dst.flush()?;
    dst.sync_all()?;
    drop(dst);
    if copied != size || std::fs::metadata(&tmp)?.len() != size {
        let _ = std::fs::remove_file(&tmp);
        return Err(crate::Error::Unsupported(format!(
            "{} didn't copy completely",
            from.display()
        )));
    }
    std::fs::rename(&tmp, &to)?;
    log::info!("imported {} into {}", from.display(), to.display());
    Ok(to)
}

/// The track for a music file. Never fails: see the module notes.
pub fn read_track(path: &Path) -> Track {
    let mut track = Track {
        location: path.to_string_lossy().into_owned(),
        file_kind: kind_name(path),
        title: path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        file_size_bytes: std::fs::metadata(path).ok().map(|m| m.len()),
        date_added: Some(today()),
        ..Track::default()
    };
    let read = |mode| {
        Probe::open(path)
            .and_then(|p| p.options(ParseOptions::new().parsing_mode(mode)).read())
            .ok()
    };
    let Some(file) = read(ParsingMode::BestAttempt).or_else(|| read(ParsingMode::Relaxed)) else {
        return track;
    };
    let props = file.properties();
    let duration = props.duration().as_secs_f64() * 1000.0;
    track.duration_ms = (duration > 0.0).then_some(duration);
    track.bitrate_kbps = props.audio_bitrate().filter(|b| *b > 0);
    track.sample_rate_hz = props.sample_rate().filter(|r| *r > 0);
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        let text = |s: Option<std::borrow::Cow<'_, str>>| s.map(|s| s.trim().to_string());
        if let Some(t) = text(tag.title()).filter(|t| !t.is_empty()) {
            track.title = t;
        }
        track.artist = text(tag.artist()).unwrap_or_default();
        track.album = text(tag.album()).unwrap_or_default();
        track.genre = text(tag.genre()).unwrap_or_default();
        track.comment = text(tag.comment()).unwrap_or_default();
        track.label = tag
            .get_string(ItemKey::Label)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        track.remixer = tag
            .get_string(ItemKey::Remixer)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        track.year = tag.date().map(|d| i32::from(d.year)).filter(|y| *y > 0);
        // A tempo or key already in the tags isn't an analysis: left empty
        // so the track counts as unanalysed until OpenCrate (or an app) does.
    }
    track
}

/// Today as `YYYY-MM-DD` (UTC), the format the other readers give.
fn today() -> String {
    date_from_days(crate::util::now_unix() / 86_400)
}

/// `YYYY-MM-DD` for a day count since 1970-01-01.
fn date_from_days(days: i64) -> String {
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny valid WAV file: `ms` of silence, 8 kHz mono 16-bit.
    fn wav(ms: u32) -> Vec<u8> {
        let samples = 8 * ms;
        let data = samples * 2;
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + data).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(8000u32.to_le_bytes());
        b.extend(16_000u32.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend(data.to_le_bytes());
        b.extend(vec![0u8; data as usize]);
        b
    }

    #[test]
    fn folders_are_searched_and_junk_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/one.WAV"), wav(100)).unwrap();
        std::fs::write(root.join("a/b/two.mp3"), b"x").unwrap();
        std::fs::write(root.join("a/b/._two.mp3"), b"x").unwrap();
        std::fs::write(root.join("a/notes.txt"), b"x").unwrap();
        std::fs::write(root.join("single.flac"), b"x").unwrap();
        let found = music_files(&[
            root.join("a"),
            root.join("single.flac"),
            root.join("a/one.WAV"),
        ]);
        let names: Vec<String> = found
            .iter()
            .map(|p| p.strip_prefix(root).unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a/b/two.mp3", "a/one.WAV", "single.flac"]);
    }

    #[test]
    fn picked_folders_can_become_playlists() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Warmup/sub")).unwrap();
        std::fs::create_dir_all(root.join("Empty")).unwrap();
        std::fs::write(root.join("Warmup/a.mp3"), b"x").unwrap();
        std::fs::write(root.join("Warmup/sub/b.flac"), b"x").unwrap();
        std::fs::write(root.join("loose.wav"), b"x").unwrap();
        let picked = [
            root.join("Warmup"),
            root.join("Empty"),
            root.join("loose.wav"),
        ];
        let g = groups(&picked, true);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].playlist.as_deref(), Some("Warmup"));
        assert_eq!(g[0].files.len(), 2);
        assert_eq!((g[1].playlist.clone(), g[1].files.len()), (None, 1));
        // Off: everything is one library-only group.
        let g = groups(&picked, false);
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].playlist.clone(), g[0].files.len()), (None, 3));
    }

    #[test]
    fn a_track_is_read_from_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Some Song.wav");
        std::fs::write(&path, wav(2000)).unwrap();
        let t = read_track(&path);
        assert_eq!(t.title, "Some Song");
        assert_eq!(t.file_kind, "WAV File");
        assert_eq!(t.sample_rate_hz, Some(8000));
        let d = t.duration_ms.unwrap();
        assert!((d - 2000.0).abs() < 5.0, "{d}");
        assert!(t.file_size_bytes.unwrap() > 32_000);
        assert!(t.bpm.is_none() && t.beatgrid.is_empty());
        assert_eq!(t.date_added.as_deref().map(str::len), Some(10));
    }

    #[test]
    fn copies_never_overwrite_and_reuse_the_same_file() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        let a = from.path().join("Song.mp3");
        std::fs::write(&a, b"first version").unwrap();
        let one = copy_into(&a, to.path()).unwrap();
        assert_eq!(one, to.path().join("Song.mp3"));
        assert_eq!(std::fs::read(&one).unwrap(), b"first version");
        // The same file again: reused, not copied twice.
        assert_eq!(copy_into(&a, to.path()).unwrap(), one);
        // Another file with the same name: both stay.
        let other = from.path().join("sub");
        std::fs::create_dir(&other).unwrap();
        let b = other.join("Song.mp3");
        std::fs::write(&b, b"a different, longer one").unwrap();
        let two = copy_into(&b, to.path()).unwrap();
        assert_eq!(two, to.path().join("Song (2).mp3"));
        assert_eq!(std::fs::read(&one).unwrap(), b"first version");
        assert_eq!(std::fs::read(&b).unwrap(), b"a different, longer one");
        // No temporary files are left.
        assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 2);
    }

    #[test]
    fn an_unreadable_file_still_becomes_a_track() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Broken.mp3");
        std::fs::write(&path, b"not audio").unwrap();
        let t = read_track(&path);
        assert_eq!(
            (t.title.as_str(), t.file_kind.as_str()),
            ("Broken", "MP3 File")
        );
        assert!(t.duration_ms.is_none());
    }

    #[test]
    fn dates_are_civil() {
        assert_eq!(date_from_days(20750), "2026-10-24");
        assert_eq!(date_from_days(19782), "2024-02-29");
        assert_eq!(date_from_days(0), "1970-01-01");
    }
}
