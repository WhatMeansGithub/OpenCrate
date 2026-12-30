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
use krate_core::library::outbox::{ReadBack, read_back};
use krate_core::library::{PlaylistRow, Source};
use krate_core::model::{ParsedLibrary, SourceKind};
use serde::Serialize;
use serde::de::DeserializeOwned;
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
    /// Libraries the changes didn't reach, with why. What was queued stays
    /// queued and is tried again.
    pub failed: Vec<String>,
    /// Parts of a change a library couldn't take, as full sentences.
    pub notes: Vec<String>,
}

impl Pushed {
    /// A change didn't reach `name`: log it and tell the user.
    fn fail(&mut self, name: &str, why: impl std::fmt::Display) {
        log::warn!("OpenCrate's changes didn't reach {name}: {why}");
        add_once(&mut self.failed, format!("{name} ({why})"));
    }

    fn note(&mut self, text: String) {
        log::info!("{text}");
        add_once(&mut self.notes, text);
    }
}

/// A library can have several kinds of changes; its name is shown once.
fn add_once(list: &mut Vec<String>, text: String) {
    if !list.contains(&text) {
        list.push(text);
    }
}

/// Stands for the libraries when it isn't known which ones there are.
const ALL: &str = "Rekordbox and Engine DJ";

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
/// this computer that were taken over, unless the setting is off. Not being
/// able to tell is an error, never "none": the change would be lost.
pub(crate) fn try_targets(app: &AppHandle) -> CmdResult<Vec<Source>> {
    let state = app.state::<AppState>();
    let mut lib = locked(&state)?;
    if lib.setting(PUSH)?.as_deref() == Some("0") {
        return Ok(Vec::new());
    }
    Ok(lib.taken_over_libraries()?)
}

/// Like [`try_targets`], for callers that only look: an error is logged.
pub(crate) fn targets(app: &AppHandle) -> Vec<Source> {
    try_targets(app).unwrap_or_else(|e| {
        log::warn!(
            "couldn't tell which libraries get OpenCrate's changes: {}",
            e.0
        );
        Vec::new()
    })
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
    if edits.is_empty() {
        return Pushed::default();
    }
    let mut unqueued = Pushed::default();
    let targets = match try_targets(app) {
        Ok(t) => t,
        Err(e) => {
            unqueued.fail(ALL, e.0);
            return unqueued;
        }
    };
    if targets.is_empty() {
        return Pushed::default();
    }
    for t in &targets {
        if let Err(e) = enqueue(app, t, PLAYLIST, edits) {
            unqueued.fail(name_of(t.kind), e.0);
        }
    }
    let mut pushed = flush(app);
    for f in unqueued.failed {
        add_once(&mut pushed.failed, f);
    }
    pushed
}

/// Put changes of kind `what` in the outbox for `t`.
pub(crate) fn enqueue<T: Serialize>(
    app: &AppHandle,
    t: &Source,
    what: &str,
    changes: &[T],
) -> CmdResult<()> {
    let payload = serde_json::to_string(changes)
        .map_err(|e| CommandError(format!("couldn't store the change: {e}")))?;
    let state = app.state::<AppState>();
    locked(&state)?.outbox_push(t.kind.as_str(), &t.path, what, &payload)?;
    Ok(())
}

/// The waiting changes of kind `what` that can be written into `t` now.
/// `None`: nothing to write. If that's because the app is open or the changes
/// can't be read, `pushed` says so and they stay in the outbox.
fn ready<T: DeserializeOwned>(
    app: &AppHandle,
    t: &Source,
    what: &str,
    pushed: &mut Pushed,
) -> Option<ReadBack<T>> {
    let name = name_of(t.kind);
    let state = app.state::<AppState>();
    let waiting =
        locked(&state).and_then(|lib| Ok(lib.outbox_waiting(t.kind.as_str(), &t.path, what)?));
    let waiting = match waiting {
        Ok(w) => w,
        Err(e) => {
            pushed.fail(name, e.0);
            return None;
        }
    };
    if waiting.is_empty() {
        return None;
    }
    if is_open(t.kind) {
        add_once(&mut pushed.waiting, name.to_string());
        return None;
    }
    let read: ReadBack<T> = read_back(&waiting);
    if !read.unreadable.is_empty() {
        let why = format!(
            "{} waiting {what} change(s) can't be read",
            read.unreadable.len()
        );
        keep(app, &read.unreadable, &why);
        pushed.fail(name, why);
    }
    (!read.ids.is_empty()).then_some(read)
}

