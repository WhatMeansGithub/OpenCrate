//! Every version of a song's DJ data (ROADMAP item 5, step 2).
//!
//! A song in OpenCrate's own library keeps what each other library knows
//! about it: cues and loops, beatgrid and track info as Rekordbox's library,
//! Engine DJ's, or a stick's library holds them. Nothing is thrown away:
//! a re-capture adds a version only when it differs from the origin's last
//! one. Which version OpenCrate uses is a separate choice per song and kind
//! (`version_choice`); with no choice, OpenCrate's own data applies.
//!
//! Positions are stored on OpenCrate's timeline (Rekordbox's). Engine DJ
//! positions are moved onto it when captured, and only when that can be done
//! for certain: an MP3 whose start can't be read is reported, not stored.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Library, TrackEdits};
use crate::model::{BeatMarker, Cue, Loop, ParsedLibrary, SourceKind, Track};
use crate::songs::{Certainty, SongIndex};
use crate::{Error, Result};

/// What a version holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    /// Cues and saved loops.
    Cues,
    /// The beatgrid.
    Grid,
    /// Track info (title, tempo, key, rating, ...).
    Info,
}

impl VersionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            VersionKind::Cues => "cues",
            VersionKind::Grid => "grid",
            VersionKind::Info => "info",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "cues" => Some(VersionKind::Cues),
            "grid" => Some(VersionKind::Grid),
            "info" => Some(VersionKind::Info),
            _ => None,
        }
    }
}

/// Where a version comes from: a library, told apart from the others by
/// `key` (its path; for a stick its volume name, since the mount point
/// changes), shown to the user as `label` ("Rekordbox", "TEILE STICK ·
/// OneLibrary").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionOrigin {
    pub kind: SourceKind,
    pub key: String,
    pub label: String,
}

/// Cues and loops of one version.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CueSet {
    pub cues: Vec<Cue>,
    pub loops: Vec<Loop>,
}

/// Track info of one version.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InfoSet {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub remixer: String,
    pub comment: String,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    pub year: Option<i32>,
    pub rating: Option<u8>,
}

impl InfoSet {
    fn of(t: &Track) -> Self {
        InfoSet {
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            genre: t.genre.clone(),
            label: t.label.clone(),
            remixer: t.remixer.clone(),
            comment: t.comment.clone(),
            bpm: t.bpm,
            musical_key: t.musical_key.clone(),
            year: t.year,
            rating: t.rating,
        }
    }
}

/// One stored version.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Version {
    pub id: i64,
    pub track_id: i64,
    pub kind: VersionKind,
    pub origin: VersionOrigin,
    /// JSON; read it with `cue_set` / `grid` / `info`.
    pub data: String,
    /// When captured (UTC, `YYYY-MM-DD HH:MM:SS`).
    pub captured_at: String,
}

impl Version {
    pub fn cue_set(&self) -> Option<CueSet> {
        (self.kind == VersionKind::Cues)
            .then(|| serde_json::from_str(&self.data).ok())
            .flatten()
    }

    pub fn grid(&self) -> Option<Vec<BeatMarker>> {
        (self.kind == VersionKind::Grid)
            .then(|| serde_json::from_str(&self.data).ok())
            .flatten()
    }

    pub fn info(&self) -> Option<InfoSet> {
        (self.kind == VersionKind::Info)
            .then(|| serde_json::from_str(&self.data).ok())
            .flatten()
    }
}

/// A track of the library being captured that may be a song OpenCrate has,
/// but not for certain: shown to the user, nothing stored.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Uncertain {
    pub name: String,
    pub certainty: Certainty,
}

/// Whether capturing fills the songs' empty tempo, key, rating and previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// When the user prefers this library's analysis (Settings).
    Defaults,
    Always,
    Never,
}

/// What capturing a library's versions did.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CaptureReport {
    /// Versions added.
    pub stored: usize,
    /// Versions already held (the origin's last one is the same).
    pub unchanged: usize,
    /// The songs (track ids) that got a new version.
    pub touched: Vec<i64>,
    /// Every song (track id) matched for certain, new version or not: the
    /// ones the defaults are applied to.
    pub matched: Vec<i64>,
    /// Songs whose empty tempo, key or list preview were filled from the
    /// library (never replacing one that was there).
    pub filled: usize,
    /// Tracks of the library that aren't songs in OpenCrate.
    pub not_in_library: usize,
    /// Probably the same song, not for certain: nothing was stored for them.
    pub uncertain: Vec<Uncertain>,
    /// Songs whose cues or grid couldn't be moved onto OpenCrate's timeline
    /// for certain, with why: not stored.
    pub unusable: Vec<String>,
}

fn name_of(t: &Track) -> String {
    if t.artist.is_empty() {
        t.title.clone()
    } else {
        format!("{} - {}", t.artist, t.title)
    }
}

fn is_engine(kind: SourceKind) -> bool {
    matches!(kind, SourceKind::EngineDj | SourceKind::EngineUsb)
}

/// Milliseconds to add to an Engine DJ position to get OpenCrate's, for
/// the audio file at `path`: 0 when the format needs no correction, the
/// MP3 start offset when it can be read, `None` when it can't (then the
/// position is not trusted).
fn engine_shift_ms(path: &str, sample_rate: Option<u32>) -> Option<f64> {
    if !path.to_lowercase().ends_with(".mp3") {
        return Some(0.0);
    }
    let start = crate::audio::mp3::inspect(std::path::Path::new(path))
        .ok()
        .flatten()?;
    let rate = f64::from(sample_rate.filter(|&r| r > 0)?);
    Some(crate::audio::mp3::rekordbox_to_engine_offset_samples(&start) / rate * 1000.0)
}

/// The same for a Traktor position. Only an MP3 with a header frame moves,
/// so the sample rate is only needed for those.
fn traktor_shift_ms(path: &str, sample_rate: Option<u32>) -> Option<f64> {
    if !path.to_lowercase().ends_with(".mp3") {
        return Some(0.0);
    }
    let start = crate::audio::mp3::inspect(std::path::Path::new(path))
        .ok()
        .flatten()?;
    let samples = crate::audio::mp3::rekordbox_to_traktor_offset_samples(&start);
    if samples == 0.0 {
        return Some(0.0);
    }
    let rate = f64::from(sample_rate.filter(|&r| r > 0)?);
    Some(-samples / rate * 1000.0)
}

impl Library {
    /// Remember what `parsed` (a library of `origin`) holds for the songs
    /// OpenCrate's own library has. Only songs matched for certain
    /// ([`Certainty::Sure`]) get versions; the rest is reported. Empty
    /// tempo, key and previews are filled when the user's default prefers
    /// this library's analysis.
    pub fn capture_versions(
        &mut self,
        origin: &VersionOrigin,
        parsed: &ParsedLibrary,
    ) -> Result<CaptureReport> {
        self.capture_versions_with(origin, parsed, Fill::Defaults)
    }

