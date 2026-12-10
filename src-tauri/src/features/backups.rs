//! Backups feature: library backups and tag-change history, with restore and undo.

use krate_core::backup::{self, BackupInfo, Target};
use krate_core::convert::{self};
use serde::Serialize;
use tauri::{AppHandle, Manager};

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
            Target::TraktorNml { .. } => {
                krate_core::parsers::traktor_nml::is_traktor_running().then_some("Traktor")
            }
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
        let undone = krate_core::cleanup::apply::undo(&set, targets)?;
        // A change set made on OpenCrate's own library also changed its rows:
        // put the old values back (only for files that were restored).
        if set.own_library {
            let before: Vec<(String, Vec<(krate_core::cleanup::Field, String)>)> = set
                .entries
                .iter()
                .filter(|e| e.applied())
                .map(|e| {
                    (
                        e.location.clone(),
                        e.changes
                            .iter()
                            .map(|c| (c.field, c.before.clone()))
                            .collect(),
                    )
                })
                .collect();
            if !before.is_empty() {
                let n = locked(&app.state::<AppState>())?.own_apply_field_changes(&before)?;
                log::info!("undo: {n} songs put back in OpenCrate's library");
            }
        }
        Ok(undone)
    })
    .await
}

/// Total size of the files under `dir`, in bytes (0 if unreadable).
fn dir_size(dir: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

#[derive(Serialize)]
pub struct Deleted {
    pub removed: usize,
    pub freed_bytes: u64,
    /// Items that couldn't be removed, with the reason.
    pub failed: Vec<String>,
}

/// Delete library backups (each Engine DJ / Rekordbox copy). Only folders
/// that OpenCrate itself lists as backups can be deleted - the caller's
/// strings are matched against that list, never used as paths. This can't
/// be undone, and a deleted backup can't be restored; the app asks first.
#[tauri::command]
pub async fn delete_backups(app: AppHandle, dirs: Vec<String>) -> CmdResult<Deleted> {
    let root = backups_root(&app)?;
    blocking(move || {
        let known = backup::list(&root)?;
        let mut out = Deleted {
            removed: 0,
            freed_bytes: 0,
            failed: Vec::new(),
        };
        for d in &dirs {
            let Some(info) = known.iter().find(|b| b.dir.as_os_str() == d.as_str()) else {
                out.failed.push(format!("{d}: not a backup"));
                continue;
            };
            let size = dir_size(&info.dir);
            match std::fs::remove_dir_all(&info.dir) {
                Ok(()) => {
                    out.removed += 1;
                    out.freed_bytes += size;
                }
                Err(e) => out.failed.push(format!("{d}: {e}")),
            }
        }
        log::info!(
            "deleted {} library backup(s), freed {} MB",
            out.removed,
            out.freed_bytes / 1_000_000
        );
        Ok(out)
    })
    .await
}

/// One undo record in `tag-backups` (a Tidy change set or an artwork change
/// set) with the disk space its file backups use.
#[derive(Serialize)]
pub struct HistorySize {
    pub dir: String,
    pub bytes: u64,
}

/// How much disk space each undo record uses (Tidy and artwork).
#[tauri::command]
pub async fn history_sizes(app: AppHandle) -> CmdResult<Vec<HistorySize>> {
    let root = tag_backups_root(&app)?;
    blocking(move || {
        let mut out: Vec<HistorySize> = krate_core::cleanup::apply::list(&root)?
            .into_iter()
            .map(|s| HistorySize {
                bytes: dir_size(&s.dir),
                dir: s.dir.to_string_lossy().into_owned(),
            })
            .collect();
        out.extend(
            krate_core::cleanup::artwork_apply::list(&root)?
                .into_iter()
                .map(|s| HistorySize {
                    bytes: dir_size(&s.dir),
                    dir: s.dir.to_string_lossy().into_owned(),
                }),
        );
        Ok(out)
    })
    .await
}

/// Delete undo records (Tidy and artwork change sets) and their file
/// backups. After this those changes can't be undone any more; the app
/// asks first. Only folders listed as change sets can be deleted.
#[tauri::command]
pub async fn delete_history(app: AppHandle, dirs: Vec<String>) -> CmdResult<Deleted> {
    let root = tag_backups_root(&app)?;
    blocking(move || {
        let mut known: Vec<std::path::PathBuf> = krate_core::cleanup::apply::list(&root)?
            .into_iter()
            .map(|s| s.dir)
            .collect();
        known.extend(
            krate_core::cleanup::artwork_apply::list(&root)?
                .into_iter()
                .map(|s| s.dir),
        );
        let mut out = Deleted {
            removed: 0,
            freed_bytes: 0,
            failed: Vec::new(),
        };
        for d in &dirs {
            let Some(dir) = known.iter().find(|k| k.as_os_str() == d.as_str()) else {
                out.failed.push(format!("{d}: not an undo record"));
                continue;
            };
            let size = dir_size(dir);
            match std::fs::remove_dir_all(dir) {
                Ok(()) => {
                    out.removed += 1;
                    out.freed_bytes += size;
                }
                Err(e) => out.failed.push(format!("{d}: {e}")),
            }
        }
        log::info!(
            "deleted {} undo record(s), freed {} MB",
            out.removed,
            out.freed_bytes / 1_000_000
        );
        Ok(out)
    })
    .await
}
