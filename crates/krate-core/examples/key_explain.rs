//! Why did a track get its key? Prints the pitch-class strengths and the
//! best-fitting keys.  cargo run --release -p krate-core --example key_explain -- <file>
use krate_core::analysis::key;

const NAMES: [&str; 24] = [
    "A", "Am", "Bb", "Bbm", "B", "Bm", "C", "Cm", "Db", "Dbm", "D", "Dm", "Eb", "Ebm", "E", "Em",
    "F", "Fm", "F#", "F#m", "G", "Gm", "Ab", "Abm",
];
const CLASSES: [&str; 12] = [
    "A", "Bb", "B", "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab",
];

fn main() -> krate_core::Result<()> {
    let path = std::env::args()
        .nth(1)
        .expect("usage: key_explain <audio file>");
    let audio = krate_core::audio::decode::decode(std::path::Path::new(&path))?;
    let Some((scores, classes)) = key::explain(&audio.samples, audio.sample_rate) else {
        println!("no key (silence or too short)");
        return Ok(());
    };
    let top = classes.iter().cloned().fold(0.0, f64::max);
    println!("pitch classes (strongest = 100):");
    for (n, v) in CLASSES.iter().zip(classes) {
        println!(
            "  {n:<3} {:>5.1} {}",
            v / top * 100.0,
            "#".repeat((v / top * 40.0) as usize)
        );
    }
    let mut ranked: Vec<_> = NAMES.iter().zip(scores).collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    println!("best keys:");
    for (n, s) in ranked.iter().take(6) {
        println!("  {n:<4} {s:.3}");
    }
    Ok(())
}
