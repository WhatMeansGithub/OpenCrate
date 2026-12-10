//! The playback engine: decks mixed in real time to the default audio
//! output (cpal).
//!
//! The audio callback runs on a real-time thread and must never block, so
//! it owns all playback state. The rest of the app talks to it through a
//! command channel and reads each deck's position from atomics that the
//! callback updates.
//!
//! Rust note: `Arc` is a thread-safe reference-counted pointer (like a
//! shared Python object); atomics are numbers several threads can read and
//! write without a lock.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use signalsmith_stretch::Stretch;

use super::decode::TrackAudio;
use super::eq::{self, Eq, MixerModel};
use super::limiter::Limiter;
use crate::model::BeatMarker;
use crate::{Error, Result};

/// Number of decks.
pub const DECKS: usize = 2;

/// The mixer works in blocks of this many output frames (~6 ms), so sync
/// corrections and EQ changes apply quickly.
const CHUNK: usize = 256;

/// Fastest a stretched deck reads its input, in input frames per output
/// frame (2x tempo at 4x the output's sample rate).
const MAX_STEP: usize = 9;

/// Speed of a nudge (pitch bend) while held: ±4 %.
pub const NUDGE: f64 = 0.04;

/// How far a deck's gain (trim) turns either way, in dB.
pub const GAIN_RANGE_DB: f64 = 12.0;

/// Gain and volume changes are spread over this long (for a change from
/// silent to full), so a moving knob or fader doesn't crackle.
const RAMP_SECONDS: f32 = 0.01;

/// A sudden jump in a deck's sound (play, pause, seek) is faded out with
/// this time constant instead of being heard as a click.
const DECLICK_SECONDS: f32 = 0.003;

/// What a synced deck matches to the master.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncMode {
    /// Tempo only: the deck keeps its own phase.
    Tempo,
    /// Tempo and beat phase (the default).
    #[default]
    Beat,
    /// Tempo and bar phase (downbeats line up).
    Bar,
}

impl SyncMode {
    /// From the setting's value ("bar", "beat", "tempo"); anything else is Beat.
    pub fn from_setting(value: &str) -> SyncMode {
        match value {
            "bar" => SyncMode::Bar,
            "tempo" => SyncMode::Tempo,
            _ => SyncMode::Beat,
        }
    }
}

