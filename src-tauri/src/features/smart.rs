//! Smart playlists: saved rules, evaluated live. Thin adapters over
//! `krate_core::library::smart`; only OpenCrate's own database is touched.

use krate_core::library::smart::{SmartPlaylist, SmartRule};
use tauri::State;

use crate::state::*;

/// Smart playlists of one library (or of all, with no source).
#[tauri::command]
pub fn smart_list(
    state: State<'_, AppState>,
    source_id: Option<i64>,
) -> CmdResult<Vec<SmartPlaylist>> {
    Ok(locked(&state)?.smart_playlists(source_id)?)
}

#[tauri::command]
pub fn smart_create(
    state: State<'_, AppState>,
    source_id: i64,
    name: String,
    match_all: bool,
    rules: Vec<SmartRule>,
) -> CmdResult<SmartPlaylist> {
    Ok(locked(&state)?.create_smart_playlist(source_id, &name, match_all, &rules)?)
}

#[tauri::command]
pub fn smart_update(
    state: State<'_, AppState>,
    id: i64,
    name: String,
    match_all: bool,
    rules: Vec<SmartRule>,
) -> CmdResult<SmartPlaylist> {
    Ok(locked(&state)?.update_smart_playlist(id, &name, match_all, &rules)?)
}

#[tauri::command]
pub fn smart_delete(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    Ok(locked(&state)?.delete_smart_playlist(id)?)
}

/// How many tracks the rules match right now (for the rule editor).
#[tauri::command]
pub fn smart_count(
    state: State<'_, AppState>,
    source_id: i64,
    match_all: bool,
    rules: Vec<SmartRule>,
) -> CmdResult<i64> {
    Ok(locked(&state)?.count_smart_matches(source_id, match_all, &rules)?)
}

/// Values a text field has in a library, for the rule editor's suggestions.
#[tauri::command]
pub fn smart_values(
    state: State<'_, AppState>,
    source_id: i64,
    field: String,
) -> CmdResult<Vec<String>> {
    Ok(locked(&state)?.smart_field_values(source_id, &field)?)
}
