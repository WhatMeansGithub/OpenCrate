//! Sync feature: Rekordbox (or OpenCrate's own library) → Engine DJ or
//! Traktor, and
//! cue / grid edits made in OpenCrate → Engine DJ, each with a preview.

use krate_core::backup::{self, Target};
use krate_core::convert::traktor_nml::{Timeline, TraktorOptions};
use krate_core::convert::{self, SyncOptions, SyncSummary};
use krate_core::parsers::rekordbox_db;
use krate_core::parsers::{self, PlaylistOutline, SourceSpec, traktor_nml};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

use crate::state::*;
use krate_core::parsers::engine_dj;
use krate_core::sync::merge::{self, Rules};
use krate_core::sync::{self, LibraryRef, Side};

/// Where a sync reads from: a DJ app's library, or OpenCrate's own (its
/// songs with the cues, loops and grid each uses, as a stick export takes
/// them).
#[derive(Debug, Clone)]
enum Origin {
    App(SourceSpec),
    Own,
}

impl Origin {
    fn new(source: SourceSpec, own: bool) -> Self {
        if own {
            Origin::Own
        } else {
            Origin::App(source)
        }
    }

    /// The library as the sync memory knows it.
    fn reference(&self) -> krate_core::Result<LibraryRef> {
        match self {
            Origin::App(s) => LibraryRef::from_source(s),
            Origin::Own => Ok(LibraryRef::new("opencrate", "opencrate")),
        }
    }

    fn load(&self, app: &AppHandle) -> CmdResult<krate_core::model::ParsedLibrary> {
        match self {
            Origin::App(s) => {
                let mut parsed = parsers::load(s)?;
                if matches!(s, SourceSpec::TraktorNml { .. }) {
                    convert::traktor_nml::onto_rekordbox_timeline(&mut parsed);
                }
                Ok(parsed)
            }
            Origin::Own => Ok(locked(&app.state::<AppState>())?.own_export_library()?),
        }
    }

    /// Which timeline the cue and grid positions are on.
    fn timeline(&self) -> CmdResult<Timeline> {
        match self {
            Origin::App(SourceSpec::EngineDj { .. }) => Ok(Timeline::Engine),
            Origin::App(SourceSpec::TraktorNml { .. }) => Err(CommandError(
                "Syncing a Traktor collection into Traktor does nothing".into(),
            )),
            _ => Ok(Timeline::Rekordbox),
        }
    }

    /// Changes made in Engine DJ can go back only into Rekordbox's own library.
    fn is_rekordbox_db(&self) -> bool {
        matches!(self, Origin::App(SourceSpec::RekordboxDb { .. }))
    }
}

/// The source library's playlists, for choosing what to sync.
#[tauri::command]
pub async fn sync_source_playlists(
    app: AppHandle,
    source: SourceSpec,
    own: bool,
) -> CmdResult<Vec<PlaylistOutline>> {
    blocking(move || {
        let parsed = Origin::new(source, own).load(&app)?;
        Ok(parsers::outline_sized(&parsed))
    })
    .await
}

/// What a sync would change. Reads both libraries; writes nothing.
#[tauri::command]
pub async fn sync_preview(
    app: AppHandle,
    source: SourceSpec,
    own: bool,
    target: Option<String>,
    options: SyncOptions,
) -> CmdResult<SyncSummary> {
    blocking(move || {
        let source = Origin::new(source, own);
        let parsed = source.load(&app)?;
        let dir = engine_target(target)?;
        let (options, _) = with_memory(&app, &source, &parsed, &dir, options)?;
        Ok(convert::engine_dj::plan(&parsed, &dir, &options)?)
    })
    .await
}

/// Where Rekordbox's `master.db` is: the one chosen, else the detected one.
fn rekordbox_target(path: Option<String>) -> CmdResult<PathBuf> {
    match path {
        Some(p) => Ok(PathBuf::from(p)),
        None => rekordbox_db::detect()
            .map(|l| l.db_path)
            .ok_or_else(|| CommandError("No Rekordbox library found on this computer".into())),
    }
}

/// What syncing OpenCrate's own library into Rekordbox would add: songs
/// Rekordbox lacks, and the playlists and entries it lacks. Read-only.
#[tauri::command]
pub async fn sync_rekordbox_preview(
    app: AppHandle,
    target: Option<String>,
    rewrite: bool,
) -> CmdResult<SyncSummary> {
    blocking(move || {
        let own = Origin::Own.load(&app)?;
        let db = rekordbox_target(target)?;
        Ok(convert::rekordbox_add::plan(&db, &own, rewrite)?)
    })
    .await
}

