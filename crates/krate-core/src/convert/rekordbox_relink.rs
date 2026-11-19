//! Switching tracks to a converted file (see [`super::relink`]) in
//! Rekordbox's `master.db`.
//!
//! Written like a Rekordbox track edit (see `rekordbox_db::update_ratings`):
//! only changed columns, `rb_local_usn` from `agentRegistry.localUpdateCount`,
//! `TrackInfoUpdated` + 1, `updated_at`. The columns that describe the file
//! are updated: `FolderPath`, `FileNameL`, `FileType`, `BitRate`,
//! `SampleRate`, `BitDepth`, `FileSize` (and `OrgFolderPath` when the column
//! exists and held the old path). Cues, loops, playlists, ratings and the
//! analysis files are not touched: positions are in milliseconds and don't
//! change with the container. `FileNameS` stays as it is (OpenCrate and
//! Rekordbox leave it empty).

use std::path::Path;

use rusqlite::{Connection, params};

use super::rekordbox_db::{Counter, check_schema, content_ids, open, path_key, timestamp};
use super::relink::{FileSwitch, SwitchReport};
use crate::audio::ffmpeg::Format;
use crate::backup::{self, BackupProof, Target};
use crate::{Error, Result};

/// Rekordbox's `FileType` numbers (same as the reader's labels).
fn file_type(format: Format) -> i64 {
    match format {
        Format::Mp3 => 1,
        Format::Alac | Format::Aac => 4,
        Format::Flac => 5,
        Format::Wav => 11,
        Format::Aiff => 12,
    }
}

/// Rekordbox keeps `/` in paths on both systems.
fn rb_path(location: &str) -> String {
    location.replace('\\', "/")
}

/// The file facts of one track as stored.
#[derive(Debug, PartialEq)]
struct Facts {
    folder_path: String,
    file_name: String,
    file_type: i64,
    bit_rate: i64,
    sample_rate: i64,
    bit_depth: i64,
    file_size: i64,
}

fn wanted(s: &FileSwitch) -> Facts {
    let path = rb_path(&s.new_location);
    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
    Facts {
        folder_path: path,
        file_name: name,
        file_type: file_type(s.new_format),
        bit_rate: s.bitrate_kbps.map_or(0, i64::from),
        sample_rate: s.sample_rate_hz.map_or(0, i64::from),
        bit_depth: s.bit_depth.map_or(0, i64::from),
        file_size: i64::try_from(s.size_bytes).unwrap_or(i64::MAX),
    }
}

fn read_facts(conn: &Connection, id: &str) -> Result<Facts> {
    Ok(conn.query_row(
        "SELECT COALESCE(FolderPath, ''), COALESCE(FileNameL, ''), COALESCE(FileType, 0), \
         COALESCE(BitRate, 0), COALESCE(SampleRate, 0), COALESCE(BitDepth, 0), \
         COALESCE(FileSize, 0) FROM djmdContent WHERE ID = ?1",
        [id],
        |r| {
            Ok(Facts {
                folder_path: r.get(0)?,
                file_name: r.get(1)?,
                file_type: r.get(2)?,
                bit_rate: r.get(3)?,
                sample_rate: r.get(4)?,
                bit_depth: r.get(5)?,
                file_size: r.get(6)?,
            })
        },
    )?)
}

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(names.iter().any(|n| n == column))
}

