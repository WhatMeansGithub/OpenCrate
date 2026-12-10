//! Prints the fake-lossless verdict for audio files (read-only).
//! `cargo run --release -p krate-core --example lossless_check -- file...`

use krate_core::audio::{decode, spectrum};
use std::path::Path;

fn main() {
    for arg in std::env::args().skip(1) {
        let name = Path::new(&arg)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match decode::decode(Path::new(&arg)) {
            Ok(a) => {
                let r = spectrum::cutoff(&a.samples, a.sample_rate);
                match r.cutoff_hz {
                    Some(hz) => println!(
                        "{:?}\t{:.1} kHz (-{:.0} dB)\t{}\t{}",
                        r.verdict,
                        hz / 1000.0,
                        r.drop_db,
                        spectrum::guess_source(hz),
                        name
                    ),
                    None => println!("{:?}\t-\t\t{}", r.verdict, name),
                }
            }
            Err(e) => println!("error\t{e}\t{name}"),
        }
    }
}
