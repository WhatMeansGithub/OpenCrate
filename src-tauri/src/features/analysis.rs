//! Analysis feature: finds the tempo and beatgrid of tracks added to
//! OpenCrate's own library, in the background (one or more tracks at a
//! time: Settings → Analysis).
//!
//! The listening is `krate_core::analysis::analyse` (the Beat This! model
//! in the beat analysis module, a separate program); this file runs it:
//! at startup, whenever music is added (the library feature says so with
//! the `library-music-added` event, so the features stay independent) and
//! when the user asks for a track to be analysed again. Results go into
//! OpenCrate's database (`Library::own_save_analysis`); the window hears
//! about progress through `analysis-*` events.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use krate_core::analysis::analyse::{self, ModuleModel};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Listener, Manager};

use crate::state::*;

/// The module's id in the catalogue (`modules.json`) and its folder name.
pub const MODULE_ID: &str = "beat-analysis";

static RUNNING: AtomicBool = AtomicBool::new(false);
/// The user pressed stop: the worker ends after the track it's on.
static STOP: AtomicBool = AtomicBool::new(false);

/// Settings → Analysis. Stored under these keys in OpenCrate's database.
const AUTO_KEY: &str = "analysis_auto";
const BATTERY_KEY: &str = "analysis_pause_on_battery";
const WORKERS_KEY: &str = "analysis_workers";

/// What the Analysis settings page shows.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct AnalysisSettings {
    /// Analyse tracks by itself when they're added (and at startup).
    pub auto: bool,
    /// While auto analysis is on, wait for the power adapter.
    pub pause_on_battery: bool,
    /// How many songs are analysed at once (each in its own process).
    #[serde(default = "default_workers")]
    pub workers: usize,
}

fn hardware() -> &'static krate_core::hardware::Hardware {
    static HARDWARE: std::sync::OnceLock<krate_core::hardware::Hardware> =
        std::sync::OnceLock::new();
    HARDWARE.get_or_init(krate_core::hardware::detect)
}

fn default_workers() -> usize {
    hardware().recommended
}

fn max_workers() -> usize {
    hardware().max
}

/// What this computer can do, for the Analysis settings page.
#[tauri::command]
pub fn analysis_hardware() -> krate_core::hardware::Hardware {
    hardware().clone()
}

fn read_settings(lib: &krate_core::library::Library) -> AnalysisSettings {
    AnalysisSettings {
        auto: lib.setting(AUTO_KEY).ok().flatten().as_deref() != Some("0"),
        pause_on_battery: lib.setting(BATTERY_KEY).ok().flatten().as_deref() == Some("1"),
        workers: lib
            .setting(WORKERS_KEY)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or_else(default_workers)
            .clamp(1, max_workers()),
    }
}

/// Tracks the user asked for with "Analyze": they're analysed even when
/// automatic analysis is off or the computer is on battery.
static ASKED: Mutex<Option<HashSet<i64>>> = Mutex::new(None);

fn on_battery() -> bool {
    let p = krate_core::power::status();
    p.has_battery && !p.plugged_in
}

/// Register for "music was added" and pick up what's waiting from last time.
pub fn start(app: AppHandle) {
    let again = app.clone();
    app.listen("library-music-added", move |_| kick(again.clone()));
    // Another feature needs these songs analysed now (an export that waits
    // for it): the payload is a JSON list of track ids. They're analysed
    // even when automatic analysis is off.
    let asked = app.clone();
    app.listen("analysis-request", move |event| {
        if let Ok(ids) = serde_json::from_str::<Vec<i64>>(event.payload())
            && let Ok(mut set) = ASKED.lock()
        {
            set.get_or_insert_with(HashSet::new).extend(ids);
        }
        kick(asked.clone());
    });
    // A moment after startup, so the window comes first.
    let first = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        kick(first.clone());
        // Waiting for the power adapter: look again now and then (a run
        // that finds nothing allowed to do ends at once).
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            kick(first.clone());
        }
    });
}

