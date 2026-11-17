//! Taking changes made in Rekordbox or Engine DJ back into OpenCrate's own
//! playlists (OpenCrate is the main library, the others follow it, and what
//! is changed over there follows back).
//!
//! Each library's playlists are remembered as they were when OpenCrate and
//! the library were last in step (the baseline). What differs from that now
//! was changed in the library, and becomes an edit of OpenCrate's playlists:
//!
//! - a playlist or folder that is new there is created here, with its songs;
//! - songs added to a playlist there are added here;
//! - with `mirror`, what was deleted there is deleted here (a playlist or
//!   folder, with its insides) and songs removed from a playlist there leave
//!   it here. Without `mirror` deletions stay where they happened.
//!
//! The order of songs follows the library's.

use std::collections::HashSet;

use super::identity::path_key;
use super::playlists::{SEP, Snapshot};
use crate::convert::PathEdit;

/// The edits for OpenCrate's playlists that follow from `current` (the
/// library now) differing from `baseline` (the library when last in step).
pub fn plan(baseline: &Snapshot, current: &Snapshot, mirror: bool) -> Vec<PathEdit> {
    let mut edits = Vec::new();

    if mirror {
        // The outermost deleted path of each branch; its insides go with it.
        let mut gone: Vec<&String> = baseline
            .keys()
            .filter(|p| !current.contains_key(*p))
            .collect();
        gone.sort();
        let mut outer: Vec<&String> = Vec::new();
        for p in gone {
            if !outer.iter().any(|o| p.starts_with(&format!("{o}{SEP}"))) {
                outer.push(p);
            }
        }
        for p in outer {
            edits.push(PathEdit::Delete { path: p.clone() });
        }
    }

    // New ones, parents before children (shorter paths sort first).
    let mut fresh: Vec<&String> = current
        .keys()
        .filter(|p| !baseline.contains_key(*p))
        .collect();
    fresh.sort();
    for p in fresh {
        let entry = &current[p];
        edits.push(PathEdit::Create {
            path: p.clone(),
            folder: entry.folder,
            after: None,
        });
        if !entry.folder && !entry.tracks.is_empty() {
            edits.push(PathEdit::AddTracks {
                path: p.clone(),
                locations: entry.tracks.clone(),
            });
        }
    }

    // Songs added to or removed from playlists that were there before.
    for (p, now) in current {
        let Some(before) = baseline.get(p) else {
            continue;
        };
        if now.folder || before.folder {
            continue;
        }
        let was: HashSet<String> = before.tracks.iter().map(|l| path_key(l)).collect();
        let is: HashSet<String> = now.tracks.iter().map(|l| path_key(l)).collect();
        let added: Vec<String> = now
            .tracks
            .iter()
            .filter(|l| !was.contains(&path_key(l)))
            .cloned()
            .collect();
        if !added.is_empty() {
            edits.push(PathEdit::AddTracks {
                path: p.clone(),
                locations: added,
            });
        }
        // The order of the songs both have: follow the library's.
        let common_was: Vec<String> = before
            .tracks
            .iter()
            .map(|l| path_key(l))
            .filter(|k| is.contains(k))
            .collect();
        let common_now: Vec<String> = now
            .tracks
            .iter()
            .map(|l| path_key(l))
            .filter(|k| was.contains(k))
            .collect();
        let reordered = common_was != common_now;
        if mirror {
            let removed: Vec<String> = before
                .tracks
                .iter()
                .filter(|l| !is.contains(&path_key(l)))
                .cloned()
                .collect();
            if !removed.is_empty() {
                edits.push(PathEdit::RemoveTracks {
                    path: p.clone(),
                    locations: removed,
                });
            }
        }
        if reordered {
            edits.push(PathEdit::MoveTracks {
                path: p.clone(),
                locations: now.tracks.clone(),
                before: None,
            });
        }
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::playlists::Entry;

    fn snap(items: &[(&str, bool, &[&str])]) -> Snapshot {
        items
            .iter()
            .map(|(p, folder, tracks)| {
                (
                    p.to_string(),
                    Entry {
                        folder: *folder,
                        tracks: tracks.iter().map(|t| t.to_string()).collect(),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn a_playlist_deleted_over_there_is_deleted_here_only_when_mirroring() {
        let base = snap(&[
            ("A", true, &[]),
            ("A / B", false, &["/m/1.mp3"]),
            ("C", false, &[]),
        ]);
        let now = snap(&[("C", false, &[])]);
        let got = plan(&base, &now, true);
        assert_eq!(got, vec![PathEdit::Delete { path: "A".into() }]);
        assert!(plan(&base, &now, false).is_empty());
    }

    #[test]
    fn new_playlists_come_with_their_songs_and_songs_follow() {
        let base = snap(&[("Old", false, &["/m/1.mp3", "/m/2.mp3"])]);
        let now = snap(&[
            ("Old", false, &["/m/2.mp3", "/m/3.mp3"]),
            ("New", false, &["/m/4.mp3"]),
        ]);
        let got = plan(&base, &now, true);
        assert_eq!(
            got,
            vec![
                PathEdit::Create {
                    path: "New".into(),
                    folder: false,
                    after: None
                },
                PathEdit::AddTracks {
                    path: "New".into(),
                    locations: vec!["/m/4.mp3".into()]
                },
                PathEdit::AddTracks {
                    path: "Old".into(),
                    locations: vec!["/m/3.mp3".into()]
                },
                PathEdit::RemoveTracks {
                    path: "Old".into(),
                    locations: vec!["/m/1.mp3".into()]
                },
            ]
        );
        // Not mirroring: the removal stays over there.
        assert_eq!(plan(&base, &now, false).len(), 3);
    }

    #[test]
    fn a_new_order_over_there_is_followed() {
        let base = snap(&[("A", false, &["/m/1.mp3", "/m/2.mp3", "/m/3.mp3"])]);
        let now = snap(&[("A", false, &["/m/3.mp3", "/m/1.mp3", "/m/2.mp3"])]);
        let got = plan(&base, &now, false);
        assert_eq!(
            got,
            vec![PathEdit::MoveTracks {
                path: "A".into(),
                locations: vec!["/m/3.mp3".into(), "/m/1.mp3".into(), "/m/2.mp3".into()],
                before: None
            }]
        );
    }

    #[test]
    fn nothing_changed_nothing_to_do() {
        let base = snap(&[("A", false, &["/m/1.mp3"])]);
        assert!(plan(&base, &base, true).is_empty());
    }
}
