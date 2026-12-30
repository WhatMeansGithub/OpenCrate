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

use crate::push::{
    MIRROR, PLAYLIST_KIND, PULL, enqueue, is_open, name_of, paths_of, targets, try_targets,
};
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
    // Who follows OpenCrate, asked before anything changes: if that can't be
    // told, the change is taken next time instead of stopping halfway.
    let others = match try_targets(app) {
        Ok(t) => t,
        Err(e) => {
            log::warn!("{name}'s playlist changes wait: {}", e.0);
            return false;
        }
    };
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
    // The other libraries follow OpenCrate: queue it for them.
    let mut queued = true;
    for other in others {
        if other.kind == t.kind && other.path == t.path {
            continue;
        }
        if let Err(e) = enqueue(app, &other, PLAYLIST_KIND, &applied) {
            log::warn!(
                "couldn't queue {name}'s playlist changes for {}: {}",
                name_of(other.kind),
                e.0
            );
            queued = false;
        }
    }
    // Only now in step: otherwise the same changes are found again next time.
    if queued {
        store(app, t, &current);
    }
    true
}

/// Taking changes back is on unless switched off (Settings → Sync).
pub fn enabled(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    locked(&state)
        .ok()
        .and_then(|l| l.setting(PULL).ok().flatten())
        .as_deref()
        != Some("0")
}

/// What a data pull did.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DataPulled {
    /// Libraries that had changes taken into OpenCrate.
    pub libraries: Vec<String>,
    /// How many songs' data (ratings, track info, cues, grids) or new songs came in.
    pub changes: usize,
}

/// A cheap stamp of a library's database files: if it is the same as last
/// time, nothing in the library changed and it isn't read again.
fn fingerprint(t: &Source) -> String {
    use std::path::Path;
    let stamp = |p: &Path| {
        std::fs::metadata(p)
            .ok()
            .map(|m| {
                let secs = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis());
                format!("{}-{secs}", m.len())
            })
            .unwrap_or_default()
    };
    let base = Path::new(&t.path);
    let files: Vec<std::path::PathBuf> = if t.kind == SourceKind::RekordboxDb {
        vec![base.to_path_buf(), base.with_extension("db-wal")]
    } else {
        let db = base.join("Database2").join("m.db");
        vec![db.clone(), db.with_extension("db-wal")]
    };
    files.iter().map(|f| stamp(f)).collect::<Vec<_>>().join("|")
}

fn parse_of(t: &Source) -> krate_core::Result<krate_core::model::ParsedLibrary> {
    use std::path::Path;
    if t.kind == SourceKind::RekordboxDb {
        krate_core::parsers::rekordbox_db::parse(
            &krate_core::parsers::rekordbox_db::Location::from_db_path(Path::new(&t.path)),
        )
    } else {
        krate_core::parsers::engine_dj::parse(Path::new(&t.path))
    }
}

/// Songs OpenCrate has changes waiting for (the outbox and edits waiting for
/// an app): OpenCrate's change goes out first and wins, so these aren't
/// taken from the libraries.
fn waiting_keys(app: &AppHandle) -> std::collections::HashSet<String> {
    use krate_core::sync::identity::path_key;
    let state = app.state::<AppState>();
    let mut keys = std::collections::HashSet::new();
    if let Ok(pending) = crate::features::library::pending_edits(&state) {
        keys.extend(pending.values().flatten().map(|l| path_key(l)));
    }
    // (`targets` takes the library lock itself: ask before holding it.)
    let all = targets(app);
    if let Ok(lib) = locked(&state) {
        for t in all {
            for what in ["ratings", "tags"] {
                for w in lib
                    .outbox_waiting(t.kind.as_str(), &t.path, what)
                    .unwrap_or_default()
                {
                    if what == "ratings" {
                        for (l, _) in serde_json::from_str::<Vec<(String, u8)>>(&w.payload)
                            .unwrap_or_default()
                        {
                            keys.insert(path_key(&l));
                        }
                    } else {
                        for u in serde_json::from_str::<
                            Vec<krate_core::convert::engine_dj::MetadataUpdate>,
                        >(&w.payload)
                        .unwrap_or_default()
                        {
                            keys.insert(path_key(&u.location));
                        }
                    }
                }
            }
        }
    }
    keys
}

