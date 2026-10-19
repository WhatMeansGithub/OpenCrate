//! Writing track text fields (title, artist, ...) into Rekordbox's
//! `master.db`, so Tidy's fixes show up without "Reload Tag".
//!
//! Done the way Rekordbox itself records a tag edit (checked against a
//! real library after Rekordbox's own Reload Tag):
//! - only the changed columns of `djmdContent` are updated;
//! - artist/album/genre/label are references to rows in `djmdArtist`,
//!   `djmdAlbum`, `djmdGenre`, `djmdLabel`: an existing row with that exact
//!   name is reused, otherwise one is created like Rekordbox does (random
//!   numeric ID, UUID, timestamps); an empty value clears the reference;
//! - every written row gets the next number from Rekordbox's change counter
//!   (`agentRegistry.localUpdateCount` → `rb_local_usn`) and `updated_at`,
//!   and the track's `TrackInfoUpdated` counter goes up, which is how
//!   Rekordbox notices changed track info (e.g. for USB exports).
//!
//! Safety: requires a verified backup, refuses while Rekordbox runs, writes
//! in one transaction, then runs `PRAGMA integrity_check` and reads every
//! value back; on any failure the backup is restored.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};

use crate::backup::{self, BackupProof, Target};
use crate::cleanup::Field;
use crate::convert::engine_dj::MetadataUpdate;
use crate::{Error, Result};

/// Open `master.db` (SQLCipher-encrypted with Rekordbox's well-known key).
fn open(db_path: &Path, write: bool) -> Result<Connection> {
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags)?;
    // The key is stored shifted by one in rbox; same value here.
    let key: String = "513ge593d49928d46ggb9ggc9d8e:4254c85:f8e426eg8b92843b2gg547195:8"
        .bytes()
        .map(|b| (b - 1) as char)
        .collect();
    conn.pragma_update(None, "key", &key)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

/// The tables and columns this writer touches must look as expected, and
/// the change counter must exist exactly once; otherwise refuse (a newer
/// Rekordbox may have changed its schema).
fn check_schema(conn: &Connection) -> Result<()> {
    let need: &[(&str, &[&str])] = &[
        (
            "djmdContent",
            &[
                "ID",
                "FolderPath",
                "Title",
                "ArtistID",
                "AlbumID",
                "GenreID",
                "LabelID",
                "RemixerID",
                "Commnt",
                "TrackInfoUpdated",
                "rb_local_deleted",
                "rb_local_usn",
                "updated_at",
            ],
        ),
        ("djmdArtist", LOOKUP_COLUMNS),
        ("djmdGenre", LOOKUP_COLUMNS),
        ("djmdLabel", LOOKUP_COLUMNS),
        ("djmdAlbum", LOOKUP_COLUMNS),
        ("agentRegistry", &["registry_id", "int_1"]),
    ];
    for (table, columns) in need {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let have: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<_, _>>()?;
        if let Some(missing) = columns.iter().find(|c| !have.iter().any(|h| h == *c)) {
            return Err(Error::Unsupported(format!(
                "this Rekordbox database has an unexpected layout ({table}.{missing} is missing); Krate won't write to it"
            )));
        }
    }
    let counters: i64 = conn.query_row(
        "SELECT COUNT(*) FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
        [],
        |r| r.get(0),
    )?;
    if counters != 1 {
        return Err(Error::Unsupported(
            "Rekordbox's change counter is missing or duplicated; Krate won't write to this database"
                .into(),
        ));
    }
    Ok(())
}

const LOOKUP_COLUMNS: &[&str] = &[
    "ID",
    "Name",
    "UUID",
    "rb_local_deleted",
    "rb_local_usn",
    "created_at",
    "updated_at",
];

/// Rekordbox's timestamp format: "2026-10-18 10:28:56.216 +00:00" (UTC).
fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let (y, mo, d, h, mi, s) = crate::util::utc_from_unix(now.as_secs() as i64);
    format!(
        "{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{:03} +00:00",
        now.subsec_millis()
    )
}

/// Paths compare like the Engine writer does: `/`-separated, any case.
fn path_key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

