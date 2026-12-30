//! The music files of a cloud backup: stored like every other object, under
//! their SHA-256, with their absolute path in the manifest.
//!
//! Live files are only ever read. One that is only online (iCloud, OneDrive,
//! Dropbox "online only") is never opened, because that would download it.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::backup::{
    FileRef, Kind, MusicRestored, Part, Run, Uploader, check, fetch, hex, object_path, sha256,
};
use super::store::{Store, cancelled, is_full};
use crate::backup::write_atomically;
use crate::{Error, Result};

/// Left free in the destination, for the libraries of later backups.
pub(super) const RESERVE: u64 = 500_000_000;
/// The list of copied files is saved to the cloud this often, so that an
/// interrupted run doesn't leave them unnamed.
const CHECKPOINT_FILES: usize = 100;
const CHECKPOINT_BYTES: u64 = 1_000_000_000;
/// After this many failed uploads in a row, the cloud is taken to be gone.
const GIVE_UP: usize = 3;
/// Remembers each file's hash, in the work folder.
const CACHE: &str = "music-hashes.json";

const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "aac", "mp4", "wav", "aif", "aiff", "flac", "alac", "ogg", "opus", "wma",
];

/// A music file's path must be a plain absolute path to an audio file. Used
/// for what is read here and, above all, for what a manifest asks to write.
fn is_music_path(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

/// Is the file's content not on this computer? Looking at it is harmless;
/// reading it would download it.
pub(crate) fn online_only(meta: &fs::Metadata) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const SF_DATALESS: u32 = 0x4000_0000;
        meta.st_flags() & SF_DATALESS != 0
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Offline, recall on open, recall on data access.
        meta.file_attributes() & (0x1000 | 0x0004_0000 | 0x0040_0000) != 0
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = meta;
        false
    }
}

/// iCloud's older placeholder: `.name.icloud` in place of the file.
fn has_icloud_placeholder(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.icloud")).exists()
}

/// Size and change time: when both are as before, the file isn't read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stat {
    size: u64,
    /// Nanoseconds since the Unix epoch.
    modified: u64,
}

fn stat_of(meta: &fs::Metadata) -> Stat {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64);
    Stat {
        size: meta.len(),
        modified,
    }
}

#[derive(Serialize, Deserialize)]
struct Hashed {
    size: u64,
    modified: u64,
    sha256: String,
}

type Cache = HashMap<String, Hashed>;

