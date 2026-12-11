//! Controls to deck actions, and the decks' state back to the controls.
//!
//! The control names are Mixxx's (see the vendored
//! `KRATE-INTEGRATION.md`). Call [`Adapter::poll`] for what the controller
//! did, carry that out, then [`Adapter::feedback`] with the new state.

use std::sync::Arc;
use std::time::{Duration, Instant};

use krate_core::audio::engine::DECKS;
use krate_core::deck::{DeckAction, DeckSurface, HOT_CUES, Surface};
use opendj_control::{Behavior, ConfigKey, ControlHandle, ControlRegistry};

use crate::command::{Browse, Command};
use crate::mirror::{Button, Mirror, take_steps};

/// Auto loop pads, in beats (`beatloop_N_toggle`).
pub(crate) const LOOP_PADS: [f64; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];
/// Beat jump pads, in beats (`beatjump_N_forward`).
const JUMP_PADS: [f64; 7] = [0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];
/// A jog wheel bends the pitch until it has been still this long.
const JOG_HOLD: Duration = Duration::from_millis(120);
/// `rate_perm_up` and `_up_small` (Mixxx's steps).
const PERM_STEP: f64 = 0.005;
const PERM_STEP_SMALL: f64 = 0.0005;
/// Rows a `ScrollVertical` step moves.
const SCROLL_ROWS: i32 = 10;
/// The channel meters' bottom, in dB below full scale.
const METER_FLOOR_DB: f64 = 40.0;

/// What a button of a deck does.
#[derive(Debug, Clone, Copy)]
enum Press {
    Cue,
    CueGotoPlay,
    CueGotoStop,
    HotCue(u8, Pad),
    LoopIn,
    LoopOut,
    Reloop,
    LoopResize(f64),
    /// Beats; None = `beatloop_size`.
    LoopToggle(Option<f64>),
    LoopActivate(f64),
    /// Beats and direction; None = `beatjump_size`.
    Jump(Option<f64>, f64),
    BeatSync,
    KeySync,
    KeyStep(f64),
    KeyReset,
    /// Held pitch bend.
    Bend(i8),
    /// Permanent tempo step.
    Tempo(f64),
}

#[derive(Debug, Clone, Copy)]
enum Pad {
    Activate,
    Set,
    Clear,
    Goto,
    GotoPlay,
    GotoStop,
}

struct Scratch {
    position_ms: f64,
    at: Instant,
    version: u64,
}

struct HotCueLights {
    enabled: ControlHandle,
    status: ControlHandle,
    color: ControlHandle,
}

struct Deck {
    play: Mirror,
    volume: Mirror,
    gain: Mirror,
    rate: Mirror,
    range: Mirror,
    rate_dir: ControlHandle,
    position: Mirror,
    pfl: Mirror,
    keylock: Mirror,
    quantize: Mirror,
    sync: Mirror,
    leader: Mirror,
    looping: Mirror,
    loop_size: Mirror,
    jump_size: ControlHandle,
    /// Low, mid, high (`parameter1..3`).
    eq: [Mirror; 3],
    kill: [Mirror; 3],
    /// The knob a kill will give back.
    killed: [Option<f64>; 3],
    buttons: Vec<(Button, Press)>,
    jog: ControlHandle,
    beatjump: ControlHandle,
    scratch_on: ControlHandle,
    scratch_speed: ControlHandle,
    load: ControlHandle,
    load_play: ControlHandle,
    duration: ControlHandle,
    loaded: ControlHandle,
    play_indicator: ControlHandle,
    cue_indicator: ControlHandle,
    bpm: ControlHandle,
    file_bpm: ControlHandle,
    hot_cues: Vec<HotCueLights>,
    loop_lights: Vec<(f64, ControlHandle)>,
    vu: ControlHandle,
    peak: ControlHandle,

    scratch: Option<Scratch>,
    jog_until: Option<Instant>,
    jog_direction: i8,
    /// Held `rate_temp` buttons.
    bend: i8,
    nudging: i8,
}

/// A library control and the command its steps or presses make.
struct LibraryControl {
    handle: ControlHandle,
    make: LibraryInput,
}

