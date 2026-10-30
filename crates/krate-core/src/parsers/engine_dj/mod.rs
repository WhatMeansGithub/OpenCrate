//! Engine DJ library reader (`Engine Library/Database2/m.db`, SQLite).
//!
//! The database is opened with `SQLITE_OPEN_READ_ONLY`, so SQLite itself
//! refuses any write. Supports schema 2.x/3.x (Engine DJ 2.0 and later).
//!
//! Quirks handled here:
//! - Track paths are relative to the `Engine Library` folder.
//! - Playlist and entry order are linked lists (`nextListId`,
//!   `nextEntityId`; 0 = last).
//! - Parent playlists hold copies of their children's tracks, marked with
//!   `membershipReference > 0`; only entries with 0 are direct members.
//! - Entries carry a database UUID; entries from other databases (e.g.
//!   stale ones from an older copy of the library) are skipped.
//! - Unsaved playlists (`isPersisted = 0`) are skipped.

pub(crate) mod blobs;

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

use crate::model::{BeatMarker, Cue, Loop, ParsedLibrary, PlaylistNode, Rgb, Track};
use crate::util::unix_to_date;
use crate::{Error, Result};

/// The default Engine Library folder for this user, if it exists.
pub fn detect() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    let dir = PathBuf::from(home).join("Music").join("Engine Library");
    database_path(&dir).is_file().then_some(dir)
}

/// `Engine Library/Database2/m.db`
pub fn database_path(library_dir: &Path) -> PathBuf {
    library_dir.join("Database2").join("m.db")
}

/// The library's own id (`Information.uuid`), which Engine DJ writes on
/// every entry it makes, so it can tell its own from other databases'.
/// Read-only.
pub fn library_uuid(library_dir: &Path) -> Result<String> {
    let db_path = database_path(library_dir);
    if !db_path.is_file() {
        return Err(Error::NotFound(db_path));
    }
    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(3))?;
    Ok(conn.query_row("SELECT uuid FROM Information", [], |r| r.get(0))?)
}

/// Read an Engine Library folder.
pub fn parse(library_dir: &Path) -> Result<ParsedLibrary> {
    parse_database(&database_path(library_dir), library_dir)
}

/// Read an Engine `m.db` at `db_path`, resolving its relative track paths
/// against `library_dir` (they differ for backup copies).
pub fn parse_database(db_path: &Path, library_dir: &Path) -> Result<ParsedLibrary> {
    let db_path = db_path.to_path_buf();
    if !db_path.is_file() {
        return Err(Error::NotFound(db_path));
    }
    let conn = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    // If Engine is writing right now, wait briefly instead of failing.
    conn.busy_timeout(std::time::Duration::from_secs(3))?;

    let schema_major: i64 =
        conn.query_row("SELECT schemaVersionMajor FROM Information", [], |r| {
            r.get(0)
        })?;
    if schema_major < 2 {
        return Err(Error::Unsupported(format!(
            "Engine DJ database schema {schema_major}.x (Engine Prime 1.x) isn't supported"
        )));
    }
    let local_uuid: String = conn.query_row("SELECT uuid FROM Information", [], |r| r.get(0))?;

    let (tracks, index_by_id) = read_tracks(&conn, library_dir)?;
    let playlists = read_playlists(&conn, &local_uuid, &index_by_id)?;
    Ok(ParsedLibrary { tracks, playlists })
}

/// Raw columns of one Track row plus its performance data.
struct Row {
    id: i64,
    path: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    label: Option<String>,
    remixer: Option<String>,
    comment: Option<String>,
    file_type: Option<String>,
    length: Option<f64>,
    bpm_analyzed: Option<f64>,
    bpm: Option<f64>,
    key: Option<i64>,
    year: Option<i32>,
    rating: Option<i64>,
    last_edit_time: Option<i64>,
    bitrate: Option<i64>,
    file_bytes: Option<i64>,
    date_added: Option<i64>,
    track_data: Option<Vec<u8>>,
    beat_data: Option<Vec<u8>>,
    quick_cues: Option<Vec<u8>>,
    loops: Option<Vec<u8>>,
    overview: Option<Vec<u8>>,
}

type Tracks = (Vec<(String, Track)>, HashMap<i64, usize>);

