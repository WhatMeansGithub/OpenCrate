//! Writes test signals and decodes raw audio, to compare this crate with
//! xwax's C timecoder (see `oracle/README.md`).
//!
//! ```text
//! cargo run --release -p opendj-timecode --example oracle -- signal <format> <scene> > signal.raw
//! cargo run --release -p opendj-timecode --example oracle -- decode <format> <rate> <phono 0|1> <alpha-beta 0|1> < signal.raw
//! ```
//!
//! Signals are interleaved stereo 16-bit native-endian frames at 48 kHz.
//! `decode` prints the same lines as `oracle/harness.c`.

use std::io::{Read, Write};
use std::sync::Arc;

use opendj_timecode::{Decoder, Format, Lookup, Settings, SpeedFilter};

#[path = "../tests/common/scenes.rs"]
mod scenes;
const EVERY: usize = 64;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("signal") => signal(&args[1], &args[2]),
        Some("decode") => decode(&args[1..]),
        _ => {
            eprintln!("usage: oracle signal <format> <scene> | decode <format> <rate> <phono> <alpha-beta>");
            std::process::exit(2);
        }
    }
}

fn signal(format: &str, scene: &str) {
    let format = Format::from_name(format).expect("format");
    let out = scenes::render(format, scene);
    let bytes: Vec<u8> = out.iter().flat_map(|s| s.to_ne_bytes()).collect();
    std::io::stdout().write_all(&bytes).unwrap();
}

fn decode(args: &[String]) {
    let format = Format::from_name(&args[0]).expect("format");
    let mut settings = Settings::new(args[1].parse().unwrap());
    settings.phono = args[2] == "1";
    if args[3] == "1" {
        settings.filter = SpeedFilter::AlphaBeta;
    }
    let mut decoder = Decoder::new(Arc::new(Lookup::build(format)), settings);
    let mut raw = Vec::new();
    std::io::stdin().read_to_end(&mut raw).unwrap();
    let pcm: Vec<i16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_ne_bytes(*b))
        .collect();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    for (i, frame) in pcm.as_chunks::<2>().0.iter().enumerate() {
        decoder.submit_i16(frame);
        let n = i + 1;
        if n % EVERY == 0 {
            let (pos, age) = match decoder.position() {
                Some(p) => (p.ms, p.age),
                None => (-1, 0.0),
            };
            writeln!(out, "{n} {pos} {} {}", fmt(age), fmt(decoder.pitch())).unwrap();
        }
    }
}

/// Formats like C's `%.17g`, so the two outputs can be diffed.
fn fmt(x: f64) -> String {
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let exp = x.abs().log10().floor() as i32;
    if !(-4..17).contains(&exp) {
        let s = format!("{:.16e}", x);
        let (mant, e) = s.split_once('e').unwrap();
        let mant = trim(mant);
        let e: i32 = e.parse().unwrap();
        return format!("{mant}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    let decimals = (16 - exp).max(0) as usize;
    trim(&format!("{:.*}", decimals, x)).to_string()
}

fn trim(s: &str) -> &str {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    }
}
