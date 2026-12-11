//! Listens to a timecode input and prints what arrives, to check the wiring
//! without the app.
//!
//! ```text
//! cargo run --release -p krate-core --example dvs_monitor
//! cargo run --release -p krate-core --example dvs_monitor -- "X1700" 1/2 serato_2a
//! ```
//!
//! Without arguments it lists the input devices. With them it takes a device
//! (part of its name, or its id), a channel pair (default 1/2) and a format
//! (default serato_2a), and prints until stopped with Ctrl+C. On macOS the
//! microphone permission is the terminal's.

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use krate_core::audio::dvs::{Format, Lookup, SignalSettings, Timecode};
use krate_core::audio::dvs_input::{self, InputDevice};

fn list(devices: &[InputDevice]) {
    if devices.is_empty() {
        println!("no audio inputs found");
    }
    for d in devices {
        let default = if d.is_default {
            " (system default)"
        } else {
            ""
        };
        println!(
            "{} - {} channels{default}\n    id: {}",
            d.name, d.channels, d.id
        );
    }
    let formats: Vec<_> = Format::ALL.iter().map(|f| f.name()).collect();
    println!("\nformats: {}", formats.join(", "));
    println!("usage: dvs_monitor [device] [pair, e.g. 3/4] [format]");
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let devices = dvs_input::input_devices();
    let Some(wanted) = args.first() else {
        list(&devices);
        return Ok(());
    };
    let device = devices
        .iter()
        .find(|d| d.id == *wanted)
        .or_else(|| {
            let part = wanted.to_lowercase();
            devices
                .iter()
                .find(|d| d.name.to_lowercase().contains(&part))
        })
        .ok_or("no input device by that name (run without arguments for the list)")?;
    // "3/4" and "3" both mean the pair starting at channel 3.
    let first: u32 = args
        .get(1)
        .map_or("1", |p| p.split('/').next().unwrap_or(p))
        .parse()?;
    let pair = first.saturating_sub(1) / 2;
    let format = args
        .get(2)
        .map_or(Some(Format::SeratoA), |f| Format::from_name(f))
        .ok_or("unknown format")?;

    println!("building the {} position table…", format.name());
    let lookup = Arc::new(Lookup::build(format));
    let capture = dvs_input::open(&device.id, &[Some(pair)], 0, 256, std::thread::current())?;
    let ring = capture.rings[0]
        .clone()
        .ok_or("the device doesn't have those channels")?;
    println!(
        "{}: channels {}/{} of {}, {} Hz, buffer {}",
        device.name,
        2 * pair + 1,
        2 * pair + 2,
        capture.channels,
        capture.sample_rate,
        capture
            .buffer
            .map_or("device's own".to_string(), |b| format!("{b} frames")),
    );
    let mut timecode = Timecode::new(lookup, capture.sample_rate, SignalSettings::default());
    let mut frames = Vec::new();
    let mut printed = Instant::now();
    let (mut peak, mut count, mut zero) = ([0.0f32; 2], 0usize, true);
    loop {
        std::thread::park_timeout(Duration::from_millis(50));
        if let Some(e) = capture.error() {
            return Err(e.into());
        }
        frames.clear();
        ring.drain_into(&mut frames);
        timecode.submit(&frames);
        count += frames.len();
        for [l, r] in &frames {
            peak = [peak[0].max(l.abs()), peak[1].max(r.abs())];
            zero &= *l == 0.0 && *r == 0.0;
        }
        if printed.elapsed() < Duration::from_millis(250) {
            continue;
        }
        let reading = timecode.reading();
        let db = |v: f32| (20.0 * v.log10()).max(-120.0);
        let position = reading.position_ms.map_or("    --".to_string(), |ms| {
            format!("{:>3}:{:05.2}", (ms / 60_000.0) as u32, ms / 1000.0 % 60.0)
        });
        let note = if count == 0 {
            "  no frames arriving"
        } else if zero {
            "  all zeros: nothing playing, or no microphone permission"
        } else {
            ""
        };
        println!(
            "L {:>6.1} dB  R {:>6.1} dB  decoder {:>6.1} dB  speed {:>7.1} %  position {position}{note}",
            db(peak[0]),
            db(peak[1]),
            reading.level_db.max(-120.0),
            reading.speed * 100.0,
        );
        (peak, count, zero) = ([0.0; 2], 0, true);
        printed = Instant::now();
    }
}