#[derive(Debug, Clone, Copy)]
enum LibraryInput {
    /// Encoder steps or counted presses, times this.
    Move(i32),
    Playlist(i32),
    Focus(i32),
    Switch,
    Enter,
    Back,
    Toggle,
    Load(Option<usize>),
}

pub struct Adapter {
    decks: [Deck; DECKS],
    crossfader: Mirror,
    cue_mix: Mirror,
    headphones: Mirror,
    master_vu: ControlHandle,
    master_peak: ControlHandle,
    library: Vec<LibraryControl>,
    /// Bands of the chosen mixer's EQ (3 or 4).
    eq_bands: usize,
}

/// The engine bands a controller's low, mid and high knobs move, as
/// OpenCrate counts them (0 = top). A four-band mixer's two mids both follow
/// the mid knob.
fn bands(knob: usize, eq_bands: usize) -> &'static [usize] {
    match (knob, eq_bands >= 4) {
        (0, false) => &[2],
        (1, false) => &[1],
        (0, true) => &[3],
        (1, true) => &[1, 2],
        _ => &[0],
    }
}

fn group(deck: usize) -> String {
    format!("[Channel{}]", deck + 1)
}

impl Deck {
    fn new(reg: &ControlRegistry, deck: usize) -> Deck {
        let g = &group(deck);
        let eq_group = format!("[EqualizerRack1_{g}_Effect1]");
        let linear = |key: &str, default: f64, min: f64, max: f64| {
            reg.create(g, key, default, min, max, Behavior::Linear)
        };
        let knob =
            |g: &str, key: &str| reg.create(g, key, 1.0, 0.0, 4.0, Behavior::CenteredOnDefault);
        let toggle = |key: &str| Mirror::new(reg.toggle(g, key));
        let number = |key: &str| reg.indicator(g, key, f64::MAX);
        let free = |key: &str, default: f64| {
            reg.create(g, key, default, f64::MIN, f64::MAX, Behavior::Free)
        };

        let mut buttons: Vec<(Button, Press)> = Vec::new();
        let mut button = |key: &str, press: Press| {
            buttons.push((Button::new(reg.push(g, key)), press));
        };
        button("cue_default", Press::Cue);
        button("cue_gotoandplay", Press::CueGotoPlay);
        button("cue_gotoandstop", Press::CueGotoStop);
        for slot in 0..HOT_CUES as u8 {
            for (suffix, pad) in [
                ("activate", Pad::Activate),
                ("set", Pad::Set),
                ("clear", Pad::Clear),
                ("goto", Pad::Goto),
                ("gotoandplay", Pad::GotoPlay),
                ("gotoandstop", Pad::GotoStop),
            ] {
                button(
                    &format!("hotcue_{}_{suffix}", slot + 1),
                    Press::HotCue(slot, pad),
                );
            }
        }
        button("loop_in", Press::LoopIn);
        button("loop_out", Press::LoopOut);
        button("reloop_toggle", Press::Reloop);
        button("loop_halve", Press::LoopResize(0.5));
        button("loop_double", Press::LoopResize(2.0));
        button("beatloop_activate", Press::LoopToggle(None));
        for beats in LOOP_PADS {
            button(
                &format!("beatloop_{beats}_toggle"),
                Press::LoopToggle(Some(beats)),
            );
            button(
                &format!("beatloop_{beats}_activate"),
                Press::LoopActivate(beats),
            );
        }
        button("beatjump_forward", Press::Jump(None, 1.0));
        button("beatjump_backward", Press::Jump(None, -1.0));
        for beats in JUMP_PADS {
            button(
                &format!("beatjump_{beats}_forward"),
                Press::Jump(Some(beats), 1.0),
            );
            button(
                &format!("beatjump_{beats}_backward"),
                Press::Jump(Some(beats), -1.0),
            );
        }
        button("beatsync", Press::BeatSync);
        button("sync_key", Press::KeySync);
        button("pitch_up", Press::KeyStep(1.0));
        button("pitch_down", Press::KeyStep(-1.0));
        button("reset_key", Press::KeyReset);
        button("rate_temp_up", Press::Bend(1));
        button("rate_temp_up_small", Press::Bend(1));
        button("rate_temp_down", Press::Bend(-1));
        button("rate_temp_down_small", Press::Bend(-1));
        button("rate_perm_up", Press::Tempo(PERM_STEP));
        button("rate_perm_up_small", Press::Tempo(PERM_STEP_SMALL));
        button("rate_perm_down", Press::Tempo(-PERM_STEP));
        button("rate_perm_down_small", Press::Tempo(-PERM_STEP_SMALL));

        for (alias, target) in [
            ("vu_meter", "VuMeter"),
            ("VuMeterL", "VuMeter"),
            ("VuMeterR", "VuMeter"),
            ("peak_indicator", "PeakIndicator"),
            ("reloop_exit", "reloop_toggle"),
            ("pitch_adjust", "pitch"),
            ("cue_cdj", "cue_default"),
            ("sync_master", "sync_leader"),
        ] {
            reg.insert_alias(ConfigKey::new(g, alias), ConfigKey::new(g, target));
        }

        Deck {
            play: toggle("play"),
            volume: Mirror::new(linear("volume", 1.0, 0.0, 1.0)),
            gain: Mirror::new(knob(g, "pregain")),
            rate: Mirror::new(linear("rate", 0.0, -1.0, 1.0)),
            range: Mirror::new(linear("rateRange", 0.08, 0.01, 1.0)),
            rate_dir: reg.create(g, "rate_dir", 1.0, -1.0, 1.0, Behavior::Free),
            position: Mirror::new(linear("playposition", 0.0, 0.0, 1.0)),
            pfl: toggle("pfl"),
            keylock: toggle("keylock"),
            quantize: toggle("quantize"),
            sync: toggle("sync_enabled"),
            leader: toggle("sync_leader"),
            looping: toggle("loop_enabled"),
            loop_size: Mirror::new(free("beatloop_size", 4.0)),
            jump_size: free("beatjump_size", 4.0),
            eq: [1, 2, 3].map(|n| Mirror::new(knob(&eq_group, &format!("parameter{n}")))),
            kill: [1, 2, 3]
                .map(|n| Mirror::new(reg.toggle(&eq_group, &format!("button_parameter{n}")))),
            killed: [None; 3],
            buttons,
            jog: reg.free(g, "jog"),
            beatjump: reg.free(g, "beatjump"),
            scratch_on: reg.toggle(g, "scratch2_enable"),
            scratch_speed: reg.free(g, "scratch2"),
            load: reg.free(g, "LoadSelectedTrack"),
            load_play: reg.free(g, "LoadSelectedTrackAndPlay"),
            duration: number("duration"),
            loaded: reg.indicator(g, "track_loaded", 1.0),
            play_indicator: reg.indicator(g, "play_indicator", 1.0),
            cue_indicator: reg.indicator(g, "cue_indicator", 1.0),
            bpm: number("bpm"),
            file_bpm: number("file_bpm"),
            hot_cues: (1..=HOT_CUES)
                .map(|n| HotCueLights {
                    enabled: reg.indicator(g, &format!("hotcue_{n}_enabled"), 1.0),
                    status: reg.indicator(g, &format!("hotcue_{n}_status"), 2.0),
                    color: free(&format!("hotcue_{n}_color"), -1.0),
                })
                .collect(),
            loop_lights: LOOP_PADS
                .iter()
                .map(|&beats| {
                    let key = format!("beatloop_{beats}_enabled");
                    (beats, reg.indicator(g, &key, 1.0))
                })
                .collect(),
            vu: reg.indicator(g, "VuMeter", 1.0),
            peak: reg.indicator(g, "PeakIndicator", 1.0),
            scratch: None,
            jog_until: None,
            jog_direction: 0,
            bend: 0,
            nudging: 0,
        }
    }