/// What the UI can ask a deck to do.
enum Command {
    Load(usize, Box<LoadedTrack>),
    Unload(usize),
    Play(usize),
    Pause(usize),
    /// Position in milliseconds of the track's timeline.
    Seek(usize, f64),
    Volume(usize, f32),
    /// Gain (trim) as a linear factor, before the meter and the volume.
    Gain(usize, f32),
    /// Tempo fader: 1.0 = normal, 1.08 = +8 %.
    Tempo(usize, f64),
    /// Temporary speed change while a nudge button is held (0 = released).
    Nudge(usize, f64),
    /// Keylock (Master Tempo): tempo changes keep the pitch.
    Keylock(usize, bool),
    /// Pitch shift in semitones (key shift / key sync).
    KeyShift(usize, f64),
    /// Beat sync: follow the master deck's tempo and beats.
    Sync(usize, bool),
    /// What sync matches: tempo only, beats, or bars.
    SyncMode(SyncMode),
    /// Where the loaded track's bars fall: (beat of the bar the first beat
    /// is, beats per bar).
    BarPhase(usize, f64, f64),
    /// New beats (ms) for the loaded track, after editing its grid.
    Beats(usize, Vec<f64>),
    Master(Option<usize>),
    /// EQ knob (band index from the top) at -1..1.
    Eq(usize, usize, f64),
    EqModel(&'static MixerModel),
    /// The master limiter on or off.
    Limiter(bool),
    /// Hand on the "record": the deck follows a target position (ms).
    ScratchStart(usize),
    ScratchMove(usize, f64),
    ScratchEnd(usize),
    /// Loop between two positions (ms), or None to leave the loop.
    Loop(usize, Option<(f64, f64)>),
}

/// A track prepared for a deck off the audio thread (everything the deck
/// needs is allocated here, so loading never allocates in the callback).
pub struct LoadedTrack {
    audio: Arc<TrackAudio>,
    /// Every beat, in frames.
    beats: Vec<f64>,
    stretch: Stretch,
    /// Input buffer for the stretcher.
    input: Vec<f32>,
    /// Output the stretcher produces while starting up (thrown away).
    scratch: Vec<f32>,
}

/// Memory the audio thread hands off to be freed elsewhere.
enum Garbage {
    Track(#[allow(dead_code)] Box<LoadedTrack>),
    Beats(#[allow(dead_code)] Vec<f64>),
}

/// A deck's state as seen from outside the audio thread.
struct Shared {
    /// Position in ms, stored as f64 bits (as are the other numbers).
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    tempo: AtomicU64,
    speed: AtomicU64,
    /// Fractional beat number at the position (NaN without a grid).
    beat: AtomicU64,
    playing: AtomicBool,
    loaded: AtomicBool,
    /// Loudest block (RMS) and sample since the meters were last read,
    /// stored as f32 bits.
    rms: AtomicU32,
    peak: AtomicU32,
}

impl Default for Shared {
    /// Normal speed until the audio thread reports (a 0 here would read as
    /// "stopped dead" in the UI if the output never runs).
    fn default() -> Self {
        let one = 1f64.to_bits();
        Shared {
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            tempo: AtomicU64::new(one),
            speed: AtomicU64::new(one),
            beat: AtomicU64::new(f64::NAN.to_bits()),
            playing: AtomicBool::new(false),
            loaded: AtomicBool::new(false),
            rms: AtomicU32::new(0),
            peak: AtomicU32::new(0),
        }
    }
}

/// Is the audio output actually running? The callback stamps the time; the
/// stream's error handler records what went wrong.
pub struct Health {
    started: std::time::Instant,
    /// ms since `started` of the last callback (0 = never).
    last_callback_ms: AtomicU64,
    error: std::sync::Mutex<String>,
    /// What was asked for in Settings but the device couldn't do.
    notice: std::sync::Mutex<String>,
}

impl Default for Health {
    fn default() -> Self {
        Health {
            started: std::time::Instant::now(),
            last_callback_ms: AtomicU64::new(0),
            error: std::sync::Mutex::new(String::new()),
            notice: std::sync::Mutex::new(String::new()),
        }
    }
}

impl Health {
    fn beat(&self) {
        let ms = self.started.elapsed().as_millis() as u64;
        self.last_callback_ms.store(ms.max(1), Ordering::Relaxed);
    }
}

/// What the UI needs to know about the audio output.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AudioStatus {
    /// The output asked for audio within the last second and a half.
    pub running: bool,
    /// The output never asked for audio since the engine started.
    pub never_ran: bool,
    /// The last error the audio system reported, if any.
    pub error: Option<String>,
    /// Settings the device couldn't do, so the device's own were used.
    pub notice: Option<String>,
    /// How long the engine has been running, in ms.
    pub uptime_ms: u64,
}

impl Shared {
    fn store(cell: &AtomicU64, v: f64) {
        cell.store(v.to_bits(), Ordering::Relaxed);
    }
    fn load(cell: &AtomicU64) -> f64 {
        f64::from_bits(cell.load(Ordering::Relaxed))
    }
}

/// A snapshot of one deck.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct DeckState {
    pub loaded: bool,
    pub playing: bool,
    pub position_ms: f64,
    pub duration_ms: f64,
    /// Tempo fader (1.0 = 0 %); follows the master while synced.
    pub tempo: f64,
    /// Actual playback speed right now (tempo, nudge and sync corrections).
    pub speed: f64,
    /// Fractional beat number at the position, if the track has a grid.
    pub beat: Option<f64>,
    /// Channel meter, after gain and EQ but before the volume fader (as on
    /// a DJ mixer): the loudest block's average level and the highest
    /// sample since the last snapshot (1.0 = full scale).
    pub rms: f32,
    pub peak: f32,
}

/// Every beat of a grid (in ms), from tempo markers: each marker's tempo
/// runs until the next marker, the first one also backwards to the start.
pub fn beats_from_grid(grid: &[BeatMarker], duration_ms: f64) -> Vec<f64> {
    let mut beats = Vec::new();
    let valid: Vec<&BeatMarker> = grid.iter().filter(|m| m.bpm > 1.0).collect();
    let Some(first) = valid.first() else {
        return beats;
    };
    let step = 60_000.0 / first.bpm;
    let mut t = first.position_ms - step * (first.position_ms / step).floor();
    while t < first.position_ms - step / 2.0 {
        beats.push(t);
        t += step;
    }
    for (k, m) in valid.iter().enumerate() {
        let end = valid.get(k + 1).map_or(duration_ms, |n| n.position_ms);
        let step = 60_000.0 / m.bpm;
        let mut t = m.position_ms;
        while t < end - step * 0.01 {
            beats.push(t);
            t += step;
        }
    }
    beats
}

/// Which beat of its bar the first beat of `beats_from_grid(grid, ..)` is
/// (0 = a downbeat), and the beats per bar.
pub fn bar_phase(grid: &[BeatMarker]) -> (f64, f64) {
    let Some(first) = grid.iter().find(|m| m.bpm > 1.0) else {
        return (0.0, 4.0);
    };
    let per = f64::from(first.beats_per_bar.max(1));
    let step = 60_000.0 / first.bpm;
    // Beats `beats_from_grid` puts before the first marker.
    let before = (first.position_ms / step).floor().max(0.0);
    let n = f64::from(first.beat_number.max(1)) - 1.0;
    (((n - before) % per + per) % per, per)
}

/// Handle to the running engine. Dropping it stops playback.
pub struct Engine {
    commands: Sender<Command>,
    decks: Arc<[Shared; DECKS]>,
    health: Arc<Health>,
    /// Dropping this ends the thread that keeps the audio stream alive.
    _stop: Sender<()>,
}

impl Engine {
    /// Open an audio output (`output_devices` id; None or an unplugged
    /// device = the system default) and start the (silent) mixer.
    pub fn start(output: Option<&str>, wanted: OutputSettings) -> Result<Engine> {
        let output = output.map(str::to_string);
        let (commands, rx) = mpsc::channel::<Command>();
        let decks: Arc<[Shared; DECKS]> = Arc::new(Default::default());
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let shared = decks.clone();
        let health = Arc::new(Health::default());
        let stream_health = health.clone();
        // Some platforms don't let an audio stream move between threads,
        // so one thread creates it and keeps it alive until `stop` drops.
        std::thread::Builder::new()
            .name("krate-audio".into())
            .spawn(move || {
                match open_stream(rx, shared, output.as_deref(), wanted, stream_health) {
                    Ok(stream) => {
                        let _ = ready_tx.send(Ok(()));
                        let _ = stop_rx.recv(); // blocks until the Engine is dropped
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })?;
        ready_rx
            .recv()
            .map_err(|_| Error::Unsupported("the audio thread didn't start".into()))??;
        Ok(Engine {
            commands,
            decks,
            health,
            _stop: stop_tx,
        })
    }

    fn send(&self, cmd: Command) -> Result<()> {
        self.commands
            .send(cmd)
            .map_err(|_| Error::Unsupported("audio output stopped".into()))
    }

    fn check(deck: usize) -> Result<()> {
        if deck < DECKS {
            Ok(())
        } else {
            Err(Error::Unsupported(format!("there is no deck {deck}")))
        }
    }

    /// Load decoded audio with its beats (ms, see `beats_from_grid`).
    pub fn load(&self, deck: usize, audio: Arc<TrackAudio>, beats_ms: &[f64]) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Load(deck, Box::new(prepare(audio, beats_ms))))
    }
    pub fn unload(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Unload(deck))
    }
    pub fn play(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Play(deck))
    }
    pub fn pause(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Pause(deck))
    }
    pub fn seek(&self, deck: usize, position_ms: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Seek(deck, position_ms))
    }
    pub fn set_volume(&self, deck: usize, volume: f32) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Volume(deck, volume.clamp(0.0, 1.5)))
    }
    /// Gain (trim) in dB, within ±`GAIN_RANGE_DB`.
    pub fn set_gain(&self, deck: usize, db: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Gain(deck, gain_factor(db)))
    }
    pub fn set_tempo(&self, deck: usize, tempo: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Tempo(deck, tempo.clamp(0.5, 2.0)))
    }
    /// -1 = slow down, 1 = speed up (while held), 0 = let go.
    pub fn nudge(&self, deck: usize, direction: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Nudge(deck, direction.clamp(-1.0, 1.0) * NUDGE))
    }
    pub fn set_keylock(&self, deck: usize, on: bool) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Keylock(deck, on))
    }
    pub fn set_key_shift(&self, deck: usize, semitones: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::KeyShift(deck, semitones.clamp(-12.0, 12.0)))
    }
    pub fn set_sync(&self, deck: usize, on: bool) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Sync(deck, on))
    }
    pub fn set_sync_mode(&self, mode: SyncMode) -> Result<()> {
        self.send(Command::SyncMode(mode))
    }
    /// Tell a deck where its bars fall (see [`bar_phase`]).
    pub fn set_bar_phase(&self, deck: usize, phase: f64, beats_per_bar: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::BarPhase(deck, phase, beats_per_bar))
    }
    /// Replace the loaded track's beats (ms, see `beats_from_grid`).
    pub fn set_beats(&self, deck: usize, beats_ms: Vec<f64>) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Beats(deck, beats_ms))
    }
    pub fn set_master(&self, deck: Option<usize>) -> Result<()> {
        if let Some(d) = deck {
            Self::check(d)?;
        }
        self.send(Command::Master(deck))
    }
    pub fn set_eq(&self, deck: usize, band: usize, knob: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Eq(deck, band, knob))
    }
    pub fn set_mixer_model(&self, model: &'static MixerModel) -> Result<()> {
        self.send(Command::EqModel(model))
    }

    /// Switch the master limiter (on when the engine starts).
    pub fn set_limiter(&self, on: bool) -> Result<()> {
        self.send(Command::Limiter(on))
    }

    /// Start scratching: the deck stops following its own playback and
    /// follows `scratch_move` targets instead, audibly, in both directions.
    pub fn scratch_start(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::ScratchStart(deck))
    }
    pub fn scratch_move(&self, deck: usize, position_ms: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::ScratchMove(deck, position_ms))
    }
    /// Let go: playback resumes from here if the deck was playing.
    pub fn scratch_end(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::ScratchEnd(deck))
    }

    /// Loop between `start_ms` and `end_ms` (playing past the end jumps
    /// back to the start, seamlessly), or leave the loop with None.
    pub fn set_loop(&self, deck: usize, range_ms: Option<(f64, f64)>) -> Result<()> {
        Self::check(deck)?;
        // A stored loop on the very start of an MP3 can begin just before the
        // decoded audio does (`mp3::Timeline`): it loops from the start.
        let range_ms = range_ms.map(|(start, end)| (start.max(0.0), end));
        if let Some((start, end)) = range_ms
            && (end.is_nan() || end <= start)
        {
            return Err(Error::Unsupported("a loop must end after it starts".into()));
        }
        self.send(Command::Loop(deck, range_ms))
    }

    /// Whether the audio output is running (see `AudioStatus`).
    pub fn status(&self) -> AudioStatus {
        let now = self.health.started.elapsed().as_millis() as u64;
        let last = self.health.last_callback_ms.load(Ordering::Relaxed);
        let error = self
            .health
            .error
            .lock()
            .map(|e| e.clone())
            .unwrap_or_default();
        let notice = self
            .health
            .notice
            .lock()
            .map(|e| e.clone())
            .unwrap_or_default();
        AudioStatus {
            notice: (!notice.is_empty()).then_some(notice),
            running: last > 0 && now.saturating_sub(last) < 1500,
            never_ran: last == 0,
            error: (!error.is_empty()).then_some(error),
            uptime_ms: now,
        }
    }

    pub fn state(&self, deck: usize) -> Result<DeckState> {
        Self::check(deck)?;
        let d = &self.decks[deck];
        let beat = Shared::load(&d.beat);
        Ok(DeckState {
            loaded: d.loaded.load(Ordering::Relaxed),
            playing: d.playing.load(Ordering::Relaxed),
            position_ms: Shared::load(&d.position_ms),
            duration_ms: Shared::load(&d.duration_ms),
            tempo: Shared::load(&d.tempo),
            speed: Shared::load(&d.speed),
            beat: (!beat.is_nan()).then_some(beat),
            // Reading resets them, so a short peak is never missed.
            rms: f32::from_bits(d.rms.swap(0, Ordering::Relaxed)),
            peak: f32::from_bits(d.peak.swap(0, Ordering::Relaxed)),
        })
    }
}

/// A gain knob's dB as the factor the samples are multiplied by.
fn gain_factor(db: f64) -> f32 {
    10f64.powf(db.clamp(-GAIN_RANGE_DB, GAIN_RANGE_DB) / 20.0) as f32
}

/// Everything a deck needs for a track, allocated here (not on the audio
/// thread).
fn prepare(audio: Arc<TrackAudio>, beats_ms: &[f64]) -> LoadedTrack {
    let rate = audio.sample_rate;
    let beats = beats_ms
        .iter()
        .map(|ms| ms / 1000.0 * rate as f64)
        .collect();
    let mut stretch = Stretch::preset_default(2, rate);
    // Room for one block of stretched input, or the pre-roll after a seek.
    let frames = (CHUNK * MAX_STEP).max(rate as usize / 4);
    let input = vec![0.0f32; frames * 2];
    // The stretcher sizes a scratch buffer on its first seek: do that now.
    stretch.seek(&input[..stretch.input_latency().min(frames) * 2], 1.0);
    LoadedTrack {
        audio,
        beats,
        stretch,
        input,
        scratch: vec![0.0; CHUNK * 2],
    }
}

