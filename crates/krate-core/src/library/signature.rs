//! Cheap answers to "has anything changed?" and "which music files are
//! there?", used by the cloud backup to decide when to back up again.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use super::Library;
use super::tags::path_key;
use crate::Result;

/// The libraries on USB sticks: not part of "the user's music" and gone
/// again when the stick is.
const STICK_KINDS: &str = "('rekordbox_usb', 'rekordbox_usb_legacy', 'engine_usb')";

fn hex(hasher: Sha256) -> String {
    let mut out = String::new();
    for byte in hasher.finalize() {
        // Writing into a String can't fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Adds one value so that different values can never give the same bytes
/// (a type tag, then the length, then the content).
fn feed(hasher: &mut Sha256, tag: u8, bytes: &[u8]) {
    hasher.update([tag]);
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

/// A digest of what is *in* OpenCrate's database file. Unlike its size and
/// modification time, it doesn't change when the database is merely opened,
/// closed or has a window position saved: settings whose key matches one of
/// `ignore_settings` (SQL `LIKE` patterns) and everything from USB stick
/// libraries are left out. Read-only.
pub fn content_signature(db: &Path, ignore_settings: &[&str]) -> Result<String> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    // One transaction, so all tables are read at the same moment.
    conn.execute_batch("BEGIN")?;
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let sticks = format!("(SELECT id FROM sources WHERE kind IN {STICK_KINDS})");
    let mut hasher = Sha256::new();
    for table in tables {
        let columns: Vec<String> = conn
            .prepare(&format!("SELECT * FROM \"{table}\" LIMIT 0"))?
            .column_names()
            .into_iter()
            .map(String::from)
            .collect();
        let has = |name: &str| columns.iter().any(|c| c == name);
        let mut wheres = Vec::new();
        let mut args: Vec<&str> = Vec::new();
        if table == "sources" {
            wheres.push(format!("id NOT IN {sticks}"));
        }
        if has("source_id") {
            wheres.push(format!("(source_id IS NULL OR source_id NOT IN {sticks})"));
        }
        if has("track_id") {
            wheres.push(format!(
                "(track_id IS NULL OR track_id NOT IN
                  (SELECT id FROM tracks WHERE source_id IN {sticks}))"
            ));
        }
        if has("playlist_id") {
            wheres.push(format!(
                "(playlist_id IS NULL OR playlist_id NOT IN
                  (SELECT id FROM playlists WHERE source_id IN {sticks}))"
            ));
        }
        if table == "settings" {
            for pattern in ignore_settings {
                wheres.push("key NOT LIKE ? ESCAPE '\\'".to_string());
                args.push(pattern);
            }
        }
        let mut sql = format!("SELECT * FROM \"{table}\"");
        if !wheres.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&wheres.join(" AND "));
        }
        feed(&mut hasher, b'T', table.as_bytes());
        let mut statement = conn.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(args))?;
        while let Some(row) = rows.next()? {
            for i in 0..columns.len() {
                match row.get_ref(i)? {
                    ValueRef::Null => feed(&mut hasher, b'n', &[]),
                    ValueRef::Integer(v) => feed(&mut hasher, b'i', &v.to_le_bytes()),
                    ValueRef::Real(v) => feed(&mut hasher, b'r', &v.to_le_bytes()),
                    ValueRef::Text(v) => feed(&mut hasher, b's', v),
                    ValueRef::Blob(v) => feed(&mut hasher, b'b', v),
                }
            }
        }
    }
    Ok(hex(hasher))
}

/// The music files of the libraries on this computer that are really there.
#[derive(Debug, Default, Clone)]
pub struct MusicFiles {
    /// Each file once, sorted.
    pub files: Vec<PathBuf>,
    pub bytes: u64,
    /// Changes when a file is added, removed, replaced or edited.
    pub signature: String,
}

fn has_icloud_placeholder(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.icloud")).exists()
}

/// Look up each of `locations` on disk (a `stat` each, nothing is opened,
/// so cloud placeholders aren't downloaded). Run it off the main thread.
pub fn music_files(locations: &[String]) -> MusicFiles {
    // A `BTreeMap` keeps the files sorted and each one once.
    let mut found = BTreeMap::new();
    for location in locations {
        let path = Path::new(location);
        if !path.is_absolute() {
            continue; // e.g. a streaming service's track
        }
        let key = path_key(location);
        if found.contains_key(&key) {
            continue;
        }
        let (size, modified) = match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => {
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                (meta.len(), modified)
            }
            // iCloud's placeholder for a file that is only online: listed,
            // so the backup can say it was left out.
            Err(_) if has_icloud_placeholder(path) => (0, 0),
            _ => continue,
        };
        found.insert(key, (path.to_path_buf(), size, modified));
    }
    let mut out = MusicFiles::default();
    let mut hasher = Sha256::new();
    for (path, size, modified) in found.into_values() {
        feed(&mut hasher, b'p', path.as_os_str().as_encoded_bytes());
        feed(&mut hasher, b'i', &size.to_le_bytes());
        feed(&mut hasher, b'i', &modified.to_le_bytes());
        out.bytes += size;
        out.files.push(path);
    }
    out.signature = hex(hasher);
    out
}

impl Library {
    /// Where the tracks of all libraries on this computer (not USB sticks)
    /// say their files are.
    pub fn music_locations(&self) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT DISTINCT t.location FROM tracks t
             JOIN sources s ON s.id = t.source_id
             WHERE s.kind NOT IN {STICK_KINDS}"
        ))?;
        let rows = statement.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signature_follows_the_content_not_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("krate.db");
        let ignore = ["window%", "cloud\\_%"];
        let mut lib = Library::open(&db).unwrap();
        lib.set_setting("theme", "dark").unwrap();
        let before = content_signature(&db, &ignore).unwrap();

        // A window position, a cloud setting and reopening don't count.
        lib.set_setting("window_state", "{}").unwrap();
        lib.set_setting("cloud_auto", "0").unwrap();
        drop(lib);
        let mut lib = Library::open(&db).unwrap();
        assert_eq!(content_signature(&db, &ignore).unwrap(), before);

        // A stick's library doesn't count either.
        lib.conn
            .execute(
                "INSERT INTO sources (kind, path, name, imported_at)
                 VALUES ('engine_usb', '/x', 'x', 0)",
                [],
            )
            .unwrap();
        assert_eq!(content_signature(&db, &ignore).unwrap(), before);

        // A real change does.
        lib.set_setting("theme", "light").unwrap();
        assert_ne!(content_signature(&db, &ignore).unwrap(), before);
    }

    #[test]
    fn music_files_are_listed_once_and_missing_ones_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("a.mp3");
        std::fs::write(&song, b"abc").unwrap();
        let location = song.display().to_string();
        let found = music_files(&[
            location.clone(),
            location,
            dir.path().join("gone.mp3").display().to_string(),
            "soundcloud:tracks:1".to_string(),
        ]);
        assert_eq!(found.files, vec![song.clone()]);
        assert_eq!(found.bytes, 3);

        std::fs::write(&song, b"abcd").unwrap();
        let changed = music_files(&[song.display().to_string()]);
        assert_ne!(changed.signature, found.signature);
    }
}
