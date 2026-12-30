//! OpenCrate's own library database (SQLite, via `rusqlite`).
//!
//! Stores the unified model plus OpenCrate-only data (import sources, history).
//! Owns schema migrations. This is the ONLY database OpenCrate writes freely;
//! DJ app databases are written exclusively through `convert` + `backup`.

mod migrations;

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::model::{ParsedLibrary, PlaylistNode, SourceKind};
use crate::{Error, Result};

pub mod dupfiles;
pub mod folders;
mod merge;
mod outbox;
mod own;
mod own_import;
mod own_relink;
mod remote;
pub mod signature;
pub mod smart;
mod soundcache;
pub mod tags;
mod takeover;
pub mod versions;
pub use merge::{DuplicateGroup, DuplicateTrack, Merge, MergeReport};
pub use own::{OwnAdded, PendingTrack};
pub use own_import::{OwnImportOptions, OwnImportPreview, OwnImported};
pub use own_relink::OwnSwitchUndo;
pub use remote::{RemoteDigest, RemoteList, RemoteTrack};
pub use takeover::TakeoverReport;

/// Setting: the primary library's source id, "" for none (see
/// [`Library::primary_library`]).
pub const PRIMARY_LIBRARY: &str = "primary_library";

/// An imported DJ app library.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Source {
    pub id: i64,
    pub kind: SourceKind,
    /// The file (Rekordbox XML) or folder (Engine Library) imported from.
    pub path: String,
    pub name: String,
    /// Unix seconds.
    pub imported_at: i64,
    pub track_count: i64,
    /// State of the source files at import time; `None` for XML imports.
    pub fingerprint: Option<String>,
}

/// A song and what is known about its file (`Library::local_track_files`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LocalTrack {
    pub id: i64,
    pub location: String,
    pub title: String,
    pub artist: String,
    pub size: Option<u64>,
    pub duration_ms: Option<f64>,
}

/// What a person can edit of a track (`Library::track_infos`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrackInfo {
    pub id: i64,
    pub source_id: i64,
    /// `SourceKind::as_str` of its library.
    pub source_kind: String,
    pub location: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub remixer: String,
    pub comment: String,
    pub year: Option<i32>,
}

/// One row of the track table: the columns the UI lists, not the full
/// track with cues and beatgrid.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrackRow {
    pub id: i64,
    pub source_id: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub comment: String,
    /// The user's own tags (names, sorted), see [`tags`].
    pub tags: Vec<String>,
    pub location: String,
    pub file_kind: String,
    pub duration_ms: Option<f64>,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    pub year: Option<i32>,
    pub rating: Option<u8>,
    pub bitrate_kbps: Option<u32>,
    pub date_added: Option<String>,
    pub cue_count: i64,
    /// Tiny overview waveform (0-255 values), if the DJ app analysed it.
    pub waveform: Option<Vec<u8>>,
    /// The same in three bands, one after the other (low, mid, high).
    pub waveform_bands: Option<Vec<u8>>,
    /// Whose cues and loops the track uses, as a short tag: "RB"
    /// (Rekordbox), "EDJ" (Engine DJ) or "OC" (OpenCrate's own). A track of
    /// a DJ library has that library's; a song of OpenCrate's own library
    /// the version chosen for it (`versions`).
    pub cues_from: Option<String>,
    /// Which library that is, in full ("TEILE STICK · OneLibrary").
    pub cues_label: Option<String>,
    /// The same for the beatgrid.
    pub grid_from: Option<String>,
    pub grid_label: Option<String>,
}

/// SQL for the tag and the full name of whose `kind` ("cues" / "grid") data
/// a track (`t`) uses; see [`TrackRow::cues_from`].
fn data_from_sql(kind: &str) -> String {
    let tag = format!(
        "CASE (SELECT s2.kind FROM sources s2 WHERE s2.id = t.source_id)
           WHEN 'opencrate' THEN COALESCE(
             (SELECT CASE WHEN c.origin_kind LIKE 'rekordbox%' THEN 'RB'
                          WHEN c.origin_kind LIKE 'engine%' THEN 'EDJ' ELSE 'OC' END
              FROM version_choice c WHERE c.track_id = t.id AND c.kind = '{kind}'), 'OC')
           ELSE CASE WHEN (SELECT s2.kind FROM sources s2 WHERE s2.id = t.source_id) LIKE 'rekordbox%' THEN 'RB'
                     WHEN (SELECT s2.kind FROM sources s2 WHERE s2.id = t.source_id) LIKE 'engine%' THEN 'EDJ'
                END
         END"
    );
    let label = format!(
        "CASE (SELECT s2.kind FROM sources s2 WHERE s2.id = t.source_id)
           WHEN 'opencrate' THEN COALESCE(
             (SELECT v.origin_label FROM version_choice c
              JOIN track_versions v ON v.track_id = c.track_id AND v.kind = c.kind
               AND v.origin_kind = c.origin_kind AND v.origin_key = c.origin_key
              WHERE c.track_id = t.id AND c.kind = '{kind}' ORDER BY v.id DESC LIMIT 1),
             'OpenCrate''s own')
           ELSE (SELECT s2.name FROM sources s2 WHERE s2.id = t.source_id)
         END"
    );
    format!("{tag}, {label}")
}

/// A playlist or folder, flattened; the frontend rebuilds the tree from
/// `parent_id`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaylistRow {
    pub id: i64,
    pub source_id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub is_folder: bool,
    pub position: i64,
    pub track_count: i64,
}

/// Columns the track list can be sorted by. An enum (not a free string)
/// so user input can never end up inside SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    #[default]
    Title,
    Artist,
    Album,
    Genre,
    Bpm,
    Key,
    Duration,
    Year,
    Rating,
    DateAdded,
    /// File format ("MP3 File", "AIFF File", ...).
    Format,
    Bitrate,
    Label,
    Comment,
    /// Playlist order; only meaningful when filtering by playlist.
    Position,
}

impl SortColumn {
    fn sql(self) -> &'static str {
        match self {
            SortColumn::Title => "t.title COLLATE NOCASE",
            SortColumn::Artist => "t.artist COLLATE NOCASE",
            SortColumn::Album => "t.album COLLATE NOCASE",
            SortColumn::Genre => "t.genre COLLATE NOCASE",
            SortColumn::Bpm => "t.bpm",
            SortColumn::Key => "t.musical_key",
            SortColumn::Duration => "t.duration_ms",
            SortColumn::Year => "t.year",
            SortColumn::Rating => "t.rating",
            SortColumn::DateAdded => "t.date_added",
            SortColumn::Format => "t.file_kind COLLATE NOCASE",
            SortColumn::Bitrate => "t.bitrate_kbps",
            SortColumn::Label => "t.label COLLATE NOCASE",
            SortColumn::Comment => "t.comment COLLATE NOCASE",
            SortColumn::Position => "pt.position",
        }
    }
}

