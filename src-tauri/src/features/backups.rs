//! Backups feature: library backups and tag-change history, with restore and undo.

use krate_core::backup::{self, BackupInfo, Target};
use krate_core::convert::{self};
use serde::Serialize;
use tauri::AppHandle;

use crate::state::*;

#[derive(Debug, Serialize)]
pub struct BackupEntry {
    #[serde(flatten)]
    pub info: BackupInfo,
    /// The backup is byte-for-byte the library's current state.
    pub is_current: bool,
}

#[tauri::command]
pub async fn list_backups(app: AppHandle) -> CmdResult<Vec<BackupEntry>> {
    let root = backups_root(&app)?;
    blocking(move || {
        let backups = backup::list(&root)?;
        // Hash each library's current files once, not once per backup.
        let mut states: Vec<(Target, Option<backup::State>)> = Vec::new();
        let mut out = Vec::with_capacity(backups.len());
        for info in backups {
            let target = info.manifest.target.clone();
            let state = match states.iter().find(|(t, _)| *t == target) {
                Some((_, s)) => s.clone(),
                None => {
                    // A library that's gone (e.g. unplugged drive) matches nothing.
                    let s = backup::current_state(&target).ok();
                    states.push((target, s.clone()));
                    s
                }
            };
            let is_current = state.is_some_and(|s| backup::holds_state(&info, &s));
            out.push(BackupEntry { info, is_current });
        }
        Ok(out)
    })
    .await
}

/// What restoring a backup would revert: changes from the backup to the
/// library as it is now.
#[tauri::command]
pub async fn backup_changes(
    app: AppHandle,
    dir: String,
) -> CmdResult<krate_core::diff::LibraryDiff> {
    let root = backups_root(&app)?;
    blocking(move || {
        let info = backup::list(&root)?
            .into_iter()
            .find(|b| b.dir.as_os_str() == dir.as_str())
            .ok_or_else(|| CommandError("backup not found".into()))?;
        Ok(krate_core::diff::since_backup(&info)?)
    })
    .await
}

/// Restore a backup over the live library. A safety backup of the current
/// state is taken first, so this can be undone.
#[tauri::command]
pub async fn restore_backup(app: AppHandle, dir: String) -> CmdResult<backup::Restored> {
    let root = backups_root(&app)?;
    blocking(move || {
        let info = backup::list(&root)?
            .into_iter()
            .find(|b| b.dir.as_os_str() == dir.as_str())
            .ok_or_else(|| CommandError("backup not found".into()))?;
        let running = match &info.manifest.target {
            Target::EngineDj { .. } => {
                convert::engine_dj::is_engine_running().then_some("Engine DJ")
            }
            Target::RekordboxDb { .. } => rbox_running().then_some("Rekordbox"),
        };
        if let Some(app_name) = running {
            return Err(CommandError(format!(
                "{app_name} is running; close it before restoring"
            )));
        }
        Ok(backup::restore(&info, &root)?)
    })
    .await
}

/// All change sets (each Apply), newest first.
#[tauri::command]
pub async fn list_change_sets(
    app: AppHandle,
) -> CmdResult<Vec<krate_core::cleanup::apply::ChangeSet>> {
    let root = tag_backups_root(&app)?;
    blocking(move || Ok(krate_core::cleanup::apply::list(&root)?)).await
}

/// Undo a change set: restore its files byte-for-byte and put the old
/// values back into Engine DJ.
#[tauri::command]
pub async fn undo_change_set(
    app: AppHandle,
    dir: String,
) -> CmdResult<krate_core::cleanup::apply::Undone> {
    let root = tag_backups_root(&app)?;
    let backups = backups_root(&app)?;
    blocking(move || {
        let set = krate_core::cleanup::apply::list(&root)?
            .into_iter()
            .find(|s| s.dir.as_os_str() == dir.as_str())
            .ok_or_else(|| CommandError("change set not found".into()))?;
        let engine_dir = set.engine.as_ref().map(|e| e.library_dir.clone());
        if engine_dir.is_some() && convert::engine_dj::is_engine_running() {
            return Err(CommandError(
                "Engine DJ is open. Close it so OpenCrate can undo its changes too.".into(),
            ));
        }
        let rekordbox_db = set
            .rekordbox
            .as_ref()
            .filter(|r| r.tracks_updated > 0)
            .map(|r| r.library_dir.clone());
        if rekordbox_db.is_some() && rbox_running() {
            return Err(CommandError(
                "Rekordbox is open. Close it so OpenCrate can undo its changes there too.".into(),
            ));
        }
        let targets = krate_core::cleanup::apply::Targets {
            engine: engine_dir
                .as_deref()
                .map(|dir| krate_core::cleanup::apply::EngineTarget {
                    library_dir: dir,
                    backups_root: &backups,
                }),
            rekordbox: rekordbox_db.as_deref().map(|db| {
                krate_core::cleanup::apply::RekordboxTarget {
                    db_path: db,
                    backups_root: &backups,
                }
            }),
        };
        Ok(krate_core::cleanup::apply::undo(&set, targets)?)
    })
    .await
}
