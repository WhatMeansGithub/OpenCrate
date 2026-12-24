//! Pointing songs of OpenCrate's own library at a converted file.
//!
//! One transaction: either every switch is made or none. A song keeps its
//! id, so everything keyed by that id (cues, loops, beatgrid, playlist
//! entries, own analysis, DJ data versions and the version choice, remote
//! ids, links to other libraries) carries over untouched.
//!
//! What is keyed by file location instead:
//! - `tracks.location` (changed here, with the file facts that describe it);
//! - `track_edits` (cues/loops/grid edited in OpenCrate's player, per file):
//!   copied to the new location, not moved, because a Rekordbox or Engine
//!   track in another source may still point at the old file;
//! - `track_links.location` belongs to *other* libraries' tracks (their own
//!   paths), so it is left alone; `linked_tracks` and the baselines key on
//!   ids; the sync identity code (`sync::identity`) matches by path only
//!   when a library is next read, which then sees the new path;
//! - `outbox.payload` may hold a location of a change still waiting for
//!   another library; it is not rewritten (the change names the old file,
//!   which still exists, so it applies to the old file's entry there).

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::Library;
use crate::Result;
use crate::convert::relink::{FileSwitch, SwitchReport};

/// What a song's row held before it was switched, to put back on undo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnSwitchUndo {
    pub track_id: i64,
    pub old_location: String,
    pub new_location: String,
    pub file_kind: String,
    pub bitrate_kbps: Option<i64>,
    pub sample_rate_hz: Option<i64>,
    pub file_size_bytes: Option<i64>,
    /// A `track_edits` row was copied to the new location (undo removes it).
    pub edits_copied: bool,
}

