//! Tauri shell: window setup and the IPC commands the frontend can call.
//! Keep this layer thin - real logic belongs in `krate-core`.

mod features;
mod state;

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
            app.manage(state::AppState {
                newer_library,
                library: Mutex::new(library),
                #[cfg(feature = "tidy")]
                parsed: Mutex::new(None),
                #[cfg(feature = "tidy")]
                apply_stop: Default::default(),
                #[cfg(feature = "player")]
                engine: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // features
            features::features,
            features::set_feature_enabled,
            // app
            features::app::core_version,
            features::app::newer_library,
            features::app::open_downloads,
            features::app::open_release,
            features::app::engine_running,
            features::app::dj_apps,
            features::app::locate_library,
            features::app::running_apps,
            // settings
            features::settings::get_settings,
            features::settings::set_settings,
            // library
            features::library::import_rekordbox_xml,
            features::library::detect_libraries,
            features::library::import_rekordbox_db,
            features::library::import_engine_dj,
            features::library::refresh_sources,
            features::library::list_sources,
            features::library::remove_source,
            features::library::list_playlists,
            features::library::query_tracks,
            features::library::track_artwork,
            // sync
            #[cfg(feature = "sync")]
            features::sync::sync_source_playlists,
            #[cfg(feature = "sync")]
            features::sync::sync_preview,
            #[cfg(feature = "sync")]
            features::sync::sync_apply,
            // backups
            features::backups::list_backups,
            features::backups::restore_backup,
            features::backups::backup_changes,
            features::backups::list_change_sets,
            features::backups::undo_change_set,
            // tidy
            #[cfg(feature = "tidy")]
            features::tidy::cleanup_scan,
            #[cfg(feature = "tidy")]
            features::tidy::tidy_pending,
            #[cfg(feature = "tidy")]
            features::tidy::push_pending_to_rekordbox,
            #[cfg(feature = "tidy")]
            features::tidy::export_pending_playlist,
            #[cfg(feature = "tidy")]
            features::tidy::stop_apply,
            #[cfg(feature = "tidy")]
            features::tidy::cleanup_values,
            #[cfg(feature = "tidy")]
            features::tidy::cleanup_rename,
            #[cfg(feature = "tidy")]
            features::tidy::health_check,
            #[cfg(feature = "tidy")]
            features::tidy::cleanup_apply,
            // usb
            #[cfg(feature = "usb")]
            features::usb::usb_sticks,
            #[cfg(feature = "usb")]
            features::usb::usb_check,
            #[cfg(feature = "usb")]
            features::usb::usb_remove_junk,
            // player
            #[cfg(feature = "player")]
            features::player::deck_load,
            #[cfg(feature = "player")]
            features::player::deck_play,
            #[cfg(feature = "player")]
            features::player::deck_pause,
            #[cfg(feature = "player")]
            features::player::deck_seek,
            #[cfg(feature = "player")]
            features::player::deck_set_volume,
            #[cfg(feature = "player")]
            features::player::deck_set_tempo,
            #[cfg(feature = "player")]
            features::player::deck_nudge,
            #[cfg(feature = "player")]
            features::player::deck_set_keylock,
            #[cfg(feature = "player")]
            features::player::deck_set_key_shift,
            #[cfg(feature = "player")]
            features::player::deck_set_sync,
            #[cfg(feature = "player")]
            features::player::deck_set_master,
            #[cfg(feature = "player")]
            features::player::deck_set_eq,
            #[cfg(feature = "player")]
            features::player::mixer_models,
            #[cfg(feature = "player")]
            features::player::audio_status,
            #[cfg(feature = "player")]
            features::player::track_edits_save,
            #[cfg(feature = "player")]
            features::player::deck_set_grid,
            #[cfg(feature = "player")]
            features::player::audio_outputs,
            #[cfg(feature = "player")]
            features::player::decks_state,
            #[cfg(feature = "player")]
            features::player::deck_scratch_start,
            #[cfg(feature = "player")]
            features::player::deck_scratch_move,
            #[cfg(feature = "player")]
            features::player::deck_scratch_end,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Krate");
}
