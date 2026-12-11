//! MIDI bytes through a real mapping, the controls, the adapter and the deck
//! rules, with a fake audio engine.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use krate_controllers::learn::{self, Session};
use krate_controllers::{
    Adapter, Browse, Command, ControlRegistry, Controller, Mapping, MappingChoice, all_mappings,
};
use krate_core::Result;
use krate_core::audio::decode::TrackAudio;
use krate_core::audio::engine::{DECKS, DeckState, SyncMode};
use krate_core::deck::{DeckAction, DeckController, DeckEngine, Effect, Surface};
use krate_core::library::{EditedParts, PlaybackTrack};
use krate_core::model::{BeatMarker, SourceKind};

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
}

impl DeckEngine for Fake {
    fn load(&self, d: usize, _: Arc<TrackAudio>, _: &[f64]) -> Result<()> {
        self.note(format!("load {d}"))
    }
    fn set_bar_phase(&self, _: usize, _: f64, _: f64) -> Result<()> {
        Ok(())
    }
    fn set_beats(&self, _: usize, _: Vec<f64>) -> Result<()> {
        Ok(())
    }
    fn play(&self, d: usize) -> Result<()> {
        self.note(format!("play {d}"))
    }
    fn pause(&self, d: usize) -> Result<()> {
        self.note(format!("pause {d}"))
    }
    fn seek(&self, d: usize, ms: f64) -> Result<()> {
        self.note(format!("seek {d} {ms:.0}"))
    }
    fn set_volume(&self, d: usize, v: f32) -> Result<()> {
        self.note(format!("volume {d} {v:.3}"))
    }
    fn set_gain(&self, d: usize, db: f64) -> Result<()> {
        self.note(format!("gain {d} {db:.2}"))
    }
    fn set_tempo(&self, d: usize, t: f64) -> Result<()> {
        self.note(format!("tempo {d} {t:.4}"))
    }
    fn nudge(&self, d: usize, v: f64) -> Result<()> {
        self.note(format!("nudge {d} {v}"))
    }
    fn set_keylock(&self, d: usize, on: bool) -> Result<()> {
        self.note(format!("keylock {d} {on}"))
    }
    fn set_key_shift(&self, d: usize, s: f64) -> Result<()> {
        self.note(format!("shift {d} {s}"))
    }
    fn set_sync(&self, d: usize, on: bool) -> Result<()> {
        self.note(format!("sync {d} {on}"))
    }
    fn set_sync_mode(&self, _: SyncMode) -> Result<()> {
        Ok(())
    }
    fn set_master(&self, d: Option<usize>) -> Result<()> {
        self.note(format!("master {d:?}"))
    }
    fn set_eq(&self, d: usize, band: usize, knob: f64) -> Result<()> {
        self.note(format!("eq {d} {band} {knob:.2}"))
    }
    fn set_crossfader(&self, p: f32) -> Result<()> {
        self.note(format!("crossfader {p:.2}"))
    }
    fn set_pfl(&self, d: usize, on: bool) -> Result<()> {
        self.note(format!("pfl {d} {on}"))
    }
    fn set_cue_mix(&self, m: f32) -> Result<()> {
        self.note(format!("cue-mix {m:.2}"))
    }
    fn set_headphone_volume(&self, v: f32) -> Result<()> {
        self.note(format!("phones {v:.2}"))
    }
    fn set_external(&self, _: usize, _: bool) -> Result<()> {
        Ok(())
    }
    fn external_move(&self, _: usize, _: f64, _: Option<f64>) -> Result<()> {
        Ok(())
    }
    fn set_loop(&self, d: usize, r: Option<(f64, f64)>) -> Result<()> {
        self.note(format!("loop {d} {r:?}"))
    }
    fn scratch_start(&self, d: usize) -> Result<()> {
        self.note(format!("scratch {d}"))
    }
    fn scratch_move(&self, d: usize, ms: f64) -> Result<()> {
        self.note(format!("scratch-move {d} {ms:.0}"))
    }
    fn scratch_end(&self, d: usize) -> Result<()> {
        self.note(format!("scratch-end {d}"))
    }
    fn state(&self, d: usize) -> Result<Option<DeckState>> {
        Ok(self.state.borrow()[d])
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
        beatgrid: vec![BeatMarker {
            position_ms: 0.0,
            bpm: 120.0,
            beats_per_bar: 4,
            beat_number: 1,
        }],
        edited: EditedParts::default(),
    }
}

