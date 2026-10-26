//! Duplicate songs in a copy of a real OpenCrate library (`KRATE_DB`, never
//! the live one): what is found, and a merge of the certain ones:
//! `KRATE_DB=<copy> cargo test -p krate-core --test merge_real -- --ignored --nocapture`.

use std::path::PathBuf;

use krate_core::library::{Library, Merge};
use krate_core::songs::Certainty;

#[test]
#[ignore]
fn duplicates_in_a_copy_of_a_real_library_merge_cleanly() {
    let Some(db) = std::env::var_os("KRATE_DB").map(PathBuf::from) else {
        return;
    };
    let mut lib = Library::open(&db).unwrap();
    // The library has no duplicates: make one, a second copy of a real song
    // (another place, in a playlist of its own).
    let mut copy = lib.own_parsed().unwrap().tracks[0].1.clone();
    copy.location.push_str(".copy.mp3");
    lib.own_add(&[copy], Some("Merge test")).unwrap();
    let groups = lib.own_duplicates().unwrap();
    assert_eq!(groups.len(), 1);
    eprintln!("{} duplicate groups", groups.len());
    for g in groups.iter().take(12) {
        eprintln!(
            "  {:?}: {} copies, keep {} ({})",
            g.certainty,
            g.tracks.len(),
            g.keep,
            g.tracks[0].title
        );
        for t in &g.tracks {
            eprintln!(
                "     #{} {} exists={} lists={}",
                t.id, t.location, t.exists, t.playlists
            );
        }
    }
    let count = |db: &PathBuf| -> i64 {
        rusqlite::Connection::open(db)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
            .unwrap()
    };
    let before = count(&db);
    let merges: Vec<Merge> = groups
        .iter()
        .filter(|g| g.certainty == Certainty::Sure)
        .map(|g| Merge {
            keep: g.keep,
            remove: g
                .tracks
                .iter()
                .map(|t| t.id)
                .filter(|&i| i != g.keep)
                .collect(),
        })
        .collect();
    let report = lib.merge_own_duplicates(&merges).unwrap();
    eprintln!("{report:?}");
    let after = count(&db);
    eprintln!("tracks {before} -> {after}");
    let check: String = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    assert_eq!(before - after, report.removed as i64);
}
