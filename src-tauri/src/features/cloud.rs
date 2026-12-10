//! Cloud feature: backing up OpenCrate's library and the DJ libraries to a
//! synced folder or Dropbox (through the rclone module), and getting them
//! back. The work is `krate_core::cloud`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use krate_core::apps::{self, AppId};
use krate_core::cloud::backup::{self, Choices, Kind};
use krate_core::cloud::rclone::{self, RcloneStore};
use krate_core::cloud::store::{FolderStore, Store};
use krate_core::cloud::{Destination, ROOT};
use krate_core::convert::engine_dj::is_engine_running;
use krate_core::library::Library;
use krate_core::model::SourceKind;
use krate_core::parsers::traktor_nml::is_traktor_running;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::*;

/// The remote's name in OpenCrate's rclone config.
const DROPBOX: &str = "dropbox";

/// OpenCrate's database file of this run (set at startup).
static DATABASE: OnceLock<PathBuf> = OnceLock::new();
/// What a restore at this start did, to be told to the user.
static STARTUP_NOTE: Mutex<Option<String>> = Mutex::new(None);
/// One backup, restore or delete at a time.
static BUSY: Mutex<()> = Mutex::new(());

// The status bar's ✕, per kind of task.
static BACKUP_STOP: AtomicBool = AtomicBool::new(false);
static RESTORE_STOP: AtomicBool = AtomicBool::new(false);
static LIST_STOP: AtomicBool = AtomicBool::new(false);
static CONNECT_STOP: AtomicBool = AtomicBool::new(false);

/// Called during setup, before the database is opened: swap in a restore the
/// user asked for. Whatever happens, the app then opens `db`.
pub fn startup(db: &Path) {
    let _ = DATABASE.set(db.to_path_buf());
    let note = match backup::apply_pending(db) {
        Ok(None) => return,
        Ok(Some(done)) => {
            let kept = done
                .replaced
                .as_deref()
                .and_then(Path::file_name)
                .map(|n| format!(" The previous one is kept as {}.", n.to_string_lossy()))
                .unwrap_or_default();
            format!("OpenCrate's library was restored from the cloud backup.{kept}")
        }
        Err(e) => {
            log::error!("cloud restore failed: {e}");
            format!("The cloud backup couldn't be restored ({e}). Your library is unchanged.")
        }
    };
    if let Ok(mut slot) = STARTUP_NOTE.lock() {
        *slot = Some(note);
    }
}

fn database(state: &AppState) -> CmdResult<&'static PathBuf> {
    if let Some(problem) = &state.data_problem {
        return Err(CommandError(problem.clone()));
    }
    if state.newer_library {
        return Err(CommandError("update OpenCrate first".into()));
    }
    DATABASE
        .get()
        .ok_or_else(|| CommandError("OpenCrate's library isn't open".into()))
}

fn rclone_config(app: &AppHandle) -> CmdResult<PathBuf> {
    data_dir(app).map(|d| d.join("rclone.conf"))
}

fn rclone_binary(app: &AppHandle) -> CmdResult<Option<PathBuf>> {
    Ok(rclone::binary_in(&data_dir(app)?.join("modules")))
}

fn destination(lib: &Library) -> CmdResult<Option<Destination>> {
    Ok(lib
        .setting(backup::KEY_DESTINATION)?
        .and_then(|json| serde_json::from_str(&json).ok()))
}

fn choices(lib: &Library) -> CmdResult<Choices> {
    Ok(lib
        .setting(backup::KEY_CHOICES)?
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default())
}

fn json<T: Serialize>(value: &T) -> CmdResult<String> {
    serde_json::to_string(value).map_err(|e| CommandError(e.to_string()))
}

/// This computer's id and name, made the first time.
fn device(lib: &mut Library) -> CmdResult<(String, String)> {
    let id = match lib.setting(backup::KEY_DEVICE_ID)? {
        Some(id) => id,
        None => {
            let id = backup::new_device_id();
            lib.set_setting(backup::KEY_DEVICE_ID, &id)?;
            id
        }
    };
    let name = match lib.setting(backup::KEY_DEVICE_NAME)? {
        Some(name) => name,
        None => {
            let host = krate_core::util::computer_name();
            let name = host.trim_end_matches(".local").to_string();
            lib.set_setting(backup::KEY_DEVICE_NAME, &name)?;
            name
        }
    };
    Ok((id, name))
}

