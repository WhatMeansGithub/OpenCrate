//! Tauri shell: window setup and the IPC commands the frontend can call.
//! Keep this layer thin - real logic belongs in `krate-core`.

mod commands;

use std::sync::Mutex;

use tauri::Manager;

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
            let db_path = app.path().app_data_dir()?.join("krate.db");
            let library = krate_core::library::Library::open(&db_path)?;
            app.manage(commands::AppState {
                library: Mutex::new(library),
                parsed: Mutex::new(None),
                apply_stop: Default::default(),
                engine: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::core_version,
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
