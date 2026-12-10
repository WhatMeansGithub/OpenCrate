//! Moving the cloud backups of every computer from one destination to another.
//!
//! Two separate steps, so that nothing is lost on the way:
//!
//! 1. [`transfer`] copies. The old place is only read. A backup's manifest
//!    goes up last, after its files are seen to be there, so the new place
//!    never lists a backup it doesn't hold. Running it again carries on.
//! 2. [`delete_old`], only after the user asks for it, removes from the old
//!    place the backups that are complete at the new one, checked again then.
//!
//! The app may switch to the new destination when [`Report::complete`] is
//! set. Otherwise some backups exist only at the old place.
//!
//! The app must not make a backup to either place while one of these runs:
//! tidying up after a backup removes files that no manifest names yet.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use super::ROOT;
use super::backup::{FileRef, Manifest, check, check_id, object_path, read_manifest, sha256};
use super::store::{Entry, FolderStore, Store, is_full};
use crate::{Error, Result};

/// After this many failed copies in a row, a destination is taken to be gone.
const GIVE_UP: usize = 3;
/// [`transfer`] leaves a file with a unique name, starting like this, at the
/// new place. Seeing it at the old place too means both are one place.
const MARKER: &str = "moved-";
const MANIFEST: &str = "manifest.json";

/// One backup that couldn't be moved or deleted, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// `<device id>/<yyyymmdd-hhmmss>`, as at the old place.
    pub id: String,
    pub reason: String,
}

/// Why [`transfer`] stopped before trying every backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "reason", rename_all = "snake_case")]
pub enum Ended {
    /// The user stopped it.
    Stopped,
    /// The new place, or this computer's disk, has no room left.
    Full(String),
    /// Copying failed again and again.
    GaveUp(String),
}

/// What [`transfer`] did. Every backup of the old place is in exactly one of
/// `copied`, `already_there`, `failed` and `not_done`.
#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// Everything at the old place is now at the new one too: it is safe to
    /// switch over.
    pub complete: bool,
    pub copied: Vec<String>,
    pub already_there: Vec<String>,
    pub failed: Vec<Problem>,
    /// Not reached, or made at the old place while this ran.
    pub not_done: Vec<String>,
    pub ended: Option<Ended>,
    pub files_copied: usize,
    pub files_skipped: usize,
    pub bytes_copied: u64,
}

/// What [`delete_old`] did.
#[derive(Debug, Default, Serialize)]
pub struct Deleted {
    /// Backups removed from the old place.
    pub deleted: Vec<String>,
    /// Backups left there, and why.
    pub kept: Vec<Problem>,
    pub stopped: bool,
}

/// An object, as (device id, SHA-256).
type Object = (String, String);

/// One listing of everything under `OpenCrate/backups`.
struct Listed {
    /// Path → entry.
    entries: HashMap<String, Entry>,
}

impl Listed {
    fn of(store: &dyn Store) -> Result<Listed> {
        Ok(Listed {
            entries: store
                .list(&backups_root())?
                .into_iter()
                .map(|e| (e.path.clone(), e))
                .collect(),
        })
    }

    /// Ids of the backups with a manifest.
    fn ids(&self) -> Vec<String> {
        let prefix = format!("{}/", backups_root());
        let mut ids: Vec<String> = self
            .entries
            .keys()
            .filter_map(|path| {
                let id = path
                    .strip_prefix(&prefix)?
                    .strip_suffix(MANIFEST)?
                    .strip_suffix('/')?;
                // Other folders (a sync service's conflict copies) are no backups.
                check_id(id).is_ok().then(|| id.to_string())
            })
            .collect();
        ids.sort();
        ids
    }

    fn markers(&self) -> impl Iterator<Item = &String> {
        let prefix = format!("{}/{MARKER}", backups_root());
        self.entries.keys().filter(move |p| p.starts_with(&prefix))
    }
}

fn backups_root() -> String {
    format!("{ROOT}/backups")
}

fn manifest_path(id: &str) -> String {
    format!("{ROOT}/backups/{id}/{MANIFEST}")
}

fn objects_dir(device: &str) -> String {
    format!("{ROOT}/backups/{device}/objects")
}

fn same_place() -> Error {
    Error::Invalid("the old and the new destination are the same place".into())
}

