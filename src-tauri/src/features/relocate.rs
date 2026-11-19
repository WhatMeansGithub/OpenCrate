//! Tidy → Moved files: find songs whose file moved or was renamed, and
//! point the libraries at the new place. Searching is read-only; applying
//! goes through `krate_core::convert::switch_run` (backups, apps closed,
//! integrity checks, Undo via the shared switch history).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use krate_core::convert::switch_run::{self, DjTarget, SwitchTargets};
use krate_core::convert::{engine_dj, rekordbox_db};
use krate_core::relocate::{self, Match, Move};
use krate_core::sync::identity::path_key;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::*;
use crate::switching::{
    SwitchSummary, enabled_engine, enabled_rekordbox, summarize, switch_sets_root,
};

/// Set by `relocate_cancel`; a search clears it when it starts.
static CANCEL: AtomicBool = AtomicBool::new(false);

#[tauri::command]
pub fn relocate_cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

/// Folders to offer for the search (see `relocate::suggest_folders`).
#[tauri::command]
pub async fn relocate_folders(app: AppHandle) -> CmdResult<Vec<String>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let tracks = locked(&state)?.local_track_files()?;
        Ok(relocate::suggest_folders(&tracks, 4))
    })
    .await
}

#[derive(Serialize)]
pub struct RelocateScan {
    /// Songs of this computer's libraries whose file isn't where it says.
    pub missing: usize,
    /// Audio files looked at in the chosen folders.
    pub searched: usize,
    pub matches: Vec<Match>,
    pub cancelled: bool,
}

/// Look for the missing songs in `folders`. Read-only.
#[tauri::command]
pub async fn relocate_scan(app: AppHandle, folders: Vec<String>) -> CmdResult<RelocateScan> {
    blocking(move || {
        CANCEL.store(false, Ordering::SeqCst);
        let (missing, known) = {
            let state = app.state::<AppState>();
            let tracks = locked(&state)?.local_track_files()?;
            let known: HashSet<String> = tracks.iter().map(|t| path_key(&t.location)).collect();
            (relocate::missing(tracks), known)
        };
        let roots: Vec<PathBuf> = folders
            .iter()
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
        if roots.is_empty() {
            return Err(CommandError(
                "Choose a folder that exists to search in.".into(),
            ));
        }
        let last = std::sync::Mutex::new(Instant::now());
        let tick = |phase: &str, done: usize, total: Option<usize>| {
            if let Ok(mut t) = last.lock()
                && t.elapsed() >= Duration::from_millis(150)
            {
                *t = Instant::now();
                let _ = app.emit(
                    "relocate-progress",
                    serde_json::json!({ "phase": phase, "done": done, "total": total }),
                );
            }
        };
        let index = relocate::scan(&roots, &CANCEL, |n| tick("folders", n, None));
        let total = missing.len();
        let matches = if CANCEL.load(Ordering::SeqCst) {
            Vec::new()
        } else {
            relocate::find_matches(&missing, &index, &known, &CANCEL, |n| {
                tick("matching", n, Some(total))
            })
        };
        let cancelled = CANCEL.load(Ordering::SeqCst);
        log::info!(
            "moved files search: {} missing, {} files searched, {} possible matches",
            missing.len(),
            index.len(),
            matches.len()
        );
        Ok(RelocateScan {
            missing: missing.len(),
            searched: index.len(),
            matches: if cancelled { Vec::new() } else { matches },
            cancelled,
        })
    })
    .await
}

#[derive(Serialize)]
pub struct RelocateResult {
    pub switch: Option<SwitchSummary>,
    /// `(old location, why)` for moves that weren't made.
    pub refused: Vec<(String, String)>,
}

/// Point every connected library at the new files. Each move is checked
/// again here; nothing from the list is trusted.
#[tauri::command]
pub async fn relocate_apply(app: AppHandle, moves: Vec<Move>) -> CmdResult<RelocateResult> {
    blocking(move || {
        let (pairs, refused) = relocate::switches(&moves);
        if pairs.is_empty() {
            return Ok(RelocateResult {
                switch: None,
                refused,
            });
        }
        let rekordbox_db_path = enabled_rekordbox(&app)?;
        let engine_dir = enabled_engine(&app)?;
        // Refuse before changing anything, so nothing is half done.
        let locations: Vec<String> = pairs.iter().map(|(f, _)| f.old_location.clone()).collect();
        if let Some(db) = &rekordbox_db_path
            && rekordbox_db::count_tracks(db, &locations).unwrap_or(0) > 0
            && rbox_running()
        {
            return Err(CommandError(
                "Rekordbox is open. Close it so OpenCrate can point its songs at the moved files."
                    .into(),
            ));
        }
        if let Some(dir) = &engine_dir
            && engine_dj::count_tracks(dir, &locations).unwrap_or(0) > 0
            && engine_dj::is_engine_running()
        {
            return Err(CommandError(
                "Engine DJ is open. Close it so OpenCrate can point its songs at the moved files."
                    .into(),
            ));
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
        let set = switch_run::run(
            &switch_sets_root(&app)?,
            "Moved files",
            pairs,
            targets,
            Some(&mut *lib),
        )?;
        log::info!("pointed {} song(s) at their moved files", set.switched());
        Ok(RelocateResult {
            switch: Some(summarize(&set)),
            refused,
        })
    })
    .await
}
