//! IPC commands, callable from TypeScript via `invoke("name", args)`.
//! Each one should do little more than call into `krate-core` and convert
//! the result into something serialisable.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use krate_core::backup::{self, BackupInfo, Target};
use krate_core::cleanup::apply::PendingTrack;
use krate_core::cleanup::{self, Field, Fix, TrackFix, ValueCount};
use krate_core::convert::{self, SyncOptions, SyncSummary};
use krate_core::health::{self, HealthReport};
use krate_core::library::{ImportSummary, Library, PlaylistRow, Source, TrackPage, TrackQuery};
use krate_core::model::{ParsedLibrary, SourceKind};
use krate_core::parsers::{
    self, PlaylistOutline, SourceSpec, engine_dj, rekordbox_db, rekordbox_xml,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

/// Shared app state. `Mutex` because commands run on several threads and
/// a SQLite connection must only be used by one at a time; `lock()` waits
/// for exclusive access and releases it when the guard goes out of scope.
pub struct AppState {
    /// Krate's database was upgraded by a newer version: it's left alone,
    /// `library` is an empty stand-in, and the window asks for an update.
    pub newer_library: bool,
    pub library: Mutex<Library>,
    /// The most recently parsed DJ library, so cleanup screens don't
    /// re-read it for every action. Keyed by source and file fingerprint.
    pub parsed: Mutex<Option<(SourceSpec, String, Arc<ParsedLibrary>)>>,
    /// Set while a Tidy apply runs: 0 = keep going, 1 = stop, 2 = stop and
    /// undo. Atomics can be shared between threads without a lock.
    pub apply_stop: Arc<AtomicU8>,
    /// The playback engine, started when the first track is loaded.
    pub engine: Mutex<Option<krate_core::audio::engine::Engine>>,
}

const KEEP_GOING: u8 = 0;
const STOP: u8 = 1;
const STOP_AND_UNDO: u8 = 2;

/// Errors as the frontend sees them: a plain message. Tauri requires a
/// command's error type to be `Serialize`.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct CommandError(String);

/// Lets `?` turn any core error into a `CommandError`.
impl From<krate_core::Error> for CommandError {
    fn from(e: krate_core::Error) -> Self {
        CommandError(e.to_string())
    }
}

type CmdResult<T> = Result<T, CommandError>;

fn locked(state: &AppState) -> CmdResult<std::sync::MutexGuard<'_, Library>> {
    // A poisoned mutex means a thread panicked while holding it; report it
    // instead of panicking again.
    state
        .library
        .lock()
        .map_err(|_| CommandError("library is unavailable after an internal error".into()))
}

/// Returns the core crate version (proves the shell ↔ core wiring works).
/// True if this Krate is too old for the library database (see `AppState`).
#[tauri::command]
pub fn newer_library(state: State<'_, AppState>) -> bool {
    state.newer_library
}

const RELEASES: &str = "https://github.com/WhatMeansGithub/krate-releases/releases";

fn open_in_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// Open the downloads page in the default browser.
#[tauri::command]
pub fn open_downloads() {
    open_in_browser(&format!("{RELEASES}/latest"));
}

/// Open the GitHub release of `version` (e.g. "0.1.4") in the browser.
/// Only version-like text is accepted, so this can't open other pages.
#[tauri::command]
pub fn open_release(version: String) -> CmdResult<()> {
    let valid = !version.is_empty()
        && version.len() <= 32
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !valid {
        return Err(CommandError(format!("not a version: {version:?}")));
    }
    // Searching by version finds the release whatever its tag suffix
    // (v0.1.4-alpha, v0.2.0, ...).
    open_in_browser(&format!("{RELEASES}?q=v{version}&expanded=true"));
    Ok(())
}

#[tauri::command]
pub fn core_version() -> &'static str {
    krate_core::VERSION
}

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

/// DJ libraries found in their default locations on this computer.
#[derive(Debug, Serialize)]
pub struct DetectedLibraries {
    pub rekordbox_db: Option<String>,
    pub engine_dj: Option<String>,
}

#[tauri::command]
pub fn detect_libraries() -> DetectedLibraries {
    DetectedLibraries {
        rekordbox_db: rekordbox_db::detect().map(|l| l.db_path.to_string_lossy().into_owned()),
        engine_dj: engine_dj::detect().map(|p| p.to_string_lossy().into_owned()),
    }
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

/// Re-import every database library (Rekordbox, Engine DJ) whose files
/// changed since Krate last imported it. XML imports are left alone.
/// Returns the libraries that were refreshed.
#[tauri::command]
pub async fn refresh_sources(app: AppHandle) -> CmdResult<Vec<ImportSummary>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let sources = locked(&state)?.sources()?;
        let mut refreshed = Vec::new();
        for source in sources {
            let path = PathBuf::from(&source.path);
            let Some(now) = parsers::fingerprint(source.kind, &path) else {
                continue; // XML, or the library is gone (e.g. drive unplugged)
            };
            if source.fingerprint.as_deref() == Some(now.as_str()) {
                continue;
            }
            // Parse without holding the lock, so browsing stays responsive.
            let parsed = match source.kind {
                SourceKind::RekordboxDb => {
                    rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&path))?
                }
                SourceKind::EngineDj => engine_dj::parse(&path)?,
                SourceKind::RekordboxXml => continue,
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
        Ok(refreshed)
    })
    .await
}

#[tauri::command]
pub fn list_sources(state: State<'_, AppState>) -> CmdResult<Vec<Source>> {
    Ok(locked(&state)?.sources()?)
}

/// Removes an import from Krate. The DJ app's own files are not touched.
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

// ---------------------------------------------------------------------------
// Sync and backups
// ---------------------------------------------------------------------------

/// How many backups to keep per library; older ones are pruned after a sync.
const BACKUPS_TO_KEEP: usize = 20;

