//! Player feature: decks, mixing, EQ, cue and grid editing.
//!
//! The rules of the decks' buttons live in `krate_core::deck`. This layer
//! feeds them actions ([`dispatch`]: the window now, MIDI controllers
//! later), does what they can't (decoding, the database), reads the engine
//! while something plays, and tells the window (`deck-changed`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use krate_core::audio::decode::TrackAudio;
use krate_core::audio::engine::{DeckState, Engine, SyncMode};
use krate_core::audio::mp3::Timeline;
use krate_core::deck::{
    DeckAction, DeckController, DeckEngine, DeckSettings, DeckSnapshot, EditSave, Effect,
    LOAD_SETTLE, Surface,
};
use krate_core::library::{Library, PlaybackTrack};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Listener, Manager, State};

use crate::features::settings::*;
use crate::state::*;

/// How often the engine is read while something plays.
const TICK: Duration = Duration::from_millis(50);

/// The player's own app state.
///
/// Locks are only ever taken in this order: `saving`, `controller`, the
/// engine, the library (so two threads can't each wait for the other).
#[derive(Default)]
struct Decks {
    controller: Mutex<DeckController>,
    /// The thread that reads the engine is running.
    ticking: AtomicBool,
    /// Held while edits are written, so saves land in the order made.
    saving: Mutex<()>,
}

/// Set up the player (at startup; does no work until a deck is used).
pub fn init(app: &AppHandle) {
    app.manage(Decks::default());
    // A player on the network changed a song's cues: a deck showing it
    // follows.
    let handle = app.clone();
    app.listen(
        "track-cues-changed",
        move |event| match serde_json::from_str(event.payload()) {
            Ok(changed) => cues_from_outside(&handle, changed),
            Err(e) => log::warn!("couldn't read changed cues: {e}"),
        },
    );
}

pub(crate) fn with_engine<T>(
    state: &AppState,
    f: impl FnOnce(&Engine) -> krate_core::Result<T>,
) -> CmdResult<T> {
    let mut guard = state
        .engine
        .lock()
        .map_err(|_| CommandError("audio engine unavailable".into()))?;
    if guard.is_none() {
        let (model, limiter, output, wanted, curve, fader) = {
            let lib = locked(state)?;
            (
                saved_mixer_model(&lib)?,
                lib.setting(LIMITER)?.as_deref() != Some("0"),
                lib.setting(AUDIO_OUTPUT)?,
                saved_output_settings(&lib)?,
                saved_crossfader_curve(&lib)?,
                saved_fader_curve(&lib)?,
            )
        };
        let engine = Engine::start(output.as_deref().filter(|o| !o.is_empty()), wanted)?;
        engine.set_mixer_model(model)?;
        engine.set_limiter(limiter)?;
        engine.set_crossfader_curve(curve)?;
        engine.set_fader_curve(fader)?;
        *guard = Some(engine);
    }
    Ok(f(guard.as_ref().expect("just started"))?)
}

/// The engine as the deck rules see it: started by the first thing that
/// needs it. (`'a` says this can't outlive the state it borrows.)
struct LazyEngine<'a>(&'a AppState);

impl LazyEngine<'_> {
    fn run<T>(&self, f: impl FnOnce(&Engine) -> krate_core::Result<T>) -> krate_core::Result<T> {
        with_engine(self.0, f).map_err(|e| krate_core::Error::Invalid(e.0))
    }

    /// `f` on the engine if one is running, else None.
    fn running<T>(
        &self,
        f: impl FnOnce(&Engine) -> krate_core::Result<T>,
    ) -> krate_core::Result<Option<T>> {
        let guard = self
            .0
            .engine
            .lock()
            .map_err(|_| krate_core::Error::Invalid("audio engine unavailable".into()))?;
        guard.as_ref().map(f).transpose()
    }
}

