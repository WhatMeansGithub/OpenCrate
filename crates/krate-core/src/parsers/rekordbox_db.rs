//! Rekordbox 6/7 library reader (`master.db` + `share/` ANLZ files), via `rbox`.
//!
//! **Safety:** `rbox` opens `master.db` read-write and sets SQLite pragmas
//! on every connection, so it is never pointed at the user's real file.
//! Instead we copy `master.db` (plus its `-wal` file, which holds recent
//! changes not yet merged into the main file) into a private temporary
//! folder and read that snapshot. The originals are only ever read by the
//! copy. ANLZ analysis files are read in place; `rbox` opens them with
//! `File::open`, which is read-only.
//!
//! What comes from where:
//! - tracks, cues, loops, playlists: `master.db`
//! - beatgrids: `ANLZ*.DAT` (PQTZ section)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rbox::enums::PlaylistType;
use rbox::masterdb::models::{DjmdContentView, DjmdCue, DjmdPlaylist};
use rbox::{MasterDb, RekordboxOptions};

use crate::model::{BeatMarker, Cue, Loop, ParsedLibrary, PlaylistNode, Rgb, Track};
use crate::{Error, Result};

/// True if Rekordbox is running on this computer.
pub fn is_rekordbox_running() -> bool {
    crate::apps::running().rekordbox
}

/// Where Rekordbox keeps its library on this computer.
#[derive(Debug, Clone, PartialEq)]
pub struct Location {
    pub db_path: PathBuf,
    /// The `share` folder holding ANLZ analysis files.
    pub analysis_root: PathBuf,
}

/// Find the local Rekordbox library from Rekordbox's own settings
/// (`options.json`), or `None` if Rekordbox isn't set up here.
pub fn detect() -> Option<Location> {
    let options = RekordboxOptions::open().ok()?;
    options.db_path.is_file().then_some(Location {
        db_path: options.db_path,
        analysis_root: options.analysis_root,
    })
}

impl Location {
    /// A `master.db` chosen by hand; its analysis files are assumed to be
    /// in the `share` folder next to it, which is Rekordbox's default.
    pub fn from_db_path(db_path: &Path) -> Self {
        let dir = db_path.parent().unwrap_or(Path::new("."));
        Location {
            db_path: db_path.to_path_buf(),
            analysis_root: dir.join("share"),
        }
    }
}

/// Read a Rekordbox library from a snapshot copy of its database.
pub fn parse(location: &Location) -> Result<ParsedLibrary> {
    if !location.db_path.is_file() {
        return Err(Error::NotFound(location.db_path.clone()));
    }
    // `TempDir` deletes the folder when it goes out of scope (Rust's
    // "Drop" - like a Python context manager, but automatic).
    let snapshot_dir = tempfile::Builder::new()
        .prefix("krate-rekordbox-")
        .tempdir()?;
    let snapshot = snapshot_dir.path().join("master.db");
    std::fs::copy(&location.db_path, &snapshot)?;
    let wal = sibling_with_suffix(&location.db_path, "-wal");
    if wal.is_file() {
        std::fs::copy(&wal, sibling_with_suffix(&snapshot, "-wal"))?;
    }

    let options = RekordboxOptions {
        db_path: snapshot.clone(),
        analysis_root: location.analysis_root.clone(),
        settings_root: snapshot_dir.path().to_path_buf(),
    };
    let mut db = MasterDb::from_options(&options)?;
    let parsed = read_library(&mut db);
    // Close the database before the snapshot folder is deleted (Windows
    // refuses to delete files that are still open).
    drop(db);
    drop(snapshot_dir);
    parsed
}

/// The library's own id (`djmdProperty.DBID`), which Rekordbox writes on
/// every stick it exports to, so it can tell its own sticks (and their
/// tracks) from other libraries'. Read from a snapshot, like [`parse`].
pub fn library_id(location: &Location) -> Result<Option<u32>> {
    if !location.db_path.is_file() {
        return Err(Error::NotFound(location.db_path.clone()));
    }
    let snapshot_dir = tempfile::Builder::new()
        .prefix("krate-rekordbox-")
        .tempdir()?;
    let snapshot = snapshot_dir.path().join("master.db");
    std::fs::copy(&location.db_path, &snapshot)?;
    let wal = sibling_with_suffix(&location.db_path, "-wal");
    if wal.is_file() {
        std::fs::copy(&wal, sibling_with_suffix(&snapshot, "-wal"))?;
    }
    let options = RekordboxOptions {
        db_path: snapshot.clone(),
        analysis_root: location.analysis_root.clone(),
        settings_root: snapshot_dir.path().to_path_buf(),
    };
    let mut db = MasterDb::from_options(&options)?;
    let id = db
        .get_properties()?
        .into_iter()
        .find_map(|p| p.db_id.trim().parse::<u32>().ok());
    drop(db);
    drop(snapshot_dir);
    Ok(id)
}