/// Take the changes made to songs in the libraries (ratings, track info,
/// cues, loops, grids, new songs) into OpenCrate, and on to the other
/// library. Only for libraries whose app is closed and whose files changed.
pub fn pull_data(app: &AppHandle) -> DataPulled {
    use krate_core::sync::{LibraryRef, pull_data as data};
    let mut report = DataPulled::default();
    if !enabled(app) {
        return report;
    }
    let all = targets(app);
    let mut wrote = false;
    for t in &all {
        if is_open(t.kind) {
            continue;
        }
        let stamp = fingerprint(t);
        let seen_key = format!("pull_seen:{}:{}", t.kind.as_str(), t.path);
        let state = app.state::<AppState>();
        if locked(&state)
            .ok()
            .and_then(|l| l.setting(&seen_key).ok().flatten())
            .as_deref()
            == Some(stamp.as_str())
        {
            continue;
        }
        let parsed = match parse_of(t) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("couldn't read {}: {e}", name_of(t.kind));
                continue;
            }
        };
        let reference = LibraryRef {
            kind: t.kind.as_str().to_string(),
            path: t.path.clone(),
        };
        let skip = waiting_keys(app);
        let started_key = format!("pull_started:{}:{}", t.kind.as_str(), t.path);
        let changes = {
            let Ok(mut lib) = locked(&state) else {
                continue;
            };
            // Baselines from older syncs may be months old: the first look
            // starts afresh, so only changes made after it come back.
            if lib.setting(&started_key).ok().flatten().is_none() {
                let _ = data::record(&mut lib, &reference, &parsed);
                let _ = lib.set_setting(&started_key, "1");
                let _ = lib.set_setting(&seen_key, &stamp);
                continue;
            }
            match data::detect(
                &mut lib,
                &reference,
                &parsed,
                t.kind == SourceKind::EngineDj,
                &skip,
            ) {
                Ok(Some(c)) => c,
                Ok(None) => {
                    // First look: only remember how it is now.
                    let _ = data::record(&mut lib, &reference, &parsed);
                    let _ = lib.set_setting(&seen_key, &stamp);
                    continue;
                }
                Err(e) => {
                    log::warn!("couldn't compare {} with OpenCrate: {e}", name_of(t.kind));
                    continue;
                }
            }
        };
        if !changes.is_empty() {
            let applied = apply_to_own(app, &changes);
            if let Err(e) = applied {
                log::warn!(
                    "couldn't take {}'s song changes into OpenCrate: {e}",
                    name_of(t.kind)
                );
                continue;
            }
            log::info!(
                "{} song change(s) made in {} taken into OpenCrate",
                changes.count(),
                name_of(t.kind)
            );
            report.libraries.push(name_of(t.kind).to_string());
            report.changes += changes.count();
            // The other libraries follow OpenCrate.
            for other in all
                .iter()
                .filter(|o| !(o.kind == t.kind && o.path == t.path))
            {
                if !changes.ratings.is_empty() {
                    crate::push::queue_ratings(app, other.kind, &changes.ratings);
                }
                if !changes.tags.is_empty() {
                    crate::push::queue_tags(app, other.kind, &changes.tags);
                }
            }
            if !changes.edits.is_empty() {
                let locations: Vec<String> = changes.edits.iter().map(|(l, _)| l.clone()).collect();
                let ids = locked(&state)
                    .ok()
                    .and_then(|l| l.own_track_ids(&locations).ok())
                    .unwrap_or_default();
                if !ids.is_empty()
                    && let Err(e) = crate::features::library::save_track_edits_now(app, ids)
                {
                    log::warn!("couldn't pass cue and grid changes on: {}", e.0);
                }
            }
            wrote = true;
        }
        if let Ok(mut lib) = locked(&state) {
            let _ = data::record(&mut lib, &reference, &parsed);
            let _ = lib.set_setting(&seen_key, &stamp);
        }
    }
    if wrote {
        // Write what the other libraries now wait for, then remember them
        // as they are (our own writes aren't their changes).
        crate::push::flush(app);
        for t in &all {
            if is_open(t.kind) {
                continue;
            }
            if let Ok(parsed) = parse_of(t) {
                let reference = LibraryRef {
                    kind: t.kind.as_str().to_string(),
                    path: t.path.clone(),
                };
                let state = app.state::<AppState>();
                if let Ok(mut lib) = locked(&state) {
                    let _ = data::record(&mut lib, &reference, &parsed);
                    let _ = lib.set_setting(
                        &format!("pull_seen:{}:{}", t.kind.as_str(), t.path),
                        &fingerprint(t),
                    );
                }
            }
        }
    }
    report
}

/// Write the changes into OpenCrate's own library.
fn apply_to_own(
    app: &AppHandle,
    c: &krate_core::sync::pull_data::Changes,
) -> krate_core::Result<()> {
    let state = app.state::<AppState>();
    let mut lib =
        locked(&state).map_err(|_| krate_core::Error::Unsupported("the library is busy".into()))?;
    let own = lib.own_source()?.id;
    if !c.ratings.is_empty() {
        lib.set_ratings(&[own], &c.ratings)?;
    }
    for u in &c.tags {
        lib.own_set_info(&u.location, &u.fields)?;
    }
    for (location, edits) in &c.edits {
        lib.save_track_edits(location, edits)?;
    }
    if !c.new_tracks.is_empty() {
        lib.own_add(&c.new_tracks, None)?;
    }
    Ok(())
}