fn read_tracks(conn: &Connection, library_dir: &Path) -> Result<Tracks> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.path, t.title, t.artist, t.album, t.genre, t.label, t.remixer,
                t.comment, t.fileType, t.length, t.bpmAnalyzed, t.bpm, t.key, t.year, t.rating,
                t.bitrate, t.fileBytes, t.dateAdded,
                p.trackData, p.beatData, p.quickCues, p.loops, p.overviewWaveFormData, t.lastEditTime
         FROM Track t LEFT JOIN PerformanceData p ON p.trackId = t.id
         WHERE t.path IS NOT NULL AND t.path != ''
         ORDER BY t.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Row {
            id: r.get(0)?,
            path: r.get(1)?,
            title: r.get(2)?,
            artist: r.get(3)?,
            album: r.get(4)?,
            genre: r.get(5)?,
            label: r.get(6)?,
            remixer: r.get(7)?,
            comment: r.get(8)?,
            file_type: r.get(9)?,
            length: r.get(10)?,
            bpm_analyzed: r.get(11)?,
            bpm: r.get(12)?,
            key: r.get(13)?,
            year: r.get(14)?,
            rating: r.get(15)?,
            last_edit_time: r.get(24)?,
            bitrate: r.get(16)?,
            file_bytes: r.get(17)?,
            date_added: r.get(18)?,
            track_data: r.get(19)?,
            beat_data: r.get(20)?,
            quick_cues: r.get(21)?,
            loops: r.get(22)?,
            overview: r.get(23)?,
        })
    })?;

    let mut tracks = Vec::new();
    let mut index_by_id = HashMap::new();
    for row in rows {
        let row = row?;
        index_by_id.insert(row.id, tracks.len());
        tracks.push((row.id.to_string(), map_track(row, library_dir)));
    }
    Ok((tracks, index_by_id))
}

fn map_track(row: Row, library_dir: &Path) -> Track {
    let text = |s: Option<String>| s.unwrap_or_default();
    let mut track = Track {
        title: text(row.title),
        artist: text(row.artist),
        album: text(row.album),
        genre: text(row.genre),
        label: text(row.label),
        remixer: text(row.remixer),
        comment: text(row.comment),
        location: row
            .path
            .map(|p| resolve_path(library_dir, &p))
            .unwrap_or_default(),
        file_kind: row
            .file_type
            .map(|t| format!("{} File", t.to_uppercase()))
            .unwrap_or_default(),
        duration_ms: row.length.filter(|l| *l > 0.0).map(|l| l * 1000.0),
        // Prefer the precise analysed BPM over the rounded `bpm` column.
        bpm: row.bpm_analyzed.or(row.bpm).filter(|b| *b > 0.0),
        musical_key: row.key.and_then(key_name).map(str::to_string),
        year: row.year.filter(|y| *y > 0),
        // 0-100 in steps of 20.
        rating: row
            .rating
            .map(|r| (r.clamp(0, 100) / 20) as u8)
            .filter(|r| *r > 0),
        edited_at: row.last_edit_time.filter(|t| *t > 0),
        bitrate_kbps: row
            .bitrate
            .and_then(|b| u32::try_from(b).ok())
            .filter(|b| *b > 0),
        file_size_bytes: row
            .file_bytes
            .and_then(|b| u64::try_from(b).ok())
            .filter(|b| *b > 0),
        date_added: row.date_added.and_then(unix_to_date),
        ..Default::default()
    };

    // Performance data is best-effort: a corrupt blob loses that track's
    // cues, grid or waveform, not the whole import.
    let preview = row
        .overview
        .as_deref()
        .and_then(|d| blobs::uncompress(d).ok())
        .map(|d| crate::audio::waveform::preview_from_engine_overview(&d))
        .unwrap_or_default();
    track.waveform = preview.heights;
    track.waveform_bands = preview.bands;
    let sample_rate = row
        .track_data
        .as_deref()
        .and_then(|d| blobs::uncompress(d).ok())
        .and_then(|d| blobs::sample_rate(&d).ok().flatten());
    track.sample_rate_hz = sample_rate.map(|r| r as u32);
    if let Some(rate) = sample_rate {
        let to_ms = |samples: f64| samples / rate * 1000.0;
        if let Some(grid) = row
            .beat_data
            .as_deref()
            .and_then(|d| blobs::uncompress(d).ok())
            .and_then(|d| blobs::beat_grid(&d).ok())
        {
            track.beatgrid = grid_to_markers(&grid, rate);
        }
        if let Some(cues) = row
            .quick_cues
            .as_deref()
            .and_then(|d| blobs::uncompress(d).ok())
            .and_then(|d| blobs::quick_cues(&d).ok())
        {
            for c in cues.hot_cues {
                track.cues.push(Cue {
                    slot: Some(c.slot),
                    position_ms: to_ms(c.sample_offset),
                    name: c.label,
                    color: Some(rgb(c.color)),
                });
            }
            if let Some(main) = cues.main_cue {
                track.cues.push(Cue {
                    slot: None,
                    position_ms: to_ms(main),
                    name: String::new(),
                    color: None,
                });
            }
        }
        if let Some(loops) = row.loops.as_deref().and_then(|d| blobs::loops(d).ok()) {
            for l in loops {
                track.loops.push(Loop {
                    slot: Some(l.slot),
                    start_ms: to_ms(l.start),
                    end_ms: to_ms(l.end),
                    name: l.label,
                    color: Some(rgb(l.color)),
                });
            }
        }
    }
    track
}

