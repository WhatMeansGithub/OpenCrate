//! Where OpenCrate keeps its own data (library database, backups, tag
//! backups, downloaded modules), and moving it somewhere else.
//!
//! By default that's the per-user app data folder. The user can choose
//! another one (a bigger drive, a synced folder): the choice is a tiny
//! pointer file in the *default* folder (the database can't hold it, it is
//! what's being located). The choice only takes effect when the app starts,
//! so a running app never has two data folders.
//!
//! Moving copies, verifies, and only then switches the pointer; the old
//! folder is never deleted or changed. If a chosen folder can't be found at
//! startup (e.g. an unplugged drive), [`resolve`] says so instead of falling
//! back to the default: that would quietly open an outdated library.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// The pointer file, in the default data folder.
pub const POINTER: &str = "data-location.json";

#[derive(Serialize, Deserialize)]
struct Pointer {
    folder: PathBuf,
}

/// Where the data lives this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub folder: PathBuf,
    /// A folder the user chose (not the default).
    pub custom: bool,
    /// Set when the chosen folder can't be used: nothing should be read
    /// from or written to `folder`.
    pub problem: Option<String>,
}

/// The data folder: the user's choice if there is one, else `default`.
pub fn resolve(default: &Path) -> Resolved {
    let default_result = || Resolved {
        folder: default.to_path_buf(),
        custom: false,
        problem: None,
    };
    let Ok(text) = fs::read_to_string(default.join(POINTER)) else {
        return default_result();
    };
    let Ok(pointer) = serde_json::from_str::<Pointer>(&text) else {
        // A damaged pointer: don't guess where the data is.
        return Resolved {
            problem: Some(format!(
                "OpenCrate couldn't read {} (it says where your data folder is). Delete that file to use the standard folder, or restore it.",
                default.join(POINTER).display()
            )),
            ..default_result()
        };
    };
    let problem = (!pointer.folder.is_dir()).then(|| {
        format!(
            "OpenCrate's data folder {} isn't available. If it's on a drive, connect it and restart OpenCrate.",
            pointer.folder.display()
        )
    });
    Resolved {
        folder: pointer.folder,
        custom: true,
        problem,
    }
}

/// Make `folder` the data folder from the next start (written atomically).
pub fn set_pointer(default: &Path, folder: &Path) -> Result<()> {
    fs::create_dir_all(default)?;
    let json = serde_json::to_vec_pretty(&Pointer {
        folder: folder.to_path_buf(),
    })?;
    let tmp = default.join(format!("{POINTER}.tmp"));
    fs::write(&tmp, json)?;
    fs::rename(&tmp, default.join(POINTER))?;
    Ok(())
}

