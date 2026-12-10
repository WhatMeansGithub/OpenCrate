//! Cloud feature: backing up OpenCrate's library and the DJ libraries to a
//! synced folder, or a cloud service or server (through the rclone module),
//! and getting them back. The work is `krate_core::cloud`; [`auto`] watches for changes and
//! [`state`] remembers what is already there.

pub mod auto;
pub mod moving;
mod state;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use krate_core::apps::{self, AppId};
use krate_core::cloud::backup::{self, Choices, Kind};
use krate_core::cloud::rclone::{self, RcloneStore};
use krate_core::cloud::services::{self, Browser, Drive, Login, Prepared, Service};
use krate_core::cloud::store::{FolderStore, Store};
use krate_core::cloud::{Destination, ROOT};
use krate_core::convert::engine_dj::is_engine_running;
use krate_core::library::Library;
use krate_core::model::SourceKind;
use krate_core::parsers::traktor_nml::is_traktor_running;
use reqwest::header::{AUTHORIZATION, HeaderValue};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::*;
use krate_core::backup as local;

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
/// A backup the user started is running (for the libraries' marks).
static MANUAL: AtomicBool = AtomicBool::new(false);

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
                let name = Service::from_remote(remote).map_or("the account", Service::name);
                return Err(CommandError(format!("{name} isn't connected")));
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
    /// Where backups were before, while they can still be moved.
    previous: Option<Destination>,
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
        previous: moving::previous(&lib)?,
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
    /// How many files (music only).
    count: Option<usize>,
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
            count: None,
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
        let music = auto::music_now(&app)?;
        let music = Item {
            kind: Kind::Music,
            path: (!music.files.is_empty()).then(String::new),
            size: music.bytes,
            count: Some(music.files.len()),
        };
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
            music,
        ])
    })
    .await
}

/// Room left where the backups go.
#[derive(Serialize)]
pub struct Space {
    /// Bytes free in the destination, if it says (for a synced folder: on
    /// this computer's drive).
    free: Option<u64>,
    /// The service that syncs the folder: its own storage must have room too.
    service: Option<&'static str>,
}

#[tauri::command]
pub async fn cloud_space(app: AppHandle) -> CmdResult<Space> {
    blocking(move || {
        let chosen = destination(&*locked(&app.state::<AppState>())?)?
            .ok_or_else(|| CommandError("choose where to keep the backups first".into()))?;
        Ok(Space {
            free: open_store(&app, &chosen)?.free_space()?,
            service: match &chosen {
                Destination::Folder { path } => krate_core::datadir::synced_service(path),
                Destination::Rclone { .. } => None,
            },
        })
    })
    .await
}

#[tauri::command]
pub fn cloud_set_include(app: AppHandle, include: Choices) -> CmdResult<()> {
    let state = app.state::<AppState>();
    database(&state)?;
    locked(&state)?.set_setting(backup::KEY_CHOICES, &json(&include)?)?;
    auto::changed(&app);
    Ok(())
}

