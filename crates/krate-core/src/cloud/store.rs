//! The few things a cloud destination has to do. Paths are relative to the
//! destination, with `/` separators.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    /// Only a placeholder is on this computer (iCloud Drive).
    pub online_only: bool,
}

/// A "trait" is Rust's interface: each destination type implements these.
/// `Send + Sync` lets a store be used from a background thread.
pub trait Store: Send + Sync {
    /// Every file under `dir` (recursively), sorted. A missing `dir` is empty.
    fn list(&self, dir: &str) -> Result<Vec<Entry>>;
    /// Copy a local file to `to`, replacing it. It appears complete or not at all.
    fn upload(&self, from: &Path, to: &str, cancel: &AtomicBool) -> Result<()>;
    /// Copy `from` to the local file `to`, which appears complete or not at all.
    fn download(&self, from: &str, to: &Path, cancel: &AtomicBool) -> Result<()>;
    /// Delete one file (and folders this leaves empty). Missing is fine.
    fn delete(&self, path: &str) -> Result<()>;
    /// Bytes that can still be stored. `None`: the destination doesn't say.
    fn free_space(&self) -> Result<Option<u64>>;
}

/// What a full destination (or disk) is reported as, see [`is_full`].
pub const CLOUD_FULL: &str = "the cloud account is full";
pub const DISK_FULL: &str = "this computer's disk is full";

/// Did this fail because there is no room left?
pub fn is_full(error: &Error) -> bool {
    use std::io::ErrorKind::{QuotaExceeded, StorageFull};
    match error {
        Error::Io(e) => matches!(e.kind(), StorageFull | QuotaExceeded),
        Error::Invalid(message) => message == CLOUD_FULL || message == DISK_FULL,
        _ => false,
    }
}

/// Free space of the filesystem `folder` is on, if the system lists it.
fn disk_free(folder: &Path) -> Option<u64> {
    // Windows' `canonicalize` adds a `\\?\` prefix no mount point has.
    let folder = if cfg!(windows) {
        std::path::absolute(folder).ok()?
    } else {
        fs::canonicalize(folder).ok()?
    };
    let disks = sysinfo::Disks::new_with_refreshed_list();
    // The disk mounted closest above the folder.
    let disk = disks
        .list()
        .iter()
        .filter(|d| folder.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())?;
    // A network volume that isn't listed would look like the system disk.
    if folder.starts_with("/Volumes") && disk.mount_point() == Path::new("/") {
        return None;
    }
    Some(disk.available_space())
}

/// Refuse paths that could leave the destination.
pub fn check_path(path: &str) -> Result<()> {
    let bad = path.is_empty()
        || path.contains('\\')
        || path.contains(':')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    if bad {
        return Err(Error::Invalid(format!("not a usable cloud path: {path:?}")));
    }
    Ok(())
}

pub fn cancelled() -> Error {
    Error::Invalid("stopped".into())
}

/// A destination that is a folder on disk.
pub struct FolderStore {
    root: PathBuf,
}

impl FolderStore {
    /// `root` must exist: an unplugged drive or a signed-out service should
    /// be an error, not a new empty folder.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        if !root.is_dir() {
            return Err(Error::NotFound(root));
        }
        Ok(Self { root })
    }

    fn local(&self, path: &str) -> Result<PathBuf> {
        check_path(path)?;
        Ok(path
            .split('/')
            .fold(self.root.clone(), |p, part| p.join(part)))
    }
}

