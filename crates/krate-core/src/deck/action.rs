//! What can be asked of the decks, and what they look like from outside.
//!
//! Rust note: an `enum` whose variants carry data is a "one of these" type.
//! `#[serde(tag = "type")]` makes one read from JSON as
//! `{"type": "cue_down", "deck": 0}`, so the window and (later) MIDI
//! controllers ask for exactly the same things.

use serde::{Deserialize, Serialize};

use crate::library::{PlaybackTrack, TrackEdits};
use crate::model::{Cue, Loop, Rgb};

/// Which part of a track's edits to throw away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditPart {
    Cues,
    Loops,
    Beatgrid,
}

/// Everything that can be done to the decks. `deck` is 0 (A) or 1 (B).
/// Held buttons have a press and a release: `CueDown` / `CueUp`, and
/// `Nudge` with a direction / with 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeckAction {
    /// Load a track of OpenCrate's database (asking before replacing a
    /// playing deck is the caller's job).
    Load {
        deck: usize,
        track_id: i64,
    },
    /// [`Load`](Self::Load) for a controller, which cannot ask first: does
    /// nothing if the deck is playing or loading (or starts playing before
    /// the new track is decoded).
    LoadIdle {
        deck: usize,
        track_id: i64,
    },
    Play {
        deck: usize,
    },
    Pause {
        deck: usize,
    },
    TogglePlay {
        deck: usize,
    },
    /// The CUE button pressed (CDJ-style).
    CueDown {
        deck: usize,
    },
    /// The CUE button released.
    CueUp {
        deck: usize,
    },
    Seek {
        deck: usize,
        position_ms: f64,
    },

    /// Jump to a hot cue's position and play.
    HotCue {
        deck: usize,
        position_ms: f64,
    },
    /// A hot cue pad pressed: jump to its cue, or set one if it's empty.
    HotCuePad {
        deck: usize,
        slot: u8,
    },
    /// Set (or move) hot cue `slot` (0-7) where the deck is now.
    SetHotCue {
        deck: usize,
        slot: u8,
    },
    DeleteCue {
        deck: usize,
        cue: Cue,
    },
    SetCueColor {
        deck: usize,
        cue: Cue,
        color: Rgb,
    },
    RenameCue {
        deck: usize,
        cue: Cue,
        name: String,
    },
    /// MEMORY: store a memory cue here, or delete the one parked on.
    ToggleMemoryCue {
        deck: usize,
    },
    /// Jump to the next (1) or previous (-1) memory cue.
    CallMemory {
        deck: usize,
        direction: i8,
    },
    /// Jump to a cue from the cue list.
    CallCue {
        deck: usize,
        position_ms: f64,
    },

    ScratchStart {
        deck: usize,
    },
    ScratchMove {
        deck: usize,
        position_ms: f64,
    },
    ScratchEnd {
        deck: usize,
    },

    SetVolume {
        deck: usize,
        volume: f32,
    },
    /// Gain knob, -1..1.
    SetGain {
        deck: usize,
        knob: f64,
    },
    /// EQ knob `band` (from the top) at -1..1.
    SetEq {
        deck: usize,
        band: usize,
        knob: f64,
    },
    /// Every EQ knob back to the centre (the mixer model changed).
    ResetEq,
    /// -1 (deck A only) .. 0 (both) .. 1 (deck B only). Without effect with
    /// an external mixer.
    SetCrossfader {
        position: f32,
    },
    /// Cue a deck in the headphones (before its fader).
    SetPfl {
        deck: usize,
        on: bool,
    },
    /// What the headphones hear: 0 = the cued decks .. 1 = the mix.
    SetCueMix {
        mix: f32,
    },
    /// 0..1.
    SetHeadphoneVolume {
        volume: f32,
    },
    /// 1 = 0 %, 1.05 = +5 %. Ignored while synced to another deck.
    SetTempo {
        deck: usize,
        tempo: f64,
    },
    /// ± range of the tempo fader in percent.
    SetTempoRange {
        deck: usize,
        range: u32,
    },
    /// -1 slower, 1 faster while held; 0 = released.
    Nudge {
        deck: usize,
        direction: i8,
    },
    SetKeylock {
        deck: usize,
        on: bool,
    },
    SetKeyShift {
        deck: usize,
        semitones: f64,
    },
    SetKeySync {
        deck: usize,
        on: bool,
    },
    /// The SYNC button, following the "sync button" setting.
    SyncButton {
        deck: usize,
        shift: bool,
    },
    SetSync {
        deck: usize,
        on: bool,
    },
    SetMaster {
        deck: Option<usize>,
    },

    LoopIn {
        deck: usize,
    },
    LoopOut {
        deck: usize,
    },
    ReloopExit {
        deck: usize,
    },
    /// Auto loop of this many beats (again with the same size: leave it).
    AutoLoop {
        deck: usize,
        beats: f64,
    },
    /// Halve (0.5) or double (2) the loop.
    ResizeLoop {
        deck: usize,
        factor: f64,
    },
    /// Jump by this many beats (negative = back).
    BeatJump {
        deck: usize,
        beats: f64,
    },
    /// Call a saved loop.
    CallLoop {
        deck: usize,
        start_ms: f64,
        end_ms: f64,
    },
    SaveLoop {
        deck: usize,
    },
    DeleteLoop {
        deck: usize,
        saved: Loop,
    },
    RenameLoop {
        deck: usize,
        saved: Loop,
        name: String,
    },
    SetLoopColor {
        deck: usize,
        saved: Loop,
        color: Rgb,
    },

    GridShift {
        deck: usize,
        ms: f64,
    },
    GridDownbeatHere {
        deck: usize,
    },
    GridSetBpm {
        deck: usize,
        bpm: f64,
    },
    /// Use the DJ library's own cues, loops or grid again.
    RevertEdits {
        deck: usize,
        part: EditPart,
    },
    /// Save a deck's edits now instead of in a moment.
    FlushEdits {
        deck: usize,
    },
    /// These files' edits are in their DJ libraries now.
    EditsSettled {
        locations: Vec<String>,
    },

    SetQuantize {
        on: bool,
    },
    /// The audio output changed: load every deck again where it was.
    Reconnect,
}

