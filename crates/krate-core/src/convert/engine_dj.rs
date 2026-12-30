//! Sync into an Engine DJ library (`Engine Library/Database2/m.db`).
//!
//! [`plan`] opens the database read-only and describes what a sync would
//! do. [`apply`] requires a [`BackupProof`] for the same library, refuses
//! while Engine DJ is running, re-computes the plan inside a write
//! transaction and aborts if it differs from what the user previewed, then
//! writes and runs `PRAGMA integrity_check`. If that check fails, the backup
//! is restored automatically.
//!
//! Engine rules this follows (all verified against a real Engine 5 library):
//! - Track paths are relative to the `Engine Library` folder, `/`-separated.
//! - A track insert triggers creation of its `PerformanceData` row.
//! - Playlist order is kept by triggers when inserting with `nextListId = 0`.
//! - Each playlist has one `nextEntityId` chain over all its entries,
//!   including entries owned by other databases; those are never touched.
//! - Parent playlists hold inherited entries (`membershipReference` = number
//!   of immediate child playlists whose subtree contains the track).
//! - A track can appear at most once per playlist.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};

use super::keys::engine_key_index;
use super::{
    CueSelection, GridChange, PlaylistChange, Skipped, SyncMode, SyncOptions, SyncSummary,
    TrackChange,
};
use crate::audio::mp3;
use crate::backup::{self, BackupProof, Target};
use crate::cleanup::Field;
use crate::model::{BeatMarker, Cue, Loop, ParsedLibrary, PlaylistNode, Rgb, Track};
use crate::parsers::engine_dj::blobs::{self, BeatData, GridMarker, HotCue, QuickCues, SavedLoop};
use crate::parsers::engine_dj::database_path;
use crate::util::now_unix;
use crate::{Error, Result};

/// Engine schema versions this writer has been verified against.
const SUPPORTED_SCHEMA: (i64, i64) = (3, 0);
/// Hot cue colour Rekordbox uses when a cue has none.
const DEFAULT_CUE_COLOR: Rgb = Rgb {
    r: 40,
    g: 226,
    b: 20,
};
/// Two cues closer than this are considered the same cue.
const DUPLICATE_CUE_MS: f64 = 5.0;

/// Describe what syncing `source` into the Engine library would change.
/// Read-only.
pub fn plan(
    source: &ParsedLibrary,
    library_dir: &Path,
    options: &SyncOptions,
) -> Result<SyncSummary> {
    let conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let state = TargetState::read(&conn, library_dir)?;
    let mut plan = compute(source, &state, library_dir, options)?;
    plan.summary.artwork_missing = without_artwork(&conn, &plan.in_scope)?;
    plan.waveform_gaps = waveform_gaps(&conn, library_dir, &state.uuid, &plan.in_scope)?;
    plan.summary.waveforms_missing = plan.waveform_gaps.len();
    Ok(plan.summary)
}

/// The source tracks (their files) an Engine sync would write a waveform
/// for: new tracks with a beatgrid, and existing ones without a waveform
/// (`waveform_gaps`). Those without `engine_overview` have to be decoded;
/// the caller can do that first, with progress. Read-only.
pub fn overviews_needed(
    source: &ParsedLibrary,
    library_dir: &Path,
    options: &SyncOptions,
) -> Result<Vec<String>> {
    let conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let state = TargetState::read(&conn, library_dir)?;
    let plan = compute(source, &state, library_dir, options)?;
    let mut out: Vec<String> = plan
        .new_tracks
        .iter()
        .filter(|nt| nt.performance.beat_data.is_some())
        .map(|nt| source.tracks[nt.source_index].1.location.clone())
        .collect();
    out.extend(
        waveform_gaps(&conn, library_dir, &state.uuid, &plan.in_scope)?
            .into_iter()
            .filter(|g| g.overview)
            .map(|g| g.location),
    );
    Ok(out)
}

/// How many of `tracks` have no artwork (none, or Engine's empty row)
/// while their file has a cover (only those files' tags are read).
fn without_artwork(conn: &Connection, tracks: &[(i64, String)]) -> Result<usize> {
    let mut stmt = conn.prepare(
        "SELECT t.albumArtId IS NULL OR a.id IS NULL OR a.albumArt IS NULL
           FROM Track t LEFT JOIN AlbumArt a ON a.id = t.albumArtId WHERE t.id = ?1",
    )?;
    let mut n = 0;
    for (id, location) in tracks {
        if stmt.query_row([id], |r| r.get::<_, bool>(0))?
            && crate::audio::artwork::embedded(Path::new(location)).is_some()
        {
            n += 1;
        }
    }
    Ok(n)
}

/// Apply a sync the user has previewed as `expected`.
pub fn apply(
    source: &ParsedLibrary,
    library_dir: &Path,
    options: &SyncOptions,
    expected: &SyncSummary,
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<SyncSummary> {
    proof.covers(&Target::EngineDj {
        library_dir: library_dir.to_path_buf(),
    })?;
    if is_engine_running() {
        return Err(Error::AppRunning("Engine DJ".into()));
    }
    let mut conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    // IMMEDIATE takes the write lock now; if Engine (or anything) holds the
    // database, this fails instead of waiting.
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let state = TargetState::read(&tx, library_dir)?;
    let mut plan = compute(source, &state, library_dir, options)?;
    plan.summary.artwork_missing = without_artwork(&tx, &plan.in_scope)?;
    plan.waveform_gaps = waveform_gaps(&tx, library_dir, &state.uuid, &plan.in_scope)?;
    plan.summary.waveforms_missing = plan.waveform_gaps.len();
    if &plan.summary != expected {
        return Err(Error::Unsupported(
            "the Engine library changed since the preview; please preview again".into(),
        ));
    }
    let new_ids = execute(&tx, &state, &plan, source, options)?;
    tx.commit()?;
    // Denon players draw their waveform from these files.
    let rgb_ids: Vec<i64> = new_ids
        .into_iter()
        .chain(plan.waveform_gaps.iter().filter(|g| g.rgb).map(|g| g.id))
        .collect();
    let written = write_rgb_files(&conn, library_dir, &state.uuid, &rgb_ids);
    if written > 0 {
        log::info!("Engine DJ: coloured waveform files written for {written} tracks");
    }

    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        // Put the library back exactly as it was before this sync.
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "integrity check failed after sync ({check}); the backup was restored"
        )));
    }
    Ok(plan.summary)
}

// ---------------------------------------------------------------------------
// Saving cues and beatgrids edited in OpenCrate
// ---------------------------------------------------------------------------

/// Cues and/or a beatgrid edited in OpenCrate for one audio file. Positions are
/// on OpenCrate's timeline (the decoded audio, as Rekordbox counts it); the MP3
/// offset to Engine's timeline is applied here. `None` = leave as is.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PerformanceEdit {
    pub location: String,
    pub cues: Option<Vec<crate::model::Cue>>,
    /// Saved loops edited in OpenCrate (None = not edited).
    pub loops: Option<Vec<crate::model::Loop>>,
    pub beatgrid: Option<Vec<BeatMarker>>,
}

/// What saving edits into Engine does (or did), per track.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct EditsSummary {
    pub tracks: Vec<EditedTrack>,
    /// Files that aren't in this Engine library (nothing written for them).
    pub not_in_library: Vec<String>,
    /// In the library but not analysed by Engine yet (no sample rate, so
    /// cues can't be placed): analyse them in Engine first.
    pub not_analysed: Vec<String>,
    /// Memory cues left out (Engine DJ has none; they stay in OpenCrate).
    pub memory_cues_skipped: usize,
    /// Tracks whose MP3 offset was estimated (see `audio::mp3`).
    pub mp3_offsets_estimated: usize,
    /// Rekordbox: files whose beatgrid edit isn't saved (grids go into
    /// Rekordbox's analysis files, a later step).
    #[serde(default)]
    pub grids_not_saved: Vec<String>,
    /// Rekordbox: cues whose colour isn't exactly one of Rekordbox's, so
    /// they get the nearest Rekordbox colour.
    #[serde(default)]
    pub colors_approximated: usize,
    /// Rekordbox: the library uses Cloud Library Sync.
    #[serde(default)]
    pub cloud_sync: bool,
    /// Engine: saved loops left out because all 8 loop slots were taken.
    #[serde(default)]
    pub loops_not_saved: usize,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EditedTrack {
    pub title: String,
    pub location: String,
    /// Hot cues in the DJ library before and after.
    pub hot_cues_before: usize,
    pub hot_cues_after: usize,
    pub beatgrid: GridChange,
    /// Memory cues before and after (Rekordbox; Engine has none).
    #[serde(default)]
    pub memory_cues_before: usize,
    #[serde(default)]
    pub memory_cues_after: usize,
    /// Hot loops replaced by a hot cue in the same slot (Rekordbox).
    #[serde(default)]
    pub loops_replaced: usize,
    /// Saved loops in the DJ library before and after (when OpenCrate's loops
    /// were edited; otherwise both 0).
    #[serde(default)]
    pub loops_before: usize,
    #[serde(default)]
    pub loops_after: usize,
}

/// The sync options that saving edits uses: OpenCrate's hot cues replace
/// Engine's exactly; memory cues aren't written (Engine has none).
fn edit_options() -> SyncOptions {
    SyncOptions {
        mode: SyncMode::Merge,
        cues: CueSelection::HotOnly,
        keep_duplicate_cues: true,
        overwrite_performance: true,
        lock_beatgrids: false,
        ..SyncOptions::default()
    }
}

fn compute_edits(
    state: &TargetState,
    edits: &[PerformanceEdit],
) -> (EditsSummary, Vec<(i64, Performance)>) {
    let options = edit_options();
    let mut summary = EditsSummary::default();
    let mut updates = Vec::new();
    for edit in edits {
        let Some(&ti) = state.by_path.get(&path_key(&edit.location)) else {
            summary.not_in_library.push(edit.location.clone());
            continue;
        };
        let existing = &state.tracks[ti];
        let Some(rate) = existing.sample_rate else {
            summary.not_analysed.push(edit.location.clone());
            continue;
        };
        let track = Track {
            location: edit.location.clone(),
            cues: edit.cues.clone().unwrap_or_default(),
            loops: edit.loops.clone().unwrap_or_default(),
            beatgrid: edit.beatgrid.clone().unwrap_or_default(),
            ..Track::default()
        };
        let mp3_offset = mp3_offset_samples(&track);
        let offset = mp3_offset.map(|o| o.0).unwrap_or(0.0);
        let mut perf = Performance::default();

        let old_cues = existing.quick_cues.clone().unwrap_or_default();
        let before = old_cues.hot_cues.len();
        let mut after = before;
        if let Some(cues) = &edit.cues {
            summary.memory_cues_skipped += cues.iter().filter(|c| c.slot.is_none()).count();
            let placed = place_cues(&[], &wanted_cues(&track, &options), rate, offset, true);
            after = placed.len();
            if placed != old_cues.hot_cues {
                let quick = QuickCues {
                    hot_cues: placed,
                    slot_count: old_cues.slot_count.max(8),
                    ..old_cues.clone()
                };
                perf.quick_cues = blobs::compress(&blobs::encode_quick_cues(&quick)).ok();
            }
        }

        // Saved loops: OpenCrate's replace Engine's (8 slots; a loop keeps its
        // slot when it has one, the rest fill free slots in time order).
        let (mut loops_before, mut loops_after) = (0, 0);
        if let Some(loops) = &edit.loops {
            let wanted = wanted_loops(
                &track,
                &SyncOptions {
                    cues: CueSelection::Both,
                    ..edit_options()
                },
            );
            let placed = place_loops(&[], &wanted, rate, offset, true);
            summary.loops_not_saved += loops.len().saturating_sub(placed.len());
            loops_before = existing.loops.len();
            loops_after = placed.len();
            if placed != existing.loops {
                perf.loops = Some(blobs::encode_loops(&placed));
            }
        }

        let mut grid = GridChange::Unchanged;
        if edit.beatgrid.as_ref().is_some_and(|g| !g.is_empty()) {
            let length_s = if existing.length_s > 0 {
                existing.length_s
            } else {
                length_seconds(&track)
            };
            if let Some(new) = beat_data_for(&track, rate, offset, length_s) {
                let had = existing
                    .beat
                    .as_ref()
                    .is_some_and(|b| !b.adjusted_grid.is_empty());
                let same = existing
                    .beat
                    .as_ref()
                    .is_some_and(|b| b.adjusted_grid == new.adjusted_grid);
                if !same {
                    grid = if had {
                        GridChange::Replaced
                    } else {
                        GridChange::Added
                    };
                    perf.beat_data = blobs::compress(&blobs::encode_beat_data(&new)).ok();
                }
            }
        }

        if perf.quick_cues.is_some() || perf.loops.is_some() || perf.beat_data.is_some() {
            summary.mp3_offsets_estimated += usize::from(mp3_offset.is_some_and(|o| o.1));
            summary.tracks.push(EditedTrack {
                title: existing.title.clone(),
                location: edit.location.clone(),
                hot_cues_before: before,
                hot_cues_after: after,
                beatgrid: grid,
                memory_cues_before: 0,
                memory_cues_after: 0,
                loops_replaced: 0,
                loops_before,
                loops_after,
            });
            updates.push((existing.id, perf));
        }
    }
    (summary, updates)
}

