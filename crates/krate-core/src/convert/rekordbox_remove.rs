//! Removing duplicate tracks from a Rekordbox `master.db` (steps 4a and 4b of
//! docs/design/duplicate-files.md). The extra file and the kept file are
//! byte-identical.
//!
//! **4a, playlists and rating (verified writers):** every playlist that holds
//! the extra track gets the kept track in its place (first place wins when a
//! playlist holds both), written with the same playlist writer as Sync
//! (`rekordbox_playlists::SetTracks`, which also updates
//! `masterPlaylists6.xml`). The kept track takes the extra's rating if it has
//! none. A pair is only handled when **both** tracks are in this library; if
//! the kept file isn't in Rekordbox, the extra stays as it is.
//!
//! **4b, removing the extra track from the collection:** Rekordbox's own
//! "Remove from Collection" has not been compared against this writer yet, so
//! [`COLLECTION_REMOVAL_VERIFIED`] is `false` and the app does not call it. The
//! code and its test exist so the comparison can be made against a real
//! before/after of Rekordbox (see docs/design/duplicate-files.md).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use super::rekordbox_db::{Counter, check_schema, content_ids, open, path_key, timestamp};
use super::rekordbox_playlists::{self, PlaylistEdit, PlaylistRef};
use crate::backup::{self, BackupProof, Target};
use crate::library::dupfiles::DupRemoval;
use crate::{Error, Result};

/// Set to `true` only after the collection removal below has been checked
/// against what Rekordbox itself writes for "Remove from Collection".
pub const COLLECTION_REMOVAL_VERIFIED: bool = false;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct RekordboxRemoveReport {
    /// Playlists rewritten.
    pub playlists_changed: usize,
    /// Playlist places that moved to the kept track.
    pub places_moved: usize,
    /// Places dropped because the kept track was already in that playlist.
    pub places_dropped: usize,
    pub ratings_carried: usize,
    /// Extra tracks taken out of the collection (4b).
    pub removed_from_collection: usize,
    /// Extra files whose track now has no playlist place left in Rekordbox
    /// (and, if collection removal ran, is gone from the collection).
    pub handled: Vec<String>,
    /// Files left alone, with why.
    pub skipped: Vec<(String, String)>,
    /// Whether this version takes extra tracks out of the collection
    /// ([`COLLECTION_REMOVAL_VERIFIED`]); if not, they stay there.
    pub collection_removal: bool,
}

/// What the writer would do. Reads only.
pub fn preview(db_path: &Path, items: &[DupRemoval]) -> Result<RekordboxRemoveReport> {
    let (_, report) = plan(db_path, items)?;
    Ok(report)
}

struct Plan {
    edits: Vec<PlaylistEdit>,
    /// (keeper location, stars) to write.
    ratings: Vec<(String, u8)>,
    /// Content IDs of the extras (for 4b).
    extra_ids: Vec<String>,
}

