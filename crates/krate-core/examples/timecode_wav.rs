//! Writes a timecode signal as a WAV file (44.1 kHz, 16-bit stereo, 0 %
//! pitch), to try DVS without a control record: play it from a USB stick on
//! a media player, with key lock off and the pitch fader at 0, into a mixer
//! or interface. The written file is then read back and decoded as a check.
//!
//! ```text
//! cargo run --release -p krate-core --example timecode_wav -- <format> <out.wav> [minutes]
//! ```
//!
//! `minutes` defaults to 5. Run without arguments for the format names.
//! Traktor Scratch MK2 can't be generated.

use std::error::Error;
use std::fs::File;
use std::io::{BufReader, Read};
use std::sync::Arc;

use krate_core::audio::dvs::{Format, Lookup, SignalSettings, Timecode, write_timecode_wav};

const RATE: u32 = 44_100;
/// The WAV header `write_timecode_wav` writes.
const HEADER: u32 = 44;

fn usage() -> Box<dyn Error> {
    let names: Vec<_> = Format::ALL
        .iter()
        .filter(|f| !f.is_traktor_mk2())
        .map(|f| f.name())
        .collect();
    format!(
        "usage: timecode_wav <format> <out.wav> [minutes]\nformats: {}",
        names.join(", ")
    )
    .into()
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(name), Some(path)) = (args.first(), args.get(1)) else {
        return Err(usage());
    };
    let minutes: f64 = args.get(2).map_or(Ok(5.0), |m| m.parse())?;
    let format = Format::from_name(name).ok_or_else(usage)?;
    if format.is_traktor_mk2() {
        return Err("Traktor Scratch MK2 timecode can't be generated".into());
    }
    let length_s = f64::from(format.length()) / f64::from(format.resolution());
    let seconds = (minutes * 60.0).round();
    if !(1.0..=length_s).contains(&seconds) {
        return Err(format!(
            "{} holds at most {:.1} minutes",
            format.name(),
            length_s / 60.0
        )
        .into());
    }

    let lookup = Arc::new(Lookup::build(format));
    write_timecode_wav(std::path::Path::new(path), format, seconds as u32)?;
    verify(path, lookup, seconds as u32)?;

    let safe_s = f64::from(format.safe()) / f64::from(format.resolution());
    println!(
        "{path}: {} for {:.1} min (a deck treats {:.1} min on as the record's end)",
        format.description(),
        seconds / 60.0,
        safe_s / 60.0
    );
    Ok(())
}

/// Decodes the file as a deck would, checking speed and position all along.
fn verify(path: &str, lookup: Arc<Lookup>, seconds: u32) -> Result<(), Box<dyn Error>> {
    let mut file = BufReader::new(File::open(path)?);
    let mut header = [0u8; HEADER as usize];
    file.read_exact(&mut header)?;

    let mut timecode = Timecode::new(lookup, RATE, SignalSettings::default());
    let mut bytes = [0u8; 4 * 441]; // 10 ms
    let mut frames = [[0.0f32; 2]; 441];
    let (mut worst_ms, mut worst_speed) = (0.0f64, 0.0f64);
    let blocks = u64::from(seconds) * 100;
    for block in 1..=blocks {
        file.read_exact(&mut bytes)?;
        for (frame, b) in frames.iter_mut().zip(bytes.as_chunks::<4>().0) {
            frame[0] = f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0;
            frame[1] = f32::from(i16::from_le_bytes([b[2], b[3]])) / 32768.0;
        }
        timecode.submit(&frames);
        // Give the decoder its first half second to lock on.
        if block <= 50 {
            continue;
        }
        let reading = timecode.reading();
        let want = block as f64 * 10.0;
        let got = reading
            .position_ms
            .ok_or_else(|| format!("no position at {want} ms"))?;
        worst_ms = worst_ms.max((got - want).abs());
        worst_speed = worst_speed.max((reading.speed - 1.0).abs());
    }
    if file.read(&mut bytes)? != 0 {
        return Err("the file is longer than expected".into());
    }
    println!(
        "decoded {seconds} s: position off by at most {worst_ms:.2} ms, speed by {:.4} %",
        worst_speed * 100.0
    );
    if worst_ms > 3.0 || worst_speed > 0.005 {
        return Err("the file does not decode accurately".into());
    }
    Ok(())
}
