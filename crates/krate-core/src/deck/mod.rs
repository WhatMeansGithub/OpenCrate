//! The decks' control rules: CDJ-style cue, play, seek, hot and memory cues,
//! loops, quantize, tempo, sync and master, key sync, scratching and
//! beatgrid editing.
//!
//! The audio itself is `audio::engine`; [`DeckController`] keeps what the
//! decks' buttons mean on top of it. Everything goes in as a [`DeckAction`]
//! and comes out as a [`DeckSnapshot`], so the window and (later) MIDI
//! controllers drive the same decks.
//!
//! The controller has no threads, clock or database of its own: the caller
//! passes in the engine and the current time, decodes tracks when asked
//! ([`Effect`]), calls [`DeckController::poll`] while something moves and
//! writes the edits from [`DeckController::take_due_saves`].
//! A DVS source drives a deck with [`DeckController::set_external`] and
//! [`DeckController::external_move`].
//!
//! Rust note: `&dyn DeckEngine` means "a reference to anything that is a
//! `DeckEngine`" - the real one, or a fake in tests.

mod action;
pub mod dvs;
mod edit;
mod engine;
pub mod grid;
pub mod keys;
mod load;
mod surface;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::{Duration, Instant};

pub use action::*;
pub use engine::DeckEngine;
pub use load::{Reconnecting, Reload};
pub use surface::{DeckSurface, HOT_CUES, Surface};

use crate::audio::decode::TrackAudio;
use crate::audio::engine::{DECKS, GAIN_RANGE_DB, SyncMode};
use crate::library::PlaybackTrack;
use crate::{Error, Result};

/// After a load, how long to let the audio thread take the jump to the cue
/// before the deck's position is believed again.
pub const LOAD_SETTLE: Duration = Duration::from_millis(80);

/// The audio thread takes a command up to a buffer later (46 ms at 2048
/// frames), so right after one the engine still reports the old state.
const SETTLE: Duration = Duration::from_millis(60);

/// How long after the last edit it's saved.
const SAVE_DELAY: Duration = Duration::from_millis(300);

/// The settings the rules need (Settings → Player & mixer).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckSettings {
    /// A loaded track starts at 0:00 instead of at its cue point.
    pub start_at_zero: bool,
    pub sync_mode: SyncMode,
    /// SYNC only switches on; Shift+SYNC switches off.
    pub shift_disables_sync: bool,
    /// Quantize grid in beats (0 = off).
    pub quantize_step: f64,
}

impl Default for DeckSettings {
    fn default() -> Self {
        DeckSettings::from_values("cue", "beat", "toggle", "1")
    }
}

impl DeckSettings {
    /// From the stored values of "track_start", "sync_mode", "sync_button"
    /// and "quantize".
    pub fn from_values(
        track_start: &str,
        sync_mode: &str,
        sync_button: &str,
        quantize: &str,
    ) -> Self {
        DeckSettings {
            start_at_zero: track_start == "start",
            sync_mode: SyncMode::from_setting(sync_mode),
            shift_disables_sync: sync_button == "shift",
            quantize_step: match quantize {
                "off" => 0.0,
                "1/4" => 0.25,
                "1/2" => 0.5,
                other => other.parse().ok().filter(|v| *v > 0.0).unwrap_or(1.0),
            },
        }
    }
}

struct Loaded {
    track: PlaybackTrack,
    duration_ms: f64,
    /// Shared with the engine (an `Arc` is a counted reference, not a copy).
    audio: Arc<TrackAudio>,
}

