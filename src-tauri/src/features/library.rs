//! Library feature: importing DJ libraries, browsing tracks and playlists.

use std::path::{Path, PathBuf};

use krate_core::apps::FoundLibrary;
use krate_core::convert;
use krate_core::library::{ImportSummary, PlaylistRow, Source, TrackPage, TrackQuery};
use krate_core::model::SourceKind;
use krate_core::parsers::{self, engine_dj, rekordbox_db, rekordbox_xml, traktor_nml};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::*;

/// Import (or re-import) a Rekordbox XML export. The file is only read.
///
/// `async` + `spawn_blocking` keeps parsing off the main thread so the UI
/// stays responsive. The closure is `move`, so it takes ownership of
/// `path` and `app` - it may outlive this function's stack frame.
#[tauri::command]
pub async fn import_rekordbox_xml(app: AppHandle, path: String) -> CmdResult<ImportSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = PathBuf::from(&path);
        let parsed = rekordbox_xml::parse_file(&file)?;
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        let state = app.state::<AppState>();
        let mut lib = locked(&state)?;
        Ok(lib.import(SourceKind::RekordboxXml, &path, &name, &parsed, None)?)
    })
    .await
    .map_err(|e| CommandError(format!("import task failed: {e}")))?
}

/// Import (or re-import) a Traktor `collection.nml`. The file is only read.
#[tauri::command]
pub async fn import_traktor_nml(app: AppHandle, path: String) -> CmdResult<ImportSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = PathBuf::from(&path);
        // Taken before reading, so a change made meanwhile is picked up later.
        let fingerprint = parsers::fingerprint(SourceKind::TraktorNml, &file);
        let parsed = traktor_nml::parse_file(&file)?;
        let name = format!(
            "Traktor ({})",
            file.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone())
        );
        let state = app.state::<AppState>();
        let mut lib = locked(&state)?;
        Ok(lib.import(
            SourceKind::TraktorNml,
            &path,
            &name,
            &parsed,
            fingerprint.as_deref(),
        )?)
    })
    .await
    .map_err(|e| CommandError(format!("import task failed: {e}")))?
}

/// What adding music to OpenCrate's own library did.
#[derive(Debug, Default, Serialize)]
pub struct MusicAdded {
    pub added: usize,
    pub already_there: usize,
    /// Playlists made from picked folders.
    pub playlists: Vec<String>,
    /// Songs converted to the default format on the way in (setting).
    pub converted: usize,
    /// New songs the automatic conversion left as they were (already in
    /// that format, or it would lower the quality).
    pub convert_skipped: usize,
    /// Why the automatic conversion couldn't run, if it couldn't.
    pub convert_error: Option<String>,
    /// Where the songs went besides OpenCrate (Rekordbox, Engine DJ).
    pub pushed: crate::push::Pushed,
}

/// Add the picked files and folders to OpenCrate's own library (read-only on
/// the files; only OpenCrate's database changes). With
/// `folders_as_playlists`, each picked folder also becomes a playlist.
#[tauri::command]
pub async fn add_music(
    app: AppHandle,
    paths: Vec<String>,
    folders_as_playlists: bool,
    into_playlist: Option<String>,
) -> CmdResult<MusicAdded> {
    use krate_core::audio::import;
    use krate_core::convert::PathEdit;
    blocking(move || {
        let picked: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let mut out = MusicAdded::default();
        let mut new_ids: Vec<i64> = Vec::new();
        // What was added where, to pass on once the files are final.
        let mut groups: Vec<(Option<String>, Vec<String>)> = Vec::new();
        // Into an existing playlist: no new playlists from folders.
        let as_playlists = folders_as_playlists && into_playlist.is_none();
        for group in import::groups(&picked, as_playlists) {
            // Read the files without holding the library lock.
            let tracks: Vec<_> = group.files.iter().map(|f| import::read_track(f)).collect();
            let state = app.state::<AppState>();
            let mut lib = locked(&state)?;
            let added = lib.own_add(&tracks, group.playlist.as_deref())?;
            if let Some(path) = &into_playlist {
                lib.own_apply_path_edits(&[PathEdit::AddTracks {
                    path: path.clone(),
                    locations: tracks.iter().map(|t| t.location.clone()).collect(),
                }])?;
            }
            out.added += added.added;
            out.already_there += added.already_there;
            new_ids.extend(added.new_ids);
            drop(lib);
            let playlist = into_playlist.clone().or_else(|| group.playlist.clone());
            groups.push((playlist, tracks.into_iter().map(|t| t.location).collect()));
            out.playlists.extend(group.playlist);
        }
        let before = locations_of(&app, &new_ids);
        if !new_ids.is_empty() {
            auto_convert(&app, &new_ids, &mut out);
        }
        out.pushed = pass_on_added(&app, groups, &before, &new_ids, into_playlist.is_some());
        // Whoever analyses new tracks listens for this.
        let _ = app.emit("library-music-added", ());
        Ok(out)
    })
    .await
}

/// Where the songs `ids` of OpenCrate's library are, by id.
fn locations_of(app: &AppHandle, ids: &[i64]) -> std::collections::HashMap<i64, String> {
    locked(&app.state::<AppState>())
        .and_then(|l| Ok(l.track_infos(ids)?))
        .unwrap_or_default()
        .into_iter()
        .map(|t| (t.id, t.location))
        .collect()
}

/// Pass added songs, and the playlists they went into, on to Rekordbox and
/// Engine DJ. `before` is where the new songs were before any conversion.
fn pass_on_added(
    app: &AppHandle,
    groups: Vec<(Option<String>, Vec<String>)>,
    before: &std::collections::HashMap<i64, String>,
    new_ids: &[i64],
    into_existing: bool,
) -> crate::push::Pushed {
    let after = locations_of(app, new_ids);
    let converted: std::collections::HashMap<&String, &String> = before
        .iter()
        .filter_map(|(id, old)| after.get(id).map(|new| (old, new)))
        .collect();
    let (songs, edits) = added_changes(groups, &converted, into_existing);
    let queued = crate::push::queue_songs(app, &songs);
    let mut pushed = if edits.is_empty() {
        crate::push::flush(app)
    } else {
        crate::push::playlist_edits(app, &edits)
    };
    if let Err(e) = queued {
        log::warn!(
            "couldn't queue new songs for Rekordbox and Engine DJ: {}",
            e.0
        );
        pushed
            .failed
            .push(format!("Rekordbox and Engine DJ ({})", e.0));
    }
    pushed
}