/// Fractional beat number at `pos` (frames), extrapolating before the
/// first and after the last beat; with the local beat length in frames.
fn beat_at(beats: &[f64], pos: f64) -> Option<(f64, f64)> {
    if beats.len() < 2 {
        return None;
    }
    let i = beats.partition_point(|b| *b <= pos);
    let k = i.saturating_sub(1).min(beats.len() - 2);
    let len = beats[k + 1] - beats[k];
    if len <= 0.0 {
        return None;
    }
    Some((k as f64 + (pos - beats[k]) / len, len))
}

/// The typical beat length (frames) at `pos`: the median of up to 8 beat
/// intervals on each side. One odd interval (a marker moved by hand, a
/// first beat placed off the grid) then doesn't change the tempo sync
/// follows (it made a 131.9 BPM track sync as 98.9 BPM, +37 %).
fn typical_beat_len(beats: &[f64], pos: f64) -> Option<f64> {
    if beats.len() < 2 {
        return None;
    }
    let i = beats.partition_point(|b| *b <= pos);
    let k = i.saturating_sub(1).min(beats.len() - 2);
    let from = k.saturating_sub(8);
    let to = (k + 9).min(beats.len() - 1);
    let mut lens: Vec<f64> = (from..to)
        .map(|j| beats[j + 1] - beats[j])
        .filter(|l| *l > 0.0)
        .collect();
    if lens.is_empty() {
        return None;
    }
    lens.sort_by(f64::total_cmp);
    Some(lens[lens.len() / 2])
}

/// `pos` (frames) folded back into the loop (start, end) once it's past
/// the loop's end.
fn in_loop(looping: Option<(f64, f64)>, pos: f64) -> f64 {
    match looping {
        Some((start, end)) if pos >= end => start + (pos - start) % (end - start),
        _ => pos,
    }
}

/// `x` wrapped into -0.5..0.5.
fn wrap(x: f64) -> f64 {
    x - x.round()
}

/// `x` wrapped into -span/2..span/2.
fn wrap_span(x: f64, span: f64) -> f64 {
    x - span * (x / span).round()
}

/// Playback state owned by the audio callback.
struct Deck {
    track: Option<Box<LoadedTrack>>,
    /// Position in frames of the track (fractional while resampling) - the
    /// audible one.
    position: f64,
    playing: bool,
    volume: f32,
    gain: f32,
    tempo: f64,
    nudge: f64,
    /// Sync's phase correction (a speed factor near 1).
    correction: f64,
    keylock: bool,
    key_shift: f64,
    sync: bool,
    /// Beat of the bar that the first beat in the list is (0 = downbeat).
    bar_phase: f64,
    bar_len: f64,
    /// Beat offset to the master that sync holds (set by nudging).
    sync_offset: f64,
    /// Last measured beat offset to the master (before `sync_offset`).
    sync_error: f64,
    /// While stretching: the next input frame (None = start afresh).
    stretch_read: Option<f64>,
    /// Fractional input frames carried between blocks.
    stretch_carry: f64,
    /// While scratching: the position (frames) the hand is at.
    scratch_target: Option<f64>,
    /// Active loop: start and end in frames (end > start).
    looping: Option<(f64, f64)>,
    eq: Eq,
    /// This deck's output for the current block.
    buf: Vec<f32>,
    /// `gain` and `volume` as applied right now, moving towards them.
    gain_now: f32,
    volume_now: f32,
    /// The deck was playing (or scratching) in the previous block.
    was_sounding: bool,
    /// The next frame doesn't continue from the last one (see `declick`).
    jumped: bool,
    /// What the deck last added to the mix, and what's left of the step
    /// being faded out.
    last: [f32; 2],
    declick: [f32; 2],
}

impl Deck {
    fn new(rate: f64) -> Self {
        Deck {
            track: None,
            position: 0.0,
            playing: false,
            volume: 1.0,
            gain: 1.0,
            tempo: 1.0,
            nudge: 0.0,
            correction: 1.0,
            keylock: false,
            key_shift: 0.0,
            sync: false,
            bar_phase: 0.0,
            bar_len: 4.0,
            sync_offset: 0.0,
            sync_error: 0.0,
            stretch_read: None,
            stretch_carry: 0.0,
            scratch_target: None,
            looping: None,
            eq: Eq::new(default_model(), rate),
            buf: vec![0.0; CHUNK * 2],
            gain_now: 1.0,
            volume_now: 1.0,
            was_sounding: false,
            jumped: false,
            last: [0.0; 2],
            declick: [0.0; 2],
        }
    }

    fn speed(&self) -> f64 {
        self.tempo * (1.0 + self.nudge) * self.correction
    }

    fn beat(&self) -> Option<(f64, f64)> {
        self.track
            .as_ref()
            .and_then(|t| beat_at(&t.beats, self.position))
    }

    /// Position within the bar, in beats (0..bar_len).
    fn bar_pos(&self) -> Option<f64> {
        let (b, _) = self.beat()?;
        Some((b + self.bar_phase).rem_euclid(self.bar_len))
    }

    /// [`typical_beat_len`] at the deck's position.
    fn typical_beat_len(&self) -> Option<f64> {
        self.track
            .as_ref()
            .and_then(|t| typical_beat_len(&t.beats, self.position))
    }

    /// Add the deck's next block to `mix` (stereo), through EQ, gain and
    /// volume. Returns the channel meter's (RMS, peak), or None when the
    /// deck is silent and has nothing left to fade out.
    fn add_to(&mut self, mix: &mut [f32], output_rate: f64) -> Option<(f32, f32)> {
        let n = mix.len() / 2;
        let sounding = self.render(n, output_rate);
        if sounding != self.was_sounding {
            self.jumped = true;
            self.was_sounding = sounding;
        }
        if sounding {
            self.eq.process(&mut self.buf[..n * 2]);
        } else {
            // Nothing to ramp while silent.
            self.gain_now = self.gain;
            self.volume_now = self.volume;
            if self.last == [0.0; 2] && self.declick == [0.0; 2] {
                self.jumped = false;
                return None;
            }
            self.buf[..n * 2].fill(0.0);
        }
        let rate = output_rate as f32;
        let step = 1.0 / (RAMP_SECONDS * rate);
        let decay = (-1.0 / (DECLICK_SECONDS * rate)).exp();
        let (mut peak, mut squares) = (0.0f32, 0.0f32);
        let blocks = self.buf[..n * 2].as_chunks::<2>().0;
        for (frame, out) in blocks.iter().zip(mix.as_chunks_mut::<2>().0) {
            self.gain_now += (self.gain - self.gain_now).clamp(-step, step);
            self.volume_now += (self.volume - self.volume_now).clamp(-step, step);
            let mut heard = [0.0; 2];
            for c in 0..2 {
                let level = frame[c] * self.gain_now;
                peak = peak.max(level.abs());
                squares += level * level;
                heard[c] = level * self.volume_now;
            }
            if self.jumped {
                self.jumped = false;
                self.declick = [self.last[0] - heard[0], self.last[1] - heard[1]];
            }
            for c in 0..2 {
                heard[c] += self.declick[c];
                self.declick[c] *= decay;
                if self.declick[c].abs() < 1e-5 {
                    self.declick[c] = 0.0;
                }
                out[c] += heard[c];
            }
            self.last = heard;
        }
        Some(((squares / (n * 2) as f32).sqrt(), peak))
    }

