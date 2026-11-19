//! Switching library entries to other files (converted or moved), shared by
//! Convert and Tidy → Moved files: where the switch records live, which
//! libraries get written, the history and Undo.

use std::path::PathBuf;

use krate_core::convert::engine_dj;
use krate_core::convert::switch_run::{self, DjTarget, SwitchSet, SwitchTargets};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::features::settings::get_settings;
use crate::state::*;

#[derive(Serialize)]
pub struct SkippedRow {
    pub path: String,
    pub reason: String,
}

#[derive(Serialize)]
pub struct LibSummary {
    pub switched: usize,
    pub skipped: Vec<SkippedRow>,
    pub error: Option<String>,
    pub backup_dir: Option<String>,
}

#[derive(Serialize)]
pub struct SwitchSummary {
    /// The set folder's name.
    pub id: String,
    pub created_at: i64,
    pub label: String,
    pub count: usize,
    pub undone: bool,
    pub rekordbox: Option<LibSummary>,
    pub engine: Option<LibSummary>,
    pub own: Option<LibSummary>,
}

fn lib_summary(o: &Option<switch_run::LibraryOutcome>) -> Option<LibSummary> {
    o.as_ref().map(|o| LibSummary {
        switched: o.report.switched,
        skipped: o
            .report
            .skipped
            .iter()
            .map(|(path, reason)| SkippedRow {
                path: path.clone(),
                reason: reason.clone(),
            })
            .collect(),
        error: o.error.clone(),
        backup_dir: o
            .backup_dir
            .as_ref()
            .map(|d| d.to_string_lossy().into_owned()),
    })
}

pub(crate) fn summarize(set: &SwitchSet) -> SwitchSummary {
    SwitchSummary {
        id: set
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        created_at: set.created_at,
        label: set.label.clone(),
        count: set.forward.len(),
        undone: set.undone_at.is_some(),
        rekordbox: lib_summary(&set.rekordbox),
        engine: lib_summary(&set.engine),
        own: lib_summary(&set.own),
    }
}

pub(crate) fn switch_sets_root(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(data_dir(app)?.join("switch-sets"))
}

/// This computer's Rekordbox `master.db`, if it exists and writing to it is on.
pub(crate) fn enabled_rekordbox(app: &AppHandle) -> CmdResult<Option<PathBuf>> {
    let settings = get_settings(app.state::<AppState>())?;
    Ok(if settings.write_rekordbox_db {
        krate_core::parsers::rekordbox_db::detect().map(|l| l.db_path)
    } else {
        None
    })
}

/// This computer's Engine DJ library folder, if it exists and writing is on.
pub(crate) fn enabled_engine(app: &AppHandle) -> CmdResult<Option<PathBuf>> {
    let settings = get_settings(app.state::<AppState>())?;
    Ok(if settings.write_engine_db {
        krate_core::parsers::engine_dj::detect()
    } else {
        None
    })
}

#[tauri::command]
pub async fn switch_history(app: AppHandle) -> CmdResult<Vec<SwitchSummary>> {
    blocking(move || {
        let sets = switch_run::list(&switch_sets_root(&app)?)?;
        Ok(sets.iter().map(summarize).collect())
    })
    .await
}

#[tauri::command]
pub async fn switch_undo(app: AppHandle, id: String) -> CmdResult<SwitchSummary> {
    blocking(move || {
        let root = switch_sets_root(&app)?;
        let mut set = switch_run::list(&root)?
            .into_iter()
            .find(|s| s.dir.file_name().is_some_and(|n| n.to_string_lossy() == id))
            .ok_or_else(|| CommandError("that switch isn't in the history".into()))?;
        let touched = |o: &Option<switch_run::LibraryOutcome>| {
            o.as_ref().is_some_and(|o| o.report.switched > 0)
        };
        let rekordbox_db_path = enabled_rekordbox(&app)?;
        let engine_dir = enabled_engine(&app)?;
        if touched(&set.rekordbox) {
            if rekordbox_db_path.is_none() {
                return Err(CommandError(
                    "Rekordbox's library was switched but can't be found (or writing to it is off in Settings), so the switch can't be undone.".into(),
                ));
            }
            if rbox_running() {
                return Err(CommandError(
                    "Rekordbox is open. Close it so OpenCrate can undo the switch.".into(),
                ));
            }
        }
        if touched(&set.engine) {
            if engine_dir.is_none() {
                return Err(CommandError(
                    "Engine DJ's library was switched but can't be found (or writing to it is off in Settings), so the switch can't be undone.".into(),
                ));
            }
            if engine_dj::is_engine_running() {
                return Err(CommandError(
                    "Engine DJ is open. Close it so OpenCrate can undo the switch.".into(),
                ));
            }
        }
        let backups = backups_root(&app)?;
        let targets = SwitchTargets {
            rekordbox: rekordbox_db_path.as_deref().map(|path| DjTarget {
                path,
                backups_root: &backups,
            }),
            engine: engine_dir.as_deref().map(|path| DjTarget {
                path,
                backups_root: &backups,
            }),
        };
        let state = app.state::<AppState>();
        let mut lib = locked(&state)?;
        switch_run::undo(&mut set, targets, Some(&mut *lib))?;
        log::info!("undid the switch '{}'", set.label);
        Ok(summarize(&set))
    })
    .await
}
