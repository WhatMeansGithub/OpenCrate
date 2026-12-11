//! The rules, against a fake engine that notes down what it's asked to do.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::audio::decode::TrackAudio;
use crate::audio::engine::DeckState;
use crate::library::EditedParts;
use crate::model::{BeatMarker, Cue, Loop, SourceKind};

/// `RefCell` lets the `&self` methods change the notes (Rust normally
/// forbids changing something through a shared reference).
#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<String>>,
    state: RefCell<[Option<DeckState>; DECKS]>,
}

impl Fake {
    fn note(&self, call: String) -> Result<()> {
        self.calls.borrow_mut().push(call);
        Ok(())
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.calls.borrow_mut())
    }
}

impl DeckEngine for Fake {
    fn load(&self, deck: usize, _: Arc<TrackAudio>, _: &[f64]) -> Result<()> {
        self.note(format!("load {deck}"))
    }
    fn set_bar_phase(&self, _: usize, _: f64, _: f64) -> Result<()> {
        Ok(())
    }
    fn set_beats(&self, deck: usize, beats: Vec<f64>) -> Result<()> {
        self.note(format!("beats {deck} {}", beats[0]))
    }
    fn play(&self, deck: usize) -> Result<()> {
        self.note(format!("play {deck}"))
    }
    fn pause(&self, deck: usize) -> Result<()> {
        self.note(format!("pause {deck}"))
    }
    fn seek(&self, deck: usize, ms: f64) -> Result<()> {
        self.note(format!("seek {deck} {ms}"))
    }
    fn set_volume(&self, deck: usize, v: f32) -> Result<()> {
        self.note(format!("volume {deck} {v}"))
    }
    fn set_gain(&self, deck: usize, db: f64) -> Result<()> {
        self.note(format!("gain {deck} {db}"))
    }
    fn set_tempo(&self, deck: usize, t: f64) -> Result<()> {
        self.note(format!("tempo {deck} {t}"))
    }
    fn nudge(&self, deck: usize, d: f64) -> Result<()> {
        self.note(format!("nudge {deck} {d}"))
    }
    fn set_keylock(&self, deck: usize, on: bool) -> Result<()> {
        self.note(format!("keylock {deck} {on}"))
    }
    fn set_key_shift(&self, deck: usize, s: f64) -> Result<()> {
        self.note(format!("shift {deck} {s}"))
    }
    fn set_sync(&self, deck: usize, on: bool) -> Result<()> {
        self.note(format!("sync {deck} {on}"))
    }
    fn set_sync_mode(&self, mode: SyncMode) -> Result<()> {
        self.note(format!("mode {mode:?}"))
    }
    fn set_master(&self, deck: Option<usize>) -> Result<()> {
        self.note(format!("master {deck:?}"))
    }
    fn set_eq(&self, deck: usize, band: usize, knob: f64) -> Result<()> {
        self.note(format!("eq {deck} {band} {knob}"))
    }
    fn set_crossfader(&self, position: f32) -> Result<()> {
        self.note(format!("crossfader {position}"))
    }
    fn set_pfl(&self, deck: usize, on: bool) -> Result<()> {
        self.note(format!("pfl {deck} {on}"))
    }
    fn set_cue_mix(&self, mix: f32) -> Result<()> {
        self.note(format!("cue-mix {mix}"))
    }
    fn set_headphone_volume(&self, volume: f32) -> Result<()> {
        self.note(format!("phones {volume}"))
    }
    fn set_external(&self, deck: usize, on: bool) -> Result<()> {
        self.note(format!("external {deck} {on}"))
    }
    fn external_move(&self, deck: usize, speed: f64, ms: Option<f64>) -> Result<()> {
        self.note(format!("external-move {deck} {speed} {ms:?}"))
    }
    fn set_loop(&self, deck: usize, range: Option<(f64, f64)>) -> Result<()> {
        self.note(format!("loop {deck} {range:?}"))
    }
    fn scratch_start(&self, deck: usize) -> Result<()> {
        self.note(format!("scratch {deck}"))
    }
    fn scratch_move(&self, deck: usize, ms: f64) -> Result<()> {
        self.note(format!("scratch-move {deck} {ms}"))
    }
    fn scratch_end(&self, deck: usize) -> Result<()> {
        self.note(format!("scratch-end {deck}"))
    }
    fn state(&self, deck: usize) -> Result<Option<DeckState>> {
        Ok(self.state.borrow()[deck])
    }
}

/// A controller, its fake engine and a clock the test turns by hand.
struct Rig {
    c: DeckController,
    e: Fake,
    now: Instant,
}

