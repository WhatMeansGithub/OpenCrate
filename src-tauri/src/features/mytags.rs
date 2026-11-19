//! My tags: the user's own tags on songs. Thin adapters over
//! `krate_core::library::tags`; everything here only touches OpenCrate's own
//! database, never a DJ library or an audio file.

use krate_core::library::tags::{TagInfo, TrackTags};
use tauri::State;

use crate::state::*;

/// Every tag with the number of songs that have it.
#[tauri::command]
pub fn mytags_list(state: State<'_, AppState>) -> CmdResult<Vec<TagInfo>> {
    Ok(locked(&state)?.my_tags()?)
}

/// Make a tag (or return the one that already has this name).
#[tauri::command]
pub fn mytags_create(state: State<'_, AppState>, name: String) -> CmdResult<TagInfo> {
    Ok(locked(&state)?.create_tag(&name)?)
}

#[tauri::command]
pub fn mytags_rename(state: State<'_, AppState>, id: i64, name: String) -> CmdResult<()> {
    Ok(locked(&state)?.rename_tag(id, &name)?)
}

/// Remove a tag from every song; songs and files stay as they are.
#[tauri::command]
pub fn mytags_delete(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    Ok(locked(&state)?.delete_tag(id)?)
}

#[tauri::command]
pub fn mytags_for_tracks(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
) -> CmdResult<Vec<TrackTags>> {
    Ok(locked(&state)?.tags_for_tracks(&track_ids)?)
}

/// Add and remove tags on the songs of these tracks.
#[tauri::command]
pub fn mytags_set(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
    add: Vec<i64>,
    remove: Vec<i64>,
) -> CmdResult<()> {
    Ok(locked(&state)?.set_tags(&track_ids, &add, &remove)?)
}
