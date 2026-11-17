//! Writing playlists and folders into Rekordbox's `master.db`, the way
//! Rekordbox 7 does (observed 2026-10-20, fixture
//! `test-libraries/rekordbox-playlist-edit`, see ROADMAP):
//!
//! - `djmdPlaylist`: random 32-bit ID, UUID v4, `Attribute` 0 = playlist,
//!   1 = folder, `ParentID` "root" or the parent's ID, `Seq` 1-based per
//!   parent. Siblings that move get a new `rb_local_usn` and `updated_at`.
//! - `djmdSongPlaylist`: ID and UUID are UUID strings, `TrackNo` 1-based;
//!   existing rows are kept and renumbered.
//! - Deleted playlists and removed entries are deleted outright.
//! - `masterPlaylists6.xml` next to `master.db` lists every playlist
//!   (`Id` = the ID in hex) with the time its contents last changed;
//!   deleted playlists stay listed with the deletion time.
//!
//! Same safety as the other Rekordbox writers: backup proof, Rekordbox
//! closed, one transaction, change counter, integrity check and read-back
//! with the backup restored on any problem.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::rekordbox_db::{Counter, check_schema, content_ids, open, path_key, timestamp};
use crate::backup::{self, BackupProof, Target};
use crate::{Error, Result};

/// A playlist or folder: one that exists (its ID) or one created earlier
/// in the same batch (the `key` given to `Create`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaylistRef {
    Id(String),
    New(String),
}

/// One change, applied in order.
#[derive(Debug, Clone, PartialEq)]
pub enum PlaylistEdit {
    /// A playlist (or folder) in `parent` (None = top level), at
    /// `position` (1 = first; None = first, as Rekordbox does with
    /// nothing selected).
    Create {
        key: String,
        parent: Option<PlaylistRef>,
        name: String,
        folder: bool,
        position: Option<usize>,
        /// Right below this sibling (overrides `position`), placed when
        /// the edit is applied.
        after: Option<PlaylistRef>,
    },
    Rename {
        playlist: PlaylistRef,
        name: String,
    },
    /// A playlist, or a folder with everything in it.
    Delete {
        playlist: PlaylistRef,
    },
    /// Move a playlist or folder into `parent` (None = top level), right
    /// below `after` (else first).
    Move {
        playlist: PlaylistRef,
        parent: Option<PlaylistRef>,
        after: Option<PlaylistRef>,
    },
    /// A playlist's tracks, by file location, in order.
    SetTracks {
        playlist: PlaylistRef,
        locations: Vec<String>,
    },
}

/// What applying edits did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlaylistResult {
    /// `Create` key → the new playlist's ID.
    pub created: HashMap<String, String>,
    /// Locations not in Rekordbox's collection (left out of playlists).
    pub not_in_collection: Vec<String>,
}

/// The playlist columns these writes need.
fn playlist_schema(conn: &Connection) -> Result<()> {
    let need: &[(&str, &[&str])] = &[
        (
            "djmdPlaylist",
            &[
                "ID",
                "Seq",
                "Name",
                "Attribute",
                "ParentID",
                "UUID",
                "rb_local_usn",
                "created_at",
                "updated_at",
            ],
        ),
        (
            "djmdSongPlaylist",
            &[
                "ID",
                "PlaylistID",
                "ContentID",
                "TrackNo",
                "UUID",
                "rb_local_usn",
                "created_at",
                "updated_at",
            ],
        ),
    ];
    for (table, cols) in need {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let have: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<_, _>>()?;
        if let Some(c) = cols.iter().find(|c| !have.iter().any(|h| h == *c)) {
            return Err(Error::Unsupported(format!(
                "this Rekordbox version's {table} has no {c} column; OpenCrate doesn't write its playlists yet"
            )));
        }
    }
    Ok(())
}

/// A new playlist ID: random, 32-bit, not in use.
fn new_id(tx: &Transaction) -> Result<String> {
    loop {
        let id = (uuid::Uuid::new_v4().as_u128() as u32).max(1).to_string();
        let taken: Option<String> = tx
            .query_row("SELECT ID FROM djmdPlaylist WHERE ID = ?1", [&id], |r| {
                r.get(0)
            })
            .optional()?;
        if taken.is_none() {
            return Ok(id);
        }
    }
}