/// The configured destination, ready to use.
fn open_store(app: &AppHandle, destination: &Destination) -> CmdResult<Box<dyn Store>> {
    Ok(match destination {
        Destination::Folder { path } => Box::new(FolderStore::new(path)?),
        Destination::Rclone { remote } => {
            let binary = rclone_binary(app)?
                .ok_or_else(|| CommandError("the rclone module isn't installed".into()))?;
            let config = rclone_config(app)?;
            if !rclone::is_connected(&config, remote) {
                return Err(CommandError("Dropbox isn't connected".into()));
            }
            Box::new(RcloneStore::new(&binary, &config, remote)?)
        }
    })
}

fn store(app: &AppHandle) -> CmdResult<Box<dyn Store>> {
    let state = app.state::<AppState>();
    let chosen = destination(&*locked(&state)?)?
        .ok_or_else(|| CommandError("choose where to keep the backups first".into()))?;
    open_store(app, &chosen)
}

/// The DJ library of one app on this computer: the one OpenCrate uses, else
/// the one in its default place. Sticks don't count.
fn dj_library(lib: &Library, kind: SourceKind, app: AppId) -> CmdResult<Option<PathBuf>> {
    let detected = apps::all()
        .into_iter()
        .find(|a| a.id == app)
        .and_then(|a| a.detected);
    let mut added: Vec<String> = lib
        .sources()?
        .into_iter()
        .filter(|s| s.kind == kind)
        .map(|s| s.path)
        .collect();
    // The default location first, when it's among them.
    added.sort_by_key(|p| !detected.as_deref().is_some_and(|d| apps::same_path(p, d)));
    Ok(added
        .into_iter()
        .chain(detected)
        .find_map(|p| apps::resolve(app, Path::new(&p)).ok()))
}

struct DjLibraries {
    rekordbox: Option<PathBuf>,
    engine: Option<PathBuf>,
    analysis: Option<PathBuf>,
    traktor: Option<PathBuf>,
}

fn dj_libraries(lib: &Library) -> CmdResult<DjLibraries> {
    let rekordbox = dj_library(lib, SourceKind::RekordboxDb, AppId::RekordboxDb)?;
    let analysis = rekordbox
        .as_deref()
        .and_then(Path::parent)
        .map(|d| d.join("share"))
        .filter(|d| d.is_dir());
    Ok(DjLibraries {
        rekordbox,
        engine: dj_library(lib, SourceKind::EngineDj, AppId::EngineDj)?,
        analysis,
        traktor: dj_library(lib, SourceKind::TraktorNml, AppId::TraktorNml)?,
    })
}

#[derive(Serialize)]
pub struct CloudView {
    destination: Option<Destination>,
    /// Where the copies are inside the destination.
    folder_name: &'static str,
    device_id: String,
    device_name: String,
    include: Choices,
    restore_pending: Option<backup::Pending>,
}

#[tauri::command]
pub fn cloud_get(app: AppHandle) -> CmdResult<CloudView> {
    let state = app.state::<AppState>();
    let db = database(&state)?;
    let mut lib = locked(&state)?;
    let (device_id, device_name) = device(&mut lib)?;
    Ok(CloudView {
        destination: destination(&lib)?,
        folder_name: ROOT,
        device_id,
        device_name,
        include: choices(&lib)?,
        restore_pending: backup::pending(db),
    })
}

/// What a restore did at this start, if there was one.
#[tauri::command]
pub fn cloud_startup_note() -> Option<String> {
    STARTUP_NOTE.lock().ok()?.clone()
}

/// One thing that can be backed up.
#[derive(Serialize)]
pub struct Item {
    kind: Kind,
    /// Where it was found (None: not on this computer).
    path: Option<String>,
    /// Roughly how big it is, in bytes.
    size: u64,
}

fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries.flatten().map(|e| tree_size(&e.path())).sum()
}

#[tauri::command]
pub async fn cloud_items(app: AppHandle) -> CmdResult<Vec<Item>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let db = database(&state)?;
        let found = dj_libraries(&*locked(&state)?)?;
        let item = |kind, path: Option<&PathBuf>, size: u64| Item {
            kind,
            path: path.map(|p| p.display().to_string()),
            size,
        };
        let engine_size = found.engine.as_ref().map_or(0, |dir| {
            fs::read_dir(dir.join("Database2"))
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".db"))
                .map(|e| tree_size(&e.path()))
                .sum()
        });
        Ok(vec![
            item(Kind::Opencrate, Some(db), tree_size(db)),
            item(
                Kind::RekordboxDb,
                found.rekordbox.as_ref(),
                found.rekordbox.as_deref().map_or(0, tree_size),
            ),
            item(Kind::EngineDj, found.engine.as_ref(), engine_size),
            item(
                Kind::RekordboxAnalysis,
                found.analysis.as_ref(),
                found.analysis.as_deref().map_or(0, tree_size),
            ),
            item(
                Kind::Traktor,
                found.traktor.as_ref(),
                found.traktor.as_deref().map_or(0, tree_size),
            ),
        ])
    })
    .await
}

