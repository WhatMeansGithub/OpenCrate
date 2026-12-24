//! OpenCrate's own library: a source (kind `opencrate`) holding tracks
//! added from files and folders and playlists made in OpenCrate. Unlike the
//! other sources it isn't read from anywhere, so it's never re-imported
//! (that would empty it): it only grows, and changes through these methods.

use rusqlite::{OptionalExtension, Transaction, params};

use super::{Library, Source, read_source};
use crate::convert::{PathEdit, move_before, split_path};
use crate::model::{SourceKind, Track};
use crate::sync::identity::path_key;
use crate::{Error, Result};

/// The single OpenCrate library's `path` (sources are unique by kind + path).
const PATH: &str = "opencrate";

/// What adding tracks did.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct OwnAdded {
    pub added: usize,
    /// Files that were already in the OpenCrate library (left as they are).
    pub already_there: usize,
    /// Ids of the tracks that were new to OpenCrate.
    pub new_ids: Vec<i64>,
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

    /// OpenCrate's own library read back as a parsed library (track details
    /// used for matching, and the playlist tree), so a stick's playlists can
    /// be planned against it like against Rekordbox's or Engine DJ's.
    pub fn own_parsed(&mut self) -> Result<crate::model::ParsedLibrary> {
        use crate::model::{ParsedLibrary, PlaylistNode, Track};
        use std::collections::HashMap;
        let source = self.own_source()?;
        let mut tracks = Vec::new();
        let mut index: HashMap<i64, usize> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, title, artist, location, duration_ms, file_size_bytes,
                        album, date_added, genre, label, remixer, comment, file_kind,
                        bpm, musical_key, year, rating, play_count, bitrate_kbps,
                        sample_rate_hz
                 FROM tracks WHERE source_id = ?1 ORDER BY id",
            )?;
            // `Option<i64>` -> narrower numbers: `try_from` gives None for
            // values that don't fit instead of wrapping.
            let rows = stmt.query_map([source.id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    Track {
                        title: r.get(1)?,
                        artist: r.get(2)?,
                        location: r.get(3)?,
                        duration_ms: r.get(4)?,
                        file_size_bytes: r.get::<_, Option<i64>>(5)?.map(|n| n as u64),
                        album: r.get(6)?,
                        date_added: r.get(7)?,
                        genre: r.get(8)?,
                        label: r.get(9)?,
                        remixer: r.get(10)?,
                        comment: r.get(11)?,
                        file_kind: r.get(12)?,
                        bpm: r.get(13)?,
                        musical_key: r.get(14)?,
                        year: r
                            .get::<_, Option<i64>>(15)?
                            .and_then(|n| i32::try_from(n).ok()),
                        rating: r
                            .get::<_, Option<i64>>(16)?
                            .and_then(|n| u8::try_from(n).ok()),
                        play_count: r
                            .get::<_, Option<i64>>(17)?
                            .and_then(|n| u32::try_from(n).ok()),
                        bitrate_kbps: r
                            .get::<_, Option<i64>>(18)?
                            .and_then(|n| u32::try_from(n).ok()),
                        sample_rate_hz: r
                            .get::<_, Option<i64>>(19)?
                            .and_then(|n| u32::try_from(n).ok()),
                        ..Default::default()
                    },
                ))
            })?;
            for row in rows {
                let (id, track) = row?;
                index.insert(id, tracks.len());
                tracks.push((track.location.clone(), track));
            }
        }
        let rows = self.playlists(source.id)?;
        let mut members: HashMap<i64, Vec<usize>> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT pt.playlist_id, pt.track_id FROM playlist_tracks pt
                 JOIN playlists p ON p.id = pt.playlist_id
                 WHERE p.source_id = ?1 ORDER BY pt.playlist_id, pt.position",
            )?;
            let rows = stmt.query_map([source.id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (list, track) = row?;
                if let Some(&i) = index.get(&track) {
                    members.entry(list).or_default().push(i);
                }
            }
        }
        fn build(
            rows: &[crate::library::PlaylistRow],
            parent: Option<i64>,
            members: &HashMap<i64, Vec<usize>>,
        ) -> Vec<PlaylistNode> {
            rows.iter()
                .filter(|p| p.parent_id == parent)
                .map(|p| {
                    if p.is_folder {
                        PlaylistNode::Folder {
                            name: p.name.clone(),
                            children: build(rows, Some(p.id), members),
                        }
                    } else {
                        PlaylistNode::Playlist {
                            name: p.name.clone(),
                            tracks: members.get(&p.id).cloned().unwrap_or_default(),
                        }
                    }
                })
                .collect()
        }
        Ok(ParsedLibrary {
            tracks,
            playlists: build(&rows, None, &members),
        })
    }

    /// OpenCrate's own library whole, to export from (a stick, Engine DJ):
    /// every song with its tags, and the cues, loops and beatgrid it uses
    /// (the chosen version, else its own). Positions are on Rekordbox's
    /// timeline, which the exporters expect from a Rekordbox-style source.
    /// Same songs and order as [`Library::own_parsed`], so its playlists fit.
    pub fn own_export_library(&mut self) -> Result<crate::model::ParsedLibrary> {
        let mut parsed = self.own_parsed()?;
        let source = self.own_source()?;
        let ids: Vec<i64> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM tracks WHERE source_id = ?1 ORDER BY id")?;
            stmt.query_map([source.id], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?
        };
        for ((_, track), id) in parsed.tracks.iter_mut().zip(ids) {
            self.conn.query_row(
                "SELECT album, genre, label, remixer, comment, file_kind, bpm, musical_key,
                        year, rating, play_count, bitrate_kbps, sample_rate_hz, date_added,
                        engine_overview
                 FROM tracks WHERE id = ?1",
                [id],
                |r| {
                    track.album = r.get(0)?;
                    track.genre = r.get(1)?;
                    track.label = r.get(2)?;
                    track.remixer = r.get(3)?;
                    track.comment = r.get(4)?;
                    track.file_kind = r.get(5)?;
                    track.bpm = r.get(6)?;
                    track.musical_key = r.get(7)?;
                    track.year = r.get(8)?;
                    track.rating = r.get::<_, Option<i64>>(9)?.map(|n| n as u8);
                    track.play_count = r.get::<_, Option<i64>>(10)?.map(|n| n as u32);
                    track.bitrate_kbps = r.get::<_, Option<i64>>(11)?.map(|n| n as u32);
                    track.sample_rate_hz = r.get::<_, Option<i64>>(12)?.map(|n| n as u32);
                    track.date_added = r.get(13)?;
                    track.engine_overview = r.get::<_, Option<Vec<u8>>>(14)?.unwrap_or_default();
                    Ok(())
                },
            )?;
            let played = self.playback_track(id)?;
            track.cues = played.cues;
            track.loops = played.loops;
            track.beatgrid = played.beatgrid;
            // Cues and grids edited in OpenCrate win, as when playing.
            let edits = self.track_edits(&track.location)?;
            if let Some(cues) = edits.cues {
                track.cues = cues;
            }
            if let Some(loops) = edits.loops {
                track.loops = loops;
            }
            if let Some(grid) = edits.beatgrid {
                track.beatgrid = grid;
            }
        }
        Ok(parsed)
    }

    /// Of `locations`, the files only known from a device library (a USB
    /// stick): no library on this computer has a track at that path. Those
    /// are the files that go away with the stick, so bringing them into
    /// OpenCrate means copying them; everything else stays where it is.
    pub fn device_only_locations(&self, locations: &[String]) -> Result<Vec<String>> {
        let devices: Vec<&str> = crate::model::SourceKind::DEVICES
            .iter()
            .map(|k| k.as_str())
            .collect();
        let known_in = |kinds_in: bool, l: &str| -> Result<bool> {
            let mut stmt = self.conn.prepare_cached(
                "SELECT s.kind FROM tracks t JOIN sources s ON s.id = t.source_id
                 WHERE t.location = ?1",
            )?;
            let kinds = stmt.query_map([l], |r| r.get::<_, String>(0))?;
            for kind in kinds {
                if devices.contains(&kind?.as_str()) == kinds_in {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        let mut out = Vec::new();
        for l in locations {
            if known_in(true, l)? && !known_in(false, l)? && !out.contains(l) {
                out.push(l.clone());
            }
        }
        Ok(out)
    }

    /// For files only a stick has (`device_only_locations`), the same song
    /// when a library on this computer already has it: the stick location
    /// mapped to that library's file. Found by content (`songs`), sure
    /// matches only, and only a file that is really there; such a song is
    /// used where it is, not copied from the stick.
    pub fn local_copies_of(
        &self,
        locations: &[String],
    ) -> Result<std::collections::HashMap<String, String>> {
        let devices: Vec<&str> = SourceKind::DEVICES.iter().map(|k| k.as_str()).collect();
        let read = |sql: &str, params: &[&dyn rusqlite::ToSql]| -> Result<Vec<Track>> {
            let mut stmt = self.conn.prepare(sql)?;
            let rows = stmt.query_map(params, |r| {
                Ok(Track {
                    title: r.get(0)?,
                    artist: r.get(1)?,
                    location: r.get(2)?,
                    duration_ms: r.get(3)?,
                    file_size_bytes: r.get::<_, Option<i64>>(4)?.map(|n| n as u64),
                    ..Default::default()
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        };
        let local: Vec<Track> = read(
            "SELECT t.title, t.artist, t.location, t.duration_ms, t.file_size_bytes
             FROM tracks t JOIN sources s ON s.id = t.source_id
             WHERE s.kind NOT IN (?1, ?2, ?3)",
            &[&devices[0], &devices[1], &devices[2]],
        )?;
        let index = crate::songs::SongIndex::new(local.iter());
        let mut out = std::collections::HashMap::new();
        for location in locations {
            let on_stick = read(
                "SELECT title, artist, location, duration_ms, file_size_bytes
                 FROM tracks WHERE location = ?1 LIMIT 1",
                &[location],
            )?;
            let Some(stick) = on_stick.first() else {
                continue;
            };
            let Some(found) = index.find(stick) else {
                continue;
            };
            if found.certainty != crate::songs::Certainty::Sure {
                continue;
            }
            // Several local files for one song: take the first that exists.
            if let Some(file) = found
                .indexes
                .iter()
                .map(|&i| &local[i].location)
                .find(|l| std::path::Path::new(l).is_file())
            {
                out.insert(location.clone(), file.clone());
            }
        }
        Ok(out)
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
            let new_id = tx.last_insert_rowid();
            ids.push(new_id);
            out.new_ids.push(new_id);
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

/// A track in OpenCrate's own library that hasn't been analysed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTrack {
    pub id: i64,
    pub location: String,
    pub title: String,
}

/// Analysis of the tracks in OpenCrate's own library (`analysis::analyse`
/// does the listening; this keeps what it found).
impl Library {
    /// Tracks in the OpenCrate library not analysed yet (oldest first). A
    /// track that uses another library's grid (`versions`) needs none.
    pub fn own_pending_analysis(&self, limit: usize) -> Result<Vec<PendingTrack>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.location, t.title FROM tracks t
             JOIN sources s ON s.id = t.source_id
             WHERE s.kind = ?1 AND NOT EXISTS (SELECT 1 FROM own_analysis a WHERE a.track_id = t.id)
               AND NOT EXISTS (SELECT 1 FROM version_choice c WHERE c.track_id = t.id AND c.kind = 'grid'
                               AND c.origin_kind <> 'opencrate')
             ORDER BY t.id LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![SourceKind::OpenCrate.as_str(), limit as i64], |r| {
                Ok(PendingTrack {
                    id: r.get(0)?,
                    location: r.get(1)?,
                    title: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Of the songs in the playlists `paths` ("Folder / Name"; a folder
    /// takes all its playlists), those still waiting for analysis: an export
    /// would carry them without a beatgrid.
    pub fn own_pending_in_playlists(&mut self, paths: &[String]) -> Result<Vec<PendingTrack>> {
        let parsed = self.own_parsed()?;
        let source = self.own_source()?;
        let ids: Vec<i64> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM tracks WHERE source_id = ?1 ORDER BY id")?;
            stmt.query_map([source.id], |r| r.get(0))?
                .collect::<std::result::Result<_, _>>()?
        };
        let wanted: std::collections::HashSet<i64> =
            crate::convert::stick::track_indexes_in_playlists(&parsed, paths)
                .into_iter()
                .filter_map(|i| ids.get(i).copied())
                .collect();
        Ok(self
            .own_pending_analysis(usize::MAX >> 1)?
            .into_iter()
            .filter(|t| wanted.contains(&t.id))
            .collect())
    }

    /// Of `ids`, how many still wait for analysis.
    pub fn own_pending_among(&self, ids: &[i64]) -> Result<usize> {
        let set: std::collections::HashSet<i64> = ids.iter().copied().collect();
        Ok(self
            .own_pending_analysis(usize::MAX >> 1)?
            .into_iter()
            .filter(|t| set.contains(&t.id))
            .count())
    }

    /// Keep Engine DJ's overview waveform (`audio::waveform::engine_overview`)
    /// for the song at `location`, if it has none yet, so an export needn't
    /// decode the song again. Songs OpenCrate doesn't hold are ignored.
    pub fn own_store_overview(&mut self, location: &str, overview: &[u8]) -> Result<()> {
        let source = self.own_source()?;
        self.conn.execute(
            "UPDATE tracks SET engine_overview = ?1
             WHERE source_id = ?2 AND location = ?3
               AND (engine_overview IS NULL OR length(engine_overview) = 0)",
            params![overview, source.id, location],
        )?;
        Ok(())
    }

    /// How many tracks wait for analysis.
    pub fn own_pending_count(&self) -> Result<usize> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM tracks t JOIN sources s ON s.id = t.source_id
             WHERE s.kind = ?1 AND NOT EXISTS (SELECT 1 FROM own_analysis a WHERE a.track_id = t.id)
               AND NOT EXISTS (SELECT 1 FROM version_choice c WHERE c.track_id = t.id AND c.kind = 'grid'
                               AND c.origin_kind <> 'opencrate')",
            [SourceKind::OpenCrate.as_str()],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }

    /// Tracks in OpenCrate's own library that have no key (analysed before
    /// key detection existed, or silent): (id, location, title).
    pub fn own_tracks_without_key(&self) -> Result<Vec<PendingTrack>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.location, t.title FROM tracks t
             JOIN sources s ON s.id = t.source_id
             WHERE s.kind = ?1 AND (t.musical_key IS NULL OR t.musical_key = '')
             ORDER BY t.id",
        )?;
        let rows = stmt
            .query_map([SourceKind::OpenCrate.as_str()], |r| {
                Ok(PendingTrack {
                    id: r.get(0)?,
                    location: r.get(1)?,
                    title: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Set a track's key when it has none. Nothing else changes.
    pub fn own_set_key_if_empty(&mut self, track_id: i64, key: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE tracks SET musical_key = ?1
             WHERE id = ?2 AND (musical_key IS NULL OR musical_key = '')",
            params![key, track_id],
        )?;
        Ok(())
    }

    /// Take every waiting track out of the queue without analysing it (the
    /// user stopped the analysis): each is marked as looked at with `why`,
    /// so it isn't picked up again until asked for. Returns how many.
    pub fn own_skip_pending(&mut self, why: &str) -> Result<usize> {
        let n = self.conn.execute(
            "INSERT INTO own_analysis (track_id, analysed_at, error)
             SELECT t.id, unixepoch(), ?2 FROM tracks t JOIN sources s ON s.id = t.source_id
             WHERE s.kind = ?1 AND NOT EXISTS (SELECT 1 FROM own_analysis a WHERE a.track_id = t.id)",
            params![SourceKind::OpenCrate.as_str(), why],
        )?;
        if n > 0 {
            log::info!("analysis stopped: {n} waiting tracks left unanalysed");
        }
        Ok(n)
    }

    /// Store what analysis found for a track: its tempo and grid (a failed
    /// or beatless result keeps the track as it was) and that it's done.
    /// `key` is only filled in where the track has none (a key from the
    /// file's tags stays); likewise the list `preview` (one from Rekordbox or
    /// Engine DJ stays). `error` says why no grid was found.
    pub fn own_save_analysis(
        &mut self,
        track_id: i64,
        bpm: Option<f64>,
        grid: &[crate::model::BeatMarker],
        key: Option<&str>,
        preview: &crate::audio::waveform::Preview,
        error: Option<&str>,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        if !preview.heights.is_empty() {
            tx.execute(
                "UPDATE tracks SET waveform = ?1
                 WHERE id = ?2 AND (waveform IS NULL OR length(waveform) = 0)",
                params![preview.heights, track_id],
            )?;
        }
        if !preview.bands.is_empty() {
            tx.execute(
                "UPDATE tracks SET waveform_bands = ?1
                 WHERE id = ?2 AND (waveform_bands IS NULL OR length(waveform_bands) = 0)",
                params![preview.bands, track_id],
            )?;
        }
        if !preview.engine_overview.is_empty() {
            tx.execute(
                "UPDATE tracks SET engine_overview = ?1 WHERE id = ?2",
                params![preview.engine_overview, track_id],
            )?;
        }
        if let Some(key) = key {
            tx.execute(
                "UPDATE tracks SET musical_key = ?1
                 WHERE id = ?2 AND (musical_key IS NULL OR musical_key = '')",
                params![key, track_id],
            )?;
        }
        if !grid.is_empty() {
            tx.execute("DELETE FROM beatgrid WHERE track_id = ?1", [track_id])?;
            for m in grid {
                tx.execute(
                    "INSERT INTO beatgrid (track_id, position_ms, bpm, beats_per_bar, beat_number)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        track_id,
                        m.position_ms,
                        m.bpm,
                        m.beats_per_bar,
                        m.beat_number
                    ],
                )?;
            }
            tx.execute(
                "UPDATE tracks SET bpm = ?1 WHERE id = ?2",
                params![bpm, track_id],
            )?;
        }
        tx.execute(
            "INSERT INTO own_analysis (track_id, analysed_at, error) VALUES (?1, unixepoch(), ?2)
             ON CONFLICT(track_id) DO UPDATE SET analysed_at = excluded.analysed_at, error = excluded.error",
            params![track_id, error],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Analyse these tracks (again): the ones in the OpenCrate library go
    /// back in the queue; their current grid stays until a new one is found.
    /// Asking for OpenCrate's analysis means its own grid is used, so a
    /// chosen version of another library's grid is dropped (that version is
    /// kept and can be chosen again). Returns how many were queued.
    pub fn own_queue_analysis(&mut self, track_ids: &[i64]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut queued = 0;
        for id in track_ids {
            let own: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks t JOIN sources s ON s.id = t.source_id
                               WHERE t.id = ?1 AND s.kind = ?2)",
                params![id, SourceKind::OpenCrate.as_str()],
                |r| r.get(0),
            )?;
            if own {
                tx.execute("DELETE FROM own_analysis WHERE track_id = ?1", [id])?;
                // OpenCrate's own grid, as a decision the defaults leave alone.
                tx.execute(
                    "INSERT INTO version_choice (track_id, kind, origin_kind, origin_key)
                     VALUES (?1, 'grid', 'opencrate', 'own')
                     ON CONFLICT(track_id, kind) DO UPDATE SET
                       origin_kind = 'opencrate', origin_key = 'own'",
                    [id],
                )?;
                queued += 1;
            }
        }
        tx.commit()?;
        Ok(queued)
    }

    /// Take these tracks out of the OpenCrate library, and so out of its
    /// playlists (the foreign keys cascade, as do their analysis and
    /// cues). Only OpenCrate's list changes: the audio files are never
    /// touched, and tracks of other libraries are ignored. Returns how many
    /// were removed.
    /// Write text-field changes (the ones Tidy made to the files) into
    /// OpenCrate's own rows, matched by file location, all in ONE
    /// transaction (all or nothing). `Year` is a number, or NULL when empty.
    /// Returns how many songs had a row updated.
    pub fn own_apply_field_changes(
        &mut self,
        changes: &[(String, Vec<(crate::cleanup::Field, String)>)],
    ) -> Result<usize> {
        use crate::cleanup::Field;
        let source = self.own_source()?;
        // A transaction is rolled back automatically if dropped without
        // `commit()` (e.g. when `?` returns early).
        let tx = self.conn.transaction()?;
        let mut changed = 0;
        for (location, fields) in changes {
            let mut touched = false;
            for (field, value) in fields {
                // `column` is one of these fixed names, never user input, so
                // building the SQL text with it is safe.
                let column = match field {
                    Field::Title => "title",
                    Field::Artist => "artist",
                    Field::Album => "album",
                    Field::Genre => "genre",
                    Field::Label => "label",
                    Field::Remixer => "remixer",
                    Field::Comment => "comment",
                    Field::Year => "year",
                };
                let n = if *field == Field::Year {
                    tx.execute(
                        "UPDATE tracks SET year = ?1 WHERE source_id = ?2 AND location = ?3",
                        params![value.trim().parse::<i64>().ok(), source.id, location],
                    )?
                } else {
                    tx.execute(
                        &format!(
                            "UPDATE tracks SET {column} = ?1 WHERE source_id = ?2 AND location = ?3"
                        ),
                        params![value, source.id, location],
                    )?
                };
                touched |= n > 0;
            }
            if touched {
                changed += 1;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Does OpenCrate's own library have a song at this file location?
    pub fn own_has_location(&self, location: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks t JOIN sources s ON s.id = t.source_id
             WHERE s.kind = 'opencrate' AND t.location = ?1)",
            [location],
            |r| r.get(0),
        )?)
    }

    /// The ids of OpenCrate's own songs at these file locations.
    pub fn own_track_ids(&self, locations: &[String]) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t JOIN sources s ON s.id = t.source_id
             WHERE s.kind = 'opencrate' AND t.location = ?1",
        )?;
        let mut out = Vec::new();
        for l in locations {
            if let Some(id) = stmt.query_row([l], |r| r.get(0)).optional()? {
                out.push(id);
            }
        }
        Ok(out)
    }

    pub fn own_remove_tracks(&mut self, track_ids: &[i64]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut removed = 0;
        for id in track_ids {
            removed += tx.execute(
                "DELETE FROM tracks WHERE id = ?1
                   AND source_id IN (SELECT id FROM sources WHERE kind = ?2)",
                params![id, SourceKind::OpenCrate.as_str()],
            )?;
        }
        tx.commit()?;
        log::info!("OpenCrate library: {removed} tracks removed from the list (files untouched)");
        Ok(removed)
    }
}

/// Own songs are looked up by `source_track_id`, which is [`path_key`] of the
/// file's location, so it has to follow whenever a location changes (a
/// converted or moved file). This brings every key that fell behind up to
/// date and returns how many it changed. A key that another song already
/// holds is left alone. (`tag_key` is the SQL form of `path_key`.)
pub(super) fn refresh_keys(conn: &rusqlite::Connection) -> Result<usize> {
    let mut stmt = conn.prepare(
        "UPDATE OR IGNORE tracks SET source_track_id = tag_key(location)
         WHERE source_id IN (SELECT id FROM sources WHERE kind = 'opencrate')
           AND source_track_id <> tag_key(location)",
    )?;
    let mut total = 0;
    loop {
        // One song's new key can be free only once another has moved on.
        let n = stmt.execute([])?;
        if n == 0 {
            return Ok(total);
        }
        total += n;
    }
}

/// Playlist edits in OpenCrate's own library. Same edits (and paths, "Folder
/// / Playlist") as the DJ apps' writers take (`convert::PathEdit`), applied
/// to OpenCrate's database in one transaction: all or none.
impl Library {
    pub fn own_apply_path_edits(&mut self, edits: &[PathEdit]) -> Result<()> {
        let source = self.own_source()?;
        let tx = self.conn.transaction()?;
        for edit in edits {
            apply_edit(&tx, source.id, edit)?;
        }
        tx.commit()?;
        log::info!("OpenCrate library: {} playlist edits saved", edits.len());
        Ok(())
    }
}

const SEP: &str = " / ";

fn invalid(msg: String) -> Error {
    Error::Unsupported(msg)
}

/// The playlist or folder at `path` (names joined by " / ", folders in
/// between): `None` for "" (the top level), else its id and kind.
fn resolve(tx: &Transaction, source: i64, path: &str) -> Result<Option<(i64, bool)>> {
    let mut parent: Option<i64> = None;
    let mut found: Option<(i64, bool)> = None;
    for name in path.split(SEP).filter(|n| !n.is_empty()) {
        if let Some((_, is_folder)) = found
            && !is_folder
        {
            return Err(invalid(format!(
                "{path:?} is inside a playlist, not a folder"
            )));
        }
        let row: Option<(i64, bool)> = tx
            .query_row(
                "SELECT id, is_folder FROM playlists
                 WHERE source_id = ?1 AND parent_id IS ?2 AND name = ?3 ORDER BY position LIMIT 1",
                params![source, parent, name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some(row) = row else {
            return Err(invalid(format!("there's no playlist or folder {path:?}")));
        };
        parent = Some(row.0);
        found = Some(row);
    }
    Ok(found)
}

/// The folder at `path` ("" = top level) as a parent id.
fn folder(tx: &Transaction, source: i64, path: &str) -> Result<Option<i64>> {
    match resolve(tx, source, path)? {
        None => Ok(None),
        Some((id, true)) => Ok(Some(id)),
        Some(_) => Err(invalid(format!("{path:?} is a playlist, not a folder"))),
    }
}

fn siblings(tx: &Transaction, source: i64, parent: Option<i64>) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare(
        "SELECT id FROM playlists WHERE source_id = ?1 AND parent_id IS ?2 ORDER BY position, id",
    )?;
    let ids = stmt
        .query_map(params![source, parent], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(ids)
}

fn set_order(tx: &Transaction, ids: &[i64]) -> Result<()> {
    for (i, id) in ids.iter().enumerate() {
        tx.execute(
            "UPDATE playlists SET position = ?1 WHERE id = ?2",
            params![i as i64, id],
        )?;
    }
    Ok(())
}

fn name_taken(tx: &Transaction, source: i64, parent: Option<i64>, name: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM playlists WHERE source_id = ?1 AND parent_id IS ?2 AND name = ?3)",
        params![source, parent, name],
        |r| r.get(0),
    )?)
}

/// `ids` with `id` placed right below the sibling named `after` (else at
/// the `default`: first or last).
fn place(
    tx: &Transaction,
    ids: &mut Vec<i64>,
    id: i64,
    after: Option<&str>,
    first: bool,
) -> Result<()> {
    ids.retain(|x| *x != id);
    let at = match after {
        Some(name) => {
            let mut at = None;
            for (i, sibling) in ids.iter().enumerate() {
                let n: String =
                    tx.query_row("SELECT name FROM playlists WHERE id = ?1", [sibling], |r| {
                        r.get(0)
                    })?;
                if n == name {
                    at = Some(i + 1);
                    break;
                }
            }
            at.unwrap_or(if first { 0 } else { ids.len() })
        }
        None if first => 0,
        None => ids.len(),
    };
    ids.insert(at, id);
    Ok(())
}

fn playlist(tx: &Transaction, source: i64, path: &str) -> Result<i64> {
    match resolve(tx, source, path)? {
        Some((id, false)) => Ok(id),
        Some(_) => Err(invalid(format!("{path:?} is a folder, not a playlist"))),
        None => Err(invalid("no playlist given".into())),
    }
}

/// The OpenCrate library's track ids for these files (those it has).
fn tracks_for(tx: &Transaction, source: i64, locations: &[String]) -> Result<Vec<i64>> {
    let mut out = Vec::new();
    for l in locations {
        let id: Option<i64> = tx
            .query_row(
                "SELECT id FROM tracks WHERE source_id = ?1 AND source_track_id = ?2",
                params![source, path_key(l)],
                |r| r.get(0),
            )
            .optional()?;
        out.extend(id);
    }
    Ok(out)
}

/// Copy the tracks in `locations` that OpenCrate's library doesn't have yet
/// from the other libraries (the first one that has the file wins), so a
/// track dragged in from Rekordbox or Engine DJ can join a playlist. Only
/// the track's details come across; its analysis stays in that app.
fn adopt(tx: &Transaction, source: i64, locations: &[String]) -> Result<()> {
    for l in locations {
        let have: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE source_id = ?1 AND source_track_id = ?2)",
            params![source, path_key(l)],
            |r| r.get(0),
        )?;
        if have {
            continue;
        }
        let copied = tx.execute(
            "INSERT INTO tracks (source_id, source_track_id, title, artist, album, genre,
                label, remixer, comment, location, file_kind, duration_ms, bpm, musical_key,
                year, rating, play_count, bitrate_kbps, sample_rate_hz, file_size_bytes,
                date_added, waveform, waveform_bands)
             SELECT ?1, ?2, title, artist, album, genre, label, remixer, comment, location,
                file_kind, duration_ms, bpm, musical_key, year, rating, play_count,
                bitrate_kbps, sample_rate_hz, file_size_bytes, date_added, waveform,
                waveform_bands
             FROM tracks WHERE source_id <> ?1 AND location = ?3 LIMIT 1",
            params![source, path_key(l), l],
        )?;
        if copied > 0 {
            log::info!("OpenCrate library: took {l:?} over from another library");
        }
    }
    Ok(())
}

pub(super) fn entries(tx: &Transaction, list: i64) -> Result<Vec<i64>> {
    let mut stmt = tx
        .prepare("SELECT track_id FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY position")?;
    let ids = stmt
        .query_map([list], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(ids)
}

pub(super) fn set_entries(tx: &Transaction, list: i64, tracks: &[i64]) -> Result<()> {
    tx.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", [list])?;
    for (i, t) in tracks.iter().enumerate() {
        tx.execute(
            "INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES (?1, ?2, ?3)",
            params![list, i as i64, t],
        )?;
    }
    Ok(())
}

fn apply_edit(tx: &Transaction, source: i64, edit: &PathEdit) -> Result<()> {
    match edit {
        PathEdit::Create {
            path,
            folder: is_folder,
            after,
        } => {
            let (parent_path, name) = split_path(path);
            if name.is_empty() {
                return Err(invalid("a playlist needs a name".into()));
            }
            let parent = folder(tx, source, parent_path)?;
            if name_taken(tx, source, parent, name)? {
                return Err(invalid(format!("{name:?} already exists here")));
            }
            let mut ids = siblings(tx, source, parent)?;
            tx.execute(
                "INSERT INTO playlists (source_id, parent_id, name, is_folder, position)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![source, parent, name, is_folder, ids.len() as i64],
            )?;
            let id = tx.last_insert_rowid();
            // New ones go last unless placed below a sibling.
            let after = after.as_deref().map(|a| split_path(a).1);
            place(tx, &mut ids, id, after, false)?;
            set_order(tx, &ids)
        }
        PathEdit::Rename { path, name } => {
            let Some((id, _)) = resolve(tx, source, path)? else {
                return Err(invalid("nothing to rename".into()));
            };
            if name.is_empty() {
                return Err(invalid("a playlist needs a name".into()));
            }
            let parent: Option<i64> =
                tx.query_row("SELECT parent_id FROM playlists WHERE id = ?1", [id], |r| {
                    r.get(0)
                })?;
            if split_path(path).1 != name && name_taken(tx, source, parent, name)? {
                return Err(invalid(format!("{name:?} already exists here")));
            }
            tx.execute(
                "UPDATE playlists SET name = ?1 WHERE id = ?2",
                params![name, id],
            )?;
            Ok(())
        }
        PathEdit::Delete { path } => {
            let Some((id, _)) = resolve(tx, source, path)? else {
                return Err(invalid("nothing to delete".into()));
            };
            let parent: Option<i64> =
                tx.query_row("SELECT parent_id FROM playlists WHERE id = ?1", [id], |r| {
                    r.get(0)
                })?;
            // Folders take what's inside with them (cascade).
            tx.execute("DELETE FROM playlists WHERE id = ?1", [id])?;
            let ids = siblings(tx, source, parent)?;
            set_order(tx, &ids)
        }
        PathEdit::AddTracks { path, locations } => {
            let list = playlist(tx, source, path)?;
            adopt(tx, source, locations)?;
            let mut have = entries(tx, list)?;
            for t in tracks_for(tx, source, locations)? {
                if !have.contains(&t) {
                    have.push(t);
                }
            }
            set_entries(tx, list, &have)
        }
        PathEdit::RemoveTracks { path, locations } => {
            let list = playlist(tx, source, path)?;
            let gone = tracks_for(tx, source, locations)?;
            let mut have = entries(tx, list)?;
            have.retain(|t| !gone.contains(t));
            set_entries(tx, list, &have)
        }
        PathEdit::MoveTracks {
            path,
            locations,
            before,
        } => {
            let list = playlist(tx, source, path)?;
            let moving = tracks_for(tx, source, locations)?;
            let before = match before {
                Some(b) => tracks_for(tx, source, std::slice::from_ref(b))?
                    .first()
                    .copied(),
                None => None,
            };
            let mut have = entries(tx, list)?;
            move_before(&mut have, &moving, before.as_ref(), |t| *t);
            set_entries(tx, list, &have)
        }
        PathEdit::Move {
            path,
            parent,
            after,
        } => {
            let Some((id, _)) = resolve(tx, source, path)? else {
                return Err(invalid("nothing to move".into()));
            };
            let into = folder(tx, source, parent)?;
            // Not into itself or something inside it.
            let mut up = into;
            while let Some(p) = up {
                if p == id {
                    return Err(invalid("a folder can't go into itself".into()));
                }
                up = tx.query_row("SELECT parent_id FROM playlists WHERE id = ?1", [p], |r| {
                    r.get(0)
                })?;
            }
            let (from, name): (Option<i64>, String) = tx.query_row(
                "SELECT parent_id, name FROM playlists WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if from != into && name_taken(tx, source, into, &name)? {
                return Err(invalid(format!("{name:?} already exists there")));
            }
            tx.execute(
                "UPDATE playlists SET parent_id = ?1 WHERE id = ?2",
                params![into, id],
            )?;
            if from != into {
                let old = siblings(tx, source, from)?;
                set_order(tx, &old)?;
            }
            let mut ids = siblings(tx, source, into)?;
            let after = after.as_deref().map(|a| split_path(a).1);
            place(tx, &mut ids, id, after, true)?;
            set_order(tx, &ids)
        }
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
    fn field_changes_update_own_rows_in_one_go() {
        use crate::cleanup::Field;
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3", "A"), track("/m/b.mp3", "B")], None)
            .unwrap();
        let n = lib
            .own_apply_field_changes(&[
                (
                    "/m/a.mp3".into(),
                    vec![(Field::Genre, "House".into()), (Field::Year, "2024".into())],
                ),
                ("/m/missing.mp3".into(), vec![(Field::Title, "X".into())]),
                ("/m/b.mp3".into(), vec![(Field::Title, "B2".into())]),
            ])
            .unwrap();
        assert_eq!(n, 2, "the unknown file doesn't count");
        let own = lib.own_parsed().unwrap();
        let a = &own.tracks[0].1;
        assert_eq!((a.genre.as_str(), a.year), ("House", Some(2024)));
        assert_eq!(own.tracks[1].1.title, "B2");
        lib.own_apply_field_changes(&[("/m/a.mp3".into(), vec![(Field::Year, "".into())])])
            .unwrap();
        assert_eq!(lib.own_parsed().unwrap().tracks[0].1.year, None);
    }

    #[test]
    fn info_is_read_and_edited_in_the_own_copy() {
        use crate::cleanup::Field;
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3", "A")], None).unwrap();
        let id = lib.track_ids_for_locations(&["/m/a.mp3".into()]).unwrap()[0];
        let before = lib.track_infos(&[id, 9999]).unwrap();
        assert_eq!(before.len(), 1, "an unknown id is skipped");
        assert_eq!(before[0].title, "A");
        assert_eq!(before[0].source_kind, "opencrate");
        lib.own_set_info(
            "/m/a.mp3",
            &[
                (Field::Title, "New".into()),
                (Field::Genre, "House".into()),
                (Field::Year, "2024".into()),
            ],
        )
        .unwrap();
        let after = &lib.track_infos(&[id]).unwrap()[0];
        assert_eq!(
            (after.title.as_str(), after.genre.as_str(), after.year),
            ("New", "House", Some(2024))
        );
        lib.own_set_info("/m/a.mp3", &[(Field::Year, String::new())])
            .unwrap();
        assert_eq!(lib.track_infos(&[id]).unwrap()[0].year, None);
    }

    #[test]
    fn pending_analysis_in_playlists() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3", "A")], Some("One")).unwrap();
        lib.own_add(&[track("/m/b.mp3", "B")], Some("Two")).unwrap();
        let one = lib.own_pending_in_playlists(&["One".into()]).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].title, "A");
        let both = lib
            .own_pending_in_playlists(&["One".into(), "Two".into()])
            .unwrap();
        assert_eq!(both.len(), 2);
        let ids: Vec<i64> = both.iter().map(|t| t.id).collect();
        assert_eq!(lib.own_pending_among(&ids).unwrap(), 2);
        lib.own_skip_pending("test").unwrap();
        assert!(
            lib.own_pending_in_playlists(&["One".into()])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn export_library_has_tags_cues_and_edits() {
        let mut lib = Library::open_in_memory().unwrap();
        let t = Track {
            album: "Album".into(),
            rating: Some(4),
            bpm: Some(128.0),
            cues: vec![crate::model::Cue {
                slot: Some(0),
                position_ms: 1000.0,
                name: "A".into(),
                color: None,
            }],
            ..track("/m/a.mp3", "A")
        };
        lib.own_add(&[t, track("/m/b.mp3", "B")], Some("Mix"))
            .unwrap();
        let out = lib.own_export_library().unwrap();
        assert_eq!(out.tracks.len(), 2);
        let a = &out.tracks[0].1;
        assert_eq!(a.album, "Album");
        assert_eq!((a.rating, a.bpm), (Some(4), Some(128.0)));
        assert_eq!(out.playlists.len(), 1);

        // Cues edited in OpenCrate win.
        let edits = crate::library::TrackEdits {
            cues: Some(Vec::new()),
            ..Default::default()
        };
        lib.save_track_edits("/m/a.mp3", &edits).unwrap();
        let out = lib.own_export_library().unwrap();
        assert!(out.tracks[0].1.cues.is_empty());
    }

    #[test]
    fn ratings_are_saved_in_the_own_library_and_cleared() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3", "A"), track("/m/b.mp3", "B")], None)
            .unwrap();
        let own = lib.own_source().unwrap().id;
        let rating = |lib: &mut Library, path: &str| -> Option<i64> {
            lib.conn_mut()
                .query_row(
                    "SELECT rating FROM tracks WHERE location = ?1 AND source_id = ?2",
                    rusqlite::params![path, own],
                    |r| r.get(0),
                )
                .unwrap()
        };
        lib.set_ratings(&[own], &[("/m/a.mp3".into(), 4)]).unwrap();
        assert_eq!(rating(&mut lib, "/m/a.mp3"), Some(4));
        assert_eq!(rating(&mut lib, "/m/b.mp3"), None);
        lib.set_ratings(&[own], &[("/m/a.mp3".into(), 0)]).unwrap();
        assert_eq!(rating(&mut lib, "/m/a.mp3"), None);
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

    #[test]
    fn the_own_library_reads_back_with_its_playlists() {
        use crate::model::PlaylistNode;
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(
            &[track("/m/a.mp3", "A"), track("/m/b.mp3", "B")],
            Some("Set"),
        )
        .unwrap();
        let parsed = lib.own_parsed().unwrap();
        assert_eq!(parsed.tracks.len(), 2);
        assert_eq!(parsed.tracks[0].1.location, "/m/a.mp3");
        assert_eq!(
            parsed.playlists,
            vec![PlaylistNode::Playlist {
                name: "Set".into(),
                tracks: vec![0, 1]
            }]
        );
    }

    #[test]
    fn only_device_files_need_copying() {
        use crate::model::{ParsedLibrary, SourceKind};
        let mut lib = Library::open_in_memory().unwrap();
        let on = |loc: &str| ParsedLibrary {
            tracks: vec![(loc.to_string(), track(loc, "T"))],
            playlists: vec![],
        };
        lib.import(
            SourceKind::RekordboxUsb,
            "/Volumes/STICK",
            "STICK",
            &ParsedLibrary {
                tracks: vec![
                    ("1".into(), track("/Volumes/STICK/Contents/a.mp3", "A")),
                    ("2".into(), track("/Users/me/Music/b.mp3", "B")),
                ],
                playlists: vec![],
            },
            None,
        )
        .unwrap();
        lib.import(
            SourceKind::RekordboxDb,
            "/lib/master.db",
            "Rekordbox",
            &on("/Users/me/Music/b.mp3"),
            None,
        )
        .unwrap();
        let ask: Vec<String> = [
            "/Volumes/STICK/Contents/a.mp3",
            "/Users/me/Music/b.mp3",
            "/nowhere/c.mp3",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            lib.device_only_locations(&ask).unwrap(),
            ["/Volumes/STICK/Contents/a.mp3"]
        );
    }

    #[test]
    fn a_song_the_computer_already_has_is_used_where_it_is() {
        use crate::model::{ParsedLibrary, SourceKind};
        let dir = std::env::temp_dir().join(format!("krate-local-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let local_file = dir.join("Angophora (Original Mix).mp3");
        std::fs::write(&local_file, b"x").unwrap();
        let sized = |loc: &str, title: &str, size: u64| {
            let mut t = track(loc, title);
            t.file_size_bytes = Some(size);
            t.duration_ms = Some(200_000.0);
            t
        };
        let mut lib = Library::open_in_memory().unwrap();
        lib.import(
            SourceKind::RekordboxUsb,
            "/Volumes/STICK",
            "STICK",
            &ParsedLibrary {
                tracks: vec![
                    (
                        "1".into(),
                        sized("/Volumes/STICK/Contents/ANGO~1.mp3", "Angophora", 9000),
                    ),
                    (
                        "2".into(),
                        sized("/Volumes/STICK/Contents/NEW.mp3", "Brand new", 4000),
                    ),
                ],
                playlists: vec![],
            },
            None,
        )
        .unwrap();
        lib.import(
            SourceKind::RekordboxDb,
            "/lib/master.db",
            "Rekordbox",
            &ParsedLibrary {
                tracks: vec![(
                    "9".into(),
                    sized(&local_file.to_string_lossy(), "Angophora", 9000),
                )],
                playlists: vec![],
            },
            None,
        )
        .unwrap();
        let ask: Vec<String> = [
            "/Volumes/STICK/Contents/ANGO~1.mp3",
            "/Volumes/STICK/Contents/NEW.mp3",
        ]
        .map(String::from)
        .to_vec();
        let found = lib.local_copies_of(&ask).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            found["/Volumes/STICK/Contents/ANGO~1.mp3"],
            local_file.to_string_lossy()
        );
        // A local library file that's gone is not offered.
        std::fs::remove_file(&local_file).unwrap();
        assert!(lib.local_copies_of(&ask).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    fn names(lib: &Library, parent: Option<i64>) -> Vec<String> {
        let source = lib.sources().unwrap()[0].id;
        lib.playlists(source)
            .unwrap()
            .into_iter()
            .filter(|p| p.parent_id == parent)
            .map(|p| p.name)
            .collect()
    }

    fn create(path: &str, folder: bool) -> PathEdit {
        PathEdit::Create {
            path: path.into(),
            folder,
            after: None,
        }
    }

    #[test]
    fn playlists_can_be_made_filled_moved_renamed_and_deleted() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(
            &[
                track("/m/a.mp3", "A"),
                track("/m/b.mp3", "B"),
                track("/m/c.mp3", "C"),
            ],
            None,
        )
        .unwrap();
        let locs = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        lib.own_apply_path_edits(&[
            create("Gigs", true),
            create("Gigs / Friday", false),
            create("Warmup", false),
            PathEdit::AddTracks {
                path: "Gigs / Friday".into(),
                locations: locs(&["/m/a.mp3", "/m/b.mp3", "/m/c.mp3", "/m/a.mp3"]),
            },
        ])
        .unwrap();
        assert_eq!(names(&lib, None), ["Gigs", "Warmup"]);
        let source = lib.sources().unwrap()[0].id;
        let rows = lib.playlists(source).unwrap();
        let friday = rows.iter().find(|p| p.name == "Friday").unwrap();
        assert_eq!(friday.track_count, 3);
        // Reorder: c before a.
        lib.own_apply_path_edits(&[PathEdit::MoveTracks {
            path: "Gigs / Friday".into(),
            locations: locs(&["/m/c.mp3"]),
            before: Some("/m/a.mp3".into()),
        }])
        .unwrap();
        let titles = |lib: &Library, list: i64| -> Vec<String> {
            let q = crate::library::TrackQuery {
                source_id: Some(source),
                playlist_id: Some(list),
                smart_id: None,
                search: String::new(),
                sort: crate::library::SortColumn::Position,
                descending: false,
                offset: 0,
                limit: 100,
            };
            lib.query_tracks(&q)
                .unwrap()
                .rows
                .into_iter()
                .map(|t| t.title)
                .collect()
        };
        assert_eq!(titles(&lib, friday.id), ["C", "A", "B"]);
        lib.own_apply_path_edits(&[PathEdit::RemoveTracks {
            path: "Gigs / Friday".into(),
            locations: locs(&["/m/a.mp3"]),
        }])
        .unwrap();
        // Move the playlist to the top level, below Gigs; rename it.
        lib.own_apply_path_edits(&[
            PathEdit::Move {
                path: "Gigs / Friday".into(),
                parent: "".into(),
                after: Some("Gigs".into()),
            },
            PathEdit::Rename {
                path: "Friday".into(),
                name: "Friday night".into(),
            },
        ])
        .unwrap();
        assert_eq!(names(&lib, None), ["Gigs", "Friday night", "Warmup"]);
        let night = lib
            .playlists(source)
            .unwrap()
            .into_iter()
            .find(|p| p.name == "Friday night")
            .unwrap();
        assert_eq!(titles(&lib, night.id), ["C", "B"]);
        // Deleting a folder takes what's inside; the library keeps its tracks.
        lib.own_apply_path_edits(&[
            create("Gigs / Old", false),
            PathEdit::Delete {
                path: "Gigs".into(),
            },
        ])
        .unwrap();
        assert_eq!(names(&lib, None), ["Friday night", "Warmup"]);
        assert_eq!(lib.own_source().unwrap().track_count, 3);
    }

    #[test]
    fn a_song_already_in_the_library_can_still_be_added_to_a_playlist() {
        // What "Add files here…" does: add (nothing new), then put the files
        // into the chosen playlist.
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3", "A")], None).unwrap();
        lib.own_apply_path_edits(&[create("Folder", true), create("Folder / Mix", false)])
            .unwrap();
        let again = [track("/m/a.mp3", "A"), track("/m/b.mp3", "B")];
        let r = lib.own_add(&again, None).unwrap();
        assert_eq!((r.added, r.already_there), (1, 1));
        let locations = again.iter().map(|t| t.location.clone()).collect();
        lib.own_apply_path_edits(&[PathEdit::AddTracks {
            path: "Folder / Mix".into(),
            locations,
        }])
        .unwrap();
        let source = lib.sources().unwrap()[0].id;
        let mix = lib
            .playlists(source)
            .unwrap()
            .into_iter()
            .find(|p| p.name == "Mix")
            .unwrap();
        assert_eq!(mix.track_count, 2);
    }

    #[test]
    fn a_track_from_another_library_can_join_a_playlist() {
        use crate::model::ParsedLibrary;
        let mut lib = Library::open_in_memory().unwrap();
        let parsed = ParsedLibrary {
            tracks: vec![("1".into(), track("/m/rb.mp3", "From Rekordbox"))],
            playlists: Vec::new(),
        };
        lib.import(SourceKind::RekordboxXml, "/x.xml", "x.xml", &parsed, None)
            .unwrap();
        lib.own_apply_path_edits(&[create("Mix", false)]).unwrap();
        lib.own_apply_path_edits(&[PathEdit::AddTracks {
            path: "Mix".into(),
            locations: vec!["/m/rb.mp3".into(), "/m/unknown.mp3".into()],
        }])
        .unwrap();
        let source = lib.own_source().unwrap().id;
        let mix = &lib.playlists(source).unwrap()[0];
        assert_eq!(mix.track_count, 1);
        // Asking again doesn't make a second copy.
        lib.own_apply_path_edits(&[PathEdit::AddTracks {
            path: "Mix".into(),
            locations: vec!["/m/rb.mp3".into()],
        }])
        .unwrap();
        assert_eq!(lib.playlists(source).unwrap()[0].track_count, 1);
    }

    #[test]
    fn stopping_takes_waiting_tracks_out_of_the_queue_until_asked_again() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3", "A"), track("/m/b.mp3", "B")], None)
            .unwrap();
        assert_eq!(lib.own_pending_count().unwrap(), 2);
        assert_eq!(lib.own_skip_pending("stopped by you").unwrap(), 2);
        assert_eq!(lib.own_pending_count().unwrap(), 0);
        let id = lib.own_pending_analysis(1).unwrap().len();
        assert_eq!(id, 0);
        let first: i64 = lib
            .conn
            .query_row("SELECT MIN(id) FROM tracks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(lib.own_queue_analysis(&[first]).unwrap(), 1);
        assert_eq!(lib.own_pending_count().unwrap(), 1);
    }

    #[test]
    fn removed_tracks_leave_their_playlists_and_other_libraries_are_safe() {
        use crate::model::ParsedLibrary;
        let mut lib = Library::open_in_memory().unwrap();
        let parsed = ParsedLibrary {
            tracks: vec![("1".into(), track("/m/rb.mp3", "From Rekordbox"))],
            playlists: Vec::new(),
        };
        lib.import(SourceKind::RekordboxXml, "/x.xml", "x.xml", &parsed, None)
            .unwrap();
        lib.own_add(
            &[track("/m/a.mp3", "A"), track("/m/b.mp3", "B")],
            Some("Mix"),
        )
        .unwrap();
        let source = lib.own_source().unwrap().id;
        let own_ids: Vec<i64> = lib
            .conn
            .prepare("SELECT id FROM tracks WHERE source_id = ?1 ORDER BY id")
            .unwrap()
            .query_map([source], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let foreign: i64 = lib
            .conn
            .query_row(
                "SELECT id FROM tracks WHERE source_id != ?1",
                [source],
                |r| r.get(0),
            )
            .unwrap();
        // The Rekordbox track is ignored; one OpenCrate track goes.
        let removed = lib.own_remove_tracks(&[own_ids[0], foreign]).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(lib.own_source().unwrap().track_count, 1);
        assert_eq!(lib.playlists(source).unwrap()[0].track_count, 1);
        assert_eq!(
            lib.sources()
                .unwrap()
                .iter()
                .map(|s| s.track_count)
                .sum::<i64>(),
            2
        );
    }

    #[test]
    fn detected_key_and_waveform_fill_gaps_but_never_replace_what_a_file_or_app_gave() {
        use crate::audio::waveform::Preview;
        let preview = Preview {
            heights: vec![1, 2, 3],
            bands: vec![4, 5, 6],
            ..Preview::default()
        };
        let mut lib = Library::open_in_memory().unwrap();
        let mut tagged = track("/m/b.mp3", "B");
        tagged.musical_key = Some("Gm".into());
        lib.own_add(&[track("/m/a.mp3", "A"), tagged], None)
            .unwrap();
        // B already has a preview (as one adopted from Rekordbox would).
        lib.conn
            .execute(
                "UPDATE tracks SET waveform = x'0909', waveform_bands = x'0a0a' WHERE title = 'B'",
                [],
            )
            .unwrap();
        let ids = lib.own_pending_analysis(5).unwrap();
        assert_eq!(ids.len(), 2);
        for t in &ids {
            lib.own_save_analysis(
                t.id,
                None,
                &[],
                Some("Am"),
                &preview,
                Some("no steady beat found"),
            )
            .unwrap();
        }
        let key = |title: &str| {
            let id = ids.iter().find(|t| t.title == title).unwrap().id;
            lib.playback_track(id).unwrap().musical_key
        };
        assert_eq!(key("A").as_deref(), Some("Am"));
        assert_eq!(key("B").as_deref(), Some("Gm"));
        // The same for the list preview: filled where there is none.
        let wave = |title: &str| -> Option<Vec<u8>> {
            let id = ids.iter().find(|t| t.title == title).unwrap().id;
            lib.conn
                .query_row("SELECT waveform FROM tracks WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        assert_eq!(wave("A"), Some(vec![1, 2, 3]));
        assert_eq!(wave("B"), Some(vec![9, 9]));
        let bands = |title: &str| -> Option<Vec<u8>> {
            let id = ids.iter().find(|t| t.title == title).unwrap().id;
            lib.conn
                .query_row(
                    "SELECT waveform_bands FROM tracks WHERE id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(bands("A"), Some(vec![4, 5, 6]));
        assert_eq!(bands("B"), Some(vec![10, 10]));
    }

    #[test]
    fn analysis_is_queued_once_and_kept() {
        use crate::model::BeatMarker;
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3", "A"), track("/m/b.mp3", "B")], None)
            .unwrap();
        assert_eq!(lib.own_pending_count().unwrap(), 2);
        let first = lib.own_pending_analysis(1).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].title, "A");
        let grid = [BeatMarker {
            position_ms: 120.0,
            bpm: 128.02,
            beats_per_bar: 4,
            beat_number: 3,
        }];
        lib.own_save_analysis(
            first[0].id,
            Some(128.02),
            &grid,
            None,
            &crate::audio::waveform::Preview::default(),
            None,
        )
        .unwrap();
        // A is done; B is next; a failure counts as done (not retried).
        let next = lib.own_pending_analysis(5).unwrap();
        assert_eq!(next.len(), 1);
        lib.own_save_analysis(
            next[0].id,
            None,
            &[],
            None,
            &crate::audio::waveform::Preview::default(),
            Some("no steady beat found"),
        )
        .unwrap();
        assert_eq!(lib.own_pending_count().unwrap(), 0);
        // The grid is in the track (what the player and the list read).
        let t = lib.playback_track(first[0].id).unwrap();
        assert_eq!(t.beatgrid, grid);
        assert_eq!(t.bpm, Some(128.02));
        // Analysing again keeps the grid until a new one comes; tracks of
        // other libraries can't be queued.
        assert_eq!(lib.own_queue_analysis(&[first[0].id, 999_999]).unwrap(), 1);
        assert_eq!(lib.own_pending_count().unwrap(), 1);
        assert_eq!(lib.playback_track(first[0].id).unwrap().beatgrid, grid);
        lib.own_save_analysis(
            first[0].id,
            None,
            &[],
            None,
            &crate::audio::waveform::Preview::default(),
            Some("no steady beat found"),
        )
        .unwrap();
        assert_eq!(lib.playback_track(first[0].id).unwrap().beatgrid, grid);
    }

    #[test]
    fn a_bad_edit_changes_nothing() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_apply_path_edits(&[create("One", false)]).unwrap();
        // The second edit fails (duplicate name): the first isn't kept either.
        let err = lib.own_apply_path_edits(&[create("Two", false), create("One", false)]);
        assert!(err.is_err());
        assert_eq!(names(&lib, None), ["One"]);
        assert!(
            lib.own_apply_path_edits(&[create("Nope / Inside", false)])
                .is_err()
        );
        assert!(
            lib.own_apply_path_edits(&[
                create("Folder", true),
                PathEdit::Move {
                    path: "Folder".into(),
                    parent: "Folder".into(),
                    after: None
                }
            ])
            .is_err()
        );
    }
}