/// Point Rekordbox tracks at their converted files. Tracks are matched by
/// the old location; unknown ones, and ones whose new location is already
/// another track, are skipped with a reason. Same safety as
/// `rekordbox_db::update_ratings`: backup proof, Rekordbox closed, one
/// transaction, integrity check and read-back, backup restored on failure.
pub fn switch_files(
    db_path: &Path,
    switches: &[FileSwitch],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<SwitchReport> {
    proof.covers(&Target::RekordboxDb {
        db_path: db_path.to_path_buf(),
    })?;
    if crate::parsers::rekordbox_db::is_rekordbox_running() {
        return Err(Error::AppRunning("Rekordbox".into()));
    }
    let mut conn = open(db_path, true)?;
    check_schema(&conn)?;
    for column in [
        "FileNameL",
        "FileType",
        "BitRate",
        "SampleRate",
        "BitDepth",
        "FileSize",
    ] {
        if !has_column(&conn, "djmdContent", column)? {
            return Err(Error::Unsupported(format!(
                "this Rekordbox database has an unexpected layout (djmdContent.{column} is missing); OpenCrate won't write to it"
            )));
        }
    }
    let has_org = has_column(&conn, "djmdContent", "OrgFolderPath")?;
    let mut ids = content_ids(&conn)?;
    let now = timestamp();
    let mut report = SwitchReport::default();
    let mut written: Vec<(String, Facts)> = Vec::new();
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut counter = Counter(tx.query_row(
            "SELECT COALESCE(int_1, 0) FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
            [],
            |r| r.get(0),
        )?);
        for s in switches {
            let old_key = path_key(&s.old_location);
            let new_key = path_key(&s.new_location);
            let Some(id) = ids.get(&old_key).cloned() else {
                report
                    .skipped
                    .push((s.old_location.clone(), "not in Rekordbox's library".into()));
                continue;
            };
            if old_key != new_key && ids.contains_key(&new_key) {
                report.skipped.push((
                    s.old_location.clone(),
                    "the converted file is already another track in Rekordbox".into(),
                ));
                continue;
            }
            let want = wanted(s);
            let have = read_facts(&tx, &id)?;
            if have == want {
                report
                    .skipped
                    .push((s.old_location.clone(), "already points at this file".into()));
                continue;
            }
            let usn = counter.next();
            let n = tx.execute(
                "UPDATE djmdContent SET FolderPath = ?1, FileNameL = ?2, FileType = ?3, \
                 BitRate = ?4, SampleRate = ?5, BitDepth = ?6, FileSize = ?7, \
                 TrackInfoUpdated = CAST(COALESCE(TrackInfoUpdated, '0') AS INTEGER) + 1, \
                 rb_local_usn = ?8, updated_at = ?9 WHERE ID = ?10 AND rb_local_deleted = 0",
                params![
                    want.folder_path,
                    want.file_name,
                    want.file_type,
                    want.bit_rate,
                    want.sample_rate,
                    want.bit_depth,
                    want.file_size,
                    usn,
                    now,
                    id
                ],
            )?;
            if n != 1 {
                return Err(Error::Unsupported(format!(
                    "track {id} couldn't be updated in Rekordbox"
                )));
            }
            if has_org {
                tx.execute(
                    "UPDATE djmdContent SET OrgFolderPath = ?1 WHERE ID = ?2 AND OrgFolderPath = ?3",
                    params![want.folder_path, id, have.folder_path],
                )?;
            }
            ids.remove(&old_key);
            ids.insert(new_key, id.clone());
            written.push((id, want));
            report.switched += 1;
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
            .find(|(id, want)| read_facts(&conn, id).ok().as_ref() != Some(want))
            .map(|(id, _)| format!("a file path didn't read back as written (track {id})"))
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
    for (id, want) in &written {
        log::info!("Rekordbox track {id}: now points at {}", want.folder_path);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(db: &Path) -> Connection {
        let conn = Connection::open(db).unwrap();
        let key: String = "513ge593d49928d46ggb9ggc9d8e:4254c85:f8e426eg8b92843b2gg547195:8"
            .bytes()
            .map(|b| (b - 1) as char)
            .collect();
        conn.pragma_update(None, "key", &key).unwrap();
        conn
    }

    fn switch(old: &str, new: &str) -> FileSwitch {
        FileSwitch {
            old_location: old.into(),
            new_location: new.into(),
            old_format: Some(Format::Flac),
            new_format: Format::Mp3,
            bitrate_kbps: Some(320),
            sample_rate_hz: Some(44100),
            bit_depth: None,
            size_bytes: 9_000_000,
            old_mp3: None,
            new_mp3: None,
        }
    }

    #[test]
    fn maps_formats_and_facts() {
        assert_eq!(file_type(Format::Mp3), 1);
        assert_eq!(file_type(Format::Aac), 4);
        assert_eq!(file_type(Format::Alac), 4);
        assert_eq!(file_type(Format::Flac), 5);
        assert_eq!(file_type(Format::Wav), 11);
        assert_eq!(file_type(Format::Aiff), 12);
        let w = wanted(&switch("C:\\a\\x.flac", "C:\\a\\x.mp3"));
        assert_eq!(w.folder_path, "C:/a/x.mp3");
        assert_eq!(w.file_name, "x.mp3");
        assert_eq!((w.bit_rate, w.bit_depth, w.file_size), (320, 0, 9_000_000));
    }

    /// Switches one track in a synthetic database. Rekordbox isn't running
    /// in CI; skip when it is, as the writer would refuse.
    #[test]
    fn switches_one_track_in_a_synthetic_database() {
        if crate::parsers::rekordbox_db::is_rekordbox_running() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("master.db");
        {
            let c = raw(&db);
            c.execute_batch(
                "CREATE TABLE djmdContent (ID TEXT, FolderPath TEXT, FileNameL TEXT, FileType INTEGER, \
                   BitRate INTEGER, SampleRate INTEGER, BitDepth INTEGER, FileSize INTEGER, Title TEXT, \
                   ArtistID TEXT, AlbumID TEXT, GenreID TEXT, LabelID TEXT, RemixerID TEXT, Commnt TEXT, \
                   TrackInfoUpdated INTEGER, rb_local_deleted INTEGER, rb_local_usn INTEGER, updated_at TEXT);
                 CREATE TABLE djmdArtist (ID TEXT, Name TEXT, UUID TEXT, rb_local_deleted INTEGER, rb_local_usn INTEGER, created_at TEXT, updated_at TEXT);
                 CREATE TABLE djmdGenre (ID TEXT, Name TEXT, UUID TEXT, rb_local_deleted INTEGER, rb_local_usn INTEGER, created_at TEXT, updated_at TEXT);
                 CREATE TABLE djmdLabel (ID TEXT, Name TEXT, UUID TEXT, rb_local_deleted INTEGER, rb_local_usn INTEGER, created_at TEXT, updated_at TEXT);
                 CREATE TABLE djmdAlbum (ID TEXT, Name TEXT, UUID TEXT, rb_local_deleted INTEGER, rb_local_usn INTEGER, created_at TEXT, updated_at TEXT);
                 CREATE TABLE agentRegistry (registry_id TEXT, int_1 INTEGER);
                 INSERT INTO agentRegistry VALUES ('localUpdateCount', 100);
                 INSERT INTO djmdContent (ID, FolderPath, FileNameL, FileType, BitRate, SampleRate, BitDepth, FileSize, TrackInfoUpdated, rb_local_deleted, rb_local_usn)
                   VALUES ('1', '/m/a.flac', 'a.flac', 5, 900, 44100, 16, 30000000, 3, 0, 5),
                          ('2', '/m/b.flac', 'b.flac', 5, 900, 44100, 16, 30000000, 0, 0, 6),
                          ('3', '/m/b.mp3', 'b.mp3', 1, 320, 44100, 0, 1, 0, 0, 7);",
            )
            .unwrap();
        }
        let backups = tmp.path().join("backups");
        let proof = backup::create(
            &Target::RekordboxDb {
                db_path: db.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        let report = switch_files(
            &db,
            &[
                switch("/M/A.flac", "/m/a.mp3"),
                switch("/m/b.flac", "/m/b.mp3"), // target exists
                switch("/m/zzz.flac", "/m/zzz.mp3"),
            ],
            &proof,
            &backups,
        )
        .unwrap();
        assert_eq!(report.switched, 1);
        assert_eq!(report.skipped.len(), 2);
        let c = raw(&db);
        let (path, name, ty, br, bd, size, info, usn): (String, String, i64, i64, i64, i64, i64, i64) = c
            .query_row(
                "SELECT FolderPath, FileNameL, FileType, BitRate, BitDepth, FileSize, TrackInfoUpdated, rb_local_usn FROM djmdContent WHERE ID = '1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
            )
            .unwrap();
        assert_eq!(
            (path.as_str(), name.as_str(), ty, br, bd, size),
            ("/m/a.mp3", "a.mp3", 1, 320, 0, 9_000_000)
        );
        assert_eq!((info, usn), (4, 101));
        let counter: i64 = c
            .query_row("SELECT int_1 FROM agentRegistry", [], |r| r.get(0))
            .unwrap();
        assert_eq!(counter, 101);
        let untouched: String = c
            .query_row(
                "SELECT FolderPath FROM djmdContent WHERE ID = '2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(untouched, "/m/b.flac");
    }

    /// Against a COPY of a real library (`KRATE_MASTER_DB` or
    /// `test-libraries/rekordbox-db/master.db`); skipped when absent.
    #[test]
    fn switches_a_track_in_a_copy_of_a_real_library() {
        if crate::parsers::rekordbox_db::is_rekordbox_running() {
            return;
        }
        let src = std::env::var_os("KRATE_MASTER_DB")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../test-libraries/rekordbox-db/master.db")
            });
        if !src.is_file() {
            eprintln!("no master.db fixture, skipping");
            return;
        }
        use crate::parsers::rekordbox_db::{self as reader, Location};
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("master.db");
        std::fs::copy(&src, &db).unwrap();
        let backups = tmp.path().join("backups");
        let lib = reader::parse(&Location::from_db_path(&db)).unwrap();
        let Some(old) = lib
            .tracks
            .iter()
            .map(|(_, t)| t.location.clone())
            .find(|l| l.to_lowercase().ends_with(".mp3"))
        else {
            return;
        };
        let new = format!("{}.converted.flac", old.trim_end_matches(".mp3"));
        let mut sw = switch(&old, &new);
        sw.new_format = Format::Flac;
        sw.bit_depth = Some(16);
        let proof = backup::create(
            &Target::RekordboxDb {
                db_path: db.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        let report = switch_files(&db, &[sw], &proof, &backups).unwrap();
        assert_eq!(report.switched, 1, "{:?}", report.skipped);
        let after = reader::parse(&Location::from_db_path(&db)).unwrap();
        let t = after
            .tracks
            .iter()
            .map(|(_, t)| t)
            .find(|t| t.location == new)
            .expect("track at the new location");
        assert_eq!(t.file_kind, "FLAC File");
        assert!(!after.tracks.iter().any(|(_, t)| t.location == old));
    }
}
