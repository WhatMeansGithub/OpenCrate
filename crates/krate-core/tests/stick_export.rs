//! USB stick export on a copy of a real Rekordbox library
//! (`test-libraries/rekordbox-db-current`, with its analysis files) into a
//! temporary folder standing in for a stick. Copies real audio (a few
//! hundred MB), so it runs on demand:
//! `cargo test -p krate-core --test stick_export -- --ignored`.

use std::path::PathBuf;

use krate_core::convert::stick;
use krate_core::parsers::{rekordbox_db, rekordbox_pdb, rekordbox_usb};
use krate_core::sync::playlists::snapshot;

#[test]
#[ignore]
fn exports_to_a_stick_and_keeps_its_playlists() {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/rekordbox-db-current");
    if !dir.join("master.db").is_file() {
        eprintln!("no fixture, skipping");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(dir.join("master.db"), &db).unwrap();
    // Read with its analysis files (grids), as the app does.
    let analysis = dir.join("share");
    let lib = rekordbox_db::parse(&rekordbox_db::Location {
        db_path: db.clone(),
        analysis_root: analysis.clone(),
    })
    .unwrap();
    let usb = tmp.path().join("stick");
    std::fs::create_dir_all(&usb).unwrap();
    let backups = tmp.path().join("backups");

    let dnb = "Imported Playlists / DnB Jungle".to_string();
    let house = "Imported Playlists / House".to_string();
    let first = stick::plan(&lib, &analysis, &usb, std::slice::from_ref(&dnb)).unwrap();
    assert_eq!(first.summary.playlists, std::slice::from_ref(&dnb));
    assert!(
        first.summary.skipped.is_empty(),
        "{:?}",
        first.summary.skipped
    );
    let done = stick::export(first, &backups, |_, _| {}).unwrap();
    assert_eq!(done.summary.tracks, 3);
    assert!(done.onelibrary, "{:?}", done.onelibrary_error);
    assert!(
        done.backup_dir.is_none(),
        "an empty stick has nothing to back up"
    );

    // A second export keeps DnB Jungle (re-exported) and backs up first.
    let second = stick::plan(&lib, &analysis, &usb, std::slice::from_ref(&house)).unwrap();
    assert_eq!(second.summary.kept_from_stick, std::slice::from_ref(&dnb));
    assert!(second.summary.dropped_from_stick.is_empty());
    let done = stick::export(second, &backups, |_, _| {}).unwrap();
    assert!(done.backup_dir.is_some());

    // Both formats read back with both playlists.
    for (name, back) in [
        ("OneLibrary", rekordbox_usb::parse(&usb).unwrap()),
        ("export.pdb", rekordbox_pdb::parse(&usb).unwrap()),
    ] {
        let lists: Vec<String> = snapshot(&back)
            .into_iter()
            .filter(|(_, e)| !e.folder)
            .map(|(p, _)| p)
            .collect();
        assert_eq!(lists, [dnb.clone(), house.clone()], "{name}");
        assert!(back.tracks.len() >= 13, "{name}: {}", back.tracks.len());
    }
}