impl Rig {
    fn new() -> Rig {
        Rig {
            c: DeckController::new(),
            e: Fake::default(),
            now: Instant::now(),
        }
    }

    fn run(&mut self, action: DeckAction) -> Effect {
        self.c.apply(&self.e, self.now, action).unwrap()
    }

    fn wait(&mut self, ms: u64) {
        self.now += Duration::from_millis(ms);
    }

    fn load_track(&mut self, deck: usize, track: PlaybackTrack) {
        let id = track.id;
        let effect = self.run(DeckAction::Load { deck, track_id: id });
        assert_eq!(effect, Effect::Load { deck, track_id: id });
        self.finish(deck, track);
    }

    /// The second half of a load, with made-up audio.
    fn finish(&mut self, deck: usize, track: PlaybackTrack) {
        // 60 s of audio, silent until 2 s.
        let rate = 1000;
        let mut detail = vec![0u8; 60 * 150];
        detail[300..].fill(100);
        let audio = TrackAudio {
            sample_rate: rate,
            samples: vec![0; 60 * rate as usize * 2],
            detail,
            bands: Default::default(),
        };
        self.c
            .finish_load(&self.e, self.now, deck, track, Arc::new(audio))
            .unwrap();
        self.wait(80);
        self.c.settled(self.now, deck);
        self.e.take();
    }

    /// Deck A with a 120 BPM grid (a beat every 500 ms), parked at its cue.
    fn loaded() -> Rig {
        let mut rig = Rig::new();
        rig.load_track(0, track(1));
        rig
    }

    fn status(&mut self, deck: usize) -> DeckStatus {
        self.c.full_snapshot(self.now).decks.remove(deck)
    }

    fn position(&mut self, deck: usize) -> f64 {
        self.status(deck).position_ms
    }

    /// Park the stopped deck at `ms`.
    fn at(&mut self, ms: f64) {
        self.run(DeckAction::Seek {
            deck: 0,
            position_ms: ms,
        });
        self.e.take();
    }

    fn cues(&mut self) -> Vec<Cue> {
        self.status(0).track.unwrap().track.cues
    }

    fn loops(&mut self) -> Vec<Loop> {
        self.status(0).track.unwrap().track.loops
    }
}

fn grid_marker() -> BeatMarker {
    BeatMarker {
        position_ms: 0.0,
        bpm: 120.0,
        beats_per_bar: 4,
        beat_number: 1,
    }
}

fn track(id: i64) -> PlaybackTrack {
    PlaybackTrack {
        id,
        title: "T".into(),
        artist: "A".into(),
        location: format!("/m/{id}.wav"),
        bpm: Some(120.0),
        musical_key: Some("Am".into()),
        source_kind: SourceKind::OpenCrate,
        cues: Vec::new(),
        loops: Vec::new(),
        beatgrid: vec![grid_marker()],
        edited: EditedParts::default(),
    }
}

fn memory(ms: f64) -> Cue {
    Cue {
        slot: None,
        position_ms: ms,
        name: String::new(),
        color: None,
    }
}

const A: usize = 0;
const B: usize = 1;

#[test]
fn a_load_cues_at_the_first_memory_cue_or_where_sound_starts() {
    // No cue: the sound starts at ~2 s, which is on a beat.
    let mut rig = Rig::loaded();
    assert_eq!(rig.status(A).cue_ms, 2000.0);
    assert_eq!(rig.position(A), 2000.0);
    assert_eq!(rig.c.master(), Some(A));

    let mut t = track(2);
    t.cues = vec![memory(-5.0), memory(9000.0)];
    rig.load_track(A, t);
    // Never before the audio starts.
    assert_eq!(rig.status(A).cue_ms, 0.0);

    rig.c
        .set_settings(DeckSettings::from_values("start", "beat", "toggle", "1"));
    let mut t = track(3);
    t.cues = vec![memory(9000.0)];
    rig.load_track(A, t);
    assert_eq!(rig.status(A).cue_ms, 0.0);
}

#[test]
fn readings_from_before_a_load_settled_are_ignored() {
    let mut rig = Rig::loaded();
    let stale = DeckState {
        loaded: true,
        playing: false,
        position_ms: 0.0,
        duration_ms: 60_000.0,
        tempo: 0.0,
        speed: 0.0,
        beat: None,
        rms: 0.0,
        peak: 0.0,
    };
    rig.e.state.borrow_mut()[A] = Some(stale);
    rig.run(DeckAction::Load {
        deck: A,
        track_id: 1,
    });
    rig.c.poll(&rig.e, rig.now).unwrap();
    assert_eq!(rig.position(A), 2000.0);
    rig.c.fail_load(rig.now, A, "no such file".into());
    assert_eq!(rig.status(A).error, "no such file");
    assert!(!rig.status(A).loading);

    // Just after a seek too.
    rig.at(5000.0);
    rig.c.poll(&rig.e, rig.now).unwrap();
    assert_eq!(rig.position(A), 5000.0);
    // Later the engine is believed; a tempo of 0 never is.
    rig.wait(100);
    rig.c.poll(&rig.e, rig.now).unwrap();
    assert_eq!(rig.position(A), 0.0);
    assert_eq!(rig.status(A).tempo, 1.0);
    assert!(!rig.c.needs_poll());
}

