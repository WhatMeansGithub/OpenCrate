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

/// Like [`load_for_tidy`] for the library Tidy was asked to work on:
/// `Some` = a Rekordbox / Engine DJ library, `None` = OpenCrate's own library
/// (every song once, whichever app it came from). The own library is cheap to
/// read, so it isn't cached.
pub(crate) fn load_for_tidy_opt(
    app: &AppHandle,
    source: &Option<SourceSpec>,
) -> CmdResult<(Arc<ParsedLibrary>, Vec<PendingTrack>)> {
    match source {
        Some(s) => load_for_tidy(app, s),
        None => {
            // Take the library lock only for this call.
            let lib = Arc::new(locked(&app.state::<AppState>())?.own_parsed()?);
            let pending = krate_core::cleanup::apply::pending(&tag_backups_root(app)?, &lib)?;
            if pending.is_empty() {
                return Ok((lib, pending));
            }
            let overlaid = krate_core::cleanup::apply::overlay(&lib, &pending);
            Ok((Arc::new(overlaid), pending))
        }
    }
}

/// The tracks "waiting for Reload Tag" for `source`. For OpenCrate's own
/// library that is about Rekordbox not showing the changes yet, so it is
/// worked out against this computer's default Rekordbox library (empty if
/// there is none).
fn pending_of(app: &AppHandle, source: &Option<SourceSpec>) -> CmdResult<Vec<PendingTrack>> {
    match source {
        Some(s) => Ok(load_for_tidy(app, s)?.1),
        None => {
            let default = SourceSpec::RekordboxDb { path: None };
            if rekordbox_for(&default).is_none() {
                return Ok(Vec::new());
            }
            Ok(load_for_tidy(app, &default)?.1)
        }
    }
}

/// Tracks whose files have changes from Tidy that `source` doesn't show yet
/// (`None`: OpenCrate's library, checked against the default Rekordbox).
#[tauri::command]
pub async fn tidy_pending(
    app: AppHandle,
    source: Option<SourceSpec>,
) -> CmdResult<Vec<PendingTrack>> {
    blocking(move || pending_of(&app, &source)).await
}

