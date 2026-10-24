//! Backup → change → restore → identical, on copies of the real libraries
//! in `test-libraries/` (skipped without them). Changes are made with
//! OpenCrate's own writers, the way the app makes them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use krate_core::backup::{self, Target};
use krate_core::cleanup::Field;
use krate_core::convert::engine_dj::MetadataUpdate;
use krate_core::parsers::{engine_dj, rekordbox_db};
use sha2::{Digest, Sha256};

fn test_libraries() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries")
}

/// Every file under `dir` (relative path → SHA-256).
fn checksums(dir: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let sum = Sha256::digest(std::fs::read(&p).unwrap());
                let hex = sum.iter().map(|b| format!("{b:02x}")).collect();
                out.insert(p.strip_prefix(dir).unwrap().to_path_buf(), hex);
            }
        }
    }
    out
}

/// Title changes for these tracks (location, current title).
fn retitle(locations: &[(String, String)]) -> Vec<MetadataUpdate> {
    locations
        .iter()
        .map(|(location, title)| MetadataUpdate {
            location: location.clone(),
            fields: vec![(Field::Title, format!("{title} (round trip)"))],
            file_bytes: None,
        })
        .collect()
}

#[test]
fn engine_library_restores_to_identical_files() {
    let engine = test_libraries().join("engine");
    if !engine_dj::database_path(&engine).is_file() {
        eprintln!("no Engine fixture, skipping");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path().join("Engine Library");
    std::fs::create_dir_all(lib.join("Database2")).unwrap();
    for e in std::fs::read_dir(engine.join("Database2")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "db") {
            std::fs::copy(&p, lib.join("Database2").join(p.file_name().unwrap())).unwrap();
        }
    }
    let original = checksums(&lib);

    let parsed = engine_dj::parse(&lib).unwrap();
    let picks: Vec<(String, String)> = parsed
        .tracks
        .iter()
        .take(5)
        .map(|(_, t)| (t.location.clone(), t.title.clone()))
        .collect();
    let backups = tmp.path().join("backups");
    let target = Target::EngineDj {
        library_dir: lib.clone(),
    };
    let proof = backup::create(&target, &backups, "round trip").unwrap();
    let changed =
        krate_core::convert::engine_dj::update_metadata(&lib, &retitle(&picks), &proof, &backups)
            .unwrap();
    assert_eq!(changed, picks.len());
    assert_ne!(checksums(&lib), original, "the writer changed the library");

    let info = backup::list(&backups)
        .unwrap()
        .into_iter()
        .find(|b| b.dir == proof.dir())
        .unwrap();
    let restored = backup::restore(&info, &backups).unwrap();
    assert_eq!(checksums(&lib), original, "restored byte for byte");
    // The state before the restore was kept, so the restore can be undone.
    assert!(restored.safety.dir.exists());
    let titles: Vec<String> = engine_dj::parse(&lib)
        .unwrap()
        .tracks
        .iter()
        .take(5)
        .map(|(_, t)| t.title.clone())
        .collect();
    assert!(titles.iter().all(|t| !t.ends_with("(round trip)")));
}

#[test]
fn rekordbox_library_restores_to_identical_files() {
    let db_fixture = test_libraries().join("rekordbox-db/master.db");
    if !db_fixture.is_file() {
        eprintln!("no Rekordbox fixture, skipping");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("rekordbox");
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("master.db");
    std::fs::copy(&db_fixture, &db).unwrap();
    let original = checksums(&dir);

    let parsed = rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&db)).unwrap();
    let mut seen = std::collections::HashSet::new();
    let picks: Vec<(String, String)> = parsed
        .tracks
        .iter()
        .map(|(_, t)| t)
        .filter(|t| !t.location.is_empty() && seen.insert(t.location.to_lowercase()))
        .take(5)
        .map(|t| (t.location.clone(), t.title.clone()))
        .collect();
    let backups = tmp.path().join("backups");
    let target = Target::RekordboxDb {
        db_path: db.clone(),
    };
    let proof = backup::create(&target, &backups, "round trip").unwrap();
    krate_core::convert::rekordbox_db::update_metadata(&db, &retitle(&picks), &proof, &backups)
        .unwrap();
    assert_ne!(checksums(&dir), original, "the writer changed the library");

    let info = backup::list(&backups)
        .unwrap()
        .into_iter()
        .find(|b| b.dir == proof.dir())
        .unwrap();
    backup::restore(&info, &backups).unwrap();
    assert_eq!(checksums(&dir), original, "restored byte for byte");
}
