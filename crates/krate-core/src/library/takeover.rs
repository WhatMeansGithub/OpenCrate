//! OpenCrate as the main library (docs/design/takeover.md), step 1: take a
//! library on this computer over into OpenCrate's own library. It is the
//! import of 0.1.20 plus a memory of *which* song is which: each of the
//! library's tracks is linked to its song in OpenCrate's own library, and the
//! library's own identity (Rekordbox's `DBID`, Engine DJ's uuid) is kept.
//! The library is only read; only OpenCrate's database is written.
//!
//! No baseline is recorded here: the existing Rekordbox ↔ Engine DJ sync
//! compares each library with its baseline, and recording one now would
//! hide changes it hasn't passed on yet. Baselines come with keeping the
//! libraries in step, against the song OpenCrate holds.

use rusqlite::params;
use serde::Serialize;

use super::Library;
use super::own_import::{OwnImportOptions, OwnImported};
use super::versions::VersionOrigin;
use crate::Result;
use crate::model::ParsedLibrary;
use crate::songs::{Certainty, SongIndex};
use crate::sync::{LibraryRef, identity};

/// What a takeover did.
#[derive(Debug, Default, Serialize)]
pub struct TakeoverReport {
    pub imported: OwnImported,
    /// The library's tracks now linked to a song of OpenCrate's own library.
    pub linked: usize,
    /// Tracks left unlinked, as "Artist - Title": the song isn't in
    /// OpenCrate (its file is missing), is there several times, or matches
    /// only "not for certain". Never linked silently.
    pub unlinked: Vec<String>,
}

impl Library {
    /// Take the library `parsed` (a library `lib` on this computer, with the
    /// identity `identity` if it has one) over into OpenCrate's own library:
    /// import it, then link its tracks to OpenCrate's songs and remember its
    /// identity. Safe to repeat: songs and links are only added.
    pub fn take_over(
        &mut self,
        parsed: &ParsedLibrary,
        lib: &LibraryRef,
        identity: Option<&str>,
        origin: &VersionOrigin,
        options: &OwnImportOptions,
    ) -> Result<TakeoverReport> {
        let imported = self.import_into_own(parsed, origin, options)?;
        let (linked, unlinked) = self.link_to_own(parsed, lib, identity)?;
        log::info!(
            "took over {} {}: {} songs added, {} tracks linked, {} left unlinked",
            lib.kind,
            lib.path,
            imported.added,
            linked,
            unlinked.len()
        );
        Ok(TakeoverReport {
            imported,
            linked,
            unlinked,
        })
    }

    /// Link each track of `parsed` to its song in OpenCrate's own library,
    /// and keep the library's identity. Returns how many tracks were linked
    /// and the ones that weren't.
    fn link_to_own(
        &mut self,
        parsed: &ParsedLibrary,
        lib: &LibraryRef,
        library_identity: Option<&str>,
    ) -> Result<(usize, Vec<String>)> {
        // OpenCrate's songs in the order `own_parsed` lists them, with their
        // row ids.
        let own = self.own_parsed()?;
        let source = self.own_source()?;
        let ids: Vec<i64> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM tracks WHERE source_id = ?1 ORDER BY id")?;
            stmt.query_map([source.id], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?
        };
        let index = SongIndex::new(own.tracks.iter().map(|(_, t)| t));

        // The very same file is the song, even if OpenCrate holds the same
        // recording again elsewhere (e.g. a stick's copy): that copy is
        // another song. Only when no song has this file is the content used,
        // and then only when it is certain and only one.
        let mut by_place: std::collections::HashMap<String, Vec<i64>> =
            std::collections::HashMap::new();
        for ((_, t), id) in own.tracks.iter().zip(&ids) {
            by_place
                .entry(identity::path_key(&t.location))
                .or_default()
                .push(*id);
        }
        let mut song_of: Vec<Option<i64>> = Vec::with_capacity(parsed.tracks.len());
        let mut unlinked = Vec::new();
        for (_, t) in &parsed.tracks {
            let song = match by_place
                .get(&identity::path_key(&t.location))
                .map(Vec::as_slice)
            {
                Some([id]) => Some(*id),
                Some(_) => None,
                None => index
                    .find_content(t)
                    .filter(|f| f.certainty == Certainty::Sure)
                    .and_then(|f| match f.indexes.as_slice() {
                        [i] => ids.get(*i).copied(),
                        _ => None,
                    }),
            };
            if song.is_none() {
                unlinked.push(if t.artist.is_empty() {
                    t.title.clone()
                } else {
                    format!("{} - {}", t.artist, t.title)
                });
            }
            song_of.push(song);
        }

        let tx = self.conn.transaction()?;
        let (library_id, links, _) = identity::link(&tx, lib, parsed)?;
        tx.execute(
            "UPDATE sync_libraries SET identity = COALESCE(?2, identity),
                 taken_over_at = COALESCE(taken_over_at, datetime('now'))
             WHERE id = ?1",
            params![library_id, library_identity],
        )?;
        let mut linked = 0;
        for ((track_id, _), song) in parsed.tracks.iter().zip(&song_of) {
            let (Some(song), Some(&linked_id)) = (song, links.get(track_id)) else {
                continue;
            };
            // A linked track already tied to another song keeps that tie.
            let changed = tx.execute(
                "UPDATE linked_tracks SET own_track_id = ?2
                 WHERE id = ?1 AND own_track_id IS NULL",
                params![linked_id, song],
            )?;
            let same = tx.query_row(
                "SELECT own_track_id = ?2 FROM linked_tracks WHERE id = ?1",
                params![linked_id, song],
                |r| r.get::<_, bool>(0),
            )?;
            if changed > 0 || same {
                linked += 1;
            }
        }
        tx.commit()?;
        Ok((linked, unlinked))
    }

