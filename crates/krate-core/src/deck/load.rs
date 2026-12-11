//! Loading a track into a deck, and the two things that reload one: going
//! back to the library's cues, and a new audio output.
//!
//! Decoding takes seconds, so it isn't done here (that would block every
//! other button): the caller calls `begin_..`, decodes, then `finish_..`.

use std::sync::Arc;
use std::time::Instant;

use super::edit::{Change, grid_bpm, unique_cues};
use super::{Deck, DeckController, DeckEngine, Loaded, LoopRange, grid};
use crate::Result;
use crate::audio::decode::{DETAIL_PER_SECOND, TrackAudio};
use crate::audio::engine::{DECKS, GAIN_RANGE_DB, bar_phase, beats_from_grid};
use crate::library::PlaybackTrack;

/// Where a deck was before its track was loaded again for a revert.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reload {
    pub deck: usize,
    pub track_id: i64,
    cue_ms: f64,
    position_ms: f64,
}

/// A deck as it was before the audio engine restarted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reconnecting {
    pub deck: usize,
    pub track_id: i64,
    cue_ms: f64,
    position_ms: f64,
    tempo: f64,
    keylock: bool,
    key_shift: f64,
    sync: bool,
    eq: [f64; 4],
    loop_range: Option<LoopRange>,
    looping: bool,
}

/// Where the sound starts (CDJ/Rekordbox "auto cue"): the first moment the
/// level rises above roughly -36 dB of the track's peak.
fn auto_cue_ms(detail: &[u8]) -> f64 {
    let first = detail.iter().position(|&level| level >= 4).unwrap_or(0);
    first.saturating_sub(1) as f64 / f64::from(DETAIL_PER_SECOND) * 1000.0
}

impl DeckController {
    /// The first half of a load: the deck shows "Loading", and the master
    /// role moves away if this deck has it.
    /// (`apply(Load)` does this itself; the reloads call it per deck.)
    pub fn begin_load(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let d = &mut self.decks[deck];
        d.loading = true;
        d.only_if_idle = false;
        d.error.clear();
        // Loading into the master deck: like a CDJ, the master role first
        // passes to another deck that's synced or playing (a playing one
        // first), so that deck keeps its tempo instead of following the new
        // track.
        if self.master == Some(deck) {
            let follows = |d: &Deck| d.loaded.is_some() && (d.sync || d.playing);
            let others = || (0..DECKS).filter(|&i| i != deck && follows(&self.decks[i]));
            let other = others()
                .find(|&i| self.decks[i].playing)
                .or_else(|| others().next());
            if let Some(other) = other
                && let Err(err) = self.set_master(e, Some(other))
            {
                self.fail_load(self.now, deck, err.to_string());
                return Err(err);
            }
        }
        Ok(())
    }

    /// The second half: put the decoded track on the deck, cued at its first
    /// memory cue, or where the sound starts (snapped to a nearby beat) if it
    /// has none. `track`'s positions are on the decoded audio. Call
    /// [`settled`](Self::settled) a moment later.
    pub fn finish_load(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        deck: usize,
        mut track: PlaybackTrack,
        audio: Arc<TrackAudio>,
    ) -> Result<()> {
        self.now = now;
        let d = &mut self.decks[deck];
        // Play was pressed while a controller's track was being decoded: the
        // music wins.
        if std::mem::take(&mut d.only_if_idle) && (d.playing || d.previewing) {
            d.loading = false;
            return Ok(());
        }
        let duration_ms = audio.duration_ms();
        let beats = beats_from_grid(&track.beatgrid, duration_ms);
        let (phase, per) = bar_phase(&track.beatgrid);
        e.load(deck, audio.clone(), &beats)?;
        e.set_bar_phase(deck, phase, per)?;

        let first_memory = track.cues.iter().find(|c| c.slot.is_none());
        let start = match first_memory {
            Some(c) => c.position_ms,
            None => grid::snap_to_beat(&track.beatgrid, auto_cue_ms(&audio.detail), 120.0),
        };
        let all_beats = grid::expand_grid(&track.beatgrid, duration_ms);
        if track.edited.beatgrid {
            track.bpm = grid_bpm(&all_beats, 0.0).or(track.bpm);
        }
        let repair = track.edited.cues && unique_cues(track.cues.clone()).len() < track.cues.len();
        let cues = repair.then(|| track.cues.clone());

        let d = &mut self.decks[deck];
        d.beats = all_beats;
        d.loaded = Some(Loaded {
            track,
            duration_ms,
            audio,
        });
        d.version += 1;
        d.data_rev += 1;
        // The engine forgets the loop with the old track.
        d.loop_range = None;
        d.looping = false;
        d.loop_in_ms = None;
        d.playing = false;
        // Repair edits saved with stacked duplicate memory cues (older
        // OpenCrate).
        if cues.is_some() {
            self.commit(
                e,
                deck,
                Change {
                    cues,
                    ..Default::default()
                },
            )?;
        }

        // Never before the audio starts: a stored position can sit just
        // ahead of it. "Track start" setting: park at 0:00 instead (CUE still
        // returns there).
        let cue = if self.settings.start_at_zero {
            0.0
        } else {
            start.max(0.0)
        };
        self.decks[deck].cue_ms = cue;
        if self.decks[deck].key_shift != 0.0 && !self.decks[deck].key_sync {
            self.set_key_shift(e, deck, 0.0)?;
        }
        // The first loaded deck leads until the user picks another master.
        if self.master.is_none() {
            self.set_master(e, Some(deck))?;
        }
        let d = &mut self.decks[deck];
        d.position_ms = cue;
        d.polled_at = now;
        e.seek(deck, cue)?;
        e.set_volume(deck, d.volume)?;
        e.set_gain(deck, d.gain * GAIN_RANGE_DB)?;
        // This may be the first thing a new engine hears.
        self.apply_mixer(e)
    }

