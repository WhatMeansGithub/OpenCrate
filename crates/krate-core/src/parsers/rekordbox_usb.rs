//! Reader for a Rekordbox USB export (`PIONEER/rekordbox/exportLibrary.db`,
//! the "OneLibrary" / Device Library Plus database) → model. Read-only.
//!
//! Like `master.db`, `rbox` opens the database read-write, so we read a
//! snapshot copy in a temp folder and never touch the stick's file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rbox::enums::PlaylistType;
use rbox::one_library::{OneLibrary, Playlist};

use crate::model::{BeatMarker, Cue, Loop, ParsedLibrary, PlaylistNode, Rgb, Track};
use crate::{Error, Result};

/// Where a stick keeps its Rekordbox export database.
pub fn database_path(stick_root: &Path) -> PathBuf {
    stick_root.join("PIONEER/rekordbox/exportLibrary.db")
}

/// Read the export on the stick mounted at `stick_root`. Track locations
/// are absolute paths on the stick. Tracks are in export (id) order, which
/// is the order players import them in.
pub fn parse(stick_root: &Path) -> Result<ParsedLibrary> {
    let db_path = database_path(stick_root);
    if !db_path.is_file() {
        return Err(Error::NotFound(db_path));
    }
    let snapshot_dir = tempfile::Builder::new()
        .prefix("krate-rekordbox-usb-")
        .tempdir()?;
    let snapshot = copy_snapshot(&db_path, snapshot_dir.path())?;
    let db = OneLibrary::new(&snapshot)?;
    let parsed = read_library(&db, stick_root);
    // Close the database before the snapshot folder is deleted.
    drop(db);
    drop(snapshot_dir);
    parsed
}

/// Copy the database and its write-ahead log into `dir`: Rekordbox 7 keeps
/// its newest changes in the log beside the database (a sync can leave
/// megabytes there), so without it a read sees a stale library (found
/// 2026-10-26: 821 tracks instead of 824). The `-shm` index is rebuilt.
fn copy_snapshot(db_path: &Path, dir: &Path) -> Result<PathBuf> {
    let snapshot = dir.join("exportLibrary.db");
    std::fs::copy(db_path, &snapshot)?;
    let wal = db_path.with_file_name("exportLibrary.db-wal");
    if wal.is_file() {
        std::fs::copy(&wal, dir.join("exportLibrary.db-wal"))?;
    }
    Ok(snapshot)
}

/// What a track's analysis files on the stick hold: the list previews, the
/// cues and loops, and the beatgrid.
#[derive(Default)]
pub(crate) struct StickAnalysis {
    pub waveform: Vec<u8>,
    pub waveform_bands: Vec<u8>,
    pub cues: Vec<Cue>,
    pub loops: Vec<Loop>,
    pub beatgrid: Vec<BeatMarker>,
}

impl StickAnalysis {
    /// Put it on a track.
    pub(crate) fn apply(self, track: &mut Track) {
        track.waveform = self.waveform;
        track.waveform_bands = self.waveform_bands;
        track.cues = self.cues;
        track.loops = self.loops;
        track.beatgrid = self.beatgrid;
    }
}

/// The track's previews, cues, loops and beatgrid from its analysis files on
/// the stick (`analysis_data_file_path` is the `.DAT`; the `.EXT` sits
/// beside it). Positions are on Rekordbox's timeline, as in `master.db`.
/// Missing or unreadable files give an empty analysis, not an error.
pub(crate) fn stick_analysis(stick_root: &Path, dat: Option<&str>) -> StickAnalysis {
    let Some(dat) = dat.filter(|d| !d.is_empty()) else {
        return Default::default();
    };
    let dat = stick_root.join(dat.trim_start_matches('/'));
    let Ok(mut dat_file) = rbox::anlz::Anlz::load(&dat) else {
        return Default::default();
    };
    let mut ext_file = rbox::anlz::Anlz::load(dat.with_extension("EXT")).ok();
    let (waveform, waveform_bands) =
        super::rekordbox_db::previews(&mut dat_file, ext_file.as_mut());
    let beatgrid = match dat_file.get_beat_grid() {
        Ok(Some(grid)) => super::rekordbox_db::beats_to_markers(
            grid.beats
                .iter()
                .map(|b| (b.time as f64, b.tempo as f64 / 100.0, b.beat_number)),
        ),
        _ => Vec::new(),
    };
    let (mut cues, mut loops) = (Vec::new(), Vec::new());
    if let Some(ext) = ext_file.as_mut() {
        // The extended lists (PCO2) carry names, colours and loops.
        let mut entries: Vec<(bool, rbox::anlz::ExtendedCue)> = Vec::new();
        if let Ok(Some(list)) = ext.get_extended_memory_cues() {
            entries.extend(list.cues.iter().map(|c| (false, c.clone())));
        }
        if let Ok(Some(list)) = ext.get_extended_hot_cues() {
            entries.extend(list.cues.iter().map(|c| (true, c.clone())));
        }
        for (hot, c) in entries {
            let slot = (hot && c.hot_cue > 0)
                .then(|| u8::try_from(c.hot_cue - 1).ok())
                .flatten();
            let name = c.comment.to_string();
            let color = match c.hot_cue_color_rgb {
                (0, 0, 0) => None,
                (r, g, b) => Some(Rgb { r, g, b }),
            };
            if c.cue_type == rbox::anlz::CueType::Loop {
                loops.push(Loop {
                    slot,
                    start_ms: f64::from(c.time),
                    end_ms: f64::from(c.loop_time),
                    name,
                    color,
                });
            } else {
                cues.push(Cue {
                    slot,
                    position_ms: f64::from(c.time),
                    name,
                    color,
                });
            }
        }
        cues.sort_by(|a, b| a.position_ms.total_cmp(&b.position_ms));
        loops.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    }
    StickAnalysis {
        waveform,
        waveform_bands,
        cues,
        loops,
        beatgrid,
    }
}