/// The module's program and model: the installed module, else the one
/// bundled in the app, else (development builds only) the ones built in
/// this checkout.
fn module_files(app: &AppHandle) -> Option<(PathBuf, PathBuf)> {
    let program_name = if cfg!(windows) {
        "krate-beats.exe"
    } else {
        "krate-beats"
    };
    if let Ok(dir) = data_dir(app)
        && let Some(module) = krate_core::modules::module_dir(&dir.join("modules"), MODULE_ID)
    {
        let (program, model) = (module.join(program_name), module.join("beat_this.onnx"));
        if program.is_file() && model.is_file() {
            return Some((program, model));
        }
    }
    // The copy inside the app (release builds made by scripts/release.sh).
    if let Ok(dir) = app.path().resource_dir() {
        let module = dir.join("beat-analysis");
        let (program, model) = (module.join(program_name), module.join("beat_this.onnx"));
        if program.is_file() && model.is_file() {
            return Some((program, model));
        }
    }
    if cfg!(debug_assertions) {
        // `cargo build --release -p krate-beats`, and the model exported by
        // scripts/analysis/export_beat_this_onnx.py (small0).
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let model = repo.join("test-libraries/bench/beat_this_small0.onnx");
        for profile in ["release", "debug"] {
            let program = repo.join("target").join(profile).join(program_name);
            if program.is_file() && model.is_file() {
                return Some((program, model));
            }
        }
    }
    None
}

#[derive(Clone, Serialize)]
struct Progress {
    done: usize,
    total: usize,
    title: String,
}

/// Start the worker if it isn't running (one at a time; it ends when
/// nothing is waiting).
pub fn kick(app: AppHandle) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    std::thread::spawn(move || {
        // Whether this run got anywhere: only then is another run worth
        // starting (a run that fails at once would fail again, in a loop).
        let mut did_something = true;
        let progressed = match work(&app) {
            Ok(done) => {
                did_something = done > 0;
                done > 0
            }
            Err(e) => {
                log::warn!("analysis stopped: {e}");
                let _ = app.emit("analysis-problem", e);
                false
            }
        };
        RUNNING.store(false, Ordering::SeqCst);
        // Quiet when there was nothing to do (the once-a-minute look).
        if did_something {
            let _ = app.emit("analysis-finished", ());
        }
        // Something may have been added while the last track was finishing.
        let waiting = app
            .state::<AppState>()
            .library
            .lock()
            .ok()
            .and_then(|l| l.own_pending_count().ok())
            .unwrap_or(0);
        if progressed && waiting > 0 {
            kick(app);
        }
    });
}

/// The next track no worker has claimed yet, and how many are waiting in
/// all (including those being analysed right now: `claimed`). Takes the
/// library lock only for this call.
fn next_track(
    app: &AppHandle,
    claimed: &Mutex<HashSet<i64>>,
) -> Result<(Option<krate_core::library::PendingTrack>, usize), String> {
    let state = app.state::<AppState>();
    let lib = state
        .library
        .lock()
        .map_err(|_| "the library is unavailable".to_string())?;
    let settings = read_settings(&lib);
    let in_flight = claimed.lock().map_err(|_| "busy".to_string())?.clone();
    // Allowed now: all that wait when automatic analysis is on (and the
    // power is right), else only the ones the user asked for.
    let everything = settings.auto && !(settings.pause_on_battery && on_battery());
    let (candidates, count) = if everything {
        // Enough rows to get past the ones other workers hold.
        let rows = lib
            .own_pending_analysis(in_flight.len() + 1)
            .map_err(|e| e.to_string())?;
        let count = lib.own_pending_count().map_err(|e| e.to_string())?;
        (rows, count)
    } else {
        let asked = ASKED.lock().map_err(|_| "busy".to_string())?;
        let Some(asked) = asked.as_ref().filter(|a| !a.is_empty()) else {
            return Ok((None, 0));
        };
        let rows: Vec<_> = lib
            .own_pending_analysis(100_000)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|t| asked.contains(&t.id))
            .collect();
        let count = rows.len();
        (rows, count)
    };
    let next = candidates.into_iter().find(|t| !in_flight.contains(&t.id));
    if let Some(t) = &next
        && let Ok(mut claimed) = claimed.lock()
    {
        claimed.insert(t.id);
    }
    Ok((next, count))
}

