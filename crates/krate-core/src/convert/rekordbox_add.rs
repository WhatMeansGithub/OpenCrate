//! Syncing OpenCrate's own library *into* Rekordbox's `master.db`: songs
//! Rekordbox doesn't have yet are added, then OpenCrate's playlists are
//! merged in. Merge adds only; Rewrite (`mirror`) also removes playlists,
//! folders and entries OpenCrate doesn't have. Songs are never removed.
//!
//! A song is added the way Rekordbox's own import (and `rbox`'s
//! `create_content`) does it: a `djmdContent` row with the tag values and
//! *not analysed*. Rekordbox then analyses it (BPM, grid, waveform) when the
//! DJ asks it to. Cues and beatgrids from OpenCrate are not sent: they
//! live in Rekordbox's analysis files, which OpenCrate doesn't write.
//!
//! Safety: same as the other `master.db` writers - verified backup first
//! (the caller's `BackupProof`), refuses while Rekordbox runs, one
//! transaction, `PRAGMA integrity_check`, restore on any failure.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::{OptionalExtension, params};

use super::rekordbox_db::{
    Counter, check_schema, content_ids, lookup_or_create, open, path_key, timestamp,
};
use super::rekordbox_playlists::{apply_path_edits, ids_by_path};
use super::{PathEdit, PlaylistChange, Skipped, SyncSummary, playlist_push, split_path};
use crate::backup::{self, BackupProof, Target};
use crate::model::{ParsedLibrary, PlaylistNode, Track};
use crate::{Error, Result};

/// Rekordbox's file type code for an extension.
fn file_type(location: &str) -> Option<i64> {
    let ext = location.rsplit_once('.')?.1.to_lowercase();
    Some(match ext.as_str() {
        "mp3" => 1,
        "m4a" | "aac" => 4,
        "flac" => 5,
        "wav" => 11,
        "aif" | "aiff" => 12,
        _ => return None,
    })
}

/// Rekordbox keeps `/` in paths on both systems.
fn rb_path(location: &str) -> String {
    location.replace('\\', "/")
}

/// Every playlist path of `own` with the locations in it, tree order.
fn own_playlists(own: &ParsedLibrary) -> Vec<(String, bool, Vec<String>)> {
    fn walk(
        own: &ParsedLibrary,
        nodes: &[PlaylistNode],
        prefix: &str,
        out: &mut Vec<(String, bool, Vec<String>)>,
    ) {
        for node in nodes {
            match node {
                PlaylistNode::Folder { name, children } => {
                    let path = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix} / {name}")
                    };
                    out.push((path.clone(), true, Vec::new()));
                    walk(own, children, &path, out);
                }
                PlaylistNode::Playlist { name, tracks } => {
                    let path = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix} / {name}")
                    };
                    let locations = tracks
                        .iter()
                        .filter_map(|&i| own.tracks.get(i).map(|(_, t)| t.location.clone()))
                        .collect();
                    out.push((path, false, locations));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(own, &own.playlists, "", &mut out);
    out
}