#[tauri::command]
pub fn cloud_set_destination(app: AppHandle, destination: Option<Destination>) -> CmdResult<()> {
    let state = app.state::<AppState>();
    database(&state)?;
    match &destination {
        None => log::info!("cloud destination: none"),
        Some(Destination::Folder { path }) => {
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
        Some(Destination::Rclone { remote }) => {
            if Service::from_remote(remote).is_none() {
                return Err(CommandError("unknown cloud service".into()));
            }
            log::info!("cloud destination: {remote}");
        }
    }
    let value = match &destination {
        Some(destination) => json(destination)?,
        None => String::new(),
    };
    {
        let mut lib = locked(&state)?;
        let old = self::destination(&lib)?;
        moving::destination_changed(
            &mut lib,
            database(&state)?,
            old.as_ref(),
            destination.as_ref(),
        )?;
        lib.set_setting(backup::KEY_DESTINATION, &value)?;
    }
    auto::gave_up(String::new());
    auto::changed(&app);
    Ok(())
}

#[derive(Serialize)]
pub struct BackupDone {
    backup: backup::Backup,
    /// Ticked things that were left out, and why.
    skipped: Vec<String>,
    /// Files copied into iCloud Drive that it hasn't uploaded yet.
    not_uploaded: usize,
}

/// Only one cloud task at a time. A manual one doesn't wait for an automatic
/// backup: that one is asked to stop (what it uploaded stays, so nothing is
/// sent twice).
fn busy() -> CmdResult<MutexGuard<'static, ()>> {
    if let Ok(guard) = BUSY.try_lock() {
        return Ok(guard);
    }
    if !auto::RUNNING.load(Ordering::Relaxed) {
        return Err(CommandError("another cloud task is still running".into()));
    }
    auto::PREEMPTED.store(true, Ordering::Relaxed);
    auto::STOP.store(true, Ordering::Relaxed);
    BUSY.lock()
        .map_err(|_| CommandError("cloud tasks are unavailable after an internal error".into()))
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
        MANUAL.store(true, Ordering::Relaxed);
        auto::changed(&app);
        let result = run_backup(&app, false, &BACKUP_STOP, &progress_to(&app));
        MANUAL.store(false, Ordering::Relaxed);
        if result.is_ok() {
            auto::gave_up(String::new());
        }
        auto::changed(&app);
        result
    })
    .await
}