/// The app without a window: decks, controls, the adapter and a mapping.
struct App {
    decks: DeckController,
    engine: Fake,
    registry: Arc<ControlRegistry>,
    adapter: Adapter,
    now: Instant,
    /// Commands that aren't for the decks.
    other: Vec<Command>,
}

impl App {
    fn new() -> App {
        let mut decks = DeckController::new();
        let now = Instant::now();
        let registry = ControlRegistry::new();
        let adapter = Adapter::new(&registry, &decks.surface(now));
        App {
            decks,
            engine: Fake::default(),
            registry,
            adapter,
            now,
            other: Vec::new(),
        }
    }

    fn act(&mut self, action: DeckAction) -> Effect {
        self.decks.apply(&self.engine, self.now, action).unwrap()
    }

    /// Put a 60 s track on a deck, as the app does after decoding it.
    fn load(&mut self, deck: usize) {
        self.act(DeckAction::Load {
            deck,
            track_id: deck as i64 + 1,
        });
        let audio = TrackAudio {
            sample_rate: 1000,
            samples: vec![0; 120_000],
            detail: vec![100; 60 * 150],
            bands: Default::default(),
        };
        self.decks
            .finish_load(
                &self.engine,
                self.now,
                deck,
                track(deck as i64 + 1),
                Arc::new(audio),
            )
            .unwrap();
        self.decks.settled(self.now, deck);
        self.turn();
        self.calls();
    }

    /// One turn of the app's controller loop, 10 ms later.
    fn turn(&mut self) {
        self.now += Duration::from_millis(10);
        let surface: Surface = self.decks.surface(self.now);
        for command in self.adapter.poll(&surface, self.now) {
            match command {
                Command::Deck(action) => {
                    self.act(action);
                }
                other => self.other.push(other),
            }
        }
        let surface = self.decks.surface(self.now);
        self.adapter.feedback(&surface);
    }

    fn calls(&mut self) -> Vec<String> {
        std::mem::take(&mut self.engine.calls.borrow_mut())
    }

    fn value(&self, group: &str, key: &str) -> f64 {
        self.registry.get(group, key).unwrap().get()
    }

    fn send(&mut self, controller: &mut Controller, msg: [u8; 3]) {
        controller.receive(&msg);
        self.turn();
    }
}

fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

/// Our mappings and Mixxx's common script in one folder, as the app ships
/// them.
fn bundled() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for file in std::fs::read_dir(repo("controllers")).unwrap().flatten() {
        std::fs::copy(file.path(), dir.path().join(file.file_name())).unwrap();
    }
    let common = "common-controller-scripts.js";
    std::fs::copy(
        repo("vendor/opendj/res/controllers").join(common),
        dir.path().join(common),
    )
    .unwrap();
    dir
}

fn x1700(app: &App, dir: &Path) -> Controller {
    let mapping = Mapping::load(&dir.join("Denon DN-X1700.midi.xml")).unwrap();
    Controller::new("DN-X1700 Port 1", mapping, app.registry.clone()).unwrap()
}