    fn poll(
        &mut self,
        deck: usize,
        s: &DeckSurface,
        eq_bands: usize,
        now: Instant,
        out: &mut Vec<Command>,
    ) {
        use DeckAction as A;
        let mut push = |a: DeckAction| out.push(Command::Deck(a));

        if let Some(v) = self.play.changed() {
            let on = v > 0.0;
            if s.previewing {
                // PLAY while CUE is held: carry on after letting go.
                push(A::TogglePlay { deck });
            } else if on != s.playing {
                push(if on {
                    A::Play { deck }
                } else {
                    A::Pause { deck }
                });
            }
        }
        if let Some(v) = self.volume.changed() {
            push(A::SetVolume {
                deck,
                volume: v as f32,
            });
        }
        if self.gain.changed().is_some() {
            push(A::SetGain {
                deck,
                knob: self.gain.handle.get_parameter() * 2.0 - 1.0,
            });
        }
        for knob in 0..3 {
            if self.eq[knob].changed().is_some() {
                let value = self.eq[knob].handle.get_parameter() * 2.0 - 1.0;
                // A killed band stays killed; the knob is kept for later.
                if self.killed[knob].is_some() {
                    self.killed[knob] = Some(value);
                } else {
                    for &band in bands(knob, eq_bands) {
                        push(A::SetEq {
                            deck,
                            band,
                            knob: value,
                        });
                    }
                }
            }
            if let Some(v) = self.kill[knob].changed() {
                let first = bands(knob, eq_bands)[0];
                let target = if v > 0.0 {
                    self.killed[knob].get_or_insert(s.eq[first]);
                    -1.0
                } else if let Some(before) = self.killed[knob].take() {
                    before
                } else {
                    continue;
                };
                for &band in bands(knob, eq_bands) {
                    push(A::SetEq {
                        deck,
                        band,
                        knob: target,
                    });
                }
            }
        }

        let mut range = f64::from(s.tempo_range) / 100.0;
        if let Some(v) = self.range.changed() {
            let percent = (v * 100.0).round().max(1.0);
            range = percent / 100.0;
            push(A::SetTempoRange {
                deck,
                range: percent as u32,
            });
        }
        if let Some(v) = self.rate.changed() {
            let direction = if self.rate_dir.get() < 0.0 { -1.0 } else { 1.0 };
            push(A::SetTempo {
                deck,
                tempo: 1.0 + v * range * direction,
            });
        }
        if let Some(v) = self.position.changed()
            && s.loaded
        {
            push(A::Seek {
                deck,
                position_ms: v * s.duration_ms,
            });
        }
        if let Some(v) = self.pfl.changed() {
            push(A::SetPfl { deck, on: v > 0.0 });
        }
        if let Some(v) = self.keylock.changed() {
            push(A::SetKeylock { deck, on: v > 0.0 });
        }
        if let Some(v) = self.quantize.changed() {
            push(A::SetQuantize { on: v > 0.0 });
        }
        if let Some(v) = self.sync.changed() {
            push(A::SetSync { deck, on: v > 0.0 });
        }
        // Switching the leader off does nothing: another deck takes over.
        if let Some(v) = self.leader.changed()
            && v > 0.0
        {
            push(A::SetMaster { deck: Some(deck) });
        }
        if let Some(v) = self.looping.changed()
            && (v > 0.0) != s.looping
        {
            push(A::ReloopExit { deck });
        }
        self.loop_size.changed();

        // Collected first: `press` needs `self` while we walk the buttons.
        let mut presses = Vec::new();
        for (button, press) in &mut self.buttons {
            for &down in button.events() {
                presses.push((*press, down));
            }
        }
        for (press, down) in presses {
            self.press(deck, s, press, down, out);
        }

        let jump = take_steps(&self.beatjump);
        if jump != 0 {
            out.push(Command::Deck(A::BeatJump {
                deck,
                beats: f64::from(jump),
            }));
        }
        if take_steps(&self.load) > 0 {
            out.push(Command::Load {
                deck: Some(deck),
                play: false,
            });
        }
        if take_steps(&self.load_play) > 0 {
            out.push(Command::Load {
                deck: Some(deck),
                play: true,
            });
        }
        self.scratch(deck, s, now, out);
        self.jog(deck, now, out);
    }