/// Each Rekordbox playlist's songs (by path key), by playlist path.
fn members(db_path: &Path) -> Result<HashMap<String, HashSet<String>>> {
    let ids = ids_by_path(db_path)?;
    let by_id: HashMap<&str, &str> = ids.iter().map(|(p, i)| (i.as_str(), p.as_str())).collect();
    let conn = open(db_path, false)?;
    let mut stmt = conn.prepare(
        "SELECT e.PlaylistID, c.FolderPath FROM djmdSongPlaylist e \
         JOIN djmdContent c ON c.ID = e.ContentID WHERE c.rb_local_deleted = 0",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out: HashMap<String, HashSet<String>> = HashMap::new();
    for row in rows {
        let (playlist, location) = row?;
        if let Some(path) = by_id.get(playlist.as_str()) {
            out.entry((*path).to_string())
                .or_default()
                .insert(path_key(&location));
        }
    }
    Ok(out)
}

/// The songs to add, the edits for the playlists, and the summary.
fn work<'a>(
    db_path: &Path,
    own: &'a ParsedLibrary,
    mirror: bool,
) -> Result<(Vec<&'a Track>, Vec<PathEdit>, SyncSummary)> {
    let have = content_ids(&open(db_path, false)?)?;
    let mut summary = SyncSummary::default();
    let mut to_add: Vec<&Track> = Vec::new();
    let mut usable: HashSet<String> = HashSet::new(); // path keys Rekordbox will have
    let mut seen: HashSet<String> = HashSet::new();
    for (_, t) in &own.tracks {
        let key = path_key(&t.location);
        if !seen.insert(key.clone()) {
            continue;
        }
        if have.contains_key(&key) {
            usable.insert(key);
        } else if file_type(&t.location).is_none() {
            summary.skipped.push(Skipped {
                title: t.location.clone(),
                reason: "a format Rekordbox doesn't take".into(),
            });
        } else if !Path::new(&t.location).is_file() {
            summary.skipped.push(Skipped {
                title: t.location.clone(),
                reason: "file not found".into(),
            });
        } else {
            summary.tracks_added.push(t.location.clone());
            usable.insert(key);
            to_add.push(t);
        }
    }

    let existing = ids_by_path(db_path)?;
    let in_playlist = members(db_path)?;
    let mut edits = Vec::new();
    let wanted = own_playlists(own);
    // Mirror: playlists and folders OpenCrate doesn't have go (the outermost
    // one of each branch; its insides go with it).
    if mirror {
        let ours: HashSet<&str> = wanted.iter().map(|(p, _, _)| p.as_str()).collect();
        let mut extra: Vec<&String> = existing
            .keys()
            .filter(|p| !ours.contains(p.as_str()))
            .collect();
        extra.sort();
        let mut gone: Vec<String> = Vec::new();
        for p in extra {
            if !gone.iter().any(|g| p.starts_with(&format!("{g} / "))) {
                gone.push(p.clone());
            }
        }
        for p in gone {
            summary.playlists_removed.push(p.clone());
            edits.push(PathEdit::Delete { path: p });
        }
    }
    let mut previous: HashMap<String, String> = HashMap::new(); // parent -> last sibling path
    for (path, folder, locations) in wanted {
        let parent = split_path(&path).0.to_string();
        let after = previous.insert(parent, path.clone());
        edits.push(PathEdit::Create {
            path: path.clone(),
            folder,
            after,
        });
        if !folder {
            let have_here = in_playlist.get(&path);
            let ours: HashSet<String> = locations.iter().map(|l| path_key(l)).collect();
            let new: Vec<String> = locations
                .into_iter()
                .filter(|l| usable.contains(&path_key(l)))
                .filter(|l| have_here.is_none_or(|h| !h.contains(&path_key(l))))
                .collect();
            // Mirror: songs OpenCrate's playlist doesn't have leave it.
            let mut stale: Vec<String> = match (mirror, have_here) {
                (true, Some(h)) => h.iter().filter(|k| !ours.contains(*k)).cloned().collect(),
                _ => Vec::new(),
            };
            stale.sort();
            if !new.is_empty() || !stale.is_empty() {
                summary.playlists_changed.push(PlaylistChange {
                    path: path.clone(),
                    added: new.len(),
                    removed: stale.len(),
                });
            }
            if !stale.is_empty() {
                edits.push(PathEdit::RemoveTracks {
                    path: path.clone(),
                    locations: stale,
                });
            }
            if !new.is_empty() {
                edits.push(PathEdit::AddTracks {
                    path,
                    locations: new,
                });
            }
        }
    }
    let known: HashSet<String> = existing.keys().cloned().collect();
    let fitted = playlist_push::fit_with(&edits, &known, mirror);
    summary.playlists_created = fitted
        .edits
        .iter()
        .filter_map(|e| match e {
            PathEdit::Create { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    Ok((to_add, fitted.edits, summary))
}

/// What syncing `own` into this Rekordbox library would do. Read-only.
///
/// With `mirror` (Rewrite) Rekordbox's playlists are made to match
/// OpenCrate's: playlists, folders and playlist entries OpenCrate lacks are
/// removed. Songs in Rekordbox's library are never removed.
pub fn plan(db_path: &Path, own: &ParsedLibrary, mirror: bool) -> Result<SyncSummary> {
    Ok(work(db_path, own, mirror)?.2)
}

/// Add the songs and playlists. `expected` is the preview the user saw:
/// if Rekordbox or OpenCrate changed since, nothing is written.
pub fn apply(
    db_path: &Path,
    own: &ParsedLibrary,
    mirror: bool,
    expected: &SyncSummary,
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<SyncSummary> {
    proof.covers(&Target::RekordboxDb {
        db_path: db_path.to_path_buf(),
    })?;
    if crate::parsers::rekordbox_db::is_rekordbox_running() {
        return Err(Error::AppRunning("Rekordbox".into()));
    }
    let (to_add, edits, summary) = work(db_path, own, mirror)?;
    if &summary != expected {
        return Err(Error::Unsupported(
            "Rekordbox or OpenCrate changed since the preview; preview again".into(),
        ));
    }
    if !to_add.is_empty() {
        add_tracks(db_path, &to_add, proof, backups_root)?;
    }
    if !edits.is_empty() {
        apply_path_edits(db_path, &edits, proof, backups_root)?;
    }
    log::info!(
        "Rekordbox: {} song(s) added, {} playlist(s) created, {} playlist entries from OpenCrate",
        summary.tracks_added.len(),
        summary.playlists_created.len(),
        summary
            .playlists_changed
            .iter()
            .map(|p| p.added)
            .sum::<usize>()
    );
    Ok(summary)
}

/// A random 28-bit ID (what Rekordbox uses for songs and file IDs) not yet
/// in `column` of djmdContent.
fn new_content_id(tx: &rusqlite::Transaction<'_>, column: &str) -> Result<String> {
    loop {
        let b = *uuid::Uuid::new_v4().as_bytes();
        let n = (u32::from_be_bytes([b[0], b[1], b[2], b[3]]) >> 4).max(100);
        let id = n.to_string();
        // `column` is a fixed name from this module.
        let taken: bool = tx.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM djmdContent WHERE {column} = ?1)"),
            [&id],
            |r| r.get(0),
        )?;
        if !taken {
            return Ok(id);
        }
    }
}

fn add_tracks(
    db_path: &Path,
    tracks: &[&Track],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<()> {
    let restore = |why: String| -> Error {
        let restored = backup::list(backups_root).ok().and_then(|list| {
            let info = list.into_iter().find(|b| b.dir == proof.dir())?;
            backup::restore(&info, backups_root).ok()
        });
        Error::BackupVerification(match restored {
            Some(_) => format!("{why}; Rekordbox's database was restored from the backup"),
            None => format!("{why}; restoring the backup FAILED - restore it from Backups"),
        })
    };
    let mut conn = open(db_path, true)?;
    check_schema(&conn)?;
    let now = timestamp();
    let today = &now[..10];
    let mut added: Vec<String> = Vec::new();
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut counter = Counter(tx.query_row(
            "SELECT COALESCE(int_1, 0) FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
            [],
            |r| r.get(0),
        )?);
        let master_db_id: String =
            tx.query_row("SELECT MasterDBID FROM djmdDevice LIMIT 1", [], |r| {
                r.get(0)
            })?;
        // "No clue what content link should be" (rbox): the last one used.
        let content_link: Option<i64> = tx
            .query_row(
                "SELECT ContentLink FROM djmdContent ORDER BY rb_local_usn DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        for t in tracks {
            let path = rb_path(&t.location);
            let Some(kind) = file_type(&t.location) else {
                continue;
            };
            let size = std::fs::metadata(&t.location)
                .map(|m| m.len() as i64)
                .unwrap_or(0);
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            let reference =
                |table: &str, value: &str, counter: &mut Counter| -> Result<Option<String>> {
                    if value.trim().is_empty() {
                        Ok(None)
                    } else {
                        Ok(Some(lookup_or_create(
                            &tx,
                            table,
                            value.trim(),
                            counter,
                            &now,
                        )?))
                    }
                };
            let artist = reference("djmdArtist", &t.artist, &mut counter)?;
            let album = reference("djmdAlbum", &t.album, &mut counter)?;
            let genre = reference("djmdGenre", &t.genre, &mut counter)?;
            let label = reference("djmdLabel", &t.label, &mut counter)?;
            let remixer = reference("djmdArtist", &t.remixer, &mut counter)?;
            // Keys are Rekordbox's own fixed list: only an existing one is used.
            let key: Option<String> = match &t.musical_key {
                Some(k) if !k.is_empty() => tx
                    .query_row(
                        "SELECT ID FROM djmdKey WHERE ScaleName = ?1 AND rb_local_deleted = 0 LIMIT 1",
                        [k],
                        |r| r.get(0),
                    )
                    .optional()?,
                _ => None,
            };
            let id = new_content_id(&tx, "ID")?;
            let file_id = new_content_id(&tx, "rb_file_id")?;
            let usn = counter.next();
            let title = if t.title.is_empty() {
                name.rsplit_once('.')
                    .map_or(name.clone(), |(stem, _)| stem.to_string())
            } else {
                t.title.clone()
            };
            let stock = t
                .date_added
                .clone()
                .filter(|d| d.len() >= 10)
                .map_or(today.to_string(), |d| d[..10].to_string());
            tx.execute(
                "INSERT INTO djmdContent (ID, FolderPath, FileNameL, FileNameS, Title, ArtistID, AlbumID, \
                 GenreID, BPM, Length, TrackNo, BitRate, BitDepth, Commnt, FileType, Rating, ReleaseYear, \
                 RemixerID, LabelID, KeyID, StockDate, MasterDBID, MasterSongID, FileSize, DiscNo, \
                 SampleRate, Analysed, ContentLink, HotCueAutoLoad, DeliveryControl, SamplerTrackInfo, \
                 SamplerPlayOffset, SamplerGain, LyricStatus, ServiceID, rb_file_id, UUID, rb_data_status, \
                 rb_local_data_status, rb_local_deleted, rb_local_synced, usn, rb_local_usn, created_at, \
                 updated_at) \
                 VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, 0, ?11, ?12, ?13, ?14, ?15, ?16, \
                 ?17, ?18, ?19, ?1, ?20, 0, ?21, 0, ?22, 'on', 'on', 0, 0, 0.0, 0, 0, ?23, ?24, 0, 0, 0, 0, \
                 NULL, ?25, ?26, ?26)",
                params![
                    id,
                    path,
                    name,
                    title,
                    artist,
                    album,
                    genre,
                    // Rekordbox keeps the BPM times 100.
                    t.bpm.map_or(0, |b| (b * 100.0).round() as i64),
                    t.duration_ms.map_or(0, |ms| (ms / 1000.0).round() as i64),
                    t.bitrate_kbps.map_or(0, i64::from),
                    t.comment,
                    kind,
                    t.rating.map_or(0, |r| i64::from(r.min(5))),
                    t.year.unwrap_or(0),
                    remixer,
                    label,
                    key,
                    stock,
                    master_db_id,
                    size,
                    t.sample_rate_hz.map_or(0, i64::from),
                    content_link,
                    file_id,
                    uuid::Uuid::new_v4().to_string(),
                    usn,
                    now,
                ],
            )?;
            added.push(id);
        }
        tx.execute(
            "UPDATE agentRegistry SET int_1 = ?1 WHERE registry_id = 'localUpdateCount'",
            [counter.0],
        )?;
        tx.commit()?;
    }
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        return Err(restore(format!(
            "integrity check failed after writing ({check})"
        )));
    }
    for (id, t) in added.iter().zip(tracks) {
        let stored: Option<String> = conn
            .query_row(
                "SELECT FolderPath FROM djmdContent WHERE ID = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        if stored.as_deref() != Some(rb_path(&t.location).as_str()) {
            drop(conn);
            return Err(restore(format!(
                "a new song didn't read back as written ({})",
                t.location
            )));
        }
    }
    Ok(())
}