#[test]
fn cue_sets_previews_and_returns() {
    let mut rig = Rig::loaded();
    // Stopped away from the cue: the cue point moves here, nothing plays.
    rig.at(5000.0);
    rig.run(DeckAction::CueDown { deck: A });
    rig.run(DeckAction::CueUp { deck: A });
    assert_eq!(rig.status(A).cue_ms, 5000.0);
    assert!(rig.e.take().is_empty());

    // At the cue point: plays while held, back on release.
    rig.run(DeckAction::CueDown { deck: A });
    assert!(rig.status(A).playing && rig.status(A).previewing);
    rig.wait(1000);
    assert_eq!(rig.position(A), 6000.0);
    rig.run(DeckAction::CueUp { deck: A });
    assert_eq!(rig.e.take(), ["play 0", "pause 0", "seek 0 5000"]);
    assert!(!rig.status(A).playing);

    // Play while holding CUE keeps playing after the release.
    rig.run(DeckAction::CueDown { deck: A });
    rig.run(DeckAction::TogglePlay { deck: A });
    rig.run(DeckAction::CueUp { deck: A });
    assert!(rig.status(A).playing);
    assert_eq!(rig.e.take(), ["play 0"]);

    // While playing, CUE stops and goes back.
    rig.wait(500);
    rig.run(DeckAction::CueDown { deck: A });
    assert_eq!(rig.e.take(), ["pause 0", "seek 0 5000"]);
    assert!(!rig.status(A).playing);
}

#[test]
fn quantize_snaps_new_cues() {
    let mut rig = Rig::loaded();
    let set = |rig: &mut Rig, quantize: &str, at: f64| {
        rig.c
            .set_settings(DeckSettings::from_values("cue", "beat", "toggle", quantize));
        rig.at(at);
        rig.run(DeckAction::SetHotCue { deck: A, slot: 1 });
        rig.cues()[0].position_ms
    };
    assert_eq!(set(&mut rig, "1", 5100.0), 5000.0);
    assert_eq!(set(&mut rig, "1/2", 5140.0), 5250.0);
    assert_eq!(set(&mut rig, "1/4", 5110.0), 5125.0);
    // Whole bars: the nearer downbeat (4 s or 6 s).
    assert_eq!(set(&mut rig, "4", 5100.0), 6000.0);
    assert_eq!(set(&mut rig, "off", 5100.0), 5100.0);
    rig.run(DeckAction::SetQuantize { on: false });
    assert_eq!(set(&mut rig, "1", 5100.0), 5100.0);
    // One cue per pad, named and coloured like a player does.
    let cues = rig.cues();
    assert_eq!(cues.len(), 1);
    assert_eq!(cues[0].name, "Cue 2");
    assert!(cues[0].color.is_some());
}

#[test]
fn hot_cue_jumps_keep_the_beat_with_quantize() {
    let mut rig = Rig::loaded();
    rig.at(5100.0);
    // Stopped: exactly to the cue, and play.
    rig.run(DeckAction::HotCue {
        deck: A,
        position_ms: 10_000.0,
    });
    assert_eq!(rig.e.take(), ["seek 0 10000", "play 0"]);
    // Playing 100 ms past a beat: land 100 ms past the cue.
    rig.wait(100);
    rig.run(DeckAction::HotCue {
        deck: A,
        position_ms: 20_000.0,
    });
    assert_eq!(rig.e.take(), ["seek 0 20100"]);
    rig.run(DeckAction::SetQuantize { on: false });
    rig.run(DeckAction::HotCue {
        deck: A,
        position_ms: 20_000.0,
    });
    assert_eq!(rig.e.take(), ["seek 0 20000"]);
}