/// Analyse what's waiting, with the number of workers from the settings
/// (each its own analysis process and track); returns how many tracks were
/// done.
fn work(app: &AppHandle) -> Result<usize, String> {
    let claimed: Mutex<HashSet<i64>> = Mutex::new(HashSet::new());
    if next_track(app, &claimed)?.0.is_none() {
        return Ok(0);
    }
    // That call claimed a track only to look: let it go again.
    if let Ok(mut c) = claimed.lock() {
        c.clear();
    }
    // Not packaged for download yet (ROADMAP M3b), so without the module
    // nothing is analysed and nothing is said: the tracks stay queued.
    let Some((program, model_file)) = module_files(app) else {
        log::debug!("analysis skipped: the Analysis module isn't installed");
        return Ok(0);
    };
    let workers = {
        let state = app.state::<AppState>();
        let lib = state
            .library
            .lock()
            .map_err(|_| "the library is unavailable".to_string())?;
        read_settings(&lib).workers
    };
    // Never more than fit in the memory that is free right now.
    let workers = match krate_core::hardware::workers_that_fit_now() {
        Some(fit) if fit < workers => {
            log::info!(
                "analysis: only {fit} worker(s) fit in the free memory (asked for {workers})"
            );
            fit
        }
        _ => workers,
    };
    let started = std::time::Instant::now();
    let done = AtomicUsize::new(0);
    let failure: Mutex<Option<String>> = Mutex::new(None);
    let last_refresh = Mutex::new(std::time::Instant::now());
    std::thread::scope(|scope| {
        for n in 0..workers {
            let (claimed, done, failure, last_refresh) = (&claimed, &done, &failure, &last_refresh);
            let (program, model_file) = (&program, &model_file);
            scope.spawn(move || {
                let mut model = match ModuleModel::start(program, Some(model_file)) {
                    Ok(m) => m,
                    Err(e) => {
                        // A failed extra worker only means fewer workers.
                        log::warn!("analysis worker {n} couldn't start: {e}");
                        if n == 0
                            && let Ok(mut f) = failure.lock()
                        {
                            *f = Some(e.to_string());
                        }
                        return;
                    }
                };
                log::info!("analysis worker {n} started with {}", program.display());
                if let Err(e) = worker_loop(app, &mut model, claimed, done, last_refresh)
                    && let Ok(mut f) = failure.lock()
                {
                    f.get_or_insert(e);
                }
            });
        }
    });
    let finished = done.load(Ordering::SeqCst);
    log::info!(
        "analysis run: {finished} tracks in {:.1} s with {workers} worker(s)",
        started.elapsed().as_secs_f64()
    );
    // Stopped by the user: everything that was waiting leaves the queue
    // (after the workers finished, so none of them was mid-track).
    if STOP.load(Ordering::SeqCst) {
        let state = app.state::<AppState>();
        let mut lib = state
            .library
            .lock()
            .map_err(|_| "the library is unavailable".to_string())?;
        lib.own_skip_pending("stopped by you")
            .map_err(|e| e.to_string())?;
        if let Ok(mut asked) = ASKED.lock() {
            *asked = None;
        }
    }
    let _ = app.emit("analysis-changed", ());
    match failure.into_inner().ok().flatten() {
        Some(e) => Err(e),
        None => Ok(finished),
    }
}

/// One worker: take the next unclaimed track, analyse it, save it, repeat.
fn worker_loop(
    app: &AppHandle,
    model: &mut ModuleModel,
    claimed: &Mutex<HashSet<i64>>,
    done: &AtomicUsize,
    last_refresh: &Mutex<std::time::Instant>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    loop {
        if STOP.load(Ordering::SeqCst) {
            return Ok(());
        }
        let (track, waiting) = next_track(app, claimed)?;
        let Some(track) = track else {
            return Ok(());
        };
        let total = done.load(Ordering::SeqCst) + waiting;
        let _ = app.emit(
            "analysis-progress",
            Progress {
                done: done.load(Ordering::SeqCst),
                total,
                title: track.title.clone(),
            },
        );
        let started = std::time::Instant::now();
        // The BPM range is read per track, so a change applies at once.
        let range = state
            .library
            .lock()
            .ok()
            .and_then(|lib| lib.setting("bpm_range").ok().flatten())
            .and_then(|v| analyse::parse_bpm_range(&v));
        let result = analyse::analyse_in_range(std::path::Path::new(&track.location), model, range);
        {
            let mut lib = state
                .library
                .lock()
                .map_err(|_| "the library is unavailable".to_string())?;
            match &result {
                Ok(a) if !a.beatgrid.is_empty() => lib.own_save_analysis(
                    track.id,
                    a.bpm,
                    &a.beatgrid,
                    a.key.as_deref(),
                    &a.waveform,
                    None,
                ),
                Ok(a) => lib.own_save_analysis(
                    track.id,
                    None,
                    &[],
                    a.key.as_deref(),
                    &a.waveform,
                    Some("no steady beat found"),
                ),
                Err(e) => lib.own_save_analysis(
                    track.id,
                    None,
                    &[],
                    None,
                    &Default::default(),
                    Some(&e.to_string()),
                ),
            }
            .map_err(|e| e.to_string())?;
        }
        match &result {
            Ok(a) => log::info!(
                "analysed {:?} in {:.1} s: {}, key {}",
                track.title,
                started.elapsed().as_secs_f64(),
                a.bpm
                    .map_or("no steady beat".to_string(), |b| format!("{b:.2} BPM")),
                a.key.as_deref().unwrap_or("-")
            ),
            Err(e) => log::warn!("couldn't analyse {:?}: {e}", track.title),
        }
        done.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut c) = claimed.lock() {
            c.remove(&track.id);
        }
        if let Ok(mut asked) = ASKED.lock()
            && let Some(asked) = asked.as_mut()
        {
            asked.remove(&track.id);
        }
        // The lists show the new tempo; not after every single track.
        if let Ok(mut last) = last_refresh.lock()
            && last.elapsed().as_secs() >= 2
        {
            *last = std::time::Instant::now();
            let _ = app.emit("analysis-changed", ());
        }
        // The module stopping (killed, crashed) ends this worker: the rest
        // stays queued for the next run.
        if let Err(e) = &result
            && e.to_string().contains("beat analysis module stopped")
        {
            return Err(e.to_string());
        }
    }
}