fn content_ids(conn: &Connection) -> Result<HashMap<String, String>> {
    let mut stmt = conn.prepare(
        "SELECT ID, FolderPath FROM djmdContent WHERE rb_local_deleted = 0 AND FolderPath IS NOT NULL",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = HashMap::new();
    for row in rows {
        let (id, path) = row?;
        out.insert(path_key(&path), id);
    }
    Ok(out)
}

/// How many of `locations` are tracks in this Rekordbox library. Read-only.
pub fn count_tracks(db_path: &Path, locations: &[String]) -> Result<usize> {
    let ids = content_ids(&open(db_path, false)?)?;
    Ok(locations
        .iter()
        .filter(|l| ids.contains_key(&path_key(l)))
        .count())
}

/// Rekordbox's change counter, handed out one number per written row.
struct Counter(i64);

impl Counter {
    fn next(&mut self) -> i64 {
        self.0 += 1;
        self.0
    }
}

/// A new row ID for `table`: Rekordbox IDs are random positive 32-bit
/// numbers, stored as text.
fn new_id(tx: &Transaction<'_>, table: &str) -> Result<String> {
    loop {
        let bytes = *uuid::Uuid::new_v4().as_bytes();
        let n = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) & 0x7fff_ffff;
        if n == 0 {
            continue;
        }
        let id = n.to_string();
        // Table names are fixed strings from this module, never user input.
        let taken: bool = tx.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE ID = ?1)"),
            [&id],
            |r| r.get(0),
        )?;
        if !taken {
            return Ok(id);
        }
    }
}

