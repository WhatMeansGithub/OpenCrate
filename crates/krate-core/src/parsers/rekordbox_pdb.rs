//! Reader for the older Rekordbox stick format, the Device Library
//! (`PIONEER/rekordbox/export.pdb`) → model. Read-only: the file is read
//! into memory and never opened for writing.
//!
//! Older players (CDJ-2000NXS2, XDJ-XZ, CDJ-3000 before firmware 3.30)
//! read only this format; Rekordbox 7.2.11+ writes it next to OneLibrary
//! (`rekordbox_usb`) on every export. The `rekordbox-pdb` crate does the
//! parsing; it's young, so it stays behind this module (swappable) and
//! a crash inside it on a damaged file becomes an error.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rekordbox_pdb::{Database, PlaylistTreeNode};

use crate::model::{ParsedLibrary, PlaylistNode, Track};
use crate::{Error, Result};

/// Where a stick keeps its Device Library database.
pub fn database_path(stick_root: &Path) -> PathBuf {
    stick_root.join("PIONEER/rekordbox/export.pdb")
}

/// Read the Device Library on the stick mounted at `stick_root`. Track
/// locations are absolute paths on the stick; tracks are in export (id)
/// order, like `rekordbox_usb::parse`.
pub fn parse(stick_root: &Path) -> Result<ParsedLibrary> {
    let path = database_path(stick_root);
    if !path.is_file() {
        return Err(Error::NotFound(path));
    }
    let bytes = std::fs::read(&path)?;
    // The parser indexes the file's bytes directly; a damaged file could
    // panic instead of returning an error.
    let db = std::panic::catch_unwind(move || Database::from_bytes(bytes))
        .map_err(|_| Error::Pdb("the file is damaged or in an unknown layout".into()))?
        .map_err(|e| Error::Pdb(e.to_string()))?;
    Ok(read_library(&db, stick_root))
}

/// The numbers the stick's Device Library gives its tracks and playlists,
/// so a new export can keep them (`convert::stick`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct StickNumbers {
    /// Track number by stick path (`/Contents/...`, lower case).
    pub tracks: HashMap<String, u32>,
    /// Playlist / folder id by path (`Folder/Name`, names trimmed).
    pub playlists: HashMap<String, u32>,
}

/// Read [`StickNumbers`] from the stick at `stick_root`; empty when it has
/// no readable `export.pdb`.
pub fn stick_numbers(stick_root: &Path) -> StickNumbers {
    let Ok(bytes) = std::fs::read(database_path(stick_root)) else {
        return StickNumbers::default();
    };
    let Ok(Ok(db)) = std::panic::catch_unwind(move || Database::from_bytes(bytes)) else {
        return StickNumbers::default();
    };
    let tracks = db
        .tracks
        .iter()
        .map(|t| (t.file_path().to_lowercase(), t.id))
        .collect();
    let by_id: HashMap<u32, &PlaylistTreeNode> =
        db.playlist_tree.iter().map(|n| (n.id, n)).collect();
    let mut playlists = HashMap::new();
    for n in &db.playlist_tree {
        let mut parts = vec![n.name.trim().to_string()];
        let mut parent = n.parent_id;
        // A damaged tree could loop back on itself.
        while parent != 0 && parts.len() <= 64 {
            let Some(p) = by_id.get(&parent) else { break };
            parts.push(p.name.trim().to_string());
            parent = p.parent_id;
        }
        parts.reverse();
        playlists.insert(parts.join("/"), n.id);
    }
    StickNumbers { tracks, playlists }
}