impl DeckEngine for LazyEngine<'_> {
    fn load(&self, deck: usize, audio: Arc<TrackAudio>, beats: &[f64]) -> krate_core::Result<()> {
        self.run(|e| e.load(deck, audio, beats))
    }
    fn set_bar_phase(&self, deck: usize, phase: f64, per: f64) -> krate_core::Result<()> {
        self.run(|e| e.set_bar_phase(deck, phase, per))
    }
    fn set_beats(&self, deck: usize, beats: Vec<f64>) -> krate_core::Result<()> {
        self.run(|e| e.set_beats(deck, beats))
    }
    fn play(&self, deck: usize) -> krate_core::Result<()> {
        self.run(|e| e.play(deck))
    }
    fn pause(&self, deck: usize) -> krate_core::Result<()> {
        self.run(|e| e.pause(deck))
    }
    fn seek(&self, deck: usize, position_ms: f64) -> krate_core::Result<()> {
        self.run(|e| e.seek(deck, position_ms))
    }
    fn set_volume(&self, deck: usize, volume: f32) -> krate_core::Result<()> {
        self.run(|e| e.set_volume(deck, volume))
    }
    fn set_gain(&self, deck: usize, db: f64) -> krate_core::Result<()> {
        self.run(|e| e.set_gain(deck, db))
    }
    fn set_tempo(&self, deck: usize, tempo: f64) -> krate_core::Result<()> {
        self.run(|e| e.set_tempo(deck, tempo))
    }
    fn nudge(&self, deck: usize, direction: f64) -> krate_core::Result<()> {
        self.run(|e| e.nudge(deck, direction))
    }
    fn set_keylock(&self, deck: usize, on: bool) -> krate_core::Result<()> {
        self.run(|e| e.set_keylock(deck, on))
    }
    fn set_key_shift(&self, deck: usize, semitones: f64) -> krate_core::Result<()> {
        self.run(|e| e.set_key_shift(deck, semitones))
    }
    fn set_sync(&self, deck: usize, on: bool) -> krate_core::Result<()> {
        self.run(|e| e.set_sync(deck, on))
    }
    fn set_sync_mode(&self, mode: SyncMode) -> krate_core::Result<()> {
        self.run(|e| e.set_sync_mode(mode))
    }
    fn set_master(&self, deck: Option<usize>) -> krate_core::Result<()> {
        self.run(|e| e.set_master(deck))
    }
    fn set_eq(&self, deck: usize, band: usize, knob: f64) -> krate_core::Result<()> {
        self.run(|e| e.set_eq(deck, band, knob))
    }
    fn set_crossfader(&self, position: f32) -> krate_core::Result<()> {
        self.run(|e| e.set_crossfader(position))
    }
    fn set_pfl(&self, deck: usize, on: bool) -> krate_core::Result<()> {
        self.run(|e| e.set_pfl(deck, on))
    }
    fn set_cue_mix(&self, mix: f32) -> krate_core::Result<()> {
        self.run(|e| e.set_cue_mix(mix))
    }
    fn set_headphone_volume(&self, volume: f32) -> krate_core::Result<()> {
        self.run(|e| e.set_headphone_volume(volume))
    }
    fn set_external(&self, deck: usize, on: bool) -> krate_core::Result<()> {
        self.run(|e| e.set_external(deck, on))
    }
    fn external_move(
        &self,
        deck: usize,
        speed: f64,
        position_ms: Option<f64>,
    ) -> krate_core::Result<()> {
        self.run(|e| e.external_move(deck, speed, position_ms))
    }
    fn set_loop(&self, deck: usize, range: Option<(f64, f64)>) -> krate_core::Result<()> {
        self.run(|e| e.set_loop(deck, range))
    }
    fn scratch_start(&self, deck: usize) -> krate_core::Result<()> {
        self.run(|e| e.scratch_start(deck))
    }
    fn scratch_move(&self, deck: usize, position_ms: f64) -> krate_core::Result<()> {
        self.run(|e| e.scratch_move(deck, position_ms))
    }
    fn scratch_end(&self, deck: usize) -> krate_core::Result<()> {
        self.run(|e| e.scratch_end(deck))
    }
    /// These two never start the engine either.
    fn position_now(&self, deck: usize) -> krate_core::Result<Option<f64>> {
        self.running(|e| e.position_now(deck))
    }
    fn is_external(&self, deck: usize) -> krate_core::Result<bool> {
        Ok(self.running(|e| e.is_external(deck))?.unwrap_or(false))
    }
    /// Reading never starts the engine.
    fn state(&self, deck: usize) -> krate_core::Result<Option<DeckState>> {
        self.running(|e| e.state(deck))
    }
}

