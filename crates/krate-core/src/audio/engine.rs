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

/// Number of decks (A, B, C, D = 0..3).
pub const DECKS: usize = 4;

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

/// The sharp-cut crossfader's slope: how far from an end (of the -1..1
/// travel) the far deck reaches full level.
const CUT_WIDTH: f32 = 0.05;

/// How strongly the gradual and fast volume fader curves bend.
const FADER_BEND: f32 = 2.5;

/// Externally driven decks (DVS): fastest speed either way.
const EXTERNAL_MAX_SPEED: f64 = 8.0;
/// How quickly an externally driven deck takes on a new speed, which
/// smooths out jitter in the readings.
const EXTERNAL_SMOOTH_SECONDS: f64 = 0.005;
/// How quickly it closes the gap to a fed position...
const EXTERNAL_CORRECT_SECONDS: f64 = 0.1;
/// ...running at most this much faster or slower while doing so.
const EXTERNAL_MAX_CORRECTION: f64 = 0.25;
/// A fed position further off than this is jumped to (a needle drop).
const EXTERNAL_JUMP_SECONDS: f64 = 0.1;
/// Slower than this the sound fades out, as a stopped record is silent.
const EXTERNAL_QUIET_SPEED: f64 = 0.05;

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

/// How the level rises along a channel's volume fader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FaderCurve {
    /// The level follows the fader's position.
    #[default]
    Linear,
    /// Quiet over most of the travel, rising steeply near the top: fine
    /// control for long blends.
    Gradual,
    /// Loud almost at once, then little change: for cutting in.
    Fast,
}

impl FaderCurve {
    /// From the setting's value ("linear", "gradual", "fast"); anything else
    /// is Linear.
    pub fn from_setting(value: &str) -> FaderCurve {
        match value {
            "gradual" => FaderCurve::Gradual,
            "fast" => FaderCurve::Fast,
            _ => FaderCurve::Linear,
        }
    }

    /// The level with the fader at `position` (0 = closed, 1 = fully up).
    fn gain(self, position: f32) -> f32 {
        // Every curve ends at the same two points; above full is left alone.
        if position >= 1.0 {
            return position;
        }
        let position = position.max(0.0);
        match self {
            FaderCurve::Linear => position,
            FaderCurve::Gradual => position.powf(FADER_BEND),
            FaderCurve::Fast => 1.0 - (1.0 - position).powf(FADER_BEND),
        }
    }
}

/// How the crossfader fades between decks A and C (-1) and decks B and D (+1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossfaderCurve {
    /// Both sides at full level in the middle; the far side fades out
    /// smoothly (a cosine) as the fader leaves the middle.
    #[default]
    Smooth,
    /// Constant power: both sides 3 dB down in the middle, so a blend of two
    /// tracks keeps about the same loudness across the whole travel.
    Power,
    /// Straight lines: both sides at half level (6 dB down) in the middle.
    Linear,
    /// Sharp cut, for scratching: both sides at full level except right at
    /// the ends.
    Cut,
}

impl CrossfaderCurve {
    /// From the setting's value ("smooth", "power", "linear", "cut");
    /// anything else is Smooth.
    pub fn from_setting(value: &str) -> CrossfaderCurve {
        match value {
            "cut" => CrossfaderCurve::Cut,
            "power" => CrossfaderCurve::Power,
            "linear" => CrossfaderCurve::Linear,
            _ => CrossfaderCurve::Smooth,
        }
    }

    /// The level of each deck with the fader at `position` (-1..1). A and C
    /// are on the left (-1) side, B and D on the right (+1).
    fn gains(self, position: f32) -> [f32; DECKS] {
        std::array::from_fn(|deck| {
            // How far the fader is away from this deck's side.
            let away = if deck % 2 == 0 { position } else { -position };
            match self {
                CrossfaderCurve::Smooth => {
                    (away.max(0.0) * std::f32::consts::FRAC_PI_2).cos().max(0.0)
                }
                // 1 - away: 2 on the deck's own end, 0 on the other.
                CrossfaderCurve::Power => {
                    ((1.0 - away) * std::f32::consts::FRAC_PI_4).sin().max(0.0)
                }
                CrossfaderCurve::Linear => ((1.0 - away) / 2.0).clamp(0.0, 1.0),
                CrossfaderCurve::Cut => ((1.0 - away) / CUT_WIDTH).clamp(0.0, 1.0),
            }
        })
    }
}

/// Where the decks are mixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputMode {
    /// OpenCrate mixes the decks into one stereo output.
    #[default]
    Internal,
    /// Each deck has its own stereo output, for a hardware mixer.
    External,
}

impl OutputMode {
    /// From the setting's value ("internal", "external"); anything else is
    /// Internal.
    pub fn from_setting(value: &str) -> OutputMode {
        match value {
            "external" => OutputMode::External,
            _ => OutputMode::Internal,
        }
    }
}

/// Which channel pairs of the device get what (pair 0 = channels 1/2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Routing {
    /// The mix, and optionally the headphones.
    Internal { master: usize, cue: Option<usize> },
    /// Each deck on its own pair. A and B always have one; C and D are
    /// None (silent) when the device doesn't have the outputs.
    External { decks: [Option<usize>; DECKS] },
}

impl Default for Routing {
    fn default() -> Self {
        Routing::Internal {
            master: 0,
            cue: None,
        }
    }
}

impl Routing {
    /// Output channels needed to reach every pair.
    fn channels(self) -> u16 {
        let highest = match self {
            Routing::Internal { master, cue } => master.max(cue.unwrap_or(0)),
            Routing::External { decks } => decks.into_iter().flatten().max().unwrap_or(0),
        };
        u16::try_from(2 * highest + 2).unwrap_or(u16::MAX)
    }
}

/// The routings that would do for these settings, best first. The last one
/// is always the plain mix on channels 1/2.
fn routings(wanted: OutputSettings) -> Vec<Routing> {
    let mut list = Vec::new();
    let [a, b, c, d] = wanted.deck_pairs.map(|p| p as usize);
    if wanted.mode == OutputMode::External && a != b {
        // C and D only on outputs of their own, as many as the device has.
        let c = (c != a && c != b).then_some(c);
        let d = (d != a && d != b && Some(d) != c).then_some(d);
        for (c, d) in [(c, d), (c, None), (None, d), (None, None)] {
            let routing = Routing::External {
                decks: [Some(a), Some(b), c, d],
            };
            if !list.contains(&routing) {
                list.push(routing);
            }
        }
    }
    let master = wanted.pair as usize;
    // Headphones can't share the mix's outputs.
    let cue = wanted.cue_pair.map(|c| c as usize).filter(|c| *c != master);
    list.push(Routing::Internal { master, cue });
    if cue.is_some() {
        list.push(Routing::Internal { master, cue: None });
    }
    if master > 0 {
        list.push(Routing::default());
    }
    list
}

