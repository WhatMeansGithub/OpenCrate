//! End to end without hardware: generated timecode through a channel and the
//! controller into the real mixer, which renders offline.

use std::sync::OnceLock;

use opendj_timecode::Generator;

use super::super::DeckAction;
use super::*;
use crate::audio::decode::TrackAudio;
use crate::audio::engine::{Engine, Offline, offline};
use crate::library::{EditedParts, PlaybackTrack};
use crate::model::{Cue, SourceKind};

const RATE: u32 = 44_100;
const BLOCK: usize = 256;
const DT: f64 = BLOCK as f64 / RATE as f64;
const TRACK_S: usize = 90;

fn lookup() -> Arc<Lookup> {
    static TABLE: OnceLock<Arc<Lookup>> = OnceLock::new();
    TABLE
        .get_or_init(|| Arc::new(Lookup::build(Format::SeratoA)))
        .clone()
}

struct Rig {
    tone: Generator,
    channel: DvsChannel,
    controller: DeckController,
    engine: Engine,
    output: Offline,
    now: Instant,
    /// The loudest sample of the last `play`.
    heard: f32,
}

impl Rig {
    fn new(config: DvsDeckConfig, needle_drop: &str) -> Rig {
        let (engine, output) = offline(RATE);
        let mut tone = Generator::new(lookup(), RATE);
        tone.set_position_ms(20_000.0);
        let mut rig = Rig {
            tone,
            channel: DvsChannel::new(0, lookup(), RATE, config, needle_drop.to_string()),
            controller: DeckController::new(),
            engine,
            output,
            now: Instant::now(),
            heard: 0.0,
        };
        rig.load();
        rig
    }

    fn load(&mut self) {
        let track = PlaybackTrack {
            id: 1,
            title: "T".into(),
            artist: "A".into(),
            location: "/music/t.wav".into(),
            bpm: Some(120.0),
            musical_key: None,
            source_kind: SourceKind::RekordboxXml,
            cues: vec![Cue {
                slot: Some(0),
                position_ms: 60_000.0,
                name: String::new(),
                color: None,
            }],
            loops: Vec::new(),
            beatgrid: Vec::new(),
            edited: EditedParts::default(),
        };
        let audio = TrackAudio {
            sample_rate: RATE,
            samples: (0..TRACK_S * RATE as usize)
                .flat_map(|i| [(i % 200) as i16 * 100, -((i % 200) as i16) * 100])
                .collect(),
            detail: Vec::new(),
            bands: Default::default(),
        };
        self.controller.begin_load(&self.engine, 0).unwrap();
        self.controller
            .finish_load(&self.engine, self.now, 0, track, Arc::new(audio))
            .unwrap();
        self.output.render(BLOCK);
        self.now += Duration::from_millis(100);
        self.controller.settled(self.now, 0);
    }

    fn play(&mut self, speed: f64, seconds: f64) {
        let mut samples = [0.0f32; 2 * BLOCK];
        self.heard = 0.0;
        for _ in 0..(seconds / DT).round() as usize {
            self.tone.render(speed, &mut samples);
            self.channel
                .process(
                    &mut self.controller,
                    &self.engine,
                    self.now,
                    samples.as_chunks::<2>().0,
                )
                .unwrap();
            let out = self.output.render(BLOCK);
            self.heard = out.iter().fold(self.heard, |m, s| m.max(s.abs()));
            self.now += Duration::from_secs_f64(DT);
        }
        self.controller.poll(&self.engine, self.now).unwrap();
    }

    fn position(&self) -> f64 {
        self.engine.state(0).unwrap().position_ms
    }

    fn speed(&self) -> f64 {
        self.engine.state(0).unwrap().speed
    }

    fn playing(&self) -> bool {
        self.engine.state(0).unwrap().playing
    }

    fn off_by_ms(&self) -> f64 {
        self.position() - self.tone.position_ms()
    }

    fn apply(&mut self, action: DeckAction) {
        self.controller
            .apply(&self.engine, self.now, action)
            .unwrap();
    }
}

fn config(mode: &str) -> DvsDeckConfig {
    DvsDeckConfig {
        mode: mode.to_string(),
        ..Default::default()
    }
}

#[test]
fn the_deck_follows_speed_direction_and_position() {
    let mut rig = Rig::new(config("absolute"), "none");
    rig.play(1.0, 2.0);
    assert!(rig.playing());
    assert!((rig.speed() - 1.0).abs() < 0.02, "{}", rig.speed());
    assert!(rig.off_by_ms().abs() < 25.0, "{}", rig.off_by_ms());
    assert!(rig.heard > 0.1, "{}", rig.heard);
    let status = rig.channel.status(true);
    assert_eq!((status.mode, status.state), ("absolute", "position"));
    assert!(status.quality > 0.7, "{}", status.quality);
    assert_eq!(status.scope.len(), SCOPE_POINTS);

    rig.play(1.08, 2.0);
    assert!((rig.speed() - 1.08).abs() < 0.02, "{}", rig.speed());
    assert!(rig.off_by_ms().abs() < 25.0, "{}", rig.off_by_ms());

    rig.play(-1.0, 1.5);
    assert!((rig.speed() + 1.0).abs() < 0.03, "{}", rig.speed());
    assert!(rig.off_by_ms().abs() < 40.0, "{}", rig.off_by_ms());

    // A needle drop (a seek on the CD player).
    rig.tone.set_position_ms(70_000.0);
    rig.play(1.0, 1.0);
    assert!(rig.off_by_ms().abs() < 30.0, "{}", rig.off_by_ms());

    // The player pauses: silence.
    rig.tone.level = 0.0;
    rig.play(1.0, 0.5);
    assert!(!rig.playing());
    assert!(rig.speed().abs() < 0.01);
    assert_eq!(rig.channel.status(false).state, "no_signal");
    let stopped = rig.position();
    rig.play(1.0, 0.5);
    assert_eq!(rig.position(), stopped);
}