/// What the other libraries need to follow added songs: the songs, and the
/// edits that put them into their playlists. `converted` is where a converted
/// song's file is now, by where it was.
fn added_changes(
    groups: Vec<(Option<String>, Vec<String>)>,
    converted: &std::collections::HashMap<&String, &String>,
    into_existing: bool,
) -> (Vec<String>, Vec<krate_core::convert::PathEdit>) {
    use krate_core::convert::PathEdit;
    let mut songs = Vec::new();
    let mut edits = Vec::new();
    for (playlist, locations) in groups {
        let locations: Vec<String> = locations
            .into_iter()
            .map(|l| converted.get(&l).map_or(l.clone(), |new| (*new).clone()))
            .collect();
        songs.extend(locations.iter().cloned());
        if let Some(path) = playlist {
            if !into_existing {
                edits.push(PathEdit::Create {
                    path: path.clone(),
                    folder: false,
                    after: None,
                });
            }
            edits.push(PathEdit::AddTracks { path, locations });
        }
    }
    (songs, edits)
}

/// If the setting is on, convert the newly added songs to the default
/// format and switch the library to them, before analysis sees them. Never
/// fails the add: a problem is reported in `out`.
fn auto_convert(app: &AppHandle, new_ids: &[i64], out: &mut MusicAdded) {
    use crate::features::convert::{auto_convert_enabled, convert_blocking, default_extension};
    if !auto_convert_enabled(app) {
        return;
    }
    let ext = default_extension(app);
    let infos = match locked(&app.state::<AppState>()).and_then(|l| Ok(l.track_infos(new_ids)?)) {
        Ok(i) => i,
        Err(e) => {
            out.convert_error = Some(e.0);
            return;
        }
    };
    // A song whose converted twin is already beside it was converted before.
    let todo: Vec<i64> = infos
        .iter()
        .filter(|t| !PathBuf::from(&t.location).with_extension(&ext).exists())
        .map(|t| t.id)
        .collect();
    out.convert_skipped = new_ids.len() - todo.len();
    if todo.is_empty() {
        return;
    }
    match convert_blocking(app, todo, None, None, "convert-auto-progress") {
        Ok(r) => {
            out.converted = r.rows.iter().filter(|x| x.ok).count();
            out.convert_skipped += r.rows.len() - out.converted;
        }
        Err(e) => out.convert_error = Some(e.0),
    }
}

/// Remove tracks from OpenCrate's own library (and its playlists). Only the
/// list changes; the audio files are never touched. Returns how many went.
#[tauri::command]
pub fn remove_own_tracks(app: AppHandle, track_ids: Vec<i64>) -> CmdResult<usize> {
    locked(&app.state::<AppState>())?
        .own_remove_tracks(&track_ids)
        .map_err(Into::into)
}

/// DJ libraries found in their default locations on this computer.
#[derive(Debug, Serialize)]
pub struct DetectedLibraries {
    pub rekordbox_db: Option<String>,
    pub engine_dj: Option<String>,
    pub traktor_nml: Option<String>,
    /// Where the file dialog for a Traktor collection opens.
    pub traktor_folder: Option<String>,
}

#[tauri::command]
pub fn detect_libraries() -> DetectedLibraries {
    DetectedLibraries {
        rekordbox_db: rekordbox_db::detect().map(|l| l.db_path.to_string_lossy().into_owned()),
        engine_dj: engine_dj::detect().map(|p| p.to_string_lossy().into_owned()),
        traktor_nml: traktor_nml::detect().map(|p| p.to_string_lossy().into_owned()),
        traktor_folder: traktor_nml::default_folder().map(|p| p.to_string_lossy().into_owned()),
    }
}

/// Sticks are shown as they are; they change only by exporting to them.
const STICK_READ_ONLY: &str = "Sticks are read-only in OpenCrate: change the library on this computer, then export to the stick";

/// Where the libraries the user chose not to add are remembered (JSON).
const IGNORED_LIBRARIES: &str = "ignored_libraries";

fn ignored(state: &AppState) -> CmdResult<Vec<FoundLibrary>> {
    let json = locked(state)?.setting(IGNORED_LIBRARIES)?;
    // A damaged entry just means nothing is ignored.
    Ok(json
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

fn save_ignored(state: &AppState, list: &[FoundLibrary]) -> CmdResult<()> {
    let json = serde_json::to_string(list).map_err(|e| CommandError(e.to_string()))?;
    Ok(locked(state)?.set_setting(IGNORED_LIBRARIES, &json)?)
}

/// DJ libraries on this computer that aren't in OpenCrate yet and that the
/// user hasn't chosen to ignore. Only checks that the files exist.
#[tauri::command]
pub async fn found_libraries(app: AppHandle) -> CmdResult<Vec<FoundLibrary>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let mut skip: Vec<String> = locked(&state)?
            .sources()?
            .into_iter()
            .map(|s| s.path)
            .collect();
        skip.extend(ignored(&state)?.into_iter().map(|l| l.path));
        Ok(krate_core::apps::found_libraries(&skip))
    })
    .await
}

/// Libraries the user chose not to be asked about again.
#[tauri::command]
pub fn ignored_libraries(state: State<'_, AppState>) -> CmdResult<Vec<FoundLibrary>> {
    ignored(&state)
}

/// Don't offer these libraries at startup any more.
#[tauri::command]
pub fn ignore_libraries(state: State<'_, AppState>, libraries: Vec<FoundLibrary>) -> CmdResult<()> {
    let mut list = ignored(&state)?;
    for l in libraries {
        if !list
            .iter()
            .any(|i| krate_core::apps::same_path(&i.path, &l.path))
        {
            list.push(l);
        }
    }
    save_ignored(&state, &list)
}

/// Offer this library again (at the next startup).
#[tauri::command]
pub fn unignore_library(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    let mut list = ignored(&state)?;
    list.retain(|l| !krate_core::apps::same_path(&l.path, &path));
    save_ignored(&state, &list)
}

/// Import (or re-import) an Engine Library folder; `path` defaults to the
/// detected one. The database is opened read-only.
#[tauri::command]
pub async fn import_engine_dj(app: AppHandle, path: Option<String>) -> CmdResult<ImportSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = match path {
            Some(p) => PathBuf::from(p),
            None => engine_dj::detect().ok_or_else(|| {
                CommandError("No Engine DJ library found on this computer".into())
            })?,
        };
        // Fingerprint before parsing: if Engine writes in between, the next
        // refresh sees a change and re-imports.
        let fingerprint = parsers::fingerprint(SourceKind::EngineDj, &dir);
        let parsed = engine_dj::parse(&dir)?;
        let path = dir.to_string_lossy().into_owned();
        let state = app.state::<AppState>();
        let mut lib = locked(&state)?;
        Ok(lib.import(
            SourceKind::EngineDj,
            &path,
            "Engine DJ",
            &parsed,
            fingerprint.as_deref(),
        )?)
    })
    .await
    .map_err(|e| CommandError(format!("import task failed: {e}")))?
}

