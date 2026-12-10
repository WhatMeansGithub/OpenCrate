//! Player feature: decks, mixing, EQ, cue and grid editing.

use std::path::PathBuf;
use std::sync::Arc;

use krate_core::audio::mp3::Timeline;
use krate_core::library::Library;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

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
        let (model, limiter, output, wanted, curve) = {
            let lib = locked(state)?;
            (
                saved_mixer_model(&lib)?,
                lib.setting(LIMITER)?.as_deref() != Some("0"),
                lib.setting(AUDIO_OUTPUT)?,
                saved_output_settings(&lib)?,
                saved_crossfader_curve(&lib)?,
            )
        };
        let engine = krate_core::audio::engine::Engine::start(
            output.as_deref().filter(|o| !o.is_empty()),
            wanted,
        )?;
        engine.set_mixer_model(model)?;
        engine.set_limiter(limiter)?;
        engine.set_crossfader_curve(curve)?;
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
        // Engine DJ and Traktor count MP3 positions differently from
        // Rekordbox, whose timeline OpenCrate stores positions on: shift
        // onto it.
        use krate_core::audio::mp3;
        use krate_core::model::SourceKind;
        let shift_samples = match track.source_kind {
            SourceKind::EngineDj | SourceKind::EngineUsb => mp3::inspect(&path)
                .ok()
                .flatten()
                .map(|s| mp3::rekordbox_to_engine_offset_samples(&s)),
            SourceKind::TraktorNml => mp3::inspect(&path)
                .ok()
                .flatten()
                .map(|s| -mp3::rekordbox_to_traktor_offset_samples(&s)),
            _ => None,
        };
        if let Some(samples) = shift_samples {
            let shift = samples / audio.sample_rate as f64 * 1000.0;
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
        // Cues and grids edited in OpenCrate (already on that timeline) win.
        let edits = locked(&state)?.track_edits(&track.location)?;
        if let Some(cues) = edits.cues {
            track.cues = cues;
            track.edited.cues = true;
        }
        if let Some(loops) = edits.loops {
            track.loops = loops;
            track.edited.loops = true;
        }
        if let Some(grid) = edits.beatgrid {
            track.beatgrid = grid;
            track.edited.beatgrid = true;
        }
        // Everything above is on the stored (Rekordbox) timeline; the deck
        // plays and draws OpenCrate's decoded audio, which can start earlier.
        let timeline = Timeline::of(&path)?;
        timeline.to_decoded(&mut track.cues, &mut track.loops, &mut track.beatgrid);
        state
            .deck_timelines
            .lock()
            .map_err(|_| CommandError("deck timelines unavailable".into()))?
            .insert(track.location.clone(), timeline);
        let duration_ms = audio.duration_ms();
        let detail = audio.detail.clone();
        let bands = audio.bands.clone();
        let beats = krate_core::audio::engine::beats_from_grid(&track.beatgrid, duration_ms);
        let (phase, per) = krate_core::audio::engine::bar_phase(&track.beatgrid);
        with_engine(&state, |e| {
            e.load(deck, Arc::new(audio), &beats)?;
            e.set_bar_phase(deck, phase, per)
        })?;
        Ok(DeckLoaded {
            track,
            duration_ms,
            detail,
            bands,
        })
    })
    .await
}

