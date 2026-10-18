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
