//! Taking playlist changes made in Rekordbox or Engine DJ back into
//! OpenCrate's own library (see `krate_core::sync::pull` for the rules).
//!
//! Each taken-over library's playlists are remembered as they were when
//! OpenCrate and that library were last in step (a setting holding a
//! snapshot). When the app is closed, the library is read again and what
//! differs from the snapshot is applied to OpenCrate's playlists, then
//! queued for the *other* library (Rekordbox → OpenCrate → Engine DJ).
//! Deletions are only followed with "Mirror deletions too".

use krate_core::convert::{PathEdit, playlist_push};
use krate_core::library::Source;
use krate_core::model::SourceKind;
use krate_core::sync::playlists::{Snapshot, snapshot as snapshot_of_library};
use tauri::{AppHandle, Manager};

use crate::push::{MIRROR, PLAYLIST_KIND, name_of, paths_of, targets};
use crate::state::*;

/// A library's playlists right now (read-only).
pub fn snapshot_of(t: &Source) -> krate_core::Result<Snapshot> {
    match t.kind {
        SourceKind::RekordboxDb => {
            krate_core::convert::rekordbox_playlists::snapshot(std::path::Path::new(&t.path))
        }
        _ => Ok(snapshot_of_library(&krate_core::parsers::engine_dj::parse(
            std::path::Path::new(&t.path),
        )?)),
    }
}

fn key(t: &Source) -> String {
    format!("pull_baseline:{}:{}", t.kind.as_str(), t.path)
}

fn load(app: &AppHandle, t: &Source) -> Option<Snapshot> {
    let state = app.state::<AppState>();
    let json = locked(&state).ok()?.setting(&key(t)).ok().flatten()?;
    serde_json::from_str(&json).ok()
}

fn store(app: &AppHandle, t: &Source, snapshot: &Snapshot) {
    let state = app.state::<AppState>();
    if let (Ok(json), Ok(mut lib)) = (serde_json::to_string(snapshot), locked(&state)) {
        let _ = lib.set_setting(&key(t), &json);
    }
}

/// Remember `t`'s playlists as they are now: OpenCrate and it are in step.
pub fn record_baseline(app: &AppHandle, t: &Source) {
    match snapshot_of(t) {
        Ok(s) => store(app, t, &s),
        Err(e) => log::warn!("couldn't remember {}'s playlists: {e}", name_of(t.kind)),
    }
}

/// Apply what changed in library `t` (its app is closed) to OpenCrate and
/// queue it for the other libraries. Returns whether OpenCrate changed.
pub fn pull_target(app: &AppHandle, t: &Source) -> bool {
    let name = name_of(t.kind);
    let current = match snapshot_of(t) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("couldn't read {name}'s playlists: {e}");
            return false;
        }
    };
    let Some(baseline) = load(app, t) else {
        // First time: nothing to compare with; only later changes count.
        store(app, t, &current);
        return false;
    };
    if current.is_empty() && !baseline.is_empty() {
        // A library that suddenly has no playlists at all is more likely a
        // problem reading it than a wish to empty OpenCrate.
        log::warn!("{name} shows no playlists; not following that into OpenCrate");
        return false;
    }
    let state = app.state::<AppState>();
    let mirror = locked(&state)
        .ok()
        .and_then(|l| l.setting(MIRROR).ok().flatten())
        .as_deref()
        == Some("1");
    let edits = krate_core::sync::pull::plan(&baseline, &current, mirror);
    if edits.is_empty() {
        store(app, t, &current);
        return false;
    }
    let applied: Vec<PathEdit> = {
        let Ok(mut lib) = locked(&state) else {
            return false;
        };
        let Ok(sources) = lib.sources() else {
            return false;
        };
        let Some(own) = sources.iter().find(|s| s.kind == SourceKind::OpenCrate) else {
            return false;
        };
        let existing = paths_of(&lib.playlists(own.id).unwrap_or_default());
        let fitted = playlist_push::fit_with(&edits, &existing, mirror);
        if fitted.edits.is_empty() {
            drop(lib);
            store(app, t, &current);
            return false;
        }
        if let Err(e) = lib.own_apply_path_edits(&fitted.edits) {
            log::warn!("couldn't take {name}'s playlist changes into OpenCrate: {e}");
            return false;
        }
        fitted.edits
    };
    log::info!(
        "{} playlist change(s) made in {name} taken into OpenCrate",
        applied.len()
    );
    store(app, t, &current);
    // The other libraries follow OpenCrate: queue it for them.
    if let Ok(payload) = serde_json::to_string(&applied)
        && let Ok(mut lib) = locked(&state)
    {
        for other in targets(app) {
            if other.kind == t.kind && other.path == t.path {
                continue;
            }
            let _ = lib.outbox_push(other.kind.as_str(), &other.path, PLAYLIST_KIND, &payload);
        }
    }
    true
}