/// Import (or re-import) Rekordbox's `master.db`. `path` defaults to the
/// detected library. Reads a temporary snapshot; the original is only
/// copied, never opened.
#[tauri::command]
pub async fn import_rekordbox_db(app: AppHandle, path: Option<String>) -> CmdResult<ImportSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let location = match path {
            Some(p) => rekordbox_db::Location::from_db_path(&PathBuf::from(p)),
            None => rekordbox_db::detect().ok_or_else(|| {
                CommandError("No Rekordbox library found on this computer".into())
            })?,
        };
        let fingerprint = parsers::fingerprint(SourceKind::RekordboxDb, &location.db_path);
        let parsed = rekordbox_db::parse(&location)?;
        let path = location.db_path.to_string_lossy().into_owned();
        let state = app.state::<AppState>();
        let mut lib = locked(&state)?;
        Ok(lib.import(
            SourceKind::RekordboxDb,
            &path,
            "Rekordbox",
            &parsed,
            fingerprint.as_deref(),
        )?)
    })
    .await
    .map_err(|e| CommandError(format!("import task failed: {e}")))?
}

/// Re-import every library (Rekordbox, Engine DJ, Traktor) whose files
/// changed since OpenCrate last imported it. XML imports are left alone.
/// Returns the libraries that were refreshed.
#[tauri::command]
pub async fn refresh_sources(app: AppHandle) -> CmdResult<Vec<ImportSummary>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let sources = locked(&state)?.sources()?;
        let mut refreshed = Vec::new();
        // One unreadable library mustn't leave the others' counts out of date.
        let mut failed = None;
        for source in sources {
            let path = PathBuf::from(&source.path);
            let Some(now) = parsers::fingerprint(source.kind, &path) else {
                continue; // XML, or the library is gone (e.g. drive unplugged)
            };
            if source.fingerprint.as_deref() == Some(now.as_str()) {
                continue;
            }
            // Parse without holding the lock, so browsing stays responsive.
            let parsed = match parsers::parse_source(source.kind, &path) {
                Ok(parsed) => parsed,
                Err(e) => {
                    log::warn!("couldn't read {} again: {e}", source.name);
                    failed.get_or_insert(e);
                    continue;
                }
            };
            let mut lib = locked(&state)?;
            refreshed.push(lib.import(
                source.kind,
                &source.path,
                &source.name,
                &parsed,
                Some(&now),
            )?);
        }
        match failed {
            // Report it only if there's nothing new to show instead.
            Some(e) if refreshed.is_empty() => Err(e.into()),
            _ => Ok(refreshed),
        }
    })
    .await
}

// ---- Cue, loop and grid edits from the player, saved automatically ----
//
// Like ratings: an edit made in the player goes into the library the track
// was read from (and the others too if that's the primary library), with a
// backup first. A library whose app is open waits; what waits is kept in
// the setting below, and saved when the app closes or OpenCrate starts.

/// Libraries (source id) and files still waiting for their app to close.
const PENDING_EDITS: &str = "pending_edit_saves";

#[derive(Debug, Default, Serialize)]
pub struct EditsSaved {
    /// Libraries the edits went into.
    pub saved_in: Vec<String>,
    /// Apps that are open; their library gets the edits when they close.
    pub waiting_for: Vec<String>,
    /// Files whose edits are in their libraries now: OpenCrate forgot its
    /// own copy (the deck's EDITED tag goes).
    pub settled: Vec<String>,
}

pub(crate) type Pending = std::collections::BTreeMap<i64, std::collections::BTreeSet<String>>;