/// These changes were written into `name`: take them out of the outbox.
fn done(app: &AppHandle, ids: &[i64], name: &str) {
    let state = app.state::<AppState>();
    if let Err(e) = locked(&state).and_then(|mut lib| Ok(lib.outbox_done(ids)?)) {
        log::warn!(
            "changes written into {name} are still marked as waiting: {}",
            e.0
        );
    }
}

/// These changes weren't written: they stay in the outbox, with the reason.
fn keep(app: &AppHandle, ids: &[i64], why: &str) {
    let state = app.state::<AppState>();
    if let Err(e) = locked(&state).and_then(|mut lib| Ok(lib.outbox_failed(ids, why)?)) {
        log::warn!("couldn't note why changes are waiting ({why}): {}", e.0);
    }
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
pub fn queue_songs(app: &AppHandle, locations: &[String]) -> CmdResult<()> {
    if locations.is_empty() {
        return Ok(());
    }
    for t in &try_targets(app)? {
        enqueue(app, t, SONGS, locations)?;
    }
    Ok(())
}

/// Add the waiting songs to `t` (if its app is closed). `false`: writing them
/// failed, so changes that may be about them have to wait too.
fn flush_songs(app: &AppHandle, t: &Source, root: &Path, pushed: &mut Pushed) -> bool {
    let name = name_of(t.kind);
    let Some(waiting) = ready::<String>(app, t, SONGS, pushed) else {
        return true;
    };
    let locations: HashSet<String> = waiting.items.into_iter().collect();
    let own = {
        let state = app.state::<AppState>();
        locked(&state).and_then(|mut lib| Ok(lib.own_export_library()?))
    };
    let result = own.and_then(|mut own| {
        // Only these songs, and no playlists: nothing else is touched.
        own.tracks.retain(|(_, s)| locations.contains(&s.location));
        own.playlists.clear();
        Ok(write_songs(t, &own, root)?)
    });
    match result {
        Ok(added) => {
            done(app, &waiting.ids, name);
            if added > 0 {
                log::info!("{added} song(s) added to OpenCrate written into {name}");
                add_once(&mut pushed.saved_in, name.to_string());
            }
            true
        }
        Err(e) => {
            keep(app, &waiting.ids, &format!("{name}: {}", e.0));
            pushed.fail(name, e.0);
            false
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
    queue(app, kind, RATINGS, ratings)
}

/// Keep track info changes for a library whose app is open.
pub fn queue_tags(
    app: &AppHandle,
    kind: SourceKind,
    updates: &[convert::engine_dj::MetadataUpdate],
) -> bool {
    queue(app, kind, TAGS, updates)
}

fn queue<T: Serialize>(app: &AppHandle, kind: SourceKind, what: &str, changes: &[T]) -> bool {
    let Some(t) = target_of(app, kind) else {
        return false;
    };
    match enqueue(app, &t, what, changes) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("couldn't queue {what} for {}: {}", name_of(kind), e.0);
            false
        }
    }
}

/// Write the waiting ratings and track info changes of `t` (its app is closed).
fn flush_other(app: &AppHandle, t: &Source, root: &Path, pushed: &mut Pushed) {
    if let Some(waiting) = ready::<(String, u8)>(app, t, RATINGS, pushed) {
        // Later ratings of a song win.
        let mut latest: Vec<(String, u8)> = Vec::new();
        for (l, r) in waiting.items {
            latest.retain(|(x, _)| *x != l);
            latest.push((l, r));
        }
        let result = write_ratings(t, &latest, root);
        finish_other(app, t, RATINGS, &waiting.ids, result, pushed);
    }
    if let Some(waiting) = ready::<convert::engine_dj::MetadataUpdate>(app, t, TAGS, pushed) {
        let result = write_tags(t, &waiting.items, root);
        finish_other(app, t, TAGS, &waiting.ids, result, pushed);
    }
}

fn finish_other(
    app: &AppHandle,
    t: &Source,
    what: &str,
    ids: &[i64],
    result: krate_core::Result<()>,
    pushed: &mut Pushed,
) {
    let name = name_of(t.kind);
    match result {
        Ok(()) => {
            done(app, ids, name);
            log::info!("{what} from OpenCrate written into {name}");
            add_once(&mut pushed.saved_in, name.to_string());
        }
        Err(e) => {
            keep(app, ids, &format!("{name}: {e}"));
            pushed.fail(name, e);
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
/// Whatever isn't written stays in the outbox, and `Pushed` says why.
pub fn flush(app: &AppHandle) -> Pushed {
    let mut pushed = Pushed::default();
    let ready_to_go = try_targets(app).and_then(|t| Ok((t, backups_root(app)?)));
    let (targets, root) = match ready_to_go {
        Ok(r) => r,
        Err(e) => {
            pushed.fail(ALL, e.0);
            return pushed;
        }
    };
    // First take in what was changed over there (so a write below never
    // works from an older picture), then write what waits.
    for t in &targets {
        if crate::pull::enabled(app) && !is_open(t.kind) && crate::pull::pull_target(app, t) {
            add_once(&mut pushed.pulled, name_of(t.kind).to_string());
        }
    }
    for t in &targets {
        // Songs first: ratings and playlists may be about them.
        if flush_songs(app, t, &root, &mut pushed) {
            flush_other(app, t, &root, &mut pushed);
            flush_playlists(app, t, &root, &mut pushed);
        }
    }
    pushed
}

/// Write the waiting playlist changes of `t` (its app is closed).
fn flush_playlists(app: &AppHandle, t: &Source, root: &Path, pushed: &mut Pushed) {
    let name = name_of(t.kind);
    let Some(waiting) = ready::<PathEdit>(app, t, PLAYLIST, pushed) else {
        return;
    };
    let mirror = {
        let state = app.state::<AppState>();
        locked(&state).and_then(|l| Ok(l.setting(MIRROR)?.as_deref() == Some("1")))
    };
    // Fitted to the library as it really is now.
    let result = mirror.and_then(|mirror| {
        let now = crate::pull::snapshot_of(t)?;
        let existing: HashSet<String> = now.keys().cloned().collect();
        let fitted = playlist_push::fit_with(&waiting.items, &existing, mirror);
        let missing = if fitted.edits.is_empty() {
            Vec::new()
        } else {
            write(t, &fitted.edits, root)?
        };
        Ok((fitted, missing))
    });
    let (fitted, missing) = match result {
        Ok(r) => r,
        Err(e) => {
            keep(app, &waiting.ids, &format!("{name}: {}", e.0));
            pushed.fail(name, e.0);
            return;
        }
    };
    done(app, &waiting.ids, name);
    if fitted.deletes_kept > 0 {
        log::info!(
            "{} playlist deletion(s) in OpenCrate were not passed on to {name}",
            fitted.deletes_kept
        );
    }
    if fitted.dropped > 0 {
        pushed.note(format!(
            "{} playlist change(s) left out of {name}: it has no such playlist, or already has one with that name",
            fitted.dropped
        ));
    }
    if !missing.is_empty() {
        pushed.note(format!(
            "{} song(s) left out of {name}'s playlist: they aren't in {name} yet (Sync → From OpenCrate adds them)",
            missing.len()
        ));
    }
    if !fitted.edits.is_empty() {
        log::info!(
            "{} playlist change(s) from OpenCrate written into {name}",
            fitted.edits.len()
        );
        add_once(&mut pushed.saved_in, name.to_string());
        crate::pull::record_baseline(app, t);
    }
}

/// Back the library up, then write the edits. Returns the songs that were
/// left out because the library doesn't have them.
fn write(t: &Source, edits: &[PathEdit], root: &Path) -> krate_core::Result<Vec<String>> {
    let target = target_for(t);
    let proof = backup::create(
        &target,
        root,
        "before passing on OpenCrate's playlist changes",
    )?;
    let path = Path::new(&t.path);
    let mut missing = if t.kind == SourceKind::RekordboxDb {
        convert::rekordbox_playlists::apply_path_edits(path, edits, &proof, root)?.not_in_collection
    } else {
        convert::engine_dj::apply_path_edits(path, edits, &proof, root)?
    };
    missing.sort();
    missing.dedup();
    let _ = backup::prune(&target, root, BACKUPS_TO_KEEP);
    Ok(missing)
}
