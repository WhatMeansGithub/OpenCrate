//! Backups of DJ app libraries, taken automatically before any write.
//!
//! [`create`] copies a library's database files into a timestamped folder,
//! verifies every copy byte-for-byte against the source (and SQLite files
//! with `PRAGMA integrity_check`), and writes a `manifest.json`. Only then
//! does it return a [`BackupProof`]. Writers in `convert` take a
//! `&BackupProof` argument, and because its fields are private to this
//! module, the only way to get one is to actually make a backup - skipping
//! the backup is a compile error.
//!
//! Layout: `<backups root>/<target id>/<YYYYMMDD-HHMMSS>/{files..., manifest.json}`

pub mod files;

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::util::{now_unix, utc_from_unix};
use crate::{Error, Result};

/// A DJ library that can be backed up and written to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// An `Engine Library` folder (local or on a USB drive).
    EngineDj { library_dir: PathBuf },
    /// A Rekordbox 6/7 `master.db`.
    RekordboxDb { db_path: PathBuf },
    /// Traktor's `collection.nml`.
    TraktorNml { nml_path: PathBuf },
}

impl Target {
    /// The files that make up the library's database, relative to
    /// [`Target::root`]. Includes SQLite side files (`-wal`, `-journal`)
    /// when they have content; empty ones hold nothing to replay, so they
    /// aren't part of the library's state.
    fn files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        match self {
            Target::EngineDj { library_dir } => {
                let dir = library_dir.join("Database2");
                for entry in fs::read_dir(&dir)? {
                    let name = entry?.file_name();
                    let name = name.to_string_lossy();
                    if name.ends_with(".db")
                        || name.ends_with(".db-wal")
                        || name.ends_with(".db-journal")
                    {
                        files.push(PathBuf::from("Database2").join(&*name));
                    }
                }
            }
            Target::RekordboxDb { db_path } => {
                let name = db_path
                    .file_name()
                    .ok_or_else(|| Error::NotFound(db_path.clone()))?
                    .to_string_lossy()
                    .into_owned();
                // Rekordbox keeps its playlist tree in this file too (and
                // rewrites it when playlists change), so it's backed up with
                // the database.
                for candidate in [
                    name.clone(),
                    format!("{name}-wal"),
                    "masterPlaylists6.xml".to_string(),
                ] {
                    if self.root().join(&candidate).is_file() {
                        files.push(PathBuf::from(candidate));
                    }
                }
            }
            Target::TraktorNml { nml_path } => {
                // The collection is the whole library (tracks, playlists).
                if nml_path.is_file()
                    && let Some(name) = nml_path.file_name()
                {
                    files.push(PathBuf::from(name));
                }
            }
        }
        let root = self.root();
        files.retain(|rel| {
            let name = rel.to_string_lossy();
            let side_file = name.ends_with("-wal") || name.ends_with("-journal");
            !side_file || fs::metadata(root.join(rel)).is_ok_and(|m| m.len() > 0)
        });
        files.sort();
        if files.is_empty() {
            return Err(Error::NotFound(self.root()));
        }
        Ok(files)
    }

    /// The folder the backed-up files are relative to.
    fn root(&self) -> PathBuf {
        match self {
            Target::EngineDj { library_dir } => library_dir.clone(),
            Target::RekordboxDb { db_path } => {
                db_path.parent().map(Path::to_path_buf).unwrap_or_default()
            }
            Target::TraktorNml { nml_path } => {
                nml_path.parent().map(Path::to_path_buf).unwrap_or_default()
            }
        }
    }

    /// A stable, filesystem-safe folder name for this target's backups,
    /// e.g. `engine_dj-Engine Library-3f2a9c1e`.
    pub fn id(&self) -> String {
        let (kind, path) = match self {
            Target::EngineDj { library_dir } => ("engine_dj", library_dir),
            Target::RekordboxDb { db_path } => ("rekordbox_db", db_path),
            Target::TraktorNml { nml_path } => ("traktor_nml", nml_path),
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let hash = Sha256::digest(path.to_string_lossy().as_bytes());
        format!(
            "{kind}-{safe}-{:02x}{:02x}{:02x}{:02x}",
            hash[0], hash[1], hash[2], hash[3]
        )
    }
}

/// Analysis files (Rekordbox ANLZ) backed up together with a database
/// backup, as a JSON list of [`files::FileSnapshot`]s in the backup folder.
/// [`restore`] puts them back too.
pub const ANLZ_LIST: &str = "anlz.json";