#[test]
fn pad_sets_then_jumps_and_cues_can_be_edited() {
    let mut rig = Rig::loaded();
    rig.at(5000.0);
    rig.run(DeckAction::HotCuePad { deck: A, slot: 0 });
    rig.at(9000.0);
    rig.run(DeckAction::HotCuePad { deck: A, slot: 0 });
    assert_eq!(rig.e.take(), ["seek 0 5000", "play 0"]);

    let cue = rig.cues()[0].clone();
    rig.run(DeckAction::RenameCue {
        deck: A,
        cue: cue.clone(),
        name: "Drop".into(),
    });
    let cue = rig.cues()[0].clone();
    assert_eq!(cue.name, "Drop");
    let color = crate::model::Rgb { r: 1, g: 2, b: 3 };
    rig.run(DeckAction::SetCueColor {
        deck: A,
        cue,
        color,
    });
    let cue = rig.cues()[0].clone();
    assert_eq!(cue.color, Some(color));
    rig.run(DeckAction::DeleteCue { deck: A, cue });
    assert!(rig.cues().is_empty());
}

#[test]
fn memory_cues_store_delete_and_call() {
    let mut rig = Rig::loaded();
    rig.at(5100.0);
    rig.run(DeckAction::ToggleMemoryCue { deck: A });
    // Snapped, and (stopped) it becomes the cue point.
    assert_eq!(rig.cues(), [memory(5000.0)]);
    assert_eq!(rig.status(A).cue_ms, 5000.0);
    assert_eq!(rig.position(A), 5000.0);

    // Never a second one on the same spot: pressed a little off it
    // (snapping onto it) just parks there.
    rig.at(5060.0);
    rig.run(DeckAction::ToggleMemoryCue { deck: A });
    assert_eq!(rig.cues().len(), 1);
    assert_eq!(rig.position(A), 5000.0);
    // Parked on it: delete.
    rig.run(DeckAction::ToggleMemoryCue { deck: A });
    assert!(rig.cues().is_empty());

    for ms in [4000.0, 12_000.0] {
        rig.at(ms);
        rig.run(DeckAction::ToggleMemoryCue { deck: A });
    }
    rig.at(8000.0);
    let call = |direction| DeckAction::CallMemory { deck: A, direction };
    rig.run(call(1));
    assert_eq!(
        (rig.position(A), rig.status(A).cue_ms),
        (12_000.0, 12_000.0)
    );
    rig.run(call(1)); // no further one
    assert_eq!(rig.position(A), 12_000.0);
    rig.run(call(-1));
    assert_eq!((rig.position(A), rig.status(A).cue_ms), (4000.0, 4000.0));
    // While playing: stop there.
    rig.run(DeckAction::Play { deck: A });
    rig.run(call(1));
    assert!(!rig.status(A).playing);
}

#[test]
fn stacked_memory_cues_are_repaired_on_load() {
    let mut rig = Rig::new();
    let mut t = track(1);
    t.cues = vec![memory(5000.0), memory(5000.4), memory(8000.0)];
    t.edited.cues = true;
    rig.load_track(A, t);
    assert_eq!(rig.cues(), [memory(5000.0), memory(8000.0)]);
    rig.wait(300);
    assert_eq!(rig.c.take_due_saves(rig.now).len(), 1);
}

#[test]
fn edits_are_saved_a_moment_later() {
    let mut rig = Rig::loaded();
    rig.at(5000.0);
    rig.run(DeckAction::SetHotCue { deck: A, slot: 0 });
    rig.wait(200);
    rig.run(DeckAction::SetHotCue { deck: A, slot: 1 });
    rig.wait(200);
    assert!(rig.c.take_due_saves(rig.now).is_empty());
    assert!(rig.c.needs_poll());
    rig.wait(100);
    let saves = rig.c.take_due_saves(rig.now);
    // One save with both cues; the parts not edited stay the library's.
    assert_eq!(saves.len(), 1);
    assert!(saves[0].to_library);
    assert_eq!(saves[0].edits.cues.as_ref().unwrap().len(), 2);
    assert!(saves[0].edits.beatgrid.is_none() && saves[0].edits.loops.is_none());

    // Flushed on request.
    rig.run(DeckAction::SetHotCue { deck: A, slot: 2 });
    rig.run(DeckAction::FlushEdits { deck: A });
    assert_eq!(rig.c.take_due_saves(rig.now).len(), 1);

    // Settled in the DJ library: no longer marked edited.
    rig.run(DeckAction::EditsSettled {
        locations: vec!["/m/1.wav".into()],
    });
    assert!(!rig.status(A).track.unwrap().track.edited.cues);
}

