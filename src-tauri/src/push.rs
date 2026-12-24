//! Passing the changes made in OpenCrate on to the other libraries on this
//! computer (Rekordbox, Engine DJ), so there is nothing to sync by hand.
//!
//! A change is put in the outbox first (`krate_core::library::outbox`) and
//! written when the other app is closed, with a backup. If that app is open
//! the change waits, and is written when the app closes or OpenCrate next
//! starts. Only libraries the user took over (Sync → Main library) get
//! changes, and a setting can turn it off.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use krate_core::backup::{self, Target};
use krate_core::convert::{self, PathEdit, playlist_push};
use krate_core::library::{PlaylistRow, Source};
use krate_core::model::{ParsedLibrary, SourceKind};
use krate_core::sync::LibraryRef;
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

use crate::state::*;

pub(crate) const PUSH: &str = "push_to_libraries";
/// Setting: also pass on deleted playlists and folders (mirror).
pub(crate) const MIRROR: &str = "push_mirror_deletes";
/// Setting: take changes made in Rekordbox / Engine DJ back into OpenCrate (on unless "0").
pub(crate) const PULL: &str = "pull_from_libraries";
const PLAYLIST: &str = "playlist";
pub(crate) const PLAYLIST_KIND: &str = PLAYLIST;
const RATINGS: &str = "ratings";
/// Songs added to OpenCrate (a list of file locations).
const SONGS: &str = "songs";
const TAGS: &str = "tags";

/// What a push did, for the message after an edit.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Pushed {
    /// Libraries the changes were written into.
    pub saved_in: Vec<String>,
    /// Libraries that will get them when their app is closed.
    pub waiting: Vec<String>,
    /// Libraries whose own playlist changes were taken into OpenCrate.
    pub pulled: Vec<String>,
    /// Libraries where writing failed (the change stays queued), with why.
    pub failed: Vec<String>,
}

pub(crate) fn name_of(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::RekordboxDb => "Rekordbox",
        _ => "Engine DJ",
    }
}

pub(crate) fn is_open(kind: SourceKind) -> bool {
    match kind {
        SourceKind::RekordboxDb => rbox_running(),
        _ => convert::engine_dj::is_engine_running(),
    }
}

/// The libraries that get OpenCrate's changes: Rekordbox's and Engine DJ's on
/// this computer that were taken over, unless the setting is off.
pub(crate) fn targets(app: &AppHandle) -> Vec<Source> {
    let state = app.state::<AppState>();
    let Ok(mut lib) = locked(&state) else {
        return Vec::new();
    };
    if lib.setting(PUSH).ok().flatten().as_deref() == Some("0") {
        return Vec::new();
    }
    let Ok(sources) = lib.sources() else {
        return Vec::new();
    };
    sources
        .into_iter()
        .filter(|s| matches!(s.kind, SourceKind::RekordboxDb | SourceKind::EngineDj))
        .filter(|s| {
            let reference = LibraryRef {
                kind: s.kind.as_str().to_string(),
                path: s.path.clone(),
            };
            lib.taken_over(&reference).ok().flatten().is_some()
        })
        .collect()
}

/// Every playlist and folder path of a library as OpenCrate last read it.
pub(crate) fn paths_of(rows: &[PlaylistRow]) -> HashSet<String> {
    let by_id: HashMap<i64, &PlaylistRow> = rows.iter().map(|r| (r.id, r)).collect();
    rows.iter()
        .map(|r| {
            let mut names = vec![r.name.as_str()];
            let mut parent = r.parent_id;
            while let Some(p) = parent.and_then(|id| by_id.get(&id)) {
                names.push(p.name.as_str());
                parent = p.parent_id;
            }
            names.reverse();
            names.join(" / ")
        })
        .collect()
}

/// Remember playlist edits made in OpenCrate for the libraries that get them
/// and write them now where the app is closed.
pub fn playlist_edits(app: &AppHandle, edits: &[PathEdit]) -> Pushed {
    let targets = targets(app);
    if targets.is_empty() || edits.is_empty() {
        return Pushed::default();
    }
    let payload = match serde_json::to_string(edits) {
        Ok(p) => p,
        Err(_) => return Pushed::default(),
    };
    {
        let state = app.state::<AppState>();
        let Ok(mut lib) = locked(&state) else {
            return Pushed::default();
        };
        for t in &targets {
            if let Err(e) = lib.outbox_push(t.kind.as_str(), &t.path, PLAYLIST, &payload) {
                log::warn!("couldn't queue a change for {}: {e}", name_of(t.kind));
            }
        }
    }
    flush(app)
}