#[test]
fn the_x1700_mixes_the_decks_and_shows_their_state() {
    let dir = bundled();
    let mut app = App::new();
    app.load(0);
    app.load(1);
    let mut mixer = x1700(&app, dir.path());

    // Faders pick up from where the app is (full).
    app.send(&mut mixer, [0xB0, 0x05, 0x7F]);
    app.send(&mut mixer, [0xB0, 0x05, 0x00]);
    assert_eq!(app.calls(), ["volume 0 0.000"]);
    // EQ high of deck B, fully left, is the top band's kill.
    app.send(&mut mixer, [0xB0, 0x08, 0x40]);
    app.send(&mut mixer, [0xB0, 0x08, 0x00]);
    assert_eq!(app.calls(), ["eq 1 0 -1.00"]);
    app.send(&mut mixer, [0xB0, 0x16, 0x40]);
    app.send(&mut mixer, [0xB0, 0x16, 0x7F]);
    assert_eq!(app.calls(), ["crossfader 1.00"]);

    // CUE (headphones) toggles, and its light follows the app.
    mixer.take_output();
    app.send(&mut mixer, [0x90, 0x03, 0x40]);
    app.send(&mut mixer, [0x80, 0x03, 0x00]);
    assert_eq!(app.calls(), ["pfl 0 true"]);
    mixer.poll(app.now);
    assert!(mixer.take_output().contains(&vec![0xB0, 0x50, 0x45]));
    // Switched off on screen: the light goes out.
    app.act(DeckAction::SetPfl { deck: 0, on: false });
    app.turn();
    mixer.poll(app.now);
    assert!(mixer.take_output().contains(&vec![0xB0, 0x51, 0x45]));

    // A level on deck A lights its meter.
    app.engine.state.borrow_mut()[0] = Some(DeckState {
        position_ms: 0.0,
        duration_ms: 60_000.0,
        playing: true,
        loaded: true,
        tempo: 1.0,
        speed: 1.0,
        beat: None,
        rms: 0.5,
        peak: 1.0,
    });
    app.act(DeckAction::Play { deck: 0 });
    app.now += Duration::from_millis(100);
    app.decks.poll(&app.engine, app.now).unwrap();
    app.turn();
    mixer.poll(app.now);
    let lit = mixer.take_output();
    assert!(lit.contains(&vec![0xB0, 0x50, 0x01]), "{lit:?}");
    assert!(lit.contains(&vec![0xB0, 0x50, 0x10]), "{lit:?}");
}

#[test]
fn the_x1700s_channels_3_and_4_are_decks_c_and_d() {
    let dir = bundled();
    let mut app = App::new();
    app.load(2);
    app.load(3);
    let mut mixer = x1700(&app, dir.path());

    // (deck, EQ high CC, fader CC, CUE note, CUE light, meter, peak)
    for (deck, high, fader, cue, light, meter, peak) in [
        (2, 0x0D, 0x10, 0x0B, 0x51, 0x21, 0x30),
        (3, 0x12, 0x15, 0x0F, 0x57, 0x31, 0x40),
    ] {
        app.send(&mut mixer, [0xB0, fader, 0x7F]);
        app.send(&mut mixer, [0xB0, fader, 0x00]);
        assert_eq!(app.calls(), [format!("volume {deck} 0.000")]);
        // High, mid, low: engine bands 0, 1, 2.
        for band in 0..3 {
            app.send(&mut mixer, [0xB0, high + band, 0x40]);
            app.send(&mut mixer, [0xB0, high + band, 0x00]);
            assert_eq!(app.calls(), [format!("eq {deck} {band} -1.00")]);
        }
        mixer.take_output();
        app.send(&mut mixer, [0x90, cue, 0x40]);
        app.send(&mut mixer, [0x80, cue, 0x00]);
        assert_eq!(app.calls(), [format!("pfl {deck} true")]);
        mixer.poll(app.now);
        assert!(mixer.take_output().contains(&vec![0xB0, 0x50, light]));

        app.engine.state.borrow_mut()[deck] = Some(DeckState {
            position_ms: 0.0,
            duration_ms: 60_000.0,
            playing: true,
            loaded: true,
            tempo: 1.0,
            speed: 1.0,
            beat: None,
            rms: 0.5,
            peak: 1.0,
        });
        app.act(DeckAction::Play { deck });
        app.now += Duration::from_millis(100);
        app.decks.poll(&app.engine, app.now).unwrap();
        app.turn();
        app.calls();
        mixer.poll(app.now);
        let lit = mixer.take_output();
        assert!(lit.contains(&vec![0xB0, 0x50, meter]), "{lit:?}");
        assert!(lit.contains(&vec![0xB0, 0x50, peak]), "{lit:?}");
    }
}

