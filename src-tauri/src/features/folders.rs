//! Music folders in the sidebar: the user's own folders, browsed inside
//! OpenCrate. Thin adapters over `krate_core::library::folders`; nothing here changes
//! a file on disk.

use std::sync::atomic::{AtomicU64, Ordering};

use krate_core::library::folders::{self, FileTags, Listing, MusicFolder};
use tauri::{AppHandle, Manager};

use crate::state::*;

/// More hits than this aren't useful to scroll through.
const SEARCH_LIMIT: usize = 1000;

/// Counts searches, so a newer one stops the one still running.
static SEARCH: AtomicU64 = AtomicU64::new(0);

/// The list as it is now. The library is only held to read it: checking a
/// folder on a sleeping drive can take a while.
fn current(app: &AppHandle) -> CmdResult<Vec<MusicFolder>> {
    let mut list = locked(&app.state::<AppState>())?.music_folders()?;
    folders::check_available(&mut list);
    Ok(list)
}

#[tauri::command]
pub async fn folders_list(app: AppHandle) -> CmdResult<Vec<MusicFolder>> {
    blocking(move || current(&app)).await
}

#[tauri::command]
pub async fn folders_add(app: AppHandle, paths: Vec<String>) -> CmdResult<Vec<MusicFolder>> {
    blocking(move || {
        locked(&app.state::<AppState>())?.add_music_folders(&paths)?;
        current(&app)
    })
    .await
}

/// Take a folder off the list; the folder itself stays as it is.
#[tauri::command]
pub async fn folders_remove(app: AppHandle, path: String) -> CmdResult<Vec<MusicFolder>> {
    blocking(move || {
        locked(&app.state::<AppState>())?.remove_music_folder(&path)?;
        current(&app)
    })
    .await
}

/// What's in a folder or, with `search`, what matches anywhere inside it.
#[tauri::command]
pub async fn folders_browse(
    app: AppHandle,
    path: String,
    search: Option<String>,
) -> CmdResult<Listing> {
    blocking(move || {
        let state = app.state::<AppState>();
        let dir = locked(&state)?.in_music_folders(&path)?;
        let mut found = match search.filter(|s| !s.trim().is_empty()) {
            Some(text) => {
                let mine = SEARCH.fetch_add(1, Ordering::Relaxed) + 1;
                let newer = || SEARCH.load(Ordering::Relaxed) != mine;
                folders::search(&dir, &text, SEARCH_LIMIT, &newer)
            }
            None => folders::list(&dir),
        }
        .map_err(|e| CommandError(format!("Couldn't open {path}: {e}")))?;
        locked(&state)?.mark_own_files(&mut found.files)?;
        Ok(found)
    })
    .await
}

/// The tags of some files in the user's folders (the rows on screen).
#[tauri::command]
pub async fn folders_tags(app: AppHandle, paths: Vec<String>) -> CmdResult<Vec<FileTags>> {
    blocking(move || {
        {
            let state = app.state::<AppState>();
            let lib = locked(&state)?;
            for p in &paths {
                lib.in_music_folders(p)?;
            }
        }
        Ok(folders::read_tags(&paths))
    })
    .await
}