/// A manifest of `store`, as its exact bytes and as read.
fn load(store: &dyn Store, id: &str, work: &Path) -> Result<(Vec<u8>, Manifest)> {
    let go = AtomicBool::new(false);
    let dir = tempfile::tempdir_in(work)?;
    let path = manifest_path(id);
    let file = dir.path().join(&path);
    store.download(&path, &file, &go)?;
    // Read from the local copy, so that the bytes and the checks agree.
    let manifest = read_manifest(&FolderStore::new(dir.path())?, id, &go)?;
    Ok((fs::read(file)?, manifest))
}

/// The files a manifest needs, each object once.
fn objects_of(manifest: &Manifest) -> Vec<&FileRef> {
    let mut seen = HashSet::new();
    manifest
        .parts
        .iter()
        .flat_map(|p| &p.files)
        .filter(|f| seen.insert(f.sha256.as_str()))
        .collect()
}

/// Is `other` the id `id`, or the one a copy of it gets when `id` is taken?
fn is_copy_name(other: &str, id: &str) -> bool {
    other.strip_prefix(id).is_some_and(|rest| {
        rest.is_empty()
            || rest
                .strip_prefix('-')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// The id at `to` holding exactly these manifest bytes, if any. An error
/// means it can't be told.
fn find_copy(
    to: &dyn Store,
    listed: &Listed,
    id: &str,
    bytes: &[u8],
    work: &Path,
) -> Result<Option<String>> {
    let go = AtomicBool::new(false);
    for other in listed.ids().into_iter().filter(|o| is_copy_name(o, id)) {
        let path = manifest_path(&other);
        if listed.entries[&path].online_only {
            return Err(Error::Invalid(format!(
                "{path} at the new place is only in iCloud: download it in Finder first"
            )));
        }
        let dir = tempfile::tempdir_in(work)?;
        let file = dir.path().join(MANIFEST);
        to.download(&path, &file, &go)?;
        if fs::read(file)? == bytes {
            return Ok(Some(other));
        }
    }
    Ok(None)
}

/// Why `file` can't be counted on to be at the new place, if it can't.
fn not_there(entry: Option<&Entry>, file: &FileRef) -> Option<String> {
    match entry {
        None => Some(format!("{} didn't arrive at the new place", file.path)),
        Some(e) if e.online_only => Some(format!(
            "{} at the new place is only in iCloud and can't be checked: download it in Finder first",
            e.path
        )),
        Some(e) if e.size != file.size => Some(format!(
            "a different file is already at the new place ({}); it was left as it is",
            e.path
        )),
        Some(_) => None,
    }
}

/// How copying one object failed.
enum CopyError {
    /// This file is missing or damaged at the old place; others may be fine.
    Source(String),
    /// A destination (or this computer) failed.
    Transport(Error),
}

/// Download one object, check it, upload it and remove the local copy.
fn copy_object(
    from: &dyn Store,
    to: &dyn Store,
    path: &str,
    file: &FileRef,
    work: &Path,
    cancel: &AtomicBool,
) -> std::result::Result<(), CopyError> {
    let local = work.join("object");
    let result = (|| {
        from.download(path, &local, cancel)
            .map_err(CopyError::Transport)?;
        let size = fs::metadata(&local).map_err(|e| CopyError::Transport(e.into()))?;
        if size.len() != file.size || sha256(&local).map_err(CopyError::Transport)? != file.sha256 {
            return Err(CopyError::Source(format!(
                "{} is damaged at the old place",
                file.path
            )));
        }
        to.upload(&local, path, cancel)
            .map_err(CopyError::Transport)
    })();
    // Only one file at a time takes local disk space.
    let _ = fs::remove_file(&local);
    result
}

/// Copy the backups of every computer from `from` to `to`.
///
/// `from` is only read. Files already at `to` are not sent again, and nothing
/// there is replaced: if a backup's id is taken by a different one, the copy
/// gets the id with `-2` added. Problems with single backups are listed in
/// the report; an error means nothing could be started.
///
/// Local disk space for about the largest single file is needed in `work_dir`.
pub fn transfer(
    from: &dyn Store,
    to: &dyn Store,
    work_dir: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> Result<Report> {
    check(cancel)?;
    fs::create_dir_all(work_dir)?;
    // Removed, with everything in it, when `work` goes out of scope.
    let work = tempfile::tempdir_in(work_dir)?;
    let work = work.path();
    progress("Looking at the cloud backups");
    let source = Listed::of(from)?;

    let marker = format!(
        "{}/{MARKER}{}.txt",
        backups_root(),
        uuid::Uuid::new_v4().simple()
    );
    let note = work.join("marker");
    fs::write(&note, b"OpenCrate moved its cloud backups here.\n")?;
    to.upload(&note, &marker, cancel)?;
    if Listed::of(from)?.entries.contains_key(&marker) {
        to.delete(&marker)?;
        return Err(same_place());
    }
    let target = Listed::of(to)?;

    let mut report = Report::default();
    let source_ids = source.ids();
    let mut backups = Vec::new();
    for id in &source_ids {
        check(cancel)?;
        let path = manifest_path(id);
        let read = if source.entries[&path].online_only {
            Err(Error::Invalid(format!(
                "{path} is only in iCloud: download it in Finder first"
            )))
        } else {
            load(from, id, work)
        };
        match read {
            Ok((bytes, manifest)) => backups.push((id, bytes, manifest)),
            Err(e) => report.failed.push(Problem {
                id: id.clone(),
                reason: e.to_string(),
            }),
        }
    }
    // Newest first, so that a stop leaves the most useful ones done.
    backups.sort_by(|a, b| (b.2.created_at, b.0).cmp(&(a.2.created_at, a.0)));

    // Size by object of what the new place holds; `None`: can't be told.
    let mut there: HashMap<String, Option<u64>> = target
        .entries
        .values()
        .map(|e| (e.path.clone(), (!e.online_only).then_some(e.size)))
        .collect();

    let mut counted = HashSet::new();
    let mut needed = 0;
    let mut count = 0;
    for (_, bytes, manifest) in &backups {
        needed += bytes.len() as u64;
        for f in objects_of(manifest) {
            let path = object_path(&manifest.device_id, &f.sha256);
            if !there.contains_key(&path) && counted.insert(path) {
                needed += f.size;
                count += 1;
            }
        }
    }
    if count > 0 {
        let free = to.free_space().unwrap_or_else(|e| {
            log::warn!("couldn't ask for the free space: {e}");
            None
        });
        if let Some(free) = free.filter(|free| *free < needed) {
            to.delete(&marker)?;
            return Err(Error::Invalid(format!(
                "not enough room at the new place: {} MB are needed, {} MB are free",
                needed.div_ceil(1_000_000),
                free / 1_000_000
            )));
        }
    }

    // Files counted as skipped or found unusable at the old place.
    let mut skipped: HashSet<String> = HashSet::new();
    let mut unusable: HashMap<Object, String> = HashMap::new();
    let mut sent: HashSet<String> = HashSet::new();
    let mut in_a_row = 0;
    for (id, bytes, manifest) in &backups {
        if cancel.load(Ordering::Relaxed) {
            report.ended.get_or_insert(Ended::Stopped);
        }
        if report.ended.is_some() {
            report.not_done.push((*id).clone());
            continue;
        }
        let device = &manifest.device_id;
        let files = objects_of(manifest);
        let mut problems = Vec::new();
        for f in &files {
            if cancel.load(Ordering::Relaxed) {
                report.ended = Some(Ended::Stopped);
                break;
            }
            let path = object_path(device, &f.sha256);
            if let Some(size) = there.get(&path) {
                if *size == Some(f.size) {
                    if !sent.contains(&path) && skipped.insert(path) {
                        report.files_skipped += 1;
                    }
                } else {
                    problems.extend(not_there(target.entries.get(&path), f));
                }
                continue;
            }
            let object = (device.clone(), f.sha256.clone());
            if let Some(reason) = unusable.get(&object) {
                problems.push(reason.clone());
                continue;
            }
            let problem = match source.entries.get(&path) {
                None => Some(format!("{} is missing at the old place", f.path)),
                Some(e) if e.online_only => Some(format!(
                    "{} ({path}) is only in iCloud: download it in Finder first",
                    f.path
                )),
                Some(_) => None,
            };
            if let Some(reason) = problem {
                unusable.insert(object, reason.clone());
                problems.push(reason);
                continue;
            }
            progress(&format!(
                "Moving cloud backups (file {} of {count})",
                (report.files_copied + 1).min(count)
            ));
            match copy_object(from, to, &path, f, work, cancel) {
                Ok(()) => {
                    in_a_row = 0;
                    report.files_copied += 1;
                    report.bytes_copied += f.size;
                    there.insert(path.clone(), Some(f.size));
                    sent.insert(path);
                }
                Err(CopyError::Source(reason)) => {
                    unusable.insert(object, reason.clone());
                    problems.push(reason);
                }
                Err(CopyError::Transport(e)) => {
                    if cancel.load(Ordering::Relaxed) {
                        report.ended = Some(Ended::Stopped);
                        break;
                    }
                    if is_full(&e) {
                        report.ended = Some(Ended::Full(e.to_string()));
                        break;
                    }
                    problems.push(format!("{} couldn't be copied ({e})", f.path));
                    in_a_row += 1;
                    if in_a_row == GIVE_UP {
                        report.ended = Some(Ended::GaveUp(e.to_string()));
                        break;
                    }
                }
            }
        }
        if report.ended.is_some() {
            report.not_done.push((*id).clone());
            continue;
        }
        let finished = if problems.is_empty() {
            publish(to, &target, id, bytes, manifest, &source_ids, work, cancel)
        } else {
            let more = match problems.len() - 1 {
                0 => String::new(),
                n => format!(" (and {n} more)"),
            };
            Err(Error::Invalid(format!("{}{more}", problems[0])))
        };
        match finished {
            Ok(true) => {
                log::info!("cloud backup {id} moved to the new destination");
                report.copied.push((*id).clone());
            }
            Ok(false) => report.already_there.push((*id).clone()),
            Err(_) if cancel.load(Ordering::Relaxed) => {
                report.ended = Some(Ended::Stopped);
                report.not_done.push((*id).clone());
            }
            Err(e) => {
                if is_full(&e) {
                    report.ended = Some(Ended::Full(e.to_string()));
                }
                log::warn!("cloud backup {id} not moved: {e}");
                report.failed.push(Problem {
                    id: (*id).clone(),
                    reason: e.to_string(),
                });
            }
        }
    }

    // Another computer may still be backing up to the old place.
    if report.ended.is_none() {
        let known: HashSet<&String> = source_ids.iter().collect();
        let new = Listed::of(from)?.ids();
        report
            .not_done
            .extend(new.into_iter().filter(|id| !known.contains(id)));
    }
    report.complete =
        report.ended.is_none() && report.failed.is_empty() && report.not_done.is_empty();
    log::info!(
        "moving cloud backups: {} copied, {} already there, {} failed, {} not done",
        report.copied.len(),
        report.already_there.len(),
        report.failed.len(),
        report.not_done.len()
    );
    Ok(report)
}

/// Once a backup's files are up: see that they are there, then add its
/// manifest. `Ok(false)`: the new place had this backup already.
#[allow(clippy::too_many_arguments)]
fn publish(
    to: &dyn Store,
    target: &Listed,
    id: &str,
    bytes: &[u8],
    manifest: &Manifest,
    source_ids: &[String],
    work: &Path,
    cancel: &AtomicBool,
) -> Result<bool> {
    let listed: HashMap<String, Entry> = to
        .list(&objects_dir(&manifest.device_id))?
        .into_iter()
        .map(|e| (e.path.clone(), e))
        .collect();
    for f in objects_of(manifest) {
        let path = object_path(&manifest.device_id, &f.sha256);
        if let Some(reason) = not_there(listed.get(&path), f) {
            return Err(Error::BackupVerification(reason));
        }
    }
    if find_copy(to, target, id, bytes, work)?.is_some() {
        return Ok(false);
    }
    let taken = |name: &str| {
        target.entries.contains_key(&manifest_path(name)) || name_is_in(source_ids, name)
    };
    let mut name = id.to_string();
    if target.entries.contains_key(&manifest_path(id)) {
        let mut n = 2;
        while taken(&format!("{id}-{n}")) {
            n += 1;
        }
        name = format!("{id}-{n}");
    }
    let file = work.join(MANIFEST);
    fs::write(&file, bytes)?;
    to.upload(&file, &manifest_path(&name), cancel)?;
    Ok(true)
}

fn name_is_in(ids: &[String], name: &str) -> bool {
    ids.iter().any(|id| id == name)
}

/// Delete, from `from`, the backups that are complete at `to`. Call only
/// after [`transfer`] and only when the user has asked for it.
///
/// Each backup is checked now: the very same manifest is at `to`, and every
/// file it names is listed there with the right size. Others are kept, with
/// the files they need. Only files under `OpenCrate/backups` that a deleted
/// backup names are removed. A computer with a backup that can't be read
/// keeps all of its backups.
///
/// Files go before their manifest, so that after a stop or an error running
/// this again finds what is left.
pub fn delete_old(
    from: &dyn Store,
    to: &dyn Store,
    work_dir: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> Result<Deleted> {
    check(cancel)?;
    fs::create_dir_all(work_dir)?;
    let work = tempfile::tempdir_in(work_dir)?;
    let work = work.path();
    progress("Checking the moved backups");
    let source = Listed::of(from)?;
    let target = Listed::of(to)?;
    if target.markers().next().is_none() {
        return Err(Error::Invalid(
            "the backups haven't been moved to the new destination yet".into(),
        ));
    }
    // Deleting at the old place would delete the "copies" too.
    if target.markers().any(|m| source.entries.contains_key(m)) {
        return Err(same_place());
    }

    let mut devices: HashMap<String, Vec<String>> = HashMap::new();
    for id in source.ids() {
        let device = id.split('/').next().unwrap_or_default().to_string();
        devices.entry(device).or_default().push(id);
    }
    let mut out = Deleted::default();
    for (device, ids) in devices {
        if cancel.load(Ordering::Relaxed) {
            out.stopped = true;
            break;
        }
        let mut verified = Vec::new();
        // Files that backups staying behind need.
        let mut needed = HashSet::new();
        let mut kept = Vec::new();
        let mut unreadable = false;
        for id in &ids {
            let (bytes, manifest) = match load(from, id, work) {
                Ok(read) => read,
                Err(e) => {
                    unreadable = true;
                    kept.push(Problem {
                        id: id.clone(),
                        reason: e.to_string(),
                    });
                    continue;
                }
            };
            let files = objects_of(&manifest);
            let missing = match find_copy(to, &target, id, &bytes, work) {
                Err(e) => Some(e.to_string()),
                Ok(None) => Some("it isn't at the new place".to_string()),
                Ok(Some(_)) => files.iter().find_map(|f| {
                    let path = object_path(&device, &f.sha256);
                    if source.entries.get(&path).is_some_and(|e| e.online_only) {
                        return Some(format!(
                            "{path} is only in iCloud: download it in Finder first"
                        ));
                    }
                    not_there(target.entries.get(&path), f)
                }),
            };
            let paths: Vec<String> = files
                .iter()
                .map(|f| object_path(&device, &f.sha256))
                .collect();
            match missing {
                None => verified.push((id.clone(), paths)),
                Some(reason) => {
                    needed.extend(paths);
                    kept.push(Problem {
                        id: id.clone(),
                        reason,
                    });
                }
            }
        }
        if unreadable {
            for (id, _) in verified.drain(..) {
                kept.push(Problem {
                    id,
                    reason: "kept because another backup of this computer can't be read".into(),
                });
            }
        }
        out.kept.append(&mut kept);

        progress("Removing the old cloud backups");
        let mut gone = HashSet::new();
        for path in verified.iter().flat_map(|(_, paths)| paths) {
            if cancel.load(Ordering::Relaxed) {
                out.stopped = true;
                return Ok(out);
            }
            if !needed.contains(path) && source.entries.contains_key(path) && gone.insert(path) {
                from.delete(path)?;
            }
        }
        for (id, _) in verified {
            if cancel.load(Ordering::Relaxed) {
                out.stopped = true;
                return Ok(out);
            }
            from.delete(&manifest_path(&id))?;
            log::info!("cloud backup {id} deleted from the old destination");
            out.deleted.push(id);
        }
    }
    out.deleted.sort();
    out.kept.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::cloud::backup::{self, Backup, Device, Kind, Run, Sources};
    use crate::library::Library;

    const MAC: Device = Device {
        id: "aaaa-1111",
        name: "Mac",
    };
    const PC: Device = Device {
        id: "bbbb-2222",
        name: "PC",
    };

    /// A folder store that can be made to misbehave.
    struct Fake<'a> {
        inner: &'a FolderStore,
        free: Option<u64>,
        /// Sets the flag once this many objects have gone up.
        stop_after: Option<(usize, &'a AtomicBool)>,
        fail_uploads: bool,
        objects_up: AtomicUsize,
    }

    impl<'a> Fake<'a> {
        fn new(inner: &'a FolderStore) -> Self {
            Fake {
                inner,
                free: None,
                stop_after: None,
                fail_uploads: false,
                objects_up: AtomicUsize::new(0),
            }
        }
    }

    impl Store for Fake<'_> {
        fn list(&self, dir: &str) -> Result<Vec<Entry>> {
            self.inner.list(dir)
        }
        fn upload(&self, from: &Path, to: &str, cancel: &AtomicBool) -> Result<()> {
            if to.contains("/objects/") {
                if self.fail_uploads {
                    return Err(Error::Invalid("no network".into()));
                }
                // The only local file is the one being sent.
                let beside = fs::read_dir(from.parent().unwrap())
                    .unwrap()
                    .flatten()
                    .filter(|e| e.file_name() != "marker" && e.file_name() != MANIFEST)
                    .count();
                assert_eq!(beside, 1);
            }
            self.inner.upload(from, to, cancel)?;
            if to.contains("/objects/") {
                let n = self.objects_up.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some((after, flag)) = self.stop_after
                    && n == after
                {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            Ok(())
        }
        fn download(&self, from: &str, to: &Path, cancel: &AtomicBool) -> Result<()> {
            self.inner.download(from, to, cancel)
        }
        fn delete(&self, path: &str) -> Result<()> {
            self.inner.delete(path)
        }
        fn free_space(&self) -> Result<Option<u64>> {
            Ok(self.free)
        }
    }

    struct Setup {
        dir: tempfile::TempDir,
        old: FolderStore,
        new: FolderStore,
        go: AtomicBool,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        for name in ["old", "new", "music", "data"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        Setup {
            old: FolderStore::new(dir.path().join("old")).unwrap(),
            new: FolderStore::new(dir.path().join("new")).unwrap(),
            go: AtomicBool::new(false),
            dir,
        }
    }

    impl Setup {
        fn song(&self, name: &str) -> PathBuf {
            let path = self.dir.path().join("music").join(name);
            if !path.exists() {
                fs::write(&path, format!("audio of {name}")).unwrap();
            }
            path
        }

        fn back_up(&self, store: &dyn Store, device: &Device, now: i64, songs: &[&str]) -> Backup {
            let data = self.dir.path().join("data");
            let db = data.join(format!("{}.db", device.id));
            drop(Library::open(&db).unwrap());
            let sources = Sources {
                opencrate: Some(db),
                music: songs.iter().map(|s| self.song(s)).collect(),
                ..Default::default()
            };
            let run = Run {
                automatic: false,
                app_version: "1.0.0",
                now,
                work_dir: &data,
                backups_root: &data.join("backups"),
                keep_local: 5,
                cancel: &AtomicBool::new(false),
                progress: &|_| {},
            };
            backup::create(store, &sources, device, &run).unwrap()
        }

        fn work(&self) -> PathBuf {
            self.dir.path().join("work")
        }

        fn run(&self, to: &dyn Store) -> Report {
            self.go.store(false, Ordering::Relaxed);
            let report = transfer(&self.old, to, &self.work(), &self.go, &|_| {}).unwrap();
            // No temporary files stay behind.
            assert_eq!(fs::read_dir(self.work()).unwrap().count(), 0);
            report
        }

        fn delete_old(&self) -> Result<Deleted> {
            delete_old(&self.old, &self.new, &self.work(), &self.go, &|_| {})
        }

        /// Every backup file of a place with its content.
        fn files(&self, store: &FolderStore, name: &str) -> Vec<(String, Vec<u8>)> {
            store
                .list(&backups_root())
                .unwrap()
                .into_iter()
                .filter(|e| !e.path.contains(MARKER))
                .map(|e| {
                    let bytes = fs::read(self.dir.path().join(name).join(&e.path)).unwrap();
                    (e.path, bytes)
                })
                .collect()
        }

        fn object_of(&self, name: &str, device: &Device, song: &str) -> PathBuf {
            let hash = sha256(&self.song(song)).unwrap();
            self.dir
                .path()
                .join(name)
                .join(object_path(device.id, &hash))
        }

        fn ids(&self, store: &dyn Store) -> Vec<String> {
            Listed::of(store).unwrap().ids()
        }
    }

    #[test]
    fn everything_of_every_computer_is_copied_and_can_be_restored() {
        let t = setup();
        let a = t.back_up(&t.old, &MAC, 1_000, &["one.mp3", "two.mp3"]);
        t.back_up(&t.old, &MAC, 100_000, &["one.mp3", "two.mp3"]);
        let b = t.back_up(&t.old, &PC, 2_000, &["three.mp3"]);
        let before = t.files(&t.old, "old");

        let report = t.run(&t.new);
        assert!(report.complete, "{report:?}");
        assert_eq!(report.copied.len(), 3);
        assert_eq!(t.files(&t.new, "new"), before);
        assert_eq!(t.files(&t.old, "old"), before);

        let again = t.run(&t.new);
        assert!(again.complete);
        assert_eq!((again.copied.len(), again.already_there.len()), (0, 3));
        assert_eq!(again.files_copied, 0);

        let done = t.delete_old().unwrap();
        assert_eq!(done.deleted.len(), 3);
        assert!(done.kept.is_empty() && !done.stopped);
        assert!(t.files(&t.old, "old").is_empty());

        // Restoring from the new place works.
        let listing = backup::list(&t.new, &t.go).unwrap();
        assert_eq!((listing.backups.len(), listing.unreadable), (3, 0));
        fs::remove_file(t.dir.path().join("music/one.mp3")).unwrap();
        let restored = backup::restore_music(&t.new, &a.id, &t.go, &|_| {}).unwrap();
        assert_eq!((restored.added, restored.present), (1, 1));
        let db = t.dir.path().join("data/restored.db");
        backup::stage_restore(&t.new, &b.id, &db, &t.go).unwrap();
        assert!(b.parts.iter().any(|p| p.kind == Kind::Opencrate));
    }

    #[test]
    fn a_stopped_move_carries_on() {
        let t = setup();
        t.back_up(&t.old, &MAC, 1_000, &["one.mp3", "two.mp3", "three.mp3"]);
        let mut slow = Fake::new(&t.new);
        slow.stop_after = Some((2, &t.go));
        let report = t.run(&slow);
        assert!(!report.complete);
        assert_eq!(report.ended, Some(Ended::Stopped));
        assert_eq!(report.files_copied, 2);
        assert_eq!(report.not_done.len(), 1);
        // No manifest yet: the new place lists nothing half there.
        assert!(t.ids(&t.new).is_empty());
        // And nothing can be deleted.
        t.go.store(false, Ordering::Relaxed);
        let done = t.delete_old().unwrap();
        assert!(done.deleted.is_empty());
        assert_eq!(done.kept.len(), 1);

        let report = t.run(&t.new);
        assert!(report.complete, "{report:?}");
        assert_eq!((report.files_skipped, report.files_copied), (2, 2));
        assert_eq!(t.files(&t.new, "new"), t.files(&t.old, "old"));
    }

    #[test]
    fn a_damaged_or_missing_file_holds_back_only_its_backup() {
        let t = setup();
        let good = t.back_up(&t.old, &MAC, 1_000, &["one.mp3"]);
        let damaged = t.back_up(&t.old, &PC, 2_000, &["two.mp3"]);
        let object = t.object_of("old", &PC, "two.mp3");
        let size = fs::metadata(&object).unwrap().len() as usize;
        fs::write(&object, vec![b'x'; size]).unwrap();

        let report = t.run(&t.new);
        assert!(!report.complete);
        assert_eq!(report.copied, std::slice::from_ref(&good.id));
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].id, damaged.id);
        assert!(report.failed[0].reason.contains("damaged"));
        assert!(!t.object_of("new", &PC, "two.mp3").exists());
        assert_eq!(t.ids(&t.new), std::slice::from_ref(&good.id));

        fs::remove_file(&object).unwrap();
        let report = t.run(&t.new);
        assert!(report.failed[0].reason.contains("missing"));

        // Only the one that arrived goes.
        let done = t.delete_old().unwrap();
        assert_eq!(done.deleted, [good.id]);
        assert_eq!(done.kept[0].id, damaged.id);
        assert_eq!(t.ids(&t.old), [damaged.id]);
    }

    #[test]
    fn an_icloud_placeholder_is_reported() {
        let t = setup();
        t.back_up(&t.old, &MAC, 1_000, &["one.mp3"]);
        let object = t.object_of("old", &MAC, "one.mp3");
        let name = object.file_name().unwrap().to_string_lossy().into_owned();
        fs::rename(&object, object.with_file_name(format!(".{name}.icloud"))).unwrap();
        let report = t.run(&t.new);
        assert!(!report.complete);
        assert!(report.failed[0].reason.contains("only in iCloud"));
        assert!(t.ids(&t.new).is_empty());
    }

    #[test]
    fn what_the_new_place_holds_already_is_kept() {
        let t = setup();
        // Same computer and second, different content; and another computer.
        let theirs = t.back_up(&t.new, &MAC, 1_000, &["new.mp3"]);
        t.back_up(&t.new, &PC, 5_000, &[]);
        let ours = t.back_up(&t.old, &MAC, 1_000, &["one.mp3"]);
        assert_eq!(theirs.id, ours.id);
        let before = t.files(&t.new, "new");

        let report = t.run(&t.new);
        assert!(report.complete, "{report:?}");
        let after = t.files(&t.new, "new");
        assert!(before.iter().all(|f| after.contains(f)));
        let copy = format!("{}-2", ours.id);
        assert!(t.ids(&t.new).contains(&copy));
        assert_eq!(t.ids(&t.new).len(), 3);
        assert_eq!(t.run(&t.new).already_there, std::slice::from_ref(&ours.id));
        assert_eq!(t.ids(&t.new).len(), 3);
        assert_eq!(t.delete_old().unwrap().deleted, [ours.id]);
        assert_eq!(t.files(&t.new, "new"), after);
    }

    #[test]
    fn a_different_file_at_the_new_place_is_not_replaced() {
        let t = setup();
        t.back_up(&t.old, &MAC, 1_000, &["one.mp3"]);
        let object = t.object_of("new", &MAC, "one.mp3");
        fs::create_dir_all(object.parent().unwrap()).unwrap();
        fs::write(&object, b"something else entirely").unwrap();
        let report = t.run(&t.new);
        assert!(!report.complete);
        assert!(report.failed[0].reason.contains("different file"));
        assert_eq!(fs::read(&object).unwrap(), b"something else entirely");
        assert!(t.ids(&t.new).is_empty());
    }

    #[test]
    fn deleting_checks_the_new_place_again() {
        let t = setup();
        let first = t.back_up(&t.old, &MAC, 1_000, &["one.mp3"]);
        let second = t.back_up(&t.old, &MAC, 100_000, &["two.mp3"]);
        assert!(t.delete_old().is_err(), "nothing moved yet");
        assert!(t.run(&t.new).complete);
        // Gone from the new place after the move.
        fs::remove_file(t.object_of("new", &MAC, "two.mp3")).unwrap();
        let done = t.delete_old().unwrap();
        assert_eq!(done.deleted, [first.id]);
        assert_eq!(done.kept[0].id, second.id);
        // The kept backup is still whole.
        assert!(t.object_of("old", &MAC, "two.mp3").exists());
        assert!(!t.object_of("old", &MAC, "one.mp3").exists());
        let restored = backup::restore_music(&t.old, &second.id, &t.go, &|_| {}).unwrap();
        assert_eq!(restored.present, 1);
    }

    #[test]
    fn an_unreadable_backup_keeps_that_computers_backups() {
        let t = setup();
        t.back_up(&t.old, &MAC, 1_000, &["one.mp3"]);
        assert!(t.run(&t.new).complete);
        let odd = t.dir.path().join("old").join(manifest_path("aaaa-1111/x"));
        fs::create_dir_all(odd.parent().unwrap()).unwrap();
        fs::write(&odd, br#"{"format": 99}"#).unwrap();
        let before = t.files(&t.old, "old");
        assert!(!t.run(&t.new).complete);
        let done = t.delete_old().unwrap();
        assert!(done.deleted.is_empty());
        assert_eq!(done.kept.len(), 2);
        assert_eq!(t.files(&t.old, "old"), before);
    }

    #[test]
    fn one_place_twice_is_refused() {
        let t = setup();
        t.back_up(&t.old, &MAC, 1_000, &[]);
        let again = FolderStore::new(t.dir.path().join("old")).unwrap();
        let before = t.files(&t.old, "old");
        assert!(transfer(&t.old, &again, &t.work(), &t.go, &|_| {}).is_err());
        // As if a marker only showed up later, through syncing.
        assert!(t.run(&t.new).complete);
        let marker = Listed::of(&t.new)
            .unwrap()
            .markers()
            .next()
            .unwrap()
            .clone();
        fs::write(t.dir.path().join("old").join(marker), b"x").unwrap();
        assert!(t.delete_old().is_err());
        assert_eq!(t.files(&t.old, "old"), before);
    }

    #[test]
    fn no_room_or_no_network_changes_nothing_that_counts() {
        let t = setup();
        t.back_up(&t.old, &MAC, 1_000, &["one.mp3", "two.mp3", "three.mp3"]);
        let mut small = Fake::new(&t.new);
        small.free = Some(10);
        let err = transfer(&t.old, &small, &t.work(), &t.go, &|_| {}).unwrap_err();
        assert!(err.to_string().contains("not enough room"));
        assert!(t.new.list(&backups_root()).unwrap().is_empty());

        let mut broken = Fake::new(&t.new);
        broken.fail_uploads = true;
        let report = t.run(&broken);
        assert!(matches!(report.ended, Some(Ended::GaveUp(_))));
        assert!(!report.complete);
        assert!(t.ids(&t.new).is_empty());
    }
}