    fn press(
        &mut self,
        deck: usize,
        s: &DeckSurface,
        press: Press,
        down: bool,
        out: &mut Vec<Command>,
    ) {
        use DeckAction as A;
        let mut push = |a: DeckAction| out.push(Command::Deck(a));
        match press {
            Press::Cue if down => push(A::CueDown { deck }),
            Press::Cue => push(A::CueUp { deck }),
            Press::Bend(direction) => self.bend = if down { direction } else { 0 },
            _ if !down => {}
            Press::CueGotoPlay => {
                push(A::Seek {
                    deck,
                    position_ms: s.cue_ms,
                });
                push(A::Play { deck });
            }
            Press::CueGotoStop => {
                push(A::Pause { deck });
                push(A::Seek {
                    deck,
                    position_ms: s.cue_ms,
                });
            }
            Press::HotCue(slot, pad) => {
                let cue = s.hot_cues[usize::from(slot)].as_ref();
                match (pad, cue) {
                    (Pad::Activate, _) => push(A::HotCuePad { deck, slot }),
                    (Pad::Set, _) => push(A::SetHotCue { deck, slot }),
                    (Pad::Clear, Some(cue)) => push(A::DeleteCue {
                        deck,
                        cue: cue.clone(),
                    }),
                    (Pad::Goto, Some(cue)) => push(A::Seek {
                        deck,
                        position_ms: cue.position_ms,
                    }),
                    (Pad::GotoPlay, Some(cue)) => push(A::HotCue {
                        deck,
                        position_ms: cue.position_ms,
                    }),
                    (Pad::GotoStop, Some(cue)) => {
                        push(A::Pause { deck });
                        push(A::Seek {
                            deck,
                            position_ms: cue.position_ms,
                        });
                    }
                    (_, None) => {}
                }
            }
            Press::LoopIn => push(A::LoopIn { deck }),
            Press::LoopOut => push(A::LoopOut { deck }),
            Press::Reloop => push(A::ReloopExit { deck }),
            Press::LoopResize(factor) => push(A::ResizeLoop { deck, factor }),
            Press::LoopToggle(beats) => {
                let beats = beats.unwrap_or_else(|| self.loop_size.handle.get());
                if beats > 0.0 {
                    push(A::AutoLoop { deck, beats });
                }
            }
            Press::LoopActivate(beats) => {
                // `AutoLoop` again with the same size would leave the loop.
                if !(s.looping && s.loop_beats == beats) {
                    push(A::AutoLoop { deck, beats });
                }
            }
            Press::Jump(beats, direction) => {
                let beats = beats.unwrap_or_else(|| self.jump_size.get());
                push(A::BeatJump {
                    deck,
                    beats: beats * direction,
                });
            }
            Press::BeatSync => push(A::SyncButton { deck, shift: false }),
            Press::KeySync => push(A::SetKeySync {
                deck,
                on: !s.key_sync,
            }),
            Press::KeyStep(step) => push(A::SetKeyShift {
                deck,
                semitones: (s.key_shift + step).clamp(-12.0, 12.0),
            }),
            Press::KeyReset => push(A::SetKeyShift {
                deck,
                semitones: 0.0,
            }),
            Press::Tempo(step) => push(A::SetTempo {
                deck,
                tempo: s.tempo + step,
            }),
        }
    }