/// Back Rekordbox up, then add what the user previewed (`expected`).
#[tauri::command]
pub async fn sync_rekordbox_apply(
    app: AppHandle,
    target: Option<String>,
    rewrite: bool,
    expected: SyncSummary,
) -> CmdResult<SyncResult> {
    let root = backups_root(&app)?;
    blocking(move || {
        if rekordbox_db::is_rekordbox_running() {
            return Err(CommandError(
                "Rekordbox is open. Close it, then sync again.".into(),
            ));
        }
        let own = Origin::Own.load(&app)?;
        let db = rekordbox_target(target)?;
        let target = Target::RekordboxDb {
            db_path: db.clone(),
        };
        let run = with_library(&app, |l| sync::runs::start(l, "sync"))?;
        let done = (|| -> CmdResult<_> {
            let proof = backup::create(&target, &root, "before syncing OpenCrate into Rekordbox")?;
            with_library(&app, |l| {
                sync::runs::add_backup(l, run, "Rekordbox", proof.dir())
            })?;
            let summary =
                convert::rekordbox_add::apply(&db, &own, rewrite, &expected, &proof, &root)?;
            let _ = backup::attach_details(&proof, &summary);
            Ok((summary, proof))
        })();
        match done {
            Ok((summary, proof)) => {
                let _ = with_library(&app, |l| sync::runs::finish(l, run, true, Some(&summary)));
                let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
                Ok(SyncResult {
                    summary,
                    backup_dir: proof.dir().to_string_lossy().into_owned(),
                })
            }
            Err(e) => {
                let _ = with_library(&app, |l| sync::runs::finish(l, run, false, None::<&()>));
                Err(e)
            }
        }
    })
    .await
}

/// Where Traktor's `collection.nml` is: the one chosen, else the newest
/// version's. Resolved, so the file itself is written, not a link to it.
fn traktor_target(path: Option<String>) -> CmdResult<PathBuf> {
    let path = path
        .map(PathBuf::from)
        .or_else(traktor_nml::detect)
        .ok_or_else(|| CommandError("No Traktor collection found on this computer".into()))?;
    Ok(path.canonicalize().map_err(krate_core::Error::from)?)
}

/// What syncing `source` into Traktor would change. Read-only.
#[tauri::command]
pub async fn sync_traktor_preview(
    app: AppHandle,
    source: SourceSpec,
    own: bool,
    target: Option<String>,
    options: TraktorOptions,
) -> CmdResult<SyncSummary> {
    blocking(move || {
        let source = Origin::new(source, own);
        let timeline = source.timeline()?;
        let parsed = source.load(&app)?;
        let nml = traktor_target(target)?;
        Ok(convert::traktor_nml::plan(
            &nml, &parsed, timeline, &options,
        )?)
    })
    .await
}