impl DeckAction {
    /// The deck the action is about, to check it exists.
    pub(super) fn deck(&self) -> Option<usize> {
        use DeckAction::*;
        match *self {
            Load { deck, .. }
            | LoadIdle { deck, .. }
            | BeatJump { deck, .. }
            | Play { deck }
            | Pause { deck }
            | TogglePlay { deck }
            | CueDown { deck }
            | CueUp { deck }
            | Seek { deck, .. }
            | HotCue { deck, .. }
            | HotCuePad { deck, .. }
            | SetHotCue { deck, .. }
            | DeleteCue { deck, .. }
            | SetCueColor { deck, .. }
            | RenameCue { deck, .. }
            | ToggleMemoryCue { deck }
            | CallMemory { deck, .. }
            | CallCue { deck, .. }
            | ScratchStart { deck }
            | ScratchMove { deck, .. }
            | ScratchEnd { deck }
            | SetVolume { deck, .. }
            | SetGain { deck, .. }
            | SetEq { deck, .. }
            | SetPfl { deck, .. }
            | SetTempo { deck, .. }
            | SetTempoRange { deck, .. }
            | Nudge { deck, .. }
            | SetKeylock { deck, .. }
            | SetKeyShift { deck, .. }
            | SetKeySync { deck, .. }
            | SyncButton { deck, .. }
            | SetSync { deck, .. }
            | LoopIn { deck }
            | LoopOut { deck }
            | ReloopExit { deck }
            | AutoLoop { deck, .. }
            | ResizeLoop { deck, .. }
            | CallLoop { deck, .. }
            | SaveLoop { deck }
            | DeleteLoop { deck, .. }
            | RenameLoop { deck, .. }
            | SetLoopColor { deck, .. }
            | GridShift { deck, .. }
            | GridDownbeatHere { deck }
            | GridSetBpm { deck, .. }
            | RevertEdits { deck, .. }
            | FlushEdits { deck } => Some(deck),
            SetMaster { deck } => deck,
            SetCrossfader { .. }
            | SetCueMix { .. }
            | SetHeadphoneVolume { .. }
            | ResetEq
            | EditsSettled { .. }
            | SetQuantize { .. }
            | Reconnect => None,
        }
    }
}