    /// `scratch2_enable` on: the deck moves at `scratch2` times normal speed.
    fn scratch(&mut self, deck: usize, s: &DeckSurface, now: Instant, out: &mut Vec<Command>) {
        let on = self.scratch_on.get_bool() && s.loaded;
        if self
            .scratch
            .as_ref()
            .is_some_and(|c| !on || c.version != s.version)
        {
            self.scratch = None;
            out.push(Command::Deck(DeckAction::ScratchEnd { deck }));
        }
        if !on {
            return;
        }
        match &mut self.scratch {
            None => {
                self.scratch = Some(Scratch {
                    position_ms: s.position_ms,
                    at: now,
                    version: s.version,
                });
                out.push(Command::Deck(DeckAction::ScratchStart { deck }));
            }
            Some(c) => {
                let elapsed = now.saturating_duration_since(c.at).as_secs_f64() * 1000.0;
                c.at = now;
                let moved = self.scratch_speed.get() * elapsed;
                if moved != 0.0 && moved.is_finite() {
                    c.position_ms = (c.position_ms + moved).min(s.duration_ms).max(0.0);
                    out.push(Command::Deck(DeckAction::ScratchMove {
                        deck,
                        position_ms: c.position_ms,
                    }));
                }
            }
        }
    }

    /// The jog wheel (when not scratching) and the bend buttons nudge.
    fn jog(&mut self, deck: usize, now: Instant, out: &mut Vec<Command>) {
        let steps = self.jog.get();
        if steps != 0.0 {
            self.jog.set(self.jog.get() - steps);
            if self.scratch.is_none() {
                self.jog_direction = if steps > 0.0 { 1 } else { -1 };
                self.jog_until = Some(now + JOG_HOLD);
            }
        }
        if self.jog_until.is_some_and(|until| now >= until) {
            self.jog_until = None;
        }
        let wanted = match (self.bend, self.jog_until) {
            (0, Some(_)) => self.jog_direction,
            (bend, _) => bend,
        };
        if wanted != self.nudging {
            self.nudging = wanted;
            out.push(Command::Deck(DeckAction::Nudge {
                deck,
                direction: wanted,
            }));
        }
    }