    /// The identity kept for a library on this computer, and whether it was
    /// taken over: `(identity, taken_over_at)`.
    pub fn taken_over(&mut self, lib: &LibraryRef) -> Result<Option<(Option<String>, String)>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn
            .query_row(
                "SELECT identity, taken_over_at FROM sync_libraries
                 WHERE kind = ?1 AND path = ?2 AND taken_over_at IS NOT NULL",
                params![lib.kind, lib.path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{SourceKind, Track};
    use std::path::Path;

    fn rekordbox(dir: &Path) -> ParsedLibrary {
        let mk = |id: &str, title: &str, size: usize| {
            let path = dir.join(format!("{title}.flac"));
            std::fs::write(&path, vec![0u8; size]).unwrap();
            (
                id.to_string(),
                Track {
                    title: title.into(),
                    artist: "Artist".into(),
                    location: path.to_string_lossy().into_owned(),
                    file_size_bytes: Some(size as u64),
                    duration_ms: Some(200_000.0),
                    ..Track::default()
                },
            )
        };
        ParsedLibrary {
            tracks: vec![mk("812", "One", 1000), mk("813", "Two", 2000)],
            playlists: Vec::new(),
        }
    }

    fn origin() -> VersionOrigin {
        VersionOrigin {
            kind: SourceKind::RekordboxDb,
            key: "/rb/master.db".into(),
            label: "Rekordbox (this computer)".into(),
        }
    }

    fn options() -> OwnImportOptions {
        OwnImportOptions {
            playlists: Vec::new(),
            info: true,
            sampler: true,
        }
    }

    #[test]
    fn takeover_links_songs_and_keeps_identity() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let rb = rekordbox(dir.path());
        let me = LibraryRef::new("rekordbox_db", "/rb/master.db");

        let report = lib
            .take_over(&rb, &me, Some("1234"), &origin(), &options())
            .unwrap();
        assert_eq!(report.imported.added, 2);
        assert_eq!(report.linked, 2);
        assert!(report.unlinked.is_empty());

        let (identity, at) = lib.taken_over(&me).unwrap().unwrap();
        assert_eq!(identity.as_deref(), Some("1234"));
        assert!(!at.is_empty());

        // Each linked track points at one of OpenCrate's songs, and the
        // library's own track ids are kept.
        let rows: i64 = lib
            .conn_mut()
            .query_row(
                "SELECT count(*) FROM track_links l
                 JOIN linked_tracks k ON k.id = l.linked_id
                 WHERE l.library_track_id IN ('812', '813') AND k.own_track_id IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rows, 2);

        // Repeating adds nothing and changes no link.
        let again = lib
            .take_over(&rb, &me, None, &origin(), &options())
            .unwrap();
        assert_eq!(again.imported.added, 0);
        assert_eq!(again.linked, 2);
        let (identity, _) = lib.taken_over(&me).unwrap().unwrap();
        assert_eq!(identity.as_deref(), Some("1234"), "identity isn't lost");
    }

    #[test]
    fn the_same_file_is_the_song_even_with_a_copy_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let rb = rekordbox(dir.path());
        let me = LibraryRef::new("rekordbox_db", "/rb/master.db");
        lib.take_over(&rb, &me, None, &origin(), &options())
            .unwrap();

        // The same recording again, as a copy elsewhere (a stick's, say).
        let copy_dir = tempfile::tempdir().unwrap();
        let copy = rekordbox(copy_dir.path());
        let tracks: Vec<_> = copy.tracks.iter().map(|(_, t)| t.clone()).collect();
        lib.own_add(&tracks, None).unwrap();

        // Taking over again still links each track to its own file.
        let again = lib
            .take_over(&rb, &me, None, &origin(), &options())
            .unwrap();
        assert_eq!(again.linked, 2);
        assert!(again.unlinked.is_empty());
    }

    #[test]
    fn a_song_without_a_file_is_reported_not_linked() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let mut rb = rekordbox(dir.path());
        std::fs::remove_file(&rb.tracks[1].1.location).unwrap();
        rb.tracks[1].1.location = dir.path().join("Gone.flac").to_string_lossy().into_owned();
        let me = LibraryRef::new("rekordbox_db", "/rb/master.db");

        let report = lib
            .take_over(&rb, &me, None, &origin(), &options())
            .unwrap();
        assert_eq!(report.imported.missing_files, 1);
        assert_eq!(report.linked, 1);
        assert_eq!(report.unlinked, ["Artist - Two"]);
    }
}