/// Use the default folder again from the next start.
pub fn clear_pointer(default: &Path) -> Result<()> {
    match fs::remove_file(default.join(POINTER)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// `path` with links resolved, also when its last parts don't exist yet
/// (the nearest existing folder is resolved, the rest appended).
fn canonical(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if let Ok(resolved) = fs::canonicalize(&current) {
            return rest.iter().rev().fold(resolved, |p, part| p.join(part));
        }
        match (current.file_name().map(|n| n.to_owned()), current.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                current = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::Unsupported(msg.into())
}

/// Is moving the data from `from` to `to` possible? `to` must be an empty
/// folder (or one that doesn't exist yet) outside `from`, and not the same.
pub fn check_destination(from: &Path, to: &Path) -> Result<()> {
    let (from_c, to_c) = (canonical(from), canonical(to));
    if from_c == to_c {
        return Err(invalid("that's the folder OpenCrate already uses"));
    }
    if to_c.starts_with(&from_c) {
        return Err(invalid(
            "choose a folder outside OpenCrate's current data folder",
        ));
    }
    if from_c.starts_with(&to_c) {
        return Err(invalid(
            "choose a folder that doesn't contain OpenCrate's current data folder",
        ));
    }
    if to.exists() {
        if !to.is_dir() {
            return Err(invalid("that's a file, not a folder"));
        }
        let junk = |n: &str| n == ".DS_Store" || n == "Thumbs.db" || n == "desktop.ini";
        let used = fs::read_dir(to)?
            .flatten()
            .any(|e| !junk(&e.file_name().to_string_lossy()));
        if used {
            return Err(invalid(
                "that folder isn't empty: choose an empty one (or make a new folder)",
            ));
        }
    }
    Ok(())
}

/// The sync service whose folder `path` is in, if it looks like one. A live
/// database there can be corrupted: the service copies and replaces files
/// while they're being written.
pub fn synced_service(path: &Path) -> Option<&'static str> {
    // Links resolved too (~/Dropbox often points into ~/Library/CloudStorage).
    [path.to_path_buf(), canonical(path)]
        .iter()
        .find_map(|p| service_by_name(&p.to_string_lossy()))
}

fn service_by_name(path: &str) -> Option<&'static str> {
    // Either separator, whatever system the path came from.
    let path = path.replace('\\', "/").to_lowercase();
    path.split('/').find_map(|part| {
        // "Dropbox (Work)", "OneDrive - Company", "GoogleDrive-name@mail".
        let starts = |name: &str| {
            part.strip_prefix(name).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(" (") || rest.starts_with(['-', ' '])
            })
        };
        if part == "dropbox" || part.starts_with("dropbox (") {
            Some("Dropbox")
        } else if part == "google drive" || part == "my drive" || starts("googledrive") {
            Some("Google Drive")
        } else if starts("onedrive") {
            Some("OneDrive")
        } else if ["mobile documents", "icloud drive", "iclouddrive"].contains(&part) {
            Some("iCloud Drive")
        } else {
            None
        }
    })
}

/// What a copy did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Copied {
    pub files: usize,
    pub bytes: u64,
}