/// Back up what is ticked, and remember it. The caller holds [`BUSY`].
fn run_backup(
    app: &AppHandle,
    automatic: bool,
    cancel: &AtomicBool,
    progress: &dyn Fn(&str),
) -> CmdResult<BackupDone> {
    let state = app.state::<AppState>();
    let db = database(&state)?;
    let (chosen, mut include, found, id, name) = {
        let mut lib = locked(&state)?;
        let (id, name) = device(&mut lib)?;
        let chosen = destination(&lib)?
            .ok_or_else(|| CommandError("choose where to keep the backups first".into()))?;
        (chosen, choices(&lib)?, dj_libraries(&lib)?, id, name)
    };
    let destination_store = open_store(app, &chosen)?;
    let previous = state::load(db);
    // Music goes by itself only after the user once sent it.
    if automatic {
        include.music &= previous
            .as_ref()
            .is_some_and(|s| s.destination == chosen && s.music_by_hand);
    }
    let music = if include.music {
        progress("Looking at your music files");
        auto::music_now(app)?
    } else {
        Default::default()
    };
    // Fingerprints from before the copy: a change made while it runs is
    // still waiting afterwards.
    let mut sent = auto::found(&include, &found, db, Some(&music))?;
    if include.music {
        auto::remember_music(&sent, music.clone());
    }

    let mut skipped = Vec::new();
    let rekordbox_open = rbox_running();
    // A library that is being written to may be copied half-changed.
    let mut wanted = |on: bool, kind: Kind, path: Option<PathBuf>, open: bool, app_name: &str| {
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
        music: music.files,
    };
    sent.retain(|f| match f.kind {
        Kind::Opencrate => sources.opencrate.is_some(),
        Kind::RekordboxDb => sources.rekordbox_db.is_some(),
        Kind::EngineDj => sources.engine.is_some(),
        Kind::RekordboxAnalysis => sources.analysis.is_some(),
        Kind::Traktor => sources.traktor.is_some(),
        Kind::Music => !sources.music.is_empty(),
    });
    let started = sent.iter().find(|f| f.kind == Kind::Music);
    if let Some(music) = started.filter(|_| !automatic) {
        let mut state = previous
            .clone()
            .filter(|s| s.destination == chosen)
            .unwrap_or_else(|| state::State::new(&chosen));
        state.start_music(music);
        state::save(db, &state);
    }
    if sent.is_empty() {
        return Err(CommandError(if skipped.is_empty() {
            "nothing is ticked that is on this computer".into()
        } else {
            format!("nothing was backed up: {}", skipped.join(", "))
        }));
    }
    let backup = backup::create(
        destination_store.as_ref(),
        &sources,
        &backup::Device {
            id: &id,
            name: &name,
        },
        &backup::Run {
            automatic,
            app_version: &app.package_info().version.to_string(),
            now: krate_core::util::now_unix(),
            work_dir: &data_dir(app)?.join("cloud-temp"),
            backups_root: &backups_root(app)?,
            keep_local: BACKUPS_TO_KEEP,
            cancel,
            progress,
        },
    )?;
    let holds: Vec<Kind> = backup.parts.iter().map(|p| p.kind).collect();
    state::save(
        db,
        &state::record(
            previous,
            &chosen,
            state::Made {
                id: &backup.id,
                at: backup.created_at,
                sent: &sent,
                holds: &holds,
                warnings: backup.warnings.clone(),
                by_hand: !automatic,
            },
        ),
    );
    Ok(BackupDone {
        backup,
        skipped,
        not_uploaded: auto::waiting_for_icloud(&chosen, &id),
    })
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
                let closed = || match auto::open_app(kind) {
                    Some(app_name) => Err(CommandError(format!(
                        "{app_name} is running; close it before restoring"
                    ))),
                    None => Ok(()),
                };
                // Before the download, so nothing is fetched for nothing.
                closed()?;
                let root = backups_root(&app)?;
                let dir = backup::download_library(
                    store.as_ref(),
                    &id,
                    kind,
                    &root,
                    &RESTORE_STOP,
                )?;
                let info = local::list(&root)?
                    .into_iter()
                    .find(|b| b.dir == dir)
                    .ok_or_else(|| CommandError("the download couldn't be found".into()))?;
                // It may have been opened while downloading.
                closed()?;
                match local::restore(&info, &root) {
                    Ok(_) => format!(
                        "Restored the {}. What it held before is under Backups → Libraries.",
                        kind.name()
                    ),
                    // The only thing it refuses as unsupported.
                    Err(krate_core::Error::Unsupported(_)) => format!(
                        "The {} on this computer is already the same as that backup. Nothing was changed.",
                        kind.name()
                    ),
                    Err(e) => return Err(e.into()),
                }
            }
            Kind::Music => {
                let progress = progress_to(&app);
                let done =
                    backup::restore_music(store.as_ref(), &id, &RESTORE_STOP, &progress)?;
                let different = match done.different {
                    0 => String::new(),
                    n => format!(" {n} differ from the backup and were left as they are."),
                };
                format!(
                    "Music restored: {} copied back, {} already there.{different}",
                    done.added, done.present
                )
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
pub async fn cloud_cancel_restore(app: AppHandle) -> CmdResult<()> {
    blocking(move || {
        let _one = busy()?;
        Ok(backup::cancel_pending(database(&app.state::<AppState>())?)?)
    })
    .await
}

#[tauri::command]
pub async fn cloud_delete_backup(app: AppHandle, id: String) -> CmdResult<()> {
    blocking(move || {
        let _one = busy()?;
        backup::delete(store(&app)?.as_ref(), &id)?;
        let db = database(&app.state::<AppState>())?;
        if let Some(mut remembered) = state::load(db) {
            remembered.deleted(&id);
            state::save(db, &remembered);
        }
        auto::changed(&app);
        Ok(())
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
        "move" => &moving::STOP,
        "auto" => &auto::STOP,
        _ => &CONNECT_STOP,
    }
    .store(true, Ordering::Relaxed);
}

/// One service that needs no app of its own.
#[derive(Serialize)]
pub struct ServiceView {
    id: Service,
    name: &'static str,
    /// Signed in to in the browser; the others take a form.
    in_browser: bool,
    connected: bool,
    /// Why it can't be used in this copy of OpenCrate.
    unavailable: Option<String>,
}

#[derive(Serialize)]
pub struct Services {
    /// The rclone module.
    installed: bool,
    services: Vec<ServiceView>,
}

const NO_GOOGLE_CLIENT: &str = "Google Drive isn't set up in this copy of OpenCrate: Google \
    wants each app to sign in with its own key, and this one has none. Use a folder that \
    Google Drive's app keeps in step instead.";

#[tauri::command]
pub async fn cloud_services(app: AppHandle) -> CmdResult<Services> {
    blocking(move || {
        let config = rclone_config(&app)?;
        let google = match services::google_client(&data_dir(&app)?) {
            Ok(Some(_)) => None,
            Ok(None) => Some(NO_GOOGLE_CLIENT.to_string()),
            Err(e) => Some(e.to_string()),
        };
        Ok(Services {
            installed: rclone_binary(&app)?.is_some(),
            services: Service::ALL
                .into_iter()
                .map(|id| ServiceView {
                    id,
                    name: id.name(),
                    in_browser: id.in_browser(),
                    connected: rclone::is_connected(&config, id.remote()),
                    unavailable: google.clone().filter(|_| id == Service::Gdrive),
                })
                .collect(),
        })
    })
    .await
}

/// Ask Microsoft which drive is the user's own (rclone has to be told).
fn onedrive_drive(access_token: &str) -> krate_core::Result<Drive> {
    let failed = || {
        krate_core::Error::Invalid(
            "couldn't ask OneDrive which drive to use: check the internet connection".into(),
        )
    };
    // This runs on a background thread, so it may wait for the request.
    let answer = tauri::async_runtime::block_on(async {
        // The updater sets up TLS the same way when it's first used.
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let mut auth =
            HeaderValue::from_str(&format!("Bearer {access_token}")).map_err(|_| failed())?;
        // Never printed in debug output.
        auth.set_sensitive(true);
        let response = reqwest::Client::builder()
            .user_agent(concat!("OpenCrate/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| failed())?
            .get("https://graph.microsoft.com/v1.0/me/drive")
            .header(AUTHORIZATION, auth)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|_| failed())?;
        response.bytes().await.map_err(|_| failed())
    })?;
    Drive::from_graph(&answer)
}

fn module_binary(app: &AppHandle) -> CmdResult<PathBuf> {
    rclone_binary(app)?.ok_or_else(|| CommandError("the rclone module isn't installed".into()))
}

/// Save a signed-in account.
fn save_account(app: &AppHandle, ready: Prepared) -> CmdResult<()> {
    // Not while a backup is using the config file.
    let _one = busy()?;
    let service = ready.service();
    // Another account or server: nothing is known to be there yet.
    if ready.commit(&rclone_config(app)?)?
        && let Ok(db) = database(&app.state::<AppState>())
    {
        state::forget_destination(db, &remote_destination(service));
    }
    auto::gave_up(String::new());
    auto::changed(app);
    Ok(())
}

fn remote_destination(service: Service) -> Destination {
    Destination::Rclone {
        remote: service.remote().to_string(),
    }
}

/// Sign in to a service in the browser.
#[tauri::command]
pub async fn cloud_connect(app: AppHandle, service: Service) -> CmdResult<()> {
    blocking(move || {
        CONNECT_STOP.store(false, Ordering::Relaxed);
        let google = match service {
            Service::Gdrive => services::google_client(&data_dir(&app)?)?,
            _ => None,
        };
        let ready = services::sign_in_browser(
            &module_binary(&app)?,
            &rclone_config(&app)?,
            service,
            &Browser {
                google: google.as_ref(),
                find_drive: &onedrive_drive,
            },
            &CONNECT_STOP,
        )?;
        save_account(&app, ready)
    })
    .await
}

/// Connect to a server of the user's own. Returns the fingerprint of an SFTP
/// server's key.
#[tauri::command]
pub async fn cloud_connect_server(app: AppHandle, login: Login) -> CmdResult<Option<String>> {
    blocking(move || {
        CONNECT_STOP.store(false, Ordering::Relaxed);
        let ready = services::sign_in_server(
            &module_binary(&app)?,
            &rclone_config(&app)?,
            &login,
            &CONNECT_STOP,
        )?;
        let fingerprint = ready.fingerprint.clone();
        save_account(&app, ready)?;
        Ok(fingerprint)
    })
    .await
}

#[tauri::command]
pub async fn cloud_disconnect(app: AppHandle, service: Service) -> CmdResult<()> {
    blocking(move || {
        let _one = busy()?;
        rclone::disconnect(&rclone_config(&app)?, service.remote())?;
        // The next sign-in may be another account: nothing is there yet.
        if let Ok(db) = database(&app.state::<AppState>()) {
            state::forget_destination(db, &remote_destination(service));
        }
        auto::changed(&app);
        log::info!("{} disconnected", service.name());
        Ok(())
    })
    .await
}
