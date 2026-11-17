//! Passing playlist edits made in OpenCrate on to another library on this
//! computer (Rekordbox, Engine DJ).
//!
//! The edits are by path ("Folder / Name") and the writers refuse an edit
//! for a playlist the library doesn't have. That library may differ from
//! OpenCrate's (a playlist made in OpenCrate before changes were passed on,
//! or one removed over there), so the edits are first fitted to the paths the
//! library really has: a missing playlist is created, and the edits that
//! can't apply are dropped instead of failing the rest.
//!
//! Deleting a playlist or folder is not passed on unless the user turned
//! on mirroring (a deliberate default: a slip in one place must not remove
//! a playlist elsewhere).

use std::collections::HashSet;

use super::{PathEdit, split_path};

/// What happened to the edits.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fitted {
    /// The edits the library can take, in order.
    pub edits: Vec<PathEdit>,
    /// Deletions that were not passed on.
    pub deletes_kept: usize,
    /// Edits that don't fit (the playlist isn't there to rename, move, ...).
    pub dropped: usize,
}

/// Fit `edits` to a library whose playlists and folders are at `existing`.
pub fn fit(edits: &[PathEdit], existing: &HashSet<String>) -> Fitted {
    fit_with(edits, existing, false)
}

/// Like [`fit`]; with `mirror` a deletion is passed on too (the library
/// should be an exact copy of OpenCrate's playlists): when the library has
/// the playlist or folder it goes, with everything inside it.
pub fn fit_with(edits: &[PathEdit], existing: &HashSet<String>, mirror: bool) -> Fitted {
    let mut have = existing.clone();
    let mut out = Fitted::default();
    for edit in edits {
        match edit {
            PathEdit::Delete { .. } if !mirror => out.deletes_kept += 1,
            PathEdit::Delete { path } => {
                if have.contains(path) {
                    let inside = format!("{path} / ");
                    have.retain(|p| p != path && !p.starts_with(&inside));
                    out.edits.push(edit.clone());
                }
            }
            PathEdit::Create {
                path,
                folder,
                after,
            } => {
                if have.contains(path) {
                    continue;
                }
                ensure_folders(split_path(path).0, &mut have, &mut out.edits);
                let after = after.clone().filter(|a| have.contains(a));
                out.edits.push(PathEdit::Create {
                    path: path.clone(),
                    folder: *folder,
                    after,
                });
                have.insert(path.clone());
            }
            PathEdit::Rename { path, name } => {
                let (parent, _) = split_path(path);
                let new = join(parent, name);
                if !have.contains(path) || have.contains(&new) {
                    out.dropped += 1;
                    continue;
                }
                out.edits.push(edit.clone());
                rename_in(&mut have, path, &new);
            }
            PathEdit::Move {
                path,
                parent,
                after,
            } => {
                let new = join(parent, split_path(path).1);
                if !have.contains(path) || have.contains(&new) {
                    out.dropped += 1;
                    continue;
                }
                ensure_folders(parent, &mut have, &mut out.edits);
                let after = after.clone().filter(|a| have.contains(a));
                out.edits.push(PathEdit::Move {
                    path: path.clone(),
                    parent: parent.clone(),
                    after,
                });
                rename_in(&mut have, path, &new);
            }
            PathEdit::AddTracks { path, .. } => {
                if !have.contains(path) {
                    ensure_folders(split_path(path).0, &mut have, &mut out.edits);
                    out.edits.push(PathEdit::Create {
                        path: path.clone(),
                        folder: false,
                        after: None,
                    });
                    have.insert(path.clone());
                }
                out.edits.push(edit.clone());
            }
            PathEdit::MoveTracks { path, .. } | PathEdit::RemoveTracks { path, .. } => {
                if have.contains(path) {
                    out.edits.push(edit.clone());
                } else {
                    out.dropped += 1;
                }
            }
        }
    }
    out
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent} / {name}")
    }
}

/// Create the folders along `path` that `have` lacks (outermost first).
fn ensure_folders(path: &str, have: &mut HashSet<String>, out: &mut Vec<PathEdit>) {
    if path.is_empty() {
        return;
    }
    let mut so_far = String::new();
    for name in path.split(" / ") {
        so_far = join(&so_far, name);
        if !have.contains(&so_far) {
            out.push(PathEdit::Create {
                path: so_far.clone(),
                folder: true,
                after: None,
            });
            have.insert(so_far.clone());
        }
    }
}

/// `from` (and everything inside it) is now at `to`.
fn rename_in(have: &mut HashSet<String>, from: &str, to: &str) {
    let inside = format!("{from} / ");
    let moved: Vec<String> = have
        .iter()
        .filter(|p| p.as_str() == from || p.starts_with(&inside))
        .cloned()
        .collect();
    for old in moved {
        have.remove(&old);
        have.insert(format!("{to}{}", &old[from.len()..]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(paths: &[&str]) -> HashSet<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    fn add(path: &str) -> PathEdit {
        PathEdit::AddTracks {
            path: path.into(),
            locations: vec!["/m/a.mp3".into()],
        }
    }

    #[test]
    fn a_playlist_the_library_lacks_is_created_first() {
        let got = fit(&[add("Sets / Warm up")], &set(&["Other"]));
        assert_eq!(got.edits.len(), 3);
        assert!(
            matches!(&got.edits[0], PathEdit::Create { path, folder: true, .. } if path == "Sets")
        );
        assert!(
            matches!(&got.edits[1], PathEdit::Create { path, folder: false, .. } if path == "Sets / Warm up")
        );
        assert!(matches!(&got.edits[2], PathEdit::AddTracks { .. }));
    }

    #[test]
    fn creating_what_is_there_is_skipped_and_deletes_are_kept_back() {
        let edits = [
            PathEdit::Create {
                path: "House".into(),
                folder: false,
                after: None,
            },
            PathEdit::Delete {
                path: "House".into(),
            },
        ];
        let got = fit(&edits, &set(&["House"]));
        assert!(got.edits.is_empty());
        assert_eq!(got.deletes_kept, 1);
    }

    #[test]
    fn mirroring_passes_deletes_on_with_what_is_inside() {
        let edits = [
            PathEdit::Delete {
                path: "Sets".into(),
            },
            PathEdit::Delete {
                path: "Gone".into(),
            },
            add("Sets / Warm up"),
        ];
        let got = fit_with(&edits, &set(&["Sets", "Sets / Warm up", "Other"]), true);
        assert_eq!(got.deletes_kept, 0);
        // "Gone" isn't there; the add re-creates "Sets" and the playlist.
        assert!(matches!(&got.edits[0], PathEdit::Delete { path } if path == "Sets"));
        assert_eq!(got.edits.len(), 4);
    }

    #[test]
    fn rename_and_move_follow_what_is_there() {
        let edits = [
            PathEdit::Rename {
                path: "Old".into(),
                name: "New".into(),
            },
            add("New"),
            PathEdit::Rename {
                path: "Gone".into(),
                name: "X".into(),
            },
            PathEdit::Move {
                path: "New".into(),
                parent: "Sets".into(),
                after: None,
            },
            add("Sets / New"),
        ];
        let got = fit(&edits, &set(&["Old"]));
        assert_eq!(got.dropped, 1);
        // Rename, add, create folder "Sets", move, add.
        assert_eq!(got.edits.len(), 5, "{:?}", got.edits);
        assert!(
            matches!(&got.edits[2], PathEdit::Create { path, folder: true, .. } if path == "Sets")
        );
    }
}
