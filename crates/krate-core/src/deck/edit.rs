//! Editing a deck's cues, loops and beatgrid (saved in OpenCrate only), and
//! the loop buttons.

use super::grid::{self, Beat, round_half_up};
use super::{DeckController, DeckEngine, EditPart, EditSave, LoopRange, PendingSave, SAVE_DELAY};
use crate::Result;
use crate::audio::engine::{DECKS, bar_phase, beats_from_grid};
use crate::library::TrackEdits;
use crate::model::{BeatMarker, Cue, Loop, Rgb};

/// Hot cue colours, A-H: each exactly one of Rekordbox's cue colours, so
/// they're saved to Rekordbox unchanged (see `PLAYER_CUE_COLORS` in the
/// Rekordbox reader). The window has the same list for its menus.
const CUE_COLORS: [Rgb; 8] = [
    rgb(40, 226, 20), // green
    rgb(255, 0, 0),   // red
    rgb(255, 140, 0), // orange
    rgb(255, 232, 0), // yellow
    rgb(0, 224, 255), // aqua
    rgb(0, 112, 255), // blue
    rgb(179, 0, 255), // purple
    rgb(255, 0, 161), // pink
];

const fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

/// Auto loop sizes in beats.
const LOOP_SIZES: [f64; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

/// What `commit` changes.
#[derive(Default)]
pub(super) struct Change {
    pub(super) cues: Option<Vec<Cue>>,
    pub(super) loops: Option<Vec<Loop>>,
    pub(super) beats: Option<Vec<Beat>>,
}

/// Memory cues on the same spot (within 1 ms) only once; hot cues as they are.
pub(super) fn unique_cues(cues: Vec<Cue>) -> Vec<Cue> {
    let mut seen: Vec<f64> = Vec::new();
    cues.into_iter()
        .filter(|c| {
            if c.slot.is_some() {
                return true;
            }
            if seen.iter().any(|p| (p - c.position_ms).abs() < 1.0) {
                return false;
            }
            seen.push(c.position_ms);
            true
        })
        .collect()
}

/// Is `a` the cue the window means? (It sends back the one it was given;
/// positions may differ in the last digit after the trip through JSON.)
fn same_cue(a: &Cue, b: &Cue) -> bool {
    a.slot == b.slot
        && (a.position_ms - b.position_ms).abs() < 1e-6
        && a.name == b.name
        && a.color == b.color
}

fn same_loop(a: &Loop, b: &Loop) -> bool {
    a.slot == b.slot
        && (a.start_ms - b.start_ms).abs() < 1e-6
        && (a.end_ms - b.end_ms).abs() < 1e-6
        && a.name == b.name
        && a.color == b.color
}

/// The grid's tempo near `ms`, rounded to 0.01 BPM.
pub(super) fn grid_bpm(beats: &[Beat], ms: f64) -> Option<f64> {
    grid::bpm_at(beats, ms).map(|bpm| round_half_up(bpm * 100.0) / 100.0)
}

impl DeckController {
    fn cues(&self, deck: usize) -> Option<&[Cue]> {
        self.decks[deck]
            .loaded
            .as_ref()
            .map(|l| l.track.cues.as_slice())
    }

    fn loops(&self, deck: usize) -> Option<&[Loop]> {
        self.decks[deck]
            .loaded
            .as_ref()
            .map(|l| l.track.loops.as_slice())
    }

    /// Give a deck's engine a new beatgrid: sync follows it from now on.
    fn send_grid(
        e: &dyn DeckEngine,
        deck: usize,
        grid: &[BeatMarker],
        duration: f64,
    ) -> Result<()> {
        let (phase, per) = bar_phase(grid);
        e.set_beats(deck, beats_from_grid(grid, duration))?;
        e.set_bar_phase(deck, phase, per)
    }

    /// Apply edited cues, loops and/or grid to a deck, and save them to
    /// OpenCrate's database shortly after.
    pub(super) fn commit(&mut self, e: &dyn DeckEngine, deck: usize, change: Change) -> Result<()> {
        let position = self.position(deck);
        let d = &mut self.decks[deck];
        let Some(loaded) = &mut d.loaded else {
            return Ok(());
        };
        let track = &mut loaded.track;
        if let Some(mut cues) = change.cues {
            cues.sort_by(|a, b| a.position_ms.total_cmp(&b.position_ms));
            track.cues = unique_cues(cues);
            track.edited.cues = true;
        }
        if let Some(mut loops) = change.loops {
            loops.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
            track.loops = loops;
            track.edited.loops = true;
        }
        let mut new_grid = false;
        if let Some(beats) = change.beats {
            track.beatgrid = grid::to_markers(&beats);
            d.beats = beats;
            track.edited.beatgrid = true;
            track.bpm = grid_bpm(&d.beats, position).or(track.bpm);
            new_grid = true;
        }
        d.data_rev += 1;
        d.edit_rev += 1;

        let save = EditSave {
            track_id: track.id,
            edits: TrackEdits {
                cues: track.edited.cues.then(|| track.cues.clone()),
                loops: track.edited.loops.then(|| track.loops.clone()),
                beatgrid: track.edited.beatgrid.then(|| track.beatgrid.clone()),
            },
            to_library: true,
        };
        // A newer save of the same track replaces the one still waiting.
        self.saves
            .retain(|p| p.deck != deck || p.save.track_id != save.track_id);
        self.saves.push(PendingSave {
            deck,
            due: self.now + SAVE_DELAY,
            save,
        });
        if new_grid {
            Self::send_grid(e, deck, &track.beatgrid, loaded.duration_ms)?;
        }
        Ok(())
    }

    /// The edits whose time has come: write them to OpenCrate's database.
    pub fn take_due_saves(&mut self, now: std::time::Instant) -> Vec<EditSave> {
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.saves)
            .into_iter()
            .partition(|p| p.due <= now);
        self.saves = waiting;
        due.into_iter().map(|p| p.save).collect()
    }

    /// Save a deck's edits now (e.g. before writing them to a DJ app).
    pub(super) fn flush_edits(&mut self, deck: usize) {
        for pending in self.saves.iter_mut().filter(|p| p.deck == deck) {
            pending.due = self.now;
        }
    }

    pub(super) fn edits_settled(&mut self, locations: &[String]) {
        for d in &mut self.decks {
            let Some(loaded) = &mut d.loaded else {
                continue;
            };
            let edited = &mut loaded.track.edited;
            if locations.contains(&loaded.track.location)
                && (edited.cues || edited.loops || edited.beatgrid)
            {
                *edited = Default::default();
                d.data_rev += 1;
            }
        }
    }

    /// Cues and loops of a song were changed elsewhere (a player on the
    /// network): a deck with the song loaded shows them, and drops its own
    /// unsaved edit. Positions are on the decoded audio. True if a deck had
    /// the song.
    pub fn cues_from_outside(
        &mut self,
        e: &dyn DeckEngine,
        now: std::time::Instant,
        track_id: i64,
        mut cues: Vec<Cue>,
        mut loops: Vec<Loop>,
        beatgrid: Vec<BeatMarker>,
    ) -> Result<bool> {
        self.now = now;
        cues.sort_by(|a, b| a.position_ms.total_cmp(&b.position_ms));
        let cues = unique_cues(cues);
        loops.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
        let mut found = false;
        for deck in 0..DECKS {
            let position = self.position(deck);
            let d = &mut self.decks[deck];
            let Some(loaded) = &mut d.loaded else {
                continue;
            };
            let track = &mut loaded.track;
            if track.id != track_id {
                continue;
            }
            found = true;
            self.saves.retain(|p| p.deck != deck);
            track.cues = cues.clone();
            track.loops = loops.clone();
            track.edited.cues = true;
            track.edited.loops = true;
            d.data_rev += 1;
            d.edit_rev += 1;
            // A grid edited on the player.
            if track.beatgrid != beatgrid {
                track.beatgrid = beatgrid.clone();
                track.edited.beatgrid = true;
                d.beats = grid::expand_grid(&beatgrid, loaded.duration_ms);
                track.bpm = grid_bpm(&d.beats, position).or(track.bpm);
                Self::send_grid(e, deck, &beatgrid, loaded.duration_ms)?;
            }
        }
        Ok(found)
    }

    /// Go back to the DJ library's own cues, loops or grid (forgets
    /// OpenCrate's edits of that part): queue that save, to be written
    /// before the track is loaded again. False without a track.
    pub(super) fn revert_edits(&mut self, deck: usize, part: EditPart) -> bool {
        let Some(loaded) = &self.decks[deck].loaded else {
            return false;
        };
        let t = &loaded.track;
        let keep = |p: EditPart, edited: bool| p != part && edited;
        let save = EditSave {
            track_id: t.id,
            edits: TrackEdits {
                cues: keep(EditPart::Cues, t.edited.cues).then(|| t.cues.clone()),
                loops: keep(EditPart::Loops, t.edited.loops).then(|| t.loops.clone()),
                beatgrid: keep(EditPart::Beatgrid, t.edited.beatgrid).then(|| t.beatgrid.clone()),
            },
            to_library: false,
        };
        self.saves.retain(|p| p.deck != deck);
        self.saves.push(PendingSave {
            deck,
            due: self.now,
            save,
        });
        true
    }

    // -----------------------------------------------------------------------
    // Cues
    // -----------------------------------------------------------------------

    /// `ms` snapped to the nearest beat when quantize is on.
    fn snap(&self, deck: usize, ms: f64) -> f64 {
        let beats = &self.decks[deck].beats;
        let step = self.settings.quantize_step;
        if !self.quantize || step == 0.0 {
            return ms;
        }
        let Some(k) = grid::nearest_beat(beats, ms) else {
            return ms;
        };
        if step == 1.0 {
            return beats[k].t;
        }
        if step < 1.0 {
            // Fractions of a beat: between the beats of the grid.
            return match grid::beat_index_at(beats, ms) {
                Some(b) => grid::ms_at_beat_index(beats, round_half_up(b / step) * step),
                None => beats[k].t,
            };
        }
        // Whole bars (4 beats): the nearest downbeat.
        let last = beats.len() as i64 - 1;
        let back = beats[k].n - 1;
        let lo = (k as i64 - back).clamp(0, last) as usize;
        let hi = (k as i64 - back + step as i64).clamp(0, last) as usize;
        if (beats[lo].t - ms).abs() <= (beats[hi].t - ms).abs() {
            beats[lo].t
        } else {
            beats[hi].t
        }
    }

    /// Set hot cue `slot` (0-7) where the deck is now.
    pub(super) fn set_hot_cue(&mut self, e: &dyn DeckEngine, deck: usize, slot: u8) -> Result<()> {
        let Some(cues) = self.cues(deck) else {
            return Ok(());
        };
        let mut cues: Vec<Cue> = cues
            .iter()
            .filter(|c| c.slot != Some(slot))
            .cloned()
            .collect();
        // Named like a player names them ("Cue 1" on pad 1).
        cues.push(Cue {
            slot: Some(slot),
            position_ms: self.snap(deck, self.position(deck)),
            name: format!("Cue {}", u16::from(slot) + 1),
            color: Some(CUE_COLORS[usize::from(slot % 8)]),
        });
        self.commit(
            e,
            deck,
            Change {
                cues: Some(cues),
                ..Default::default()
            },
        )
    }

    pub(super) fn delete_cue(&mut self, e: &dyn DeckEngine, deck: usize, cue: &Cue) -> Result<()> {
        let Some(mut cues) = self.cues(deck).map(<[Cue]>::to_vec) else {
            return Ok(());
        };
        let Some(i) = cues.iter().position(|c| same_cue(c, cue)) else {
            return Ok(());
        };
        cues.remove(i);
        self.commit(
            e,
            deck,
            Change {
                cues: Some(cues),
                ..Default::default()
            },
        )
    }

    /// Change one cue (its colour or name). `FnOnce` is a closure called at
    /// most once.
    pub(super) fn change_cue(
        &mut self,
        e: &dyn DeckEngine,
        deck: usize,
        cue: &Cue,
        change: impl FnOnce(&mut Cue),
    ) -> Result<()> {
        let Some(mut cues) = self.cues(deck).map(<[Cue]>::to_vec) else {
            return Ok(());
        };
        let Some(found) = cues.iter_mut().find(|c| same_cue(c, cue)) else {
            return Ok(());
        };
        change(found);
        self.commit(
            e,
            deck,
            Change {
                cues: Some(cues),
                ..Default::default()
            },
        )
    }

    fn memories(&self, deck: usize) -> impl DoubleEndedIterator<Item = &Cue> {
        self.cues(deck)
            .unwrap_or_default()
            .iter()
            .filter(|c| c.slot.is_none())
    }

    /// The memory cue within 30 ms of `ms`, if any.
    fn memory_near(&self, deck: usize, ms: f64) -> Option<Cue> {
        self.memories(deck)
            .find(|c| (c.position_ms.max(0.0) - ms).abs() < 30.0)
            .cloned()
    }

    /// MEMORY: store a memory cue where the playhead is (snapped with
    /// quantize), or delete the one the deck is parked on. Paused, the new
    /// cue also becomes the cue point. Never stores a second cue on the same
    /// spot.
    pub(super) fn toggle_memory_cue(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        if self.cues(deck).is_none() {
            return Ok(());
        }
        if let Some(here) = self.memory_near(deck, self.position(deck)) {
            return self.delete_cue(e, deck, &here);
        }
        let position = self.snap(deck, self.position(deck));
        let existing = self.memory_near(deck, position);
        if existing.is_none() {
            let mut cues = self.cues(deck).map(<[Cue]>::to_vec).unwrap_or_default();
            cues.push(Cue {
                slot: None,
                position_ms: position,
                name: String::new(),
                color: None,
            });
            self.commit(
                e,
                deck,
                Change {
                    cues: Some(cues),
                    ..Default::default()
                },
            )?;
        }
        if !self.decks[deck].playing {
            let cue = existing.map_or(position, |c| c.position_ms).max(0.0);
            self.decks[deck].cue_ms = cue;
            self.seek(e, deck, cue)?;
        }
        Ok(())
    }

    /// CALL: jump to the previous / next memory cue and make it the cue point.
    pub(super) fn call_memory(
        &mut self,
        e: &dyn DeckEngine,
        deck: usize,
        direction: i8,
    ) -> Result<()> {
        let position = self.position(deck);
        // Collected first, so the deck isn't still borrowed when changed below.
        let spots: Vec<f64> = self
            .memories(deck)
            .map(|c| c.position_ms.max(0.0))
            .collect();
        let target = if direction > 0 {
            spots.into_iter().find(|t| *t > position + 30.0)
        } else {
            spots.into_iter().rev().find(|t| *t < position - 30.0)
        };
        let Some(target) = target else {
            return Ok(());
        };
        self.decks[deck].cue_ms = target;
        if self.decks[deck].playing {
            self.pause(e, deck)?;
        }
        self.seek(e, deck, target)
    }

    /// Jump to a cue from the cue list: stopped, it becomes the cue point.
    pub(super) fn call_cue(&mut self, e: &dyn DeckEngine, deck: usize, ms: f64) -> Result<()> {
        let d = &mut self.decks[deck];
        if d.loaded.is_none() {
            return Ok(());
        }
        if !d.playing {
            d.cue_ms = ms.max(0.0);
        }
        self.seek(e, deck, ms)
    }

    // -----------------------------------------------------------------------
    // Beatgrid tools
    // -----------------------------------------------------------------------

    fn beats_for_edit(&self, deck: usize) -> Option<Vec<Beat>> {
        let d = &self.decks[deck];
        let loaded = d.loaded.as_ref()?;
        if d.beats.len() > 1 {
            return Some(d.beats.clone());
        }
        // No grid yet: start one from the track's BPM, or 120.
        let bpm = loaded.track.bpm.filter(|b| *b > 0.0).unwrap_or(120.0);
        Some(grid::steady_grid(
            &[],
            self.position(deck),
            bpm,
            loaded.duration_ms,
        ))
    }

    fn commit_beats(&mut self, e: &dyn DeckEngine, deck: usize, beats: Vec<Beat>) -> Result<()> {
        self.commit(
            e,
            deck,
            Change {
                beats: Some(beats),
                ..Default::default()
            },
        )
    }

    /// Move the grid earlier (negative) or later by `ms`.
    pub(super) fn grid_shift(&mut self, e: &dyn DeckEngine, deck: usize, ms: f64) -> Result<()> {
        match self.beats_for_edit(deck) {
            Some(beats) => self.commit_beats(e, deck, grid::shift_grid(&beats, ms)),
            None => Ok(()),
        }
    }

    /// Make the playhead a downbeat (beat 1 of a bar).
    pub(super) fn grid_downbeat_here(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        match self.beats_for_edit(deck) {
            Some(beats) => {
                let beats = grid::set_downbeat(&beats, self.position(deck));
                self.commit_beats(e, deck, beats)
            }
            None => Ok(()),
        }
    }

    /// Set a steady tempo, keeping the beat nearest the playhead in place.
    pub(super) fn grid_set_bpm(&mut self, e: &dyn DeckEngine, deck: usize, bpm: f64) -> Result<()> {
        let beats = self.beats_for_edit(deck);
        let duration = self.decks[deck].loaded.as_ref().map(|l| l.duration_ms);
        let (Some(beats), Some(duration)) = (beats, duration) else {
            return Ok(());
        };
        if !(40.0..=300.0).contains(&bpm) {
            return Ok(());
        }
        let beats = grid::steady_grid(&beats, self.position(deck), bpm, duration);
        self.commit_beats(e, deck, beats)
    }

    // -----------------------------------------------------------------------
    // Loops: LOOP IN / OUT, RELOOP / EXIT, auto beat loops, halve / double,
    // and the track's saved loops (call, save, rename, recolour, delete)
    // -----------------------------------------------------------------------

    /// Tell the engine about the deck's loop.
    pub(super) fn apply_loop(&self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let d = &self.decks[deck];
        let range = d.loop_range.filter(|_| d.looping).map(|l| (l.start, l.end));
        e.set_loop(deck, range)
    }

    /// The position `beats` beats after `start` (on the grid; without one,
    /// at the track's tempo or 120 BPM).
    pub(super) fn beats_after(&self, deck: usize, start: f64, beats: f64) -> f64 {
        let d = &self.decks[deck];
        if let Some(b) = grid::beat_index_at(&d.beats, start) {
            return grid::ms_at_beat_index(&d.beats, b + beats);
        }
        let bpm = d
            .loaded
            .as_ref()
            .and_then(|l| l.track.bpm)
            .filter(|b| *b > 0.0)
            .unwrap_or(120.0);
        start + beats * 60_000.0 / bpm
    }

    /// The loop's length in beats (to the nearest 1/32), if there's a grid.
    fn loop_length(&self, deck: usize, l: LoopRange) -> Option<f64> {
        let beats = &self.decks[deck].beats;
        let a = grid::beat_index_at(beats, l.start)?;
        let b = grid::beat_index_at(beats, l.end)?;
        Some(round_half_up((b - a) * 32.0) / 32.0)
    }

    fn start_loop(&mut self, e: &dyn DeckEngine, deck: usize, start: f64, end: f64) -> Result<()> {
        let d = &mut self.decks[deck];
        let Some(loaded) = &d.loaded else {
            return Ok(());
        };
        if end - start < 5.0 {
            return Ok(());
        }
        d.loop_range = Some(LoopRange {
            start,
            end: end.min(loaded.duration_ms),
        });
        d.looping = true;
        d.loop_in_ms = None;
        self.apply_loop(e, deck)
    }

    fn exit_loop(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        self.decks[deck].looping = false;
        self.apply_loop(e, deck)
    }

    /// LOOP IN: the loop will start here (snapped with quantize).
    pub(super) fn loop_in(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        if self.decks[deck].loaded.is_none() {
            return Ok(());
        }
        if self.decks[deck].looping {
            self.exit_loop(e, deck)?;
        }
        self.decks[deck].loop_in_ms = Some(self.snap(deck, self.position(deck)));
        Ok(())
    }

    /// LOOP OUT: loop from LOOP IN to here. While looping (no new IN), moves
    /// the loop's end here.
    pub(super) fn loop_out(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let d = &self.decks[deck];
        if d.loaded.is_none() {
            return Ok(());
        }
        let current = d.loop_range.filter(|_| d.looping).map(|l| l.start);
        let Some(start) = d.loop_in_ms.or(current) else {
            return Ok(());
        };
        let end = self.snap(deck, self.position(deck));
        if end > start + 5.0 {
            self.start_loop(e, deck, start, end)?;
        }
        Ok(())
    }

    /// RELOOP / EXIT: leave the loop, or go back to its start and loop again.
    pub(super) fn reloop_exit(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let d = &self.decks[deck];
        let Some(l) = d.loop_range.filter(|_| d.loaded.is_some()) else {
            return Ok(());
        };
        if d.looping {
            return self.exit_loop(e, deck);
        }
        self.seek(e, deck, l.start)?;
        self.start_loop(e, deck, l.start, l.end)
    }

    /// Auto loop of `beats` beats from here (from the nearest beat with
    /// quantize). Pressed again with the same size, leaves the loop.
    pub(super) fn auto_loop(&mut self, e: &dyn DeckEngine, deck: usize, beats: f64) -> Result<()> {
        if self.decks[deck].loaded.is_none() {
            return Ok(());
        }
        self.decks[deck].loop_beats = beats;
        let d = &self.decks[deck];
        if let Some(l) = d.loop_range
            && d.looping
            && self.loop_length(deck, l) == Some(beats)
        {
            return self.exit_loop(e, deck);
        }
        let position = self.position(deck);
        let mut start = self.snap(deck, position);
        // Never start ahead of the playhead (it would play into the loop late).
        if start > position + 1.0 && self.quantize && self.settings.quantize_step > 0.0 {
            let grid_beats = &self.decks[deck].beats;
            if let Some(b) = grid::beat_index_at(grid_beats, position) {
                start = grid::ms_at_beat_index(grid_beats, b.floor());
            }
        }
        let end = self.beats_after(deck, start, beats);
        self.start_loop(e, deck, start, end)
    }

    /// Halve (0.5) or double (2) the loop, keeping its start; without a
    /// loop, changes the auto loop size.
    pub(super) fn resize_loop(
        &mut self,
        e: &dyn DeckEngine,
        deck: usize,
        factor: f64,
    ) -> Result<()> {
        let d = &mut self.decks[deck];
        // An unlisted size counts as 4 beats (index 4 of the list, as before).
        let i = LOOP_SIZES
            .iter()
            .position(|s| *s == d.loop_beats)
            .unwrap_or(4);
        let next = if factor > 1.0 {
            i + 1
        } else {
            i.saturating_sub(1)
        };
        d.loop_beats = LOOP_SIZES[next.min(LOOP_SIZES.len() - 1)];
        let Some(loaded) = &d.loaded else {
            return Ok(());
        };
        let duration = loaded.duration_ms;
        let Some(l) = d.loop_range else {
            return Ok(());
        };
        let end = match self.loop_length(deck, l) {
            Some(beats) => self.beats_after(deck, l.start, beats * factor),
            None => l.start + (l.end - l.start) * factor,
        };
        if end - l.start < 5.0 {
            return Ok(());
        }
        let d = &mut self.decks[deck];
        d.loop_range = Some(LoopRange {
            start: l.start,
            end: end.min(duration),
        });
        if d.looping {
            self.apply_loop(e, deck)?;
        }
        Ok(())
    }

    /// Call a saved loop: jump to its start and loop it.
    pub(super) fn call_loop(
        &mut self,
        e: &dyn DeckEngine,
        deck: usize,
        start: f64,
        end: f64,
    ) -> Result<()> {
        let d = &mut self.decks[deck];
        if d.loaded.is_none() {
            return Ok(());
        }
        if !d.playing {
            d.cue_ms = start.max(0.0);
        }
        self.seek(e, deck, start)?;
        self.start_loop(e, deck, start, end)
    }

    /// Save the deck's loop with the track (once per spot).
    pub(super) fn save_loop(&mut self, e: &dyn DeckEngine, deck: usize) -> Result<()> {
        let Some(l) = self.decks[deck].loop_range else {
            return Ok(());
        };
        let (Some(loops), Some(cues)) = (self.loops(deck), self.cues(deck)) else {
            return Ok(());
        };
        if loops
            .iter()
            .any(|s| (s.start_ms - l.start).abs() < 1.0 && (s.end_ms - l.end).abs() < 1.0)
        {
            return Ok(());
        }
        // Like a player: a loop on a pad, named "Loop 3" for pad 3...
        // Players only get loops on a pad. Rekordbox shares its 8 pads
        // between hot cues and hot loops, so the pad is one no hot cue uses.
        // With none free it stays a memory loop.
        let pad = (0u8..8).find(|&n| {
            !loops.iter().any(|s| s.slot == Some(n)) && !cues.iter().any(|c| c.slot == Some(n))
        });
        let mut loops = loops.to_vec();
        loops.push(Loop {
            slot: pad,
            start_ms: l.start,
            end_ms: l.end,
            name: pad.map_or_else(String::new, |p| format!("Loop {}", p + 1)),
            color: pad.map(|p| CUE_COLORS[usize::from(p % 8)]),
        });
        self.commit(
            e,
            deck,
            Change {
                loops: Some(loops),
                ..Default::default()
            },
        )
    }

    pub(super) fn delete_loop(
        &mut self,
        e: &dyn DeckEngine,
        deck: usize,
        saved: &Loop,
    ) -> Result<()> {
        let Some(mut loops) = self.loops(deck).map(<[Loop]>::to_vec) else {
            return Ok(());
        };
        let Some(i) = loops.iter().position(|l| same_loop(l, saved)) else {
            return Ok(());
        };
        loops.remove(i);
        self.commit(
            e,
            deck,
            Change {
                loops: Some(loops),
                ..Default::default()
            },
        )
    }

    pub(super) fn change_loop(
        &mut self,
        e: &dyn DeckEngine,
        deck: usize,
        saved: &Loop,
        change: impl FnOnce(&mut Loop),
    ) -> Result<()> {
        let Some(mut loops) = self.loops(deck).map(<[Loop]>::to_vec) else {
            return Ok(());
        };
        let Some(found) = loops.iter_mut().find(|l| same_loop(l, saved)) else {
            return Ok(());
        };
        change(found);
        self.commit(
            e,
            deck,
            Change {
                loops: Some(loops),
                ..Default::default()
            },
        )
    }
}