/// The Rekordbox / Engine DJ library of this `kind` that gets OpenCrate's
/// changes, if there is one (taken over, passing on not switched off).
pub fn target_of(app: &AppHandle, kind: SourceKind) -> Option<Source> {
    targets(app).into_iter().find(|s| s.kind == kind)
}

/// Songs were added to OpenCrate: remember them for the libraries that get
/// its changes. They are written by the next `flush` (or `playlist_edits`),
/// ahead of the playlists they may be in. A library that already has a song
/// leaves it as it is.
pub fn queue_songs(app: &AppHandle, locations: &[String]) {
    if locations.is_empty() {
        return;
    }
    let Ok(payload) = serde_json::to_string(locations) else {
        return;
    };
    let targets = targets(app);
    let state = app.state::<AppState>();
    let Ok(mut lib) = locked(&state) else {
        return;
    };
    for t in &targets {
        if let Err(e) = lib.outbox_push(t.kind.as_str(), &t.path, SONGS, &payload) {
            log::warn!("couldn't queue new songs for {}: {e}", name_of(t.kind));
        }
    }
}

/// Add the waiting songs to `t` (if its app is closed).
fn flush_songs(app: &AppHandle, t: &Source, root: &Path, pushed: &mut Pushed) {
    let name = name_of(t.kind).to_string();
    let waiting = {
        let state = app.state::<AppState>();
        let Ok(lib) = locked(&state) else {
            return;
        };
        lib.outbox_waiting(t.kind.as_str(), &t.path, SONGS)
            .unwrap_or_default()
    };
    if waiting.is_empty() {
        return;
    }
    if is_open(t.kind) {
        pushed.waiting.push(name);
        return;
    }
    let ids: Vec<i64> = waiting.iter().map(|w| w.id).collect();
    let locations: HashSet<String> = waiting
        .iter()
        .filter_map(|w| serde_json::from_str::<Vec<String>>(&w.payload).ok())
        .flatten()
        .collect();
    let result = {
        let state = app.state::<AppState>();
        let own = match locked(&state) {
            Ok(mut lib) => lib.own_export_library(),
            Err(_) => return,
        };
        own.and_then(|mut own| {
            // Only these songs, and no playlists: nothing else is touched.
            own.tracks.retain(|(_, s)| locations.contains(&s.location));
            own.playlists.clear();
            write_songs(t, &own, root)
        })
    };
    let state = app.state::<AppState>();
    let Ok(mut lib) = locked(&state) else {
        return;
    };
    match result {
        Ok(added) => {
            let _ = lib.outbox_done(&ids);
            if added > 0 {
                log::info!("{added} song(s) added to OpenCrate written into {name}");
                pushed.saved_in.push(name);
            }
        }
        Err(e) => {
            log::warn!("couldn't add OpenCrate's new songs to {name}: {e}");
            let _ = lib.outbox_failed(&ids, &format!("{name}: {e}"));
            pushed.failed.push(format!("{name} ({e})"));
        }
    }
}

/// Back the library up and add the songs of `songs` it doesn't have. Returns
/// how many were added.
fn write_songs(t: &Source, songs: &ParsedLibrary, root: &Path) -> krate_core::Result<usize> {
    let path = Path::new(&t.path);
    let target = target_for(t);
    let reason = "before adding OpenCrate's new songs";
    let added = if t.kind == SourceKind::RekordboxDb {
        let plan = convert::rekordbox_add::plan(path, songs, false)?;
        if plan.tracks_added.is_empty() {
            return Ok(0);
        }
        let proof = backup::create(&target, root, reason)?;
        convert::rekordbox_add::apply(path, songs, false, &plan, &proof, root)?
            .tracks_added
            .len()
    } else {
        // Merge: adds what's missing, never removes or overwrites.
        let options = convert::SyncOptions {
            lock_beatgrids: true,
            ..convert::SyncOptions::default()
        };
        let plan = convert::engine_dj::plan(songs, path, &options)?;
        if plan.tracks_added.is_empty() {
            return Ok(0);
        }
        let proof = backup::create(&target, root, reason)?;
        convert::engine_dj::apply(songs, path, &options, &plan, &proof, root)?
            .tracks_added
            .len()
    };
    let _ = backup::prune(&target, root, BACKUPS_TO_KEEP);
    Ok(added)
}

