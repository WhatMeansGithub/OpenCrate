//! Checks the decoder against output of xwax's C timecoder (Mixxx's
//! `lib/xwax`), saved in `tests/golden` by `oracle/compare.sh`: every 16th
//! line of the C decoder's report on each scene, which this port must match
//! exactly.
//!
//! The scenes are generated with the platform's maths library, whose last
//! bits can differ between systems, and the goldens were made on Linux, so
//! this runs there (as CI does).
#![cfg(target_os = "linux")]

use std::sync::Arc;

use opendj_timecode::{Decoder, Format, Lookup, Settings, SpeedFilter};

mod common;
use common::scenes;

/// (format, scene, phono, alpha-beta filter, golden file)
const CASES: &[(&str, &str, bool, bool, &str)] = &[
    ("serato_2a", "scratch", false, false, "serato_2a-scratch"),
    ("serato_2b", "drop", false, false, "serato_2b-drop"),
    ("serato_cd", "noise", false, false, "serato_cd-noise"),
    ("traktor_a", "reverse", false, false, "traktor_a-reverse"),
    ("traktor_b", "fast", false, true, "traktor_b-fast-alphabeta"),
    (
        "mixvibes_v2",
        "scratch",
        false,
        false,
        "mixvibes_v2-scratch",
    ),
    (
        "mixvibes_7inch",
        "slow",
        false,
        false,
        "mixvibes_7inch-slow",
    ),
    ("pioneer_a", "lift", false, false, "pioneer_a-lift"),
    ("pioneer_b", "drop", false, false, "pioneer_b-drop"),
    ("algoriddim_a", "play", false, false, "algoriddim_a-play"),
    (
        "algoriddim_b",
        "reverse",
        false,
        false,
        "algoriddim_b-reverse",
    ),
    ("serato_2a", "phono", true, false, "serato_2a-phono"),
    (
        "traktor_mk2_a",
        "scratch",
        false,
        false,
        "traktor_mk2_a-scratch",
    ),
    (
        "traktor_mk2_b",
        "noise",
        false,
        true,
        "traktor_mk2_b-noise-alphabeta",
    ),
    (
        "traktor_mk2_cd",
        "reverse",
        false,
        false,
        "traktor_mk2_cd-reverse",
    ),
];

#[test]
fn decodes_as_xwax_does() {
    for &(name, scene, phono, alpha_beta, golden) in CASES {
        let path = format!("{}/tests/golden/{golden}.txt", env!("CARGO_MANIFEST_DIR"));
        let want = std::fs::read_to_string(&path).unwrap();
        let mut want = want.lines().peekable();

        let format = Format::from_name(name).unwrap();
        let mut settings = Settings::new(scenes::RATE);
        settings.phono = phono;
        if alpha_beta {
            settings.filter = SpeedFilter::AlphaBeta;
        }
        let mut decoder = Decoder::new(Arc::new(Lookup::build(format)), settings);
        let pcm = scenes::render(format, scene);
        let mut checked = 0;
        for (i, frame) in pcm.as_chunks::<2>().0.iter().enumerate() {
            decoder.submit_i16(frame);
            let n = i + 1;
            let Some(line) = want.peek() else { break };
            let mut fields = line.split(' ');
            let at: usize = fields.next().unwrap().parse().unwrap();
            if at != n {
                continue;
            }
            let pos: i32 = fields.next().unwrap().parse().unwrap();
            let age: f64 = fields.next().unwrap().parse().unwrap();
            let pitch: f64 = fields.next().unwrap().parse().unwrap();
            let (got_pos, got_age) = match decoder.position() {
                Some(p) => (p.ms, p.age),
                None => (-1, 0.0),
            };
            assert_eq!(got_pos, pos, "{golden}: position at frame {n}");
            assert_eq!(got_age, age, "{golden}: age at frame {n}");
            assert_eq!(decoder.pitch(), pitch, "{golden}: pitch at frame {n}");
            want.next();
            checked += 1;
        }
        assert!(want.peek().is_none(), "{golden}: signal ended early");
        assert!(checked > 100, "{golden}: only {checked} lines");
    }
}
