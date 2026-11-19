//! Removing duplicate tracks from an Engine DJ library (`m.db`), step 3 of
//! docs/design/duplicate-files.md. The two files are byte-identical, so the
//! kept track's cues, grid and so on are valid for either.
//!
//! For each extra track:
//! - its **playlist places** go to the kept track (same position in the
//!   playlist), or are dropped where the kept track is already in that
//!   playlist;
//! - its **rating**, **hot cues**, **loops** and **beat grid** fill gaps in
//!   the kept track (the kept track's own data is never overwritten);
//! - then the track is deleted, with its performance data. Engine's
//!   `PlaylistEntity` has no foreign key to `Track`, so entries are removed
//!   explicitly (a trigger keeps the playlist's chain intact).
//!
//! If the kept file isn't in this library, the first extra track is pointed
//! at the kept file instead. Audio files are not touched here.
//!
//! [`preview`] only reads; [`remove_duplicates`] has the same safety as the
//! other Engine writers (backup proof, Engine closed, one immediate
//! transaction, integrity check with automatic restore).

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;

use super::engine_relink::{path_key, relative_to, track_ids_by_path};
use crate::backup::{self, BackupProof, Target};
use crate::library::dupfiles::DupRemoval;
use crate::parsers::engine_dj::blobs;
use crate::parsers::engine_dj::database_path;
use crate::util::now_unix;
use crate::{Error, Result};

const SUPPORTED_SCHEMA: (i64, i64) = (3, 0);

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EngineRemoveReport {
    /// Tracks deleted (folded into the kept track).
    pub removed: usize,
    /// Tracks pointed at the kept file because the kept file had no track here.
    pub repointed: usize,
    /// Playlist places that moved to the kept track.
    pub playlists_moved: usize,
    /// Playlist places dropped because the kept track was already there.
    pub playlists_dropped: usize,
    pub ratings_carried: usize,
    /// Hot cues and loops copied into free slots.
    pub cues_carried: usize,
    pub grids_carried: usize,
    /// Files that aren't in this Engine library at all, or can't be handled, with why.
    pub skipped: Vec<(String, String)>,
    /// The extra files whose track was removed or re-pointed here.
    pub handled: Vec<String>,
}

/// What [`remove_duplicates`] would do. Reads only.
pub fn preview(library_dir: &Path, items: &[DupRemoval]) -> Result<EngineRemoveReport> {
    let conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    run(&conn, library_dir, items, false)
}

/// Remove the extra tracks (see the module docs). Returns what was done.
pub fn remove_duplicates(
    library_dir: &Path,
    items: &[DupRemoval],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<EngineRemoveReport> {
    proof.covers(&Target::EngineDj {
        library_dir: library_dir.to_path_buf(),
    })?;
    if super::engine_dj::is_engine_running() {
        return Err(Error::AppRunning("Engine DJ".into()));
    }
    let mut conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let report = run(&tx, library_dir, items, true)?;
    tx.commit()?;
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "integrity check failed after removing duplicates ({check}); the backup was restored"
        )));
    }
    log::info!(
        "Engine DJ {}: {} duplicate tracks removed, {} re-pointed",
        library_dir.display(),
        report.removed,
        report.repointed
    );
    Ok(report)
}

