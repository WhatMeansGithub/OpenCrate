//! Playlists in two-way sync: what each library's playlists looked like
//! after the last sync (one snapshot per library), and which changes made
//! in the target (Engine DJ) go back into the source (Rekordbox):
//!
//! - a playlist created in the target (also inside new folders) is
//!   created in the source with the target's tracks, in its order;
//! - tracks added or reordered in the target are applied; tracks removed
//!   there stay in the source (removals pass on only with automatic sync)
//!   and come after the target's;
//! - a playlist renamed in the target (gone under its old name, the same
//!   tracks under a new one) is renamed in the source, and the forward
//!   sync doesn't bring the old name back;
//! - changed in both: the source's version stays;
//! - deleted in the target: not passed on.
//!
//! Tracks are named by file location; only tracks the source has can go
//! into its playlists.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::identity::path_key;
use crate::Result;
use crate::model::{ParsedLibrary, PlaylistNode};

/// One playlist or folder in a snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub folder: bool,
    /// Track locations, in order (empty for folders).
    pub tracks: Vec<String>,
}

/// A library's playlists by path ("Folder / Playlist").
pub type Snapshot = BTreeMap<String, Entry>;

/// The separator between folder and playlist names in a path.
pub const SEP: &str = " / ";

/// A library's playlist tree as a snapshot.
pub fn snapshot(lib: &ParsedLibrary) -> Snapshot {
    fn walk(nodes: &[PlaylistNode], prefix: &str, lib: &ParsedLibrary, out: &mut Snapshot) {
        for n in nodes {
            match n {
                PlaylistNode::Folder { name, children } => {
                    let path = format!("{prefix}{name}");
                    out.insert(
                        path.clone(),
                        Entry {
                            folder: true,
                            tracks: Vec::new(),
                        },
                    );
                    walk(children, &format!("{path}{SEP}"), lib, out);
                }
                PlaylistNode::Playlist { name, tracks } => {
                    let tracks = tracks
                        .iter()
                        .map(|&i| lib.tracks[i].1.location.clone())
                        .collect();
                    out.insert(
                        format!("{prefix}{name}"),
                        Entry {
                            folder: false,
                            tracks,
                        },
                    );
                }
            }
        }
    }
    let mut out = Snapshot::new();
    walk(&lib.playlists, "", lib, &mut out);
    out
}

