//! Analysis benchmark on the command line (developer tool, not shipped).
//!
//! ```sh
//! # The reference: a library's grids, keys and tempos (a copy, never the
//! # live library), one JSON object per track.
//! cargo run --release -p krate-core --example analysis_bench -- \
//!     reference test-libraries/rekordbox-db-current/master.db test-libraries/bench/rekordbox.jsonl
//!
//! # Any library can be a candidate too (e.g. Engine DJ's analysis). An
//! # Engine library's paths are relative to its folder: for a copy, say
//! # where the original is so they point at the music.
//! cargo run --release -p krate-core --example analysis_bench -- \
//!     reference test-libraries/engine test-libraries/bench/engine.jsonl \
//!     --original ~/Music/"Engine Library"
//!
//! # Score a candidate (same format) against the reference; --worst N
//! # lists the N tracks with the lowest beat F-measure.
//! cargo run --release -p krate-core --example analysis_bench -- \
//!     score test-libraries/bench/rekordbox.jsonl test-libraries/bench/engine.jsonl --worst 10
//! ```
//!
//! # An analyser's raw beats → DJ grids (`analysis::grid`); --refine moves
//! # each grid onto the kick drum (decodes every track; uses half the cores):
//! cargo run --release -p krate-core --example analysis_bench -- \
//!     grid test-libraries/bench/beat_this-beats.jsonl test-libraries/bench/beat_this-refined.jsonl --refine
//!
//! A library path is a Rekordbox `master.db`, a Rekordbox `.xml`, or an
//! Engine DJ `Engine Library` folder.

use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;

use krate_core::analysis::bench;
use krate_core::parsers::{self, SourceSpec};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("reference") if args.len() == 3 || args.len() == 5 && args[3] == "--original" => {
            reference(&args[1], &args[2], args.get(4).map(String::as_str))
        }
        Some("grid") if args.len() >= 3 => {
            grids(&args[1], &args[2], args.iter().any(|a| a == "--refine"))
        }
        Some("score") if args.len() >= 3 => {
            let worst = args
                .iter()
                .position(|a| a == "--worst")
                .and_then(|i| args.get(i + 1))
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            score(&args[1], &args[2], worst)
        }
        _ => {
            eprintln!(
                "usage: analysis_bench reference <library> <out.jsonl> [--original <path>]\n       \
                 analysis_bench grid <raw.jsonl> <out.jsonl> [--refine]\n       \
                 analysis_bench score <reference.jsonl> <estimate.jsonl> [--worst N]"
            );
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn reference(library: &str, out: &str, original: Option<&str>) -> krate_core::Result<()> {
    let path = Path::new(library);
    let spec = if path.is_dir() {
        SourceSpec::EngineDj {
            path: Some(library.into()),
        }
    } else if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
    {
        SourceSpec::RekordboxXml {
            path: library.into(),
        }
    } else {
        SourceSpec::RekordboxDb {
            path: Some(library.into()),
        }
    };
    let parsed = parsers::load(&spec)?;
    let mut analyses = bench::from_library(&parsed);
    // Paths that resolved inside the copy's folder: as in the original's.
    if let (Some(copy), Some(original)) = (
        path.parent().map(|p| p.to_string_lossy().into_owned()),
        original.and_then(|o| {
            Path::new(o)
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
        }),
    ) {
        for a in &mut analyses {
            if let Some(rest) = a.location.strip_prefix(&copy) {
                a.location = format!("{original}{rest}");
            }
        }
    }
    if let Some(dir) = Path::new(out).parent() {
        std::fs::create_dir_all(dir)?;
    }
    bench::write_jsonl(&mut BufWriter::new(File::create(out)?), &analyses)?;
    let keys = analyses.iter().filter(|a| a.key.is_some()).count();
    println!(
        "{} of {} tracks have a beatgrid ({keys} with a key) → {out}",
        analyses.len(),
        parsed.tracks.len()
    );
    Ok(())
}

fn score(reference: &str, estimate: &str, worst: usize) -> krate_core::Result<()> {
    let reference = bench::read_jsonl(BufReader::new(File::open(reference)?))?;
    let estimate = bench::read_jsonl(BufReader::new(File::open(estimate)?))?;
    let scores = bench::score(&reference, &estimate);
    print!("{}", bench::report(&scores, reference.len()));
    if worst > 0 {
        let mut by_f: Vec<&bench::TrackScore> =
            scores.iter().filter(|s| s.beats.is_some()).collect();
        by_f.sort_by(|a, b| {
            let f = |s: &bench::TrackScore| s.beats.as_ref().map_or(0.0, |b| b.f_measure);
            f(a).total_cmp(&f(b))
        });
        println!("\nLowest beat F-measure:");
        for s in by_f.into_iter().take(worst) {
            let f = s.beats.as_ref().map_or(0.0, |b| b.f_measure);
            let bpm = |b: Option<f64>| b.map_or("-".into(), |b| format!("{b:.2}"));
            let name = Path::new(&s.location)
                .file_name()
                .map_or(s.location.clone(), |n| n.to_string_lossy().into_owned());
            println!(
                "  F {f:.3}  BPM {} vs {}  {name}",
                bpm(s.reference_bpm),
                bpm(s.estimated_bpm)
            );
        }
    }
    Ok(())
}

fn grids(raw: &str, out: &str, refine: bool) -> krate_core::Result<()> {
    use krate_core::analysis::grid;
    use std::sync::Mutex;

    let raw = bench::read_jsonl(BufReader::new(File::open(raw)?))?;
    let results: Mutex<Vec<bench::TrackAnalysis>> = Mutex::new(Vec::new());
    let next = Mutex::new(0usize);
    let workers = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(1));
    let started = std::time::Instant::now();
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = {
                        let mut n = next.lock().expect("lock");
                        *n += 1;
                        *n - 1
                    };
                    let Some(a) = raw.get(i) else { break };
                    let Some(mut line) = grid::fit(&a.beats) else {
                        continue;
                    };
                    if refine {
                        match krate_core::audio::decode::decode(Path::new(&a.location)) {
                            Ok(audio) => {
                                let onsets = grid::kick_onsets(&audio.samples, audio.sample_rate);
                                line = grid::refine(&line, &onsets);
                            }
                            Err(e) => eprintln!("  not refined, {e}: {}", a.location),
                        }
                    }
                    let beats = line.beats();
                    let downbeats = grid::bar_phase(&line, &a.downbeats)
                        .map(|p| beats.iter().skip(p).step_by(4).copied().collect())
                        .unwrap_or_default();
                    results.lock().expect("lock").push(bench::TrackAnalysis {
                        location: a.location.clone(),
                        bpm: Some(line.bpm()),
                        beats,
                        downbeats,
                        key: a.key.clone(),
                    });
                }
            });
        }
    });
    let results = results.into_inner().expect("lock");
    bench::write_jsonl(&mut BufWriter::new(File::create(out)?), &results)?;
    println!(
        "{} grids in {:.0} s ({workers} workers) → {out}",
        results.len(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
