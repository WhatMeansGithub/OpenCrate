//! App-level commands: version, update notices, links, which DJ apps run.

use krate_core::convert::{self};
use tauri::{AppHandle, Manager, State};

use crate::state::*;

/// Returns the core crate version (proves the shell ↔ core wiring works).
/// True if this OpenCrate is too old for the library database (see `AppState`).
#[tauri::command]
pub fn newer_library(state: State<'_, AppState>) -> bool {
    state.newer_library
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