impl Library {
    /// Point own songs at their converted files. Returns the report and what
    /// is needed to undo it ([`Library::own_restore_switched`]).
    pub fn own_switch_files(
        &mut self,
        switches: &[FileSwitch],
    ) -> Result<(SwitchReport, Vec<OwnSwitchUndo>)> {
        let mut report = SwitchReport::default();
        let mut undo = Vec::new();
        let tx = self.conn.transaction()?;
        for s in switches {
            let skip = |report: &mut SwitchReport, why: &str| {
                report.skipped.push((s.old_location.clone(), why.into()));
            };
            if s.old_location == s.new_location {
                skip(&mut report, "the new file is the same as the old one");
                continue;
            }
            type Row = (i64, String, Option<i64>, Option<i64>, Option<i64>);
            let old: Option<Row> = tx
                .query_row(
                    "SELECT t.id, t.file_kind, t.bitrate_kbps, t.sample_rate_hz, t.file_size_bytes
                     FROM tracks t JOIN sources src ON src.id = t.source_id
                     WHERE src.kind = 'opencrate' AND t.location = ?1",
                    [&s.old_location],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let Some((id, file_kind, bitrate, rate, size)) = old else {
                skip(&mut report, "not in OpenCrate's library");
                continue;
            };
            let taken: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks t JOIN sources src ON src.id = t.source_id
                 WHERE src.kind = 'opencrate' AND t.location = ?1)",
                [&s.new_location],
                |r| r.get(0),
            )?;
            if taken {
                skip(&mut report, "the new file already belongs to another song");
                continue;
            }
            tx.execute(
                "UPDATE tracks SET location = ?1, file_kind = ?2,
                        bitrate_kbps = ?3, sample_rate_hz = ?4, file_size_bytes = ?5
                 WHERE id = ?6",
                params![
                    s.new_location,
                    s.new_format.extension().to_uppercase(),
                    s.bitrate_kbps,
                    s.sample_rate_hz,
                    i64::try_from(s.size_bytes).unwrap_or(i64::MAX),
                    id
                ],
            )?;
            // Player edits belong to the file: copy them to the new one
            // (unless it already has its own).
            let copied = tx.execute(
                "INSERT OR IGNORE INTO track_edits (location, cues, beatgrid, updated_at, loops)
                 SELECT ?1, cues, beatgrid, updated_at, loops FROM track_edits WHERE location = ?2",
                params![s.new_location, s.old_location],
            )?;
            // Tags follow the file (they are keyed by its location).
            super::tags::move_tags_in(&tx, &[(s.old_location.clone(), s.new_location.clone())])?;
            undo.push(OwnSwitchUndo {
                track_id: id,
                old_location: s.old_location.clone(),
                new_location: s.new_location.clone(),
                file_kind,
                bitrate_kbps: bitrate,
                sample_rate_hz: rate,
                file_size_bytes: size,
                edits_copied: copied > 0,
            });
            report.switched += 1;
        }
        super::own::refresh_keys(&tx)?;
        tx.commit()?;
        log::info!(
            "OpenCrate library: {} songs switched to converted files, {} skipped",
            report.switched,
            report.skipped.len()
        );
        Ok((report, undo))
    }

    /// Reverse [`Library::own_switch_files`]: the old location and file
    /// facts come back. Songs no longer at the switched location (changed
    /// since) or whose old location is now taken are left alone. Returns how
    /// many songs were restored.
    pub fn own_restore_switched(&mut self, undo: &[OwnSwitchUndo]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut restored = 0;
        for u in undo {
            let taken: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks t JOIN sources src ON src.id = t.source_id
                 WHERE src.kind = 'opencrate' AND t.location = ?1)",
                [&u.old_location],
                |r| r.get(0),
            )?;
            if taken {
                continue;
            }
            let n = tx.execute(
                "UPDATE tracks SET location = ?1, file_kind = ?2,
                        bitrate_kbps = ?3, sample_rate_hz = ?4, file_size_bytes = ?5
                 WHERE id = ?6 AND location = ?7",
                params![
                    u.old_location,
                    u.file_kind,
                    u.bitrate_kbps,
                    u.sample_rate_hz,
                    u.file_size_bytes,
                    u.track_id,
                    u.new_location
                ],
            )?;
            if n > 0 {
                super::tags::move_tags_in(
                    &tx,
                    &[(u.new_location.clone(), u.old_location.clone())],
                )?;
                if u.edits_copied {
                    tx.execute(
                        "DELETE FROM track_edits WHERE location = ?1",
                        [&u.new_location],
                    )?;
                }
                restored += n;
            }
        }
        super::own::refresh_keys(&tx)?;
        tx.commit()?;
        log::info!("OpenCrate library: {restored} songs switched back to their old files");
        Ok(restored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::ffmpeg::Format;
    use crate::model::Track;

    fn track(path: &str) -> Track {
        Track {
            location: path.into(),
            title: "T".into(),
            file_kind: "MP3".into(),
            bitrate_kbps: Some(320),
            ..Track::default()
        }
    }

    fn switch(old: &str, new: &str) -> FileSwitch {
        FileSwitch {
            old_location: old.into(),
            new_location: new.into(),
            old_format: Some(Format::Mp3),
            new_format: Format::Flac,
            bitrate_kbps: None,
            sample_rate_hz: Some(44100),
            bit_depth: Some(16),
            size_bytes: 1234,
            old_mp3: None,
            new_mp3: None,
        }
    }

    fn count(lib: &Library, sql: &str) -> i64 {
        lib.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn row(lib: &Library, id: i64) -> (String, String, Option<i64>, Option<i64>) {
        lib.conn
            .query_row(
                "SELECT location, file_kind, bitrate_kbps, file_size_bytes FROM tracks WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
    }

    #[test]
    fn switch_keeps_cues_and_playlists_and_undo_restores() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3")], Some("P")).unwrap();
        let id = lib.own_track_ids(&["/m/a.mp3".into()]).unwrap()[0];
        lib.conn
            .execute(
                "INSERT INTO cues (track_id, slot, position_ms) VALUES (?1, 0, 1000)",
                [id],
            )
            .unwrap();
        lib.conn
            .execute(
                "INSERT INTO track_edits (location, cues, updated_at) VALUES ('/m/a.mp3', '[]', 'x')",
                [],
            )
            .unwrap();

        let (rep, undo) = lib
            .own_switch_files(&[switch("/m/a.mp3", "/m/a.flac")])
            .unwrap();
        assert_eq!(rep.switched, 1);
        assert!(rep.skipped.is_empty());
        let (loc, kind, br, size) = row(&lib, id);
        assert_eq!(
            (loc.as_str(), kind.as_str(), br, size),
            ("/m/a.flac", "FLAC", None, Some(1234))
        );
        assert_eq!(
            count(&lib, "SELECT COUNT(*) FROM cues WHERE track_id = 1"),
            1
        );
        assert_eq!(count(&lib, "SELECT COUNT(*) FROM playlist_tracks"), 1);
        assert_eq!(
            count(
                &lib,
                "SELECT COUNT(*) FROM track_edits WHERE location = '/m/a.flac'"
            ),
            1
        );
        assert!(lib.own_has_location("/m/a.flac").unwrap());
        assert!(!lib.own_has_location("/m/a.mp3").unwrap());

        assert_eq!(lib.own_restore_switched(&undo).unwrap(), 1);
        let (loc, kind, br, _) = row(&lib, id);
        assert_eq!(
            (loc.as_str(), kind.as_str(), br),
            ("/m/a.mp3", "MP3", Some(320))
        );
        assert_eq!(
            count(
                &lib,
                "SELECT COUNT(*) FROM track_edits WHERE location = '/m/a.flac'"
            ),
            0
        );
        assert_eq!(count(&lib, "SELECT COUNT(*) FROM cues"), 1);
    }

    /// Playlist edits find a song by its file, also after that file changed.
    #[test]
    fn switched_songs_can_still_be_added_to_and_removed_from_playlists() {
        use crate::convert::PathEdit;
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3")], None).unwrap();
        lib.own_add(&[], Some("P")).unwrap();
        let add = |path: &str| PathEdit::AddTracks {
            path: "P".into(),
            locations: vec![path.into()],
        };
        let remove = |path: &str| PathEdit::RemoveTracks {
            path: "P".into(),
            locations: vec![path.into()],
        };
        let in_list = |lib: &Library| count(lib, "SELECT COUNT(*) FROM playlist_tracks");

        let (_, undo) = lib
            .own_switch_files(&[switch("/m/a.mp3", "/m/a.flac")])
            .unwrap();
        lib.own_apply_path_edits(&[add("/m/a.flac")]).unwrap();
        assert_eq!(in_list(&lib), 1);
        lib.own_apply_path_edits(&[remove("/m/a.flac")]).unwrap();
        assert_eq!(in_list(&lib), 0);

        lib.own_restore_switched(&undo).unwrap();
        lib.own_apply_path_edits(&[add("/m/a.mp3")]).unwrap();
        assert_eq!(in_list(&lib), 1);
    }

    #[test]
    fn opening_the_library_repairs_keys_that_fell_behind() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("krate.db");
        let mut lib = Library::open(&db).unwrap();
        lib.own_add(&[track("/m/a.mp3")], None).unwrap();
        // As a conversion by 0.1.32 left it: new location, old key.
        lib.conn
            .execute("UPDATE tracks SET location = '/m/A.aiff'", [])
            .unwrap();
        drop(lib);
        let lib = Library::open(&db).unwrap();
        assert_eq!(
            count(
                &lib,
                "SELECT COUNT(*) FROM tracks WHERE source_track_id = '/m/a.aiff'"
            ),
            1
        );
    }

    #[test]
    fn missing_and_duplicate_targets_are_skipped() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3"), track("/m/b.flac")], None)
            .unwrap();
        let (rep, undo) = lib
            .own_switch_files(&[
                switch("/m/a.mp3", "/m/b.flac"),
                switch("/m/none.mp3", "/m/none.flac"),
            ])
            .unwrap();
        assert_eq!(rep.switched, 0);
        assert_eq!(rep.skipped.len(), 2);
        assert!(undo.is_empty());
        assert!(lib.own_has_location("/m/a.mp3").unwrap());
    }
}

