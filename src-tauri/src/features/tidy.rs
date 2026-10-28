//! Tidy feature: library cleanup (Health, Genres, Artists, Files).

use std::path::Path;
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

use crate::state::*;
use crate::tag_apply::{STOP, STOP_AND_UNDO, engine_for, rekordbox_for};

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
    blocking(move || {
        // The library may have changed since the preview (e.g. edited in
        // Rekordbox meanwhile): re-read it (free when unchanged) and leave
        // out changes whose previewed value it no longer shows.
        let (now, _) = load_for_tidy(&app, &source)?;
        crate::tag_apply::apply(
            &app,
            fixes,
            &label,
            crate::tag_apply::Context {
                current: Some(now),
                source_name: source_name(&source),
                engine_dir: engine_for(&source),
                rekordbox_db: rekordbox_for(&source),
            },
        )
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

/// The app a Tidy source belongs to, for messages.
fn source_name(source: &SourceSpec) -> &'static str {
    match source {
        SourceSpec::RekordboxDb { .. } | SourceSpec::RekordboxXml { .. } => "Rekordbox",
        SourceSpec::EngineDj { .. } => "Engine DJ",
    }
}
