//! How fast is analysis with N workers, and how much memory do they use?
//! (developer tool, not shipped; reads audio files, changes nothing)
//!
//! ```sh
//! cargo build --release -p krate-beats
//! cargo run --release -p krate-core --example analysis_workers -- \
//!     test-libraries/bench/rekordbox.jsonl target/release/krate-beats \
//!     test-libraries/bench/beat_this_small0.onnx 12 1,2,4,6,10
//! ```
//! Arguments: reference file (its track locations are used), the module
//! program, the model, how many tracks, and the worker counts to try.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use krate_core::analysis::analyse::{ModuleModel, analyse};
use krate_core::analysis::bench;

/// Total resident memory (MB) of every running `krate-beats` process.
fn module_memory_mb() -> f64 {
    let out = Command::new("ps")
        .args(["-axo", "rss=,comm="])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    out.lines()
        .filter(|l| l.contains("krate-beats"))
        .filter_map(|l| l.split_whitespace().next()?.parse::<f64>().ok())
        .sum::<f64>()
        / 1024.0
}

fn main() -> krate_core::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 6 {
        eprintln!(
            "usage: analysis_workers <reference.jsonl> <program> <model> <tracks> <1,2,4,...>"
        );
        std::process::exit(2);
    }
    let reference = bench::read_jsonl(BufReader::new(File::open(&a[1])?))?;
    let count: usize = a[4].parse().unwrap_or(12);
    let tracks: Vec<&str> = reference
        .iter()
        .map(|t| t.location.as_str())
        .filter(|l| Path::new(l).is_file())
        .take(count)
        .collect();
    println!(
        "{} tracks, machine has {} logical cores",
        tracks.len(),
        std::thread::available_parallelism().map_or(0, |n| n.get())
    );
    for workers in a[5].split(',').filter_map(|w| w.parse::<usize>().ok()) {
        let next = AtomicUsize::new(0);
        let finished = AtomicBool::new(false);
        let peak = Mutex::new(0f64);
        let started = Instant::now();
        std::thread::scope(|s| {
            // Sample the processes' memory while they run.
            s.spawn(|| {
                while !finished.load(Ordering::SeqCst) {
                    let now = module_memory_mb();
                    if let Ok(mut p) = peak.lock() {
                        *p = p.max(now);
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
            std::thread::scope(|workers_scope| {
                for _ in 0..workers {
                    workers_scope.spawn(|| {
                        let Ok(mut model) =
                            ModuleModel::start(Path::new(&a[2]), Some(Path::new(&a[3])))
                        else {
                            eprintln!("module didn't start");
                            return;
                        };
                        loop {
                            let i = next.fetch_add(1, Ordering::SeqCst);
                            let Some(path) = tracks.get(i) else { break };
                            if let Err(e) = analyse(Path::new(path), &mut model) {
                                eprintln!("  skipped: {e}");
                            }
                        }
                    });
                }
            });
            finished.store(true, Ordering::SeqCst);
        });
        let secs = started.elapsed().as_secs_f64();
        println!(
            "{workers:>2} worker(s): {secs:>6.1} s total, {:>5.1} s per track, analysis processes peaked at {:>6.0} MB",
            secs / tracks.len().max(1) as f64,
            peak.lock().map(|p| *p).unwrap_or(0.0)
        );
    }
    Ok(())
}