/// What to show in the track list.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TrackQuery {
    pub source_id: Option<i64>,
    pub playlist_id: Option<i64>,
    /// A smart playlist to show (its source and rules); `playlist_id` is
    /// then ignored.
    #[serde(default)]
    pub smart_id: Option<i64>,
    /// Free text; every word must match title, artist, album, genre,
    /// label or comment.
    #[serde(default)]
    pub search: String,
    #[serde(default)]
    pub sort: SortColumn,
    #[serde(default)]
    pub descending: bool,
    pub offset: i64,
    pub limit: i64,
}

/// One page of results plus the total, so the UI can size its scrollbar.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrackPage {
    pub total: i64,
    pub offset: i64,
    pub rows: Vec<TrackRow>,
}

/// Summary returned after an import.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportSummary {
    pub source: Source,
    pub tracks: usize,
    pub playlists: usize,
}

/// Handle to OpenCrate's database. Owns the SQLite connection.
pub struct Library {
    conn: Connection,
}

impl Library {
    /// Open (creating if needed) the database at `path` and migrate it.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Self::init(Connection::open(path)?)
    }

    /// A playlist's path in its library ("Folder / Name").
    pub fn playlist_path(&self, playlist_id: i64) -> Result<String> {
        let mut names = Vec::new();
        let mut id = Some(playlist_id);
        while let Some(current) = id {
            let (name, parent): (String, Option<i64>) = self.conn.query_row(
                "SELECT name, parent_id FROM playlists WHERE id = ?1",
                [current],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            names.push(name);
            id = parent;
            if names.len() > 64 {
                break;
            }
        }
        names.reverse();
        Ok(names.join(" / "))
    }

    /// Imported libraries that hold any of these files.
    pub fn sources_with(&self, locations: &[String]) -> Result<Vec<Source>> {
        let wanted: std::collections::HashSet<&str> =
            locations.iter().map(String::as_str).collect();
        let mut ids = std::collections::BTreeSet::new();
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT source_id, location FROM tracks")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (id, location) = row?;
            if wanted.contains(location.as_str()) {
                ids.insert(id);
            }
        }
        Ok(self
            .sources()?
            .into_iter()
            .filter(|s| ids.contains(&s.id))
            .collect())
    }

    /// Show these ratings (0-5; 0 clears) in the given imported libraries
    /// (the ones they were saved into), not in other libraries that have
    /// the same files.
    pub fn set_ratings(&mut self, source_ids: &[i64], ratings: &[(String, u8)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for &source in source_ids {
            for (location, stars) in ratings {
                let value = (*stars > 0).then_some(i64::from((*stars).min(5)));
                tx.execute(
                    "UPDATE tracks SET rating = ?1 WHERE location = ?2 AND source_id = ?3",
                    rusqlite::params![value, location, source],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The connection, for core modules that keep their own tables here
    /// (`sync`).
    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// An in-memory database, for tests.
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        // WAL: readers don't block the writer, and a crash mid-write can't
        // corrupt the database. foreign_keys is off by default in SQLite.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        tags::register(&conn)?;
        let mut lib = Library { conn };
        migrations::run(&mut lib.conn)?;
        // Repairs songs converted or moved before their key followed the file.
        let repaired = own::refresh_keys(&lib.conn)?;
        if repaired > 0 {
            log::info!("OpenCrate library: repaired the file key of {repaired} songs");
        }
        Ok(lib)
    }

    /// Store a parsed library as a source. Importing the same `kind` +
    /// `path` again replaces the previous import's contents but keeps its
    /// id, so the UI's selection survives a refresh. `fingerprint` records
    /// the state of the source files (see `parsers::fingerprint`).
    ///
    /// All-or-nothing: everything happens in one transaction, which is
    /// rolled back if any step fails (including on early return via `?`,
    /// because the transaction rolls back when dropped uncommitted).
    pub fn import(
        &mut self,
        kind: SourceKind,
        path: &str,
        name: &str,
        parsed: &ParsedLibrary,
        fingerprint: Option<&str>,
    ) -> Result<ImportSummary> {
        let tx = self.conn.transaction()?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT id FROM sources WHERE kind = ?1 AND path = ?2",
                params![kind.as_str(), path],
                |r| r.get(0),
            )
            .optional()?;
        let source_id = match existing {
            Some(id) => {
                // ON DELETE CASCADE removes cues, loops, grids and entries.
                tx.execute("DELETE FROM tracks WHERE source_id = ?1", [id])?;
                tx.execute("DELETE FROM playlists WHERE source_id = ?1", [id])?;
                tx.execute(
                    "UPDATE sources SET name = ?1, imported_at = unixepoch(), fingerprint = ?2 WHERE id = ?3",
                    params![name, fingerprint, id],
                )?;
                id
            }
            None => {
                tx.execute(
                    "INSERT INTO sources (kind, path, name, imported_at, fingerprint)
                     VALUES (?1, ?2, ?3, unixepoch(), ?4)",
                    params![kind.as_str(), path, name, fingerprint],
                )?;
                tx.last_insert_rowid()
            }
        };

        // OpenCrate ids of the inserted tracks, by index in `parsed.tracks`.
        let mut track_ids = Vec::with_capacity(parsed.tracks.len());
        let mut playlists = 0;
        // A block scope: the prepared statements borrow `tx`, so they must
        // be dropped (at the closing brace) before `tx.commit()` can take
        // ownership of `tx`. The borrow checker enforces this.
        {
            let mut insert_track = tx.prepare(
                "INSERT INTO tracks (source_id, source_track_id, title, artist, album, genre,
                    label, remixer, comment, location, file_kind, duration_ms, bpm, musical_key,
                    year, rating, play_count, bitrate_kbps, sample_rate_hz, file_size_bytes,
                    date_added, waveform, waveform_bands)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                    ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
            )?;
            let mut insert_cue = tx.prepare(
                "INSERT INTO cues (track_id, slot, position_ms, name, color) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut insert_loop = tx.prepare(
                "INSERT INTO loops (track_id, slot, start_ms, end_ms, name, color)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut insert_beat = tx.prepare(
                "INSERT INTO beatgrid (track_id, position_ms, bpm, beats_per_bar, beat_number)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;

            for (source_track_id, t) in &parsed.tracks {
                insert_track.execute(params![
                    source_id,
                    source_track_id,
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
                    // SQLite integers are signed 64-bit.
                    t.file_size_bytes.map(|s| s as i64),
                    t.date_added,
                    (!t.waveform.is_empty()).then_some(&t.waveform),
                    (!t.waveform_bands.is_empty()).then_some(&t.waveform_bands),
                ])?;
                let track_id = tx.last_insert_rowid();
                track_ids.push(track_id);

                for c in &t.cues {
                    insert_cue.execute(params![
                        track_id,
                        c.slot,
                        c.position_ms,
                        c.name,
                        c.color.map(rgb_to_int)
                    ])?;
                }
                for l in &t.loops {
                    insert_loop.execute(params![
                        track_id,
                        l.slot,
                        l.start_ms,
                        l.end_ms,
                        l.name,
                        l.color.map(rgb_to_int)
                    ])?;
                }
                for b in &t.beatgrid {
                    insert_beat.execute(params![
                        track_id,
                        b.position_ms,
                        b.bpm,
                        b.beats_per_bar,
                        b.beat_number
                    ])?;
                }
            }
        }
        for (position, node) in parsed.playlists.iter().enumerate() {
            insert_playlist(
                &tx,
                source_id,
                None,
                position,
                node,
                &track_ids,
                &mut playlists,
            )?;
        }

        let source = read_source(&tx, source_id)?;
        tx.commit()?;
        log::info!(
            "imported {name} ({}): {} tracks, {playlists} playlists",
            kind.as_str(),
            parsed.tracks.len()
        );
        Ok(ImportSummary {
            source,
            tracks: parsed.tracks.len(),
            playlists,
        })
    }

    /// A stored setting, or `None` if it was never set.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// The primary library (source id): edits made in OpenCrate in it also
    /// go straight into the other libraries (setting [`PRIMARY_LIBRARY`]).
    /// Never chosen: OpenCrate's own library once a library was taken over,
    /// else Rekordbox's own library when Engine DJ's is there too,
    /// so changes reach both without a sync. Chosen "none" (stored as "")
    /// stays none; a chosen library that was removed falls back to that.
    pub fn primary_library(&self) -> Result<Option<i64>> {
        let sources = self.sources()?;
        let chosen = self.setting(PRIMARY_LIBRARY)?;
        if let Some(v) = &chosen {
            if v.is_empty() {
                return Ok(None);
            }
            if let Some(id) = v
                .parse::<i64>()
                .ok()
                .filter(|id| sources.iter().any(|s| s.id == *id))
            {
                return Ok(Some(id));
            }
        }
        // OpenCrate is the main library once a library was taken over
        // (Sync → Main library): its edits go into the others.
        let taken: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_libraries WHERE taken_over_at IS NOT NULL)",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);
        if taken && let Some(own) = sources.iter().find(|s| s.kind == SourceKind::OpenCrate) {
            return Ok(Some(own.id));
        }
        let has_engine = sources.iter().any(|s| s.kind == SourceKind::EngineDj);
        Ok(sources
            .iter()
            .find(|s| s.kind == SourceKind::RekordboxDb)
            .filter(|_| has_engine)
            .map(|s| s.id))
    }

    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn sources(&self) -> Result<Vec<Source>> {
        let mut stmt = self
            .conn
            .prepare(&format!("{SOURCE_SELECT} ORDER BY s.id"))?;
        let rows = stmt.query_map([], source_from_row)?;
        // `collect` into `Result<Vec<_>, _>` stops at the first error.
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn remove_source(&mut self, source_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM sources WHERE id = ?1", [source_id])?;
        Ok(())
    }

    pub fn playlists(&self, source_id: i64) -> Result<Vec<PlaylistRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.source_id, p.parent_id, p.name, p.is_folder, p.position,
                    (SELECT COUNT(*) FROM playlist_tracks pt WHERE pt.playlist_id = p.id)
             FROM playlists p WHERE p.source_id = ?1
             ORDER BY p.parent_id NULLS FIRST, p.position",
        )?;
        let rows = stmt.query_map([source_id], |r| {
            Ok(PlaylistRow {
                id: r.get(0)?,
                source_id: r.get(1)?,
                parent_id: r.get(2)?,
                name: r.get(3)?,
                is_folder: r.get(4)?,
                position: r.get(5)?,
                track_count: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// One page of the track list, filtered, searched and sorted.
    pub fn query_tracks(&self, q: &TrackQuery) -> Result<TrackPage> {
        // Build the WHERE clause from fixed fragments; all user-supplied
        // values go in as bound parameters (`?`), never into the SQL text.
        let mut from = String::from("FROM tracks t");
        // Owned fragment of a smart playlist's rules (`wheres` borrows it).
        let smart_sql: String;
        let mut wheres: Vec<&str> = Vec::new();
        let mut args: Vec<rusqlite::types::Value> = Vec::new();

        if let Some(smart_id) = q.smart_id {
            let sp = self.smart_playlist(smart_id)?;
            let (sql, rule_args) = smart::build_where(&self.conn, sp.match_all, &sp.rules)?;
            smart_sql = sql;
            wheres.push("t.source_id = ?");
            args.push(sp.source_id.into());
            wheres.push(&smart_sql);
            args.extend(rule_args);
        } else if let Some(pid) = q.playlist_id {
            from.push_str(" JOIN playlist_tracks pt ON pt.track_id = t.id");
            wheres.push("pt.playlist_id = ?");
            args.push(pid.into());
        } else if let Some(sid) = q.source_id {
            wheres.push("t.source_id = ?");
            args.push(sid.into());
        }
        for word in q.search.split_whitespace() {
            if let Some(tag) = word.strip_prefix('#').filter(|t| !t.is_empty()) {
                // "#warm-up": songs with a tag whose name starts that way
                // (spaces in a tag's name are written as "-").
                wheres.push(tags::SEARCH_SQL);
                args.push(format!("{}%", escape_like(&tags::name_key(tag))).into());
                continue;
            }
            wheres.push(
                "(t.title LIKE ? ESCAPE '\\' OR t.artist LIKE ? ESCAPE '\\'
                  OR t.album LIKE ? ESCAPE '\\' OR t.genre LIKE ? ESCAPE '\\'
                  OR t.label LIKE ? ESCAPE '\\' OR t.comment LIKE ? ESCAPE '\\')",
            );
            let pattern = format!("%{}%", escape_like(word));
            for _ in 0..6 {
                args.push(pattern.clone().into());
            }
        }
        let where_sql = if wheres.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", wheres.join(" AND "))
        };

        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) {from} {where_sql}"),
            rusqlite::params_from_iter(args.iter()),
            |r| r.get(0),
        )?;

        let sort = if q.sort == SortColumn::Position
            && (q.playlist_id.is_none() || q.smart_id.is_some())
        {
            SortColumn::Title
        } else {
            q.sort
        };
        let dir = if q.descending { "DESC" } else { "ASC" };
        let (cues_from, grid_from) = (data_from_sql("cues"), data_from_sql("grid"));
        let sql = format!(
            "SELECT t.id, t.source_id, t.title, t.artist, t.album, t.genre, t.label, t.location,
                    t.file_kind, t.duration_ms, t.bpm, t.musical_key, t.year, t.rating,
                    t.bitrate_kbps, t.date_added,
                    (SELECT COUNT(*) FROM cues c WHERE c.track_id = t.id), t.waveform, t.waveform_bands,
                    {cues_from}, {grid_from}, t.comment
             {from} {where_sql}
             ORDER BY {} {dir} NULLS LAST, t.id
             LIMIT {} OFFSET {}",
            sort.sql(),
            q.limit.clamp(1, 1000),
            q.offset.max(0),
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(TrackRow {
                id: r.get(0)?,
                source_id: r.get(1)?,
                title: r.get(2)?,
                artist: r.get(3)?,
                album: r.get(4)?,
                genre: r.get(5)?,
                label: r.get(6)?,
                comment: r.get(23)?,
                tags: Vec::new(),
                location: r.get(7)?,
                file_kind: r.get(8)?,
                duration_ms: r.get(9)?,
                bpm: r.get(10)?,
                musical_key: r.get(11)?,
                year: r.get(12)?,
                rating: r.get(13)?,
                bitrate_kbps: r.get(14)?,
                date_added: r.get(15)?,
                cue_count: r.get(16)?,
                waveform: r.get(17)?,
                waveform_bands: r.get(18)?,
                cues_from: r.get(19)?,
                cues_label: r.get(20)?,
                grid_from: r.get(21)?,
                grid_label: r.get(22)?,
            })
        })?;
        let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        self.fill_tags(&mut rows)?;
        Ok(TrackPage {
            total,
            offset: q.offset.max(0),
            rows,
        })
    }
}

