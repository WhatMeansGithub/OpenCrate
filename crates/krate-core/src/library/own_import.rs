//! Importing a library on this computer (Rekordbox, Engine DJ) into
//! OpenCrate's own library, by hand: songs added where their files are
//! (never copied or moved), playlists, and the library's cues, grids and
//! info kept as versions the songs can use. Only adds; the source library
//! is only read.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::Library;
use super::versions::{Fill, VersionKind, VersionOrigin};
use crate::Result;
use crate::audio::import;
use crate::convert::stick::{ImportPlan, import_plan, tracks_in_playlists};
use crate::model::{ParsedLibrary, Track};
use crate::songs::{Certainty, SongIndex};
use crate::sync::playlists::snapshot;

/// What to import.
#[derive(Debug, Clone, Deserialize)]
pub struct OwnImportOptions {
    /// The playlists to import (paths like "Folder / Name"); empty = the
    /// whole library: every song and every playlist.
    pub playlists: Vec<String>,
    /// Make songs use this library's cues and loops.
    pub cues: bool,
    /// Make songs use this library's beatgrid.
    pub grid: bool,
    /// Fill the empty tempo, key, rating and preview of songs.
    pub info: bool,
}

/// What an import would do.
#[derive(Debug, Serialize)]
pub struct OwnImportPreview {
    /// Songs the import covers.
    pub songs: usize,
    /// Already in OpenCrate.
    pub already: usize,
    /// New to OpenCrate: added where their files are.
    pub new: usize,
    /// New songs whose file isn't there: left out.
    pub missing_files: Vec<String>,
    /// Songs that have cues or loops / a grid / tempo, key or rating in the library.
    pub with_cues: usize,
    pub with_grid: usize,
    pub with_info: usize,
    pub plan: ImportPlan,
}

/// What an import did.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct OwnImported {
    pub added: usize,
    pub missing_files: usize,
    pub playlists_created: usize,
    pub playlist_entries: usize,
    /// Versions of cues, grids and info kept.
    pub versions: usize,
    pub cues_used: usize,
    pub grid_used: usize,
    /// Songs whose empty tempo, key, rating or preview were filled.
    pub filled: usize,
    /// Songs left alone because the library has no such version.
    pub no_version: usize,
    /// Songs left alone because their cues or grid were edited in OpenCrate's player.
    pub kept_edits: usize,
}

/// The songs and playlists an import covers.
fn scope(parsed: &ParsedLibrary, options: &OwnImportOptions) -> (Vec<Track>, Vec<String>) {
    if options.playlists.is_empty() {
        let playlists = snapshot(parsed)
            .into_iter()
            .filter(|(_, e)| !e.folder)
            .map(|(p, _)| p)
            .collect();
        (
            parsed.tracks.iter().map(|(_, t)| t.clone()).collect(),
            playlists,
        )
    } else {
        (
            tracks_in_playlists(parsed, &options.playlists),
            options.playlists.clone(),
        )
    }
}

/// `parsed` with only the tracks of `scope` (by content).
fn restrict_to(parsed: &ParsedLibrary, scope: &[Track]) -> ParsedLibrary {
    let index = SongIndex::new(scope.iter());
    ParsedLibrary {
        tracks: parsed
            .tracks
            .iter()
            .filter(|(_, t)| {
                index
                    .find(t)
                    .is_some_and(|f| f.certainty != Certainty::Unsure)
            })
            .cloned()
            .collect(),
        playlists: Vec::new(),
    }
}

fn name_of(t: &Track) -> String {
    if t.artist.is_empty() {
        t.title.clone()
    } else {
        format!("{} - {}", t.artist, t.title)
    }
}

