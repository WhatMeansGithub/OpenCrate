//! Sync feature: Rekordbox → Engine DJ, and cue / grid edits made in
//! Krate → Engine DJ, each with a preview.

use krate_core::apps::AppId;
use krate_core::backup::{self, Target};
use krate_core::convert::engine_dj::{EditsSummary, PerformanceEdit};
use krate_core::convert::{self, SyncOptions, SyncSummary};
use krate_core::library::EditedFile;
use krate_core::parsers::rekordbox_db;
use krate_core::parsers::{self, PlaylistOutline, SourceSpec};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

use crate::state::*;
use krate_core::parsers::engine_dj;
use krate_core::sync::merge::{self, Rules};
use krate_core::sync::{self, LibraryRef, Side};

/// The source library's playlists, for choosing what to sync.
#[tauri::command]
pub async fn sync_source_playlists(source: SourceSpec) -> CmdResult<Vec<PlaylistOutline>> {
    blocking(move || Ok(parsers::outline_sized(&parsers::load(&source)?))).await
}

/// What a sync would change. Reads both libraries; writes nothing.
#[tauri::command]
pub async fn sync_preview(
    app: AppHandle,
    source: SourceSpec,
    target: Option<String>,
    options: SyncOptions,
) -> CmdResult<SyncSummary> {
    blocking(move || {
        let parsed = parsers::load(&source)?;
        let dir = engine_target(target)?;
        let (options, _) = with_memory(&app, &source, &parsed, &dir, options)?;
        Ok(convert::engine_dj::plan(&parsed, &dir, &options)?)
    })
    .await
}

/// Settings key for the conflict rules (`sync::merge::Rules`, JSON).
const SYNC_RULES: &str = "sync_rules";

