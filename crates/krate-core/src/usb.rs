//! "Check USB stick": a read-only check of a DJ USB stick (a Rekordbox
//! export and/or an Engine DJ library), plus removal of a few kinds of
//! junk that are always safe to delete.
//!
//! Sticks hold exported copies, so Krate never changes their libraries or
//! audio files - fix the computer's library and re-export instead. The only
//! write is deleting junk, and each file is re-checked right before it is
//! deleted.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::health::{self, HealthReport};
use crate::parsers::{engine_dj, rekordbox_usb};
use crate::{Error, Result};

/// A mounted drive that holds a DJ library export.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stick {
    pub root: PathBuf,
    pub name: String,
    pub rekordbox: bool,
    pub engine: bool,
}

fn engine_dir(root: &Path) -> PathBuf {
    root.join("Engine Library")
}

fn stick_at(root: &Path) -> Option<Stick> {
    let rekordbox = rekordbox_usb::database_path(root).is_file()
        || root.join("PIONEER/rekordbox/export.pdb").is_file();
    let engine = engine_dir(root).join("Database2/m.db").is_file();
    (rekordbox || engine).then(|| Stick {
        root: root.to_path_buf(),
        name: root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.to_string_lossy().into_owned()),
        rekordbox,
        engine,
    })
}

/// Mounted drives with a Rekordbox export or Engine DJ library.
pub fn detect() -> Vec<Stick> {
    let mut out = Vec::new();
    #[cfg(target_os = "macos")]
    if let Ok(entries) = std::fs::read_dir("/Volumes") {
        for e in entries.flatten() {
            // The startup disk appears as a symlink to "/"; skip it.
            if e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink())
                && let Some(s) = stick_at(&e.path())
            {
                out.push(s);
            }
        }
    }
    #[cfg(windows)]
    for letter in b'D'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", letter as char));
        if let Some(s) = stick_at(&root) {
            out.push(s);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Files that are safe to delete from a stick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JunkKind {
    /// macOS "._name" AppleDouble files (Finder metadata on FAT/exFAT).
    AppleDouble,
    /// macOS Finder folder settings.
    DsStore,
    /// A lock Rekordbox leaves behind when an export is interrupted.
    ExportLock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct JunkCount {
    pub files: usize,
    pub bytes: u64,
}

/// One library on the stick and what the file check found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExportCheck {
    pub tracks: usize,
    pub playlists: usize,
    /// Why the library couldn't be read, if it couldn't.
    pub error: Option<String>,
    pub health: Option<HealthReport>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UsbReport {
    pub root: PathBuf,
    pub name: String,
    /// E.g. "MS-DOS FAT32", if known.
    pub filesystem: Option<String>,
    /// A warning about the file system, if it may cause trouble.
    pub filesystem_note: Option<String>,
    pub rekordbox: Option<ExportCheck>,
    /// Rekordbox has an older-player database (`export.pdb`) on the stick.
    pub rekordbox_has_pdb: bool,
    pub engine: Option<ExportCheck>,
    pub junk: BTreeMap<JunkKind, JunkCount>,
}

/// Check the stick at `root`. Reads only. `progress(stage, done, total)`
/// reports the file checks ("rekordbox" / "engine").
pub fn check(root: &Path, mut progress: impl FnMut(&str, usize, usize)) -> Result<UsbReport> {
    let stick = stick_at(root).ok_or_else(|| {
        Error::Unsupported("no Rekordbox export or Engine DJ library on this drive".into())
    })?;
    let filesystem = filesystem_of(root);
    let filesystem_note = filesystem.as_deref().and_then(filesystem_note);

    let rekordbox = rekordbox_usb::database_path(root).is_file().then(|| {
        export_check(rekordbox_usb::parse(root), true, |d, t| {
            progress("rekordbox", d, t)
        })
    });
    let engine = stick.engine.then(|| {
        export_check(engine_dj::parse(&engine_dir(root)), false, |d, t| {
            progress("engine", d, t)
        })
    });

    let mut junk: BTreeMap<JunkKind, JunkCount> = BTreeMap::new();
    for (kind, path) in find_junk(root) {
        let c = junk.entry(kind).or_default();
        c.files += 1;
        c.bytes += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    }

    Ok(UsbReport {
        root: root.to_path_buf(),
        name: stick.name,
        filesystem,
        filesystem_note,
        rekordbox,
        rekordbox_has_pdb: root.join("PIONEER/rekordbox/export.pdb").is_file(),
        engine,
        junk,
    })
}

fn export_check(
    parsed: Result<crate::model::ParsedLibrary>,
    numbered: bool,
    progress: impl FnMut(usize, usize),
) -> ExportCheck {
    let lib = match parsed {
        Ok(lib) => lib,
        Err(e) => {
            return ExportCheck {
                tracks: 0,
                playlists: 0,
                error: Some(e.to_string()),
                health: None,
            };
        }
    };
    let mut report = health::check(&lib, progress);
    // Players import in export order and some stop at a bad track, so show
    // each track's position ("#670").
    if numbered {
        let mut position = std::collections::HashMap::new();
        for (i, (_, t)) in lib.tracks.iter().enumerate() {
            position.entry(t.location.as_str()).or_insert(i + 1);
        }
        for t in &mut report.tracks {
            if let Some(n) = position.get(t.location.as_str()) {
                t.display = format!("#{n} · {}", t.display);
            }
        }
    }
    ExportCheck {
        tracks: lib.tracks.len(),
        playlists: lib
            .playlist_paths()
            .values()
            .flatten()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        error: None,
        health: Some(report),
    }
}

/// The kind of junk `path` is, judged by its name and (for AppleDouble)
/// its contents, or `None` if it's anything else.
fn junk_kind(path: &Path) -> Option<JunkKind> {
    let name = path.file_name()?.to_str()?;
    if name == ".DS_Store" {
        return Some(JunkKind::DsStore);
    }
    if name == ".rbxport-write.lock" {
        return Some(JunkKind::ExportLock);
    }
    if let Some(rest) = name.strip_prefix("._")
        && !rest.is_empty()
    {
        // Only real AppleDouble files: they start with magic 00 05 16 07.
        let mut head = [0u8; 4];
        let ok = std::fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut head))
            .is_ok();
        if ok && head == [0x00, 0x05, 0x16, 0x07] {
            return Some(JunkKind::AppleDouble);
        }
    }
    None
}

