//! Versions feature: which library's cues, grid and info a song uses, and
//! merging duplicate songs. Thin adapters over `krate_core::library`
//! (`versions`, `merge`); everything here only touches OpenCrate's own
//! database, never a DJ library or an audio file.

use krate_core::library::versions::{SongVersions, VersionKind, VersionOrigin};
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
