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

use std::collections::HashMap;

use super::{Field, FieldChange, TrackFix, set_field};
use crate::audio::tags;
use crate::backup::files::{self, FileSnapshot, Mode};
use crate::backup::{self, Target, write_atomically};
use crate::convert::engine_dj::{self, MetadataUpdate};
use crate::convert::rekordbox_db;
use crate::model::ParsedLibrary;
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

/// What happened in a DJ app's database (Engine DJ or Rekordbox) for a
/// change set. `library_dir` is the Engine Library folder, or Rekordbox's
/// `master.db`.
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
    /// Rekordbox's database, if OpenCrate wrote the changes into it too.
    #[serde(default)]
    pub rekordbox: Option<EngineOutcome>,
    pub undone_at: Option<i64>,
    /// The user stopped the run before every file was done.
    #[serde(default)]
    pub stopped: bool,
    /// Changes left out because the library changed since the preview.
    #[serde(default)]
    pub stale: Vec<StaleChange>,
    /// The change set was made on OpenCrate's own library, so OpenCrate's own
    /// rows were updated too and an undo has to put their old values back.
    #[serde(default)]
    pub own_library: bool,
}

/// A previewed change that wasn't written: the library shows a different
/// value now than when the preview was made (e.g. edited in Rekordbox
/// meanwhile), so writing it could overwrite that newer edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StaleChange {
    pub display: String,
    pub field: Field,
    /// The value the preview was made from.
    pub previewed: String,
    /// What the library shows now.
    pub now: String,
}

/// Keep only the changes whose `before` value the library still shows.
/// `library` is the library as Tidy sees it now (re-read if it changed
/// since the preview). Tracks the library no longer has are kept: their
/// files can still be fixed, and the DJ app writers skip them.
pub fn still_current(
    fixes: Vec<TrackFix>,
    library: &ParsedLibrary,
) -> (Vec<TrackFix>, Vec<StaleChange>) {
    let by_location: HashMap<&str, &crate::model::Track> = library
        .tracks
        .iter()
        .map(|(_, t)| (t.location.as_str(), t))
        .collect();
    let mut stale = Vec::new();
    let fixes = fixes
        .into_iter()
        .filter_map(|mut fix| {
            if let Some(track) = by_location.get(fix.location.as_str()) {
                fix.changes.retain(|c| {
                    let now = c.field.get(track);
                    let current = now == c.before;
                    if !current {
                        stale.push(StaleChange {
                            display: fix.display.clone(),
                            field: c.field,
                            previewed: c.before.clone(),
                            now: now.to_string(),
                        });
                    }
                    current
                });
            }
            (!fix.changes.is_empty()).then_some(fix)
        })
        .collect();
    (fixes, stale)
}