    /// Render `n` frames into `buf`; false if the deck is silent.
    fn render(&mut self, n: usize, output_rate: f64) -> bool {
        let speed = self.speed();
        let Some(track) = self.track.as_mut() else {
            return false;
        };
        let audio = &track.audio;
        let frames = audio.frames();
        let ratio = audio.sample_rate as f64 / output_rate;
        let out = &mut self.buf[..n * 2];
        if frames < 2 || (!self.playing && self.scratch_target.is_none()) {
            return false;
        }
        let stretched = (self.keylock || self.key_shift != 0.0) && self.scratch_target.is_none();
        if !stretched {
            self.stretch_read = None;
            let s = &audio.samples;
            let last = (frames - 1) as f64;
            for frame in out.as_chunks_mut::<2>().0 {
                // Scratching: glide towards the hand's position (reaching it
                // in ~15 ms), which plays the audio at the hand's speed and
                // direction; stops when the hand stops.
                let step = if let Some(target) = self.scratch_target {
                    let max = 8.0 * ratio;
                    ((target - self.position) / (0.015 * output_rate)).clamp(-max, max)
                } else {
                    ratio * speed
                };
                if self.position >= last && step >= 0.0 {
                    self.playing = self.playing && self.scratch_target.is_some();
                    frame.fill(0.0);
                    continue;
                }
                let p = self.position.max(0.0);
                // Linear interpolation between neighbouring frames.
                let i = p as usize;
                let t = (p - i as f64) as f32;
                frame[0] = (s[2 * i] as f32 * (1.0 - t) + s[2 * i + 2] as f32 * t) / 32768.0;
                frame[1] = (s[2 * i + 1] as f32 * (1.0 - t) + s[2 * i + 3] as f32 * t) / 32768.0;
                let next = (p + step).clamp(0.0, last);
                self.position = if self.scratch_target.is_none() && step > 0.0 {
                    in_loop(self.looping, next)
                } else {
                    next
                };
            }
            return true;
        }

        // Keylock / key shift: the stretcher changes tempo and pitch
        // independently. It delays its output, so it reads ahead of the
        // audible position by its latency.
        let step = ratio * speed;
        let stretch = &mut track.stretch;
        let lat_in = stretch.input_latency() as f64;
        let lat_out = stretch.output_latency() as f64 * step;
        let capacity = track.input.len() / 2;
        let pitch = 2f64.powf(self.key_shift / 12.0) * if self.keylock { 1.0 } else { speed };
        stretch.set_transpose_factor((ratio * pitch) as f32, None);
        let read = match self.stretch_read {
            Some(r) => r,
            None => {
                // Start afresh: feed the input just before the read point...
                let mut read = (self.position + lat_in).round();
                let pre = (lat_in as usize).min(capacity);
                fill(
                    &mut track.input[..pre * 2],
                    &audio.samples,
                    read as i64 - pre as i64,
                    self.looping,
                );
                stretch.reset();
                stretch.seek(&track.input[..pre * 2], step);
                self.stretch_carry = 0.0;
                // ...and run through the stretcher's output delay now, so
                // the sound starts the moment play is pressed (otherwise
                // the first ~60 ms would be silent).
                let mut left = stretch.output_latency();
                while left > 0 {
                    let k = left.min(CHUNK);
                    self.stretch_carry += k as f64 * step;
                    let count = (self.stretch_carry.floor() as usize).min(capacity);
                    self.stretch_carry -= count as f64;
                    fill(
                        &mut track.input[..count * 2],
                        &audio.samples,
                        read as i64,
                        self.looping,
                    );
                    stretch.process(&track.input[..count * 2], &mut track.scratch[..k * 2]);
                    read += count as f64;
                    left -= k;
                }
                read
            }
        };
        self.stretch_carry += n as f64 * step;
        let count = (self.stretch_carry.floor() as usize).min(capacity);
        self.stretch_carry -= count as f64;
        fill(
            &mut track.input[..count * 2],
            &audio.samples,
            read as i64,
            self.looping,
        );
        stretch.process(&track.input[..count * 2], &mut *out);
        let read = read + count as f64;
        // While looping, `read` runs on past the loop's end and `fill`
        // folds it back, so the stretcher hears the loop seamlessly.
        self.stretch_read = Some(read);
        self.position = in_loop(self.looping, (read - lat_in - lat_out).max(0.0));
        if self.position >= (frames - 1) as f64 {
            self.position = (frames - 1) as f64;
            self.playing = false;
            self.stretch_read = None;
        }
        true
    }
}

/// Copy frames `start..` of `samples` (stereo i16) into `out` as f32,
/// with silence outside the track; frames past an active loop's end are
/// read from the loop again.
fn fill(out: &mut [f32], samples: &[i16], start: i64, looping: Option<(f64, f64)>) {
    let frames = (samples.len() / 2) as i64;
    let lp = looping.map(|(s, e)| {
        (
            s.round() as i64,
            (e.round() as i64).max(s.round() as i64 + 1),
        )
    });
    for (k, frame) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let mut i = start + k as i64;
        if let Some((s, e)) = lp
            && i >= e
        {
            i = s + (i - s) % (e - s);
        }
        if (0..frames).contains(&i) {
            let i = i as usize * 2;
            frame[0] = samples[i] as f32 / 32768.0;
            frame[1] = samples[i + 1] as f32 / 32768.0;
        } else {
            frame.fill(0.0);
        }
    }
}

fn default_model() -> &'static MixerModel {
    eq::model(eq::DEFAULT_MODEL).unwrap_or(&eq::MODELS[0])
}

/// The mixer: applies commands and renders stereo frames.
struct Mixer {
    decks: [Deck; DECKS],
    master: Option<usize>,
    sync_mode: SyncMode,
    output_rate: f64,
    commands: Receiver<Command>,
    shared: Arc<[Shared; DECKS]>,
    /// Unloaded tracks etc. go here to be freed off the audio thread.
    trash: Sender<Garbage>,
    mix: Vec<f32>,
    limiter: Limiter,
    limit: bool,
    /// Stamped on every callback (None in tests).
    health: Option<Arc<Health>>,
    /// Which channel pair of the device gets the mix (0 = channels 1/2).
    pair: usize,
}

impl Mixer {
    fn new(
        output_rate: f64,
        commands: Receiver<Command>,
        shared: Arc<[Shared; DECKS]>,
        trash: Sender<Garbage>,
    ) -> Self {
        Mixer {
            decks: std::array::from_fn(|_| Deck::new(output_rate)),
            master: None,
            sync_mode: SyncMode::Beat,
            output_rate,
            commands,
            shared,
            trash,
            mix: vec![0.0; CHUNK * 2],
            limiter: Limiter::new(output_rate as f32),
            limit: true,
            health: None,
            pair: 0,
        }
    }

    fn apply_commands(&mut self) {
        while let Ok(cmd) = self.commands.try_recv() {
            match cmd {
                Command::Load(i, track) => {
                    let d = &mut self.decks[i];
                    Shared::store(&self.shared[i].duration_ms, track.audio.duration_ms());
                    if let Some(old) = d.track.replace(track) {
                        let _ = self.trash.send(Garbage::Track(old));
                    }
                    d.position = 0.0;
                    d.playing = false;
                    d.jumped = true;
                    d.stretch_read = None;
                    d.sync_offset = 0.0;
                    d.bar_phase = 0.0;
                    d.bar_len = 4.0;
                    d.looping = None;
                    self.shared[i].loaded.store(true, Ordering::Relaxed);
                }
                Command::Unload(i) => {
                    let d = &mut self.decks[i];
                    if let Some(old) = d.track.take() {
                        let _ = self.trash.send(Garbage::Track(old));
                    }
                    d.playing = false;
                    d.position = 0.0;
                    d.looping = None;
                    self.shared[i].loaded.store(false, Ordering::Relaxed);
                    Shared::store(&self.shared[i].duration_ms, 0.0);
                }
                Command::Play(i) => {
                    let d = &mut self.decks[i];
                    d.playing = d.track.is_some();
                    d.stretch_read = None;
                    if d.sync {
                        self.snap_to_master(i);
                    }
                }
                Command::Pause(i) => self.decks[i].playing = false,
                Command::Seek(i, ms) => {
                    let d = &mut self.decks[i];
                    if let Some(t) = &d.track {
                        d.position = (ms / 1000.0 * t.audio.sample_rate as f64)
                            .clamp(0.0, t.audio.frames() as f64);
                        d.stretch_read = None;
                        d.jumped = true;
                    }
                }
                Command::Volume(i, v) => self.decks[i].volume = v,
                Command::Gain(i, g) => self.decks[i].gain = g,
                Command::Tempo(i, t) => self.decks[i].tempo = t,
                Command::Nudge(i, amount) => {
                    let d = &mut self.decks[i];
                    if amount == 0.0 && d.nudge != 0.0 {
                        // Let go: sync keeps the offset the hand chose.
                        d.sync_offset = d.sync_error;
                    }
                    d.nudge = amount;
                }
                Command::Keylock(i, on) => self.decks[i].keylock = on,
                Command::KeyShift(i, s) => self.decks[i].key_shift = s,
                Command::Sync(i, on) => {
                    let d = &mut self.decks[i];
                    d.sync = on;
                    d.sync_offset = 0.0;
                    d.correction = 1.0;
                    if on && d.playing {
                        d.jumped = true;
                        self.snap_to_master(i);
                    }
                }
                Command::SyncMode(mode) => self.sync_mode = mode,
                Command::BarPhase(i, phase, per) => {
                    let d = &mut self.decks[i];
                    d.bar_phase = phase;
                    d.bar_len = per.max(1.0);
                }
                Command::Beats(i, mut beats) => {
                    if let Some(t) = self.decks[i].track.as_mut() {
                        let per_ms = t.audio.sample_rate as f64 / 1000.0;
                        beats.iter_mut().for_each(|b| *b *= per_ms);
                        std::mem::swap(&mut t.beats, &mut beats);
                    }
                    // The old list is freed off the audio thread.
                    let _ = self.trash.send(Garbage::Beats(beats));
                }
                Command::Master(m) => self.master = m,
                Command::Limiter(on) => {
                    if !on {
                        self.limiter.reset();
                    }
                    self.limit = on;
                }
                Command::Eq(i, band, knob) => self.decks[i].eq.set_knob(band, knob),
                Command::EqModel(model) => {
                    for d in &mut self.decks {
                        d.eq.set_model(model);
                    }
                }
                Command::ScratchStart(i) => {
                    let d = &mut self.decks[i];
                    if d.track.is_some() {
                        d.scratch_target = Some(d.position);
                    }
                }
                Command::ScratchMove(i, ms) => {
                    let d = &mut self.decks[i];
                    if let (Some(t), Some(_)) = (&d.track, d.scratch_target) {
                        let frames = (ms / 1000.0 * t.audio.sample_rate as f64)
                            .clamp(0.0, t.audio.frames() as f64);
                        d.scratch_target = Some(frames);
                    }
                }
                Command::ScratchEnd(i) => self.decks[i].scratch_target = None,
                Command::Loop(i, range) => {
                    let d = &mut self.decks[i];
                    let Some(t) = &d.track else { continue };
                    let per_ms = t.audio.sample_rate as f64 / 1000.0;
                    let last = (t.audio.frames().max(2) - 1) as f64;
                    let new = range
                        .map(|(s, e)| {
                            ((s * per_ms).clamp(0.0, last), (e * per_ms).clamp(0.0, last))
                        })
                        .filter(|(s, e)| e - s >= 1.0);
                    // The stretcher reads ahead: restart it where the read
                    // point no longer matches (left the loop, or it already
                    // read past the new end).
                    let restart = match (new, d.stretch_read) {
                        (_, None) => false,
                        (None, _) => d.looping.is_some(),
                        (Some((_, e)), Some(r)) => r >= e,
                    };
                    if restart {
                        d.stretch_read = None;
                    }
                    d.looping = new;
                }
            }
        }
    }