/// Preview saving OpenCrate's cue and grid edits into an Engine library.
/// Read-only.
pub fn plan_edits(library_dir: &Path, edits: &[PerformanceEdit]) -> Result<EditsSummary> {
    let conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let state = TargetState::read(&conn, library_dir)?;
    Ok(compute_edits(&state, edits).0)
}

/// Save the edits of the `selected` files (locations), after the user
/// previewed all of `edits` as `expected`. Same safety as [`apply`]: backup
/// proof, Engine closed, one transaction, re-check against the preview,
/// integrity check with automatic restore. Only `quickCues`, `loops` and
/// `beatData` of existing tracks change. Returns the summary of what was written.
pub fn apply_edits(
    library_dir: &Path,
    edits: &[PerformanceEdit],
    selected: &[String],
    expected: &EditsSummary,
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<EditsSummary> {
    proof.covers(&Target::EngineDj {
        library_dir: library_dir.to_path_buf(),
    })?;
    if is_engine_running() {
        return Err(Error::AppRunning("Engine DJ".into()));
    }
    let mut conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let state = TargetState::read(&tx, library_dir)?;
    let (summary, updates) = compute_edits(&state, edits);
    if &summary != expected {
        return Err(Error::Unsupported(
            "the Engine library changed since the preview; please preview again".into(),
        ));
    }
    // `updates` lines up with `summary.tracks`, one per changed track.
    let selected: std::collections::HashSet<&str> = selected.iter().map(String::as_str).collect();
    let mut written = EditsSummary {
        mp3_offsets_estimated: 0,
        memory_cues_skipped: 0,
        ..summary
    };
    let mut kept = Vec::new();
    for (t, (id, perf)) in std::mem::take(&mut written.tracks)
        .into_iter()
        .zip(&updates)
    {
        if selected.contains(t.location.as_str()) {
            write_performance(&tx, *id, perf)?;
            kept.push(t);
        }
    }
    written.tracks = kept;
    tx.commit()?;
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "integrity check failed after saving edits ({check}); the backup was restored"
        )));
    }
    Ok(written)
}

/// New metadata for one track, matched to Engine by its file location.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MetadataUpdate {
    pub location: String,
    pub fields: Vec<(Field, String)>,
    /// The file's new size, if it changed (tag edits change it).
    pub file_bytes: Option<u64>,
}

/// Apply playlist edits made in OpenCrate (by path, see
/// [`crate::convert::PathEdit`]) to an Engine library. Engine has no
/// separate folders: a folder is a playlist with playlists in it. Same
/// safety as [`apply`]: backup proof, Engine closed, one transaction,
/// integrity check with automatic restore. Returns the songs that couldn't be
/// added to a playlist because Engine's library doesn't have them.
pub fn apply_path_edits(
    library_dir: &Path,
    edits: &[crate::convert::PathEdit],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<Vec<String>> {
    use crate::convert::{PathEdit as P, split_path};
    proof.covers(&Target::EngineDj {
        library_dir: library_dir.to_path_buf(),
    })?;
    if is_engine_running() {
        return Err(Error::AppRunning("Engine DJ".into()));
    }
    let mut conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let state = TargetState::read(&tx, library_dir)?;
    let now = now_unix();
    // Saved playlists by path.
    let mut by_path = engine_paths(&tx)?;
    let find = |by_path: &HashMap<String, i64>, path: &str| -> Result<i64> {
        by_path
            .get(path)
            .copied()
            .ok_or_else(|| Error::Unsupported(format!("Engine DJ has no playlist \"{path}\"")))
    };
    let mut missing: Vec<String> = Vec::new();
    for e in edits {
        match e {
            P::Create { path, .. } => {
                let (parent, name) = split_path(path);
                let parent_id = if parent.is_empty() {
                    0
                } else {
                    find(&by_path, parent)?
                };
                tx.execute(
                    "INSERT INTO Playlist (title, parentListId, isPersisted, nextListId, lastEditTime, isExplicitlyExported)
                     VALUES (?1, ?2, 1, 0, ?3, 0)",
                    params![name, parent_id, now],
                )?;
                by_path.insert(path.clone(), tx.last_insert_rowid());
            }
            P::Rename { path, name } => {
                let id = find(&by_path, path)?;
                tx.execute(
                    "UPDATE Playlist SET title = ?1, lastEditTime = ?2 WHERE id = ?3",
                    params![name, now, id],
                )?;
            }
            P::Delete { path } => {
                let id = find(&by_path, path)?;
                delete_list_tree(&tx, &state, id)?;
                by_path.retain(|p, _| p != path && !p.starts_with(&format!("{path} / ")));
            }
            P::Move {
                path,
                parent,
                after,
            } => {
                let id = find(&by_path, path)?;
                let to = if parent.is_empty() {
                    0
                } else {
                    find(&by_path, parent)?
                };
                // Not into itself or one of its own folders.
                let mut up = to;
                while up != 0 {
                    if up == id {
                        return Err(Error::Unsupported("a folder can't go inside itself".into()));
                    }
                    up = tx.query_row(
                        "SELECT IFNULL(parentListId, 0) FROM Playlist WHERE id = ?1",
                        [up],
                        |r| r.get(0),
                    )?;
                }
                let after_id = match after {
                    Some(a) => Some(find(&by_path, a)?),
                    None => None,
                };
                move_list(&tx, id, to, after_id, now).map_err(|e| match e {
                    Error::Sqlite(rusqlite::Error::SqliteFailure(f, _))
                        if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                    {
                        Error::Unsupported(
                            "that folder already has a playlist with this name".into(),
                        )
                    }
                    other => other,
                })?;
                by_path = engine_paths(&tx)?;
            }
            P::MoveTracks {
                path,
                locations,
                before,
            } => {
                let id = find(&by_path, path)?;
                let mut current: Vec<i64> = chain_order(&read_entities(&tx, &state.uuid, id)?)
                    .iter()
                    .filter(|e| e.local && e.membership == 0)
                    .map(|e| e.track)
                    .collect();
                let track_id =
                    |l: &String| state.by_path.get(&path_key(l)).map(|&i| state.tracks[i].id);
                let moving: Vec<i64> = locations.iter().filter_map(track_id).collect();
                let before_id = before.as_ref().and_then(track_id);
                crate::convert::move_before(&mut current, &moving, before_id.as_ref(), |t| *t);
                set_direct_entries(&tx, &state.uuid, id, &current, SyncMode::Rewrite, now)?;
            }
            P::AddTracks { path, locations } | P::RemoveTracks { path, locations } => {
                let id = find(&by_path, path)?;
                let current: Vec<i64> = chain_order(&read_entities(&tx, &state.uuid, id)?)
                    .iter()
                    .filter(|e| e.local && e.membership == 0)
                    .map(|e| e.track)
                    .collect();
                let ids: Vec<i64> = locations
                    .iter()
                    .filter_map(|l| state.by_path.get(&path_key(l)).map(|&i| state.tracks[i].id))
                    .collect();
                let wanted: Vec<i64> = if matches!(e, P::AddTracks { .. }) {
                    for l in locations {
                        if !state.by_path.contains_key(&path_key(l)) && !missing.contains(l) {
                            missing.push(l.clone());
                        }
                    }
                    let mut w = current.clone();
                    w.extend(ids.iter().filter(|t| !current.contains(t)));
                    w
                } else {
                    current
                        .iter()
                        .copied()
                        .filter(|t| !ids.contains(t))
                        .collect()
                };
                set_direct_entries(&tx, &state.uuid, id, &wanted, SyncMode::Rewrite, now)?;
            }
        }
    }
    rebuild_inherited(&tx, &state.uuid)?;
    tx.commit()?;
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "integrity check failed after editing playlists ({check}); the backup was restored"
        )));
    }
    log::info!(
        "Engine DJ {}: {} playlist edits",
        library_dir.display(),
        edits.len()
    );
    Ok(missing)
}

/// Engine's saved playlists by path ("Folder / Name") → id.
fn engine_paths(tx: &Transaction) -> Result<HashMap<String, i64>> {
    let mut stmt = tx.prepare(
        "SELECT id, IFNULL(title, ''), IFNULL(parentListId, 0) FROM Playlist WHERE isPersisted = 1",
    )?;
    let rows: HashMap<i64, (String, i64)> = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, (r.get(1)?, r.get(2)?))))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = HashMap::new();
    for (&id, (title, parent)) in &rows {
        let mut names = vec![title.as_str()];
        let mut p = *parent;
        while let Some((t, pp)) = rows.get(&p) {
            names.push(t.as_str());
            p = *pp;
            if names.len() > 64 {
                break;
            }
        }
        names.reverse();
        out.insert(names.join(" / "), id);
    }
    Ok(out)
}

/// Move list `id` into `parent` (0 = top level), right below `after` (else
/// first). Lists are a chain per parent (`nextListId`, 0 = last) with
/// (parentListId, nextListId) unique, so the links change in an order that
/// never repeats one: park the moving list's link on a value no list uses,
/// close the gap it leaves, then link it in.
fn move_list(tx: &Transaction, id: i64, parent: i64, after: Option<i64>, now: i64) -> Result<()> {
    let (old_parent, next): (i64, i64) = tx.query_row(
        "SELECT IFNULL(parentListId, 0), IFNULL(nextListId, 0) FROM Playlist WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if after == Some(id) {
        return Ok(());
    }
    // 1. Out of its old place.
    tx.execute(
        "UPDATE Playlist SET nextListId = ?1 WHERE id = ?2",
        params![-(1_000_000_000 + id), id],
    )?;
    tx.execute(
        "UPDATE Playlist SET nextListId = ?1 WHERE IFNULL(parentListId, 0) = ?2 AND nextListId = ?3 AND id != ?4",
        params![next, old_parent, id, id],
    )?;
    // 2. Into the new one.
    let new_next: i64 = match after {
        Some(a) => {
            let a_next: i64 = tx.query_row("SELECT IFNULL(nextListId, 0) FROM Playlist WHERE id = ?1", [a], |r| r.get(0))?;
            tx.execute("UPDATE Playlist SET nextListId = ?1 WHERE id = ?2", params![id, a])?;
            a_next
        }
        None => tx
            .query_row(
                "SELECT id FROM Playlist WHERE IFNULL(parentListId, 0) = ?1 AND id != ?2
                 AND id NOT IN (SELECT nextListId FROM Playlist WHERE IFNULL(parentListId, 0) = ?1 AND id != ?2)",
                params![parent, id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0),
    };
    tx.execute(
        "UPDATE Playlist SET parentListId = ?1, nextListId = ?2, lastEditTime = ?3 WHERE id = ?4",
        params![parent, new_next, now, id],
    )?;
    Ok(())
}

/// Write star ratings (0-5; Engine stores 0-100 in steps of 20) into
/// Engine's `Track` table. Same safety as [`update_metadata`]. Returns how
/// many tracks changed.
pub fn update_ratings(
    library_dir: &Path,
    ratings: &[(String, u8)],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<usize> {
    proof.covers(&Target::EngineDj {
        library_dir: library_dir.to_path_buf(),
    })?;
    if is_engine_running() {
        return Err(Error::AppRunning("Engine DJ".into()));
    }
    let mut conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let ids = track_ids_by_path(&tx, library_dir)?;
    let mut updated = 0;
    for (location, stars) in ratings {
        let Some(&id) = ids.get(&path_key(location)) else {
            continue;
        };
        let value = i64::from((*stars).min(5)) * 20;
        updated += tx.execute(
            "UPDATE Track SET rating = ?1 WHERE id = ?2 AND COALESCE(rating, 0) != ?1",
            params![value, id],
        )?;
    }
    tx.commit()?;
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "integrity check failed after saving ratings ({check}); the backup was restored"
        )));
    }
    log::info!(
        "Engine DJ {}: {updated} ratings saved",
        library_dir.display()
    );
    Ok(updated)
}

/// Write metadata changes into Engine's `Track` table. Tracks that aren't
/// in this Engine library are skipped. Returns how many were updated.
/// Same safety as [`apply`]: backup proof, Engine closed, one transaction,
/// integrity check with automatic restore.
pub fn update_metadata(
    library_dir: &Path,
    updates: &[MetadataUpdate],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<usize> {
    proof.covers(&Target::EngineDj {
        library_dir: library_dir.to_path_buf(),
    })?;
    if is_engine_running() {
        return Err(Error::AppRunning("Engine DJ".into()));
    }
    let mut conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let ids = track_ids_by_path(&tx, library_dir)?;
    let mut updated = 0;
    for u in updates {
        let Some(&id) = ids.get(&path_key(&u.location)) else {
            continue;
        };
        for (field, value) in &u.fields {
            // Column names are fixed strings, never user input.
            let column = match field {
                Field::Title => "title",
                Field::Artist => "artist",
                Field::Album => "album",
                Field::Genre => "genre",
                Field::Label => "label",
                Field::Remixer => "remixer",
                Field::Comment => "comment",
                Field::Year => "year",
            };
            if *field == Field::Year {
                // A number, or NULL for none (as Engine stores it).
                let year: Option<i64> = value.trim().parse().ok().filter(|y| *y > 0);
                tx.execute(
                    "UPDATE Track SET year = ?1 WHERE id = ?2",
                    params![year, id],
                )?;
                continue;
            }
            tx.execute(
                &format!("UPDATE Track SET {column} = ?1 WHERE id = ?2"),
                params![value, id],
            )?;
        }
        if let Some(bytes) = u.file_bytes {
            tx.execute(
                "UPDATE Track SET fileBytes = ?1 WHERE id = ?2",
                params![bytes as i64, id],
            )?;
        }
        updated += 1;
    }
    tx.commit()?;

    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "integrity check failed after updating metadata ({check}); the backup was restored"
        )));
    }
    Ok(updated)
}