impl ChangeSet {
    fn save(&self) -> Result<()> {
        write_atomically(
            &self.dir.join("changes.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
    /// Remember that OpenCrate's own rows were changed too (see `own_library`).
    pub fn mark_own_library(&mut self) -> Result<()> {
        self.own_library = true;
        self.save()
    }
    /// Record the changes left out as stale (see [`still_current`]).
    pub fn note_stale(&mut self, stale: Vec<StaleChange>) -> Result<()> {
        self.stale = stale;
        self.save()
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

/// Rekordbox's `master.db`, if changes should be written into it too.
pub struct RekordboxTarget<'a> {
    pub db_path: &'a Path,
    /// Where library backups go.
    pub backups_root: &'a Path,
}

/// The DJ app databases to keep in step with the files.
#[derive(Default)]
pub struct Targets<'a> {
    pub engine: Option<EngineTarget<'a>>,
    pub rekordbox: Option<RekordboxTarget<'a>>,
}

/// Write `fixes` into the audio files (backing each up first) and, if
/// given, into Engine DJ and Rekordbox. `progress(done, total)` is called per file;
/// `should_stop()` is asked before each file, and when it says yes the run
/// ends there (files already changed stay changed, and Engine is still
/// updated for them so the two stay in step).
pub fn apply(
    fixes: &[TrackFix],
    label: &str,
    mode: Mode,
    root: &Path,
    targets: Targets<'_>,
    mut progress: impl FnMut(usize, usize),
    should_stop: impl Fn() -> bool,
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
        rekordbox: None,
        undone_at: None,
        stopped: false,
        stale: Vec::new(),
        own_library: false,
    };

    for (i, fix) in fixes.iter().enumerate() {
        if should_stop() {
            set.stopped = true;
            set.save()?;
            break;
        }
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
    if let Some(engine) = &targets.engine {
        set.engine = Some(update_engine(engine, &updates, "before tidy"));
        set.save()?;
    }
    if let Some(rekordbox) = &targets.rekordbox {
        set.rekordbox = Some(update_rekordbox(rekordbox, &updates, "before tidy"));
        set.save()?;
    }
    Ok(set)
}

fn update_rekordbox(
    target: &RekordboxTarget<'_>,
    updates: &[MetadataUpdate],
    reason: &str,
) -> EngineOutcome {
    let mut outcome = EngineOutcome {
        library_dir: target.db_path.to_path_buf(),
        tracks_updated: 0,
        backup_dir: None,
        error: None,
    };
    let locations: Vec<String> = updates.iter().map(|u| u.location.clone()).collect();
    let result = (|| -> Result<()> {
        if updates.is_empty() || rekordbox_db::count_tracks(target.db_path, &locations)? == 0 {
            return Ok(());
        }
        let library = Target::RekordboxDb {
            db_path: target.db_path.to_path_buf(),
        };
        let proof = backup::create(&library, target.backups_root, reason)?;
        outcome.backup_dir = Some(proof.dir().to_path_buf());
        outcome.tracks_updated =
            rekordbox_db::update_metadata(target.db_path, updates, &proof, target.backups_root)?;
        Ok(())
    })();
    if let Err(e) = result {
        outcome.error = Some(e.to_string());
    }
    outcome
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
    pub rekordbox: Option<EngineOutcome>,
}

/// Restore every file in the change set byte-for-byte and put the old
/// values back into Engine DJ.
pub fn undo(set: &ChangeSet, targets: Targets<'_>) -> Result<Undone> {
    if set.undone_at.is_some() {
        return Err(Error::Unsupported(
            "this change set was already undone".into(),
        ));
    }
    let mut result = Undone {
        files_restored: 0,
        failed: Vec::new(),
        engine: None,
        rekordbox: None,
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
    let touched = |o: &Option<EngineOutcome>| o.as_ref().is_some_and(|o| o.tracks_updated > 0);
    if let Some(engine) = &targets.engine
        && touched(&set.engine)
    {
        result.engine = Some(update_engine(engine, &updates, "before undoing tidy"));
    }
    if let Some(rekordbox) = &targets.rekordbox
        && touched(&set.rekordbox)
    {
        result.rekordbox = Some(update_rekordbox(rekordbox, &updates, "before undoing tidy"));
    }
    let mut marked = set.clone();
    marked.undone_at = Some(now_unix());
    marked.save()?;
    Ok(result)
}

/// A track whose file holds tag changes OpenCrate wrote that the library
/// doesn't show yet - typically Rekordbox, until "Reload Tag".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingTrack {
    pub location: String,
    pub display: String,
    /// What the library still shows (`before`) and what the file now has (`after`).
    pub changes: Vec<FieldChange>,
    /// Playlists the track is in ("Folder › Playlist"), to help find it.
    #[serde(default)]
    pub playlists: Vec<String>,
}

/// Tag changes from `root`'s change sets that `library` hasn't caught up
/// with. A change counts while it isn't undone, the file still has the
/// size OpenCrate left it at (i.e. nothing rewrote it since), and the library
/// still shows the value from before the change. If the library shows
/// something else entirely, it was edited there since and wins.
pub fn pending(root: &Path, library: &ParsedLibrary) -> Result<Vec<PendingTrack>> {
    let mut sets = list(root)?;
    sets.retain(|s| s.undone_at.is_none());
    sets.reverse(); // oldest first, so later changes build on earlier ones

    // (location, field) -> (value before the first change, latest value).
    let mut written: HashMap<(String, Field), (String, String)> = HashMap::new();
    let mut displays: HashMap<String, String> = HashMap::new();
    for entry in sets.iter().flat_map(|s| &s.entries).filter(|e| e.applied()) {
        let size = fs::metadata(&entry.location).ok().map(|m| m.len());
        let still_ours = size.is_some() && size == entry.new_size;
        for c in &entry.changes {
            let key = (entry.location.clone(), c.field);
            if !still_ours {
                written.remove(&key);
                continue;
            }
            match written.get_mut(&key) {
                // This change continued from the previous one.
                Some((_, latest)) if *latest == c.before => *latest = c.after.clone(),
                _ => {
                    written.insert(key, (c.before.clone(), c.after.clone()));
                }
            }
        }
        displays.insert(entry.location.clone(), entry.display.clone());
    }
    if written.is_empty() {
        return Ok(Vec::new());
    }

    let playlists = library.playlist_paths();
    let mut out = Vec::new();
    for (index, (_, track)) in library.tracks.iter().enumerate() {
        let changes: Vec<FieldChange> = Field::ALL
            .iter()
            .filter_map(|&field| {
                let (before, after) = written.get(&(track.location.clone(), field))?;
                let shown = field.get(track);
                (shown == before.as_str() && shown != after.as_str()).then(|| FieldChange {
                    field,
                    before: before.clone(),
                    after: after.clone(),
                    by: Vec::new(),
                    file_before: None,
                })
            })
            .collect();
        if !changes.is_empty() {
            out.push(PendingTrack {
                location: track.location.clone(),
                display: displays.get(&track.location).cloned().unwrap_or_default(),
                changes,
                playlists: playlists.get(&index).cloned().unwrap_or_default(),
            });
        }
    }
    Ok(out)
}

/// `library` as its files now are: with the `pending` changes applied.
pub fn overlay(library: &ParsedLibrary, pending: &[PendingTrack]) -> ParsedLibrary {
    let by_location: HashMap<&str, &PendingTrack> =
        pending.iter().map(|p| (p.location.as_str(), p)).collect();
    let mut out = library.clone();
    for (_, track) in &mut out.tracks {
        if let Some(p) = by_location.get(track.location.as_str()) {
            for c in &p.changes {
                set_field(track, c.field, c.after.clone());
            }
        }
    }
    out
}

/// Write an M3U8 playlist of `locations` to `dest`. Rekordbox can import it
/// (File › Import › Import Playlist), giving one playlist to select all
/// tracks in and run "Reload Tag" on.
pub fn write_m3u8(dest: &Path, name: &str, locations: &[String]) -> Result<()> {
    let mut text = format!("#EXTM3U\n#PLAYLIST:{name}\n");
    for location in locations {
        text.push_str(location);
        text.push('\n');
    }
    write_atomically(dest, text.as_bytes())
}

/// Write the `pending` changes (in files, not yet in Rekordbox) into
/// Rekordbox's database, after a backup. Each change set they came from
/// then records Rekordbox as updated, so undoing it puts the old values
/// back in Rekordbox too.
pub fn push_pending_to_rekordbox(
    root: &Path,
    pending: &[PendingTrack],
    target: &RekordboxTarget<'_>,
) -> Result<EngineOutcome> {
    let updates: Vec<MetadataUpdate> = pending
        .iter()
        .map(|p| MetadataUpdate {
            location: p.location.clone(),
            fields: p
                .changes
                .iter()
                .map(|c| (c.field, c.after.clone()))
                .collect(),
            file_bytes: None,
        })
        .collect();
    let outcome = update_rekordbox(target, &updates, "before writing tidy changes");
    if outcome.error.is_some() || outcome.tracks_updated == 0 {
        return Ok(outcome);
    }
    let pushed: std::collections::HashSet<&str> =
        pending.iter().map(|p| p.location.as_str()).collect();
    for mut set in list(root)? {
        if set.undone_at.is_some() || set.rekordbox.as_ref().is_some_and(|r| r.tracks_updated > 0) {
            continue;
        }
        let n = set
            .entries
            .iter()
            .filter(|e| e.applied() && pushed.contains(e.location.as_str()))
            .count();
        if n > 0 {
            set.rekordbox = Some(EngineOutcome {
                library_dir: target.db_path.to_path_buf(),
                tracks_updated: n,
                backup_dir: outcome.backup_dir.clone(),
                error: None,
            });
            set.save()?;
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Track;

    fn change(field: Field, before: &str, after: &str) -> FieldChange {
        FieldChange {
            field,
            before: before.into(),
            after: after.into(),
            by: Vec::new(),
            file_before: None,
        }
    }

    #[test]
    fn changes_edited_since_the_preview_are_left_out() {
        let track = Track {
            location: "/m/a.mp3".into(),
            title: "Renamed in Rekordbox".into(),
            artist: "DJ X".into(),
            ..Track::default()
        };
        let library = ParsedLibrary {
            tracks: vec![("1".into(), track)],
            playlists: Vec::new(),
        };
        let fixes = vec![
            TrackFix {
                location: "/m/a.mp3".into(),
                display: "DJ X - old title".into(),
                changes: vec![
                    change(Field::Title, "OLD TITLE", "Old Title"),
                    change(Field::Artist, "DJ X", "DJ X."),
                ],
            },
            TrackFix {
                location: "/m/gone.mp3".into(),
                display: "gone".into(),
                changes: vec![change(Field::Title, "a", "A")],
            },
        ];
        let (kept, stale) = still_current(fixes, &library);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].changes.len(), 1);
        assert_eq!(kept[0].changes[0].field, Field::Artist);
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].now, "Renamed in Rekordbox");
        assert_eq!(stale[0].previewed, "OLD TITLE");
    }
}