struct Deck {
    loading: bool,
    error: String,
    loaded: Option<Loaded>,
    version: u64,
    data_rev: u64,
    edit_rev: u64,
    /// What the last snapshot carried (see [`DeckStatus`]).
    sent_version: u64,
    sent_data_rev: u64,
    playing: bool,
    /// Last known position, and when it was.
    position_ms: f64,
    polled_at: Instant,
    /// Engine readings before this are stale.
    hold_until: Instant,
    speed: f64,
    tempo: f64,
    tempo_range: u32,
    beat: Option<f64>,
    /// Where Cue returns to (CDJ-style).
    cue_ms: f64,
    volume: f32,
    gain: f64,
    /// CUE held at the cue point: playing until released.
    previewing: bool,
    /// Play was pressed while previewing: keep playing after release.
    keep_playing: bool,
    scratching: bool,
    nudging: i8,
    keylock: bool,
    key_shift: f64,
    key_sync: bool,
    sync: bool,
    eq: [f64; 4],
    /// The deck's loop; `looping` = playing it (else RELOOP can).
    loop_range: Option<LoopRange>,
    looping: bool,
    /// LOOP IN pressed: where the loop starts once OUT is pressed.
    loop_in_ms: Option<f64>,
    loop_beats: f64,
    /// Every beat of the grid.
    beats: Vec<grid::Beat>,
    /// Cued in the headphones.
    pfl: bool,
    /// Driven from outside (DVS).
    external: bool,
    /// The last meter reading.
    meter: Level,
    /// The load under way must not replace a track that is playing by then
    /// (see [`DeckAction::LoadIdle`]).
    only_if_idle: bool,
    /// Such a deck's own play button, for when the record isn't followed.
    external_play: bool,
    /// Counts the DJ's own jumps (seek, cues), which DVS has to know about.
    moves: u64,
}

impl Deck {
    fn new(now: Instant) -> Self {
        Deck {
            loading: false,
            error: String::new(),
            loaded: None,
            version: 0,
            data_rev: 0,
            edit_rev: 0,
            sent_version: 0,
            sent_data_rev: 0,
            playing: false,
            position_ms: 0.0,
            polled_at: now,
            hold_until: now,
            speed: 1.0,
            tempo: 1.0,
            tempo_range: 8,
            beat: None,
            cue_ms: 0.0,
            volume: 1.0,
            gain: 0.0,
            previewing: false,
            keep_playing: false,
            scratching: false,
            nudging: 0,
            keylock: false,
            key_shift: 0.0,
            key_sync: false,
            sync: false,
            eq: [0.0; 4],
            loop_range: None,
            looping: false,
            loop_in_ms: None,
            loop_beats: 4.0,
            beats: Vec::new(),
            pfl: false,
            external: false,
            meter: Level::default(),
            only_if_idle: false,
            external_play: false,
            moves: 0,
        }
    }
}

struct PendingSave {
    deck: usize,
    due: Instant,
    save: EditSave,
}

/// The control state of every deck. See the module docs.
pub struct DeckController {
    decks: [Deck; DECKS],
    /// Tempo master (None = none yet).
    master: Option<usize>,
    settings: DeckSettings,
    quantize: bool,
    /// -1 (decks A and C) .. 1 (decks B and D).
    crossfader: f32,
    /// Headphones: 0 = cued decks .. 1 = the mix.
    cue_mix: f32,
    headphone_volume: f32,
    /// The time of the call being handled.
    now: Instant,
    seq: u64,
    /// Meter readings not yet sent out.
    levels: Option<Vec<Level>>,
    /// Something asked for fresh engine state; read until this has passed.
    read_until: Option<Instant>,
    saves: Vec<PendingSave>,
}

impl Default for DeckController {
    fn default() -> Self {
        let now = Instant::now();
        DeckController {
            // `from_fn` builds a fixed-size array one element at a time.
            decks: std::array::from_fn(|_| Deck::new(now)),
            master: None,
            settings: DeckSettings::default(),
            quantize: true,
            crossfader: 0.0,
            cue_mix: 0.0,
            headphone_volume: 1.0,
            now,
            seq: 0,
            levels: None,
            read_until: None,
            saves: Vec::new(),
        }
    }
}

impl DeckController {
    pub fn new() -> Self {
        Self::default()
    }

    /// Take the Playback settings. (Telling a running engine about a new
    /// sync mode is the caller's job; SYNC sends it anyway.)
    pub fn set_settings(&mut self, settings: DeckSettings) {
        self.settings = settings;
    }