    /// The load didn't work out; the deck keeps what it had.
    pub fn fail_load(&mut self, now: Instant, deck: usize, error: String) {
        self.now = now;
        let d = &mut self.decks[deck];
        d.error = error;
        d.loading = false;
        d.only_if_idle = false;
        d.hold_until = now;
    }

    /// The audio thread has had time to take the jump to the cue: believe
    /// the engine again.
    pub fn settled(&mut self, now: Instant, deck: usize) {
        self.now = now;
        let d = &mut self.decks[deck];
        d.loading = false;
        d.hold_until = now;
        self.refresh();
    }

    /// Before reloading a deck whose edits were just reverted (and saved):
    /// remember where it was. None if it has no track.
    pub fn begin_revert_reload(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        deck: usize,
    ) -> Result<Option<Reload>> {
        self.now = now;
        let position_ms = self.position(deck);
        let d = &self.decks[deck];
        let Some(loaded) = &d.loaded else {
            return Ok(None);
        };
        let reload = Reload {
            deck,
            track_id: loaded.track.id,
            cue_ms: d.cue_ms,
            position_ms,
        };
        if d.playing {
            self.pause(e, deck)?;
        }
        self.begin_load(e, deck)?;
        Ok(Some(reload))
    }

    pub fn finish_revert(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        reload: Reload,
    ) -> Result<()> {
        self.now = now;
        self.decks[reload.deck].cue_ms = reload.cue_ms;
        self.seek_quietly(e, reload.deck, reload.position_ms)
    }

    /// After switching the audio output the engine starts afresh: remember
    /// every loaded deck before loading them again (paused). All at once,
    /// because loading one deck restarts the engine, which then reports the
    /// others as stopped at 0:00.
    pub(super) fn plan_reconnect(&mut self) -> Vec<Reconnecting> {
        let mut decks = Vec::new();
        for deck in 0..DECKS {
            let position_ms = self.position(deck);
            let d = &mut self.decks[deck];
            let Some(loaded) = &d.loaded else {
                continue;
            };
            decks.push(Reconnecting {
                deck,
                track_id: loaded.track.id,
                cue_ms: d.cue_ms,
                position_ms,
                tempo: d.tempo,
                keylock: d.keylock,
                key_shift: d.key_shift,
                sync: d.sync,
                eq: d.eq,
                loop_range: d.loop_range,
                looping: d.looping,
            });
            d.playing = false;
        }
        decks
    }

    /// Put the deck back where it was: position, cue point, tempo, keylock,
    /// key, sync, EQ, volume and loop.
    pub fn finish_reconnect(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        keep: Reconnecting,
    ) -> Result<()> {
        self.now = now;
        let deck = keep.deck;
        self.decks[deck].cue_ms = keep.cue_ms;
        self.seek_quietly(e, deck, keep.position_ms)?;
        e.set_volume(deck, self.decks[deck].volume)?;
        self.decks[deck].tempo = keep.tempo;
        e.set_tempo(deck, keep.tempo)?;
        if keep.keylock {
            self.set_keylock(e, deck, true)?;
        }
        if keep.key_shift != 0.0 {
            self.set_key_shift(e, deck, keep.key_shift)?;
        }
        for (band, knob) in keep.eq.into_iter().enumerate() {
            if knob != 0.0 {
                self.set_eq(e, deck, band, knob)?;
            }
        }
        if keep.sync {
            e.set_sync_mode(self.settings.sync_mode)?;
            e.set_sync(deck, true)?;
        }
        let d = &mut self.decks[deck];
        d.loop_range = keep.loop_range;
        d.looping = keep.looping;
        self.apply_loop(e, deck)
    }

    /// All decks are back: give the master role back.
    pub fn end_reconnect(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        master: Option<usize>,
    ) -> Result<()> {
        self.now = now;
        if master.is_some() {
            self.set_master(e, master)?;
        }
        self.refresh();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_cue_is_just_before_the_sound() {
        assert_eq!(auto_cue_ms(&[0, 0, 0, 9, 9]), 2.0 / 150.0 * 1000.0);
        assert_eq!(auto_cue_ms(&[9, 9]), 0.0);
        assert_eq!(auto_cue_ms(&[0, 0]), 0.0);
        assert_eq!(auto_cue_ms(&[]), 0.0);
    }
}