#[tauri::command]
pub fn cloud_set_include(app: AppHandle, include: Choices) -> CmdResult<()> {
    let state = app.state::<AppState>();
    database(&state)?;
    locked(&state)?.set_setting(backup::KEY_CHOICES, &json(&include)?)?;
    Ok(())
}

#[tauri::command]
pub fn cloud_set_destination(app: AppHandle, destination: Destination) -> CmdResult<()> {
    let state = app.state::<AppState>();
    database(&state)?;
    match &destination {
        Destination::Folder { path } => {
            if !path.is_absolute() || !path.is_dir() {
                return Err(CommandError("choose an existing folder".into()));
            }
            let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            if real(path).starts_with(real(&data_dir(&app)?)) {
                return Err(CommandError(
                    "choose a folder outside OpenCrate's own data folder".into(),
                ));
            }
            log::info!("cloud destination: folder {}", path.display());
        }
        Destination::Rclone { remote } => {
            if remote != DROPBOX {
                return Err(CommandError("unknown cloud service".into()));
            }
            log::info!("cloud destination: {remote}");
        }
    }
    locked(&state)?.set_setting(backup::KEY_DESTINATION, &json(&destination)?)?;
    Ok(())
}

#[derive(Serialize)]
pub struct BackupDone {
    backup: backup::Backup,
    /// Ticked things that were left out, and why.
    skipped: Vec<String>,
}

fn busy() -> CmdResult<std::sync::MutexGuard<'static, ()>> {
    BUSY.try_lock()
        .map_err(|_| CommandError("another cloud task is still running".into()))
}

fn progress_to(app: &AppHandle) -> impl Fn(&str) + use<> {
    let app = app.clone();
    move |text: &str| {
        let _ = app.emit("cloud-progress", text);
    }
}

#[tauri::command]
pub async fn cloud_backup_now(app: AppHandle) -> CmdResult<BackupDone> {
    blocking(move || {
        let _one = busy()?;
        BACKUP_STOP.store(false, Ordering::Relaxed);
        let state = app.state::<AppState>();
        let db = database(&state)?;
        let destination_store = store(&app)?;
        let (include, found, id, name) = {
            let mut lib = locked(&state)?;
            let (id, name) = device(&mut lib)?;
            (choices(&lib)?, dj_libraries(&lib)?, id, name)
        };
        let mut skipped = Vec::new();
        let rekordbox_open = rbox_running();
        // A library that is being written to may be copied half-changed.
        let mut wanted =
            |on: bool, kind: Kind, path: Option<PathBuf>, open: bool, app_name: &str| {
                let path = path.filter(|_| on)?;
                if open {
                    skipped.push(format!(
                        "{} (close {app_name} and back up again)",
                        kind.name()
                    ));
                    return None;
                }
                Some(path)
            };
        let sources = backup::Sources {
            opencrate: include.opencrate.then(|| db.clone()),
            rekordbox_db: wanted(
                include.rekordbox,
                Kind::RekordboxDb,
                found.rekordbox,
                rekordbox_open,
                "Rekordbox",
            ),
            engine: wanted(
                include.engine,
                Kind::EngineDj,
                found.engine,
                is_engine_running(),
                "Engine DJ",
            ),
            analysis: wanted(
                include.analysis,
                Kind::RekordboxAnalysis,
                found.analysis,
                rekordbox_open,
                "Rekordbox",
            ),
            traktor: wanted(
                include.traktor,
                Kind::Traktor,
                found.traktor,
                is_traktor_running(),
                "Traktor",
            ),
            music: Vec::new(),
        };
        let nothing = sources.opencrate.is_none()
            && sources.rekordbox_db.is_none()
            && sources.engine.is_none()
            && sources.analysis.is_none()
            && sources.traktor.is_none();
        if nothing {
            return Err(CommandError(if skipped.is_empty() {
                "nothing is ticked that is on this computer".into()
            } else {
                format!("nothing was backed up: {}", skipped.join(", "))
            }));
        }
        let progress = progress_to(&app);
        let backup = backup::create(
            destination_store.as_ref(),
            &sources,
            &backup::Device {
                id: &id,
                name: &name,
            },
            &backup::Run {
                automatic: false,
                app_version: &app.package_info().version.to_string(),
                now: krate_core::util::now_unix(),
                work_dir: &data_dir(&app)?.join("cloud-temp"),
                backups_root: &backups_root(&app)?,
                keep_local: BACKUPS_TO_KEEP,
                cancel: &BACKUP_STOP,
                progress: &progress,
            },
        )?;
        Ok(BackupDone { backup, skipped })
    })
    .await
}