/// The snapshot recorded for `library_id` after its last sync.
pub fn load(tx: &Transaction, library_id: i64) -> Result<Option<Snapshot>> {
    let json: Option<String> = tx
        .query_row(
            "SELECT snapshot FROM playlist_baselines WHERE library_id = ?1",
            [library_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
}

/// Record `snapshot` for `library_id` (keeping the old one for undoing
/// run `run`).
pub fn record(
    tx: &Transaction,
    library_id: i64,
    snapshot: &Snapshot,
    run: Option<i64>,
) -> Result<()> {
    if let Some(run) = run {
        let old: Option<String> = tx
            .query_row(
                "SELECT snapshot FROM playlist_baselines WHERE library_id = ?1",
                [library_id],
                |r| r.get(0),
            )
            .optional()?;
        tx.execute(
            "INSERT OR IGNORE INTO sync_run_playlists (run_id, library_id, old_snapshot) VALUES (?1, ?2, ?3)",
            params![run, library_id, old],
        )?;
    }
    tx.execute(
        "INSERT INTO playlist_baselines (library_id, snapshot) VALUES (?1, ?2)
         ON CONFLICT (library_id) DO UPDATE SET snapshot = excluded.snapshot",
        params![library_id, serde_json::to_string(snapshot)?],
    )?;
    Ok(())
}

/// What the target's playlist changes do to the source.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaylistPlan {
    /// Folders and playlists to create (parents first), by path.
    pub create: Vec<(String, bool)>,
    /// (old path, new path).
    pub rename: Vec<(String, String)>,
    /// A playlist's tracks (locations, in order), by its path after renames.
    pub set_tracks: Vec<(String, Vec<String>)>,
    /// Source playlists (old names) the forward sync leaves out.
    pub skip_forward: HashSet<String>,
    /// For the preview, e.g. "Warmup: 3 tracks added".
    pub report: Vec<String>,
    /// Changed in both libraries: the source's version stays.
    pub kept_both_changed: Vec<String>,
    /// Tracks in target playlists that the source's collection doesn't have.
    pub tracks_not_in_source: usize,
}

impl PlaylistPlan {
    pub fn is_empty(&self) -> bool {
        self.create.is_empty() && self.rename.is_empty() && self.set_tracks.is_empty()
    }
}

/// The parent folder's path ("" at the top).
pub fn parent(path: &str) -> &str {
    path.rsplit_once(SEP).map(|(p, _)| p).unwrap_or("")
}

/// Plan what the target's playlist changes since the last sync do to the
/// source. `source_has` says whether the source's collection has a file.
pub fn plan(
    source: &Snapshot,
    source_base: &Snapshot,
    target: &Snapshot,
    target_base: &Snapshot,
    source_has: &dyn Fn(&str) -> bool,
) -> PlaylistPlan {
    let mut out = PlaylistPlan::default();
    let keys = |v: &[String]| -> Vec<String> { v.iter().map(|l| path_key(l)).collect() };
    let changed_in_target = |path: &str| target.get(path) != target_base.get(path);
    let changed_in_source = |path: &str| source.get(path) != source_base.get(path);

    // Renames: gone from the target under an old name (that the source
    // still has, unchanged), back under a new one with the same tracks.
    let gone: Vec<&String> = target_base
        .keys()
        .filter(|p| !target.contains_key(*p) && source.contains_key(*p) && !changed_in_source(p))
        .collect();
    let mut renamed_to: HashSet<String> = HashSet::new();
    for old in gone {
        let was = &target_base[old];
        if let Some((new, _)) = target.iter().find(|(p, e)| {
            !target_base.contains_key(*p)
                && !source.contains_key(*p)
                && !renamed_to.contains(*p)
                && e.folder == was.folder
                && keys(&e.tracks) == keys(&was.tracks)
                && !(e.folder
                    && e.tracks.is_empty()
                    && was.tracks.is_empty()
                    && parent(p) != parent(old))
        }) {
            out.rename.push((old.clone(), new.clone()));
            out.skip_forward.insert(old.clone());
            out.report.push(format!("{old} → renamed to {new}"));
            renamed_to.insert(new.clone());
        }
    }

    for (path, e) in target {
        if renamed_to.contains(path) {
            continue;
        }
        let wanted: Vec<String> = e.tracks.iter().filter(|l| source_has(l)).cloned().collect();
        out.tracks_not_in_source += e.tracks.len() - wanted.len();
        match source.get(path) {
            None if !target_base.contains_key(path) => {
                // New in the target: create it (and missing parent folders).
                let mut p = parent(path);
                let mut parents = Vec::new();
                while !p.is_empty() && !source.contains_key(p) {
                    parents.push(p.to_string());
                    p = parent(p);
                }
                for f in parents.into_iter().rev() {
                    if !out.create.iter().any(|(c, _)| *c == f) {
                        out.create.push((f, true));
                    }
                }
                if !out.create.iter().any(|(c, _)| c == path) {
                    out.create.push((path.clone(), e.folder));
                }
                if !e.folder {
                    out.report
                        .push(format!("{path}: new, {} tracks", wanted.len()));
                    out.set_tracks.push((path.clone(), wanted));
                } else {
                    out.report.push(format!("{path}: new folder"));
                }
            }
            None => {} // the source deleted it: not brought back
            Some(s) if !e.folder && !s.folder && changed_in_target(path) => {
                if changed_in_source(path) {
                    out.kept_both_changed.push(path.clone());
                    continue;
                }
                // The target's order, then source tracks the target removed.
                let have: HashSet<String> = keys(&wanted).into_iter().collect();
                let mut tracks = wanted.clone();
                tracks.extend(
                    s.tracks
                        .iter()
                        .filter(|l| !have.contains(&path_key(l)))
                        .cloned(),
                );
                if keys(&tracks) != keys(&s.tracks) {
                    let added = wanted
                        .iter()
                        .filter(|l| !s.tracks.iter().any(|x| path_key(x) == path_key(l)))
                        .count();
                    out.report.push(if added > 0 {
                        format!("{path}: {added} tracks added")
                    } else {
                        format!("{path}: new order")
                    });
                    out.set_tracks.push((path.clone(), tracks));
                }
            }
            Some(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(tracks: &[&str]) -> Entry {
        Entry {
            folder: false,
            tracks: tracks.iter().map(|t| format!("/m/{t}.mp3")).collect(),
        }
    }
    fn folder() -> Entry {
        Entry {
            folder: true,
            tracks: Vec::new(),
        }
    }
    fn snap(items: &[(&str, Entry)]) -> Snapshot {
        items
            .iter()
            .map(|(p, e)| (p.to_string(), e.clone()))
            .collect()
    }
    fn all(_: &str) -> bool {
        true
    }

    #[test]
    fn new_and_changed_target_playlists_go_back() {
        let base = snap(&[("Warmup", pl(&["a", "b"]))]);
        let target = snap(&[
            ("Warmup", pl(&["c", "a"])), // c added, b removed, reordered
            ("Gig", folder()),
            ("Gig / Peak", pl(&["b"])),
        ]);
        let p = plan(&base, &base, &target, &base, &all);
        assert_eq!(
            p.create,
            [("Gig".to_string(), true), ("Gig / Peak".to_string(), false)]
        );
        let warmup = p.set_tracks.iter().find(|(n, _)| n == "Warmup").unwrap();
        // b, removed in the target, stays (after the target's tracks).
        assert_eq!(warmup.1, ["/m/c.mp3", "/m/a.mp3", "/m/b.mp3"]);
        assert!(p.skip_forward.is_empty());
    }

    #[test]
    fn renames_are_spotted_and_both_changed_keeps_the_source() {
        let base = snap(&[("Old", pl(&["a"])), ("Both", pl(&["x"]))]);
        let source = snap(&[("Old", pl(&["a"])), ("Both", pl(&["x", "y"]))]);
        let target = snap(&[("New", pl(&["a"])), ("Both", pl(&["z", "x"]))]);
        let p = plan(&source, &base, &target, &base, &all);
        assert_eq!(p.rename, [("Old".to_string(), "New".to_string())]);
        assert!(p.skip_forward.contains("Old"));
        assert!(p.create.is_empty());
        assert_eq!(p.kept_both_changed, ["Both"]);
        assert!(p.set_tracks.is_empty());
    }

    #[test]
    fn tracks_the_source_lacks_are_left_out() {
        let base = Snapshot::new();
        let target = snap(&[("New", pl(&["a", "engine-only"]))]);
        let p = plan(&base, &base, &target, &base, &|l| {
            !l.contains("engine-only")
        });
        assert_eq!(p.set_tracks[0].1, ["/m/a.mp3"]);
        assert_eq!(p.tracks_not_in_source, 1);
    }
}