/// Analyse these tracks (again). Only tracks in OpenCrate's own library;
/// returns how many were queued. They're analysed even when automatic
/// analysis is off or waiting for the power adapter.
#[tauri::command]
pub fn analysis_queue(app: AppHandle, track_ids: Vec<i64>) -> CmdResult<usize> {
    let queued = locked(&app.state::<AppState>())?.own_queue_analysis(&track_ids)?;
    if queued > 0 {
        if let Ok(mut asked) = ASKED.lock() {
            asked
                .get_or_insert_with(HashSet::new)
                .extend(track_ids.iter().copied());
        }
        kick(app);
    }
    Ok(queued)
}

/// The user pressed stop on "find missing keys".
static KEYS_STOP: AtomicBool = AtomicBool::new(false);
static KEYS_RUNNING: AtomicBool = AtomicBool::new(false);

/// Find the key of tracks in OpenCrate's own library that have none (only
/// the key: tempo and beatgrid are left alone). Returns how many got one.
/// Stoppable between tracks with `analysis_find_keys_stop`.
#[tauri::command]
pub async fn analysis_find_keys(app: AppHandle) -> CmdResult<usize> {
    if KEYS_RUNNING.swap(true, Ordering::SeqCst) {
        return Err(CommandError("Already looking for keys.".into()));
    }
    KEYS_STOP.store(false, Ordering::SeqCst);
    let result = tauri::async_runtime::spawn_blocking(move || -> CmdResult<usize> {
        let tracks = locked(&app.state::<AppState>())?.own_tracks_without_key()?;
        let mut found = 0;
        for track in &tracks {
            if KEYS_STOP.load(Ordering::SeqCst) {
                break;
            }
            // A file that can't be read is skipped; the rest carry on.
            match analyse::detect_key(std::path::Path::new(&track.location)) {
                Ok(Some(key)) => {
                    locked(&app.state::<AppState>())?.own_set_key_if_empty(track.id, &key)?;
                    found += 1;
                }
                Ok(None) => {}
                Err(e) => log::warn!("key search: couldn't read {:?}: {e}", track.title),
            }
        }
        log::info!(
            "key search: {found} of {} tracks without a key got one",
            tracks.len()
        );
        let _ = app.emit("analysis-changed", ());
        Ok(found)
    })
    .await
    .map_err(|e| CommandError(e.to_string()))?;
    KEYS_RUNNING.store(false, Ordering::SeqCst);
    result
}

#[tauri::command]
pub fn analysis_find_keys_stop() {
    KEYS_STOP.store(true, Ordering::SeqCst);
}

/// Stop analysing: the track in progress finishes, the rest leaves the
/// queue (right-click → Analyze puts tracks back).
#[tauri::command]
pub fn analysis_stop() {
    STOP.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn analysis_get_settings(app: AppHandle) -> CmdResult<AnalysisSettings> {
    let state = app.state::<AppState>();
    let lib = locked(&state)?;
    Ok(read_settings(&lib))
}

/// Save the Analysis settings; turning automatic analysis on starts what's
/// waiting.
#[tauri::command]
pub fn analysis_set_settings(app: AppHandle, settings: AnalysisSettings) -> CmdResult<()> {
    {
        let state = app.state::<AppState>();
        let mut lib = locked(&state)?;
        lib.set_setting(AUTO_KEY, if settings.auto { "1" } else { "0" })?;
        lib.set_setting(
            BATTERY_KEY,
            if settings.pause_on_battery { "1" } else { "0" },
        )?;
        lib.set_setting(
            WORKERS_KEY,
            &settings.workers.clamp(1, max_workers()).to_string(),
        )?;
    }
    log::info!(
        "analysis settings: auto {}, pause on battery {}, {} at once",
        settings.auto,
        settings.pause_on_battery,
        settings.workers.clamp(1, max_workers())
    );
    kick(app);
    Ok(())
}