    fn release(&mut self, deck: usize, out: &mut Vec<Command>) {
        for (button, press) in &mut self.buttons {
            if button.release() && matches!(press, Press::Cue) {
                out.push(Command::Deck(DeckAction::CueUp { deck }));
            }
        }
        if self.scratch.take().is_some() {
            out.push(Command::Deck(DeckAction::ScratchEnd { deck }));
        }
        self.bend = 0;
        self.jog_until = None;
        if std::mem::take(&mut self.nudging) != 0 {
            out.push(Command::Deck(DeckAction::Nudge { deck, direction: 0 }));
        }
    }

    fn show(&mut self, s: &Surface, deck: usize, eq_bands: usize) {
        let d = &s.decks[deck];
        self.play.show_bool(d.playing);
        self.volume.show(f64::from(d.volume));
        let gain = self.gain.value_at((d.gain + 1.0) / 2.0);
        self.gain.show(gain);
        for knob in 0..3 {
            let app = d.eq[bands(knob, eq_bands)[0]];
            // Turned up on screen: the kill is over.
            if self.killed[knob].is_some() && app > -0.999 {
                self.killed[knob] = None;
            }
            self.kill[knob].show_bool(self.killed[knob].is_some());
            if self.killed[knob].is_none() {
                let value = self.eq[knob].value_at((app + 1.0) / 2.0);
                self.eq[knob].show(value);
            }
        }
        let range = f64::from(d.tempo_range) / 100.0;
        self.range.show(range);
        let direction = if self.rate_dir.get() < 0.0 { -1.0 } else { 1.0 };
        if range > 0.0 {
            let rate = (d.tempo - 1.0) / (range * direction);
            self.rate.show(rate.clamp(-1.0, 1.0));
        }
        let position = if d.duration_ms > 0.0 {
            (d.position_ms / d.duration_ms).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.position.show(position);
        self.pfl.show_bool(d.pfl);
        self.keylock.show_bool(d.keylock);
        self.quantize.show_bool(s.quantize);
        self.sync.show_bool(d.sync);
        self.leader.show_bool(s.master == Some(deck));
        self.looping.show_bool(d.looping);
        self.loop_size.show(d.loop_beats);

        self.duration.set(d.duration_ms / 1000.0);
        self.loaded.set_bool(d.loaded);
        self.play_indicator.set_bool(d.playing);
        let at_cue = !d.playing && (d.position_ms - d.cue_ms).abs() < 10.0;
        self.cue_indicator
            .set_bool(d.loaded && (d.previewing || at_cue));
        let bpm = d.bpm.unwrap_or(0.0).max(0.0);
        self.file_bpm.set(bpm);
        self.bpm.set(bpm * d.tempo);
        for (lights, cue) in self.hot_cues.iter().zip(&d.hot_cues) {
            lights.enabled.set_bool(cue.is_some());
            lights.status.set_bool(cue.is_some());
            lights.color.set(match cue.as_ref().and_then(|c| c.color) {
                Some(c) => f64::from(u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)),
                None => -1.0,
            });
        }
        for (beats, light) in &self.loop_lights {
            light.set_bool(d.looping && d.loop_beats == *beats);
        }
        self.vu.set(meter(d.level.rms));
        self.peak.set_bool(d.level.peak >= 1.0);
    }
}