/// Every file under `dir` (relative paths), skipping the pointer file and
/// anything `skip` says to leave out.
fn files_under(dir: &Path, skip: &dyn Fn(&Path) -> bool) -> Result<Vec<(PathBuf, u64)>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for entry in fs::read_dir(dir.join(&rel))?.flatten() {
            let rel_path = rel.join(entry.file_name());
            if rel_path == Path::new(POINTER) || skip(&rel_path) {
                continue;
            }
            let meta = entry.metadata()?;
            if meta.is_dir() {
                stack.push(rel_path);
            } else if meta.is_file() {
                out.push((rel_path, meta.len()));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Copy the files of `from` into `to` that `to` doesn't have (or has with a
/// different size), keeping the folder layout. Each file is written under a
/// temporary name and renamed, so an interrupted copy never leaves a
/// half-written file that looks complete. `skip` leaves out files (relative
/// paths); `progress(bytes done, bytes total)` is called as it goes. Running
/// it again copies only what changed since.
pub fn copy_missing(
    from: &Path,
    to: &Path,
    skip: &dyn Fn(&Path) -> bool,
    progress: &dyn Fn(u64, u64),
) -> Result<Copied> {
    let files = files_under(from, skip)?;
    let total: u64 = files.iter().map(|f| f.1).sum();
    let (mut done, mut out) = (0u64, Copied::default());
    for (rel, size) in &files {
        let dest = to.join(rel);
        let same = fs::metadata(&dest).is_ok_and(|m| m.len() == *size);
        if !same {
            if let Some(dir) = dest.parent() {
                fs::create_dir_all(dir)?;
            }
            let tmp = dest.with_extension(format!(
                "{}.copying",
                dest.extension()
                    .map(|e| e.to_string_lossy())
                    .unwrap_or_default()
            ));
            fs::copy(from.join(rel), &tmp)?;
            fs::rename(&tmp, &dest)?;
            out.files += 1;
            out.bytes += size;
        }
        done += size;
        progress(done, total);
    }
    Ok(out)
}

/// Does `to` hold every file of `from` (except `skip`) at the same size?
/// Returns the first missing or different one.
pub fn first_difference(
    from: &Path,
    to: &Path,
    skip: &dyn Fn(&Path) -> bool,
) -> Result<Option<PathBuf>> {
    for (rel, size) in files_under(from, skip)? {
        if !fs::metadata(to.join(&rel)).is_ok_and(|m| m.len() == size) {
            return Ok(Some(rel));
        }
    }
    Ok(None)
}

/// Is this one of OpenCrate's own database files (not a `-wal` / `-shm`
/// companion, which belong to it and are never copied by themselves)?
pub fn is_database(rel: &Path) -> bool {
    rel.file_name().is_some_and(|n| n == "krate.db")
}

/// Is it a `krate.db-wal` / `-shm` companion?
pub fn is_database_companion(rel: &Path) -> bool {
    rel.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("krate.db-"))
}

/// The relative paths of every OpenCrate database under `dir`.
pub fn databases(dir: &Path) -> Result<Vec<PathBuf>> {
    Ok(files_under(dir, &|_| false)?
        .into_iter()
        .map(|f| f.0)
        .filter(|p| is_database(p))
        .collect())
}

/// A consistent copy of the database `from` at `to` (which must not exist),
/// made by SQLite itself (`VACUUM INTO`), so it's right even while the app
/// has `from` open and is writing to it. The copy is checked
/// (`PRAGMA integrity_check`) and removed again if it isn't sound.
pub fn snapshot_database(from: &Path, to: &Path) -> Result<()> {
    use rusqlite::{Connection, OpenFlags};
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = to.with_extension("db.copying");
    let _ = fs::remove_file(&tmp);
    {
        let source = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        source.execute("VACUUM INTO ?1", [tmp.to_string_lossy().as_ref()])?;
    }
    let verdict: String = {
        let copy = Connection::open_with_flags(&tmp, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        copy.query_row("PRAGMA integrity_check", [], |r| r.get(0))?
    };
    if verdict != "ok" {
        let _ = fs::remove_file(&tmp);
        return Err(invalid(format!(
            "the copy of {} didn't pass SQLite's integrity check ({verdict})",
            from.display()
        )));
    }
    fs::rename(&tmp, to)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_is_copied_as_it_is_while_open() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("krate.db");
        let conn = rusqlite::Connection::open(&from).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute_batch("CREATE TABLE t (n INTEGER); INSERT INTO t VALUES (1), (2), (3);")
            .unwrap();
        // Still open, with its newest rows only in the -wal file.
        let to = dir.path().join("new/krate.db");
        snapshot_database(&from, &to).unwrap();
        let copy = rusqlite::Connection::open(&to).unwrap();
        let n: i64 = copy
            .query_row("SELECT SUM(n) FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 6);
        assert!(!dir.path().join("new/krate.db.copying").exists());
        assert_eq!(
            databases(dir.path()).unwrap(),
            [PathBuf::from("krate.db"), PathBuf::from("new/krate.db")]
        );
        assert!(is_database_companion(Path::new("x/krate.db-wal")));
        assert!(!is_database_companion(Path::new("krate.db")));
    }

    #[test]
    fn folders_of_sync_services_are_recognised() {
        for (path, service) in [
            ("/Users/a/Dropbox/OpenCrate", "Dropbox"),
            ("/Users/a/Dropbox (Work)/x", "Dropbox"),
            ("/Users/a/Library/CloudStorage/Dropbox/x", "Dropbox"),
            (
                "/Users/a/Library/CloudStorage/GoogleDrive-a@b.com/My Drive",
                "Google Drive",
            ),
            ("G:\\My Drive\\data", "Google Drive"),
            ("C:\\Users\\a\\OneDrive - Company\\data", "OneDrive"),
            (
                "/Users/a/Library/CloudStorage/OneDrive-Personal",
                "OneDrive",
            ),
            (
                "/Users/a/Library/Mobile Documents/com~apple~CloudDocs/x",
                "iCloud Drive",
            ),
            ("C:\\Users\\a\\iCloudDrive\\x", "iCloud Drive"),
        ] {
            assert_eq!(synced_service(Path::new(path)), Some(service), "{path}");
        }
        for path in ["/Users/a/Music/OpenCrate", "/Volumes/Dropboxes/x"] {
            assert_eq!(synced_service(Path::new(path)), None, "{path}");
        }
    }

    fn write(root: &Path, rel: &str, bytes: &[u8]) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    #[test]
    fn the_default_applies_until_a_folder_is_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("default");
        let chosen = dir.path().join("chosen");
        fs::create_dir_all(&default).unwrap();
        let r = resolve(&default);
        assert_eq!(
            (r.folder.as_path(), r.custom, r.problem.is_none()),
            (default.as_path(), false, true)
        );
        fs::create_dir_all(&chosen).unwrap();
        set_pointer(&default, &chosen).unwrap();
        let r = resolve(&default);
        assert_eq!(
            (r.folder.as_path(), r.custom, r.problem.is_none()),
            (chosen.as_path(), true, true)
        );
        clear_pointer(&default).unwrap();
        clear_pointer(&default).unwrap();
        assert!(!resolve(&default).custom);
    }

    #[test]
    fn a_missing_chosen_folder_is_reported_not_replaced_by_the_default() {
        let dir = tempfile::tempdir().unwrap();
        set_pointer(dir.path(), &dir.path().join("unplugged")).unwrap();
        let r = resolve(dir.path());
        assert!(r.custom);
        assert!(r.problem.unwrap().contains("isn't available"));
        // A damaged pointer isn't guessed at either.
        fs::write(dir.path().join(POINTER), b"{ nope").unwrap();
        let r = resolve(dir.path());
        assert!(!r.custom);
        assert!(r.problem.is_some());
    }

    #[test]
    fn only_an_empty_folder_outside_the_data_folder_will_do() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("data");
        fs::create_dir_all(&from).unwrap();
        let empty = dir.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        write(&empty, ".DS_Store", b"x");
        assert!(check_destination(&from, &empty).is_ok());
        assert!(check_destination(&from, &dir.path().join("new")).is_ok());
        assert!(check_destination(&from, &from).is_err());
        assert!(check_destination(&from, &from.join("inside")).is_err());
        assert!(check_destination(&from, dir.path()).is_err());
        let used = dir.path().join("used");
        write(&used, "something.txt", b"x");
        assert!(check_destination(&from, &used).is_err());
    }

    #[test]
    fn copying_is_verified_repeatable_and_skips_what_it_is_told_to() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        write(&from, "backups/2026/a.bin", &[1; 100]);
        write(&from, "tag-backups/b.json", &[2; 10]);
        write(&from, "krate.db", &[3; 50]);
        write(&from, "krate.db-wal", &[4; 5]);
        write(&from, POINTER, b"{}");
        let skip = |p: &Path| p.to_string_lossy().starts_with("krate.db");
        let first = copy_missing(&from, &to, &skip, &|_, _| {}).unwrap();
        assert_eq!((first.files, first.bytes), (2, 110));
        assert!(to.join("backups/2026/a.bin").exists());
        assert!(!to.join("krate.db").exists());
        assert!(!to.join(POINTER).exists());
        assert_eq!(first_difference(&from, &to, &skip).unwrap(), None);
        // A second pass copies only what's new or changed.
        write(&from, "backups/2026/c.bin", &[5; 7]);
        write(&from, "tag-backups/b.json", &[2; 11]);
        let second = copy_missing(&from, &to, &skip, &|_, _| {}).unwrap();
        assert_eq!((second.files, second.bytes), (2, 18));
        assert_eq!(first_difference(&from, &to, &skip).unwrap(), None);
        // A damaged copy is noticed.
        fs::write(to.join("backups/2026/a.bin"), [0; 3]).unwrap();
        assert_eq!(
            first_difference(&from, &to, &skip).unwrap(),
            Some(PathBuf::from("backups/2026/a.bin"))
        );
        // No half-written leftovers.
        assert!(
            fs::read_dir(to.join("backups/2026"))
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().ends_with(".copying"))
        );
    }
}