    /// For a deck following the master: its tempo, how far (in its own
    /// beats) it is off the master's beat or bar, and the span that offset
    /// wraps in (1 beat, or a bar in Bar mode). None if either has no grid.
    fn sync_target(&self, i: usize) -> Option<(f64, f64, f64)> {
        let m = self.master.filter(|m| *m != i)?;
        let (master, deck) = (&self.decks[m], &self.decks[i]);
        let (m_beat, _) = master.beat()?;
        let (d_beat, _) = deck.beat()?;
        // Tempos from the typical beat, not the one under the playhead.
        let (m_len, d_len) = (master.typical_beat_len()?, deck.typical_beat_len()?);
        let m_rate = master.track.as_ref()?.audio.sample_rate as f64;
        let d_rate = deck.track.as_ref()?.audio.sample_rate as f64;
        let m_bpm = 60.0 * m_rate / m_len * master.tempo;
        let d_bpm = 60.0 * d_rate / d_len;
        // Half or double time when that's closer (70 BPM against 140).
        let (k, tempo) = [0.5, 1.0, 2.0]
            .map(|k| (k, k * m_bpm / d_bpm))
            .into_iter()
            .min_by(|a, b| a.1.ln().abs().total_cmp(&b.1.ln().abs()))?;
        let tempo = tempo.clamp(0.5, 2.0);
        // Bars only line up at the same tempo and bar length.
        if self.sync_mode == SyncMode::Bar && k == 1.0 && deck.bar_len == master.bar_len {
            let (m_bar, d_bar) = (master.bar_pos()?, deck.bar_pos()?);
            return Some((tempo, wrap_span(d_bar - m_bar, deck.bar_len), deck.bar_len));
        }
        Some((tempo, wrap(d_beat - m_beat * k), 1.0))
    }

    /// Jump a deck onto the master's beat (when it starts or syncs while
    /// the master plays). Tempo mode only matches the tempo.
    fn snap_to_master(&mut self, i: usize) {
        let Some(m) = self.master.filter(|m| *m != i) else {
            return;
        };
        if !self.decks[m].playing {
            return;
        }
        let tempo_only = self.sync_mode == SyncMode::Tempo;
        if let (Some((tempo, error, span)), Some((_, len))) =
            (self.sync_target(i), self.decks[i].beat())
        {
            let d = &mut self.decks[i];
            d.tempo = tempo;
            if !tempo_only {
                d.position = (d.position - wrap_span(error - d.sync_offset, span) * len).max(0.0);
                d.stretch_read = None;
            }
        }
    }

    /// Synced decks: follow the master's tempo, and correct drift from its
    /// beat by speeding up or slowing down slightly.
    fn update_sync(&mut self) {
        let tempo_only = self.sync_mode == SyncMode::Tempo;
        for i in 0..DECKS {
            if !self.decks[i].sync {
                self.decks[i].correction = 1.0;
                continue;
            }
            let target = self.sync_target(i);
            let master_playing = self.master.is_some_and(|m| self.decks[m].playing);
            let d = &mut self.decks[i];
            let Some((tempo, error, span)) = target else {
                d.correction = 1.0;
                continue;
            };
            d.tempo = tempo;
            d.sync_error = error;
            if !tempo_only
                && master_playing
                && d.playing
                && d.nudge == 0.0
                && d.scratch_target.is_none()
            {
                // Close the gap within ~0.4 s, at most ±3 % faster/slower.
                let off = wrap_span(error - d.sync_offset, span);
                let beat_seconds = d.beat().map_or(0.5, |(_, len)| {
                    len / d
                        .track
                        .as_ref()
                        .map_or(44_100.0, |t| t.audio.sample_rate as f64)
                }) / tempo;
                d.correction = 1.0 - (off * beat_seconds / 0.4).clamp(-0.03, 0.03);
            } else {
                d.correction = 1.0;
            }
        }
    }

    /// Fill `out` (interleaved, `channels` per frame) with the mix.
    fn render<T: Sample + FromSample<f32>>(&mut self, out: &mut [T], channels: usize) {
        if let Some(h) = &self.health {
            h.beat();
        }
        self.apply_commands();
        for block in out.chunks_mut(CHUNK * channels) {
            let n = block.len() / channels;
            self.update_sync();
            let mix = &mut self.mix[..n * 2];
            mix.fill(0.0);
            for (d, shared) in self.decks.iter_mut().zip(self.shared.iter()) {
                let Some((rms, peak)) = d.add_to(mix, self.output_rate) else {
                    continue;
                };
                // For positive floats the bit patterns sort like the numbers,
                // so an atomic integer maximum keeps the loudest.
                shared.rms.fetch_max(rms.to_bits(), Ordering::Relaxed);
                shared.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
            }
            if self.limit {
                self.limiter.process(mix);
            }
            for (frame, lr) in block.chunks_mut(channels).zip(mix.as_chunks::<2>().0) {
                for (c, sample) in frame.iter_mut().enumerate() {
                    *sample = T::from_sample(match c.checked_sub(2 * self.pair) {
                        Some(0) => lr[0].clamp(-1.0, 1.0),
                        Some(1) => lr[1].clamp(-1.0, 1.0),
                        _ => 0.0,
                    });
                }
            }
        }
        for (d, s) in self.decks.iter().zip(self.shared.iter()) {
            let ms = d
                .track
                .as_ref()
                .map(|t| d.position / t.audio.sample_rate as f64 * 1000.0)
                .unwrap_or(0.0);
            Shared::store(&s.position_ms, ms);
            Shared::store(&s.tempo, d.tempo);
            Shared::store(&s.speed, d.speed());
            Shared::store(&s.beat, d.beat().map_or(f64::NAN, |(b, _)| b));
            s.playing.store(d.playing, Ordering::Relaxed);
        }
    }
}

/// An audio output the user can choose.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct OutputDevice {
    /// Stable id to save in settings.
    pub id: String,
    pub name: String,
    /// The system's current default output.
    pub is_default: bool,
}

/// The audio outputs on this computer.
pub fn output_devices() -> Vec<OutputDevice> {
    let host = cpal::default_host();
    let default_id = host
        .default_output_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string());
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let name = d.description().ok()?.name().to_string();
            Some(OutputDevice {
                is_default: Some(&id) == default_id.as_ref(),
                id,
                name,
            })
        })
        .collect()
}

/// Output options from Settings (0 = the device's own).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OutputSettings {
    pub sample_rate: u32,
    pub buffer_size: u32,
    /// Channel pair: 0 = 1/2, 1 = 3/4, ...
    pub pair: u32,
}

/// What a device can do, for the Settings pickers.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct OutputOptions {
    /// Most output channels any mode of the device has.
    pub channels: u32,
    /// Sample rates (Hz) the device supports, of the ones OpenCrate offers.
    pub sample_rates: Vec<u32>,
    /// Buffer range in frames, when the device reports one.
    pub buffer: Option<(u32, u32)>,
}

fn find_device(output: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    let chosen = output
        .and_then(|id| id.parse::<cpal::DeviceId>().ok())
        .and_then(|id| host.device_by_id(&id));
    chosen
        .or_else(|| host.default_output_device())
        .ok_or_else(|| Error::Unsupported("no audio output device found".into()))
}