/// Copy under a temporary name, flush to disk, then rename into place.
fn copy_atomic(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<()> {
    use std::io::{Read, Write};
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(".opencrate-part");
    let tmp = to.with_file_name(name);
    let result = (|| -> Result<()> {
        let mut input = fs::File::open(from)?;
        let mut output = fs::File::create(&tmp)?;
        let mut buffer = vec![0u8; 1 << 20];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            output.write_all(&buffer[..n])?;
        }
        output.sync_all()?;
        fs::rename(&tmp, to)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

impl Store for FolderStore {
    fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let start = self.local(dir)?;
        let mut out = Vec::new();
        let mut stack = vec![(start, dir.to_string())];
        while let Some((folder, relative)) = stack.pop() {
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                // iCloud Drive keeps `.name.icloud` for a file not downloaded.
                let placeholder = name
                    .strip_prefix('.')
                    .and_then(|n| n.strip_suffix(".icloud"));
                if (name.starts_with('.') && placeholder.is_none())
                    || name.ends_with(".opencrate-part")
                {
                    continue;
                }
                let meta = entry.metadata()?;
                let path = format!("{relative}/{}", placeholder.unwrap_or(&name));
                if meta.is_dir() {
                    stack.push((entry.path(), path));
                } else if meta.is_file() {
                    out.push(Entry {
                        path,
                        size: meta.len(),
                        online_only: placeholder.is_some(),
                    });
                }
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    fn upload(&self, from: &Path, to: &str, cancel: &AtomicBool) -> Result<()> {
        copy_atomic(from, &self.local(to)?, cancel)
    }

    fn free_space(&self) -> Result<Option<u64>> {
        Ok(disk_free(&self.root))
    }

    fn download(&self, from: &str, to: &Path, cancel: &AtomicBool) -> Result<()> {
        let source = self.local(from)?;
        if !source.is_file() {
            let name = source.file_name().unwrap_or_default().to_string_lossy();
            if source.with_file_name(format!(".{name}.icloud")).exists() {
                return Err(Error::Invalid(format!(
                    "{name} is only in iCloud: download it in Finder first"
                )));
            }
            return Err(Error::NotFound(source));
        }
        copy_atomic(&source, to, cancel)
    }

    fn delete(&self, path: &str) -> Result<()> {
        let file = self.local(path)?;
        match fs::remove_file(&file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        }
        let mut folder = file.parent();
        // `remove_dir` only removes empty folders, so this stops by itself.
        while let Some(dir) = folder.filter(|d| *d != self.root) {
            if fs::remove_dir(dir).is_err() {
                break;
            }
            folder = dir.parent();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_go_up_list_come_down_and_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let cloud = dir.path().join("cloud");
        fs::create_dir(&cloud).unwrap();
        let local = dir.path().join("a.txt");
        fs::write(&local, b"hello").unwrap();
        let store = FolderStore::new(&cloud).unwrap();
        let go = AtomicBool::new(false);
        assert!(store.list("OpenCrate").unwrap().is_empty());
        store.upload(&local, "OpenCrate/x/a.txt", &go).unwrap();
        assert_eq!(
            store.list("OpenCrate").unwrap(),
            [Entry {
                path: "OpenCrate/x/a.txt".into(),
                size: 5,
                online_only: false
            }]
        );
        let back = dir.path().join("back.txt");
        store.download("OpenCrate/x/a.txt", &back, &go).unwrap();
        assert_eq!(fs::read(&back).unwrap(), b"hello");
        store.delete("OpenCrate/x/a.txt").unwrap();
        assert!(!cloud.join("OpenCrate").exists());
        assert!(cloud.exists());
        assert!(store.free_space().unwrap().is_some_and(|free| free > 0));
    }

    #[test]
    fn a_stopped_copy_leaves_nothing_and_paths_cannot_escape() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("a.txt");
        fs::write(&local, b"hello").unwrap();
        let store = FolderStore::new(dir.path()).unwrap();
        let stop = AtomicBool::new(true);
        assert!(store.upload(&local, "x/a.txt", &stop).is_err());
        assert!(store.list("x").unwrap().is_empty());
        for bad in ["../a", "/a", "a//b", "a\\b", "C:/a", ""] {
            assert!(check_path(bad).is_err(), "{bad}");
        }
        assert!(FolderStore::new(dir.path().join("gone")).is_err());
    }
}
