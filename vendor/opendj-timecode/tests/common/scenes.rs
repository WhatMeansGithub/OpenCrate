//! Test scenes shared by `tests/oracle.rs` and `examples/oracle.rs`, so the
//! signals checked in CI are the ones the C oracle decoded.

use std::sync::Arc;

use opendj_timecode::{Format, Generator, Lookup};

pub const RATE: u32 = 48_000;

/// Renders a scene as interleaved 16-bit frames at 48 kHz. A format without
/// a generator (Traktor MK2) gets Traktor's MK1 tone: only the C and Rust
/// decoders' agreement matters there.
pub fn render(format: Format, scene: &str) -> Vec<i16> {
    let source = if format.is_traktor_mk2() {
        Format::TraktorA
    } else {
        format
    };
    let mut g = Generator::new(Arc::new(Lookup::build(source)), RATE);
    let mut out = Vec::new();
    let mut block = |g: &mut Generator, speed: f64, frames: usize| {
        let mut buf = vec![0i16; frames * 2];
        g.render_i16(speed, &mut buf);
        out.extend_from_slice(&buf);
    };
    g.set_position_ms(30_000.0);
    match scene {
        "play" => block(&mut g, 1.0, RATE as usize * 3),
        "fast" => block(&mut g, 1.08, RATE as usize * 3),
        "slow" => block(&mut g, 0.92, RATE as usize * 3),
        "reverse" => {
            block(&mut g, 1.0, RATE as usize);
            block(&mut g, -1.0, RATE as usize * 2);
        }
        "scratch" => {
            block(&mut g, 1.0, RATE as usize);
            // Back and forth, in 1 ms steps.
            for i in 0..2000 {
                let t = i as f64 / 1000.0;
                block(&mut g, 2.5 * (t * std::f64::consts::TAU * 2.0).sin(), 48);
            }
            block(&mut g, 1.0, RATE as usize);
        }
        "drop" => {
            block(&mut g, 1.0, RATE as usize);
            g.set_position_ms(200_000.0);
            block(&mut g, 1.0, RATE as usize);
            g.set_position_ms(5_000.0);
            block(&mut g, 1.0, RATE as usize);
        }
        "noise" => {
            g.noise = 0.05;
            g.level = 0.3;
            block(&mut g, 1.0, RATE as usize * 3);
        }
        "lift" => {
            block(&mut g, 1.0, RATE as usize);
            g.level = 0.0;
            block(&mut g, 1.0, RATE as usize);
            g.level = 0.5;
            block(&mut g, 1.0, RATE as usize);
        }
        "phono" => {
            g.level = 0.01;
            block(&mut g, 1.0, RATE as usize * 3);
        }
        _ => panic!("unknown scene {scene}"),
    }
    out
}