/// Run `f` with the deck controller locked, and the engine it drives.
fn with_decks<T>(
    app: &AppHandle,
    f: impl FnOnce(&mut DeckController, &LazyEngine) -> T,
) -> CmdResult<T> {
    let state = app.state::<AppState>();
    let decks = app.state::<Decks>();
    let mut controller = decks
        .controller
        .lock()
        .map_err(|_| CommandError("decks unavailable".into()))?;
    Ok(f(&mut controller, &LazyEngine(&state)))
}

fn send(app: &AppHandle, snapshot: DeckSnapshot) {
    let _ = app.emit("deck-changed", snapshot);
}

/// Tell the window what the decks look like now, and keep reading the engine
/// if something is moving.
fn publish(app: &AppHandle) -> CmdResult<()> {
    let snapshot = with_decks(app, |c, _| c.snapshot(Instant::now()))?;
    send(app, snapshot);
    start_ticking(app)
}

/// Change something through the controller, then [`publish`] (also when it
/// failed half-way).
fn change<T>(
    app: &AppHandle,
    f: impl FnOnce(&mut DeckController, &LazyEngine) -> krate_core::Result<T>,
) -> CmdResult<T> {
    let result = with_decks(app, f)?;
    publish(app)?;
    Ok(result?)
}

/// Read the engine (and write due edits) every 50 ms for as long as there's
/// something to do. In Rust, so it carries on with the window hidden.
fn start_ticking(app: &AppHandle) -> CmdResult<()> {
    let needed = with_decks(app, |c, _| c.needs_poll())?;
    // `swap` sets the flag and says what it was, in one step.
    if !needed || app.state::<Decks>().ticking.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("krate-decks".into())
        .spawn(move || {
            loop {
                std::thread::sleep(TICK);
                let snapshot = with_decks(&app, |c, e| {
                    if !c.needs_poll() {
                        // Cleared while locked: a later change starts a new one.
                        app.state::<Decks>().ticking.store(false, Ordering::SeqCst);
                        return None;
                    }
                    let now = Instant::now();
                    if let Err(err) = c.poll(e, now) {
                        log::warn!("reading the decks: {err}");
                    }
                    Some(c.snapshot(now))
                });
                let Ok(Some(snapshot)) = snapshot else {
                    break;
                };
                send(&app, snapshot);
                if let Err(e) = write_saves(&app) {
                    log::warn!("{}", e.0);
                }
            }
        })
        .map_err(|e| CommandError(format!("couldn't start the deck thread: {e}")))?;
    Ok(())
}

/// For input that drives the decks all the time (DVS): `f` gets the
/// controller and engine. The window isn't told on every call; the thread
/// that reads the engine does that.
pub(crate) fn drive<T>(
    app: &AppHandle,
    f: impl FnOnce(&mut DeckController, &dyn DeckEngine) -> T,
) -> CmdResult<T> {
    let result = with_decks(app, |c, e| f(c, e))?;
    start_ticking(app)?;
    Ok(result)
}

/// Loading, reverting and reconnecting decode audio: seconds, not for the
/// main thread.
fn is_slow(action: &DeckAction) -> bool {
    matches!(
        action,
        DeckAction::Load { .. }
            | DeckAction::LoadIdle { .. }
            | DeckAction::RevertEdits { .. }
            | DeckAction::Reconnect
    )
}

/// The one way into the decks. Returns at once; slow actions carry on in a
/// thread of their own.
pub(crate) fn dispatch(app: &AppHandle, action: DeckAction) -> CmdResult<()> {
    if !is_slow(&action) {
        return run(app, action);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = run(&app, action) {
            log::warn!("{}", e.0);
        }
    });
    Ok(())
}

