//! Analysis feature: finds the tempo and beatgrid of tracks added to
//! OpenCrate's own library, in the background, one track at a time.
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
use std::sync::atomic::{AtomicBool, Ordering};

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

/// What the Analysis settings page shows.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct AnalysisSettings {
    /// Analyse tracks by itself when they're added (and at startup).
    pub auto: bool,
    /// While auto analysis is on, wait for the power adapter.
    pub pause_on_battery: bool,
}

fn read_settings(lib: &krate_core::library::Library) -> AnalysisSettings {
    AnalysisSettings {
        auto: lib.setting(AUTO_KEY).ok().flatten().as_deref() != Some("0"),
        pause_on_battery: lib.setting(BATTERY_KEY).ok().flatten().as_deref() == Some("1"),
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

/// Analyse what's waiting; returns how many tracks were done.
fn work(app: &AppHandle) -> Result<usize, String> {
    let state = app.state::<AppState>();
    // The next track to analyse and how many are allowed now: all that
    // wait when automatic analysis is on (and the power is right), else
    // only the ones the user asked for.
    let next = || -> Result<(Option<krate_core::library::PendingTrack>, usize), String> {
        let lib = state
            .library
            .lock()
            .map_err(|_| "the library is unavailable".to_string())?;
        let settings = read_settings(&lib);
        let everything = settings.auto && !(settings.pause_on_battery && on_battery());
        if everything {
            let first = lib.own_pending_analysis(1).map_err(|e| e.to_string())?;
            let count = lib.own_pending_count().map_err(|e| e.to_string())?;
            return Ok((first.into_iter().next(), count));
        }
        let asked = ASKED.lock().map_err(|_| "busy".to_string())?;
        let Some(asked) = asked.as_ref().filter(|a| !a.is_empty()) else {
            return Ok((None, 0));
        };
        let waiting: Vec<_> = lib
            .own_pending_analysis(100_000)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|t| asked.contains(&t.id))
            .collect();
        let count = waiting.len();
        Ok((waiting.into_iter().next(), count))
    };
    if next()?.0.is_none() {
        return Ok(0);
    }
    // Not packaged for download yet (ROADMAP M3b), so without the module
    // nothing is analysed and nothing is said: the tracks stay queued.
    let Some((program, model_file)) = module_files(app) else {
        log::debug!("analysis skipped: the Analysis module isn't installed");
        return Ok(0);
    };
    let mut model = ModuleModel::start(&program, Some(&model_file)).map_err(|e| e.to_string())?;
    log::info!("analysis started with {}", program.display());
    let (mut done, mut last_refresh) = (0usize, std::time::Instant::now());
    loop {
        let (track, waiting) = next()?;
        let Some(track) = track else { break };
        if STOP.load(Ordering::SeqCst) {
            let mut lib = state
                .library
                .lock()
                .map_err(|_| "the library is unavailable".to_string())?;
            // Everything that was waiting, asked for or not, leaves the queue.
            lib.own_skip_pending("stopped by you")
                .map_err(|e| e.to_string())?;
            if let Ok(mut asked) = ASKED.lock() {
                *asked = None;
            }
            break;
        }
        let total = done + waiting;
        let _ = app.emit(
            "analysis-progress",
            Progress {
                done,
                total,
                title: track.title.clone(),
            },
        );
        let started = std::time::Instant::now();
        let result = analyse::analyse(std::path::Path::new(&track.location), &mut model);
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
        done += 1;
        if let Ok(mut asked) = ASKED.lock()
            && let Some(asked) = asked.as_mut()
        {
            asked.remove(&track.id);
        }
        // The lists show the new tempo; not after every single track.
        if last_refresh.elapsed().as_secs() >= 2 {
            last_refresh = std::time::Instant::now();
            let _ = app.emit("analysis-changed", ());
        }
        // The module stopping (killed, crashed) ends the run: the rest
        // stays queued for the next one.
        if let Err(e) = &result
            && e.to_string().contains("beat analysis module stopped")
        {
            return Err(e.to_string());
        }
    }
    let _ = app.emit("analysis-changed", ());
    Ok(done)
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
    }
    log::info!(
        "analysis settings: auto {}, pause on battery {}",
        settings.auto,
        settings.pause_on_battery
    );
    kick(app);
    Ok(())
}
