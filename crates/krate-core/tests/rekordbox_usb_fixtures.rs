//! Rekordbox USB export reader, against a copy of a real stick's
//! `exportLibrary.db` in `test-libraries/usb-teile/` (skipped if absent).

use std::path::PathBuf;

use krate_core::model::PlaylistNode;
use krate_core::parsers::{rekordbox_pdb, rekordbox_usb};

#[test]
fn reads_a_real_usb_export() {
    let db = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../test-libraries/usb-teile/exportLibrary.db");
    if !db.is_file() {
        eprintln!("no fixture, skipping");
        return;
    }
    // Lay the copy out like a stick: <root>/PIONEER/rekordbox/exportLibrary.db
    let stick = tempfile::tempdir().unwrap();
    let target = rekordbox_usb::database_path(stick.path());
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::copy(&db, &target).unwrap();
    let before = std::fs::read(&target).unwrap();

    let lib = rekordbox_usb::parse(stick.path()).unwrap();
    assert_eq!(lib.tracks.len(), 830);
    let contents = stick.path().join("Contents");
    assert!(
        lib.tracks
            .iter()
            .all(|(_, t)| t.location.starts_with(contents.to_str().unwrap()))
    );
    assert!(
        lib.tracks
            .iter()
            .filter(|(_, t)| !t.title.is_empty())
            .count()
            > 800
    );
    // Tracks come in export (id) order.
    let ids: Vec<i64> = lib
        .tracks
        .iter()
        .map(|(id, _)| id.parse().unwrap())
        .collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]));

    fn count(nodes: &[PlaylistNode]) -> usize {
        nodes
            .iter()
            .map(|n| match n {
                PlaylistNode::Folder { children, .. } => count(children),
                PlaylistNode::Playlist { .. } => 1,
            })
            .sum()
    }
    assert!(count(&lib.playlists) > 0);
    // Read from a snapshot: the stick's database is untouched.
    assert_eq!(std::fs::read(&target).unwrap(), before);
}

/// The same export's two databases (OneLibrary and the older Device
/// Library, `export.pdb`) list the same audio files and playlists.
#[test]
fn device_library_matches_onelibrary() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/usb-teile");
    if !dir.join("export.pdb").is_file() || !dir.join("exportLibrary.db").is_file() {
        eprintln!("no fixture, skipping");
        return;
    }
    let stick = tempfile::tempdir().unwrap();
    let pdb = rekordbox_pdb::database_path(stick.path());
    std::fs::create_dir_all(pdb.parent().unwrap()).unwrap();
    std::fs::copy(dir.join("export.pdb"), &pdb).unwrap();
    std::fs::copy(
        dir.join("exportLibrary.db"),
        rekordbox_usb::database_path(stick.path()),
    )
    .unwrap();
    let before = std::fs::read(&pdb).unwrap();

    let device = rekordbox_pdb::parse(stick.path()).unwrap();
    let one = rekordbox_usb::parse(stick.path()).unwrap();
    eprintln!(
        "device library: {} tracks; onelibrary: {}",
        device.tracks.len(),
        one.tracks.len()
    );
    assert!(device.tracks.len() > 700);
    let contents = stick.path().join("Contents");
    assert!(
        device
            .tracks
            .iter()
            .all(|(_, t)| t.location.starts_with(contents.to_str().unwrap()))
    );
    assert!(
        device
            .tracks
            .iter()
            .filter(|(_, t)| !t.artist.is_empty())
            .count()
            > 600
    );
    let diff = krate_core::usb::compare_formats(&one, &device);
    eprintln!("{diff:#?}");
    assert_eq!(diff.files_only_in_onelibrary, 0);
    assert_eq!(diff.files_only_in_device_library, 0);
    // Read only.
    assert_eq!(std::fs::read(&pdb).unwrap(), before);
}