impl Library {
    /// What importing `parsed` would do. Writes nothing.
    pub fn own_import_preview(
        &mut self,
        parsed: &ParsedLibrary,
        options: &OwnImportOptions,
    ) -> Result<OwnImportPreview> {
        let (songs, playlists) = scope(parsed, options);
        let own = self.own_parsed()?;
        let index = SongIndex::new(own.tracks.iter().map(|(_, t)| t));
        let mut out = OwnImportPreview {
            songs: songs.len(),
            already: 0,
            new: 0,
            missing_files: Vec::new(),
            with_cues: songs
                .iter()
                .filter(|t| !t.cues.is_empty() || !t.loops.is_empty())
                .count(),
            with_grid: songs.iter().filter(|t| !t.beatgrid.is_empty()).count(),
            with_info: songs
                .iter()
                .filter(|t| t.bpm.is_some() || t.musical_key.is_some() || t.rating.is_some())
                .count(),
            plan: import_plan(parsed, &own, &playlists, true)?,
        };
        for t in &songs {
            match index.find(t).map(|f| f.certainty) {
                Some(Certainty::Sure | Certainty::Likely) => out.already += 1,
                _ if Path::new(&t.location).is_file() => out.new += 1,
                _ => out.missing_files.push(name_of(t)),
            }
        }
        Ok(out)
    }

    /// Import `parsed` (a library of `origin`) into OpenCrate's own library.
    pub fn import_into_own(
        &mut self,
        parsed: &ParsedLibrary,
        origin: &VersionOrigin,
        options: &OwnImportOptions,
    ) -> Result<OwnImported> {
        let (songs, playlists) = scope(parsed, options);
        let mut out = OwnImported::default();

        // 1. Songs OpenCrate lacks, added where their files are.
        let own = self.own_parsed()?;
        let mut tracks = Vec::new();
        {
            let index = SongIndex::new(own.tracks.iter().map(|(_, t)| t));
            for t in &songs {
                let known = index
                    .find(t)
                    .is_some_and(|f| f.certainty != Certainty::Unsure);
                if known {
                    continue;
                }
                let path = Path::new(&t.location);
                if path.is_file() {
                    tracks.push(import::read_track(path));
                } else {
                    out.missing_files += 1;
                }
            }
        }
        out.added = self.own_add(&tracks, None)?.added;

        // 2. Playlists, now that the songs are there.
        let own = self.own_parsed()?;
        let plan = import_plan(parsed, &own, &playlists, false)?;
        out.playlists_created = plan.playlists.iter().filter(|p| !p.exists).count();
        out.playlist_entries = plan.playlists.iter().map(|p| p.added).sum();
        if !plan.edits.is_empty() {
            self.own_apply_path_edits(&plan.edits)?;
        }

        // 3. The library's cues, grids and info, kept as versions.
        let fill = if options.info {
            Fill::Always
        } else {
            Fill::Never
        };
        let report = self.capture_versions_with(origin, &restrict_to(parsed, &songs), fill)?;
        out.versions = report.stored;
        out.filled = report.filled;

        // 4. Songs use them, as asked (an explicit choice: it replaces an
        // earlier one).
        for (on, kind) in [
            (options.cues, VersionKind::Cues),
            (options.grid, VersionKind::Grid),
        ] {
            if !on {
                continue;
            }
            let r = self.choose_origin_for(&report.matched, kind, origin)?;
            match kind {
                VersionKind::Cues => out.cues_used = r.changed,
                _ => out.grid_used = r.changed,
            }
            out.no_version += r.no_version;
            out.kept_edits += r.kept_edits;
        }
        log::info!(
            "imported from {}: {} songs added, {} playlists, {} versions",
            origin.label,
            out.added,
            out.playlists_created,
            out.versions
        );
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BeatMarker, Cue, PlaylistNode, SourceKind};

    fn origin() -> VersionOrigin {
        VersionOrigin {
            kind: SourceKind::RekordboxDb,
            key: "/rb/master.db".into(),
            label: "Rekordbox (this computer)".into(),
        }
    }