/// Back the collection up, then make the changes the user previewed.
#[tauri::command]
pub async fn sync_traktor_apply(
    app: AppHandle,
    source: SourceSpec,
    own: bool,
    target: Option<String>,
    options: TraktorOptions,
    expected: SyncSummary,
) -> CmdResult<SyncResult> {
    let root = backups_root(&app)?;
    blocking(move || {
        if traktor_nml::is_traktor_running() {
            return Err(CommandError(
                "Traktor is open. Close it, then sync again.".into(),
            ));
        }
        let source = Origin::new(source, own);
        let timeline = source.timeline()?;
        let parsed = source.load(&app)?;
        let nml = traktor_target(target)?;
        let target = Target::TraktorNml {
            nml_path: nml.clone(),
        };
        let run = with_library(&app, |l| sync::runs::start(l, "sync"))?;
        let done = (|| -> CmdResult<_> {
            let proof = backup::create(&target, &root, "before syncing into Traktor")?;
            with_library(&app, |l| {
                sync::runs::add_backup(l, run, "Traktor", proof.dir())
            })?;
            let summary =
                convert::traktor_nml::apply(&nml, &parsed, timeline, &options, &expected, &proof)?;
            let _ = backup::attach_details(&proof, &summary);
            Ok((summary, proof))
        })();
        match done {
            Ok((summary, proof)) => {
                let _ = with_library(&app, |l| sync::runs::finish(l, run, true, Some(&summary)));
                let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
                Ok(SyncResult {
                    summary,
                    backup_dir: proof.dir().to_string_lossy().into_owned(),
                })
            }
            Err(e) => {
                let _ = with_library(&app, |l| sync::runs::finish(l, run, false, None::<&()>));
                Err(e)
            }
        }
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

/// Whether changes made in OpenCrate are passed on to the taken-over
/// libraries (Rekordbox, Engine DJ) by themselves: on unless turned off.
#[tauri::command]
pub fn sync_push_get(app: AppHandle) -> CmdResult<bool> {
    Ok(locked(&app.state::<AppState>())?
        .setting(crate::push::PUSH)?
        .as_deref()
        != Some("0"))
}

#[tauri::command]
pub fn sync_push_set(app: AppHandle, on: bool) -> CmdResult<()> {
    locked(&app.state::<AppState>())?.set_setting(crate::push::PUSH, if on { "1" } else { "0" })?;
    Ok(())
}

/// Also pass on deleted playlists and folders (mirror): off unless chosen.
#[tauri::command]
pub fn sync_mirror_get(app: AppHandle) -> CmdResult<bool> {
    Ok(locked(&app.state::<AppState>())?
        .setting(crate::push::MIRROR)?
        .as_deref()
        == Some("1"))
}

#[tauri::command]
pub fn sync_mirror_set(app: AppHandle, on: bool) -> CmdResult<()> {
    locked(&app.state::<AppState>())?
        .set_setting(crate::push::MIRROR, if on { "1" } else { "0" })?;
    Ok(())
}

/// Take changes made in Rekordbox / Engine DJ back into OpenCrate: on unless turned off.
#[tauri::command]
pub fn sync_pull_get(app: AppHandle) -> CmdResult<bool> {
    Ok(crate::pull::enabled(&app))
}

#[tauri::command]
pub fn sync_pull_set(app: AppHandle, on: bool) -> CmdResult<()> {
    locked(&app.state::<AppState>())?.set_setting(crate::push::PULL, if on { "1" } else { "0" })?;
    Ok(())
}

/// Take the song changes made in Rekordbox / Engine DJ (ratings, track
/// info, cues, loops, grids, new songs) into OpenCrate and on to the other
/// library: at startup and when one of them closes.
#[tauri::command]
pub async fn sync_pull_data(app: AppHandle) -> CmdResult<crate::pull::DataPulled> {
    blocking(move || Ok(crate::pull::pull_data(&app))).await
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
            let primary: Option<i64> = lib.primary_library()?;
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
        let source = Origin::App(SourceSpec::RekordboxDb {
            path: Some(rb.path.clone()),
        });
        let dir = PathBuf::from(&engine.path);
        let options = SyncOptions {
            lock_beatgrids: true,
            ..SyncOptions::default()
        };
        let parsed = source.load(&app)?;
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
    Ok(locked(&app.state::<AppState>())?.primary_library()?)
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
    source: &Origin,
    parsed: &krate_core::model::ParsedLibrary,
    dir: &std::path::Path,
    mut options: SyncOptions,
) -> CmdResult<(SyncOptions, krate_core::model::ParsedLibrary)> {
    let from = source.reference()?;
    let to = LibraryRef::new("engine_dj", dir);
    let target = engine_dj::parse(dir)?;
    let rules = rules(app)?;
    let state = app.state::<AppState>();
    let mut library = locked(&state)?;
    // Two-way only into Rekordbox's own library (not an XML export).
    // Removals are passed on only by automatic sync (not built yet).
    let mode = merge::Mode {
        allow_removals: false,
        two_way: options.two_way && source.is_rekordbox_db(),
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
    own: bool,
    target: Option<String>,
    options: SyncOptions,
    expected: SyncSummary,
) -> CmdResult<SyncResult> {
    let root = backups_root(&app)?;
    let source = Origin::new(source, own);
    blocking(move || run_sync(&app, &root, source, target, options, expected)).await
}

/// Back up, sync (and with two-way, copy back), record the run and the
/// sync memory. Shared by the Sync button and automatic sync.
fn run_sync(
    app: &AppHandle,
    root: &std::path::Path,
    source: Origin,
    target: Option<String>,
    options: SyncOptions,
    expected: SyncSummary,
) -> CmdResult<SyncResult> {
    let app = app.clone();
    let root = root.to_path_buf();
    let parsed = source.load(&app)?;
    let dir = engine_target(target)?;
    let (options, engine_before) = with_memory(&app, &source, &parsed, &dir, options)?;
    // Changes made in Engine that go back into Rekordbox. Rekordbox must
    // be closed before anything is written, so a sync is never half done.
    let reverse = sync::reverse::plan(&options.memory, &parsed, &engine_before);
    let rekordbox_db = match (source.is_rekordbox_db(), reverse.is_empty()) {
        (_, true) => None,
        (true, false) => {
            if rekordbox_db::is_rekordbox_running() {
                return Err(CommandError(
                    "Rekordbox is open. Close it, then sync again (changes made in Engine DJ go back into Rekordbox).".into(),
                ));
            }
            Some(PathBuf::from(source.reference()?.path))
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
        source.load(&app)?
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
    source: &Origin,
    parsed: &krate_core::model::ParsedLibrary,
    target_dir: &std::path::Path,
    options: &SyncOptions,
    run: i64,
) -> krate_core::Result<()> {
    let from = source.reference()?;
    let to = LibraryRef::new("engine_dj", target_dir);
    // Read back what the target holds now, not what was meant to be written.
    let target = engine_dj::parse(target_dir)?;
    let state = app.state::<AppState>();
    let mut library = state
        .library
        .lock()
        .map_err(|_| krate_core::Error::Unsupported("OpenCrate's database is busy".into()))?;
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

/// Run `f` with OpenCrate's database.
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

/// The stick's library in one format: "rekordbox" (OneLibrary),
/// "rekordbox_legacy" (the older Device Library) or "engine".
fn stick_library(stick: &str, format: &str) -> CmdResult<krate_core::model::ParsedLibrary> {
    use krate_core::model::SourceKind;
    let root = std::path::Path::new(stick);
    Ok(match format {
        "engine" => {
            parsers::parse_source(SourceKind::EngineUsb, &convert::stick::engine_dir(root))?
        }
        "rekordbox_legacy" => parsers::parse_source(SourceKind::RekordboxUsbLegacy, root)?,
        _ => parsers::parse_source(SourceKind::RekordboxUsb, root)?,
    })
}

/// The stick's libraries in the given formats, each read once.
fn stick_libraries(
    stick: &str,
    formats: &[String],
) -> CmdResult<Vec<(String, krate_core::model::ParsedLibrary)>> {
    if formats.is_empty() {
        return Err(CommandError(
            "choose at least one of the stick's libraries".into(),
        ));
    }
    formats
        .iter()
        .map(|f| Ok((f.clone(), stick_library(stick, f)?)))
        .collect()
}

/// One library of the stick in an import.
#[derive(Debug, Serialize)]
pub struct ImportLibrary {
    pub format: String,
    pub tracks: usize,
}

/// The stick's songs against OpenCrate's library.
#[derive(Debug, Default, Serialize)]
pub struct ImportSongs {
    pub total: usize,
    /// Already in OpenCrate (the same audio).
    pub in_opencrate: usize,
    /// Not in OpenCrate, but a library on this computer has the file: used
    /// where it is.
    pub on_computer: usize,
    /// Not anywhere on this computer: copied from the stick.
    pub to_copy: usize,
    pub to_copy_bytes: u64,
    /// Only the title is alike to a song in OpenCrate: treated as new.
    pub maybe_same: usize,
}

/// What importing from a stick's libraries would bring, before choosing
/// playlists: the playlist tree of all of them joined (with which library
/// has each), and a summary of the songs.
#[derive(Debug, Serialize)]
pub struct ImportOverview {
    pub outline: Vec<PlaylistOutline>,
    pub badges: Vec<convert::stick_combine::PlaylistBadge>,
    pub libraries: Vec<ImportLibrary>,
    pub songs: ImportSongs,
    /// Songs a library of the stick holds more than once.
    pub duplicates: Vec<convert::stick_combine::DuplicateSong>,
}

#[tauri::command]
pub async fn stick_import_overview(
    app: AppHandle,
    stick: String,
    formats: Vec<String>,
) -> CmdResult<ImportOverview> {
    use krate_core::songs::{Certainty, SongIndex};
    blocking(move || {
        let libs = stick_libraries(&stick, &formats)?;
        let libraries = libs
            .iter()
            .map(|(f, l)| ImportLibrary {
                format: f.clone(),
                tracks: l.tracks.len(),
            })
            .collect();
        let combined = convert::stick_combine::combine(&libs);
        let (own, at_home) = {
            let state = app.state::<AppState>();
            let mut lib = locked(&state)?;
            let own = lib.own_parsed()?;
            let locations: Vec<String> = combined
                .library
                .tracks
                .iter()
                .map(|(_, t)| t.location.clone())
                .collect();
            (own, lib.local_copies_of(&locations)?)
        };
        let index = SongIndex::new(own.tracks.iter().map(|(_, t)| t));
        let mut songs = ImportSongs {
            total: combined.library.tracks.len(),
            ..Default::default()
        };
        for (_, t) in &combined.library.tracks {
            match index.find(t).map(|f| f.certainty) {
                Some(Certainty::Sure | Certainty::Likely) => songs.in_opencrate += 1,
                found => {
                    if found == Some(Certainty::Unsure) {
                        songs.maybe_same += 1;
                    }
                    if at_home.contains_key(&t.location) {
                        songs.on_computer += 1;
                    } else {
                        songs.to_copy += 1;
                        songs.to_copy_bytes += t.file_size_bytes.unwrap_or(0);
                    }
                }
            }
        }
        Ok(ImportOverview {
            outline: parsers::outline_sized(&combined.library),
            badges: combined.badges,
            libraries,
            songs,
            duplicates: combined.duplicates,
        })
    })
    .await
}

/// What importing the stick playlists `playlists` (of the stick's
/// libraries in `formats`, joined) into the library `target` (OpenCrate's
/// id of Rekordbox's or Engine DJ's library on this computer, or OpenCrate's
/// own library) would do. Writes nothing; the edits are then saved with
/// `edit_playlists`. Into OpenCrate's own library, tracks it lacks are
/// brought in: saving the edits copies their audio from the stick into the
/// import folder (unless a library here has the file already).
#[tauri::command]
pub async fn stick_import_preview(
    app: AppHandle,
    stick: String,
    formats: Vec<String>,
    target: i64,
    playlists: Vec<String>,
) -> CmdResult<convert::stick::ImportPlan> {
    use krate_core::model::SourceKind;
    blocking(move || {
        let source = locked(&app.state::<AppState>())?
            .sources()?
            .into_iter()
            .find(|s| s.id == target)
            .ok_or_else(|| CommandError("that library isn't in OpenCrate".into()))?;
        let from = convert::stick_combine::combine(&stick_libraries(&stick, &formats)?).library;
        if source.kind == SourceKind::OpenCrate {
            let computer = locked(&app.state::<AppState>())?.own_parsed()?;
            return Ok(convert::stick::import_plan(&from, &computer, &playlists, true)?);
        }
        if !matches!(source.kind, SourceKind::RekordboxDb | SourceKind::EngineDj) {
            return Err(CommandError(
                "Playlists can be imported into OpenCrate's, Rekordbox's or Engine DJ's library on this computer".into(),
            ));
        }
        let computer = parsers::parse_source(source.kind, std::path::Path::new(&source.path))?;
        Ok(convert::stick::import_plan(&from, &computer, &playlists, false)?)
    })
    .await
}

/// What keeping the stick's (and this computer's) cue, grid and info
/// versions did.
#[derive(Debug, Default, Serialize)]
pub struct VersionsKept {
    /// Versions added to songs.
    pub stored: usize,
    /// Versions OpenCrate already had.
    pub unchanged: usize,
    /// Songs whose empty tempo, key or preview were filled from the library.
    pub filled: usize,
    /// Songs looked at (matched for certain).
    pub songs: usize,
    /// Choices that changed because of the defaults (Settings).
    pub chosen: usize,
    /// Tracks of a library that look like a song of OpenCrate's but not
    /// for certain: nothing was kept for them.
    pub uncertain: usize,
    /// Some of those tracks, by name (the first few of each library).
    pub uncertain_names: Vec<String>,
    /// Why some songs' data wasn't kept.
    pub unusable: Vec<String>,
    /// Libraries that couldn't be read.
    pub skipped: Vec<String>,
}

fn format_name(format: &str) -> &'static str {
    match format {
        "engine" => "Engine DJ",
        "rekordbox_legacy" => "Device Library",
        _ => "OneLibrary",
    }
}

/// After an import into OpenCrate: keep what each of the stick's libraries
/// and the libraries on this computer know about OpenCrate's songs (cues,
/// loops, grids, info) as versions, and choose per the defaults in Settings
/// where a song has no choice yet. Only songs matched for certain; nothing
/// in any DJ library is touched.
#[tauri::command]
pub async fn stick_import_versions(
    app: AppHandle,
    stick: String,
    formats: Vec<String>,
    playlists: Vec<String>,
    replace: bool,
) -> CmdResult<VersionsKept> {
    use krate_core::library::versions::VersionOrigin;
    use krate_core::model::SourceKind;
    blocking(move || {
        let state = app.state::<AppState>();
        let name = krate_core::usb::drives()
            .into_iter()
            .find(|d| d.root == std::path::Path::new(&stick))
            .map(|d| d.name)
            .unwrap_or_else(|| stick.clone());
        let mut kept = VersionsKept::default();
        let mut matched: Vec<i64> = Vec::new();
        let libs = stick_libraries(&stick, &formats)?;
        // With playlists ticked, only the songs in them (nothing ticked: all).
        let only: Option<Vec<krate_core::model::Track>> = (!playlists.is_empty()).then(|| {
            convert::stick::tracks_in_playlists(
                &convert::stick_combine::combine(&libs).library,
                &playlists,
            )
        });
        let restrict = |parsed: &krate_core::model::ParsedLibrary| match &only {
            None => parsed.clone(),
            Some(wanted) => {
                let index = krate_core::songs::SongIndex::new(wanted.iter());
                krate_core::model::ParsedLibrary {
                    tracks: parsed
                        .tracks
                        .iter()
                        .filter(|(_, t)| {
                            index.find(t).is_some_and(|f| {
                                f.certainty != krate_core::songs::Certainty::Unsure
                            })
                        })
                        .cloned()
                        .collect(),
                    playlists: Vec::new(),
                }
            }
        };
        let mut keep = |origin: &VersionOrigin, parsed: &krate_core::model::ParsedLibrary| {
            let report = locked(&state)?.capture_versions(origin, parsed)?;
            kept.stored += report.stored;
            kept.unchanged += report.unchanged;
            kept.filled += report.filled;
            kept.uncertain += report.uncertain.len();
            kept.uncertain_names
                .extend(report.uncertain.iter().take(25).map(|u| {
                    format!(
                        "{} ({}) · {}",
                        u.name,
                        match u.certainty {
                            krate_core::songs::Certainty::Likely => "same name, different file",
                            _ => "only the title is alike",
                        },
                        origin.label
                    )
                }));
            kept.unusable.extend(report.unusable);
            for id in report.matched {
                if !matched.contains(&id) {
                    matched.push(id);
                }
            }
            CmdResult::Ok(())
        };
        for (format, library) in &libs {
            let kind = match format.as_str() {
                "engine" => SourceKind::EngineUsb,
                "rekordbox_legacy" => SourceKind::RekordboxUsbLegacy,
                _ => SourceKind::RekordboxUsb,
            };
            let origin = VersionOrigin {
                kind,
                key: format!("{name}:{format}"),
                label: format!("{name} · {}", format_name(format)),
            };
            keep(&origin, &restrict(library))?;
        }
        // The libraries on this computer, so "this computer's version" exists
        // to choose from.
        let locals: Vec<_> = locked(&state)?
            .sources()?
            .into_iter()
            .filter(|s| matches!(s.kind, SourceKind::RekordboxDb | SourceKind::EngineDj))
            .collect();
        for source in locals {
            let origin = VersionOrigin {
                kind: source.kind,
                key: source.path.clone(),
                label: format!("{} (this computer)", source.name),
            };
            match parsers::parse_source(source.kind, std::path::Path::new(&source.path)) {
                Ok(parsed) => keep(&origin, &restrict(&parsed))?,
                Err(e) => {
                    log::warn!("versions: couldn't read {}: {e}", source.name);
                    kept.skipped.push(format!("{}: {e}", source.name));
                }
            }
        }
        kept.songs = matched.len();
        kept.chosen = locked(&state)?.apply_version_defaults(&matched, replace)?;
        Ok(kept)
    })
    .await
}

/// The library a stick export reads, with its analysis files (needed to
/// match tracks to them) and the library's own id. With `own`, OpenCrate's
/// own library: it has no Rekordbox analysis files, so the exporter makes
/// them from the audio and the grid (the empty folder lives as long as the
/// returned `TempDir`).
struct StickSource {
    lib: krate_core::model::ParsedLibrary,
    analysis: PathBuf,
    library_id: Option<u32>,
    _empty: Option<tempfile::TempDir>,
}

fn stick_source(state: &AppState, source: &SourceSpec, own: bool) -> CmdResult<StickSource> {
    if own {
        let lib = locked(state)?.own_export_library()?;
        let empty = tempfile::Builder::new()
            .prefix("krate-anlz-")
            .tempdir()
            .map_err(|e| CommandError(format!("couldn't make a work folder: {e}")))?;
        // Rekordbox's own id, if it's here, so the stick belongs to the
        // same library as before; not knowing it is fine.
        let rekordbox = rekordbox_db::detect();
        let library_id = rekordbox
            .as_ref()
            .and_then(|l| rekordbox_db::library_id(l).ok().flatten());
        // Rekordbox's own analysis files are used for songs whose file name
        // and grid still fit (waveforms, phrases, as Rekordbox made them);
        // the exporter makes the rest from the audio and the grid.
        let analysis = rekordbox
            .map(|l| l.analysis_root)
            .unwrap_or_else(|| empty.path().to_path_buf());
        return Ok(StickSource {
            lib,
            analysis,
            library_id,
            _empty: Some(empty),
        });
    }
    if !matches!(source, SourceSpec::RekordboxDb { .. }) {
        return Err(CommandError(
            "Exporting to a stick works from Rekordbox's or OpenCrate's own library".into(),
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
    Ok(StickSource {
        lib,
        analysis: location.analysis_root,
        library_id,
        _empty: None,
    })
}

/// The playlists of OpenCrate's own library, to pick from for an export.
#[tauri::command]
pub async fn own_playlist_outline(app: AppHandle) -> CmdResult<Vec<PlaylistOutline>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let lib = locked(&state)?.own_parsed()?;
        Ok(parsers::outline_sized(&lib))
    })
    .await
}

/// Songs of the playlists to export that OpenCrate hasn't analysed yet.
#[derive(Debug, Serialize)]
pub struct PendingAnalysis {
    pub ids: Vec<i64>,
    /// A few of their titles, for the warning.
    pub titles: Vec<String>,
}

/// Which songs of these playlists of OpenCrate's own library still wait for
/// analysis: an export would carry them without a beatgrid.
#[tauri::command]
pub async fn stick_pending_analysis(
    app: AppHandle,
    playlists: Vec<String>,
) -> CmdResult<PendingAnalysis> {
    blocking(move || {
        let pending = locked(&app.state::<AppState>())?.own_pending_in_playlists(&playlists)?;
        Ok(PendingAnalysis {
            ids: pending.iter().map(|t| t.id).collect(),
            titles: pending.iter().take(8).map(|t| t.title.clone()).collect(),
        })
    })
    .await
}

/// How far a wait for analysis has come (`stick-analysis` events).
#[derive(Clone, Serialize)]
struct WaitProgress {
    left: usize,
    total: usize,
}

/// Ask for these songs to be analysed and wait until they all are. Gives up
/// when nothing has progressed for three minutes (e.g. the analysis module
/// is missing), so an export never waits for ever.
#[tauri::command]
pub async fn stick_wait_for_analysis(app: AppHandle, ids: Vec<i64>) -> CmdResult<()> {
    use tauri::Emitter;
    blocking(move || {
        let state = app.state::<AppState>();
        let total = ids.len();
        log::info!("stick export: waiting for {total} songs to be analysed");
        let _ = app.emit("analysis-request", &ids);
        let mut last = total;
        let mut since = std::time::Instant::now();
        loop {
            let left = locked(&state)?.own_pending_among(&ids)?;
            let _ = app.emit("stick-analysis", WaitProgress { left, total });
            if left == 0 {
                return Ok(());
            }
            if left < last {
                last = left;
                since = std::time::Instant::now();
            } else if since.elapsed().as_secs() > 180 {
                return Err(CommandError(format!(
                    "Analysis isn't getting anywhere ({left} songs still wait). Check Settings → Analysis."
                )));
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    })
    .await
}

const WAIT_KEY: &str = "stick_wait_for_analysis";

/// Whether an export from OpenCrate waits for unanalysed songs (default on).
#[tauri::command]
pub fn stick_wait_get(state: tauri::State<'_, AppState>) -> CmdResult<bool> {
    Ok(locked(&state)?.setting(WAIT_KEY)?.as_deref() != Some("0"))
}

#[tauri::command]
pub fn stick_wait_set(state: tauri::State<'_, AppState>, wait: bool) -> CmdResult<()> {
    Ok(locked(&state)?.set_setting(WAIT_KEY, if wait { "1" } else { "0" })?)
}

/// What an export to the stick would do, per format. Writes nothing.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct StickPreview {
    pub rekordbox: Option<convert::stick::StickSummary>,
    pub engine: Option<convert::stick::EnginePreview>,
}

#[tauri::command]
pub async fn stick_export_preview(
    app: AppHandle,
    source: SourceSpec,
    own: bool,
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
        let src = stick_source(&app.state::<AppState>(), &source, own)?;
        let (lib, analysis, library_id) = (&src.lib, &src.analysis, src.library_id);
        let plan = convert::stick::plan(
            lib,
            analysis,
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
            engine: engine.then(|| convert::stick::engine_preview(lib, &plan, &playlists)),
            rekordbox: rekordbox.then_some(plan.summary),
        })
    })
    .await
}

/// The names of Engine DJ's player profiles on this computer, to offer for a
/// stick (empty when Engine DJ has none).
#[tauri::command]
pub async fn stick_engine_profiles() -> CmdResult<Vec<String>> {
    blocking(|| {
        Ok(krate_core::prefs::engine::local_dir()
            .and_then(|d| krate_core::prefs::engine::list_local(&d).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
            .collect())
    })
    .await
}

/// What an export did, per format.
#[derive(Debug, Serialize)]
pub struct StickOutcome {
    /// The computer's player profile put on the stick, if one was chosen.
    pub profile: Option<String>,
    pub rekordbox: Option<convert::stick::StickResult>,
    pub engine: Option<SyncSummary>,
}

/// Export to the stick as previewed (`expected`): Rekordbox's formats
/// and/or the stick's Engine DJ library, each backed up first. Progress
/// comes as `stick-progress` events. Only ever started by hand (ROADMAP M6).
#[tauri::command]
#[allow(clippy::too_many_arguments)] // a Tauri command's arguments are what the window sends
pub async fn stick_export_apply(
    app: AppHandle,
    source: SourceSpec,
    own: bool,
    stick: String,
    playlists: Vec<String>,
    expected: StickPreview,
    engine_profile: Option<String>,
    remove_stick_only: bool,
) -> CmdResult<StickOutcome> {
    use tauri::Emitter;
    let root = backups_root(&app)?;
    blocking(move || {
        log::info!(
            "stick export: starting, {} playlists to {stick}",
            playlists.len()
        );
        let src = stick_source(&app.state::<AppState>(), &source, own)?;
        let (lib, analysis, library_id) = (&src.lib, &src.analysis, src.library_id);
        let path = std::path::Path::new(&stick);
        let plan = convert::stick::plan(lib, analysis, path, &playlists, library_id)?;
        let now = StickPreview {
            rekordbox: expected.rekordbox.as_ref().map(|_| plan.summary.clone()),
            engine: expected
                .engine
                .as_ref()
                .map(|_| convert::stick::engine_preview(lib, &plan, &playlists)),
        };
        if now != expected {
            return Err(CommandError(
                "The library or the stick changed since the preview; please preview again".into(),
            ));
        }
        // Songs that would leave the stick's playlists (not in this
        // computer's library any more) go only with the user's say-so.
        if expected.rekordbox.is_some()
            && !remove_stick_only
            && !plan.summary.stick_only_songs.is_empty()
        {
            let names: Vec<String> = plan
                .summary
                .stick_only_songs
                .iter()
                .map(|(p, n)| format!("{p} ({n})"))
                .collect();
            return Err(CommandError(format!(
                "Exporting would remove songs from playlists on the stick that aren't in this computer's library: {}. \
                 Tick \"Remove them from the stick\" in the preview, or import those playlists from the stick first.",
                names.join(", ")
            )));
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
                lib,
                &plan,
                &playlists,
                &root,
                rekordbox.is_none(),
                // Waveforms made for Engine DJ are kept in OpenCrate's own
                // library, so the next export needn't decode those songs.
                &|file, overview| {
                    if let Ok(mut library) = app.state::<AppState>().library.lock()
                        && let Err(e) = library.own_store_overview(file, overview)
                    {
                        log::warn!("couldn't keep the waveform of {file}: {e}");
                    }
                },
                progress,
            )?),
            None => None,
        };
        // The stick keeps its own player preferences unless a computer
        // profile was chosen.
        let profile = match (&engine, engine_profile) {
            (Some(_), Some(name)) => {
                krate_core::prefs::engine::put_on_stick(path, &name, &root)?;
                Some(name)
            }
            _ => None,
        };
        Ok(StickOutcome {
            profile,
            rekordbox,
            engine,
        })
    })
    .await
}

// ---- Importing a library on this computer into OpenCrate (by hand) ----

use krate_core::library::versions::VersionOrigin;
use krate_core::library::{OwnImportOptions, OwnImportPreview, OwnImported};

/// A library's name and the origin its versions are kept under: the same
/// one as when importing from a stick, so a library never has two sets.
fn own_import_origin(state: &AppState, source: &SourceSpec) -> CmdResult<(String, VersionOrigin)> {
    use krate_core::model::SourceKind;
    let reference = LibraryRef::from_source(source)?;
    let kind = SourceKind::parse(&reference.kind)
        .ok_or_else(|| CommandError("unknown library kind".into()))?;
    let name = locked(state)?
        .sources()?
        .into_iter()
        .find(|s| s.kind == kind && s.path == reference.path)
        .map(|s| s.name)
        .unwrap_or_else(|| match kind {
            SourceKind::EngineDj => "Engine DJ".into(),
            _ => "Rekordbox".into(),
        });
    let origin = VersionOrigin {
        kind,
        key: reference.path,
        label: format!("{name} (this computer)"),
    };
    Ok((name, origin))
}

/// One library of an import.
#[derive(Debug, Serialize)]
pub struct OwnImportLibraryPreview {
    pub name: String,
    pub preview: OwnImportPreview,
}

/// What importing libraries on this computer (Rekordbox, Engine DJ) into
/// OpenCrate would do, per library. Writes nothing.
#[tauri::command]
pub async fn own_import_preview(
    app: AppHandle,
    sources: Vec<SourceSpec>,
    options: OwnImportOptions,
) -> CmdResult<Vec<OwnImportLibraryPreview>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let mut out = Vec::new();
        for source in &sources {
            let (name, _) = own_import_origin(&state, source)?;
            let parsed = parsers::load(source)?;
            let preview = locked(&state)?.own_import_preview(&parsed, &options)?;
            out.push(OwnImportLibraryPreview { name, preview });
        }
        Ok(out)
    })
    .await
}

