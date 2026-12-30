//! Tauri shell: window setup and the IPC commands the frontend can call.
//! Keep this layer thin - real logic belongs in `krate-core`.

mod app_icon;
mod app_icon_data;
mod display_rate;
mod features;
mod icloud;
mod lookup_net;
mod pull;
mod push;
mod state;
mod switching;
mod tag_apply;
mod window_state;

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::Manager;

/// Where OpenCrate's database lives. Development builds (`npm run tauri dev`)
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

const QUIT_ID: &str = "quit";

/// macOS's built-in Quit item ends the app at once, with no chance to ask.
/// Swap it for our own, which closes the window instead. (Quitting from the
/// Dock or logging out can't be intercepted.)
#[cfg(target_os = "macos")]
fn quit_asks_first(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind};
    let menu = Menu::default(app)?;
    // The first submenu is the app's own; Quit is its last item.
    if let Some(MenuItemKind::Submenu(own)) = menu.items()?.first() {
        let count = own.items()?.len();
        if count > 0 {
            own.remove_at(count - 1)?;
            let name = &app.package_info().name;
            own.append(&MenuItem::with_id(
                app,
                QUIT_ID,
                format!("Quit {name}"),
                true,
                Some("Cmd+Q"),
            )?)?;
        }
    }
    app.set_menu(menu)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .on_menu_event(|app, event| {
            if event.id() == QUIT_ID
                && let Some(window) = app.get_webview_window("main")
            {
                // Closing (not exiting) lets the window warn about work.
                let _ = window.close();
            }
        })
        .setup(|app| {
            // The log comes first, so everything after it can be recorded.
            // Development builds keep their own.
            let log_name = if cfg!(debug_assertions) {
                "krate-dev.log"
            } else {
                "krate.log"
            };
            if let Ok(dir) = app.path().app_log_dir() {
                let _ = krate_core::logging::init(&dir.join(log_name));
            }
            log::info!(
                "OpenCrate {} starting ({} {})",
                app.package_info().version,
                std::env::consts::OS,
                std::env::consts::ARCH
            );
            // OpenCrate's own database lives in the per-user app data folder,
            // e.g. ~/Library/Application Support/app.krate.desktop on macOS.
            // Opening it is a few milliseconds, so it's fine at startup.
            // The data folder is the user's choice (Settings → General), else
            // this standard one; a chosen folder that isn't there (an
            // unplugged drive) is reported, never swapped for the standard one.
            let location = krate_core::datadir::resolve(&app.path().app_data_dir()?);
            let data_problem = location.problem.clone();
            if let Some(problem) = &data_problem {
                log::error!("{problem}");
            } else if location.custom {
                log::info!("data folder: {}", location.folder.display());
            }
            let data_folder = location.folder.clone();
            state::set_data_location(location);
            // Upgraded by a newer OpenCrate: leave it untouched, run on an empty
            // stand-in (never saved) and let the window ask for an update.
            let (library, newer_library) = if data_problem.is_some() {
                (krate_core::library::Library::open_in_memory()?, false)
            } else {
                let db_path = library_path(data_folder)?;
                // A restore from a cloud backup is swapped in before the
                // database is opened.
                features::cloud::startup(&db_path);
                match krate_core::library::Library::open(&db_path) {
                    Ok(library) => (library, false),
                    Err(krate_core::Error::SchemaTooNew { .. }) => {
                        (krate_core::library::Library::open_in_memory()?, true)
                    }
                    Err(e) => return Err(e.into()),
                }
            };
            app.manage(state::AppState {
                newer_library,
                data_problem,
                library: Mutex::new(library),
                parsed: Mutex::new(None),
                apply_stop: Default::default(),
                engine: Mutex::new(None),
                deck_timelines: Default::default(),
            });
            #[cfg(target_os = "macos")]
            quit_asks_first(app.handle())?;
            if let Some(window) = app.get_webview_window("main") {
                display_rate::unlock(&window);
                window_state::restore(&window);
                window_state::remember_on_close(&window);
            }
            // The app icon the user picked (the bundled one needs no work).
            if let Some(chosen) = features::settings::saved_app_icon(app.handle())
                && chosen != app_icon::DEFAULT
            {
                app_icon::apply(app.handle(), &chosen);
            }
            // Tell the window when a drive is plugged in or out.
            features::library::watch_drives(app.handle().clone());
            features::player::init(app.handle());
            // Only opens MIDI if switched on, and after the first screen.
            features::controllers::init(app.handle());
            // Opens an audio input only if DVS was left on.
            features::dvs::init(app.handle());
            // Analyse the tracks added to OpenCrate's own library.
            features::analysis::start(app.handle().clone());
            features::remote::start(app.handle().clone());
            // Cloud backup by itself when something changed.
            features::cloud::auto::start(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // app
            features::app::power_status,
            features::app::core_version,
            features::modules::modules_list,
            features::modules::module_installed,
            features::modules::module_install,
            features::modules::module_remove,
            features::app::log_tail,
            features::app::log_from_ui,
            features::app::open_log_folder,
            features::app::newer_library,
            features::app::data_location,
            features::app::data_problem,
            features::app::move_data,
            features::app::synced_service,
            features::app::use_standard_data_folder,
            features::app::open_downloads,
            features::app::open_release,
            features::app::engine_running,
            features::app::dj_apps,
            features::app::locate_library,
            features::app::running_apps,
            // settings
            features::settings::get_settings,
            features::settings::libraries_in_step,
            features::settings::setup_needed,
            features::settings::setup_finish,
            features::settings::set_settings,
            // player settings
            features::prefs::prefs_rekordbox_read,
            features::prefs::prefs_rekordbox_write,
            features::prefs::prefs_rekordbox_replace,
            features::prefs::prefs_get_sync,
            features::prefs::prefs_set_sync,
            features::prefs::prefs_menus_read,
            features::prefs::prefs_menus_write,
            features::prefs::prefs_engine_profiles,
            features::prefs::prefs_engine_read,
            features::prefs::prefs_engine_write,
            features::prefs::prefs_engine_use,
            features::prefs::prefs_engine_save_as,
            // my tags
            features::mytags::mytags_list,
            features::mytags::mytags_create,
            features::mytags::mytags_rename,
            features::mytags::mytags_delete,
            features::mytags::mytags_for_tracks,
            features::mytags::mytags_set,
            // smart playlists
            features::smart::smart_list,
            features::smart::smart_create,
            features::smart::smart_update,
            features::smart::smart_delete,
            features::smart::smart_count,
            features::smart::smart_values,
            // music folders
            features::folders::folders_list,
            features::folders::folders_add,
            features::folders::folders_remove,
            features::folders::folders_browse,
            features::folders::folders_tags,
            // analysis
            features::versions::versions_song,
            features::versions::versions_choose,
            features::versions::versions_batch_overview,
            features::versions::versions_batch_choose,
            features::versions::versions_duplicates,
            features::versions::versions_merge,
            features::analysis::analysis_queue,
            features::analysis::analysis_stop,
            features::analysis::analysis_find_keys,
            features::analysis::analysis_find_keys_stop,
            features::analysis::analysis_hardware,
            features::analysis::analysis_get_settings,
            features::analysis::analysis_set_settings,
            // library
            features::library::import_rekordbox_xml,
            features::library::import_traktor_nml,
            features::library::remove_own_tracks,
            features::library::track_thumb,
            features::library::thumb_save,
            features::library::artwork_cache_stats,
            features::library::artwork_cache_usage,
            features::library::artwork_cache_usage_of,
            features::library::artwork_cache_clear,
            features::library::detect_libraries,
            features::library::found_libraries,
            features::library::ignored_libraries,
            features::library::ignore_libraries,
            features::library::unignore_library,
            features::library::import_rekordbox_db,
            features::library::import_engine_dj,
            features::library::refresh_sources,
            features::library::list_sources,
            features::library::remove_source,
            features::library::devices,
            features::library::save_track_edits,
            features::library::add_music,
            features::library::save_pending_edits,
            features::library::device_eject,
            features::library::list_playlists,
            features::library::query_tracks,
            features::library::set_ratings,
            features::library::edit_playlists,
            features::library::outbox_flush,
            features::library::playlist_path,
            // sync
            features::sync::sync_source_playlists,
            features::sync::own_playlist_outline,
            features::sync::stick_pending_analysis,
            features::sync::stick_wait_for_analysis,
            features::sync::stick_wait_get,
            features::sync::stick_wait_set,
            features::sync::sync_preview,
            features::sync::sync_rekordbox_preview,
            features::sync::sync_rekordbox_apply,
            features::sync::sync_traktor_preview,
            features::sync::sync_traktor_apply,
            features::sync::sync_apply,
            features::sync::sync_rules_get,
            features::sync::sync_rules_set,
            features::sync::sync_runs_list,
            features::sync::sync_undo,
            features::sync::sync_primary_get,
            features::sync::sync_primary_set,
            features::sync::sync_auto,
            features::sync::sync_auto_get,
            features::sync::sync_auto_set,
            features::sync::sync_push_get,
            features::sync::sync_mirror_get,
            features::sync::sync_pull_get,
            features::sync::sync_pull_set,
            features::sync::sync_pull_data,
            features::sync::sync_mirror_set,
            features::sync::sync_push_set,
            features::sync::stick_drives,
            features::sync::stick_engine_profiles,
            features::sync::stick_eject,
            features::sync::own_import_preview,
            features::sync::own_import_apply,
            features::sync::takeover_status,
            features::sync::takeover_apply,
            features::sync::stick_import_overview,
            features::sync::stick_import_versions,
            features::sync::stick_import_preview,
            features::sync::stick_contents,
            features::sync::stick_export_preview,
            features::sync::stick_export_apply,
            // remote library
            features::remote::remote_status,
            features::remote::remote_set_enabled,
            features::remote::remote_answer,
            // edit
            features::edit::track_edit_get,
            features::edit::track_edit_save,
            // backups
            features::backups::list_backups,
            features::backups::restore_backup,
            features::backups::backup_changes,
            features::backups::list_change_sets,
            features::backups::undo_change_set,
            features::backups::delete_backups,
            features::backups::history_sizes,
            features::backups::delete_history,
            // cloud backup
            features::cloud::cloud_get,
            features::cloud::cloud_startup_note,
            features::cloud::cloud_items,
            features::cloud::cloud_set_include,
            features::cloud::cloud_set_destination,
            features::cloud::cloud_backup_now,
            features::cloud::cloud_backups,
            features::cloud::cloud_restore,
            features::cloud::cloud_cancel_restore,
            features::cloud::cloud_delete_backup,
            features::cloud::cloud_stop,
            features::cloud::cloud_space,
            features::cloud::auto::cloud_status,
            features::cloud::auto::cloud_set_auto,
            features::cloud::cloud_services,
            features::cloud::cloud_connect,
            features::cloud::cloud_connect_server,
            features::cloud::cloud_disconnect,
            features::cloud::moving::cloud_move,
            features::cloud::moving::cloud_move_delete_old,
            features::cloud::moving::cloud_move_forget,
            // audio conversion
            features::convert::convert_status,
            features::convert::convert_preview,
            features::convert::convert_run,
            features::convert::convert_cancel,
            features::convert::convert_scan,
            features::convert::convert_settings,
            features::convert::convert_settings_set,
            switching::switch_history,
            switching::switch_undo,
            // artwork (Tidy)
            features::artwork::art_scan,
            features::artwork::art_find,
            features::artwork::art_find_stop,
            features::artwork::art_test_discogs_token,
            // tag lookup
            features::tags::tags_scan,
            features::tags::tags_find,
            features::tags::tags_find_stop,
            features::artwork::art_apply,
            features::artwork::art_shrink_scan,
            features::artwork::art_shrink_apply,
            features::artwork::art_history,
            features::artwork::art_undo,
            features::artwork::art_export_playlist,
            // tidy
            features::tidy::cleanup_scan,
            features::tidy::tidy_pending,
            features::tidy::push_pending_to_rekordbox,
            features::tidy::tidy_rekordbox_cloud_sync,
            features::tidy::export_pending_playlist,
            features::tidy::stop_apply,
            features::tidy::find_duplicate_files,
            features::tidy::stop_duplicate_search,
            features::tidy::remove_duplicate_files,
            features::tidy::engine_duplicates_preview,
            features::tidy::rekordbox_duplicates_preview,
            features::tidy::last_duplicate_removal,
            features::tidy::undo_duplicate_removal,
            features::tidy::cleanup_values,
            features::tidy::cleanup_rename,
            features::tidy::health_check,
            features::tidy::cleanup_apply,
            features::relocate::relocate_folders,
            features::relocate::relocate_scan,
            features::relocate::relocate_cancel,
            features::relocate::relocate_apply,
            // usb
            features::usb::usb_sticks,
            features::usb::usb_check,
            features::usb::usb_remove_junk,
            // player
            features::player::deck_action,
            features::player::deck_action_wait,
            features::player::deck_snapshot,
            features::player::mixer_models,
            features::player::audio_status,
            features::player::audio_outputs,
            features::player::audio_output_options,
            // controllers
            features::controllers::controllers_status,
            features::controllers::controllers_set_enabled,
            features::controllers::controllers_rescan,
            features::controllers::controllers_set_choice,
            features::controllers::controllers_mappings,
            features::controllers::controllers_delete_mapping,
            features::controllers::controllers_functions,
            features::controllers::controllers_learn_start,
            features::controllers::controllers_learn_poll,
            features::controllers::controllers_learn_stop,
            features::controllers::controller_load,
            // dvs
            features::dvs::dvs_config,
            features::dvs::dvs_set_config,
            features::dvs::dvs_devices,
            features::dvs::dvs_formats,
            features::dvs::dvs_status,
            features::dvs::dvs_set_mode,
            features::dvs::dvs_save_timecode,
        ])
        .build(tauri::generate_context!())
        .expect("error while building OpenCrate")
        .run(|app, event| {
            // Quitting (e.g. Cmd+Q): remember the window's size and place.
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) && let Some(window) = app.get_webview_window("main")
            {
                window_state::save(&window);
            }
            if matches!(event, tauri::RunEvent::Exit) {
                features::controllers::shutdown(app);
                features::library::forget_devices(&app.state::<state::AppState>());
            }
        });
}
