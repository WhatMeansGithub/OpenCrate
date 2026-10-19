//! Sync feature: Rekordbox → Engine DJ, with preview.

use krate_core::backup::{self, Target};
use krate_core::convert::{self, SyncOptions, SyncSummary};
use krate_core::parsers::{self, PlaylistOutline, SourceSpec};
use serde::Serialize;
use std::path::PathBuf;
use tauri::AppHandle;

use crate::state::*;
use krate_core::parsers::engine_dj;

/// The source library's playlists, for choosing what to sync.
#[tauri::command]
pub async fn sync_source_playlists(source: SourceSpec) -> CmdResult<Vec<PlaylistOutline>> {
    blocking(move || Ok(parsers::outline(&parsers::load(&source)?.playlists))).await
}

/// What a sync would change. Reads both libraries; writes nothing.
#[tauri::command]
pub async fn sync_preview(
    source: SourceSpec,
    target: Option<String>,
    options: SyncOptions,
) -> CmdResult<SyncSummary> {
    blocking(move || {
        let parsed = parsers::load(&source)?;
        let dir = engine_target(target)?;
        Ok(convert::engine_dj::plan(&parsed, &dir, &options)?)
    })
    .await
}

#[derive(Debug, Serialize)]
pub struct SyncResult {
    pub summary: SyncSummary,
    pub backup_dir: String,
}

/// Back up the target, then apply the sync the user previewed as
/// `expected`. Fails without writing if anything changed since.
#[tauri::command]
pub async fn sync_apply(
    app: AppHandle,
    source: SourceSpec,
    target: Option<String>,
    options: SyncOptions,
    expected: SyncSummary,
) -> CmdResult<SyncResult> {
    let root = backups_root(&app)?;
    blocking(move || {
        let parsed = parsers::load(&source)?;
        let dir = engine_target(target)?;
        let target = Target::EngineDj {
            library_dir: dir.clone(),
        };
        let proof = backup::create(&target, &root, "before sync")?;
        let summary = convert::engine_dj::apply(&parsed, &dir, &options, &expected, &proof, &root)?;
        // For the backup manager; losing this note mustn't fail the sync.
        let _ = backup::attach_details(&proof, &summary);
        // Pruning is housekeeping; a failure here mustn't fail the sync.
        let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
        Ok(SyncResult {
            summary,
            backup_dir: proof.dir().to_string_lossy().into_owned(),
        })
    })
    .await
}

/// How many backups to keep per library; older ones are pruned after a sync.
pub(crate) const BACKUPS_TO_KEEP: usize = 20;

pub(crate) fn engine_target(path: Option<String>) -> CmdResult<PathBuf> {
    match path {
        Some(p) => Ok(PathBuf::from(p)),
        None => engine_dj::detect()
            .ok_or_else(|| CommandError("No Engine DJ library found on this computer".into())),
    }
}
