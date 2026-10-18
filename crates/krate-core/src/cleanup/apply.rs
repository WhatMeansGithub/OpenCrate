//! Applying cleanup changes, and undoing them.
//!
//! A *change set* is one "Apply" press: the tag changes written into audio
//! files (each file backed up first, see `backup::files`) and the matching
//! update of Engine DJ's database (backed up via `backup`). Its record,
//! `changes.json`, is saved after every file, so even an interrupted run
//! can be undone for the files it did change.
//!
//! Layout: `<root>/<YYYYMMDD-HHMMSS>/{changes.json, 0.prefix, 0.suffix, ...}`

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Field, FieldChange, TrackFix};
use crate::audio::tags;
use crate::backup::files::{self, FileSnapshot, Mode};
use crate::backup::{self, Target, write_atomically};
use crate::convert::engine_dj::{self, MetadataUpdate};
use crate::util::{now_unix, utc_from_unix};
use crate::{Error, Result};

/// One file in a change set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub location: String,
    pub display: String,
    pub changes: Vec<FieldChange>,
    /// The backup taken before writing; `None` if backing up failed (then
    /// the file wasn't touched).
    pub snapshot: Option<FileSnapshot>,
    /// Why this file couldn't be changed, if it couldn't.
    pub error: Option<String>,
    pub new_size: Option<u64>,
}

impl Entry {
    pub fn applied(&self) -> bool {
        self.snapshot.is_some() && self.error.is_none()
    }
}

/// What happened in Engine DJ for a change set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineOutcome {
    pub library_dir: PathBuf,
    pub tracks_updated: usize,
    pub backup_dir: Option<PathBuf>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeSet {
    pub dir: PathBuf,
    pub created_at: i64,
    pub mode: Mode,
    /// Where the changes came from, e.g. "Health" or "Genre: Electro → Electronic".
    pub label: String,
    pub entries: Vec<Entry>,
    pub engine: Option<EngineOutcome>,
    pub undone_at: Option<i64>,
}