fn backups_root(app: &AppHandle) -> CmdResult<PathBuf> {
    app.path()
        .app_data_dir()
        .map(|d| d.join("backups"))
        .map_err(|e| CommandError(format!("no app data folder: {e}")))
}

fn engine_target(path: Option<String>) -> CmdResult<PathBuf> {
    match path {
        Some(p) => Ok(PathBuf::from(p)),
        None => engine_dj::detect()
            .ok_or_else(|| CommandError("No Engine DJ library found on this computer".into())),
    }
}

/// Runs blocking work off the main thread (see `import_rekordbox_xml`).
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| CommandError(format!("background task failed: {e}")))?
}

/// The source library's playlists, for choosing what to sync.
#[tauri::command]
pub async fn sync_source_playlists(source: SourceSpec) -> CmdResult<Vec<PlaylistOutline>> {
    blocking(move || Ok(parsers::outline(&parsers::load(&source)?.playlists))).await
}

/// The DJ apps Krate supports, with their default libraries detected.
#[tauri::command]
pub async fn dj_apps() -> CmdResult<Vec<krate_core::apps::AppInfo>> {
    blocking(|| Ok(krate_core::apps::all())).await
}

/// Check a library location the user picked by hand; returns the path
/// Krate will use (e.g. the Engine Library folder when m.db was picked).
#[tauri::command]
pub fn locate_library(app: krate_core::apps::AppId, path: String) -> CmdResult<String> {
    Ok(krate_core::apps::resolve(app, std::path::Path::new(&path))?
        .to_string_lossy()
        .into_owned())
}