fn read_library(db: &Database, stick_root: &Path) -> ParsedLibrary {
    let names = |rows: Vec<(u32, &String)>| -> HashMap<u32, String> {
        rows.into_iter().map(|(id, n)| (id, n.clone())).collect()
    };
    let artists = names(db.artists.iter().map(|a| (a.id, &a.name)).collect());
    let albums = names(db.albums.iter().map(|a| (a.id, &a.name)).collect());
    let genres = names(db.genres.iter().map(|g| (g.id, &g.name)).collect());
    let labels = names(db.labels.iter().map(|l| (l.id, &l.name)).collect());
    let name = |map: &HashMap<u32, String>, id: u32| map.get(&id).cloned().unwrap_or_default();

    let mut rows: Vec<_> = db.tracks.iter().collect();
    rows.sort_by_key(|t| t.id);
    let mut tracks = Vec::with_capacity(rows.len());
    let mut index_by_id = HashMap::with_capacity(rows.len());
    for t in rows {
        let (waveform, waveform_bands) =
            super::rekordbox_usb::stick_previews(stick_root, Some(t.analyze_path()));
        let track = Track {
            waveform,
            waveform_bands,
            title: t.title().to_string(),
            artist: name(&artists, t.artist_id),
            album: name(&albums, t.album_id),
            genre: name(&genres, t.genre_id),
            label: name(&labels, t.label_id),
            remixer: name(&artists, t.remixer_id),
            comment: t.comment().to_string(),
            location: stick_root
                .join(t.file_path().trim_start_matches('/'))
                .to_string_lossy()
                .into_owned(),
            // Whole seconds, like OneLibrary.
            duration_ms: (t.duration > 0).then(|| f64::from(t.duration) * 1000.0),
            bpm: (t.tempo > 0).then(|| f64::from(t.tempo) / 100.0),
            bitrate_kbps: (t.bitrate > 0).then_some(t.bitrate),
            sample_rate_hz: (t.sample_rate > 0).then_some(t.sample_rate),
            file_size_bytes: (t.file_size > 0).then_some(u64::from(t.file_size)),
            ..Track::default()
        };
        index_by_id.insert(t.id, tracks.len());
        tracks.push((t.id.to_string(), track));
    }

    // Playlist contents in entry order.
    let mut entries: HashMap<u32, Vec<(u32, usize)>> = HashMap::new();
    for e in &db.playlist_entries {
        if let Some(&i) = index_by_id.get(&e.track_id) {
            entries
                .entry(e.playlist_id)
                .or_default()
                .push((e.entry_index, i));
        }
    }
    for list in entries.values_mut() {
        list.sort_by_key(|(n, _)| *n);
    }

    // The tree: children grouped by parent (0 is the root), in sort order.
    let mut children: HashMap<u32, Vec<&PlaylistTreeNode>> = HashMap::new();
    for node in &db.playlist_tree {
        children.entry(node.parent_id).or_default().push(node);
    }
    for list in children.values_mut() {
        list.sort_by_key(|n| n.sort_order);
    }
    fn build(
        parent: u32,
        children: &HashMap<u32, Vec<&PlaylistTreeNode>>,
        entries: &HashMap<u32, Vec<(u32, usize)>>,
        depth: usize,
    ) -> Vec<PlaylistNode> {
        // A damaged tree could loop back on itself.
        if depth > 64 {
            return Vec::new();
        }
        children
            .get(&parent)
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .map(|n| {
                if n.is_folder {
                    PlaylistNode::Folder {
                        name: n.name.clone(),
                        children: build(n.id, children, entries, depth + 1),
                    }
                } else {
                    PlaylistNode::Playlist {
                        name: n.name.clone(),
                        tracks: entries
                            .get(&n.id)
                            .map(|l| l.iter().map(|(_, i)| *i).collect())
                            .unwrap_or_default(),
                    }
                }
            })
            .collect()
    }
    let playlists = build(0, &children, &entries, 0);
    ParsedLibrary { tracks, playlists }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(parse(dir.path()), Err(Error::NotFound(_))));
    }

    #[test]
    fn damaged_file_is_an_error_not_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let db = database_path(dir.path());
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        std::fs::write(&db, b"not a pdb file").unwrap();
        assert!(parse(dir.path()).is_err());
    }
}