/// Point each of `files` at the cover its audio file has *now* (Engine
/// keeps its own 256x256 copy in `AlbumArt`, so a changed embedded cover
/// shows in Engine only after this). A file without a cover gets Engine's
/// "no artwork" row. Files that aren't in this Engine library are skipped;
/// returns how many tracks were updated. Same safety as
/// [`update_metadata`]: backup proof, Engine closed, one transaction,
/// integrity check with automatic restore. Because the row is derived from
/// the file, undoing a cover change is: restore the file, call this again.
pub fn update_covers(
    library_dir: &Path,
    files: &[String],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<usize> {
    proof.covers(&Target::EngineDj {
        library_dir: library_dir.to_path_buf(),
    })?;
    if is_engine_running() {
        return Err(Error::AppRunning("Engine DJ".into()));
    }
    let mut conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let ids = track_ids_by_path(&tx, library_dir)?;
    let mut covers = Covers::default();
    let mut updated = 0;
    for location in files {
        let Some(&id) = ids.get(&path_key(location)) else {
            continue;
        };
        let art = match covers.id(&tx, Path::new(location))? {
            Some(art) => art,
            None => no_artwork_id(&tx)?,
        };
        tx.execute("UPDATE Track SET albumArtId = ?1 WHERE id = ?2", [art, id])?;
        updated += 1;
    }
    tx.commit()?;

    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "integrity check failed after updating covers ({check}); the backup was restored"
        )));
    }
    Ok(updated)
}

/// How many of `locations` are tracks in this Engine library. Read-only.
pub fn count_tracks(library_dir: &Path, locations: &[String]) -> Result<usize> {
    let conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let ids = track_ids_by_path(&conn, library_dir)?;
    Ok(locations
        .iter()
        .filter(|l| ids.contains_key(&path_key(l)))
        .count())
}

fn track_ids_by_path(conn: &Connection, library_dir: &Path) -> Result<HashMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT id, path FROM Track WHERE path IS NOT NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = HashMap::new();
    for row in rows {
        let (id, rel) = row?;
        out.insert(path_key(&resolve(library_dir, &rel)), id);
    }
    Ok(out)
}

/// True if an Engine DJ process is running on this computer.
pub fn is_engine_running() -> bool {
    crate::apps::running().engine
}