/// What the selected device (None = the system default) supports.
pub fn output_options(output: Option<&str>) -> Result<OutputOptions> {
    const OFFERED: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
    let device = find_device(output)?;
    let configs: Vec<_> = device
        .supported_output_configs()
        .map_err(|e| Error::Unsupported(format!("audio output: {e}")))?
        .collect();
    let mut buffer: Option<(u32, u32)> = None;
    for c in &configs {
        if let cpal::SupportedBufferSize::Range { min, max } = c.buffer_size() {
            buffer = Some(buffer.map_or((*min, *max), |(a, b)| (a.min(*min), b.max(*max))));
        }
    }
    Ok(OutputOptions {
        channels: configs
            .iter()
            .map(|c| c.channels() as u32)
            .max()
            .unwrap_or(2),
        sample_rates: OFFERED
            .into_iter()
            .filter(|r| configs.iter().any(|c| c.contains_rate(*r)))
            .collect(),
        buffer,
    })
}

fn format_ok(f: cpal::SampleFormat) -> bool {
    matches!(
        f,
        cpal::SampleFormat::F32
            | cpal::SampleFormat::I16
            | cpal::SampleFormat::I32
            | cpal::SampleFormat::U16
    )
}

/// The stream config for the wanted settings, or None if the device has no
/// such mode (rate and channel count together).
fn wanted_config(
    device: &cpal::Device,
    default: &cpal::SupportedStreamConfig,
    wanted: OutputSettings,
) -> Option<cpal::SupportedStreamConfig> {
    let pair = wanted.pair as usize;
    let rate = if wanted.sample_rate == 0 {
        default.sample_rate()
    } else {
        wanted.sample_rate
    };
    let need = (2 * pair + 2) as u16;
    // The fewest channels that reach the pair (the device's own count when
    // that already does), at the wanted rate, f32 first.
    let mut modes: Vec<_> = device
        .supported_output_configs()
        .ok()?
        .filter(|c| c.channels() >= need && c.contains_rate(rate) && format_ok(c.sample_format()))
        .collect();
    modes.sort_by_key(|c| {
        (
            c.channels() != default.channels().max(need),
            c.channels(),
            c.sample_format() != cpal::SampleFormat::F32,
        )
    });
    modes.into_iter().next()?.try_with_sample_rate(rate)
}

fn open_stream(
    commands: Receiver<Command>,
    shared: Arc<[Shared; DECKS]>,
    output: Option<&str>,
    wanted: OutputSettings,
    health: Arc<Health>,
) -> Result<cpal::Stream> {
    let device = find_device(output)?;
    let default = device
        .default_output_config()
        .map_err(|e| Error::Unsupported(format!("audio output: {e}")))?;
    let (trash, trash_rx) = mpsc::channel::<Garbage>();
    // Frees unloaded tracks (tens of MB) away from the audio thread.
    std::thread::Builder::new()
        .name("krate-audio-free".into())
        .spawn(move || while trash_rx.recv().is_ok() {})?;
    let wants_custom = wanted != OutputSettings::default();
    let mut notes: Vec<String> = Vec::new();
    // Tries in order: what Settings asks for (rate, channels, buffer), the
    // same without the buffer, then the device's own. Playback never fails
    // just because a setting isn't supported.
    let mut attempts: Vec<(cpal::SupportedStreamConfig, cpal::BufferSize, usize)> = Vec::new();
    if wants_custom {
        match wanted_config(&device, &default, wanted) {
            Some(c) => {
                let pair = wanted.pair as usize;
                if wanted.buffer_size > 0 {
                    let fits = match c.buffer_size() {
                        cpal::SupportedBufferSize::Range { min, max } => {
                            (*min..=*max).contains(&wanted.buffer_size)
                        }
                        cpal::SupportedBufferSize::Unknown => true,
                    };
                    if fits {
                        attempts.push((c, cpal::BufferSize::Fixed(wanted.buffer_size), pair));
                    } else {
                        notes.push(format!(
                            "buffer of {} frames isn't supported",
                            wanted.buffer_size
                        ));
                    }
                }
                attempts.push((c, cpal::BufferSize::Default, pair));
            }
            None => {
                // Say which part is missing: the rate or the channel pair.
                let rate_only = OutputSettings { pair: 0, ..wanted };
                if wanted.pair > 0 && wanted_config(&device, &default, rate_only).is_some() {
                    notes.push(format!(
                        "outputs {}/{} aren't available",
                        2 * wanted.pair + 1,
                        2 * wanted.pair + 2
                    ));
                    if let Some(c) = wanted_config(&device, &default, rate_only) {
                        attempts.push((c, cpal::BufferSize::Default, 0));
                    }
                } else {
                    if wanted.sample_rate > 0 {
                        notes.push(format!("{} Hz isn't supported", wanted.sample_rate));
                    }
                    if wanted.pair > 0 {
                        notes.push(format!(
                            "outputs {}/{} aren't available",
                            2 * wanted.pair + 1,
                            2 * wanted.pair + 2
                        ));
                    }
                }
            }
        }
    }
    attempts.push((default, cpal::BufferSize::Default, 0));

    // A failed attempt hands its mixer back (see `MixerGuard`), so the
    // command channel survives to the next attempt.
    let mut commands = commands;
    let mut last_error = Error::Unsupported("no audio output mode worked".into());
    let tried = attempts.len();
    for (n, (config, buffer, pair)) in attempts.into_iter().enumerate() {
        let mut mixer = Mixer::new(
            config.sample_rate() as f64,
            commands,
            shared.clone(),
            trash.clone(),
        );
        mixer.health = Some(health.clone());
        mixer.pair = pair;
        let (back_tx, back_rx) = mpsc::channel::<Mixer>();
        let mut stream_config = config.config();
        stream_config.buffer_size = buffer;
        let result = match config.sample_format() {
            cpal::SampleFormat::F32 => {
                build::<f32>(&device, stream_config, mixer, &back_tx, &health)
            }
            cpal::SampleFormat::I16 => {
                build::<i16>(&device, stream_config, mixer, &back_tx, &health)
            }
            cpal::SampleFormat::I32 => {
                build::<i32>(&device, stream_config, mixer, &back_tx, &health)
            }
            cpal::SampleFormat::U16 => {
                build::<u16>(&device, stream_config, mixer, &back_tx, &health)
            }
            other => Err(Error::Unsupported(format!(
                "audio output format {other} isn't supported"
            ))),
        }
        .and_then(|stream| {
            stream
                .play()
                .map_err(|e| Error::Unsupported(format!("audio output: {e}")))?;
            Ok(stream)
        });
        match result {
            Ok(stream) => {
                if n > 0 && wants_custom && notes.is_empty() {
                    notes.push("the device didn't accept the requested mode".into());
                }
                if !notes.is_empty()
                    && let Ok(mut note) = health.notice.lock()
                {
                    *note = format!("{}; using the device's own", notes.join(", "));
                    log::warn!("audio output: {note}");
                }
                return Ok(stream);
            }
            Err(e) => {
                last_error = e;
                // The failed stream is gone, so its guard returned the mixer.
                match back_rx.try_recv() {
                    Ok(m) => commands = m.commands,
                    Err(_) => return Err(last_error),
                }
                if n + 1 < tried {
                    log::warn!("audio output mode failed ({last_error}); trying the next");
                }
            }
        }
    }
    Err(last_error)
}

/// Owns the mixer inside the stream's callback and sends it back when the
/// stream is dropped, so a failed attempt can be retried with the same
/// command channel.
struct MixerGuard {
    mixer: Option<Mixer>,
    back: Sender<Mixer>,
}