/// The ID of the `table` row named `name`, creating it if needed.
fn lookup_or_create(
    tx: &Transaction<'_>,
    table: &str,
    name: &str,
    counter: &mut Counter,
    now: &str,
) -> Result<String> {
    // Table names are fixed strings from this module, never user input.
    let existing: Option<String> = tx
        .query_row(
            &format!(
                "SELECT ID FROM {table} WHERE Name = ?1 AND rb_local_deleted = 0 \
                 ORDER BY CAST(ID AS INTEGER) LIMIT 1"
            ),
            [name],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = new_id(tx, table)?;
    let uuid = uuid::Uuid::new_v4().to_string();
    let usn = counter.next();
    if table == "djmdAlbum" {
        tx.execute(
            "INSERT INTO djmdAlbum (ID, Name, AlbumArtistID, ImagePath, Compilation, SearchStr, UUID, \
             rb_data_status, rb_local_data_status, rb_local_deleted, rb_local_synced, usn, rb_local_usn, \
             created_at, updated_at) \
             VALUES (?1, ?2, NULL, NULL, 0, NULL, ?3, 0, 0, 0, 0, NULL, ?4, ?5, ?5)",
            params![id, name, uuid, usn, now],
        )?;
    } else if table == "djmdArtist" {
        tx.execute(
            "INSERT INTO djmdArtist (ID, Name, SearchStr, UUID, rb_data_status, rb_local_data_status, \
             rb_local_deleted, rb_local_synced, usn, rb_local_usn, created_at, updated_at) \
             VALUES (?1, ?2, NULL, ?3, 0, 0, 0, 0, NULL, ?4, ?5, ?5)",
            params![id, name, uuid, usn, now],
        )?;
    } else {
        tx.execute(
            &format!(
                "INSERT INTO {table} (ID, Name, UUID, rb_data_status, rb_local_data_status, \
                 rb_local_deleted, rb_local_synced, usn, rb_local_usn, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, 0, 0, 0, 0, NULL, ?4, ?5, ?5)"
            ),
            params![id, name, uuid, usn, now],
        )?;
    }
    Ok(id)
}

/// Where each field lives: a text column of `djmdContent`, or a reference
/// column plus the table it refers to.
fn column_of(field: Field) -> (&'static str, Option<&'static str>) {
    match field {
        Field::Title => ("Title", None),
        Field::Comment => ("Commnt", None),
        Field::Artist => ("ArtistID", Some("djmdArtist")),
        Field::Remixer => ("RemixerID", Some("djmdArtist")),
        Field::Album => ("AlbumID", Some("djmdAlbum")),
        Field::Genre => ("GenreID", Some("djmdGenre")),
        Field::Label => ("LabelID", Some("djmdLabel")),
    }
}

/// A field's current value as Rekordbox shows it.
fn read_field(conn: &Connection, content_id: &str, field: Field) -> Result<String> {
    let (column, table) = column_of(field);
    let sql = match table {
        None => format!("SELECT COALESCE({column}, '') FROM djmdContent WHERE ID = ?1"),
        Some(t) => format!(
            "SELECT COALESCE((SELECT Name FROM {t} WHERE ID = c.{column}), '') \
             FROM djmdContent c WHERE c.ID = ?1"
        ),
    };
    Ok(conn.query_row(&sql, [content_id], |r| r.get(0))?)
}

/// Write `updates` into `master.db`. Returns how many tracks were changed.
pub fn update_metadata(
    db_path: &Path,
    updates: &[MetadataUpdate],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<usize> {
    proof.covers(&Target::RekordboxDb {
        db_path: db_path.to_path_buf(),
    })?;
    if crate::parsers::rekordbox_db::is_rekordbox_running() {
        return Err(Error::AppRunning("Rekordbox".into()));
    }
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
    let ids = content_ids(&conn)?;
    let now = timestamp();
    // (content ID, field, value) for every change actually written.
    let mut written: Vec<(String, Field, String)> = Vec::new();
    let mut changed = 0;
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut counter = Counter(tx.query_row(
            "SELECT COALESCE(int_1, 0) FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
            [],
            |r| r.get(0),
        )?);
        for u in updates {
            let Some(id) = ids.get(&path_key(&u.location)) else {
                continue;
            };
            let mut sets: Vec<String> = Vec::new();
            let mut values: Vec<Option<String>> = Vec::new();
            for (field, value) in &u.fields {
                if read_field(&tx, id, *field)? == *value {
                    continue; // already so (e.g. after Reload Tag)
                }
                let (column, table) = column_of(*field);
                let stored = match (table, value.is_empty()) {
                    (None, _) => Some(value.clone()),
                    (Some(_), true) => None,
                    (Some(t), false) => Some(lookup_or_create(&tx, t, value, &mut counter, &now)?),
                };
                values.push(stored);
                sets.push(format!("{column} = ?{}", values.len()));
                written.push((id.clone(), *field, value.clone()));
            }
            if sets.is_empty() {
                continue;
            }
            let usn = counter.next();
            let n = values.len();
            let sql = format!(
                "UPDATE djmdContent SET {}, \
                 TrackInfoUpdated = CAST(COALESCE(TrackInfoUpdated, '0') AS INTEGER) + 1, \
                 rb_local_usn = ?{}, updated_at = ?{} WHERE ID = ?{} AND rb_local_deleted = 0",
                sets.join(", "),
                n + 1,
                n + 2,
                n + 3
            );
            let mut bound: Vec<&dyn rusqlite::ToSql> =
                values.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
            bound.push(&usn);
            bound.push(&now);
            bound.push(id);
            if tx.execute(&sql, bound.as_slice())? != 1 {
                return Err(Error::Unsupported(format!(
                    "track {id} couldn't be updated in Rekordbox"
                )));
            }
            changed += 1;
        }
        tx.execute(
            "UPDATE agentRegistry SET int_1 = ?1 WHERE registry_id = 'localUpdateCount'",
            [counter.0],
        )?;
        tx.commit()?;
    }

    // Verify: database intact, and every value reads back as written.
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        return Err(restore(format!(
            "integrity check failed after writing ({check})"
        )));
    }
    for (id, field, value) in &written {
        let now_value = read_field(&conn, id, *field)?;
        if now_value != *value {
            drop(conn);
            return Err(restore(format!(
                "a value didn't read back as written (track {id}, {field:?})"
            )));
        }
    }
    Ok(changed)
}