    /// [`Self::capture_versions`], with the choice of whether empty tempo,
    /// key, rating and previews of the songs are filled from the library
    /// (never replacing a value that is there).
    pub fn capture_versions_with(
        &mut self,
        origin: &VersionOrigin,
        parsed: &ParsedLibrary,
        fill: Fill,
    ) -> Result<CaptureReport> {
        let own = self.own_source()?;
        let mut ids = Vec::new();
        let mut songs = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, title, artist, location, duration_ms, file_size_bytes, sample_rate_hz
                 FROM tracks WHERE source_id = ?1 ORDER BY id",
            )?;
            let rows = stmt.query_map([own.id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    Track {
                        title: r.get(1)?,
                        artist: r.get(2)?,
                        location: r.get(3)?,
                        duration_ms: r.get(4)?,
                        file_size_bytes: r.get::<_, Option<i64>>(5)?.map(|n| n as u64),
                        sample_rate_hz: r.get::<_, Option<i64>>(6)?.map(|n| n as u32),
                        ..Default::default()
                    },
                ))
            })?;
            for row in rows {
                let (id, track) = row?;
                ids.push(id);
                songs.push(track);
            }
        }
        let index = SongIndex::new(songs.iter());
        let mut report = CaptureReport::default();
        // The library list (tempo, key, preview) reads the song's own
        // columns. When the user prefers this library's analysis, its values
        // fill the gaps there, as the song's own analysis would.
        let defaults = self.version_defaults()?;
        let fills = match fill {
            Fill::Always => true,
            Fill::Never => false,
            Fill::Defaults => defaults.grid != Prefer::Own && app_of(origin.kind) == defaults.grid,
        };
        let tx = self.conn.transaction()?;
        for (_, t) in &parsed.tracks {
            let Some(found) = index.find(t) else {
                report.not_in_library += 1;
                continue;
            };
            if found.certainty != Certainty::Sure {
                report.uncertain.push(Uncertain {
                    name: name_of(t),
                    certainty: found.certainty,
                });
                continue;
            }
            for &i in &found.indexes {
                let song = &songs[i];
                if !report.matched.contains(&ids[i]) {
                    report.matched.push(ids[i]);
                    if fills && fill_gaps(&tx, ids[i], t)? {
                        report.filled += 1;
                    }
                }
                let shift_of = if is_engine(origin.kind) {
                    Some(engine_shift_ms as fn(&str, Option<u32>) -> Option<f64>)
                } else if origin.kind == SourceKind::TraktorNml {
                    Some(traktor_shift_ms as fn(&str, Option<u32>) -> Option<f64>)
                } else {
                    None
                };
                let shift = if let Some(shift_of) = shift_of {
                    let rate = song.sample_rate_hz.or(t.sample_rate_hz);
                    match shift_of(&song.location, rate) {
                        Some(s) => s,
                        None => {
                            if !t.cues.is_empty() || !t.loops.is_empty() || !t.beatgrid.is_empty() {
                                report.unusable.push(format!(
                                    "{}: can't tell how this MP3 starts",
                                    name_of(t)
                                ));
                            }
                            // Info needs no timeline.
                            store(
                                &tx,
                                ids[i],
                                VersionKind::Info,
                                origin,
                                &InfoSet::of(t),
                                &mut report,
                            )?;
                            continue;
                        }
                    }
                } else {
                    0.0
                };
                if !t.cues.is_empty() || !t.loops.is_empty() {
                    let set = CueSet {
                        cues: t
                            .cues
                            .iter()
                            .map(|c| Cue {
                                position_ms: c.position_ms + shift,
                                ..c.clone()
                            })
                            .collect(),
                        loops: t
                            .loops
                            .iter()
                            .map(|l| Loop {
                                start_ms: l.start_ms + shift,
                                end_ms: l.end_ms + shift,
                                ..l.clone()
                            })
                            .collect(),
                    };
                    store(&tx, ids[i], VersionKind::Cues, origin, &set, &mut report)?;
                }
                if !t.beatgrid.is_empty() {
                    let grid: Vec<BeatMarker> = t
                        .beatgrid
                        .iter()
                        .map(|m| BeatMarker {
                            position_ms: m.position_ms + shift,
                            ..m.clone()
                        })
                        .collect();
                    store(&tx, ids[i], VersionKind::Grid, origin, &grid, &mut report)?;
                }
                store(
                    &tx,
                    ids[i],
                    VersionKind::Info,
                    origin,
                    &InfoSet::of(t),
                    &mut report,
                )?;
            }
        }
        tx.commit()?;
        log::info!(
            "versions: {} stored, {} unchanged, {} uncertain, {} unusable from {}",
            report.stored,
            report.unchanged,
            report.uncertain.len(),
            report.unusable.len(),
            origin.label
        );
        Ok(report)
    }

    /// Keep `value` as a version of the song's `kind` before it is replaced
    /// (nothing is thrown away); `Ok(false)` if the origin's last one is the
    /// same.
    pub fn keep_version<T: Serialize>(
        &mut self,
        track_id: i64,
        kind: VersionKind,
        origin: &VersionOrigin,
        value: &T,
    ) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let mut report = CaptureReport::default();
        store(&tx, track_id, kind, origin, value, &mut report)?;
        tx.commit()?;
        Ok(report.stored > 0)
    }

    /// The origin's latest version of each kind, for every origin that has
    /// one, newest origin first.
    pub fn track_versions(&self, track_id: i64) -> Result<Vec<Version>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, track_id, kind, origin_kind, origin_key, origin_label, data, captured_at
             FROM track_versions v
             WHERE track_id = ?1
               AND id = (SELECT MAX(id) FROM track_versions w
                         WHERE w.track_id = v.track_id AND w.kind = v.kind
                           AND w.origin_kind = v.origin_kind AND w.origin_key = v.origin_key)
             ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([track_id], read_version)?;
        let mut out = Vec::new();
        for row in rows {
            if let Some(v) = row? {
                out.push(v);
            }
        }
        Ok(out)
    }

    /// Every version ever captured for a song and kind, newest first
    /// (older ones of an origin are kept, not shown by default).
    pub fn version_history(&self, track_id: i64, kind: VersionKind) -> Result<Vec<Version>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, track_id, kind, origin_kind, origin_key, origin_label, data, captured_at
             FROM track_versions WHERE track_id = ?1 AND kind = ?2 ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![track_id, kind.as_str()], read_version)?;
        let mut out = Vec::new();
        for row in rows {
            if let Some(v) = row? {
                out.push(v);
            }
        }
        Ok(out)
    }

    /// Choose which origin's version of `kind` the song uses; `None` goes
    /// back to OpenCrate's own data. The origin must have a version.
    pub fn set_version_choice(
        &mut self,
        track_id: i64,
        kind: VersionKind,
        origin: Option<&VersionOrigin>,
    ) -> Result<()> {
        let Some(origin) = origin else {
            // OpenCrate's own data, as a decision: the defaults don't choose
            // for this song again.
            self.conn.execute(
                "INSERT INTO version_choice (track_id, kind, origin_kind, origin_key)
                 VALUES (?1, ?2, 'opencrate', 'own')
                 ON CONFLICT(track_id, kind) DO UPDATE SET
                   origin_kind = 'opencrate', origin_key = 'own'",
                params![track_id, kind.as_str()],
            )?;
            return Ok(());
        };
        let has: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM track_versions WHERE track_id = ?1 AND kind = ?2
                            AND origin_kind = ?3 AND origin_key = ?4)",
            params![track_id, kind.as_str(), origin.kind.as_str(), origin.key],
            |r| r.get(0),
        )?;
        if !has {
            return Err(Error::Unsupported(format!(
                "{} has no {} for this song",
                origin.label,
                kind.as_str()
            )));
        }
        self.conn.execute(
            "INSERT INTO version_choice (track_id, kind, origin_kind, origin_key)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(track_id, kind) DO UPDATE SET
               origin_kind = excluded.origin_kind, origin_key = excluded.origin_key",
            params![track_id, kind.as_str(), origin.kind.as_str(), origin.key],
        )?;
        Ok(())
    }

    /// The version the song uses for `kind`, if one is chosen (and still
    /// there): the chosen origin's latest.
    pub fn chosen_version(&self, track_id: i64, kind: VersionKind) -> Result<Option<Version>> {
        let row = self
            .conn
            .query_row(
                "SELECT v.id, v.track_id, v.kind, v.origin_kind, v.origin_key, v.origin_label,
                        v.data, v.captured_at
                 FROM version_choice c
                 JOIN track_versions v ON v.track_id = c.track_id AND v.kind = c.kind
                   AND v.origin_kind = c.origin_kind AND v.origin_key = c.origin_key
                 WHERE c.track_id = ?1 AND c.kind = ?2
                 ORDER BY v.id DESC LIMIT 1",
                params![track_id, kind.as_str()],
                read_version,
            )
            .optional()?;
        Ok(row.flatten())
    }
}

/// Whose data a default prefers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Prefer {
    Rekordbox,
    Engine,
    /// OpenCrate's own: no other library's version is chosen.
    Own,
}

