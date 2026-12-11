//! Decoding generated timecode: speed, direction, position, needle drops,
//! lifts, noise and phono levels, for every format the generator renders.

use std::sync::Arc;

use opendj_timecode::{Decoder, Format, Generator, Lookup, RecordSpeed, Settings, SpeedFilter};

const RATE: u32 = 48_000;

struct Rig {
    tone: Generator,
    decoder: Decoder,
}

impl Rig {
    fn new(format: Format) -> Rig {
        Rig::with(format, Settings::new(RATE))
    }

    fn with(format: Format, settings: Settings) -> Rig {
        let lookup = Arc::new(Lookup::build(format));
        let mut tone = Generator::new(lookup.clone(), settings.sample_rate);
        tone.set_position_ms(60_000.0);
        Rig {
            tone,
            decoder: Decoder::new(lookup, settings),
        }
    }

    /// Plays `secs` at `speed`, in blocks as an audio callback would.
    fn play(&mut self, speed: f64, secs: f64) {
        let mut block = [0.0f32; 2 * 256];
        let blocks = (secs * self.decoder_rate() / 256.0).round() as usize;
        for _ in 0..blocks {
            self.tone.render(speed, &mut block);
            self.decoder.submit_f32(&block);
        }
    }

    fn decoder_rate(&self) -> f64 {
        RATE as f64
    }

    fn position(&self) -> i32 {
        self.decoder.position().expect("no position").ms
    }
}

fn generated_formats() -> impl Iterator<Item = Format> {
    Format::ALL.into_iter().filter(|f| !f.is_traktor_mk2())
}

#[test]
fn every_format_finds_its_speed_and_position() {
    for format in generated_formats() {
        let mut rig = Rig::new(format);
        rig.play(1.0, 1.0);
        let pitch = rig.decoder.pitch();
        assert!((pitch - 1.0).abs() < 0.005, "{format:?}: pitch {pitch}");
        assert!(rig.decoder.forwards(), "{format:?}");
        let want = rig.tone.position_ms() as i32;
        let got = rig.position();
        assert!(
            (got - want).abs() <= 2,
            "{format:?}: at {got} ms, needle at {want} ms"
        );
    }
}

#[test]
fn locks_on_within_a_quarter_second() {
    for format in generated_formats() {
        let mut rig = Rig::new(format);
        let mut ms = 0;
        while rig.decoder.position().is_none() {
            rig.play(1.0, 0.01);
            ms += 10;
            assert!(ms <= 250, "{format:?} took longer than 250 ms");
        }
    }
}

#[test]
fn follows_the_pitch_fader() {
    for speed in [0.92, 0.96, 1.04, 1.08, 1.5] {
        let mut rig = Rig::new(Format::SeratoA);
        rig.play(speed, 1.0);
        let pitch = rig.decoder.pitch();
        assert!((pitch - speed).abs() < 0.005, "wanted {speed}, got {pitch}");
    }
}

#[test]
fn reports_45_rpm_as_normal_speed() {
    let mut settings = Settings::new(RATE);
    settings.speed = RecordSpeed::Rpm45;
    let mut rig = Rig::with(Format::SeratoA, settings);
    rig.play(1.35, 1.0);
    assert!(
        (rig.decoder.pitch() - 1.0).abs() < 0.005,
        "{}",
        rig.decoder.pitch()
    );
}

#[test]
fn plays_backwards() {
    for format in generated_formats() {
        let mut rig = Rig::new(format);
        rig.play(1.0, 0.5);
        rig.play(-1.0, 1.0);
        let pitch = rig.decoder.pitch();
        assert!((pitch + 1.0).abs() < 0.01, "{format:?}: pitch {pitch}");
        assert!(!rig.decoder.forwards(), "{format:?}");
        let a = rig.position();
        rig.play(-1.0, 0.5);
        let b = rig.position();
        assert!(
            (a - b - 500).abs() <= 30,
            "{format:?}: moved from {a} to {b} ms in half a second backwards"
        );
    }
}

