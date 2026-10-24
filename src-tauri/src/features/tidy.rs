//! Tidy feature: library cleanup (Health, Genres, Artists, Files).

use krate_core::parsers::engine_dj;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use krate_core::cleanup::apply::PendingTrack;
use krate_core::cleanup::{self, Field, Fix, TrackFix, ValueCount};
use krate_core::convert::{self};
use krate_core::health::{self, HealthReport};
use krate_core::model::ParsedLibrary;
use krate_core::parsers::{self, SourceSpec};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::features::settings::*;
use crate::state::*;

/// Parse `source`, reusing the cached result while its files are unchanged.
pub(crate) fn load_cached(app: &AppHandle, source: &SourceSpec) -> CmdResult<Arc<ParsedLibrary>> {
    let state = app.state::<AppState>();
    let fingerprint = parsers::source_fingerprint(source)
        .ok_or_else(|| CommandError("library not found".into()))?;
    if let Ok(cache) = state.parsed.lock()
        && let Some((spec, fp, lib)) = cache.as_ref()
        && spec == source
        && *fp == fingerprint
    {
        return Ok(lib.clone());
    }
    let lib = Arc::new(parsers::load(source)?);
    if let Ok(mut cache) = state.parsed.lock() {
        *cache = Some((source.clone(), fingerprint, lib.clone()));
    }
    Ok(lib)
}

/// `source` as Tidy should see it: with tag changes OpenCrate already wrote
/// into the files but the library doesn't show yet (Rekordbox before
/// "Reload Tag") applied on top, so fixed tracks don't come up again.
pub(crate) fn load_for_tidy(
    app: &AppHandle,
    source: &SourceSpec,
) -> CmdResult<(Arc<ParsedLibrary>, Vec<PendingTrack>)> {
    let lib = load_cached(app, source)?;
    let pending = krate_core::cleanup::apply::pending(&tag_backups_root(app)?, &lib)?;
    if pending.is_empty() {
        return Ok((lib, pending));
    }
    let overlaid = krate_core::cleanup::apply::overlay(&lib, &pending);
    Ok((Arc::new(overlaid), pending))
}

/// Tracks whose files have changes from Tidy that `source` doesn't show yet.
#[tauri::command]
pub async fn tidy_pending(app: AppHandle, source: SourceSpec) -> CmdResult<Vec<PendingTrack>> {
    blocking(move || Ok(load_for_tidy(&app, &source)?.1)).await
}

/// Save an M3U8 playlist of the tracks waiting for "Reload Tag", for
/// importing into Rekordbox. Returns how many tracks it lists.
#[tauri::command]
pub async fn export_pending_playlist(
    app: AppHandle,
    source: SourceSpec,
    dest: String,
) -> CmdResult<usize> {
    blocking(move || {
        let (_, pending) = load_for_tidy(&app, &source)?;
        let locations: Vec<String> = pending.into_iter().map(|p| p.location).collect();
        krate_core::cleanup::apply::write_m3u8(
            Path::new(&dest),
            "OpenCrate - Reload Tag",
            &locations,
        )?;
        Ok(locations.len())
    })
    .await
}

/// Whether the Rekordbox library Tidy writes into uses Cloud Library Sync
/// (false without one). Read-only.
#[tauri::command]
pub async fn tidy_rekordbox_cloud_sync(source: SourceSpec) -> CmdResult<bool> {
    blocking(move || match rekordbox_for(&source) {
        Some(db) => Ok(convert::rekordbox_db::uses_cloud_library_sync(&db)?),
        None => Ok(false),
    })
    .await
}

/// Write the changes waiting for "Reload Tag" straight into Rekordbox's
/// database (after a backup).
#[tauri::command]
pub async fn push_pending_to_rekordbox(
    app: AppHandle,
    source: SourceSpec,
) -> CmdResult<krate_core::cleanup::apply::EngineOutcome> {
    let backups = backups_root(&app)?;
    let root = tag_backups_root(&app)?;
    blocking(move || {
        let db = rekordbox_for(&source)
            .ok_or_else(|| CommandError("no Rekordbox library found on this computer".into()))?;
        if rbox_running() {
            return Err(CommandError(
                "Rekordbox is open. Close it so OpenCrate can write the changes into it.".into(),
            ));
        }
        let (_, pending) = load_for_tidy(&app, &source)?;
        let target = krate_core::cleanup::apply::RekordboxTarget {
            db_path: &db,
            backups_root: &backups,
        };
        Ok(krate_core::cleanup::apply::push_pending_to_rekordbox(
            &root, &pending, &target,
        )?)
    })
    .await
}

/// Tracks the given fixes would change (applied in combination), with the
/// proposed changes. Read-only.
#[tauri::command]
pub async fn cleanup_scan(
    app: AppHandle,
    source: SourceSpec,
    fixes: Vec<Fix>,
) -> CmdResult<Vec<TrackFix>> {
    blocking(move || {
        let (lib, _) = load_for_tidy(&app, &source)?;
        Ok(cleanup::scan_all(&fixes, &lib))
    })
    .await
}

/// Distinct values of a field (e.g. genres) with track counts.
#[tauri::command]
pub async fn cleanup_values(
    app: AppHandle,
    source: SourceSpec,
    field: Field,
) -> CmdResult<Vec<ValueCount>> {
    blocking(move || {
        let (lib, _) = load_for_tidy(&app, &source)?;
        Ok(cleanup::values(field, &lib))
    })
    .await
}