const SOURCE_SELECT: &str = "SELECT s.id, s.kind, s.path, s.name, s.imported_at, s.fingerprint,
    (SELECT COUNT(*) FROM tracks t WHERE t.source_id = s.id) FROM sources s";

fn source_from_row(r: &rusqlite::Row) -> rusqlite::Result<Source> {
    let kind: String = r.get(1)?;
    Ok(Source {
        id: r.get(0)?,
        kind: SourceKind::parse(&kind).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                format!("unknown source kind {kind:?}").into(),
            )
        })?,
        path: r.get(2)?,
        name: r.get(3)?,
        imported_at: r.get(4)?,
        fingerprint: r.get(5)?,
        track_count: r.get(6)?,
    })
}

fn read_source(conn: &Connection, id: i64) -> Result<Source> {
    conn.query_row(
        &format!("{SOURCE_SELECT} WHERE s.id = ?1"),
        [id],
        source_from_row,
    )
    .optional()?
    .ok_or_else(|| Error::Unsupported(format!("source {id} vanished during import")))
}

/// Insert a playlist node and (recursively) its children.
fn insert_playlist(
    conn: &Connection,
    source_id: i64,
    parent_id: Option<i64>,
    position: usize,
    node: &PlaylistNode,
    track_ids: &[i64],
    count: &mut usize,
) -> Result<()> {
    let (name, is_folder) = match node {
        PlaylistNode::Folder { name, .. } => (name, true),
        PlaylistNode::Playlist { name, .. } => (name, false),
    };
    conn.execute(
        "INSERT INTO playlists (source_id, parent_id, name, is_folder, position)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![source_id, parent_id, name, is_folder, position as i64],
    )?;
    let id = conn.last_insert_rowid();
    *count += 1;
    match node {
        PlaylistNode::Folder { children, .. } => {
            for (i, child) in children.iter().enumerate() {
                insert_playlist(conn, source_id, Some(id), i, child, track_ids, count)?;
            }
        }
        PlaylistNode::Playlist { tracks, .. } => {
            let mut stmt = conn.prepare_cached(
                "INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES (?1, ?2, ?3)",
            )?;
            for (i, idx) in tracks.iter().enumerate() {
                // Indexes come from the parser; skip rather than panic on
                // a bad one.
                if let Some(track_id) = track_ids.get(*idx) {
                    stmt.execute(params![id, i as i64, track_id])?;
                }
            }
        }
    }
    Ok(())
}

