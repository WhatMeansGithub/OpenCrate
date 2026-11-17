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
pub(crate) fn open(db_path: &Path, write: bool) -> Result<Connection> {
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
pub(crate) fn check_schema(conn: &Connection) -> Result<()> {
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
                "this Rekordbox database has an unexpected layout ({table}.{missing} is missing); OpenCrate won't write to it"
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
            "Rekordbox's change counter is missing or duplicated; OpenCrate won't write to this database"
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
pub(crate) fn timestamp() -> String {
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
pub(crate) fn path_key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

pub(crate) fn content_ids(conn: &Connection) -> Result<HashMap<String, String>> {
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
pub(crate) struct Counter(pub(crate) i64);

impl Counter {
    pub(crate) fn next(&mut self) -> i64 {
        self.0 += 1;
        self.0
    }
}

/// A new row ID for `table`: Rekordbox IDs are random positive 32-bit
/// numbers, stored as text.
pub(crate) fn new_id(tx: &Transaction<'_>, table: &str) -> Result<String> {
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
pub(crate) fn lookup_or_create(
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

/// Where each field lives: a column of `djmdContent` (text, or the year as
/// a number), or a reference column plus the table it refers to.
fn column_of(field: Field) -> (&'static str, Option<&'static str>) {
    match field {
        Field::Title => ("Title", None),
        Field::Comment => ("Commnt", None),
        Field::Artist => ("ArtistID", Some("djmdArtist")),
        Field::Remixer => ("RemixerID", Some("djmdArtist")),
        Field::Album => ("AlbumID", Some("djmdAlbum")),
        Field::Genre => ("GenreID", Some("djmdGenre")),
        Field::Label => ("LabelID", Some("djmdLabel")),
        Field::Year => ("ReleaseYear", None),
    }
}

/// A field's current value as Rekordbox shows it.
fn read_field(conn: &Connection, content_id: &str, field: Field) -> Result<String> {
    let (column, table) = column_of(field);
    let sql = match table {
        // Rekordbox stores "no year" as 0.
        None if field == Field::Year => {
            "SELECT CASE WHEN ReleaseYear > 0 THEN CAST(ReleaseYear AS TEXT) ELSE '' END \
             FROM djmdContent WHERE ID = ?1"
                .to_string()
        }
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
                    (None, _) if *field == Field::Year => {
                        Some(value.trim().parse::<i64>().unwrap_or(0).to_string())
                    }
                    (None, _) => Some(value.clone()),
                    (Some(_), true) => None,
                    (Some(t), false) => Some(lookup_or_create(&tx, t, value, &mut counter, &now)?),
                };
                values.push(stored);
                sets.push(if *field == Field::Year {
                    format!("{column} = CAST(?{} AS INTEGER)", values.len())
                } else {
                    format!("{column} = ?{}", values.len())
                });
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

/// Write star ratings (0-5; 0 clears) into `master.db`, the way a track
/// info edit is written (`TrackInfoUpdated` + 1, `rb_local_usn`,
/// `updated_at`). Same safety as [`update_metadata`]. Returns how many
/// tracks changed.
pub fn update_ratings(
    db_path: &Path,
    ratings: &[(String, u8)],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<usize> {
    proof.covers(&Target::RekordboxDb {
        db_path: db_path.to_path_buf(),
    })?;
    if crate::parsers::rekordbox_db::is_rekordbox_running() {
        return Err(Error::AppRunning("Rekordbox".into()));
    }
    let mut conn = open(db_path, true)?;
    check_schema(&conn)?;
    let ids = content_ids(&conn)?;
    let now = timestamp();
    let read = |c: &Connection, id: &str| -> Result<i64> {
        Ok(c.query_row(
            "SELECT COALESCE(Rating, 0) FROM djmdContent WHERE ID = ?1",
            [id],
            |r| r.get(0),
        )?)
    };
    let mut written: Vec<(String, i64)> = Vec::new();
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut counter = Counter(tx.query_row(
            "SELECT COALESCE(int_1, 0) FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
            [],
            |r| r.get(0),
        )?);
        for (location, stars) in ratings {
            let Some(id) = ids.get(&path_key(location)) else {
                continue;
            };
            let stars = i64::from((*stars).min(5));
            if read(&tx, id)? == stars {
                continue;
            }
            let usn = counter.next();
            let n = tx.execute(
                "UPDATE djmdContent SET Rating = ?1, \
                 TrackInfoUpdated = CAST(COALESCE(TrackInfoUpdated, '0') AS INTEGER) + 1, \
                 rb_local_usn = ?2, updated_at = ?3 WHERE ID = ?4 AND rb_local_deleted = 0",
                rusqlite::params![stars, usn, now, id],
            )?;
            if n != 1 {
                return Err(Error::Unsupported(format!(
                    "track {id} couldn't be updated in Rekordbox"
                )));
            }
            written.push((id.clone(), stars));
        }
        tx.execute(
            "UPDATE agentRegistry SET int_1 = ?1 WHERE registry_id = 'localUpdateCount'",
            [counter.0],
        )?;
        tx.commit()?;
    }
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    let bad = if check != "ok" {
        Some(format!("integrity check failed after writing ({check})"))
    } else {
        written
            .iter()
            .find(|(id, stars)| read(&conn, id).ok() != Some(*stars))
            .map(|(id, _)| format!("a rating didn't read back as written (track {id})"))
    };
    if let Some(why) = bad {
        drop(conn);
        let restored = backup::list(backups_root).ok().and_then(|list| {
            let info = list.into_iter().find(|b| b.dir == proof.dir())?;
            backup::restore(&info, backups_root).ok()
        });
        return Err(Error::BackupVerification(match restored {
            Some(_) => format!("{why}; Rekordbox's database was restored from the backup"),
            None => format!("{why}; restoring the backup FAILED - restore it from Backups"),
        }));
    }
    for (id, stars) in &written {
        log::info!("Rekordbox track {id}: rating {stars}");
    }
    Ok(written.len())
}

// ---------------------------------------------------------------------------
// Saving cues edited in OpenCrate
// ---------------------------------------------------------------------------
//
// Cues are rows of `djmdCue` (one per hot cue, memory cue or loop), written
// like the ones in a real library: `Kind` 0 = memory cue, hot cues A-C =
// 1-3 and D-H = 5-9; `InMsec` plus `InFrame` (1/150 s); `OutMsec` -1 for
// a plain cue; `Color` 255 with the colour in `ColorTableIndex`. Positions
// need no conversion: OpenCrate's timeline is Rekordbox's. Existing rows are
// updated in place where possible; cues that go away are marked deleted
// (`rb_local_deleted`), as Rekordbox does for its cloud sync. The track's
// `CueUpdated` counter goes up. Loops are left alone, except a hot loop in
// a slot that now holds a OpenCrate hot cue. Beatgrids live in Rekordbox's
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

/// Rekordbox's default hot cue colour (green), for hot cues without a
/// colour.
const DEFAULT_HOT_CUE_COLOR: i64 = 22;

/// The `ColorTableIndex` for this colour: the confirmed number when the
/// colour is exactly one of Rekordbox's, else the nearest of Rekordbox's
/// cue colours (`false`: only approximately this colour).
fn color_index(color: &crate::model::Rgb) -> (i64, bool) {
    use crate::parsers::rekordbox_db::{CUE_COLORS, PLAYER_CUE_COLORS};
    let rgb = (color.r, color.g, color.b);
    if let Some((i, _)) = CUE_COLORS
        .iter()
        .chain(PLAYER_CUE_COLORS)
        .find(|(_, c)| *c == rgb)
    {
        return (i64::from(*i), true);
    }
    let distance = |entry: &&(i32, (u8, u8, u8))| {
        let (_, (r, g, b)) = **entry;
        let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        d(r, rgb.0) + d(g, rgb.1) + d(b, rgb.2)
    };
    let nearest = PLAYER_CUE_COLORS
        .iter()
        .min_by_key(distance)
        .map_or(DEFAULT_HOT_CUE_COLOR, |(i, _)| i64::from(*i));
    (nearest, false)
}

/// One `djmdCue` row as far as OpenCrate compares and writes it.
#[derive(Debug, Clone, PartialEq)]
struct CueRow {
    kind: i64,
    in_msec: i64,
    /// A loop's end; -1 for a plain cue.
    out_msec: i64,
    color_index: i64,
    comment: String,
}

impl CueRow {
    fn is_loop(&self) -> bool {
        self.out_msec > self.in_msec
    }
}

#[derive(Debug, Clone)]
struct ExistingCue {
    id: String,
    row: CueRow,
}

#[derive(Debug, Default)]
struct CueOps {
    content_id: String,
    content_uuid: String,
    /// (existing row ID, new values)
    update: Vec<(String, CueRow)>,
    insert: Vec<CueRow>,
    /// Row IDs to mark deleted.
    delete: Vec<String>,
    /// The track's new beatgrid, if it changes.
    grid: Option<GridOp>,
}

impl CueOps {
    fn cues_change(&self) -> bool {
        !(self.update.is_empty() && self.insert.is_empty() && self.delete.is_empty())
    }
}

/// Saving a track's beatgrid: its analysis files (`.DAT`, and `.EXT` if
/// it has one) with their new contents.
#[derive(Debug)]
struct GridOp {
    files: Vec<AnlzWrite>,
}

#[derive(Debug)]
struct AnlzWrite {
    /// `contentFile.Path`, e.g. `/PIONEER/USBANLZ/…/ANLZ0000.DAT`.
    db_path: String,
    file: std::path::PathBuf,
    bytes: Vec<u8>,
}

/// Rekordbox's analysis folder (`share`) next to `master.db`.
fn share_dir(db_path: &Path) -> std::path::PathBuf {
    db_path
        .parent()
        .map(|p| p.join("share"))
        .unwrap_or_default()
}

/// The track's length in ms: from the audio file, else Rekordbox's
/// (whole seconds).
fn track_length_ms(location: &str, rekordbox_seconds: Option<i64>) -> Option<f64> {
    use lofty::file::AudioFile;
    lofty::read_from_path(location)
        .ok()
        .map(|f| f.properties().duration().as_secs_f64() * 1000.0)
        .filter(|ms| *ms > 0.0)
        .or(rekordbox_seconds
            .filter(|s| *s > 0)
            .map(|s| s as f64 * 1000.0))
}

enum GridPlan {
    /// No analysis file or grid to write into (not analysed by Rekordbox).
    NotAnalysed,
    Same,
    Change(GridOp),
}

/// What saving `grid` into the track's analysis files does. Read-only.
fn plan_grid(
    conn: &Connection,
    share: &Path,
    content_id: &str,
    location: &str,
    grid: &[crate::model::BeatMarker],
) -> Result<GridPlan> {
    use crate::convert::rekordbox_anlz as anlz;
    let (dat_rel, length): (Option<String>, Option<i64>) = conn.query_row(
        "SELECT AnalysisDataPath, Length FROM djmdContent WHERE ID = ?1",
        [content_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let Some(dat_rel) = dat_rel.filter(|p| p.starts_with('/') && p.ends_with(".DAT")) else {
        return Ok(GridPlan::NotAnalysed);
    };
    let dat_file = share.join(dat_rel.trim_start_matches('/'));
    let Ok(dat) = std::fs::read(&dat_file) else {
        return Ok(GridPlan::NotAnalysed);
    };
    let Some((_, old_beats)) = anlz::read_grid(&dat).ok().flatten() else {
        return Ok(GridPlan::NotAnalysed);
    };
    let Some(length) = track_length_ms(location, length) else {
        return Ok(GridPlan::NotAnalysed);
    };
    let beats = anlz::grid_beats(grid, length);
    if beats.is_empty() {
        return Ok(GridPlan::NotAnalysed);
    }
    if beats == old_beats {
        return Ok(GridPlan::Same);
    }
    let mut files = vec![AnlzWrite {
        bytes: anlz::dat_with_grid(&dat, &beats)?,
        db_path: dat_rel.clone(),
        file: dat_file.clone(),
    }];
    let ext_rel = format!("{}.EXT", dat_rel.trim_end_matches(".DAT"));
    let ext_file = dat_file.with_extension("EXT");
    if let Ok(ext) = std::fs::read(&ext_file) {
        let cleared = anlz::ext_with_grid_cleared(&ext)?;
        if cleared != ext {
            files.push(AnlzWrite {
                db_path: ext_rel,
                file: ext_file,
                bytes: cleared,
            });
        }
    }
    Ok(GridPlan::Change(GridOp { files }))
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
                "this Rekordbox database has an unexpected layout (djmdCue.{c} is missing); OpenCrate won't write to it"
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
                "this Rekordbox database has an unexpected layout (djmdContent.{c} is missing); OpenCrate won't write to it"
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

/// Whether the Rekordbox library at `db_path` uses Cloud Library Sync, so
/// changes written to it travel to the user's other computers. Read-only.
pub fn uses_cloud_library_sync(db_path: &Path) -> Result<bool> {
    let conn = open(db_path, false)?;
    uses_cloud_sync(&conn)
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
                // Anything that isn't a loop compares as a plain cue (-1).
                out_msec: if out_msec > in_msec { out_msec } else { -1 },
                color_index: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                comment: r.get(5)?,
            },
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// Rekordbox's default hot loop colour (orange).
const DEFAULT_HOT_LOOP_COLOR: i64 = 36;

/// What one track's `djmdCue` rows should become.
struct Wanted {
    rows: Vec<CueRow>,
    /// Colours that aren't exactly one of Rekordbox's (nearest used).
    approximated: usize,
    /// Existing hot loops that give way to a hot cue in the same slot.
    loops_replaced: usize,
}

/// The rows OpenCrate's edits should become. Edited parts (`cues`, `loops`)
/// replace Rekordbox's; parts not edited keep Rekordbox's rows as they
/// are, except hot loops in a slot that now holds one of OpenCrate's hot cues.
/// A cue or loop without a colour keeps the colour of the existing row it
/// matches, so colours OpenCrate can't show aren't lost.
fn wanted_rows(
    cues: Option<&[crate::model::Cue]>,
    loops: Option<&[crate::model::Loop]>,
    existing: &[ExistingCue],
) -> Wanted {
    let mut approximated = 0;
    let mut pick_color = |color: &Option<crate::model::Rgb>,
                          fallback: i64,
                          same: &dyn Fn(&CueRow) -> bool| match color {
        Some(rgb) => {
            let (index, exact) = color_index(rgb);
            if !exact {
                approximated += 1;
            }
            index
        }
        None => existing
            .iter()
            .find(|e| same(&e.row))
            .map(|e| e.row.color_index)
            .unwrap_or(fallback),
    };

    let mut rows: Vec<CueRow> = match cues {
        Some(cues) => cues
            .iter()
            .filter_map(|c| {
                let kind = cue_kind(c.slot)?;
                let in_msec = c.position_ms.round().max(0.0) as i64;
                let fallback = if kind == 0 { 0 } else { DEFAULT_HOT_CUE_COLOR };
                let color_index = pick_color(&c.color, fallback, &|r: &CueRow| {
                    !r.is_loop() && r.kind == kind && r.in_msec == in_msec
                });
                Some(CueRow {
                    kind,
                    in_msec,
                    out_msec: -1,
                    color_index,
                    comment: c.name.clone(),
                })
            })
            .collect(),
        None => existing
            .iter()
            .filter(|e| !e.row.is_loop())
            .map(|e| e.row.clone())
            .collect(),
    };
    let hot_cues: std::collections::HashSet<i64> = rows
        .iter()
        .filter(|r| r.kind != 0)
        .map(|r| r.kind)
        .collect();

    let mut loops_replaced = 0;
    let loop_rows: Vec<CueRow> = match loops {
        Some(loops) => loops
            .iter()
            .filter_map(|l| {
                let in_msec = l.start_ms.round().max(0.0) as i64;
                let out_msec = l.end_ms.round() as i64;
                if out_msec <= in_msec {
                    return None;
                }
                // A hot loop keeps its pad unless a hot cue sits there;
                // then (or without a pad) it's a memory loop.
                let kind = l
                    .slot
                    .and_then(|s| cue_kind(Some(s)))
                    .filter(|k| !hot_cues.contains(k))
                    .unwrap_or(0);
                let fallback = if kind == 0 { 0 } else { DEFAULT_HOT_LOOP_COLOR };
                let color_index = pick_color(&l.color, fallback, &|r: &CueRow| {
                    r.is_loop() && r.in_msec == in_msec && r.out_msec == out_msec
                });
                Some(CueRow {
                    kind,
                    in_msec,
                    out_msec,
                    color_index,
                    comment: l.name.clone(),
                })
            })
            .collect(),
        None => existing
            .iter()
            .filter(|e| e.row.is_loop())
            .filter(|e| {
                let replaced = e.row.kind != 0 && hot_cues.contains(&e.row.kind);
                loops_replaced += usize::from(replaced);
                !replaced
            })
            .map(|e| e.row.clone())
            .collect(),
    };
    rows.extend(loop_rows);

    // One row per hot cue pad; memory cues and loops once per spot.
    let mut seen = std::collections::HashSet::new();
    rows.retain(|r| {
        seen.insert(if r.kind == 0 {
            (0, r.in_msec, r.out_msec)
        } else {
            (r.kind, -1, -1)
        })
    });
    rows.sort_by_key(|r| (r.in_msec, r.kind, r.out_msec));
    Wanted {
        rows,
        approximated,
        loops_replaced,
    }
}

/// How to turn `existing` into `wanted`, reusing rows: a hot cue or hot
/// loop keeps the row of its pad, memory cues and memory loops pair up
/// (same spot first, then in time order). Rows left over are deleted.
fn plan_ops(existing: &[ExistingCue], wanted: &[CueRow]) -> CueOps {
    let mut ops = CueOps::default();
    let mut used = vec![false; existing.len()];
    // Exact matches first, so unchanged rows stay untouched.
    let mut target: Vec<Option<usize>> = wanted
        .iter()
        .map(|w| {
            let i = existing
                .iter()
                .enumerate()
                .position(|(i, e)| !used[i] && e.row == *w)?;
            used[i] = true;
            Some(i)
        })
        .collect();
    for (w, t) in wanted.iter().zip(target.iter_mut()) {
        if t.is_some() {
            continue;
        }
        // A loop row is only reused for a loop, a cue row for a cue.
        let same_pad = |e: &ExistingCue| e.row.kind == w.kind && e.row.is_loop() == w.is_loop();
        let i = existing
            .iter()
            .enumerate()
            .position(|(i, e)| !used[i] && same_pad(e) && e.row.in_msec == w.in_msec)
            .or_else(|| {
                existing
                    .iter()
                    .enumerate()
                    .position(|(i, e)| !used[i] && same_pad(e))
            });
        if let Some(i) = i {
            used[i] = true;
            *t = Some(i);
        }
    }
    for (w, t) in wanted.iter().zip(&target) {
        match t {
            Some(i) if existing[*i].row == *w => {}
            Some(i) => ops.update.push((existing[*i].id.clone(), w.clone())),
            None => ops.insert.push(w.clone()),
        }
    }
    for (i, e) in existing.iter().enumerate() {
        if !used[i] {
            ops.delete.push(e.id.clone());
        }
    }
    ops
}

/// Summary and per-track operations for saving `edits`. Read-only.
fn compute_cue_edits(
    conn: &Connection,
    share: &Path,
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
        let mut grid_op = None;
        if let Some(grid) = edit.beatgrid.as_ref().filter(|g| !g.is_empty()) {
            match plan_grid(conn, share, id, &edit.location, grid)? {
                GridPlan::NotAnalysed => summary.grids_not_saved.push(edit.location.clone()),
                GridPlan::Same => {}
                GridPlan::Change(op) => grid_op = Some(op),
            }
        }
        if edit.cues.is_none() && edit.loops.is_none() && grid_op.is_none() {
            continue;
        }
        let existing = existing_cues(conn, id)?;
        let wanted = wanted_rows(edit.cues.as_deref(), edit.loops.as_deref(), &existing);
        let mut ops = plan_ops(&existing, &wanted.rows);
        let grid_change = if grid_op.is_some() {
            GridChange::Replaced
        } else {
            GridChange::Unchanged
        };
        ops.grid = grid_op;
        if !ops.cues_change() && ops.grid.is_none() {
            continue; // already so
        }
        let (title, uuid): (String, Option<String>) = conn.query_row(
            "SELECT COALESCE(Title, ''), UUID FROM djmdContent WHERE ID = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        summary.colors_approximated += wanted.approximated;
        let count = |rows: &mut dyn Iterator<Item = &CueRow>, hot: bool, is_loop: bool| {
            rows.filter(|r| r.is_loop() == is_loop && (is_loop || (r.kind != 0) == hot))
                .count()
        };
        let before = |hot, is_loop| count(&mut existing.iter().map(|e| &e.row), hot, is_loop);
        let after = |hot, is_loop| count(&mut wanted.rows.iter(), hot, is_loop);
        let loops_edited = edit.loops.is_some();
        summary.tracks.push(EditedTrack {
            title,
            location: edit.location.clone(),
            hot_cues_before: before(true, false),
            hot_cues_after: after(true, false),
            beatgrid: grid_change,
            memory_cues_before: before(false, false),
            memory_cues_after: after(false, false),
            loops_replaced: wanted.loops_replaced,
            loops_before: if loops_edited { before(false, true) } else { 0 },
            loops_after: if loops_edited { after(false, true) } else { 0 },
        });
        ops.content_id = id.clone();
        ops.content_uuid = uuid.unwrap_or_default();
        all_ops.push(ops);
    }
    Ok((summary, all_ops))
}

/// Preview saving OpenCrate's cue, loop and beatgrid edits into Rekordbox
/// (`master.db` and the tracks' analysis files). Read-only.
pub fn plan_cue_edits(db_path: &Path, edits: &[PerformanceEdit]) -> Result<EditsSummary> {
    let conn = open(db_path, false)?;
    check_schema(&conn)?;
    cue_schema(&conn)?;
    grid_schema(&conn)?;
    Ok(compute_cue_edits(&conn, &share_dir(db_path), edits)?.0)
}

/// The columns saving a beatgrid touches must exist.
fn grid_schema(conn: &Connection) -> Result<()> {
    for (table, cols) in [
        (
            "djmdContent",
            &["AnalysisDataPath", "AnalysisUpdated", "Length"][..],
        ),
        (
            "contentFile",
            &[
                "ContentID",
                "Path",
                "Hash",
                "Size",
                "rb_local_usn",
                "rb_local_deleted",
                "updated_at",
            ][..],
        ),
    ] {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let have: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<_, _>>()?;
        if let Some(c) = cols.iter().find(|c| !have.iter().any(|h| h == *c)) {
            return Err(Error::Unsupported(format!(
                "this Rekordbox database has an unexpected layout ({table}.{c} is missing); OpenCrate won't write to it"
            )));
        }
    }
    Ok(())
}

/// Back up the analysis files about to change into the backup's `anlz`
/// folder (listed in `anlz.json`, which [`backup::restore`] also puts
/// back). A file already in the list keeps its first copy: that one
/// matches the database backup.
fn backup_anlz(
    proof: &BackupProof,
    files: &[&AnlzWrite],
) -> Result<Vec<backup::files::FileSnapshot>> {
    use backup::files::{self, FileSnapshot, Mode};
    let dir = proof.dir().join("anlz");
    let list_path = proof.dir().join(backup::ANLZ_LIST);
    let mut list: Vec<FileSnapshot> = std::fs::read(&list_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut taken = Vec::new();
    for (i, w) in files.iter().enumerate() {
        if let Some(s) = list.iter().find(|s| s.original == w.file) {
            taken.push(s.clone());
            continue;
        }
        let name = format!(
            "{}-{}",
            list.len() + i,
            w.file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        let snap = files::snapshot(&w.file, &dir, &name, Mode::Full)?;
        taken.push(snap.clone());
        list.push(snap);
    }
    backup::write_atomically(&list_path, &serde_json::to_vec_pretty(&list)?)?;
    Ok(taken)
}

fn md5_hex(bytes: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The database side of saving a grid, as Rekordbox does it: each
/// rewritten file's `contentFile` checksum and size, and the track's
/// `AnalysisUpdated` count.
fn write_grid_rows(
    tx: &Transaction<'_>,
    content_id: &str,
    grid: &GridOp,
    counter: &mut Counter,
    now: &str,
) -> Result<()> {
    for w in &grid.files {
        let n = tx.execute(
            "UPDATE contentFile SET Hash = ?1, Size = ?2, rb_local_usn = ?3, updated_at = ?4 \
             WHERE ContentID = ?5 AND Path = ?6 AND rb_local_deleted = 0",
            params![
                md5_hex(&w.bytes),
                w.bytes.len() as i64,
                counter.next(),
                now,
                content_id,
                w.db_path
            ],
        )?;
        if n != 1 {
            return Err(Error::Unsupported(format!(
                "Rekordbox has no record of {}; not saving the grid",
                w.db_path
            )));
        }
    }
    let n = tx.execute(
        "UPDATE djmdContent SET AnalysisUpdated = CAST(COALESCE(AnalysisUpdated, '0') AS INTEGER) + ?1, \
         rb_local_usn = ?2, updated_at = ?3 WHERE ID = ?4 AND rb_local_deleted = 0",
        params![grid.files.len() as i64, counter.next(), now, content_id],
    )?;
    if n != 1 {
        return Err(Error::Unsupported(format!(
            "track {content_id} couldn't be updated in Rekordbox"
        )));
    }
    Ok(())
}

/// Put analysis files back from their backups (best effort; says which
/// couldn't be restored).
fn restore_anlz(snaps: &[backup::files::FileSnapshot]) -> Option<String> {
    let failed: Vec<String> = snaps
        .iter()
        .filter(|s| backup::files::restore(s).is_err())
        .map(|s| s.original.display().to_string())
        .collect();
    (!failed.is_empty()).then(|| failed.join(", "))
}

/// Save the cue, loop and beatgrid edits of the `selected` files (grids
/// go into the tracks' analysis files, which are backed up with the
/// database), after the user previewed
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
    let share = share_dir(db_path);
    let mut conn = open(db_path, true)?;
    check_schema(&conn)?;
    cue_schema(&conn)?;
    grid_schema(&conn)?;
    let now = timestamp();
    let written;
    // Analysis files backed up (and so restorable) before they change.
    let mut anlz_backups = Vec::new();
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (summary, all_ops) = compute_cue_edits(&tx, &share, edits)?;
        if &summary != expected {
            return Err(Error::Unsupported(
                "Rekordbox's library changed since the preview; please preview again".into(),
            ));
        }
        let grid_files: Vec<&AnlzWrite> = summary
            .tracks
            .iter()
            .zip(&all_ops)
            .filter(|(t, _)| selected.contains(t.location.as_str()))
            .filter_map(|(_, ops)| ops.grid.as_ref())
            .flat_map(|g| &g.files)
            .collect();
        if !grid_files.is_empty() {
            anlz_backups = backup_anlz(proof, &grid_files)?;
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
            if let Some(grid) = &ops.grid {
                write_grid_rows(&tx, &ops.content_id, grid, &mut counter, &now)?;
            }
            if ops.cues_change() {
                write_cue_ops(&tx, ops, &mut counter, &now)?;
            }
            kept.push(t.clone());
        }
        tx.execute(
            "UPDATE agentRegistry SET int_1 = ?1 WHERE registry_id = 'localUpdateCount'",
            [counter.0],
        )?;
        // The analysis files go last, just before the commit: if one can't
        // be written, the ones already written are put back and the
        // database isn't changed (the transaction rolls back).
        for w in &grid_files {
            if let Err(e) = backup::write_atomically(&w.file, &w.bytes) {
                let not_restored = restore_anlz(&anlz_backups);
                return Err(Error::BackupVerification(match not_restored {
                    None => format!(
                        "couldn't write {} ({e}); nothing was changed",
                        w.file.display()
                    ),
                    Some(f) => format!(
                        "couldn't write {} ({e}); restoring {f} FAILED - restore it from Backups",
                        w.file.display()
                    ),
                }));
            }
        }
        if let Err(e) = tx.commit() {
            restore_anlz(&anlz_backups);
            return Err(e.into());
        }
        written = EditsSummary {
            tracks: kept,
            ..summary
        };
    }

    // Verify: database intact, and every saved track now reads as wanted.
    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        restore_anlz(&anlz_backups);
        return Err(restore(format!(
            "integrity check failed after writing ({check})"
        )));
    }
    let saved: Vec<PerformanceEdit> = edits
        .iter()
        .filter(|e| written.tracks.iter().any(|t| t.location == e.location))
        .cloned()
        .collect();
    let (after, _) = compute_cue_edits(&conn, &share, &saved)?;
    let grids_ok = anlz_backups.iter().all(|s| {
        std::fs::read(&s.original).is_ok_and(|b| {
            conn.query_row(
                "SELECT COUNT(*) FROM contentFile WHERE Hash = ?1 AND Size = ?2 AND rb_local_deleted = 0",
                params![md5_hex(&b), b.len() as i64],
                |r| r.get::<_, i64>(0),
            )
            .is_ok_and(|n| n >= 1)
        })
    });
    if !after.tracks.is_empty() || !grids_ok {
        let title = after
            .tracks
            .first()
            .map_or("a track", |t| t.title.as_str())
            .to_string();
        drop(conn);
        restore_anlz(&anlz_backups);
        return Err(restore(format!(
            "the cues or grid of {title} didn't read back as written"
        )));
    }
    Ok(written)
}

/// `OutFrame` (1/150 s, like `InFrame`); 0 for a plain cue.
fn out_frame(row: &CueRow) -> i64 {
    if row.is_loop() {
        row.out_msec * 150 / 1000
    } else {
        0
    }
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
            "UPDATE djmdCue SET Kind = ?1, InMsec = ?2, InFrame = ?3, OutMsec = ?4, OutFrame = ?5, \
             ColorTableIndex = ?6, Comment = ?7, rb_local_usn = ?8, updated_at = ?9 \
             WHERE ID = ?10 AND rb_local_deleted = 0",
            params![
                row.kind,
                row.in_msec,
                row.in_msec * 150 / 1000,
                row.out_msec,
                out_frame(row),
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
             VALUES (?1, ?2, ?3, ?4, 0, 0, ?12, ?13, 0, 0, ?5, 255, ?6, 0, ?7, 0, 0, NULL, NULL, ?8, ?9, \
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
                now,
                row.out_msec,
                out_frame(row)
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
                out_msec: if is_loop { ms + 2000 } else { -1 },
                color_index: 22,
                comment: String::new(),
            },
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
    fn lp(slot: Option<u8>, ms: f64) -> crate::model::Loop {
        crate::model::Loop {
            slot,
            start_ms: ms,
            end_ms: ms + 2000.0,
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
        let cues = [
            cue(Some(0), 1500.0),
            cue(Some(3), 2000.0),
            cue(None, 500.0),
            cue(None, 700.0),
        ];
        let want = wanted_rows(Some(&cues), None, &have);
        assert_eq!(want.approximated, 0);
        assert_eq!(want.loops_replaced, 1);
        let ops = plan_ops(&have, &want.rows);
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
        let have = vec![
            existing("a", 1, 1000, false),
            existing("m", 0, 500, false),
            existing("x", 0, 9000, true),
        ];
        let want = wanted_rows(Some(&[cue(Some(0), 1000.0), cue(None, 500.0)]), None, &have);
        let ops = plan_ops(&have, &want.rows);
        assert!(ops.update.is_empty() && ops.insert.is_empty() && ops.delete.is_empty());
        // Loops edited to what's there: also nothing to write.
        let want = wanted_rows(None, Some(&[lp(None, 9000.0)]), &have);
        let ops = plan_ops(&have, &want.rows);
        assert!(ops.update.is_empty() && ops.insert.is_empty() && ops.delete.is_empty());
    }

    #[test]
    fn edited_loops_replace_rekordbox_loops_and_keep_cues() {
        let have = vec![
            existing("a", 1, 1000, false), // hot cue A: kept (cues not edited)
            existing("l", 5, 8000, true),  // hot loop D: moves
            existing("x", 0, 9000, true),  // memory loop: removed
        ];
        let loops = [
            lp(Some(3), 8500.0), // hot loop D
            lp(Some(0), 4000.0), // pad A has a hot cue: memory loop
        ];
        let want = wanted_rows(None, Some(&loops), &have);
        let kinds: Vec<_> = want
            .rows
            .iter()
            .map(|r| (r.kind, r.in_msec, r.out_msec))
            .collect();
        assert_eq!(kinds, [(1, 1000, -1), (0, 4000, 6000), (5, 8500, 10500)]);
        let ops = plan_ops(&have, &want.rows);
        assert_eq!(ops.update.len(), 2, "{:?}", ops.update); // D moves, memory loop reused
        assert!(ops.insert.is_empty());
        assert!(ops.delete.is_empty());
        // Moved: no existing loop to take the colour from: Rekordbox's default.
        assert_eq!(
            want.rows.iter().find(|r| r.kind == 5).unwrap().color_index,
            DEFAULT_HOT_LOOP_COLOR
        );
    }

    #[test]
    fn other_colours_get_the_nearest_rekordbox_colour() {
        let rgb = |r, g, b| Some(crate::model::Rgb { r, g, b });
        let mut red = cue(Some(1), 100.0);
        red.color = rgb(230, 40, 40);
        let mut green = cue(Some(2), 200.0);
        green.color = rgb(40, 226, 20);
        let mut player_blue = cue(Some(3), 300.0);
        player_blue.color = rgb(0, 112, 255);
        let want = wanted_rows(Some(&[red, green, player_blue]), None, &[]);
        assert_eq!(want.approximated, 1, "only red isn't exact");
        let colors: Vec<i64> = want.rows.iter().map(|w| w.color_index).collect();
        // Old red (230, 40, 40) is nearest to Rekordbox's 45 (255, 0, 69).
        assert_eq!(colors, [45, 22, 5]);
    }
}