/// Save the cues and beatgrid edited in OpenCrate for a track's audio file
/// (None = use the DJ library's own again). Only OpenCrate's database changes.
/// The positions come in on the deck's decoded audio and are stored on
/// Rekordbox's timeline.
#[tauri::command]
pub fn track_edits_save(
    app: AppHandle,
    state: State<'_, AppState>,
    track_id: i64,
    mut edits: krate_core::library::TrackEdits,
) -> CmdResult<()> {
    let location = locked(&state)?.playback_track(track_id)?.location;
    // The one the positions were shown with, even if the file has gone since.
    let loaded = state.deck_timeline(&location);
    let timeline = match loaded {
        Some(t) => t,
        None => Timeline::of(std::path::Path::new(&location))?,
    };
    timeline.to_stored(
        edits.cues.as_deref_mut().unwrap_or_default(),
        edits.loops.as_deref_mut().unwrap_or_default(),
        edits.beatgrid.as_deref_mut().unwrap_or_default(),
    );
    let mut lib = locked(&state)?;
    lib.save_track_edits(&location, &edits)?;
    drop(lib);
    // Other features (the remote library) pass the change on.
    let _ = app.emit("track-edits-saved", track_id);
    Ok(())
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
    let (phase, per) = krate_core::audio::engine::bar_phase(&grid);
    with_engine(&state, |e| {
        e.set_beats(deck, beats)?;
        e.set_bar_phase(deck, phase, per)
    })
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

/// Gain (trim) in dB.
#[tauri::command]
pub fn deck_set_gain(state: State<'_, AppState>, deck: usize, db: f64) -> CmdResult<()> {
    with_engine(&state, |e| e.set_gain(deck, db))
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
pub fn deck_set_sync(
    state: State<'_, AppState>,
    deck: usize,
    on: bool,
    mode: String,
) -> CmdResult<()> {
    with_engine(&state, |e| {
        e.set_sync_mode(krate_core::audio::engine::SyncMode::from_setting(&mode))?;
        e.set_sync(deck, on)
    })
}

/// The sync mode setting changed ("bar", "beat" or "tempo").
#[tauri::command]
pub fn deck_set_sync_mode(state: State<'_, AppState>, mode: String) -> CmdResult<()> {
    with_engine(&state, |e| {
        e.set_sync_mode(krate_core::audio::engine::SyncMode::from_setting(&mode))
    })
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

/// Sample rate, buffer, channel pairs and output mode saved in Settings
/// (0 = the device's own).
pub(crate) fn saved_output_settings(
    lib: &Library,
) -> CmdResult<krate_core::audio::engine::OutputSettings> {
    let number = |key: &str| -> CmdResult<u32> {
        Ok(lib.setting(key)?.and_then(|v| v.parse().ok()).unwrap_or(0))
    };
    Ok(krate_core::audio::engine::OutputSettings {
        sample_rate: number("sample_rate")?,
        buffer_size: number("buffer_size")?,
        pair: number("output_channels")?,
        mode: krate_core::audio::engine::OutputMode::from_setting(
            &lib.setting(OUTPUT_MODE)?.unwrap_or_default(),
        ),
        cue_pair: lib.setting(CUE_CHANNELS)?.and_then(|v| v.parse().ok()),
        deck_pairs: [
            lib.setting(DECK_A_CHANNELS)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            lib.setting(DECK_B_CHANNELS)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(1),
        ],
    })
}

pub(crate) fn saved_crossfader_curve(
    lib: &Library,
) -> CmdResult<krate_core::audio::engine::CrossfaderCurve> {
    Ok(krate_core::audio::engine::CrossfaderCurve::from_setting(
        &lib.setting(CROSSFADER_CURVE)?.unwrap_or_default(),
    ))
}

/// What the chosen output device supports (rates, buffer range, channels).
/// `device` is an id from `audio_outputs`, "" = the system default.
#[tauri::command]
pub async fn audio_output_options(
    device: String,
) -> CmdResult<krate_core::audio::engine::OutputOptions> {
    blocking(move || {
        Ok(krate_core::audio::engine::output_options(
            Some(device.as_str()).filter(|d| !d.is_empty()),
        )?)
    })
    .await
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

/// Loop between two positions (ms), or leave the loop (None).
#[tauri::command]
pub fn deck_set_loop(
    state: State<'_, AppState>,
    deck: usize,
    range: Option<(f64, f64)>,
) -> CmdResult<()> {
    with_engine(&state, |e| e.set_loop(deck, range))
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

/// The mixer model id if OpenCrate knows it (Settings → Player & mixer).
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
    limiter: bool,
    curve: &str,
    output_changed: bool,
) -> CmdResult<()> {
    if let Ok(mut guard) = state.engine.lock() {
        if output_changed {
            *guard = None;
        } else if let Some(engine) = guard.as_ref() {
            engine.set_limiter(limiter)?;
            engine.set_crossfader_curve(
                krate_core::audio::engine::CrossfaderCurve::from_setting(curve),
            )?;
            if let Some(model) = krate_core::audio::eq::model(mixer_model) {
                engine.set_mixer_model(model)?;
            }
        }
    }
    Ok(())
}

/// Crossfader position: -1 (deck A) .. 1 (deck B).
#[tauri::command]
pub fn deck_set_crossfader(state: State<'_, AppState>, position: f32) -> CmdResult<()> {
    with_engine(&state, |e| e.set_crossfader(position))
}

/// Cue a deck in the headphones.
#[tauri::command]
pub fn deck_set_pfl(state: State<'_, AppState>, deck: usize, on: bool) -> CmdResult<()> {
    with_engine(&state, |e| e.set_pfl(deck, on))
}

/// Headphone balance: 0 = cued decks .. 1 = the mix.
#[tauri::command]
pub fn deck_set_cue_mix(state: State<'_, AppState>, mix: f32) -> CmdResult<()> {
    with_engine(&state, |e| e.set_cue_mix(mix))
}

#[tauri::command]
pub fn deck_set_headphone_volume(state: State<'_, AppState>, volume: f32) -> CmdResult<()> {
    with_engine(&state, |e| e.set_headphone_volume(volume))
}

/// Drive a deck from outside (DVS), or give it back.
#[tauri::command]
pub fn deck_set_external(state: State<'_, AppState>, deck: usize, on: bool) -> CmdResult<()> {
    with_engine(&state, |e| e.set_external(deck, on))
}

/// The outside source's speed (negative = backwards) and, if known, the
/// position on the deck's audio.
#[tauri::command]
pub fn deck_external_move(
    state: State<'_, AppState>,
    deck: usize,
    speed: f64,
    position_ms: Option<f64>,
) -> CmdResult<()> {
    with_engine(&state, |e| e.external_move(deck, speed, position_ms))
}