impl Drop for MixerGuard {
    fn drop(&mut self) {
        if let Some(m) = self.mixer.take() {
            let _ = self.back.send(m);
        }
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mixer: Mixer,
    back: &Sender<Mixer>,
    health: &Arc<Health>,
) -> Result<cpal::Stream> {
    let channels = config.channels as usize;
    let mut guard = MixerGuard {
        mixer: Some(mixer),
        back: back.clone(),
    };
    let health = health.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                if let Some(m) = guard.mixer.as_mut() {
                    m.render(data, channels);
                }
            },
            move |e| {
                eprintln!("audio output error: {e}");
                if let Ok(mut last) = health.error.lock() {
                    *last = e.to_string();
                }
            },
            None,
        )
        .map_err(|e| Error::Unsupported(format!("audio output: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_tempo_ignores_one_odd_beat() {
        // 131.9 BPM at 44.1 kHz, with the first interval a third longer
        // (beat 1 moved by hand).
        let len = 60.0 * 44_100.0 / 131.9;
        let mut beats = vec![0.0, len * 4.0 / 3.0];
        for n in 1..32 {
            beats.push(beats[1] + n as f64 * len);
        }
        // At the very start the single interval says 98.9 BPM...
        let (_, here) = beat_at(&beats, 0.0).unwrap();
        assert!((60.0 * 44_100.0 / here - 98.9).abs() < 0.1);
        // ...the typical one says 131.9, there and further on.
        for pos in [0.0, len * 5.0, len * 20.0] {
            let typical = typical_beat_len(&beats, pos).unwrap();
            assert!((60.0 * 44_100.0 / typical - 131.9).abs() < 0.01, "{pos}");
        }
    }

    fn mixer() -> (Mixer, Sender<Command>) {
        let (tx, rx) = mpsc::channel();
        let (trash, _trash_rx) = mpsc::channel();
        (
            Mixer::new(44_100.0, rx, Arc::new(Default::default()), trash),
            tx,
        )
    }

    fn mixer_with(audio: TrackAudio) -> (Mixer, Sender<Command>) {
        let (mut m, tx) = mixer();
        tx.send(Command::Load(0, Box::new(prepare(Arc::new(audio), &[]))))
            .unwrap();
        m.apply_commands();
        (m, tx)
    }

    fn ramp(frames: usize) -> TrackAudio {
        TrackAudio {
            sample_rate: 44_100,
            samples: (0..frames)
                .flat_map(|i| [(i % 1000) as i16, -((i % 1000) as i16)])
                .collect(),
            detail: Vec::new(),
            bands: Default::default(),
        }
    }

    #[test]
    fn meter_follows_gain_but_not_the_volume_fader() {
        let tone = TrackAudio {
            sample_rate: 44_100,
            samples: vec![8_192; 44_100 * 2], // a quarter of full scale
            detail: Vec::new(),
            bands: Default::default(),
        };
        let (mut m, tx) = mixer_with(tone);
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::Volume(0, 0.0)).unwrap();
        let level = |cell: &AtomicU32| f32::from_bits(cell.swap(0, Ordering::Relaxed));
        let mut out = vec![0.0f32; 4096];
        // Let the EQ settle, then measure.
        let mut measure = |m: &mut Mixer| {
            m.render(&mut out, 2);
            level(&m.shared[0].rms);
            level(&m.shared[0].peak);
            m.render(&mut out, 2);
            assert!(out.iter().all(|s| *s == 0.0), "the fader is down");
            (level(&m.shared[0].rms), level(&m.shared[0].peak))
        };
        let (rms, peak) = measure(&mut m);
        assert!((rms - 0.25).abs() < 0.01 && (peak - 0.25).abs() < 0.01);
        // +6 dB of gain doubles the level.
        tx.send(Command::Gain(0, gain_factor(6.0206))).unwrap();
        let (rms, _) = measure(&mut m);
        assert!((rms - 0.5).abs() < 0.01, "{rms}");
        // The knob's range is limited.
        assert!((gain_factor(40.0) - gain_factor(GAIN_RANGE_DB)).abs() < 1e-6);
    }

    #[test]
    fn play_pause_seek_and_the_fader_never_click() {
        // A constant level: any step in the output is the engine's doing.
        let flat = TrackAudio {
            sample_rate: 44_100,
            samples: vec![16_384; 44_100 * 2],
            detail: Vec::new(),
            bands: Default::default(),
        };
        let (mut m, tx) = mixer_with(flat);
        let mut out = vec![0.0f32; 4096];
        let mut previous = 0.0f32;
        let mut biggest = 0.0f32;
        for cmd in [
            Command::Play(0),
            Command::Volume(0, 0.2),
            Command::Volume(0, 1.0),
            Command::Seek(0, 500.0),
            Command::Pause(0),
            Command::Play(0),
        ] {
            tx.send(cmd).unwrap();
            m.render(&mut out, 2);
            for frame in out.as_chunks::<2>().0 {
                biggest = biggest.max((frame[0] - previous).abs());
                previous = frame[0];
            }
        }
        // Half of full scale, reached in small steps.
        assert!(previous > 0.4, "{previous}");
        assert!(biggest < 0.01, "{biggest}");
    }

    /// `seconds` of a 220 Hz tone with a click on every beat at `bpm`.
    fn clicks(seconds: usize, bpm: f64) -> TrackAudio {
        let rate = 44_100;
        let beat = (60.0 / bpm * rate as f64) as usize;
        TrackAudio {
            sample_rate: rate,
            samples: (0..seconds * rate as usize)
                .flat_map(|i| {
                    let tone = (i as f32 * 220.0 * std::f32::consts::TAU / rate as f32).sin();
                    let v = if i % beat < 200 {
                        20_000
                    } else {
                        (tone * 4_000.0) as i16
                    };
                    [v, v]
                })
                .collect(),
            detail: Vec::new(),
            bands: Default::default(),
        }
    }

    fn grid(bpm: f64) -> Vec<BeatMarker> {
        vec![BeatMarker {
            position_ms: 0.0,
            bpm,
            beats_per_bar: 4,
            beat_number: 1,
        }]
    }

    fn position_ms(m: &Mixer, deck: usize) -> f64 {
        Shared::load(&m.shared[deck].position_ms)
    }

    #[test]
    fn plays_seeks_pauses_and_reports_position() {
        let (mut m, tx) = mixer_with(ramp(44_100));
        m.limit = false; // exact samples, without its delay
        let mut out = vec![0.0f32; 2 * 441];
        m.render(&mut out, 2);
        assert!(out.iter().all(|s| *s == 0.0), "silent until play");

        tx.send(Command::Play(0)).unwrap();
        m.render(&mut out, 2);
        assert!((out[2] - 1.0 / 32768.0).abs() < 1e-7);
        assert!((out[3] + 1.0 / 32768.0).abs() < 1e-7);
        assert!((position_ms(&m, 0) - 10.0).abs() < 0.01); // 441 frames = 10 ms

        tx.send(Command::Seek(0, 500.0)).unwrap();
        tx.send(Command::Pause(0)).unwrap();
        m.render(&mut out, 2);
        assert!((position_ms(&m, 0) - 500.0).abs() < 0.01);
        assert!(!m.shared[0].playing.load(Ordering::Relaxed));
    }

    #[test]
    fn mix_goes_to_the_chosen_channel_pair() {
        let (mut m, tx) = mixer_with(ramp(44_100));
        m.pair = 1;
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::Seek(0, 500.0)).unwrap();
        let mut out = vec![0.0f32; 4 * 100];
        m.render(&mut out, 4);
        for frame in out.chunks(4) {
            assert_eq!((frame[0], frame[1]), (0.0, 0.0));
        }
        assert!(out.chunks(4).any(|f| f[2] != 0.0 || f[3] != 0.0));
    }

    #[test]
    fn tempo_changes_speed_and_track_end_stops() {
        let (mut m, tx) = mixer_with(ramp(1000));
        tx.send(Command::Tempo(0, 2.0)).unwrap();
        tx.send(Command::Play(0)).unwrap();
        let mut out = vec![0.0f32; 2 * 100];
        m.render(&mut out, 2);
        assert!((m.decks[0].position - 200.0).abs() < 1e-9);
        let mut long = vec![0.0f32; 2 * 1000];
        m.render(&mut long, 2);
        assert!(!m.decks[0].playing, "stops at the end");
    }

    #[test]
    fn nudge_speeds_up_while_held() {
        let (mut m, tx) = mixer_with(ramp(44_100));
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::Nudge(0, NUDGE)).unwrap();
        let mut out = vec![0.0f32; 2 * 1000];
        m.render(&mut out, 2);
        assert!((m.decks[0].position - 1040.0).abs() < 1e-6);
        tx.send(Command::Nudge(0, 0.0)).unwrap();
        m.render(&mut out, 2);
        assert!((m.decks[0].position - 2040.0).abs() < 1e-6);
    }

    #[test]
    fn keylock_keeps_time_and_makes_sound() {
        let (mut m, tx) = mixer_with(clicks(4, 120.0));
        tx.send(Command::Keylock(0, true)).unwrap();
        tx.send(Command::Tempo(0, 1.1)).unwrap();
        tx.send(Command::Play(0)).unwrap();
        let mut out = vec![0.0f32; 2 * 44_100];
        m.render(&mut out, 2);
        // One second at +10 %: about 1.1 s of the track went by.
        assert!(
            (position_ms(&m, 0) - 1100.0).abs() < 15.0,
            "{}",
            position_ms(&m, 0)
        );
        let loud = out[2 * 22_050..]
            .iter()
            .map(|s| s.abs())
            .fold(0.0, f32::max);
        assert!(loud > 0.1, "{loud}");
    }

    #[test]
    fn grid_expands_to_every_beat() {
        let beats = beats_from_grid(
            &[
                BeatMarker {
                    position_ms: 250.0,
                    bpm: 120.0,
                    beats_per_bar: 4,
                    beat_number: 1,
                },
                BeatMarker {
                    position_ms: 1250.0,
                    bpm: 60.0,
                    beats_per_bar: 4,
                    beat_number: 3,
                },
            ],
            3300.0,
        );
        assert_eq!(beats, vec![250.0, 750.0, 1250.0, 2250.0, 3250.0]);
        assert_eq!(beat_at(&[0.0, 100.0, 200.0], 150.0), Some((1.5, 100.0)));
    }

    #[test]
    fn sync_matches_tempo_and_beats_to_the_master() {
        let (mut m, tx) = mixer();
        let master = clicks(8, 120.0);
        let other = clicks(8, 125.0);
        let beats = |a: &TrackAudio, bpm| beats_from_grid(&grid(bpm), a.duration_ms());
        let (b0, b1) = (beats(&master, 120.0), beats(&other, 125.0));
        tx.send(Command::Load(0, Box::new(prepare(Arc::new(master), &b0))))
            .unwrap();
        tx.send(Command::Load(1, Box::new(prepare(Arc::new(other), &b1))))
            .unwrap();
        tx.send(Command::Master(Some(0))).unwrap();
        tx.send(Command::Play(0)).unwrap();
        let mut out = vec![0.0f32; 2 * 10_000];
        m.render(&mut out, 2);
        // Deck B starts a third of a beat off, synced.
        tx.send(Command::Seek(1, 160.0)).unwrap();
        tx.send(Command::Sync(1, true)).unwrap();
        tx.send(Command::Play(1)).unwrap();
        m.render(&mut out, 2);
        assert!((m.decks[1].tempo - 120.0 / 125.0).abs() < 1e-6);
        for _ in 0..10 {
            m.render(&mut out, 2);
        }
        let (a, _) = m.decks[0].beat().unwrap();
        let (b, _) = m.decks[1].beat().unwrap();
        assert!(wrap(a - b).abs() < 0.01, "beats {a} vs {b}");

        // Holding nudge moves it off the beat; sync keeps that offset.
        tx.send(Command::Nudge(1, NUDGE)).unwrap();
        for _ in 0..3 {
            m.render(&mut out, 2); // 30 000 frames at +4 %: ~0.05 beats
        }
        tx.send(Command::Nudge(1, 0.0)).unwrap();
        for _ in 0..10 {
            m.render(&mut out, 2);
        }
        let (a, _) = m.decks[0].beat().unwrap();
        let (b, _) = m.decks[1].beat().unwrap();
        let offset = wrap(b - a);
        assert!(offset > 0.03, "nudged ahead: {offset}");
        assert!((offset - m.decks[1].sync_offset).abs() < 0.01);
    }

    #[test]
    fn sync_modes_bar_and_tempo() {
        let run = |mode: SyncMode| {
            let (mut m, tx) = mixer();
            let master = clicks(8, 120.0);
            let other = clicks(8, 125.0);
            let beats = |a: &TrackAudio, bpm| beats_from_grid(&grid(bpm), a.duration_ms());
            let (b0, b1) = (beats(&master, 120.0), beats(&other, 125.0));
            tx.send(Command::Load(0, Box::new(prepare(Arc::new(master), &b0))))
                .unwrap();
            tx.send(Command::Load(1, Box::new(prepare(Arc::new(other), &b1))))
                .unwrap();
            tx.send(Command::SyncMode(mode)).unwrap();
            tx.send(Command::Master(Some(0))).unwrap();
            tx.send(Command::Play(0)).unwrap();
            let mut out = vec![0.0f32; 2 * 10_000];
            m.render(&mut out, 2);
            // A beat and a third off the master's beat.
            tx.send(Command::Seek(1, 600.0)).unwrap();
            tx.send(Command::Sync(1, true)).unwrap();
            tx.send(Command::Play(1)).unwrap();
            for _ in 0..12 {
                m.render(&mut out, 2);
            }
            (
                m.decks[0].beat().unwrap().0,
                m.decks[1].beat().unwrap().0,
                m.decks[1].tempo,
            )
        };
        let (a, b, tempo) = run(SyncMode::Bar);
        assert!((tempo - 120.0 / 125.0).abs() < 1e-6);
        assert!(wrap_span(a - b, 4.0).abs() < 0.02, "bars {a} vs {b}");
        let (a, b, _) = run(SyncMode::Beat);
        assert!(wrap(a - b).abs() < 0.02, "beats {a} vs {b}");
        // Tempo only: tempo follows, the phase is left alone.
        let (a, b, tempo) = run(SyncMode::Tempo);
        assert!((tempo - 120.0 / 125.0).abs() < 1e-6);
        assert!(wrap(a - b).abs() > 0.05, "phase moved: {a} vs {b}");
    }

    #[test]
    fn loops_jump_back_seamlessly_and_exit() {
        let (mut m, tx) = mixer_with(ramp(44_100));
        tx.send(Command::Seek(0, 100.0)).unwrap();
        tx.send(Command::Loop(0, Some((100.0, 200.0)))).unwrap();
        tx.send(Command::Play(0)).unwrap();
        // 250 ms of playing inside a 100 ms loop: 2.5 rounds.
        let mut out = vec![0.0f32; 2 * 11_025];
        m.render(&mut out, 2);
        let pos = position_ms(&m, 0);
        assert!((pos - 150.0).abs() < 0.5, "{pos}");
        // Every sample came from inside the loop (ramp value = frame % 1000).
        let inside = |v: f32| {
            let f = (v * 32768.0).round() as i64;
            (4410..8820).any(|frame| frame % 1000 == f)
        };
        // (After the few ms play fades in over.)
        assert!(out.iter().step_by(2).skip(2_000).all(|v| inside(*v)));
        // Leaving the loop: playback runs on past its end.
        tx.send(Command::Loop(0, None)).unwrap();
        m.render(&mut out, 2);
        assert!((position_ms(&m, 0) - 400.0).abs() < 0.5);
    }

    #[test]
    fn loops_with_keylock_stay_inside() {
        let (mut m, tx) = mixer_with(clicks(4, 120.0));
        tx.send(Command::Keylock(0, true)).unwrap();
        tx.send(Command::Seek(0, 1000.0)).unwrap();
        tx.send(Command::Loop(0, Some((1000.0, 1500.0)))).unwrap();
        tx.send(Command::Play(0)).unwrap();
        let mut out = vec![0.0f32; 2 * 4410];
        for _ in 0..30 {
            m.render(&mut out, 2);
            let pos = position_ms(&m, 0);
            assert!((1000.0..1500.0).contains(&pos), "{pos}");
        }
        let loud = out.iter().map(|s| s.abs()).fold(0.0, f32::max);
        assert!(loud > 0.05, "{loud}");
    }

    #[test]
    fn scratching_follows_the_hand_both_ways_then_resumes() {
        let (mut m, tx) = mixer_with(ramp(44_100));
        tx.send(Command::Seek(0, 500.0)).unwrap();
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::ScratchStart(0)).unwrap();
        let mut out = vec![0.0f32; 2 * 4410];
        m.render(&mut out, 2);
        // Hand still: position stays put although the deck is "playing".
        let pos = |m: &Mixer| m.decks[0].position / 44.1;
        assert!((pos(&m) - 500.0).abs() < 1.0);
        // Drag back 100 ms: it gets there (audibly, backwards).
        tx.send(Command::ScratchMove(0, 400.0)).unwrap();
        m.render(&mut out, 2);
        assert!((pos(&m) - 400.0).abs() < 1.0, "{}", pos(&m));
        assert!(out.iter().any(|s| *s != 0.0));
        // Let go: normal playback resumes from there.
        tx.send(Command::ScratchEnd(0)).unwrap();
        m.render(&mut out, 2);
        assert!((pos(&m) - 500.0).abs() < 1.0, "{}", pos(&m));
    }
}