/// Everything the player needs about one track.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaybackTrack {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub location: String,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    /// Which app's timeline the cue/grid positions are on.
    pub source_kind: crate::model::SourceKind,
    pub cues: Vec<crate::model::Cue>,
    pub loops: Vec<crate::model::Loop>,
    pub beatgrid: Vec<crate::model::BeatMarker>,
    /// Which of `cues` / `loops` / `beatgrid` come from edits made in OpenCrate.
    pub edited: EditedParts,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct EditedParts {
    pub cues: bool,
    pub loops: bool,
    pub beatgrid: bool,
}

/// Cues, saved loops and beatgrid edited in OpenCrate for one audio file
/// (None = not edited: the DJ library's own data applies).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackEdits {
    pub cues: Option<Vec<crate::model::Cue>>,
    #[serde(default)]
    pub loops: Option<Vec<crate::model::Loop>>,
    pub beatgrid: Option<Vec<crate::model::BeatMarker>>,
}

impl TrackEdits {
    fn is_empty(&self) -> bool {
        self.cues.is_none() && self.loops.is_none() && self.beatgrid.is_none()
    }
}

/// Memory cues on the same spot (within 1 ms) only once; hot cues as they
/// are. Older OpenCrate versions could store the same memory cue many times.
fn unique_cues(cues: Vec<crate::model::Cue>) -> Vec<crate::model::Cue> {
    let mut seen: Vec<f64> = Vec::new();
    cues.into_iter()
        .filter(|c| {
            if c.slot.is_some() {
                return true;
            }
            if seen.iter().any(|p| (p - c.position_ms).abs() < 1.0) {
                return false;
            }
            seen.push(c.position_ms);
            true
        })
        .collect()
}