/// One library's part of an import.
#[derive(Debug, Serialize)]
pub struct OwnImportLibraryDone {
    pub name: String,
    pub imported: OwnImported,
}

#[derive(Debug, Serialize)]
pub struct OwnImportDone {
    pub libraries: Vec<OwnImportLibraryDone>,
    /// Choices that changed because of the defaults in Settings.
    pub chosen: usize,
}

/// Import songs (added where their files are: never copied or moved) and
/// playlists into OpenCrate's own library from each library, keeping every
/// library's cues, grids and info as versions. With `choose`, songs then use
/// the versions the user's defaults say (Settings → Cues, grids and track
/// info), where they have no choice yet, or for all of them with `replace`.
/// Only adds: nothing is removed from OpenCrate, and the libraries are only
/// read.
#[tauri::command]
pub async fn own_import_apply(
    app: AppHandle,
    sources: Vec<SourceSpec>,
    options: OwnImportOptions,
    choose: bool,
    replace: bool,
) -> CmdResult<OwnImportDone> {
    use tauri::Emitter;
    blocking(move || {
        let state = app.state::<AppState>();
        let mut libraries = Vec::new();
        let mut matched: Vec<i64> = Vec::new();
        for source in &sources {
            let (name, origin) = own_import_origin(&state, source)?;
            let parsed = parsers::load(source)?;
            let imported = locked(&state)?.import_into_own(&parsed, &origin, &options)?;
            for id in &imported.matched {
                if !matched.contains(id) {
                    matched.push(*id);
                }
            }
            libraries.push(OwnImportLibraryDone { name, imported });
        }
        // Every library is in: now the defaults say what songs use.
        let chosen = if choose {
            locked(&state)?.apply_version_defaults(&matched, replace)?
        } else {
            0
        };
        // Whoever analyses new tracks listens for this (after the choices,
        // so songs that use another library's grid aren't analysed).
        let _ = app.emit("library-music-added", ());
        Ok(OwnImportDone { libraries, chosen })
    })
    .await
}