#[tauri::command]
pub fn engine_running() -> bool {
    convert::engine_dj::is_engine_running()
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

#[derive(Debug, Serialize)]
pub struct BackupEntry {
    #[serde(flatten)]
    pub info: BackupInfo,
    /// The backup is byte-for-byte the library's current state.
    pub is_current: bool,
}

#[tauri::command]
pub async fn list_backups(app: AppHandle) -> CmdResult<Vec<BackupEntry>> {
    let root = backups_root(&app)?;
    blocking(move || {
        let backups = backup::list(&root)?;
        // Hash each library's current files once, not once per backup.
        let mut states: Vec<(Target, Option<backup::State>)> = Vec::new();
        let mut out = Vec::with_capacity(backups.len());
        for info in backups {
            let target = info.manifest.target.clone();
            let state = match states.iter().find(|(t, _)| *t == target) {
                Some((_, s)) => s.clone(),
                None => {
                    // A library that's gone (e.g. unplugged drive) matches nothing.
                    let s = backup::current_state(&target).ok();
                    states.push((target, s.clone()));
                    s
                }
            };
            let is_current = state.is_some_and(|s| backup::holds_state(&info, &s));
            out.push(BackupEntry { info, is_current });
        }
        Ok(out)
    })
    .await
}

/// What restoring a backup would revert: changes from the backup to the
/// library as it is now.
#[tauri::command]
pub async fn backup_changes(
    app: AppHandle,
    dir: String,
) -> CmdResult<krate_core::diff::LibraryDiff> {
    let root = backups_root(&app)?;
    blocking(move || {
        let info = backup::list(&root)?
            .into_iter()
            .find(|b| b.dir.as_os_str() == dir.as_str())
            .ok_or_else(|| CommandError("backup not found".into()))?;
        Ok(krate_core::diff::since_backup(&info)?)
    })
    .await
}

/// Restore a backup over the live library. A safety backup of the current
/// state is taken first, so this can be undone.
#[tauri::command]
pub async fn restore_backup(app: AppHandle, dir: String) -> CmdResult<backup::Restored> {
    let root = backups_root(&app)?;
    blocking(move || {
        let info = backup::list(&root)?
            .into_iter()
            .find(|b| b.dir.as_os_str() == dir.as_str())
            .ok_or_else(|| CommandError("backup not found".into()))?;
        let running = match &info.manifest.target {
            Target::EngineDj { .. } => {
                convert::engine_dj::is_engine_running().then_some("Engine DJ")
            }
            Target::RekordboxDb { .. } => rbox_running().then_some("Rekordbox"),
        };
        if let Some(app_name) = running {
            return Err(CommandError(format!(
                "{app_name} is running; close it before restoring"
            )));
        }
        Ok(backup::restore(&info, &root)?)
    })
    .await
}

fn rbox_running() -> bool {
    krate_core::parsers::rekordbox_db::is_rekordbox_running()
}

// ---------------------------------------------------------------------------
// Cleanup and health
// ---------------------------------------------------------------------------

/// Parse `source`, reusing the cached result while its files are unchanged.
fn load_cached(app: &AppHandle, source: &SourceSpec) -> CmdResult<Arc<ParsedLibrary>> {
    let state = app.state::<AppState>();
    let fingerprint = parsers::source_fingerprint(source)
        .ok_or_else(|| CommandError("library not found".into()))?;
    if let Ok(cache) = state.parsed.lock()
        && let Some((spec, fp, lib)) = cache.as_ref()
        && spec == source
        && *fp == fingerprint
    {
        return Ok(lib.clone());
    }
    let lib = Arc::new(parsers::load(source)?);
    if let Ok(mut cache) = state.parsed.lock() {
        *cache = Some((source.clone(), fingerprint, lib.clone()));
    }
    Ok(lib)
}

/// `source` as Tidy should see it: with tag changes Krate already wrote
/// into the files but the library doesn't show yet (Rekordbox before
/// "Reload Tag") applied on top, so fixed tracks don't come up again.
fn load_for_tidy(
    app: &AppHandle,
    source: &SourceSpec,
) -> CmdResult<(Arc<ParsedLibrary>, Vec<PendingTrack>)> {
    let lib = load_cached(app, source)?;
    let pending = krate_core::cleanup::apply::pending(&tag_backups_root(app)?, &lib)?;
    if pending.is_empty() {
        return Ok((lib, pending));
    }
    let overlaid = krate_core::cleanup::apply::overlay(&lib, &pending);
    Ok((Arc::new(overlaid), pending))
}

/// Tracks whose files have changes from Tidy that `source` doesn't show yet.
#[tauri::command]
pub async fn tidy_pending(app: AppHandle, source: SourceSpec) -> CmdResult<Vec<PendingTrack>> {
    blocking(move || Ok(load_for_tidy(&app, &source)?.1)).await
}

/// Save an M3U8 playlist of the tracks waiting for "Reload Tag", for
/// importing into Rekordbox. Returns how many tracks it lists.
#[tauri::command]
pub async fn export_pending_playlist(
    app: AppHandle,
    source: SourceSpec,
    dest: String,
) -> CmdResult<usize> {
    blocking(move || {
        let (_, pending) = load_for_tidy(&app, &source)?;
        let locations: Vec<String> = pending.into_iter().map(|p| p.location).collect();
        krate_core::cleanup::apply::write_m3u8(Path::new(&dest), "Krate - Reload Tag", &locations)?;
        Ok(locations.len())
    })
    .await
}

/// Write the changes waiting for "Reload Tag" straight into Rekordbox's
/// database (after a backup).
#[tauri::command]
pub async fn push_pending_to_rekordbox(
    app: AppHandle,
    source: SourceSpec,
) -> CmdResult<krate_core::cleanup::apply::EngineOutcome> {
    let backups = backups_root(&app)?;
    let root = tag_backups_root(&app)?;
    blocking(move || {
        let db = rekordbox_for(&source)
            .ok_or_else(|| CommandError("no Rekordbox library found on this computer".into()))?;
        if rbox_running() {
            return Err(CommandError(
                "Rekordbox is open. Close it so Krate can write the changes into it.".into(),
            ));
        }
        let (_, pending) = load_for_tidy(&app, &source)?;
        let target = krate_core::cleanup::apply::RekordboxTarget {
            db_path: &db,
            backups_root: &backups,
        };
        Ok(krate_core::cleanup::apply::push_pending_to_rekordbox(
            &root, &pending, &target,
        )?)
    })
    .await
}

/// Tracks the given fixes would change (applied in combination), with the
/// proposed changes. Read-only.
#[tauri::command]
pub async fn cleanup_scan(
    app: AppHandle,
    source: SourceSpec,
    fixes: Vec<Fix>,
) -> CmdResult<Vec<TrackFix>> {
    blocking(move || {
        let (lib, _) = load_for_tidy(&app, &source)?;
        Ok(cleanup::scan_all(&fixes, &lib))
    })
    .await
}

/// Distinct values of a field (e.g. genres) with track counts.
#[tauri::command]
pub async fn cleanup_values(
    app: AppHandle,
    source: SourceSpec,
    field: Field,
) -> CmdResult<Vec<ValueCount>> {
    blocking(move || {
        let (lib, _) = load_for_tidy(&app, &source)?;
        Ok(cleanup::values(field, &lib))
    })
    .await
}

/// Changes a rename/merge (or, with empty `to`, removal) of values would make.
#[tauri::command]
pub async fn cleanup_rename(
    app: AppHandle,
    source: SourceSpec,
    field: Field,
    from: Vec<String>,
    to: String,
) -> CmdResult<Vec<TrackFix>> {
    blocking(move || {
        let (lib, _) = load_for_tidy(&app, &source)?;
        Ok(cleanup::rename(field, &from, &to, &lib))
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
struct Progress {
    done: usize,
    total: usize,
}

/// Health check over a library's audio files. Emits `health-progress`.
#[tauri::command]
pub async fn health_check(app: AppHandle, source: SourceSpec) -> CmdResult<HealthReport> {
    blocking(move || {
        let lib = load_cached(&app, &source)?;
        let mut last = std::time::Instant::now();
        Ok(health::check(&lib, |done, total| {
            // Throttle events to ~10/s; always send the final one.
            if done == total || last.elapsed().as_millis() >= 100 {
                last = std::time::Instant::now();
                let _ = app.emit("health-progress", Progress { done, total });
            }
        }))
    })
    .await
}

// ---------------------------------------------------------------------------
// Settings, applying cleanup changes, change history
// ---------------------------------------------------------------------------

/// App settings, as shown on the Settings screen.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Settings {
    /// How audio files are backed up before Krate changes their tags.
    pub file_backup_mode: krate_core::backup::files::Mode,
    /// Colour theme: "dark", "light", "gray", "contrast" or "winamp".
    pub theme: String,
    /// Write Tidy's changes straight into Rekordbox's database (with a
    /// backup), instead of leaving them for Rekordbox's "Reload Tag".
    pub write_rekordbox_db: bool,
    /// Keep Engine DJ's library in step with Tidy's changes.
    pub write_engine_db: bool,
    /// "auto" (install updates), "notify" (ask) or "off" (don't check).
    pub update_mode: String,
    /// An update version the user chose to skip ("" = none).
    pub skipped_update: String,
    /// Deck waveform colours: "blue", "triband" or "rgb".
    pub waveform_style: String,
    /// "simple", "single" or "double".
    pub player_layout: String,
    /// EQ shown as "knobs" or kill "buttons".
    pub eq_controls: String,
    /// Mixer whose EQ the decks model (`audio::eq::MODELS` id).
    pub mixer_model: String,
    /// Player at startup: "maximized", "minimized" or "remember".
    pub player_start: String,
    /// Minimize the player while Sync, Tidy, Backups or Settings is open.
    pub player_minimize_elsewhere: bool,
    /// Whether the player was minimized last (for "remember").
    pub player_minimized: bool,
    /// Album art in the track list and on decks.
    pub show_artwork: bool,
    /// Track list row height in pixels (smaller fits more tracks).
    pub row_height: u32,
    /// Audio output device id ("" = the system default).
    pub audio_output: String,
    /// Library screen layout (sidebar width, column order and widths) as
    /// JSON owned by the frontend; "" = defaults.
    pub library_layout: String,
}

const FILE_BACKUP_MODE: &str = "file_backup_mode";
const THEME: &str = "theme";
const WRITE_REKORDBOX_DB: &str = "write_rekordbox_db";
const WRITE_ENGINE_DB: &str = "write_engine_db";
const UPDATE_MODE: &str = "update_mode";
const UPDATE_MODES: &[&str] = &["auto", "notify", "off"];
const SKIPPED_UPDATE: &str = "skipped_update";
const WAVEFORM_STYLE: &str = "waveform_style";
const WAVEFORM_STYLES: &[&str] = &["blue", "triband", "rgb"];
const PLAYER_LAYOUT: &str = "player_layout";
const PLAYER_LAYOUTS: &[&str] = &["simple", "single", "double"];
const EQ_CONTROLS: &str = "eq_controls";
const EQ_CONTROL_KINDS: &[&str] = &["knobs", "buttons"];
const MIXER_MODEL: &str = "mixer_model";
const PLAYER_START: &str = "player_start";
const PLAYER_STARTS: &[&str] = &["maximized", "minimized", "remember"];
// Stored under a new key: before 0.1.4 every settings save wrote "off" for
// it, which would otherwise hide the new default (on) from existing users.
const PLAYER_MINIMIZE_ELSEWHERE: &str = "minimize_other_screens";
const PLAYER_MINIMIZED: &str = "player_minimized";
const SHOW_ARTWORK: &str = "show_artwork";
// Since 0.1.5 (default 24 px). Before, every settings save wrote the old
// default (28) as if chosen; only a different size is carried over.
const ROW_HEIGHT: &str = "list_row_height";
const OLD_ROW_HEIGHT: &str = "row_height";
const ROW_HEIGHT_DEFAULT: u32 = 24;
const AUDIO_OUTPUT: &str = "audio_output";
const LIBRARY_LAYOUT: &str = "library_layout";
const ROW_HEIGHTS: std::ops::RangeInclusive<u32> = 18..=40;
const THEMES: &[&str] = &["dark", "light", "gray", "contrast", "winamp"];

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> CmdResult<Settings> {
    let lib = locked(&state)?;
    let mode = match lib.setting(FILE_BACKUP_MODE)?.as_deref() {
        Some("full") => krate_core::backup::files::Mode::Full,
        _ => krate_core::backup::files::Mode::Tags,
    };
    let theme = lib
        .setting(THEME)?
        .filter(|t| THEMES.contains(&t.as_str()))
        .unwrap_or_else(|| "dark".to_string());
    // On unless turned off.
    let write_rekordbox_db = lib.setting(WRITE_REKORDBOX_DB)?.as_deref() != Some("0");
    let write_engine_db = lib.setting(WRITE_ENGINE_DB)?.as_deref() != Some("0");
    let update_mode = lib
        .setting(UPDATE_MODE)?
        .filter(|m| UPDATE_MODES.contains(&m.as_str()))
        .unwrap_or_else(|| "notify".to_string());
    let skipped_update = lib.setting(SKIPPED_UPDATE)?.unwrap_or_default();
    let waveform_style = lib
        .setting(WAVEFORM_STYLE)?
        .filter(|s| WAVEFORM_STYLES.contains(&s.as_str()))
        .unwrap_or_else(|| "blue".to_string());
    let player_layout = lib
        .setting(PLAYER_LAYOUT)?
        .filter(|s| PLAYER_LAYOUTS.contains(&s.as_str()))
        .unwrap_or_else(|| "single".to_string());
    let eq_controls = lib
        .setting(EQ_CONTROLS)?
        .filter(|s| EQ_CONTROL_KINDS.contains(&s.as_str()))
        .unwrap_or_else(|| "knobs".to_string());
    let mixer_model = saved_mixer_model(&lib)?.id.to_string();
    let player_start = lib
        .setting(PLAYER_START)?
        .filter(|s| PLAYER_STARTS.contains(&s.as_str()))
        .unwrap_or_else(|| "maximized".to_string());
    // On unless turned off.
    let player_minimize_elsewhere = lib.setting(PLAYER_MINIMIZE_ELSEWHERE)?.as_deref() != Some("0");
    let player_minimized = lib.setting(PLAYER_MINIMIZED)?.as_deref() == Some("1");
    // On unless turned off.
    let show_artwork = lib.setting(SHOW_ARTWORK)?.as_deref() != Some("0");
    let parse = |v: Option<String>| {
        v.and_then(|v| v.parse::<u32>().ok())
            .filter(|h| ROW_HEIGHTS.contains(h))
    };
    let row_height = match parse(lib.setting(ROW_HEIGHT)?) {
        Some(h) => h,
        None => parse(lib.setting(OLD_ROW_HEIGHT)?)
            .filter(|h| *h != 28)
            .unwrap_or(ROW_HEIGHT_DEFAULT),
    };
    let audio_output = lib.setting(AUDIO_OUTPUT)?.unwrap_or_default();
    let library_layout = lib.setting(LIBRARY_LAYOUT)?.unwrap_or_default();
    Ok(Settings {
        file_backup_mode: mode,
        theme,
        write_rekordbox_db,
        write_engine_db,
        update_mode,
        skipped_update,
        waveform_style,
        player_layout,
        eq_controls,
        mixer_model,
        player_start,
        player_minimize_elsewhere,
        player_minimized,
        show_artwork,
        row_height,
        audio_output,
        library_layout,
    })
}

fn saved_mixer_model(lib: &Library) -> CmdResult<&'static krate_core::audio::eq::MixerModel> {
    use krate_core::audio::eq;
    let id = lib.setting(MIXER_MODEL)?;
    Ok(id
        .as_deref()
        .and_then(eq::model)
        .or_else(|| eq::model(eq::DEFAULT_MODEL))
        .unwrap_or(&eq::MODELS[0]))
}

#[tauri::command]
pub fn set_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    let value = match settings.file_backup_mode {
        krate_core::backup::files::Mode::Full => "full",
        krate_core::backup::files::Mode::Tags => "tags",
    };
    if !PLAYER_LAYOUTS.contains(&settings.player_layout.as_str()) {
        return Err(CommandError(format!(
            "unknown player layout {:?}",
            settings.player_layout
        )));
    }
    if !WAVEFORM_STYLES.contains(&settings.waveform_style.as_str()) {
        return Err(CommandError(format!(
            "unknown waveform style {:?}",
            settings.waveform_style
        )));
    }
    if settings.library_layout.len() > 16_384 {
        return Err(CommandError("library layout is too large".into()));
    }
    if !PLAYER_STARTS.contains(&settings.player_start.as_str()) {
        return Err(CommandError(format!(
            "unknown player start {:?}",
            settings.player_start
        )));
    }
    if !EQ_CONTROL_KINDS.contains(&settings.eq_controls.as_str()) {
        return Err(CommandError(format!(
            "unknown EQ controls {:?}",
            settings.eq_controls
        )));
    }
    let Some(model) = krate_core::audio::eq::model(&settings.mixer_model) else {
        return Err(CommandError(format!(
            "unknown mixer model {:?}",
            settings.mixer_model
        )));
    };
    if !UPDATE_MODES.contains(&settings.update_mode.as_str()) {
        return Err(CommandError(format!(
            "unknown update mode {:?}",
            settings.update_mode
        )));
    }
    if !THEMES.contains(&settings.theme.as_str()) {
        return Err(CommandError(format!("unknown theme {:?}", settings.theme)));
    }
    let mut lib = locked(&state)?;
    lib.set_setting(FILE_BACKUP_MODE, value)?;
    let flag = |on: bool| if on { "1" } else { "0" };
    lib.set_setting(WRITE_REKORDBOX_DB, flag(settings.write_rekordbox_db))?;
    lib.set_setting(WRITE_ENGINE_DB, flag(settings.write_engine_db))?;
    lib.set_setting(UPDATE_MODE, &settings.update_mode)?;
    lib.set_setting(SKIPPED_UPDATE, &settings.skipped_update)?;
    lib.set_setting(WAVEFORM_STYLE, &settings.waveform_style)?;
    lib.set_setting(PLAYER_LAYOUT, &settings.player_layout)?;
    lib.set_setting(EQ_CONTROLS, &settings.eq_controls)?;
    lib.set_setting(MIXER_MODEL, model.id)?;
    lib.set_setting(PLAYER_START, &settings.player_start)?;
    lib.set_setting(
        PLAYER_MINIMIZE_ELSEWHERE,
        flag(settings.player_minimize_elsewhere),
    )?;
    lib.set_setting(PLAYER_MINIMIZED, flag(settings.player_minimized))?;
    lib.set_setting(SHOW_ARTWORK, flag(settings.show_artwork))?;
    lib.set_setting(
        ROW_HEIGHT,
        &settings
            .row_height
            .clamp(*ROW_HEIGHTS.start(), *ROW_HEIGHTS.end())
            .to_string(),
    )?;
    lib.set_setting(THEME, &settings.theme)?;
    let output_changed = lib.setting(AUDIO_OUTPUT)?.unwrap_or_default() != settings.audio_output;
    lib.set_setting(AUDIO_OUTPUT, &settings.audio_output)?;
    lib.set_setting(LIBRARY_LAYOUT, &settings.library_layout)?;
    drop(lib);
    if let Ok(mut guard) = state.engine.lock() {
        if output_changed {
            // A new output needs a new engine; it starts on next use (the
            // UI reloads the decks).
            *guard = None;
        } else if let Some(engine) = guard.as_ref() {
            // A running engine switches EQ model right away.
            engine.set_mixer_model(model)?;
        }
    }
    Ok(())
}

fn tag_backups_root(app: &AppHandle) -> CmdResult<PathBuf> {
    app.path()
        .app_data_dir()
        .map(|d| d.join("tag-backups"))
        .map_err(|e| CommandError(format!("no app data folder: {e}")))
}

/// The Engine library to keep in step with tag changes: the one being
/// tidied if it's an Engine library, else this computer's default one.
fn engine_for(source: &SourceSpec) -> Option<PathBuf> {
    match source {
        SourceSpec::EngineDj { path: Some(p) } => Some(PathBuf::from(p)),
        _ => engine_dj::detect(),
    }
}

/// The Rekordbox database to write tag changes into: the one being tidied
/// if it's a Rekordbox library, else this computer's default one.
fn rekordbox_for(source: &SourceSpec) -> Option<PathBuf> {
    match source {
        SourceSpec::RekordboxDb { path: Some(p) } => Some(PathBuf::from(p)),
        _ => krate_core::parsers::rekordbox_db::detect().map(|l| l.db_path),
    }
}

/// Write the given changes (already filtered to what the user selected)
/// into the audio files, Engine DJ and (if enabled) Rekordbox. Emits
/// `apply-progress`.
#[tauri::command]
pub async fn cleanup_apply(
    app: AppHandle,
    source: SourceSpec,
    fixes: Vec<TrackFix>,
    label: String,
) -> CmdResult<krate_core::cleanup::apply::ChangeSet> {
    if matches!(source, SourceSpec::RekordboxXml { .. }) {
        return Err(CommandError(
            "Tidy doesn't change Rekordbox XML libraries".into(),
        ));
    }
    let root = tag_backups_root(&app)?;
    let backups = backups_root(&app)?;
    let settings = get_settings(app.state::<AppState>())?;
    let mode = settings.file_backup_mode;
    let write_rekordbox = settings.write_rekordbox_db;
    let write_engine = settings.write_engine_db;
    let stop = app.state::<AppState>().apply_stop.clone();
    stop.store(KEEP_GOING, Ordering::SeqCst);
    blocking(move || {
        // Never touch library files on external drives (USB sticks).
        if let Some(f) = fixes.iter().find(|f| f.location.starts_with("/Volumes/")) {
            return Err(CommandError(format!(
                "{} is on an external drive; Tidy only changes files on this computer",
                f.location
            )));
        }
        let engine_dir = if write_engine {
            engine_for(&source)
        } else {
            None
        };
        // Refuse before changing any file if Engine has these tracks but is
        // open: files and Engine must not end up out of step.
        if let Some(dir) = &engine_dir {
            let locations: Vec<String> = fixes.iter().map(|f| f.location.clone()).collect();
            if convert::engine_dj::count_tracks(dir, &locations).unwrap_or(0) > 0
                && convert::engine_dj::is_engine_running()
            {
                return Err(CommandError(
                    "Engine DJ is open. Close it so Krate can update it too, then apply again."
                        .into(),
                ));
            }
        }
        let rekordbox_db = if write_rekordbox {
            rekordbox_for(&source)
        } else {
            None
        };
        if let Some(db) = &rekordbox_db {
            let locations: Vec<String> = fixes.iter().map(|f| f.location.clone()).collect();
            if convert::rekordbox_db::count_tracks(db, &locations).unwrap_or(0) > 0
                && rbox_running()
            {
                return Err(CommandError(
                    "Rekordbox is open. Close it so Krate can update it too, then apply again. \
                     (Or turn off writing to Rekordbox in Settings and use Reload Tag.)"
                        .into(),
                ));
            }
        }
        let targets = || krate_core::cleanup::apply::Targets {
            engine: engine_dir
                .as_deref()
                .map(|dir| krate_core::cleanup::apply::EngineTarget {
                    library_dir: dir,
                    backups_root: &backups,
                }),
            rekordbox: rekordbox_db.as_deref().map(|db| {
                krate_core::cleanup::apply::RekordboxTarget {
                    db_path: db,
                    backups_root: &backups,
                }
            }),
        };
        let mut last = std::time::Instant::now();
        let set = krate_core::cleanup::apply::apply(
            &fixes,
            &label,
            mode,
            &root,
            targets(),
            |done, total| {
                if done == total || last.elapsed().as_millis() >= 100 {
                    last = std::time::Instant::now();
                    let _ = app.emit("apply-progress", Progress { done, total });
                }
            },
            || stop.load(Ordering::SeqCst) != KEEP_GOING,
        )?;
        if stop.load(Ordering::SeqCst) == STOP_AND_UNDO {
            krate_core::cleanup::apply::undo(&set, targets())?;
            // Re-read it, now marked as undone.
            let undone = krate_core::cleanup::apply::list(&root)?
                .into_iter()
                .find(|s| s.dir == set.dir)
                .unwrap_or(set);
            return Ok(undone);
        }
        Ok(set)
    })
    .await
}

/// Which DJ apps are open right now (for the status bar).
#[tauri::command]
pub async fn running_apps() -> CmdResult<krate_core::apps::Running> {
    blocking(|| Ok(krate_core::apps::running())).await
}

/// Ask a running Tidy apply to stop after the current file; with `undo`,
/// also restore the files it already changed.
#[tauri::command]
pub fn stop_apply(state: State<'_, AppState>, undo: bool) {
    state
        .apply_stop
        .store(if undo { STOP_AND_UNDO } else { STOP }, Ordering::SeqCst);
}

/// All change sets (each Apply), newest first.
#[tauri::command]
pub async fn list_change_sets(
    app: AppHandle,
) -> CmdResult<Vec<krate_core::cleanup::apply::ChangeSet>> {
    let root = tag_backups_root(&app)?;
    blocking(move || Ok(krate_core::cleanup::apply::list(&root)?)).await
}

/// Undo a change set: restore its files byte-for-byte and put the old
/// values back into Engine DJ.
#[tauri::command]
pub async fn undo_change_set(
    app: AppHandle,
    dir: String,
) -> CmdResult<krate_core::cleanup::apply::Undone> {
    let root = tag_backups_root(&app)?;
    let backups = backups_root(&app)?;
    blocking(move || {
        let set = krate_core::cleanup::apply::list(&root)?
            .into_iter()
            .find(|s| s.dir.as_os_str() == dir.as_str())
            .ok_or_else(|| CommandError("change set not found".into()))?;
        let engine_dir = set.engine.as_ref().map(|e| e.library_dir.clone());
        if engine_dir.is_some() && convert::engine_dj::is_engine_running() {
            return Err(CommandError(
                "Engine DJ is open. Close it so Krate can undo its changes too.".into(),
            ));
        }
        let rekordbox_db = set
            .rekordbox
            .as_ref()
            .filter(|r| r.tracks_updated > 0)
            .map(|r| r.library_dir.clone());
        if rekordbox_db.is_some() && rbox_running() {
            return Err(CommandError(
                "Rekordbox is open. Close it so Krate can undo its changes there too.".into(),
            ));
        }
        let targets = krate_core::cleanup::apply::Targets {
            engine: engine_dir
                .as_deref()
                .map(|dir| krate_core::cleanup::apply::EngineTarget {
                    library_dir: dir,
                    backups_root: &backups,
                }),
            rekordbox: rekordbox_db.as_deref().map(|db| {
                krate_core::cleanup::apply::RekordboxTarget {
                    db_path: db,
                    backups_root: &backups,
                }
            }),
        };
        Ok(krate_core::cleanup::apply::undo(&set, targets)?)
    })
    .await
}

// ---------------------------------------------------------------------------
// USB sticks
// ---------------------------------------------------------------------------

/// Mounted drives with a Rekordbox export or Engine DJ library.
#[tauri::command]
pub async fn usb_sticks() -> CmdResult<Vec<krate_core::usb::Stick>> {
    blocking(|| Ok(krate_core::usb::detect())).await
}

#[derive(Debug, Clone, Serialize)]
struct UsbProgress {
    stage: String,
    done: usize,
    total: usize,
}

/// Check a stick (read-only). Emits `usb-progress`.
#[tauri::command]
pub async fn usb_check(app: AppHandle, root: String) -> CmdResult<krate_core::usb::UsbReport> {
    blocking(move || {
        let mut last = std::time::Instant::now();
        Ok(krate_core::usb::check(
            Path::new(&root),
            |stage, done, total| {
                if done == total || last.elapsed().as_millis() >= 100 {
                    last = std::time::Instant::now();
                    let _ = app.emit(
                        "usb-progress",
                        UsbProgress {
                            stage: stage.to_string(),
                            done,
                            total,
                        },
                    );
                }
            },
        )?)
    })
    .await
}

/// Delete the chosen kinds of junk from a stick.
#[tauri::command]
pub async fn usb_remove_junk(
    root: String,
    kinds: Vec<krate_core::usb::JunkKind>,
) -> CmdResult<krate_core::usb::Removed> {
    blocking(move || {
        Ok(krate_core::usb::remove_junk(
            Path::new(&root),
            &kinds,
            rbox_running(),
        )?)
    })
    .await
}

// ---------------------------------------------------------------------------
// Playback
// ---------------------------------------------------------------------------

/// A track loaded into a deck: its cues/grid on the decoded audio's
/// timeline, length, and the detail waveform for drawing.
#[derive(Debug, Clone, Serialize)]
pub struct DeckLoaded {
    pub track: krate_core::library::PlaybackTrack,
    pub duration_ms: f64,
    /// Peak level per 1/150 s (0-255).
    pub detail: Vec<u8>,
    /// The same for bass, mids and highs (each scaled to its own peak).
    pub bands: [Vec<u8>; 3],
}

fn with_engine<T>(
    state: &AppState,
    f: impl FnOnce(&krate_core::audio::engine::Engine) -> krate_core::Result<T>,
) -> CmdResult<T> {
    let mut guard = state
        .engine
        .lock()
        .map_err(|_| CommandError("audio engine unavailable".into()))?;
    if guard.is_none() {
        let (model, output) = {
            let lib = locked(state)?;
            (saved_mixer_model(&lib)?, lib.setting(AUDIO_OUTPUT)?)
        };
        let engine =
            krate_core::audio::engine::Engine::start(output.as_deref().filter(|o| !o.is_empty()))?;
        engine.set_mixer_model(model)?;
        *guard = Some(engine);
    }
    Ok(f(guard.as_ref().expect("just started"))?)
}

/// Decode a track and load it into `deck` (paused at the start).
#[tauri::command]
pub async fn deck_load(app: AppHandle, deck: usize, track_id: i64) -> CmdResult<DeckLoaded> {
    blocking(move || {
        let state = app.state::<AppState>();
        let mut track = locked(&state)?.playback_track(track_id)?;
        let path = PathBuf::from(&track.location);
        let audio = krate_core::audio::decode::decode(&path)?;
        // Engine DJ counts MP3 positions without the encoder delay that the
        // decoded audio (like Rekordbox) includes: shift onto our timeline.
        if track.source_kind == krate_core::model::SourceKind::EngineDj
            && let Ok(Some(start)) = krate_core::audio::mp3::inspect(&path)
        {
            let shift = krate_core::audio::mp3::rekordbox_to_engine_offset_samples(&start)
                / audio.sample_rate as f64
                * 1000.0;
            for c in &mut track.cues {
                c.position_ms += shift;
            }
            for l in &mut track.loops {
                l.start_ms += shift;
                l.end_ms += shift;
            }
            for b in &mut track.beatgrid {
                b.position_ms += shift;
            }
        }
        // Cues and grids edited in Krate (already on this timeline) win.
        let edits = locked(&state)?.track_edits(&track.location)?;
        if let Some(cues) = edits.cues {
            track.cues = cues;
            track.edited.cues = true;
        }
        if let Some(grid) = edits.beatgrid {
            track.beatgrid = grid;
            track.edited.beatgrid = true;
        }
        let duration_ms = audio.duration_ms();
        let detail = audio.detail.clone();
        let bands = audio.bands.clone();
        let beats = krate_core::audio::engine::beats_from_grid(&track.beatgrid, duration_ms);
        with_engine(&state, |e| e.load(deck, Arc::new(audio), &beats))?;
        Ok(DeckLoaded {
            track,
            duration_ms,
            detail,
            bands,
        })
    })
    .await
}

/// A track's embedded cover image as raw bytes (empty if none), for the
/// player. Fetched separately so loading a track isn't slowed down.
#[tauri::command]
pub async fn track_artwork(app: AppHandle, track_id: i64) -> CmdResult<tauri::ipc::Response> {
    blocking(move || {
        let state = app.state::<AppState>();
        let location = locked(&state)?.playback_track(track_id)?.location;
        let bytes = krate_core::audio::artwork::embedded(Path::new(&location)).unwrap_or_default();
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
}

/// Save the cues and beatgrid edited in Krate for a track's audio file
/// (None = use the DJ library's own again). Only Krate's database changes.
#[tauri::command]
pub fn track_edits_save(
    state: State<'_, AppState>,
    track_id: i64,
    edits: krate_core::library::TrackEdits,
) -> CmdResult<()> {
    let mut lib = locked(&state)?;
    let location = lib.playback_track(track_id)?.location;
    Ok(lib.save_track_edits(&location, &edits)?)
}

/// A deck's track got a new beatgrid: sync follows it from now on.
#[tauri::command]
pub fn deck_set_grid(
    state: State<'_, AppState>,
    deck: usize,
    grid: Vec<krate_core::model::BeatMarker>,
    duration_ms: f64,
) -> CmdResult<()> {
    let beats = krate_core::audio::engine::beats_from_grid(&grid, duration_ms);
    with_engine(&state, |e| e.set_beats(deck, beats))
}

#[tauri::command]
pub fn deck_play(state: State<'_, AppState>, deck: usize) -> CmdResult<()> {
    with_engine(&state, |e| e.play(deck))
}

#[tauri::command]
pub fn deck_pause(state: State<'_, AppState>, deck: usize) -> CmdResult<()> {
    with_engine(&state, |e| e.pause(deck))
}

#[tauri::command]
pub fn deck_seek(state: State<'_, AppState>, deck: usize, position_ms: f64) -> CmdResult<()> {
    with_engine(&state, |e| e.seek(deck, position_ms))
}

#[tauri::command]
pub fn deck_set_volume(state: State<'_, AppState>, deck: usize, volume: f32) -> CmdResult<()> {
    with_engine(&state, |e| e.set_volume(deck, volume))
}

#[tauri::command]
pub fn deck_set_tempo(state: State<'_, AppState>, deck: usize, tempo: f64) -> CmdResult<()> {
    with_engine(&state, |e| e.set_tempo(deck, tempo))
}

/// Hold a nudge: -1 slower, 1 faster, 0 let go.
#[tauri::command]
pub fn deck_nudge(state: State<'_, AppState>, deck: usize, direction: f64) -> CmdResult<()> {
    with_engine(&state, |e| e.nudge(deck, direction))
}

#[tauri::command]
pub fn deck_set_keylock(state: State<'_, AppState>, deck: usize, on: bool) -> CmdResult<()> {
    with_engine(&state, |e| e.set_keylock(deck, on))
}

#[tauri::command]
pub fn deck_set_key_shift(
    state: State<'_, AppState>,
    deck: usize,
    semitones: f64,
) -> CmdResult<()> {
    with_engine(&state, |e| e.set_key_shift(deck, semitones))
}

#[tauri::command]
pub fn deck_set_sync(state: State<'_, AppState>, deck: usize, on: bool) -> CmdResult<()> {
    with_engine(&state, |e| e.set_sync(deck, on))
}

#[tauri::command]
pub fn deck_set_master(state: State<'_, AppState>, deck: Option<usize>) -> CmdResult<()> {
    with_engine(&state, |e| e.set_master(deck))
}

/// EQ knob `band` (from the top) at -1..1.
#[tauri::command]
pub fn deck_set_eq(
    state: State<'_, AppState>,
    deck: usize,
    band: usize,
    knob: f64,
) -> CmdResult<()> {
    with_engine(&state, |e| e.set_eq(deck, band, knob))
}

#[derive(Debug, Clone, Serialize)]
pub struct MixerBand {
    pub label: &'static str,
    /// Turning fully left silences the band.
    pub kill: bool,
    pub cut_db: Option<f64>,
    pub boost_db: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MixerModelInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
    pub bands: Vec<MixerBand>,
}

/// The audio outputs to choose from in Settings.
#[tauri::command]
pub async fn audio_outputs() -> CmdResult<Vec<krate_core::audio::engine::OutputDevice>> {
    blocking(|| Ok(krate_core::audio::engine::output_devices())).await
}

/// The mixers whose EQ the decks can model.
#[tauri::command]
pub fn mixer_models() -> Vec<MixerModelInfo> {
    krate_core::audio::eq::MODELS
        .iter()
        .map(|m| MixerModelInfo {
            id: m.id,
            name: m.name,
            note: m.note,
            bands: m
                .bands
                .iter()
                .map(|b| MixerBand {
                    label: b.label,
                    kill: b.cut_db.is_none(),
                    cut_db: b.cut_db,
                    boost_db: b.boost_db,
                })
                .collect(),
        })
        .collect()
}

#[tauri::command]
pub fn deck_scratch_start(state: State<'_, AppState>, deck: usize) -> CmdResult<()> {
    with_engine(&state, |e| e.scratch_start(deck))
}

#[tauri::command]
pub fn deck_scratch_move(
    state: State<'_, AppState>,
    deck: usize,
    position_ms: f64,
) -> CmdResult<()> {
    with_engine(&state, |e| e.scratch_move(deck, position_ms))
}

#[tauri::command]
pub fn deck_scratch_end(state: State<'_, AppState>, deck: usize) -> CmdResult<()> {
    with_engine(&state, |e| e.scratch_end(deck))
}

/// Is the audio output running? (None: the engine hasn't started yet.)
#[tauri::command]
pub fn audio_status(
    state: State<'_, AppState>,
) -> CmdResult<Option<krate_core::audio::engine::AudioStatus>> {
    let guard = state
        .engine
        .lock()
        .map_err(|_| CommandError("audio engine unavailable".into()))?;
    Ok(guard.as_ref().map(|e| e.status()))
}

/// Every deck's position and play state (polled by the UI while playing).
#[tauri::command]
pub fn decks_state(
    state: State<'_, AppState>,
) -> CmdResult<Vec<krate_core::audio::engine::DeckState>> {
    let guard = state
        .engine
        .lock()
        .map_err(|_| CommandError("audio engine unavailable".into()))?;
    let Some(engine) = guard.as_ref() else {
        return Ok(Vec::new());
    };
    (0..krate_core::audio::engine::DECKS)
        .map(|d| Ok(engine.state(d)?))
        .collect()
}