/// Changes a rename/merge (or, with empty `to`, removal) of values would make.
#[tauri::command]
pub async fn cleanup_rename(
    app: AppHandle,
    source: SourceSpec,
    field: Field,
    from: Vec<String>,
    to: String,
) -> CmdResult<Vec<TrackFix>> {
    blocking(move || {
        let (lib, _) = load_for_tidy(&app, &source)?;
        Ok(cleanup::rename(field, &from, &to, &lib))
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Progress {
    done: usize,
    total: usize,
}

/// Health check over a library's audio files. Emits `health-progress`.
#[tauri::command]
pub async fn health_check(app: AppHandle, source: SourceSpec) -> CmdResult<HealthReport> {
    blocking(move || {
        let lib = load_cached(&app, &source)?;
        let mut last = std::time::Instant::now();
        Ok(health::check(&lib, |done, total| {
            // Throttle events to ~10/s; always send the final one.
            if done == total || last.elapsed().as_millis() >= 100 {
                last = std::time::Instant::now();
                let _ = app.emit("health-progress", Progress { done, total });
            }
        }))
    })
    .await
}

/// Write the given changes (already filtered to what the user selected)
/// into the audio files, Engine DJ and (if enabled) Rekordbox. Emits
/// `apply-progress`.
#[tauri::command]
pub async fn cleanup_apply(
    app: AppHandle,
    source: SourceSpec,
    fixes: Vec<TrackFix>,
    label: String,
) -> CmdResult<krate_core::cleanup::apply::ChangeSet> {
    if matches!(source, SourceSpec::RekordboxXml { .. }) {
        return Err(CommandError(
            "Tidy doesn't change Rekordbox XML libraries".into(),
        ));
    }
    let root = tag_backups_root(&app)?;
    let backups = backups_root(&app)?;
    let settings = get_settings(app.state::<AppState>())?;
    let mode = settings.file_backup_mode;
    let write_rekordbox = settings.write_rekordbox_db;
    let write_engine = settings.write_engine_db;
    let stop = app.state::<AppState>().apply_stop.clone();
    stop.store(KEEP_GOING, Ordering::SeqCst);
    blocking(move || {
        // Never touch library files on external drives (USB sticks).
        if let Some(f) = fixes.iter().find(|f| f.location.starts_with("/Volumes/")) {
            return Err(CommandError(format!(
                "{} is on an external drive; Tidy only changes files on this computer",
                f.location
            )));
        }
        // The library may have changed since the preview (e.g. edited in
        // Rekordbox meanwhile): re-read it (free when unchanged) and leave
        // out changes whose previewed value it no longer shows.
        let (now, _) = load_for_tidy(&app, &source)?;
        let (fixes, stale) = krate_core::cleanup::apply::still_current(fixes, &now);
        if fixes.is_empty() && !stale.is_empty() {
            return Err(CommandError(format!(
                "Nothing was written: {} changed in {} since the preview. Scan again to see the current values.",
                if stale.len() == 1 { "this track was".to_string() } else { format!("these {} values were", stale.len()) },
                source_name(&source)
            )));
        }
        let engine_dir = if write_engine {
            engine_for(&source)
        } else {
            None
        };
        // Refuse before changing any file if Engine has these tracks but is
        // open: files and Engine must not end up out of step.
        if let Some(dir) = &engine_dir {
            let locations: Vec<String> = fixes.iter().map(|f| f.location.clone()).collect();
            if convert::engine_dj::count_tracks(dir, &locations).unwrap_or(0) > 0
                && convert::engine_dj::is_engine_running()
            {
                return Err(CommandError(
                    "Engine DJ is open. Close it so OpenCrate can update it too, then apply again."
                        .into(),
                ));
            }
        }
        let rekordbox_db = if write_rekordbox {
            rekordbox_for(&source)
        } else {
            None
        };
        if let Some(db) = &rekordbox_db {
            let locations: Vec<String> = fixes.iter().map(|f| f.location.clone()).collect();
            if convert::rekordbox_db::count_tracks(db, &locations).unwrap_or(0) > 0
                && rbox_running()
            {
                return Err(CommandError(
                    "Rekordbox is open. Close it so OpenCrate can update it too, then apply again. \
                     (Or turn off writing to Rekordbox in Settings and use Reload Tag.)"
                        .into(),
                ));
            }
        }
        let targets = || krate_core::cleanup::apply::Targets {
            engine: engine_dir
                .as_deref()
                .map(|dir| krate_core::cleanup::apply::EngineTarget {
                    library_dir: dir,
                    backups_root: &backups,
                }),
            rekordbox: rekordbox_db.as_deref().map(|db| {
                krate_core::cleanup::apply::RekordboxTarget {
                    db_path: db,
                    backups_root: &backups,
                }
            }),
        };
        let mut last = std::time::Instant::now();
        let mut set = krate_core::cleanup::apply::apply(
            &fixes,
            &label,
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
    })
    .await
}

/// Ask a running Tidy apply to stop after the current file; with `undo`,
/// also restore the files it already changed.
#[tauri::command]
pub fn stop_apply(state: State<'_, AppState>, undo: bool) {
    state
        .apply_stop
        .store(if undo { STOP_AND_UNDO } else { STOP }, Ordering::SeqCst);
}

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

/// The app a Tidy source belongs to, for messages.
fn source_name(source: &SourceSpec) -> &'static str {
    match source {
        SourceSpec::RekordboxDb { .. } | SourceSpec::RekordboxXml { .. } => "Rekordbox",
        SourceSpec::EngineDj { .. } => "Engine DJ",
    }
}