#[test]
fn relative_mode_follows_speed_only() {
    let mut rig = Rig::new(config("relative"), "none");
    let from = rig.position();
    rig.play(1.04, 2.0);
    let moved = rig.position() - from;
    assert!((moved - 2_080.0).abs() < 150.0, "{moved}");
    rig.tone.set_position_ms(70_000.0);
    let before = rig.position();
    rig.play(1.0, 0.5);
    assert!((rig.position() - before - 500.0).abs() < 150.0);
}

#[test]
fn relative_mode_drops_to_the_hot_cue() {
    let mut rig = Rig::new(config("relative"), "hot");
    rig.play(1.0, 1.0);
    // The first position takes the decoder a moment; the drop is then.
    assert!(
        (60_500.0..61_100.0).contains(&rig.position()),
        "{}",
        rig.position()
    );
}

#[test]
fn a_hot_cue_while_the_record_turns_goes_relative() {
    let mut rig = Rig::new(config("absolute"), "none");
    rig.play(1.0, 1.0);
    rig.apply(DeckAction::HotCue {
        deck: 0,
        position_ms: 60_000.0,
    });
    rig.play(1.0, 1.0);
    assert_eq!(rig.channel.status(false).mode, "relative");
    assert!(
        (rig.position() - 61_000.0).abs() < 150.0,
        "{}",
        rig.position()
    );
    // Loading a track brings absolute back.
    rig.load();
    rig.play(1.0, 1.0);
    assert_eq!(rig.channel.status(false).mode, "absolute");
    assert!(rig.off_by_ms().abs() < 30.0, "{}", rig.off_by_ms());
}

#[test]
fn internal_mode_plays_on_and_listens_to_the_play_button() {
    let mut rig = Rig::new(config("absolute"), "none");
    rig.play(1.04, 2.0);
    rig.channel.set_mode(Mode::Internal);
    rig.tone.level = 0.0;
    rig.play(1.0, 1.0);
    assert!(rig.playing());
    assert!((rig.speed() - 1.04).abs() < 0.02, "{}", rig.speed());
    rig.apply(DeckAction::TogglePlay { deck: 0 });
    rig.play(1.0, 0.3);
    assert!(!rig.playing());
    rig.apply(DeckAction::TogglePlay { deck: 0 });
    rig.play(1.0, 0.3);
    assert!(rig.playing());
}

#[test]
fn letting_go_keeps_the_deck_playing_at_the_records_speed() {
    let mut rig = Rig::new(config("absolute"), "none");
    rig.play(1.06, 2.0);
    rig.controller
        .set_external(&rig.engine, rig.now, 0, false)
        .unwrap();
    let from = {
        rig.output.render(BLOCK);
        rig.position()
    };
    for _ in 0..172 {
        rig.output.render(BLOCK);
    }
    let state = rig.engine.state(0).unwrap();
    assert!(state.playing);
    assert!((state.tempo - 1.06).abs() < 0.02, "{}", state.tempo);
    assert!(state.position_ms - from > 1_000.0);
}

#[test]
fn settings_are_kept_in_range() {
    let mut config = DvsConfig::default();
    assert!(!config.enabled);
    assert_eq!(config.decks[1].pair, 1);
    config.buffer = 7;
    config.decks[0].gain = f32::NAN;
    config.decks[0].format = "nonsense".into();
    config.decks[0].mode = "nonsense".into();
    let config = config.sanitised();
    assert_eq!(config.buffer, 256);
    assert_eq!(config.decks[0], DvsDeckConfig::default());
}

#[test]
fn a_changed_format_needs_a_new_channel() {
    let mut channel = DvsChannel::new(0, lookup(), RATE, config("absolute"), "none".into());
    let mut next = config("relative");
    next.gain = 4.0;
    assert!(channel.reconfigure(&next, "cue"));
    assert_eq!(channel.status(false).mode, "relative");
    next.phono = true;
    assert!(!channel.reconfigure(&next, "cue"));
}

#[test]
fn settings_saved_with_two_decks_still_load() {
    let stored = r#"{"enabled":true,"device":"x","buffer":128,"needle_drop":"cue",
        "decks":[
            {"enabled":false,"pair":3,"format":"serato_2a","rpm45":true,"phono":true,
             "gain":4.0,"swap":true,"mode":"relative","lead_in_s":5.0},
            {"enabled":true,"pair":0,"mode":"internal"}
        ]}"#;
    let config: DvsConfig = serde_json::from_str(stored).unwrap();
    let [a, b, c, d] = &config.decks;
    assert!(!a.enabled && a.rpm45 && a.phono && a.swap);
    assert_eq!((a.pair, a.mode.as_str()), (3, "relative"));
    assert!(b.enabled);
    assert_eq!((b.pair, b.mode.as_str()), (0, "internal"));
    assert_eq!((c.enabled, c.pair), (false, 2));
    assert_eq!((d.enabled, d.pair), (false, 3));
    assert_eq!(config.buffer, 128);
    // No decks at all: the defaults.
    let config: DvsConfig = serde_json::from_str("{}").unwrap();
    assert_eq!(config, DvsConfig::default());
    assert_eq!(
        config.decks.map(|d| (d.enabled, d.pair)),
        [(true, 0), (true, 1), (false, 2), (false, 3)]
    );
}
