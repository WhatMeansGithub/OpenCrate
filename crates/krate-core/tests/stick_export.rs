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
    // The stick's Engine DJ profile is the player's setting, not ours: no
    // export may change or remove it.
    let profile_path = stick::engine_dir(&usb).join("user.profile");
    let profile = b"{\n    \"data\": {}\n}\n";
    std::fs::create_dir_all(profile_path.parent().unwrap()).unwrap();
    std::fs::write(&profile_path, profile).unwrap();

    let dnb = "Imported Playlists / DnB Jungle".to_string();
    let house = "Imported Playlists / House".to_string();
    let first = stick::plan(
        &lib,
        &analysis,
        &usb,
        std::slice::from_ref(&dnb),
        Some(1234567),
    )
    .unwrap();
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
    // The stick names this library and each track's Rekordbox id, so
    // Rekordbox knows them as its own.
    let one =
        rbox::one_library::OneLibrary::new(usb.join("PIONEER/rekordbox/exportLibrary.db")).unwrap();
    let ours: std::collections::HashSet<String> =
        lib.tracks.iter().map(|(id, _)| id.clone()).collect();
    for c in one.get_contents().unwrap() {
        assert_eq!(c.master_db_id, Some(1234567));
        let id = c.master_content_id.unwrap().to_string();
        assert!(ours.contains(&id), "{id} isn't a Rekordbox track id");
    }
    let first_numbers = rekordbox_pdb::stick_numbers(&usb);
    assert_eq!(first_numbers.tracks.len(), 3);

    // A second export keeps DnB Jungle (re-exported) and backs up first.
    let second = stick::plan(
        &lib,
        &analysis,
        &usb,
        std::slice::from_ref(&house),
        Some(1234567),
    )
    .unwrap();
    assert_eq!(second.summary.kept_from_stick, std::slice::from_ref(&dnb));
    assert!(second.summary.dropped_from_stick.is_empty());
    assert!(second.summary.stick_only_songs.is_empty());
    // A song taken out of DnB Jungle on the computer (and gone from the
    // library) after it went on the stick: the preview names the playlist
    // and the count instead of refusing; writing needs the user's say-so.
    let mut fewer = lib.clone();
    fn drop_first(nodes: &mut [krate_core::model::PlaylistNode], path: &[&str]) -> Option<usize> {
        use krate_core::model::PlaylistNode as N;
        for n in nodes {
            match n {
                N::Folder { name, children } if name == path[0] && path.len() > 1 => {
                    return drop_first(children, &path[1..]);
                }
                N::Playlist { name, tracks } if name == path[0] && path.len() == 1 => {
                    return Some(tracks.remove(0));
                }
                _ => {}
            }
        }
        None
    }
    let gone = drop_first(&mut fewer.playlists, &["Imported Playlists", "DnB Jungle"]).unwrap();
    // Gone from the library too: an unrelated file stands in its place.
    fewer.tracks[gone].1.location = "/nowhere/removed.mp3".into();
    fewer.tracks[gone].1.title = "Removed".into();
    fewer.tracks[gone].1.file_size_bytes = Some(1);
    let at_risk = stick::plan(
        &fewer,
        &analysis,
        &usb,
        std::slice::from_ref(&house),
        Some(1234567),
    )
    .unwrap();
    assert_eq!(at_risk.summary.stick_only_songs, vec![(dnb.clone(), 1)]);
    let again = std::sync::Mutex::new(Vec::new());
    let done = stick::export(&second, &backups, |p| again.lock().unwrap().push(p.clone())).unwrap();
    // Tracks and playlists already on the stick keep their numbers.
    let second_numbers = rekordbox_pdb::stick_numbers(&usb);
    for (path, n) in &first_numbers.tracks {
        assert_eq!(second_numbers.tracks.get(path), Some(n), "{path}");
    }
    for (path, n) in &first_numbers.playlists {
        assert_eq!(second_numbers.playlists.get(path), Some(n), "{path}");
    }
    assert!(second_numbers.tracks.len() > 3);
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
    let both = stick::plan(&lib, &analysis, &usb, std::slice::from_ref(&house), None).unwrap();
    let done = stick::export_engine(
        &lib,
        &both,
        std::slice::from_ref(&house),
        &backups,
        false,
        &|_, _| {},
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

    // Exporting again adds nothing: the preview says so, and so does the export.
    let again = stick::plan(&lib, &analysis, &usb, std::slice::from_ref(&house), None).unwrap();
    assert_eq!(
        stick::engine_preview(&lib, &again, std::slice::from_ref(&house)).new_tracks,
        0
    );

    // Engine DJ's own copy of a song under another path (as its own export
    // makes, in Engine Library/Music) is reused, not added a second time.
    let m = rusqlite::Connection::open(db2.join("m.db")).unwrap();
    let (id, rel): (i64, String) = m
        .query_row("SELECT id, path FROM Track ORDER BY id LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    let from = stick::engine_dir(&usb).join(&rel);
    let copy = stick::engine_dir(&usb).join("Music/own copy.aiff");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(&from, &copy).unwrap();
    m.execute(
        "UPDATE Track SET path = 'Music/own copy.aiff' WHERE id = ?1",
        [id],
    )
    .unwrap();
    drop(m);
    let preview = stick::engine_preview(&lib, &again, std::slice::from_ref(&house));
    assert_eq!(
        preview.new_tracks, 0,
        "the song is matched to Engine DJ's own copy"
    );
    let done = stick::export_engine(
        &lib,
        &again,
        std::slice::from_ref(&house),
        &backups,
        false,
        &|_, _| {},
        |_| {},
    )
    .unwrap();
    assert!(done.tracks_added.is_empty(), "{:?}", done.tracks_added);
    assert_eq!(
        std::fs::read(&profile_path).unwrap(),
        profile,
        "exports left Engine DJ's user.profile alone"
    );
}