fn rgb((r, g, b): (u8, u8, u8)) -> Rgb {
    Rgb { r, g, b }
}

/// Engine's grid has a marker at the first beat and one at the last (more
/// for tempo changes); the tempo between two markers follows from their
/// distance. Converts to the model's "tempo from here on" markers.
pub(crate) fn grid_to_markers(grid: &[blobs::GridMarker], sample_rate: f64) -> Vec<BeatMarker> {
    grid.windows(2)
        .filter_map(|pair| {
            let (a, b) = (&pair[0], &pair[1]);
            let seconds = (b.sample_offset - a.sample_offset) / sample_rate;
            let beats = (b.beat_number - a.beat_number) as f64;
            if seconds <= 0.0 || beats <= 0.0 {
                return None;
            }
            let bpm = beats / seconds * 60.0;
            let beat_ms = 60_000.0 / bpm;
            // Engine anchors grids a few beats before the track starts;
            // move the anchor forward to the first beat at or after 0.
            let mut position_ms = a.sample_offset / sample_rate * 1000.0;
            let mut beat_number = a.beat_number;
            if position_ms < 0.0 {
                let skip = (-position_ms / beat_ms).ceil();
                position_ms += skip * beat_ms;
                beat_number += skip as i64;
            }
            Some(BeatMarker {
                position_ms,
                bpm,
                beats_per_bar: 4,
                // beat_number counts from the first downbeat (0); map to
                // 1..=4, also for negative numbers before it.
                beat_number: (beat_number.rem_euclid(4) + 1) as u8,
            })
        })
        .collect()
}

/// Engine's key index → key name, ordered around the circle of fifths
/// (C, Am, G, Em, ...). Names match what Rekordbox displays.
fn key_name(key: i64) -> Option<&'static str> {
    const KEYS: [&str; 24] = [
        "C", "Am", "G", "Em", "D", "Bm", "A", "F#m", "E", "Dbm", "B", "Abm", "F#", "Ebm", "Db",
        "Bbm", "Ab", "Fm", "Eb", "Cm", "Bb", "Gm", "F", "Dm",
    ];
    usize::try_from(key).ok().and_then(|i| KEYS.get(i).copied())
}