#[cfg(test)]
mod start_tests {
    use super::*;

    /// Play must be instant: full level in the first 10 ms, with keylock
    /// too (the stretcher's start-up delay is run through beforehand).
    #[test]
    fn sound_starts_immediately_with_and_without_keylock() {
        let (tx, rx) = mpsc::channel();
        let (trash, _t) = mpsc::channel();
        let mut m = Mixer::new(44_100.0, rx, Arc::new(Default::default()), trash);
        let rate = 44_100usize;
        let samples: Vec<i16> = (0..rate * 4)
            .flat_map(|i| {
                let v = ((i as f32 * 220.0 * std::f32::consts::TAU / rate as f32).sin() * 16_000.0)
                    as i16;
                [v, v]
            })
            .collect();
        let audio = TrackAudio {
            sample_rate: 44_100,
            samples,
            detail: vec![],
            bands: Default::default(),
        };
        tx.send(Command::Load(0, Box::new(prepare(Arc::new(audio), &[]))))
            .unwrap();
        for keylock in [false, true] {
            tx.send(Command::Keylock(0, keylock)).unwrap();
            tx.send(Command::Seek(0, 1000.0)).unwrap();
            tx.send(Command::Play(0)).unwrap();
            let mut out = vec![0.0f32; 2 * 8820];
            m.render(&mut out, 2);
            let rms = |a: &[f32]| (a.iter().map(|s| s * s).sum::<f32>() / a.len() as f32).sqrt();
            let first = rms(&out[..2 * 441]);
            assert!(first > 0.3, "keylock={keylock}: first 10 ms at {first}");
            tx.send(Command::Pause(0)).unwrap();
        }
    }
}