fn read_library(db: &OneLibrary, stick_root: &Path) -> Result<ParsedLibrary> {
    let mut contents = db.get_contents_with_relations()?;
    contents.sort_by_key(|v| v.content.id);

    let mut tracks = Vec::with_capacity(contents.len());
    let mut index_by_id = HashMap::with_capacity(contents.len());
    for view in &contents {
        let c = &view.content;
        let name = |n: Option<&String>| n.cloned().unwrap_or_default();
        let analysis = stick_analysis(stick_root, c.analysis_data_file_path.as_deref());
        let mut track = Track {
            title: c.title.clone().unwrap_or_default(),
            artist: name(view.artist.as_ref().map(|a| &a.name)),
            album: name(view.album.as_ref().map(|a| &a.name)),
            genre: name(view.genre.as_ref().map(|g| &g.name)),
            label: name(view.label.as_ref().map(|l| &l.name)),
            remixer: name(view.remixer.as_ref().map(|r| &r.name)),
            comment: c.dj_comment.clone().unwrap_or_default(),
            location: stick_root
                .join(c.path.trim_start_matches('/'))
                .to_string_lossy()
                .into_owned(),
            // Whole seconds, like master.db.
            duration_ms: c.length.filter(|l| *l > 0).map(|l| l as f64 * 1000.0),
            bpm: c.bpmx100.filter(|b| *b > 0).map(|b| b as f64 / 100.0),
            bitrate_kbps: c
                .bitrate
                .and_then(|b| u32::try_from(b).ok())
                .filter(|b| *b > 0),
            sample_rate_hz: c
                .sampling_rate
                .and_then(|s| u32::try_from(s).ok())
                .filter(|s| *s > 0),
            file_size_bytes: c
                .file_size
                .and_then(|s| u64::try_from(s).ok())
                .filter(|s| *s > 0),
            ..Track::default()
        };
        analysis.apply(&mut track);
        index_by_id.insert(c.id, tracks.len());
        tracks.push((c.id.to_string(), track));
    }

    // Build the playlist tree: children grouped by parent, in `seq` order.
    let lists = db.get_playlists()?;
    let ids: std::collections::HashSet<i32> = lists.iter().map(|p| p.id).collect();
    let mut children: HashMap<i32, Vec<&Playlist>> = HashMap::new();
    let mut top = Vec::new();
    for p in &lists {
        if ids.contains(&p.parent_id) {
            children.entry(p.parent_id).or_default().push(p);
        } else {
            top.push(p);
        }
    }
    for list in children.values_mut() {
        list.sort_by_key(|p| p.seq);
    }
    top.sort_by_key(|p| p.seq);

    // A nested fn can't capture local variables (unlike a closure), so the
    // lookups are passed in explicitly.
    fn build(
        db: &OneLibrary,
        nodes: &[&Playlist],
        children: &HashMap<i32, Vec<&Playlist>>,
        index_by_id: &HashMap<i32, usize>,
    ) -> Result<Vec<PlaylistNode>> {
        let mut out = Vec::new();
        for p in nodes {
            match p.attribute {
                PlaylistType::Folder => out.push(PlaylistNode::Folder {
                    name: p.name.clone(),
                    children: build(
                        db,
                        children.get(&p.id).map(Vec::as_slice).unwrap_or(&[]),
                        children,
                        index_by_id,
                    )?,
                }),
                PlaylistType::List => out.push(PlaylistNode::Playlist {
                    name: p.name.clone(),
                    tracks: db
                        .get_playlist_contents(p.id)?
                        .iter()
                        .filter_map(|c| index_by_id.get(&c.id).copied())
                        .collect(),
                }),
                // Smart lists are rules, not stored track lists.
                _ => {}
            }
        }
        Ok(out)
    }
    let playlists = build(db, &top, &children, &index_by_id)?;
    Ok(ParsedLibrary { tracks, playlists })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snapshot_includes_the_write_ahead_log() {
        let stick = tempfile::tempdir().unwrap();
        let db = stick.path().join("exportLibrary.db");
        std::fs::write(&db, b"main").unwrap();
        std::fs::write(stick.path().join("exportLibrary.db-wal"), b"newest").unwrap();
        let out = tempfile::tempdir().unwrap();
        let snap = copy_snapshot(&db, out.path()).unwrap();
        assert_eq!(std::fs::read(&snap).unwrap(), b"main");
        assert_eq!(
            std::fs::read(out.path().join("exportLibrary.db-wal")).unwrap(),
            b"newest"
        );
        // No log: just the database.
        std::fs::remove_file(stick.path().join("exportLibrary.db-wal")).unwrap();
        let out = tempfile::tempdir().unwrap();
        copy_snapshot(&db, out.path()).unwrap();
        assert!(!out.path().join("exportLibrary.db-wal").exists());
    }
}
