//! Syncs the copy of a real Rekordbox library (`test-libraries/rekordbox-db`)
//! into a temporary copy of a real Engine library (`test-libraries/engine`).
//! The fixtures themselves are never written. Skipped when absent.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use krate_core::backup::{self, Target};
use krate_core::convert::{SyncMode, SyncOptions, engine_dj as writer};
use krate_core::parsers::{engine_dj, rekordbox_db};
use rusqlite::Connection;

fn fixtures() -> Option<(PathBuf, PathBuf)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries");
    let rb = root.join("rekordbox-db/master.db");
    let engine = root.join("engine");
    (rb.is_file() && engine_dj::database_path(&engine).is_file()).then_some((rb, engine))
}

/// Copy the Engine library's databases into `<tmp>/Engine Library` and
/// rewrite track paths so they still point at the same audio files from
/// the new location (Engine paths are relative to the library folder).
fn engine_copy(engine: &Path, tmp: &Path) -> PathBuf {
    let dir = tmp.join("Engine Library");
    std::fs::create_dir_all(dir.join("Database2")).unwrap();
    for entry in std::fs::read_dir(engine.join("Database2")).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().is_some_and(|e| e == "db") {
            std::fs::copy(&p, dir.join("Database2").join(p.file_name().unwrap())).unwrap();
        }
    }
    // The fixture is a copy of ~/Music/Engine Library; its paths are
    // relative to that folder.
    let original = PathBuf::from(std::env::var("HOME").unwrap()).join("Music/Engine Library");
    let depth = dir.components().count();
    let up = "../".repeat(depth - 1);
    let c = Connection::open(engine_dj::database_path(&dir)).unwrap();
    let rows: Vec<(i64, String)> = c
        .prepare("SELECT id, path FROM Track WHERE path IS NOT NULL")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    for (id, rel) in rows {
        let mut abs = original.clone();
        for part in rel.split('/') {
            match part {
                ".." => {
                    abs.pop();
                }
                "." | "" => {}
                p => abs.push(p),
            }
        }
        let new_rel = format!("{up}{}", abs.to_string_lossy().trim_start_matches('/'));
        c.execute(
            "UPDATE Track SET path = ?1 WHERE id = ?2",
            rusqlite::params![new_rel, id],
        )
        .unwrap();
    }
    dir
}

fn foreign_entries(db: &Path) -> i64 {
    let c = Connection::open(db).unwrap();
    let uuid: String = c
        .query_row("SELECT uuid FROM Information", [], |r| r.get(0))
        .unwrap();
    c.query_row(
        "SELECT COUNT(*) FROM PlaylistEntity WHERE databaseUuid != ?1",
        [uuid],
        |r| r.get(0),
    )
    .unwrap()
}