#[test]
fn revert_saves_then_reloads_where_the_deck_was() {
    let mut rig = Rig::loaded();
    rig.at(5000.0);
    rig.run(DeckAction::SetHotCue { deck: A, slot: 0 });
    rig.run(DeckAction::GridShift { deck: A, ms: 10.0 });
    let effect = rig.run(DeckAction::RevertEdits {
        deck: A,
        part: EditPart::Cues,
    });
    assert_eq!(effect, Effect::Revert { deck: A });
    let saves = rig.c.take_due_saves(rig.now);
    assert_eq!(saves.len(), 1);
    assert!(!saves[0].to_library);
    assert!(saves[0].edits.cues.is_none() && saves[0].edits.beatgrid.is_some());

    rig.at(7000.0);
    let reload = rig
        .c
        .begin_revert_reload(&rig.e, rig.now, A)
        .unwrap()
        .unwrap();
    rig.finish(A, track(reload.track_id));
    rig.c.finish_revert(&rig.e, rig.now, reload).unwrap();
    assert_eq!(rig.status(A).cue_ms, 2000.0);
    assert_eq!(rig.position(A), 7000.0);
}

#[test]
fn cues_changed_elsewhere_replace_the_unsaved_edit() {
    let mut rig = Rig::loaded();
    rig.run(DeckAction::SetHotCue { deck: A, slot: 0 });
    rig.e.take();
    let mut grid = grid_marker();
    grid.position_ms = 100.0;
    let found = rig
        .c
        .cues_from_outside(
            &rig.e,
            rig.now,
            1,
            vec![memory(3000.0)],
            Vec::new(),
            vec![grid],
        )
        .unwrap();
    assert!(found);
    assert_eq!(rig.cues(), [memory(3000.0)]);
    assert_eq!(rig.e.take(), ["beats 0 100"]);
    assert!(
        rig.c
            .take_due_saves(rig.now + Duration::from_secs(1))
            .is_empty()
    );
}

#[test]
fn loop_in_out_reloop_and_exit() {
    let mut rig = Rig::loaded();
    rig.at(4100.0);
    rig.run(DeckAction::LoopOut { deck: A }); // no IN yet
    assert!(rig.status(A).loop_range.is_none());
    rig.run(DeckAction::LoopIn { deck: A });
    assert_eq!(rig.status(A).loop_in_ms, Some(4000.0));
    rig.at(5900.0);
    rig.run(DeckAction::LoopOut { deck: A });
    let range = |start, end| Some(LoopRange { start, end });
    assert_eq!(rig.status(A).loop_range, range(4000.0, 6000.0));
    assert!(rig.status(A).looping);
    assert_eq!(rig.e.take(), ["loop 0 Some((4000.0, 6000.0))"]);

    // The shown position wraps at the loop's end, like the engine's.
    rig.at(5500.0);
    rig.run(DeckAction::Play { deck: A });
    rig.wait(1000);
    assert_eq!(rig.position(A), 4500.0);

    rig.run(DeckAction::ReloopExit { deck: A });
    assert!(!rig.status(A).looping);
    rig.e.take();
    rig.run(DeckAction::ReloopExit { deck: A });
    assert!(rig.status(A).looping);
    assert_eq!(rig.e.take()[0], "seek 0 4000");

    // Jumping out of a playing loop leaves it.
    rig.run(DeckAction::Seek {
        deck: A,
        position_ms: 9000.0,
    });
    assert!(!rig.status(A).looping);
    assert_eq!(rig.e.take(), ["loop 0 None", "seek 0 9000"]);
}

#[test]
fn auto_loops_resize_and_save() {
    let mut rig = Rig::loaded();
    rig.at(5400.0);
    // The nearest beat (5.5 s) is ahead of the playhead: use the one behind.
    rig.run(DeckAction::AutoLoop {
        deck: A,
        beats: 4.0,
    });
    let range = |start, end| Some(LoopRange { start, end });
    assert_eq!(rig.status(A).loop_range, range(5000.0, 7000.0));
    rig.run(DeckAction::ResizeLoop {
        deck: A,
        factor: 2.0,
    });
    assert_eq!(rig.status(A).loop_range, range(5000.0, 9000.0));
    assert_eq!(rig.status(A).loop_beats, 8.0);
    rig.run(DeckAction::ResizeLoop {
        deck: A,
        factor: 0.5,
    });
    assert_eq!(rig.status(A).loop_range, range(5000.0, 7000.0));

    // On a free pad (0 is taken by a hot cue), once only.
    rig.run(DeckAction::SetHotCue { deck: A, slot: 0 });
    rig.run(DeckAction::SaveLoop { deck: A });
    rig.run(DeckAction::SaveLoop { deck: A });
    let loops = rig.loops();
    assert_eq!(loops.len(), 1);
    assert_eq!((loops[0].slot, loops[0].name.as_str()), (Some(1), "Loop 2"));

    // The same size again leaves the loop.
    rig.run(DeckAction::AutoLoop {
        deck: A,
        beats: 4.0,
    });
    assert!(!rig.status(A).looping);

    rig.run(DeckAction::CallLoop {
        deck: A,
        start_ms: 5000.0,
        end_ms: 7000.0,
    });
    assert!(rig.status(A).looping);
    assert_eq!(rig.status(A).cue_ms, 5000.0);
    rig.run(DeckAction::DeleteLoop {
        deck: A,
        saved: loops[0].clone(),
    });
    assert!(rig.loops().is_empty());
}

