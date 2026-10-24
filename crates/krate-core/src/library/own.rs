//! OpenCrate's own library: a source (kind `opencrate`) holding tracks
//! added from files and folders and playlists made in OpenCrate. Unlike the
//! other sources it isn't read from anywhere, so it's never re-imported
//! (that would empty it): it only grows, and changes through these methods.

use rusqlite::{OptionalExtension, params};

use super::{Library, Source, read_source};
use crate::Result;
use crate::model::{SourceKind, Track};
use crate::sync::identity::path_key;

/// The single OpenCrate library's `path` (sources are unique by kind + path).
const PATH: &str = "opencrate";

/// What adding tracks did.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct OwnAdded {
    pub added: usize,
    /// Files that were already in the OpenCrate library (left as they are).
    pub already_there: usize,
    /// The playlist the tracks went into, if one was asked for.
    pub playlist_id: Option<i64>,
}

impl Library {
    /// The OpenCrate library, made on first use.
    pub fn own_source(&mut self) -> Result<Source> {
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM sources WHERE kind = ?1 AND path = ?2",
                params![SourceKind::OpenCrate.as_str(), PATH],
                |r| r.get(0),
            )
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => {
                self.conn.execute(
                    "INSERT INTO sources (kind, path, name, imported_at)
                     VALUES (?1, ?2, 'OpenCrate', unixepoch())",
                    params![SourceKind::OpenCrate.as_str(), PATH],
                )?;
                self.conn.last_insert_rowid()
            }
        };
        read_source(&self.conn, id)
    }

    /// Add `tracks` (by file: one already in the library isn't added
    /// again). With `playlist`, all of them, new or not, go into the
    /// top-level playlist of that name (made if needed; ones it already has
    /// aren't added twice). Only OpenCrate's database changes.
    pub fn own_add(&mut self, tracks: &[Track], playlist: Option<&str>) -> Result<OwnAdded> {
        let source = self.own_source()?;
        let tx = self.conn.transaction()?;
        let mut out = OwnAdded::default();
        let mut ids = Vec::with_capacity(tracks.len());
        for t in tracks {
            let key = path_key(&t.location);
            let existing: Option<i64> = tx
                .query_row(
                    "SELECT id FROM tracks WHERE source_id = ?1 AND source_track_id = ?2",
                    params![source.id, key],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = existing {
                out.already_there += 1;
                ids.push(id);
                continue;
            }
            tx.execute(
                "INSERT INTO tracks (source_id, source_track_id, title, artist, album, genre,
                    label, remixer, comment, location, file_kind, duration_ms, bpm, musical_key,
                    year, rating, play_count, bitrate_kbps, sample_rate_hz, file_size_bytes,
                    date_added)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                    ?17, ?18, ?19, ?20, ?21)",
                params![
                    source.id,
                    key,
                    t.title,
                    t.artist,
                    t.album,
                    t.genre,
                    t.label,
                    t.remixer,
                    t.comment,
                    t.location,
                    t.file_kind,
                    t.duration_ms,
                    t.bpm,
                    t.musical_key,
                    t.year,
                    t.rating,
                    t.play_count,
                    t.bitrate_kbps,
                    t.sample_rate_hz,
                    t.file_size_bytes.map(|s| s as i64),
                    t.date_added,
                ],
            )?;
            ids.push(tx.last_insert_rowid());
            out.added += 1;
        }
        if let Some(name) = playlist {
            let found: Option<i64> = tx
                .query_row(
                    "SELECT id FROM playlists
                     WHERE source_id = ?1 AND parent_id IS NULL AND is_folder = 0 AND name = ?2",
                    params![source.id, name],
                    |r| r.get(0),
                )
                .optional()?;
            let list = match found {
                Some(id) => id,
                None => {
                    let position: i64 = tx.query_row(
                        "SELECT COALESCE(MAX(position) + 1, 0) FROM playlists
                         WHERE source_id = ?1 AND parent_id IS NULL",
                        [source.id],
                        |r| r.get(0),
                    )?;
                    tx.execute(
                        "INSERT INTO playlists (source_id, parent_id, name, is_folder, position)
                         VALUES (?1, NULL, ?2, 0, ?3)",
                        params![source.id, name, position],
                    )?;
                    tx.last_insert_rowid()
                }
            };
            let mut next: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_tracks WHERE playlist_id = ?1",
                [list],
                |r| r.get(0),
            )?;
            for id in ids {
                let there: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM playlist_tracks WHERE playlist_id = ?1 AND track_id = ?2)",
                    params![list, id],
                    |r| r.get(0),
                )?;
                if !there {
                    tx.execute(
                        "INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES (?1, ?2, ?3)",
                        params![list, next, id],
                    )?;
                    next += 1;
                }
            }
            out.playlist_id = Some(list);
        }
        tx.commit()?;
        log::info!(
            "OpenCrate library: {} tracks added, {} already there{}",
            out.added,
            out.already_there,
            playlist
                .map(|p| format!(", playlist {p:?}"))
                .unwrap_or_default()
        );
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str, title: &str) -> Track {
        Track {
            location: path.into(),
            title: title.into(),
            ..Track::default()
        }
    }

    #[test]
    fn the_library_is_never_refreshed_from_files() {
        // The app re-imports a source whose fingerprint changed, which
        // would empty this one: it has none, and can't be parsed.
        let path = std::path::Path::new(PATH);
        assert_eq!(
            crate::parsers::fingerprint(SourceKind::OpenCrate, path),
            None
        );
        assert!(crate::parsers::parse_source(SourceKind::OpenCrate, path).is_err());
    }

    #[test]
    fn tracks_are_added_once_and_playlists_fill_up() {
        let mut lib = Library::open_in_memory().unwrap();
        let a = [track("/m/a.mp3", "A"), track("/m/b.mp3", "B")];
        let r = lib.own_add(&a, Some("Set one")).unwrap();
        assert_eq!((r.added, r.already_there), (2, 0));
        let list = r.playlist_id.unwrap();
        // The same folder again plus one new file: only the new one is added
        // and the playlist gains just that one.
        let more = [track("/m/B.MP3", "B"), track("/m/c.mp3", "C")];
        let r2 = lib.own_add(&more, Some("Set one")).unwrap();
        assert_eq!((r2.added, r2.already_there), (1, 1));
        assert_eq!(r2.playlist_id, Some(list));
        let source = lib.own_source().unwrap();
        assert_eq!(source.track_count, 3);
        let rows = lib.playlists(source.id).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].name.as_str(), rows[0].track_count), ("Set one", 3));
        // No playlist asked for: library only.
        let r3 = lib.own_add(&[track("/x/d.wav", "D")], None).unwrap();
        assert_eq!((r3.added, r3.playlist_id), (1, None));
        assert_eq!(lib.playlists(source.id).unwrap().len(), 1);
        // The library is one source, however often it's asked for.
        assert_eq!(lib.sources().unwrap().len(), 1);
    }
}