/// What [`super::DeckController::apply`] leaves for the caller: the things
/// that need a decoder or the database, which the controller doesn't have.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Nothing: it's done.
    Done,
    /// Decode the track, then `finish_load` (or `fail_load`), wait
    /// [`super::LOAD_SETTLE`], then `settled`.
    Load { deck: usize, track_id: i64 },
    /// Write the due saves, then `begin_revert_reload`, load, `finish_revert`.
    Revert { deck: usize },
    /// For each of `decks`: `begin_load`, load, `finish_reconnect`; then
    /// `end_reconnect` with `master`.
    Reconnect {
        master: Option<usize>,
        decks: Vec<super::Reconnecting>,
    },
}

/// Edits of a track's cues, loops or grid, to be saved in OpenCrate's
/// database. Positions are on the deck's decoded audio.
#[derive(Debug, Clone, PartialEq)]
pub struct EditSave {
    pub track_id: i64,
    pub edits: TrackEdits,
    /// Also save it into the DJ library soon (not for a revert).
    pub to_library: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LoopRange {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Level {
    pub rms: f32,
    pub peak: f32,
}

/// The loaded track and its data (positions on the decoded audio).
#[derive(Debug, Clone, Serialize)]
pub struct TrackData {
    pub track: PlaybackTrack,
    pub duration_ms: f64,
}

/// The waveform of a loaded track, for drawing.
#[derive(Debug, Clone, Serialize)]
pub struct Wave {
    /// Peak level per 1/150 s (0-255).
    pub detail: Vec<u8>,
    /// The same for bass, mids and highs (each scaled to its own peak).
    pub bands: [Vec<u8>; 3],
}

/// One deck as seen from outside.
#[derive(Debug, Clone, Serialize)]
pub struct DeckStatus {
    pub loading: bool,
    /// Why the last load failed ("" = it didn't).
    pub error: String,
    /// Bumped on every load.
    pub version: u64,
    /// Bumped when `track` changed.
    pub data_rev: u64,
    /// Bumped when cues, loops or the grid were edited.
    pub edit_rev: u64,
    /// Only when it changed since the last snapshot (or in a full one).
    pub track: Option<TrackData>,
    /// Only after a load (or in a full one).
    pub wave: Option<Wave>,
    pub playing: bool,
    /// Where the deck is now, in ms.
    pub position_ms: f64,
    /// Tempo fader: 1 = 0 %. Follows the master while synced.
    pub tempo: f64,
    /// Actual speed (with nudge and sync corrections).
    pub speed: f64,
    pub tempo_range: u32,
    /// Fractional beat number at the last reading (from the grid).
    pub beat: Option<f64>,
    /// Where Cue returns to.
    pub cue_ms: f64,
    pub volume: f32,
    pub gain: f64,
    pub previewing: bool,
    pub keep_playing: bool,
    pub scratching: bool,
    pub nudging: i8,
    pub keylock: bool,
    pub key_shift: f64,
    pub key_sync: bool,
    pub sync: bool,
    pub eq: [f64; 4],
    #[serde(rename = "loop")]
    pub loop_range: Option<LoopRange>,
    pub looping: bool,
    pub loop_in_ms: Option<f64>,
    pub loop_beats: f64,
    /// Cued in the headphones.
    pub pfl: bool,
}

/// All the decks at one moment (the `deck-changed` event).
#[derive(Debug, Clone, Serialize)]
pub struct DeckSnapshot {
    /// Rises with every snapshot, so a late one can be told apart.
    pub seq: u64,
    pub master: Option<usize>,
    pub quantize: bool,
    /// -1 (deck A) .. 1 (deck B).
    pub crossfader: f32,
    /// Headphones: 0 = cued decks .. 1 = the mix.
    pub cue_mix: f32,
    pub headphone_volume: f32,
    /// Channel meters (1 = full scale), only in snapshots that read them.
    pub levels: Option<Vec<Level>>,
    pub decks: Vec<DeckStatus>,
}