fn sibling_with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn read_library(db: &mut MasterDb) -> Result<ParsedLibrary> {
    let contents: Vec<DjmdContentView> = db
        .get_contents_with_relations()?
        .into_iter()
        .filter(|c| c.content.rb_local_deleted == 0)
        .collect();

    // Group cues by track. `entry().or_default()` is "get or insert empty".
    let mut cues_by_content: HashMap<String, Vec<DjmdCue>> = HashMap::new();
    for cue in db.get_cues()? {
        if cue.rb_local_deleted == 0 {
            cues_by_content
                .entry(cue.content_id.clone())
                .or_default()
                .push(cue);
        }
    }

    let mut tracks = Vec::with_capacity(contents.len());
    let mut index_by_id = HashMap::with_capacity(contents.len());
    for view in &contents {
        let id = view.content.id.clone();
        let mut track = map_track(view);
        (track.beatgrid, track.waveform, track.waveform_bands) = read_analysis(db, &id);
        if let Some(cues) = cues_by_content.get(&id) {
            add_cues(&mut track, cues);
        }
        index_by_id.insert(id.clone(), tracks.len());
        tracks.push((id, track));
    }

    let playlists = read_playlists(db, &index_by_id)?;
    Ok(ParsedLibrary { tracks, playlists })
}

fn map_track(view: &DjmdContentView) -> Track {
    let c = &view.content;
    let name = |n: Option<&String>| n.cloned().unwrap_or_default();
    Track {
        title: c.title.clone().unwrap_or_default(),
        artist: name(view.artist.as_ref().map(|a| &a.name)),
        album: name(view.album.as_ref().map(|a| &a.name)),
        genre: name(view.genre.as_ref().map(|g| &g.name)),
        label: name(view.label.as_ref().map(|l| &l.name)),
        remixer: name(view.remixer.as_ref().map(|r| &r.name)),
        comment: c.commnt.clone().unwrap_or_default(),
        location: c.folder_path.clone().unwrap_or_default(),
        file_kind: file_kind(c.file_type).to_string(),
        // Length is whole seconds.
        duration_ms: c.length.filter(|l| *l > 0).map(|l| l as f64 * 1000.0),
        // BPM is stored in hundredths: 12800 = 128.00.
        bpm: c.bpm.filter(|b| *b > 0).map(|b| b as f64 / 100.0),
        musical_key: view
            .key
            .as_ref()
            .map(|k| k.name.clone())
            .filter(|k| !k.is_empty()),
        year: c.release_year.filter(|y| *y > 0),
        // Already 0-5 in master.db (unlike the XML's 0-255).
        rating: c
            .rating
            .and_then(|r| u8::try_from(r).ok())
            .filter(|r| *r > 0),
        play_count: c.dj_play_count.and_then(|p| u32::try_from(p).ok()),
        bitrate_kbps: c
            .bit_rate
            .and_then(|b| u32::try_from(b).ok())
            .filter(|b| *b > 0),
        sample_rate_hz: c
            .sample_rate
            .and_then(|s| u32::try_from(s).ok())
            .filter(|s| *s > 0),
        file_size_bytes: c
            .file_size
            .and_then(|s| u64::try_from(s).ok())
            .filter(|s| *s > 0),
        date_added: c.stock_date.clone().filter(|d| !d.is_empty()),
        cues: Vec::new(),
        loops: Vec::new(),
        beatgrid: Vec::new(),
        waveform: Vec::new(),
        waveform_bands: Vec::new(),
        engine_overview: Vec::new(),
        edited_at: Some(c.updated_at.timestamp()),
    }
}

/// Rekordbox's numeric file type, as the same labels the XML export uses.
fn file_kind(file_type: i32) -> &'static str {
    match file_type {
        1 => "MP3 File",
        4 => "M4A File",
        5 => "FLAC File",
        11 => "WAV File",
        12 => "AIFF File",
        _ => "",
    }
}

