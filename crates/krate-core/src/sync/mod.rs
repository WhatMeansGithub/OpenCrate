//! The sync engine's memory (docs/design/two-way-sync.md): which tracks in
//! different libraries are the same song (`identity`), and what each
//! library held for them after the last sync (`state`). OpenCrate is the hub:
//! every library links to OpenCrate's tracks, not to the other libraries.
//!
//! Step 1 of the design: today's one-way sync records links and baselines
//! after every run, so later two-way syncs can tell what changed where.

pub mod identity;
pub mod merge;
pub mod playlists;
pub mod pull;
pub mod pull_data;
pub mod reverse;
pub mod runs;
pub mod state;

use std::collections::HashSet;

use serde::Serialize;

use crate::Result;
use crate::library::Library;
use crate::model::ParsedLibrary;

/// A library taking part in syncs, e.g. `("engine_dj", "/Users/…/Engine
/// Library")`. Stored in `sync_libraries`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRef {
    pub kind: String,
    pub path: String,
}

impl LibraryRef {
    /// The library a sync source points at (finding the default library
    /// when the spec has no path).
    pub fn from_source(spec: &crate::parsers::SourceSpec) -> Result<Self> {
        use crate::Error;
        use crate::parsers::{SourceSpec, engine_dj, rekordbox_db};
        use std::path::PathBuf;
        Ok(match spec {
            SourceSpec::RekordboxDb { path } => {
                let db = match path {
                    Some(p) => PathBuf::from(p),
                    None => {
                        rekordbox_db::detect()
                            .ok_or_else(|| Error::NotFound(PathBuf::from("Rekordbox library")))?
                            .db_path
                    }
                };
                Self::new("rekordbox_db", db)
            }
            SourceSpec::RekordboxXml { path } => Self::new("rekordbox_xml", path),
            SourceSpec::TraktorNml { path } => Self::new("traktor_nml", path),
            SourceSpec::EngineDj { path } => {
                let dir = match path {
                    Some(p) => PathBuf::from(p),
                    None => engine_dj::detect()
                        .ok_or_else(|| Error::NotFound(PathBuf::from("Engine Library")))?,
                };
                Self::new("engine_dj", dir)
            }
        })
    }

    pub fn new(kind: &str, path: impl AsRef<std::path::Path>) -> Self {
        Self {
            kind: kind.to_string(),
            path: path.as_ref().to_string_lossy().into_owned(),
        }
    }
}

/// What linking a library found.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LinkReport {
    /// Tracks linked to a track OpenCrate already knew (same file).
    pub linked: usize,
    /// Tracks OpenCrate hadn't seen in any library (new songs).
    pub new: usize,
    /// Tracks (by the library's own id) that were a moved copy of exactly
    /// one known song and were linked to it.
    pub relinked: Vec<String>,
    /// Tracks that may be a moved copy but not for certain (several fit):
    /// not linked until the user confirms.
    pub probably_moved: Vec<identity::Suggestion>,
}

/// Whether `a` and `b` have been synced before (both have baselines), so
/// a sync between them knows what changed since.
pub fn has_synced(library: &mut Library, a: &LibraryRef, b: &LibraryRef) -> Result<bool> {
    let conn = library.conn_mut();
    let mut known = 0;
    for lib in [a, b] {
        let n: i64 = conn.query_row(
            "SELECT count(*) FROM baselines b JOIN sync_libraries l ON l.id = b.library_id
             WHERE l.kind = ?1 AND l.path = ?2",
            rusqlite::params![lib.kind, lib.path],
            |r| r.get(0),
        )?;
        known += usize::from(n > 0);
    }
    Ok(known == 2)
}

/// One library's part in recording a sync.
pub struct Side<'a> {
    pub lib: &'a LibraryRef,
    pub parsed: &'a ParsedLibrary,
    /// (linked track, group) whose baseline stays as it was, because a
    /// change there wasn't synced (see `merge::Memory`).
    pub skip: HashSet<(i64, state::Group)>,
}

impl<'a> Side<'a> {
    pub fn new(lib: &'a LibraryRef, parsed: &'a ParsedLibrary) -> Self {
        Self {
            lib,
            parsed,
            skip: HashSet::new(),
        }
    }
}

/// After a sync: link both libraries' tracks and record what each holds
/// now, in one transaction (all or nothing). With `scope` (the source's
/// track ids a playlist sync covered), only those songs are recorded, so
/// changes to the others are still seen next time.
pub fn record_after_sync(
    library: &mut Library,
    source: Side,
    target: Side,
    scope: Option<&HashSet<String>>,
) -> Result<Vec<LinkReport>> {
    record_run(library, source, target, scope, None)
}