    /// A library of three songs whose files exist in `dir`, two of them in a
    /// playlist; "Gone" has no file.
    fn rekordbox(dir: &Path) -> ParsedLibrary {
        let mk = |title: &str, size: u64, there: bool| {
            let path = dir.join(format!("{title}.mp3"));
            if there {
                std::fs::write(&path, vec![0u8; size as usize]).unwrap();
            }
            Track {
                title: title.into(),
                artist: "A".into(),
                location: path.to_string_lossy().into_owned(),
                duration_ms: Some(200_000.0),
                file_size_bytes: Some(size),
                bpm: Some(128.0),
                musical_key: Some("8A".into()),
                rating: Some(4),
                cues: vec![Cue {
                    slot: Some(0),
                    position_ms: 1000.0,
                    name: String::new(),
                    color: None,
                }],
                beatgrid: vec![BeatMarker {
                    position_ms: 240.0,
                    bpm: 128.0,
                    beats_per_bar: 4,
                    beat_number: 1,
                }],
                ..Default::default()
            }
        };
        ParsedLibrary {
            tracks: vec![
                ("1".into(), mk("One", 1_000, true)),
                ("2".into(), mk("Two", 2_000, true)),
                ("3".into(), mk("Gone", 3_000, false)),
            ],
            playlists: vec![
                PlaylistNode::Playlist {
                    name: "Mix".into(),
                    tracks: vec![0, 1],
                },
                PlaylistNode::Playlist {
                    name: "Other".into(),
                    tracks: vec![2],
                },
            ],
        }
    }

    fn all() -> OwnImportOptions {
        OwnImportOptions {
            playlists: Vec::new(),
            cues: true,
            grid: true,
            info: true,
        }
    }

    #[test]
    fn a_whole_library_comes_in_where_its_files_are() {
        let dir = std::env::temp_dir().join(format!("krate-ownimport-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let parsed = rekordbox(&dir);
        let mut lib = Library::open_in_memory().unwrap();

        let preview = lib.own_import_preview(&parsed, &all()).unwrap();
        assert_eq!((preview.songs, preview.new, preview.already), (3, 2, 0));
        assert_eq!(preview.missing_files, ["A - Gone"]);
        assert_eq!((preview.with_cues, preview.with_grid), (3, 3));

        let out = lib.import_into_own(&parsed, &origin(), &all()).unwrap();
        assert_eq!((out.added, out.missing_files), (2, 1));
        assert_eq!(out.playlists_created, 2);
        // Files stayed where they were: the songs point at them.
        let own = lib.own_parsed().unwrap();
        assert_eq!(own.tracks.len(), 2);
        assert!(
            own.tracks
                .iter()
                .all(|(_, t)| t.location.starts_with(dir.to_str().unwrap()))
        );
        // Cues and grid used, tempo and rating filled.
        assert_eq!((out.cues_used, out.grid_used), (2, 2));
        assert_eq!(out.filled, 2);
        let id = lib
            .track_ids_for_locations(&[own.tracks[0].1.location.clone()])
            .unwrap()[0];
        let played = lib.playback_track(id).unwrap();
        assert_eq!(played.cues.len(), 1);
        assert_eq!(played.beatgrid.len(), 1);
        assert_eq!(played.bpm, Some(128.0));

        // Importing again changes nothing.
        let again = lib.import_into_own(&parsed, &origin(), &all()).unwrap();
        assert_eq!(
            (
                again.added,
                again.playlists_created,
                again.versions,
                again.cues_used
            ),
            (0, 0, 0, 0)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_the_chosen_playlists_and_without_the_unticked_data() {
        let dir = std::env::temp_dir().join(format!("krate-ownimport2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let parsed = rekordbox(&dir);
        let mut lib = Library::open_in_memory().unwrap();
        let options = OwnImportOptions {
            playlists: vec!["Mix".into()],
            cues: false,
            grid: false,
            info: false,
        };
        let out = lib.import_into_own(&parsed, &origin(), &options).unwrap();
        assert_eq!((out.added, out.playlists_created), (2, 1));
        // Versions are kept, but none is used and nothing is filled.
        assert!(out.versions > 0);
        assert_eq!((out.cues_used, out.grid_used, out.filled), (0, 0, 0));
        let own = lib.own_parsed().unwrap();
        let id = lib
            .track_ids_for_locations(&[own.tracks[0].1.location.clone()])
            .unwrap()[0];
        assert!(lib.playback_track(id).unwrap().cues.is_empty());
        assert_eq!(lib.playback_track(id).unwrap().bpm, None);
        std::fs::remove_dir_all(&dir).ok();
    }
}
