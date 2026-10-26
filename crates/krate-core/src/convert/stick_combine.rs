//! A stick's libraries as one: the songs of its OneLibrary, Device Library
//! and Engine DJ library joined into a single list (the same audio once,
//! found by content - `songs`) and their playlists merged by name.
//!
//! The import plans and shows this one library, so a song that all three
//! libraries hold is added once, and copies of one song inside a single
//! library (repeated exports can leave several) are reported, not imported
//! as several songs.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::model::{ParsedLibrary, PlaylistNode, Track};
use crate::songs::SongIndex;

/// Which libraries hold a playlist (or folder).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaylistBadge {
    pub path: Vec<String>,
    /// Format ids of the libraries that have it, in the order given.
    pub formats: Vec<String>,
}

/// One song a library holds several times.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DuplicateSong {
    pub name: String,
    /// The most copies any one library holds.
    pub copies: usize,
    /// The libraries that hold it more than once.
    pub formats: Vec<String>,
    /// Bytes the extra copies take on the stick (counted in the library with
    /// the most copies).
    pub extra_bytes: u64,
}

/// A stick's libraries joined.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Combined {
    pub library: ParsedLibrary,
    pub badges: Vec<PlaylistBadge>,
    pub duplicates: Vec<DuplicateSong>,
}

fn name_of(t: &Track) -> String {
    if t.artist.is_empty() {
        t.title.clone()
    } else {
        format!("{} - {}", t.artist, t.title)
    }
}

