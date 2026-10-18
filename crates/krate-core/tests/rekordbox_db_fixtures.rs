//! Reads the copy of a real Rekordbox `master.db` in
//! `test-libraries/rekordbox-db/` (git ignored). Skipped when absent.

use std::path::PathBuf;

use krate_core::parsers::rekordbox_db::{self, Location};

fn fixture() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../test-libraries/rekordbox-db/master.db");
    p.is_file().then_some(p)
}

#[test]
fn real_master_db_parses_without_touching_the_file() {
    let Some(path) = fixture() else {
        eprintln!("no master.db fixture, skipping");
        return;
    };
    let before = std::fs::read(&path).unwrap();
    let modified_before = std::fs::metadata(&path).unwrap().modified().unwrap();

    let parsed = rekordbox_db::parse(&Location::from_db_path(&path)).unwrap();

    // The safety guarantee: the source file is byte-for-byte unchanged and
    // no SQLite side files appeared next to it.
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified_before
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut side = path.clone().into_os_string();
        side.push(suffix);
        assert!(!PathBuf::from(side).exists(), "{suffix} file created");
    }

    assert!(!parsed.tracks.is_empty());
    let cues: usize = parsed.tracks.iter().map(|(_, t)| t.cues.len()).sum();
    let loops: usize = parsed.tracks.iter().map(|(_, t)| t.loops.len()).sum();
    let colored = parsed
        .tracks
        .iter()
        .flat_map(|(_, t)| &t.cues)
        .filter(|c| c.color.is_some())
        .count();
    let grids = parsed
        .tracks
        .iter()
        .filter(|(_, t)| !t.beatgrid.is_empty())
        .count();
    eprintln!(
        "master.db: {} tracks, {} top-level playlist nodes, {cues} cues ({colored} coloured), {loops} loops, {grids} beatgridded",
        parsed.tracks.len(),
        parsed.playlists.len()
    );
}
