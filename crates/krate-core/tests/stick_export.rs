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
    let seen = std::sync::Mutex::new(Vec::new());
    let done = stick::export(&first, &backups, |p| seen.lock().unwrap().push(p.clone())).unwrap();
    assert_eq!(done.summary.tracks, 3);
    // Progress names each track's playlist and counts the copied bytes.
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(
        seen.iter()
            .all(|p| p.copied && p.playlists == [dnb.clone()]),
        "{seen:?}"
    );
    assert!(seen.last().unwrap().bytes > 0);
    assert!(done.onelibrary, "{:?}", done.onelibrary_error);
    assert!(
        done.backup_dir.is_none(),
        "an empty stick has nothing to back up"
    );

    // A second export keeps DnB Jungle (re-exported) and backs up first.
    let second = stick::plan(&lib, &analysis, &usb, std::slice::from_ref(&house)).unwrap();
    assert_eq!(second.summary.kept_from_stick, std::slice::from_ref(&dnb));
    assert!(second.summary.dropped_from_stick.is_empty());
    let again = std::sync::Mutex::new(Vec::new());
    let done = stick::export(&second, &backups, |p| again.lock().unwrap().push(p.clone())).unwrap();
    assert!(done.backup_dir.is_some());
    // DnB Jungle's files were on the stick already: not copied again.
    assert!(
        again
            .into_inner()
            .unwrap()
            .iter()
            .filter(|p| p.playlists == [dnb.clone()])
            .all(|p| !p.copied)
    );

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

    // Engine DJ on the same stick: an (empty) Engine Library gets the
    // playlists, its tracks pointing at the music the Rekordbox export
    // copied (one copy of each file on the stick).
    let engine_fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/engine/Database2");
    if !engine_fixture.join("m.db").is_file() {
        return;
    }
    let db2 = stick::engine_dir(&usb).join("Database2");
    std::fs::create_dir_all(&db2).unwrap();
    std::fs::copy(engine_fixture.join("m.db"), db2.join("m.db")).unwrap();
    rusqlite::Connection::open(db2.join("m.db"))
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             DELETE FROM PlaylistEntity; DELETE FROM PreparelistEntity; DELETE FROM PerformanceData;
             DELETE FROM Track; DELETE FROM Playlist; DELETE FROM Smartlist; DELETE FROM Pack;
             DELETE FROM AlbumArt; DELETE FROM sqlite_sequence;",
        )
        .unwrap();
    assert!(stick::has_engine(&usb));
    let both = stick::plan(&lib, &analysis, &usb, std::slice::from_ref(&house)).unwrap();
    let done = stick::export_engine(
        &lib,
        &both,
        std::slice::from_ref(&house),
        &backups,
        false,
        |_| {},
    )
    .unwrap();
    assert_eq!(done.tracks_added.len(), 10);
    assert_eq!(
        done.playlists_created.len(),
        2,
        "folder + playlist: {:?}",
        done.playlists_created
    );
    let engine = krate_core::parsers::engine_dj::parse(&stick::engine_dir(&usb)).unwrap();
    let contents = usb.join("Contents");
    assert!(
        engine
            .tracks
            .iter()
            .all(|(_, t)| t.location.starts_with(contents.to_str().unwrap())),
        "Engine's tracks are the stick's copies"
    );
}