#[test]
fn beatgrid_tools() {
    let mut rig = Rig::loaded();
    rig.at(5100.0);
    rig.run(DeckAction::GridDownbeatHere { deck: A });
    let status = rig.status(A);
    let grid = status.track.unwrap().track.beatgrid;
    assert_eq!(status.edit_rev, 1);
    assert_eq!(grid[0].position_ms, 100.0);
    assert_eq!(rig.e.take(), ["beats 0 100"]);
    rig.run(DeckAction::GridSetBpm {
        deck: A,
        bpm: 400.0,
    });
    assert_eq!(rig.status(A).edit_rev, 1);
    rig.run(DeckAction::GridSetBpm {
        deck: A,
        bpm: 100.0,
    });
    assert_eq!(rig.status(A).track.unwrap().track.bpm, Some(100.0));
}

#[test]
fn loading_into_the_master_hands_it_over_first() {
    let mut rig = Rig::loaded();
    rig.load_track(B, track(2));
    assert_eq!(rig.c.master(), Some(A));
    // B is neither synced nor playing: A stays master.
    rig.run(DeckAction::Load {
        deck: A,
        track_id: 3,
    });
    assert_eq!(rig.c.master(), Some(A));
    rig.c.fail_load(rig.now, A, String::new());
    rig.run(DeckAction::Play { deck: B });
    rig.e.take();
    rig.run(DeckAction::Load {
        deck: A,
        track_id: 3,
    });
    assert_eq!(rig.c.master(), Some(B));
    assert_eq!(rig.e.take(), ["master Some(1)"]);
}

#[test]
fn sync_picks_a_master_and_holds_the_tempo() {
    let mut rig = Rig::loaded();
    rig.load_track(B, track(2));
    // Syncing the master itself: the other deck leads.
    rig.run(DeckAction::SyncButton {
        deck: A,
        shift: false,
    });
    assert_eq!(rig.c.master(), Some(B));
    assert_eq!(rig.e.take(), ["master Some(1)", "mode Beat", "sync 0 true"]);
    // A follows: its fader does nothing. The master's does.
    rig.run(DeckAction::SetTempo {
        deck: A,
        tempo: 1.1,
    });
    assert!(rig.e.take().is_empty());
    rig.run(DeckAction::SetTempo {
        deck: B,
        tempo: 1.05,
    });
    assert_eq!(rig.e.take(), ["tempo 1 1.05"]);
    rig.run(DeckAction::SyncButton {
        deck: A,
        shift: false,
    });
    assert!(!rig.status(A).sync);

    // "Shift disables sync": a plain click only switches on.
    rig.c
        .set_settings(DeckSettings::from_values("cue", "bar", "shift", "1"));
    for shift in [false, false] {
        rig.run(DeckAction::SyncButton { deck: A, shift });
        assert!(rig.status(A).sync);
    }
    assert!(rig.e.take().contains(&"mode Bar".to_string()));
    rig.run(DeckAction::SyncButton {
        deck: A,
        shift: true,
    });
    assert!(!rig.status(A).sync);
}

#[test]
fn key_sync_follows_the_master() {
    let mut rig = Rig::loaded(); // A: Am, master
    let mut t = track(2);
    t.musical_key = Some("Bm".into());
    rig.load_track(B, t);
    rig.run(DeckAction::SetKeySync { deck: B, on: true });
    assert!(rig.status(B).keylock);
    assert_eq!(rig.status(B).key_shift, -2.0);
    // Master's tempo without keylock changes its pitch: +6 % is a semitone,
    // picked up on the next reading.
    rig.run(DeckAction::SetTempo {
        deck: A,
        tempo: 1.06,
    });
    rig.c.poll(&rig.e, rig.now).unwrap();
    assert_eq!(rig.status(B).key_shift, -1.0);
    // Keylock off switches key sync off, and the shift back.
    rig.run(DeckAction::SetKeylock { deck: B, on: false });
    let b = rig.status(B);
    assert!(!b.key_sync && !b.keylock);
    assert_eq!(b.key_shift, 0.0);
}