/// Join `libs` (format id, library) into one. A song is the first library's
/// track that has it; playlists of the same path are one, holding the
/// songs of all of them (first library's order first).
pub fn combine(libs: &[(String, ParsedLibrary)]) -> Combined {
    // All tracks in one list, to find songs across libraries.
    let mut flat: Vec<(usize, &Track)> = Vec::new();
    let mut offset = Vec::new();
    for (l, (_, lib)) in libs.iter().enumerate() {
        offset.push(flat.len());
        flat.extend(lib.tracks.iter().map(|(_, t)| (l, t)));
    }
    let index = SongIndex::new(flat.iter().map(|(_, t)| *t));
    let song_of = index.song_ids();

    // One combined track per song, in order of first appearance.
    let mut combined_of: BTreeMap<usize, usize> = BTreeMap::new();
    let mut tracks: Vec<(String, Track)> = Vec::new();
    for (i, &root) in song_of.iter().enumerate() {
        combined_of.entry(root).or_insert_with(|| {
            let (_, t) = flat[i];
            tracks.push((t.location.clone(), t.clone()));
            tracks.len() - 1
        });
    }
    let map = |lib: usize, track: usize| combined_of[&song_of[offset[lib] + track]];

    // Copies of one song inside one library.
    let mut seen: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (i, &root) in song_of.iter().enumerate() {
        seen.entry((root, flat[i].0)).or_default().push(i);
    }
    let mut by_song: BTreeMap<usize, DuplicateSong> = BTreeMap::new();
    for ((root, l), members) in seen {
        if members.len() < 2 {
            continue;
        }
        let extra_bytes = members[1..]
            .iter()
            .filter_map(|&m| flat[m].1.file_size_bytes)
            .sum();
        let d = by_song.entry(root).or_insert_with(|| DuplicateSong {
            name: name_of(flat[members[0]].1),
            copies: 0,
            formats: Vec::new(),
            extra_bytes: 0,
        });
        d.formats.push(libs[l].0.clone());
        if members.len() > d.copies {
            d.copies = members.len();
            d.extra_bytes = extra_bytes;
        }
    }
    let mut duplicates: Vec<DuplicateSong> = by_song.into_values().collect();
    duplicates.sort_by(|a, b| a.name.cmp(&b.name));

    // Playlists merged by name.
    fn merge(
        into: &mut Vec<PlaylistNode>,
        from: &[PlaylistNode],
        map: &dyn Fn(usize) -> usize,
        path: &mut Vec<String>,
        format: &str,
        badges: &mut BTreeMap<Vec<String>, Vec<String>>,
    ) {
        for node in from {
            match node {
                PlaylistNode::Folder { name, children } => {
                    path.push(name.clone());
                    let slot = into
                        .iter()
                        .position(
                            |n| matches!(n, PlaylistNode::Folder { name: n, .. } if n == name),
                        )
                        .unwrap_or_else(|| {
                            into.push(PlaylistNode::Folder {
                                name: name.clone(),
                                children: Vec::new(),
                            });
                            into.len() - 1
                        });
                    if let PlaylistNode::Folder { children: mine, .. } = &mut into[slot] {
                        merge(mine, children, map, path, format, badges);
                    }
                    badges.entry(path.clone()).or_default().push(format.into());
                    path.pop();
                }
                PlaylistNode::Playlist { name, tracks } => {
                    path.push(name.clone());
                    let slot = into
                        .iter()
                        .position(
                            |n| matches!(n, PlaylistNode::Playlist { name: n, .. } if n == name),
                        )
                        .unwrap_or_else(|| {
                            into.push(PlaylistNode::Playlist {
                                name: name.clone(),
                                tracks: Vec::new(),
                            });
                            into.len() - 1
                        });
                    if let PlaylistNode::Playlist { tracks: mine, .. } = &mut into[slot] {
                        for &t in tracks {
                            let c = map(t);
                            if !mine.contains(&c) {
                                mine.push(c);
                            }
                        }
                    }
                    badges.entry(path.clone()).or_default().push(format.into());
                    path.pop();
                }
            }
        }
    }
    let mut playlists = Vec::new();
    let mut badge_map: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
    for (l, (format, lib)) in libs.iter().enumerate() {
        merge(
            &mut playlists,
            &lib.playlists,
            &|t| map(l, t),
            &mut Vec::new(),
            format,
            &mut badge_map,
        );
    }
    Combined {
        library: ParsedLibrary { tracks, playlists },
        badges: badge_map
            .into_iter()
            .map(|(path, mut formats)| {
                formats.dedup();
                PlaylistBadge { path, formats }
            })
            .collect(),
        duplicates,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(artist: &str, title: &str, size: u64, loc: &str) -> (String, Track) {
        (
            loc.into(),
            Track {
                artist: artist.into(),
                title: title.into(),
                location: loc.into(),
                file_size_bytes: Some(size),
                duration_ms: Some(200_000.0),
                ..Default::default()
            },
        )
    }

    fn playlist(name: &str, tracks: &[usize]) -> PlaylistNode {
        PlaylistNode::Playlist {
            name: name.into(),
            tracks: tracks.to_vec(),
        }
    }

    #[test]
    fn the_same_songs_in_two_libraries_are_one_and_playlists_merge() {
        let one = ParsedLibrary {
            tracks: vec![
                track("A", "Angophora", 9000, "/Contents/a/ANGO.mp3"),
                track("B", "Beta", 5000, "/Contents/b/BETA.mp3"),
            ],
            playlists: vec![
                playlist("House", &[0, 1]),
                PlaylistNode::Folder {
                    name: "Gigs".into(),
                    children: vec![playlist("Friday", &[1])],
                },
            ],
        };
        // The device library: same files, one more playlist, one more song.
        let two = ParsedLibrary {
            tracks: vec![
                track("B", "Beta", 5000, "/Contents/b/BETA.mp3"),
                track("A", "Angophora", 9000, "/Contents/a/ANGO.mp3"),
                track("C", "Gamma", 7000, "/Contents/c/GAMMA.mp3"),
            ],
            playlists: vec![
                playlist("House", &[1, 2]),
                playlist("Extra", &[0]),
                PlaylistNode::Folder {
                    name: "Gigs".into(),
                    children: vec![playlist("Friday", &[0])],
                },
            ],
        };
        let c = combine(&[("rekordbox".into(), one), ("rekordbox_legacy".into(), two)]);
        assert_eq!(c.library.tracks.len(), 3);
        let titles: Vec<_> = c
            .library
            .tracks
            .iter()
            .map(|(_, t)| t.title.as_str())
            .collect();
        assert_eq!(titles, ["Angophora", "Beta", "Gamma"]);
        assert!(c.duplicates.is_empty());
        // House: Angophora, Beta from the first, Gamma added; no repeats.
        let house = c
            .library
            .playlists
            .iter()
            .find_map(|n| match n {
                PlaylistNode::Playlist { name, tracks } if name == "House" => Some(tracks.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(house, vec![0, 1, 2]);
        let badge = |p: &[&str]| {
            c.badges
                .iter()
                .find(|b| b.path == p)
                .map(|b| b.formats.clone())
                .unwrap()
        };
        assert_eq!(badge(&["House"]), ["rekordbox", "rekordbox_legacy"]);
        assert_eq!(badge(&["Extra"]), ["rekordbox_legacy"]);
        assert_eq!(
            badge(&["Gigs", "Friday"]),
            ["rekordbox", "rekordbox_legacy"]
        );
    }

    #[test]
    fn repeated_copies_in_one_library_are_one_song_and_a_warning() {
        let lib = ParsedLibrary {
            tracks: vec![
                track("A", "Angophora", 9000, "/Contents/a/ANGO.mp3"),
                track("A", "Angophora", 9000, "/Contents/a2/ANGO.mp3"),
                track("A", "Angophora", 9000, "/Contents/a3/ANGO.mp3"),
                track("B", "Beta", 5000, "/Contents/b/BETA.mp3"),
            ],
            playlists: vec![playlist("House", &[0, 1, 2, 3])],
        };
        let c = combine(&[("engine".into(), lib)]);
        assert_eq!(c.library.tracks.len(), 2);
        assert_eq!(c.duplicates.len(), 1);
        assert_eq!(c.duplicates[0].copies, 3);
        assert_eq!(c.duplicates[0].formats, ["engine"]);
        assert_eq!(c.duplicates[0].extra_bytes, 18000);
        match &c.library.playlists[0] {
            PlaylistNode::Playlist { tracks, .. } => assert_eq!(tracks, &vec![0, 1]),
            _ => panic!("a playlist"),
        }
    }

    #[test]
    fn only_the_songs_of_chosen_playlists_and_their_folders() {
        use crate::convert::stick::tracks_in_playlists;
        let lib = ParsedLibrary {
            tracks: vec![
                track("A", "One", 1000, "/c/1.mp3"),
                track("B", "Two", 2_000_000, "/c/2.mp3"),
                track("C", "Three", 3_000_000, "/c/3.mp3"),
            ],
            playlists: vec![
                playlist("Solo", &[0]),
                PlaylistNode::Folder {
                    name: "Gigs".into(),
                    children: vec![playlist("Fri", &[1, 0]), playlist("Sat", &[2])],
                },
            ],
        };
        let titles = |paths: &[&str]| -> Vec<String> {
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            tracks_in_playlists(&lib, &paths)
                .into_iter()
                .map(|t| t.title)
                .collect()
        };
        assert_eq!(titles(&["Solo"]), ["One"]);
        // A folder covers what is inside it; a song in two lists counts once.
        assert_eq!(titles(&["Gigs", "Solo"]), ["One", "Two", "Three"]);
        assert!(titles(&["Nope"]).is_empty());
    }
}