/// One backed-up file, as recorded in the manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackupFile {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
}

/// `manifest.json`: what was backed up, from where, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub target: Target,
    pub created_at: i64,
    pub reason: String,
    pub krate_version: String,
    pub files: Vec<BackupFile>,
}

/// A backup on disk.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackupInfo {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// What the operation that followed this backup did (e.g. the sync's
    /// summary), if it recorded it. See [`attach_details`].
    pub details: Option<serde_json::Value>,
}

/// Record what the operation after a backup changed, for the backup manager.
pub fn attach_details(proof: &BackupProof, details: &impl Serialize) -> Result<()> {
    write_atomically(
        &proof.dir.join("details.json"),
        &serde_json::to_vec_pretty(details)?,
    )
}

/// Evidence that a verified backup of `target` exists. Can only be created
/// by [`create`]; see the module docs.
#[derive(Debug)]
pub struct BackupProof {
    target: Target,
    dir: PathBuf,
    reused: bool,
}

impl BackupProof {
    pub fn target(&self) -> &Target {
        &self.target
    }
    pub fn dir(&self) -> &Path {
        &self.dir
    }
    /// True if an existing backup already held exactly the current state,
    /// so no new backup was written.
    pub fn reused(&self) -> bool {
        self.reused
    }
    /// Writers call this to make sure the proof is for the library they're
    /// about to change, not some other one.
    pub fn covers(&self, target: &Target) -> Result<()> {
        if &self.target == target {
            Ok(())
        } else {
            Err(Error::BackupMismatch)
        }
    }
}

