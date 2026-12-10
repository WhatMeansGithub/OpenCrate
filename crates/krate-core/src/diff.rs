//! What changed between two versions of a library - used by the backup
//! manager to show what restoring a backup would revert.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::Result;
use crate::backup::{BackupInfo, Target};
use crate::model::{ParsedLibrary, PlaylistNode, Track};
use crate::parsers::{engine_dj, rekordbox_db, traktor_nml};

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct LibraryDiff {
    pub tracks_added: Vec<String>,
    pub tracks_removed: Vec<String>,
    pub tracks_modified: Vec<ModifiedTrack>,
    pub playlists_added: Vec<String>,
    pub playlists_removed: Vec<String>,
    pub playlists_changed: Vec<PlaylistDiff>,
}

impl LibraryDiff {
    pub fn is_empty(&self) -> bool {
        self.tracks_added.is_empty()
            && self.tracks_removed.is_empty()
            && self.tracks_modified.is_empty()
            && self.playlists_added.is_empty()
            && self.playlists_removed.is_empty()
            && self.playlists_changed.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModifiedTrack {
    pub title: String,
    /// What changed, e.g. "cues", "beatgrid", "tags".
    pub changes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaylistDiff {
    pub path: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// Changes from `old` to `new`. Tracks are matched by file location.
pub fn diff(old: &ParsedLibrary, new: &ParsedLibrary) -> LibraryDiff {
    let key = |t: &Track| t.location.replace('\\', "/").to_lowercase();
    let old_tracks: HashMap<String, &Track> = old.tracks.iter().map(|(_, t)| (key(t), t)).collect();
    let new_tracks: HashMap<String, &Track> = new.tracks.iter().map(|(_, t)| (key(t), t)).collect();

    let mut out = LibraryDiff::default();
    for (k, t) in &new_tracks {
        match old_tracks.get(k) {
            None => out.tracks_added.push(title(t)),
            Some(before) => {
                let changes = track_changes(before, t);
                if !changes.is_empty() {
                    out.tracks_modified.push(ModifiedTrack {
                        title: title(t),
                        changes,
                    });
                }
            }
        }
    }
    for (k, t) in &old_tracks {
        if !new_tracks.contains_key(k) {
            out.tracks_removed.push(title(t));
        }
    }

    // Playlists by path, contents as sets of track keys.
    let old_lists = flatten(old, &key);
    let new_lists = flatten(new, &key);
    let titles: HashMap<&String, String> = old_tracks
        .iter()
        .chain(new_tracks.iter())
        .map(|(k, t)| (k, title(t)))
        .collect();
    let name = |k: &String| titles.get(k).cloned().unwrap_or_else(|| k.clone());
    for (path, tracks) in &new_lists {
        match old_lists.get(path) {
            None => out.playlists_added.push(path.clone()),
            Some(before) => {
                let mut added: Vec<String> = tracks.difference(before).map(&name).collect();
                let mut removed: Vec<String> = before.difference(tracks).map(&name).collect();
                if !added.is_empty() || !removed.is_empty() {
                    added.sort();
                    removed.sort();
                    out.playlists_changed.push(PlaylistDiff {
                        path: path.clone(),
                        added,
                        removed,
                    });
                }
            }
        }
    }
    for path in old_lists.keys() {
        if !new_lists.contains_key(path) {
            out.playlists_removed.push(path.clone());
        }
    }

    out.tracks_added.sort();
    out.tracks_removed.sort();
    out.tracks_modified.sort_by(|a, b| a.title.cmp(&b.title));
    out.playlists_added.sort();
    out.playlists_removed.sort();
    out.playlists_changed.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// What restoring `backup` would revert: the changes from the backup to the
/// library as it is now. Both are only read.
pub fn since_backup(backup: &BackupInfo) -> Result<LibraryDiff> {
    let (old, new) = match &backup.manifest.target {
        Target::EngineDj { library_dir } => (
            // Resolve the copy's paths as if it were still in the library
            // folder, so tracks match up.
            engine_dj::parse_database(&engine_dj::database_path(&backup.dir), library_dir)?,
            engine_dj::parse(library_dir)?,
        ),
        Target::RekordboxDb { db_path } => {
            let live = rekordbox_db::Location::from_db_path(db_path);
            let file_name = db_path.file_name().unwrap_or_default();
            let copy = rekordbox_db::Location {
                db_path: backup.dir.join(file_name),
                analysis_root: live.analysis_root.clone(),
            };
            (rekordbox_db::parse(&copy)?, rekordbox_db::parse(&live)?)
        }
        Target::TraktorNml { nml_path } => (
            traktor_nml::parse_file(&backup.dir.join(nml_path.file_name().unwrap_or_default()))?,
            traktor_nml::parse_file(nml_path)?,
        ),
    };
    Ok(diff(&old, &new))
}

fn title(t: &Track) -> String {
    match (t.artist.is_empty(), t.title.is_empty()) {
        (false, false) => format!("{} - {}", t.artist, t.title),
        (true, false) => t.title.clone(),
        _ => Path::new(&t.location)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

fn track_changes(a: &Track, b: &Track) -> Vec<String> {
    let mut changes = Vec::new();
    // Compare at millisecond precision: re-encoding shouldn't count as a change.
    let ms = |x: f64| x.round() as i64;
    let cues = |t: &Track| {
        let mut v: Vec<(Option<u8>, i64, String)> = t
            .cues
            .iter()
            .map(|c| (c.slot, ms(c.position_ms), c.name.clone()))
            .collect();
        v.sort();
        v
    };
    let loops = |t: &Track| {
        let mut v: Vec<(Option<u8>, i64, i64)> = t
            .loops
            .iter()
            .map(|l| (l.slot, ms(l.start_ms), ms(l.end_ms)))
            .collect();
        v.sort();
        v
    };
    let grid = |t: &Track| {
        t.beatgrid
            .first()
            .map(|m| (ms(m.position_ms), (m.bpm * 100.0).round() as i64))
    };
    let tags = |t: &Track| {
        (
            t.title.clone(),
            t.artist.clone(),
            t.album.clone(),
            t.genre.clone(),
            t.musical_key.clone(),
            t.rating,
            t.bpm.map(|b| (b * 100.0).round() as i64),
        )
    };
    if cues(a) != cues(b) {
        changes.push("cues".to_string());
    }
    if loops(a) != loops(b) {
        changes.push("loops".to_string());
    }
    if grid(a) != grid(b) {
        changes.push("beatgrid".to_string());
    }
    if tags(a) != tags(b) {
        changes.push("tags".to_string());
    }
    changes
}

/// Every playlist as "Folder / Playlist" → set of track keys.
fn flatten(
    lib: &ParsedLibrary,
    key: &impl Fn(&Track) -> String,
) -> HashMap<String, HashSet<String>> {
    fn walk(
        nodes: &[PlaylistNode],
        prefix: &str,
        lib: &ParsedLibrary,
        key: &impl Fn(&Track) -> String,
        out: &mut HashMap<String, HashSet<String>>,
    ) {
        for n in nodes {
            match n {
                PlaylistNode::Folder { name, children } => {
                    walk(children, &format!("{prefix}{name} / "), lib, key, out)
                }
                PlaylistNode::Playlist { name, tracks } => {
                    let set = tracks
                        .iter()
                        .filter_map(|&i| lib.tracks.get(i))
                        .map(|(_, t)| key(t))
                        .collect();
                    out.insert(format!("{prefix}{name}"), set);
                }
            }
        }
    }
    let mut out = HashMap::new();
    walk(&lib.playlists, "", lib, key, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Cue;

    fn track(loc: &str, title: &str) -> (String, Track) {
        (
            loc.to_string(),
            Track {
                location: loc.into(),
                title: title.into(),
                ..Default::default()
            },
        )
    }

    #[test]
    fn finds_added_removed_modified_and_playlist_changes() {
        let old = ParsedLibrary {
            tracks: vec![track("/a.mp3", "A"), track("/b.mp3", "B")],
            playlists: vec![PlaylistNode::Playlist {
                name: "Set".into(),
                tracks: vec![0, 1],
            }],
        };
        let mut new = ParsedLibrary {
            tracks: vec![track("/a.mp3", "A"), track("/c.mp3", "C")],
            playlists: vec![
                PlaylistNode::Playlist {
                    name: "Set".into(),
                    tracks: vec![0, 1],
                },
                PlaylistNode::Folder {
                    name: "F".into(),
                    children: vec![PlaylistNode::Playlist {
                        name: "New".into(),
                        tracks: vec![],
                    }],
                },
            ],
        };
        new.tracks[0].1.cues.push(Cue {
            slot: Some(0),
            position_ms: 1000.0,
            name: String::new(),
            color: None,
        });

        let d = diff(&old, &new);
        assert_eq!(d.tracks_added, ["C"]);
        assert_eq!(d.tracks_removed, ["B"]);
        assert_eq!(
            d.tracks_modified,
            [ModifiedTrack {
                title: "A".into(),
                changes: vec!["cues".into()]
            }]
        );
        assert_eq!(d.playlists_added, ["F / New"]);
        assert_eq!(
            d.playlists_changed,
            [PlaylistDiff {
                path: "Set".into(),
                added: vec!["C".into()],
                removed: vec!["B".into()]
            }]
        );
        assert!(diff(&old, &old).is_empty());
    }
}