// ---- OpenCrate as the main library (docs/design/takeover.md) ----

/// A library on this computer that can be taken over, and whether it has been.
#[derive(Debug, Serialize)]
pub struct TakeoverLibrary {
    pub name: String,
    pub kind: String,
    pub path: String,
    /// The library's own id, once taken over (Rekordbox's DBID, Engine DJ's uuid).
    pub identity: Option<String>,
    pub taken_over_at: Option<String>,
}

/// The libraries on this computer OpenCrate can take over: the ones it finds.
fn takeover_candidates() -> Vec<(String, SourceSpec)> {
    let mut out = Vec::new();
    if rekordbox_db::detect().is_some() {
        out.push(("Rekordbox".into(), SourceSpec::RekordboxDb { path: None }));
    }
    if engine_dj::detect().is_some() {
        out.push(("Engine DJ".into(), SourceSpec::EngineDj { path: None }));
    }
    out
}

/// Which libraries on this computer are there to take over, and which have
/// been. Reads nothing from them.
#[tauri::command]
pub async fn takeover_status(app: AppHandle) -> CmdResult<Vec<TakeoverLibrary>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let mut out = Vec::new();
        for (name, source) in takeover_candidates() {
            let reference = LibraryRef::from_source(&source)?;
            let done = locked(&state)?.taken_over(&reference)?;
            out.push(TakeoverLibrary {
                name,
                kind: reference.kind,
                path: reference.path,
                identity: done.as_ref().and_then(|(i, _)| i.clone()),
                taken_over_at: done.map(|(_, at)| at),
            });
        }
        Ok(out)
    })
    .await
}

