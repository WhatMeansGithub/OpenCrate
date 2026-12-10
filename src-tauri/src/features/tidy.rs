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

/// Health check over a library's audio files, including the fake-lossless
/// sound check. Emits `health-progress`.
#[tauri::command]
pub async fn health_check(app: AppHandle, source: Option<SourceSpec>) -> CmdResult<HealthReport> {
    blocking(move || {
        let lib = match &source {
            Some(s) => load_cached(&app, s)?,
            None => load_for_tidy_opt(&app, &None)?.0,
        };
        // Fake-lossless results kept from earlier runs: only new or changed
        // lossless files are decoded again.
        let cache = {
            let state = app.state::<AppState>();
            locked(&state)?.cached_sound()?
        };
        let mut last = std::time::Instant::now();
        let (report, fresh) = health::check_with(&lib, Some(&cache), |done, total| {
            // Throttle events to ~10/s; always send the final one.
            if done == total || last.elapsed().as_millis() >= 100 {
                last = std::time::Instant::now();
                let _ = app.emit("health-progress", Progress { done, total });
            }
        });
        if !fresh.is_empty() {
            let state = app.state::<AppState>();
            locked(&state)?.store_sound(&fresh)?;
        }
        Ok(report)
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
    if matches!(
        source,
        Some(SourceSpec::RekordboxXml { .. } | SourceSpec::TraktorNml { .. })
    ) {
        return Err(CommandError(
            "Tidy doesn't change Rekordbox XML or Traktor libraries".into(),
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
        Some(SourceSpec::TraktorNml { .. }) => "Traktor",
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
    /// Engine DJ: what changed there (`None` if it wasn't asked for).
    engine: Option<krate_core::convert::engine_remove::EngineRemoveReport>,
    /// Rekordbox: what changed there (`None` if it wasn't asked for).
    rekordbox: Option<krate_core::convert::rekordbox_remove::RekordboxRemoveReport>,
    /// Files moved to the Trash.
    trashed: Vec<String>,
    /// Files left in place, with the reason (changed since the search, couldn't be trashed).
    skipped: Vec<(String, String)>,
    /// Where the record and a copy of OpenCrate's library before the change are.
    record_folder: String,
}

/// What Engine DJ would do for these removals (reads only). `None` if Engine
/// DJ has no library on this computer.
#[tauri::command]
pub async fn engine_duplicates_preview(
    app: AppHandle,
    items: Vec<krate_core::library::dupfiles::DupRemoval>,
) -> CmdResult<Option<krate_core::convert::engine_remove::EngineRemoveReport>> {
    blocking(move || {
        if !engine_follows(&app)? {
            return Ok(None);
        }
        let Some(dir) = krate_core::parsers::engine_dj::detect() else {
            return Ok(None);
        };
        Ok(Some(krate_core::convert::engine_remove::preview(
            &dir, &items,
        )?))
    })
    .await
}

/// Whether Engine DJ's library is kept in step (Settings → "Where Tidy writes
/// its changes", on by default): the same switch every Tidy tool follows.
fn engine_follows(app: &AppHandle) -> CmdResult<bool> {
    let state = app.state::<AppState>();
    let lib = locked(&state)?;
    Ok(lib
        .setting(crate::features::settings::WRITE_ENGINE_DB)?
        .as_deref()
        != Some("0"))
}

/// Same for Rekordbox's library ("write into Rekordbox", on by default).
fn rekordbox_follows(app: &AppHandle) -> CmdResult<bool> {
    let state = app.state::<AppState>();
    let lib = locked(&state)?;
    Ok(lib
        .setting(crate::features::settings::WRITE_REKORDBOX_DB)?
        .as_deref()
        != Some("0"))
}

/// What Rekordbox would do for these removals (reads only). `None` if it
/// isn't kept in step or has no library here.
#[tauri::command]
pub async fn rekordbox_duplicates_preview(
    app: AppHandle,
    items: Vec<krate_core::library::dupfiles::DupRemoval>,
) -> CmdResult<Option<krate_core::convert::rekordbox_remove::RekordboxRemoveReport>> {
    blocking(move || {
        if !rekordbox_follows(&app)? {
            return Ok(None);
        }
        let Some(lib) = krate_core::parsers::rekordbox_db::detect() else {
            return Ok(None);
        };
        Ok(Some(krate_core::convert::rekordbox_remove::preview(
            &lib.db_path,
            &items,
        )?))
    })
    .await
}

fn dup_sets_root(app: &AppHandle) -> CmdResult<std::path::PathBuf> {
    Ok(data_dir(app)?.join("duplicate-sets"))
}

/// Remove duplicates from OpenCrate's own library and, if `engine`, from
/// Engine DJ's library; then move the extra files no library lists any more
/// to the Trash (docs/design/duplicate-files.md). Rekordbox isn't changed;
/// files it lists stay. Everything is recorded so it can be undone.
#[tauri::command]
pub async fn remove_duplicate_files(
    app: AppHandle,
    items: Vec<krate_core::library::dupfiles::DupRemoval>,
) -> CmdResult<DupRemoveResult> {
    use krate_core::backup::{self, Target};
    use krate_core::library::dupfiles;
    blocking(move || {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let folder = dup_sets_root(&app)?.join(stamp.to_string());
        let backups = backups_root(&app)?;

        // 1. Engine DJ first, when it's kept in step (backed up, verified;
        // refuses while it runs).
        let engine = engine_follows(&app)?;
        let mut engine_report = None;
        let mut engine_record = serde_json::Value::Null;
        if engine && let Some(dir) = krate_core::parsers::engine_dj::detect() {
            let target = Target::EngineDj {
                library_dir: dir.clone(),
            };
            let proof = backup::create(&target, &backups, "remove duplicate files")?;
            let report = krate_core::convert::engine_remove::remove_duplicates(
                &dir, &items, &proof, &backups,
            )?;
            engine_record = serde_json::json!({
                "library_dir": dir,
                "backup_dir": proof.dir(),
                "state_after": backup::current_state(&target)?,
            });
            engine_report = Some(report);
        }

        // 1b. Rekordbox, when it's kept in step.
        let mut rekordbox_report = None;
        let mut rekordbox_record = serde_json::Value::Null;
        if rekordbox_follows(&app)?
            && let Some(lib) = krate_core::parsers::rekordbox_db::detect()
        {
            let target = Target::RekordboxDb {
                db_path: lib.db_path.clone(),
            };
            let proof = backup::create(&target, &backups, "remove duplicate files")?;
            let report = krate_core::convert::rekordbox_remove::remove_duplicates(
                &lib.db_path,
                &items,
                true,
                &proof,
                &backups,
            )?;
            rekordbox_record = serde_json::json!({
                "db_path": lib.db_path,
                "backup_dir": proof.dir(),
                "state_after": backup::current_state(&target)?,
            });
            rekordbox_report = Some(report);
        }

        // 2. OpenCrate's library (a copy first, then one transaction).
        let (report, signature) = {
            let state = app.state::<AppState>();
            let mut lib = locked(&state)?;
            lib.snapshot_to(&folder.join("krate-before.db"))?;
            if let Some(er) = &engine_report {
                lib.forget_in_source("engine_dj", &er.handled)?;
            }
            // Only tracks actually taken out of Rekordbox's collection stop
            // counting as listing the file.
            if let Some(rr) = &rekordbox_report
                && rr.removed_from_collection > 0
            {
                lib.forget_in_source("rekordbox_db", &rr.handled)?;
            }
            let report = lib.remove_duplicates_in_own(&items)?;
            (report, lib.removal_signature()?)
        };

        // 3. Files last, and only ones still identical to the kept file.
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
                "still in Rekordbox's collection (its playlists were updated; remove the track there)".into(),
            ));
        }
        let record = serde_json::json!({
            "when": stamp, "items": items, "trashed": trashed, "skipped": skipped,
            "engine": engine_record, "rekordbox": rekordbox_record, "own_signature_after": signature, "undone": false,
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
            engine: engine_report,
            rekordbox: rekordbox_report,
            trashed,
            skipped,
            record_folder: folder.to_string_lossy().into_owned(),
        })
    })
    .await
}

/// The latest duplicate removal that can still be undone.
#[derive(Serialize)]
pub struct LastRemoval {
    when: u64,
    trashed: Vec<String>,
    engine: bool,
    rekordbox: bool,
}

fn latest_record(app: &AppHandle) -> CmdResult<Option<(std::path::PathBuf, serde_json::Value)>> {
    let root = dup_sets_root(app)?;
    let mut best: Option<(u64, std::path::PathBuf)> = None;
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            if let Some(n) = e.file_name().to_str().and_then(|n| n.parse::<u64>().ok())
                && best.as_ref().is_none_or(|(b, _)| n > *b)
                && e.path().join("record.json").is_file()
            {
                best = Some((n, e.path()));
            }
        }
    }
    let Some((_, dir)) = best else {
        return Ok(None);
    };
    let v: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.join("record.json")).map_err(|e| CommandError(e.to_string()))?,
    )
    .map_err(|e| CommandError(e.to_string()))?;
    Ok(Some((dir, v)))
}