#[test]
fn buttons_press_release_and_lights() {
    let mut app = App::new();
    app.load(0);
    let reg = app.registry.clone();
    let set = |key: &str, v: f64| reg.get("[Channel1]", key).unwrap().set(v);

    // A quick tap of CUE between two turns still presses and releases.
    app.act(DeckAction::Seek {
        deck: 0,
        position_ms: 4000.0,
    });
    app.calls();
    set("cue_default", 1.0);
    set("cue_default", 0.0);
    app.turn();
    // Stopped away from the cue point: this moved the cue point.
    assert_eq!(app.value("[Channel1]", "cue_indicator"), 1.0);

    // Held at the cue point it previews, and returns when let go.
    app.calls();
    set("cue_default", 1.0);
    app.turn();
    assert_eq!(app.value("[Channel1]", "play_indicator"), 1.0);
    set("cue_default", 0.0);
    app.turn();
    assert_eq!(app.calls(), ["play 0", "pause 0", "seek 0 4000"]);

    // PLAY, as a toggle; the control follows the screen too.
    set("play", 1.0);
    app.turn();
    assert_eq!(app.calls(), ["play 0"]);
    app.act(DeckAction::Pause { deck: 0 });
    app.turn();
    assert_eq!(app.value("[Channel1]", "play"), 0.0);
    app.calls();
    app.turn();
    assert_eq!(app.calls(), Vec::<String>::new());

    // A hot cue pad sets, lights, and clears.
    set("hotcue_3_activate", 1.0);
    set("hotcue_3_activate", 0.0);
    app.turn();
    assert_eq!(app.value("[Channel1]", "hotcue_3_enabled"), 1.0);
    set("hotcue_3_clear", 1.0);
    app.turn();
    assert_eq!(app.value("[Channel1]", "hotcue_3_enabled"), 0.0);

    // Loops and beat jumps.
    set("beatloop_4_toggle", 1.0);
    app.turn();
    assert_eq!(app.value("[Channel1]", "loop_enabled"), 1.0);
    assert_eq!(app.value("[Channel1]", "beatloop_4_enabled"), 1.0);
    set("loop_halve", 1.0);
    app.turn();
    assert_eq!(app.value("[Channel1]", "beatloop_2_enabled"), 1.0);
    set("reloop_toggle", 1.0);
    app.turn();
    assert_eq!(app.value("[Channel1]", "loop_enabled"), 0.0);
    app.calls();
    set("beatjump_8_forward", 1.0);
    app.turn();
    assert_eq!(app.calls(), ["seek 0 8000"]);
}

#[test]
fn tempo_sync_nudge_and_kills() {
    let mut app = App::new();
    app.load(0);
    app.load(1);
    let reg = app.registry.clone();
    let set = |g: &str, key: &str, v: f64| reg.get(g, key).unwrap().set(v);

    set("[Channel1]", "rate", 0.5);
    app.turn();
    assert_eq!(app.calls(), ["tempo 0 1.0400"]);
    set("[Channel1]", "rateRange", 0.16);
    app.turn();
    app.turn();
    // The same tempo is now a smaller part of the range.
    assert!((app.value("[Channel1]", "rate") - 0.25).abs() < 1e-9);

    // Jog bends while it turns.
    set("[Channel1]", "jog", 3.0);
    app.turn();
    assert_eq!(app.calls(), ["nudge 0 1"]);
    for _ in 0..15 {
        app.turn();
    }
    assert_eq!(app.calls(), ["nudge 0 0"]);

    // A kill gives the knob back where it was.
    app.act(DeckAction::SetEq {
        deck: 0,
        band: 2,
        knob: 0.5,
    });
    app.turn();
    app.calls();
    let eq = "[EqualizerRack1_[Channel1]_Effect1]";
    set(eq, "button_parameter1", 1.0);
    app.turn();
    assert_eq!(app.calls(), ["eq 0 2 -1.00"]);
    set(eq, "button_parameter1", 0.0);
    app.turn();
    assert_eq!(app.calls(), ["eq 0 2 0.50"]);

    // Four bands: the mid knob moves both mids.
    app.adapter.set_eq_bands(4);
    app.turn();
    app.calls();
    set(eq, "parameter2", 0.0);
    app.turn();
    assert_eq!(app.calls(), ["eq 0 1 -1.00", "eq 0 2 -1.00"]);

    set("[Channel2]", "beatsync", 1.0);
    app.turn();
    assert!(app.calls().contains(&"sync 1 true".to_string()));
    assert_eq!(app.value("[Channel2]", "sync_enabled"), 1.0);
}