#[test]
fn nudge_is_pressed_and_released() {
    let mut rig = Rig::loaded();
    let nudge = |direction| DeckAction::Nudge { deck: A, direction };
    for d in [1, 1, 0] {
        rig.run(nudge(d));
    }
    assert_eq!(rig.e.take(), ["nudge 0 1", "nudge 0 0"]);
}

#[test]
fn scratching_follows_the_hand() {
    let mut rig = Rig::loaded();
    rig.run(DeckAction::ScratchMove {
        deck: A,
        position_ms: 9000.0,
    }); // no hand on it
    rig.run(DeckAction::ScratchStart { deck: A });
    rig.run(DeckAction::ScratchMove {
        deck: A,
        position_ms: -50.0,
    });
    assert_eq!(rig.position(A), 0.0);
    assert!(rig.c.needs_poll());
    rig.run(DeckAction::ScratchEnd { deck: A });
    assert_eq!(
        rig.e.take(),
        ["scratch 0", "scratch-move 0 0", "scratch-end 0"]
    );
}

#[test]
fn reconnect_puts_the_deck_back() {
    let mut rig = Rig::loaded();
    rig.at(5000.0);
    rig.run(DeckAction::SetTempo {
        deck: A,
        tempo: 1.04,
    });
    rig.run(DeckAction::SetEq {
        deck: A,
        band: 2,
        knob: -1.0,
    });
    rig.run(DeckAction::AutoLoop {
        deck: A,
        beats: 4.0,
    });
    rig.e.take();
    let Effect::Reconnect { master, decks } = rig.run(DeckAction::Reconnect) else {
        panic!("not a reconnect");
    };
    // Only the loaded deck.
    assert_eq!((master, decks.len()), (Some(A), 1));
    let keep = decks[0];
    rig.c.begin_load(&rig.e, A).unwrap();
    rig.finish(A, track(keep.track_id));
    rig.c.finish_reconnect(&rig.e, rig.now, keep).unwrap();
    rig.c.end_reconnect(&rig.e, rig.now, master).unwrap();
    let calls = rig.e.take();
    for want in [
        "seek 0 5000",
        "tempo 0 1.04",
        "eq 0 2 -1",
        "loop 0 Some((5000.0, 7000.0))",
        "master Some(0)",
    ] {
        assert!(calls.contains(&want.to_string()), "{want}: {calls:?}");
    }
}

#[test]
fn snapshots_carry_data_only_when_it_changed() {
    let mut rig = Rig::loaded();
    let first = rig.c.snapshot(rig.now);
    assert!(first.decks[A].track.is_some() && first.decks[A].wave.is_some());
    let second = rig.c.snapshot(rig.now);
    assert!(second.decks[A].track.is_none() && second.decks[A].wave.is_none());
    assert!(second.seq > first.seq);
    rig.run(DeckAction::SetHotCue { deck: A, slot: 0 });
    let third = rig.c.snapshot(rig.now);
    assert!(third.decks[A].track.is_some() && third.decks[A].wave.is_none());
}