/// A channel meter's 0..1 from a linear level.
fn meter(rms: f32) -> f64 {
    if rms <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * f64::from(rms).log10();
    ((db + METER_FLOOR_DB) / METER_FLOOR_DB).clamp(0.0, 1.0)
}

fn library_controls(reg: &ControlRegistry) -> Vec<LibraryControl> {
    use LibraryInput as I;
    let mut out = Vec::new();
    // Older mappings use [Playlist], newer ones [Library].
    for g in ["[Library]", "[Playlist]"] {
        for (key, make) in [
            ("MoveVertical", I::Move(1)),
            ("SelectTrackKnob", I::Move(1)),
            ("ScrollVertical", I::Move(SCROLL_ROWS)),
            ("MoveUp", I::Move(-1)),
            ("MoveDown", I::Move(1)),
            ("SelectNextTrack", I::Move(1)),
            ("SelectPrevTrack", I::Move(-1)),
            ("SelectPlaylist", I::Playlist(1)),
            ("SelectNextPlaylist", I::Playlist(1)),
            ("SelectPrevPlaylist", I::Playlist(-1)),
            ("MoveFocus", I::Switch),
            ("MoveFocusForward", I::Switch),
            ("MoveFocusBackward", I::Switch),
            ("MoveHorizontal", I::Focus(1)),
            ("MoveLeft", I::Focus(-1)),
            ("MoveRight", I::Focus(1)),
            ("GoToItem", I::Enter),
            ("ToggleSelectedSidebarItem", I::Toggle),
            ("LoadSelectedIntoFirstStopped", I::Load(None)),
        ] {
            out.push(LibraryControl {
                handle: reg.free(g, key),
                make,
            });
        }
    }
    // openDJ mappings' [Browse], resolved to the library's group.
    for (key, make) in [
        ("move", I::Move(1)),
        ("step", I::Move(1)),
        ("move_up", I::Move(-1)),
        ("move_down", I::Move(1)),
        ("step_next", I::Move(1)),
        ("step_prev", I::Move(-1)),
        ("column", I::Focus(1)),
        ("column_next", I::Focus(1)),
        ("column_prev", I::Focus(-1)),
        ("enter", I::Enter),
        ("back", I::Back),
        ("load", I::Load(None)),
        ("load_deck1", I::Load(Some(0))),
        ("load_deck2", I::Load(Some(1))),
        ("load_deck3", I::Load(Some(2))),
        ("load_deck4", I::Load(Some(3))),
    ] {
        out.push(LibraryControl {
            handle: reg.free("[BrowseLibrary]", key),
            make,
        });
    }
    out
}

impl Adapter {
    /// Create every control the app supports, showing the decks as they are.
    /// Do this before any controller starts.
    pub fn new(reg: &Arc<ControlRegistry>, surface: &Surface) -> Adapter {
        let master = |key: &str, default: f64, min: f64, max: f64| {
            Mirror::new(reg.create("[Master]", key, default, min, max, Behavior::Linear))
        };
        for (alias, target) in [
            ("vu_meter", "VuMeter"),
            ("VuMeterL", "VuMeter"),
            ("VuMeterR", "VuMeter"),
            ("peak_indicator", "PeakIndicator"),
        ] {
            reg.insert_alias(
                ConfigKey::new("[Master]", alias),
                ConfigKey::new("[Master]", target),
            );
        }
        reg.indicator("[App]", "num_decks", 4.0).set(DECKS as f64);
        reg.indicator("[App]", "num_samplers", 64.0);
        let mut adapter = Adapter {
            decks: std::array::from_fn(|deck| Deck::new(reg, deck)),
            crossfader: master("crossfader", 0.0, -1.0, 1.0),
            cue_mix: master("headMix", -1.0, -1.0, 1.0),
            headphones: master("headGain", 1.0, 0.0, 1.0),
            master_vu: reg.indicator("[Master]", "VuMeter", 1.0),
            master_peak: reg.indicator("[Master]", "PeakIndicator", 1.0),
            library: library_controls(reg),
            eq_bands: 3,
        };
        adapter.feedback(surface);
        adapter
    }

