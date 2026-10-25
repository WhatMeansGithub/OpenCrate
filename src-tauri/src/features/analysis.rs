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

use std::path::PathBuf;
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

/// Register for "music was added" and pick up what's waiting from last time.
pub fn start(app: AppHandle) {
    let again = app.clone();
    app.listen("library-music-added", move |_| kick(again.clone()));
    // A moment after startup, so the window comes first.
    let first = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(4));
        kick(first);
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
        let progressed = match work(&app) {
            Ok(done) => done > 0,
            Err(e) => {
                log::warn!("analysis stopped: {e}");
                let _ = app.emit("analysis-problem", e);
                false
            }
        };
        RUNNING.store(false, Ordering::SeqCst);
        let _ = app.emit("analysis-finished", ());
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
    let pending = |n: usize| {
        let lib = state
            .library
            .lock()
            .map_err(|_| "the library is unavailable".to_string())?;
        lib.own_pending_analysis(n).map_err(|e| e.to_string())
    };
    if pending(1)?.is_empty() {
        return Ok(0);
    }
    // Not packaged for download yet (ROADMAP M3b), so without the module
    // nothing is analysed and nothing is said: the tracks stay queued.
    let Some((program, model_file)) = module_files(app) else {
        log::info!("analysis skipped: the Analysis module isn't installed");
        return Ok(0);
    };
    let mut model = ModuleModel::start(&program, Some(&model_file)).map_err(|e| e.to_string())?;
    log::info!("analysis started with {}", program.display());
    let (mut done, mut last_refresh) = (0usize, std::time::Instant::now());
    while let Some(track) = pending(1)?.into_iter().next() {
        if STOP.load(Ordering::SeqCst) {
            state
                .library
                .lock()
                .map_err(|_| "the library is unavailable".to_string())?
                .own_skip_pending("stopped by you")
                .map_err(|e| e.to_string())?;
            break;
        }
        let total = done
            + state
                .library
                .lock()
                .map_err(|_| "the library is unavailable".to_string())?
                .own_pending_count()
                .map_err(|e| e.to_string())?;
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
/// returns how many were queued.
#[tauri::command]
pub fn analysis_queue(app: AppHandle, track_ids: Vec<i64>) -> CmdResult<usize> {
    let queued = locked(&app.state::<AppState>())?.own_queue_analysis(&track_ids)?;
    if queued > 0 {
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