/// `djmdCue.Kind` → hot cue slot. 0 is a memory cue; hot cues A-C are
/// 1-3 and D-H are 5-9 (4 is skipped). Verified against the XML export of
/// the same library.
fn hot_cue_slot(kind: i32) -> Option<u8> {
    match kind {
        1..=3 => Some((kind - 1) as u8),
        5..=9 => Some((kind - 2) as u8),
        _ => None,
    }
}

/// `djmdCue.ColorTableIndex` → the RGB Rekordbox writes for it in XML
/// exports. Only indexes confirmed by comparing a real library's
/// `master.db` with its XML export are listed. Checked first, so a track
/// read from `master.db` gets the same colours as from the XML export.
pub(crate) const CUE_COLORS: &[(i32, (u8, u8, u8))] = &[
    (8, (69, 172, 219)),
    (21, (60, 235, 80)),
    (22, (40, 226, 20)),
    (36, (255, 140, 0)),
    (43, (255, 55, 111)),
];

/// `ColorTableIndex` → the RGB a USB export gives players for it (the
/// stick's `PCO2` cue entries): Rekordbox's 16 hot cue colours, plus
/// orange. Confirmed 2026-10-20 with a Rekordbox 7 export of hot cues in
/// every colour. Used where the XML colour isn't known, and as the
/// colours OpenCrate's own colours are matched to when saving.
pub(crate) const PLAYER_CUE_COLORS: &[(i32, (u8, u8, u8))] = &[
    (1, (0, 0, 255)),
    (5, (0, 112, 255)),
    (9, (0, 224, 255)),
    (14, (0, 255, 163)),
    (18, (0, 255, 71)),
    (22, (26, 255, 0)),
    (26, (128, 255, 0)),
    (30, (230, 255, 0)),
    (32, (255, 232, 0)),
    (36, (255, 140, 0)),
    (38, (255, 94, 0)),
    (42, (255, 0, 0)),
    (45, (255, 0, 69)),
    (49, (255, 0, 161)),
    (56, (179, 0, 255)),
    (60, (77, 0, 255)),
    (62, (26, 0, 255)),
];

fn cue_color(color_table_index: Option<i32>) -> Option<Rgb> {
    let index = color_table_index?;
    let &(_, (r, g, b)) = CUE_COLORS
        .iter()
        .chain(PLAYER_CUE_COLORS)
        .find(|(i, _)| *i == index)?;
    Some(Rgb { r, g, b })
}

fn add_cues(track: &mut Track, cues: &[DjmdCue]) {
    let mut cues: Vec<&DjmdCue> = cues.iter().collect();
    cues.sort_by_key(|c| c.in_msec);
    for c in cues {
        let slot = hot_cue_slot(c.kind);
        let name = c.comment.clone().unwrap_or_default();
        let color = cue_color(c.color_table_index);
        // A loop has an end point; plain cues store -1 there.
        if c.out_msec > c.in_msec {
            track.loops.push(Loop {
                slot,
                start_ms: c.in_msec as f64,
                end_ms: c.out_msec as f64,
                name,
                color,
            });
        } else {
            track.cues.push(Cue {
                slot,
                position_ms: c.in_msec as f64,
                name,
                color,
            });
        }
    }
}

/// Read a track's beatgrid and preview waveform from its ANLZ `.DAT`
/// file. Missing or unreadable analysis isn't an error - unanalysed tracks
/// have neither.
fn read_analysis(db: &mut MasterDb, content_id: &str) -> (Vec<BeatMarker>, Vec<u8>, Vec<u8>) {
    let Ok(Some(mut files)) = db.get_content_anlz_files(content_id) else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let grid = match files.dat.get_beat_grid() {
        Ok(Some(grid)) => beats_to_markers(
            grid.beats
                .iter()
                .map(|b| (b.time as f64, b.tempo as f64 / 100.0, b.beat_number)),
        ),
        _ => Vec::new(),
    };
    let (waveform, bands) = previews(&mut files.dat, files.ext.as_mut());
    (grid, waveform, bands)
}