#[tauri::command]
pub async fn cloud_backups(app: AppHandle) -> CmdResult<backup::Listing> {
    blocking(move || {
        LIST_STOP.store(false, Ordering::Relaxed);
        Ok(backup::list(store(&app)?.as_ref(), &LIST_STOP)?)
    })
    .await
}

/// Restore one part of a backup. Returns what to tell the user.
#[tauri::command]
pub async fn cloud_restore(app: AppHandle, id: String, kind: Kind) -> CmdResult<String> {
    blocking(move || {
        let _one = busy()?;
        RESTORE_STOP.store(false, Ordering::Relaxed);
        let state = app.state::<AppState>();
        let db = database(&state)?;
        let store = store(&app)?;
        Ok(match kind {
            Kind::Opencrate => {
                backup::stage_restore(store.as_ref(), &id, db, &RESTORE_STOP)?;
                "Downloaded and checked. OpenCrate's library is restored when you restart OpenCrate."
                    .to_string()
            }
            Kind::RekordboxDb | Kind::EngineDj | Kind::Traktor => {
                backup::download_library(
                    store.as_ref(),
                    &id,
                    kind,
                    &backups_root(&app)?,
                    &RESTORE_STOP,
                )?;
                format!(
                    "Downloaded the {}. Nothing is changed yet: restore it under Backups → Libraries.",
                    kind.name()
                )
            }
            Kind::Music => {
                return Err(CommandError("restoring music isn't built yet".into()));
            }
            Kind::RekordboxAnalysis => {
                let progress = progress_to(&app);
                let done = backup::restore_analysis(
                    store.as_ref(),
                    &id,
                    &data_dir(&app)?.join("cloud-restores"),
                    &rbox_running,
                    &RESTORE_STOP,
                    &progress,
                )?;
                let kept = done
                    .kept_in
                    .map(|p| format!(" The replaced files are kept in {}.", p.display()))
                    .unwrap_or_default();
                format!(
                    "Analysis files restored: {} added, {} replaced.{kept}",
                    done.added, done.replaced
                )
            }
        })
    })
    .await
}

#[tauri::command]
pub fn cloud_cancel_restore(app: AppHandle) -> CmdResult<()> {
    let _one = busy()?;
    Ok(backup::cancel_pending(database(&app.state::<AppState>())?)?)
}

#[tauri::command]
pub async fn cloud_delete_backup(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(move || {
        let _one = busy()?;
        Ok(backup::delete(store(&app)?.as_ref(), &id)?)
    })
    .await
}

/// The status bar's ✕.
#[tauri::command]
pub fn cloud_stop(task: &str) {
    match task {
        "backup" => &BACKUP_STOP,
        "restore" => &RESTORE_STOP,
        "list" => &LIST_STOP,
        _ => &CONNECT_STOP,
    }
    .store(true, Ordering::Relaxed);
}

#[derive(Serialize)]
pub struct RcloneStatus {
    installed: bool,
    connected: bool,
}

#[tauri::command]
pub async fn cloud_rclone_status(app: AppHandle) -> CmdResult<RcloneStatus> {
    blocking(move || {
        Ok(RcloneStatus {
            installed: rclone_binary(&app)?.is_some(),
            connected: rclone::is_connected(&rclone_config(&app)?, DROPBOX),
        })
    })
    .await
}

/// Sign in to Dropbox in the browser.
#[tauri::command]
pub async fn cloud_connect_dropbox(app: AppHandle) -> CmdResult<()> {
    blocking(move || {
        CONNECT_STOP.store(false, Ordering::Relaxed);
        let binary = rclone_binary(&app)?
            .ok_or_else(|| CommandError("the rclone module isn't installed".into()))?;
        rclone::connect_dropbox(&binary, &rclone_config(&app)?, DROPBOX, &CONNECT_STOP)?;
        log::info!("Dropbox connected");
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn cloud_disconnect_dropbox(app: AppHandle) -> CmdResult<()> {
    blocking(move || {
        rclone::disconnect(&rclone_config(&app)?, DROPBOX)?;
        log::info!("Dropbox disconnected");
        Ok(())
    })
    .await
}