impl ChangeSet {
    fn save(&self) -> Result<()> {
        write_atomically(
            &self.dir.join("changes.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
    pub fn applied_count(&self) -> usize {
        self.entries.iter().filter(|e| e.applied()).count()
    }
}

/// Where Engine DJ lives, if it should be kept in step.
pub struct EngineTarget<'a> {
    pub library_dir: &'a Path,
    /// Where Engine library backups go.
    pub backups_root: &'a Path,
}

/// Write `fixes` into the audio files (backing each up first) and, if
/// given, into Engine DJ. `progress(done, total)` is called per file.
pub fn apply(
    fixes: &[TrackFix],
    label: &str,
    mode: Mode,
    root: &Path,
    engine: Option<EngineTarget<'_>>,
    mut progress: impl FnMut(usize, usize),
) -> Result<ChangeSet> {
    let created_at = now_unix();
    let (y, mo, d, h, mi, s) = utc_from_unix(created_at);
    let mut dir = root.join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"));
    let mut n = 1;
    while dir.exists() {
        n += 1;
        dir = root.join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{n}"));
    }
    fs::create_dir_all(&dir)?;
    let mut set = ChangeSet {
        dir: dir.clone(),
        created_at,
        mode,
        label: label.to_string(),
        entries: Vec::new(),
        engine: None,
        undone_at: None,
    };

    for (i, fix) in fixes.iter().enumerate() {
        let path = Path::new(&fix.location);
        let mut entry = Entry {
            location: fix.location.clone(),
            display: fix.display.clone(),
            changes: fix.changes.clone(),
            snapshot: None,
            error: None,
            new_size: None,
        };
        match files::snapshot(path, &dir, &i.to_string(), mode) {
            Err(e) => entry.error = Some(format!("couldn't back up the file: {e}")),
            Ok(snap) => {
                entry.snapshot = Some(snap);
                // Record the backup before touching the file, so an
                // interruption here can still be undone.
                set.entries.push(entry.clone());
                set.save()?;
                set.entries.pop();
                let fields: Vec<(Field, String)> = fix
                    .changes
                    .iter()
                    .map(|c| (c.field, c.after.clone()))
                    .collect();
                match tags::write_fields(path, &fields) {
                    Ok(()) => entry.new_size = fs::metadata(path).ok().map(|m| m.len()),
                    // The writer works on a copy, so on failure the file is unchanged.
                    Err(e) => entry.error = Some(e.to_string()),
                }
            }
        }
        set.entries.push(entry);
        set.save()?;
        progress(i + 1, fixes.len());
    }

    if let Some(engine) = engine {
        let updates: Vec<MetadataUpdate> = set
            .entries
            .iter()
            .filter(|e| e.applied())
            .map(|e| MetadataUpdate {
                location: e.location.clone(),
                fields: e
                    .changes
                    .iter()
                    .map(|c| (c.field, c.after.clone()))
                    .collect(),
                file_bytes: e.new_size,
            })
            .collect();
        set.engine = Some(update_engine(&engine, &updates, "before tidy"));
        set.save()?;
    }
    Ok(set)
}

fn update_engine(
    engine: &EngineTarget<'_>,
    updates: &[MetadataUpdate],
    reason: &str,
) -> EngineOutcome {
    let mut outcome = EngineOutcome {
        library_dir: engine.library_dir.to_path_buf(),
        tracks_updated: 0,
        backup_dir: None,
        error: None,
    };
    let locations: Vec<String> = updates.iter().map(|u| u.location.clone()).collect();
    let result = (|| -> Result<()> {
        // Only back up and write if Engine actually has some of these tracks.
        if engine_dj::count_tracks(engine.library_dir, &locations)? == 0 {
            return Ok(());
        }
        let target = Target::EngineDj {
            library_dir: engine.library_dir.to_path_buf(),
        };
        let proof = backup::create(&target, engine.backups_root, reason)?;
        outcome.backup_dir = Some(proof.dir().to_path_buf());
        outcome.tracks_updated =
            engine_dj::update_metadata(engine.library_dir, updates, &proof, engine.backups_root)?;
        Ok(())
    })();
    if let Err(e) = result {
        outcome.error = Some(e.to_string());
    }
    outcome
}

/// All change sets, newest first.
pub fn list(root: &Path) -> Result<Vec<ChangeSet>> {
    let mut out = Vec::new();
    let Ok(dirs) = fs::read_dir(root) else {
        return Ok(out);
    };
    for d in dirs.flatten() {
        if let Ok(bytes) = fs::read(d.path().join("changes.json"))
            && let Ok(mut set) = serde_json::from_slice::<ChangeSet>(&bytes)
        {
            set.dir = d.path();
            out.push(set);
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.created_at));
    Ok(out)
}

/// Result of [`undo`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Undone {
    pub files_restored: usize,
    /// Files that couldn't be restored, with the reason (e.g. the audio
    /// changed since).
    pub failed: Vec<(String, String)>,
    pub engine: Option<EngineOutcome>,
}

/// Restore every file in the change set byte-for-byte and put the old
/// values back into Engine DJ.
pub fn undo(set: &ChangeSet, engine: Option<EngineTarget<'_>>) -> Result<Undone> {
    if set.undone_at.is_some() {
        return Err(Error::Unsupported(
            "this change set was already undone".into(),
        ));
    }
    let mut result = Undone {
        files_restored: 0,
        failed: Vec::new(),
        engine: None,
    };
    let mut restored = Vec::new();
    for entry in &set.entries {
        // Includes entries whose write failed: restoring an unchanged file
        // is a harmless no-op, and covers interrupted runs.
        let Some(snap) = &entry.snapshot else {
            continue;
        };
        match files::restore(snap) {
            Ok(()) => {
                result.files_restored += 1;
                if entry.applied() {
                    restored.push(entry);
                }
            }
            Err(e) => result.failed.push((entry.display.clone(), e.to_string())),
        }
    }
    if let (Some(engine), Some(_)) = (engine, set.engine.as_ref().filter(|e| e.tracks_updated > 0))
    {
        let updates: Vec<MetadataUpdate> = restored
            .iter()
            .map(|e| MetadataUpdate {
                location: e.location.clone(),
                fields: e
                    .changes
                    .iter()
                    .map(|c| (c.field, c.before.clone()))
                    .collect(),
                file_bytes: e.snapshot.as_ref().map(|s| s.original_size),
            })
            .collect();
        result.engine = Some(update_engine(&engine, &updates, "before undoing tidy"));
    }
    let mut marked = set.clone();
    marked.undone_at = Some(now_unix());
    marked.save()?;
    Ok(result)
}
