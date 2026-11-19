//! Writing tag changes (title, artist, genre, ...) into audio files, Engine
//! DJ's library and (setting) Rekordbox's, each with a backup that can be
//! undone. Shared by Tidy's fixes and by editing a track's info by hand, so
//! both have the same safety.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use krate_core::cleanup::TrackFix;
use krate_core::convert;
use krate_core::model::ParsedLibrary;
use krate_core::parsers::{SourceSpec, engine_dj};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::features::settings::*;
use crate::state::*;

pub(crate) const KEEP_GOING: u8 = 0;

pub(crate) const STOP: u8 = 1;

pub(crate) const STOP_AND_UNDO: u8 = 2;

/// The Engine library to keep in step with tag changes: the one being
/// tidied if it's an Engine library, else this computer's default one.
pub(crate) fn engine_for(source: &SourceSpec) -> Option<PathBuf> {
    match source {
        SourceSpec::EngineDj { path: Some(p) } => Some(PathBuf::from(p)),
        _ => engine_dj::detect(),
    }
}

/// The Rekordbox database to write tag changes into: the one being tidied
/// if it's a Rekordbox library, else this computer's default one.
pub(crate) fn rekordbox_for(source: &SourceSpec) -> Option<PathBuf> {
    match source {
        SourceSpec::RekordboxDb { path: Some(p) } => Some(PathBuf::from(p)),
        _ => krate_core::parsers::rekordbox_db::detect().map(|l| l.db_path),
    }
}

/// Progress of a run (`apply-progress` events).
#[derive(Clone, Serialize)]
struct Progress {
    done: usize,
    total: usize,
}

/// What a run needs to know about where the changes come from.
pub(crate) struct Context<'a> {
    /// The library the changes were previewed against (re-read, so changes
    /// whose previewed value it no longer shows are left out); `None` when
    /// there is none to check.
    pub current: Option<Arc<ParsedLibrary>>,
    /// The app the library belongs to, for messages.
    pub source_name: &'a str,
    /// The Engine DJ library to update too (None: not on this computer).
    pub engine_dir: Option<PathBuf>,
    /// The Rekordbox database to update too (None: not on this computer).
    pub rekordbox_db: Option<PathBuf>,
}

/// Like [`apply`], and then also update OpenCrate's own library rows for
/// every file that was actually written (for Tidy on OpenCrate's own
/// library, where the library itself is one of the places that must stay in
/// step). Files that failed, and runs stopped with "undo", change nothing.
///
/// The change set is marked `own_library`, so `undo_change_set` puts these
/// rows' old values back too.
pub(crate) fn apply_with_own(
    app: &AppHandle,
    fixes: Vec<TrackFix>,
    label: &str,
    ctx: Context<'_>,
) -> CmdResult<krate_core::cleanup::apply::ChangeSet> {
    let mut set = apply(app, fixes, label, ctx)?;
    if set.undone_at.is_none() {
        // (location, [(field, new value)]) for the files that were written.
        let changes: Vec<(String, Vec<(krate_core::cleanup::Field, String)>)> = set
            .entries
            .iter()
            .filter(|e| e.applied())
            .map(|e| {
                (
                    e.location.clone(),
                    e.changes
                        .iter()
                        .map(|c| (c.field, c.after.clone()))
                        .collect(),
                )
            })
            .collect();
        if !changes.is_empty() {
            // The library lock is held only for this call.
            let n = locked(&app.state::<AppState>())?.own_apply_field_changes(&changes)?;
            log::info!("Tidy \"{label}\": {n} songs updated in OpenCrate's library");
        }
        set.mark_own_library()?;
    }
    Ok(set)
}