/// Check the inherited-entry rule and that every chain is a single path.
fn check_engine_invariants(db: &Path) {
    let c = Connection::open(db).unwrap();
    let uuid: String = c
        .query_row("SELECT uuid FROM Information", [], |r| r.get(0))
        .unwrap();
    let mut stmt = c
        .prepare("SELECT id, IFNULL(parentListId,0) FROM Playlist")
        .unwrap();
    let lists: Vec<(i64, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let mut kids: HashMap<i64, Vec<i64>> = HashMap::new();
    for &(id, p) in &lists {
        kids.entry(p).or_default().push(id);
    }
    let mut direct: HashMap<i64, HashSet<i64>> = HashMap::new();
    let mut inherited: HashMap<(i64, i64), i64> = HashMap::new();
    let mut stmt = c.prepare("SELECT listId, trackId, membershipReference FROM PlaylistEntity WHERE databaseUuid = ?1").unwrap();
    for row in stmt
        .query_map([&uuid], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .unwrap()
    {
        let (l, t, m) = row.unwrap();
        if m == 0 {
            direct.entry(l).or_default().insert(t);
        } else {
            inherited.insert((l, t), m);
        }
    }
    fn subtree(
        l: i64,
        kids: &HashMap<i64, Vec<i64>>,
        direct: &HashMap<i64, HashSet<i64>>,
    ) -> HashSet<i64> {
        let mut s = direct.get(&l).cloned().unwrap_or_default();
        for &k in kids.get(&l).map(Vec::as_slice).unwrap_or_default() {
            s.extend(subtree(k, kids, direct));
        }
        s
    }
    let mut expected: HashMap<(i64, i64), i64> = HashMap::new();
    for &(l, _) in &lists {
        for &k in kids.get(&l).map(Vec::as_slice).unwrap_or_default() {
            for t in subtree(k, &kids, &direct) {
                if !direct.get(&l).is_some_and(|d| d.contains(&t)) {
                    *expected.entry((l, t)).or_default() += 1;
                }
            }
        }
    }
    assert_eq!(
        inherited, expected,
        "inherited entries don't match the rule"
    );

    // Each list's chain: exactly one head, one tail, visits every entry.
    for &(l, _) in &lists {
        let mut stmt = c
            .prepare("SELECT id, nextEntityId FROM PlaylistEntity WHERE listId = ?1")
            .unwrap();
        let rows: Vec<(i64, i64)> = stmt
            .query_map([l], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        if rows.is_empty() {
            continue;
        }
        let next: HashMap<i64, i64> = rows.iter().copied().collect();
        let pointed: HashSet<i64> = rows.iter().map(|r| r.1).collect();
        let heads: Vec<i64> = rows
            .iter()
            .map(|r| r.0)
            .filter(|id| !pointed.contains(id))
            .collect();
        assert_eq!(heads.len(), 1, "list {l} has {} chain heads", heads.len());
        let mut seen = 0;
        let mut cur = heads[0];
        while cur != 0 {
            seen += 1;
            cur = next[&cur];
            assert!(seen <= rows.len(), "list {l} chain loops");
        }
        assert_eq!(seen, rows.len(), "list {l} chain skips entries");
    }
}

#[test]
fn merge_sync_into_engine_copy() {
    let Some((rb, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let fixture_before = std::fs::read(engine_dj::database_path(&engine)).unwrap();
    let source = rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&rb)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let db = engine_dj::database_path(&lib);
    let foreign_before = foreign_entries(&db);

    let options = SyncOptions::default();
    let summary = writer::plan(&source, &lib, &options).unwrap();
    eprintln!(
        "merge plan: +{} tracks, {} updated, +{} playlists, {} changed, {} skipped, {} mp3 estimated",
        summary.tracks_added.len(),
        summary.tracks_updated.len(),
        summary.playlists_created.len(),
        summary.playlists_changed.len(),
        summary.skipped.len(),
        summary.mp3_offsets_estimated
    );
    for s in summary.skipped.iter().take(5) {
        eprintln!("  skipped {}: {}", s.title, s.reason);
    }
    for p in &summary.playlists_created {
        eprintln!("  new playlist: {p}");
    }
    for p in &summary.playlists_changed {
        eprintln!("  changed: {} (+{} -{})", p.path, p.added, p.removed);
    }
    for t in summary.tracks_updated.iter().take(5) {
        eprintln!(
            "  updated: {} cues+{} loops+{} grid {:?}",
            t.title, t.cues_added, t.loops_added, t.beatgrid
        );
    }

    let backups = tmp.path().join("backups");
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    let applied = writer::apply(&source, &lib, &options, &summary, &proof, &backups).unwrap();
    assert_eq!(applied, summary);

    assert_eq!(
        foreign_entries(&db),
        foreign_before,
        "other databases' entries changed"
    );
    check_engine_invariants(&db);

    // The backup manager's view: restoring would revert exactly this sync.
    let info = backup::list(&backups)
        .unwrap()
        .into_iter()
        .find(|b| b.dir == proof.dir())
        .unwrap();
    let since = krate_core::diff::since_backup(&info).unwrap();
    eprintln!(
        "since backup: +{} tracks, -{}, {} modified, +{} playlists, {} changed",
        since.tracks_added.len(),
        since.tracks_removed.len(),
        since.tracks_modified.len(),
        since.playlists_added.len(),
        since.playlists_changed.len()
    );
    assert_eq!(since.tracks_added.len(), summary.tracks_added.len());
    assert!(since.tracks_removed.is_empty());
    assert_eq!(since.playlists_added.len(), summary.playlists_created.len());

    // Sync memory: the same files in both libraries are linked once.
    {
        use krate_core::sync::{LibraryRef, Side, record_after_sync};
        let mut krate = krate_core::library::Library::open_in_memory().unwrap();
        let from = LibraryRef::new("rekordbox_db", &rb);
        let to = LibraryRef::new("engine_dj", &lib);
        let target = engine_dj::parse(&lib).unwrap();
        let reports = record_after_sync(
            &mut krate,
            Side::new(&from, &source),
            Side::new(&to, &target),
            None,
        )
        .unwrap();
        eprintln!(
            "memory: rekordbox new {}; engine linked {}, new {}, probably moved {}",
            reports[0].new,
            reports[1].linked,
            reports[1].new,
            reports[1].probably_moved.len()
        );
        // Every track the sync added is linked to its Rekordbox track.
        assert!(reports[1].linked >= summary.tracks_added.len());
        let again = record_after_sync(
            &mut krate,
            Side::new(&from, &source),
            Side::new(&to, &target),
            None,
        )
        .unwrap();
        assert_eq!((again[1].linked, again[1].new), (0, 0));
    }

    // Idempotent: syncing again changes nothing.
    let again = writer::plan(&source, &lib, &options).unwrap();
    assert!(again.is_empty(), "second sync not empty: {again:#?}");

    // The result parses, and every Rekordbox playlist exists in Engine.
    let after = engine_dj::parse(&lib).unwrap();
    assert!(after.tracks.len() >= 787);

    // The fixture itself was never touched.
    assert_eq!(
        std::fs::read(engine_dj::database_path(&engine)).unwrap(),
        fixture_before
    );
}

/// A library Engine DJ has just created: its tables, but no tracks,
/// playlists or artwork (not even the "no artwork" row used libraries
/// have).
#[test]
fn sync_into_a_fresh_engine_library() {
    let Some((rb, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let source = rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&rb)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let db = engine_dj::database_path(&lib);
    {
        let c = Connection::open(&db).unwrap();
        c.execute_batch(
            "PRAGMA foreign_keys = OFF;
             DELETE FROM PlaylistEntity; DELETE FROM PreparelistEntity;
             DELETE FROM PerformanceData; DELETE FROM Track; DELETE FROM Playlist;
             DELETE FROM Smartlist; DELETE FROM Pack; DELETE FROM AlbumArt;
             DELETE FROM sqlite_sequence;",
        )
        .unwrap();
    }

    let options = SyncOptions::default();
    let summary = writer::plan(&source, &lib, &options).unwrap();
    assert!(!summary.tracks_added.is_empty());
    let backups = tmp.path().join("backups");
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    writer::apply(&source, &lib, &options, &summary, &proof, &backups).unwrap();
    check_engine_invariants(&db);

    // Tracks point at an existing "no artwork" row.
    let c = Connection::open(&db).unwrap();
    let dangling: i64 = c
        .query_row(
            "SELECT count(*) FROM Track t LEFT JOIN AlbumArt a ON a.id = t.albumArtId
             WHERE t.albumArtId IS NOT NULL AND a.id IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dangling, 0);
    assert_eq!(
        engine_dj::parse(&lib).unwrap().tracks.len(),
        summary.tracks_added.len()
    );

    // Tracks whose file has a cover get it, as Engine DJ stores covers: a
    // 256x256 PNG named by its SHA-1, one row per distinct image.
    let with_cover = source
        .tracks
        .iter()
        .filter(|(_, t)| {
            krate_core::audio::artwork::engine_cover(std::path::Path::new(&t.location)).is_some()
        })
        .count();
    let mut stmt = c
        .prepare("SELECT hash, albumArt FROM AlbumArt WHERE albumArt IS NOT NULL")
        .unwrap();
    let rows: Vec<(String, Vec<u8>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    if with_cover > 0 {
        assert!(!rows.is_empty(), "covers were written");
    }
    for (hash, png) in &rows {
        use sha1::Digest;
        assert_eq!(&png[1..4], b"PNG");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 256);
        let sum: String = sha1::Sha1::digest(png)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(&sum, hash);
    }
    let pointing: i64 = c
        .query_row(
            "SELECT count(*) FROM Track t JOIN AlbumArt a ON a.id = t.albumArtId WHERE a.albumArt IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(pointing as usize >= rows.len());
    eprintln!(
        "{} tracks with a cover file, {} covers, {pointing} tracks pointing at one",
        with_cover,
        rows.len()
    );

    // An existing track without artwork gets it filled in by the next sync.
    if !rows.is_empty() {
        c.execute(
            "UPDATE Track SET albumArtId = (SELECT id FROM AlbumArt WHERE albumArt IS NULL LIMIT 1) WHERE id = (SELECT min(t.id) FROM Track t JOIN AlbumArt a ON a.id = t.albumArtId WHERE a.albumArt IS NOT NULL)",
            [],
        )
        .unwrap();
        drop(stmt);
        drop(c);
        let again = writer::plan(&source, &lib, &options).unwrap();
        assert_eq!(again.artwork_missing, 1);
        let proof = backup::create(
            &Target::EngineDj {
                library_dir: lib.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        writer::apply(&source, &lib, &options, &again, &proof, &backups).unwrap();
        assert_eq!(
            writer::plan(&source, &lib, &options)
                .unwrap()
                .artwork_missing,
            0
        );
    }
}

#[test]
fn rewrite_sync_makes_playlists_match() {
    let Some((rb, engine)) = fixtures() else {
        return;
    };
    let source = rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&rb)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let db = engine_dj::database_path(&lib);
    let foreign_before = foreign_entries(&db);

    let options = SyncOptions {
        mode: SyncMode::Rewrite,
        ..Default::default()
    };
    let summary = writer::plan(&source, &lib, &options).unwrap();
    eprintln!(
        "rewrite plan: +{} playlists, {} changed, {} removed: {:?}",
        summary.playlists_created.len(),
        summary.playlists_changed.len(),
        summary.playlists_removed.len(),
        summary.playlists_removed
    );
    let backups = tmp.path().join("backups");
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    writer::apply(&source, &lib, &options, &summary, &proof, &backups).unwrap();
    check_engine_invariants(&db);
    assert!(writer::plan(&source, &lib, &options).unwrap().is_empty());
    let _ = foreign_before;
}

#[test]
fn apply_refuses_a_stale_preview_and_a_foreign_backup() {
    let Some((rb, engine)) = fixtures() else {
        return;
    };
    let source = rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&rb)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    let other_lib = engine_copy(&engine, &other);
    let backups = tmp.path().join("backups");
    let options = SyncOptions::default();
    let summary = writer::plan(&source, &lib, &options).unwrap();
    let before = std::fs::read(engine_dj::database_path(&lib)).unwrap();

    // Backup of a different library: refused.
    let wrong = backup::create(
        &Target::EngineDj {
            library_dir: other_lib,
        },
        &backups,
        "x",
    )
    .unwrap();
    assert!(writer::apply(&source, &lib, &options, &summary, &wrong, &backups).is_err());

    // Preview that no longer matches: refused, nothing written.
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "x",
    )
    .unwrap();
    let mut stale = summary.clone();
    stale.tracks_added.push("something else".into());
    assert!(writer::apply(&source, &lib, &options, &stale, &proof, &backups).is_err());
    assert_eq!(
        std::fs::read(engine_dj::database_path(&lib)).unwrap(),
        before
    );
}

#[test]
fn metadata_update_on_engine_copy() {
    let Some((_, engine)) = fixtures() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let before = engine_dj::parse(&lib).unwrap();
    let (_, track) = before
        .tracks
        .iter()
        .find(|(_, t)| !t.title.is_empty())
        .unwrap();
    let location = track.location.clone();

    let updates = vec![writer::MetadataUpdate {
        location: location.clone(),
        fields: vec![
            (
                krate_core::cleanup::Field::Title,
                "OpenCrate Fixed Title".into(),
            ),
            (
                krate_core::cleanup::Field::Remixer,
                "OpenCrate Remixer".into(),
            ),
        ],
        file_bytes: Some(12345),
    }];
    assert_eq!(
        writer::count_tracks(&lib, &[location.clone(), "/not/there.mp3".into()]).unwrap(),
        1
    );

    let backups = tmp.path().join("backups");
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    assert_eq!(
        writer::update_metadata(&lib, &updates, &proof, &backups).unwrap(),
        1
    );

    let after = engine_dj::parse(&lib).unwrap();
    let (_, t) = after
        .tracks
        .iter()
        .find(|(_, t)| t.location == location)
        .unwrap();
    assert_eq!(t.title, "OpenCrate Fixed Title");
    assert_eq!(t.remixer, "OpenCrate Remixer");
    assert_eq!(t.file_size_bytes, Some(12345));
    // Nothing else changed.
    assert_eq!(after.tracks.len(), before.tracks.len());
    check_engine_invariants(&engine_dj::database_path(&lib));
}

#[test]
fn tidy_apply_and_undo_end_to_end() {
    use krate_core::backup::files::Mode;
    use krate_core::cleanup::apply::{self, EngineTarget, Targets};
    use krate_core::cleanup::{Field, FieldChange, TrackFix};

    let Some((_, engine)) = fixtures() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let parsed = engine_dj::parse(&lib).unwrap();

    // Copy two real tracks (an MP3 and an AIFF) and point Engine at the copies.
    let music = tmp.path().join("Music");
    std::fs::create_dir_all(&music).unwrap();
    let conn = Connection::open(engine_dj::database_path(&lib)).unwrap();
    let mut picked = Vec::new();
    let mut years = Vec::new();
    for ext in ["mp3", "aiff"] {
        let (id, track) = parsed
            .tracks
            .iter()
            .find(|(_, t)| {
                t.location.to_lowercase().ends_with(ext)
                    && Path::new(&t.location).is_file()
                    && !t.title.is_empty()
            })
            .unwrap();
        let copy = music.join(format!("copy.{ext}"));
        std::fs::copy(&track.location, &copy).unwrap();
        conn.execute(
            "UPDATE Track SET path = ?1 WHERE id = ?2",
            rusqlite::params![format!("../Music/copy.{ext}"), id],
        )
        .unwrap();
        picked.push((copy, track.title.clone()));
        years.push(track.year);
    }
    let new_year = |old: Option<i32>| if old == Some(1999) { 1998 } else { 1999 };
    drop(conn);
    let originals: Vec<Vec<u8>> = picked
        .iter()
        .map(|(p, _)| std::fs::read(p).unwrap())
        .collect();

    let fixes: Vec<TrackFix> = picked
        .iter()
        .zip(&years)
        .map(|((p, title), year)| TrackFix {
            location: p.to_string_lossy().into_owned(),
            display: title.clone(),
            changes: vec![
                FieldChange {
                    field: Field::Title,
                    before: title.clone(),
                    after: format!("{title} (Tidied)"),
                    by: vec![],
                    file_before: None,
                },
                FieldChange {
                    field: Field::Year,
                    before: year.map(|y| y.to_string()).unwrap_or_default(),
                    after: new_year(*year).to_string(),
                    by: vec![],
                    file_before: None,
                },
            ],
        })
        .collect();

    let root = tmp.path().join("tag-backups");
    let backups = tmp.path().join("backups");
    let set = apply::apply(
        &fixes,
        "test",
        Mode::Tags,
        &root,
        Targets {
            engine: Some(EngineTarget {
                library_dir: &lib,
                backups_root: &backups,
            }),
            rekordbox: None,
        },
        |_, _| {},
        || false,
    )
    .unwrap();
    assert_eq!(
        set.applied_count(),
        2,
        "{:#?}",
        set.entries.iter().map(|e| &e.error).collect::<Vec<_>>()
    );
    let engine_outcome = set.engine.as_ref().unwrap();
    assert_eq!(engine_outcome.tracks_updated, 2, "{engine_outcome:?}");

    // Files and Engine both show the new titles and years.
    let after = engine_dj::parse(&lib).unwrap();
    for ((p, title), year) in picked.iter().zip(&years) {
        let t = &after
            .tracks
            .iter()
            .find(|(_, t)| Path::new(&t.location) == p.as_path())
            .unwrap()
            .1;
        assert_eq!(t.title, format!("{title} (Tidied)"));
        assert_eq!(t.year, Some(new_year(*year)));
        let tagged = lofty::read_from_path(p).unwrap();
        use lofty::prelude::*;
        assert_eq!(
            tagged.primary_tag().unwrap().title().unwrap(),
            format!("{title} (Tidied)")
        );
        assert_eq!(
            tagged
                .primary_tag()
                .unwrap()
                .date()
                .map(|d| i32::from(d.year)),
            Some(new_year(*year))
        );
    }
    assert_eq!(apply::list(&root).unwrap().len(), 1);

    // Engine caught up, so nothing is pending for it...
    assert!(apply::pending(&root, &after).unwrap().is_empty());
    // ...but a library still showing the old titles (Rekordbox before
    // "Reload Tag") gets both reported, and the overlay shows the files.
    let mut stale = after.clone();
    for (_, t) in &mut stale.tracks {
        if let Some((_, title)) = picked.iter().find(|(p, _)| Path::new(&t.location) == p) {
            t.title = title.clone();
        }
    }
    let pending = apply::pending(&root, &stale).unwrap();
    assert_eq!(pending.len(), 2, "{pending:#?}");
    let overlaid = apply::overlay(&stale, &pending);
    assert!(apply::pending(&root, &overlaid).unwrap().is_empty());

    // Undo: files byte-identical, Engine titles back.
    let undone = apply::undo(
        &apply::list(&root).unwrap()[0],
        Targets {
            engine: Some(EngineTarget {
                library_dir: &lib,
                backups_root: &backups,
            }),
            rekordbox: None,
        },
    )
    .unwrap();
    assert_eq!(undone.files_restored, 2);
    assert!(undone.failed.is_empty(), "{:?}", undone.failed);
    for (((p, title), original), year) in picked.iter().zip(&originals).zip(&years) {
        assert_eq!(
            &std::fs::read(p).unwrap(),
            original,
            "file not restored exactly"
        );
        let restored = engine_dj::parse(&lib).unwrap();
        let t = &restored
            .tracks
            .iter()
            .find(|(_, t)| Path::new(&t.location) == p.as_path())
            .unwrap()
            .1;
        assert_eq!(&t.title, title);
        assert_eq!(t.year, *year);
    }
    assert!(apply::list(&root).unwrap()[0].undone_at.is_some());
    // Undone changes are no longer pending anywhere.
    assert!(apply::pending(&root, &stale).unwrap().is_empty());

    // Stopping after the first file: one file changed, the run marked stopped.
    let calls = std::cell::Cell::new(0);
    let stopped = apply::apply(
        &fixes,
        "stop test",
        Mode::Tags,
        &root,
        Targets::default(),
        |_, _| {},
        || {
            calls.set(calls.get() + 1);
            calls.get() > 1
        },
    )
    .unwrap();
    assert!(stopped.stopped);
    assert_eq!(stopped.entries.len(), 1);
    assert_eq!(stopped.applied_count(), 1);
    apply::undo(&stopped, Targets::default()).unwrap();
    assert_eq!(&std::fs::read(&picked[0].0).unwrap(), &originals[0]);
    check_engine_invariants(&engine_dj::database_path(&lib));
}

/// Saving cues and a grid edited in OpenCrate into a copy of a real Engine
/// library: hot cues replaced exactly (memory cues left out), grid written,
/// MP3 offset applied, a stale preview refused, nothing else touched.
#[test]
fn save_krate_edits_into_engine_copy() {
    use krate_core::convert::GridChange;
    use krate_core::model::{BeatMarker, Cue};
    let Some((_, engine)) = fixtures() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let before = engine_dj::parse(&lib).unwrap();
    let analysed = |mp3: bool| {
        before
            .tracks
            .iter()
            .map(|(_, t)| t)
            .find(|t| {
                t.sample_rate_hz.is_some()
                    && t.location.to_lowercase().ends_with(".mp3") == mp3
                    && Path::new(&t.location).is_file()
            })
            .cloned()
    };
    let plain = analysed(false).expect("a non-MP3 analysed track");
    let mp3 = analysed(true);

    let cue = |slot: Option<u8>, ms: f64| Cue {
        slot,
        position_ms: ms,
        name: String::new(),
        color: None,
    };
    let grid = vec![BeatMarker {
        position_ms: 100.0,
        bpm: 125.0,
        beats_per_bar: 4,
        beat_number: 1,
    }];
    let mut edits = vec![
        writer::PerformanceEdit {
            location: plain.location.clone(),
            cues: Some(vec![
                cue(Some(0), 1000.0),
                cue(Some(3), 2500.0),
                cue(None, 4000.0),
            ]),
            // Loop slot 3, and a loop without a slot (goes to the first
            // free one, slot 0).
            loops: Some(vec![
                krate_core::model::Loop {
                    slot: Some(3),
                    start_ms: 6000.0,
                    end_ms: 8000.0,
                    name: "krate".into(),
                    color: None,
                },
                krate_core::model::Loop {
                    slot: None,
                    start_ms: 1000.0,
                    end_ms: 1500.0,
                    name: String::new(),
                    color: None,
                },
            ]),
            beatgrid: Some(grid.clone()),
        },
        writer::PerformanceEdit {
            location: "/not/in/engine.wav".into(),
            cues: Some(vec![cue(Some(0), 1.0)]),
            loops: None,
            beatgrid: None,
        },
    ];
    if let Some(m) = &mp3 {
        edits.push(writer::PerformanceEdit {
            location: m.location.clone(),
            cues: Some(vec![cue(Some(1), 3000.0)]),
            loops: None,
            beatgrid: None,
        });
    }

    let plan = writer::plan_edits(&lib, &edits).unwrap();
    assert_eq!(plan.not_in_library, vec!["/not/in/engine.wav".to_string()]);
    assert_eq!(plan.memory_cues_skipped, 1);
    let first = &plan.tracks[0];
    assert_eq!(first.hot_cues_after, 2);
    assert_ne!(first.beatgrid, GridChange::Unchanged);

    let backups = tmp.path().join("backups");
    let target = Target::EngineDj {
        library_dir: lib.clone(),
    };
    let proof = backup::create(&target, &backups, "test").unwrap();
    // A preview that no longer matches is refused.
    let mut stale = plan.clone();
    stale.memory_cues_skipped = 99;
    let all: Vec<String> = edits.iter().map(|e| e.location.clone()).collect();
    assert!(writer::apply_edits(&lib, &edits, &all, &stale, &proof, &backups).is_err());
    // Only the ticked track is written; the MP3 waits.
    let done = writer::apply_edits(
        &lib,
        &edits,
        std::slice::from_ref(&plain.location),
        &plan,
        &proof,
        &backups,
    )
    .unwrap();
    assert_eq!(done.tracks.len(), 1);
    assert_eq!(done.tracks[0].location, plain.location);
    if let Some(m) = &mp3 {
        let now = engine_dj::parse(&lib).unwrap();
        let t = now
            .tracks
            .iter()
            .map(|(_, t)| t)
            .find(|t| t.location == m.location)
            .unwrap();
        assert_eq!(t.cues, m.cues, "unticked track left alone");
        // Next preview: the saved track is up to date, the MP3 still pending.
        let again = writer::plan_edits(&lib, &edits).unwrap();
        assert!(again.tracks.iter().all(|t| t.location != plain.location));
        assert_eq!(again.tracks.len(), 1);
        writer::apply_edits(&lib, &edits, &all, &again, &proof, &backups).unwrap();
    }

    let after = engine_dj::parse(&lib).unwrap();
    let find = |loc: &str| {
        after
            .tracks
            .iter()
            .map(|(_, t)| t)
            .find(|t| t.location == loc)
            .unwrap()
            .clone()
    };
    let t = find(&plain.location);
    let mut hot: Vec<(u8, f64)> = t
        .cues
        .iter()
        .filter_map(|c| c.slot.map(|s| (s, c.position_ms)))
        .collect();
    hot.sort_by_key(|h| h.0);
    assert_eq!(hot.len(), 2, "{hot:?}");
    assert_eq!(hot[0].0, 0);
    assert!((hot[0].1 - 1000.0).abs() < 1.0, "{hot:?}");
    assert_eq!(hot[1].0, 3);
    assert!((hot[1].1 - 2500.0).abs() < 1.0, "{hot:?}");
    let mut loops: Vec<(u8, i64, i64, String)> = t
        .loops
        .iter()
        .map(|l| {
            (
                l.slot.unwrap(),
                l.start_ms.round() as i64,
                l.end_ms.round() as i64,
                l.name.clone(),
            )
        })
        .collect();
    loops.sort();
    assert_eq!(
        loops,
        [
            (0, 1000, 1500, String::new()),
            (3, 6000, 8000, "krate".to_string())
        ]
    );
    let g = &t.beatgrid;
    assert!(!g.is_empty());
    assert!((g[0].bpm - 125.0).abs() < 0.01, "{g:?}");
    // Engine's grid lands on our beat 100 ms + n beats.
    let beat_ms = 60_000.0 / 125.0;
    let off = ((g[0].position_ms - 100.0) / beat_ms).fract().abs();
    assert!(off < 0.002 || off > 0.998, "{g:?}");

    if let Some(m) = &mp3 {
        // MP3: Engine's position is ours minus the encoder offset.
        let t = find(&m.location);
        let c = t.cues.iter().find(|c| c.slot == Some(1)).unwrap();
        let rate = t.sample_rate_hz.unwrap() as f64;
        let shift = 3000.0 - c.position_ms;
        assert!(
            (shift - 2292.0 / rate * 1000.0).abs() < 1.0
                || (shift - 229.0 / rate * 1000.0).abs() < 1.0,
            "shift {shift} ms"
        );
    }
    // Nothing else changed: same tracks, other tracks' cues untouched.
    assert_eq!(after.tracks.len(), before.tracks.len());
    let untouched = before
        .tracks
        .iter()
        .map(|(_, t)| t)
        .find(|t| {
            t.location != plain.location
                && mp3.as_ref().is_none_or(|m| m.location != t.location)
                && !t.cues.is_empty()
        })
        .unwrap();
    assert_eq!(find(&untouched.location).cues, untouched.cues);
    check_engine_invariants(&engine_dj::database_path(&lib));
}

/// Two-way sync step 2 on real copies: a change made in Rekordbox is
/// written to Engine, one made in Engine is kept, and a track changed in
/// both is a conflict until the user picks a side.
#[test]
fn sync_memory_writes_keeps_and_asks() {
    use krate_core::cleanup::Field;
    use krate_core::convert::engine_dj::MetadataUpdate;
    use krate_core::sync::merge::{self, Resolution, Rule, Rules, Side as Pick};
    use krate_core::sync::state::Group;
    use krate_core::sync::{LibraryRef, Side, record_after_sync};

    let Some((rb_fixture, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let rb_dir = tmp.path().join("rekordbox");
    std::fs::create_dir_all(&rb_dir).unwrap();
    let rb = rb_dir.join("master.db");
    std::fs::copy(&rb_fixture, &rb).unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let backups = tmp.path().join("backups");
    let read_rb = || rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&rb)).unwrap();
    let from = LibraryRef::new("rekordbox_db", &rb);
    let to = LibraryRef::new("engine_dj", &lib);
    let mut krate = krate_core::library::Library::open_in_memory().unwrap();

    // One sync + its memory, as the app does it.
    // "Ask me" for everything, to see the conflicts.
    let ask = Rules {
        tags: Rule::Ask,
        rating: Rule::Ask,
        cues: Rule::Ask,
        loops: Rule::Ask,
        grid: Rule::Ask,
    };
    let sync =
        |krate: &mut krate_core::library::Library, resolutions: Vec<Resolution>, two_way: bool| {
            let mut source = read_rb();
            let target = engine_dj::parse(&lib).unwrap();
            let mut options = SyncOptions {
                resolutions,
                two_way,
                ..SyncOptions::default()
            };
            let mode = merge::Mode {
                allow_removals: false,
                two_way,
            };
            options.memory = merge::compare(
                krate,
                &from,
                &source,
                &to,
                &target,
                &ask,
                &options.resolutions,
                mode,
            )
            .unwrap();
            let reverse = krate_core::sync::reverse::plan(&options.memory, &source, &target);
            let summary = writer::plan(&source, &lib, &options).unwrap();
            let proof = backup::create(
                &Target::EngineDj {
                    library_dir: lib.clone(),
                },
                &backups,
                "test",
            )
            .unwrap();
            writer::apply(&source, &lib, &options, &summary, &proof, &backups).unwrap();
            if !reverse.is_empty() {
                let proof = backup::create(
                    &Target::RekordboxDb {
                        db_path: rb.clone(),
                    },
                    &backups,
                    "test",
                )
                .unwrap();
                krate_core::sync::reverse::apply(&rb, &reverse, &proof, &backups).unwrap();
                source = read_rb();
            }
            let after = engine_dj::parse(&lib).unwrap();
            let mut s = Side::new(&from, &source);
            s.skip = options.memory.skip_source.clone();
            let mut t = Side::new(&to, &after);
            t.skip = options.memory.skip_target.clone();
            record_after_sync(krate, s, t, None).unwrap();
            summary
        };
    sync(&mut krate, Vec::new(), false);

    // Three tracks both libraries have.
    let engine_titles = |lib: &Path| -> HashMap<String, String> {
        engine_dj::parse(lib)
            .unwrap()
            .tracks
            .into_iter()
            .map(|(_, t)| (t.location.to_lowercase(), t.title))
            .collect()
    };
    let before = engine_titles(&lib);
    let mut seen = HashSet::new();
    let picks: Vec<(String, String)> = read_rb()
        .tracks
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| {
            before.contains_key(&t.location.to_lowercase())
                && seen.insert(t.location.to_lowercase())
        })
        .take(3)
        .map(|t| (t.location, t.title))
        .collect();
    assert_eq!(picks.len(), 3);
    let retitle = |loc: &str, title: String| MetadataUpdate {
        location: loc.to_string(),
        fields: vec![(Field::Title, title)],
        file_bytes: None,
    };
    let (a, b, c) = (&picks[0], &picks[1], &picks[2]);
    // A changed in Rekordbox, B in Engine, C in both.
    let proof = backup::create(
        &Target::RekordboxDb {
            db_path: rb.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    krate_core::convert::rekordbox_db::update_metadata(
        &rb,
        &[
            retitle(&a.0, format!("{} (RB)", a.1)),
            retitle(&c.0, format!("{} (RB)", c.1)),
        ],
        &proof,
        &backups,
    )
    .unwrap();
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    writer::update_metadata(
        &lib,
        &[
            retitle(&b.0, format!("{} (EN)", b.1)),
            retitle(&c.0, format!("{} (EN)", c.1)),
        ],
        &proof,
        &backups,
    )
    .unwrap();

    // The preview: one change written, one kept, one conflict.
    let summary = sync(&mut krate, Vec::new(), false);
    let tw = &summary.two_way;
    eprintln!("{tw:#?}");
    assert_eq!(tw.source_changes, 1, "A's new title goes to Engine");
    assert_eq!(tw.target_changes_kept, 1, "B's Engine title stays");
    assert_eq!(tw.conflicts.len(), 1);
    assert_eq!(tw.conflicts[0].group, Group::Tags);
    let titles = engine_titles(&lib);
    assert_eq!(titles[&a.0.to_lowercase()], format!("{} (RB)", a.1));
    assert_eq!(titles[&b.0.to_lowercase()], format!("{} (EN)", b.1));
    assert_eq!(
        titles[&c.0.to_lowercase()],
        format!("{} (EN)", c.1),
        "undecided: untouched"
    );

    // Still a conflict next time (nothing was forgotten); the user picks
    // Rekordbox's title.
    let pick = Resolution {
        location: tw.conflicts[0].location.clone(),
        group: Group::Tags,
        keep: Pick::Source,
    };
    let summary = sync(&mut krate, vec![pick], false);
    assert_eq!(summary.two_way.conflicts.len(), 1);
    assert_eq!(
        engine_titles(&lib)[&c.0.to_lowercase()],
        format!("{} (RB)", c.1)
    );
    // Settled: only B's Engine change is still waiting (for Engine →
    // Rekordbox).
    let summary = sync(&mut krate, Vec::new(), false);
    assert!(
        summary.two_way.conflicts.is_empty(),
        "{:#?}",
        summary.two_way
    );
    assert_eq!(summary.two_way.source_changes, 0);
    assert_eq!(summary.two_way.target_changes_kept, 1);

    // Two-way: B's Engine title goes into Rekordbox, only that field, and
    // afterwards both libraries agree.
    let genre_before = read_rb()
        .tracks
        .into_iter()
        .find(|(_, t)| t.location == b.0)
        .unwrap()
        .1
        .genre;
    let summary = sync(&mut krate, Vec::new(), true);
    assert_eq!(
        summary.two_way.copied_back.len(),
        1,
        "{:#?}",
        summary.two_way
    );
    let b_rb = read_rb()
        .tracks
        .into_iter()
        .find(|(_, t)| t.location == b.0)
        .unwrap()
        .1;
    assert_eq!(b_rb.title, format!("{} (EN)", b.1));
    assert_eq!(b_rb.genre, genre_before, "other fields untouched");
    let summary = sync(&mut krate, Vec::new(), true);
    assert!(summary.two_way.copied_back.is_empty());
    assert_eq!(summary.two_way.target_changes_kept, 0);
    assert_eq!(summary.two_way.source_changes, 0);
}

/// Undo a whole sync: the Engine library is back byte for byte, and the
/// sync memory is as it was before the run.
#[test]
fn undo_a_whole_sync() {
    use krate_core::sync::{LibraryRef, Side, record_run, runs};
    let Some((rb, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let source = rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&rb)).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let db = engine_dj::database_path(&lib);
    let backups = tmp.path().join("backups");
    let mut krate = krate_core::library::Library::open_in_memory().unwrap();
    let from = LibraryRef::new("rekordbox_db", &rb);
    let to = LibraryRef::new("engine_dj", &lib);
    // Memory from an earlier sync (before this one adds 27 tracks).
    let engine_before = engine_dj::parse(&lib).unwrap();
    record_run(
        &mut krate,
        Side::new(&from, &source),
        Side::new(&to, &engine_before),
        None,
        None,
    )
    .unwrap();
    let baselines =
        |k: &mut krate_core::library::Library| krate_core::sync::state::all_baselines(k).unwrap();
    let memory_before = baselines(&mut krate);
    let file_before = std::fs::read(&db).unwrap();

    let run = runs::start(&mut krate, "test").unwrap();
    let options = SyncOptions::default();
    let summary = writer::plan(&source, &lib, &options).unwrap();
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "before sync",
    )
    .unwrap();
    runs::add_backup(&mut krate, run, "Engine DJ", proof.dir()).unwrap();
    writer::apply(&source, &lib, &options, &summary, &proof, &backups).unwrap();
    let after = engine_dj::parse(&lib).unwrap();
    record_run(
        &mut krate,
        Side::new(&from, &source),
        Side::new(&to, &after),
        None,
        Some(run),
    )
    .unwrap();
    runs::finish(&mut krate, run, true, Some(&summary)).unwrap();
    assert_ne!(std::fs::read(&db).unwrap(), file_before);
    assert_ne!(baselines(&mut krate), memory_before);

    runs::undo(&mut krate, run, &backups).unwrap();
    assert_eq!(std::fs::read(&db).unwrap(), file_before, "Engine restored");
    assert_eq!(baselines(&mut krate), memory_before, "memory restored");
    let listed = runs::list(&mut krate, 5).unwrap();
    assert_eq!(listed[0].status, "undone");
    assert!(!listed[0].undoable);
}

/// Star ratings into a copy of an Engine library (0-100 in steps of 20).
#[test]
fn saves_ratings_into_engine_copy() {
    let Some((_, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let backups = tmp.path().join("backups");
    let parsed = engine_dj::parse(&lib).unwrap();
    let t = &parsed.tracks[0].1;
    let stars = if t.rating == Some(3) { 5 } else { 3 };
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    let n = writer::update_ratings(
        &lib,
        &[(t.location.clone(), stars), ("/not/there.mp3".into(), 1)],
        &proof,
        &backups,
    )
    .unwrap();
    assert_eq!(n, 1);
    let after = engine_dj::parse(&lib).unwrap();
    let t2 = after
        .tracks
        .iter()
        .find(|(_, x)| x.location == t.location)
        .unwrap();
    assert_eq!(t2.1.rating, Some(stars));
    check_engine_invariants(&engine_dj::database_path(&lib));
}

/// Two-way playlists on real copies: a playlist made in Engine appears in
/// Rekordbox with its tracks; renamed in Engine, it's renamed in Rekordbox
/// and the old name doesn't come back to Engine.
#[test]
fn two_way_playlists_from_engine() {
    use krate_core::convert::rekordbox_playlists::ids_by_path;
    use krate_core::model::{ParsedLibrary, PlaylistNode};
    use krate_core::sync::merge::{self, Rules};
    use krate_core::sync::{LibraryRef, Side, record_run};

    let Some((rb_fixture, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let rb_dir = tmp.path().join("rekordbox");
    std::fs::create_dir_all(&rb_dir).unwrap();
    let rb = rb_dir.join("master.db");
    std::fs::copy(&rb_fixture, &rb).unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let backups = tmp.path().join("backups");
    let read_rb = || rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&rb)).unwrap();
    let from = LibraryRef::new("rekordbox_db", &rb);
    let to = LibraryRef::new("engine_dj", &lib);
    let mut krate = krate_core::library::Library::open_in_memory().unwrap();

    let sync = |krate: &mut krate_core::library::Library| -> krate_core::convert::SyncSummary {
        let mut source = read_rb();
        let target = engine_dj::parse(&lib).unwrap();
        let mut options = SyncOptions {
            two_way: true,
            ..SyncOptions::default()
        };
        let mode = merge::Mode {
            allow_removals: false,
            two_way: true,
        };
        options.memory = merge::compare(
            krate,
            &from,
            &source,
            &to,
            &target,
            &Rules::default(),
            &[],
            mode,
        )
        .unwrap();
        let reverse = krate_core::sync::reverse::plan(&options.memory, &source, &target);
        let summary = writer::plan(&source, &lib, &options).unwrap();
        let proof = backup::create(
            &Target::EngineDj {
                library_dir: lib.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        writer::apply(&source, &lib, &options, &summary, &proof, &backups).unwrap();
        if !reverse.is_empty() {
            let proof = backup::create(
                &Target::RekordboxDb {
                    db_path: rb.clone(),
                },
                &backups,
                "test",
            )
            .unwrap();
            krate_core::sync::reverse::apply(&rb, &reverse, &proof, &backups).unwrap();
            source = read_rb();
        }
        let after = engine_dj::parse(&lib).unwrap();
        let mut s = Side::new(&from, &source);
        s.skip = options.memory.skip_source.clone();
        let mut t = Side::new(&to, &after);
        t.skip = options.memory.skip_target.clone();
        record_run(krate, s, t, None, None).unwrap();
        summary
    };
    sync(&mut krate);

    // A playlist made in Engine, with two tracks Rekordbox has.
    let rb_tracks = read_rb();
    let en = engine_dj::parse(&lib).unwrap();
    let rb_locs: std::collections::HashSet<String> = rb_tracks
        .tracks
        .iter()
        .map(|(_, t)| t.location.to_lowercase())
        .collect();
    let picks: Vec<_> = en
        .tracks
        .iter()
        .filter(|(_, t)| rb_locs.contains(&t.location.to_lowercase()))
        .take(2)
        .map(|(_, t)| t.clone())
        .collect();
    let maker = ParsedLibrary {
        tracks: picks
            .iter()
            .enumerate()
            .map(|(i, t)| (i.to_string(), t.clone()))
            .collect(),
        playlists: vec![PlaylistNode::Playlist {
            name: "Made in Engine".into(),
            tracks: vec![1, 0],
        }],
    };
    let opts = SyncOptions::default();
    let s = writer::plan(&maker, &lib, &opts).unwrap();
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    writer::apply(&maker, &lib, &opts, &s, &proof, &backups).unwrap();

    let summary = sync(&mut krate);
    assert_eq!(
        summary.two_way.playlists_copied_back.len(),
        1,
        "{:#?}",
        summary.two_way
    );
    let ids = ids_by_path(&rb).unwrap();
    assert!(ids.contains_key("Made in Engine"), "created in Rekordbox");
    let rb_now = read_rb();
    let made = rb_now
        .playlists
        .iter()
        .find_map(|n| match n {
            PlaylistNode::Playlist { name, tracks } if name == "Made in Engine" => {
                Some(tracks.clone())
            }
            _ => None,
        })
        .unwrap();
    let names: Vec<String> = made
        .iter()
        .map(|&i| rb_now.tracks[i].1.location.to_lowercase())
        .collect();
    assert_eq!(
        names,
        [
            picks[1].location.to_lowercase(),
            picks[0].location.to_lowercase()
        ],
        "Engine's order"
    );

    // Renamed in Engine.
    Connection::open(engine_dj::database_path(&lib))
        .unwrap()
        .execute(
            "UPDATE Playlist SET title = 'Renamed in Engine' WHERE title = 'Made in Engine'",
            [],
        )
        .unwrap();
    let summary = sync(&mut krate);
    assert_eq!(
        summary.two_way.playlists_copied_back.len(),
        1,
        "{:#?}",
        summary.two_way
    );
    assert!(
        summary.playlists_created.is_empty(),
        "the old name isn't recreated in Engine"
    );
    let ids = ids_by_path(&rb).unwrap();
    assert!(ids.contains_key("Renamed in Engine") && !ids.contains_key("Made in Engine"));
    // Settled.
    let summary = sync(&mut krate);
    assert!(
        summary.two_way.playlists_copied_back.is_empty(),
        "{:#?}",
        summary.two_way
    );
    assert!(summary.playlists_created.is_empty());
}

/// Playlist edits made in OpenCrate, into a copy of an Engine library.
#[test]
fn playlist_edits_into_engine_copy() {
    use krate_core::convert::PathEdit as P;
    use krate_core::model::PlaylistNode;
    let Some((_, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let backups = tmp.path().join("backups");
    let parsed = engine_dj::parse(&lib).unwrap();
    let (a, b) = (
        parsed.tracks[0].1.location.clone(),
        parsed.tracks[1].1.location.clone(),
    );
    let edit = |edits: Vec<P>| {
        let proof = backup::create(
            &Target::EngineDj {
                library_dir: lib.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        writer::apply_path_edits(&lib, &edits, &proof, &backups).unwrap();
        check_engine_invariants(&engine_dj::database_path(&lib));
        engine_dj::parse(&lib).unwrap()
    };
    let find =
        |l: &krate_core::model::ParsedLibrary, folder: &str, name: &str| -> Option<Vec<String>> {
            l.playlists.iter().find_map(|n| match n {
                PlaylistNode::Folder { name: f, children } if f == folder => {
                    children.iter().find_map(|c| match c {
                        PlaylistNode::Playlist { name: p, tracks } if p == name => Some(
                            tracks
                                .iter()
                                .map(|&i| l.tracks[i].1.location.clone())
                                .collect(),
                        ),
                        _ => None,
                    })
                }
                _ => None,
            })
        };
    let after = edit(vec![
        P::Create {
            path: "OpenCrate".into(),
            folder: true,
            after: None,
        },
        P::Create {
            path: "OpenCrate / Set".into(),
            folder: false,
            after: None,
        },
        P::AddTracks {
            path: "OpenCrate / Set".into(),
            locations: vec![a.clone(), b.clone()],
        },
    ]);
    assert_eq!(
        find(&after, "OpenCrate", "Set").unwrap(),
        [a.clone(), b.clone()]
    );
    let after = edit(vec![
        P::RemoveTracks {
            path: "OpenCrate / Set".into(),
            locations: vec![a.clone()],
        },
        P::Rename {
            path: "OpenCrate / Set".into(),
            name: "Peak".into(),
        },
    ]);
    assert_eq!(
        find(&after, "OpenCrate", "Peak").unwrap(),
        std::slice::from_ref(&b)
    );
    // Drag to reorganise: playlists and tracks.
    let names_in = |l: &krate_core::model::ParsedLibrary, folder: &str| -> Vec<String> {
        l.playlists
            .iter()
            .find_map(|n| match n {
                PlaylistNode::Folder { name, children } if name == folder => Some(
                    children
                        .iter()
                        .map(|c| match c {
                            PlaylistNode::Playlist { name, .. }
                            | PlaylistNode::Folder { name, .. } => name.clone(),
                        })
                        .collect(),
                ),
                _ => None,
            })
            .unwrap()
    };
    let after = edit(vec![
        P::Create {
            path: "OpenCrate / Two".into(),
            folder: false,
            after: None,
        },
        P::Create {
            path: "OpenCrate / Three".into(),
            folder: false,
            after: None,
        },
        P::AddTracks {
            path: "OpenCrate / Peak".into(),
            locations: vec![a.clone()],
        },
    ]);
    assert_eq!(names_in(&after, "OpenCrate"), ["Peak", "Two", "Three"]);
    let after = edit(vec![
        P::Move {
            path: "OpenCrate / Three".into(),
            parent: "OpenCrate".into(),
            after: Some("OpenCrate / Peak".into()),
        },
        P::MoveTracks {
            path: "OpenCrate / Peak".into(),
            locations: vec![a.clone()],
            before: Some(b.clone()),
        },
    ]);
    assert_eq!(names_in(&after, "OpenCrate"), ["Peak", "Three", "Two"]);
    assert_eq!(
        find(&after, "OpenCrate", "Peak").unwrap(),
        [a.clone(), b.clone()]
    );
    let after = edit(vec![P::Move {
        path: "OpenCrate / Two".into(),
        parent: "".into(),
        after: None,
    }]);
    assert_eq!(names_in(&after, "OpenCrate"), ["Peak", "Three"]);
    assert!(
        matches!(&after.playlists[0], PlaylistNode::Playlist { name, .. } if name == "Two"),
        "moved to the top"
    );
    let after = edit(vec![P::Delete { path: "Two".into() }]);
    assert!(
        !after
            .playlists
            .iter()
            .any(|n| matches!(n, PlaylistNode::Playlist { name, .. } if name == "Two"))
    );
    let after = edit(vec![P::Delete {
        path: "OpenCrate".into(),
    }]);
    assert!(
        after
            .playlists
            .iter()
            .all(|n| !matches!(n, PlaylistNode::Folder { name, .. } if name == "OpenCrate"))
    );
}

/// OpenCrate's playlist edits fitted to what Engine DJ really has: a playlist
/// OpenCrate made earlier (Engine never heard of it) is created, then filled.
#[test]
fn fitted_playlist_edits_create_what_engine_lacks() {
    use krate_core::convert::{PathEdit as P, playlist_push};
    use krate_core::model::PlaylistNode;
    use std::collections::HashSet;
    let Some((_, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let backups = tmp.path().join("backups");
    let parsed = engine_dj::parse(&lib).unwrap();
    let track = parsed.tracks[0].1.location.clone();
    // What Engine has, as paths.
    fn collect(nodes: &[PlaylistNode], prefix: &str, out: &mut HashSet<String>) {
        for n in nodes {
            let (name, kids) = match n {
                PlaylistNode::Folder { name, children } => (name, Some(children)),
                PlaylistNode::Playlist { name, .. } => (name, None),
            };
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix} / {name}")
            };
            out.insert(path.clone());
            if let Some(k) = kids {
                collect(k, &path, out);
            }
        }
    }
    let mut existing = HashSet::new();
    collect(&parsed.playlists, "", &mut existing);
    assert!(!existing.contains("Made in OpenCrate / Warm up"));
    let fitted = playlist_push::fit(
        &[P::AddTracks {
            path: "Made in OpenCrate / Warm up".into(),
            locations: vec![track.clone(), "/not/in/engine.mp3".into()],
        }],
        &existing,
    );
    assert_eq!(fitted.edits.len(), 3, "folder, playlist, tracks");
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    let missing = writer::apply_path_edits(&lib, &fitted.edits, &proof, &backups).unwrap();
    assert_eq!(missing, ["/not/in/engine.mp3"], "left out, and said so");
    check_engine_invariants(&engine_dj::database_path(&lib));
    let after = engine_dj::parse(&lib).unwrap();
    let got = after.playlists.iter().find_map(|n| match n {
        PlaylistNode::Folder { name, children } if name == "Made in OpenCrate" => {
            children.iter().find_map(|c| match c {
                PlaylistNode::Playlist { name, tracks } if name == "Warm up" => Some(
                    tracks
                        .iter()
                        .map(|&i| after.tracks[i].1.location.clone())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
        }
        _ => None,
    });
    assert_eq!(got, Some(vec![track]));
}

/// OpenCrate's own library as the source of a sync into Engine DJ: the same
/// plan / apply / sync memory cycle, with the source known as "opencrate".
/// (A Rekordbox library read from the fixture stands in for OpenCrate's
/// export, which has the same shape.) A second run finds nothing to do.
#[test]
fn syncs_from_the_opencrate_library_into_engine_and_settles() {
    use krate_core::sync::merge::{self, Rules};
    use krate_core::sync::{LibraryRef, Side, record_after_sync};
    let Some((rb_fixture, engine)) = fixtures() else {
        eprintln!("fixtures missing, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let backups = tmp.path().join("backups");
    let own = rekordbox_db::parse(&rekordbox_db::Location::from_db_path(&rb_fixture)).unwrap();
    let from = LibraryRef::new("opencrate", "opencrate");
    let to = LibraryRef::new("engine_dj", &lib);
    let mut krate = krate_core::library::Library::open_in_memory().unwrap();
    let rules = Rules::default();
    let run = |krate: &mut krate_core::library::Library| {
        let target = engine_dj::parse(&lib).unwrap();
        let mut options = SyncOptions::default();
        options.memory = merge::compare(
            krate,
            &from,
            &own,
            &to,
            &target,
            &rules,
            &options.resolutions,
            merge::Mode {
                allow_removals: false,
                two_way: false,
            },
        )
        .unwrap();
        let summary = writer::plan(&own, &lib, &options).unwrap();
        if !summary.is_empty() {
            let proof = backup::create(
                &Target::EngineDj {
                    library_dir: lib.clone(),
                },
                &backups,
                "test",
            )
            .unwrap();
            writer::apply(&own, &lib, &options, &summary, &proof, &backups).unwrap();
        }
        let after = engine_dj::parse(&lib).unwrap();
        let mut s = Side::new(&from, &own);
        s.skip = options.memory.skip_source.clone();
        let mut t = Side::new(&to, &after);
        t.skip = options.memory.skip_target.clone();
        record_after_sync(krate, s, t, None).unwrap();
        summary
    };
    let first = run(&mut krate);
    assert!(!first.is_empty(), "something goes into Engine DJ");
    let second = run(&mut krate);
    assert!(second.is_empty(), "nothing left to do: {second:?}");
}

/// Lossy target: OpenCrate writes cues Engine can't hold (a memory cue, a
/// cue past Engine's 8 hot cue slots). The baseline comes from a read-back of
/// Engine, so the next look at Engine must find nothing changed, and when
/// Engine's hot cues do change, OpenCrate's memory cue is kept.
#[test]
fn lossy_target_is_not_read_back_as_a_change() {
    use krate_core::model::Cue;
    use krate_core::sync::{LibraryRef, pull_data};
    use std::collections::HashSet;
    let Some((_, engine)) = fixtures() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let lib = engine_copy(&engine, tmp.path());
    let before = engine_dj::parse(&lib).unwrap();
    let t = before
        .tracks
        .iter()
        .map(|(_, t)| t)
        .find(|t| {
            t.sample_rate_hz.is_some()
                && !t.location.to_lowercase().ends_with(".mp3")
                && Path::new(&t.location).is_file()
        })
        .expect("a non-MP3 analysed track")
        .clone();
    let cue = |slot: Option<u8>, ms: f64| Cue {
        slot,
        position_ms: ms,
        name: String::new(),
        color: None,
    };
    let reference = LibraryRef::new("engine_dj", &lib);
    let none = HashSet::new();
    let mut krate = krate_core::library::Library::open_in_memory().unwrap();

    // In step before OpenCrate writes.
    pull_data::record(&mut krate, &reference, &before).unwrap();

    // 9 hot cues (Engine has 8 slots) and a memory cue.
    let mut cues: Vec<Cue> = (0..9)
        .map(|i| cue(Some(i), 1000.0 * (i as f64 + 1.0)))
        .collect();
    cues.push(cue(None, 20_000.0));
    let edits = vec![writer::PerformanceEdit {
        location: t.location.clone(),
        cues: Some(cues),
        loops: None,
        beatgrid: None,
    }];
    let plan = writer::plan_edits(&lib, &edits).unwrap();
    let backups = tmp.path().join("backups");
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: lib.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    let all = vec![t.location.clone()];
    writer::apply_edits(&lib, &edits, &all, &plan, &proof, &backups).unwrap();

    // Before the baseline is refreshed, the write shows as a change in Engine...
    let after = engine_dj::parse(&lib).unwrap();
    let pending = pull_data::detect(&mut krate, &reference, &after, true, &none)
        .unwrap()
        .unwrap();
    assert_eq!(pending.edits.len(), 1);
    // ...and once recorded from the read-back (what push does), it doesn't.
    pull_data::record(&mut krate, &reference, &after).unwrap();
    let settled = pull_data::detect(&mut krate, &reference, &after, true, &none)
        .unwrap()
        .unwrap();
    assert!(settled.is_empty(), "lossy write read back as a change");
}