/// One library's part of a takeover.
#[derive(Debug, Serialize)]
pub struct TakeoverLibraryDone {
    pub name: String,
    pub report: krate_core::library::TakeoverReport,
}

/// Take every library on this computer over into OpenCrate's own library:
/// import it whole (songs where their files are, playlists, every cues /
/// grid / info version), link its tracks to OpenCrate's songs and keep its
/// identity. The libraries are only read. Songs then use the versions the
/// Settings defaults say, where they have no choice yet.
#[tauri::command]
pub async fn takeover_apply(app: AppHandle) -> CmdResult<Vec<TakeoverLibraryDone>> {
    use tauri::Emitter;
    blocking(move || {
        let state = app.state::<AppState>();
        let options = OwnImportOptions {
            playlists: Vec::new(),
            info: true,
            // Rekordbox's sampler files aren't the user's music.
            sampler: false,
        };
        let mut done = Vec::new();
        let mut matched: Vec<i64> = Vec::new();
        for (_, source) in takeover_candidates() {
            let (name, origin) = own_import_origin(&state, &source)?;
            let reference = LibraryRef::from_source(&source)?;
            let identity = match &source {
                SourceSpec::RekordboxDb { .. } => rekordbox_db::detect()
                    .and_then(|l| rekordbox_db::library_id(&l).transpose())
                    .transpose()?
                    .map(|id| id.to_string()),
                SourceSpec::EngineDj { path } => {
                    let dir = path
                        .as_ref()
                        .map(PathBuf::from)
                        .or_else(engine_dj::detect)
                        .ok_or_else(|| CommandError("Engine Library not found".into()))?;
                    Some(engine_dj::library_uuid(&dir)?)
                }
                _ => None,
            };
            let parsed = parsers::load(&source)?;
            let report = locked(&state)?.take_over(
                &parsed,
                &reference,
                identity.as_deref(),
                &origin,
                &options,
            )?;
            for id in &report.imported.matched {
                if !matched.contains(id) {
                    matched.push(*id);
                }
            }
            done.push(TakeoverLibraryDone { name, report });
        }
        locked(&state)?.apply_version_defaults(&matched, false)?;
        let _ = app.emit("library-music-added", ());
        Ok(done)
    })
    .await
}