/// Save an M3U8 playlist of the tracks waiting for "Reload Tag", for
/// importing into Rekordbox. Returns how many tracks it lists.
#[tauri::command]
pub async fn export_pending_playlist(
    app: AppHandle,
    source: Option<SourceSpec>,
    dest: String,
) -> CmdResult<usize> {
    blocking(move || {
        let pending = pending_of(&app, &source)?;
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
pub async fn tidy_rekordbox_cloud_sync(source: Option<SourceSpec>) -> CmdResult<bool> {
    // `None` (OpenCrate's library) checks this computer's default Rekordbox.
    let source = source.unwrap_or(SourceSpec::RekordboxDb { path: None });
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
    source: Option<SourceSpec>,
    fixes: Vec<Fix>,
) -> CmdResult<Vec<TrackFix>> {
    blocking(move || {
        let (lib, _) = load_for_tidy_opt(&app, &source)?;
        Ok(cleanup::scan_all(&fixes, &lib))
    })
    .await
}

/// Distinct values of a field (e.g. genres) with track counts.
#[tauri::command]
pub async fn cleanup_values(
    app: AppHandle,
    source: Option<SourceSpec>,
    field: Field,
) -> CmdResult<Vec<ValueCount>> {
    blocking(move || {
        let (lib, _) = load_for_tidy_opt(&app, &source)?;
        Ok(cleanup::values(field, &lib))
    })
    .await
}

/// Changes a rename/merge (or, with empty `to`, removal) of values would make.
#[tauri::command]
pub async fn cleanup_rename(
    app: AppHandle,
    source: Option<SourceSpec>,
    field: Field,
    from: Vec<String>,
    to: String,
) -> CmdResult<Vec<TrackFix>> {
    blocking(move || {
        let (lib, _) = load_for_tidy_opt(&app, &source)?;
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
pub async fn health_check(app: AppHandle, source: Option<SourceSpec>) -> CmdResult<HealthReport> {
    blocking(move || {
        let lib = match &source {
            Some(s) => load_cached(&app, s)?,
            None => load_for_tidy_opt(&app, &None)?.0,
        };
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
    source: Option<SourceSpec>,
    fixes: Vec<TrackFix>,
    label: String,
) -> CmdResult<krate_core::cleanup::apply::ChangeSet> {
    if matches!(source, Some(SourceSpec::RekordboxXml { .. })) {
        return Err(CommandError(
            "Tidy doesn't change Rekordbox XML libraries".into(),
        ));
    }
    blocking(move || {
        // The library may have changed since the preview (e.g. edited in
        // Rekordbox meanwhile): re-read it (free when unchanged) and leave
        // out changes whose previewed value it no longer shows.
        let (now, _) = load_for_tidy_opt(&app, &source)?;
        // `None` = OpenCrate's library: the DJ apps are their default
        // libraries, and OpenCrate's own rows are updated too.
        let spec = source
            .clone()
            .unwrap_or(SourceSpec::EngineDj { path: None });
        let rb_spec = source
            .clone()
            .unwrap_or(SourceSpec::RekordboxDb { path: None });
        let ctx = crate::tag_apply::Context {
            current: Some(now),
            source_name: source_name(&source),
            engine_dir: engine_for(&spec),
            rekordbox_db: rekordbox_for(&rb_spec),
        };
        if source.is_none() {
            crate::tag_apply::apply_with_own(&app, fixes, &label, ctx)
        } else {
            crate::tag_apply::apply(&app, fixes, &label, ctx)
        }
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
fn source_name(source: &Option<SourceSpec>) -> &'static str {
    match source {
        None => "OpenCrate",
        Some(SourceSpec::RekordboxDb { .. } | SourceSpec::RekordboxXml { .. }) => "Rekordbox",
        Some(SourceSpec::EngineDj { .. }) => "Engine DJ",
    }
}

// ---- duplicate files (docs/design/duplicate-files.md, step 1: read-only) ----

static DUP_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Find files that are byte-for-byte identical, across every library on this
/// computer. Reads files only. Emits `dup-progress`.
#[tauri::command]
pub async fn find_duplicate_files(
    app: AppHandle,
) -> CmdResult<Vec<krate_core::library::dupfiles::DupGroup>> {
    use krate_core::library::dupfiles;
    blocking(move || {
        DUP_STOP.store(false, Ordering::SeqCst);
        // Library lock only to read the list and the cache.
        let (mut files, cache) = {
            let state = app.state::<AppState>();
            let lib = locked(&state)?;
            (lib.dup_files()?, lib.cached_hashes()?)
        };
        let mut last = std::time::Instant::now();
        let run = dupfiles::hash_files(&mut files, &cache, &DUP_STOP, |done, total| {
            if done == total || last.elapsed().as_millis() >= 100 {
                last = std::time::Instant::now();
                let _ = app.emit("dup-progress", Progress { done, total });
            }
        });
        if !run.fresh.is_empty() {
            let state = app.state::<AppState>();
            locked(&state)?.store_hashes(&run.fresh)?;
        }
        if run.stopped {
            return Err(CommandError("Stopped".into()));
        }
        Ok(dupfiles::groups(files))
    })
    .await
}

/// Stop a running duplicate search.
#[tauri::command]
pub fn stop_duplicate_search() {
    DUP_STOP.store(true, Ordering::SeqCst);
}

#[derive(Serialize)]
pub struct DupRemoveResult {
    #[serde(flatten)]
    report: krate_core::library::dupfiles::DupRemoveReport,
    /// Files moved to the Trash.
    trashed: Vec<String>,
    /// Files left in place, with the reason (changed since the search, couldn't be trashed).
    skipped: Vec<(String, String)>,
    /// Where the record and a copy of OpenCrate's library before the change are.
    record_folder: String,
}

/// Remove duplicates from OpenCrate's own library and move the extra files
/// no library lists any more to the Trash (step 2, docs/design/duplicate-files.md).
/// Rekordbox and Engine DJ libraries are not touched; files they list stay.
#[tauri::command]
pub async fn remove_duplicate_files(
    app: AppHandle,
    items: Vec<krate_core::library::dupfiles::DupRemoval>,
) -> CmdResult<DupRemoveResult> {
    use krate_core::library::dupfiles;
    blocking(move || {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let folder = data_dir(&app)?
            .join("duplicate-sets")
            .join(stamp.to_string());
        // Copy of the library first, then the change (one transaction).
        let report = {
            let state = app.state::<AppState>();
            let mut lib = locked(&state)?;
            lib.snapshot_to(&folder.join("krate-before.db"))?;
            lib.remove_duplicates_in_own(&items)?
        };
        // Files last, and only ones still identical to the kept file.
        let mut trashed = Vec::new();
        let mut skipped = Vec::new();
        for item in &items {
            for extra in &item.remove_paths {
                if !report.unused.contains(extra) {
                    continue;
                }
                if !dupfiles::same_content(&item.keep_path, extra) {
                    skipped.push((extra.clone(), "no longer identical to the kept file".into()));
                    continue;
                }
                match dupfiles::trash_file(extra) {
                    Ok(()) => trashed.push(extra.clone()),
                    Err(e) => skipped.push((extra.clone(), e.to_string())),
                }
            }
        }
        for extra in report.still_listed.iter() {
            skipped.push((
                extra.clone(),
                "still listed by Rekordbox or Engine DJ".into(),
            ));
        }
        let record = serde_json::json!({
            "when": stamp, "items": items, "trashed": trashed, "skipped": skipped,
        });
        let _ = std::fs::write(
            folder.join("record.json"),
            serde_json::to_string_pretty(&record).unwrap_or_default(),
        );
        log::info!(
            "duplicate files: {} moved to the Trash, {} left in place",
            trashed.len(),
            skipped.len()
        );
        Ok(DupRemoveResult {
            report,
            trashed,
            skipped,
            record_folder: folder.to_string_lossy().into_owned(),
        })
    })
    .await
}
