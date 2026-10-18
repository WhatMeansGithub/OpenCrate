//! Checks the MP3 offset rule against the real library: for every MP3 in
//! both the Rekordbox XML export and the Engine DJ copy, the Engine beatgrid
//! should equal the Rekordbox one shifted by the predicted offset.
//! Needs `test-libraries/` and the audio files; skipped otherwise.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use krate_core::audio::mp3;
use krate_core::parsers::{engine_dj, rekordbox_xml};

#[test]
fn offset_rule_matches_engine_on_real_mp3s() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries");
    let xml = root.join("rekordbox/library_2026-09-18.xml");
    if !xml.is_file() || !engine_dj::database_path(&root.join("engine")).is_file() {
        eprintln!("fixtures missing, skipping");
        return;
    }
    let rb = rekordbox_xml::parse_file(&xml).unwrap();
    let engine = engine_dj::parse(&root.join("engine")).unwrap();
    let name = |p: &str| {
        Path::new(p)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    };
    let engine_by_name: HashMap<_, _> = engine
        .tracks
        .iter()
        .filter_map(|(_, t)| Some((name(&t.location)?, t)))
        .collect();

    let (mut checked, mut ok) = (0, 0);
    for (_, r) in &rb.tracks {
        if !r.location.to_lowercase().ends_with(".mp3") {
            continue;
        }
        let (Some(e), Some(rg)) = (
            name(&r.location).and_then(|n| engine_by_name.get(&n)),
            r.beatgrid.first(),
        ) else {
            continue;
        };
        let (Some(eg), Some(rate)) = (e.beatgrid.first(), e.sample_rate_hz) else {
            continue;
        };
        let Ok(Some(start)) = mp3::inspect(Path::new(&r.location)) else {
            continue;
        };
        let predicted_ms =
            rg.position_ms - mp3::rekordbox_to_engine_offset_samples(&start) / rate as f64 * 1000.0;
        let beat = 60_000.0 / eg.bpm;
        let mut diff = (eg.position_ms - predicted_ms).rem_euclid(beat);
        if diff > beat / 2.0 {
            diff -= beat;
        }
        checked += 1;
        if diff.abs() < 1.0 {
            ok += 1;
        }
    }
    eprintln!("mp3 offset rule: {ok}/{checked} within 1 ms");
    if checked > 0 {
        assert!(ok * 100 >= checked * 95, "rule fits only {ok}/{checked}");
    }
}