/// A missing or damaged cache only means the files are read again.
fn load_cache(work_dir: &Path) -> Cache {
    fs::read(work_dir.join(CACHE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_cache(work_dir: &Path, cache: &Cache) {
    let saved = serde_json::to_vec(cache)
        .map_err(Error::from)
        .and_then(|bytes| write_atomically(&work_dir.join(CACHE), &bytes));
    if let Err(e) = saved {
        log::warn!("couldn't remember the music files' checksums: {e}");
    }
}

/// [`sha256`] that can be stopped between blocks.
fn hash_unless_stopped(path: &Path, cancel: &AtomicBool) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        check(cancel)?;
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// A file that has to be read, and probably uploaded.
struct Todo {
    path: String,
    stat: Stat,
}

/// What was left out, for the warnings.
#[derive(Default)]
struct Skipped {
    missing: usize,
    online: usize,
    unusable: usize,
    failed: usize,
    /// Why the last one failed.
    reason: String,
    changed: usize,
}

/// One backup's music.
pub(super) struct Music {
    /// Path → copy the destination holds. A file that hasn't been copied (or
    /// can't be) keeps the copy of the previous backup, if there was one.
    files: HashMap<String, FileRef>,
    /// Paths whose entry in `files` is the previous backup's.
    older: BTreeSet<String>,
    todo: Vec<Todo>,
    cache: Cache,
    skipped: Skipped,
}

impl Music {
    /// Sort the files into those the destination has and those to copy. Only
    /// looks at them; nothing is read.
    pub(super) fn plan(
        up: &Uploader,
        paths: &[PathBuf],
        mut previous: HashMap<String, FileRef>,
        run: &Run,
    ) -> Music {
        let mut music = Music {
            files: HashMap::new(),
            older: BTreeSet::new(),
            todo: Vec::new(),
            cache: if paths.is_empty() {
                Cache::new()
            } else {
                load_cache(run.work_dir)
            },
            skipped: Skipped::default(),
        };
        let paths: BTreeSet<&PathBuf> = paths.iter().collect();
        for path in paths {
            let Some(name) = path.to_str().filter(|_| is_music_path(path)) else {
                music.skipped.unusable += 1;
                continue;
            };
            let name = name.to_string();
            let earlier = previous.remove(&name).filter(|f| up.has(&f.sha256, f.size));
            let keep_earlier = |music: &mut Music| {
                if let Some(f) = earlier.clone() {
                    music.older.insert(name.clone());
                    music.files.insert(name.clone(), f);
                }
            };
            let meta = match fs::metadata(path) {
                Ok(meta) if meta.is_file() => meta,
                Ok(_) => {
                    music.skipped.missing += 1;
                    keep_earlier(&mut music);
                    continue;
                }
                Err(e) => {
                    if has_icloud_placeholder(path) {
                        music.skipped.online += 1;
                    } else if e.kind() == ErrorKind::NotFound {
                        music.skipped.missing += 1;
                    } else {
                        music.skipped.failed += 1;
                        music.skipped.reason = e.to_string();
                    }
                    keep_earlier(&mut music);
                    continue;
                }
            };
            let stat = stat_of(&meta);
            let known = music.cache.get(&name).filter(|h| {
                h.size == stat.size && h.modified == stat.modified && up.has(&h.sha256, h.size)
            });
            if let Some(hashed) = known {
                let file = FileRef {
                    path: name.clone(),
                    size: stat.size,
                    sha256: hashed.sha256.clone(),
                };
                music.files.insert(name, file);
                continue;
            }
            keep_earlier(&mut music);
            if online_only(&meta) {
                music.skipped.online += 1;
            } else {
                music.todo.push(Todo { path: name, stat });
            }
        }
        music
    }

    /// The music part as it stands, if it holds anything.
    pub(super) fn part(&self) -> Option<Part> {
        if self.files.is_empty() {
            return None;
        }
        let mut files: Vec<FileRef> = self.files.values().cloned().collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Some(Part {
            kind: Kind::Music,
            source: format!("{} music files", files.len()),
            schema_version: None,
            files,
        })
    }

    /// Copy what is to be copied, and return what the user should know.
    /// `checkpoint` saves the part so far to the destination. Nothing that
    /// goes wrong here fails the backup.
    pub(super) fn copy(
        &mut self,
        up: &mut Uploader,
        run: &Run,
        checkpoint: &mut dyn FnMut(Part),
    ) -> Vec<String> {
        let todo = std::mem::take(&mut self.todo);
        let count = todo.len();
        let total: u64 = todo.iter().map(|t| t.stat.size).sum();
        // `None`: the destination doesn't say how much room it has.
        let mut room = if todo.is_empty() {
            None
        } else {
            up.store
                .free_space()
                .unwrap_or_else(|e| {
                    log::warn!("couldn't ask for the free space: {e}");
                    None
                })
                .map(|free| free.saturating_sub(RESERVE))
        };
        let free = room;

        let mut done = 0;
        // Left out for lack of room: how many and how big.
        let mut too_big = (0, 0);
        // Not reached because the run ended early.
        let mut left = (0, 0);
        let mut full = false;
        let mut in_a_row = 0;
        let mut since_checkpoint = (0, 0);
        for (i, item) in todo.iter().enumerate() {
            let rest = || (count - i, total - done);
            if run.cancel.load(Ordering::Relaxed) || full || in_a_row == GIVE_UP {
                left = rest();
                break;
            }
            (run.progress)(&format!(
                "Copying music ({}/{count}, {})",
                i + 1,
                of_size(done, total)
            ));
            let size = item.stat.size;
            done += size;
            let path = Path::new(&item.path);
            let hash = match hash_unless_stopped(path, run.cancel) {
                Ok(hash) => hash,
                Err(_) if run.cancel.load(Ordering::Relaxed) => {
                    left = (count - i, total - done + size);
                    break;
                }
                Err(e) => {
                    self.skipped.failed += 1;
                    self.skipped.reason = e.to_string();
                    continue;
                }
            };
            if !up.has(&hash, size) {
                if room.is_some_and(|room| size > room) {
                    too_big = (too_big.0 + 1, too_big.1 + size);
                    continue;
                }
                match up.put(path, &hash, size) {
                    Ok(()) => in_a_row = 0,
                    Err(_) if run.cancel.load(Ordering::Relaxed) => {
                        left = (count - i, total - done + size);
                        break;
                    }
                    Err(e) if is_full(&e) => {
                        full = true;
                        left = (count - i, total - done + size);
                        break;
                    }
                    Err(e) => {
                        in_a_row += 1;
                        self.skipped.failed += 1;
                        self.skipped.reason = e.to_string();
                        continue;
                    }
                }
                // Written to meanwhile (new tags, say): the object may not
                // hold what its name says, so it goes.
                if fs::metadata(path).map(|m| stat_of(&m)).ok() != Some(item.stat) {
                    if let Err(e) = up.forget(&object_path(up.device, &hash), &hash) {
                        log::warn!("couldn't remove a half-changed copy: {e}");
                    }
                    self.skipped.changed += 1;
                    continue;
                }
                room = room.map(|room| room - size);
                since_checkpoint = (since_checkpoint.0 + 1, since_checkpoint.1 + size);
            }
            self.cache.insert(
                item.path.clone(),
                Hashed {
                    size,
                    modified: item.stat.modified,
                    sha256: hash.clone(),
                },
            );
            self.older.remove(&item.path);
            self.files.insert(
                item.path.clone(),
                FileRef {
                    path: item.path.clone(),
                    size,
                    sha256: hash,
                },
            );
            if since_checkpoint.0 >= CHECKPOINT_FILES || since_checkpoint.1 >= CHECKPOINT_BYTES {
                since_checkpoint = (0, 0);
                save_cache(run.work_dir, &self.cache);
                if let Some(part) = self.part() {
                    checkpoint(part);
                }
            }
        }
        if count > 0 {
            save_cache(run.work_dir, &self.cache);
        }

        let mut warnings = Vec::new();
        if too_big.0 > 0 {
            warnings.push(format!(
                "Not all music fits. Left out: {} ({}); only {} can still be used there.",
                files(too_big.0),
                size_text(too_big.1),
                size_text(free.unwrap_or_default()),
            ));
        }
        if left.0 > 0 {
            let (n, bytes) = (files(left.0), size_text(left.1));
            warnings.push(if full {
                format!("The destination is full. Not copied: {n} ({bytes}).")
            } else if run.cancel.load(Ordering::Relaxed) {
                format!("Stopped. Not copied yet: {n} ({bytes}); the next backup continues.")
            } else {
                format!(
                    "Copying the music was given up after repeated failures ({}). Not copied: {n} ({bytes}).",
                    self.skipped.reason
                )
            });
        }
        let skipped = &self.skipped;
        let mut note = |n: usize, one: &str, many: &str| {
            if n > 0 {
                let what = if n == 1 { one } else { many };
                warnings.push(format!("{} {what}.", files(n)));
            }
        };
        note(
            skipped.missing,
            "wasn't found on this computer",
            "weren't found on this computer",
        );
        note(
            skipped.online,
            "is only online, not on this computer, and was skipped",
            "are only online, not on this computer, and were skipped",
        );
        note(
            skipped.unusable,
            "was skipped: not an audio file with a full path",
            "were skipped: not an audio file with a full path",
        );
        note(
            skipped.changed,
            "changed while being copied; the next backup takes it",
            "changed while being copied; the next backup takes them",
        );
        if skipped.failed > 0 {
            warnings.push(format!(
                "{} couldn't be copied ({}).",
                files(skipped.failed),
                skipped.reason
            ));
        }
        if !self.older.is_empty() {
            warnings.push(format!(
                "The backup keeps the earlier copy of {} of these.",
                self.older.len()
            ));
        }
        warnings
    }
}

fn files(n: usize) -> String {
    if n == 1 {
        "1 music file".into()
    } else {
        format!("{n} music files")
    }
}

fn size_text(bytes: u64) -> String {
    let bytes = bytes as f64;
    if bytes >= 1e9 {
        format!("{:.1} GB", bytes / 1e9)
    } else {
        format!("{:.0} MB", bytes / 1e6)
    }
}

/// "0.4 of 52.5 GB".
fn of_size(done: u64, total: u64) -> String {
    let (unit, name) = if total >= 1_000_000_000 {
        (1e9, "GB")
    } else {
        (1e6, "MB")
    };
    format!(
        "{:.1} of {:.1} {name}",
        done as f64 / unit,
        total as f64 / unit
    )
}

/// Is the drive `path` is on connected? Creating its folders otherwise would
/// make a stand-in on the system disk.
fn drive_present(path: &Path) -> bool {
    // macOS mounts drives as `/Volumes/<name>`.
    if let Ok(rest) = path.strip_prefix("/Volumes") {
        let Some(name) = rest.components().next() else {
            return false;
        };
        let volume = Path::new("/Volumes").join(name);
        return is_mounted(&volume);
    }
    // Windows: `D:\` or `\\server\share\`; elsewhere `/`.
    let root: PathBuf = path
        .components()
        .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        .collect();
    root.is_dir()
}

/// A folder left behind in `/Volumes` isn't a drive: a mounted one is on
/// another device (the startup disk is listed as a link).
fn is_mounted(volume: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = fs::symlink_metadata(volume) else {
            return false;
        };
        meta.is_symlink() || fs::metadata("/Volumes").is_ok_and(|parent| parent.dev() != meta.dev())
    }
    #[cfg(not(unix))]
    {
        volume.is_dir()
    }
}

enum Outcome {
    Added,
    Present,
    Different,
}

/// Put one file back, if it is missing.
fn restore_one(
    store: &dyn Store,
    device: &str,
    file: &FileRef,
    to: &Path,
    cancel: &AtomicBool,
) -> Result<Outcome> {
    match fs::symlink_metadata(to) {
        Ok(_) => {
            // Something is there: it stays, whatever it is.
            let same = fs::metadata(to).is_ok_and(|m| {
                m.is_file()
                    && m.len() == file.size
                    && (online_only(&m) || sha256(to).is_ok_and(|hash| hash == file.sha256))
            });
            return Ok(if same {
                Outcome::Present
            } else {
                Outcome::Different
            });
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    if has_icloud_placeholder(to) {
        return Ok(Outcome::Present);
    }
    let folder = to.parent().ok_or_else(|| Error::NotFound(to.into()))?;
    fs::create_dir_all(folder)?;
    // Removed, with anything left in it, when `staging` goes out of scope.
    let staging = tempfile::Builder::new()
        .prefix(".opencrate-part-")
        .tempdir_in(folder)?;
    let part = staging.path().join("file");
    fetch(store, device, file, &part, cancel)?;
    fs::OpenOptions::new().write(true).open(&part)?.sync_all()?;
    // Like a rename, but it refuses to replace a file that appeared meanwhile.
    let part = tempfile::TempPath::try_from_path(&part)?;
    if let Err(e) = part.persist_noclobber(to) {
        if to.exists() {
            return Ok(Outcome::Different);
        }
        // Some drives (exFAT) can't refuse; there is nothing there.
        fs::rename(&e.path, to)?;
    }
    Ok(Outcome::Added)
}

pub(super) fn restore(
    store: &dyn Store,
    device: &str,
    list: &[FileRef],
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> Result<MusicRestored> {
    let mut out = MusicRestored::default();
    let mut unplugged = 0;
    let mut failed = 0;
    let mut reason = String::new();
    for (i, file) in list.iter().enumerate() {
        check(cancel)?;
        progress(&format!("Restoring music ({}/{})", i + 1, list.len()));
        let to = Path::new(&file.path);
        if !is_music_path(to) {
            failed += 1;
            reason = format!("not a usable music file path: {}", file.path);
            continue;
        }
        if !drive_present(to) {
            unplugged += 1;
            continue;
        }
        match restore_one(store, device, file, to, cancel) {
            Ok(Outcome::Added) => out.added += 1,
            Ok(Outcome::Present) => out.present += 1,
            Ok(Outcome::Different) => out.different += 1,
            Err(e) if is_full(&e) => return Err(e),
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(cancelled());
                }
                log::warn!("couldn't restore {}: {e}", file.path);
                failed += 1;
                reason = e.to_string();
            }
        }
    }
    if unplugged == 0 && failed == 0 {
        return Ok(out);
    }
    let mut message = format!(
        "{} added, {} already there, {} different and left as they are.",
        out.added, out.present, out.different
    );
    if unplugged > 0 {
        message += &format!(
            " {} weren't restored because their drive isn't connected.",
            files(unplugged)
        );
    }
    if failed > 0 {
        message += &format!(" {} couldn't be restored ({reason}).", files(failed));
    }
    Err(Error::Invalid(message))
}