#[cfg(test)]
mod track_refs_tests {
    use super::*;
    use crate::model::Track;

    #[test]
    fn track_refs_lists_everything_or_a_playlist() {
        let mut lib = Library::open_in_memory().unwrap();
        let t = |p: &str| Track {
            location: p.into(),
            title: "T".into(),
            ..Track::default()
        };
        lib.own_add(&[t("/m/a.wav"), t("/m/b.wav")], Some("P"))
            .unwrap();
        lib.own_add(&[t("/m/c.wav")], None).unwrap();
        assert_eq!(lib.track_refs(None, None).unwrap().len(), 3);
        let src = lib.own_source().unwrap().id;
        assert_eq!(lib.track_refs(Some(src), None).unwrap().len(), 3);
        let pid: i64 = lib
            .conn
            .query_row("SELECT id FROM playlists WHERE name = 'P'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(lib.track_refs(None, Some(pid)).unwrap().len(), 2);
    }

    #[test]
    fn own_add_reports_only_the_new_ids() {
        let mut lib = Library::open_in_memory().unwrap();
        let t = |p: &str| Track {
            location: p.into(),
            title: "T".into(),
            ..Track::default()
        };
        let first = lib.own_add(&[t("/m/a.flac")], None).unwrap();
        assert_eq!(first.new_ids.len(), 1);
        let second = lib
            .own_add(&[t("/m/a.flac"), t("/m/b.flac")], None)
            .unwrap();
        assert_eq!(second.already_there, 1);
        assert_eq!(second.new_ids.len(), 1);
        assert_ne!(second.new_ids[0], first.new_ids[0]);
    }
}
