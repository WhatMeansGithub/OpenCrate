//! Versions feature: which library's cues, grid and info a song uses, and
//! merging duplicate songs. Thin adapters over `krate_core::library`
//! (`versions`, `merge`); everything here only touches OpenCrate's own
//! database, never a DJ library or an audio file.

use krate_core::library::versions::{
    BatchOverview, BatchReport, Place, Prefer, SongVersions, VersionKind, VersionOrigin,
};
use krate_core::library::{DuplicateGroup, Merge, MergeReport, TrackEdits};
use tauri::State;

use crate::state::*;

/// What the picker shows for one song of OpenCrate's own library.
#[tauri::command]
pub fn versions_song(state: State<'_, AppState>, track_id: i64) -> CmdResult<SongVersions> {
    Ok(locked(&state)?.song_versions(track_id)?)
}

/// Make the song use a library's cues or grid (`origin`), or OpenCrate's own
/// (`None`). A song whose cues or grid were edited in OpenCrate's player
/// uses those edits before any version: choosing a library's version needs
/// `discard_edits`, which forgets that part of the edits (the version, and
/// the library's own data, are kept).
#[tauri::command]
pub fn versions_choose(
    state: State<'_, AppState>,
    track_id: i64,
    kind: VersionKind,
    origin: Option<VersionOrigin>,
    discard_edits: bool,
) -> CmdResult<()> {
    if kind == VersionKind::Info {
        return Err(CommandError(
            "track info versions can't be chosen yet".into(),
        ));
    }
    let mut lib = locked(&state)?;
    if !lib.is_own_track(track_id)? {
        return Err(CommandError(
            "only songs in OpenCrate's own library have versions to choose from".into(),
        ));
    }
    if origin.is_some() {
        let location = lib
            .track_location(track_id)?
            .ok_or_else(|| CommandError("that track isn't in OpenCrate".into()))?;
        let edits = lib.track_edits(&location)?;
        let edited = match kind {
            VersionKind::Cues => edits.cues.is_some() || edits.loops.is_some(),
            _ => edits.beatgrid.is_some(),
        };
        if edited {
            if !discard_edits {
                return Err(CommandError(
                    "this song's cues or grid were edited in OpenCrate's player".into(),
                ));
            }
            let kept = match kind {
                VersionKind::Cues => TrackEdits {
                    cues: None,
                    loops: None,
                    beatgrid: edits.beatgrid,
                },
                _ => TrackEdits {
                    beatgrid: None,
                    ..edits
                },
            };
            lib.save_track_edits(&location, &kept)?;
        }
    }
    lib.set_version_choice(track_id, kind, origin.as_ref())?;
    log::info!(
        "song {track_id}: {} now uses {}",
        match kind {
            VersionKind::Cues => "cues",
            _ => "grid",
        },
        origin.map_or("OpenCrate's own".to_string(), |o| o.label)
    );
    Ok(())
}

/// The songs OpenCrate's own library holds more than once.
#[tauri::command]
pub async fn versions_duplicates(app: tauri::AppHandle) -> CmdResult<Vec<DuplicateGroup>> {
    use tauri::Manager;
    blocking(move || Ok(locked(&app.state::<AppState>())?.own_duplicates()?)).await
}

/// Merge duplicate songs: each kept song takes over the others' playlist
/// places, versions and data; the removed tracks leave OpenCrate's library
/// (their audio files stay where they are).
#[tauri::command]
pub async fn versions_merge(app: tauri::AppHandle, merges: Vec<Merge>) -> CmdResult<MergeReport> {
    use tauri::Manager;
    blocking(move || Ok(locked(&app.state::<AppState>())?.merge_own_duplicates(&merges)?)).await
}

/// What a batch choice could do for these tracks (the songs of OpenCrate's
/// own library among them).
#[tauri::command]
pub fn versions_batch_overview(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
) -> CmdResult<BatchOverview> {
    Ok(locked(&state)?.batch_overview(&track_ids)?)
}

/// Make these songs use a library's version of their cues or grid, or
/// OpenCrate's own (`prefer`: "rekordbox", "engine" or "own"). `place`: when
/// a song has both a stick's and this computer's version, which ("stick" or
/// "computer"). Songs the library has no version of, and songs edited in
/// OpenCrate's player (unless `discard_edits`), are left as they are.
#[tauri::command]
pub fn versions_batch_choose(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
    kind: VersionKind,
    prefer: Prefer,
    place: Place,
    discard_edits: bool,
) -> CmdResult<BatchReport> {
    let report = locked(&state)?.batch_choose(&track_ids, kind, prefer, place, discard_edits)?;
    log::info!(
        "batch: {} songs now use {:?}'s {:?} ({} without that version, {} kept for their edits)",
        report.changed,
        prefer,
        kind,
        report.no_version,
        report.kept_edits
    );
    Ok(report)
}