fn plan(db_path: &Path, items: &[DupRemoval]) -> Result<(Plan, RekordboxRemoveReport)> {
    let conn = open(db_path, false)?;
    check_schema(&conn)?;
    let ids = content_ids(&conn)?;
    let mut report = RekordboxRemoveReport {
        collection_removal: COLLECTION_REMOVAL_VERIFIED,
        ..Default::default()
    };
    // extra path key -> keeper location (as the caller spelled it)
    let mut map: HashMap<String, String> = HashMap::new();
    let mut ratings = Vec::new();
    let mut extra_ids = Vec::new();
    let rating = |id: &str| -> Result<i64> {
        Ok(conn
            .query_row(
                "SELECT COALESCE(Rating, 0) FROM djmdContent WHERE ID = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    };
    for item in items {
        let keep_key = path_key(&item.keep_path);
        let Some(keep_id) = ids.get(&keep_key) else {
            for e in &item.remove_paths {
                if ids.contains_key(&path_key(e)) {
                    report.skipped.push((
                        e.clone(),
                        "the copy that stays isn't in Rekordbox's library".into(),
                    ));
                }
            }
            continue;
        };
        let mut carried = false;
        for extra in &item.remove_paths {
            let key = path_key(extra);
            if key == keep_key {
                continue;
            }
            let Some(extra_id) = ids.get(&key) else {
                continue; // not in Rekordbox: nothing to do here
            };
            map.insert(key, item.keep_path.clone());
            extra_ids.push(extra_id.clone());
            if !carried && rating(keep_id)? == 0 && rating(extra_id)? > 0 {
                ratings.push((
                    item.keep_path.clone(),
                    (rating(extra_id)? / 51).clamp(1, 5) as u8,
                ));
                report.ratings_carried += 1;
                carried = true;
            }
            report.handled.push(extra.clone());
        }
    }
    drop(conn);

    // Playlists that hold an extra.
    let snap = rekordbox_playlists::snapshot(db_path)?;
    let ids_by_path = rekordbox_playlists::ids_by_path(db_path)?;
    let mut edits = Vec::new();
    let mut paths: Vec<&String> = snap.keys().collect();
    paths.sort();
    for path in paths {
        let entry = &snap[path];
        if entry.folder || !entry.tracks.iter().any(|t| map.contains_key(&path_key(t))) {
            continue;
        }
        let Some(id) = ids_by_path.get(path) else {
            continue;
        };
        let mut seen: HashSet<String> = HashSet::new();
        let mut out: Vec<String> = Vec::new();
        for t in &entry.tracks {
            let key = path_key(t);
            let (loc, moved) = match map.get(&key) {
                Some(keeper) => (keeper.clone(), true),
                None => (t.clone(), false),
            };
            if seen.insert(path_key(&loc)) {
                out.push(loc);
                if moved {
                    report.places_moved += 1;
                }
            } else if moved {
                report.places_dropped += 1;
            } else {
                // The same track listed twice already: keep as it was.
                out.push(loc);
            }
        }
        edits.push(PlaylistEdit::SetTracks {
            playlist: PlaylistRef::Id(id.clone()),
            locations: out,
        });
        report.playlists_changed += 1;
    }
    Ok((
        Plan {
            edits,
            ratings,
            extra_ids,
        },
        report,
    ))
}

/// Do 4a (and 4b when `remove_from_collection` and
/// [`COLLECTION_REMOVAL_VERIFIED`]). Same safety as the other Rekordbox
/// writers: backup proof, Rekordbox closed, integrity check and restore.
pub fn remove_duplicates(
    db_path: &Path,
    items: &[DupRemoval],
    remove_from_collection: bool,
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<RekordboxRemoveReport> {
    proof.covers(&Target::RekordboxDb {
        db_path: db_path.to_path_buf(),
    })?;
    if crate::parsers::rekordbox_db::is_rekordbox_running() {
        return Err(Error::AppRunning("Rekordbox".into()));
    }
    let (plan, mut report) = plan(db_path, items)?;
    if !plan.edits.is_empty() {
        rekordbox_playlists::apply_playlist_edits(db_path, &plan.edits, proof, backups_root)?;
    }
    if !plan.ratings.is_empty() {
        super::rekordbox_db::update_ratings(db_path, &plan.ratings, proof, backups_root)?;
    }
    if remove_from_collection && COLLECTION_REMOVAL_VERIFIED {
        report.removed_from_collection =
            remove_from_collection_ids(db_path, &plan.extra_ids, proof, backups_root)?;
    }
    log::info!(
        "Rekordbox {}: {} playlists rewritten, {} places moved, {} dropped, {} removed from the collection",
        db_path.display(),
        report.playlists_changed,
        report.places_moved,
        report.places_dropped,
        report.removed_from_collection
    );
    Ok(report)
}

/// Tables with a column naming a track: (table, column).
fn content_references(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut tables: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        for t in stmt.query_map([], |r| r.get::<_, String>(0))? {
            tables.push(t?);
        }
    }
    let mut out = Vec::new();
    for t in tables {
        if t == "djmdContent" {
            continue;
        }
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({t})"))?;
        for c in stmt.query_map([], |r| r.get::<_, String>(1))? {
            let c = c?;
            if c.starts_with("ContentID") {
                out.push((t.clone(), c));
            }
        }
    }
    Ok(out)
}

/// 4b: delete the tracks (and every row that points at them) outright, as
/// removed playlist entries are. Refuses a library that uses Cloud Library
/// Sync (deletions would have to be synced the way Rekordbox does it).
fn remove_from_collection_ids(
    db_path: &Path,
    ids: &[String],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<usize> {
    if super::rekordbox_db::uses_cloud_library_sync(db_path)? {
        return Err(Error::Unsupported(
            "this Rekordbox library uses Cloud Library Sync; remove the tracks in Rekordbox itself"
                .into(),
        ));
    }
    let mut conn = open(db_path, true)?;
    check_schema(&conn)?;
    let refs = content_references(&conn)?;
    let now = timestamp();
    let mut removed = 0;
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut counter = Counter(tx.query_row(
            "SELECT COALESCE(int_1, 0) FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
            [],
            |r| r.get(0),
        )?);
        for id in ids {
            for (table, column) in &refs {
                // Names come from sqlite_master, not from input.
                tx.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), [id])?;
            }
            removed += tx.execute("DELETE FROM djmdContent WHERE ID = ?1", [id])?;
            counter.next();
        }
        tx.execute(
            "UPDATE agentRegistry SET int_1 = ?1, updated_at = ?2 WHERE registry_id = 'localUpdateCount'",
            params![counter.0, now],
        )?;
        tx.commit()?;
    }
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    let left: i64 = {
        let mut n = 0;
        for id in ids {
            n += conn.query_row(
                "SELECT COUNT(*) FROM djmdContent WHERE ID = ?1",
                [id],
                |r| r.get::<_, i64>(0),
            )?;
        }
        n
    };
    if check != "ok" || left != 0 {
        drop(conn);
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "removing tracks from Rekordbox didn't check out ({check}, {left} left); the backup was restored"
        )));
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a copy of a real library (test-libraries/rekordbox-db-current,
    /// git-ignored): fold one track into another in every playlist, then
    /// remove it from the collection, and check the database stays sound.
    #[test]
    fn works_on_a_copy_of_a_real_library() {
        let src =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/rekordbox-db-current");
        if !src.join("master.db").is_file() || crate::parsers::rekordbox_db::is_rekordbox_running()
        {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        for e in std::fs::read_dir(&src).unwrap().flatten() {
            if e.path().is_file() {
                std::fs::copy(e.path(), dir.path().join(e.file_name())).unwrap();
            }
        }
        let db = dir.path().join("master.db");
        // A track that is in at least one playlist, and any other track.
        let conn = open(&db, false).unwrap();
        let extra: (String, String) = conn
            .query_row(
                "SELECT c.ID, c.FolderPath FROM djmdContent c JOIN djmdSongPlaylist s ON s.ContentID = c.ID
                 WHERE c.rb_local_deleted = 0 AND s.rb_local_deleted = 0 LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let keeper: (String, String) = conn
            .query_row(
                "SELECT ID, FolderPath FROM djmdContent WHERE ID != ?1 AND rb_local_deleted = 0 LIMIT 1",
                [&extra.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        drop(conn);
        let items = vec![DupRemoval {
            keep_path: keeper.1.clone(),
            remove_paths: vec![extra.1.clone()],
        }];
        let pre = preview(&db, &items).unwrap();
        assert!(pre.playlists_changed >= 1);
        let backups = dir.path().join("backups");
        let proof = backup::create(
            &Target::RekordboxDb {
                db_path: db.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        let r = remove_duplicates(&db, &items, false, &proof, &backups).unwrap();
        assert_eq!(r.playlists_changed, pre.playlists_changed);
        let conn = open(&db, false).unwrap();
        let left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM djmdSongPlaylist WHERE ContentID = ?1",
                [&extra.0],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        // 4b writer, called directly (the app doesn't until it is verified).
        let n = remove_from_collection_ids(&db, std::slice::from_ref(&extra.0), &proof, &backups)
            .unwrap();
        assert_eq!(n, 1);
        let conn = open(&db, false).unwrap();
        let check: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(check, "ok");
    }
}