/// What was asked for in Settings that the device couldn't do.
fn output_notes(
    wanted: OutputSettings,
    rate: u32,
    fixed_buffer: bool,
    got: Routing,
) -> Vec<String> {
    let name = |pair: u32| format!("{}/{}", 2 * pair + 1, 2 * pair + 2);
    let mut notes = Vec::new();
    if wanted.sample_rate > 0 && rate != wanted.sample_rate {
        notes.push(format!("{} Hz isn't supported", wanted.sample_rate));
    }
    if wanted.buffer_size > 0 && !fixed_buffer {
        notes.push(format!(
            "buffer of {} frames isn't supported",
            wanted.buffer_size
        ));
    }
    let Routing::Internal { master, cue } = got else {
        return notes;
    };
    if wanted.mode == OutputMode::External {
        let [a, b, ..] = wanted.deck_pairs;
        notes.push(if a == b {
            "decks A and B are set to the same outputs".to_string()
        } else {
            format!(
                "external mixer outputs {} and {} aren't available",
                name(a),
                name(b)
            )
        });
    }
    if master != wanted.pair as usize {
        notes.push(format!("outputs {} aren't available", name(wanted.pair)));
    }
    if let (Some(c), None) = (wanted.cue_pair, cue) {
        notes.push(if c == wanted.pair {
            "headphones can't use the main outputs".to_string()
        } else {
            format!("headphone outputs {} aren't available", name(c))
        });
    }
    notes
}

/// Why loaded decks can't be heard with an external mixer: they have no
/// outputs of their own. None if every loaded deck has them.
fn silent_decks(routing: Routing, wanted: [u32; DECKS], loaded: [bool; DECKS]) -> Option<String> {
    let Routing::External { decks } = routing else {
        return None;
    };
    let problems: Vec<String> = (0..DECKS)
        .filter(|&i| loaded[i] && decks[i].is_none())
        .map(|i| {
            let letter = char::from(b'A' + i as u8);
            let pair = wanted[i];
            let used = decks.iter().flatten().any(|p| *p == pair as usize);
            if used {
                format!("deck {letter} is silent: it is set to the same outputs as another deck")
            } else {
                format!(
                    "deck {letter} is silent: outputs {}/{} aren't available",
                    2 * pair + 1,
                    2 * pair + 2
                )
            }
        })
        .collect();
    (!problems.is_empty()).then(|| problems.join(", "))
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
    /// Crossfader position, -1 (A) .. 1 (B).
    Crossfader(f32),
    CrossfaderCurve(CrossfaderCurve),
    FaderCurve(FaderCurve),
    /// Hear the deck in the headphones (before its fader).
    Pfl(usize, bool),
    /// Headphones: 0 = cued decks only .. 1 = the mix only.
    CueMix(f32),
    HeadphoneVolume(f32),
    /// Hand the deck's speed over to an outside source (DVS), or take it back.
    External(usize, bool),
    /// The outside source's speed, and position (ms) if it knows it.
    ExternalMove(usize, f64, Option<f64>),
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
    /// Driven from outside (DVS).
    external: AtomicBool,
    /// Position and when it was taken, packed into one number so both are
    /// read together: the ms as f32 bits (high half), [`micros`] (low).
    timed: AtomicU64,
}

/// A microsecond clock that wraps every 71 minutes: only differences between
/// two nearby readings mean anything (`wrapping_sub` gets them right).
fn micros() -> u32 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_micros() as u32
}