/// Do an action to the end (blocks while a track is decoded).
fn run(app: &AppHandle, action: DeckAction) -> CmdResult<()> {
    if matches!(
        action,
        DeckAction::Load { .. } | DeckAction::LoadIdle { .. }
    ) {
        apply_settings(app)?;
    }
    let flush = matches!(action, DeckAction::FlushEdits { .. });
    match change(app, |c, e| c.apply(e, Instant::now(), action))? {
        Effect::Done => {}
        Effect::Load { deck, track_id } => load(app, deck, track_id)?,
        Effect::Revert { deck } => {
            write_saves(app)?;
            let reload = change(app, |c, e| c.begin_revert_reload(e, Instant::now(), deck))?;
            if let Some(reload) = reload {
                load(app, deck, reload.track_id)?;
                change(app, |c, e| c.finish_revert(e, Instant::now(), reload))?;
            }
        }
        Effect::Reconnect { master, decks } => {
            for keep in decks {
                change(app, |c, e| c.begin_load(e, keep.deck))?;
                load(app, keep.deck, keep.track_id)?;
                change(app, |c, e| c.finish_reconnect(e, Instant::now(), keep))?;
            }
            change(app, |c, e| c.end_reconnect(e, Instant::now(), master))?;
        }
    }
    if flush {
        write_saves(app)?;
    }
    Ok(())
}

/// [`dispatch`], done when it returns (blocks while a track is decoded).
pub(crate) fn dispatch_wait(app: &AppHandle, action: DeckAction) -> CmdResult<()> {
    run(app, action)
}

/// The decks as a MIDI controller shows them (cheap: no track data).
pub(crate) fn surface(app: &AppHandle) -> CmdResult<Surface> {
    with_decks(app, |c, _| c.surface(Instant::now()))
}

/// Do something to the decks: cue, play, loop, load...
#[tauri::command]
pub fn deck_action(app: AppHandle, action: DeckAction) -> CmdResult<()> {
    dispatch(&app, action)
}

/// [`deck_action`], answering only when a slow one (load, reconnect) is done.
#[tauri::command]
pub async fn deck_action_wait(app: AppHandle, action: DeckAction) -> CmdResult<()> {
    blocking(move || run(&app, action)).await
}

/// Everything about the decks, for a window that starts or reloads.
#[tauri::command]
pub fn deck_snapshot(app: AppHandle) -> CmdResult<DeckSnapshot> {
    apply_settings(&app)?;
    with_decks(&app, |c, _| c.full_snapshot(Instant::now()))
}

/// The Playback settings the deck rules need.
fn apply_settings(app: &AppHandle) -> CmdResult<()> {
    let settings = {
        let state = app.state::<AppState>();
        let lib = locked(&state)?;
        let value = |key: &str| -> CmdResult<String> { Ok(lib.setting(key)?.unwrap_or_default()) };
        DeckSettings::from_values(
            &value("track_start")?,
            &value("sync_mode")?,
            &value("sync_button")?,
            &value("quantize")?,
        )
    };
    with_decks(app, |c, _| c.set_settings(settings))
}

/// Decode a track and put it on `deck`, which already shows "Loading". A
/// failure is shown on the deck.
fn load(app: &AppHandle, deck: usize, track_id: i64) -> CmdResult<()> {
    // On its own thread, so even a crash in a decoder ends as an error here.
    let decoded = std::thread::scope(|s| s.spawn(|| decode(app, track_id)).join())
        .unwrap_or_else(|_| Err(CommandError("couldn't decode this file".into())));
    let loaded = decoded.and_then(|(track, audio)| {
        with_decks(app, |c, e| {
            c.finish_load(e, Instant::now(), deck, track, Arc::new(audio))
        })?
        .map_err(CommandError::from)
    });
    match loaded {
        Ok(()) => {
            publish(app)?;
            // Let the audio thread take the jump to the cue.
            std::thread::sleep(LOAD_SETTLE);
            with_decks(app, |c, _| c.settled(Instant::now(), deck))?;
        }
        Err(e) => {
            log::warn!("{}", e.0);
            with_decks(app, |c, _| c.fail_load(Instant::now(), deck, e.0))?;
        }
    }
    publish(app)
}