#[test]
fn scratching_follows_the_scripts_speed() {
    let mut app = App::new();
    app.load(0);
    app.act(DeckAction::Seek {
        deck: 0,
        position_ms: 1000.0,
    });
    app.turn();
    app.calls();
    let reg = app.registry.clone();
    let set = |key: &str, v: f64| reg.get("[Channel1]", key).unwrap().set(v);
    set("scratch2_enable", 1.0);
    app.turn();
    set("scratch2", -2.0);
    app.turn();
    set("scratch2", 0.0);
    app.turn();
    set("scratch2_enable", 0.0);
    app.turn();
    assert_eq!(
        app.calls(),
        ["scratch 0", "scratch-move 0 980", "scratch-end 0"]
    );
}

#[test]
fn library_controls_ask_the_window() {
    let mut app = App::new();
    let reg = app.registry.clone();
    let add = |g: &str, key: &str, v: f64| {
        let c = reg.get(g, key).unwrap();
        c.set(c.get() + v);
    };
    add("[Playlist]", "SelectTrackKnob", -3.0);
    add("[Library]", "MoveVertical", 1.0);
    add("[Channel2]", "LoadSelectedTrack", 1.0);
    add("[Playlist]", "LoadSelectedIntoFirstStopped", 1.0);
    app.turn();
    assert_eq!(
        app.other,
        [
            Command::Load {
                deck: Some(1),
                play: false
            },
            Command::Browse(Browse::Move { steps: -2 }),
            Command::Load {
                deck: None,
                play: false
            },
        ]
    );
    app.other.clear();
    app.turn();
    assert!(app.other.is_empty());
}

#[test]
fn midi_learn_makes_an_own_mapping_that_works() {
    let bundled = bundled();
    let own = tempfile::tempdir().unwrap();
    let mut app = App::new();
    app.load(0);
    let mappings = all_mappings(bundled.path(), None);

    // A device with no mapping at all: teach it deck A's PLAY.
    let port = "Home Made Box";
    let mut session = Session::new(port, "[Channel1],play").unwrap();
    assert!(session.hear(vec![], app.now).is_none());
    // Another device's messages are not listened to.
    assert!(
        session
            .hear(vec![("Other".into(), vec![0x90, 1, 127])], app.now)
            .is_none()
    );
    let heard = session
        .hear(
            vec![
                (port.into(), vec![0x90, 0x22, 127]),
                (port.into(), vec![0x80, 0x22, 0]),
            ],
            app.now,
        )
        .unwrap();
    let saved = learn::save(
        own.path(),
        &mappings,
        &MappingChoice::Auto,
        &session,
        &heard,
    )
    .unwrap();
    assert!(saved.before.is_empty());

    // Learning again for the same device adds to the same file.
    let choice = MappingChoice::Own(saved.path.clone());
    let mut session = Session::new(port, "[Master],crossfader").unwrap();
    let moves = (0..8)
        .map(|v| (port.to_string(), vec![0xB0, 7, v * 10]))
        .collect();
    let heard = session.hear(moves, app.now).unwrap();
    let again = learn::save(own.path(), &mappings, &choice, &session, &heard).unwrap();
    assert_eq!(again.path, saved.path);

    let mine = krate_controllers::own::OwnMapping::read(&saved.path).unwrap();
    let mapping = mine.mapping.build(None, bundled.path());
    let mut device = Controller::new(port, mapping, app.registry.clone()).unwrap();
    app.send(&mut device, [0x90, 0x22, 127]);
    app.send(&mut device, [0x80, 0x22, 0]);
    assert_eq!(app.calls(), ["play 0"]);

    // Over a bundled mapping: what the control did before is reported.
    let mut session = Session::new("DN-X1700 Port 2", "[Channel1],keylock").unwrap();
    let heard = session
        .hear(
            vec![("DN-X1700 Port 1".into(), vec![0x90, 0x03, 64])],
            app.now,
        )
        .unwrap();
    let saved = learn::save(
        own.path(),
        &mappings,
        &MappingChoice::Auto,
        &session,
        &heard,
    )
    .unwrap();
    assert!(!saved.before.is_empty());
    let mine = krate_controllers::own::OwnMapping::read(&saved.path).unwrap();
    assert_eq!(mine.based_on, "Denon DN-X1700.midi.xml");
}

#[test]
fn every_learnable_control_exists() {
    let app = App::new();
    for f in learn::functions() {
        let (group, key) = f.control.split_once(',').unwrap();
        assert!(app.registry.get(group, key).is_some(), "{}", f.control);
    }
}