/// Join a library-relative path and tidy `..` segments without touching
/// the filesystem (the file may be on a disconnected drive).
fn resolve_path(library_dir: &Path, relative: &str) -> String {
    let joined = library_dir.join(relative);
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

struct ListRow {
    id: i64,
    title: String,
    parent_id: i64,
    next_id: i64,
    persisted: bool,
}

fn read_playlists(
    conn: &Connection,
    local_uuid: &str,
    index_by_id: &HashMap<i64, usize>,
) -> Result<Vec<PlaylistNode>> {
    let mut stmt = conn.prepare(
        // All lists, saved or not: unsaved ones can sit inside the
        // linked-list chain, so they're needed for ordering.
        "SELECT id, title, parentListId, nextListId, IFNULL(isPersisted, 1) FROM Playlist",
    )?;
    let lists = stmt
        .query_map([], |r| {
            Ok(ListRow {
                id: r.get(0)?,
                title: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                parent_id: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                next_id: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                persisted: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    // Direct members of each list, in linked-list order.
    let mut stmt = conn.prepare(
        "SELECT id, listId, trackId, nextEntityId FROM PlaylistEntity
         WHERE databaseUuid = ?1 AND IFNULL(membershipReference, 0) = 0",
    )?;
    let mut entities: HashMap<i64, Vec<(i64, i64, i64)>> = HashMap::new();
    for row in stmt.query_map([local_uuid], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })? {
        let (id, list_id, track_id, next_id) = row?;
        entities
            .entry(list_id)
            .or_default()
            .push((id, track_id, next_id));
    }

    let mut by_parent: HashMap<i64, Vec<ListRow>> = HashMap::new();
    for list in lists {
        by_parent.entry(list.parent_id).or_default().push(list);
    }
    Ok(build_level(0, &mut by_parent, &entities, index_by_id, 0))
}

/// Put items into linked-list order: start with the one nobody points to
/// and follow `next` pointers. Anything left over (a broken chain) is
/// appended in id order so nothing is lost.
fn linked_order<T>(items: Vec<T>, id: impl Fn(&T) -> i64, next: impl Fn(&T) -> i64) -> Vec<T> {
    let pointed_to: std::collections::HashSet<i64> = items.iter().map(&next).collect();
    let mut by_id: HashMap<i64, T> = items.into_iter().map(|t| (id(&t), t)).collect();
    let mut ordered = Vec::with_capacity(by_id.len());
    let mut current = by_id
        .keys()
        .copied()
        .filter(|k| !pointed_to.contains(k))
        .min();
    while let Some(key) = current {
        let Some(item) = by_id.remove(&key) else {
            break;
        };
        current = Some(next(&item)).filter(|n| *n != 0);
        ordered.push(item);
    }
    let mut rest: Vec<T> = by_id.into_values().collect();
    rest.sort_by_key(&id);
    ordered.extend(rest);
    ordered
}

fn build_level(
    parent_id: i64,
    by_parent: &mut HashMap<i64, Vec<ListRow>>,
    entities: &HashMap<i64, Vec<(i64, i64, i64)>>,
    index_by_id: &HashMap<i64, usize>,
    depth: usize,
) -> Vec<PlaylistNode> {
    let Some(children) = by_parent.remove(&parent_id) else {
        return Vec::new();
    };
    // `remove` also guards against cycles: a list can't be visited twice.
    if depth > 64 {
        return Vec::new();
    }
    let mut nodes = Vec::new();
    let ordered = linked_order(children, |l| l.id, |l| l.next_id);
    for list in ordered.into_iter().filter(|l| l.persisted) {
        let tracks: Vec<usize> = entities
            .get(&list.id)
            .map(|e| {
                linked_order(e.clone(), |x| x.0, |x| x.2)
                    .iter()
                    .filter_map(|(_, track_id, _)| index_by_id.get(track_id).copied())
                    .collect()
            })
            .unwrap_or_default();
        let sub = build_level(list.id, by_parent, entities, index_by_id, depth + 1);
        if sub.is_empty() {
            nodes.push(PlaylistNode::Playlist {
                name: list.title,
                tracks,
            });
        } else {
            // Engine lets a list have both sub-lists and its own tracks;
            // the model doesn't, so own tracks become a first child.
            let mut children = Vec::with_capacity(sub.len() + 1);
            if !tracks.is_empty() {
                children.push(PlaylistNode::Playlist {
                    name: list.title.clone(),
                    tracks,
                });
            }
            children.extend(sub);
            nodes.push(PlaylistNode::Folder {
                name: list.title,
                children,
            });
        }
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_resolve_relative_to_library() {
        assert_eq!(
            resolve_path(
                Path::new("/Users/me/Music/Engine Library"),
                "../PioneerDJ/a b.mp3"
            ),
            "/Users/me/Music/PioneerDJ/a b.mp3"
        );
    }

    #[test]
    fn keys() {
        assert_eq!(key_name(19), Some("Cm"));
        assert_eq!(key_name(24), None);
    }

    #[test]
    fn linked_lists_order_and_keep_orphans() {
        // (id, next): 3 -> 1 -> 2 -> end, and 9 is orphaned.
        let items = vec![(1, 2), (2, 0), (3, 1), (9, 42)];
        let ordered = linked_order(items, |x| x.0, |x| x.1);
        let ids: Vec<i64> = ordered.iter().map(|x| x.0).collect();
        assert_eq!(ids, [3, 1, 2, 9]);
    }

    #[test]
    fn grid_markers_give_bpm() {
        let grid = vec![
            blobs::GridMarker {
                sample_offset: 4410.0,
                beat_number: -4,
                beats_to_next: 8,
                unknown: 0,
            },
            // 8 beats in 3.75 s = 128 BPM.
            blobs::GridMarker {
                sample_offset: 4410.0 + 3.75 * 44100.0,
                beat_number: 4,
                beats_to_next: 0,
                unknown: 0,
            },
        ];
        let markers = grid_to_markers(&grid, 44100.0);
        assert_eq!(markers.len(), 1);
        assert!((markers[0].bpm - 128.0).abs() < 1e-9);
        assert_eq!(markers[0].position_ms, 100.0);
        assert_eq!(markers[0].beat_number, 1);
    }

    #[test]
    fn negative_grid_anchor_moves_to_first_beat_after_zero() {
        // 120 BPM (500 ms/beat), anchored at -1200 ms on beat 0 (bar start).
        let rate = 1000.0;
        let grid = vec![
            blobs::GridMarker {
                sample_offset: -1200.0,
                beat_number: 0,
                beats_to_next: 4,
                unknown: 0,
            },
            blobs::GridMarker {
                sample_offset: 800.0,
                beat_number: 4,
                beats_to_next: 0,
                unknown: 0,
            },
        ];
        let m = &grid_to_markers(&grid, rate)[0];
        // Skips 3 beats: -1200 + 1500 = 300 ms, now on beat 4 of the bar.
        assert!((m.position_ms - 300.0).abs() < 1e-9);
        assert_eq!(m.beat_number, 4);
    }
}
