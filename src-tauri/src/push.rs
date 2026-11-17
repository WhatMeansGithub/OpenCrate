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
use krate_core::model::SourceKind;
use krate_core::sync::LibraryRef;
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

use crate::state::*;

pub(crate) const PUSH: &str = "push_to_libraries";
/// Setting: also pass on deleted playlists and folders (mirror).
pub(crate) const MIRROR: &str = "push_mirror_deletes";
const PLAYLIST: &str = "playlist";

/// What a push did, for the message after an edit.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Pushed {
    /// Libraries the changes were written into.
    pub saved_in: Vec<String>,
    /// Libraries that will get them when their app is closed.
    pub waiting: Vec<String>,
    /// Libraries where writing failed (the change stays queued), with why.
    pub failed: Vec<String>,
}

fn name_of(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::RekordboxDb => "Rekordbox",
        _ => "Engine DJ",
    }
}

fn is_open(kind: SourceKind) -> bool {
    match kind {
        SourceKind::RekordboxDb => rbox_running(),
        _ => convert::engine_dj::is_engine_running(),
    }
}

/// The libraries that get OpenCrate's changes: Rekordbox's and Engine DJ's on
/// this computer that were taken over, unless the setting is off.
fn targets(app: &AppHandle) -> Vec<Source> {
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
fn paths_of(rows: &[PlaylistRow]) -> HashSet<String> {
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

/// Write what waits in the outbox into the libraries whose app is closed.
pub fn flush(app: &AppHandle) -> Pushed {
    let mut pushed = Pushed::default();
    let Ok(root) = backups_root(app) else {
        return pushed;
    };
    for t in targets(app) {
        let name = name_of(t.kind).to_string();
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
                    pushed.saved_in.push(name);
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