    /// Do what a button, knob or pad asks.
    pub fn apply(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        action: DeckAction,
    ) -> Result<Effect> {
        use DeckAction as A;
        self.now = now;
        if let Some(deck) = action.deck()
            && deck >= DECKS
        {
            return Err(Error::Invalid(format!("there is no deck {deck}")));
        }
        match action {
            A::Load { deck, track_id } => {
                self.begin_load(e, deck)?;
                return Ok(Effect::Load { deck, track_id });
            }
            A::LoadIdle { deck, track_id } => {
                if self.busy(deck) {
                    return Ok(Effect::Done);
                }
                self.begin_load(e, deck)?;
                self.decks[deck].only_if_idle = true;
                return Ok(Effect::Load { deck, track_id });
            }
            A::RevertEdits { deck, part } => {
                return Ok(if self.revert_edits(deck, part) {
                    Effect::Revert { deck }
                } else {
                    Effect::Done
                });
            }
            A::Reconnect => {
                return Ok(Effect::Reconnect {
                    master: self.master,
                    decks: self.plan_reconnect(),
                });
            }
            A::Play { deck } => self.play(e, deck)?,
            A::Pause { deck } => self.pause(e, deck)?,
            A::TogglePlay { deck } => self.toggle_play(e, deck)?,
            A::CueDown { deck } => self.cue_down(e, deck)?,
            A::CueUp { deck } => self.cue_up(e, deck)?,
            A::Seek { deck, position_ms } => self.seek(e, deck, position_ms)?,
            A::HotCue { deck, position_ms } => self.hot_cue(e, deck, position_ms)?,
            A::HotCuePad { deck, slot } => self.hot_cue_pad(e, deck, slot)?,
            A::SetHotCue { deck, slot } => self.set_hot_cue(e, deck, slot)?,
            A::DeleteCue { deck, cue } => self.delete_cue(e, deck, &cue)?,
            A::SetCueColor { deck, cue, color } => {
                self.change_cue(e, deck, &cue, |c| c.color = Some(color))?
            }
            A::RenameCue { deck, cue, name } => {
                self.change_cue(e, deck, &cue, |c| c.name = name)?
            }
            A::ToggleMemoryCue { deck } => self.toggle_memory_cue(e, deck)?,
            A::CallMemory { deck, direction } => self.call_memory(e, deck, direction)?,
            A::CallCue { deck, position_ms } => self.call_cue(e, deck, position_ms)?,
            A::ScratchStart { deck } => self.scratch_start(e, deck)?,
            A::ScratchMove { deck, position_ms } => self.scratch_move(e, deck, position_ms)?,
            A::ScratchEnd { deck } => self.scratch_end(e, deck)?,
            A::SetVolume { deck, volume } => {
                self.decks[deck].volume = volume;
                e.set_volume(deck, volume)?;
            }
            A::SetGain { deck, knob } => {
                self.decks[deck].gain = knob;
                e.set_gain(deck, knob * GAIN_RANGE_DB)?;
            }
            A::SetEq { deck, band, knob } => self.set_eq(e, deck, band, knob)?,
            // The engine first: it refuses anything that isn't a number.
            A::SetCrossfader { position } => {
                let position = position.clamp(-1.0, 1.0);
                e.set_crossfader(position)?;
                self.crossfader = position;
            }
            A::SetPfl { deck, on } => {
                e.set_pfl(deck, on)?;
                self.decks[deck].pfl = on;
            }
            A::SetCueMix { mix } => {
                let mix = mix.clamp(0.0, 1.0);
                e.set_cue_mix(mix)?;
                self.cue_mix = mix;
            }
            A::SetHeadphoneVolume { volume } => {
                let volume = volume.clamp(0.0, 1.0);
                e.set_headphone_volume(volume)?;
                self.headphone_volume = volume;
            }
            A::ResetEq => {
                for deck in 0..DECKS {
                    for band in 0..4 {
                        if self.decks[deck].eq[band] != 0.0 {
                            self.set_eq(e, deck, band, 0.0)?;
                        }
                    }
                }
            }
            A::SetTempo { deck, tempo } => self.set_tempo(e, deck, tempo)?,
            A::SetTempoRange { deck, range } => self.decks[deck].tempo_range = range,
            A::Nudge { deck, direction } => self.nudge(e, deck, direction)?,
            A::SetKeylock { deck, on } => self.set_keylock(e, deck, on)?,
            A::SetKeyShift { deck, semitones } => self.set_key_shift(e, deck, semitones)?,
            A::SetKeySync { deck, on } => self.set_key_sync(e, deck, on)?,
            A::SyncButton { deck, shift } => {
                let on = if self.settings.shift_disables_sync {
                    !shift
                } else {
                    !self.decks[deck].sync
                };
                self.set_sync(e, deck, on)?;
            }
            A::SetSync { deck, on } => self.set_sync(e, deck, on)?,
            A::SetMaster { deck } => self.set_master(e, deck)?,
            A::LoopIn { deck } => self.loop_in(e, deck)?,
            A::LoopOut { deck } => self.loop_out(e, deck)?,
            A::ReloopExit { deck } => self.reloop_exit(e, deck)?,
            A::AutoLoop { deck, beats } => self.auto_loop(e, deck, beats)?,
            A::ResizeLoop { deck, factor } => self.resize_loop(e, deck, factor)?,
            A::BeatJump { deck, beats } => self.beat_jump(e, deck, beats)?,
            A::CallLoop {
                deck,
                start_ms,
                end_ms,
            } => self.call_loop(e, deck, start_ms, end_ms)?,
            A::SaveLoop { deck } => self.save_loop(e, deck)?,
            A::DeleteLoop { deck, saved } => self.delete_loop(e, deck, &saved)?,
            A::RenameLoop { deck, saved, name } => {
                self.change_loop(e, deck, &saved, |l| l.name = name)?
            }
            A::SetLoopColor { deck, saved, color } => {
                self.change_loop(e, deck, &saved, |l| l.color = Some(color))?
            }
            A::GridShift { deck, ms } => self.grid_shift(e, deck, ms)?,
            A::GridDownbeatHere { deck } => self.grid_downbeat_here(e, deck)?,
            A::GridSetBpm { deck, bpm } => self.grid_set_bpm(e, deck, bpm)?,
            A::FlushEdits { deck } => self.flush_edits(deck),
            A::EditsSettled { locations } => self.edits_settled(&locations),
            A::SetQuantize { on } => self.quantize = on,
        }
        Ok(Effect::Done)
    }

