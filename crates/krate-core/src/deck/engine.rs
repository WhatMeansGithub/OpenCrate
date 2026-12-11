//! What the deck rules need from the audio engine.
//!
//! Rust note: a *trait* is a list of methods a type promises to have (like a
//! Python protocol). The controller only knows this trait, so the tests can
//! hand it a fake engine that just writes down what it was asked to do.

use std::sync::Arc;

use crate::Result;
use crate::audio::decode::TrackAudio;
use crate::audio::engine::{DeckState, Engine, SyncMode};

/// The engine calls a [`super::DeckController`] makes. Every method takes
/// `&self`: the real engine only sends messages to the audio thread.
pub trait DeckEngine {
    fn load(&self, deck: usize, audio: Arc<TrackAudio>, beats_ms: &[f64]) -> Result<()>;
    fn set_bar_phase(&self, deck: usize, phase: f64, beats_per_bar: f64) -> Result<()>;
    fn set_beats(&self, deck: usize, beats_ms: Vec<f64>) -> Result<()>;
    fn play(&self, deck: usize) -> Result<()>;
    fn pause(&self, deck: usize) -> Result<()>;
    fn seek(&self, deck: usize, position_ms: f64) -> Result<()>;
    fn set_volume(&self, deck: usize, volume: f32) -> Result<()>;
    /// Gain (trim) in dB.
    fn set_gain(&self, deck: usize, db: f64) -> Result<()>;
    fn set_tempo(&self, deck: usize, tempo: f64) -> Result<()>;
    fn nudge(&self, deck: usize, direction: f64) -> Result<()>;
    fn set_keylock(&self, deck: usize, on: bool) -> Result<()>;
    fn set_key_shift(&self, deck: usize, semitones: f64) -> Result<()>;
    fn set_sync(&self, deck: usize, on: bool) -> Result<()>;
    fn set_sync_mode(&self, mode: SyncMode) -> Result<()>;
    fn set_master(&self, deck: Option<usize>) -> Result<()>;
    fn set_eq(&self, deck: usize, band: usize, knob: f64) -> Result<()>;
    fn set_crossfader(&self, position: f32) -> Result<()>;
    fn set_pfl(&self, deck: usize, on: bool) -> Result<()>;
    fn set_cue_mix(&self, mix: f32) -> Result<()>;
    fn set_headphone_volume(&self, volume: f32) -> Result<()>;
    fn set_external(&self, deck: usize, on: bool) -> Result<()>;
    fn external_move(&self, deck: usize, speed: f64, position_ms: Option<f64>) -> Result<()>;
    fn set_loop(&self, deck: usize, range_ms: Option<(f64, f64)>) -> Result<()>;
    fn scratch_start(&self, deck: usize) -> Result<()>;
    fn scratch_move(&self, deck: usize, position_ms: f64) -> Result<()>;
    fn scratch_end(&self, deck: usize) -> Result<()>;
    /// Where the deck is right now (ms), or None while no engine is running.
    /// For DVS; never starts an engine, and leaves the meters alone.
    fn position_now(&self, _deck: usize) -> Result<Option<f64>> {
        Ok(None)
    }
    /// Whether the audio thread has the deck driven from outside.
    fn is_external(&self, _deck: usize) -> Result<bool> {
        Ok(false)
    }
    /// A snapshot of the deck (reading it resets the meters), or None while
    /// no engine is running. Never starts one.
    fn state(&self, deck: usize) -> Result<Option<DeckState>>;
}

/// The real engine: each method forwards to the one of the same name.
/// (`Engine::play(self, ..)` names the engine's own method, not this trait's.)
impl DeckEngine for Engine {
    fn load(&self, deck: usize, audio: Arc<TrackAudio>, beats_ms: &[f64]) -> Result<()> {
        Engine::load(self, deck, audio, beats_ms)
    }
    fn set_bar_phase(&self, deck: usize, phase: f64, beats_per_bar: f64) -> Result<()> {
        Engine::set_bar_phase(self, deck, phase, beats_per_bar)
    }
    fn set_beats(&self, deck: usize, beats_ms: Vec<f64>) -> Result<()> {
        Engine::set_beats(self, deck, beats_ms)
    }
    fn play(&self, deck: usize) -> Result<()> {
        Engine::play(self, deck)
    }
    fn pause(&self, deck: usize) -> Result<()> {
        Engine::pause(self, deck)
    }
    fn seek(&self, deck: usize, position_ms: f64) -> Result<()> {
        Engine::seek(self, deck, position_ms)
    }
    fn set_volume(&self, deck: usize, volume: f32) -> Result<()> {
        Engine::set_volume(self, deck, volume)
    }
    fn set_gain(&self, deck: usize, db: f64) -> Result<()> {
        Engine::set_gain(self, deck, db)
    }
    fn set_tempo(&self, deck: usize, tempo: f64) -> Result<()> {
        Engine::set_tempo(self, deck, tempo)
    }
    fn nudge(&self, deck: usize, direction: f64) -> Result<()> {
        Engine::nudge(self, deck, direction)
    }
    fn set_keylock(&self, deck: usize, on: bool) -> Result<()> {
        Engine::set_keylock(self, deck, on)
    }
    fn set_key_shift(&self, deck: usize, semitones: f64) -> Result<()> {
        Engine::set_key_shift(self, deck, semitones)
    }
    fn set_sync(&self, deck: usize, on: bool) -> Result<()> {
        Engine::set_sync(self, deck, on)
    }
    fn set_sync_mode(&self, mode: SyncMode) -> Result<()> {
        Engine::set_sync_mode(self, mode)
    }
    fn set_master(&self, deck: Option<usize>) -> Result<()> {
        Engine::set_master(self, deck)
    }
    fn set_eq(&self, deck: usize, band: usize, knob: f64) -> Result<()> {
        Engine::set_eq(self, deck, band, knob)
    }
    fn set_crossfader(&self, position: f32) -> Result<()> {
        Engine::set_crossfader(self, position)
    }
    fn set_pfl(&self, deck: usize, on: bool) -> Result<()> {
        Engine::set_pfl(self, deck, on)
    }
    fn set_cue_mix(&self, mix: f32) -> Result<()> {
        Engine::set_cue_mix(self, mix)
    }
    fn set_headphone_volume(&self, volume: f32) -> Result<()> {
        Engine::set_headphone_volume(self, volume)
    }
    fn set_external(&self, deck: usize, on: bool) -> Result<()> {
        Engine::set_external(self, deck, on)
    }
    fn external_move(&self, deck: usize, speed: f64, position_ms: Option<f64>) -> Result<()> {
        Engine::external_move(self, deck, speed, position_ms)
    }
    fn set_loop(&self, deck: usize, range_ms: Option<(f64, f64)>) -> Result<()> {
        Engine::set_loop(self, deck, range_ms)
    }
    fn scratch_start(&self, deck: usize) -> Result<()> {
        Engine::scratch_start(self, deck)
    }
    fn scratch_move(&self, deck: usize, position_ms: f64) -> Result<()> {
        Engine::scratch_move(self, deck, position_ms)
    }
    fn scratch_end(&self, deck: usize) -> Result<()> {
        Engine::scratch_end(self, deck)
    }
    fn position_now(&self, deck: usize) -> Result<Option<f64>> {
        Engine::position_now(self, deck).map(Some)
    }
    fn is_external(&self, deck: usize) -> Result<bool> {
        Engine::is_external(self, deck)
    }
    fn state(&self, deck: usize) -> Result<Option<DeckState>> {
        Engine::state(self, deck).map(Some)
    }
}