/// The list preview of a track from its analysis files: the shape (from
/// the `.DAT`) and the three frequency bands (from the `.EXT`). Either is
/// empty when the file lacks it. Also used for sticks (`rekordbox_usb`).
pub(crate) fn previews(
    dat: &mut rbox::anlz::Anlz,
    ext: Option<&mut rbox::anlz::Anlz>,
) -> (Vec<u8>, Vec<u8>) {
    // PWAV: 400 columns, each a 5-bit height.
    let waveform = match dat.get_waveform_preview() {
        Ok(Some(preview)) => {
            let heights: Vec<f32> = preview.data.iter().map(|c| c.height() as f32).collect();
            crate::audio::waveform::preview_from(&heights)
        }
        _ => Vec::new(),
    };
    // PWV4 (in the `.EXT` file): the colour preview, energy per third of the
    // frequencies, for the Tri-band and RGB looks of the list preview.
    let bands = ext
        .and_then(|ext| ext.get_waveform_color_preview().ok().flatten())
        .map(|p| {
            let entries: Vec<(u8, u8, u8)> = p
                .data
                .iter()
                .map(|c| {
                    (
                        c.energy_bottom_third_freq,
                        c.energy_mid_third_freq,
                        c.energy_top_third_freq,
                    )
                })
                .collect();
            crate::audio::waveform::preview_from_rekordbox_color(&entries)
        })
        .unwrap_or_default();
    (waveform, bands)
}

/// ANLZ stores every single beat. The model only needs a marker where the
/// grid starts and wherever the tempo changes, like the XML export.
///
/// A steady grid (one tempo throughout) becomes a single marker. Its
/// stored tempo is rounded to 0.01 BPM, which over a long track can put the
/// last beats 20+ ms off Rekordbox's; when any beat is more than
/// [`STEADY_MS`] off, the tempo is taken from the first and last beat
/// instead (otherwise kept, so grids that fit don't change). In a
/// variable-tempo grid (Rekordbox's dynamic analysis) the stored per-beat
/// tempo is only approximate and the beats' spacing varies even where it
/// stays the same, so markers follow the beats themselves: each one runs
/// as long as the beats after it lie on a straight line (within
/// [`ON_LINE_MS`], their times being whole milliseconds), with the tempo of
/// that line, and the next marker starts on its last beat.
pub(crate) fn beats_to_markers(beats: impl Iterator<Item = (f64, f64, u16)>) -> Vec<BeatMarker> {
    let beats: Vec<(f64, f64, u16)> = beats.collect();
    let marker = |(position_ms, bpm, beat_number): (f64, f64, u16)| BeatMarker {
        position_ms,
        bpm,
        beats_per_bar: 4,
        beat_number: u8::try_from(beat_number).unwrap_or(1),
    };
    let Some(&first) = beats.first() else {
        return Vec::new();
    };
    if beats.iter().all(|b| (b.1 - first.1).abs() <= 0.001) {
        let step = 60_000.0 / first.1;
        let off = |step: f64| {
            beats
                .iter()
                .enumerate()
                .map(|(k, b)| (first.0 + k as f64 * step - b.0).abs())
                .fold(0.0, f64::max)
        };
        let last = beats[beats.len() - 1];
        let mut m = marker(first);
        if beats.len() > 1 && last.0 > first.0 && off(step) > STEADY_MS {
            m.bpm = (beats.len() - 1) as f64 * 60_000.0 / (last.0 - first.0);
        }
        return vec![m];
    }
    let mut markers = Vec::new();
    let mut s = 0;
    while s + 1 < beats.len() {
        // The furthest beat `j` with every beat from `s` to it on the line.
        let mut j = s + 1;
        while j + 1 < beats.len() && on_line(&beats[s..=j + 1]) {
            j += 1;
        }
        let bpm = (j - s) as f64 * 60_000.0 / (beats[j].0 - beats[s].0);
        markers.push(marker((beats[s].0, bpm, beats[s].2)));
        s = j;
    }
    // The last beat: Rekordbox's own tempo runs on to the end.
    markers.push(marker(beats[s]));
    markers
}

/// How far (ms) a steady grid's stored tempo may put a beat off Rekordbox's
/// (its beat times are whole milliseconds) before the tempo is refitted.
const STEADY_MS: f64 = 2.0;

/// How far (ms) a beat may be off a straight line through its neighbours
/// and still belong to the same marker.
const ON_LINE_MS: f64 = 1.5;

/// Do all of `beats` lie (within [`ON_LINE_MS`]) on the line from the
/// first to the last, evenly spaced?
fn on_line(beats: &[(f64, f64, u16)]) -> bool {
    let (Some(a), Some(b)) = (beats.first(), beats.last()) else {
        return true;
    };
    let step = (b.0 - a.0) / (beats.len() - 1) as f64;
    step > 0.0
        && beats
            .iter()
            .enumerate()
            .all(|(k, x)| (a.0 + k as f64 * step - x.0).abs() <= ON_LINE_MS)
}