    /// The chosen mixer model's number of EQ bands.
    pub fn set_eq_bands(&mut self, bands: usize) {
        self.eq_bands = bands;
    }

    /// What the controllers asked for since the last call. `surface` is the
    /// decks' state now; carry the commands out in order.
    pub fn poll(&mut self, surface: &Surface, now: Instant) -> Vec<Command> {
        let mut out = Vec::new();
        for (i, deck) in self.decks.iter_mut().enumerate() {
            deck.poll(i, &surface.decks[i], self.eq_bands, now, &mut out);
        }
        use DeckAction as A;
        if let Some(v) = self.crossfader.changed() {
            out.push(Command::Deck(A::SetCrossfader { position: v as f32 }));
        }
        if let Some(v) = self.cue_mix.changed() {
            out.push(Command::Deck(A::SetCueMix {
                mix: ((v + 1.0) / 2.0) as f32,
            }));
        }
        if let Some(v) = self.headphones.changed() {
            out.push(Command::Deck(A::SetHeadphoneVolume { volume: v as f32 }));
        }

        let (mut moved, mut playlists, mut focus) = (0, 0, 0);
        let mut other = Vec::new();
        for control in &self.library {
            let n = take_steps(&control.handle);
            if n == 0 {
                continue;
            }
            match control.make {
                LibraryInput::Move(k) => moved += n * k,
                LibraryInput::Playlist(k) => playlists += n * k,
                LibraryInput::Focus(k) => focus += n * k,
                LibraryInput::Switch => other.push(Command::Browse(Browse::Switch)),
                LibraryInput::Enter => other.push(Command::Browse(Browse::Enter)),
                LibraryInput::Back => other.push(Command::Browse(Browse::Back)),
                LibraryInput::Toggle => other.push(Command::Browse(Browse::Toggle)),
                LibraryInput::Load(deck) => other.push(Command::Load { deck, play: false }),
            }
        }
        // Turning comes before pressing.
        if focus != 0 {
            out.push(Command::Browse(Browse::Focus { steps: focus }));
        }
        if playlists != 0 {
            out.push(Command::Browse(Browse::Playlist { steps: playlists }));
        }
        if moved != 0 {
            out.push(Command::Browse(Browse::Move { steps: moved }));
        }
        out.extend(other);
        out
    }

    /// Show the decks' state, for the lights and meters. Where a knob or
    /// button changed on screen, the hardware's copy follows.
    pub fn feedback(&mut self, surface: &Surface) {
        for (i, deck) in self.decks.iter_mut().enumerate() {
            deck.show(surface, i, self.eq_bands);
        }
        self.crossfader.show(f64::from(surface.crossfader));
        self.cue_mix.show(f64::from(surface.cue_mix) * 2.0 - 1.0);
        self.headphones.show(f64::from(surface.headphone_volume));
        let vu = self.decks.iter().map(|d| d.vu.get()).fold(0.0, f64::max);
        self.master_vu.set(vu);
        self.master_peak
            .set_bool(self.decks.iter().any(|d| d.peak.get_bool()));
    }

    /// The controllers are going away: let go of whatever they hold.
    pub fn release(&mut self) -> Vec<Command> {
        let mut out = Vec::new();
        for (i, deck) in self.decks.iter_mut().enumerate() {
            deck.release(i, &mut out);
        }
        out
    }
}