#[test]
fn actions_read_as_the_window_sends_them() {
    let read = |json: &str| serde_json::from_str::<DeckAction>(json).unwrap();
    assert_eq!(
        read(r#"{"type":"cue_down","deck":1}"#),
        DeckAction::CueDown { deck: 1 }
    );
    assert_eq!(
        read(r#"{"type":"set_master","deck":null}"#),
        DeckAction::SetMaster { deck: None }
    );
    assert_eq!(read(r#"{"type":"reset_eq"}"#), DeckAction::ResetEq);
    assert_eq!(
        read(r#"{"type":"revert_edits","deck":0,"part":"beatgrid"}"#),
        DeckAction::RevertEdits {
            deck: 0,
            part: EditPart::Beatgrid
        }
    );
    let mut rig = Rig::new();
    assert!(
        rig.c
            .apply(&rig.e, rig.now, DeckAction::Play { deck: 9 })
            .is_err()
    );
}

#[test]
fn the_mixer_is_kept_and_given_to_a_new_engine() {
    let mut rig = Rig::loaded();
    rig.run(DeckAction::SetCrossfader { position: -2.0 });
    rig.run(DeckAction::SetPfl { deck: B, on: true });
    rig.run(DeckAction::SetCueMix { mix: 0.5 });
    rig.run(DeckAction::SetHeadphoneVolume { volume: 0.25 });
    let s = rig.c.full_snapshot(rig.now);
    assert_eq!(
        (s.crossfader, s.cue_mix, s.headphone_volume),
        (-1.0, 0.5, 0.25)
    );
    assert!(!s.decks[A].pfl && s.decks[B].pfl);

    // The engine starts again (new audio output): loading tells it all.
    rig.run(DeckAction::Load {
        deck: A,
        track_id: 1,
    });
    rig.e.take();
    let audio = TrackAudio {
        sample_rate: 1000,
        samples: vec![0; 2000],
        detail: vec![0; 150],
        bands: Default::default(),
    };
    rig.c
        .finish_load(&rig.e, rig.now, A, track(1), Arc::new(audio))
        .unwrap();
    let calls = rig.e.take();
    for expected in ["crossfader -1", "pfl 1 true", "cue-mix 0.5", "phones 0.25"] {
        assert!(calls.iter().any(|c| c == expected), "{expected}: {calls:?}");
    }
}

#[test]
fn an_externally_driven_deck_is_read_and_survives_a_reload() {
    let mut rig = Rig::loaded();
    rig.c.set_external(&rig.e, rig.now, A, true).unwrap();
    rig.c.external_move(&rig.e, rig.now, A, -1.0, None).unwrap();
    assert!(rig.c.needs_poll());
    rig.wait(200);
    rig.e.state.borrow_mut()[A] = Some(DeckState {
        loaded: true,
        playing: true,
        position_ms: 100.0,
        duration_ms: 60_000.0,
        tempo: 1.0,
        speed: -1.0,
        beat: None,
        rms: 0.0,
        peak: 0.0,
    });
    rig.c.poll(&rig.e, rig.now).unwrap();
    assert_eq!(rig.status(A).speed, -1.0);
    // Backwards stops at the start.
    rig.wait(500);
    assert_eq!(rig.position(A), 0.0);

    rig.e.take();
    rig.run(DeckAction::Load {
        deck: A,
        track_id: 1,
    });
    let audio = TrackAudio {
        sample_rate: 1000,
        samples: vec![0; 2000],
        detail: vec![0; 150],
        bands: Default::default(),
    };
    rig.c
        .finish_load(&rig.e, rig.now, A, track(1), Arc::new(audio))
        .unwrap();
    assert!(rig.e.take().iter().any(|c| c == "external 0 true"));
}

#[test]
fn a_controller_load_never_replaces_a_playing_deck() {
    let mut rig = Rig::loaded();
    rig.run(DeckAction::Play { deck: A });
    let before = rig.status(A).version;
    let effect = rig.run(DeckAction::LoadIdle {
        deck: A,
        track_id: 9,
    });
    assert_eq!(effect, Effect::Done);
    assert_eq!(rig.status(A).version, before);
    assert!(!rig.status(A).loading);

    // Stopped: it loads.
    rig.run(DeckAction::Pause { deck: A });
    let effect = rig.run(DeckAction::LoadIdle {
        deck: A,
        track_id: 9,
    });
    assert_eq!(
        effect,
        Effect::Load {
            deck: A,
            track_id: 9
        }
    );
    // A second one while that is decoding is refused too.
    let again = rig.run(DeckAction::LoadIdle {
        deck: A,
        track_id: 10,
    });
    assert_eq!(again, Effect::Done);
    // Play pressed meanwhile: the old track keeps playing.
    rig.run(DeckAction::Play { deck: A });
    rig.e.take();
    rig.finish(A, track(9));
    assert_eq!(rig.status(A).version, before);
    assert!(!rig.status(A).loading);
    assert!(!rig.e.take().iter().any(|c| c.starts_with("load")));
}

#[test]
fn beat_jumps_move_by_the_grid() {
    let mut rig = Rig::loaded();
    rig.run(DeckAction::Seek {
        deck: A,
        position_ms: 10_000.0,
    });
    rig.run(DeckAction::BeatJump {
        deck: A,
        beats: 4.0,
    });
    assert_eq!(rig.position(A), 12_000.0);
    rig.run(DeckAction::BeatJump {
        deck: A,
        beats: -8.0,
    });
    assert_eq!(rig.position(A), 8_000.0);
    // Never before the start.
    rig.run(DeckAction::BeatJump {
        deck: A,
        beats: -64.0,
    });
    assert_eq!(rig.position(A), 0.0);
}

#[test]
fn the_surface_shows_hot_cues_and_stops_the_meters() {
    let mut rig = Rig::loaded();
    rig.run(DeckAction::SetHotCue { deck: A, slot: 2 });
    let s = rig.c.surface(rig.now);
    assert!(s.decks[A].loaded);
    assert!(s.decks[A].hot_cues[2].is_some());
    assert!(s.decks[A].hot_cues[0].is_none());
    assert_eq!(s.decks[A].level, Level::default());
    assert!(!s.decks[B].loaded);
}