impl Prefer {
    pub fn as_str(self) -> &'static str {
        match self {
            Prefer::Rekordbox => "rekordbox",
            Prefer::Engine => "engine",
            Prefer::Own => "own",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "rekordbox" => Some(Prefer::Rekordbox),
            "engine" => Some(Prefer::Engine),
            "own" => Some(Prefer::Own),
            _ => None,
        }
    }
}

/// Which copy of a library's version wins when both exist: the one imported
/// from a stick, or the one in the library on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Stick,
    Computer,
}

impl Place {
    pub fn as_str(self) -> &'static str {
        match self {
            Place::Stick => "stick",
            Place::Computer => "computer",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "stick" => Some(Place::Stick),
            "computer" => Some(Place::Computer),
            _ => None,
        }
    }
}

/// The user's defaults for which version a song uses (Settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionDefaults {
    /// Cues and loops: Rekordbox's, Engine DJ's or none (OpenCrate's own).
    pub cues: Prefer,
    /// Beatgrid: Rekordbox's, Engine DJ's or OpenCrate's own analysis. Every
    /// grid is kept either way.
    pub grid: Prefer,
    /// Whose copy wins for cues and grids.
    pub place: Place,
    /// What a merge of duplicate songs keeps.
    pub merge: Prefer,
}

impl Default for VersionDefaults {
    fn default() -> Self {
        VersionDefaults {
            cues: Prefer::Rekordbox,
            grid: Prefer::Own,
            place: Place::Stick,
            merge: Prefer::Own,
        }
    }
}

const KEY_CUES: &str = "versions_cues";
const KEY_GRID: &str = "versions_grid";
const KEY_PLACE: &str = "versions_place";
const KEY_MERGE: &str = "versions_merge";

fn app_of(kind: SourceKind) -> Prefer {
    if is_engine(kind) {
        Prefer::Engine
    } else {
        Prefer::Rekordbox
    }
}

fn place_of(kind: SourceKind) -> Place {
    if kind.is_device() {
        Place::Stick
    } else {
        Place::Computer
    }
}

/// The origin whose version to use for one kind: of the versions made by
/// the preferred app, the one in the preferred place, else the app's other
/// place. Another app's version is never used instead (locked down: no
/// match, no change), and `Prefer::Own` picks none.
pub fn pick_origin(versions: &[Version], prefer: Prefer, place: Place) -> Option<VersionOrigin> {
    if prefer == Prefer::Own {
        return None;
    }
    let of_app: Vec<&Version> = versions
        .iter()
        .filter(|v| app_of(v.origin.kind) == prefer)
        .collect();
    of_app
        .iter()
        .find(|v| place_of(v.origin.kind) == place)
        .or(of_app.first())
        .map(|v| v.origin.clone())
}

impl Library {
    /// The saved defaults (the built-in ones where nothing is saved).
    pub fn version_defaults(&self) -> Result<VersionDefaults> {
        let d = VersionDefaults::default();
        Ok(VersionDefaults {
            cues: self
                .setting(KEY_CUES)?
                .and_then(|s| Prefer::parse(&s))
                .unwrap_or(d.cues),
            grid: self
                .setting(KEY_GRID)?
                .and_then(|s| Prefer::parse(&s))
                .unwrap_or(d.grid),
            place: self
                .setting(KEY_PLACE)?
                .and_then(|s| Place::parse(&s))
                .unwrap_or(d.place),
            merge: self
                .setting(KEY_MERGE)?
                .and_then(|s| Prefer::parse(&s))
                .unwrap_or(d.merge),
        })
    }

    pub fn set_version_defaults(&mut self, d: &VersionDefaults) -> Result<()> {
        self.set_setting(KEY_CUES, d.cues.as_str())?;
        self.set_setting(KEY_GRID, d.grid.as_str())?;
        self.set_setting(KEY_PLACE, d.place.as_str())?;
        self.set_setting(KEY_MERGE, d.merge.as_str())
    }

    /// After a merge: the merged song's cues and grid follow the merge
    /// default (Settings): Rekordbox's or Engine DJ's version when it has
    /// one (the song is left as it is when not); OpenCrate's own when the
    /// song has its own cues or grid.
    pub fn apply_merge_default(&mut self, track_id: i64) -> Result<()> {
        let defaults = self.version_defaults()?;
        let versions = self.track_versions(track_id)?;
        for kind in [VersionKind::Cues, VersionKind::Grid] {
            let of_kind: Vec<Version> = versions
                .iter()
                .filter(|v| v.kind == kind)
                .cloned()
                .collect();
            if defaults.merge == Prefer::Own {
                let table = if kind == VersionKind::Cues {
                    "cues"
                } else {
                    "beatgrid"
                };
                let has: bool = self.conn.query_row(
                    &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE track_id = ?1)"),
                    [track_id],
                    |r| r.get(0),
                )?;
                if has {
                    self.set_version_choice(track_id, kind, None)?;
                }
            } else if let Some(o) = pick_origin(&of_kind, defaults.merge, defaults.place) {
                self.set_version_choice(track_id, kind, Some(&o))?;
            }
        }
        Ok(())
    }

    /// Choose, for these songs, the versions the defaults say. With
    /// `replace` false, only where the song has no choice yet (a choice made
    /// by hand, or by asking for analysis, is never replaced); with `replace`
    /// true (the user asked to update from the defaults) every song follows
    /// them again: where the default is OpenCrate's own, its own is chosen,
    /// and where the preferred library has no version the song is left as it
    /// is. Returns how many choices changed (a choice that stays the same is
    /// not counted).
    pub fn apply_version_defaults(&mut self, track_ids: &[i64], replace: bool) -> Result<usize> {
        let defaults = self.version_defaults()?;
        let mut changed = 0;
        for &id in track_ids {
            let versions = self.track_versions(id)?;
            for (kind, prefer) in [
                (VersionKind::Cues, defaults.cues),
                (VersionKind::Grid, defaults.grid),
            ] {
                let before: Option<(String, String)> = self
                    .conn
                    .query_row(
                        "SELECT origin_kind, origin_key FROM version_choice
                         WHERE track_id = ?1 AND kind = ?2",
                        params![id, kind.as_str()],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if before.is_some() && !replace {
                    continue;
                }
                let of_kind: Vec<Version> = versions
                    .iter()
                    .filter(|v| v.kind == kind)
                    .cloned()
                    .collect();
                let wanted = match pick_origin(&of_kind, prefer, defaults.place) {
                    Some(origin) => Some(origin),
                    // The default is OpenCrate's own: when replacing, say so
                    // (its analysis then applies and may run).
                    None if replace && prefer == Prefer::Own => None,
                    None => continue,
                };
                let after = match &wanted {
                    Some(o) => (o.kind.as_str().to_string(), o.key.clone()),
                    None => ("opencrate".to_string(), "own".to_string()),
                };
                if before.as_ref() == Some(&after) {
                    continue;
                }
                self.set_version_choice(id, kind, wanted.as_ref())?;
                changed += 1;
            }
        }
        Ok(changed)
    }
}

/// One way a song's cues, grid or info can be: a library's version, or
/// OpenCrate's own.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VersionItem {
    /// Where it comes from; `None` = OpenCrate's own.
    pub origin: Option<VersionOrigin>,
    /// "Rekordbox (this computer)", "OpenCrate's own".
    pub label: String,
    /// What it holds, in a line ("3 hot cues · 1 loop").
    pub summary: String,
    pub captured_at: Option<String>,
    /// The one the song uses.
    pub chosen: bool,
}

/// Everything the picker shows for one song.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SongVersions {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub cues: Vec<VersionItem>,
    pub grid: Vec<VersionItem>,
    /// Track info versions, to look at (info isn't chosen yet).
    pub info: Vec<VersionItem>,
    /// Cues / grid were edited in OpenCrate's player: those edits apply
    /// before any version, and choosing a library's version discards them.
    pub edited_cues: bool,
    pub edited_grid: bool,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn cues_summary(set: &CueSet) -> String {
    let hot = set.cues.iter().filter(|c| c.slot.is_some()).count();
    counts_summary(hot, set.cues.len() - hot, set.loops.len())
}