pub(crate) fn pending_edits(state: &AppState) -> CmdResult<Pending> {
    Ok(locked(state)?
        .setting(PENDING_EDITS)?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

fn set_pending_edits(state: &AppState, pending: &Pending) -> CmdResult<()> {
    let json = serde_json::to_string(pending).map_err(|e| CommandError(e.to_string()))?;
    Ok(locked(state)?.set_setting(PENDING_EDITS, &json)?)
}

/// The library's name, and whether its app is open.
fn app_open(kind: SourceKind) -> Option<(&'static str, bool)> {
    match kind {
        SourceKind::RekordboxDb => Some(("Rekordbox", rbox_running())),
        SourceKind::EngineDj => Some(("Engine DJ", convert::engine_dj::is_engine_running())),
        _ => None,
    }
}

/// Write OpenCrate's edits of `locations` into library `s`, backed up
/// first; nothing (and no backup) if the library has them already. Returns
/// the files that are settled there: written, or the same already (not
/// ones the library doesn't have or Engine DJ hasn't analysed yet).
fn write_edits(app: &AppHandle, s: &Source, locations: &[String]) -> CmdResult<Vec<String>> {
    use krate_core::backup::{self, Target};
    use krate_core::convert::engine_dj::PerformanceEdit;
    let root = backups_root(app)?;
    let wanted: std::collections::BTreeSet<&str> = locations.iter().map(String::as_str).collect();
    let edits: Vec<PerformanceEdit> = locked(&app.state::<AppState>())?
        .all_track_edits()?
        .into_iter()
        .filter(|e| wanted.contains(e.location.as_str()))
        .map(|e| PerformanceEdit {
            location: e.location,
            cues: e.edits.cues,
            loops: e.edits.loops,
            beatgrid: e.edits.beatgrid,
        })
        .collect();
    if edits.is_empty() {
        return Ok(Vec::new());
    }
    let path = PathBuf::from(&s.path);
    let (target, plan) = match s.kind {
        SourceKind::RekordboxDb => (
            Target::RekordboxDb {
                db_path: path.clone(),
            },
            convert::rekordbox_db::plan_cue_edits(&path, &edits)?,
        ),
        SourceKind::EngineDj => (
            Target::EngineDj {
                library_dir: path.clone(),
            },
            convert::engine_dj::plan_edits(&path, &edits)?,
        ),
        _ => return Ok(Vec::new()),
    };
    let unsettled: std::collections::BTreeSet<&String> = plan
        .not_in_library
        .iter()
        .chain(&plan.not_analysed)
        .collect();
    let settled: Vec<String> = edits
        .iter()
        .map(|e| e.location.clone())
        .filter(|l| !unsettled.contains(l))
        .collect();
    if plan.tracks.is_empty() {
        return Ok(settled);
    }
    let selected: Vec<String> = plan.tracks.iter().map(|t| t.location.clone()).collect();
    let proof = backup::create(&target, &root, "before saving player edits")?;
    let done = match s.kind {
        SourceKind::RekordboxDb => {
            convert::rekordbox_db::apply_cue_edits(&path, &edits, &selected, &plan, &proof, &root)?
        }
        _ => convert::engine_dj::apply_edits(&path, &edits, &selected, &plan, &proof, &root)?,
    };
    let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
    log::info!(
        "saved player edits of {} tracks into {}",
        done.tracks.len(),
        path.display()
    );
    Ok(settled)
}

/// Forget OpenCrate's own copy of edits that are in their libraries now
/// (settled in the home library, waiting for no app).
fn forget_settled(
    state: &AppState,
    settled: &[String],
    pending: &Pending,
    out: &mut EditsSaved,
) -> CmdResult<()> {
    let waiting: std::collections::BTreeSet<&String> = pending.values().flatten().collect();
    let mut lib = locked(state)?;
    for l in settled {
        if !waiting.contains(l) && !out.settled.contains(l) {
            lib.save_track_edits(l, &Default::default())?;
            out.settled.push(l.clone());
        }
    }
    Ok(())
}

/// Save the player edits of these tracks into their library (and the
/// others if it's the primary library). Called a moment after an edit.
#[tauri::command]
pub async fn save_track_edits(app: AppHandle, track_ids: Vec<i64>) -> CmdResult<EditsSaved> {
    blocking(move || save_track_edits_now(&app, track_ids)).await
}

/// The work of [`save_track_edits`], for callers already off the main thread.
pub(crate) fn save_track_edits_now(app: &AppHandle, track_ids: Vec<i64>) -> CmdResult<EditsSaved> {
    let state = app.state::<AppState>();
    let (primary, homes) = {
        let lib = locked(&state)?;
        let primary: Option<i64> = lib.primary_library()?;
        let mut homes: Pending = Pending::new();
        for id in track_ids {
            let (source, location) = lib.track_home(id)?;
            homes.entry(source).or_default().insert(location);
        }
        (primary, homes)
    };
    let mut out = EditsSaved::default();
    let mut pending = pending_edits(&state)?;
    let mut settled = Vec::new();
    for (home, files) in homes {
        let locations: Vec<String> = files.into_iter().collect();
        let mut targets = locked(&state)?.sources_with(&locations)?;
        if primary != Some(home) {
            targets.retain(|s| s.id == home);
        }
        for s in targets {
            let Some((name, open)) = app_open(s.kind) else {
                continue;
            };
            if open {
                pending
                    .entry(s.id)
                    .or_default()
                    .extend(locations.iter().cloned());
                out.waiting_for.push(name.to_string());
            } else {
                let done = write_edits(app, &s, &locations)?;
                if s.id == home {
                    settled.extend(done);
                }
                if let Some(p) = pending.get_mut(&s.id) {
                    for l in &locations {
                        p.remove(l);
                    }
                }
                out.saved_in.push(name.to_string());
            }
        }
    }
    pending.retain(|_, p| !p.is_empty());
    set_pending_edits(&state, &pending)?;
    forget_settled(&state, &settled, &pending, &mut out)?;
    out.saved_in.dedup();
    out.waiting_for.dedup();
    Ok(out)
}

/// Save player edits that waited for an app to close (at startup and when
/// Rekordbox or Engine DJ closes). Libraries whose app is still open keep
/// waiting.
#[tauri::command]
pub async fn save_pending_edits(app: AppHandle) -> CmdResult<EditsSaved> {
    blocking(move || {
        let state = app.state::<AppState>();
        let mut pending = pending_edits(&state)?;
        let sources = locked(&state)?.sources()?;
        let mut out = EditsSaved::default();
        let mut settled = Vec::new();
        // Edits from before saving was automatic (Sync → Cue & grid edits):
        // into the primary library (and so the others), else Rekordbox's,
        // else Engine DJ's.
        {
            let lib = locked(&state)?;
            let queued: std::collections::BTreeSet<String> =
                pending.values().flatten().cloned().collect();
            let older: Vec<String> = lib
                .all_track_edits()?
                .into_iter()
                .map(|e| e.location)
                .filter(|l| !queued.contains(l))
                .collect();
            let primary: Option<i64> = lib.primary_library()?;
            let local = |k: SourceKind| sources.iter().find(|s| s.kind == k).map(|s| s.id);
            let home = primary
                .filter(|p| sources.iter().any(|s| s.id == *p))
                .or_else(|| local(SourceKind::RekordboxDb))
                .or_else(|| local(SourceKind::EngineDj));
            if let (Some(home), false) = (home, older.is_empty()) {
                for s in lib.sources_with(&older)? {
                    if s.id == home || primary == Some(home) {
                        pending
                            .entry(s.id)
                            .or_default()
                            .extend(older.iter().cloned());
                    }
                }
            }
        }
        for s in sources {
            let Some(files) = pending.get(&s.id) else {
                continue;
            };
            let Some((name, open)) = app_open(s.kind) else {
                continue;
            };
            if open {
                out.waiting_for.push(name.to_string());
                continue;
            }
            let locations: Vec<String> = files.iter().cloned().collect();
            let done = write_edits(&app, &s, &locations)?;
            if !done.is_empty() {
                out.saved_in.push(name.to_string());
            }
            settled.extend(done);
            pending.remove(&s.id);
        }
        // Libraries removed from OpenCrate meanwhile.
        let ids: std::collections::BTreeSet<i64> =
            locked(&state)?.sources()?.iter().map(|s| s.id).collect();
        pending.retain(|id, _| ids.contains(id));
        set_pending_edits(&state, &pending)?;
        forget_settled(&state, &settled, &pending, &mut out)?;
        Ok(out)
    })
    .await
}

// ---- Devices (USB sticks) ----

/// A connected stick and its libraries in OpenCrate (read-only, kept while it's
/// plugged in).
#[derive(Debug, Serialize)]
pub struct Device {
    pub root: String,
    pub name: String,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    /// OpenCrate's library ids for the stick's Rekordbox export (OneLibrary,
    /// and the older Device Library listed separately, as Rekordbox does)
    /// and Engine DJ library.
    pub rekordbox: Option<i64>,
    pub rekordbox_legacy: Option<i64>,
    pub engine: Option<i64>,
    /// A library on it that couldn't be read.
    pub error: Option<String>,
    /// Its libraries were read again just now (they changed on the stick).
    pub changed: bool,
}

/// The connected sticks, with their Rekordbox and Engine DJ libraries read
/// into OpenCrate when they changed. Libraries of sticks that are gone are
/// dropped from OpenCrate (the stick itself is never touched).
#[tauri::command]
pub async fn devices(app: AppHandle) -> CmdResult<Vec<Device>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let sticks = krate_core::usb::detect();
        let sources = locked(&state)?.sources()?;
        let wanted = |kind: SourceKind, root: &Path| match kind {
            SourceKind::RekordboxUsb | SourceKind::RekordboxUsbLegacy => root.to_path_buf(),
            _ => krate_core::convert::stick::engine_dir(root),
        };
        // Forget libraries of sticks that were unplugged (or lost the export).
        for s in sources.iter().filter(|s| s.kind.is_device()) {
            let present = sticks.iter().any(|st| {
                Path::new(&s.path) == wanted(s.kind, &st.root)
                    && match s.kind {
                        SourceKind::RekordboxUsb => st.onelibrary,
                        SourceKind::RekordboxUsbLegacy => st.legacy,
                        _ => st.engine,
                    }
            });
            if !present {
                log::info!("{} was unplugged: removed from the sidebar", s.path);
                locked(&state)?.remove_source(s.id)?;
            }
        }
        let mut out = Vec::new();
        for st in sticks {
            let mut device = Device {
                root: st.root.to_string_lossy().into_owned(),
                name: st.name.clone(),
                total_bytes: st.total_bytes,
                free_bytes: st.free_bytes,
                rekordbox: None,
                rekordbox_legacy: None,
                engine: None,
                error: None,
                changed: false,
            };
            for (kind, has) in [
                (SourceKind::RekordboxUsb, st.onelibrary),
                (SourceKind::RekordboxUsbLegacy, st.legacy),
                (SourceKind::EngineUsb, st.engine),
            ] {
                if !has {
                    continue;
                }
                let path = wanted(kind, &st.root);
                let path_str = path.to_string_lossy().into_owned();
                let now = parsers::fingerprint(kind, &path);
                let known = sources
                    .iter()
                    .find(|s| s.kind == kind && s.path == path_str);
                let id = match known {
                    Some(s) if s.fingerprint == now => Some(s.id),
                    _ => match parsers::parse_source(kind, &path) {
                        // Read without holding the lock.
                        Ok(parsed) => {
                            device.changed = true;
                            Some(
                                locked(&state)?
                                    .import(kind, &path_str, &st.name, &parsed, now.as_deref())?
                                    .source
                                    .id,
                            )
                        }
                        Err(e) => {
                            device.error = Some(format!("{}: {e}", st.name));
                            known.map(|s| s.id)
                        }
                    },
                };
                match kind {
                    SourceKind::RekordboxUsb => device.rekordbox = id,
                    SourceKind::RekordboxUsbLegacy => device.rekordbox_legacy = id,
                    _ => device.engine = id,
                }
            }
            out.push(device);
        }
        Ok(out)
    })
    .await
}