#[test]
fn finds_a_needle_drop() {
    for format in generated_formats() {
        let mut rig = Rig::new(format);
        rig.play(1.0, 0.5);
        let drop = (format.safe() as f64 * 1000.0 / format.resolution() as f64 / 2.0).round();
        rig.tone.set_position_ms(drop);
        rig.play(1.0, 0.25);
        let got = rig.position();
        let want = rig.tone.position_ms() as i32;
        assert!(
            (got - want).abs() <= 2,
            "{format:?}: at {got} ms, needle at {want} ms"
        );
    }
}

#[test]
fn stops_when_the_needle_lifts() {
    let mut rig = Rig::new(Format::SeratoA);
    rig.play(1.0, 0.5);
    rig.tone.level = 0.0;
    rig.play(1.0, 0.2);
    assert_eq!(rig.decoder.pitch(), 0.0);
    assert!(rig.decoder.level_db() < -45.0);
    // The last position stays, getting older.
    assert!(rig.decoder.position().expect("position").age > 0.15);
}

#[test]
fn copes_with_noise() {
    let mut rig = Rig::new(Format::SeratoA);
    rig.tone.level = 0.3;
    rig.tone.noise = 0.03;
    rig.play(1.0, 1.0);
    assert!((rig.decoder.pitch() - 1.0).abs() < 0.01);
    let want = rig.tone.position_ms() as i32;
    assert!((rig.position() - want).abs() <= 2);
}

#[test]
fn reads_phono_levels_with_phono_set() {
    let mut settings = Settings::new(RATE);
    settings.phono = true;
    let mut rig = Rig::with(Format::SeratoA, settings);
    rig.tone.level = 0.01; // about -40 dB
    rig.play(1.0, 1.0);
    assert!(
        (rig.decoder.pitch() - 1.0).abs() < 0.01,
        "{}",
        rig.decoder.pitch()
    );
    assert!(rig.decoder.position().is_some());
}

#[test]
fn scratching_switches_the_filter_and_comes_back() {
    let mut rig = Rig::new(Format::SeratoA);
    rig.play(1.0, 1.0);
    assert!(!rig.decoder.scratching());
    let mut seen = false;
    for i in 0..400 {
        let t = i as f64 / 1000.0;
        rig.play(
            3.0 * (t * std::f64::consts::TAU * 4.0).sin(),
            256.0 / RATE as f64,
        );
        seen |= rig.decoder.scratching();
    }
    assert!(seen, "never went to scratch mode");
    rig.play(1.0, 1.0);
    assert!((rig.decoder.pitch() - 1.0).abs() < 0.005);
    let want = rig.tone.position_ms() as i32;
    assert!((rig.position() - want).abs() <= 2);
}

#[test]
fn alpha_beta_filter_also_tracks() {
    let mut settings = Settings::new(RATE);
    settings.filter = SpeedFilter::AlphaBeta;
    let mut rig = Rig::with(Format::TraktorA, settings);
    rig.play(1.04, 2.0);
    assert!(
        (rig.decoder.pitch() - 1.04).abs() < 0.01,
        "{}",
        rig.decoder.pitch()
    );
}

#[test]
fn works_at_44_1_and_96_khz() {
    for rate in [44_100, 96_000] {
        let lookup = Arc::new(Lookup::build(Format::SeratoA));
        let mut tone = Generator::new(lookup.clone(), rate);
        tone.set_position_ms(10_000.0);
        let mut decoder = Decoder::new(lookup, Settings::new(rate));
        let mut block = vec![0.0f32; rate as usize * 2];
        tone.render(1.0, &mut block);
        decoder.submit_f32(&block);
        assert!(
            (decoder.pitch() - 1.0).abs() < 0.005,
            "{rate}: {}",
            decoder.pitch()
        );
        let want = tone.position_ms() as i32;
        let got = decoder.position().expect("position").ms;
        assert!((got - want).abs() <= 2, "{rate}: {got} vs {want}");
    }
}

#[test]
fn names_round_trip() {
    for format in Format::ALL {
        assert_eq!(Format::from_name(format.name()), Some(format));
    }
    assert_eq!(Format::from_name("serato_2a"), Some(Format::SeratoA));
    assert_eq!(Format::from_name("nope"), None);
}
