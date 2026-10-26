//! Reader for a Rekordbox USB export (`PIONEER/rekordbox/exportLibrary.db`,
//! the "OneLibrary" / Device Library Plus database) → model. Read-only.
//!
//! Like `master.db`, `rbox` opens the database read-write, so we read a
//! snapshot copy in a temp folder and never touch the stick's file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rbox::enums::PlaylistType;
use rbox::one_library::{OneLibrary, Playlist};

use crate::model::{ParsedLibrary, PlaylistNode, Track};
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

/// The track's list preview from its analysis files on the stick
/// (`analysis_data_file_path` is the `.DAT`; the `.EXT` sits beside it).
pub(crate) fn stick_previews(stick_root: &Path, dat: Option<&str>) -> (Vec<u8>, Vec<u8>) {
    let Some(dat) = dat.filter(|d| !d.is_empty()) else {
        return Default::default();
    };
    let dat = stick_root.join(dat.trim_start_matches('/'));
    let Ok(mut dat_file) = rbox::anlz::Anlz::load(&dat) else {
        return Default::default();
    };
    let mut ext_file = rbox::anlz::Anlz::load(dat.with_extension("EXT")).ok();
    super::rekordbox_db::previews(&mut dat_file, ext_file.as_mut())
}

fn read_library(db: &OneLibrary, stick_root: &Path) -> Result<ParsedLibrary> {
    let mut contents = db.get_contents_with_relations()?;
    contents.sort_by_key(|v| v.content.id);

    let mut tracks = Vec::with_capacity(contents.len());
    let mut index_by_id = HashMap::with_capacity(contents.len());
    for view in &contents {
        let c = &view.content;
        let name = |n: Option<&String>| n.cloned().unwrap_or_default();
        let (waveform, waveform_bands) =
            stick_previews(stick_root, c.analysis_data_file_path.as_deref());
        let track = Track {
            waveform,
            waveform_bands,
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