/// Renumber `parent`'s children 1..n in their current order (with `skip`
/// left out), giving rows whose Seq changes a new usn.
/// Where an entry goes among its siblings.
enum Place {
    /// 1-based position.
    At(usize),
    /// Right below this sibling (counted without the entry itself).
    After(String),
}

fn resequence(
    tx: &Transaction,
    parent: &str,
    insert_at: Option<(Place, &str)>,
    counter: &mut Counter,
    now: &str,
) -> Result<()> {
    let mut ids: Vec<(String, i64)> = {
        let mut stmt = tx.prepare(
            "SELECT ID, Seq FROM djmdPlaylist WHERE ParentID = ?1 AND rb_local_deleted = 0 ORDER BY Seq, ID",
        )?;
        stmt.query_map([parent], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<_, _>>()?
    };
    if let Some((place, id)) = insert_at {
        ids.retain(|(i, _)| i != id);
        let at = match place {
            Place::At(pos) => pos.saturating_sub(1),
            Place::After(a) => ids.iter().position(|(i, _)| *i == a).map_or(0, |i| i + 1),
        }
        .min(ids.len());
        ids.insert(at, (id.to_string(), -1));
    }
    for (n, (id, seq)) in ids.iter().enumerate() {
        let want = n as i64 + 1;
        if *seq != want && *seq != -1 {
            tx.execute(
                "UPDATE djmdPlaylist SET Seq = ?1, rb_local_usn = ?2, updated_at = ?3 WHERE ID = ?4",
                params![want, counter.next(), now, id],
            )?;
        } else if *seq == -1 {
            tx.execute(
                "UPDATE djmdPlaylist SET Seq = ?1 WHERE ID = ?2",
                params![want, id],
            )?;
        }
    }
    Ok(())
}

/// Changes to `masterPlaylists6.xml`: ID → (parent ID or None, folder,
/// changed at ms). Deleted ones keep their entry (Rekordbox's tombstone).
#[derive(Default)]
struct XmlChanges {
    /// (ID, parent ID, folder, new): new ones are added if missing.
    touched: Vec<(String, Option<String>, bool, bool)>,
}

fn hex(id: &str) -> String {
    id.parse::<u64>()
        .map(|n| format!("{n:X}"))
        .unwrap_or_else(|_| id.to_string())
}

/// Update `masterPlaylists6.xml` (if present) for the playlists touched:
/// new ones are appended, changed ones get the new time. Written
/// atomically; untouched lines stay byte for byte.
fn update_xml(db_path: &Path, changes: &XmlChanges, now_ms: i64) -> Result<()> {
    let path = db_path.with_file_name("masterPlaylists6.xml");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for (id, parent, folder, new) in &changes.touched {
        let h = hex(id);
        let marker = format!("<NODE Id=\"{h}\" ");
        // "root" (a move to the top level) is ParentId 0.
        let parent_hex = match parent.as_deref() {
            None | Some("root") => "0".to_string(),
            Some(p) => hex(p),
        };
        if let Some(line) = lines.iter_mut().find(|l| l.contains(&marker)) {
            // Keep everything but the timestamp (and, for a move, the parent).
            let set = |line: &mut String, attr: &str, value: &str| {
                let key = format!("{attr}=\"");
                if let Some(start) = line.find(&key) {
                    let rest = &line[start + key.len()..];
                    if let Some(end) = rest.find('"') {
                        *line = format!("{}{key}{value}\"{}", &line[..start], &rest[end + 1..]);
                    }
                }
            };
            set(line, "Timestamp", &now_ms.to_string());
            if parent.is_some() {
                set(line, "ParentId", &parent_hex);
            }
        } else if *new && let Some(close) = lines.iter().position(|l| l.trim() == "</PLAYLISTS>") {
            lines.insert(
                close,
                format!(
                    "    <NODE Id=\"{h}\" ParentId=\"{parent_hex}\" Attribute=\"{}\" Timestamp=\"{now_ms}\" Lib_Type=\"0\" CheckType=\"0\"/>",
                    u8::from(*folder)
                ),
            );
        }
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') {
        out.push('\n');
    }
    let tmp = path.with_extension("xml.krate-tmp");
    std::fs::write(&tmp, out.as_bytes())?;
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Rekordbox's playlists and folders by path ("Folder / Name") → ID.
pub fn ids_by_path(db_path: &Path) -> Result<HashMap<String, String>> {
    let conn = open(db_path, false)?;
    let mut stmt =
        conn.prepare("SELECT ID, Name, ParentID FROM djmdPlaylist WHERE rb_local_deleted = 0")?;
    let rows: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let by_id: HashMap<&str, (&str, &str)> = rows
        .iter()
        .map(|(i, n, p)| (i.as_str(), (n.as_str(), p.as_str())))
        .collect();
    let mut out = HashMap::new();
    for (id, _, _) in &rows {
        let mut names = Vec::new();
        let mut cur = id.as_str();
        // Walk up to the top (with a limit, in case of a damaged tree).
        while let Some((name, parent)) = by_id.get(cur) {
            names.push(*name);
            if *parent == "root" || names.len() > 64 {
                break;
            }
            cur = parent;
        }
        names.reverse();
        out.insert(names.join(" / "), id.clone());
    }
    Ok(out)
}

/// Rekordbox's playlists and folders as a snapshot (by path, with each
/// playlist's songs in order), read straight from `master.db`, without
/// reading the analysis files: what is needed to see what changed there.
pub fn snapshot(db_path: &Path) -> Result<crate::sync::playlists::Snapshot> {
    use crate::sync::playlists::{Entry, Snapshot};
    let ids = ids_by_path(db_path)?;
    let conn = open(db_path, false)?;
    let mut folders: HashMap<String, bool> = HashMap::new();
    {
        let mut stmt =
            conn.prepare("SELECT ID, Attribute FROM djmdPlaylist WHERE rb_local_deleted = 0")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (id, attribute) = row?;
            folders.insert(id, attribute == 1);
        }
    }
    let path_of: HashMap<&str, &str> = ids.iter().map(|(p, i)| (i.as_str(), p.as_str())).collect();
    let mut out = Snapshot::new();
    for (path, id) in &ids {
        out.insert(
            path.clone(),
            Entry {
                folder: folders.get(id).copied().unwrap_or(false),
                tracks: Vec::new(),
            },
        );
    }
    let mut stmt = conn.prepare(
        "SELECT e.PlaylistID, c.FolderPath FROM djmdSongPlaylist e \
         JOIN djmdContent c ON c.ID = e.ContentID \
         WHERE c.rb_local_deleted = 0 AND e.rb_local_deleted = 0 ORDER BY e.PlaylistID, e.TrackNo",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (playlist, location) = row?;
        if let Some(entry) = path_of.get(playlist.as_str()).and_then(|p| out.get_mut(*p)) {
            entry.tracks.push(location);
        }
    }
    Ok(out)
}

/// Apply playlist edits made in OpenCrate (by path) to `master.db`: turned
/// into [`PlaylistEdit`]s and applied with [`apply_playlist_edits`].
pub fn apply_path_edits(
    db_path: &Path,
    edits: &[crate::convert::PathEdit],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<PlaylistResult> {
    use crate::convert::{PathEdit as P, split_path};
    let ids = ids_by_path(db_path)?;
    let conn = open(db_path, false)?;
    let current = |id: &str| -> Result<Vec<String>> {
        let mut stmt = conn.prepare(
            "SELECT c.FolderPath FROM djmdSongPlaylist e JOIN djmdContent c ON c.ID = e.ContentID
             WHERE e.PlaylistID = ?1 ORDER BY e.TrackNo",
        )?;
        Ok(stmt
            .query_map([id], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<_, _>>()?)
    };
    let mut created: Vec<String> = Vec::new();
    // Each playlist's tracks as this batch changes them, by path.
    let mut lists: HashMap<String, Vec<String>> = HashMap::new();
    let reference = |path: &str, created: &[String]| -> Result<PlaylistRef> {
        if created.iter().any(|c| c == path) {
            Ok(PlaylistRef::New(path.to_string()))
        } else {
            ids.get(path)
                .map(|id| PlaylistRef::Id(id.clone()))
                .ok_or_else(|| Error::Unsupported(format!("Rekordbox has no playlist \"{path}\"")))
        }
    };
    let mut out = Vec::new();
    for e in edits {
        match e {
            P::Create {
                path,
                folder,
                after,
            } => {
                // Right below `after` (a sibling), else first.
                let after = match after {
                    Some(a) => Some(reference(a, &created)?),
                    None => None,
                };
                let (parent, name) = split_path(path);
                let parent = if parent.is_empty() {
                    None
                } else {
                    Some(reference(parent, &created)?)
                };
                out.push(PlaylistEdit::Create {
                    key: path.clone(),
                    parent,
                    name: name.to_string(),
                    folder: *folder,
                    position: None,
                    after,
                });
                created.push(path.clone());
            }
            P::Rename { path, name } => out.push(PlaylistEdit::Rename {
                playlist: reference(path, &created)?,
                name: name.clone(),
            }),
            P::Delete { path } => out.push(PlaylistEdit::Delete {
                playlist: reference(path, &created)?,
            }),
            P::Move {
                path,
                parent,
                after,
            } => out.push(PlaylistEdit::Move {
                playlist: reference(path, &created)?,
                parent: if parent.is_empty() {
                    None
                } else {
                    Some(reference(parent, &created)?)
                },
                after: match after {
                    Some(a) => Some(reference(a, &created)?),
                    None => None,
                },
            }),
            P::MoveTracks {
                path,
                locations,
                before,
            } => {
                let r = reference(path, &created)?;
                // The playlist as earlier edits in this batch left it.
                let mut tracks = match lists.remove(path) {
                    Some(t) => t,
                    None => match &r {
                        PlaylistRef::Id(id) => current(id)?,
                        PlaylistRef::New(_) => Vec::new(),
                    },
                };
                crate::convert::move_before(&mut tracks, locations, before.as_ref(), |l| {
                    path_key(l)
                });
                lists.insert(path.clone(), tracks.clone());
                out.push(PlaylistEdit::SetTracks {
                    playlist: r,
                    locations: tracks,
                });
            }
            P::AddTracks { path, locations } | P::RemoveTracks { path, locations } => {
                let r = reference(path, &created)?;
                // The playlist as earlier edits in this batch left it.
                let mut tracks = match lists.remove(path) {
                    Some(t) => t,
                    None => match &r {
                        PlaylistRef::Id(id) => current(id)?,
                        PlaylistRef::New(_) => Vec::new(),
                    },
                };
                let keys: std::collections::HashSet<String> =
                    locations.iter().map(|l| path_key(l)).collect();
                if matches!(e, P::AddTracks { .. }) {
                    let have: std::collections::HashSet<String> =
                        tracks.iter().map(|l| path_key(l)).collect();
                    tracks.extend(
                        locations
                            .iter()
                            .filter(|l| !have.contains(&path_key(l)))
                            .cloned(),
                    );
                } else {
                    tracks.retain(|l| !keys.contains(&path_key(l)));
                }
                lists.insert(path.clone(), tracks.clone());
                out.push(PlaylistEdit::SetTracks {
                    playlist: r,
                    locations: tracks,
                });
            }
        }
    }
    drop(conn);
    apply_playlist_edits(db_path, &out, proof, backups_root)
}

/// Apply `edits` to Rekordbox's `master.db` (covered by `proof`).
pub fn apply_playlist_edits(
    db_path: &Path,
    edits: &[PlaylistEdit],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<PlaylistResult> {
    proof.covers(&Target::RekordboxDb {
        db_path: db_path.to_path_buf(),
    })?;
    if crate::parsers::rekordbox_db::is_rekordbox_running() {
        return Err(Error::AppRunning("Rekordbox".into()));
    }
    let mut conn = open(db_path, true)?;
    check_schema(&conn)?;
    playlist_schema(&conn)?;
    let contents = content_ids(&conn)?;
    let now = timestamp();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let mut result = PlaylistResult::default();
    let mut xml = XmlChanges::default();
    // What to check afterwards: playlist → (name, parent, entries).
    let mut expect: HashMap<String, (Option<String>, Option<Vec<String>>)> = HashMap::new();
    let mut deleted: Vec<String> = Vec::new();
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut counter = Counter(tx.query_row(
            "SELECT COALESCE(int_1, 0) FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
            [],
            |r| r.get(0),
        )?);
        let resolve = |r: &PlaylistRef, created: &HashMap<String, String>| -> Result<String> {
            match r {
                PlaylistRef::Id(id) => Ok(id.clone()),
                PlaylistRef::New(k) => created.get(k).cloned().ok_or_else(|| {
                    Error::Unsupported(format!("playlist {k} isn't created before use"))
                }),
            }
        };
        let parent_of = |tx: &Transaction, id: &str| -> Result<String> {
            tx.query_row(
                "SELECT ParentID FROM djmdPlaylist WHERE ID = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::Unsupported(format!("Rekordbox has no playlist {id}")))
        };
        for edit in edits {
            match edit {
                PlaylistEdit::Create {
                    key,
                    parent,
                    name,
                    folder,
                    position,
                    after,
                } => {
                    let parent_id = match parent {
                        Some(p) => resolve(p, &result.created)?,
                        None => "root".to_string(),
                    };
                    if parent_id != "root" {
                        let is_folder: i64 = tx
                            .query_row(
                                "SELECT Attribute FROM djmdPlaylist WHERE ID = ?1",
                                [&parent_id],
                                |r| r.get(0),
                            )
                            .optional()?
                            .ok_or_else(|| {
                                Error::Unsupported(format!("Rekordbox has no folder {parent_id}"))
                            })?;
                        if is_folder != 1 {
                            return Err(Error::Unsupported(
                                "playlists can only go into folders".into(),
                            ));
                        }
                    }
                    let id = new_id(&tx)?;
                    let uuid = uuid::Uuid::new_v4().to_string();
                    tx.execute(
                        "INSERT INTO djmdPlaylist (ID, Seq, Name, ImagePath, Attribute, ParentID, SmartList, UUID,
                            rb_data_status, rb_local_data_status, rb_local_deleted, rb_local_synced, usn,
                            rb_local_usn, created_at, updated_at)
                         VALUES (?1, 0, ?2, NULL, ?3, ?4, NULL, ?5, 0, 0, 0, 0, NULL, ?6, ?7, ?7)",
                        params![id, name, i64::from(*folder), parent_id, uuid, counter.next(), now],
                    )?;
                    // Right below `after`, else at `position` (first by default).
                    let place = match after {
                        Some(a) => Place::After(resolve(a, &result.created)?),
                        None => Place::At(position.unwrap_or(1)),
                    };
                    resequence(&tx, &parent_id, Some((place, &id)), &mut counter, &now)?;
                    let parent_opt = (parent_id != "root").then(|| parent_id.clone());
                    xml.touched
                        .push((id.clone(), parent_opt.clone(), *folder, true));
                    if let Some(p) = &parent_opt {
                        xml.touched.push((p.clone(), None, true, false));
                    }
                    expect.insert(id.clone(), (Some(name.clone()), None));
                    result.created.insert(key.clone(), id);
                }
                PlaylistEdit::Rename { playlist, name } => {
                    let id = resolve(playlist, &result.created)?;
                    let n = tx.execute(
                        "UPDATE djmdPlaylist SET Name = ?1, rb_local_usn = ?2, updated_at = ?3 WHERE ID = ?4",
                        params![name, counter.next(), now, id],
                    )?;
                    if n != 1 {
                        return Err(Error::Unsupported(format!(
                            "Rekordbox has no playlist {id}"
                        )));
                    }
                    xml.touched.push((id.clone(), None, false, false));
                    expect.entry(id).or_default().0 = Some(name.clone());
                }
                PlaylistEdit::Delete { playlist } => {
                    let id = resolve(playlist, &result.created)?;
                    let parent = parent_of(&tx, &id)?;
                    // The playlist and everything under it.
                    let mut gone = vec![id.clone()];
                    let mut i = 0;
                    while i < gone.len() {
                        let mut stmt =
                            tx.prepare("SELECT ID FROM djmdPlaylist WHERE ParentID = ?1")?;
                        let kids: Vec<String> = stmt
                            .query_map([&gone[i]], |r| r.get(0))?
                            .collect::<std::result::Result<_, _>>()?;
                        gone.extend(kids);
                        i += 1;
                    }
                    for g in &gone {
                        tx.execute("DELETE FROM djmdSongPlaylist WHERE PlaylistID = ?1", [g])?;
                        tx.execute("DELETE FROM djmdPlaylist WHERE ID = ?1", [g])?;
                        xml.touched.push((g.clone(), None, false, false));
                        expect.remove(g);
                    }
                    resequence(&tx, &parent, None, &mut counter, &now)?;
                    deleted.extend(gone);
                }
                PlaylistEdit::Move {
                    playlist,
                    parent,
                    after,
                } => {
                    let id = resolve(playlist, &result.created)?;
                    let old_parent = parent_of(&tx, &id)?;
                    let new_parent = match parent {
                        Some(p) => resolve(p, &result.created)?,
                        None => "root".to_string(),
                    };
                    // Not into itself or one of its own folders.
                    let mut up = new_parent.clone();
                    while up != "root" {
                        if up == id {
                            return Err(Error::Unsupported(
                                "a folder can't go inside itself".into(),
                            ));
                        }
                        up = parent_of(&tx, &up)?;
                    }
                    if new_parent != "root" {
                        let attr: i64 = tx.query_row(
                            "SELECT Attribute FROM djmdPlaylist WHERE ID = ?1",
                            [&new_parent],
                            |r| r.get(0),
                        )?;
                        if attr != 1 {
                            return Err(Error::Unsupported(
                                "playlists can only go into folders".into(),
                            ));
                        }
                    }
                    tx.execute(
                        "UPDATE djmdPlaylist SET ParentID = ?1, rb_local_usn = ?2, updated_at = ?3 WHERE ID = ?4",
                        params![new_parent, counter.next(), now, id],
                    )?;
                    let place = match after {
                        Some(a) => Place::After(resolve(a, &result.created)?),
                        None => Place::At(1),
                    };
                    resequence(&tx, &new_parent, Some((place, &id)), &mut counter, &now)?;
                    if old_parent != new_parent {
                        resequence(&tx, &old_parent, None, &mut counter, &now)?;
                    }
                    xml.touched
                        .push((id.clone(), Some(new_parent.clone()), false, false));
                }
                PlaylistEdit::SetTracks {
                    playlist,
                    locations,
                } => {
                    let id = resolve(playlist, &result.created)?;
                    let folder: i64 = tx
                        .query_row(
                            "SELECT Attribute FROM djmdPlaylist WHERE ID = ?1",
                            [&id],
                            |r| r.get(0),
                        )
                        .optional()?
                        .ok_or_else(|| {
                            Error::Unsupported(format!("Rekordbox has no playlist {id}"))
                        })?;
                    if folder != 0 {
                        return Err(Error::Unsupported("a folder can't hold tracks".into()));
                    }
                    let mut wanted = Vec::new();
                    for l in locations {
                        match contents.get(&path_key(l)) {
                            Some(c) => wanted.push(c.clone()),
                            None => result.not_in_collection.push(l.clone()),
                        }
                    }
                    // Existing rows, reused by content in order.
                    let mut existing: Vec<(String, String, i64)> = {
                        let mut stmt = tx.prepare(
                            "SELECT ID, ContentID, TrackNo FROM djmdSongPlaylist WHERE PlaylistID = ?1 ORDER BY TrackNo",
                        )?;
                        stmt.query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                            .collect::<std::result::Result<_, _>>()?
                    };
                    let mut changed = false;
                    for (n, content) in wanted.iter().enumerate() {
                        let no = n as i64 + 1;
                        if let Some(at) = existing.iter().position(|(_, c, _)| c == content) {
                            let (row, _, old_no) = existing.remove(at);
                            if old_no != no {
                                tx.execute(
                                    "UPDATE djmdSongPlaylist SET TrackNo = ?1, rb_local_usn = ?2, updated_at = ?3 WHERE ID = ?4",
                                    params![no, counter.next(), now, row],
                                )?;
                                changed = true;
                            }
                        } else {
                            tx.execute(
                                "INSERT INTO djmdSongPlaylist (ID, PlaylistID, ContentID, TrackNo, UUID,
                                    rb_data_status, rb_local_data_status, rb_local_deleted, rb_local_synced, usn,
                                    rb_local_usn, created_at, updated_at)
                                 VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, 0, 0, NULL, ?6, ?7, ?7)",
                                params![
                                    uuid::Uuid::new_v4().to_string(),
                                    id,
                                    content,
                                    no,
                                    uuid::Uuid::new_v4().to_string(),
                                    counter.next(),
                                    now
                                ],
                            )?;
                            changed = true;
                        }
                    }
                    for (row, _, _) in existing {
                        tx.execute("DELETE FROM djmdSongPlaylist WHERE ID = ?1", [row])?;
                        changed = true;
                    }
                    if changed {
                        xml.touched.push((id.clone(), None, false, false));
                    }
                    expect.entry(id).or_default().1 = Some(wanted);
                }
            }
        }
        tx.execute(
            "UPDATE agentRegistry SET int_1 = ?1 WHERE registry_id = 'localUpdateCount'",
            [counter.0],
        )?;
        tx.commit()?;
    }

    // Check: database intact, and every change reads back.
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    let mut problem =
        (check != "ok").then(|| format!("integrity check failed after writing ({check})"));
    if problem.is_none() {
        for (id, (name, tracks)) in &expect {
            let got: Option<String> = conn
                .query_row("SELECT Name FROM djmdPlaylist WHERE ID = ?1", [id], |r| {
                    r.get(0)
                })
                .optional()?;
            if got.is_none() || (name.is_some() && got != *name) {
                problem = Some(format!("playlist {id} didn't read back as written"));
                break;
            }
            if let Some(tracks) = tracks {
                let mut stmt = conn.prepare(
                    "SELECT ContentID FROM djmdSongPlaylist WHERE PlaylistID = ?1 ORDER BY TrackNo",
                )?;
                let have: Vec<String> = stmt
                    .query_map([id], |r| r.get(0))?
                    .collect::<std::result::Result<_, _>>()?;
                if &have != tracks {
                    problem = Some(format!(
                        "playlist {id}'s tracks didn't read back as written"
                    ));
                    break;
                }
            }
        }
        for id in &deleted {
            let left: i64 = conn.query_row(
                "SELECT count(*) FROM djmdPlaylist WHERE ID = ?1",
                [id],
                |r| r.get(0),
            )?;
            if left != 0 {
                problem = Some(format!("playlist {id} wasn't deleted"));
            }
        }
    }
    if problem.is_none()
        && let Err(e) = update_xml(db_path, &xml, now_ms)
    {
        problem = Some(format!("masterPlaylists6.xml couldn't be updated ({e})"));
    }
    if let Some(why) = problem {
        drop(conn);
        let restored = backup::list(backups_root).ok().and_then(|list| {
            let info = list.into_iter().find(|b| b.dir == proof.dir())?;
            backup::restore(&info, backups_root).ok()
        });
        return Err(Error::BackupVerification(match restored {
            Some(_) => format!("{why}; Rekordbox's library was restored from the backup"),
            None => format!("{why}; restoring the backup FAILED - restore it from Backups"),
        }));
    }
    log::info!(
        "Rekordbox playlists: {} edits applied ({} created)",
        edits.len(),
        result.created.len()
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_nodes_are_appended_and_retimed() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("master.db");
        let xml = dir.path().join("masterPlaylists6.xml");
        std::fs::write(
            &xml,
            "<MASTER_PLAYLIST>\n  <PLAYLISTS>\n    <NODE Id=\"F\" ParentId=\"0\" Attribute=\"1\" Timestamp=\"0\" Lib_Type=\"0\" CheckType=\"0\"/>\n  </PLAYLISTS>\n</MASTER_PLAYLIST>\n",
        )
        .unwrap();
        let changes = XmlChanges {
            touched: vec![
                ("15".into(), None, true, false),
                ("255".into(), Some("15".into()), false, true),
                ("99".into(), None, false, false),
            ],
        };
        update_xml(&db, &changes, 1234).unwrap();
        let text = std::fs::read_to_string(&xml).unwrap();
        assert!(text.contains(
            "<NODE Id=\"F\" ParentId=\"0\" Attribute=\"1\" Timestamp=\"1234\" Lib_Type=\"0\""
        ));
        assert!(text.contains("<NODE Id=\"FF\" ParentId=\"F\" Attribute=\"0\" Timestamp=\"1234\" Lib_Type=\"0\" CheckType=\"0\"/>\n  </PLAYLISTS>"));
        assert!(text.ends_with("</MASTER_PLAYLIST>\n"));
        assert!(
            !text.contains("Id=\"63\""),
            "an unknown existing playlist isn't added"
        );
    }
}
