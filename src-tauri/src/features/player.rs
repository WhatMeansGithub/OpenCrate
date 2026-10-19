//! Player feature: decks, mixing, EQ, cue and grid editing.

use std::path::PathBuf;
use std::sync::Arc;

use krate_core::library::Library;
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::features::settings::*;
use crate::state::*;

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

pub(crate) fn with_engine<T>(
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

pub(crate) fn saved_mixer_model(
    lib: &Library,
) -> CmdResult<&'static krate_core::audio::eq::MixerModel> {
    use krate_core::audio::eq;
    let id = lib.setting(MIXER_MODEL)?;
    Ok(id
        .as_deref()
        .and_then(eq::model)
        .or_else(|| eq::model(eq::DEFAULT_MODEL))
        .unwrap_or(&eq::MODELS[0]))
}

/// The mixer model id if Krate knows it (Settings → Player & mixer).
pub(crate) fn check_mixer_model(id: &str) -> CmdResult<String> {
    krate_core::audio::eq::model(id)
        .map(|m| m.id.to_string())
        .ok_or_else(|| CommandError(format!("unknown mixer model {id:?}")))
}

/// After settings were saved: a new audio output needs a new engine (it
/// starts on next use; the UI reloads the decks); otherwise a running
/// engine switches EQ model right away.
pub(crate) fn settings_saved(
    state: &AppState,
    mixer_model: &str,
    output_changed: bool,
) -> CmdResult<()> {
    if let Ok(mut guard) = state.engine.lock() {
        if output_changed {
            *guard = None;
        } else if let (Some(engine), Some(model)) =
            (guard.as_ref(), krate_core::audio::eq::model(mixer_model))
        {
            engine.set_mixer_model(model)?;
        }
    }
    Ok(())
}

/// Saving a track's Krate edits into Engine DJ: which library, and what
/// would change.
#[derive(Debug, Clone, Serialize)]
pub struct EnginePreview {
    pub library: String,
    pub summary: krate_core::convert::engine_dj::EditsSummary,
}

/// The track's edits as Engine writer input (None if it has no edits).
fn engine_edit(
    state: &AppState,
    track_id: i64,
) -> CmdResult<krate_core::convert::engine_dj::PerformanceEdit> {
    let lib = locked(state)?;
    let location = lib.playback_track(track_id)?.location;
    let edits = lib.track_edits(&location)?;
    if edits.cues.is_none() && edits.beatgrid.is_none() {
        return Err(CommandError(
            "This track has no edits made in Krate.".into(),
        ));
    }
    Ok(krate_core::convert::engine_dj::PerformanceEdit {
        location,
        cues: edits.cues,
        beatgrid: edits.beatgrid,
    })
}

fn engine_library() -> CmdResult<PathBuf> {
    krate_core::parsers::engine_dj::detect()
        .ok_or_else(|| CommandError("No Engine DJ library found on this computer.".into()))
}

/// Preview saving a track's cue and grid edits into Engine DJ. Read-only.
#[tauri::command]
pub async fn engine_edits_preview(app: AppHandle, track_id: i64) -> CmdResult<EnginePreview> {
    blocking(move || {
        let edit = engine_edit(&app.state::<AppState>(), track_id)?;
        let dir = engine_library()?;
        let summary = krate_core::convert::engine_dj::plan_edits(&dir, &[edit])?;
        Ok(EnginePreview {
            library: dir.to_string_lossy().into_owned(),
            summary,
        })
    })
    .await
}

/// Save the previewed edits into Engine DJ (backed up first; Engine DJ
/// must be closed).
#[tauri::command]
pub async fn engine_edits_apply(
    app: AppHandle,
    track_id: i64,
    expected: krate_core::convert::engine_dj::EditsSummary,
) -> CmdResult<krate_core::convert::engine_dj::EditsSummary> {
    let root = backups_root(&app)?;
    blocking(move || {
        let edit = engine_edit(&app.state::<AppState>(), track_id)?;
        let dir = engine_library()?;
        let target = krate_core::backup::Target::EngineDj {
            library_dir: dir.clone(),
        };
        let proof = krate_core::backup::create(&target, &root, "before saving Krate edits")?;
        let summary =
            krate_core::convert::engine_dj::apply_edits(&dir, &[edit], &expected, &proof, &root)?;
        // Housekeeping; a failure here mustn't fail the save.
        let _ = krate_core::backup::prune(&target, &root, BACKUPS_TO_KEEP);
        Ok(summary)
    })
    .await
}