fn counts_summary(hot: usize, memory: usize, loops: usize) -> String {
    let mut parts = Vec::new();
    if hot > 0 {
        parts.push(plural(hot, "hot cue", "hot cues"));
    }
    if memory > 0 {
        parts.push(plural(memory, "memory cue", "memory cues"));
    }
    if loops > 0 {
        parts.push(plural(loops, "loop", "loops"));
    }
    if parts.is_empty() {
        "no cues".into()
    } else {
        parts.join(" · ")
    }
}

fn grid_summary(grid: &[BeatMarker]) -> String {
    match grid.first() {
        None => "no grid".into(),
        Some(m) => {
            let tempo = format!("{:.2} BPM", m.bpm);
            let first = format!("first beat at {:.3} s", m.position_ms / 1000.0);
            if grid.len() > 1 {
                format!("{tempo} · {} tempo changes · {first}", grid.len() - 1)
            } else {
                format!("{tempo} · {first}")
            }
        }
    }
}

fn info_summary(i: &InfoSet) -> String {
    let mut parts = Vec::new();
    if let Some(b) = i.bpm {
        parts.push(format!("{b:.2} BPM"));
    }
    if let Some(k) = i.musical_key.as_deref().filter(|k| !k.is_empty()) {
        parts.push(format!("key {k}"));
    }
    if let Some(r) = i.rating.filter(|&r| r > 0) {
        parts.push(format!("{r}★"));
    }
    if !i.genre.is_empty() {
        parts.push(i.genre.clone());
    }
    if parts.is_empty() {
        "no tempo, key or rating".into()
    } else {
        parts.join(" · ")
    }
}