fn check_schema(conn: &Connection) -> Result<()> {
    let (major, minor): (i64, i64) = conn.query_row(
        "SELECT schemaVersionMajor, schemaVersionMinor FROM Information",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if (major, minor) != SUPPORTED_SCHEMA {
        return Err(Error::Unsupported(format!(
            "Engine DJ database schema {major}.{minor} hasn't been tested with OpenCrate; not writing to it"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Target state
// ---------------------------------------------------------------------------

struct TargetTrack {
    id: i64,
    title: String,
    artist: String,
    album: String,
    genre: String,
    comment: String,
    label: String,
    remixer: String,
    year: Option<i64>,
    /// Engine's rating: 0-100, in steps of 20.
    rating: i64,
    length_s: i64,
    sample_rate: Option<f64>,
    quick_cues: Option<QuickCues>,
    loops: Vec<SavedLoop>,
    beat: Option<BeatData>,
}

#[derive(Clone)]
struct TargetList {
    id: i64,
    title: String,
    parent: i64,
    persisted: bool,
}

#[derive(Clone)]
struct Entity {
    id: i64,
    track: i64,
    local: bool,
    next: i64,
    membership: i64,
}

struct TargetState {
    uuid: String,
    tracks: Vec<TargetTrack>,
    /// Normalised absolute path → index into `tracks`.
    by_path: HashMap<String, usize>,
    lists: Vec<TargetList>,
    entities: HashMap<i64, Vec<Entity>>,
}

impl TargetState {
    fn read(conn: &Connection, library_dir: &Path) -> Result<Self> {
        let uuid: String = conn.query_row("SELECT uuid FROM Information", [], |r| r.get(0))?;
        let mut stmt = conn.prepare(
            "SELECT t.id, t.path, IFNULL(t.title, ''), IFNULL(t.length, 0),
                    p.trackData, p.quickCues, p.loops, p.beatData,
                    IFNULL(t.artist, ''), IFNULL(t.album, ''), IFNULL(t.genre, ''),
                    IFNULL(t.comment, ''), IFNULL(t.label, ''), IFNULL(t.remixer, ''),
                    t.year, IFNULL(t.rating, 0)
             FROM Track t LEFT JOIN PerformanceData p ON p.trackId = t.id",
        )?;
        let mut tracks = Vec::new();
        let mut by_path = HashMap::new();
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let path: Option<String> = r.get(1)?;
            let blob = |i: usize| -> rusqlite::Result<Option<Vec<u8>>> { r.get(i) };
            let decompressed = |b: Option<Vec<u8>>| {
                b.and_then(|b| blobs::uncompress(&b).ok())
                    .filter(|b| !b.is_empty())
            };
            let track = TargetTrack {
                id: r.get(0)?,
                title: r.get(2)?,
                artist: r.get(8)?,
                album: r.get(9)?,
                genre: r.get(10)?,
                comment: r.get(11)?,
                label: r.get(12)?,
                remixer: r.get(13)?,
                year: r.get(14)?,
                rating: r.get(15)?,
                length_s: r.get(3)?,
                sample_rate: decompressed(blob(4)?)
                    .and_then(|d| blobs::sample_rate(&d).ok().flatten()),
                quick_cues: decompressed(blob(5)?).and_then(|d| blobs::quick_cues(&d).ok()),
                loops: blob(6)?
                    .and_then(|d| blobs::loops(&d).ok())
                    .unwrap_or_default(),
                beat: decompressed(blob(7)?).and_then(|d| blobs::beat_data_full(&d).ok().flatten()),
            };
            if let Some(p) = path {
                by_path.insert(path_key(&resolve(library_dir, &p)), tracks.len());
            }
            tracks.push(track);
        }

        let mut stmt = conn.prepare(
            "SELECT id, IFNULL(title, ''), IFNULL(parentListId, 0), IFNULL(isPersisted, 1) FROM Playlist",
        )?;
        let lists = stmt
            .query_map([], |r| {
                Ok(TargetList {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    parent: r.get(2)?,
                    persisted: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut entities: HashMap<i64, Vec<Entity>> = HashMap::new();
        let mut stmt = conn.prepare(
            "SELECT id, listId, trackId, databaseUuid, IFNULL(nextEntityId, 0), IFNULL(membershipReference, 0)
             FROM PlaylistEntity",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let db: Option<String> = r.get(3)?;
            entities.entry(r.get(1)?).or_default().push(Entity {
                id: r.get(0)?,
                track: r.get(2)?,
                local: db.as_deref() == Some(uuid.as_str()),
                next: r.get(4)?,
                membership: r.get(5)?,
            });
        }
        Ok(TargetState {
            uuid,
            tracks,
            by_path,
            lists,
            entities,
        })
    }

    /// A playlist by parent and title, saved or not. (Engine keeps unsaved
    /// playlists - e.g. ones deleted in Engine - and their names stay taken.)
    fn find_list(&self, parent: i64, title: &str) -> Option<&TargetList> {
        self.lists
            .iter()
            .find(|l| l.parent == parent && l.title == title)
    }
}

// ---------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------

/// A track in the target, either existing or added by this sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TrackRef {
    Existing(i64),
    New(usize),
}

/// A playlist in the target, either existing or created by this sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ListRef {
    Root,
    Existing(i64),
    New(usize),
}

struct NewTrack {
    source_index: usize,
    relative_path: String,
    file_size: Option<u64>,
    performance: Performance,
}

/// Encoded `PerformanceData` blobs to write (`None` = leave as is).
#[derive(Default)]
struct Performance {
    track_data: Option<Vec<u8>>,
    quick_cues: Option<Vec<u8>>,
    loops: Option<Vec<u8>>,
    beat_data: Option<Vec<u8>>,
    /// `overviewWaveFormData`: made when the track is written (see
    /// `overview_blob`), not when planning, so previews don't decode audio.
    overview: Option<Vec<u8>>,
}

struct NewList {
    title: String,
    parent: ListRef,
}

/// The desired direct contents of one playlist.
struct ListContents {
    list: ListRef,
    path: String,
    tracks: Vec<TrackRef>,
}

/// Track info to write to an existing Engine track.
#[derive(Debug, Clone, Default)]
struct TagUpdate {
    /// The source track and the fields of it that changed.
    tags: Option<(Track, Vec<String>)>,
    rating: Option<i64>,
}

struct Plan {
    summary: SyncSummary,
    new_tracks: Vec<NewTrack>,
    updates: Vec<(i64, Performance)>,
    /// Track info and ratings changed in the source (sync memory).
    tag_updates: Vec<(i64, TagUpdate)>,
    new_lists: Vec<NewList>,
    contents: Vec<ListContents>,
    removed_lists: Vec<i64>,
    /// Unsaved playlists to mark saved again, because the source has them.
    revived_lists: Vec<i64>,
    /// Existing tracks in the sync (id, the source's file): those without
    /// artwork get the file's cover.
    in_scope: Vec<(i64, String)>,
    /// Of those, the ones that get a waveform (`waveform_gaps`).
    waveform_gaps: Vec<WaveGap>,
}

fn compute(
    source: &ParsedLibrary,
    state: &TargetState,
    library_dir: &Path,
    options: &SyncOptions,
) -> Result<Plan> {
    let mut summary = SyncSummary::default();

    // 1. Which source playlists and tracks are in scope. Playlists the
    // target renamed since the last sync are left out (two-way renames
    // them in the source instead).
    let renamed_away = &options.memory.playlists.skip_forward;
    let roots = if renamed_away.is_empty() {
        source.playlists.clone()
    } else {
        without_paths(&source.playlists, "", renamed_away)
    };
    let selected = select_playlists(&roots, &options.playlists);
    let in_scope: Vec<usize> = if options.playlists.is_empty() {
        (0..source.tracks.len()).collect()
    } else {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (_, node) in &selected {
            collect_tracks(node, &mut |i| {
                if seen.insert(i) {
                    out.push(i);
                }
            });
        }
        out
    };

    // 2. Tracks: match by path, add or update.
    let mut track_refs: HashMap<usize, TrackRef> = HashMap::new();
    let mut in_scope_existing: Vec<(i64, String)> = Vec::new();
    let mut new_tracks = Vec::new();
    let mut updates = Vec::new();
    let mut tag_updates = Vec::new();
    summary.two_way = options.memory.report.clone();
    for &i in &in_scope {
        let (_, track) = &source.tracks[i];
        let mp3_offset = mp3_offset_samples(track);
        let estimated = mp3_offset.is_some_and(|o| o.1);
        let offset = mp3_offset.map(|o| o.0).unwrap_or(0.0);

        if let Some(&ti) = state.by_path.get(&path_key(&track.location)) {
            let existing = &state.tracks[ti];
            track_refs.insert(i, TrackRef::Existing(existing.id));
            in_scope_existing.push((existing.id, track.location.clone()));
            let (perf, tags, change) = update_performance(track, existing, offset, options);
            if let Some(change) = change {
                summary.mp3_offsets_estimated += usize::from(estimated);
                summary.tracks_updated.push(change);
                updates.push((existing.id, perf));
                if tags.tags.is_some() || tags.rating.is_some() {
                    tag_updates.push((existing.id, tags));
                }
            }
            continue;
        }
        // New track.
        let location = Path::new(&track.location);
        if !location.is_file() {
            summary.skipped.push(skip(track, "audio file not found"));
            continue;
        }
        let Some(relative_path) = relative_to(library_dir, location) else {
            summary
                .skipped
                .push(skip(track, "on a different drive than the Engine Library"));
            continue;
        };
        if is_on_external_volume(location) != is_on_external_volume(library_dir) {
            summary.skipped.push(skip(
                track,
                "on an external drive; sync it to that drive's Engine Library instead",
            ));
            continue;
        }
        let performance = new_performance(track, offset, options);
        let has_timing = performance.quick_cues.is_some() || performance.beat_data.is_some();
        summary.mp3_offsets_estimated += usize::from(estimated && has_timing);
        track_refs.insert(i, TrackRef::New(new_tracks.len()));
        summary.tracks_added.push(display_title(track));
        new_tracks.push(NewTrack {
            source_index: i,
            relative_path,
            file_size: track
                .file_size_bytes
                .or_else(|| std::fs::metadata(location).ok().map(|m| m.len())),
            performance,
        });
    }

    // 3. Playlists.
    let mut new_lists: Vec<NewList> = Vec::new();
    let mut revived: Vec<i64> = Vec::new();
    let mut contents: Vec<ListContents> = Vec::new();
    let mut touched_existing: HashSet<i64> = HashSet::new();
    for (parent_path, node) in &selected {
        // Find or create the folders above a selected playlist.
        let mut parent = ListRef::Root;
        let mut path: Vec<String> = Vec::new();
        for name in parent_path {
            path.push(name.clone());
            parent = ensure_list(
                state,
                &mut new_lists,
                &mut revived,
                &mut summary,
                parent,
                name,
                &path,
            );
        }
        plan_node(
            node,
            parent,
            &mut path,
            state,
            &track_refs,
            options,
            &mut Lists {
                new: &mut new_lists,
                revived: &mut revived,
            },
            &mut contents,
            &mut touched_existing,
            &mut summary,
        );
    }

    // 4. Rewrite: remove target playlists that aren't in the synced source.
    let mut removed_lists = Vec::new();
    if options.mode == SyncMode::Rewrite {
        let roots: Vec<i64> = if options.playlists.is_empty() {
            state
                .lists
                .iter()
                .filter(|l| l.parent == 0)
                .map(|l| l.id)
                .collect()
        } else {
            touched_existing.iter().copied().collect()
        };
        let mut stack = roots;
        let mut seen = HashSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(list) = state.lists.iter().find(|l| l.id == id)
                && list.persisted
                && !touched_existing.contains(&id)
            {
                removed_lists.push(id);
                summary.playlists_removed.push(list_path(state, id));
                continue; // its children go with it
            }
            stack.extend(state.lists.iter().filter(|l| l.parent == id).map(|l| l.id));
        }
    }

    Ok(Plan {
        summary,
        new_tracks,
        updates,
        tag_updates,
        new_lists,
        contents,
        removed_lists,
        revived_lists: revived,
        in_scope: in_scope_existing,
        waveform_gaps: Vec::new(),
    })
}

/// Playlists the plan creates or revives.
struct Lists<'a> {
    new: &'a mut Vec<NewList>,
    revived: &'a mut Vec<i64>,
}

#[allow(clippy::too_many_arguments)]
fn plan_node(
    node: &PlaylistNode,
    parent: ListRef,
    path: &mut Vec<String>,
    state: &TargetState,
    track_refs: &HashMap<usize, TrackRef>,
    options: &SyncOptions,
    lists: &mut Lists,
    contents: &mut Vec<ListContents>,
    touched: &mut HashSet<i64>,
    summary: &mut SyncSummary,
) {
    let name = match node {
        PlaylistNode::Folder { name, .. } | PlaylistNode::Playlist { name, .. } => name,
    };
    path.push(name.clone());
    let list = ensure_list(state, lists.new, lists.revived, summary, parent, name, path);
    if let ListRef::Existing(id) = list {
        touched.insert(id);
    }
    match node {
        PlaylistNode::Folder { children, .. } => {
            for child in children {
                plan_node(
                    child, list, path, state, track_refs, options, lists, contents, touched,
                    summary,
                );
            }
        }
        PlaylistNode::Playlist { tracks, .. } => {
            // Engine allows a track once per playlist: keep first occurrences.
            let mut seen = HashSet::new();
            let wanted: Vec<TrackRef> = tracks
                .iter()
                .filter_map(|i| track_refs.get(i).copied())
                .filter(|r| seen.insert(*r))
                .collect();
            let current: Vec<i64> = match list {
                ListRef::Existing(id) => direct_local_tracks(state, id),
                _ => Vec::new(),
            };
            let current_set: HashSet<i64> = current.iter().copied().collect();
            let wanted_existing: HashSet<i64> = wanted
                .iter()
                .filter_map(|r| match r {
                    TrackRef::Existing(id) => Some(*id),
                    TrackRef::New(_) => None,
                })
                .collect();
            let added = wanted
                .iter()
                .filter(|r| !matches!(r, TrackRef::Existing(id) if current_set.contains(id)))
                .count();
            let (removed, reordered) = match options.mode {
                SyncMode::Merge => (0, false),
                SyncMode::Rewrite => {
                    let removed = current
                        .iter()
                        .filter(|id| !wanted_existing.contains(id))
                        .count();
                    let kept: Vec<i64> = current
                        .iter()
                        .copied()
                        .filter(|id| wanted_existing.contains(id))
                        .collect();
                    let wanted_order: Vec<i64> = wanted
                        .iter()
                        .filter_map(|r| match r {
                            TrackRef::Existing(id) if current_set.contains(id) => Some(*id),
                            _ => None,
                        })
                        .collect();
                    (removed, kept != wanted_order)
                }
            };
            // Revived playlists are already reported as created.
            let revived = matches!(list, ListRef::Existing(id) if lists.revived.contains(&id));
            if matches!(list, ListRef::Existing(_))
                && !revived
                && (added > 0 || removed > 0 || reordered)
            {
                summary.playlists_changed.push(PlaylistChange {
                    path: path.join(" / "),
                    added,
                    removed,
                });
            }
            contents.push(ListContents {
                list,
                path: path.join(" / "),
                tracks: wanted,
            });
        }
    }
    path.pop();
}

/// Find a playlist by parent and title, or plan its creation.
fn ensure_list(
    state: &TargetState,
    new_lists: &mut Vec<NewList>,
    revived: &mut Vec<i64>,
    summary: &mut SyncSummary,
    parent: ListRef,
    title: &str,
    path: &[String],
) -> ListRef {
    // Only an existing parent can already have this playlist as a child.
    let existing_parent = match parent {
        ListRef::Root => Some(0),
        ListRef::Existing(id) => Some(id),
        ListRef::New(_) => None,
    };
    if let Some(list) = existing_parent.and_then(|pid| state.find_list(pid, title)) {
        if !list.persisted && !revived.contains(&list.id) {
            // Shown as created: to the user it's a playlist that reappears.
            revived.push(list.id);
            summary.playlists_created.push(path.join(" / "));
        }
        return ListRef::Existing(list.id);
    }
    if let Some(i) = new_lists
        .iter()
        .position(|l| l.parent == parent && l.title == title)
    {
        return ListRef::New(i);
    }
    new_lists.push(NewList {
        title: title.to_string(),
        parent,
    });
    summary.playlists_created.push(path.join(" / "));
    ListRef::New(new_lists.len() - 1)
}

/// The selected playlist nodes with the folder path above each.
/// `nodes` without the playlists and folders whose path ("Folder /
/// Name") is in `skip`.
fn without_paths(
    nodes: &[PlaylistNode],
    prefix: &str,
    skip: &HashSet<String>,
) -> Vec<PlaylistNode> {
    nodes
        .iter()
        .filter_map(|n| {
            let path = format!("{prefix}{}", node_name(n));
            if skip.contains(&path) {
                return None;
            }
            Some(match n {
                PlaylistNode::Folder { name, children } => PlaylistNode::Folder {
                    name: name.clone(),
                    children: without_paths(children, &format!("{path} / "), skip),
                },
                other => other.clone(),
            })
        })
        .collect()
}

/// The source track ids a sync with `options` covers: `None` for the
/// whole library, else the tracks of the chosen playlists.
pub fn tracks_in_scope(source: &ParsedLibrary, options: &SyncOptions) -> Option<HashSet<String>> {
    if options.playlists.is_empty() {
        return None;
    }
    let mut out = HashSet::new();
    for (_, node) in select_playlists(&source.playlists, &options.playlists) {
        collect_tracks(node, &mut |i| {
            out.insert(source.tracks[i].0.clone());
        });
    }
    Some(out)
}

fn select_playlists<'a>(
    roots: &'a [PlaylistNode],
    selection: &[Vec<String>],
) -> Vec<(Vec<String>, &'a PlaylistNode)> {
    if selection.is_empty() {
        return roots.iter().map(|n| (Vec::new(), n)).collect();
    }
    let mut out = Vec::new();
    for wanted in selection {
        let mut level = roots;
        let mut parents = Vec::new();
        for (depth, name) in wanted.iter().enumerate() {
            let Some(node) = level.iter().find(|n| node_name(n) == name) else {
                break;
            };
            if depth == wanted.len() - 1 {
                out.push((parents.clone(), node));
            } else if let PlaylistNode::Folder { children, .. } = node {
                parents.push(name.clone());
                level = children;
            } else {
                break;
            }
        }
    }
    out
}

fn node_name(n: &PlaylistNode) -> &str {
    match n {
        PlaylistNode::Folder { name, .. } | PlaylistNode::Playlist { name, .. } => name,
    }
}

fn collect_tracks(node: &PlaylistNode, f: &mut impl FnMut(usize)) {
    match node {
        PlaylistNode::Folder { children, .. } => children.iter().for_each(|c| collect_tracks(c, f)),
        PlaylistNode::Playlist { tracks, .. } => tracks.iter().for_each(|&i| f(i)),
    }
}

fn direct_local_tracks(state: &TargetState, list_id: i64) -> Vec<i64> {
    let Some(entities) = state.entities.get(&list_id) else {
        return Vec::new();
    };
    chain_order(entities)
        .into_iter()
        .filter(|e| e.local && e.membership == 0)
        .map(|e| e.track)
        .collect()
}

fn list_path(state: &TargetState, mut id: i64) -> String {
    let mut parts = Vec::new();
    while let Some(l) = state.lists.iter().find(|l| l.id == id) {
        parts.push(l.title.clone());
        id = l.parent;
        if parts.len() > 64 {
            break;
        }
    }
    parts.reverse();
    parts.join(" / ")
}

/// Entities in `nextEntityId` order; unreachable ones are appended by id.
fn chain_order(entities: &[Entity]) -> Vec<Entity> {
    let pointed: HashSet<i64> = entities.iter().map(|e| e.next).collect();
    let by_id: HashMap<i64, &Entity> = entities.iter().map(|e| (e.id, e)).collect();
    let mut out = Vec::with_capacity(entities.len());
    let mut seen = HashSet::new();
    let mut current = entities
        .iter()
        .filter(|e| !pointed.contains(&e.id))
        .map(|e| e.id)
        .min();
    while let Some(id) = current {
        let Some(e) = by_id.get(&id) else { break };
        if !seen.insert(id) {
            break;
        }
        out.push((*e).clone());
        current = Some(e.next).filter(|n| *n != 0);
    }
    let mut rest: Vec<Entity> = entities
        .iter()
        .filter(|e| !seen.contains(&e.id))
        .cloned()
        .collect();
    rest.sort_by_key(|e| e.id);
    out.extend(rest);
    out
}

// ---------------------------------------------------------------------------
// Performance data (cues, loops, beatgrid)
// ---------------------------------------------------------------------------

/// `(samples to subtract, estimated)` for MP3 files; `None` otherwise.
pub(crate) fn mp3_offset_samples(track: &Track) -> Option<(f64, bool)> {
    if !track.location.to_lowercase().ends_with(".mp3") {
        return None;
    }
    match mp3::inspect(Path::new(&track.location)) {
        Ok(Some(start)) => Some((mp3::rekordbox_to_engine_offset_samples(&start), true)),
        // Unreadable: use the more common case.
        _ => Some((2292.0, true)),
    }
}

/// Cues to transfer, as (preferred slot or None, cue) in time order.
fn wanted_cues(track: &Track, options: &SyncOptions) -> Vec<(Option<u8>, f64, String, Rgb)> {
    let mut out: Vec<_> = track
        .cues
        .iter()
        .filter(|c| options.cues.keeps(c))
        .map(|c| {
            (
                c.slot.filter(|s| *s < 8),
                c.position_ms,
                c.name.clone(),
                c.color.unwrap_or(DEFAULT_CUE_COLOR),
            )
        })
        .collect();
    // Hot cues first so they keep their slots; memory cues fill what's left.
    out.sort_by(|a, b| a.0.is_none().cmp(&b.0.is_none()).then(a.1.total_cmp(&b.1)));
    out
}

fn wanted_loops(track: &Track, options: &SyncOptions) -> Vec<(Option<u8>, f64, f64, String, Rgb)> {
    let include_memory = options.cues != CueSelection::HotOnly;
    let mut out: Vec<_> = track
        .loops
        .iter()
        .filter(|l| l.slot.is_some() || include_memory)
        .map(|l| {
            (
                l.slot.filter(|s| *s < 8),
                l.start_ms,
                l.end_ms,
                l.name.clone(),
                l.color.unwrap_or(DEFAULT_CUE_COLOR),
            )
        })
        .collect();
    out.sort_by(|a, b| a.0.is_none().cmp(&b.0.is_none()).then(a.1.total_cmp(&b.1)));
    out
}

fn to_samples(ms: f64, sample_rate: f64, offset: f64) -> f64 {
    (ms / 1000.0 * sample_rate - offset).max(0.0)
}

/// Place cues into 8 slots: preferred slot if free, else the first free
/// one. Skips duplicates of cues already present unless allowed.
fn place_cues(
    existing: &[HotCue],
    wanted: &[(Option<u8>, f64, String, Rgb)],
    sample_rate: f64,
    offset: f64,
    keep_duplicates: bool,
) -> Vec<HotCue> {
    let mut placed: Vec<HotCue> = existing.to_vec();
    for (slot, ms, name, color) in wanted {
        let samples = to_samples(*ms, sample_rate, offset);
        let tolerance = DUPLICATE_CUE_MS / 1000.0 * sample_rate;
        if !keep_duplicates
            && placed
                .iter()
                .any(|c| (c.sample_offset - samples).abs() < tolerance)
        {
            continue;
        }
        let used: HashSet<u8> = placed.iter().map(|c| c.slot).collect();
        let target = slot
            .filter(|s| !used.contains(s))
            .or_else(|| (0..8).find(|s| !used.contains(s)));
        if let Some(s) = target {
            placed.push(HotCue {
                slot: s,
                label: name.clone(),
                sample_offset: samples,
                color: (color.r, color.g, color.b),
            });
        }
    }
    placed.sort_by_key(|c| c.slot);
    placed
}

fn place_loops(
    existing: &[SavedLoop],
    wanted: &[(Option<u8>, f64, f64, String, Rgb)],
    sample_rate: f64,
    offset: f64,
    keep_duplicates: bool,
) -> Vec<SavedLoop> {
    let mut placed: Vec<SavedLoop> = existing.to_vec();
    for (slot, start, end, name, color) in wanted {
        let (s, e) = (
            to_samples(*start, sample_rate, offset),
            to_samples(*end, sample_rate, offset),
        );
        let tolerance = DUPLICATE_CUE_MS / 1000.0 * sample_rate;
        if !keep_duplicates && placed.iter().any(|l| (l.start - s).abs() < tolerance) {
            continue;
        }
        let used: HashSet<u8> = placed.iter().map(|l| l.slot).collect();
        let target = slot
            .filter(|x| !used.contains(x))
            .or_else(|| (0..8).find(|x| !used.contains(x)));
        if let Some(x) = target {
            placed.push(SavedLoop {
                slot: x,
                label: name.clone(),
                start: s,
                end: e,
                color: (color.r, color.g, color.b),
            });
        }
    }
    placed.sort_by_key(|l| l.slot);
    placed
}

/// Engine beatgrid markers for the model's grid. Engine starts the grid 4
/// beats before the first downbeat and ends it on the first beat past the
/// end of the track.
fn engine_grid(
    grid: &[BeatMarker],
    sample_rate: f64,
    offset: f64,
    length_s: i64,
) -> Vec<GridMarker> {
    let Some(first) = grid.first() else {
        return Vec::new();
    };
    let end_samples = length_s as f64 * sample_rate;
    let mut markers = Vec::new();
    let beat_len = |bpm: f64| 60.0 / bpm * sample_rate;

    // Beat 0 is the first downbeat at or before the first marker.
    let first_pos = first.position_ms / 1000.0 * sample_rate - offset;
    let mut beat_number: i64 = i64::from(first.beat_number.clamp(1, 4)) - 1;
    let start = first_pos - (4 + beat_number) as f64 * beat_len(first.bpm);
    markers.push((start, -4i64, first.bpm));
    for pair in grid.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let beats = ((b.position_ms - a.position_ms) / 1000.0 * sample_rate / beat_len(a.bpm))
            .round() as i64;
        if beats <= 0 {
            continue;
        }
        beat_number += beats;
        markers.push((
            b.position_ms / 1000.0 * sample_rate - offset,
            beat_number,
            b.bpm,
        ));
    }
    // Final marker: first beat at or past the end of the track.
    let (last_pos, last_beat, last_bpm) = *markers.last().expect("at least one marker");
    let mut lead = if markers.len() == 1 {
        4 + i64::from(first.beat_number.clamp(1, 4)) - 1
    } else {
        0
    };
    let step = beat_len(last_bpm);
    let remaining = ((end_samples - last_pos) / step).ceil().max(1.0) as i64;
    lead = lead.max(remaining);
    markers.push((last_pos + lead as f64 * step, last_beat + lead, last_bpm));

    markers
        .windows(2)
        .map(|w| GridMarker {
            sample_offset: w[0].0,
            beat_number: w[0].1,
            beats_to_next: (w[1].1 - w[0].1) as i32,
            unknown: 0,
        })
        .chain(markers.last().map(|m| GridMarker {
            sample_offset: m.0,
            beat_number: m.1,
            beats_to_next: 0,
            unknown: 0,
        }))
        .collect()
}

fn beat_data_for(track: &Track, sample_rate: f64, offset: f64, length_s: i64) -> Option<BeatData> {
    let grid = engine_grid(&track.beatgrid, sample_rate, offset, length_s);
    (!grid.is_empty()).then(|| BeatData {
        sample_rate,
        sample_count: length_s as f64 * sample_rate,
        is_set: 1,
        default_grid: grid.clone(),
        adjusted_grid: grid,
        // What Engine writes for grids imported from Rekordbox.
        source_flag: 3,
    })
}

fn length_seconds(track: &Track) -> i64 {
    track
        .duration_ms
        .map(|ms| (ms / 1000.0).round() as i64)
        .unwrap_or(0)
}

fn new_performance(track: &Track, offset: f64, options: &SyncOptions) -> Performance {
    let Some(rate) = track.sample_rate_hz.map(f64::from).filter(|r| *r > 0.0) else {
        return Performance::default();
    };
    let length_s = length_seconds(track);
    let key = track.musical_key.as_deref().and_then(engine_key_index);
    let cues = place_cues(
        &[],
        &wanted_cues(track, options),
        rate,
        offset,
        options.keep_duplicate_cues,
    );
    let loops = place_loops(
        &[],
        &wanted_loops(track, options),
        rate,
        offset,
        options.keep_duplicate_cues,
    );
    let quick = QuickCues {
        hot_cues: cues,
        main_cue: None,
        raw_main: blobs::RawMainCue {
            adjusted: 0.0,
            is_adjusted: 0,
            default: 0.0,
        },
        slot_count: 8,
    };
    Performance {
        track_data: blobs::compress(&blobs::encode_track_data(
            rate,
            (length_s as f64 * rate) as i64,
            key,
        ))
        .ok(),
        quick_cues: blobs::compress(&blobs::encode_quick_cues(&quick)).ok(),
        loops: Some(blobs::encode_loops(&loops)),
        beat_data: beat_data_for(track, rate, offset, length_s)
            .and_then(|b| blobs::compress(&blobs::encode_beat_data(&b)).ok()),
        overview: None,
    }
}

/// The names of the track info fields (title, artist, ...) where `track`
/// differs from the track Engine already has.
fn differing_tags(track: &Track, existing: &TargetTrack) -> Vec<String> {
    let text = |name: &str, ours: &str, theirs: &str| {
        (ours.trim() != theirs.trim()).then(|| name.to_string())
    };
    [
        text("title", &track.title, &existing.title),
        text("artist", &track.artist, &existing.artist),
        text("album", &track.album, &existing.album),
        text("genre", &track.genre, &existing.genre),
        text("comment", &track.comment, &existing.comment),
        text("label", &track.label, &existing.label),
        text("remixer", &track.remixer, &existing.remixer),
        // Engine keeps no year as 0 or NULL.
        (i64::from(track.year.unwrap_or(0)) != existing.year.unwrap_or(0))
            .then(|| "year".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What a player needs to know about a track the way Engine DJ keeps it
/// (the remote library): `trackData` and `beatData` as the compressed blobs,
/// and the hot cues and saved loops one by one, positions in samples on
/// Engine's timeline (the MP3 offset applied, as in a sync).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerPerformance {
    pub track_data: Vec<u8>,
    pub beat_data: Vec<u8>,
    pub hot_cues: Vec<PlayerCue>,
    pub loops: Vec<PlayerLoop>,
}

/// (slot, name, position in samples, (r, g, b))
pub type PlayerCue = (u8, String, f64, (u8, u8, u8));
/// (slot, name, start, end, (r, g, b))
pub type PlayerLoop = (u8, String, f64, f64, (u8, u8, u8));

/// `PlayerPerformance` of `track` (its cues, loops and beatgrid as the library
/// holds them); `None` without a sample rate to count samples in.
pub fn player_performance(track: &Track) -> Option<PlayerPerformance> {
    let rate = track.sample_rate_hz.map(f64::from).filter(|r| *r > 0.0)?;
    let options = SyncOptions::default();
    let offset = mp3_offset_samples(track).map(|o| o.0).unwrap_or(0.0);
    let length_s = length_seconds(track);
    let key = track.musical_key.as_deref().and_then(engine_key_index);
    let cues = place_cues(&[], &wanted_cues(track, &options), rate, offset, false);
    let loops = place_loops(&[], &wanted_loops(track, &options), rate, offset, false);
    Some(PlayerPerformance {
        track_data: blobs::compress(&blobs::encode_track_data(
            rate,
            (length_s as f64 * rate) as i64,
            key,
        ))
        .ok()?,
        beat_data: beat_data_for(track, rate, offset, length_s)
            .and_then(|b| blobs::compress(&blobs::encode_beat_data(&b)).ok())
            .unwrap_or_default(),
        hot_cues: cues
            .into_iter()
            .map(|c| (c.slot, c.label, c.sample_offset, c.color))
            .collect(),
        loops: loops
            .into_iter()
            .map(|l| (l.slot, l.label, l.start, l.end, l.color))
            .collect(),
    })
}

/// The cues and loops `track` has after a player changed its slots: what the
/// player sends back is every slot it shows (`player_performance` is what it
/// was given). A cue still there keeps its place on OpenCrate's timeline, kind
/// (memory cues sit in free hot cue slots on a player) and exact position; one
/// the player no longer has is dropped, but only if it had been sent; a slot
/// OpenCrate doesn't know becomes a new hot cue. Cues that never fitted on the
/// player are kept. `None` without a sample rate to count samples in.
pub fn cues_from_player(
    track: &Track,
    cues: &[PlayerCue],
    loops: &[PlayerLoop],
) -> Option<(Vec<Cue>, Vec<Loop>)> {
    let rate = track.sample_rate_hz.map(f64::from).filter(|r| *r > 0.0)?;
    let options = SyncOptions::default();
    let offset = mp3_offset_samples(track).map(|o| o.0).unwrap_or(0.0);
    let tolerance = DUPLICATE_CUE_MS / 1000.0 * rate;
    let to_ms = |samples: f64| (samples + offset) / rate * 1000.0;
    let rgb = |c: (u8, u8, u8)| Rgb {
        r: c.0,
        g: c.1,
        b: c.2,
    };
    let sent_cues = place_cues(&[], &wanted_cues(track, &options), rate, offset, false);
    let sent_loops = place_loops(&[], &wanted_loops(track, &options), rate, offset, false);

    let mut taken = vec![false; cues.len()];
    let mut out_cues = Vec::new();
    for c in &track.cues {
        let at = to_samples(c.position_ms, rate, offset);
        match cues.iter().position(|p| (p.2 - at).abs() < tolerance) {
            Some(i) => {
                taken[i] = true;
                let p = &cues[i];
                out_cues.push(Cue {
                    slot: c.slot.map(|_| p.0),
                    position_ms: c.position_ms,
                    name: p.1.clone(),
                    // A cue with no colour of its own was sent in the default one.
                    color: if c.color.is_none() && rgb(p.3) == DEFAULT_CUE_COLOR {
                        None
                    } else {
                        Some(rgb(p.3))
                    },
                });
            }
            None => {
                let was_sent = sent_cues
                    .iter()
                    .any(|s| (s.sample_offset - at).abs() < tolerance);
                if !was_sent {
                    out_cues.push(c.clone());
                }
            }
        }
    }
    for (i, p) in cues.iter().enumerate() {
        if !taken[i] {
            out_cues.push(Cue {
                slot: Some(p.0),
                position_ms: to_ms(p.2),
                name: p.1.clone(),
                color: Some(rgb(p.3)),
            });
        }
    }

    let mut taken = vec![false; loops.len()];
    let mut out_loops = Vec::new();
    for l in &track.loops {
        let at = to_samples(l.start_ms, rate, offset);
        match loops.iter().position(|p| (p.2 - at).abs() < tolerance) {
            Some(i) => {
                taken[i] = true;
                let p = &loops[i];
                let end = to_samples(l.end_ms, rate, offset);
                out_loops.push(Loop {
                    slot: l.slot.map(|_| p.0),
                    start_ms: l.start_ms,
                    // Kept unless the player moved the end.
                    end_ms: if (p.3 - end).abs() < tolerance {
                        l.end_ms
                    } else {
                        to_ms(p.3)
                    },
                    name: p.1.clone(),
                    color: if l.color.is_none() && rgb(p.4) == DEFAULT_CUE_COLOR {
                        None
                    } else {
                        Some(rgb(p.4))
                    },
                });
            }
            None => {
                let was_sent = sent_loops.iter().any(|s| (s.start - at).abs() < tolerance);
                if !was_sent {
                    out_loops.push(l.clone());
                }
            }
        }
    }
    for (i, p) in loops.iter().enumerate() {
        if !taken[i] {
            out_loops.push(Loop {
                slot: Some(p.0),
                start_ms: to_ms(p.2),
                end_ms: to_ms(p.3),
                name: p.1.clone(),
                color: Some(rgb(p.4)),
            });
        }
    }
    Some((out_cues, out_loops))
}

/// The beatgrid `track` has after a player edited it, from the `beatData`
/// blob the player sends back; `None` when it is the grid the player was given
/// (it sends it back with every cue edit) or can't be read.
pub fn grid_from_player(track: &Track, beat_data: &[u8]) -> Option<Vec<BeatMarker>> {
    let rate = track.sample_rate_hz.map(f64::from).filter(|r| *r > 0.0)?;
    let offset = mp3_offset_samples(track).map(|o| o.0).unwrap_or(0.0);
    let data = blobs::beat_data_full(&blobs::uncompress(beat_data).ok()?)
        .ok()
        .flatten()?;
    let given = beat_data_for(track, rate, offset, length_seconds(track))
        .map(|b| b.adjusted_grid)
        .unwrap_or_default();
    let same = given.len() == data.adjusted_grid.len()
        && given.iter().zip(&data.adjusted_grid).all(|(a, b)| {
            (a.sample_offset - b.sample_offset).abs() < 1.0 && a.beat_number == b.beat_number
        });
    if same {
        return None;
    }
    let mut markers =
        crate::parsers::engine_dj::grid_to_markers(&data.adjusted_grid, data.sample_rate);
    if markers.is_empty() {
        return None;
    }
    // Engine counts MP3 positions without the encoder delay: back onto
    // OpenCrate's timeline.
    let shift = offset / data.sample_rate * 1000.0;
    for m in &mut markers {
        m.position_ms += shift;
    }
    Some(markers)
}

/// Engine's overview waveform of `track` and its coloured version (what a
/// player draws), both compressed: made when the song was analysed, else
/// from the audio file.
pub fn player_overview(track: &Track) -> Option<(Vec<u8>, Vec<u8>)> {
    let raw = if track.engine_overview.is_empty() {
        crate::audio::waveform::engine_overview_of_file(Path::new(&track.location)).ok()?
    } else {
        track.engine_overview.clone()
    };
    if raw.is_empty() {
        return None;
    }
    let rgb = crate::audio::waveform::engine_rgb_from_overview(&raw);
    Some((blobs::compress(&raw).ok()?, blobs::compress(&rgb).ok()?))
}

fn update_performance(
    track: &Track,
    existing: &TargetTrack,
    offset: f64,
    options: &SyncOptions,
) -> (Performance, TagUpdate, Option<TrackChange>) {
    use crate::sync::state::Group;
    let mut perf = Performance::default();
    let mut tags = TagUpdate::default();
    // The sync memory: groups to replace from the source, groups to leave.
    let plan = options.memory.plan_for(&track.location);
    let write = |g: Group| plan.is_some_and(|p| p.write.contains(&g));
    let keep = |g: Group| plan.is_some_and(|p| p.keep.contains(&g));
    if write(Group::Tags)
        && let Some(p) = plan
        && !p.tag_fields.is_empty()
    {
        tags.tags = Some((track.clone(), p.tag_fields.clone()));
    }
    if write(Group::Rating) {
        tags.rating = Some(track.rating.map(|r| i64::from(r) * 20).unwrap_or(0));
    }
    // A stick export makes the stick's tags and rating follow the library's.
    if options.refresh_tags {
        if tags.tags.is_none() {
            let fields = differing_tags(track, existing);
            if !fields.is_empty() {
                tags.tags = Some((track.clone(), fields));
            }
        }
        let rating = track.rating.map(|r| i64::from(r) * 20).unwrap_or(0);
        if tags.rating.is_none() && rating != existing.rating {
            tags.rating = Some(rating);
        }
    }
    let tag_change = tags.tags.is_some() || tags.rating.is_some();
    let Some(rate) = existing.sample_rate.or(track.sample_rate_hz.map(f64::from)) else {
        let change = tag_change.then(|| TrackChange {
            title: if existing.title.is_empty() {
                display_title(track)
            } else {
                existing.title.clone()
            },
            cues_added: 0,
            loops_added: 0,
            beatgrid: GridChange::Unchanged,
            cues_replaced: false,
            tags: tags.tags.is_some(),
            rating: tags.rating.is_some(),
        });
        return (perf, tags, change);
    };

    let mut cues_added = 0;
    let mut cues_replaced = false;
    if !keep(Group::Cues) {
        let overwrite = options.overwrite_performance || write(Group::Cues);
        let old_cues = existing.quick_cues.clone().unwrap_or_default();
        let base: &[HotCue] = if overwrite { &[] } else { &old_cues.hot_cues };
        let cues = place_cues(
            base,
            &wanted_cues(track, options),
            rate,
            offset,
            options.keep_duplicate_cues,
        );
        cues_added = cues.len().saturating_sub(base.len());
        if cues != old_cues.hot_cues {
            cues_replaced = write(Group::Cues);
            let quick = QuickCues {
                hot_cues: cues,
                slot_count: old_cues.slot_count.max(8),
                ..old_cues.clone()
            };
            perf.quick_cues = blobs::compress(&blobs::encode_quick_cues(&quick)).ok();
        }
    }

    let mut loops_added = 0;
    if !keep(Group::Loops) {
        let overwrite = options.overwrite_performance || write(Group::Loops);
        let base_loops: &[SavedLoop] = if overwrite { &[] } else { &existing.loops };
        let loops = place_loops(
            base_loops,
            &wanted_loops(track, options),
            rate,
            offset,
            options.keep_duplicate_cues,
        );
        loops_added = loops.len().saturating_sub(base_loops.len());
        if loops != existing.loops {
            perf.loops = Some(blobs::encode_loops(&loops));
        }
    }

    let has_grid = existing
        .beat
        .as_ref()
        .is_some_and(|b| !b.adjusted_grid.is_empty());
    let overwrite_grid = options.overwrite_performance || write(Group::Grid);
    let mut grid_change = GridChange::Unchanged;
    if !keep(Group::Grid) && !track.beatgrid.is_empty() && (!has_grid || overwrite_grid) {
        let length_s = if existing.length_s > 0 {
            existing.length_s
        } else {
            length_seconds(track)
        };
        if let Some(new) = beat_data_for(track, rate, offset, length_s) {
            let unchanged = existing
                .beat
                .as_ref()
                .is_some_and(|old| old.adjusted_grid == new.adjusted_grid);
            if !unchanged {
                grid_change = if has_grid {
                    GridChange::Replaced
                } else {
                    GridChange::Added
                };
                perf.beat_data = blobs::compress(&blobs::encode_beat_data(&new)).ok();
            }
        }
    }

    let changed =
        perf.quick_cues.is_some() || perf.loops.is_some() || perf.beat_data.is_some() || tag_change;
    let change = changed.then(|| TrackChange {
        title: if existing.title.is_empty() {
            display_title(track)
        } else {
            existing.title.clone()
        },
        cues_added,
        loops_added,
        beatgrid: grid_change,
        cues_replaced,
        tags: tags.tags.is_some(),
        rating: tags.rating.is_some(),
    });
    (perf, tags, change)
}

// ---------------------------------------------------------------------------
// Execution
// ---------------------------------------------------------------------------

fn execute(
    tx: &Transaction,
    state: &TargetState,
    plan: &Plan,
    source: &ParsedLibrary,
    options: &SyncOptions,
) -> Result<Vec<i64>> {
    let now = now_unix();

    // Tracks.
    let no_art = if plan.new_tracks.is_empty() {
        0
    } else {
        no_artwork_id(tx)?
    };
    let mut covers = Covers::default();
    let mut new_track_ids = Vec::with_capacity(plan.new_tracks.len());
    for nt in &plan.new_tracks {
        let track = &source.tracks[nt.source_index].1;
        // Engine's waveform for the track (made now if OpenCrate hasn't).
        let overview = nt
            .performance
            .beat_data
            .as_ref()
            .and_then(|_| overview_blob(track));
        let file_name = Path::new(&track.location)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file_type = Path::new(&track.location)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        tx.execute(
            "INSERT INTO Track (length, bpm, year, path, filename, bitrate, bpmAnalyzed, albumArtId,
                fileBytes, title, artist, album, genre, comment, label, remixer, key, rating,
                isPlayed, fileType, isAnalyzed, dateCreated, dateAdded, isAvailable,
                isMetadataOfPackedTrackChanged, isPerfomanceDataOfPackedTrackChanged,
                isMetadataImported, pdbImportKey, isBeatGridLocked, streamingFlags, explicitLyrics,
                lastEditTime)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?22, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                0, ?18, ?19, ?20, ?20, 1, 0, 0, 1, 0, ?21, 0, 0, ?20)",
            params![
                length_seconds(track),
                track.bpm.map(|b| b.round() as i64),
                track.year,
                nt.relative_path,
                file_name,
                track.bitrate_kbps,
                track.bpm,
                nt.file_size.map(|s| s as i64),
                track.title,
                track.artist,
                track.album,
                track.genre,
                track.comment,
                track.label,
                track.remixer,
                track.musical_key.as_deref().and_then(engine_key_index),
                track.rating.map(|r| i64::from(r) * 20).unwrap_or(0),
                file_type,
                // Without a waveform Engine must analyse the track (locking
                // the grid keeps ours through that); with all three it's done.
                i64::from(overview.is_some()),
                now,
                options.lock_beatgrids && nt.performance.beat_data.is_some(),
                covers.id(tx, Path::new(&track.location))?.unwrap_or(no_art),
            ],
        )?;
        let id = tx.last_insert_rowid();
        new_track_ids.push(id);
        write_performance(tx, id, &nt.performance)?;
        if let Some(blob) = &overview {
            write_performance(
                tx,
                id,
                &Performance {
                    overview: Some(blob.clone()),
                    ..Performance::default()
                },
            )?;
        }
    }
    let waveforms = fill_missing_waveforms(tx, &plan.waveform_gaps, source)?;
    if waveforms > 0 {
        log::info!("Engine DJ: waveform added to {waveforms} tracks that had none");
    }
    let filled = fill_missing_covers(tx, &plan.in_scope, &mut covers)?;
    if filled > 0 {
        log::info!("Engine DJ: artwork added to {filled} tracks that had none");
    }
    for (id, t) in &plan.tag_updates {
        if let Some((track, fields)) = &t.tags {
            // Only the fields that changed in the source.
            for name in fields {
                let value: Option<Box<dyn rusqlite::ToSql>> = match name.as_str() {
                    "title" => Some(Box::new(track.title.clone())),
                    "artist" => Some(Box::new(track.artist.clone())),
                    "album" => Some(Box::new(track.album.clone())),
                    "genre" => Some(Box::new(track.genre.clone())),
                    "comment" => Some(Box::new(track.comment.clone())),
                    "label" => Some(Box::new(track.label.clone())),
                    "remixer" => Some(Box::new(track.remixer.clone())),
                    "year" => Some(Box::new(track.year)),
                    // A key Engine can't name stays as it is.
                    "key" => track
                        .musical_key
                        .as_deref()
                        .and_then(engine_key_index)
                        .map(|k| Box::new(k) as Box<dyn rusqlite::ToSql>),
                    _ => None,
                };
                if let Some(value) = value {
                    // `name` is one of the fixed column names above.
                    tx.execute(
                        &format!("UPDATE Track SET {name} = ?1, lastEditTime = ?2 WHERE id = ?3"),
                        params![value, now, id],
                    )?;
                }
            }
        }
        if let Some(rating) = t.rating {
            tx.execute(
                "UPDATE Track SET rating = ?1, lastEditTime = ?2 WHERE id = ?3",
                params![rating, now, id],
            )?;
        }
    }
    for (id, perf) in &plan.updates {
        write_performance(tx, *id, perf)?;
        if options.lock_beatgrids && perf.beat_data.is_some() {
            tx.execute("UPDATE Track SET isBeatGridLocked = 1 WHERE id = ?1", [id])?;
        }
    }
    let resolve_track = |r: TrackRef| match r {
        TrackRef::Existing(id) => id,
        TrackRef::New(i) => new_track_ids[i],
    };

    // Remove playlists (Rewrite). Children first: SQLite doesn't run the
    // delete trigger recursively, so grandchildren would be orphaned.
    for &id in &plan.removed_lists {
        delete_list_tree(tx, state, id)?;
    }

    // Revive unsaved playlists the source has (the isPersist trigger also
    // marks their parents saved).
    for &id in &plan.revived_lists {
        tx.execute(
            "UPDATE Playlist SET isPersisted = 1, lastEditTime = ?1 WHERE id = ?2",
            params![now, id],
        )?;
    }

    // Create playlists in plan order (parents are always created first).
    let mut new_list_ids: Vec<i64> = Vec::with_capacity(plan.new_lists.len());
    for nl in &plan.new_lists {
        let parent = match nl.parent {
            ListRef::Root => 0,
            ListRef::Existing(id) => id,
            ListRef::New(i) => new_list_ids[i],
        };
        tx.execute(
            "INSERT INTO Playlist (title, parentListId, isPersisted, nextListId, lastEditTime, isExplicitlyExported)
             VALUES (?1, ?2, 1, 0, ?3, 0)",
            params![nl.title, parent, now],
        )?;
        new_list_ids.push(tx.last_insert_rowid());
    }
    let resolve_list = |r: ListRef| match r {
        ListRef::Root => 0,
        ListRef::Existing(id) => id,
        ListRef::New(i) => new_list_ids[i],
    };

    // Direct playlist contents.
    for c in &plan.contents {
        let list_id = resolve_list(c.list);
        let wanted: Vec<i64> = c.tracks.iter().map(|&r| resolve_track(r)).collect();
        set_direct_entries(tx, &state.uuid, list_id, &wanted, options.mode, now)
            .map_err(|e| Error::Unsupported(format!("updating playlist {}: {e}", c.path)))?;
    }

    // Inherited entries in every parent playlist.
    rebuild_inherited(tx, &state.uuid)?;
    Ok(new_track_ids)
}

/// Covers written in this sync, by hash (one row per distinct image, as
/// Engine DJ does: an album's tracks share theirs).
#[derive(Default)]
struct Covers {
    by_hash: HashMap<String, i64>,
}

impl Covers {
    /// The `AlbumArt` row for this file's cover, added if new; None if the
    /// file has no readable cover.
    fn id(&mut self, tx: &Transaction, file: &Path) -> Result<Option<i64>> {
        let Some((hash, png)) = crate::audio::artwork::engine_cover(file) else {
            return Ok(None);
        };
        if let Some(&id) = self.by_hash.get(&hash) {
            return Ok(Some(id));
        }
        let found: Option<i64> = tx
            .query_row(
                "SELECT id FROM AlbumArt WHERE hash = ?1 ORDER BY id LIMIT 1",
                [&hash],
                |r| r.get(0),
            )
            .optional()?;
        let id = match found {
            Some(id) => id,
            None => {
                tx.execute(
                    "INSERT INTO AlbumArt (hash, albumArt) VALUES (?1, ?2)",
                    rusqlite::params![hash, png],
                )?;
                tx.last_insert_rowid()
            }
        };
        self.by_hash.insert(hash, id);
        Ok(Some(id))
    }
}

/// Give tracks of the sync that have no artwork (none, or Engine's empty
/// "no artwork" row) their file's cover. Covers Engine DJ shows already
/// are left alone.
fn fill_missing_covers(
    tx: &Transaction,
    tracks: &[(i64, String)],
    covers: &mut Covers,
) -> Result<usize> {
    let mut filled = 0;
    for (id, location) in tracks {
        let missing: bool = tx.query_row(
            "SELECT t.albumArtId IS NULL OR a.id IS NULL OR a.albumArt IS NULL
               FROM Track t LEFT JOIN AlbumArt a ON a.id = t.albumArtId WHERE t.id = ?1",
            [id],
            |r| r.get(0),
        )?;
        if !missing {
            continue;
        }
        if let Some(art) = covers.id(tx, Path::new(location))? {
            tx.execute("UPDATE Track SET albumArtId = ?1 WHERE id = ?2", [art, *id])?;
            filled += 1;
        }
    }
    Ok(filled)
}

/// Engine's "no artwork" row (empty hash and image), which tracks without
/// artwork point at. Libraries Engine has used have it as row 1; a brand
/// new one has no AlbumArt rows at all, so it's created the same way.
fn no_artwork_id(tx: &Transaction) -> Result<i64> {
    let found: Option<i64> = tx
        .query_row(
            "SELECT id FROM AlbumArt WHERE hash IS NULL AND albumArt IS NULL ORDER BY id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = found {
        return Ok(id);
    }
    tx.execute(
        "INSERT INTO AlbumArt (hash, albumArt) VALUES (NULL, NULL)",
        [],
    )?;
    Ok(tx.last_insert_rowid())
}

fn write_performance(tx: &Transaction, track_id: i64, p: &Performance) -> Result<()> {
    // The insert trigger creates the row for new tracks; make sure it exists.
    tx.execute(
        "INSERT OR IGNORE INTO PerformanceData (trackId) VALUES (?1)",
        [track_id],
    )?;
    if let Some(b) = &p.track_data {
        tx.execute(
            "UPDATE PerformanceData SET trackData = ?1 WHERE trackId = ?2",
            params![b, track_id],
        )?;
    }
    if let Some(b) = &p.quick_cues {
        tx.execute(
            "UPDATE PerformanceData SET quickCues = ?1 WHERE trackId = ?2",
            params![b, track_id],
        )?;
    }
    if let Some(b) = &p.loops {
        tx.execute(
            "UPDATE PerformanceData SET loops = ?1 WHERE trackId = ?2",
            params![b, track_id],
        )?;
    }
    if let Some(b) = &p.beat_data {
        tx.execute(
            "UPDATE PerformanceData SET beatData = ?1 WHERE trackId = ?2",
            params![b, track_id],
        )?;
    }
    if let Some(b) = &p.overview {
        tx.execute(
            "UPDATE PerformanceData SET overviewWaveFormData = ?1 WHERE trackId = ?2",
            params![b, track_id],
        )?;
    }
    Ok(())
}

/// Engine's overview waveform for `track`, compressed as Engine stores it:
/// the one OpenCrate made when it analysed the song, else made now from the
/// audio file (decoding it). `None` if the file can't be decoded.
fn overview_blob(track: &Track) -> Option<Vec<u8>> {
    let raw = if track.engine_overview.is_empty() {
        crate::audio::waveform::engine_overview_of_file(Path::new(&track.location)).ok()?
    } else {
        track.engine_overview.clone()
    };
    if raw.is_empty() {
        return None;
    }
    blobs::compress(&raw).ok()
}

/// An existing Engine track that is missing waveform data.
#[derive(Debug, Clone, PartialEq)]
struct WaveGap {
    id: i64,
    /// The source's file for it.
    location: String,
    /// Its overview waveform in the database is missing (and so it isn't
    /// marked analysed): made from the source.
    overview: bool,
    /// Its coloured overview file (`OverviewData/<library id>/<id>.rgb`,
    /// which is what a Denon player draws) is missing: made from the
    /// overview.
    rgb: bool,
}

/// Where Engine keeps a track's coloured overview waveform.
fn rgb_path(library_dir: &Path, library_uuid: &str, track_id: i64) -> std::path::PathBuf {
    library_dir
        .join("Database2/OverviewData")
        .join(library_uuid)
        .join(format!("{track_id}.rgb"))
}

/// Existing tracks Engine hasn't made waveform data for but that have
/// everything else (sample data and a beatgrid): Engine would analyse them
/// when loaded, and a Denon player draws their waveform itself. They get
/// the data and, with an overview, are marked analysed.
fn waveform_gaps(
    conn: &Connection,
    library_dir: &Path,
    library_uuid: &str,
    tracks: &[(i64, String)],
) -> Result<Vec<WaveGap>> {
    let mut stmt = conn.prepare(
        "SELECT IFNULL(t.isAnalyzed, 0) = 0 AND p.overviewWaveFormData IS NULL,
                p.overviewWaveFormData IS NOT NULL
           FROM Track t JOIN PerformanceData p ON p.trackId = t.id
          WHERE t.id = ?1 AND p.trackData IS NOT NULL AND p.beatData IS NOT NULL",
    )?;
    let mut out = Vec::new();
    for (id, location) in tracks {
        let Some((overview, has_overview)) = stmt
            .query_row([id], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?)))
            .optional()?
        else {
            continue;
        };
        let rgb = (overview || has_overview) && !rgb_path(library_dir, library_uuid, *id).exists();
        if overview || rgb {
            out.push(WaveGap {
                id: *id,
                location: location.clone(),
                overview,
                rgb,
            });
        }
    }
    Ok(out)
}

/// Give the gaps their overview waveform in the database; returns how many.
fn fill_missing_waveforms(
    tx: &Transaction,
    gaps: &[WaveGap],
    source: &ParsedLibrary,
) -> Result<usize> {
    let by_path: HashMap<String, &Track> = source
        .tracks
        .iter()
        .map(|(_, t)| (crate::sync::identity::path_key(&t.location), t))
        .collect();
    let mut filled = 0;
    for gap in gaps.iter().filter(|g| g.overview) {
        let Some(track) = by_path.get(&crate::sync::identity::path_key(&gap.location)) else {
            continue;
        };
        let Some(blob) = overview_blob(track) else {
            continue;
        };
        tx.execute(
            "UPDATE PerformanceData SET overviewWaveFormData = ?1 WHERE trackId = ?2",
            params![blob, gap.id],
        )?;
        tx.execute("UPDATE Track SET isAnalyzed = 1 WHERE id = ?1", [gap.id])?;
        filled += 1;
    }
    Ok(filled)
}

/// Write the coloured overview files of tracks `ids` from their overview in
/// the database (after the sync is committed), where a file is missing.
/// Engine rebuilds a missing file itself, so a failure only costs that.
fn write_rgb_files(
    conn: &Connection,
    library_dir: &Path,
    library_uuid: &str,
    ids: &[i64],
) -> usize {
    let mut written = 0;
    for &id in ids {
        let path = rgb_path(library_dir, library_uuid, id);
        if path.exists() {
            continue;
        }
        let blob: Option<Vec<u8>> = conn
            .query_row(
                "SELECT overviewWaveFormData FROM PerformanceData WHERE trackId = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten();
        let Some(raw) = blob.and_then(|b| blobs::uncompress(&b).ok()) else {
            continue;
        };
        let rgb = crate::audio::waveform::engine_rgb_from_overview(&raw);
        let Some(packed) = (!rgb.is_empty())
            .then(|| blobs::compress(&rgb).ok())
            .flatten()
        else {
            continue;
        };
        let result = (|| -> std::io::Result<()> {
            let dir = path.parent().unwrap_or(library_dir);
            std::fs::create_dir_all(dir)?;
            let tmp = path.with_extension("rgb.tmp");
            std::fs::write(&tmp, &packed)?;
            std::fs::rename(&tmp, &path)
        })();
        match result {
            Ok(()) => written += 1,
            Err(e) => log::warn!("couldn't write {}: {e}", path.display()),
        }
    }
    written
}

fn delete_list_tree(tx: &Transaction, state: &TargetState, id: i64) -> Result<()> {
    for child in state.lists.iter().filter(|l| l.parent == id) {
        delete_list_tree(tx, state, child.id)?;
    }
    tx.execute("DELETE FROM PlaylistEntity WHERE listId = ?1", [id])?;
    tx.execute("DELETE FROM Playlist WHERE id = ?1", [id])?;
    Ok(())
}

fn read_entities(tx: &Transaction, uuid: &str, list_id: i64) -> Result<Vec<Entity>> {
    let mut stmt = tx.prepare_cached(
        "SELECT id, trackId, databaseUuid, IFNULL(nextEntityId, 0), IFNULL(membershipReference, 0)
         FROM PlaylistEntity WHERE listId = ?1",
    )?;
    let rows = stmt.query_map([list_id], |r| {
        let db: Option<String> = r.get(2)?;
        Ok(Entity {
            id: r.get(0)?,
            track: r.get(1)?,
            local: db.as_deref() == Some(uuid),
            next: r.get(3)?,
            membership: r.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Make a playlist's direct local entries match `wanted` (Rewrite) or add
/// the missing ones at the end (Merge), then re-link the entry chain.
fn set_direct_entries(
    tx: &Transaction,
    uuid: &str,
    list_id: i64,
    wanted: &[i64],
    mode: SyncMode,
    now: i64,
) -> Result<()> {
    let before = chain_order(&read_entities(tx, uuid, list_id)?);
    let direct: Vec<&Entity> = before
        .iter()
        .filter(|e| e.local && e.membership == 0)
        .collect();
    let present: HashSet<i64> = direct.iter().map(|e| e.track).collect();
    let wanted_set: HashSet<i64> = wanted.iter().copied().collect();

    if mode == SyncMode::Rewrite {
        for e in direct.iter().filter(|e| !wanted_set.contains(&e.track)) {
            tx.execute("DELETE FROM PlaylistEntity WHERE id = ?1", [e.id])?;
        }
    }
    let mut changed = mode == SyncMode::Rewrite;
    for &t in wanted.iter().filter(|t| !present.contains(t)) {
        // An inherited row for this track would violate the one-row-per-
        // track rule; it's rebuilt afterwards anyway.
        tx.execute(
            "DELETE FROM PlaylistEntity WHERE listId = ?1 AND trackId = ?2 AND databaseUuid = ?3",
            params![list_id, t, uuid],
        )?;
        tx.execute(
            "INSERT INTO PlaylistEntity (listId, trackId, databaseUuid, nextEntityId, membershipReference)
             VALUES (?1, ?2, ?3, 0, 0)",
            params![list_id, t, uuid],
        )?;
        changed = true;
    }
    if !changed {
        return Ok(());
    }

    // New chain: other databases' entries in their old order, then direct
    // local entries (Rewrite: in source order; Merge: old order + new), then
    // inherited entries.
    let after = read_entities(tx, uuid, list_id)?;
    let by_track: HashMap<i64, i64> = after
        .iter()
        .filter(|e| e.local && e.membership == 0)
        .map(|e| (e.track, e.id))
        .collect();
    let after_ids: HashSet<i64> = after.iter().map(|e| e.id).collect();
    let mut order: Vec<i64> = before
        .iter()
        .filter(|e| !e.local && after_ids.contains(&e.id))
        .map(|e| e.id)
        .collect();
    match mode {
        SyncMode::Rewrite => order.extend(wanted.iter().filter_map(|t| by_track.get(t))),
        SyncMode::Merge => {
            let mut seen = HashSet::new();
            for e in before
                .iter()
                .filter(|e| e.local && e.membership == 0 && after_ids.contains(&e.id))
            {
                seen.insert(e.track);
                order.push(e.id);
            }
            order.extend(
                wanted
                    .iter()
                    .filter(|t| seen.insert(**t))
                    .filter_map(|t| by_track.get(t)),
            );
        }
    }
    let ordered: HashSet<i64> = order.iter().copied().collect();
    let mut rest: Vec<&Entity> = after.iter().filter(|e| !ordered.contains(&e.id)).collect();
    rest.sort_by_key(|e| e.id);
    order.extend(rest.iter().map(|e| e.id));
    relink(tx, &order)?;
    tx.execute(
        "UPDATE Playlist SET lastEditTime = ?1 WHERE id = ?2",
        params![now, list_id],
    )?;
    Ok(())
}

fn relink(tx: &Transaction, order: &[i64]) -> Result<()> {
    let mut stmt =
        tx.prepare_cached("UPDATE PlaylistEntity SET nextEntityId = ?1 WHERE id = ?2")?;
    for (i, id) in order.iter().enumerate() {
        let next = order.get(i + 1).copied().unwrap_or(0);
        stmt.execute(params![next, id])?;
    }
    Ok(())
}

/// Recompute every parent playlist's inherited entries from the direct
/// entries below it. Only local rows with `membershipReference > 0` change.
fn rebuild_inherited(tx: &Transaction, uuid: &str) -> Result<()> {
    let mut stmt = tx.prepare("SELECT id, IFNULL(parentListId, 0) FROM Playlist")?;
    let lists: Vec<(i64, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
    for &(id, parent) in &lists {
        children.entry(parent).or_default().push(id);
    }
    let mut direct: HashMap<i64, HashSet<i64>> = HashMap::new();
    let mut stmt = tx.prepare(
        "SELECT listId, trackId FROM PlaylistEntity WHERE databaseUuid = ?1 AND IFNULL(membershipReference, 0) = 0",
    )?;
    for row in stmt.query_map([uuid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (l, t) = row?;
        direct.entry(l).or_default().insert(t);
    }

    // subtree(l) = direct(l) ∪ subtree(children); memoised.
    fn subtree(
        l: i64,
        children: &HashMap<i64, Vec<i64>>,
        direct: &HashMap<i64, HashSet<i64>>,
        memo: &mut HashMap<i64, HashSet<i64>>,
        depth: usize,
    ) -> HashSet<i64> {
        if let Some(s) = memo.get(&l) {
            return s.clone();
        }
        let mut s = direct.get(&l).cloned().unwrap_or_default();
        if depth < 64 {
            for &c in children.get(&l).map(Vec::as_slice).unwrap_or_default() {
                s.extend(subtree(c, children, direct, memo, depth + 1));
            }
        }
        memo.insert(l, s.clone());
        s
    }
    let mut memo = HashMap::new();
    for &(list, _) in &lists {
        let mut wanted: HashMap<i64, i64> = HashMap::new();
        for &c in children.get(&list).map(Vec::as_slice).unwrap_or_default() {
            for t in subtree(c, &children, &direct, &mut memo, 0) {
                *wanted.entry(t).or_default() += 1;
            }
        }
        let own = direct.get(&list).cloned().unwrap_or_default();
        wanted.retain(|t, _| !own.contains(t));

        let entities = read_entities(tx, uuid, list)?;
        let current: HashMap<i64, &Entity> = entities
            .iter()
            .filter(|e| e.local && e.membership > 0)
            .map(|e| (e.track, e))
            .collect();
        let mut changed = false;
        for (t, e) in &current {
            match wanted.get(t) {
                None => {
                    tx.execute("DELETE FROM PlaylistEntity WHERE id = ?1", [e.id])?;
                    changed = true;
                }
                Some(&n) if n != e.membership => {
                    tx.execute(
                        "UPDATE PlaylistEntity SET membershipReference = ?1 WHERE id = ?2",
                        params![n, e.id],
                    )?;
                }
                _ => {}
            }
        }
        let mut missing: Vec<(&i64, &i64)> = wanted
            .iter()
            .filter(|(t, _)| !current.contains_key(t))
            .collect();
        missing.sort();
        for (t, n) in &missing {
            tx.execute(
                "INSERT INTO PlaylistEntity (listId, trackId, databaseUuid, nextEntityId, membershipReference)
                 VALUES (?1, ?2, ?3, 0, ?4)",
                params![list, t, uuid, n],
            )?;
            changed = true;
        }
        if changed {
            // Keep the existing order, append new rows at the end.
            let before: Vec<i64> = chain_order(&entities).iter().map(|e| e.id).collect();
            let after = read_entities(tx, uuid, list)?;
            let after_ids: HashSet<i64> = after.iter().map(|e| e.id).collect();
            let mut order: Vec<i64> = before
                .into_iter()
                .filter(|id| after_ids.contains(id))
                .collect();
            let known: HashSet<i64> = order.iter().copied().collect();
            let mut new_ids: Vec<i64> = after
                .iter()
                .map(|e| e.id)
                .filter(|id| !known.contains(id))
                .collect();
            new_ids.sort();
            order.extend(new_ids);
            relink(tx, &order)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

fn resolve(library_dir: &Path, relative: &str) -> String {
    let mut out = PathBuf::new();
    for part in library_dir.join(relative).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

/// Comparison key for paths: case-insensitive, `/`-separated (macOS and
/// Windows file systems are case-insensitive by default).
fn path_key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// `file` relative to `base`, `/`-separated, or `None` if they're on
/// different roots (e.g. different Windows drives).
fn relative_to(base: &Path, file: &Path) -> Option<String> {
    let base: Vec<Component> = base.components().collect();
    let file: Vec<Component> = file.components().collect();
    if base.first() != file.first() {
        return None;
    }
    let common = base.iter().zip(&file).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> =
        std::iter::repeat_n("..".to_string(), base.len() - common).collect();
    parts.extend(
        file[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Some(parts.join("/"))
}

/// macOS external drives live under `/Volumes`.
fn is_on_external_volume(path: &Path) -> bool {
    path.starts_with("/Volumes")
}

fn display_title(track: &Track) -> String {
    match (track.artist.is_empty(), track.title.is_empty()) {
        (false, false) => format!("{} - {}", track.artist, track.title),
        (true, false) => track.title.clone(),
        _ => Path::new(&track.location)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

fn skip(track: &Track, reason: &str) -> Skipped {
    Skipped {
        title: display_title(track),
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cue_selection_filters_what_is_copied() {
        let cue = |slot, ms| Cue {
            slot,
            position_ms: ms,
            name: String::new(),
            color: None,
        };
        let track = Track {
            cues: vec![
                cue(Some(0), 1000.0),
                cue(None, 2000.0),
                cue(Some(1), 3000.0),
            ],
            ..Track::default()
        };
        let with = |sel| SyncOptions {
            cues: sel,
            ..SyncOptions::default()
        };
        assert_eq!(wanted_cues(&track, &with(CueSelection::HotOnly)).len(), 2);
        let mem = wanted_cues(&track, &with(CueSelection::MemoryOnly));
        assert_eq!(mem.len(), 1);
        assert_eq!(mem[0].0, None);
        assert_eq!(wanted_cues(&track, &with(CueSelection::Both)).len(), 3);
        assert_eq!(CueSelection::from_setting("hot"), CueSelection::HotOnly);
        assert_eq!(
            CueSelection::from_setting("memory"),
            CueSelection::MemoryOnly
        );
        assert_eq!(CueSelection::from_setting("both"), CueSelection::Both);
        assert_eq!(CueSelection::from_setting("junk"), CueSelection::Both);
    }

    use super::*;

    fn flac_song(cues: Vec<Cue>) -> Track {
        Track {
            location: "/m/song.flac".into(),
            sample_rate_hz: Some(44_100),
            duration_ms: Some(200_000.0),
            cues,
            ..Track::default()
        }
    }

    fn cue(slot: Option<u8>, ms: f64, name: &str) -> Cue {
        Cue {
            slot,
            position_ms: ms,
            name: name.into(),
            color: Some(Rgb { r: 1, g: 2, b: 3 }),
        }
    }

    #[test]
    fn what_a_player_sends_back_keeps_the_songs_own_cues() {
        let track = flac_song(vec![cue(Some(0), 1000.0, "In"), cue(None, 5000.0, "Mem")]);
        let given = player_performance(&track).unwrap().hot_cues;
        // Players are given the hot cues; the memory cue stays in OpenCrate.
        assert_eq!(given.len(), 1);
        // Untouched: the same cues come back.
        let (cues, loops) = cues_from_player(&track, &given, &[]).unwrap();
        assert_eq!(cues, track.cues);
        assert!(loops.is_empty());
    }

    #[test]
    fn a_player_can_change_the_grid() {
        let mut track = flac_song(vec![]);
        track.beatgrid = vec![BeatMarker {
            position_ms: 100.0,
            bpm: 120.0,
            beats_per_bar: 4,
            beat_number: 1,
        }];
        let sent = player_performance(&track).unwrap().beat_data;
        // The grid it was given comes back unchanged.
        assert!(grid_from_player(&track, &sent).is_none());
        // The player moves the grid 250 ms later.
        let mut moved = track.clone();
        moved.beatgrid[0].position_ms += 250.0;
        let edited = player_performance(&moved).unwrap().beat_data;
        let got = grid_from_player(&track, &edited).unwrap();
        assert_eq!(got.len(), 1);
        assert!((got[0].position_ms - 350.0).abs() < 1.0, "{got:?}");
        assert!((got[0].bpm - 120.0).abs() < 0.01);
    }

    #[test]
    fn a_player_can_add_and_delete_loops() {
        let rate = 44_100.0;
        let mut track = flac_song(vec![]);
        // One loop of OpenCrate's on pad 0 (2 s to 4 s).
        track.loops = vec![Loop {
            slot: Some(0),
            start_ms: 2000.0,
            end_ms: 4000.0,
            name: "Loop 1".into(),
            color: Some(Rgb { r: 1, g: 2, b: 3 }),
        }];
        let sent = player_performance(&track).unwrap();
        assert_eq!(sent.loops.len(), 1);
        // A second loop made on the player (pad 1, 10 s to 12 s).
        let mut loops = sent.loops.clone();
        loops.push((1, "Loop 2".into(), 10.0 * rate, 12.0 * rate, (9, 9, 9)));
        let (_, got) = cues_from_player(&track, &[], &loops).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!((got[1].slot, got[1].name.as_str()), (Some(1), "Loop 2"));
        assert!((got[1].end_ms - 12_000.0).abs() < 0.01);
        // The first one deleted on the player.
        let (_, got) = cues_from_player(&track, &[], &loops[1..]).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "Loop 2");
    }

    #[test]
    fn a_player_can_add_rename_and_delete_cues() {
        let track = flac_song(vec![
            cue(Some(0), 1000.0, "In"),
            cue(Some(1), 9000.0, "Out"),
        ]);
        let mut sent = player_performance(&track).unwrap().hot_cues;
        // Slot 1 deleted, slot 0 renamed, a new cue at 2 s in slot 2.
        sent.retain(|c| c.0 == 0);
        sent[0].1 = "Drop".into();
        sent.push((2, "New".into(), 2.0 * 44_100.0, (9, 9, 9)));
        let (cues, _) = cues_from_player(&track, &sent, &[]).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[0].slot, cues[0].name.as_str()), (Some(0), "Drop"));
        assert_eq!(cues[0].position_ms, 1000.0);
        assert_eq!((cues[1].slot, cues[1].name.as_str()), (Some(2), "New"));
        assert!((cues[1].position_ms - 2000.0).abs() < 0.01);
    }

    #[test]
    fn relative_paths() {
        assert_eq!(
            relative_to(
                Path::new("/Users/me/Music/Engine Library"),
                Path::new("/Users/me/Music/PioneerDJ/a.mp3")
            )
            .as_deref(),
            Some("../PioneerDJ/a.mp3")
        );
        assert_eq!(
            relative_to(
                Path::new("/Volumes/USB/Engine Library"),
                Path::new("/Volumes/USB/Music/a.mp3")
            )
            .as_deref(),
            Some("../Music/a.mp3")
        );
    }

    #[test]
    fn engine_grid_matches_engines_own_conversion() {
        // Demo Track 1: Rekordbox grid at 25 ms, 128 BPM, beat 1; 173 s MP3
        // with a 229-sample offset. Engine's own import wrote markers at
        // -81814 (beat -4) and 7649467 (beat 370).
        let grid = [BeatMarker {
            position_ms: 25.0,
            bpm: 128.0,
            beats_per_bar: 4,
            beat_number: 1,
        }];
        let m = engine_grid(&grid, 44100.0, 229.0, 173);
        assert_eq!(m.len(), 2);
        assert!((m[0].sample_offset - -81814.0).abs() < 1.0, "{:?}", m[0]);
        assert_eq!((m[0].beat_number, m[0].beats_to_next), (-4, 374));
        assert!((m[1].sample_offset - 7649467.0).abs() < 1.0, "{:?}", m[1]);
        assert_eq!(m[1].beat_number, 370);
    }

    #[test]
    fn cues_fill_free_slots_and_skip_duplicates() {
        let existing = vec![HotCue {
            slot: 0,
            label: "A".into(),
            sample_offset: 44100.0,
            color: (1, 2, 3),
        }];
        let wanted = vec![
            (Some(0), 1000.0, "dup".to_string(), DEFAULT_CUE_COLOR), // same position as A
            (Some(0), 5000.0, "moved".to_string(), DEFAULT_CUE_COLOR), // slot 0 taken
            (Some(3), 9000.0, "kept slot".to_string(), DEFAULT_CUE_COLOR),
        ];
        let placed = place_cues(&existing, &wanted, 44100.0, 0.0, false);
        let summary: Vec<(u8, &str)> = placed.iter().map(|c| (c.slot, c.label.as_str())).collect();
        assert_eq!(summary, [(0, "A"), (1, "moved"), (3, "kept slot")]);
    }
}
