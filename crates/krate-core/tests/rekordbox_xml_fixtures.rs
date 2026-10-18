//! Parses the real Rekordbox exports in `test-libraries/rekordbox/` (git
//! ignored - see CLAUDE.md). Skipped when no fixtures are present.

use std::path::PathBuf;

use krate_core::library::{Library, TrackQuery};
use krate_core::model::SourceKind;
use krate_core::parsers::rekordbox_xml;

fn fixtures() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/rekordbox");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("no fixtures in {}, skipping", dir.display());
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "xml"))
        .collect()
}

#[test]
fn real_exports_parse_and_import() {
    for path in fixtures() {
        let parsed = rekordbox_xml::parse_file(&path).unwrap();
        // Every playlist entry must point at a real track.
        assert!(!parsed.tracks.is_empty(), "{}: no tracks", path.display());
        assert!(parsed.tracks.iter().all(|(_, t)| !t.location.is_empty()));

        let mut lib = Library::open_in_memory().unwrap();
        let summary = lib
            .import(
                SourceKind::RekordboxXml,
                &path.to_string_lossy(),
                "fixture",
                &parsed,
                None,
            )
            .unwrap();
        let page = lib
            .query_tracks(&TrackQuery {
                source_id: Some(summary.source.id),
                limit: 10,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.total as usize, parsed.tracks.len());

        let cues: usize = parsed.tracks.iter().map(|(_, t)| t.cues.len()).sum();
        let loops: usize = parsed.tracks.iter().map(|(_, t)| t.loops.len()).sum();
        let grids = parsed
            .tracks
            .iter()
            .filter(|(_, t)| !t.beatgrid.is_empty())
            .count();
        eprintln!(
            "{}: {} tracks, {} playlists/folders, {cues} cues, {loops} loops, {grids} beatgridded",
            path.file_name().unwrap().to_string_lossy(),
            summary.tracks,
            summary.playlists,
        );
    }
}
