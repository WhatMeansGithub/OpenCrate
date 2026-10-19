//! Tauri shell: window setup and the IPC commands the frontend can call.
//! Keep this layer thin - real logic belongs in `krate-core`.

mod commands;

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::Manager;

/// Where Krate's database lives. Development builds (`npm run tauri dev`)
/// use their own copy in a `dev` subfolder, so a newer development version
/// can never upgrade the database out from under the installed app. The
/// first time, the dev copy starts as a copy of the installed app's.
/// (Backups stay shared: every restore point is visible to both.)
fn library_path(data_dir: PathBuf) -> std::io::Result<PathBuf> {
    let main = data_dir.join("krate.db");
    if !cfg!(debug_assertions) {
        return Ok(main);
    }
    let dev_dir = data_dir.join("dev");
    let dev = dev_dir.join("krate.db");
    if !dev.exists() {
        std::fs::create_dir_all(&dev_dir)?;
        if main.exists() {
            std::fs::copy(&main, &dev)?;
        }
    }
    Ok(dev)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            // Krate's own database lives in the per-user app data folder,
            // e.g. ~/Library/Application Support/app.krate.desktop on macOS.
            // Opening it is a few milliseconds, so it's fine at startup.
            let db_path = library_path(app.path().app_data_dir()?)?;
            // Upgraded by a newer Krate: leave it untouched, run on an empty
            // stand-in (never saved) and let the window ask for an update.
            let (library, newer_library) = match krate_core::library::Library::open(&db_path) {
                Ok(library) => (library, false),
                Err(krate_core::Error::SchemaTooNew { .. }) => {
                    (krate_core::library::Library::open_in_memory()?, true)
                }
                Err(e) => return Err(e.into()),
            };
            app.manage(commands::AppState {
                newer_library,
                library: Mutex::new(library),
                parsed: Mutex::new(None),
                apply_stop: Default::default(),
                engine: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::core_version,
            commands::newer_library,
            commands::open_downloads,
            commands::open_release,
            commands::import_rekordbox_xml,
            commands::detect_libraries,
            commands::import_rekordbox_db,
            commands::import_engine_dj,
            commands::refresh_sources,
            commands::list_sources,
            commands::remove_source,
            commands::list_playlists,
            commands::query_tracks,
            commands::sync_source_playlists,
            commands::engine_running,
            commands::dj_apps,
            commands::locate_library,
            commands::sync_preview,
            commands::sync_apply,
            commands::list_backups,
            commands::restore_backup,
            commands::backup_changes,
            commands::cleanup_scan,
            commands::tidy_pending,
            commands::push_pending_to_rekordbox,
            commands::export_pending_playlist,
            commands::stop_apply,
            commands::running_apps,
            commands::deck_load,
            commands::deck_play,
            commands::deck_pause,
            commands::deck_seek,
            commands::deck_set_volume,
            commands::deck_set_tempo,
            commands::deck_nudge,
            commands::deck_set_keylock,
            commands::deck_set_key_shift,
            commands::deck_set_sync,
            commands::deck_set_master,
            commands::deck_set_eq,
            commands::mixer_models,
            commands::audio_status,
            commands::track_edits_save,
            commands::deck_set_grid,
            commands::audio_outputs,
            commands::track_artwork,
            commands::decks_state,
            commands::deck_scratch_start,
            commands::deck_scratch_move,
            commands::deck_scratch_end,
            commands::usb_sticks,
            commands::usb_check,
            commands::usb_remove_junk,
            commands::cleanup_values,
            commands::cleanup_rename,
            commands::health_check,
            commands::get_settings,
            commands::set_settings,
            commands::cleanup_apply,
            commands::list_change_sets,
            commands::undo_change_set,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Krate");
}