/// The longest a published position is carried forward (an output that
/// stalls shouldn't run it away).
const MAX_EXTRAPOLATION_US: u32 = 50_000;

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
            external: AtomicBool::new(false),
            timed: AtomicU64::new(0),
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
    /// A loaded deck that can't be heard (external mixer, no outputs for it).
    pub deck_problem: Option<String>,
    /// Each deck has its own output (volume, crossfader and limiter are
    /// bypassed).
    pub external_mixer: bool,
    /// There is a headphone output.
    pub headphones: bool,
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
    routing: Routing,
    /// The deck outputs asked for (see `OutputSettings`).
    deck_pairs: [u32; DECKS],
    sample_rate: u32,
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
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(Routing, u32)>>();
        let shared = decks.clone();
        let health = Arc::new(Health::default());
        let stream_health = health.clone();
        // Some platforms don't let an audio stream move between threads,
        // so one thread creates it and keeps it alive until `stop` drops.
        std::thread::Builder::new()
            .name("krate-audio".into())
            .spawn(move || {
                match open_stream(rx, shared, output.as_deref(), wanted, stream_health) {
                    Ok((stream, routing, rate)) => {
                        let _ = ready_tx.send(Ok((routing, rate)));
                        let _ = stop_rx.recv(); // blocks until the Engine is dropped
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })?;
        let (routing, sample_rate) = ready_rx
            .recv()
            .map_err(|_| Error::Unsupported("the audio thread didn't start".into()))??;
        Ok(Engine {
            commands,
            decks,
            health,
            routing,
            deck_pairs: wanted.deck_pairs,
            sample_rate,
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
        let mut loaded = [false; DECKS];
        loaded[deck] = true;
        if let Some(problem) = silent_decks(self.routing, self.deck_pairs, loaded) {
            log::warn!("audio output: {problem}");
        }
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

    fn finite(value: f64) -> Result<()> {
        if value.is_finite() {
            Ok(())
        } else {
            Err(Error::Unsupported("not a number".into()))
        }
    }

    /// Move the crossfader: -1 = decks A and C only .. 0 = all .. 1 = decks
    /// B and D only.
    /// Without effect with an external mixer.
    pub fn set_crossfader(&self, position: f32) -> Result<()> {
        Self::finite(position.into())?;
        self.send(Command::Crossfader(position.clamp(-1.0, 1.0)))
    }
    pub fn set_fader_curve(&self, curve: FaderCurve) -> Result<()> {
        self.send(Command::FaderCurve(curve))
    }

    pub fn set_crossfader_curve(&self, curve: CrossfaderCurve) -> Result<()> {
        self.send(Command::CrossfaderCurve(curve))
    }
    /// Cue a deck in the headphones (after gain and EQ, before the volume
    /// fader and crossfader).
    pub fn set_pfl(&self, deck: usize, on: bool) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Pfl(deck, on))
    }
    /// What the headphones hear: 0 = the cued decks only (the start value)
    /// .. 1 = the mix only.
    pub fn set_cue_mix(&self, mix: f32) -> Result<()> {
        Self::finite(mix.into())?;
        self.send(Command::CueMix(mix.clamp(0.0, 1.0)))
    }
    /// Headphone volume, 0..1.
    pub fn set_headphone_volume(&self, volume: f32) -> Result<()> {
        Self::finite(volume.into())?;
        self.send(Command::HeadphoneVolume(volume.clamp(0.0, 1.0)))
    }

    /// Switch a deck to being driven from outside (DVS), or back. While it
    /// is, the deck sounds like a record moved by `external_move`: play,
    /// pause, tempo, nudge, sync, scratching, keylock and key shift have no
    /// effect (they apply again afterwards). It starts at the speed the
    /// deck had, and keeps playing afterwards if it was moving forwards.
    pub fn set_external(&self, deck: usize, on: bool) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::External(deck, on))
    }
    /// The speed of an externally driven deck (1.0 = normal, 0 = stopped,
    /// negative = backwards), and where the record is (ms) when the source
    /// knows that. Without a position, loops still apply and a seek moves
    /// the deck; with one, the deck is held to it (large differences jump).
    /// The speed holds until the next call.
    pub fn external_move(&self, deck: usize, speed: f64, position_ms: Option<f64>) -> Result<()> {
        Self::check(deck)?;
        Self::finite(speed)?;
        Self::finite(position_ms.unwrap_or(0.0))?;
        let speed = speed.clamp(-EXTERNAL_MAX_SPEED, EXTERNAL_MAX_SPEED);
        self.send(Command::ExternalMove(deck, speed, position_ms))
    }

    /// The output's sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    /// Whether the audio thread has the deck driven from outside (a moment
    /// after `set_external`).
    pub fn is_external(&self, deck: usize) -> Result<bool> {
        Self::check(deck)?;
        Ok(self.decks[deck].external.load(Ordering::Relaxed))
    }
    /// Where the deck is right now (ms): the last position the audio thread
    /// reported, carried forward at the deck's speed. For DVS, which needs it
    /// more exactly than `state` gives, and without resetting the meters.
    pub fn position_now(&self, deck: usize) -> Result<f64> {
        Self::check(deck)?;
        let d = &self.decks[deck];
        let timed = d.timed.load(Ordering::Relaxed);
        let position = f64::from(f32::from_bits((timed >> 32) as u32));
        if !d.playing.load(Ordering::Relaxed) {
            return Ok(position);
        }
        let age = micros()
            .wrapping_sub(timed as u32)
            .min(MAX_EXTRAPOLATION_US);
        Ok(position + Shared::load(&d.speed) * f64::from(age) / 1000.0)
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
        let deck_problem = silent_decks(
            self.routing,
            self.deck_pairs,
            std::array::from_fn(|i| self.decks[i].loaded.load(Ordering::Relaxed)),
        );
        // In the notice too, which Settings → Audio shows.
        let notice = [Some(notice).filter(|n| !n.is_empty()), deck_problem.clone()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
        AudioStatus {
            notice: (!notice.is_empty()).then_some(notice),
            deck_problem,
            external_mixer: matches!(self.routing, Routing::External { .. }),
            headphones: matches!(self.routing, Routing::Internal { cue: Some(_), .. }),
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

/// A deck driven from outside (DVS).
struct External {
    /// The speed last fed in, and the smoothed one being played.
    speed: f64,
    speed_now: f64,
    /// Where the record is (frames), moved along at `speed` between feeds.
    target: Option<f64>,
    /// Fades the sound out as the record comes to a stop.
    level: f32,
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
    /// The crossfader's level for this deck.
    cross: f32,
    /// How `volume` turns into a level.
    fader_curve: FaderCurve,
    /// Cued in the headphones.
    pfl: bool,
    external: Option<External>,
    /// `gain`, `volume * cross` and `pfl` as applied right now, moving
    /// towards them.
    gain_now: f32,
    fader_now: f32,
    pfl_now: f32,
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
            cross: 1.0,
            fader_curve: FaderCurve::default(),
            pfl: false,
            external: None,
            gain_now: 1.0,
            fader_now: 1.0,
            pfl_now: 0.0,
            was_sounding: false,
            jumped: false,
            last: [0.0; 2],
            declick: [0.0; 2],
        }
    }

    fn speed(&self) -> f64 {
        match &self.external {
            Some(x) => x.speed_now,
            None => self.tempo * (1.0 + self.nudge) * self.correction,
        }
    }

    /// Moving: playing, or the outside source's record turns.
    fn is_playing(&self) -> bool {
        match &self.external {
            Some(x) => self.track.is_some() && x.speed_now.abs() > 0.01,
            None => self.playing,
        }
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

    /// Add the deck's next block to `mix` (stereo), through EQ, gain,
    /// volume and crossfader (the last two skipped with `bypass`), and to
    /// the headphones' `cue` before them if cued. Returns the channel
    /// meter's (RMS, peak), or None when the deck is silent and has nothing
    /// left to fade out.
    fn add_to(
        &mut self,
        mix: &mut [f32],
        mut cue: Option<&mut [f32]>,
        output_rate: f64,
        bypass: bool,
    ) -> Option<(f32, f32)> {
        let n = mix.len() / 2;
        let sounding = self.render(n, output_rate);
        if sounding != self.was_sounding {
            self.jumped = true;
            self.was_sounding = sounding;
        }
        let fader = if bypass {
            1.0
        } else {
            self.fader_curve.gain(self.volume) * self.cross
        };
        let pfl = if self.pfl { 1.0 } else { 0.0 };
        if sounding {
            self.eq.process(&mut self.buf[..n * 2]);
        } else {
            // Nothing to ramp while silent.
            self.gain_now = self.gain;
            self.fader_now = fader;
            self.pfl_now = pfl;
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
        for (k, (frame, out)) in blocks.iter().zip(mix.as_chunks_mut::<2>().0).enumerate() {
            self.gain_now += (self.gain - self.gain_now).clamp(-step, step);
            self.fader_now += (fader - self.fader_now).clamp(-step, step);
            self.pfl_now += (pfl - self.pfl_now).clamp(-step, step);
            // Before the fader (`last` and `declick` too).
            let mut heard = [0.0; 2];
            for c in 0..2 {
                let level = frame[c] * self.gain_now;
                peak = peak.max(level.abs());
                squares += level * level;
                heard[c] = level;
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
                out[c] += heard[c] * self.fader_now;
                if let Some(cue) = cue.as_deref_mut() {
                    cue[2 * k + c] += heard[c] * self.pfl_now;
                }
            }
            self.last = heard;
        }
        Some(((squares / (n * 2) as f32).sqrt(), peak))
    }

    /// `render` for an externally driven deck: the audio follows the fed
    /// speed (either way) like a record, never time-stretched.
    fn render_external(&mut self, n: usize, output_rate: f64) -> bool {
        let (Some(track), Some(x)) = (self.track.as_ref(), self.external.as_mut()) else {
            return false;
        };
        let s = &track.audio.samples;
        let frames = track.audio.frames();
        if frames < 2 {
            return false;
        }
        self.stretch_read = None;
        let last = (frames - 1) as f64;
        let ratio = track.audio.sample_rate as f64 / output_rate;
        let smooth = |seconds: f64| 1.0 - (-1.0 / (seconds * output_rate)).exp();
        let k_speed = smooth(EXTERNAL_SMOOTH_SECONDS);
        let k_level = smooth(f64::from(DECLICK_SECONDS)) as f32;
        for frame in self.buf[..n * 2].as_chunks_mut::<2>().0 {
            x.speed_now += (x.speed - x.speed_now) * k_speed;
            let mut step = ratio * x.speed_now;
            let p = self.position.clamp(0.0, last);
            if let Some(target) = x.target.as_mut() {
                let max = ratio * EXTERNAL_MAX_CORRECTION;
                let gap = target.clamp(0.0, last) - p;
                step += (gap / (EXTERNAL_CORRECT_SECONDS * output_rate)).clamp(-max, max);
                *target += ratio * x.speed;
            }
            let mut next = (p + step).clamp(0.0, last);
            let moved = (next - p).abs() / ratio;
            let want = (moved / EXTERNAL_QUIET_SPEED).min(1.0) as f32;
            x.level += (want - x.level) * k_level;
            *frame = sample_at(s, p).map(|v| v * x.level);
            // A fed position decides where the record is; loops don't.
            if x.target.is_none() {
                if step > 0.0 {
                    next = in_loop(self.looping, next);
                } else if let Some((start, end)) = self.looping
                    && p >= start
                    && next < start
                {
                    next = end - (start - next) % (end - start);
                }
            }
            self.position = next;
        }
        true
    }

    /// Render `n` frames into `buf`; false if the deck is silent.
    fn render(&mut self, n: usize, output_rate: f64) -> bool {
        if self.external.is_some() {
            return self.render_external(n, output_rate);
        }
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
                let p = self.position.clamp(0.0, last);
                *frame = sample_at(s, p);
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

/// The stereo sound at `pos` (frames, within the audio, which has at least
/// two), by linear interpolation between neighbouring frames.
fn sample_at(samples: &[i16], pos: f64) -> [f32; 2] {
    // The last frame is read as "all the way from the one before it".
    let i = (pos as usize).min(samples.len() / 2 - 2);
    let t = (pos - i as f64) as f32;
    let at = |j: usize| f32::from(samples[j]);
    [0, 1].map(|c| (at(2 * i + c) * (1.0 - t) + at(2 * i + 2 + c) * t) / 32768.0)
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

/// Write a stereo frame to a channel pair of the device's frame (as far as
/// the device has those channels).
fn put_pair<T: Sample + FromSample<f32>>(frame: &mut [T], pair: usize, lr: &[f32]) {
    for (c, v) in lr.iter().enumerate() {
        if let Some(sample) = frame.get_mut(2 * pair + c) {
            *sample = T::from_sample(v.clamp(-1.0, 1.0));
        }
    }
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
    /// Which channel pairs of the device get what.
    routing: Routing,
    /// The cued decks, then the headphones' sound.
    cue: Vec<f32>,
    /// Delays the cued decks as much as `limiter` delays the mix, so the two
    /// line up in the headphones.
    cue_limiter: Limiter,
    crossfader: f32,
    curve: CrossfaderCurve,
    /// Headphone cue/mix balance and volume: wanted, and as applied now.
    cue_mix: f32,
    cue_mix_now: f32,
    phones: f32,
    phones_now: f32,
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
            routing: Routing::default(),
            cue: vec![0.0; CHUNK * 2],
            cue_limiter: Limiter::new(output_rate as f32),
            crossfader: 0.0,
            curve: CrossfaderCurve::default(),
            cue_mix: 0.0,
            cue_mix_now: 0.0,
            phones: 1.0,
            phones_now: 1.0,
        }
    }

    fn apply_crossfader(&mut self) {
        let gains = self.curve.gains(self.crossfader);
        for (d, g) in self.decks.iter_mut().zip(gains) {
            d.cross = g;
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
                    if let Some(x) = d.external.as_mut() {
                        x.target = None;
                    }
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
                        if let Some(x) = d.external.as_mut() {
                            x.target = None;
                        }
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
                        self.cue_limiter.reset();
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
                    if d.track.is_some() && d.external.is_none() {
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
                Command::Crossfader(position) => {
                    self.crossfader = position;
                    self.apply_crossfader();
                }
                Command::FaderCurve(curve) => {
                    for d in &mut self.decks {
                        d.fader_curve = curve;
                    }
                }
                Command::CrossfaderCurve(curve) => {
                    self.curve = curve;
                    self.apply_crossfader();
                }
                Command::Pfl(i, on) => self.decks[i].pfl = on,
                Command::CueMix(mix) => self.cue_mix = mix,
                Command::HeadphoneVolume(v) => self.phones = v,
                Command::External(i, true) => {
                    let d = &mut self.decks[i];
                    if d.external.is_none() {
                        let speed = if d.playing { d.speed() } else { 0.0 };
                        d.external = Some(External {
                            speed,
                            speed_now: speed,
                            target: None,
                            level: if d.playing { 1.0 } else { 0.0 },
                        });
                        d.scratch_target = None;
                        d.jumped = true;
                    }
                }
                Command::External(i, false) => {
                    let d = &mut self.decks[i];
                    if let Some(x) = d.external.take() {
                        d.playing = d.track.is_some() && x.speed_now > 0.5;
                        d.stretch_read = None;
                        d.jumped = true;
                    }
                }
                Command::ExternalMove(i, speed, ms) => {
                    let d = &mut self.decks[i];
                    let Some(x) = d.external.as_mut() else {
                        continue;
                    };
                    x.speed = speed;
                    let rate = d.track.as_ref().map(|t| t.audio.sample_rate as f64);
                    x.target = ms.zip(rate).map(|(ms, rate)| ms / 1000.0 * rate);
                    if let (Some(target), Some(t)) = (x.target, d.track.as_ref()) {
                        let at = target.clamp(0.0, t.audio.frames() as f64);
                        let far = EXTERNAL_JUMP_SECONDS * t.audio.sample_rate as f64;
                        if (at - d.position).abs() > far {
                            d.position = at;
                            d.jumped = true;
                        }
                    }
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
        // An outside source's record that crawls or runs backwards gives no
        // tempo to follow.
        let m_tempo = match &master.external {
            Some(x) if x.speed_now < 0.5 => return None,
            Some(x) => x.speed_now,
            None => master.tempo,
        };
        let m_bpm = 60.0 * m_rate / m_len * m_tempo;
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
        if !self.decks[m].is_playing() || self.decks[i].external.is_some() {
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
            if !self.decks[i].sync || self.decks[i].external.is_some() {
                self.decks[i].correction = 1.0;
                continue;
            }
            let target = self.sync_target(i);
            let master_playing = self.master.is_some_and(|m| self.decks[m].is_playing());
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
        let external = matches!(self.routing, Routing::External { .. });
        let headphones = matches!(self.routing, Routing::Internal { cue: Some(_), .. });
        let ramp = 1.0 / (RAMP_SECONDS * self.output_rate as f32);
        for block in out.chunks_mut(CHUNK * channels) {
            let n = block.len() / channels;
            self.update_sync();
            let mix = &mut self.mix[..n * 2];
            let cue = &mut self.cue[..n * 2];
            mix.fill(0.0);
            cue.fill(0.0);
            if external {
                block.fill(T::from_sample(0.0f32));
            }
            for (i, (d, shared)) in self.decks.iter_mut().zip(self.shared.iter()).enumerate() {
                // With an external mixer each deck is rendered on its own
                // and written straight to its pair.
                if external {
                    mix.fill(0.0);
                }
                let cued = headphones.then_some(&mut *cue);
                let Some((rms, peak)) = d.add_to(mix, cued, self.output_rate, external) else {
                    continue;
                };
                // For positive floats the bit patterns sort like the numbers,
                // so an atomic integer maximum keeps the loudest.
                shared.rms.fetch_max(rms.to_bits(), Ordering::Relaxed);
                shared.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
                if let Routing::External { decks } = self.routing
                    && let Some(pair) = decks[i]
                {
                    let frames = block.chunks_mut(channels);
                    for (frame, lr) in frames.zip(mix.as_chunks::<2>().0) {
                        put_pair(frame, pair, lr);
                    }
                }
            }
            if self.limit && !external {
                self.limiter.process(mix);
                if headphones {
                    self.cue_limiter.process(cue);
                }
            }
            if headphones {
                for (phones, master) in cue.as_chunks_mut::<2>().0.iter_mut().zip(mix.as_chunks().0)
                {
                    let master: &[f32; 2] = master;
                    self.cue_mix_now += (self.cue_mix - self.cue_mix_now).clamp(-ramp, ramp);
                    self.phones_now += (self.phones - self.phones_now).clamp(-ramp, ramp);
                    for c in 0..2 {
                        let blend = phones[c] + (master[c] - phones[c]) * self.cue_mix_now;
                        phones[c] = blend * self.phones_now;
                    }
                }
            }
            if let Routing::Internal {
                master,
                cue: phones,
            } = self.routing
            {
                for (k, frame) in block.chunks_mut(channels).enumerate() {
                    frame.fill(T::from_sample(0.0f32));
                    let at = 2 * k..2 * k + 2;
                    put_pair(frame, master, &mix[at.clone()]);
                    if let Some(pair) = phones {
                        put_pair(frame, pair, &cue[at]);
                    }
                }
            }
        }
        let now = micros();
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
            s.playing.store(d.is_playing(), Ordering::Relaxed);
            s.external.store(d.external.is_some(), Ordering::Relaxed);
            let timed = u64::from((ms as f32).to_bits()) << 32 | u64::from(now);
            s.timed.store(timed, Ordering::Relaxed);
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
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputSettings {
    pub sample_rate: u32,
    pub buffer_size: u32,
    /// Channel pair of the mix: 0 = 1/2, 1 = 3/4, ...
    pub pair: u32,
    pub mode: OutputMode,
    /// Channel pair of the headphones (internal mixing), None = no
    /// headphone output.
    pub cue_pair: Option<u32>,
    /// Channel pairs of decks A to D with an external mixer.
    pub deck_pairs: [u32; DECKS],
}

impl Default for OutputSettings {
    fn default() -> Self {
        OutputSettings {
            sample_rate: 0,
            buffer_size: 0,
            pair: 0,
            mode: OutputMode::Internal,
            cue_pair: None,
            deck_pairs: [0, 1, 2, 3],
        }
    }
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

/// The stream config at `rate` (0 = the device's own) with at least `need`
/// channels, or None if the device has no such mode.
fn wanted_config(
    device: &cpal::Device,
    default: &cpal::SupportedStreamConfig,
    rate: u32,
    need: u16,
) -> Option<cpal::SupportedStreamConfig> {
    let rate = if rate == 0 {
        default.sample_rate()
    } else {
        rate
    };
    // The fewest channels that reach the pairs (the device's own count when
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
) -> Result<(cpal::Stream, Routing, u32)> {
    let device = find_device(output)?;
    let default = device
        .default_output_config()
        .map_err(|e| Error::Unsupported(format!("audio output: {e}")))?;
    let (trash, trash_rx) = mpsc::channel::<Garbage>();
    // Frees unloaded tracks (tens of MB) away from the audio thread.
    std::thread::Builder::new()
        .name("krate-audio-free".into())
        .spawn(move || while trash_rx.recv().is_ok() {})?;
    let routings = routings(wanted);
    let wants_custom = wanted.sample_rate > 0
        || wanted.buffer_size > 0
        || routings.first() != Some(&Routing::default());
    // Tries in order: what Settings asks for (rate, channels, buffer), the
    // same without the buffer, then the device's own. Playback never fails
    // just because a setting isn't supported.
    let mut attempts: Vec<(cpal::SupportedStreamConfig, cpal::BufferSize, Routing)> = Vec::new();
    if wants_custom {
        // At the wanted rate if any routing works there, else the device's.
        let found = [wanted.sample_rate, 0].into_iter().find_map(|rate| {
            routings
                .iter()
                .find_map(|&r| wanted_config(&device, &default, rate, r.channels()).map(|c| (c, r)))
        });
        if let Some((config, routing)) = found {
            let fits = match config.buffer_size() {
                cpal::SupportedBufferSize::Range { min, max } => {
                    (*min..=*max).contains(&wanted.buffer_size)
                }
                cpal::SupportedBufferSize::Unknown => true,
            };
            if wanted.buffer_size > 0 && fits {
                let buffer = cpal::BufferSize::Fixed(wanted.buffer_size);
                attempts.push((config, buffer, routing));
            }
            attempts.push((config, cpal::BufferSize::Default, routing));
        }
    }
    let fallback = routings
        .iter()
        .copied()
        .find(|r| r.channels() <= default.channels())
        .unwrap_or_default();
    attempts.push((default, cpal::BufferSize::Default, fallback));

    // A failed attempt hands its mixer back (see `MixerGuard`), so the
    // command channel survives to the next attempt.
    let mut commands = commands;
    let mut last_error = Error::Unsupported("no audio output mode worked".into());
    let tried = attempts.len();
    for (n, (config, buffer, routing)) in attempts.into_iter().enumerate() {
        let mut mixer = Mixer::new(
            config.sample_rate() as f64,
            commands,
            shared.clone(),
            trash.clone(),
        );
        mixer.health = Some(health.clone());
        mixer.routing = routing;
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
                let fixed = matches!(buffer, cpal::BufferSize::Fixed(_));
                let notes = output_notes(wanted, config.sample_rate(), fixed, routing);
                if !notes.is_empty()
                    && let Ok(mut note) = health.notice.lock()
                {
                    *note = format!("{} (using what the device can do)", notes.join(", "));
                    log::warn!("audio output: {note}");
                }
                return Ok((stream, routing, config.sample_rate()));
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

/// An engine without an audio output, for tests: the commands go to a mixer
/// that renders only when told to.
#[cfg(test)]
pub(crate) fn offline(rate: u32) -> (Engine, Offline) {
    let (commands, rx) = mpsc::channel::<Command>();
    let decks: Arc<[Shared; DECKS]> = Arc::new(Default::default());
    let (trash, trash_rx) = mpsc::channel::<Garbage>();
    let (stop, _) = mpsc::channel::<()>();
    let engine = Engine {
        commands,
        decks: decks.clone(),
        health: Arc::new(Health::default()),
        routing: Routing::default(),
        deck_pairs: OutputSettings::default().deck_pairs,
        sample_rate: rate,
        _stop: stop,
    };
    let mixer = Mixer::new(f64::from(rate), rx, decks, trash);
    (
        engine,
        Offline {
            mixer,
            _trash: trash_rx,
        },
    )
}

/// The audio thread's half of [`offline`].
#[cfg(test)]
pub(crate) struct Offline {
    mixer: Mixer,
    _trash: Receiver<Garbage>,
}

#[cfg(test)]
impl Offline {
    /// Render `frames` stereo frames.
    pub(crate) fn render(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; frames * 2];
        self.mixer.render(&mut out, 2);
        out
    }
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
        m.routing = Routing::Internal {
            master: 1,
            cue: None,
        };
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
mod mixing_tests {
    use super::*;

    /// A constant level on both channels.
    fn flat(level: i16, seconds: usize) -> TrackAudio {
        TrackAudio {
            sample_rate: 44_100,
            samples: vec![level; seconds * 44_100 * 2],
            detail: Vec::new(),
            bands: Default::default(),
        }
    }

    /// A 440 Hz tone.
    fn tone(seconds: usize) -> TrackAudio {
        TrackAudio {
            samples: (0..seconds * 44_100)
                .flat_map(|i| {
                    let phase = i as f32 * 440.0 * std::f32::consts::TAU / 44_100.0;
                    [(phase.sin() * 16_000.0) as i16; 2]
                })
                .collect(),
            ..flat(0, 0)
        }
    }

    fn mixer(a: TrackAudio, b: Option<TrackAudio>) -> (Mixer, Sender<Command>) {
        let (tx, rx) = mpsc::channel();
        let (trash, _t) = mpsc::channel();
        let mut m = Mixer::new(44_100.0, rx, Arc::new(Default::default()), trash);
        for (i, audio) in [Some(a), b].into_iter().enumerate() {
            if let Some(audio) = audio {
                let track = Box::new(prepare(Arc::new(audio), &[]));
                tx.send(Command::Load(i, track)).unwrap();
            }
        }
        m.apply_commands();
        (m, tx)
    }

    /// Render a second and return the last frame's channels.
    fn settle(m: &mut Mixer, channels: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; channels * 22_050];
        m.render(&mut out, channels);
        out.split_off(out.len() - channels)
    }

    #[test]
    fn fader_curves() {
        for curve in [FaderCurve::Linear, FaderCurve::Gradual, FaderCurve::Fast] {
            assert_eq!(curve.gain(0.0), 0.0, "{curve:?}");
            assert_eq!(curve.gain(1.0), 1.0, "{curve:?}");
            assert_eq!(curve.gain(1.5), 1.5, "{curve:?}");
        }
        assert_eq!(FaderCurve::Linear.gain(0.5), 0.5);
        assert!(FaderCurve::Gradual.gain(0.5) < 0.2);
        assert!(FaderCurve::Fast.gain(0.5) > 0.8);
    }

    #[test]
    fn fader_curve_shapes_the_mix() {
        let (mut m, tx) = four_decks([8_192, 0, 0, 0]);
        tx.send(Command::Volume(0, 0.5)).unwrap();
        let linear = settle(&mut m, 2)[0];
        tx.send(Command::FaderCurve(FaderCurve::Gradual)).unwrap();
        let gradual = settle(&mut m, 2)[0];
        assert!((linear - 0.125).abs() < 0.005, "{linear}");
        assert!(
            (gradual - 0.25 * 0.5f32.powf(FADER_BEND)).abs() < 0.005,
            "{gradual}"
        );
    }

    #[test]
    fn crossfader_curves() {
        for curve in [
            CrossfaderCurve::Smooth,
            CrossfaderCurve::Power,
            CrossfaderCurve::Linear,
            CrossfaderCurve::Cut,
        ] {
            // A and C on the left, B and D on the right.
            let [a, b, c, d] = curve.gains(-1.0);
            assert!(a == 1.0 && c == 1.0, "{curve:?} {a} {c}");
            assert!(b < 1e-6 && d < 1e-6, "{curve:?} {b} {d}");
            let [a, b, c, d] = curve.gains(1.0);
            assert!(a < 1e-6 && c < 1e-6, "{curve:?} {a} {c}");
            assert!(b == 1.0 && d == 1.0, "{curve:?} {b} {d}");
        }
        // Fully open in the middle, or lowered there to keep a blend even.
        assert_eq!(CrossfaderCurve::Smooth.gains(0.0), [1.0; DECKS]);
        assert_eq!(CrossfaderCurve::Cut.gains(0.0), [1.0; DECKS]);
        assert!((CrossfaderCurve::Power.gains(0.0)[1] - 0.707).abs() < 0.001);
        assert_eq!(CrossfaderCurve::Linear.gains(0.0), [0.5; DECKS]);
        assert!((CrossfaderCurve::Smooth.gains(0.5)[0] - 0.707).abs() < 0.001);
        assert_eq!(CrossfaderCurve::Cut.gains(0.9), [1.0; DECKS]);
    }

    /// Load a constant level on all four decks and play them.
    fn four_decks(levels: [i16; DECKS]) -> (Mixer, Sender<Command>) {
        let (tx, rx) = mpsc::channel();
        let (trash, _t) = mpsc::channel();
        let mut m = Mixer::new(44_100.0, rx, Arc::new(Default::default()), trash);
        for (i, level) in levels.into_iter().enumerate() {
            let track = Box::new(prepare(Arc::new(flat(level, 4)), &[]));
            tx.send(Command::Load(i, track)).unwrap();
            tx.send(Command::Play(i)).unwrap();
        }
        m.apply_commands();
        (m, tx)
    }

    #[test]
    fn four_decks_mix_with_c_left_and_d_right() {
        // 1/32, 1/16, 1/8 and 1/4 of full scale.
        let (mut m, tx) = four_decks([1_024, 2_048, 4_096, 8_192]);
        let level = |m: &mut Mixer| settle(m, 2)[0];
        assert!((level(&mut m) - 15.0 / 32.0).abs() < 0.005);
        tx.send(Command::Crossfader(-1.0)).unwrap();
        assert!((level(&mut m) - 5.0 / 32.0).abs() < 0.005, "A and C");
        tx.send(Command::Crossfader(1.0)).unwrap();
        assert!((level(&mut m) - 10.0 / 32.0).abs() < 0.005, "B and D");
    }

    #[test]
    fn external_mixer_with_four_decks_and_missing_outputs() {
        let (mut m, _tx) = four_decks([1_024, 2_048, 4_096, 8_192]);
        m.routing = Routing::External {
            decks: [Some(0), Some(1), Some(2), Some(3)],
        };
        let near = |got: &[f32], want: &[f32]| {
            let ok = got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.005);
            assert!(ok && got.len() == want.len(), "{got:?} instead of {want:?}");
        };
        let [a, b, c, d] = [1.0 / 32.0, 1.0 / 16.0, 1.0 / 8.0, 1.0 / 4.0];
        near(&settle(&mut m, 8), &[a, a, b, b, c, c, d, d]);
        // Four channels: C and D are silent, but keep playing.
        m.routing = Routing::External {
            decks: [Some(0), Some(1), None, None],
        };
        let before = m.decks[2].position;
        near(&settle(&mut m, 4), &[a, a, b, b]);
        assert!(m.decks[2].position > before);
    }

    #[test]
    fn external_routings_for_four_decks() {
        let external = OutputSettings {
            mode: OutputMode::External,
            ..Default::default()
        };
        let split = |c, d| Routing::External {
            decks: [Some(0), Some(1), c, d],
        };
        let list = routings(external);
        assert_eq!(
            list,
            vec![
                split(Some(2), Some(3)),
                split(Some(2), None),
                split(None, Some(3)),
                split(None, None),
                Routing::default(),
            ]
        );
        assert_eq!(list[0].channels(), 8);
        // What a four-channel device gets: A and B, and no notice yet.
        let four = list.iter().find(|r| r.channels() <= 4).unwrap();
        assert_eq!(*four, split(None, None));
        assert!(output_notes(external, 44_100, false, *four).is_empty());
        let pairs = external.deck_pairs;
        assert_eq!(silent_decks(*four, pairs, [true, true, false, false]), None);
        let problem = silent_decks(*four, pairs, [true, false, true, false]).unwrap();
        assert_eq!(problem, "deck C is silent: outputs 5/6 aren't available");
        // C on A's outputs: silent, D still has its own.
        let clash = OutputSettings {
            deck_pairs: [0, 1, 0, 3],
            ..external
        };
        assert_eq!(routings(clash)[0], split(None, Some(3)));
        let problem = silent_decks(split(None, Some(3)), clash.deck_pairs, [true; DECKS]);
        assert!(problem.unwrap().contains("same outputs"));
    }

    #[test]
    fn crossfader_fades_between_the_decks() {
        // A quarter and an eighth of full scale.
        let (mut m, tx) = mixer(flat(8_192, 4), Some(flat(4_096, 4)));
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::Play(1)).unwrap();
        let level = |m: &mut Mixer| settle(m, 2)[0];
        assert!((level(&mut m) - 0.375).abs() < 0.01, "centre: both full");
        tx.send(Command::Crossfader(-1.0)).unwrap();
        assert!((level(&mut m) - 0.25).abs() < 0.01, "A only");
        tx.send(Command::Crossfader(1.0)).unwrap();
        assert!((level(&mut m) - 0.125).abs() < 0.01, "B only");
        tx.send(Command::CrossfaderCurve(CrossfaderCurve::Cut))
            .unwrap();
        tx.send(Command::Crossfader(0.5)).unwrap();
        assert!((level(&mut m) - 0.375).abs() < 0.01, "cut: both full");
    }

    #[test]
    fn headphones_hear_cued_decks_before_the_fader() {
        let (mut m, tx) = mixer(flat(8_192, 4), Some(flat(4_096, 4)));
        m.routing = Routing::Internal {
            master: 0,
            cue: Some(1),
        };
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::Play(1)).unwrap();
        tx.send(Command::Volume(0, 0.0)).unwrap();
        tx.send(Command::Crossfader(-1.0)).unwrap();
        tx.send(Command::Pfl(0, true)).unwrap();
        let near = |got: &[f32], want: [f32; 4]| {
            let ok = got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.01);
            assert!(ok, "{got:?} instead of {want:?}");
        };
        // The mix is silent (A faded down, B crossfaded away), A is heard.
        near(&settle(&mut m, 4), [0.0, 0.0, 0.25, 0.25]);
        tx.send(Command::Pfl(1, true)).unwrap();
        near(&settle(&mut m, 4), [0.0, 0.0, 0.375, 0.375]);
        tx.send(Command::CueMix(1.0)).unwrap();
        near(&settle(&mut m, 4), [0.0, 0.0, 0.0, 0.0]);
        tx.send(Command::Volume(0, 1.0)).unwrap();
        tx.send(Command::HeadphoneVolume(0.5)).unwrap();
        near(&settle(&mut m, 4), [0.25, 0.25, 0.125, 0.125]);
    }

    #[test]
    fn cue_and_mix_line_up_with_the_limiter_on() {
        let (mut m, tx) = mixer(tone(4), None);
        m.routing = Routing::Internal {
            master: 0,
            cue: Some(1),
        };
        tx.send(Command::Pfl(0, true)).unwrap();
        tx.send(Command::CueMix(0.5)).unwrap();
        tx.send(Command::Play(0)).unwrap();
        let mut out = vec![0.0f32; 4 * 4410];
        m.render(&mut out, 4);
        for f in out.chunks(4).skip(1_000) {
            assert!((f[0] - f[2]).abs() < 1e-3, "{f:?}");
        }
    }

    #[test]
    fn external_mixer_gives_each_deck_its_own_pair_untouched() {
        let (mut m, tx) = mixer(flat(24_576, 4), Some(flat(28_672, 4)));
        m.routing = Routing::External {
            decks: [Some(2), Some(0), None, None],
        };
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::Play(1)).unwrap();
        tx.send(Command::Volume(0, 0.0)).unwrap();
        tx.send(Command::Crossfader(-1.0)).unwrap();
        tx.send(Command::Pfl(0, true)).unwrap();
        let f = settle(&mut m, 8);
        // Full level each, although together they'd be past full scale.
        let want = [0.875, 0.875, 0.0, 0.0, 0.75, 0.75, 0.0, 0.0];
        assert!(
            f.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.01),
            "{f:?}"
        );
        // Gain still works.
        tx.send(Command::Gain(0, gain_factor(-6.0206))).unwrap();
        assert!((settle(&mut m, 8)[4] - 0.375).abs() < 0.01);
    }

    #[test]
    fn routings_fall_back_when_pairs_are_missing() {
        let wanted = OutputSettings {
            cue_pair: Some(1),
            ..Default::default()
        };
        let plain = Routing::default();
        let phones = Routing::Internal {
            master: 0,
            cue: Some(1),
        };
        assert_eq!(routings(wanted), vec![phones, plain]);
        assert_eq!(phones.channels(), 4);
        // Headphones on the mix's own pair: no headphones.
        let same = OutputSettings {
            cue_pair: Some(0),
            ..wanted
        };
        assert_eq!(routings(same), vec![plain]);
        assert_eq!(output_notes(same, 44_100, false, plain).len(), 1);
        let external = OutputSettings {
            mode: OutputMode::External,
            // C and D on A's and B's outputs: they have none.
            deck_pairs: [1, 2, 1, 2],
            ..Default::default()
        };
        let split = Routing::External {
            decks: [Some(1), Some(2), None, None],
        };
        assert_eq!(routings(external), vec![split, plain]);
        assert_eq!(split.channels(), 6);
        assert!(output_notes(external, 44_100, false, split).is_empty());
        assert_eq!(output_notes(external, 44_100, false, plain).len(), 1);
        let clash = OutputSettings {
            deck_pairs: [1, 1, 2, 3],
            ..external
        };
        assert_eq!(routings(clash), vec![plain]);
        assert_eq!(routings(OutputSettings::default()), vec![plain]);
    }

    /// A deck at 1 s of a tone, driven from outside, limiter off.
    fn driven() -> (Mixer, Sender<Command>) {
        let (mut m, tx) = mixer(tone(4), None);
        m.limit = false;
        tx.send(Command::Seek(0, 1000.0)).unwrap();
        tx.send(Command::External(0, true)).unwrap();
        (m, tx)
    }

    fn at_ms(m: &Mixer) -> f64 {
        m.decks[0].position / 44.1
    }

    fn render_100ms(m: &mut Mixer) -> Vec<f32> {
        let mut out = vec![0.0f32; 2 * 4410];
        m.render(&mut out, 2);
        out
    }

    fn loudest(out: &[f32]) -> f32 {
        out.iter().map(|s| s.abs()).fold(0.0, f32::max)
    }

    /// The biggest step between neighbouring samples of the left channel.
    fn biggest_step(previous: &mut f32, out: &[f32]) -> f32 {
        out.iter().step_by(2).fold(0.0, |biggest: f32, s| {
            let step = (s - *previous).abs();
            *previous = *s;
            biggest.max(step)
        })
    }

    #[test]
    fn external_speed_moves_the_record_both_ways_and_stops_silent() {
        let (mut m, tx) = driven();
        let out = render_100ms(&mut m);
        assert_eq!(loudest(&out), 0.0, "paused deck: record not turning");
        assert!(!m.decks[0].is_playing());
        for (speed, moved) in [(1.0, 100.0), (-2.0, -200.0), (0.5, 50.0)] {
            tx.send(Command::ExternalMove(0, speed, None)).unwrap();
            render_100ms(&mut m); // up to speed
            let from = at_ms(&m);
            let out = render_100ms(&mut m);
            assert!((at_ms(&m) - from - moved).abs() < 1.0, "{speed}");
            assert!(loudest(&out) > 0.4, "{speed}");
        }
        tx.send(Command::ExternalMove(0, 0.0, None)).unwrap();
        render_100ms(&mut m);
        let from = at_ms(&m);
        let out = render_100ms(&mut m);
        assert!((at_ms(&m) - from).abs() < 0.01);
        assert!(loudest(&out) < 1e-3, "{}", loudest(&out));
        // Play, pause and scratching don't touch it.
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::ScratchStart(0)).unwrap();
        render_100ms(&mut m);
        assert!((at_ms(&m) - from).abs() < 0.01);
        assert!(m.decks[0].scratch_target.is_none());
    }

    #[test]
    fn external_jitter_does_not_click_and_keylock_changes_nothing() {
        let run = |keylock: bool| {
            let (mut m, tx) = driven();
            tx.send(Command::Keylock(0, keylock)).unwrap();
            let mut all = Vec::new();
            let mut out = vec![0.0f32; 2 * 256];
            for k in 0..200 {
                // ±5 % speed and ±2 ms position jitter around normal speed.
                let jitter = if k % 2 == 0 { 1.0 } else { -1.0 };
                let position = 1000.0 + k as f64 * 256.0 / 44.1 + 2.0 * jitter;
                tx.send(Command::ExternalMove(
                    0,
                    1.0 + 0.05 * jitter,
                    Some(position),
                ))
                .unwrap();
                m.render(&mut out, 2);
                all.extend_from_slice(&out);
            }
            let end = 1000.0 + 200.0 * 256.0 / 44.1;
            assert!((at_ms(&m) - end).abs() < 5.0, "{} vs {end}", at_ms(&m));
            all
        };
        let out = run(false);
        // The tone itself steps at most 0.031 per sample.
        let mut previous = 0.0;
        let biggest = biggest_step(&mut previous, &out);
        assert!(biggest < 0.05, "{biggest}");
        assert_eq!(out, run(true));
    }

    #[test]
    fn external_position_jumps_when_far_off() {
        let (mut m, tx) = driven();
        tx.send(Command::ExternalMove(0, 1.0, Some(1000.0)))
            .unwrap();
        let mut previous = 0.0;
        biggest_step(&mut previous, &render_100ms(&mut m));
        // A needle drop elsewhere on the record: there at once, no click.
        tx.send(Command::ExternalMove(0, 1.0, Some(3000.0)))
            .unwrap();
        let out = render_100ms(&mut m);
        assert!((at_ms(&m) - 3100.0).abs() < 2.0, "{}", at_ms(&m));
        let biggest = biggest_step(&mut previous, &out);
        assert!(biggest < 0.05, "{biggest}");
        // Taken back: it plays on by itself.
        tx.send(Command::External(0, false)).unwrap();
        render_100ms(&mut m);
        assert!(m.decks[0].playing);
        assert!((at_ms(&m) - 3200.0).abs() < 2.0, "{}", at_ms(&m));
    }

    #[test]
    fn external_loops_without_a_position() {
        let (mut m, tx) = driven();
        tx.send(Command::Loop(0, Some((1000.0, 1200.0)))).unwrap();
        for speed in [1.0, -1.0] {
            tx.send(Command::ExternalMove(0, speed, None)).unwrap();
            for _ in 0..6 {
                render_100ms(&mut m);
                let pos = at_ms(&m);
                assert!((999.9..=1200.1).contains(&pos), "{speed}: {pos}");
            }
        }
    }

    #[test]
    fn the_very_end_of_a_track_is_safe_to_move_back_from() {
        let (mut m, tx) = mixer(tone(1), None);
        tx.send(Command::Seek(0, 5000.0)).unwrap(); // past the end
        tx.send(Command::ScratchStart(0)).unwrap();
        tx.send(Command::ScratchMove(0, 500.0)).unwrap();
        render_100ms(&mut m);
        tx.send(Command::ScratchEnd(0)).unwrap();
        tx.send(Command::Seek(0, 5000.0)).unwrap();
        tx.send(Command::External(0, true)).unwrap();
        tx.send(Command::ExternalMove(0, -1.0, None)).unwrap();
        render_100ms(&mut m);
        assert!(at_ms(&m) < 950.0, "{}", at_ms(&m));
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
