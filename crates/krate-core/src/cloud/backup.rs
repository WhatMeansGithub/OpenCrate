//! Cloud backup (docs/design/cloud-sync.md, step 1): OpenCrate's own library
//! and, if chosen, the DJ libraries on this computer.
//!
//! Layout in the destination:
//!
//! ```text
//! OpenCrate/backups/<device id>/objects/<sha256>              file contents
//! OpenCrate/backups/<device id>/<yyyymmdd-hhmmss>/manifest.json
//! ```
//!
//! A manifest names the objects it needs, so an unchanged file is uploaded
//! once and shared by every backup. The manifest is written last: a backup
//! counts only once it is there. Each computer writes only under its own id.
//!
//! Live files are never uploaded or changed. OpenCrate's database is a
//! finished copy with the secrets removed; DJ libraries go through the
//! [`crate::backup`] module's verified local backup first.
//!
//! Restoring OpenCrate's own library happens in two steps: [`stage_restore`]
//! while the app runs, then [`apply_pending`] at the next start, before the
//! database is opened. A DJ library is only downloaded into the local backups
//! folder ([`download_library`]); the Backups tab restores it from there.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Connection, ErrorCode, OpenFlags, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::ROOT;
use super::store::{Store, cancelled};
use crate::backup::{self as local, Target};
use crate::library::Library;
use crate::{Error, Result, datadir, util};

/// Setting: where the cloud copies go (a [`super::Destination`] as JSON).
pub const KEY_DESTINATION: &str = "cloud_destination";
/// Setting: this computer's id in the destination.
pub const KEY_DEVICE_ID: &str = "cloud_device_id";
/// Setting: this computer's name, as shown next to its backups.
pub const KEY_DEVICE_NAME: &str = "cloud_device_name";
/// Setting: what is backed up ([`Choices`] as JSON).
pub const KEY_CHOICES: &str = "cloud_include";

/// Settings that are credentials: never uploaded. (Dropbox's sign-in is in
/// rclone's own config file, which isn't part of the database.)
const SECRET_KEYS: &[&str] = &["discogs_token"];

/// Settings that belong to this computer: a restore keeps this computer's
/// values, whatever the backup holds. The secrets are kept too.
const THIS_COMPUTER_KEYS: &[&str] = &[
    KEY_DESTINATION,
    KEY_DEVICE_ID,
    KEY_DEVICE_NAME,
    KEY_CHOICES,
    "remote_instance_id",
    "remote_library_id",
];

/// How many backups each computer keeps in the destination.
pub const KEEP: usize = 10;
/// How many replaced databases are kept next to the live one.
const KEEP_REPLACED: usize = 3;
/// The analysis files are many small ones; they travel in this many
/// archives, so that a new track re-uploads only a few MB.
const BUNDLES: u8 = 64;
const FORMAT: u32 = 1;
const DATABASE: &str = "krate.db";
const MANIFEST: &str = "manifest.json";

/// What one part of a backup holds. A new DJ app is a new variant here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// OpenCrate's own database.
    Opencrate,
    /// Rekordbox's `master.db` (and the files that belong to it).
    RekordboxDb,
    /// An Engine DJ library's databases.
    EngineDj,
    /// Rekordbox's `share` folder: waveforms, grids and artwork.
    RekordboxAnalysis,
    /// Traktor's `collection.nml`.
    Traktor,
    /// The music files the libraries list.
    Music,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Opencrate => "OpenCrate library",
            Kind::RekordboxDb => "Rekordbox library",
            Kind::EngineDj => "Engine DJ library",
            Kind::RekordboxAnalysis => "Rekordbox analysis files",
            Kind::Traktor => "Traktor collection",
            Kind::Music => "Music files",
        }
    }
}

/// What the user ticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub opencrate: bool,
    pub rekordbox: bool,
    pub engine: bool,
    pub analysis: bool,
    pub traktor: bool,
    pub music: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            opencrate: true,
            rekordbox: true,
            engine: true,
            // Rekordbox's beatgrids exist only in these files.
            analysis: true,
            traktor: true,
            music: true,
        }
    }
}

/// What to back up: `None` = leave out.
#[derive(Debug, Default)]
pub struct Sources {
    /// OpenCrate's database file.
    pub opencrate: Option<PathBuf>,
    /// Rekordbox's `master.db`.
    pub rekordbox_db: Option<PathBuf>,
    /// An `Engine Library` folder.
    pub engine: Option<PathBuf>,
    /// Rekordbox's `share` folder.
    pub analysis: Option<PathBuf>,
    /// Traktor's `collection.nml`.
    pub traktor: Option<PathBuf>,
    /// Music files to copy (empty: none).
    pub music: Vec<PathBuf>,
}

/// A file of a part: where it belongs and which object holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    /// Relative, with `/` separators.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub kind: Kind,
    /// Where it was on the computer that made the backup.
    pub source: String,
    /// `PRAGMA user_version`, for OpenCrate's database.
    pub schema_version: Option<i64>,
    pub files: Vec<FileRef>,
}

/// `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub device_id: String,
    pub device_name: String,
    /// Seconds since the Unix epoch.
    pub created_at: i64,
    pub app_version: String,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PartSummary {
    pub kind: Kind,
    pub source: String,
    pub size: u64,
}

/// A complete backup in the destination, as shown in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Backup {
    /// `<device id>/<yyyymmdd-hhmmss>`.
    pub id: String,
    pub device_id: String,
    pub device_name: String,
    pub created_at: i64,
    pub app_version: String,
    pub parts: Vec<PartSummary>,
    /// What the user should know about this run (e.g. music that did not
    /// fit). Only set by [`create`].
    pub warnings: Vec<String>,
}

