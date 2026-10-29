//! What OpenCrate's own library tells a player through the remote library
//! (`krate-remote`): playlists, track lists and track details. Read-only,
//! and only OpenCrate's own songs: a player never sees another library's.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use rusqlite::{OptionalExtension, params};

use crate::convert::engine_dj::{
    PlayerCue, PlayerLoop, cues_from_player, grid_from_player, player_performance,
};
use crate::model::{SourceKind, Track};

use super::Library;
use crate::Result;

/// A song as the remote library shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RemoteTrack {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub comment: String,
    pub location: String,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    /// 0-5 stars.
    pub rating: Option<u8>,
    pub year: Option<i32>,
    pub duration_ms: Option<f64>,
    /// `YYYY-MM-DD`.
    pub date_added: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub file_size_bytes: Option<u64>,
    /// Engine's overview waveform, uncompressed, if made at analysis.
    pub engine_overview: Option<Vec<u8>>,
}

/// What players see of the library, as hashes (see `Library::remote_digest`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteDigest {
    /// The playlist and folder tree.
    pub tree: u64,
    /// Playlist id to its songs in order.
    pub playlists: HashMap<i64, u64>,
    /// Song id to its details.
    pub tracks: HashMap<i64, u64>,
    /// Song id to its cues, loops and grid (and which version it uses).
    pub performance: HashMap<i64, u64>,
}

/// A playlist or folder of OpenCrate's own library.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteList {
    pub id: i64,
    pub name: String,
    pub is_folder: bool,
    pub children: Vec<RemoteList>,
}

impl Library {
    /// OpenCrate's own playlists and folders as a tree (in the order shown).
    pub fn remote_lists(&mut self) -> Result<Vec<RemoteList>> {
        let source = self.own_source()?;
        let rows = self.playlists(source.id)?;
        fn build(rows: &[super::PlaylistRow], parent: Option<i64>) -> Vec<RemoteList> {
            rows.iter()
                .filter(|r| r.parent_id == parent)
                .map(|r| RemoteList {
                    id: r.id,
                    name: r.name.clone(),
                    is_folder: r.is_folder,
                    children: build(rows, Some(r.id)),
                })
                .collect()
        }
        Ok(build(&rows, None))
    }