fn rules(app: &AppHandle) -> CmdResult<Rules> {
    let json = locked(&app.state::<AppState>())?.setting(SYNC_RULES)?;
    Ok(json
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

/// How conflicts are settled, per field group (Settings → Sync).
#[tauri::command]
pub fn sync_rules_get(app: AppHandle) -> CmdResult<Rules> {
    rules(&app)
}

#[tauri::command]
pub fn sync_rules_set(app: AppHandle, rules: Rules) -> CmdResult<()> {
    let json = serde_json::to_string(&rules).map_err(|e| CommandError(e.to_string()))?;
    locked(&app.state::<AppState>())?.set_setting(SYNC_RULES, &json)?;
    Ok(())
}

/// Settings key: sync automatically from the primary library when its app
/// closes ("1" = on; off by default).
const AUTO_SYNC: &str = "auto_sync_primary";

#[tauri::command]
pub fn sync_auto_get(app: AppHandle) -> CmdResult<bool> {
    Ok(locked(&app.state::<AppState>())?
        .setting(AUTO_SYNC)?
        .as_deref()
        == Some("1"))
}

#[tauri::command]
pub fn sync_auto_set(app: AppHandle, on: bool) -> CmdResult<()> {
    locked(&app.state::<AppState>())?.set_setting(AUTO_SYNC, if on { "1" } else { "0" })?;
    Ok(())
}

/// What automatic sync did, for the status bar.
#[derive(Debug, Serialize)]
pub struct AutoSync {
    pub synced: bool,
    pub message: String,
}

/// Rekordbox (the primary library) was closed: with automatic sync on,
/// sync its changes into Engine DJ, one way (Engine's own edits wait for a
/// manual sync), exactly as the Sync button would with Merge. Anything
/// unusual (no earlier sync, Engine open, a conflict, a big change) is
/// left for the user to review in Sync. `None`: nothing to do.
#[tauri::command]
pub async fn sync_auto(app: AppHandle) -> CmdResult<Option<AutoSync>> {
    use krate_core::model::SourceKind;
    let root = backups_root(&app)?;
    blocking(move || {
        let (on, primary, sources) = {
            let state = app.state::<AppState>();
            let lib = locked(&state)?;
            let on = lib.setting(AUTO_SYNC)?.as_deref() == Some("1");
            let primary: Option<i64> = lib
                .setting(crate::features::settings::PRIMARY_LIBRARY)?
                .and_then(|v| v.parse().ok());
            (on, primary, lib.sources()?)
        };
        if !on {
            return Ok(None);
        }
        let Some(rb) = sources
            .iter()
            .find(|s| Some(s.id) == primary && s.kind == SourceKind::RekordboxDb)
        else {
            return Ok(None);
        };
        let Some(engine) = sources.iter().find(|s| s.kind == SourceKind::EngineDj) else {
            return Ok(None);
        };
        if rbox_running() {
            return Ok(None);
        }
        let review = |why: &str| {
            Ok(Some(AutoSync {
                synced: false,
                message: format!("Rekordbox changed, but {why}: open Sync to review and sync."),
            }))
        };
        let from = LibraryRef::new("rekordbox_db", &rb.path);
        let to = LibraryRef::new("engine_dj", &engine.path);
        if !with_library(&app, |l| sync::has_synced(l, &from, &to))? {
            return review("Rekordbox and Engine DJ haven't been synced by hand yet");
        }
        let source = SourceSpec::RekordboxDb {
            path: Some(rb.path.clone()),
        };
        let dir = PathBuf::from(&engine.path);
        let options = SyncOptions {
            lock_beatgrids: true,
            ..SyncOptions::default()
        };
        let parsed = parsers::load(&source)?;
        let (planned, _) = with_memory(&app, &source, &parsed, &dir, options.clone())?;
        let summary = convert::engine_dj::plan(&parsed, &dir, &planned)?;
        if summary.is_empty() && summary.two_way.conflicts.is_empty() {
            return Ok(None);
        }
        if convert::engine_dj::is_engine_running() {
            return review("Engine DJ is open");
        }
        if !summary.two_way.conflicts.is_empty() {
            return review("some tracks changed in both apps");
        }
        let tracks = summary.tracks_added.len() + summary.tracks_updated.len();
        if tracks > 200 || !summary.playlists_removed.is_empty() {
            return review(&format!("{tracks} tracks would change"));
        }
        let done = run_sync(&app, &root, source, Some(engine.path.clone()), options, summary)?;
        let s = &done.summary;
        log::info!("automatic sync from Rekordbox done");
        Ok(Some(AutoSync {
            synced: true,
            message: format!(
                "Synced Rekordbox into Engine DJ automatically: {} added, {} updated, {} playlists new or changed (Sync → Recent syncs can undo it).",
                s.tracks_added.len(),
                s.tracks_updated.len(),
                s.playlists_created.len() + s.playlists_changed.len()
            ),
        }))
    })
    .await
}

/// The primary library's source id, if one is set (Settings → Sync).
#[tauri::command]
pub fn sync_primary_get(app: AppHandle) -> CmdResult<Option<i64>> {
    let v =
        locked(&app.state::<AppState>())?.setting(crate::features::settings::PRIMARY_LIBRARY)?;
    Ok(v.and_then(|v| v.parse().ok()))
}

#[tauri::command]
pub fn sync_primary_set(app: AppHandle, source_id: Option<i64>) -> CmdResult<()> {
    let value = source_id.map(|id| id.to_string()).unwrap_or_default();
    locked(&app.state::<AppState>())?
        .set_setting(crate::features::settings::PRIMARY_LIBRARY, &value)?;
    Ok(())
}

/// Compare both libraries with what they held after the last sync and put
/// the plan into `options` (docs/design/two-way-sync.md). Returns the
/// target as read now, too.
fn with_memory(
    app: &AppHandle,
    source: &SourceSpec,
    parsed: &krate_core::model::ParsedLibrary,
    dir: &std::path::Path,
    mut options: SyncOptions,
) -> CmdResult<(SyncOptions, krate_core::model::ParsedLibrary)> {
    let from = LibraryRef::from_source(source)?;
    let to = LibraryRef::new("engine_dj", dir);
    let target = engine_dj::parse(dir)?;
    let rules = rules(app)?;
    let state = app.state::<AppState>();
    let mut library = locked(&state)?;
    // Two-way only into Rekordbox's own library (not an XML export).
    // Removals are passed on only by automatic sync (not built yet).
    let mode = merge::Mode {
        allow_removals: false,
        two_way: options.two_way && matches!(source, SourceSpec::RekordboxDb { .. }),
    };
    options.memory = merge::compare(
        &mut library,
        &from,
        parsed,
        &to,
        &target,
        &rules,
        &options.resolutions,
        mode,
    )?;
    Ok((options, target))
}

#[derive(Debug, Serialize)]
pub struct SyncResult {
    pub summary: SyncSummary,
    pub backup_dir: String,
}

/// Back up the target, then apply the sync the user previewed as
/// `expected`. Fails without writing if anything changed since.
#[tauri::command]
pub async fn sync_apply(
    app: AppHandle,
    source: SourceSpec,
    target: Option<String>,
    options: SyncOptions,
    expected: SyncSummary,
) -> CmdResult<SyncResult> {
    let root = backups_root(&app)?;
    blocking(move || run_sync(&app, &root, source, target, options, expected)).await
}

/// Back up, sync (and with two-way, copy back), record the run and the
/// sync memory. Shared by the Sync button and automatic sync.
fn run_sync(
    app: &AppHandle,
    root: &std::path::Path,
    source: SourceSpec,
    target: Option<String>,
    options: SyncOptions,
    expected: SyncSummary,
) -> CmdResult<SyncResult> {
    let app = app.clone();
    let root = root.to_path_buf();
    let parsed = parsers::load(&source)?;
    let dir = engine_target(target)?;
    let (options, engine_before) = with_memory(&app, &source, &parsed, &dir, options)?;
    // Changes made in Engine that go back into Rekordbox. Rekordbox must
    // be closed before anything is written, so a sync is never half done.
    let reverse = sync::reverse::plan(&options.memory, &parsed, &engine_before);
    let rekordbox_db = match (&source, reverse.is_empty()) {
        (_, true) => None,
        (SourceSpec::RekordboxDb { .. }, false) => {
            if rekordbox_db::is_rekordbox_running() {
                return Err(CommandError(
                    "Rekordbox is open. Close it, then sync again (changes made in Engine DJ go back into Rekordbox).".into(),
                ));
            }
            Some(PathBuf::from(LibraryRef::from_source(&source)?.path))
        }
        _ => None,
    };
    let target = Target::EngineDj {
        library_dir: dir.clone(),
    };
    // One run, so the whole sync can be undone as one.
    let run = with_library(&app, |l| sync::runs::start(l, "sync"))?;
    let written = (|| -> CmdResult<_> {
        let proof = backup::create(&target, &root, "before sync")?;
        with_library(&app, |l| {
            sync::runs::add_backup(l, run, "Engine DJ", proof.dir())
        })?;
        let summary = convert::engine_dj::apply(&parsed, &dir, &options, &expected, &proof, &root)?;
        // For the backup manager; losing this note mustn't fail the sync.
        let _ = backup::attach_details(&proof, &summary);
        // Then Engine's changes into Rekordbox, with its own backup.
        if let Some(db) = &rekordbox_db {
            let rb_target = Target::RekordboxDb {
                db_path: db.clone(),
            };
            let copied =
                backup::create(&rb_target, &root, "before two-way sync").and_then(|rb_proof| {
                    let _ = with_library(&app, |l| {
                        sync::runs::add_backup(l, run, "Rekordbox", rb_proof.dir())
                    });
                    sync::reverse::apply(db, &reverse, &rb_proof, &root)?;
                    let _ = backup::prune(&rb_target, &root, BACKUPS_TO_KEEP);
                    Ok(())
                });
            if let Err(e) = copied {
                return Err(CommandError(format!(
                    "Engine DJ was updated, but copying Engine's changes into Rekordbox failed ({e}). Rekordbox is as it was; sync again to retry."
                )));
            }
        }
        Ok((summary, proof))
    })();
    let (summary, proof) = match written {
        Ok(w) => w,
        Err(e) => {
            let _ = with_library(&app, |l| sync::runs::finish(l, run, false, None::<&()>));
            return Err(e);
        }
    };
    // Remember Rekordbox as it is now, with Engine's changes in it.
    let parsed = if rekordbox_db.is_some() {
        parsers::load(&source)?
    } else {
        parsed
    };
    // Remember both libraries as they are now, for two-way syncs later
    // (docs/design/two-way-sync.md). The sync itself already succeeded,
    // so a failure here is only logged.
    if let Err(e) = remember(&app, &source, &parsed, &dir, &options, run) {
        log::warn!("couldn't record sync memory: {e}");
    }
    let _ = with_library(&app, |l| sync::runs::finish(l, run, true, Some(&summary)));
    // Pruning is housekeeping; a failure here mustn't fail the sync.
    let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
    log::info!("sync into {} done", dir.display());
    Ok(SyncResult {
        summary,
        backup_dir: proof.dir().to_string_lossy().into_owned(),
    })
}

/// Link both libraries' tracks and record their state after a sync.
fn remember(
    app: &AppHandle,
    source: &SourceSpec,
    parsed: &krate_core::model::ParsedLibrary,
    target_dir: &std::path::Path,
    options: &SyncOptions,
    run: i64,
) -> krate_core::Result<()> {
    let from = LibraryRef::from_source(source)?;
    let to = LibraryRef::new("engine_dj", target_dir);
    // Read back what the target holds now, not what was meant to be written.
    let target = engine_dj::parse(target_dir)?;
    let state = app.state::<AppState>();
    let mut library = state
        .library
        .lock()
        .map_err(|_| krate_core::Error::Unsupported("Krate's database is busy".into()))?;
    // Changes that weren't synced keep their old baseline, so they're seen
    // again next time.
    let mut source_side = Side::new(&from, parsed);
    source_side.skip = options.memory.skip_source.clone();
    let mut target_side = Side::new(&to, &target);
    target_side.skip = options.memory.skip_target.clone();
    let scope = convert::engine_dj::tracks_in_scope(parsed, options);
    sync::record_run(
        &mut library,
        source_side,
        target_side,
        scope.as_ref(),
        Some(run),
    )?;
    Ok(())
}

/// Run `f` with Krate's database.
fn with_library<T>(
    app: &AppHandle,
    f: impl FnOnce(&mut krate_core::library::Library) -> krate_core::Result<T>,
) -> CmdResult<T> {
    let state = app.state::<AppState>();
    let mut library = locked(&state)?;
    Ok(f(&mut library)?)
}

/// Recent syncs, newest first, for undoing the last one.
#[tauri::command]
pub async fn sync_runs_list(app: AppHandle) -> CmdResult<Vec<sync::runs::RunInfo>> {
    blocking(move || with_library(&app, |l| sync::runs::list(l, 10))).await
}

/// Undo a whole sync: restore every library it wrote and the sync memory.
#[tauri::command]
pub async fn sync_undo(app: AppHandle, run: i64) -> CmdResult<()> {
    let root = backups_root(&app)?;
    blocking(move || with_library(&app, |l| sync::runs::undo(l, run, &root))).await
}

pub(crate) fn engine_target(path: Option<String>) -> CmdResult<PathBuf> {
    match path {
        Some(p) => Ok(PathBuf::from(p)),
        None => engine_dj::detect()
            .ok_or_else(|| CommandError("No Engine DJ library found on this computer".into())),
    }
}

/// Every track with cue / grid edits made in Krate.
#[tauri::command]
pub async fn edits_list(app: AppHandle) -> CmdResult<Vec<EditedFile>> {
    blocking(move || Ok(locked(&app.state::<AppState>())?.all_track_edits()?)).await
}

fn all_edits(app: &AppHandle) -> CmdResult<Vec<PerformanceEdit>> {
    let edits = locked(&app.state::<AppState>())?.all_track_edits()?;
    Ok(edits
        .into_iter()
        .map(|e| PerformanceEdit {
            location: e.location,
            cues: e.edits.cues,
            loops: e.edits.loops,
            beatgrid: e.edits.beatgrid,
        })
        .collect())
}

/// Saving Krate's edits into a DJ library: which one, and what would
/// change for every edited track.
#[derive(Debug, Clone, Serialize)]
pub struct EditsPreview {
    pub library: String,
    pub summary: EditsSummary,
}

/// Where Krate's edits go: Engine DJ (local or a USB drive) or Rekordbox's
/// `master.db`. `path` None = the one on this computer.
fn edits_target(app: AppId, path: Option<String>) -> CmdResult<(PathBuf, Target)> {
    match app {
        AppId::EngineDj => {
            let dir = engine_target(path)?;
            Ok((dir.clone(), Target::EngineDj { library_dir: dir }))
        }
        AppId::RekordboxDb => {
            let db = match path {
                Some(p) => PathBuf::from(p),
                None => rekordbox_db::detect().map(|l| l.db_path).ok_or_else(|| {
                    CommandError("No Rekordbox library found on this computer".into())
                })?,
            };
            Ok((db.clone(), Target::RekordboxDb { db_path: db }))
        }
        AppId::RekordboxXml => Err(CommandError(
            "Krate doesn't write into Rekordbox XML files".into(),
        )),
    }
}

/// Preview saving all of Krate's cue / grid edits into a DJ library.
/// Read-only.
#[tauri::command]
pub async fn edits_preview(
    app: AppHandle,
    target_app: AppId,
    target: Option<String>,
) -> CmdResult<EditsPreview> {
    blocking(move || {
        let edits = all_edits(&app)?;
        let (path, _) = edits_target(target_app, target)?;
        let summary = match target_app {
            AppId::RekordboxDb => convert::rekordbox_db::plan_cue_edits(&path, &edits)?,
            _ => convert::engine_dj::plan_edits(&path, &edits)?,
        };
        Ok(EditsPreview {
            library: path.to_string_lossy().into_owned(),
            summary,
        })
    })
    .await
}

#[derive(Debug, Serialize)]
pub struct EditsResult {
    pub summary: EditsSummary,
    pub backup_dir: String,
}

/// Back up the DJ library, then save the edits of the `selected` files,
/// after the user previewed them all as `expected`.
#[tauri::command]
pub async fn edits_apply(
    app: AppHandle,
    target_app: AppId,
    target: Option<String>,
    selected: Vec<String>,
    expected: EditsSummary,
) -> CmdResult<EditsResult> {
    let root = backups_root(&app)?;
    blocking(move || {
        let edits = all_edits(&app)?;
        let (path, target) = edits_target(target_app, target)?;
        let proof = backup::create(&target, &root, "before saving Krate edits")?;
        let summary = match target_app {
            AppId::RekordboxDb => convert::rekordbox_db::apply_cue_edits(
                &path, &edits, &selected, &expected, &proof, &root,
            )?,
            _ => {
                convert::engine_dj::apply_edits(&path, &edits, &selected, &expected, &proof, &root)?
            }
        };
        // Housekeeping; a failure here mustn't fail the save.
        let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
        log::info!(
            "saved Krate edits of {} tracks into {}",
            summary.tracks.len(),
            path.display()
        );
        Ok(EditsResult {
            summary,
            backup_dir: proof.dir().to_string_lossy().into_owned(),
        })
    })
    .await
}

// ---- USB stick export (Rekordbox formats) ----

/// Every mounted drive, for choosing a stick to export to.
#[tauri::command]
pub async fn stick_drives() -> CmdResult<Vec<krate_core::usb::Stick>> {
    blocking(|| Ok(krate_core::usb::drives())).await
}

/// What's on a stick now: its Rekordbox and Engine DJ playlists (paths).
#[derive(Debug, Serialize)]
pub struct StickContents {
    pub rekordbox: Vec<String>,
    pub engine: Vec<String>,
}

#[tauri::command]
pub async fn stick_contents(stick: String) -> CmdResult<StickContents> {
    blocking(move || {
        let root = std::path::Path::new(&stick);
        let engine = engine_dj::parse(&convert::stick::engine_dir(root))
            .map(|l| {
                sync::playlists::snapshot(&l)
                    .into_iter()
                    .filter(|(_, e)| !e.folder)
                    .map(|(p, _)| p)
                    .collect()
            })
            .unwrap_or_default();
        Ok(StickContents {
            rekordbox: convert::stick::stick_playlists(root),
            engine,
        })
    })
    .await
}

/// Eject a stick so it can be unplugged safely.
#[tauri::command]
pub async fn stick_eject(stick: String) -> CmdResult<()> {
    blocking(move || Ok(krate_core::usb::eject(std::path::Path::new(&stick))?)).await
}

// ---- Importing playlists from a stick (by hand) ----

/// The stick's library in one format: "rekordbox" or "engine".
fn stick_library(stick: &str, format: &str) -> CmdResult<krate_core::model::ParsedLibrary> {
    use krate_core::model::SourceKind;
    let root = std::path::Path::new(stick);
    Ok(match format {
        "engine" => {
            parsers::parse_source(SourceKind::EngineUsb, &convert::stick::engine_dir(root))?
        }
        _ => parsers::parse_source(SourceKind::RekordboxUsb, root)?,
    })
}

/// A stick's playlists in one format, for choosing what to import.
#[tauri::command]
pub async fn stick_import_playlists(
    stick: String,
    format: String,
) -> CmdResult<Vec<PlaylistOutline>> {
    blocking(move || Ok(parsers::outline_sized(&stick_library(&stick, &format)?))).await
}

/// What importing the stick playlists `playlists` into the library
/// `target` (Krate's id of Rekordbox's or Engine DJ's library on this
/// computer) would do. Writes nothing; the edits are then saved with
/// `edit_playlists`.
#[tauri::command]
pub async fn stick_import_preview(
    app: AppHandle,
    stick: String,
    format: String,
    target: i64,
    playlists: Vec<String>,
) -> CmdResult<convert::stick::ImportPlan> {
    use krate_core::model::SourceKind;
    blocking(move || {
        let source = locked(&app.state::<AppState>())?
            .sources()?
            .into_iter()
            .find(|s| s.id == target)
            .ok_or_else(|| CommandError("that library isn't in Krate".into()))?;
        if !matches!(source.kind, SourceKind::RekordboxDb | SourceKind::EngineDj) {
            return Err(CommandError(
                "Playlists can be imported into Rekordbox's or Engine DJ's library on this computer".into(),
            ));
        }
        let computer = parsers::parse_source(source.kind, std::path::Path::new(&source.path))?;
        let from = stick_library(&stick, &format)?;
        Ok(convert::stick::import_plan(&from, &computer, &playlists)?)
    })
    .await
}

/// The Rekordbox library a stick export reads, with its analysis files
/// (needed to match tracks to them).
fn stick_source(
    source: &SourceSpec,
) -> CmdResult<(krate_core::model::ParsedLibrary, PathBuf, Option<u32>)> {
    if !matches!(source, SourceSpec::RekordboxDb { .. }) {
        return Err(CommandError(
            "Exporting to a stick works from Rekordbox's own library for now".into(),
        ));
    }
    let db = PathBuf::from(LibraryRef::from_source(source)?.path);
    let location = rekordbox_db::Location::from_db_path(&db);
    let lib = rekordbox_db::parse(&location)?;
    // Not knowing it only means Rekordbox treats the stick as another
    // library's, as before.
    let library_id = rekordbox_db::library_id(&location).unwrap_or_else(|e| {
        log::warn!("couldn't read the Rekordbox library's id: {e}");
        None
    });
    Ok((lib, location.analysis_root, library_id))
}

/// What an export to the stick would do, per format. Writes nothing.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct StickPreview {
    pub rekordbox: Option<convert::stick::StickSummary>,
    pub engine: Option<convert::stick::EnginePreview>,
}

#[tauri::command]
pub async fn stick_export_preview(
    source: SourceSpec,
    stick: String,
    playlists: Vec<String>,
    rekordbox: bool,
    engine: bool,
) -> CmdResult<StickPreview> {
    blocking(move || {
        log::info!(
            "stick export preview: {} playlists to {stick} (Rekordbox {rekordbox}, Engine DJ {engine})",
            playlists.len()
        );
        let (lib, analysis, library_id) = stick_source(&source)?;
        let plan = convert::stick::plan(
            &lib,
            &analysis,
            std::path::Path::new(&stick),
            &playlists,
            library_id,
        )?;
        log::info!(
            "stick export preview: {} playlists, {} tracks",
            plan.summary.playlists.len(),
            plan.summary.tracks
        );
        Ok(StickPreview {
            engine: engine.then(|| convert::stick::engine_preview(&lib, &plan, &playlists)),
            rekordbox: rekordbox.then_some(plan.summary),
        })
    })
    .await
}

/// What an export did, per format.
#[derive(Debug, Serialize)]
pub struct StickOutcome {
    pub rekordbox: Option<convert::stick::StickResult>,
    pub engine: Option<SyncSummary>,
}

/// Export to the stick as previewed (`expected`): Rekordbox's formats
/// and/or the stick's Engine DJ library, each backed up first. Progress
/// comes as `stick-progress` events. Only ever started by hand (ROADMAP M6).
#[tauri::command]
pub async fn stick_export_apply(
    app: AppHandle,
    source: SourceSpec,
    stick: String,
    playlists: Vec<String>,
    expected: StickPreview,
) -> CmdResult<StickOutcome> {
    use tauri::Emitter;
    let root = backups_root(&app)?;
    blocking(move || {
        log::info!(
            "stick export: starting, {} playlists to {stick}",
            playlists.len()
        );
        let (lib, analysis, library_id) = stick_source(&source)?;
        let path = std::path::Path::new(&stick);
        let plan = convert::stick::plan(&lib, &analysis, path, &playlists, library_id)?;
        let now = StickPreview {
            rekordbox: expected.rekordbox.as_ref().map(|_| plan.summary.clone()),
            engine: expected
                .engine
                .as_ref()
                .map(|_| convert::stick::engine_preview(&lib, &plan, &playlists)),
        };
        if now != expected {
            return Err(CommandError(
                "The library or the stick changed since the preview; please preview again".into(),
            ));
        }
        // Check Engine DJ first, so the export is never left half done.
        if expected.engine.is_some() && convert::engine_dj::is_engine_running() {
            return Err(CommandError(
                "Engine DJ is open. Close it, then export again.".into(),
            ));
        }
        let progress = |p: &convert::stick::StickProgress| {
            let _ = app.emit("stick-progress", p);
        };
        let rekordbox = match expected.rekordbox {
            Some(_) => Some(convert::stick::export(&plan, &root, progress)?),
            None => None,
        };
        let engine = match expected.engine {
            // Rekordbox's export copied the music already.
            Some(_) => Some(convert::stick::export_engine(
                &lib,
                &plan,
                &playlists,
                &root,
                rekordbox.is_none(),
                progress,
            )?),
            None => None,
        };
        Ok(StickOutcome { rekordbox, engine })
    })
    .await
}