/// One file's OpenCrate edits, for listing them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EditedFile {
    pub location: String,
    pub title: String,
    pub artist: String,
    /// When last edited (UTC, `YYYY-MM-DD HH:MM:SS`).
    pub updated_at: String,
    pub edits: TrackEdits,
}

impl Library {
    /// OpenCrate's own edits for the file at `location`.
    pub fn track_edits(&self, location: &str) -> Result<TrackEdits> {
        type Row = (Option<String>, Option<String>, Option<String>);
        let row: Option<Row> = self
            .conn
            .query_row(
                "SELECT cues, loops, beatgrid FROM track_edits WHERE location = ?1",
                [location],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((cues, loops, grid)) = row else {
            return Ok(TrackEdits::default());
        };
        // A damaged entry is ignored rather than breaking playback.
        Ok(TrackEdits {
            cues: cues
                .and_then(|j| serde_json::from_str(&j).ok())
                .map(unique_cues),
            loops: loops.and_then(|j| serde_json::from_str(&j).ok()),
            beatgrid: grid.and_then(|j| serde_json::from_str(&j).ok()),
        })
    }

    /// Every file with edits made in OpenCrate, newest edit first, with a title
    /// and artist from any library that has the file.
    pub fn all_track_edits(&self) -> Result<Vec<EditedFile>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.location, e.cues, e.beatgrid, e.updated_at,
                    e.loops,
                    (SELECT t.title FROM tracks t WHERE t.location = e.location LIMIT 1),
                    (SELECT t.artist FROM tracks t WHERE t.location = e.location LIMIT 1)
             FROM track_edits e ORDER BY e.updated_at DESC, e.location",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (location, cues, grid, updated_at, loops, title, artist) = row?;
            let edits = TrackEdits {
                cues: cues
                    .and_then(|j| serde_json::from_str(&j).ok())
                    .map(unique_cues),
                loops: loops.and_then(|j| serde_json::from_str(&j).ok()),
                beatgrid: grid.and_then(|j| serde_json::from_str(&j).ok()),
            };
            if edits.is_empty() {
                continue; // damaged entry: nothing usable
            }
            let title = title.filter(|t| !t.is_empty()).unwrap_or_else(|| {
                Path::new(&location)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| location.clone())
            });
            out.push(EditedFile {
                location,
                title,
                artist: artist.unwrap_or_default(),
                updated_at,
                edits,
            });
        }
        Ok(out)
    }

    /// Store (or, with every part None, forget) edits for a file.
    pub fn save_track_edits(&mut self, location: &str, edits: &TrackEdits) -> Result<()> {
        if edits.is_empty() {
            self.conn
                .execute("DELETE FROM track_edits WHERE location = ?1", [location])?;
            return Ok(());
        }
        let cues = edits.cues.as_ref().map(serde_json::to_string).transpose()?;
        let loops = edits
            .loops
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let grid = edits
            .beatgrid
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        self.conn.execute(
            "INSERT INTO track_edits (location, cues, loops, beatgrid, updated_at)
             VALUES (?1, ?2, ?3, ?4, datetime('now'))
             ON CONFLICT(location) DO UPDATE SET
               cues = excluded.cues, loops = excluded.loops, beatgrid = excluded.beatgrid,
               updated_at = excluded.updated_at",
            rusqlite::params![location, cues, loops, grid],
        )?;
        Ok(())
    }

    /// The audio files in these playlists, including everything inside
    /// these folders (for clearing their album art from the cache).
    pub fn playlist_locations(&self, playlist_ids: &[i64]) -> Result<Vec<String>> {
        let mut out = std::collections::BTreeSet::new();
        let mut stmt = self.conn.prepare(
            "WITH RECURSIVE inside(id) AS (
                 SELECT ?1
                 UNION SELECT p.id FROM playlists p JOIN inside i ON p.parent_id = i.id
             )
             SELECT DISTINCT t.location FROM inside i
             JOIN playlist_tracks pt ON pt.playlist_id = i.id
             JOIN tracks t ON t.id = pt.track_id
             WHERE t.location <> ''",
        )?;
        for id in playlist_ids {
            for row in stmt.query_map([id], |r| r.get::<_, String>(0))? {
                out.insert(row?);
            }
        }
        Ok(out.into_iter().collect())
    }

    /// The location of a track, or None if it isn't in the library.
    pub fn track_location(&self, track_id: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT location FROM tracks WHERE id = ?1",
                [track_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Light listing for batch jobs: `(id, location, title, artist)` of the
    /// tracks of one playlist, one source, or everything (`None`, `None`).
    /// Reads four columns only (no waveforms), in one query.
    pub fn track_refs(
        &self,
        source_id: Option<i64>,
        playlist_id: Option<i64>,
    ) -> Result<Vec<(i64, String, String, String)>> {
        let (sql, arg): (&str, Option<i64>) = match (playlist_id, source_id) {
            (Some(p), _) => (
                "SELECT t.id, t.location, t.title, t.artist FROM tracks t \
                 JOIN playlist_tracks pt ON pt.track_id = t.id WHERE pt.playlist_id = ?1 \
                 ORDER BY pt.position",
                Some(p),
            ),
            (None, Some(s)) => (
                "SELECT id, location, title, artist FROM tracks WHERE source_id = ?1 ORDER BY id",
                Some(s),
            ),
            (None, None) => (
                "SELECT id, location, title, artist FROM tracks ORDER BY id",
                None,
            ),
        };
        let mut stmt = self.conn.prepare(sql)?;
        let map = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?));
        let rows = match arg {
            Some(a) => stmt
                .query_map([a], map)?
                .collect::<std::result::Result<Vec<_>, _>>()?,
            None => stmt
                .query_map([], map)?
                .collect::<std::result::Result<Vec<_>, _>>()?,
        };
        Ok(rows)
    }

    /// The songs of the libraries on this computer (OpenCrate's own,
    /// Rekordbox's `master.db`, Engine DJ's) with what is known about their
    /// files, for finding files that moved. Sticks and XML snapshots are
    /// left out: their files aren't meant to be on this computer's disk.
    pub fn local_track_files(&self) -> Result<Vec<LocalTrack>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.location, t.title, t.artist, t.file_size_bytes, t.duration_ms
             FROM tracks t JOIN sources s ON s.id = t.source_id
             WHERE s.kind IN ('opencrate', 'rekordbox_db', 'engine_dj') ORDER BY t.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(LocalTrack {
                id: r.get(0)?,
                location: r.get(1)?,
                title: r.get(2)?,
                artist: r.get(3)?,
                size: r.get::<_, Option<i64>>(4)?.map(|v| v.max(0) as u64),
                duration_ms: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// The info of tracks (by id) as it is in the library: where each
    /// comes from and the fields a person can edit.
    pub fn track_infos(&self, ids: &[i64]) -> Result<Vec<TrackInfo>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.source_id, s.kind, t.location, t.title, t.artist, t.album, t.genre,
                    t.label, t.remixer, t.comment, t.year
             FROM tracks t JOIN sources s ON s.id = t.source_id WHERE t.id = ?1",
        )?;
        let mut out = Vec::new();
        for id in ids {
            let row = stmt
                .query_row([id], |r| {
                    Ok(TrackInfo {
                        id: r.get(0)?,
                        source_id: r.get(1)?,
                        source_kind: r.get::<_, String>(2)?,
                        location: r.get(3)?,
                        title: r.get(4)?,
                        artist: r.get(5)?,
                        album: r.get(6)?,
                        genre: r.get(7)?,
                        label: r.get(8)?,
                        remixer: r.get(9)?,
                        comment: r.get(10)?,
                        year: r.get(11)?,
                    })
                })
                .optional()?;
            out.extend(row);
        }
        Ok(out)
    }

    /// Set text fields (`("title", value)`, ... and `"year"` as digits, ""
    /// for none) on OpenCrate's own copy of the song at `location`, after
    /// they were written to the file and the DJ apps.
    pub fn own_set_info(
        &mut self,
        location: &str,
        fields: &[(crate::cleanup::Field, String)],
    ) -> Result<()> {
        use crate::cleanup::Field;
        let source = self.own_source()?;
        let tx = self.conn.transaction()?;
        for (field, value) in fields {
            // `column` is one of the fixed names below, never user input.
            let column = match field {
                Field::Title => "title",
                Field::Artist => "artist",
                Field::Album => "album",
                Field::Genre => "genre",
                Field::Label => "label",
                Field::Remixer => "remixer",
                Field::Comment => "comment",
                Field::Year => {
                    tx.execute(
                        "UPDATE tracks SET year = ?1 WHERE source_id = ?2 AND location = ?3",
                        params![value.trim().parse::<i64>().ok(), source.id, location],
                    )?;
                    continue;
                }
            };
            tx.execute(
                &format!("UPDATE tracks SET {column} = ?1 WHERE source_id = ?2 AND location = ?3"),
                params![value, source.id, location],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Track ids (in every library) for these audio files.
    pub fn track_ids_for_locations(&self, locations: &[String]) -> Result<Vec<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM tracks WHERE location = ?1")?;
        let mut out = Vec::new();
        for l in locations {
            for row in stmt.query_map([l], |r| r.get::<_, i64>(0))? {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// A track with its cues, loops and beatgrid, for playback.
    /// The library a track was read from, and its file.
    pub fn track_home(&self, id: i64) -> Result<(i64, String)> {
        Ok(self.conn.query_row(
            "SELECT source_id, location FROM tracks WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn playback_track(&self, id: i64) -> Result<PlaybackTrack> {
        use crate::model::{BeatMarker, Cue, Loop, SourceKind};
        let (title, artist, location, bpm, musical_key, kind): (
            String,
            String,
            String,
            Option<f64>,
            Option<String>,
            String,
        ) = self.conn.query_row(
            "SELECT t.title, t.artist, t.location, t.bpm, t.musical_key, s.kind
             FROM tracks t JOIN sources s ON s.id = t.source_id WHERE t.id = ?1",
            [id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )?;
        let source_kind = SourceKind::parse(&kind)
            .ok_or_else(|| Error::Unsupported(format!("unknown library kind {kind}")))?;
        let color = |c: Option<i64>| {
            c.map(|c| crate::model::Rgb {
                r: (c >> 16) as u8,
                g: (c >> 8) as u8,
                b: c as u8,
            })
        };
        let mut stmt = self.conn.prepare(
            "SELECT slot, position_ms, name, color FROM cues WHERE track_id = ?1 ORDER BY position_ms",
        )?;
        let cues = stmt
            .query_map([id], |r| {
                Ok(Cue {
                    slot: r.get(0)?,
                    position_ms: r.get(1)?,
                    name: r.get(2)?,
                    color: color(r.get(3)?),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut stmt = self.conn.prepare(
            "SELECT slot, start_ms, end_ms, name, color FROM loops WHERE track_id = ?1 ORDER BY start_ms",
        )?;
        let loops = stmt
            .query_map([id], |r| {
                Ok(Loop {
                    slot: r.get(0)?,
                    start_ms: r.get(1)?,
                    end_ms: r.get(2)?,
                    name: r.get(3)?,
                    color: color(r.get(4)?),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut stmt = self.conn.prepare(
            "SELECT position_ms, bpm, beats_per_bar, beat_number FROM beatgrid
             WHERE track_id = ?1 ORDER BY position_ms",
        )?;
        let beatgrid = stmt
            .query_map([id], |r| {
                Ok(BeatMarker {
                    position_ms: r.get(0)?,
                    bpm: r.get(1)?,
                    beats_per_bar: r.get(2)?,
                    beat_number: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // A song of OpenCrate's own library may use another library's
        // version of its cues or grid (`versions`; positions are already on
        // OpenCrate's timeline). No choice: its own data, as before.
        let (mut cues, mut loops, mut beatgrid) = (cues, loops, beatgrid);
        if source_kind == SourceKind::OpenCrate {
            use versions::VersionKind;
            if let Some(set) = self
                .chosen_version(id, VersionKind::Cues)?
                .and_then(|v| v.cue_set())
            {
                cues = set.cues;
                loops = set.loops;
            }
            if let Some(grid) = self
                .chosen_version(id, VersionKind::Grid)?
                .and_then(|v| v.grid())
            {
                beatgrid = grid;
            }
        }
        Ok(PlaybackTrack {
            id,
            title,
            artist,
            location,
            bpm,
            musical_key,
            source_kind,
            cues,
            loops,
            beatgrid,
            edited: EditedParts::default(),
        })
    }
}

fn rgb_to_int(c: crate::model::Rgb) -> i64 {
    ((c.r as i64) << 16) | ((c.g as i64) << 8) | c.b as i64
}

/// Escape `%`, `_` and `\` so a search for "100%" matches literally.
fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {

    #[test]
    fn rekordbox_is_primary_unless_chosen_otherwise() {
        let mut lib = Library::open_in_memory().unwrap();
        let empty = ParsedLibrary::default();
        let rb = lib
            .import(SourceKind::RekordboxDb, "/rb", "Rekordbox", &empty, None)
            .unwrap()
            .source
            .id;
        // Rekordbox alone: nothing to pass edits on to.
        assert_eq!(lib.primary_library().unwrap(), None);
        let engine = lib
            .import(SourceKind::EngineDj, "/engine", "Engine DJ", &empty, None)
            .unwrap()
            .source
            .id;
        assert_eq!(lib.primary_library().unwrap(), Some(rb));
        lib.set_setting(PRIMARY_LIBRARY, &engine.to_string())
            .unwrap();
        assert_eq!(lib.primary_library().unwrap(), Some(engine));
        lib.set_setting(PRIMARY_LIBRARY, "").unwrap();
        assert_eq!(lib.primary_library().unwrap(), None);
        // A chosen library that's gone: back to the default.
        lib.set_setting(PRIMARY_LIBRARY, "999").unwrap();
        assert_eq!(lib.primary_library().unwrap(), Some(rb));
    }

    /// What a deck does: stored positions moved onto the decoded audio, then
    /// saved again without an edit. Nothing stored may change.
    #[test]
    fn deck_load_then_save_keeps_the_stored_positions() {
        use crate::audio::mp3::Timeline;
        let mut lib = Library::open_in_memory().unwrap();
        let path = "/music/a.mp3";
        let stored = TrackEdits {
            cues: Some(vec![crate::model::Cue {
                slot: Some(0),
                position_ms: 28.0,
                name: "Start".into(),
                color: None,
            }]),
            loops: Some(vec![crate::model::Loop {
                slot: None,
                start_ms: 30_000.123,
                end_ms: 37_500.456,
                name: String::new(),
                color: None,
            }]),
            beatgrid: Some(vec![crate::model::BeatMarker {
                position_ms: 54.0,
                bpm: 128.0,
                beats_per_bar: 4,
                beat_number: 1,
            }]),
        };
        lib.save_track_edits(path, &stored).unwrap();
        for samples in [0.0, 1105.0, 2257.0] {
            let timeline = Timeline {
                ahead_ms: samples / 44_100.0 * 1000.0,
            };
            let mut deck = lib.track_edits(path).unwrap();
            for to_deck in [true, false] {
                let (cues, loops, grid) = (
                    deck.cues.as_deref_mut().unwrap(),
                    deck.loops.as_deref_mut().unwrap(),
                    deck.beatgrid.as_deref_mut().unwrap(),
                );
                if to_deck {
                    timeline.to_decoded(cues, loops, grid);
                } else {
                    timeline.to_stored(cues, loops, grid);
                }
            }
            lib.save_track_edits(path, &deck).unwrap();
            assert_eq!(lib.track_edits(path).unwrap(), stored);
        }
    }

    #[test]
    fn track_edits_round_trip_and_clear() {
        use crate::model::{BeatMarker, Cue};
        let mut lib = Library::open_in_memory().unwrap();
        let path = "/music/a.mp3";
        assert_eq!(lib.track_edits(path).unwrap(), TrackEdits::default());
        let edits = TrackEdits {
            cues: Some(vec![Cue {
                slot: Some(0),
                position_ms: 1234.5,
                name: "Drop".into(),
                color: None,
            }]),
            loops: Some(vec![crate::model::Loop {
                slot: None,
                start_ms: 1000.0,
                end_ms: 2875.0,
                name: "Intro".into(),
                color: None,
            }]),
            beatgrid: Some(vec![BeatMarker {
                position_ms: 12.0,
                bpm: 128.0,
                beats_per_bar: 4,
                beat_number: 1,
            }]),
        };
        lib.save_track_edits(path, &edits).unwrap();
        assert_eq!(lib.track_edits(path).unwrap(), edits);
        // Only the grid edited.
        let grid_only = TrackEdits {
            cues: None,
            loops: None,
            ..edits.clone()
        };
        lib.save_track_edits(path, &grid_only).unwrap();
        assert_eq!(lib.track_edits(path).unwrap(), grid_only);
        // Stacked duplicate memory cues read back once.
        let memory = |ms: f64| crate::model::Cue {
            slot: None,
            position_ms: ms,
            name: String::new(),
            color: None,
        };
        let dup = TrackEdits {
            cues: Some(vec![
                memory(500.0),
                memory(500.0),
                memory(500.4),
                memory(900.0),
            ]),
            loops: None,
            beatgrid: None,
        };
        lib.save_track_edits("/m/dup.mp3", &dup).unwrap();
        assert_eq!(
            lib.track_edits("/m/dup.mp3").unwrap().cues.unwrap().len(),
            2
        );
        lib.save_track_edits("/m/dup.mp3", &TrackEdits::default())
            .unwrap();
        assert_eq!(lib.all_track_edits().unwrap().len(), 1);
        assert_eq!(lib.all_track_edits().unwrap()[0].edits, grid_only);
        lib.save_track_edits(path, &TrackEdits::default()).unwrap();
        assert_eq!(lib.track_edits(path).unwrap(), TrackEdits::default());
        assert!(lib.all_track_edits().unwrap().is_empty());
    }

    use super::*;
    use crate::parsers::rekordbox_xml;

    const XML: &str = r#"<DJ_PLAYLISTS Version="1.0.0"><COLLECTION Entries="3">
      <TRACK TrackID="1" Name="Alpha" Artist="Zed" Genre="House" AverageBpm="124" Location="file://localhost/a.mp3">
        <POSITION_MARK Type="0" Start="1" Num="0"/>
      </TRACK>
      <TRACK TrackID="2" Name="Beta" Artist="Yan" Genre="Techno" AverageBpm="130" Location="file://localhost/b.mp3"/>
      <TRACK TrackID="3" Name="100% Gamma" Artist="Xu" Genre="House" Location="file://localhost/c.mp3"/>
    </COLLECTION><PLAYLISTS><NODE Type="0" Name="ROOT">
      <NODE Type="0" Name="Folder"><NODE Type="1" Name="Set" KeyType="0">
        <TRACK Key="3"/><TRACK Key="1"/>
      </NODE></NODE>
    </NODE></PLAYLISTS></DJ_PLAYLISTS>"#;

    fn lib_with_sample() -> (Library, i64) {
        let mut lib = Library::open_in_memory().unwrap();
        let parsed = rekordbox_xml::parse_str(XML).unwrap();
        let s = lib
            .import(SourceKind::RekordboxXml, "/x.xml", "x.xml", &parsed, None)
            .unwrap();
        (lib, s.source.id)
    }

    fn titles(page: &TrackPage) -> Vec<&str> {
        page.rows.iter().map(|r| r.title.as_str()).collect()
    }

    fn query(source_id: i64) -> TrackQuery {
        TrackQuery {
            source_id: Some(source_id),
            limit: 100,
            ..Default::default()
        }
    }

    #[test]
    fn import_and_list() {
        let (lib, sid) = lib_with_sample();
        let sources = lib.sources().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].track_count, 3);

        let page = lib.query_tracks(&query(sid)).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(titles(&page), ["100% Gamma", "Alpha", "Beta"]);
        assert_eq!(page.rows[1].cue_count, 1);
    }

    #[test]
    fn playlist_locations_include_folder_contents() {
        let (lib, sid) = lib_with_sample();
        let rows = lib.playlists(sid).unwrap();
        let folder = rows.iter().find(|p| p.is_folder).unwrap().id;
        let set = rows.iter().find(|p| !p.is_folder).unwrap().id;
        let from_folder = lib.playlist_locations(&[folder]).unwrap();
        assert_eq!(from_folder.len(), 2);
        assert_eq!(lib.playlist_locations(&[set]).unwrap(), from_folder);
        let ids = lib.track_ids_for_locations(&from_folder).unwrap();
        assert_eq!(ids.len(), 2);
        assert_eq!(
            lib.track_location(ids[0]).unwrap().as_deref(),
            Some(from_folder[0].as_str())
        );
    }

    #[test]
    fn reimport_replaces_instead_of_duplicating() {
        let (mut lib, _) = lib_with_sample();
        let parsed = rekordbox_xml::parse_str(XML).unwrap();
        lib.import(SourceKind::RekordboxXml, "/x.xml", "x.xml", &parsed, None)
            .unwrap();
        let sources = lib.sources().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].track_count, 3);
    }

    #[test]
    fn reimport_keeps_source_id_and_stores_fingerprint() {
        let (mut lib, sid) = lib_with_sample();
        let parsed = rekordbox_xml::parse_str(XML).unwrap();
        let again = lib
            .import(
                SourceKind::RekordboxXml,
                "/x.xml",
                "x.xml",
                &parsed,
                Some("fp"),
            )
            .unwrap();
        assert_eq!(again.source.id, sid);
        assert_eq!(again.source.fingerprint.as_deref(), Some("fp"));
    }

    #[test]
    fn settings_round_trip() {
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.setting("x").unwrap(), None);
        lib.set_setting("x", "1").unwrap();
        lib.set_setting("x", "2").unwrap();
        assert_eq!(lib.setting("x").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn search_sort_and_page() {
        let (lib, sid) = lib_with_sample();
        let mut q = query(sid);
        q.search = "house".into();
        q.sort = SortColumn::Artist;
        let page = lib.query_tracks(&q).unwrap();
        assert_eq!(titles(&page), ["100% Gamma", "Alpha"]);

        q.search = "house zed".into();
        assert_eq!(titles(&lib.query_tracks(&q).unwrap()), ["Alpha"]);

        // `%` is literal, not a wildcard.
        q.search = "100%".into();
        assert_eq!(titles(&lib.query_tracks(&q).unwrap()), ["100% Gamma"]);
        q.search = "0%".into();
        assert_eq!(lib.query_tracks(&q).unwrap().total, 1);

        let mut q = query(sid);
        q.sort = SortColumn::Bpm;
        q.descending = true;
        q.limit = 2;
        q.offset = 1;
        let page = lib.query_tracks(&q).unwrap();
        assert_eq!(page.total, 3);
        // Beta 130, Alpha 124, Gamma (no BPM) last.
        assert_eq!(titles(&page), ["Alpha", "100% Gamma"]);
    }

    #[test]
    fn playlists_keep_tree_and_order() {
        let (lib, sid) = lib_with_sample();
        let pls = lib.playlists(sid).unwrap();
        assert_eq!(pls.len(), 2);
        let folder = &pls[0];
        let set = &pls[1];
        assert!(folder.is_folder);
        assert_eq!(set.parent_id, Some(folder.id));
        assert_eq!(set.track_count, 2);

        let mut q = query(sid);
        q.playlist_id = Some(set.id);
        q.sort = SortColumn::Position;
        assert_eq!(
            titles(&lib.query_tracks(&q).unwrap()),
            ["100% Gamma", "Alpha"]
        );
    }

    #[test]
    fn remove_source_cascades() {
        let (mut lib, sid) = lib_with_sample();
        lib.remove_source(sid).unwrap();
        assert!(lib.sources().unwrap().is_empty());
        let n: i64 = lib
            .conn
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn playback_track_returns_cues_loops_grid_and_waveform() {
        use crate::model::{BeatMarker, Cue, Loop, Rgb, Track};
        let mut lib = Library::open_in_memory().unwrap();
        let track = Track {
            title: "T".into(),
            location: "/m/t.mp3".into(),
            bpm: Some(124.0),
            cues: vec![Cue {
                slot: Some(0),
                position_ms: 1000.0,
                name: "Drop".into(),
                color: Some(Rgb {
                    r: 255,
                    g: 0,
                    b: 10,
                }),
            }],
            loops: vec![Loop {
                slot: None,
                start_ms: 2000.0,
                end_ms: 4000.0,
                name: String::new(),
                color: None,
            }],
            beatgrid: vec![BeatMarker {
                position_ms: 50.0,
                bpm: 124.0,
                beats_per_bar: 4,
                beat_number: 1,
            }],
            waveform: vec![1, 2, 3],
            ..Track::default()
        };
        let parsed = ParsedLibrary {
            tracks: vec![("1".into(), track.clone())],
            playlists: vec![],
        };
        let s = lib
            .import(SourceKind::EngineDj, "/lib", "lib", &parsed, None)
            .unwrap();
        let page = lib
            .query_tracks(&TrackQuery {
                source_id: Some(s.source.id),
                ..TrackQuery::default()
            })
            .unwrap();
        assert_eq!(page.rows[0].waveform.as_deref(), Some(&[1u8, 2, 3][..]));
        let p = lib.playback_track(page.rows[0].id).unwrap();
        assert_eq!(p.source_kind, SourceKind::EngineDj);
        assert_eq!(p.cues, track.cues);
        assert_eq!(p.loops, track.loops);
        assert_eq!(p.beatgrid, track.beatgrid);
        assert_eq!(p.bpm, Some(124.0));
    }
}