/// Keep ratings (location, 0-5) for a library whose app is open: they are
/// written when it closes.
pub fn queue_ratings(app: &AppHandle, kind: SourceKind, ratings: &[(String, u8)]) -> bool {
    queue(app, kind, RATINGS, serde_json::to_string(ratings).ok())
}

/// Keep track info changes for a library whose app is open.
pub fn queue_tags(
    app: &AppHandle,
    kind: SourceKind,
    updates: &[convert::engine_dj::MetadataUpdate],
) -> bool {
    queue(app, kind, TAGS, serde_json::to_string(updates).ok())
}

fn queue(app: &AppHandle, kind: SourceKind, what: &str, payload: Option<String>) -> bool {
    let (Some(t), Some(payload)) = (target_of(app, kind), payload) else {
        return false;
    };
    let state = app.state::<AppState>();
    let Ok(mut lib) = locked(&state) else {
        return false;
    };
    lib.outbox_push(t.kind.as_str(), &t.path, what, &payload)
        .is_ok()
}

/// Write the waiting ratings and track info changes of `t` (its app is closed).
fn flush_other(app: &AppHandle, t: &Source, root: &Path, pushed: &mut Pushed) {
    let name = name_of(t.kind).to_string();
    for what in [RATINGS, TAGS] {
        let waiting = {
            let state = app.state::<AppState>();
            let Ok(lib) = locked(&state) else {
                return;
            };
            lib.outbox_waiting(t.kind.as_str(), &t.path, what)
                .unwrap_or_default()
        };
        if waiting.is_empty() {
            continue;
        }
        if is_open(t.kind) {
            pushed.waiting.push(name.clone());
            return;
        }
        let ids: Vec<i64> = waiting.iter().map(|w| w.id).collect();
        let result = if what == RATINGS {
            // Later ratings of a song win.
            let mut latest: Vec<(String, u8)> = Vec::new();
            for w in &waiting {
                for (l, r) in
                    serde_json::from_str::<Vec<(String, u8)>>(&w.payload).unwrap_or_default()
                {
                    latest.retain(|(x, _)| *x != l);
                    latest.push((l, r));
                }
            }
            write_ratings(t, &latest, root)
        } else {
            let updates: Vec<convert::engine_dj::MetadataUpdate> = waiting
                .iter()
                .filter_map(|w| serde_json::from_str::<Vec<_>>(&w.payload).ok())
                .flatten()
                .collect();
            write_tags(t, &updates, root)
        };
        let state = app.state::<AppState>();
        let Ok(mut lib) = locked(&state) else {
            return;
        };
        match result {
            Ok(()) => {
                let _ = lib.outbox_done(&ids);
                log::info!("{what} from OpenCrate written into {name}");
                pushed.saved_in.push(name.clone());
            }
            Err(e) => {
                log::warn!("couldn't write OpenCrate's {what} into {name}: {e}");
                let _ = lib.outbox_failed(&ids, &format!("{name}: {e}"));
                pushed.failed.push(format!("{name} ({e})"));
            }
        }
    }
}

fn target_for(t: &Source) -> Target {
    if t.kind == SourceKind::RekordboxDb {
        Target::RekordboxDb {
            db_path: PathBuf::from(&t.path),
        }
    } else {
        Target::EngineDj {
            library_dir: PathBuf::from(&t.path),
        }
    }
}

fn write_ratings(t: &Source, ratings: &[(String, u8)], root: &Path) -> krate_core::Result<()> {
    let target = target_for(t);
    let proof = backup::create(&target, root, "before passing on OpenCrate's ratings")?;
    if t.kind == SourceKind::RekordboxDb {
        convert::rekordbox_db::update_ratings(Path::new(&t.path), ratings, &proof, root)?;
    } else {
        convert::engine_dj::update_ratings(Path::new(&t.path), ratings, &proof, root)?;
    }
    let _ = backup::prune(&target, root, BACKUPS_TO_KEEP);
    Ok(())
}

fn write_tags(
    t: &Source,
    updates: &[convert::engine_dj::MetadataUpdate],
    root: &Path,
) -> krate_core::Result<()> {
    let target = target_for(t);
    let proof = backup::create(&target, root, "before passing on OpenCrate's track info")?;
    if t.kind == SourceKind::RekordboxDb {
        convert::rekordbox_db::update_metadata(Path::new(&t.path), updates, &proof, root)?;
    } else {
        convert::engine_dj::update_metadata(Path::new(&t.path), updates, &proof, root)?;
    }
    let _ = backup::prune(&target, root, BACKUPS_TO_KEEP);
    Ok(())
}