    // -----------------------------------------------------------------------
    // Externally driven decks (DVS). Not a `DeckAction`: the source is Rust
    // code, not a button.
    // -----------------------------------------------------------------------

    /// Hand a deck's speed over to an outside source, or take it back (see
    /// `Engine::set_external`).
    pub fn set_external(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        deck: usize,
        on: bool,
    ) -> Result<()> {
        self.now = now;
        e.set_external(deck, on)?;
        // The engine has checked that the deck exists.
        let d = &mut self.decks[deck];
        if on && !d.external {
            d.external_play = d.playing;
        } else if !on && d.external {
            // Carry on at the speed the record last had (`poll` kept it).
            e.set_tempo(deck, d.tempo)?;
        }
        d.external = on;
        self.refresh();
        Ok(())
    }

    /// The outside source's speed and, if known, position (see
    /// `Engine::external_move`).
    pub fn external_move(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        deck: usize,
        speed: f64,
        position_ms: Option<f64>,
    ) -> Result<()> {
        self.now = now;
        e.external_move(deck, speed, position_ms)?;
        self.refresh();
        Ok(())
    }

    /// A new engine starts with everything at its default: tell it the
    /// mixer's positions.
    fn apply_mixer(&self, e: &dyn DeckEngine) -> Result<()> {
        e.set_crossfader(self.crossfader)?;
        e.set_cue_mix(self.cue_mix)?;
        e.set_headphone_volume(self.headphone_volume)?;
        for (deck, d) in self.decks.iter().enumerate() {
            e.set_pfl(deck, d.pfl)?;
            if d.external {
                e.set_external(deck, true)?;
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Reading the engine
    // -----------------------------------------------------------------------

    /// Take the engine's positions, tempos and meters. Call about every
    /// 50 ms while [`needs_poll`](Self::needs_poll).
    pub fn poll(&mut self, e: &dyn DeckEngine, now: Instant) -> Result<()> {
        self.now = now;
        let mut levels = Vec::with_capacity(DECKS);
        for (i, d) in self.decks.iter_mut().enumerate() {
            let Some(s) = e.state(i)? else {
                continue;
            };
            // Before the checks below: a scratched deck is audible too.
            d.meter = Level {
                rms: s.rms,
                peak: s.peak,
            };
            levels.push(d.meter);
            // A reading from just after a command (or a load) can still have
            // the old state: it would put the playhead back at 0.
            if d.scratching || d.loading || d.hold_until > now {
                continue;
            }
            d.playing = s.playing;
            d.position_ms = s.position_ms;
            d.polled_at = now;
            // Never 0: that would stop the waveform and BPM display dead.
            d.tempo = if s.tempo > 0.0 { s.tempo } else { 1.0 };
            // A record playing forwards is the deck's tempo, for the BPM
            // display and for carrying on once DVS lets go.
            if d.external && s.speed > 0.5 {
                d.tempo = s.speed;
            }
            // An outside source's record can stand still or run backwards.
            d.speed = if d.external || s.speed > 0.0 {
                s.speed
            } else {
                d.tempo
            };
            d.beat = s.beat;
        }
        if !levels.is_empty() {
            self.levels = Some(levels);
        }
        for deck in 0..DECKS {
            if self.decks[deck].key_sync {
                self.apply_key_sync(e, deck)?;
            }
        }
        if self.read_until.is_some_and(|until| now >= until) {
            self.read_until = None;
        }
        Ok(())
    }

    /// Is there anything to keep polling (or saving) for?
    pub fn needs_poll(&self) -> bool {
        self.read_until.is_some()
            || !self.saves.is_empty()
            || self
                .decks
                .iter()
                .any(|d| d.playing || d.scratching || d.external)
    }

    /// Ask for fresh engine state (e.g. a synced deck's new tempo).
    fn refresh(&mut self) {
        self.read_until = Some(self.now + SETTLE);
    }

    /// The deck was just told to start, stop or jump.
    fn hold(&mut self, deck: usize) {
        self.decks[deck].hold_until = self.now + SETTLE;
        self.refresh();
    }

    /// The deck's position right now, extrapolated since the last reading.
    pub fn position(&self, deck: usize) -> f64 {
        let d = &self.decks[deck];
        let Some(loaded) = &d.loaded else {
            return 0.0;
        };
        let mut p = d.position_ms;
        if d.playing && !d.scratching {
            let elapsed = self.now.saturating_duration_since(d.polled_at);
            p += elapsed.as_secs_f64() * 1000.0 * d.speed;
        }
        // Inside a loop the engine jumps back at its end; so does this.
        if let Some(l) = d.loop_range
            && d.looping
            && p >= l.end
            && d.position_ms < l.end
        {
            p = l.start + (p - l.start) % (l.end - l.start);
        }
        // Running backwards (DVS) stops at the start.
        if d.external {
            p = p.max(0.0);
        }
        p.min(loaded.duration_ms)
    }

    /// Is the deck in use, so that loading it would interrupt the music (or
    /// another load)?
    pub fn busy(&self, deck: usize) -> bool {
        self.decks.get(deck).is_none_or(|d| {
            d.loading || d.playing || d.previewing || d.scratching || (d.external && d.speed != 0.0)
        })
    }

    /// Jump `beats` beats forwards (or back, if negative).
    fn beat_jump(&mut self, e: &dyn DeckEngine, deck: usize, beats: f64) -> Result<()> {
        if self.decks[deck].loaded.is_none() || !beats.is_finite() {
            return Ok(());
        }
        let target = self.beats_after(deck, self.position(deck), beats);
        self.seek(e, deck, target)
    }

    pub fn master(&self) -> Option<usize> {
        self.master
    }

    /// The state to send out: `track` and `wave` only where they changed.
    pub fn snapshot(&mut self, now: Instant) -> DeckSnapshot {
        self.now = now;
        let mut snapshot = self.build_snapshot(false);
        snapshot.levels = self.levels.take();
        for d in &mut self.decks {
            d.sent_version = d.version;
            d.sent_data_rev = d.data_rev;
        }
        snapshot
    }

    /// Everything, for a window that starts (or reloads).
    pub fn full_snapshot(&mut self, now: Instant) -> DeckSnapshot {
        self.now = now;
        self.build_snapshot(true)
    }

    fn build_snapshot(&mut self, full: bool) -> DeckSnapshot {
        self.seq += 1;
        let decks = (0..DECKS)
            .map(|i| {
                let d = &self.decks[i];
                let loaded = d.loaded.as_ref();
                DeckStatus {
                    loading: d.loading,
                    error: d.error.clone(),
                    version: d.version,
                    data_rev: d.data_rev,
                    edit_rev: d.edit_rev,
                    track: loaded
                        .filter(|_| full || d.data_rev != d.sent_data_rev)
                        .map(|l| TrackData {
                            track: l.track.clone(),
                            duration_ms: l.duration_ms,
                        }),
                    wave: loaded
                        .filter(|_| full || d.version != d.sent_version)
                        .map(|l| Wave {
                            detail: l.audio.detail.clone(),
                            bands: l.audio.bands.clone(),
                        }),
                    playing: d.playing,
                    position_ms: self.position(i),
                    tempo: d.tempo,
                    speed: d.speed,
                    tempo_range: d.tempo_range,
                    beat: d.beat,
                    cue_ms: d.cue_ms,
                    volume: d.volume,
                    gain: d.gain,
                    previewing: d.previewing,
                    keep_playing: d.keep_playing,
                    scratching: d.scratching,
                    nudging: d.nudging,
                    keylock: d.keylock,
                    key_shift: d.key_shift,
                    key_sync: d.key_sync,
                    sync: d.sync,
                    eq: d.eq,
                    loop_range: d.loop_range,
                    looping: d.looping,
                    loop_in_ms: d.loop_in_ms,
                    loop_beats: d.loop_beats,
                    pfl: d.pfl,
                }
            })
            .collect();
        DeckSnapshot {
            seq: self.seq,
            master: self.master,
            quantize: self.quantize,
            crossfader: self.crossfader,
            cue_mix: self.cue_mix,
            headphone_volume: self.headphone_volume,
            levels: None,
            decks,
        }
    }

    // -----------------------------------------------------------------------
    // Transport
    // -----------------------------------------------------------------------

    fn play(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        if self.decks[deck].loaded.is_none() {
            return Ok(());
        }
        e.play(deck)?;
        let d = &mut self.decks[deck];
        d.external_play = true;
        d.playing = true;
        d.polled_at = self.now;
        self.hold(deck);
        Ok(())
    }

    fn pause(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let position = self.position(deck);
        let d = &mut self.decks[deck];
        d.position_ms = position;
        d.playing = false;
        d.external_play = false;
        e.pause(deck)?;
        self.hold(deck);
        Ok(())
    }

    fn toggle_play(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let d = &mut self.decks[deck];
        if d.previewing {
            // Play while holding CUE: carry on playing after CUE is released.
            d.keep_playing = true;
            return Ok(());
        }
        let playing = if d.external {
            d.external_play
        } else {
            d.playing
        };
        if playing {
            self.pause(e, deck)
        } else {
            self.play(e, deck)
        }
    }

    /// A jump the DJ asked for.
    fn seek(&mut self, e: &dyn DeckEngine, deck: usize, ms: f64) -> Result<()> {
        self.decks[deck].moves += 1;
        self.seek_quietly(e, deck, ms)
    }

    /// A jump that isn't the DJ's doing: the needle, or putting a reloaded
    /// deck back where it was.
    fn seek_quietly(&mut self, e: &dyn DeckEngine, deck: usize, ms: f64) -> Result<()> {
        let d = &mut self.decks[deck];
        let Some(loaded) = &d.loaded else {
            return Ok(());
        };
        // `min` then `max` (not `clamp`, which panics if duration is NaN).
        let target = ms.min(loaded.duration_ms).max(0.0);
        // Jumping out of a playing loop leaves it (RELOOP brings it back).
        if let Some(l) = d.loop_range
            && d.looping
            && (target < l.start - 1.0 || target >= l.end)
        {
            d.looping = false;
            e.set_loop(deck, None)?;
        }
        d.position_ms = target;
        d.polled_at = self.now;
        e.seek(deck, target)?;
        self.hold(deck);
        Ok(())
    }

    /// CUE pressed (CDJ-style): while playing, back to the cue point and
    /// stop; stopped at the cue point, play for as long as CUE is held;
    /// stopped elsewhere, make this the new cue point.
    fn cue_down(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        if self.decks[deck].loaded.is_none() {
            return Ok(());
        }
        if self.decks[deck].playing {
            self.pause(e, deck)?;
            return self.seek(e, deck, self.decks[deck].cue_ms);
        }
        let here = self.position(deck);
        let d = &mut self.decks[deck];
        if (here - d.cue_ms).abs() > 5.0 {
            d.cue_ms = here;
            return Ok(());
        }
        d.previewing = true;
        d.keep_playing = false;
        self.play(e, deck)
    }

    /// CUE released: end a cue preview (unless Play was pressed meanwhile).
    fn cue_up(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let d = &mut self.decks[deck];
        if !d.previewing {
            return Ok(());
        }
        d.previewing = false;
        if d.keep_playing {
            return Ok(());
        }
        self.pause(e, deck)?;
        self.seek(e, deck, self.decks[deck].cue_ms)
    }

    /// Hot cue: jump there and play (as on a CDJ). With quantize on and the
    /// deck playing, the jump keeps the beat: it lands as far past the cue
    /// as the deck was past its nearest beat.
    fn hot_cue(&mut self, e: &dyn DeckEngine, deck: usize, mut ms: f64) -> Result<()> {
        let d = &self.decks[deck];
        if self.quantize && self.settings.quantize_step > 0.0 && d.playing && d.beats.len() > 1 {
            let position = self.position(deck);
            if let Some(k) = grid::nearest_beat(&d.beats, position) {
                ms += position - d.beats[k].t;
            }
        }
        self.seek(e, deck, ms)?;
        if !self.decks[deck].playing {
            self.play(e, deck)?;
        }
        Ok(())
    }

    fn hot_cue_pad(&mut self, e: &dyn DeckEngine, deck: usize, slot: u8) -> Result<()> {
        let cue = self.decks[deck]
            .loaded
            .as_ref()
            .and_then(|l| l.track.cues.iter().find(|c| c.slot == Some(slot)));
        match cue {
            Some(c) => self.hot_cue(e, deck, c.position_ms),
            None => self.set_hot_cue(e, deck, slot),
        }
    }

    /// Hand on the waveform: the track follows the hand (scratching).
    fn scratch_start(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        // A record drives the deck: the hand on the waveform can't.
        if self.decks[deck].loaded.is_none() || self.decks[deck].external {
            return Ok(());
        }
        let position = self.position(deck);
        let d = &mut self.decks[deck];
        d.position_ms = position;
        d.scratching = true;
        e.scratch_start(deck)?;
        self.refresh();
        Ok(())
    }

    fn scratch_move(&mut self, e: &dyn DeckEngine, deck: usize, ms: f64) -> Result<()> {
        let d = &mut self.decks[deck];
        let Some(loaded) = &d.loaded else {
            return Ok(());
        };
        if !d.scratching {
            return Ok(());
        }
        d.position_ms = ms.min(loaded.duration_ms).max(0.0);
        d.polled_at = self.now;
        e.scratch_move(deck, d.position_ms)
    }

    /// Let go: playback carries on from here if the deck was playing.
    fn scratch_end(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let d = &mut self.decks[deck];
        if !d.scratching {
            return Ok(());
        }
        d.scratching = false;
        d.polled_at = self.now;
        e.scratch_end(deck)?;
        self.hold(deck);
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Mixing: tempo, nudge, keylock, key sync, beat sync, master, EQ
    // -----------------------------------------------------------------------

    fn set_eq(&mut self, e: &dyn DeckEngine, deck: usize, band: usize, knob: f64) -> Result<()> {
        let slot = self.decks[deck]
            .eq
            .get_mut(band)
            .ok_or_else(|| Error::Invalid(format!("there is no EQ band {band}")))?;
        *slot = knob;
        e.set_eq(deck, band, knob)
    }

    fn set_tempo(&mut self, e: &dyn DeckEngine, deck: usize, tempo: f64) -> Result<()> {
        let d = &mut self.decks[deck];
        if d.sync && self.master != Some(deck) {
            return Ok(()); // follows the master
        }
        d.tempo = tempo;
        if !d.playing {
            d.speed = tempo;
        }
        e.set_tempo(deck, tempo)?;
        self.refresh();
        Ok(())
    }

    fn nudge(&mut self, e: &dyn DeckEngine, deck: usize, direction: i8) -> Result<()> {
        let d = &mut self.decks[deck];
        if d.loaded.is_none() || d.nudging == direction {
            return Ok(());
        }
        d.nudging = direction;
        e.nudge(deck, f64::from(direction))?;
        self.refresh();
        Ok(())
    }

    fn set_keylock(&mut self, e: &dyn DeckEngine, deck: usize, on: bool) -> Result<()> {
        let d = &mut self.decks[deck];
        d.keylock = on;
        if !on && d.key_sync {
            self.set_key_sync(e, deck, false)?;
        }
        e.set_keylock(deck, on)
    }

    fn set_key_shift(&mut self, e: &dyn DeckEngine, deck: usize, semitones: f64) -> Result<()> {
        self.decks[deck].key_shift = semitones;
        e.set_key_shift(deck, semitones)
    }

    fn track_key(&self, deck: usize) -> Option<keys::Key> {
        let loaded = self.decks[deck].loaded.as_ref()?;
        keys::parse_key(loaded.track.musical_key.as_deref()?)
    }

    /// The key a deck sounds in now (with key shift, and the tempo's pitch
    /// change if keylock is off).
    pub fn sounding_key(&self, deck: usize) -> Option<keys::Key> {
        let key = self.track_key(deck)?;
        let d = &self.decks[deck];
        let tempo_shift = if d.keylock {
            0.0
        } else {
            keys::speed_semitones(d.tempo)
        };
        Some(keys::shift_key(key, d.key_shift + tempo_shift))
    }

    /// Key sync: shift this deck's key to fit the master's (keylock on).
    fn apply_key_sync(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let Some(master) = self.master.filter(|m| *m != deck && *m < DECKS) else {
            return Ok(());
        };
        let (Some(key), Some(target)) = (self.track_key(deck), self.sounding_key(master)) else {
            return Ok(());
        };
        let shift = keys::key_sync_shift(key, target);
        if shift != self.decks[deck].key_shift {
            self.set_key_shift(e, deck, shift)?;
        }
        Ok(())
    }

    fn set_key_sync(&mut self, e: &dyn DeckEngine, deck: usize, on: bool) -> Result<()> {
        let d = &mut self.decks[deck];
        d.key_sync = on;
        if !on {
            return self.set_key_shift(e, deck, 0.0);
        }
        if !d.keylock {
            d.keylock = true;
            e.set_keylock(deck, true)?;
        }
        self.apply_key_sync(e, deck)
    }

    fn set_sync(&mut self, e: &dyn DeckEngine, deck: usize, on: bool) -> Result<()> {
        self.decks[deck].sync = on;
        // Syncing with no master: another loaded deck leads, a playing one
        // first.
        if on && (self.master.is_none() || self.master == Some(deck)) {
            let loaded = |i: &usize| *i != deck && self.decks[*i].loaded.is_some();
            let other = (0..DECKS)
                .find(|i| loaded(i) && self.decks[*i].playing)
                .or_else(|| (0..DECKS).find(loaded));
            if let Some(other) = other {
                self.set_master(e, Some(other))?;
            }
        }
        e.set_sync_mode(self.settings.sync_mode)?;
        e.set_sync(deck, on)?;
        self.refresh();
        Ok(())
    }

    fn set_master(&mut self, e: &dyn DeckEngine, deck: Option<usize>) -> Result<()> {
        self.master = deck;
        e.set_master(deck)?;
        for i in 0..DECKS {
            if self.decks[i].key_sync {
                self.apply_key_sync(e, i)?;
            }
        }
        self.refresh();
        Ok(())
    }
}