#[tauri::command]
pub fn last_duplicate_removal(app: AppHandle) -> CmdResult<Option<LastRemoval>> {
    let Some((_, v)) = latest_record(&app)? else {
        return Ok(None);
    };
    if v["undone"].as_bool().unwrap_or(false) {
        return Ok(None);
    }
    Ok(Some(LastRemoval {
        when: v["when"].as_u64().unwrap_or(0),
        trashed: serde_json::from_value(v["trashed"].clone()).unwrap_or_default(),
        engine: !v["engine"].is_null(),
        rekordbox: !v["rekordbox"].is_null(),
    }))
}

/// Undo the latest duplicate removal: OpenCrate's library and Engine DJ's go
/// back to how they were. Refused if either changed since. Files in the Trash
/// are not moved back by OpenCrate (Finder's "Put Back"); the list says which.
#[tauri::command]
pub async fn undo_duplicate_removal(app: AppHandle) -> CmdResult<Vec<String>> {
    use krate_core::backup::{self, Target};
    blocking(move || {
        let Some((dir, mut v)) = latest_record(&app)? else {
            return Err(CommandError("nothing to undo".into()));
        };
        if v["undone"].as_bool().unwrap_or(false) {
            return Err(CommandError("already undone".into()));
        }
        let backups = backups_root(&app)?;
        // Check everything before restoring anything.
        let mut restores = Vec::new();
        for (key, name) in [("engine", "Engine DJ"), ("rekordbox", "Rekordbox")] {
            let rec = &v[key];
            if rec.is_null() {
                continue;
            }
            let running = if key == "engine" {
                krate_core::convert::engine_dj::is_engine_running()
            } else {
                krate_core::parsers::rekordbox_db::is_rekordbox_running()
            };
            if running {
                return Err(CommandError(format!("Close {name} first")));
            }
            let target = if key == "engine" {
                Target::EngineDj {
                    library_dir: serde_json::from_value(rec["library_dir"].clone())
                        .map_err(|e| CommandError(e.to_string()))?,
                }
            } else {
                Target::RekordboxDb {
                    db_path: serde_json::from_value(rec["db_path"].clone())
                        .map_err(|e| CommandError(e.to_string()))?,
                }
            };
            let now = serde_json::to_value(backup::current_state(&target)?)
                .map_err(|e| CommandError(e.to_string()))?;
            if now != rec["state_after"] {
                return Err(CommandError(format!(
                    "{name}'s library changed since the removal; undoing would lose those changes. Use Backups to restore it by hand."
                )));
            }
            let backup_dir: std::path::PathBuf = serde_json::from_value(rec["backup_dir"].clone())
                .map_err(|e| CommandError(e.to_string()))?;
            let info = backup::list(&backups)?
                .into_iter()
                .find(|b| b.dir == backup_dir)
                .ok_or_else(|| CommandError(format!("the {name} backup is gone")))?;
            restores.push(info);
        }
        {
            let state = app.state::<AppState>();
            let lib = locked(&state)?;
            if lib.removal_signature()? != v["own_signature_after"].as_str().unwrap_or("") {
                return Err(CommandError(
                    "OpenCrate's library changed since the removal (songs, playlists, tags or cues); undoing would lose those changes.".into(),
                ));
            }
        }
        for info in restores {
            backup::restore(&info, &backups)?;
        }
        {
            let state = app.state::<AppState>();
            locked(&state)?.restore_snapshot(&dir.join("krate-before.db"))?;
        }
        v["undone"] = serde_json::Value::Bool(true);
        let _ = std::fs::write(
            dir.join("record.json"),
            serde_json::to_string_pretty(&v).unwrap_or_default(),
        );
        log::info!("duplicate files: removal undone");
        Ok(serde_json::from_value(v["trashed"].clone()).unwrap_or_default())
    })
    .await
}
