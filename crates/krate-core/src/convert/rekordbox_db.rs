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
    // Rekordbox IDs are random positive 32-bit numbers, stored as text.
    let id = loop {
        let bytes = *uuid::Uuid::new_v4().as_bytes();
        let n = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) & 0x7fff_ffff;
        if n == 0 {
            continue;
        }
        let id = n.to_string();
        let taken: bool = tx.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE ID = ?1)"),
            [&id],
            |r| r.get(0),
        )?;
        if !taken {
            break id;
        }
    };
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
