//! App-level commands: version, update notices, links, which DJ apps run.

use std::path::PathBuf;

use krate_core::convert::{self};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::*;

/// Returns the core crate version (proves the shell ↔ core wiring works).
/// True if this OpenCrate is too old for the library database (see `AppState`).
#[tauri::command]
pub fn newer_library(state: State<'_, AppState>) -> bool {
    state.newer_library
}

/// Where OpenCrate keeps its own data (library database, backups, tag
/// backups, modules), for Settings → General.
#[derive(Debug, serde::Serialize)]
pub struct DataLocation {
    /// The folder in use this run.
    pub folder: String,
    /// The standard folder (also where the pointer to a chosen one lives).
    pub standard: String,
    /// The user chose a folder (it isn't the standard one).
    pub custom: bool,
    /// Set when the chosen folder can't be used (see `AppState`).
    pub problem: Option<String>,
}

#[tauri::command]
pub fn data_location(app: AppHandle, state: State<'_, AppState>) -> CmdResult<DataLocation> {
    let standard = default_data_dir(&app)?;
    let resolved = krate_core::datadir::resolve(&standard);
    // What was chosen since the start applies at the next one: show the
    // folder in use now.
    let folder = data_dir(&app)?;
    Ok(DataLocation {
        custom: folder != standard,
        folder: folder.to_string_lossy().into_owned(),
        standard: standard.to_string_lossy().into_owned(),
        problem: state.data_problem.clone().or(resolved.problem),
    })
}

/// Progress of [`move_data`], for the Settings screen.
#[derive(Clone, serde::Serialize)]
struct MoveProgress {
    stage: &'static str,
    done: u64,
    total: u64,
}

/// Move OpenCrate's own data (library, backups, tag backups, modules) to the
/// empty folder `folder`: copy, verify, then switch at the next start. The
/// old folder is left as it is. Returns what was copied.
#[tauri::command]
pub async fn move_data(app: AppHandle, folder: String) -> CmdResult<String> {
    use krate_core::datadir as dd;
    blocking(move || {
        let state = app.state::<AppState>();
        if let Some(problem) = &state.data_problem {
            return Err(CommandError(problem.clone()));
        }
        let from = data_dir(&app)?;
        let standard = default_data_dir(&app)?;
        let to = PathBuf::from(&folder);
        dd::check_destination(&from, &to)?;
        std::fs::create_dir_all(&to).map_err(krate_core::Error::from)?;
        log::info!(
            "moving OpenCrate's data from {} to {}",
            from.display(),
            to.display()
        );
        // Databases are copied by SQLite itself; their -wal / -shm files
        // belong to them.
        let skip = |p: &std::path::Path| dd::is_database(p) || dd::is_database_companion(p);
        let emit = |stage: &'static str| {
            let last = std::cell::Cell::new(std::time::Instant::now());
            let app = app.clone();
            move |done: u64, total: u64| {
                if done == total || last.get().elapsed().as_millis() >= 150 {
                    last.set(std::time::Instant::now());
                    let _ = app.emit("data-move-progress", MoveProgress { stage, done, total });
                }
            }
        };
        let first = dd::copy_missing(&from, &to, &skip, &emit("Copying backups and modules"))?;
        for rel in dd::databases(&from)? {
            dd::snapshot_database(&from.join(&rel), &to.join(&rel))?;
        }
        // Whatever was written to the old folder meanwhile.
        let second = dd::copy_missing(&from, &to, &skip, &|_, _| {})?;
        if let Some(rel) = dd::first_difference(&from, &to, &skip)? {
            return Err(CommandError(format!(
                "the copy of {} doesn't match the original; nothing was changed",
                rel.display()
            )));
        }
        dd::set_pointer(&standard, &to)?;
        log::info!(
            "OpenCrate's data copied to {}; the new folder is used from the next start",
            to.display()
        );
        Ok(format!(
            "{} files ({} MB) copied",
            first.files + second.files,
            (first.bytes + second.bytes) / 1_000_000
        ))
    })
    .await
}

/// The sync service (Dropbox, ...) whose folder `folder` is in, to warn
/// before the data is moved there.
#[tauri::command]
pub fn synced_service(folder: String) -> Option<&'static str> {
    krate_core::datadir::synced_service(std::path::Path::new(&folder))
}