/// Write what waits in the outbox into the libraries whose app is closed.
pub fn flush(app: &AppHandle) -> Pushed {
    let mut pushed = Pushed::default();
    let Ok(root) = backups_root(app) else {
        return pushed;
    };
    // First take in what was changed over there (so a write below never
    // works from an older picture), then write what waits.
    for t in targets(app) {
        if crate::pull::enabled(app) && !is_open(t.kind) && crate::pull::pull_target(app, &t) {
            pushed.pulled.push(name_of(t.kind).to_string());
        }
    }
    for t in targets(app) {
        let name = name_of(t.kind).to_string();
        // Songs first: ratings and playlists may be about them.
        flush_songs(app, &t, &root, &mut pushed);
        flush_other(app, &t, &root, &mut pushed);
        let (waiting, existing) = {
            let state = app.state::<AppState>();
            let Ok(lib) = locked(&state) else {
                continue;
            };
            let waiting = lib
                .outbox_waiting(t.kind.as_str(), &t.path, PLAYLIST)
                .unwrap_or_default();
            let rows = lib.playlists(t.id).unwrap_or_default();
            (waiting, paths_of(&rows))
        };
        // The library as it really is now, when it can be read.
        let existing = if waiting.is_empty() || is_open(t.kind) {
            existing
        } else {
            crate::pull::snapshot_of(&t)
                .map(|s| s.keys().cloned().collect())
                .unwrap_or(existing)
        };
        if waiting.is_empty() {
            continue;
        }
        if is_open(t.kind) {
            pushed.waiting.push(name);
            continue;
        }
        let ids: Vec<i64> = waiting.iter().map(|w| w.id).collect();
        let edits: Vec<PathEdit> = waiting
            .iter()
            .filter_map(|w| serde_json::from_str::<Vec<PathEdit>>(&w.payload).ok())
            .flatten()
            .collect();
        let mirror = {
            let state = app.state::<AppState>();
            locked(&state)
                .ok()
                .and_then(|l| l.setting(MIRROR).ok().flatten())
                .as_deref()
                == Some("1")
        };
        let fitted = playlist_push::fit_with(&edits, &existing, mirror);
        if fitted.deletes_kept > 0 {
            log::info!(
                "{} playlist deletion(s) in OpenCrate were not passed on to {name}",
                fitted.deletes_kept
            );
        }
        let result = if fitted.edits.is_empty() {
            Ok(())
        } else {
            write(&t, &fitted.edits, &root)
        };
        let state = app.state::<AppState>();
        let Ok(mut lib) = locked(&state) else {
            continue;
        };
        match result {
            Ok(()) => {
                let _ = lib.outbox_done(&ids);
                if !fitted.edits.is_empty() {
                    log::info!(
                        "{} playlist change(s) from OpenCrate written into {name}",
                        fitted.edits.len()
                    );
                    if !pushed.saved_in.contains(&name) {
                        pushed.saved_in.push(name);
                    }
                    drop(lib);
                    crate::pull::record_baseline(app, &t);
                }
            }
            Err(e) => {
                log::warn!("couldn't write OpenCrate's playlist changes into {name}: {e}");
                let _ = lib.outbox_failed(&ids, &format!("{name}: {e}"));
                pushed.failed.push(format!("{name} ({e})"));
            }
        }
    }
    pushed
}

/// Back the library up, then write the edits.
fn write(t: &Source, edits: &[PathEdit], root: &Path) -> krate_core::Result<()> {
    if t.kind == SourceKind::RekordboxDb {
        let target = Target::RekordboxDb {
            db_path: PathBuf::from(&t.path),
        };
        let proof = backup::create(
            &target,
            root,
            "before passing on OpenCrate's playlist changes",
        )?;
        convert::rekordbox_playlists::apply_path_edits(Path::new(&t.path), edits, &proof, root)?;
        let _ = backup::prune(&target, root, BACKUPS_TO_KEEP);
    } else {
        let target = Target::EngineDj {
            library_dir: PathBuf::from(&t.path),
        };
        let proof = backup::create(
            &target,
            root,
            "before passing on OpenCrate's playlist changes",
        )?;
        convert::engine_dj::apply_path_edits(Path::new(&t.path), edits, &proof, root)?;
        let _ = backup::prune(&target, root, BACKUPS_TO_KEEP);
    }
    Ok(())
}