/// A track with its cues/grid on the decoded audio's timeline, and the audio.
fn decode(app: &AppHandle, track_id: i64) -> CmdResult<(PlaybackTrack, TrackAudio)> {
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
    Ok((track, audio))
}

/// Write the edits whose time has come.
fn write_saves(app: &AppHandle) -> CmdResult<()> {
    let decks = app.state::<Decks>();
    let _order = decks
        .saving
        .lock()
        .map_err(|_| CommandError("decks unavailable".into()))?;
    let due = with_decks(app, |c, _| c.take_due_saves(Instant::now()))?;
    // One that fails doesn't stop the others; the first error is reported.
    let mut result = Ok(());
    for save in due {
        result = result.and(save_edits(app, save));
    }
    result
}

/// Save the cues and beatgrid edited in OpenCrate for a track's audio file
/// (None = use the DJ library's own again). Only OpenCrate's database changes.
/// The positions come in on the deck's decoded audio and are stored on
/// Rekordbox's timeline.
fn save_edits(app: &AppHandle, save: EditSave) -> CmdResult<()> {
    let EditSave {
        track_id,
        mut edits,
        to_library,
    } = save;
    let state = app.state::<AppState>();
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
    locked(&state)?.save_track_edits(&location, &edits)?;
    // Other features (the remote library) pass the change on.
    let _ = app.emit("track-edits-saved", track_id);
    if to_library {
        // The window saves it into the DJ library a moment later.
        let _ = app.emit("deck-edits-saved", track_id);
    }
    Ok(())
}

/// What `track-cues-changed` carries (positions on the decoded audio).
#[derive(Deserialize)]
struct CuesChanged {
    track_id: i64,
    cues: Vec<krate_core::model::Cue>,
    loops: Vec<krate_core::model::Loop>,
    beatgrid: Vec<krate_core::model::BeatMarker>,
}

fn cues_from_outside(app: &AppHandle, c: CuesChanged) {
    let found = with_decks(app, |decks, e| {
        decks.cues_from_outside(e, Instant::now(), c.track_id, c.cues, c.loops, c.beatgrid)
    });
    let result = match found {
        Ok(Ok(true)) => publish(app),
        Ok(Ok(false)) => Ok(()),
        Ok(Err(e)) => Err(e.into()),
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        log::warn!("{}", e.0);
    }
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
            lib.setting(DECK_C_CHANNELS)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(2),
            lib.setting(DECK_D_CHANNELS)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),
        ],
    })
}

pub(crate) fn saved_fader_curve(lib: &Library) -> CmdResult<krate_core::audio::engine::FaderCurve> {
    Ok(krate_core::audio::engine::FaderCurve::from_setting(
        &lib.setting(FADER_CURVE)?.unwrap_or_default(),
    ))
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
/// starts on next use; the UI reconnects the decks); otherwise a running
/// engine switches EQ model and sync mode right away.
pub(crate) fn settings_saved(
    app: &AppHandle,
    mixer_model: &str,
    limiter: bool,
    (crossfader, fader): (&str, &str),
    output_changed: bool,
    playback: DeckSettings,
) -> CmdResult<()> {
    with_decks(app, |c, _| c.set_settings(playback))?;
    let state = app.state::<AppState>();
    if let Ok(mut guard) = state.engine.lock() {
        if output_changed {
            *guard = None;
        } else if let Some(engine) = guard.as_ref() {
            engine.set_limiter(limiter)?;
            engine.set_crossfader_curve(
                krate_core::audio::engine::CrossfaderCurve::from_setting(crossfader),
            )?;
            engine.set_fader_curve(krate_core::audio::engine::FaderCurve::from_setting(fader))?;
            engine.set_sync_mode(playback.sync_mode)?;
            if let Some(model) = krate_core::audio::eq::model(mixer_model) {
                engine.set_mixer_model(model)?;
            }
        }
    }
    Ok(())
}