/// Go back to the standard data folder from the next start (nothing is
/// copied: it holds what it held when the data was moved away).
#[tauri::command]
pub fn use_standard_data_folder(app: AppHandle) -> CmdResult<()> {
    let standard = default_data_dir(&app)?;
    krate_core::datadir::clear_pointer(&standard)?;
    log::info!("the standard data folder will be used from the next start");
    Ok(())
}

/// A chosen data folder that can't be used (see `AppState::data_problem`).
#[tauri::command]
pub fn data_problem(state: State<'_, AppState>) -> Option<String> {
    state.data_problem.clone()
}

pub(crate) const RELEASES: &str = "https://github.com/WhatMeansGithub/OpenCrate-releases/releases";

pub(crate) fn open_in_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// Open the downloads page in the default browser.
#[tauri::command]
pub fn open_downloads() {
    open_in_browser(&format!("{RELEASES}/latest"));
}

/// Open the GitHub release of `version` (e.g. "0.1.4") in the browser.
/// Only version-like text is accepted, so this can't open other pages.
#[tauri::command]
pub fn open_release(version: String) -> CmdResult<()> {
    let valid = !version.is_empty()
        && version.len() <= 32
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !valid {
        return Err(CommandError(format!("not a version: {version:?}")));
    }
    // Searching by version finds the release whatever its tag suffix
    // (v0.1.4-alpha, v0.2.0, ...).
    open_in_browser(&format!("{RELEASES}?q=v{version}&expanded=true"));
    Ok(())
}

/// The battery's charge, plug and time left (for the window's corner and
/// the on-battery frame rate cap).
#[tauri::command]
pub async fn power_status() -> CmdResult<krate_core::power::Power> {
    blocking(|| Ok(krate_core::power::status())).await
}

#[tauri::command]
pub fn core_version() -> &'static str {
    krate_core::VERSION
}

/// OpenCrate's log file (development builds keep their own).
pub(crate) fn log_path(app: &AppHandle) -> CmdResult<std::path::PathBuf> {
    let name = if cfg!(debug_assertions) {
        "krate-dev.log"
    } else {
        "krate.log"
    };
    Ok(app
        .path()
        .app_log_dir()
        .map_err(|e| CommandError(e.to_string()))?
        .join(name))
}

/// The end of the log, for "Copy log" (bug reports): OpenCrate's version and
/// the system first, then the last 256 KB.
#[tauri::command]
pub async fn log_tail(app: AppHandle) -> CmdResult<String> {
    let path = log_path(&app)?;
    let version = app.package_info().version.to_string();
    blocking(move || {
        let body = krate_core::logging::tail(&path, 256 * 1024)?;
        Ok(format!(
            "OpenCrate {version} ({} {})\n{body}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    })
    .await
}

/// Record something the window noticed (an error in the page, a blocked
/// resource) in the log.
#[tauri::command]
pub fn log_from_ui(level: String, message: String) {
    let message: String = message.chars().take(2000).collect();
    match level.as_str() {
        "error" => log::error!(target: "krate::ui", "{message}"),
        "warn" => log::warn!(target: "krate::ui", "{message}"),
        _ => log::info!(target: "krate::ui", "{message}"),
    }
}

/// Show the log file's folder in Finder / Explorer.
#[tauri::command]
pub fn open_log_folder(app: AppHandle) -> CmdResult<()> {
    let path = log_path(&app)?;
    let dir = path.parent().unwrap_or(&path);
    open_in_browser(&dir.to_string_lossy());
    Ok(())
}

/// The DJ apps OpenCrate supports, with their default libraries detected.
#[tauri::command]
pub async fn dj_apps() -> CmdResult<Vec<krate_core::apps::AppInfo>> {
    blocking(|| Ok(krate_core::apps::all())).await
}

/// Check a library location the user picked by hand; returns the path
/// OpenCrate will use (e.g. the Engine Library folder when m.db was picked).
#[tauri::command]
pub fn locate_library(app: krate_core::apps::AppId, path: String) -> CmdResult<String> {
    Ok(krate_core::apps::resolve(app, std::path::Path::new(&path))?
        .to_string_lossy()
        .into_owned())
}

#[tauri::command]
pub fn engine_running() -> bool {
    convert::engine_dj::is_engine_running()
}

/// Which DJ apps are open right now (for the status bar).
#[tauri::command]
pub async fn running_apps() -> CmdResult<krate_core::apps::Running> {
    blocking(|| Ok(krate_core::apps::running())).await
}