// ---------------------------------------------------------------------------
// Saving cues edited in Krate
// ---------------------------------------------------------------------------
//
// Cues are rows of `djmdCue` (one per hot cue, memory cue or loop), written
// like the ones in a real library: `Kind` 0 = memory cue, hot cues A-C =
// 1-3 and D-H = 5-9; `InMsec` plus `InFrame` (1/150 s); `OutMsec` -1 for
// a plain cue; `Color` 255 with the colour in `ColorTableIndex`. Positions
// need no conversion: Krate's timeline is Rekordbox's. Existing rows are
// updated in place where possible; cues that go away are marked deleted
// (`rb_local_deleted`), as Rekordbox does for its cloud sync. The track's
// `CueUpdated` counter goes up. Loops are left alone, except a hot loop in
// a slot that now holds a Krate hot cue. Beatgrids live in Rekordbox's
// analysis files, not here: saving them is a later step.

use crate::convert::GridChange;
use crate::convert::engine_dj::{EditedTrack, EditsSummary, PerformanceEdit};

/// `djmdCue.Kind` for a cue: 0 for a memory cue, hot cues A-C = 1-3 and
/// D-H = 5-9 (4 is skipped). None for slots Rekordbox doesn't have.
fn cue_kind(slot: Option<u8>) -> Option<i64> {
    match slot {
        None => Some(0),
        Some(s @ 0..=2) => Some(i64::from(s) + 1),
        Some(s @ 3..=7) => Some(i64::from(s) + 2),
        Some(_) => None,
    }
}

/// Rekordbox's default hot cue colour (green), used where Krate's colour
/// has no confirmed Rekordbox colour number.
const DEFAULT_HOT_CUE_COLOR: i64 = 22;

/// The confirmed `ColorTableIndex` for exactly this colour, if known.
fn color_index(color: &crate::model::Rgb) -> Option<i64> {
    crate::parsers::rekordbox_db::CUE_COLORS
        .iter()
        .find(|(_, (r, g, b))| (*r, *g, *b) == (color.r, color.g, color.b))
        .map(|(i, _)| i64::from(*i))
}

/// One `djmdCue` row as far as Krate compares and writes it.
#[derive(Debug, Clone, PartialEq)]
struct CueRow {
    kind: i64,
    in_msec: i64,
    color_index: i64,
    comment: String,
}

#[derive(Debug, Clone)]
struct ExistingCue {
    id: String,
    row: CueRow,
    is_loop: bool,
}

/// What saving one track's cues does to `djmdCue`.
#[derive(Debug, Default)]
struct CueOps {
    content_id: String,
    content_uuid: String,
    /// (existing row ID, new values)
    update: Vec<(String, CueRow)>,
    insert: Vec<CueRow>,
    /// Row IDs to mark deleted.
    delete: Vec<String>,
}

fn cue_schema(conn: &Connection) -> Result<()> {
    let need: &[&str] = &[
        "ID",
        "ContentID",
        "InMsec",
        "InFrame",
        "InMpegFrame",
        "InMpegAbs",
        "OutMsec",
        "OutFrame",
        "OutMpegFrame",
        "OutMpegAbs",
        "Kind",
        "Color",
        "ColorTableIndex",
        "ActiveLoop",
        "Comment",
        "BeatLoopSize",
        "CueMicrosec",
        "InPointSeekInfo",
        "OutPointSeekInfo",
        "ContentUUID",
        "UUID",
        "rb_data_status",
        "rb_local_data_status",
        "rb_local_deleted",
        "rb_local_synced",
        "usn",
        "rb_local_usn",
        "created_at",
        "updated_at",
    ];
    let mut stmt = conn.prepare("PRAGMA table_info(djmdCue)")?;
    let have: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;
    for c in need {
        if !have.iter().any(|h| h == c) {
            return Err(Error::Unsupported(format!(
                "this Rekordbox database has an unexpected layout (djmdCue.{c} is missing); Krate won't write to it"
            )));
        }
    }
    let mut stmt = conn.prepare("PRAGMA table_info(djmdContent)")?;
    let have: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;
    for c in ["UUID", "CueUpdated"] {
        if !have.iter().any(|h| h == c) {
            return Err(Error::Unsupported(format!(
                "this Rekordbox database has an unexpected layout (djmdContent.{c} is missing); Krate won't write to it"
            )));
        }
    }
    Ok(())
}

