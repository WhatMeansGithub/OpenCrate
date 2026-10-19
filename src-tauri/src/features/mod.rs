//! Krate's features, one file each (the UI side lives in
//! `src/lib/features/<name>/`). A feature registers its commands in
//! `lib.rs`; optional ones sit behind a Cargo feature of the same name, so
//! a build can leave them out. `registry` describes them for the UI
//! (Settings → Features).

pub mod app;
pub mod backups;
pub mod library;
#[cfg(feature = "player")]
pub mod player;
pub mod settings;
#[cfg(feature = "sync")]
pub mod sync;
#[cfg(feature = "tidy")]
pub mod tidy;
#[cfg(feature = "usb")]
pub mod usb;

use serde::Serialize;
use tauri::State;

use crate::state::{AppState, CmdResult, locked};

/// A feature as Settings → Features shows it.
#[derive(Debug, Clone, Serialize)]
pub struct FeatureInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Can be switched off (core features can't).
    pub optional: bool,
    /// Part of this build.
    pub built: bool,
    /// Built and not switched off.
    pub enabled: bool,
}

/// Every feature: (id, name, description, optional, built).
const FEATURES: &[(&str, &str, &str, bool, bool)] = &[
    (
        "library",
        "Library",
        "Import and browse your DJ libraries.",
        false,
        true,
    ),
    (
        "backups",
        "Backups",
        "Backups of your libraries and files, with restore and undo.",
        false,
        true,
    ),
    (
        "player",
        "Player",
        "Decks with waveforms, mixing tools, EQ and cue editing.",
        true,
        cfg!(feature = "player"),
    ),
    (
        "sync",
        "Sync",
        "Copy playlists, cues and grids from Rekordbox to Engine DJ.",
        true,
        cfg!(feature = "sync"),
    ),
    (
        "tidy",
        "Tidy",
        "Find and fix problems in your library's tags and files.",
        true,
        cfg!(feature = "tidy"),
    ),
    (
        "usb",
        "Check USB stick",
        "Check exported USB sticks and remove junk files (part of Tidy).",
        true,
        cfg!(feature = "usb"),
    ),
];

/// Settings key: comma-separated ids of features the user switched off.
pub(crate) const DISABLED_FEATURES: &str = "disabled_features";

/// The features of this build and whether each is switched on.
#[tauri::command]
pub fn features(state: State<'_, AppState>) -> CmdResult<Vec<FeatureInfo>> {
    let disabled = locked(&state)?
        .setting(DISABLED_FEATURES)?
        .unwrap_or_default();
    let off: Vec<&str> = disabled.split(',').map(str::trim).collect();
    Ok(FEATURES
        .iter()
        .map(|&(id, name, description, optional, built)| FeatureInfo {
            id,
            name,
            description,
            optional,
            built,
            enabled: built && !(optional && off.contains(&id)),
        })
        .collect())
}

/// Switch an optional feature on or off (takes effect on the next start for
/// background parts; the UI hides it right away).
#[tauri::command]
pub fn set_feature_enabled(state: State<'_, AppState>, id: String, enabled: bool) -> CmdResult<()> {
    if !FEATURES.iter().any(|f| f.0 == id && f.3) {
        return Err(crate::state::CommandError(format!(
            "{id:?} can't be switched off"
        )));
    }
    let mut lib = locked(&state)?;
    let current = lib.setting(DISABLED_FEATURES)?.unwrap_or_default();
    let mut off: Vec<String> = current
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != id)
        .map(String::from)
        .collect();
    if !enabled {
        off.push(id);
    }
    Ok(lib.set_setting(DISABLED_FEATURES, &off.join(","))?)
}