/// Back up `target` into `backups_root`, verify it, and return the proof.
/// If an intact existing backup already holds exactly the library's current
/// files (same checksums), that backup is returned instead of writing a
/// duplicate. On any failure the partial backup folder is removed.
pub fn create(target: &Target, backups_root: &Path, reason: &str) -> Result<BackupProof> {
    let files = target.files()?;
    if let Some(existing) = find_identical(target, &files, backups_root)? {
        return Ok(BackupProof {
            target: target.clone(),
            dir: existing,
            reused: true,
        });
    }
    let created_at = now_unix();
    let (y, mo, d, h, mi, s) = utc_from_unix(created_at);
    let target_dir = backups_root.join(target.id());
    let mut dir = target_dir.join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"));
    // Two backups within the same second get a suffix instead of clashing.
    let mut n = 1;
    while dir.exists() {
        n += 1;
        dir = target_dir.join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{n}"));
    }
    fs::create_dir_all(&dir)?;

    match copy_and_verify(target, &files, &dir) {
        Ok(recorded) => {
            let manifest = Manifest {
                target: target.clone(),
                created_at,
                reason: reason.to_string(),
                krate_version: crate::VERSION.to_string(),
                files: recorded,
            };
            write_atomically(
                &dir.join("manifest.json"),
                &serde_json::to_vec_pretty(&manifest)?,
            )?;
            log::info!("backup ({reason}) of {}: {}", target.id(), dir.display());
            Ok(BackupProof {
                target: target.clone(),
                dir,
                reused: false,
            })
        }
        Err(e) => {
            // Best effort; the original error is what matters.
            let _ = fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

fn copy_and_verify(target: &Target, files: &[PathBuf], dir: &Path) -> Result<Vec<BackupFile>> {
    let root = target.root();
    let mut recorded = Vec::with_capacity(files.len());
    for rel in files {
        let source = root.join(rel);
        let dest = dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = fs::read(&source)?;
        write_atomically(&dest, &bytes)?;

        // Verify: the copy must equal what we read, and the source must not
        // have changed underneath us (e.g. the DJ app writing mid-backup).
        let source_hash = hex_sha256(&bytes);
        let copy_hash = hash_file(&dest)?;
        let source_again = hash_file(&source)?;
        if copy_hash != source_hash || source_again != source_hash {
            return Err(Error::BackupVerification(format!(
                "{} changed or was copied incorrectly",
                rel.display()
            )));
        }
        if rel.extension().is_some_and(|e| e == "db") {
            check_sqlite_integrity(&dest)?;
        }
        recorded.push(BackupFile {
            path: rel.clone(),
            size: bytes.len() as u64,
            sha256: source_hash,
        });
    }
    Ok(recorded)
}

/// A library's state files with their checksums, sorted by path.
pub type State = Vec<(PathBuf, String)>;

/// Checksums of a library's current state files, for comparing with backups.
pub fn current_state(target: &Target) -> Result<State> {
    let root = target.root();
    let mut state = Vec::new();
    for rel in target.files()? {
        let hash = hash_file(&root.join(&rel))?;
        state.push((rel, hash));
    }
    state.sort();
    Ok(state)
}

/// True if `backup` holds exactly `state` (from [`current_state`]).
pub fn holds_state(backup: &BackupInfo, state: &[(PathBuf, String)]) -> bool {
    state_files(backup) == state
}

/// A backup's state files with checksums, sorted. Older backups recorded
/// empty side files; they aren't state (see `Target::files`), so they're
/// left out.
fn state_files(b: &BackupInfo) -> Vec<(PathBuf, String)> {
    let mut v: Vec<(PathBuf, String)> = b
        .manifest
        .files
        .iter()
        .filter(|f| {
            let name = f.path.to_string_lossy();
            f.size > 0 || !(name.ends_with("-wal") || name.ends_with("-journal"))
        })
        .map(|f| (f.path.clone(), f.sha256.clone()))
        .collect();
    v.sort();
    v
}

/// The newest backup of `target` whose files exactly match the library's
/// current `files`, after checking that backup's own files are intact.
fn find_identical(
    target: &Target,
    files: &[PathBuf],
    backups_root: &Path,
) -> Result<Option<PathBuf>> {
    let candidates: Vec<BackupInfo> = list(backups_root)?
        .into_iter()
        .filter(|b| &b.manifest.target == target && state_files(b).len() == files.len())
        .collect();
    if candidates.is_empty() {
        return Ok(None);
    }
    let root = target.root();
    let mut current = Vec::with_capacity(files.len());
    for rel in files {
        current.push((rel.clone(), hash_file(&root.join(rel))?));
    }
    current.sort();
    for b in candidates {
        if state_files(&b) != current {
            continue;
        }
        let intact = b
            .manifest
            .files
            .iter()
            .all(|f| hash_file(&b.dir.join(&f.path)).is_ok_and(|h| h == f.sha256));
        if intact {
            return Ok(Some(b.dir));
        }
    }
    Ok(None)
}

/// Write via a temp file in the same folder, fsync, then rename, so a crash
/// never leaves a half-written file under the final name.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    // A temporary file is private to the user; a file being replaced keeps
    // the permissions it had.
    if let Ok(meta) = fs::metadata(path) {
        tmp.as_file().set_permissions(meta.permissions())?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| Error::Io(e.error))?;
    Ok(())
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn hash_file(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Plain SQLite (Engine) can be checked directly. Rekordbox's database is
/// encrypted, so for it the byte-for-byte comparison is the check.
fn check_sqlite_integrity(path: &Path) -> Result<()> {
    let mut header = [0u8; 16];
    File::open(path)?.read_exact(&mut header).ok();
    if &header != b"SQLite format 3\0" {
        return Ok(());
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let result: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if result == "ok" {
        Ok(())
    } else {
        Err(Error::BackupVerification(format!(
            "{} failed integrity check: {result}",
            path.display()
        )))
    }
}

/// All backups under `backups_root`, newest first.
pub fn list(backups_root: &Path) -> Result<Vec<BackupInfo>> {
    let mut out = Vec::new();
    let Ok(targets) = fs::read_dir(backups_root) else {
        return Ok(out);
    };
    for target_dir in targets.flatten() {
        let Ok(backups) = fs::read_dir(target_dir.path()) else {
            continue;
        };
        for backup in backups.flatten() {
            let manifest_path = backup.path().join("manifest.json");
            // Folders without a readable manifest are incomplete; skip them.
            if let Ok(bytes) = fs::read(&manifest_path)
                && let Ok(manifest) = serde_json::from_slice::<Manifest>(&bytes)
            {
                let details = fs::read(backup.path().join("details.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok());
                out.push(BackupInfo {
                    dir: backup.path(),
                    manifest,
                    details,
                });
            }
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.manifest.created_at));
    Ok(out)
}

/// Delete all but the newest `keep` backups of `target`.
pub fn prune(target: &Target, backups_root: &Path, keep: usize) -> Result<usize> {
    let mut removed = 0;
    let backups: Vec<_> = list(backups_root)?
        .into_iter()
        .filter(|b| &b.manifest.target == target)
        .collect();
    for old in backups.into_iter().skip(keep) {
        fs::remove_dir_all(&old.dir)?;
        removed += 1;
    }
    Ok(removed)
}

/// Result of [`restore`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Restored {
    /// The backup holding the state from just before the restore.
    pub safety: BackupInfo,
    /// False if an existing backup already held that state.
    pub safety_is_new: bool,
}

/// Restore a backup over the live library. Makes sure the current state is
/// backed up first (reusing an identical existing backup), so a restore can
/// itself be undone. Every file is checked against the manifest before
/// anything is overwritten.
pub fn restore(backup: &BackupInfo, backups_root: &Path) -> Result<Restored> {
    let target = &backup.manifest.target;
    if holds_state(backup, &current_state(target)?) {
        return Err(Error::Unsupported(
            "this backup is identical to the current library; there's nothing to restore".into(),
        ));
    }
    for f in &backup.manifest.files {
        if hash_file(&backup.dir.join(&f.path))? != f.sha256 {
            return Err(Error::BackupVerification(format!(
                "backup file {} is damaged; not restoring",
                f.path.display()
            )));
        }
    }
    let safety = create(target, backups_root, "before restore")?;
    log::info!("restoring {} from {}", target.id(), backup.dir.display());
    let root = target.root();
    for f in &backup.manifest.files {
        let bytes = fs::read(backup.dir.join(&f.path))?;
        write_atomically(&root.join(&f.path), &bytes)?;
    }
    // Side files the backup didn't have would be replayed by SQLite onto
    // the restored database; move them into the safety backup's folder.
    let restored: std::collections::HashSet<_> =
        backup.manifest.files.iter().map(|f| &f.path).collect();
    for rel in target.files()? {
        let name = rel.to_string_lossy();
        if (name.ends_with("-wal") || name.ends_with("-journal")) && !restored.contains(&rel) {
            fs::rename(
                root.join(&rel),
                safety.dir.join(format!(
                    "{}.displaced",
                    rel.display().to_string().replace('/', "_")
                )),
            )?;
        }
    }
    // Analysis files saved with this backup: keep today's versions in the
    // safety backup (so this restore can be undone too), then put them back.
    if let Ok(bytes) = fs::read(backup.dir.join(ANLZ_LIST)) {
        let snaps: Vec<files::FileSnapshot> = serde_json::from_slice(&bytes)?;
        let mut now: Vec<files::FileSnapshot> = fs::read(safety.dir.join(ANLZ_LIST))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for (i, snap) in snaps.iter().enumerate() {
            if snap.original.is_file() && !now.iter().any(|s| s.original == snap.original) {
                let name = format!("restore-{i}-{}", now.len());
                now.push(files::snapshot(
                    &snap.original,
                    &safety.dir.join("anlz"),
                    &name,
                    files::Mode::Full,
                )?);
            }
        }
        if !now.is_empty() {
            write_atomically(
                &safety.dir.join(ANLZ_LIST),
                &serde_json::to_vec_pretty(&now)?,
            )?;
        }
        for snap in &snaps {
            files::restore(snap)?;
        }
    }
    let manifest_bytes = fs::read(safety.dir.join("manifest.json"))?;
    let details = fs::read(safety.dir.join("details.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    Ok(Restored {
        safety_is_new: !safety.reused,
        safety: BackupInfo {
            manifest: serde_json::from_slice(&manifest_bytes)?,
            dir: safety.dir,
            details,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake Engine Library with a real (tiny) SQLite database.
    fn engine_library(dir: &Path) -> Target {
        let db_dir = dir.join("Engine Library/Database2");
        fs::create_dir_all(&db_dir).unwrap();
        let conn = Connection::open(db_dir.join("m.db")).unwrap();
        conn.execute_batch("CREATE TABLE t (x); INSERT INTO t VALUES (1);")
            .unwrap();
        drop(conn);
        fs::write(db_dir.join("notes.txt"), "not a database").unwrap();
        // Engine leaves empty rollback journals around; they aren't state.
        fs::write(db_dir.join("m.db-journal"), "").unwrap();
        Target::EngineDj {
            library_dir: dir.join("Engine Library"),
        }
    }

    #[test]
    fn creates_verified_backup_with_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let target = engine_library(tmp.path());
        let root = tmp.path().join("backups");

        let proof = create(&target, &root, "test").unwrap();
        assert!(proof.covers(&target).is_ok());
        let copy = proof.dir().join("Database2/m.db");
        assert_eq!(
            fs::read(copy).unwrap(),
            fs::read(tmp.path().join("Engine Library/Database2/m.db")).unwrap()
        );
        assert!(
            !proof.dir().join("Database2/notes.txt").exists(),
            "only db files"
        );
        assert!(
            !proof.dir().join("Database2/m.db-journal").exists(),
            "empty journal skipped"
        );

        let all = list(&root).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].manifest.reason, "test");
        assert_eq!(all[0].manifest.files.len(), 1);
    }

    #[test]
    fn proof_does_not_cover_other_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let target = engine_library(tmp.path());
        let proof = create(&target, &tmp.path().join("b"), "test").unwrap();
        let other = Target::EngineDj {
            library_dir: PathBuf::from("/elsewhere"),
        };
        assert!(matches!(proof.covers(&other), Err(Error::BackupMismatch)));
    }

    #[test]
    fn restore_brings_back_old_state_and_is_undoable() {
        let tmp = tempfile::tempdir().unwrap();
        let target = engine_library(tmp.path());
        let root = tmp.path().join("backups");
        let db = tmp.path().join("Engine Library/Database2/m.db");

        create(&target, &root, "before change").unwrap();
        let original = fs::read(&db).unwrap();
        Connection::open(&db)
            .unwrap()
            .execute("INSERT INTO t VALUES (2)", [])
            .unwrap();
        let changed = fs::read(&db).unwrap();
        assert_ne!(original, changed);

        let backup = list(&root).unwrap().pop().unwrap();
        let restored = restore(&backup, &root).unwrap();
        assert!(restored.safety_is_new);
        assert_eq!(fs::read(&db).unwrap(), original);
        assert_eq!(
            fs::read(restored.safety.dir.join("Database2/m.db")).unwrap(),
            changed
        );

        // Undoing the restore: the current state equals the first backup,
        // so it's reused instead of writing a third one.
        let undo = restore(&restored.safety, &root).unwrap();
        assert!(!undo.safety_is_new);
        assert_eq!(undo.safety.dir, backup.dir);
        assert_eq!(fs::read(&db).unwrap(), changed);
        assert_eq!(list(&root).unwrap().len(), 2);
    }

    #[test]
    fn unchanged_library_reuses_existing_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let target = engine_library(tmp.path());
        let root = tmp.path().join("backups");
        let first = create(&target, &root, "a").unwrap();
        let second = create(&target, &root, "b").unwrap();
        assert!(!first.reused());
        assert!(second.reused());
        assert_eq!(first.dir(), second.dir());
        assert_eq!(list(&root).unwrap().len(), 1);

        // A damaged backup is never reused.
        fs::write(first.dir().join("Database2/m.db"), "garbage").unwrap();
        let third = create(&target, &root, "c").unwrap();
        assert!(!third.reused());
    }

    #[test]
    fn damaged_backup_is_not_restored() {
        let tmp = tempfile::tempdir().unwrap();
        let target = engine_library(tmp.path());
        let root = tmp.path().join("backups");
        let proof = create(&target, &root, "x").unwrap();
        // Change the library so the backup isn't the current state.
        Connection::open(tmp.path().join("Engine Library/Database2/m.db"))
            .unwrap()
            .execute("INSERT INTO t VALUES (2)", [])
            .unwrap();
        fs::write(proof.dir().join("Database2/m.db"), "garbage").unwrap();
        let backup = list(&root).unwrap().pop().unwrap();
        assert!(matches!(
            restore(&backup, &root),
            Err(Error::BackupVerification(_))
        ));
    }

    #[test]
    fn restoring_the_current_state_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let target = engine_library(tmp.path());
        let root = tmp.path().join("backups");
        create(&target, &root, "x").unwrap();
        let backup = list(&root).unwrap().pop().unwrap();
        assert!(holds_state(&backup, &current_state(&target).unwrap()));
        assert!(matches!(
            restore(&backup, &root),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn prune_keeps_newest() {
        let tmp = tempfile::tempdir().unwrap();
        let target = engine_library(tmp.path());
        let root = tmp.path().join("backups");
        let db = tmp.path().join("Engine Library/Database2/m.db");
        for i in 0..3 {
            // Change the library each time so every backup is distinct.
            Connection::open(&db)
                .unwrap()
                .execute("INSERT INTO t VALUES (?1)", [i])
                .unwrap();
            create(&target, &root, "x").unwrap();
        }
        assert_eq!(prune(&target, &root, 1).unwrap(), 2);
        assert_eq!(list(&root).unwrap().len(), 1);
    }
}