fn read_playlists(
    db: &mut MasterDb,
    index_by_id: &HashMap<String, usize>,
) -> Result<Vec<PlaylistNode>> {
    let mut by_parent: HashMap<String, Vec<DjmdPlaylist>> = HashMap::new();
    for p in db.get_playlists()? {
        if p.rb_local_deleted == 0 {
            by_parent.entry(p.parent_id.clone()).or_default().push(p);
        }
    }
    for children in by_parent.values_mut() {
        children.sort_by_key(|p| p.seq);
    }
    build_level(db, "root", &by_parent, index_by_id, 0)
}

fn build_level(
    db: &mut MasterDb,
    parent_id: &str,
    by_parent: &HashMap<String, Vec<DjmdPlaylist>>,
    index_by_id: &HashMap<String, usize>,
    depth: usize,
) -> Result<Vec<PlaylistNode>> {
    // Guard against a corrupt parent chain looping forever.
    if depth > 64 {
        return Ok(Vec::new());
    }
    let mut nodes = Vec::new();
    for p in by_parent
        .get(parent_id)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let node = match p.attribute {
            PlaylistType::Folder => PlaylistNode::Folder {
                name: p.name.clone(),
                children: build_level(db, &p.id, by_parent, index_by_id, depth + 1)?,
            },
            PlaylistType::SmartList => PlaylistNode::Playlist {
                name: p.name.clone(),
                // rbox evaluates the smart playlist's rules for us.
                tracks: db
                    .get_playlist_contents(&p.id)?
                    .iter()
                    .filter_map(|c| index_by_id.get(&c.id).copied())
                    .collect(),
            },
            _ => {
                let mut songs = db.get_playlist_songs(&p.id)?;
                songs.sort_by_key(|s| s.track_no);
                PlaylistNode::Playlist {
                    name: p.name.clone(),
                    tracks: songs
                        .iter()
                        .filter(|s| s.rb_local_deleted == 0)
                        .filter_map(|s| index_by_id.get(&s.content_id).copied())
                        .collect(),
                }
            }
        };
        nodes.push(node);
    }
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hot_cue_kinds_skip_four() {
        let slots: Vec<_> = (0..=9).map(hot_cue_slot).collect();
        assert_eq!(
            slots,
            [
                None,
                Some(0),
                Some(1),
                Some(2),
                None,
                Some(3),
                Some(4),
                Some(5),
                Some(6),
                Some(7)
            ]
        );
    }

    #[test]
    fn steady_beats_become_one_marker() {
        let beats = [(54.0, 133.0, 3), (505.0, 133.0, 4), (956.0, 133.0, 1)];
        let markers = beats_to_markers(beats.into_iter());
        assert_eq!(markers.len(), 1);
        let m = &markers[0];
        assert_eq!((m.position_ms, m.bpm, m.beat_number), (54.0, 133.0, 3));
    }

    #[test]
    fn steady_tempo_is_refitted_only_when_it_drifts() {
        // Stored as 128.00, but the beats are really 128.02 BPM apart:
        // after 400 beats the stored tempo would be 23 ms off.
        let real = 60_000.0 / 128.02;
        let beats: Vec<(f64, f64, u16)> = (0..400)
            .map(|k| ((20.0 + k as f64 * real).round(), 128.0, (k % 4 + 1) as u16))
            .collect();
        let m = &beats_to_markers(beats.into_iter())[0];
        assert!((m.bpm - 128.02).abs() < 0.001, "{}", m.bpm);
    }

    #[test]
    fn variable_beats_follow_the_real_beats() {
        let beats = [
            (100.0, 128.0, 1),
            (568.75, 128.0, 2),
            (1037.5, 128.0, 3),
            (1500.0, 130.0, 4),
            (1961.5, 130.0, 1),
        ];
        let markers = beats_to_markers(beats.into_iter());
        let got: Vec<(f64, u8)> = markers
            .iter()
            .map(|m| (m.position_ms, m.beat_number))
            .collect();
        // 100 → 1037.5 evenly (128 BPM); 1037.5 → 1961.5 evenly (462 ms);
        // the last beat keeps Rekordbox's tempo.
        assert_eq!(got, [(100.0, 1), (1037.5, 3), (1961.5, 1)]);
        assert_eq!(markers[0].bpm, 128.0);
        assert!((markers[1].bpm - 60_000.0 / 462.0).abs() < 1e-9);
        assert_eq!(markers[2].bpm, 130.0);
    }
}