    /// Every song of OpenCrate's own library, by title.
    pub fn remote_all_ids(&mut self) -> Result<Vec<i64>> {
        let source = self.own_source()?;
        let mut stmt = self.conn.prepare(
            "SELECT id FROM tracks WHERE source_id = ?1 ORDER BY title COLLATE NOCASE, id",
        )?;
        let ids = stmt
            .query_map([source.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// The songs of one of OpenCrate's own playlists, in order. A folder gives
    /// the songs of everything inside it.
    pub fn remote_list_ids(&mut self, playlist_id: i64) -> Result<Vec<i64>> {
        let source = self.own_source()?;
        let mut stmt = self.conn.prepare(
            "WITH RECURSIVE tree(id) AS (
               SELECT id FROM playlists WHERE id = ?1 AND source_id = ?2
               UNION ALL
               SELECT p.id FROM playlists p JOIN tree t ON p.parent_id = t.id)
             SELECT pt.track_id FROM playlist_tracks pt
             JOIN tree ON tree.id = pt.playlist_id
             ORDER BY tree.id, pt.position",
        )?;
        let ids = stmt
            .query_map(params![playlist_id, source.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Songs whose title, artist or album contain `text`.
    pub fn remote_search_ids(&mut self, text: &str) -> Result<Vec<i64>> {
        let source = self.own_source()?;
        let like = format!(
            "%{}%",
            text.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let mut stmt = self.conn.prepare(
            "SELECT id FROM tracks WHERE source_id = ?1
               AND (title LIKE ?2 ESCAPE '\\' OR artist LIKE ?2 ESCAPE '\\' OR album LIKE ?2 ESCAPE '\\')
             ORDER BY title COLLATE NOCASE, id",
        )?;
        let ids = stmt
            .query_map(params![source.id, like], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Songs of OpenCrate's own library by id (others are skipped), in the
    /// order asked for.
    pub fn remote_tracks(&mut self, ids: &[i64]) -> Result<Vec<RemoteTrack>> {
        let source = self.own_source()?;
        let mut stmt = self.conn.prepare(
            "SELECT id, title, artist, album, genre, label, comment, location, bpm, musical_key,
                    rating, year, duration_ms, date_added, sample_rate_hz, file_size_bytes,
                    engine_overview
             FROM tracks WHERE id = ?1 AND source_id = ?2",
        )?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let row = stmt
                .query_row(params![id, source.id], |r| {
                    Ok(RemoteTrack {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        artist: r.get(2)?,
                        album: r.get(3)?,
                        genre: r.get(4)?,
                        label: r.get(5)?,
                        comment: r.get(6)?,
                        location: r.get(7)?,
                        bpm: r.get(8)?,
                        musical_key: r.get(9)?,
                        rating: r.get::<_, Option<i64>>(10)?.map(|n| n as u8),
                        year: r.get(11)?,
                        duration_ms: r.get(12)?,
                        date_added: r.get(13)?,
                        sample_rate_hz: r.get::<_, Option<i64>>(14)?.map(|n| n as u32),
                        file_size_bytes: r.get::<_, Option<i64>>(15)?.map(|n| n as u64),
                        engine_overview: r.get(16)?,
                    })
                })
                .optional()?;
            out.extend(row);
        }
        Ok(out)
    }

    /// What a player did to the cues, loops and beatgrid of song `track_id`:
    /// they become OpenCrate's own edit of the song (the DJ libraries'
    /// versions are not touched), and what was used until now is kept as a
    /// version. `Ok(false)` when nothing differs (a player sends everything
    /// again when it is switched off, and with every cue edit).
    pub fn remote_store_player_cues(
        &mut self,
        track_id: i64,
        cues: Option<&[PlayerCue]>,
        loops: Option<&[PlayerLoop]>,
        beat_data: Option<&[u8]>,
    ) -> Result<bool> {
        let Some(track) = self.remote_track_model(track_id)? else {
            return Ok(false);
        };
        // A part the player didn't send stays as it is: it counts as sent
        // back unchanged.
        let Some(given) = player_performance(&track) else {
            return Ok(false);
        };
        let Some((new_cues, new_loops)) = cues_from_player(
            &track,
            cues.unwrap_or(&given.hot_cues),
            loops.unwrap_or(&given.loops),
        ) else {
            return Ok(false);
        };
        let new_grid = beat_data.and_then(|b| grid_from_player(&track, b));
        let cues_changed = new_cues != track.cues || new_loops != track.loops;
        if !cues_changed && new_grid.is_none() {
            return Ok(false);
        }
        let origin = |what: &str| super::versions::VersionOrigin {
            kind: SourceKind::OpenCrate,
            key: format!("before-player-{what}"),
            label: format!("OpenCrate, before a player changed the {what}"),
        };
        let mut edits = self.track_edits(&track.location)?;
        if cues_changed {
            if !track.cues.is_empty() || !track.loops.is_empty() {
                let before = super::versions::CueSet {
                    cues: track.cues.clone(),
                    loops: track.loops.clone(),
                };
                self.keep_version(
                    track_id,
                    super::versions::VersionKind::Cues,
                    &origin("cues"),
                    &before,
                )?;
            }
            edits.cues = Some(new_cues);
            edits.loops = Some(new_loops);
        }
        if let Some(grid) = new_grid {
            if !track.beatgrid.is_empty() {
                self.keep_version(
                    track_id,
                    super::versions::VersionKind::Grid,
                    &origin("grid"),
                    &track.beatgrid,
                )?;
            }
            edits.beatgrid = Some(grid);
        }
        self.save_track_edits(&track.location, &edits)?;
        log::info!(
            "remote library: edits of {} came from a player",
            track.location
        );
        Ok(true)
    }

    /// Fingerprints of songs' cues, loops, grid and chosen version (of one
    /// song, or all).
    fn performance_hashes(&self, source_id: i64, only: Option<i64>) -> Result<HashMap<i64, u64>> {
        let mut hashers: HashMap<i64, std::collections::hash_map::DefaultHasher> = HashMap::new();
        // `sql` yields the song id first, then what to hash (as text).
        let mut add = |sql: &str, columns: usize| -> Result<()> {
            let mut stmt = self.conn.prepare(sql)?;
            let rows = stmt.query_map(params![source_id, only], |r| {
                let mut parts = Vec::with_capacity(columns);
                for i in 1..=columns {
                    parts.push(format!("{:?}", r.get::<_, rusqlite::types::Value>(i)?));
                }
                Ok((r.get::<_, i64>(0)?, parts))
            })?;
            for row in rows {
                let (id, parts) = row?;
                let h = hashers.entry(id).or_default();
                sql.len().hash(h);
                parts.hash(h);
            }
            Ok(())
        };
        add(
            "SELECT c.track_id, c.slot, c.position_ms, c.name, c.color FROM cues c
             JOIN tracks t ON t.id = c.track_id WHERE t.source_id = ?1 AND (?2 IS NULL OR t.id = ?2) ORDER BY c.track_id, c.id",
            4,
        )?;
        add(
            "SELECT l.track_id, l.slot, l.start_ms, l.end_ms, l.name, l.color FROM loops l
             JOIN tracks t ON t.id = l.track_id WHERE t.source_id = ?1 AND (?2 IS NULL OR t.id = ?2) ORDER BY l.track_id, l.id",
            5,
        )?;
        add(
            "SELECT b.track_id, b.position_ms, b.bpm, b.beats_per_bar, b.beat_number FROM beatgrid b
             JOIN tracks t ON t.id = b.track_id WHERE t.source_id = ?1 AND (?2 IS NULL OR t.id = ?2) ORDER BY b.track_id, b.id",
            4,
        )?;
        add(
            "SELECT t.id, e.cues, e.loops, e.beatgrid FROM track_edits e
             JOIN tracks t ON t.location = e.location WHERE t.source_id = ?1 AND (?2 IS NULL OR t.id = ?2) ORDER BY t.id",
            3,
        )?;
        add(
            "SELECT v.track_id, v.kind, v.origin_kind, v.origin_key FROM version_choice v
             JOIN tracks t ON t.id = v.track_id WHERE t.source_id = ?1 AND (?2 IS NULL OR t.id = ?2) ORDER BY v.track_id, v.kind",
            3,
        )?;
        Ok(hashers
            .into_iter()
            .map(|(id, h)| (id, h.finish()))
            .collect())
    }

    /// The fingerprint of one song's cues, loops and grid (as in the digest).
    pub fn remote_performance_hash(&mut self, track_id: i64) -> Result<Option<u64>> {
        let source = self.own_source()?;
        Ok(self
            .performance_hashes(source.id, Some(track_id))?
            .remove(&track_id))
    }

    /// A fingerprint of what players see (the playlist tree, each playlist's
    /// songs, each song's details), to tell what changed between two looks
    /// without reading artwork or waveforms.
    pub fn remote_digest(&mut self) -> Result<RemoteDigest> {
        let source = self.own_source()?;
        let tree = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            format!("{:?}", self.remote_lists()?).hash(&mut h);
            h.finish()
        };
        let mut playlists: HashMap<i64, u64> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT pt.playlist_id, pt.track_id FROM playlist_tracks pt
                 JOIN playlists p ON p.id = pt.playlist_id
                 WHERE p.source_id = ?1 ORDER BY pt.playlist_id, pt.position",
            )?;
            let rows = stmt.query_map([source.id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?;
            let mut hashers: HashMap<i64, std::collections::hash_map::DefaultHasher> =
                HashMap::new();
            for row in rows {
                let (list, track) = row?;
                track.hash(hashers.entry(list).or_default());
            }
            for (list, h) in hashers {
                playlists.insert(list, h.finish());
            }
        }
        let mut tracks: HashMap<i64, u64> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, title, artist, album, genre, label, comment, bpm, musical_key,
                        rating, year, duration_ms
                 FROM tracks WHERE source_id = ?1",
            )?;
            let rows = stmt.query_map([source.id], |r| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                for i in 1..=6 {
                    r.get::<_, String>(i)?.hash(&mut h);
                }
                r.get::<_, Option<f64>>(7)?.map(f64::to_bits).hash(&mut h);
                r.get::<_, Option<String>>(8)?.hash(&mut h);
                r.get::<_, Option<i64>>(9)?.hash(&mut h);
                r.get::<_, Option<i64>>(10)?.hash(&mut h);
                r.get::<_, Option<f64>>(11)?.map(f64::to_bits).hash(&mut h);
                Ok((r.get::<_, i64>(0)?, h.finish()))
            })?;
            for row in rows {
                let (id, hash) = row?;
                tracks.insert(id, hash);
            }
        }
        let performance = self.performance_hashes(source.id, None)?;
        Ok(RemoteDigest {
            tree,
            playlists,
            tracks,
            performance,
        })
    }

    /// This installation's ids for the remote library: the 16-byte id in the
    /// discovery answer and the id of the library every track id carries
    /// (`"<track id> <library id>"`). Made once and kept.
    pub fn remote_ids(&mut self) -> Result<([u8; 16], String)> {
        let instance = match self.setting("remote_instance_id")? {
            Some(s) => s,
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                self.set_setting("remote_instance_id", &id)?;
                id
            }
        };
        let library = match self.setting("remote_library_id")? {
            Some(s) => s,
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                self.set_setting("remote_library_id", &id)?;
                id
            }
        };
        let bytes = uuid::Uuid::parse_str(&instance)
            .map(|u| *u.as_bytes())
            .unwrap_or([0; 16]);
        Ok((bytes, library))
    }

    /// A song as a [`Track`] with the cues, loops and beatgrid it uses (the
    /// chosen version, then edits made in OpenCrate), for what a player is
    /// told about it. `None` if the song isn't in OpenCrate's own library.
    pub fn remote_track_model(&mut self, id: i64) -> Result<Option<Track>> {
        let Some(row) = self.remote_tracks(&[id])?.into_iter().next() else {
            return Ok(None);
        };
        let played = self.playback_track(id)?;
        let mut track = Track {
            title: row.title,
            artist: row.artist,
            album: row.album,
            genre: row.genre,
            label: row.label,
            comment: row.comment,
            location: row.location,
            duration_ms: row.duration_ms,
            bpm: row.bpm,
            musical_key: row.musical_key,
            year: row.year,
            rating: row.rating,
            sample_rate_hz: row.sample_rate_hz,
            file_size_bytes: row.file_size_bytes,
            date_added: row.date_added,
            engine_overview: row.engine_overview.unwrap_or_default(),
            cues: played.cues,
            loops: played.loops,
            beatgrid: played.beatgrid,
            ..Track::default()
        };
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
        Ok(Some(track))
    }

    /// The small number a player knows song `track_id` by (made when first
    /// asked for, then kept; numbers start at 1 and are never reused).
    pub fn remote_number(&mut self, track_id: i64) -> Result<i64> {
        self.conn.execute(
            "INSERT OR IGNORE INTO remote_ids (track_id) VALUES (?1)",
            [track_id],
        )?;
        Ok(self.conn.query_row(
            "SELECT remote_id FROM remote_ids WHERE track_id = ?1",
            [track_id],
            |r| r.get(0),
        )?)
    }

    /// `remote_number` for several songs, in order.
    pub fn remote_numbers(&mut self, track_ids: &[i64]) -> Result<Vec<i64>> {
        let tx = self.conn.transaction()?;
        let mut out = Vec::with_capacity(track_ids.len());
        {
            let mut insert =
                tx.prepare("INSERT OR IGNORE INTO remote_ids (track_id) VALUES (?1)")?;
            let mut find = tx.prepare("SELECT remote_id FROM remote_ids WHERE track_id = ?1")?;
            for id in track_ids {
                insert.execute([id])?;
                out.push(find.query_row([id], |r| r.get(0))?);
            }
        }
        tx.commit()?;
        Ok(out)
    }

    /// The song a player's number stands for.
    pub fn remote_track_of(&mut self, number: i64) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT track_id FROM remote_ids WHERE remote_id = ?1",
                [number],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Whether `location` is the file of a song in OpenCrate's own library:
    /// a player may download only these.
    pub fn remote_has_file(&mut self, location: &str) -> Result<bool> {
        let source = self.own_source()?;
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE source_id = ?1 AND location = ?2)",
            params![source.id, location],
            |r| r.get(0),
        )?)
    }

    /// The distinct genres, artists, albums, BPMs and keys among the songs
    /// matching `text`, to narrow a search down.
    pub fn remote_filters(&mut self, text: &str) -> Result<[Vec<String>; 5]> {
        let ids = if text.is_empty() {
            self.remote_all_ids()?
        } else {
            self.remote_search_ids(text)?
        };
        let rows = self.remote_tracks(&ids)?;
        let distinct = |f: &dyn Fn(&RemoteTrack) -> Option<String>| {
            let mut seen = std::collections::BTreeSet::new();
            for r in &rows {
                if let Some(v) = f(r).filter(|v| !v.is_empty()) {
                    seen.insert(v);
                }
            }
            seen.into_iter().collect::<Vec<_>>()
        };
        Ok([
            distinct(&|r| Some(r.genre.clone())),
            distinct(&|r| Some(r.artist.clone())),
            distinct(&|r| Some(r.album.clone())),
            distinct(&|r| r.bpm.map(|b| format!("{}", b.round() as i64))),
            distinct(&|r| {
                r.musical_key
                    .as_deref()
                    .and_then(crate::convert::keys::camelot)
            }),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn track(path: &str, title: &str, artist: &str) -> Track {
        Track {
            location: path.into(),
            title: title.into(),
            artist: artist.into(),
            bpm: Some(128.0),
            musical_key: Some("Am".into()),
            ..Track::default()
        }
    }

    #[test]
    fn lists_tracks_search_and_files_of_the_own_library() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(
            &[
                track("/m/b.mp3", "Beta", "X"),
                track("/m/a.mp3", "Alpha", "Y"),
            ],
            Some("Mix"),
        )
        .unwrap();
        let all = lib.remote_all_ids().unwrap();
        let titles: Vec<_> = lib
            .remote_tracks(&all)
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect();
        assert_eq!(titles, ["Alpha", "Beta"], "by title");

        let tree = lib.remote_lists().unwrap();
        assert_eq!(tree[0].name, "Mix");
        assert_eq!(lib.remote_list_ids(tree[0].id).unwrap().len(), 2);

        let found = lib.remote_search_ids("alp").unwrap();
        assert_eq!(found.len(), 1);
        assert!(
            lib.remote_search_ids("100%").unwrap().is_empty(),
            "% is literal"
        );

        // Players get small numbers, the same each time.
        let first = lib.remote_numbers(&all).unwrap();
        assert_eq!(first, [1, 2]);
        assert_eq!(lib.remote_numbers(&[all[1], all[0]]).unwrap(), [2, 1]);
        assert_eq!(lib.remote_track_of(2).unwrap(), Some(all[1]));
        assert_eq!(lib.remote_track_of(99).unwrap(), None);

        assert!(lib.remote_has_file("/m/a.mp3").unwrap());
        assert!(!lib.remote_has_file("/etc/passwd").unwrap());

        let filters = lib.remote_filters("").unwrap();
        assert_eq!(filters[1], ["X", "Y"]);
        assert_eq!(filters[3], ["128"]);
        assert_eq!(filters[4], ["8A"]);
    }

    #[test]
    fn a_players_cues_become_an_edit_and_the_old_ones_are_kept() {
        let mut lib = Library::open_in_memory().unwrap();
        let t = Track {
            sample_rate_hz: Some(44_100),
            ..track("/m/a.flac", "Alpha", "X")
        };
        lib.own_add(&[t], None).unwrap();
        let id = lib.remote_all_ids().unwrap()[0];
        let cue = |ms: f64| crate::model::Cue {
            slot: Some(0),
            position_ms: ms,
            name: "In".into(),
            color: None,
        };
        lib.save_track_edits(
            "/m/a.flac",
            &crate::library::TrackEdits {
                cues: Some(vec![cue(1000.0)]),
                ..Default::default()
            },
        )
        .unwrap();
        let given = crate::convert::engine_dj::player_performance(
            &lib.remote_track_model(id).unwrap().unwrap(),
        )
        .unwrap()
        .hot_cues;
        // The same cues again: nothing changes.
        assert!(
            !lib.remote_store_player_cues(id, Some(&given), None, None)
                .unwrap()
        );
        // Moved on the player to 2 s.
        let mut moved = given.clone();
        moved[0].2 = 2.0 * 44_100.0;
        assert!(
            lib.remote_store_player_cues(id, Some(&moved), None, None)
                .unwrap()
        );
        let now = lib.remote_track_model(id).unwrap().unwrap();
        assert_eq!(now.cues.len(), 1);
        assert!((now.cues[0].position_ms - 2000.0).abs() < 0.01);
        let versions = lib
            .version_history(id, crate::library::versions::VersionKind::Cues)
            .unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].cue_set().unwrap().cues[0].position_ms, 1000.0);
    }

    #[test]
    fn the_digest_notices_changed_songs_and_lists() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.mp3", "Alpha", "X")], Some("Warm up"))
            .unwrap();
        let before = lib.remote_digest().unwrap();
        assert_eq!(before, lib.remote_digest().unwrap());
        lib.own_set_info(
            "/m/a.mp3",
            &[(crate::cleanup::Field::Title, "Alpha (Edit)".into())],
        )
        .unwrap();
        let after = lib.remote_digest().unwrap();
        assert_eq!(after.tree, before.tree);
        assert_eq!(after.playlists, before.playlists);
        assert_ne!(after.tracks, before.tracks);
        lib.own_add(&[track("/m/b.mp3", "Beta", "X")], Some("Warm up"))
            .unwrap();
        let more = lib.remote_digest().unwrap();
        assert_ne!(more.playlists, after.playlists);
        assert_eq!(more.tracks.len(), 2);
        // A cue edit changes the song's cue fingerprint, not its details.
        let id = lib.remote_all_ids().unwrap()[0];
        lib.save_track_edits(
            "/m/a.mp3",
            &crate::library::TrackEdits {
                cues: Some(vec![crate::model::Cue {
                    slot: Some(0),
                    position_ms: 500.0,
                    name: String::new(),
                    color: None,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
        let cued = lib.remote_digest().unwrap();
        assert_ne!(cued.performance.get(&id), more.performance.get(&id));
        assert_eq!(cued.tracks, more.tracks);
    }
}