/// Write `fixes` into the audio files, Engine DJ and (if enabled in
/// Settings) Rekordbox, as one undoable change set named `label`. Blocking:
/// call it from `blocking`. Emits `apply-progress`.
pub(crate) fn apply(
    app: &AppHandle,
    fixes: Vec<TrackFix>,
    label: &str,
    ctx: Context<'_>,
) -> CmdResult<krate_core::cleanup::apply::ChangeSet> {
    let root = tag_backups_root(app)?;
    let backups = backups_root(app)?;
    let settings = get_settings(app.state::<AppState>())?;
    let mode = settings.file_backup_mode;
    let write_rekordbox = settings.write_rekordbox_db;
    let write_engine = settings.write_engine_db;
    let stop = app.state::<AppState>().apply_stop.clone();
    stop.store(KEEP_GOING, Ordering::SeqCst);

    // Never touch library files on external drives (USB sticks).
    if let Some(f) = fixes.iter().find(|f| f.location.starts_with("/Volumes/")) {
        return Err(CommandError(format!(
            "{} is on an external drive; OpenCrate only changes files on this computer",
            f.location
        )));
    }
    let (fixes, stale) = match &ctx.current {
        Some(now) => krate_core::cleanup::apply::still_current(fixes, now),
        None => (fixes, Vec::new()),
    };
    if fixes.is_empty() && !stale.is_empty() {
        return Err(CommandError(format!(
            "Nothing was written: {} changed in {} since the preview. Scan again to see the current values.",
            if stale.len() == 1 {
                "this track was".to_string()
            } else {
                format!("these {} values were", stale.len())
            },
            ctx.source_name
        )));
    }
    let mut engine_dir = if write_engine { ctx.engine_dir } else { None };
    // Libraries whose app is open: the track info waits and is written when
    // the app closes (the audio files are changed now).
    let mut queue_engine = false;
    let mut queue_rekordbox = false;
    // Refuse before changing any file if Engine has these tracks but is
    // open: files and Engine must not end up out of step.
    if let Some(dir) = &engine_dir {
        let locations: Vec<String> = fixes.iter().map(|f| f.location.clone()).collect();
        if convert::engine_dj::count_tracks(dir, &locations).unwrap_or(0) > 0
            && convert::engine_dj::is_engine_running()
        {
            if crate::push::target_of(app, krate_core::model::SourceKind::EngineDj).is_some() {
                queue_engine = true;
                engine_dir = None;
            } else {
                return Err(CommandError(
                    "Engine DJ is open. Close it so OpenCrate can update it too, then apply again."
                        .into(),
                ));
            }
        }
    }
    let mut rekordbox_db = if write_rekordbox {
        ctx.rekordbox_db
    } else {
        None
    };
    if let Some(db) = &rekordbox_db {
        let locations: Vec<String> = fixes.iter().map(|f| f.location.clone()).collect();
        if convert::rekordbox_db::count_tracks(db, &locations).unwrap_or(0) > 0 && rbox_running() {
            if crate::push::target_of(app, krate_core::model::SourceKind::RekordboxDb).is_some() {
                queue_rekordbox = true;
            } else {
                return Err(CommandError(
                "Rekordbox is open. Close it so OpenCrate can update it too, then apply again. \
                 (Or turn off writing to Rekordbox in Settings and use Reload Tag.)"
                    .into(),
            ));
            }
        }
    }
    if queue_rekordbox {
        rekordbox_db = None;
    }
    let targets = || krate_core::cleanup::apply::Targets {
        engine: engine_dir
            .as_deref()
            .map(|dir| krate_core::cleanup::apply::EngineTarget {
                library_dir: dir,
                backups_root: &backups,
            }),
        rekordbox: rekordbox_db
            .as_deref()
            .map(|db| krate_core::cleanup::apply::RekordboxTarget {
                db_path: db,
                backups_root: &backups,
            }),
    };
    let mut last = std::time::Instant::now();
    let mut set = krate_core::cleanup::apply::apply(
        &fixes,
        label,
        mode,
        &root,
        targets(),
        |done, total| {
            if done == total || last.elapsed().as_millis() >= 100 {
                last = std::time::Instant::now();
                let _ = app.emit("apply-progress", Progress { done, total });
            }
        },
        || stop.load(Ordering::SeqCst) != KEEP_GOING,
    )?;
    if !stale.is_empty() {
        set.note_stale(stale)?;
    }
    log::info!("Tidy \"{label}\": {} files changed", set.entries.len());
    // Keep the number of library backups in check, as other writes do.
    if let Some(dir) = &engine_dir {
        let target = krate_core::backup::Target::EngineDj {
            library_dir: dir.clone(),
        };
        let _ = krate_core::backup::prune(&target, &backups, BACKUPS_TO_KEEP);
    }
    if let Some(db) = &rekordbox_db {
        let target = krate_core::backup::Target::RekordboxDb {
            db_path: db.clone(),
        };
        let _ = krate_core::backup::prune(&target, &backups, BACKUPS_TO_KEEP);
    }
    if queue_engine || queue_rekordbox {
        let updates: Vec<convert::engine_dj::MetadataUpdate> = set
            .entries
            .iter()
            .filter(|e| e.applied())
            .map(|e| convert::engine_dj::MetadataUpdate {
                location: e.location.clone(),
                fields: e
                    .changes
                    .iter()
                    .map(|c| (c.field, c.after.clone()))
                    .collect(),
                file_bytes: e.new_size,
            })
            .collect();
        if !updates.is_empty() && stop.load(Ordering::SeqCst) != STOP_AND_UNDO {
            use krate_core::model::SourceKind;
            if queue_engine {
                crate::push::queue_tags(app, SourceKind::EngineDj, &updates);
            }
            if queue_rekordbox {
                crate::push::queue_tags(app, SourceKind::RekordboxDb, &updates);
            }
        }
    }
    if stop.load(Ordering::SeqCst) == STOP_AND_UNDO {
        krate_core::cleanup::apply::undo(&set, targets())?;
        // Re-read it, now marked as undone.
        let undone = krate_core::cleanup::apply::list(&root)?
            .into_iter()
            .find(|s| s.dir == set.dir)
            .unwrap_or(set);
        return Ok(undone);
    }
    Ok(set)
}