/// [`record_after_sync`] as part of sync run `run` (see `runs`): the
/// baselines it replaces are kept, so undoing the run can put them back.
pub fn record_run(
    library: &mut Library,
    source: Side,
    target: Side,
    scope: Option<&HashSet<String>>,
    run: Option<i64>,
) -> Result<Vec<LinkReport>> {
    let tx = library.conn_mut().transaction()?;
    let mut reports = Vec::new();
    let mut only: Option<HashSet<i64>> = None;
    for (i, side) in [source, target].into_iter().enumerate() {
        let (library_id, links, report) = identity::link(&tx, side.lib, side.parsed)?;
        if i == 0
            && let Some(scope) = scope
        {
            only = Some(
                links
                    .iter()
                    .filter(|(id, _)| scope.contains(*id))
                    .map(|(_, l)| *l)
                    .collect(),
            );
        }
        state::record_baselines(
            &tx,
            library_id,
            &links,
            side.parsed,
            only.as_ref(),
            &side.skip,
            run,
        )?;
        // Playlists only after a whole-library sync (a playlist sync didn't
        // look at the others).
        if scope.is_none() {
            playlists::record(&tx, library_id, &playlists::snapshot(side.parsed), run)?;
        }
        log::info!(
            "sync memory for {} {}: {} linked, {} new, {} moved and relinked, {} probably moved",
            side.lib.kind,
            side.lib.path,
            report.linked,
            report.new,
            report.relinked.len(),
            report.probably_moved.len()
        );
        reports.push(report);
    }
    tx.commit()?;
    Ok(reports)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Track;

    fn track(location: &str, title: &str) -> Track {
        Track {
            title: title.into(),
            artist: "Artist".into(),
            location: location.into(),
            file_size_bytes: Some(1000),
            duration_ms: Some(200_000.0),
            ..Track::default()
        }
    }

    fn lib(tracks: Vec<(&str, Track)>) -> ParsedLibrary {
        ParsedLibrary {
            tracks: tracks
                .into_iter()
                .map(|(id, t)| (id.to_string(), t))
                .collect(),
            playlists: Vec::new(),
        }
    }

    fn count(library: &mut Library, sql: &str) -> i64 {
        library.conn_mut().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn links_the_same_file_across_libraries_once() {
        let mut library = Library::open_in_memory().unwrap();
        let rb = LibraryRef::new("rekordbox_db", "/rb/master.db");
        let en = LibraryRef::new("engine_dj", "/Music/Engine Library");
        // Composed in Rekordbox, decomposed (as macOS stores it) in Engine.
        let a = lib(vec![
            ("1", track("/Music/Caf\u{e9}.mp3", "One")),
            ("2", track("/Music/two.mp3", "Two")),
        ]);
        let b = lib(vec![("77", track("/Music/Cafe\u{301}.mp3", "One"))]);
        assert!(!has_synced(&mut library, &rb, &en).unwrap());
        let reports =
            record_after_sync(&mut library, Side::new(&rb, &a), Side::new(&en, &b), None).unwrap();
        assert!(has_synced(&mut library, &rb, &en).unwrap());
        assert_eq!((reports[0].new, reports[0].linked), (2, 0));
        assert_eq!((reports[1].new, reports[1].linked), (0, 1));
        assert_eq!(count(&mut library, "SELECT count(*) FROM linked_tracks"), 2);
        // One baseline per library, linked track and group.
        assert_eq!(count(&mut library, "SELECT count(*) FROM baselines"), 3 * 6);

        // Again: nothing new, nothing duplicated; a changed title updates
        // the baseline.
        let mut b2 = b.clone();
        b2.tracks[0].1.title = "One (Edit)".into();
        let again =
            record_after_sync(&mut library, Side::new(&rb, &a), Side::new(&en, &b2), None).unwrap();
        assert_eq!(again[1], LinkReport::default());
        assert_eq!(count(&mut library, "SELECT count(*) FROM linked_tracks"), 2);
        let tags: String = library
            .conn_mut()
            .query_row(
                "SELECT b.value FROM baselines b JOIN sync_libraries l ON l.id = b.library_id
                 WHERE l.kind = 'engine_dj' AND b.field_group = 'tags'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(tags.contains("One (Edit)"), "{tags}");
    }

    #[test]
    fn a_moved_file_that_fits_one_song_is_linked() {
        let mut library = Library::open_in_memory().unwrap();
        let rb = LibraryRef::new("rekordbox_db", "/rb/master.db");
        let en = LibraryRef::new("engine_dj", "/Volumes/Stick/Engine Library");
        let a = lib(vec![("1", track("/Music/one.mp3", "One"))]);
        let mut moved = track("/Volumes/Stick/Music/one.mp3", "One");
        moved.duration_ms = Some(200_400.0);
        let other = track("/Volumes/Stick/Music/two.mp3", "Two");
        let b = lib(vec![("5", moved), ("6", other)]);
        let reports =
            record_after_sync(&mut library, Side::new(&rb, &a), Side::new(&en, &b), None).unwrap();
        assert_eq!(reports[1].new, 1, "the other song is new");
        assert_eq!(reports[1].relinked, vec!["5".to_string()]);
        assert!(reports[1].probably_moved.is_empty());
        // Two songs in all: the moved copy shares One's link, Two is new.
        assert_eq!(count(&mut library, "SELECT count(*) FROM linked_tracks"), 2);
        assert_eq!(count(&mut library, "SELECT count(*) FROM track_links"), 3);
    }

    #[test]
    fn several_possible_matches_are_only_suggested() {
        let mut library = Library::open_in_memory().unwrap();
        let rb = LibraryRef::new("rekordbox_db", "/rb/master.db");
        let en = LibraryRef::new("engine_dj", "/Volumes/Stick/Engine Library");
        let a = lib(vec![("1", track("/Music/one.mp3", "One"))]);
        // Two copies of the song on the stick: which one is "the" copy?
        let b = lib(vec![
            ("5", track("/Volumes/Stick/Music/one.mp3", "One")),
            ("6", track("/Volumes/Stick/Other/one.mp3", "One")),
        ]);
        let reports =
            record_after_sync(&mut library, Side::new(&rb, &a), Side::new(&en, &b), None).unwrap();
        assert!(reports[1].relinked.is_empty());
        assert_eq!(reports[1].probably_moved.len(), 2);
        assert_eq!(reports[1].new, 0);
        // Not linked: nothing but Rekordbox's own link exists.
        assert_eq!(count(&mut library, "SELECT count(*) FROM track_links"), 1);
    }
}