/// Folders macOS/Windows manage themselves; never walked or touched.
const SYSTEM_DIRS: &[&str] = &[
    ".Spotlight-V100",
    ".fseventsd",
    ".Trashes",
    ".TemporaryItems",
    "System Volume Information",
    "$RECYCLE.BIN",
];

/// Every junk file on the stick.
fn find_junk(root: &Path) -> Vec<(JunkKind, PathBuf)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let path = e.path();
            if t.is_symlink() {
                continue;
            }
            if t.is_dir() {
                let name = e.file_name();
                if !SYSTEM_DIRS.iter().any(|s| name == *s) {
                    stack.push(path);
                }
            } else if t.is_file()
                && let Some(kind) = junk_kind(&path)
            {
                out.push((kind, path));
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct Removed {
    pub files: usize,
    pub bytes: u64,
    /// Files that couldn't be deleted, with the reason.
    pub failed: Vec<(PathBuf, String)>,
}

/// Delete the chosen kinds of junk from the stick. Each file is re-checked
/// right before deletion. Refuses to remove an export lock while Rekordbox
/// is running (it may be exporting right now).
pub fn remove_junk(root: &Path, kinds: &[JunkKind], rekordbox_running: bool) -> Result<Removed> {
    if stick_at(root).is_none() {
        return Err(Error::Unsupported(
            "no Rekordbox export or Engine DJ library on this drive".into(),
        ));
    }
    if rekordbox_running && kinds.contains(&JunkKind::ExportLock) {
        return Err(Error::Unsupported(
            "Rekordbox is running and may be exporting; close it before removing the export lock"
                .into(),
        ));
    }
    let mut removed = Removed::default();
    for (kind, path) in find_junk(root) {
        if !kinds.contains(&kind) || junk_kind(&path) != Some(kind) {
            continue;
        }
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        match std::fs::remove_file(&path) {
            Ok(()) => {
                removed.files += 1;
                removed.bytes += bytes;
            }
            Err(e) => removed.failed.push((path, e.to_string())),
        }
    }
    Ok(removed)
}

/// The file system's name, e.g. "MS-DOS FAT32".
fn filesystem_of(root: &Path) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("diskutil")
            .arg("info")
            .arg(root)
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines()
            .find_map(|l| l.trim().strip_prefix("File System Personality:"))
            .map(|s| s.trim().to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = root;
        None
    }
}

fn filesystem_note(fs: &str) -> Option<String> {
    let lower = fs.to_lowercase();
    if lower.contains("apfs") {
        Some("APFS is a Mac-only format that DJ players can't read. Reformat the stick as FAT32 or exFAT.".into())
    } else if lower.contains("hfs") {
        Some("HFS+ (Mac OS Extended) isn't supported by every player and can't be used on Windows. FAT32 or exFAT is the safe choice.".into())
    } else if lower.contains("ntfs") {
        Some(
            "Many players can't read NTFS (or only read it). FAT32 or exFAT is the safe choice."
                .into(),
        )
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_removes_only_real_junk() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir_all(root.join("PIONEER/rekordbox")).unwrap();
        std::fs::write(root.join("PIONEER/rekordbox/export.pdb"), b"pdb").unwrap();
        std::fs::create_dir_all(root.join("Contents/A")).unwrap();
        let track = root.join("Contents/A/track.mp3");
        std::fs::write(&track, b"audio").unwrap();
        // A real AppleDouble file, and a "._" file that isn't one.
        std::fs::write(root.join("Contents/A/._track.mp3"), [0, 5, 0x16, 7, 0, 2]).unwrap();
        std::fs::write(root.join("Contents/A/._not-appledouble.mp3"), b"ID3...").unwrap();
        std::fs::write(root.join("Contents/.DS_Store"), b"x").unwrap();
        std::fs::write(root.join("PIONEER/rekordbox/.rbxport-write.lock"), b"").unwrap();
        std::fs::create_dir_all(root.join(".Trashes")).unwrap();
        std::fs::write(root.join(".Trashes/._x"), [0, 5, 0x16, 7]).unwrap();

        let report = check(root, |_, _, _| {}).unwrap();
        assert_eq!(report.junk[&JunkKind::AppleDouble].files, 1);
        assert_eq!(report.junk[&JunkKind::DsStore].files, 1);
        assert_eq!(report.junk[&JunkKind::ExportLock].files, 1);

        // The lock can't go while Rekordbox runs.
        assert!(remove_junk(root, &[JunkKind::ExportLock], true).is_err());
        let removed =
            remove_junk(root, &[JunkKind::AppleDouble, JunkKind::DsStore], false).unwrap();
        assert_eq!(removed.files, 2);
        assert!(track.is_file());
        assert!(root.join("Contents/A/._not-appledouble.mp3").is_file());
        assert!(root.join(".Trashes/._x").is_file());
        assert!(root.join("PIONEER/rekordbox/.rbxport-write.lock").is_file());
    }
}