impl Library {
    /// Whether the track is a song of OpenCrate's own library (only those
    /// have versions to choose from).
    pub fn is_own_track(&self, track_id: i64) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM tracks t JOIN sources s ON s.id = t.source_id
                            WHERE t.id = ?1 AND s.kind = ?2)",
            params![track_id, SourceKind::OpenCrate.as_str()],
            |r| r.get(0),
        )?)
    }

    /// What the picker shows for one song of OpenCrate's own library.
    pub fn song_versions(&self, track_id: i64) -> Result<SongVersions> {
        if !self.is_own_track(track_id)? {
            return Err(Error::Unsupported(
                "only songs in OpenCrate's own library have versions to choose from".into(),
            ));
        }
        let (title, artist, location): (String, String, String) = self.conn.query_row(
            "SELECT title, artist, location FROM tracks WHERE id = ?1",
            [track_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let versions = self.track_versions(track_id)?;
        let edits = self.track_edits(&location)?;
        let chosen_of =
            |kind: VersionKind| -> Result<Option<Version>> { self.chosen_version(track_id, kind) };
        let item = |v: &Version, chosen: Option<&Version>| -> VersionItem {
            let summary = match v.kind {
                VersionKind::Cues => v.cue_set().map(|s| cues_summary(&s)),
                VersionKind::Grid => v.grid().map(|g| grid_summary(&g)),
                VersionKind::Info => v.info().map(|i| info_summary(&i)),
            }
            .unwrap_or_default();
            VersionItem {
                origin: Some(v.origin.clone()),
                label: v.origin.label.clone(),
                summary,
                captured_at: Some(v.captured_at.clone()),
                chosen: chosen.is_some_and(|c| c.origin == v.origin),
            }
        };
        // OpenCrate's own: what its tables hold (its analysis; edits made in
        // the player are on top of these).
        let own_rows = |sql: &str| -> Result<usize> {
            Ok(self
                .conn
                .query_row(sql, [track_id], |r| r.get::<_, i64>(0))? as usize)
        };
        let own_cues_summary = if edits.cues.is_some() || edits.loops.is_some() {
            let set = CueSet {
                cues: edits.cues.clone().unwrap_or_default(),
                loops: edits.loops.clone().unwrap_or_default(),
            };
            format!("{} (edited in OpenCrate)", cues_summary(&set))
        } else {
            counts_summary(
                own_rows("SELECT COUNT(*) FROM cues WHERE track_id = ?1 AND slot IS NOT NULL")?,
                own_rows("SELECT COUNT(*) FROM cues WHERE track_id = ?1 AND slot IS NULL")?,
                own_rows("SELECT COUNT(*) FROM loops WHERE track_id = ?1")?,
            )
        };
        let own_grid: Vec<BeatMarker> = match edits.beatgrid.clone() {
            Some(g) => g,
            None => {
                let mut stmt = self.conn.prepare(
                    "SELECT position_ms, bpm, beats_per_bar, beat_number FROM beatgrid
                     WHERE track_id = ?1 ORDER BY position_ms",
                )?;
                stmt.query_map([track_id], |r| {
                    Ok(BeatMarker {
                        position_ms: r.get(0)?,
                        bpm: r.get(1)?,
                        beats_per_bar: r.get(2)?,
                        beat_number: r.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?
            }
        };
        let own_item = |summary: String, chosen: bool| VersionItem {
            origin: None,
            label: "OpenCrate's own".into(),
            summary,
            captured_at: None,
            chosen,
        };
        let cues_chosen = chosen_of(VersionKind::Cues)?;
        let grid_chosen = chosen_of(VersionKind::Grid)?;
        let mut cues = vec![own_item(own_cues_summary, cues_chosen.is_none())];
        cues.extend(
            versions
                .iter()
                .filter(|v| v.kind == VersionKind::Cues)
                .map(|v| item(v, cues_chosen.as_ref())),
        );
        let mut grid = vec![own_item(grid_summary(&own_grid), grid_chosen.is_none())];
        grid.extend(
            versions
                .iter()
                .filter(|v| v.kind == VersionKind::Grid)
                .map(|v| item(v, grid_chosen.as_ref())),
        );
        let info = versions
            .iter()
            .filter(|v| v.kind == VersionKind::Info)
            .map(|v| item(v, None))
            .collect();
        Ok(SongVersions {
            track_id,
            title,
            artist,
            cues,
            grid,
            info,
            edited_cues: edits.cues.is_some() || edits.loops.is_some(),
            edited_grid: edits.beatgrid.is_some(),
        })
    }
}

/// What a batch choice can do for some songs, per kind.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BatchKind {
    /// Songs that have a Rekordbox version.
    pub rekordbox: usize,
    /// Songs that have an Engine DJ version.
    pub engine: usize,
    /// Songs edited in OpenCrate's player (those edits come first).
    pub edited: usize,
}

/// The songs among some tracks, and what a batch could do.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BatchOverview {
    /// Songs of OpenCrate's own library among the tracks (others are left out).
    pub songs: usize,
    pub cues: BatchKind,
    pub grid: BatchKind,
}

/// What a batch choice did.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BatchReport {
    /// Songs whose choice changed.
    pub changed: usize,
    /// Songs left as they were: the library asked for has no version of them.
    pub no_version: usize,
    /// Songs left as they were: edited in OpenCrate's player.
    pub kept_edits: usize,
}

impl Library {
    /// What a batch choice could do for these tracks.
    pub fn batch_overview(&self, track_ids: &[i64]) -> Result<BatchOverview> {
        let mut out = BatchOverview::default();
        for &id in track_ids {
            if !self.is_own_track(id)? {
                continue;
            }
            out.songs += 1;
            let versions = self.track_versions(id)?;
            let location = self.track_location(id)?.unwrap_or_default();
            let edits = self.track_edits(&location)?;
            for (kind, stat, edited) in [
                (
                    VersionKind::Cues,
                    &mut out.cues,
                    edits.cues.is_some() || edits.loops.is_some(),
                ),
                (VersionKind::Grid, &mut out.grid, edits.beatgrid.is_some()),
            ] {
                let has = |p: Prefer| {
                    versions
                        .iter()
                        .any(|v| v.kind == kind && app_of(v.origin.kind) == p)
                };
                stat.rekordbox += usize::from(has(Prefer::Rekordbox));
                stat.engine += usize::from(has(Prefer::Engine));
                stat.edited += usize::from(edited);
            }
        }
        Ok(out)
    }

    /// Make each of these songs use `prefer`'s version of `kind` (`place`
    /// says whose copy when both a stick's and this computer's exist);
    /// `Prefer::Own` goes back to OpenCrate's own. Songs the library has no
    /// version of are left as they are, and so are songs edited in the
    /// player unless `discard_edits` (then that part of the edits is
    /// forgotten when a library's version is chosen). Only songs of
    /// OpenCrate's own library; nothing is deleted.
    pub fn batch_choose(
        &mut self,
        track_ids: &[i64],
        kind: VersionKind,
        prefer: Prefer,
        place: Place,
        discard_edits: bool,
    ) -> Result<BatchReport> {
        if kind == VersionKind::Info {
            return Err(Error::Unsupported(
                "track info versions can't be chosen yet".into(),
            ));
        }
        let mut report = BatchReport::default();
        for &id in track_ids {
            if !self.is_own_track(id)? {
                continue;
            }
            let location = self.track_location(id)?.unwrap_or_default();
            let edits = self.track_edits(&location)?;
            let edited = match kind {
                VersionKind::Cues => edits.cues.is_some() || edits.loops.is_some(),
                _ => edits.beatgrid.is_some(),
            };
            let of_kind: Vec<Version> = self
                .track_versions(id)?
                .into_iter()
                .filter(|v| v.kind == kind)
                .collect();
            let wanted = pick_origin(&of_kind, prefer, place);
            if prefer != Prefer::Own && wanted.is_none() {
                report.no_version += 1;
                continue;
            }
            if wanted.is_some() && edited {
                if !discard_edits {
                    report.kept_edits += 1;
                    continue;
                }
                let kept = match kind {
                    VersionKind::Cues => TrackEdits {
                        cues: None,
                        loops: None,
                        beatgrid: edits.beatgrid,
                    },
                    _ => TrackEdits {
                        beatgrid: None,
                        ..edits
                    },
                };
                self.save_track_edits(&location, &kept)?;
            }
            let before: Option<(String, String)> = self
                .conn
                .query_row(
                    "SELECT origin_kind, origin_key FROM version_choice
                     WHERE track_id = ?1 AND kind = ?2",
                    params![id, kind.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let after = match &wanted {
                Some(o) => (o.kind.as_str().to_string(), o.key.clone()),
                None => ("opencrate".to_string(), "own".to_string()),
            };
            if before.as_ref() != Some(&after) {
                self.set_version_choice(id, kind, wanted.as_ref())?;
                report.changed += 1;
            }
        }
        Ok(report)
    }
}

impl Library {
    /// Make these songs use `origin`'s version of `kind` (cues or grid): an
    /// explicit choice, so it replaces an earlier one. Songs `origin` has no
    /// version of stay as they are, and so do songs edited in OpenCrate's
    /// player (those edits come first; nothing is forgotten here).
    pub fn choose_origin_for(
        &mut self,
        track_ids: &[i64],
        kind: VersionKind,
        origin: &VersionOrigin,
    ) -> Result<BatchReport> {
        if kind == VersionKind::Info {
            return Err(Error::Unsupported(
                "track info versions can't be chosen yet".into(),
            ));
        }
        let mut report = BatchReport::default();
        for &id in track_ids {
            if !self.is_own_track(id)? {
                continue;
            }
            let has: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM track_versions WHERE track_id = ?1 AND kind = ?2
                                AND origin_kind = ?3 AND origin_key = ?4)",
                params![id, kind.as_str(), origin.kind.as_str(), origin.key],
                |r| r.get(0),
            )?;
            if !has {
                report.no_version += 1;
                continue;
            }
            let location = self.track_location(id)?.unwrap_or_default();
            let edits = self.track_edits(&location)?;
            let edited = match kind {
                VersionKind::Cues => edits.cues.is_some() || edits.loops.is_some(),
                _ => edits.beatgrid.is_some(),
            };
            if edited {
                report.kept_edits += 1;
                continue;
            }
            let before: Option<(String, String)> = self
                .conn
                .query_row(
                    "SELECT origin_kind, origin_key FROM version_choice
                     WHERE track_id = ?1 AND kind = ?2",
                    params![id, kind.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if before.as_ref() != Some(&(origin.kind.as_str().to_string(), origin.key.clone())) {
                self.set_version_choice(id, kind, Some(origin))?;
                report.changed += 1;
            }
        }
        Ok(report)
    }
}

type VersionRow = rusqlite::Result<Option<Version>>;

fn read_version(r: &rusqlite::Row) -> VersionRow {
    let kind: String = r.get(2)?;
    let origin_kind: String = r.get(3)?;
    // A kind or library this version doesn't know (written by a newer
    // OpenCrate) is skipped, not an error.
    let (Some(kind), Some(origin_kind)) =
        (VersionKind::parse(&kind), SourceKind::parse(&origin_kind))
    else {
        return Ok(None);
    };
    Ok(Some(Version {
        id: r.get(0)?,
        track_id: r.get(1)?,
        kind,
        origin: VersionOrigin {
            kind: origin_kind,
            key: r.get(4)?,
            label: r.get(5)?,
        },
        data: r.get(6)?,
        captured_at: r.get(7)?,
    }))
}

/// Fill a song's empty tempo, key, rating and list preview from `t` (never
/// replacing a value). Whether anything changed.
fn fill_gaps(tx: &rusqlite::Transaction, track_id: i64, t: &Track) -> Result<bool> {
    let bpm = t.bpm.or_else(|| t.beatgrid.first().map(|m| m.bpm));
    let key = t.musical_key.as_deref().filter(|k| !k.is_empty());
    let n = tx.execute(
        "UPDATE tracks SET
           bpm = COALESCE(bpm, ?2),
           rating = CASE WHEN rating IS NULL OR rating = 0 THEN ?6 ELSE rating END,
           musical_key = CASE WHEN musical_key IS NULL OR musical_key = '' THEN ?3 ELSE musical_key END,
           waveform = CASE WHEN (waveform IS NULL OR length(waveform) = 0) AND length(?4) > 0
                           THEN ?4 ELSE waveform END,
           waveform_bands = CASE WHEN (waveform_bands IS NULL OR length(waveform_bands) = 0)
                                      AND length(?5) > 0 THEN ?5 ELSE waveform_bands END
         WHERE id = ?1
           AND ((bpm IS NULL AND ?2 IS NOT NULL)
             OR ((rating IS NULL OR rating = 0) AND ?6 IS NOT NULL AND ?6 > 0)
             OR ((musical_key IS NULL OR musical_key = '') AND ?3 IS NOT NULL)
             OR ((waveform IS NULL OR length(waveform) = 0) AND length(?4) > 0)
             OR ((waveform_bands IS NULL OR length(waveform_bands) = 0) AND length(?5) > 0))",
        params![track_id, bpm, key, t.waveform, t.waveform_bands, t.rating],
    )?;
    Ok(n > 0)
}

/// Add a version unless the origin's last one of this kind is the same.
fn store<T: Serialize>(
    tx: &rusqlite::Transaction,
    track_id: i64,
    kind: VersionKind,
    origin: &VersionOrigin,
    value: &T,
    report: &mut CaptureReport,
) -> Result<()> {
    let data = serde_json::to_string(value)?;
    let last: Option<String> = tx
        .query_row(
            "SELECT data FROM track_versions
             WHERE track_id = ?1 AND kind = ?2 AND origin_kind = ?3 AND origin_key = ?4
             ORDER BY id DESC LIMIT 1",
            params![track_id, kind.as_str(), origin.kind.as_str(), origin.key],
            |r| r.get(0),
        )
        .optional()?;
    if last.as_deref() == Some(data.as_str()) {
        report.unchanged += 1;
        return Ok(());
    }
    tx.execute(
        "INSERT INTO track_versions
           (track_id, kind, origin_kind, origin_key, origin_label, data, captured_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'))",
        params![
            track_id,
            kind.as_str(),
            origin.kind.as_str(),
            origin.key,
            origin.label,
            data
        ],
    )?;
    report.stored += 1;
    if !report.touched.contains(&track_id) {
        report.touched.push(track_id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rgb;

    fn song(title: &str, size: u64) -> Track {
        Track {
            title: title.into(),
            artist: "A".into(),
            location: format!("/music/{title}.flac"),
            duration_ms: Some(200_000.0),
            file_size_bytes: Some(size),
            sample_rate_hz: Some(44_100),
            ..Default::default()
        }
    }

    fn cue(ms: f64) -> Cue {
        Cue {
            slot: Some(0),
            position_ms: ms,
            name: String::new(),
            color: Some(Rgb { r: 1, g: 2, b: 3 }),
        }
    }

    fn lib_with(tracks: &[Track]) -> (Library, Vec<i64>) {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(tracks, None).unwrap();
        let own = lib.own_source().unwrap();
        let ids = lib
            .conn
            .prepare("SELECT id FROM tracks WHERE source_id = ?1 ORDER BY id")
            .unwrap()
            .query_map([own.id], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<i64>>>()
            .unwrap();
        (lib, ids)
    }

    fn origin(kind: SourceKind, key: &str) -> VersionOrigin {
        VersionOrigin {
            kind,
            key: key.into(),
            label: key.into(),
        }
    }

    fn parsed(tracks: Vec<Track>) -> ParsedLibrary {
        ParsedLibrary {
            tracks: tracks
                .into_iter()
                .enumerate()
                .map(|(i, t)| (i.to_string(), t))
                .collect(),
            playlists: Vec::new(),
        }
    }

    #[test]
    fn each_origin_keeps_its_own_version_and_the_same_one_is_not_added_twice() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let mut from_rb = song("ANY", 1000);
        from_rb.cues = vec![cue(1000.0)];
        let mut from_stick = from_rb.clone();
        from_stick.cues = vec![cue(1500.0)];
        let rb = origin(SourceKind::RekordboxDb, "rekordbox");
        let stick = origin(SourceKind::RekordboxUsb, "TEILE STICK");

        let r = lib
            .capture_versions(&rb, &parsed(vec![from_rb.clone()]))
            .unwrap();
        assert_eq!((r.stored, r.unchanged), (2, 0)); // cues + info
        lib.capture_versions(&stick, &parsed(vec![from_stick]))
            .unwrap();
        let again = lib.capture_versions(&rb, &parsed(vec![from_rb])).unwrap();
        assert_eq!((again.stored, again.unchanged), (0, 2));

        let versions = lib.track_versions(ids[0]).unwrap();
        let cues: Vec<_> = versions
            .iter()
            .filter(|v| v.kind == VersionKind::Cues)
            .map(|v| {
                (
                    v.origin.key.as_str(),
                    v.cue_set().unwrap().cues[0].position_ms,
                )
            })
            .collect();
        assert_eq!(cues.len(), 2);
        assert!(cues.contains(&("rekordbox", 1000.0)));
        assert!(cues.contains(&("TEILE STICK", 1500.0)));
    }

    #[test]
    fn a_changed_version_is_added_and_the_old_one_stays_in_the_history() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let rb = origin(SourceKind::RekordboxDb, "rekordbox");
        let mut t = song("One", 1000);
        t.cues = vec![cue(1000.0)];
        lib.capture_versions(&rb, &parsed(vec![t.clone()])).unwrap();
        t.cues = vec![cue(2000.0)];
        lib.capture_versions(&rb, &parsed(vec![t])).unwrap();
        let history = lib.version_history(ids[0], VersionKind::Cues).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].cue_set().unwrap().cues[0].position_ms, 2000.0);
        // Listed: only the latest.
        let latest: Vec<_> = lib
            .track_versions(ids[0])
            .unwrap()
            .into_iter()
            .filter(|v| v.kind == VersionKind::Cues)
            .collect();
        assert_eq!(latest.len(), 1);
    }

    #[test]
    fn only_certain_matches_are_stored() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let mut likely = song("One", 1_500_000); // re-tagged: other size
        likely.location = "/stick/One.flac".into();
        likely.cues = vec![cue(1.0)];
        let mut stranger = song("Other", 77);
        stranger.cues = vec![cue(1.0)];
        let r = lib
            .capture_versions(
                &origin(SourceKind::RekordboxDb, "rekordbox"),
                &parsed(vec![likely, stranger]),
            )
            .unwrap();
        assert_eq!(r.stored, 0);
        assert_eq!(r.uncertain.len(), 1);
        assert_eq!(r.not_in_library, 1);
        assert!(lib.track_versions(ids[0]).unwrap().is_empty());
    }

    #[test]
    fn engine_positions_move_onto_the_rekordbox_timeline_or_are_refused() {
        let dir = std::env::temp_dir().join(format!("krate-versions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A broken "mp3": its start can't be read.
        let path = dir.join("broken.mp3");
        std::fs::write(&path, [0u8; 64]).unwrap();
        let mut mp3 = song("Broken", 64);
        mp3.location = path.to_string_lossy().into_owned();
        let (mut lib, ids) = lib_with(&[song("Flac", 1000), mp3.clone()]);

        let mut flac = song("Flac", 1000);
        flac.cues = vec![cue(1000.0)];
        let mut broken = mp3;
        broken.cues = vec![cue(1000.0)];
        let engine = origin(SourceKind::EngineUsb, "TEILE STICK");
        let r = lib
            .capture_versions(&engine, &parsed(vec![flac, broken]))
            .unwrap();
        assert_eq!(r.unusable.len(), 1);
        let on_flac = lib.track_versions(ids[0]).unwrap();
        let cues = on_flac
            .iter()
            .find(|v| v.kind == VersionKind::Cues)
            .unwrap();
        assert_eq!(cues.cue_set().unwrap().cues[0].position_ms, 1000.0);
        // The unreadable MP3 got no cues, only its info.
        let on_mp3 = lib.track_versions(ids[1]).unwrap();
        assert!(on_mp3.iter().all(|v| v.kind == VersionKind::Info));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_choice_needs_a_version_and_picks_the_origins_latest() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let rb = origin(SourceKind::RekordboxDb, "rekordbox");
        assert!(
            lib.set_version_choice(ids[0], VersionKind::Cues, Some(&rb))
                .is_err()
        );
        let mut t = song("One", 1000);
        t.cues = vec![cue(1000.0)];
        lib.capture_versions(&rb, &parsed(vec![t.clone()])).unwrap();
        assert!(
            lib.chosen_version(ids[0], VersionKind::Cues)
                .unwrap()
                .is_none()
        );
        lib.set_version_choice(ids[0], VersionKind::Cues, Some(&rb))
            .unwrap();
        // The origin changes later: the choice follows its latest.
        t.cues = vec![cue(3000.0)];
        lib.capture_versions(&rb, &parsed(vec![t])).unwrap();
        let chosen = lib
            .chosen_version(ids[0], VersionKind::Cues)
            .unwrap()
            .unwrap();
        assert_eq!(chosen.cue_set().unwrap().cues[0].position_ms, 3000.0);
        // The player gets the chosen cues; with no choice, its own.
        let played = lib.playback_track(ids[0]).unwrap();
        assert_eq!(played.cues[0].position_ms, 3000.0);
        lib.set_version_choice(ids[0], VersionKind::Cues, None)
            .unwrap();
        assert!(lib.playback_track(ids[0]).unwrap().cues.is_empty());
        assert!(
            lib.chosen_version(ids[0], VersionKind::Cues)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn defaults_pick_the_preferred_app_and_place_and_never_another_app() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let mut t = song("One", 1000);
        t.cues = vec![cue(1000.0)];
        let rb_pc = origin(SourceKind::RekordboxDb, "rekordbox");
        let rb_stick = origin(SourceKind::RekordboxUsb, "STICK");
        let mut t2 = t.clone();
        t2.cues = vec![cue(2000.0)];
        lib.capture_versions(&rb_pc, &parsed(vec![t])).unwrap();
        lib.capture_versions(&rb_stick, &parsed(vec![t2])).unwrap();

        // Rekordbox cues, the stick's copy wins.
        lib.set_version_defaults(&VersionDefaults {
            cues: Prefer::Rekordbox,
            grid: Prefer::Own,
            place: Place::Stick,
            merge: Prefer::Own,
        })
        .unwrap();
        assert_eq!(lib.apply_version_defaults(&ids, false).unwrap(), 1);
        let v = lib
            .chosen_version(ids[0], VersionKind::Cues)
            .unwrap()
            .unwrap();
        assert_eq!(v.cue_set().unwrap().cues[0].position_ms, 2000.0);
        // Own grid: nothing chosen.
        assert!(
            lib.chosen_version(ids[0], VersionKind::Grid)
                .unwrap()
                .is_none()
        );

        // A choice already made isn't replaced by a later default.
        lib.set_version_defaults(&VersionDefaults {
            place: Place::Computer,
            ..lib.version_defaults().unwrap()
        })
        .unwrap();
        assert_eq!(lib.apply_version_defaults(&ids, false).unwrap(), 0);
        let v = lib
            .chosen_version(ids[0], VersionKind::Cues)
            .unwrap()
            .unwrap();
        assert_eq!(v.cue_set().unwrap().cues[0].position_ms, 2000.0);
    }

    #[test]
    fn a_default_for_an_app_without_a_version_chooses_nothing() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let mut t = song("One", 1000);
        t.cues = vec![cue(1000.0)];
        lib.capture_versions(
            &origin(SourceKind::RekordboxDb, "rekordbox"),
            &parsed(vec![t]),
        )
        .unwrap();
        lib.set_version_defaults(&VersionDefaults {
            cues: Prefer::Engine,
            ..VersionDefaults::default()
        })
        .unwrap();
        assert_eq!(lib.apply_version_defaults(&ids, false).unwrap(), 0);
        assert!(
            lib.chosen_version(ids[0], VersionKind::Cues)
                .unwrap()
                .is_none()
        );
        // And "none" never chooses, even with versions to pick from.
        lib.set_version_defaults(&VersionDefaults {
            cues: Prefer::Own,
            ..VersionDefaults::default()
        })
        .unwrap();
        assert_eq!(lib.apply_version_defaults(&ids, false).unwrap(), 0);
    }

    #[test]
    fn saved_defaults_read_back_and_unknown_values_fall_back() {
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.version_defaults().unwrap(), VersionDefaults::default());
        let d = VersionDefaults {
            cues: Prefer::Engine,
            grid: Prefer::Rekordbox,
            place: Place::Computer,
            merge: Prefer::Engine,
        };
        lib.set_version_defaults(&d).unwrap();
        assert_eq!(lib.version_defaults().unwrap(), d);
        lib.set_setting("versions_cues", "bogus").unwrap();
        assert_eq!(
            lib.version_defaults().unwrap().cues,
            VersionDefaults::default().cues
        );
    }

    #[test]
    fn changing_the_defaults_and_importing_again_applies_them_to_songs_already_kept() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let mut t = song("One", 1000);
        t.beatgrid = vec![BeatMarker {
            position_ms: 100.0,
            bpm: 120.0,
            beats_per_bar: 4,
            beat_number: 1,
        }];
        let rb = origin(SourceKind::RekordboxDb, "rekordbox");
        // First import with OpenCrate analysing: versions kept, none chosen,
        // and the song waits for analysis.
        let first = lib.capture_versions(&rb, &parsed(vec![t.clone()])).unwrap();
        lib.apply_version_defaults(&first.matched, false).unwrap();
        assert_eq!(lib.own_pending_count().unwrap(), 1);
        // Settings changed to Rekordbox's grid; the same import again has
        // nothing new, but the song is matched and gets the choice.
        lib.set_version_defaults(&VersionDefaults {
            grid: Prefer::Rekordbox,
            ..VersionDefaults::default()
        })
        .unwrap();
        let again = lib.capture_versions(&rb, &parsed(vec![t])).unwrap();
        assert!(again.touched.is_empty());
        assert_eq!(again.matched, ids);
        assert_eq!(
            lib.apply_version_defaults(&again.matched, false).unwrap(),
            1
        );
        let played = lib.playback_track(ids[0]).unwrap();
        assert_eq!(played.beatgrid[0].position_ms, 100.0);
        // A song that uses Rekordbox's grid isn't analysed.
        assert_eq!(lib.own_pending_count().unwrap(), 0);
    }

    #[test]
    fn a_preferred_library_fills_empty_tempo_key_and_preview_but_never_replaces() {
        let (mut lib, ids) = lib_with(&[song("One", 1000), song("Two", 2000)]);
        lib.conn
            .execute("UPDATE tracks SET bpm = 99.0 WHERE id = ?1", [ids[1]])
            .unwrap();
        lib.set_version_defaults(&VersionDefaults {
            grid: Prefer::Rekordbox,
            ..VersionDefaults::default()
        })
        .unwrap();
        let mut one = song("One", 1000);
        one.bpm = Some(128.0);
        one.musical_key = Some("8A".into());
        one.waveform = vec![1, 2, 3];
        let mut two = song("Two", 2000);
        two.bpm = Some(140.0);
        let r = lib
            .capture_versions(
                &origin(SourceKind::RekordboxDb, "rekordbox"),
                &parsed(vec![one, two]),
            )
            .unwrap();
        // Song two has a tempo and nothing else to give.
        assert_eq!(r.filled, 1);
        let read = |id: i64| -> (Option<f64>, Option<String>, Option<Vec<u8>>) {
            lib.conn
                .query_row(
                    "SELECT bpm, musical_key, waveform FROM tracks WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap()
        };
        assert_eq!(
            read(ids[0]),
            (Some(128.0), Some("8A".into()), Some(vec![1, 2, 3]))
        );
        // An existing tempo stays.
        assert_eq!(read(ids[1]).0, Some(99.0));
        // With "OpenCrate analyses" nothing is filled.
        let (mut lib2, ids2) = lib_with(&[song("One", 1000)]);
        let mut one = song("One", 1000);
        one.bpm = Some(128.0);
        let r = lib2
            .capture_versions(
                &origin(SourceKind::RekordboxDb, "rekordbox"),
                &parsed(vec![one]),
            )
            .unwrap();
        assert_eq!(r.filled, 0);
        let bpm: Option<f64> = lib2
            .conn
            .query_row("SELECT bpm FROM tracks WHERE id = ?1", [ids2[0]], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(bpm, None);
    }

    #[test]
    fn asking_for_analysis_goes_back_to_the_own_grid_and_keeps_the_version() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let mut t = song("One", 1000);
        t.beatgrid = vec![BeatMarker {
            position_ms: 100.0,
            bpm: 120.0,
            beats_per_bar: 4,
            beat_number: 1,
        }];
        let rb = origin(SourceKind::RekordboxDb, "rekordbox");
        lib.set_version_defaults(&VersionDefaults {
            grid: Prefer::Rekordbox,
            ..VersionDefaults::default()
        })
        .unwrap();
        let r = lib.capture_versions(&rb, &parsed(vec![t])).unwrap();
        lib.apply_version_defaults(&r.matched, false).unwrap();
        assert_eq!(lib.own_pending_count().unwrap(), 0);
        // "Analyse" on the song: it is queued and uses its own grid again.
        assert_eq!(lib.own_queue_analysis(&ids).unwrap(), 1);
        assert_eq!(lib.own_pending_count().unwrap(), 1);
        assert!(
            lib.chosen_version(ids[0], VersionKind::Grid)
                .unwrap()
                .is_none()
        );
        // An import doesn't take that decision back...
        assert_eq!(lib.apply_version_defaults(&ids, false).unwrap(), 0);
        assert!(
            lib.chosen_version(ids[0], VersionKind::Grid)
                .unwrap()
                .is_none()
        );
        // ...but asking to update from the defaults does.
        assert_eq!(lib.apply_version_defaults(&ids, true).unwrap(), 1);
        assert!(
            lib.chosen_version(ids[0], VersionKind::Grid)
                .unwrap()
                .is_some()
        );
        // With "OpenCrate analyses" as the default, updating goes back to its
        // own grid, which may then be analysed.
        lib.set_version_defaults(&VersionDefaults {
            grid: Prefer::Own,
            ..lib.version_defaults().unwrap()
        })
        .unwrap();
        assert_eq!(lib.apply_version_defaults(&ids, true).unwrap(), 1);
        assert!(
            lib.chosen_version(ids[0], VersionKind::Grid)
                .unwrap()
                .is_none()
        );
        assert_eq!(lib.own_pending_count().unwrap(), 1);
        // Rekordbox's grid is still kept, to choose again.
        assert!(
            lib.track_versions(ids[0])
                .unwrap()
                .iter()
                .any(|v| v.kind == VersionKind::Grid)
        );
    }

    #[test]
    fn the_picker_lists_own_and_every_library_with_the_chosen_one_marked() {
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let mut t = song("One", 1000);
        t.cues = vec![cue(1000.0), cue(2000.0)];
        t.beatgrid = vec![BeatMarker {
            position_ms: 240.0,
            bpm: 128.0,
            beats_per_bar: 4,
            beat_number: 1,
        }];
        t.bpm = Some(128.0);
        let rb = origin(SourceKind::RekordboxDb, "rekordbox");
        let stick = origin(SourceKind::RekordboxUsb, "STICK");
        lib.capture_versions(&rb, &parsed(vec![t.clone()])).unwrap();
        lib.capture_versions(&stick, &parsed(vec![t])).unwrap();
        lib.set_version_choice(ids[0], VersionKind::Grid, Some(&stick))
            .unwrap();
        let v = lib.song_versions(ids[0]).unwrap();
        // Own first (chosen for cues: nothing else is), then each library.
        assert_eq!(v.cues.len(), 3);
        assert!(v.cues[0].origin.is_none() && v.cues[0].chosen);
        assert_eq!(v.cues[1].summary, "2 hot cues");
        assert_eq!(v.grid.len(), 3);
        assert!(v.grid[0].origin.is_none() && !v.grid[0].chosen);
        let chosen: Vec<_> = v.grid.iter().filter(|g| g.chosen).collect();
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].origin.as_ref().unwrap().key, "STICK");
        assert_eq!(chosen[0].summary, "128.00 BPM · first beat at 0.240 s");
        assert_eq!(v.info.len(), 2);
        assert!(!v.edited_cues && !v.edited_grid);
    }

    #[test]
    fn the_list_says_whose_cues_and_grid_a_song_uses() {
        use crate::library::{SortColumn, TrackQuery};
        let (mut lib, ids) = lib_with(&[song("One", 1000)]);
        let own = lib.own_source().unwrap().id;
        let tags = |lib: &Library| {
            let page = lib
                .query_tracks(&TrackQuery {
                    source_id: Some(own),
                    playlist_id: None,
                    smart_id: None,
                    search: String::new(),
                    sort: SortColumn::Title,
                    descending: false,
                    offset: 0,
                    limit: 10,
                })
                .unwrap();
            let r = &page.rows[0];
            (
                r.cues_from.clone(),
                r.grid_from.clone(),
                r.grid_label.clone(),
            )
        };
        // Nothing chosen: OpenCrate's own.
        assert_eq!(
            tags(&lib),
            (
                Some("OC".into()),
                Some("OC".into()),
                Some("OpenCrate's own".into())
            )
        );
        let mut t = song("One", 1000);
        t.beatgrid = vec![BeatMarker {
            position_ms: 100.0,
            bpm: 120.0,
            beats_per_bar: 4,
            beat_number: 1,
        }];
        let stick = VersionOrigin {
            kind: SourceKind::EngineUsb,
            key: "STICK:engine".into(),
            label: "TEILE STICK · Engine DJ".into(),
        };
        lib.capture_versions(&stick, &parsed(vec![t])).unwrap();
        lib.set_version_choice(ids[0], VersionKind::Grid, Some(&stick))
            .unwrap();
        assert_eq!(
            tags(&lib),
            (
                Some("OC".into()),
                Some("EDJ".into()),
                Some("TEILE STICK · Engine DJ".into())
            )
        );
    }

    #[test]
    fn a_batch_choice_changes_songs_with_the_version_and_leaves_the_rest() {
        let (mut lib, ids) = lib_with(&[song("One", 1000), song("Two", 2000), song("Three", 3000)]);
        let grid = vec![BeatMarker {
            position_ms: 100.0,
            bpm: 120.0,
            beats_per_bar: 4,
            beat_number: 1,
        }];
        let mut one = song("One", 1000);
        one.beatgrid = grid.clone();
        let mut two = song("Two", 2000);
        two.beatgrid = grid;
        // "Three" has nothing from Rekordbox.
        lib.capture_versions(
            &origin(SourceKind::RekordboxDb, "rekordbox"),
            &parsed(vec![one, two]),
        )
        .unwrap();
        // "Two" was edited in the player.
        lib.save_track_edits(
            "/music/Two.flac",
            &TrackEdits {
                cues: None,
                loops: None,
                beatgrid: Some(vec![]),
            },
        )
        .unwrap();
        let ov = lib.batch_overview(&ids).unwrap();
        assert_eq!((ov.songs, ov.grid.rekordbox, ov.grid.engine), (3, 2, 0));
        assert_eq!(ov.grid.edited, 1);

        // Rekordbox's grid for all: "One" changes, "Two" is edited (kept),
        // "Three" has none.
        let rb = |lib: &mut Library, discard: bool| {
            lib.batch_choose(
                &ids,
                VersionKind::Grid,
                Prefer::Rekordbox,
                Place::Stick,
                discard,
            )
            .unwrap()
        };
        let r = rb(&mut lib, false);
        assert_eq!((r.changed, r.kept_edits, r.no_version), (1, 1, 1));
        // Again: nothing more changes. Allowing edits to be forgotten takes "Two".
        assert_eq!(rb(&mut lib, false).changed, 0);
        let forced = rb(&mut lib, true);
        assert_eq!((forced.changed, forced.kept_edits), (1, 0));
        assert!(
            lib.track_edits("/music/Two.flac")
                .unwrap()
                .beatgrid
                .is_none()
        );
        // Back to OpenCrate's own for all three.
        let own = lib
            .batch_choose(&ids, VersionKind::Grid, Prefer::Own, Place::Stick, false)
            .unwrap();
        assert_eq!(own.changed, 3);
        assert!(
            lib.chosen_version(ids[0], VersionKind::Grid)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_chosen_library_is_used_for_songs_that_have_its_version() {
        let (mut lib, ids) = lib_with(&[song("One", 1000), song("Two", 2000)]);
        let mut one = song("One", 1000);
        one.cues = vec![cue(1000.0)];
        one.rating = Some(4);
        let rb = origin(SourceKind::RekordboxDb, "rekordbox");
        // Rating is filled even though the default prefers OpenCrate's grid.
        let r = lib
            .capture_versions_with(&rb, &parsed(vec![one]), Fill::Always)
            .unwrap();
        assert_eq!(r.filled, 1);
        let rating: Option<i64> = lib
            .conn
            .query_row("SELECT rating FROM tracks WHERE id = ?1", [ids[0]], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(rating, Some(4));
        // "Two" has no Rekordbox version: left as it is.
        let report = lib.choose_origin_for(&ids, VersionKind::Cues, &rb).unwrap();
        assert_eq!((report.changed, report.no_version), (1, 1));
        assert_eq!(lib.playback_track(ids[0]).unwrap().cues.len(), 1);
        // Again: nothing changes.
        assert_eq!(
            lib.choose_origin_for(&ids, VersionKind::Cues, &rb)
                .unwrap()
                .changed,
            0
        );
        // With Fill::Never nothing is filled.
        let (mut lib2, ids2) = lib_with(&[song("One", 1000)]);
        let mut again = song("One", 1000);
        again.rating = Some(5);
        let r = lib2
            .capture_versions_with(&rb, &parsed(vec![again]), Fill::Never)
            .unwrap();
        assert_eq!(r.filled, 0);
        let rating: Option<i64> = lib2
            .conn
            .query_row("SELECT rating FROM tracks WHERE id = ?1", [ids2[0]], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(rating, None);
    }
}