/// Watch for drives being plugged in or out: every second, compare the
/// list of mounted drives (a folder listing, ~10 µs) and send
/// `drives-changed` to the window when it changed, which then reads the
/// sticks (`devices`, ~25 ms). Measured 2026-10-21: ~0.03 s of CPU an hour,
/// against ~46 s for reading the sticks every 2 s.
pub fn watch_drives(app: AppHandle) {
    use tauri::Emitter;
    let spawned = std::thread::Builder::new()
        .name("drive-watch".into())
        .spawn(move || {
            let mut last = krate_core::usb::mounted();
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let now = krate_core::usb::mounted();
                if now != last {
                    last = now;
                    let _ = app.emit("drives-changed", ());
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("couldn't watch for drives: {e}");
    }
}

/// Eject a stick, so it can be unplugged safely; its libraries leave the
/// sidebar.
#[tauri::command]
pub async fn device_eject(app: AppHandle, root: String) -> CmdResult<()> {
    blocking(move || {
        krate_core::usb::eject(Path::new(&root))?;
        forget_devices_under(&app.state::<AppState>(), &root)
    })
    .await
}

/// Drop the libraries of sticks (all, or those under `root`) from OpenCrate.
fn forget_devices_under(state: &AppState, root: &str) -> CmdResult<()> {
    let mut lib = locked(state)?;
    for s in lib.sources()? {
        if s.kind.is_device() && Path::new(&s.path).starts_with(root) {
            lib.remove_source(s.id)?;
        }
    }
    Ok(())
}

/// At quit: sticks are read again when OpenCrate next starts, and older OpenCrate
/// versions don't know these libraries.
pub fn forget_devices(state: &AppState) {
    if let Ok(mut lib) = locked(state) {
        for s in lib.sources().unwrap_or_default() {
            if s.kind.is_device() {
                let _ = lib.remove_source(s.id);
            }
        }
    }
}

#[tauri::command]
pub fn list_sources(state: State<'_, AppState>) -> CmdResult<Vec<Source>> {
    let mut lib = locked(&state)?;
    // OpenCrate's own library is always there, empty at first.
    lib.own_source()?;
    Ok(lib.sources()?)
}

/// Removes an import from OpenCrate. The DJ app's own files are not touched.
#[tauri::command]
pub fn remove_source(state: State<'_, AppState>, source_id: i64) -> CmdResult<()> {
    Ok(locked(&state)?.remove_source(source_id)?)
}

#[tauri::command]
pub fn list_playlists(state: State<'_, AppState>, source_id: i64) -> CmdResult<Vec<PlaylistRow>> {
    Ok(locked(&state)?.playlists(source_id)?)
}

#[tauri::command]
pub fn query_tracks(state: State<'_, AppState>, query: TrackQuery) -> CmdResult<TrackPage> {
    Ok(locked(&state)?.query_tracks(&query)?)
}

/// A track's album art thumbnail at `size` px, from the cache if it's
/// there. The first byte says what follows: 1 = a cached JPEG thumbnail,
/// 0 = the file has no artwork, 2 = not cached yet: the full embedded
/// image follows (possibly empty), for the window to shrink and hand back
/// through `thumb_save`.
#[tauri::command]
pub async fn track_thumb(
    app: AppHandle,
    track_id: i64,
    size: u32,
) -> CmdResult<tauri::ipc::Response> {
    let cache = artwork_cache(&app)?;
    blocking(move || {
        let state = app.state::<AppState>();
        let Some(location) = locked(&state)?.track_location(track_id)? else {
            return Ok(tauri::ipc::Response::new(vec![0]));
        };
        use krate_core::audio::artwork_cache::Cached;
        let out = match cache.get(&location, size) {
            Some(Cached::Image(jpeg)) => [vec![1], jpeg].concat(),
            Some(Cached::NoArtwork) => vec![0],
            None => {
                let full =
                    krate_core::audio::artwork::embedded(Path::new(&location)).unwrap_or_default();
                [vec![2], full].concat()
            }
        };
        Ok(tauri::ipc::Response::new(out))
    })
    .await
}

/// Keep a thumbnail the window made (empty = the file has no artwork).
#[tauri::command]
pub async fn thumb_save(app: AppHandle, track_id: i64, size: u32, jpeg: Vec<u8>) -> CmdResult<()> {
    let cache = artwork_cache(&app)?;
    blocking(move || {
        let state = app.state::<AppState>();
        if let Some(location) = locked(&state)?.track_location(track_id)? {
            cache.put(&location, size, &jpeg)?;
        }
        Ok(())
    })
    .await
}

/// How many album art thumbnails are cached, and how much space they use.
#[tauri::command]
pub async fn artwork_cache_stats(
    app: AppHandle,
) -> CmdResult<krate_core::audio::artwork_cache::CacheStats> {
    let cache = artwork_cache(&app)?;
    blocking(move || Ok(cache.stats())).await
}

/// Cached album art per playlist and folder of a library: (playlist id,
/// bytes), folders counting everything inside them.
#[tauri::command]
pub async fn artwork_cache_usage(app: AppHandle, source_id: i64) -> CmdResult<Vec<(i64, u64)>> {
    let cache = artwork_cache(&app)?;
    blocking(move || {
        let usage = cache.usage();
        let state = app.state::<AppState>();
        let lib = locked(&state)?;
        let mut out = Vec::new();
        for p in lib.playlists(source_id)? {
            let locations = lib.playlist_locations(&[p.id])?;
            out.push((
                p.id,
                krate_core::audio::artwork_cache::ArtworkCache::usage_of(&usage, &locations),
            ));
        }
        Ok(out)
    })
    .await
}

/// Cached album art of these playlists and folders together (each audio
/// file counted once): what clearing them would free.
#[tauri::command]
pub async fn artwork_cache_usage_of(app: AppHandle, playlists: Vec<i64>) -> CmdResult<u64> {
    let cache = artwork_cache(&app)?;
    blocking(move || {
        let locations = locked(&app.state::<AppState>())?.playlist_locations(&playlists)?;
        Ok(krate_core::audio::artwork_cache::ArtworkCache::usage_of(
            &cache.usage(),
            &locations,
        ))
    })
    .await
}

/// Clear cached album art: everything (`playlists` None), or the tracks in
/// these playlists and folders. Returns the affected track ids (None = all),
/// so the window can drop its copies too.
#[tauri::command]
pub async fn artwork_cache_clear(
    app: AppHandle,
    playlists: Option<Vec<i64>>,
) -> CmdResult<Option<Vec<i64>>> {
    let cache = artwork_cache(&app)?;
    blocking(move || {
        let Some(ids) = playlists else {
            cache.clear()?;
            return Ok(None);
        };
        let state = app.state::<AppState>();
        let (locations, tracks) = {
            let lib = locked(&state)?;
            let locations = lib.playlist_locations(&ids)?;
            let tracks = lib.track_ids_for_locations(&locations)?;
            (locations, tracks)
        };
        cache.remove(&locations)?;
        Ok(Some(tracks))
    })
    .await
}

/// Where a rating change went.
#[derive(Debug, Serialize)]
pub struct RatingsSaved {
    /// Libraries the ratings were saved into ("Rekordbox", "Engine DJ").
    pub saved_in: Vec<String>,
    /// Libraries skipped because their app is open; two-way sync brings
    /// the ratings there later.
    pub waiting_for: Vec<String>,
}

/// Save star ratings (location, 0-5) made in the library `source_id`
/// into that library, each backed up first (one backup per library per
/// call, so the window batches clicks). If it's the primary library
/// (Settings → Sync), also into every other Rekordbox and Engine DJ
/// library that has the tracks; one of those whose app is open gets them
/// with the next sync.
#[tauri::command]
pub async fn set_ratings(
    app: AppHandle,
    source_id: i64,
    ratings: Vec<(String, u8)>,
) -> CmdResult<RatingsSaved> {
    use krate_core::backup::{self, Target};
    use krate_core::convert;
    let root = backups_root(&app)?;
    blocking(move || {
        let locations: Vec<String> = ratings.iter().map(|(l, _)| l.clone()).collect();
        let state = app.state::<AppState>();
        let (primary, mut sources) = {
            let lib = locked(&state)?;
            let primary: Option<i64> = lib.primary_library()?;
            (primary, lib.sources_with(&locations)?)
        };
        // The library the edit was made in comes first and must take it.
        if primary != Some(source_id) {
            sources.retain(|s| s.id == source_id);
        }
        sources.sort_by_key(|s| s.id != source_id);
        if let Some(own) = sources.first().filter(|s| s.id == source_id) {
            let open = match own.kind {
                SourceKind::RekordboxDb => rbox_running().then_some("Rekordbox"),
                SourceKind::EngineDj => convert::engine_dj::is_engine_running().then_some("Engine DJ"),
                SourceKind::RekordboxXml | SourceKind::TraktorNml | SourceKind::OpenCrate => None,
                SourceKind::RekordboxUsb
                | SourceKind::RekordboxUsbLegacy
                | SourceKind::EngineUsb => {
                    return Err(CommandError(STICK_READ_ONLY.into()));
                }
            };
            if let Some(name) = open {
                return Err(CommandError(format!("Close {name} to save ratings into it")));
            }
        }
        // Which libraries take them, and which wait for their app to close.
        let mut todo: Vec<(&str, i64, Target)> = Vec::new();
        // OpenCrate's own library keeps ratings in its own database: no
        // backup of a DJ app's library is involved.
        let mut own: Vec<i64> = Vec::new();
        let mut waiting_for = Vec::new();
        for s in &sources {
            match s.kind {
                SourceKind::RekordboxDb if rbox_running() => {
                    crate::push::queue_ratings(&app, SourceKind::RekordboxDb, &ratings);
                    waiting_for.push("Rekordbox".to_string())
                }
                SourceKind::RekordboxDb => todo.push((
                    "Rekordbox",
                    s.id,
                    Target::RekordboxDb {
                        db_path: PathBuf::from(&s.path),
                    },
                )),
                SourceKind::EngineDj if convert::engine_dj::is_engine_running() => {
                    crate::push::queue_ratings(&app, SourceKind::EngineDj, &ratings);
                    waiting_for.push("Engine DJ".to_string())
                }
                SourceKind::EngineDj => todo.push((
                    "Engine DJ",
                    s.id,
                    Target::EngineDj {
                        library_dir: PathBuf::from(&s.path),
                    },
                )),
                SourceKind::OpenCrate => own.push(s.id),
                SourceKind::RekordboxXml
                | SourceKind::TraktorNml
                | SourceKind::RekordboxUsb
                | SourceKind::RekordboxUsbLegacy
                | SourceKind::EngineUsb => {}
            }
        }
        if todo.is_empty() && own.is_empty() {
            return Err(CommandError(if waiting_for.is_empty() {
                "Ratings are saved into Rekordbox's own library or Engine DJ, not into an XML export or (yet) OpenCrate's own library".into()
            } else {
                format!("Close {} to save ratings", waiting_for.join(" or "))
            }));
        }
        let mut saved_in = Vec::new();
        let mut written = Vec::new();
        for (name, id, target) in todo {
            let proof = backup::create(&target, &root, "before saving ratings")?;
            match &target {
                Target::RekordboxDb { db_path } => {
                    convert::rekordbox_db::update_ratings(db_path, &ratings, &proof, &root)?;
                }
                Target::EngineDj { library_dir } => {
                    convert::engine_dj::update_ratings(library_dir, &ratings, &proof, &root)?;
                }
                // Not in `todo`: ratings reach Traktor by syncing.
                Target::TraktorNml { .. } => {}
            }
            let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
            written.push(id);
            if !saved_in.iter().any(|n| n == name) {
                saved_in.push(name.to_string());
            }
        }
        if !own.is_empty() {
            saved_in.push("OpenCrate".to_string());
            written.extend(own);
        }
        locked(&app.state::<AppState>())?.set_ratings(&written, &ratings)?;
        log::info!("{} ratings saved in {}", ratings.len(), saved_in.join(", "));
        Ok(RatingsSaved {
            saved_in,
            waiting_for,
        })
    })
    .await
}

/// Tracks added to OpenCrate's own playlists from a USB stick: their files
/// go away with the stick, so each is copied into the import folder first
/// and added to the library from there. Files already on this computer are
/// left where they are, and so are songs a library here already has (found
/// by content). Returns the edits with the stick locations swapped
/// for the copies, and how many files were copied.
fn bring_in_from_devices(
    app: &AppHandle,
    edits: Vec<krate_core::convert::PathEdit>,
) -> CmdResult<(Vec<krate_core::convert::PathEdit>, usize)> {
    use krate_core::audio::import;
    use krate_core::convert::PathEdit;
    let mut copied = 0;
    let mut out = Vec::with_capacity(edits.len());
    for edit in edits {
        let PathEdit::AddTracks { path, locations } = edit else {
            out.push(edit);
            continue;
        };
        let on_devices = locked(&app.state::<AppState>())?.device_only_locations(&locations)?;
        if on_devices.is_empty() {
            out.push(PathEdit::AddTracks { path, locations });
            continue;
        }
        let dir = crate::features::settings::import_dir(app)?;
        let mut tracks = Vec::new();
        let mut moved = std::collections::HashMap::new();
        // A song a library on this computer already has stays where it is.
        let at_home = locked(&app.state::<AppState>())?.local_copies_of(&on_devices)?;
        for from in &on_devices {
            if let Some(local) = at_home.get(from) {
                let track = import::read_track(std::path::Path::new(local));
                moved.insert(from.clone(), track.location.clone());
                tracks.push(track);
                continue;
            }
            let to = import::copy_into(std::path::Path::new(from), &dir).map_err(|e| {
                CommandError(format!("couldn't copy {from} into {}: {e}", dir.display()))
            })?;
            let track = import::read_track(&to);
            moved.insert(from.clone(), track.location.clone());
            tracks.push(track);
            copied += 1;
        }
        locked(&app.state::<AppState>())?.own_add(&tracks, None)?;
        // Ahead of the playlist change the caller passes on.
        let added: Vec<String> = tracks.iter().map(|t| t.location.clone()).collect();
        crate::push::queue_songs(app, &added)?;
        // Whoever analyses new tracks listens for this.
        let _ = app.emit("library-music-added", ());
        let locations = locations
            .into_iter()
            .map(|l| moved.get(&l).cloned().unwrap_or(l))
            .collect();
        out.push(PathEdit::AddTracks { path, locations });
    }
    Ok((out, copied))
}

/// Where a playlist edit went.
#[derive(Debug, Serialize)]
pub struct PlaylistsSaved {
    /// Files copied from a USB stick into the import folder.
    pub copied: usize,
    pub saved_in: Vec<String>,
    /// Other libraries skipped: their app is open, or the edit doesn't fit
    /// them (e.g. they don't have that playlist).
    pub skipped: Vec<String>,
    /// Parts of the edit another library couldn't take, as full sentences.
    pub notes: Vec<String>,
}

/// Apply playlist edits made in OpenCrate to the library `source_id` (backed
/// up first; its app must be closed) and, if it's the primary library
/// (Settings → Sync), to the other Rekordbox and Engine DJ libraries too.
#[tauri::command]
pub async fn edit_playlists(
    app: AppHandle,
    source_id: i64,
    edits: Vec<krate_core::convert::PathEdit>,
) -> CmdResult<PlaylistsSaved> {
    use krate_core::backup::{self, Target};
    use krate_core::convert;
    let root = backups_root(&app)?;
    blocking(move || {
        let state = app.state::<AppState>();
        let (primary, sources) = {
            let lib = locked(&state)?;
            let primary: Option<i64> = lib.primary_library()?;
            (primary, lib.sources()?)
        };
        let own = sources
            .iter()
            .find(|s| s.id == source_id)
            .ok_or_else(|| CommandError("that library isn't in OpenCrate".into()))?;
        if own.kind == SourceKind::OpenCrate {
            // OpenCrate's own database: no backup needed (one transaction,
            // all or nothing). Reaching the DJ apps is Sync's / export's job.
            // If it can't be told who gets the change, it isn't made at all:
            // made here only, it would never reach the others.
            crate::push::try_targets(&app)?;
            let (edits, copied) = bring_in_from_devices(&app, edits)?;
            locked(&state)?.own_apply_path_edits(&edits)?;
            // Then on to Rekordbox and Engine DJ (taken over libraries):
            // written now if the app is closed, else when it closes.
            let pushed = crate::push::playlist_edits(&app, &edits);
            let mut saved_in = vec!["OpenCrate".to_string()];
            saved_in.extend(pushed.saved_in);
            let mut skipped: Vec<String> = pushed
                .waiting
                .into_iter()
                .map(|n| format!("{n} (open; it gets the change when it closes)"))
                .collect();
            skipped.extend(pushed.failed);
            return Ok(PlaylistsSaved {
                copied,
                saved_in,
                skipped,
                notes: pushed.notes,
            });
        }
        let mut targets = vec![own];
        if primary == Some(source_id) {
            targets.extend(sources.iter().filter(|s| {
                s.id != source_id
                    && matches!(s.kind, SourceKind::RekordboxDb | SourceKind::EngineDj)
            }));
        }
        let mut saved_in = Vec::new();
        let mut skipped = Vec::new();
        for (i, s) in targets.into_iter().enumerate() {
            let first = i == 0;
            let (name, open) = match s.kind {
                SourceKind::RekordboxDb => ("Rekordbox", rbox_running()),
                SourceKind::EngineDj => ("Engine DJ", convert::engine_dj::is_engine_running()),
                SourceKind::RekordboxXml | SourceKind::TraktorNml => {
                    return Err(CommandError(
                        "playlists can't be edited in an XML export or a Traktor collection".into(),
                    ));
                }
                SourceKind::OpenCrate => {
                    return Err(CommandError(
                        "OpenCrate's own library isn't a target of other libraries' edits".into(),
                    ));
                }
                SourceKind::RekordboxUsb
                | SourceKind::RekordboxUsbLegacy
                | SourceKind::EngineUsb => {
                    return Err(CommandError(STICK_READ_ONLY.into()));
                }
            };
            if open {
                if first {
                    return Err(CommandError(format!("Close {name} to edit its playlists")));
                }
                skipped.push(format!(
                    "{name} (open; it gets the change with the next sync)"
                ));
                continue;
            }
            let written = (|| -> krate_core::Result<()> {
                match s.kind {
                    SourceKind::RekordboxDb => {
                        let target = Target::RekordboxDb {
                            db_path: PathBuf::from(&s.path),
                        };
                        let proof = backup::create(&target, &root, "before editing playlists")?;
                        convert::rekordbox_playlists::apply_path_edits(
                            Path::new(&s.path),
                            &edits,
                            &proof,
                            &root,
                        )?;
                        let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
                    }
                    _ => {
                        let target = Target::EngineDj {
                            library_dir: PathBuf::from(&s.path),
                        };
                        let proof = backup::create(&target, &root, "before editing playlists")?;
                        convert::engine_dj::apply_path_edits(
                            Path::new(&s.path),
                            &edits,
                            &proof,
                            &root,
                        )?;
                        let _ = backup::prune(&target, &root, BACKUPS_TO_KEEP);
                    }
                }
                Ok(())
            })();
            match written {
                Ok(()) => saved_in.push(name.to_string()),
                Err(e) if first => return Err(e.into()),
                Err(e) => skipped.push(format!("{name} ({e})")),
            }
        }
        log::info!(
            "{} playlist edits saved in {}",
            edits.len(),
            saved_in.join(", ")
        );
        // An edit made in a taken-over library's view: take it into
        // OpenCrate and on to the other library too (pulling reads what
        // changed in that library, which is this edit).
        let mut notes = Vec::new();
        if !saved_in.is_empty() {
            let pushed = crate::push::flush(&app);
            notes = pushed.notes;
            for n in pushed.pulled {
                saved_in.push(format!("OpenCrate (from {n})"));
            }
            for n in pushed.saved_in {
                if !saved_in.contains(&n) {
                    saved_in.push(n);
                }
            }
            skipped.extend(
                pushed
                    .waiting
                    .into_iter()
                    .map(|n| format!("{n} (open; it gets the change when it closes)")),
            );
            skipped.extend(pushed.failed);
        }
        Ok(PlaylistsSaved {
            copied: 0,
            saved_in,
            skipped,
            notes,
        })
    })
    .await
}

/// Write what waits for Rekordbox or Engine DJ (changes made in OpenCrate)
/// into the ones that are closed: at startup and when one of them closes.
#[tauri::command]
pub async fn outbox_flush(app: AppHandle) -> CmdResult<crate::push::Pushed> {
    blocking(move || Ok(crate::push::flush(&app))).await
}

/// A playlist's path in its library ("Folder / Name"), for playlist edits.
#[tauri::command]
pub fn playlist_path(state: State<'_, AppState>, playlist_id: i64) -> CmdResult<String> {
    Ok(locked(&state)?.playlist_path(playlist_id)?)
}

#[cfg(test)]
mod added_changes_tests {
    use super::added_changes;
    use krate_core::convert::PathEdit;
    use std::collections::HashMap;

    /// Files dropped onto a playlist used to reach OpenCrate only.
    #[test]
    fn songs_dropped_onto_a_playlist_are_passed_on_with_it() {
        let groups = vec![(
            Some("Sets / Warm up".to_string()),
            vec!["/m/a.flac".to_string()],
        )];
        let (old, new) = ("/m/a.flac".to_string(), "/m/a.aiff".to_string());
        let (songs, edits) = added_changes(groups, &HashMap::from([(&old, &new)]), true);
        assert_eq!(songs, ["/m/a.aiff"]);
        assert_eq!(
            edits,
            [PathEdit::AddTracks {
                path: "Sets / Warm up".into(),
                locations: vec!["/m/a.aiff".into()],
            }]
        );
    }

    #[test]
    fn a_folder_added_as_a_playlist_is_created_first() {
        let groups = vec![
            (Some("New".to_string()), vec!["/m/a.mp3".to_string()]),
            (None, vec!["/m/b.mp3".to_string()]),
        ];
        let (songs, edits) = added_changes(groups, &HashMap::new(), false);
        assert_eq!(songs, ["/m/a.mp3", "/m/b.mp3"]);
        assert_eq!(edits.len(), 2);
        assert!(matches!(&edits[0], PathEdit::Create { path, folder: false, .. } if path == "New"));
        assert!(matches!(&edits[1], PathEdit::AddTracks { path, .. } if path == "New"));
    }
}