impl Backup {
    fn new(id: String, manifest: &Manifest) -> Self {
        Backup {
            id,
            device_id: manifest.device_id.clone(),
            device_name: manifest.device_name.clone(),
            created_at: manifest.created_at,
            app_version: manifest.app_version.clone(),
            warnings: Vec::new(),
            parts: manifest
                .parts
                .iter()
                .map(|p| PartSummary {
                    kind: p.kind,
                    source: p.source.clone(),
                    size: p.files.iter().map(|f| f.size).sum(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Listing {
    /// All computers' backups, newest first.
    pub backups: Vec<Backup>,
    /// Backups that are there but couldn't be read (not downloaded yet,
    /// damaged, or from a newer OpenCrate).
    pub unreadable: usize,
}

/// This computer.
pub struct Device<'a> {
    pub id: &'a str,
    pub name: &'a str,
}

/// The rest of what [`create`] needs.
pub struct Run<'a> {
    /// Started by the app itself, not by the user.
    pub automatic: bool,
    pub app_version: &'a str,
    /// Unix seconds.
    pub now: i64,
    /// A folder in OpenCrate's data folder for temporary copies.
    pub work_dir: &'a Path,
    /// Where local DJ library backups go, and how many each library keeps.
    pub backups_root: &'a Path,
    pub keep_local: usize,
    pub cancel: &'a AtomicBool,
    /// What is happening now, for the status bar.
    pub progress: &'a dyn Fn(&str),
}

/// A new device id (made once per computer and kept in the settings).
pub fn new_device_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn check(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    Ok(())
}

fn backups_dir(device: &str) -> String {
    format!("{ROOT}/backups/{device}")
}

fn manifest_path(id: &str) -> String {
    format!("{ROOT}/backups/{id}/{MANIFEST}")
}

fn object_path(device: &str, sha256: &str) -> String {
    format!("{}/objects/{sha256}", backups_dir(device))
}

fn is_part_of_id(part: &str) -> bool {
    !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Ids come back from the window and from the destination: only
/// `<letters, digits, ->/<letters, digits, ->` is accepted.
fn check_id(id: &str) -> Result<(&str, &str)> {
    match id.split_once('/') {
        Some((device, stamp))
            if is_part_of_id(device) && is_part_of_id(stamp) && stamp != "objects" =>
        {
            Ok((device, stamp))
        }
        _ => Err(Error::Invalid(format!("not a backup: {id:?}"))),
    }
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn stamp(unix: i64) -> String {
    let (y, mo, d, h, mi, s) = util::utc_from_unix(unix);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn read_only(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

fn user_version(path: &Path) -> Result<i64> {
    Ok(read_only(path)?.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

fn check_integrity(path: &Path) -> Result<()> {
    let verdict: String = read_only(path)?.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if verdict != "ok" {
        return Err(Error::BackupVerification(format!(
            "SQLite's integrity check failed ({verdict})"
        )));
    }
    Ok(())
}

/// Remove credentials from a copy of the database, leaving no trace of them
/// in the file: SQLite only marks deleted space as free, so `VACUUM`
/// rewrites the whole file without it.
fn strip_secrets(copy: &Path) -> Result<()> {
    {
        let conn = Connection::open(copy)?;
        conn.pragma_update(None, "journal_mode", "DELETE")?;
        conn.pragma_update(None, "secure_delete", true)?;
        for key in SECRET_KEYS {
            conn.execute("DELETE FROM settings WHERE key = ?1", [key])?;
        }
        // In case a later feature stores one and forgets the list above.
        conn.execute(
            "DELETE FROM settings WHERE key LIKE '%token%' OR key LIKE '%secret%'
             OR key LIKE '%password%'",
            [],
        )?;
        conn.execute_batch("VACUUM")?;
    }
    check_integrity(copy)
}

/// Uploads files as objects, skipping the ones already there.
struct Uploader<'a> {
    store: &'a dyn Store,
    device: &'a str,
    /// Object name → size of what the destination holds already.
    there: HashMap<String, Option<u64>>,
    cancel: &'a AtomicBool,
    uploaded_bytes: u64,
}

impl<'a> Uploader<'a> {
    fn new(store: &'a dyn Store, device: &'a str, cancel: &'a AtomicBool) -> Result<Self> {
        let there = store
            .list(&format!("{}/objects", backups_dir(device)))?
            .into_iter()
            .filter_map(|e| {
                let name = e.path.rsplit('/').next()?.to_string();
                // A placeholder's size isn't the file's.
                Some((name, (!e.online_only).then_some(e.size)))
            })
            .collect();
        Ok(Self {
            store,
            device,
            there,
            cancel,
            uploaded_bytes: 0,
        })
    }

    /// `file` must not change while this runs: pass a copy, never a live file.
    fn add(&mut self, file: &Path, path: &str) -> Result<FileRef> {
        check(self.cancel)?;
        let size = fs::metadata(file)?.len();
        let hash = sha256(file)?;
        let present = self
            .there
            .get(&hash)
            .is_some_and(|s| s.is_none_or(|s| s == size));
        if !present {
            self.store
                .upload(file, &object_path(self.device, &hash), self.cancel)?;
            self.there.insert(hash.clone(), Some(size));
            self.uploaded_bytes += size;
        }
        Ok(FileRef {
            path: path.to_string(),
            size,
            sha256: hash,
        })
    }
}

fn opencrate_part(up: &mut Uploader, db: &Path, work: &Path) -> Result<Part> {
    // The copy holds the secrets until stripped, so it stays in the data
    // folder rather than the shared temp folder.
    let copy = work.join(DATABASE);
    datadir::snapshot_database(db, &copy)?;
    strip_secrets(&copy)?;
    Ok(Part {
        kind: Kind::Opencrate,
        source: db.display().to_string(),
        schema_version: Some(user_version(&copy)?),
        files: vec![up.add(&copy, DATABASE)?],
    })
}

/// A DJ library: a verified local backup first, then that copy goes up.
fn library_part(up: &mut Uploader, kind: Kind, target: Target, run: &Run) -> Result<Part> {
    let proof = local::create(&target, run.backups_root, "cloud backup")?;
    let manifest: local::Manifest = serde_json::from_slice(&fs::read(proof.dir().join(MANIFEST))?)?;
    let mut files = Vec::new();
    for f in &manifest.files {
        let path = f
            .path
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        files.push(up.add(&proof.dir().join(&f.path), &path)?);
    }
    if !proof.reused()
        && let Err(e) = local::prune(&target, run.backups_root, run.keep_local)
    {
        log::warn!("couldn't remove old local backups: {e}");
    }
    let source = match &target {
        Target::EngineDj { library_dir } => library_dir,
        Target::RekordboxDb { db_path } => db_path,
        Target::TraktorNml { nml_path } => nml_path,
    };
    Ok(Part {
        kind,
        source: source.display().to_string(),
        schema_version: None,
        files,
    })
}

/// Every file under `dir`, as `/`-separated relative paths, sorted.
fn files_under(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(relative) = stack.pop() {
        for entry in fs::read_dir(dir.join(&relative))? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                log::warn!("skipping a file with an unreadable name in {relative}");
                continue;
            };
            if name == ".DS_Store" || name.starts_with("._") {
                continue;
            }
            let path = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            let kind = entry.file_type()?;
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Which archive a file goes in: files of one folder stay together.
fn bundle_of(path: &str) -> u8 {
    let folder = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    Sha256::digest(folder.as_bytes())[0] % BUNDLES
}

/// Write a tar of `files` (relative to `root`). The same files always give
/// the same bytes (no times or owners), so an unchanged archive is not
/// uploaded again.
fn write_bundle(root: &Path, files: &[&String], to: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut tar = tar::Builder::new(fs::File::create(to)?);
    for path in files {
        check(cancel)?;
        let data = fs::read(root.join(path))?;
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        tar.append_data(&mut header, path, data.as_slice())?;
    }
    tar.into_inner()?.flush()?;
    Ok(())
}

fn analysis_part(up: &mut Uploader, share: &Path, work: &Path, run: &Run) -> Result<Part> {
    let all = files_under(share)?;
    let mut bundles: BTreeMap<u8, Vec<&String>> = BTreeMap::new();
    for path in &all {
        bundles.entry(bundle_of(path)).or_default().push(path);
    }
    let total = bundles.len();
    let mut files = Vec::new();
    for (i, (bundle, members)) in bundles.into_iter().enumerate() {
        (run.progress)(&format!(
            "Backing up Rekordbox analysis files ({}/{total})",
            i + 1
        ));
        let tar = work.join("bundle.tar");
        write_bundle(share, &members, &tar, run.cancel)?;
        files.push(up.add(&tar, &format!("bundle-{bundle:02}.tar"))?);
    }
    Ok(Part {
        kind: Kind::RekordboxAnalysis,
        source: share.display().to_string(),
        schema_version: None,
        files,
    })
}

/// Back up what `sources` names, then drop this computer's oldest backups
/// beyond [`KEEP`] and the objects nothing needs any more.
pub fn create(store: &dyn Store, sources: &Sources, device: &Device, run: &Run) -> Result<Backup> {
    check(run.cancel)?;
    check_id(&format!("{}/x", device.id))?;
    fs::create_dir_all(run.work_dir)?;
    // Removed, with everything in it, when `work` goes out of scope.
    let work = tempfile::tempdir_in(run.work_dir)?;
    let mut up = Uploader::new(store, device.id, run.cancel)?;
    let mut parts = Vec::new();
    // Which parts were asked for, so a missing one can be explained later.
    log::info!(
        "cloud backup started: OpenCrate {}, Rekordbox {}, analysis files {}, Engine DJ {}, Traktor {}",
        sources.opencrate.is_some(),
        sources.rekordbox_db.is_some(),
        sources.analysis.is_some(),
        sources.engine.is_some(),
        sources.traktor.is_some(),
    );
    if let Some(db) = &sources.opencrate {
        (run.progress)("Backing up OpenCrate's library");
        parts.push(opencrate_part(&mut up, db, work.path())?);
    }
    if let Some(db_path) = &sources.rekordbox_db {
        (run.progress)("Backing up the Rekordbox library");
        let target = Target::RekordboxDb {
            db_path: db_path.clone(),
        };
        parts.push(library_part(&mut up, Kind::RekordboxDb, target, run)?);
    }
    if let Some(library_dir) = &sources.engine {
        (run.progress)("Backing up the Engine DJ library");
        let target = Target::EngineDj {
            library_dir: library_dir.clone(),
        };
        parts.push(library_part(&mut up, Kind::EngineDj, target, run)?);
    }
    if let Some(nml_path) = &sources.traktor {
        (run.progress)("Backing up the Traktor collection");
        let target = Target::TraktorNml {
            nml_path: nml_path.clone(),
        };
        parts.push(library_part(&mut up, Kind::Traktor, target, run)?);
    }
    if let Some(share) = &sources.analysis {
        parts.push(analysis_part(&mut up, share, work.path(), run)?);
    }
    if parts.is_empty() {
        return Err(Error::Invalid("there is nothing to back up".into()));
    }

    let manifest = Manifest {
        format: FORMAT,
        device_id: device.id.to_string(),
        device_name: device.name.to_string(),
        created_at: run.now,
        app_version: run.app_version.to_string(),
        parts,
    };
    // Two backups in the same second must not share a folder.
    let taken: HashSet<String> = manifest_ids(store, &backups_dir(device.id))?
        .into_iter()
        .collect();
    let base = format!("{}/{}", device.id, stamp(run.now));
    let mut id = base.clone();
    let mut n = 1;
    while taken.contains(&id) {
        n += 1;
        id = format!("{base}-{n}");
    }
    let file = work.path().join(MANIFEST);
    fs::write(&file, serde_json::to_vec_pretty(&manifest)?)?;
    check(run.cancel)?;
    // The manifest goes last: it's what makes the backup count.
    store.upload(&file, &manifest_path(&id), run.cancel)?;
    log::info!(
        "cloud backup {id} done: {} part(s), {} KB uploaded",
        manifest.parts.len(),
        up.uploaded_bytes / 1000
    );
    // The backup is made: failing to tidy up old ones doesn't undo that.
    (run.progress)("Removing old cloud backups");
    if let Err(e) = prune(store, &id) {
        log::warn!("couldn't remove old cloud backups: {e}");
    }
    Ok(Backup::new(id, &manifest))
}

/// The ids of the backups with a manifest under `dir`.
fn manifest_ids(store: &dyn Store, dir: &str) -> Result<Vec<String>> {
    let prefix = format!("{ROOT}/backups/");
    Ok(store
        .list(dir)?
        .into_iter()
        .filter_map(|e| {
            let (id, file) = e.path.strip_prefix(&prefix)?.rsplit_once('/')?;
            (file == MANIFEST && check_id(id).is_ok()).then(|| id.to_string())
        })
        .collect())
}

/// Keep `newest` (just made) and the newest [`KEEP`]` - 1` others of the same
/// computer.
fn prune(store: &dyn Store, newest: &str) -> Result<()> {
    let (device, _) = check_id(newest)?;
    let mut others = manifest_ids(store, &backups_dir(device))?;
    others.retain(|id| id != newest);
    // Ids sort by time.
    others.sort_by(|a, b| b.cmp(a));
    for id in others.iter().skip(KEEP - 1) {
        store.delete(&manifest_path(id))?;
        log::info!("old cloud backup {id} removed");
    }
    collect_objects(store, device)
}

/// Delete this computer's objects that no remaining manifest names. If any
/// manifest can't be read, nothing is deleted.
fn collect_objects(store: &dyn Store, device: &str) -> Result<()> {
    let go = AtomicBool::new(false);
    let mut needed = HashSet::new();
    for id in manifest_ids(store, &backups_dir(device))? {
        let manifest = read_manifest(store, &id, &go)?;
        needed.extend(
            manifest
                .parts
                .into_iter()
                .flat_map(|p| p.files)
                .map(|f| f.sha256),
        );
    }
    for entry in store.list(&format!("{}/objects", backups_dir(device)))? {
        let name = entry.path.rsplit('/').next().unwrap_or_default();
        if is_sha256(name) && !needed.contains(name) {
            store.delete(&entry.path)?;
        }
    }
    Ok(())
}

fn read_manifest(store: &dyn Store, id: &str, cancel: &AtomicBool) -> Result<Manifest> {
    let (device, _) = check_id(id)?;
    let work = tempfile::tempdir()?;
    let file = work.path().join(MANIFEST);
    store.download(&manifest_path(id), &file, cancel)?;
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&file)?)?;
    if value["format"] != FORMAT {
        return Err(Error::Invalid(
            "this backup was made by a newer OpenCrate".into(),
        ));
    }
    let manifest: Manifest = serde_json::from_value(value)?;
    if manifest.device_id != device {
        return Err(Error::BackupVerification(
            "the manifest is for another computer's folder".into(),
        ));
    }
    if manifest
        .parts
        .iter()
        .flat_map(|p| &p.files)
        .any(|f| !is_sha256(&f.sha256))
    {
        return Err(Error::BackupVerification("the manifest is damaged".into()));
    }
    Ok(manifest)
}

/// Every complete backup of every computer. Read-only.
pub fn list(store: &dyn Store, cancel: &AtomicBool) -> Result<Listing> {
    let mut out = Listing::default();
    for id in manifest_ids(store, &format!("{ROOT}/backups"))? {
        check(cancel)?;
        match read_manifest(store, &id, cancel) {
            Ok(manifest) => out.backups.push(Backup::new(id, &manifest)),
            Err(e) => {
                check(cancel)?;
                log::warn!("can't read cloud backup {id}: {e}");
                out.unreadable += 1;
            }
        }
    }
    out.backups
        .sort_by(|a, b| (b.created_at, &b.id).cmp(&(a.created_at, &a.id)));
    Ok(out)
}

/// Delete one backup, and the files only it needed.
pub fn delete(store: &dyn Store, id: &str) -> Result<()> {
    let (device, _) = check_id(id)?;
    store.delete(&manifest_path(id))?;
    log::info!("cloud backup {id} deleted");
    // Leftover objects are harmless and go at the next backup.
    if let Err(e) = collect_objects(store, device) {
        log::warn!("couldn't remove unused cloud files: {e}");
    }
    Ok(())
}

fn part_of(
    store: &dyn Store,
    id: &str,
    kind: Kind,
    cancel: &AtomicBool,
) -> Result<(Manifest, Part)> {
    let manifest = read_manifest(store, id, cancel)?;
    let part = manifest
        .parts
        .iter()
        .find(|p| p.kind == kind)
        .cloned()
        .ok_or_else(|| Error::Invalid(format!("this backup has no {}", kind.name())))?;
    Ok((manifest, part))
}

/// Download one file of a backup and check it against the manifest.
fn fetch(
    store: &dyn Store,
    device: &str,
    file: &FileRef,
    to: &Path,
    cancel: &AtomicBool,
) -> Result<()> {
    check(cancel)?;
    store.download(&object_path(device, &file.sha256), to, cancel)?;
    if fs::metadata(to)?.len() != file.size || sha256(to)? != file.sha256 {
        return Err(Error::BackupVerification(format!(
            "{} doesn't match its manifest after downloading; try again",
            file.path
        )));
    }
    Ok(())
}

/// The files a DJ library backup may hold. The manifest comes from outside,
/// and a restore writes to these paths inside the library, so nothing else is
/// accepted.
fn check_library_file(target: &Target, path: &str) -> Result<()> {
    let ok = match target {
        Target::RekordboxDb { db_path } => {
            let db = db_path.file_name().unwrap_or_default().to_string_lossy();
            path == db || path == format!("{db}-wal") || path == "masterPlaylists6.xml"
        }
        Target::EngineDj { .. } => path.strip_prefix("Database2/").is_some_and(|name| {
            !name.contains(['/', '\\', ':'])
                && [".db", ".db-wal", ".db-journal"]
                    .iter()
                    .any(|end| name.ends_with(end))
        }),
        // The collection is one file.
        Target::TraktorNml { nml_path } => {
            path == nml_path.file_name().unwrap_or_default().to_string_lossy()
        }
    };
    if !ok {
        return Err(Error::BackupVerification(format!(
            "unexpected file in the backup: {path}"
        )));
    }
    Ok(())
}

/// The library on this computer a part belongs to: the very same path, or
/// an error. Never guessed.
fn local_target(part: &Part) -> Result<Target> {
    let path = PathBuf::from(&part.source);
    let (target, there) = match part.kind {
        Kind::RekordboxDb => (
            Target::RekordboxDb {
                db_path: path.clone(),
            },
            path.file_name().is_some_and(|n| n == "master.db") && path.is_file(),
        ),
        Kind::EngineDj => (
            Target::EngineDj {
                library_dir: path.clone(),
            },
            path.join("Database2/m.db").is_file(),
        ),
        Kind::Traktor => (
            Target::TraktorNml {
                nml_path: path.clone(),
            },
            path.extension().is_some_and(|e| e == "nml") && path.is_file(),
        ),
        _ => return Err(Error::Invalid("that isn't a DJ library".into())),
    };
    if !path.is_absolute() || !there {
        return Err(Error::Invalid(format!(
            "this backup is of the library at {}, which isn't on this computer",
            part.source
        )));
    }
    Ok(target)
}

/// Download a DJ library from backup `id` into the local backups folder, in
/// the usual layout, so it shows under Backups and is restored from there.
/// The library itself isn't touched. Returns the new backup folder.
pub fn download_library(
    store: &dyn Store,
    id: &str,
    kind: Kind,
    backups_root: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let (manifest, part) = part_of(store, id, kind, cancel)?;
    let target = local_target(&part)?;
    for f in &part.files {
        check_library_file(&target, &f.path)?;
    }
    if part.files.is_empty() {
        return Err(Error::BackupVerification("the backup is empty".into()));
    }
    let target_dir = backups_root.join(target.id());
    let now = util::now_unix();
    let mut dir = target_dir.join(stamp(now));
    let mut n = 1;
    while dir.exists() {
        n += 1;
        dir = target_dir.join(format!("{}-{n}", stamp(now)));
    }
    fs::create_dir_all(&dir)?;
    let result = (|| -> Result<()> {
        let mut files = Vec::new();
        for f in &part.files {
            let to = f.path.split('/').fold(dir.clone(), |p, c| p.join(c));
            fetch(store, &manifest.device_id, f, &to, cancel)?;
            files.push(local::BackupFile {
                path: f.path.split('/').collect(),
                size: f.size,
                sha256: f.sha256.clone(),
            });
        }
        let made = local::Manifest {
            target,
            // Now, so it's listed first and isn't pruned as an old one.
            created_at: now,
            reason: format!(
                "downloaded from the cloud ({}, {})",
                manifest.device_name,
                util::unix_to_date(manifest.created_at).unwrap_or_default()
            ),
            krate_version: crate::VERSION.to_string(),
            files,
        };
        local::write_atomically(&dir.join(MANIFEST), &serde_json::to_vec_pretty(&made)?)
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&dir);
        return Err(e);
    }
    log::info!(
        "cloud backup {id}: {} downloaded to {}",
        part.kind.name(),
        dir.display()
    );
    Ok(dir)
}

fn unpack(archive: &Path, into: &Path) -> Result<()> {
    let mut tar = tar::Archive::new(fs::File::open(archive)?);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        // Plain files with plain relative names only: nothing may land
        // outside `into`.
        if !entry.header().entry_type().is_file()
            || !path.components().all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(Error::BackupVerification(format!(
                "unexpected entry in the archive: {}",
                path.display()
            )));
        }
        let to = into.join(path);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir)?;
        }
        std::io::copy(&mut entry, &mut fs::File::create(&to)?)?;
    }
    Ok(())
}

/// What [`restore_analysis`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AnalysisRestored {
    /// Files that were missing.
    pub added: usize,
    /// Files that differed; the previous versions are in `kept_in`.
    pub replaced: usize,
    pub kept_in: Option<PathBuf>,
}

/// The `share` folder a backup came from, if its Rekordbox library is on this
/// computer at the very same place.
fn local_share(part: &Part) -> Result<PathBuf> {
    let share = PathBuf::from(&part.source);
    let there = share.is_absolute()
        && share.file_name().is_some_and(|n| n == "share")
        && share
            .parent()
            .is_some_and(|dir| dir.join("master.db").is_file());
    if !there {
        return Err(Error::Invalid(format!(
            "this backup is of the analysis files at {}, and that Rekordbox library isn't on this computer",
            part.source
        )));
    }
    Ok(share)
}

/// What [`restore_music`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MusicRestored {
    /// Files that were missing and are back.
    pub added: usize,
    /// Files already there, the same.
    pub present: usize,
    /// Files there but different: left as they are.
    pub different: usize,
}

/// Bring back music files that are missing on this computer.
pub fn restore_music(
    _store: &dyn Store,
    _id: &str,
    _cancel: &AtomicBool,
    _progress: &dyn Fn(&str),
) -> Result<MusicRestored> {
    Err(Error::Invalid("restoring music isn't built yet".into()))
}

/// Put Rekordbox's analysis files back into its `share` folder.
///
/// Everything is downloaded and checked first. Then, with Rekordbox closed, a
/// file that differs is copied into a new folder under `keep_root` before it
/// is replaced, and a missing one is added. Nothing is ever deleted.
pub fn restore_analysis(
    store: &dyn Store,
    id: &str,
    keep_root: &Path,
    rekordbox_running: &dyn Fn() -> bool,
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> Result<AnalysisRestored> {
    let (manifest, part) = part_of(store, id, Kind::RekordboxAnalysis, cancel)?;
    let share = local_share(&part)?;
    let closed = || {
        if rekordbox_running() {
            return Err(Error::AppRunning("Rekordbox".into()));
        }
        Ok(())
    };
    closed()?;
    fs::create_dir_all(keep_root)?;
    let work = tempfile::tempdir_in(keep_root)?;
    let staged = work.path().join("share");
    fs::create_dir_all(&staged)?;
    for (i, f) in part.files.iter().enumerate() {
        progress(&format!(
            "Downloading Rekordbox analysis files ({}/{})",
            i + 1,
            part.files.len()
        ));
        let archive = work.path().join("bundle.tar");
        fetch(store, &manifest.device_id, f, &archive, cancel)?;
        unpack(&archive, &staged)?;
    }
    check(cancel)?;
    closed()?;
    // From here on nothing is stopped halfway.
    progress("Restoring Rekordbox analysis files");
    let base = format!("rekordbox-analysis-replaced-{}", stamp(util::now_unix()));
    let mut kept = keep_root.join(&base);
    let mut n = 1;
    while kept.exists() {
        n += 1;
        kept = keep_root.join(format!("{base}-{n}"));
    }
    let mut out = AnalysisRestored::default();
    for path in files_under(&staged)? {
        let wanted = fs::read(staged.join(&path))?;
        let live = share.join(&path);
        match fs::read(&live) {
            Ok(current) if current == wanted => continue,
            Ok(current) => {
                let aside = kept.join("share").join(&path);
                if let Some(dir) = aside.parent() {
                    fs::create_dir_all(dir)?;
                }
                local::write_atomically(&aside, &current)?;
                if fs::read(&aside)? != current {
                    return Err(Error::BackupVerification(format!(
                        "couldn't keep a copy of {path}; not replacing it"
                    )));
                }
                out.kept_in = Some(kept.clone());
                out.replaced += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if let Some(dir) = live.parent() {
                    fs::create_dir_all(dir)?;
                }
                out.added += 1;
            }
            Err(e) => return Err(e.into()),
        }
        local::write_atomically(&live, &wanted)?;
    }
    log::info!(
        "cloud backup {id}: analysis files restored into {} ({} added, {} replaced)",
        share.display(),
        out.added,
        out.replaced
    );
    Ok(out)
}

/// `db` with `suffix` added to its file name (`krate.db.restore`).
fn sibling(db: &Path, suffix: &str) -> PathBuf {
    let mut name = db.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    db.with_file_name(name)
}

fn staged_path(db: &Path) -> PathBuf {
    sibling(db, ".restore")
}

fn staged_info(db: &Path) -> PathBuf {
    sibling(db, ".restore.json")
}

fn remove_if_there(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// A restore of OpenCrate's library that waits for the next start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub device_name: String,
    pub created_at: i64,
}

/// Download OpenCrate's library from backup `id`, check it, and leave it next
/// to `db` for the next start. Nothing changes in the database itself.
pub fn stage_restore(
    store: &dyn Store,
    id: &str,
    db: &Path,
    cancel: &AtomicBool,
) -> Result<Pending> {
    let (manifest, part) = part_of(store, id, Kind::Opencrate, cancel)?;
    let [file] = part.files.as_slice() else {
        return Err(Error::BackupVerification("the manifest is damaged".into()));
    };
    let parent = db.parent().ok_or_else(|| Error::NotFound(db.into()))?;
    let work = tempfile::tempdir_in(parent)?;
    let copy = work.path().join(DATABASE);
    fetch(store, &manifest.device_id, file, &copy, cancel)?;
    check_integrity(&copy)?;
    // Opening a second copy as OpenCrate would shows whether this version can
    // use it (a newer schema is refused) without touching the download.
    let trial = work.path().join("trial.db");
    fs::copy(&copy, &trial)?;
    drop(Library::open(&trial)?);

    let pending = Pending {
        device_name: manifest.device_name,
        created_at: manifest.created_at,
    };
    remove_if_there(&staged_path(db))?;
    fs::write(staged_info(db), serde_json::to_vec_pretty(&pending)?)?;
    // This rename is what makes the restore pending.
    fs::rename(&copy, staged_path(db))?;
    log::info!("cloud backup {id} staged; it is restored at the next start");
    Ok(pending)
}

/// The backup waiting to be restored at the next start, if any.
pub fn pending(db: &Path) -> Option<Pending> {
    if !staged_path(db).is_file() {
        return None;
    }
    serde_json::from_slice(&fs::read(staged_info(db)).ok()?).ok()
}

/// Forget a restore that hasn't happened yet.
pub fn cancel_pending(db: &Path) -> Result<()> {
    remove_if_there(&staged_path(db))?;
    remove_if_there(&staged_info(db))?;
    log::info!("the waiting restore was cancelled");
    Ok(())
}

/// What [`apply_pending`] did.
#[derive(Debug)]
pub struct Applied {
    /// The database that was replaced, kept next to the new one.
    pub replaced: Option<PathBuf>,
}

/// At startup, before the database is opened: swap in a staged restore.
///
/// On any error the database is as it was, and the staged file is put aside
/// (`krate.db.restore-failed`) so it can't surprise anyone days later.
pub fn apply_pending(db: &Path) -> Result<Option<Applied>> {
    let staged = staged_path(db);
    if !staged.is_file() {
        return Ok(None);
    }
    let result = swap_in(db, &staged);
    let tidied = match &result {
        Ok(_) => remove_if_there(&staged),
        Err(_) => fs::rename(&staged, sibling(db, ".restore-failed")).map_err(Error::from),
    };
    if let Err(e) = tidied.and_then(|()| remove_if_there(&staged_info(db))) {
        log::warn!("couldn't tidy up after the restore: {e}");
    }
    result.map(Some)
}

fn swap_in(db: &Path, staged: &Path) -> Result<Applied> {
    let parent = db.parent().ok_or_else(|| Error::NotFound(db.into()))?;
    let work = tempfile::tempdir_in(parent)?;
    let prepared = work.path().join(DATABASE);
    fs::copy(staged, &prepared)?;
    check_integrity(&prepared)?;
    // Brings an older backup up to date, and refuses a newer one.
    drop(Library::open(&prepared)?);
    let supported = user_version(&prepared)?;
    if db.exists() && user_version(db).is_ok_and(|v| v > supported) {
        return Err(Error::Invalid(
            "the current database is from a newer OpenCrate; it wasn't replaced".into(),
        ));
    }

    let replaced = if db.exists() {
        Some(keep_copy(db)?)
    } else {
        None
    };
    // From the kept copy, which is complete and checked.
    let local = replaced
        .as_deref()
        .map(this_computers_settings)
        .transpose()
        .unwrap_or_else(|e| {
            log::warn!("couldn't read this computer's settings from the old database: {e}");
            None
        })
        .unwrap_or_default();
    adapt(&prepared, &local)?;
    fs::OpenOptions::new()
        .write(true)
        .open(&prepared)?
        .sync_all()?;

    if db.exists() {
        leave_wal(db)?;
    } else {
        remove_if_there(&sibling(db, "-wal"))?;
        remove_if_there(&sibling(db, "-shm"))?;
    }
    // Atomic: `db` is either the old database or the restored one.
    fs::rename(&prepared, db)?;
    log::info!("restored a cloud backup into {}", db.display());
    if let Err(e) = prune_replaced(db) {
        log::warn!("couldn't remove old replaced databases: {e}");
    }
    Ok(Applied { replaced })
}

/// Copy the database about to be replaced. SQLite makes a consistent copy; if
/// it can't (the database is damaged), the files are copied as they are.
fn keep_copy(db: &Path) -> Result<PathBuf> {
    let base = format!(".before-restore-{}", stamp(util::now_unix()));
    let mut kept = sibling(db, &base);
    let mut n = 1;
    while kept.exists() {
        n += 1;
        kept = sibling(db, &format!("{base}-{n}"));
    }
    if let Err(e) = datadir::snapshot_database(db, &kept) {
        log::warn!("copying the current database as it is ({e})");
        fs::copy(db, &kept)?;
        let wal = sibling(db, "-wal");
        if wal.exists() {
            fs::copy(wal, sibling(&kept, "-wal"))?;
        }
    }
    Ok(kept)
}

/// Fold the write-ahead log into the database and remove `-wal` / `-shm`, so
/// they can't be applied to the file that takes its place. Fails if something
/// else has the database open.
fn leave_wal(db: &Path) -> Result<()> {
    let result = Connection::open(db).and_then(|conn| {
        conn.query_row("PRAGMA journal_mode = DELETE", [], |r| {
            r.get::<_, String>(0)
        })
    });
    match result {
        Ok(mode) if mode.eq_ignore_ascii_case("delete") => {}
        Ok(_) => {
            return Err(Error::Invalid(
                "the database is in use; is OpenCrate already open?".into(),
            ));
        }
        // Damaged beyond opening: `keep_copy` has saved its files.
        Err(rusqlite::Error::SqliteFailure(f, _))
            if matches!(f.code, ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => {}
        Err(e) => return Err(e.into()),
    }
    remove_if_there(&sibling(db, "-wal"))?;
    remove_if_there(&sibling(db, "-shm"))?;
    Ok(())
}

/// This computer's own settings and secrets.
fn this_computers_settings(db: &Path) -> Result<Vec<(String, String)>> {
    let conn = read_only(db)?;
    let mut out = Vec::new();
    for key in THIS_COMPUTER_KEYS.iter().chain(SECRET_KEYS) {
        let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = ?1")?;
        let mut rows = stmt.query([key])?;
        if let Some(row) = rows.next()? {
            out.push((key.to_string(), row.get(0)?));
        }
    }
    Ok(out)
}

/// Make a restored database fit this computer.
fn adapt(db: &Path, local: &[(String, String)]) -> Result<()> {
    let mut conn = Connection::open(db)?;
    let tx = conn.transaction()?;
    for key in THIS_COMPUTER_KEYS.iter().chain(SECRET_KEYS) {
        tx.execute("DELETE FROM settings WHERE key = ?1", [key])?;
    }
    for (key, value) in local {
        tx.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
    }
    // Writes into Rekordbox / Engine DJ that were waiting when the backup was
    // made are out of date: replaying them could undo newer work there. The
    // remembered playlists are dropped too, so that differences since then
    // aren't taken for changes (or deletions) to follow.
    tx.execute("DELETE FROM outbox", [])?;
    tx.execute(
        r"DELETE FROM settings WHERE key = 'pending_edit_saves'
          OR key LIKE 'pull\_baseline:%' ESCAPE '\'",
        [],
    )?;
    tx.commit()?;
    // No `-wal` left behind next to the file that is about to be renamed.
    conn.pragma_update(None, "journal_mode", "DELETE")?;
    Ok(())
}

fn prune_replaced(db: &Path) -> Result<()> {
    let Some(parent) = db.parent() else {
        return Ok(());
    };
    let prefix = format!(
        "{}.before-restore-",
        db.file_name().unwrap_or_default().to_string_lossy()
    );
    let mut copies: Vec<PathBuf> = fs::read_dir(parent)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(&prefix) && !name.ends_with("-wal") && !name.ends_with("-shm")
        })
        .collect();
    copies.sort();
    copies.reverse();
    for old in copies.iter().skip(KEEP_REPLACED) {
        remove_if_there(old)?;
        remove_if_there(&sibling(old, "-wal"))?;
        remove_if_there(&sibling(old, "-shm"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::store::FolderStore;

    const TOKEN: &str = "SECRET-DISCOGS-VALUE-1234567890";
    const DEVICE: Device = Device {
        id: "aaaa-1111",
        name: "Test Mac",
    };

    struct Setup {
        dir: tempfile::TempDir,
        store: FolderStore,
        db: PathBuf,
        go: AtomicBool,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let cloud = dir.path().join("cloud");
        fs::create_dir_all(&cloud).unwrap();
        let db = dir.path().join("data/krate.db");
        let mut lib = Library::open(&db).unwrap();
        lib.set_setting("discogs_token", TOKEN).unwrap();
        lib.set_setting(KEY_DEVICE_ID, DEVICE.id).unwrap();
        lib.set_setting("theme", "light").unwrap();
        Setup {
            store: FolderStore::new(&cloud).unwrap(),
            dir,
            db,
            go: AtomicBool::new(false),
        }
    }

    impl Setup {
        fn back_up_all(&self, sources: &Sources, device: &Device, now: i64) -> Result<Backup> {
            let work = self.db.parent().unwrap();
            create(
                &self.store,
                sources,
                device,
                &Run {
                    automatic: false,
                    app_version: "0.1.31",
                    now,
                    work_dir: work,
                    backups_root: &work.join("backups"),
                    keep_local: 20,
                    cancel: &self.go,
                    progress: &|_| {},
                },
            )
        }
        fn own(&self) -> Sources {
            Sources {
                opencrate: Some(self.db.clone()),
                ..Default::default()
            }
        }
        fn back_up(&self, now: i64) -> Backup {
            self.back_up_all(&self.own(), &DEVICE, now).unwrap()
        }
        fn setting(&self, key: &str) -> Option<String> {
            Library::open(&self.db).unwrap().setting(key).unwrap()
        }
        fn set(&self, key: &str, value: &str) {
            Library::open(&self.db)
                .unwrap()
                .set_setting(key, value)
                .unwrap();
        }
        fn cloud(&self, path: &str) -> PathBuf {
            self.dir.path().join("cloud").join(path)
        }
        fn manifest(&self, id: &str) -> Manifest {
            read_manifest(&self.store, id, &self.go).unwrap()
        }
        fn object(&self, id: &str, kind: Kind) -> PathBuf {
            let manifest = self.manifest(id);
            let part = manifest.parts.iter().find(|p| p.kind == kind).unwrap();
            self.cloud(&object_path(&manifest.device_id, &part.files[0].sha256))
        }
        fn objects(&self) -> usize {
            self.store
                .list(&format!("{}/objects", backups_dir(DEVICE.id)))
                .unwrap()
                .len()
        }
        /// A fake Engine library, Rekordbox library and `share` folder.
        fn dj(&self) -> Sources {
            let root = self.dir.path();
            let engine = root.join("Engine Library");
            fs::create_dir_all(engine.join("Database2")).unwrap();
            let conn = Connection::open(engine.join("Database2/m.db")).unwrap();
            conn.execute_batch("CREATE TABLE IF NOT EXISTS t (x)")
                .unwrap();
            let rb = root.join("rekordbox");
            fs::create_dir_all(rb.join("share/PIONEER/USBANLZ/abc/one")).unwrap();
            fs::write(rb.join("master.db"), b"encrypted bytes").unwrap();
            fs::write(
                rb.join("share/PIONEER/USBANLZ/abc/one/ANLZ0000.DAT"),
                b"grid",
            )
            .unwrap();
            fs::write(rb.join("share/PIONEER/art.jpg"), b"picture").unwrap();
            Sources {
                traktor: None,
                music: Vec::new(),
                opencrate: Some(self.db.clone()),
                rekordbox_db: Some(rb.join("master.db")),
                engine: Some(engine),
                analysis: Some(rb.join("share")),
            }
        }
    }

    fn contains(path: &Path, needle: &str) -> bool {
        fs::read(path)
            .unwrap()
            .windows(needle.len())
            .any(|w| w == needle.as_bytes())
    }

    #[test]
    fn the_uploaded_copy_has_no_secrets() {
        let t = setup();
        // Still open, like in the app, with changes in the -wal file.
        let mut open = Library::open(&t.db).unwrap();
        open.set_setting("accent", "#123456").unwrap();
        let b = t.back_up(1_800_000_000);
        assert_eq!(b.id, "aaaa-1111/20270115-080000");
        let file = t.object(&b.id, Kind::Opencrate);
        assert!(!contains(&file, TOKEN));
        let part = &t.manifest(&b.id).parts[0];
        assert_eq!(part.files[0].size, fs::metadata(&file).unwrap().len());
        assert_eq!(part.files[0].sha256, sha256(&file).unwrap());
        assert_eq!(part.schema_version, Some(user_version(&t.db).unwrap()));
        // The live database keeps its token.
        assert_eq!(
            open.setting("discogs_token").unwrap().as_deref(),
            Some(TOKEN)
        );
        let listing = list(&t.store, &t.go).unwrap();
        assert_eq!(listing.backups, [b]);
        assert_eq!(listing.unreadable, 0);
        // No leftovers next to the database.
        assert!(
            fs::read_dir(t.db.parent().unwrap())
                .unwrap()
                .flatten()
                .all(|e| e.file_name().to_string_lossy().starts_with("krate.db"))
        );
    }

    #[test]
    fn dj_libraries_go_up_once_and_come_back_as_local_backups() {
        let t = setup();
        let sources = t.dj();
        let first = t.back_up_all(&sources, &DEVICE, 100).unwrap();
        assert_eq!(first.parts.len(), 4);
        let objects = t.objects();
        let second = t.back_up_all(&sources, &DEVICE, 200).unwrap();
        // OpenCrate's copy may differ byte for byte; nothing else is new.
        assert!(t.objects() <= objects + 1, "{} {objects}", t.objects());
        assert_eq!(
            t.manifest(&first.id).parts[1..],
            t.manifest(&second.id).parts[1..]
        );

        // The live files are untouched; the download lands in `backups`.
        let root = t.dir.path().join("restored-backups");
        let rb = sources.rekordbox_db.clone().unwrap();
        fs::write(&rb, b"changed since").unwrap();
        let dir = download_library(&t.store, &first.id, Kind::RekordboxDb, &root, &t.go).unwrap();
        assert_eq!(fs::read(&rb).unwrap(), b"changed since");
        let listed = local::list(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].dir, dir);
        local::restore(&listed[0], &root).unwrap();
        assert_eq!(fs::read(&rb).unwrap(), b"encrypted bytes");

        let engine = download_library(&t.store, &first.id, Kind::EngineDj, &root, &t.go).unwrap();
        assert!(engine.join("Database2/m.db").is_file());

        let share = sources.analysis.clone().unwrap();
        let grid = share.join("PIONEER/USBANLZ/abc/one/ANLZ0000.DAT");
        let art = share.join("PIONEER/art.jpg");
        fs::write(&grid, b"re-analysed").unwrap();
        fs::remove_file(&art).unwrap();
        fs::write(share.join("PIONEER/newer"), b"stays").unwrap();
        let keep = t.dir.path().join("kept");
        let restore = |running: bool| {
            restore_analysis(&t.store, &first.id, &keep, &|| running, &t.go, &|_| {})
        };
        assert!(matches!(restore(true), Err(Error::AppRunning(_))));
        assert_eq!(fs::read(&grid).unwrap(), b"re-analysed");
        let done = restore(false).unwrap();
        assert_eq!((done.added, done.replaced), (1, 1));
        assert_eq!(fs::read(&grid).unwrap(), b"grid");
        assert_eq!(fs::read(&art).unwrap(), b"picture");
        assert_eq!(fs::read(share.join("PIONEER/newer")).unwrap(), b"stays");
        let aside = done.kept_in.unwrap();
        assert_eq!(
            fs::read(aside.join("share/PIONEER/USBANLZ/abc/one/ANLZ0000.DAT")).unwrap(),
            b"re-analysed"
        );

        // A library that isn't on this computer is not guessed at.
        fs::remove_file(&rb).unwrap();
        let err = download_library(&t.store, &first.id, Kind::RekordboxDb, &root, &t.go);
        assert!(
            err.unwrap_err()
                .to_string()
                .contains("isn't on this computer")
        );
    }

    #[test]
    fn a_manifest_cannot_name_files_outside_the_library() {
        let rb = Target::RekordboxDb {
            db_path: "/x/master.db".into(),
        };
        let engine = Target::EngineDj {
            library_dir: "/x".into(),
        };
        for (target, path) in [
            (&rb, "../master.db"),
            (&rb, "share/a"),
            (&engine, "Database2/../../a.db"),
            (&engine, "m.db"),
            (&engine, "Database2/notes.txt"),
        ] {
            assert!(check_library_file(target, path).is_err(), "{path}");
        }
        assert!(check_library_file(&rb, "master.db-wal").is_ok());
        assert!(check_library_file(&engine, "Database2/m.db").is_ok());
    }

    #[test]
    fn only_the_newest_ten_of_each_computer_are_kept() {
        let t = setup();
        let other = Device {
            id: "bbbb-2222",
            name: "Other",
        };
        t.back_up_all(&t.own(), &other, 1_000).unwrap();
        let first = t.back_up(2_000);
        let first_object = t.object(&first.id, Kind::Opencrate);
        for i in 1..12 {
            t.set("theme", &format!("t{i}"));
            t.back_up(2_000 + i);
        }
        // Same second as the last one: a folder of its own.
        let twin = t.back_up(2_011);
        assert!(twin.id.ends_with("-2"), "{}", twin.id);
        let listing = list(&t.store, &t.go).unwrap();
        let mine = |d: &str| listing.backups.iter().filter(|b| b.device_id == d).count();
        assert_eq!(mine(DEVICE.id), KEEP);
        assert_eq!(mine(other.id), 1);
        // The pruned backup's file went with it; shared ones stay.
        assert!(!first_object.exists());
        assert!(t.object(&twin.id, Kind::Opencrate).exists());
        delete(&t.store, &twin.id).unwrap();
        assert_eq!(list(&t.store, &t.go).unwrap().backups.len(), KEEP);
        assert!(delete(&t.store, "../../etc").is_err());
    }

    #[test]
    fn a_stopped_backup_leaves_nothing() {
        let t = setup();
        t.go.store(true, Ordering::Relaxed);
        assert!(t.back_up_all(&t.own(), &DEVICE, 5).is_err());
        assert!(t.store.list(&format!("{ROOT}/backups")).unwrap().is_empty());
    }

    #[test]
    fn a_restore_waits_for_the_next_start_and_keeps_this_computers_settings() {
        let t = setup();
        t.set(KEY_DESTINATION, "backup-time");
        t.set("pending_edit_saves", "[1]");
        t.set("pull_baseline:engine_dj:/x", "{}");
        Library::open(&t.db)
            .unwrap()
            .outbox_push("engine_dj", "/x", "playlist", "{}")
            .unwrap();
        let b = t.back_up(10);
        t.set("theme", "dark");
        t.set("discogs_token", "newer-token");
        t.set(KEY_DESTINATION, "now");

        stage_restore(&t.store, &b.id, &t.db, &t.go).unwrap();
        assert_eq!(pending(&t.db).unwrap().created_at, 10);
        assert_eq!(t.setting("theme").as_deref(), Some("dark"));

        let applied = apply_pending(&t.db).unwrap().unwrap();
        assert_eq!(t.setting("theme").as_deref(), Some("light"));
        assert_eq!(t.setting("discogs_token").as_deref(), Some("newer-token"));
        assert_eq!(t.setting(KEY_DESTINATION).as_deref(), Some("now"));
        assert_eq!(t.setting(KEY_DEVICE_ID).as_deref(), Some(DEVICE.id));
        assert_eq!(t.setting("pending_edit_saves"), None);
        assert_eq!(t.setting("pull_baseline:engine_dj:/x"), None);
        assert_eq!(Library::open(&t.db).unwrap().outbox_summary().unwrap().0, 0);
        // The replaced database is kept, with what it held.
        let kept = Library::open(&applied.replaced.unwrap()).unwrap();
        assert_eq!(kept.setting("theme").unwrap().as_deref(), Some("dark"));
        assert!(pending(&t.db).is_none());
        assert!(apply_pending(&t.db).unwrap().is_none());
    }

    #[test]
    fn a_stale_wal_file_is_not_applied_to_the_restored_database() {
        let t = setup();
        let b = t.back_up(10);
        // A crash: the newest change is only in the -wal file.
        let crashed = t.dir.path().join("crashed");
        fs::create_dir(&crashed).unwrap();
        let mut open = Library::open(&t.db).unwrap();
        open.set_setting("theme", "gray").unwrap();
        for suffix in ["", "-wal"] {
            fs::copy(
                sibling(&t.db, suffix),
                crashed.join(format!("{DATABASE}{suffix}")),
            )
            .unwrap();
        }
        drop(open);
        let db = crashed.join(DATABASE);
        stage_restore(&t.store, &b.id, &db, &t.go).unwrap();
        let applied = apply_pending(&db).unwrap().unwrap();
        assert!(!sibling(&db, "-wal").exists());
        let restored = Library::open(&db).unwrap();
        assert_eq!(restored.setting("theme").unwrap().as_deref(), Some("light"));
        let kept = Library::open(&applied.replaced.unwrap()).unwrap();
        assert_eq!(kept.setting("theme").unwrap().as_deref(), Some("gray"));
    }

    #[test]
    fn a_failed_restore_leaves_the_database_alone() {
        let t = setup();
        let b = t.back_up(10);
        t.set("theme", "dark");
        // In use by another copy of the app.
        stage_restore(&t.store, &b.id, &t.db, &t.go).unwrap();
        let open = Library::open(&t.db).unwrap();
        assert!(apply_pending(&t.db).is_err());
        assert_eq!(open.setting("theme").unwrap().as_deref(), Some("dark"));
        drop(open);
        assert!(pending(&t.db).is_none());
        // A damaged staged file.
        stage_restore(&t.store, &b.id, &t.db, &t.go).unwrap();
        fs::write(staged_path(&t.db), b"not a database").unwrap();
        assert!(apply_pending(&t.db).is_err());
        assert!(sibling(&t.db, ".restore-failed").exists());
        assert_eq!(t.setting("theme").as_deref(), Some("dark"));
        assert!(apply_pending(&t.db).unwrap().is_none());
    }

    #[test]
    fn a_damaged_database_can_still_be_restored_over() {
        let t = setup();
        let b = t.back_up(10);
        stage_restore(&t.store, &b.id, &t.db, &t.go).unwrap();
        fs::write(&t.db, vec![7u8; 8192]).unwrap();
        let applied = apply_pending(&t.db).unwrap().unwrap();
        assert_eq!(t.setting("theme").as_deref(), Some("light"));
        assert_eq!(
            fs::read(applied.replaced.unwrap()).unwrap(),
            vec![7u8; 8192]
        );
    }

    #[test]
    fn a_damaged_or_newer_backup_is_refused() {
        let t = setup();
        let b = t.back_up(10);
        let file = t.object(&b.id, Kind::Opencrate);
        let good = fs::read(&file).unwrap();
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        fs::write(&file, &bad).unwrap();
        assert!(matches!(
            stage_restore(&t.store, &b.id, &t.db, &t.go),
            Err(Error::BackupVerification(_))
        ));
        // From a newer schema, with a matching manifest.
        fs::write(&file, &good).unwrap();
        Connection::open(&file)
            .unwrap()
            .pragma_update(None, "user_version", 999)
            .unwrap();
        let mut manifest = t.manifest(&b.id);
        let reference = &mut manifest.parts[0].files[0];
        reference.size = fs::metadata(&file).unwrap().len();
        reference.sha256 = sha256(&file).unwrap();
        fs::rename(&file, file.with_file_name(&reference.sha256)).unwrap();
        fs::write(
            t.cloud(&manifest_path(&b.id)),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            stage_restore(&t.store, &b.id, &t.db, &t.go),
            Err(Error::SchemaTooNew { .. })
        ));
        assert!(pending(&t.db).is_none());
    }

    #[test]
    fn a_waiting_restore_can_be_cancelled() {
        let t = setup();
        let b = t.back_up(10);
        stage_restore(&t.store, &b.id, &t.db, &t.go).unwrap();
        cancel_pending(&t.db).unwrap();
        assert!(pending(&t.db).is_none());
        assert!(apply_pending(&t.db).unwrap().is_none());
    }
}
