//! Reads the copy of a real Engine Library in `test-libraries/engine/`
//! (git ignored), and cross-checks it against the Rekordbox XML export of
//! the same collection where both exist. Skipped when absent.

use std::collections::HashMap;
use std::path::PathBuf;

use krate_core::parsers::{engine_dj, rekordbox_xml};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries")
}

#[test]
fn real_engine_library_parses_read_only() {
    let dir = root().join("engine");
    let db = engine_dj::database_path(&dir);
    if !db.is_file() {
        eprintln!("no Engine fixture, skipping");
        return;
    }
    let before = std::fs::read(&db).unwrap();
    let parsed = engine_dj::parse(&dir).unwrap();
    assert_eq!(std::fs::read(&db).unwrap(), before, "m.db was modified");

    let cues: usize = parsed.tracks.iter().map(|(_, t)| t.cues.len()).sum();
    let hot: usize = parsed
        .tracks
        .iter()
        .flat_map(|(_, t)| &t.cues)
        .filter(|c| c.slot.is_some())
        .count();
    let loops: usize = parsed.tracks.iter().map(|(_, t)| t.loops.len()).sum();
    let grids = parsed
        .tracks
        .iter()
        .filter(|(_, t)| !t.beatgrid.is_empty())
        .count();
    eprintln!(
        "engine: {} tracks, {} top-level nodes, {cues} cues ({hot} hot), {loops} loops, {grids} beatgridded",
        parsed.tracks.len(),
        parsed.playlists.len()
    );

    // Cross-check against the XML export, matching tracks by file name
    // (the Engine copy may live at a different absolute path).
    let xml = root().join("rekordbox/library_2026-09-18.xml");
    if !xml.is_file() {
        return;
    }
    let rb = rekordbox_xml::parse_file(&xml).unwrap();
    let file_name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let rb_by_name: HashMap<String, _> = rb
        .tracks
        .iter()
        .map(|(_, t)| (file_name(&t.location), t))
        .collect();

    let (mut matched, mut key_same, mut key_both, mut bpm_close) = (0, 0, 0, 0);
    let (mut hot_rb, mut hot_same) = (0, 0);
    for (_, e) in &parsed.tracks {
        let Some(r) = rb_by_name.get(&file_name(&e.location)) else {
            continue;
        };
        matched += 1;
        if let (Some(a), Some(b)) = (&e.musical_key, &r.musical_key) {
            key_both += 1;
            if a == b {
                key_same += 1;
            } else {
                eprintln!("  key differs: {} engine={a} rekordbox={b}", e.title);
            }
        }
        if let (Some(a), Some(b)) = (e.bpm, r.bpm)
            && (a - b).abs() < 0.05
        {
            bpm_close += 1;
        }
        for rc in r.cues.iter().filter(|c| c.slot.is_some()) {
            hot_rb += 1;
            if e.cues
                .iter()
                .any(|ec| ec.slot == rc.slot && (ec.position_ms - rc.position_ms).abs() < 5.0)
            {
                hot_same += 1;
            } else {
                eprintln!(
                    "  hot cue {:?} at {} ms missing in engine for {}",
                    rc.slot, rc.position_ms, e.title
                );
            }
        }
    }
    eprintln!(
        "vs xml: {matched} matched, keys {key_same}/{key_both} equal, bpm close {bpm_close}, hot cues {hot_same}/{hot_rb} equal"
    );
}