fn check_schema(conn: &Connection) -> Result<()> {
    let (major, minor): (i64, i64) = conn.query_row(
        "SELECT schemaVersionMajor, schemaVersionMinor FROM Information",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if (major, minor) != SUPPORTED_SCHEMA {
        return Err(Error::Unsupported(format!(
            "Engine DJ database schema {major}.{minor} hasn't been tested with OpenCrate; not writing to it"
        )));
    }
    Ok(())
}

fn run(
    conn: &Connection,
    library_dir: &Path,
    items: &[DupRemoval],
    write: bool,
) -> Result<EngineRemoveReport> {
    let mut ids: HashMap<String, i64> = track_ids_by_path(conn, library_dir)?;
    let mut report = EngineRemoveReport::default();
    let now = now_unix();
    for item in items {
        let keep_key = path_key(&item.keep_path);
        let mut keeper = ids.get(&keep_key).copied();
        for extra in &item.remove_paths {
            let extra_key = path_key(extra);
            if extra_key == keep_key {
                continue;
            }
            let Some(&id) = ids.get(&extra_key) else {
                report
                    .skipped
                    .push((extra.clone(), "not in this Engine DJ library".into()));
                continue;
            };
            let Some(k) = keeper else {
                // Nothing to merge into: this track becomes the kept one.
                let Some(rel) = relative_to(library_dir, Path::new(&item.keep_path)) else {
                    report.skipped.push((
                        extra.clone(),
                        "the kept file is on another drive than the Engine library".into(),
                    ));
                    continue;
                };
                if write {
                    let p = Path::new(&item.keep_path);
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let ty = p
                        .extension()
                        .map(|e| e.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    conn.execute(
                        "UPDATE Track SET path = ?1, filename = ?2, fileType = ?3, lastEditTime = ?4
                         WHERE id = ?5",
                        params![rel, name, ty, now, id],
                    )?;
                }
                ids.remove(&extra_key);
                ids.insert(keep_key.clone(), id);
                keeper = Some(id);
                report.repointed += 1;
                report.handled.push(extra.clone());
                continue;
            };
            fold(conn, k, id, write, now, &mut report)?;
            ids.remove(&extra_key);
            report.removed += 1;
            report.handled.push(extra.clone());
        }
    }
    Ok(report)
}

/// Move what track `gone` has into `keep`, then delete `gone`.
type PerfBlobs = (Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>);

fn fold(
    conn: &Connection,
    keep: i64,
    gone: i64,
    write: bool,
    now: i64,
    report: &mut EngineRemoveReport,
) -> Result<()> {
    // Playlist places.
    let in_keeper_list = "SELECT listId FROM PlaylistEntity WHERE trackId = ?1";
    let moved: i64 = conn.query_row(
        &format!(
            "SELECT COUNT(*) FROM PlaylistEntity WHERE trackId = ?2 AND listId NOT IN ({in_keeper_list})"
        ),
        params![keep, gone],
        |r| r.get(0),
    )?;
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM PlaylistEntity WHERE trackId = ?1",
        [gone],
        |r| r.get(0),
    )?;
    report.playlists_moved += moved as usize;
    report.playlists_dropped += (total - moved) as usize;

    // Rating, then performance data.
    let rating = |id: i64| -> Result<i64> {
        Ok(conn
            .query_row(
                "SELECT COALESCE(rating, 0) FROM Track WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    };
    let carry_rating = rating(keep)? == 0 && rating(gone)? > 0;
    let perf = |id: i64| -> Result<PerfBlobs> {
        Ok(conn
            .query_row(
                "SELECT quickCues, loops, beatData FROM PerformanceData WHERE trackId = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .unwrap_or((None, None, None)))
    };
    let (k_cues, k_loops, k_grid) = perf(keep)?;
    let (g_cues, g_loops, g_grid) = perf(gone)?;
    let new_cues = merge_cues(k_cues.as_deref(), g_cues.as_deref());
    let new_loops = merge_loops(k_loops.as_deref(), g_loops.as_deref());
    let carry_grid =
        has_grid(k_grid.as_deref()) == Some(false) && has_grid(g_grid.as_deref()) == Some(true);
    if carry_rating {
        report.ratings_carried += 1;
    }
    report.cues_carried +=
        new_cues.as_ref().map_or(0, |c| c.1) + new_loops.as_ref().map_or(0, |c| c.1);
    if carry_grid {
        report.grids_carried += 1;
    }
    if !write {
        return Ok(());
    }

    if moved > 0 {
        conn.execute(
            &format!(
                "UPDATE PlaylistEntity SET trackId = ?1 WHERE trackId = ?2 AND listId NOT IN ({in_keeper_list})"
            ),
            params![keep, gone],
        )?;
    }
    // What's left is in lists the kept track is in already. The delete
    // trigger repairs each list's chain.
    conn.execute("DELETE FROM PlaylistEntity WHERE trackId = ?1", [gone])?;
    if carry_rating {
        conn.execute(
            "UPDATE Track SET rating = (SELECT rating FROM Track WHERE id = ?2), lastEditTime = ?3
             WHERE id = ?1",
            params![keep, gone, now],
        )?;
    }
    if let Some((blob, _)) = &new_cues {
        conn.execute(
            "UPDATE PerformanceData SET quickCues = ?1 WHERE trackId = ?2",
            params![blob, keep],
        )?;
    }
    if let Some((blob, _)) = &new_loops {
        conn.execute(
            "UPDATE PerformanceData SET loops = ?1 WHERE trackId = ?2",
            params![blob, keep],
        )?;
    }
    if carry_grid {
        conn.execute(
            "UPDATE PerformanceData SET beatData = (SELECT beatData FROM PerformanceData WHERE trackId = ?2)
             WHERE trackId = ?1",
            params![keep, gone],
        )?;
    }
    conn.execute("DELETE FROM PerformanceData WHERE trackId = ?1", [gone])?;
    conn.execute("DELETE FROM PreparelistEntity WHERE trackId = ?1", [gone])?;
    conn.execute("DELETE FROM Track WHERE id = ?1", [gone])?;
    Ok(())
}

/// `Some(true)` if a beatData blob holds a set grid, `Some(false)` if there is none.
fn has_grid(blob: Option<&[u8]>) -> Option<bool> {
    match blob.filter(|b| b.len() > 4) {
        None => Some(false),
        Some(b) => blobs::uncompress(b)
            .ok()
            .and_then(|raw| blobs::beat_data_full(&raw).ok().flatten())
            .map(|d| d.is_set != 0 && !d.default_grid.is_empty()),
    }
}

/// The kept track's hot cues plus the other's in free slots: the new blob and
/// how many cues were added; `None` if nothing is added (or a blob can't be read).
fn merge_cues(keep: Option<&[u8]>, gone: Option<&[u8]>) -> Option<(Vec<u8>, usize)> {
    let read = |b: Option<&[u8]>| -> Option<blobs::QuickCues> {
        match b.filter(|b| b.len() > 4) {
            None => Some(blobs::QuickCues::default()),
            Some(b) => blobs::quick_cues(&blobs::uncompress(b).ok()?).ok(),
        }
    };
    let mut k = read(keep)?;
    let g = read(gone)?;
    let mut added = 0;
    for c in g.hot_cues {
        if !k.hot_cues.iter().any(|x| x.slot == c.slot) {
            k.hot_cues.push(c);
            added += 1;
        }
    }
    if added == 0 {
        return None;
    }
    if k.slot_count == 0 {
        k.slot_count = 8;
        // The kept track had no blob: take the other's main cue too.
        k.raw_main = g.raw_main;
    }
    Some((blobs::compress(&blobs::encode_quick_cues(&k)).ok()?, added))
}

fn merge_loops(keep: Option<&[u8]>, gone: Option<&[u8]>) -> Option<(Vec<u8>, usize)> {
    let read = |b: Option<&[u8]>| -> Option<Vec<blobs::SavedLoop>> {
        match b.filter(|b| !b.is_empty()) {
            None => Some(Vec::new()),
            Some(b) => blobs::loops(b).ok(),
        }
    };
    let mut k = read(keep)?;
    let g = read(gone)?;
    let mut added = 0;
    for l in g {
        if !k.iter().any(|x| x.slot == l.slot) {
            k.push(l);
            added += 1;
        }
    }
    (added > 0).then(|| (blobs::encode_loops(&k), added))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::engine_new::create_library;
    use crate::parsers::engine_dj::blobs::{HotCue, QuickCues};

    struct Fixture {
        _dir: tempfile::TempDir,
        lib: std::path::PathBuf,
        music: std::path::PathBuf,
        backups: std::path::PathBuf,
    }

    fn cue(slot: u8, at: f64) -> HotCue {
        HotCue {
            slot,
            label: format!("c{slot}"),
            sample_offset: at,
            color: (1, 2, 3),
        }
    }

    fn quick(cues: Vec<HotCue>) -> Vec<u8> {
        blobs::compress(&blobs::encode_quick_cues(&QuickCues {
            hot_cues: cues,
            slot_count: 8,
            raw_main: blobs::RawMainCue {
                adjusted: -1.0,
                is_adjusted: 0,
                default: -1.0,
            },
            ..Default::default()
        }))
        .unwrap()
    }

    /// Tracks 1 `a.aiff` (keeper), 2 `a-1.aiff` (extra), 3 `b-1.aiff` (extra,
    /// no keeper track), two playlists: P1 holds 1,2; P2 holds 2 and 3.
    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("Engine Library");
        create_library(&lib).unwrap();
        let music = dir.path().join("Music");
        std::fs::create_dir_all(&music).unwrap();
        let conn = Connection::open(database_path(&lib)).unwrap();
        for name in ["a.aiff", "a-1.aiff", "b-1.aiff"] {
            conn.execute(
                "INSERT INTO Track (path, filename, fileType, bitrate, fileBytes, length, rating)
                 VALUES (?1, ?2, 'aiff', 1411, 1000, 200, 0)",
                params![format!("../Music/{name}"), name],
            )
            .unwrap();
        }
        conn.execute("UPDATE Track SET rating = 80 WHERE id = 2", [])
            .unwrap();
        conn.execute(
            "UPDATE PerformanceData SET quickCues = ?1 WHERE trackId = 1",
            [quick(vec![cue(0, 100.0)])],
        )
        .unwrap();
        conn.execute(
            "UPDATE PerformanceData SET quickCues = ?1 WHERE trackId = 2",
            [quick(vec![cue(0, 999.0), cue(3, 300.0)])],
        )
        .unwrap();
        for title in ["P1", "P2"] {
            conn.execute(
                "INSERT INTO Playlist (title, parentListId, isPersisted, nextListId, lastEditTime)
                 VALUES (?1, 0, 1, 0, '2020-01-01')",
                [title],
            )
            .unwrap();
        }
        let uuid: String = conn
            .query_row("SELECT uuid FROM Information", [], |r| r.get(0))
            .unwrap();
        // Chains: list 1: e1(track1) -> e2(track2); list 2: e3(track2) -> e4(track3)
        for (list, track, next) in [(1, 1, 2), (1, 2, 0), (2, 2, 4), (2, 3, 0)] {
            conn.execute(
                "INSERT INTO PlaylistEntity (listId, trackId, databaseUuid, nextEntityId, membershipReference)
                 VALUES (?1, ?2, ?3, ?4, 0)",
                params![list, track, uuid, next],
            )
            .unwrap();
        }
        Fixture {
            backups: dir.path().join("backups"),
            _dir: dir,
            lib,
            music,
        }
    }

    fn items(f: &Fixture) -> Vec<DupRemoval> {
        let p = |n: &str| f.music.join(n).to_string_lossy().into_owned();
        vec![
            DupRemoval {
                keep_path: p("a.aiff"),
                remove_paths: vec![p("a-1.aiff")],
            },
            DupRemoval {
                keep_path: p("b.aiff"),
                remove_paths: vec![p("b-1.aiff")],
            },
        ]
    }

    fn count(f: &Fixture, sql: &str) -> i64 {
        Connection::open(database_path(&f.lib))
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn preview_reports_and_changes_nothing() {
        let f = fixture();
        let r = preview(&f.lib, &items(&f)).unwrap();
        assert_eq!((r.removed, r.repointed), (1, 1));
        assert_eq!((r.playlists_moved, r.playlists_dropped), (1, 1));
        assert_eq!((r.ratings_carried, r.cues_carried), (1, 1));
        assert_eq!(count(&f, "SELECT COUNT(*) FROM Track"), 3);
    }

    #[test]
    fn removal_carries_playlists_rating_and_free_cue_slots() {
        if super::super::engine_dj::is_engine_running() {
            return; // the writer refuses while Engine DJ runs
        }
        let f = fixture();
        let proof = backup::create(
            &Target::EngineDj {
                library_dir: f.lib.clone(),
            },
            &f.backups,
            "test",
        )
        .unwrap();
        let r = remove_duplicates(&f.lib, &items(&f), &proof, &f.backups).unwrap();
        assert_eq!((r.removed, r.repointed), (1, 1));
        assert_eq!(count(&f, "SELECT COUNT(*) FROM Track"), 2);
        assert_eq!(count(&f, "SELECT COUNT(*) FROM PerformanceData"), 2);
        assert_eq!(count(&f, "SELECT rating FROM Track WHERE id = 1"), 80);
        // Track 3 now is b.aiff.
        assert_eq!(
            count(
                &f,
                "SELECT COUNT(*) FROM Track WHERE id = 3 AND filename = 'b.aiff'"
            ),
            1
        );
        // List 1 held 1 and 2: the extra's place is dropped, one entry left.
        assert_eq!(
            count(&f, "SELECT COUNT(*) FROM PlaylistEntity WHERE listId = 1"),
            1
        );
        // List 2 held 2 and 3: 2 became 1; chain still e3 -> e4.
        assert_eq!(
            count(
                &f,
                "SELECT COUNT(*) FROM PlaylistEntity WHERE listId = 2 AND trackId = 1 AND nextEntityId = 4"
            ),
            1
        );
        assert_eq!(
            count(&f, "SELECT COUNT(*) FROM PlaylistEntity WHERE trackId = 2"),
            0
        );
        // Cues: slot 0 stays 100, slot 3 comes over.
        let conn = Connection::open(database_path(&f.lib)).unwrap();
        let blob: Vec<u8> = conn
            .query_row(
                "SELECT quickCues FROM PerformanceData WHERE trackId = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let q = blobs::quick_cues(&blobs::uncompress(&blob).unwrap()).unwrap();
        let at = |s: u8| {
            q.hot_cues
                .iter()
                .find(|c| c.slot == s)
                .map(|c| c.sample_offset)
        };
        assert_eq!((at(0), at(3)), (Some(100.0), Some(300.0)));
    }

    /// On a copy of a real Engine library (test-libraries/engine, git-ignored):
    /// merge one track into another and check the database stays sound.
    #[test]
    fn works_on_a_copy_of_a_real_library() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/engine");
        if !database_path(&src).is_file() || super::super::engine_dj::is_engine_running() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("Engine Library");
        std::fs::create_dir_all(lib.join("Database2")).unwrap();
        for e in std::fs::read_dir(src.join("Database2")).unwrap().flatten() {
            std::fs::copy(e.path(), lib.join("Database2").join(e.file_name())).unwrap();
        }
        let conn = Connection::open(database_path(&lib)).unwrap();
        let before: i64 = conn
            .query_row("SELECT COUNT(*) FROM Track", [], |r| r.get(0))
            .unwrap();
        let ids = track_ids_by_path(&conn, &lib).unwrap();
        let mut paths: Vec<String> = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT path FROM Track WHERE path IS NOT NULL ORDER BY id LIMIT 2")
                .unwrap();
            for p in stmt.query_map([], |r| r.get::<_, String>(0)).unwrap() {
                paths.push(super::super::engine_relink::resolve_for_tests(
                    &lib,
                    &p.unwrap(),
                ));
            }
        }
        // Engine itself leaves some dangling entries; ours must add none.
        let orphans_before: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM PlaylistEntity WHERE trackId NOT IN (SELECT id FROM Track)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        drop(conn);
        if paths.len() < 2 || ids.len() < 2 {
            return;
        }
        let items = vec![DupRemoval {
            keep_path: paths[0].clone(),
            remove_paths: vec![paths[1].clone()],
        }];
        let backups = dir.path().join("backups");
        let proof = backup::create(
            &Target::EngineDj {
                library_dir: lib.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        let r = remove_duplicates(&lib, &items, &proof, &backups).unwrap();
        assert_eq!(r.removed, 1);
        let conn = Connection::open(database_path(&lib)).unwrap();
        let after: i64 = conn
            .query_row("SELECT COUNT(*) FROM Track", [], |r| r.get(0))
            .unwrap();
        assert_eq!(after, before - 1);
        let check: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(check, "ok");
        let orphans: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM PlaylistEntity WHERE trackId NOT IN (SELECT id FROM Track)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(orphans <= orphans_before, "{orphans} > {orphans_before}");
    }
}