/// Whether the library uses Rekordbox's Cloud Library Sync (rows carry a
/// server sequence number or are marked synced). Only looks at those
/// markers, never at account details.
fn uses_cloud_sync(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM djmdContent WHERE usn IS NOT NULL OR rb_local_synced = 1)",
        [],
        |r| r.get(0),
    )?)
}

fn existing_cues(conn: &Connection, content_id: &str) -> Result<Vec<ExistingCue>> {
    let mut stmt = conn.prepare(
        "SELECT ID, Kind, InMsec, OutMsec, ColorTableIndex, COALESCE(Comment, '') \
         FROM djmdCue WHERE ContentID = ?1 AND rb_local_deleted = 0 ORDER BY InMsec, ID",
    )?;
    let rows = stmt.query_map([content_id], |r| {
        let in_msec: i64 = r.get(2)?;
        let out_msec: i64 = r.get::<_, Option<i64>>(3)?.unwrap_or(-1);
        Ok(ExistingCue {
            id: r.get(0)?,
            row: CueRow {
                kind: r.get(1)?,
                in_msec,
                color_index: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                comment: r.get(5)?,
            },
            // A loop has an end point; plain cues store -1 there.
            is_loop: out_msec > in_msec,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// The rows Krate's cues should become, plus how many colours had to fall
/// back to Rekordbox's default. A cue without a colour keeps the colour of
/// the existing cue it matches (same slot and position), so colours Krate
/// can't show aren't lost.
fn wanted_rows(cues: &[crate::model::Cue], existing: &[ExistingCue]) -> (Vec<CueRow>, usize) {
    let mut defaulted = 0;
    let mut rows: Vec<CueRow> = cues
        .iter()
        .filter_map(|c| {
            let kind = cue_kind(c.slot)?;
            let in_msec = c.position_ms.round().max(0.0) as i64;
            let fallback = if kind == 0 { 0 } else { DEFAULT_HOT_CUE_COLOR };
            let color_index = match &c.color {
                Some(rgb) => color_index(rgb).unwrap_or_else(|| {
                    defaulted += 1;
                    fallback
                }),
                None => existing
                    .iter()
                    .find(|e| !e.is_loop && e.row.kind == kind && e.row.in_msec == in_msec)
                    .map(|e| e.row.color_index)
                    .unwrap_or(fallback),
            };
            Some(CueRow {
                kind,
                in_msec,
                color_index,
                comment: c.name.clone(),
            })
        })
        .collect();
    // One cue per hot cue slot; memory cues once per position.
    let mut seen = std::collections::HashSet::new();
    rows.retain(|r| {
        seen.insert(if r.kind == 0 {
            (0, r.in_msec)
        } else {
            (r.kind, -1)
        })
    });
    rows.sort_by_key(|r| (r.in_msec, r.kind));
    (rows, defaulted)
}

/// How to turn `existing` into `wanted`, reusing rows: a hot cue keeps the
/// row of its slot, memory cues pair up in time order.
fn plan_ops(existing: &[ExistingCue], wanted: &[CueRow]) -> (CueOps, usize) {
    let mut ops = CueOps::default();
    let mut used = vec![false; existing.len()];
    let mut loops_replaced = 0;
    let wanted_hot: Vec<i64> = wanted
        .iter()
        .filter(|w| w.kind != 0)
        .map(|w| w.kind)
        .collect();
    // Hot loops in a slot that now holds a Krate hot cue go.
    for (i, e) in existing.iter().enumerate() {
        if e.is_loop && e.row.kind != 0 && wanted_hot.contains(&e.row.kind) {
            ops.delete.push(e.id.clone());
            used[i] = true;
            loops_replaced += 1;
        }
    }
    let mut free_memory: Vec<usize> = existing
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.is_loop && e.row.kind == 0)
        .map(|(i, _)| i)
        .collect();
    for w in wanted {
        let reuse = if w.kind == 0 {
            // Prefer the memory cue already at this spot, else the next one.
            let at = free_memory
                .iter()
                .position(|&i| existing[i].row.in_msec == w.in_msec)
                .or(if free_memory.is_empty() {
                    None
                } else {
                    Some(0)
                });
            at.map(|p| free_memory.remove(p))
        } else {
            existing
                .iter()
                .enumerate()
                .position(|(i, e)| !used[i] && !e.is_loop && e.row.kind == w.kind)
        };
        match reuse {
            Some(i) => {
                used[i] = true;
                if existing[i].row != *w {
                    ops.update.push((existing[i].id.clone(), w.clone()));
                }
            }
            None => ops.insert.push(w.clone()),
        }
    }
    for (i, e) in existing.iter().enumerate() {
        if !used[i] && !e.is_loop {
            ops.delete.push(e.id.clone());
        }
    }
    (ops, loops_replaced)
}

/// Summary and per-track operations for saving `edits`. Read-only.
fn compute_cue_edits(
    conn: &Connection,
    edits: &[PerformanceEdit],
) -> Result<(EditsSummary, Vec<CueOps>)> {
    let ids = content_ids(conn)?;
    let mut summary = EditsSummary {
        cloud_sync: uses_cloud_sync(conn)?,
        ..EditsSummary::default()
    };
    let mut all_ops = Vec::new();
    for edit in edits {
        let Some(id) = ids.get(&path_key(&edit.location)) else {
            summary.not_in_library.push(edit.location.clone());
            continue;
        };
        if edit.beatgrid.as_ref().is_some_and(|g| !g.is_empty()) {
            summary.grids_not_saved.push(edit.location.clone());
        }
        let Some(cues) = &edit.cues else {
            continue;
        };
        let existing = existing_cues(conn, id)?;
        let (wanted, defaulted) = wanted_rows(cues, &existing);
        let (mut ops, loops_replaced) = plan_ops(&existing, &wanted);
        if ops.update.is_empty() && ops.insert.is_empty() && ops.delete.is_empty() {
            continue; // already so
        }
        let (title, uuid): (String, Option<String>) = conn.query_row(
            "SELECT COALESCE(Title, ''), UUID FROM djmdContent WHERE ID = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        summary.colors_defaulted += defaulted;
        let points = |hot: bool| {
            existing
                .iter()
                .filter(|e| !e.is_loop && (e.row.kind != 0) == hot)
                .count()
        };
        summary.tracks.push(EditedTrack {
            title,
            location: edit.location.clone(),
            hot_cues_before: points(true),
            hot_cues_after: wanted.iter().filter(|w| w.kind != 0).count(),
            beatgrid: GridChange::Unchanged,
            memory_cues_before: points(false),
            memory_cues_after: wanted.iter().filter(|w| w.kind == 0).count(),
            loops_replaced,
        });
        ops.content_id = id.clone();
        ops.content_uuid = uuid.unwrap_or_default();
        all_ops.push(ops);
    }
    Ok((summary, all_ops))
}

/// Preview saving Krate's cue edits into Rekordbox's `master.db`.
/// Read-only.
pub fn plan_cue_edits(db_path: &Path, edits: &[PerformanceEdit]) -> Result<EditsSummary> {
    let conn = open(db_path, false)?;
    check_schema(&conn)?;
    cue_schema(&conn)?;
    Ok(compute_cue_edits(&conn, edits)?.0)
}

/// Save the cue edits of the `selected` files, after the user previewed
/// all of `edits` as `expected`. Same safety as [`update_metadata`]:
/// backup proof, Rekordbox closed, one transaction, re-check against the
/// preview, integrity check and read-back (the saved tracks must then be
/// up to date), restoring the backup on any failure. Returns what was
/// written.
pub fn apply_cue_edits(
    db_path: &Path,
    edits: &[PerformanceEdit],
    selected: &[String],
    expected: &EditsSummary,
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<EditsSummary> {
    proof.covers(&Target::RekordboxDb {
        db_path: db_path.to_path_buf(),
    })?;
    if crate::parsers::rekordbox_db::is_rekordbox_running() {
        return Err(Error::AppRunning("Rekordbox".into()));
    }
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

    let selected: std::collections::HashSet<&str> = selected.iter().map(String::as_str).collect();
    let mut conn = open(db_path, true)?;
    check_schema(&conn)?;
    cue_schema(&conn)?;
    let now = timestamp();
    let written;
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (summary, all_ops) = compute_cue_edits(&tx, edits)?;
        if &summary != expected {
            return Err(Error::Unsupported(
                "Rekordbox's library changed since the preview; please preview again".into(),
            ));
        }
        let mut counter = Counter(tx.query_row(
            "SELECT COALESCE(int_1, 0) FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
            [],
            |r| r.get(0),
        )?);
        let mut kept = Vec::new();
        // `all_ops` lines up with `summary.tracks`, one per changed track.
        for (t, ops) in summary.tracks.iter().zip(&all_ops) {
            if !selected.contains(t.location.as_str()) {
                continue;
            }
            write_cue_ops(&tx, ops, &mut counter, &now)?;
            kept.push(t.clone());
        }
        tx.execute(
            "UPDATE agentRegistry SET int_1 = ?1 WHERE registry_id = 'localUpdateCount'",
            [counter.0],
        )?;
        tx.commit()?;
        written = EditsSummary {
            tracks: kept,
            ..summary
        };
    }

    // Verify: database intact, and every saved track now reads as wanted.
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        return Err(restore(format!(
            "integrity check failed after writing ({check})"
        )));
    }
    let saved: Vec<PerformanceEdit> = edits
        .iter()
        .filter(|e| written.tracks.iter().any(|t| t.location == e.location))
        .cloned()
        .collect();
    let (after, _) = compute_cue_edits(&conn, &saved)?;
    if !after.tracks.is_empty() {
        drop(conn);
        return Err(restore(format!(
            "the cues of {} didn't read back as written",
            after.tracks[0].title
        )));
    }
    Ok(written)
}

fn write_cue_ops(
    tx: &Transaction<'_>,
    ops: &CueOps,
    counter: &mut Counter,
    now: &str,
) -> Result<()> {
    for id in &ops.delete {
        let n = tx.execute(
            "UPDATE djmdCue SET rb_local_deleted = 1, rb_local_usn = ?1, updated_at = ?2 \
             WHERE ID = ?3 AND rb_local_deleted = 0",
            params![counter.next(), now, id],
        )?;
        if n != 1 {
            return Err(Error::Unsupported(format!(
                "cue {id} couldn't be removed in Rekordbox"
            )));
        }
    }
    for (id, row) in &ops.update {
        let n = tx.execute(
            "UPDATE djmdCue SET Kind = ?1, InMsec = ?2, InFrame = ?3, ColorTableIndex = ?4, \
             Comment = ?5, rb_local_usn = ?6, updated_at = ?7 WHERE ID = ?8 AND rb_local_deleted = 0",
            params![
                row.kind,
                row.in_msec,
                row.in_msec * 150 / 1000,
                row.color_index,
                row.comment,
                counter.next(),
                now,
                id
            ],
        )?;
        if n != 1 {
            return Err(Error::Unsupported(format!(
                "cue {id} couldn't be updated in Rekordbox"
            )));
        }
    }
    for row in &ops.insert {
        let id = new_id(tx, "djmdCue")?;
        tx.execute(
            "INSERT INTO djmdCue (ID, ContentID, InMsec, InFrame, InMpegFrame, InMpegAbs, \
             OutMsec, OutFrame, OutMpegFrame, OutMpegAbs, Kind, Color, ColorTableIndex, ActiveLoop, \
             Comment, BeatLoopSize, CueMicrosec, InPointSeekInfo, OutPointSeekInfo, ContentUUID, UUID, \
             rb_data_status, rb_local_data_status, rb_local_deleted, rb_local_synced, usn, rb_local_usn, \
             created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, 0, 0, -1, 0, 0, 0, ?5, 255, ?6, 0, ?7, 0, 0, NULL, NULL, ?8, ?9, \
             0, 0, 0, 0, NULL, ?10, ?11, ?11)",
            params![
                id,
                ops.content_id,
                row.in_msec,
                row.in_msec * 150 / 1000,
                row.kind,
                row.color_index,
                row.comment,
                ops.content_uuid,
                uuid::Uuid::new_v4().to_string(),
                counter.next(),
                now
            ],
        )?;
    }
    let n = tx.execute(
        "UPDATE djmdContent SET CueUpdated = CAST(COALESCE(CueUpdated, '0') AS INTEGER) + 1, \
         rb_local_usn = ?1, updated_at = ?2 WHERE ID = ?3 AND rb_local_deleted = 0",
        params![counter.next(), now, ops.content_id],
    )?;
    if n != 1 {
        return Err(Error::Unsupported(format!(
            "track {} couldn't be updated in Rekordbox",
            ops.content_id
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn existing(id: &str, kind: i64, ms: i64, is_loop: bool) -> ExistingCue {
        ExistingCue {
            id: id.into(),
            row: CueRow {
                kind,
                in_msec: ms,
                color_index: 22,
                comment: String::new(),
            },
            is_loop,
        }
    }
    fn cue(slot: Option<u8>, ms: f64) -> crate::model::Cue {
        crate::model::Cue {
            slot,
            position_ms: ms,
            name: String::new(),
            color: None,
        }
    }

    #[test]
    fn kinds_skip_four() {
        let kinds: Vec<_> = [None, Some(0), Some(2), Some(3), Some(7), Some(8)]
            .into_iter()
            .map(cue_kind)
            .collect();
        assert_eq!(kinds, [Some(0), Some(1), Some(3), Some(5), Some(9), None]);
    }

    #[test]
    fn rows_are_reused_and_removed_cues_deleted() {
        let have = vec![
            existing("a", 1, 1000, false), // hot A: moves
            existing("c", 3, 3000, false), // hot C: removed
            existing("m", 0, 500, false),  // memory: kept as is
            existing("l", 5, 8000, true),  // hot loop D: replaced by a hot cue
            existing("x", 0, 9000, true),  // memory loop: untouched
        ];
        let (want, defaulted) = wanted_rows(
            &[
                cue(Some(0), 1500.0),
                cue(Some(3), 2000.0),
                cue(None, 500.0),
                cue(None, 700.0),
            ],
            &have,
        );
        assert_eq!(defaulted, 0);
        let (ops, loops) = plan_ops(&have, &want);
        assert_eq!(loops, 1);
        assert_eq!(ops.update.len(), 1);
        assert_eq!(ops.update[0].0, "a");
        assert_eq!(ops.update[0].1.in_msec, 1500);
        // New hot D and the second memory cue.
        assert_eq!(ops.insert.len(), 2);
        let mut deleted = ops.delete.clone();
        deleted.sort();
        assert_eq!(deleted, ["c", "l"]);
    }

    #[test]
    fn unchanged_cues_need_no_writes() {
        let have = vec![existing("a", 1, 1000, false), existing("m", 0, 500, false)];
        let (want, _) = wanted_rows(&[cue(Some(0), 1000.0), cue(None, 500.0)], &have);
        let (ops, _) = plan_ops(&have, &want);
        assert!(ops.update.is_empty() && ops.insert.is_empty() && ops.delete.is_empty());
    }

    #[test]
    fn unknown_colours_fall_back_and_are_counted() {
        let mut red = cue(Some(1), 100.0);
        red.color = Some(crate::model::Rgb {
            r: 230,
            g: 40,
            b: 40,
        });
        let mut green = cue(Some(2), 200.0);
        green.color = Some(crate::model::Rgb {
            r: 40,
            g: 226,
            b: 20,
        });
        let (want, defaulted) = wanted_rows(&[red, green], &[]);
        assert_eq!(defaulted, 1);
        assert!(want.iter().all(|w| w.color_index == DEFAULT_HOT_CUE_COLOR));
    }
}
