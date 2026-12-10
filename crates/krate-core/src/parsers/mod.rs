//! Readers: DJ app library → `model`. Parsers are strictly read-only.

pub mod engine_dj;
pub mod rekordbox_db;
pub mod rekordbox_pdb;
pub mod rekordbox_usb;
pub mod rekordbox_xml;
pub mod traktor_nml;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{ParsedLibrary, PlaylistNode};
use crate::{Error, Result};

/// Which library to read, as chosen in the UI. `None` paths mean "the one
/// detected on this computer".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceSpec {
    RekordboxDb { path: Option<String> },
    RekordboxXml { path: String },
    TraktorNml { path: String },
    EngineDj { path: Option<String> },
}

/// Read the library a [`SourceSpec`] points at.
pub fn load(spec: &SourceSpec) -> Result<ParsedLibrary> {
    match spec {
        SourceSpec::RekordboxDb { path } => {
            let location = match path {
                Some(p) => rekordbox_db::Location::from_db_path(Path::new(p)),
                None => rekordbox_db::detect()
                    .ok_or_else(|| Error::NotFound(PathBuf::from("Rekordbox library")))?,
            };
            rekordbox_db::parse(&location)
        }
        SourceSpec::RekordboxXml { path } => rekordbox_xml::parse_file(Path::new(path)),
        SourceSpec::TraktorNml { path } => traktor_nml::parse_file(Path::new(path)),
        SourceSpec::EngineDj { path } => {
            let dir = match path {
                Some(p) => PathBuf::from(p),
                None => engine_dj::detect()
                    .ok_or_else(|| Error::NotFound(PathBuf::from("Engine Library")))?,
            };
            engine_dj::parse(&dir)
        }
    }
}

/// A cheap summary of a database library's files (name, size, modification
/// time), to tell whether it changed since OpenCrate imported it. `None` for
/// XML exports, which are snapshots and aren't refreshed automatically.
/// Traktor's collection is a file too, but a live library, so it counts.
pub fn fingerprint(kind: crate::model::SourceKind, path: &Path) -> Option<String> {
    use crate::model::SourceKind;
    let files: Vec<PathBuf> = match kind {
        SourceKind::RekordboxDb | SourceKind::TraktorNml => vec![path.to_path_buf()],
        SourceKind::EngineDj | SourceKind::EngineUsb => vec![engine_dj::database_path(path)],
        SourceKind::RekordboxUsb => vec![path.join("PIONEER/rekordbox/exportLibrary.db")],
        SourceKind::RekordboxUsbLegacy => vec![path.join("PIONEER/rekordbox/export.pdb")],
        // XML exports and OpenCrate's own library aren't read from files.
        SourceKind::RekordboxXml | SourceKind::OpenCrate => return None,
    };
    let mut parts = Vec::new();
    for (db, suffix) in files
        .iter()
        .flat_map(|db| ["", "-wal"].map(|suffix| (db, suffix)))
    {
        let mut file = db.clone().into_os_string();
        file.push(suffix);
        if let Ok(meta) = std::fs::metadata(&file) {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let name = db.file_name().unwrap_or_default().to_string_lossy();
            parts.push(format!("{name}{suffix}:{}:{modified}", meta.len()));
        }
    }
    (!parts.is_empty()).then(|| parts.join("|"))
}

/// Read a library OpenCrate keeps as a source of `kind` at `path` (as stored
/// in its `sources` row). XML is read from its file.
pub fn parse_source(kind: crate::model::SourceKind, path: &Path) -> Result<ParsedLibrary> {
    use crate::model::SourceKind;
    match kind {
        SourceKind::RekordboxDb => rekordbox_db::parse(&rekordbox_db::Location::from_db_path(path)),
        SourceKind::EngineDj | SourceKind::EngineUsb => engine_dj::parse(path),
        SourceKind::RekordboxXml => rekordbox_xml::parse_file(path),
        SourceKind::TraktorNml => traktor_nml::parse_file(path),
        // The two databases of a stick are separate libraries, as in Rekordbox.
        SourceKind::RekordboxUsb => rekordbox_usb::parse(path),
        SourceKind::RekordboxUsbLegacy => rekordbox_pdb::parse(path),
        SourceKind::OpenCrate => Err(Error::Unsupported(
            "OpenCrate's own library isn't read from files".into(),
        )),
    }
}

/// Fingerprint of whatever a [`SourceSpec`] points at, for caching parsed
/// libraries. `None` if the library can't be found.
pub fn source_fingerprint(spec: &SourceSpec) -> Option<String> {
    use crate::model::SourceKind;
    match spec {
        SourceSpec::RekordboxDb { path } => {
            let db = match path {
                Some(p) => PathBuf::from(p),
                None => rekordbox_db::detect()?.db_path,
            };
            fingerprint(SourceKind::RekordboxDb, &db)
        }
        SourceSpec::EngineDj { path } => {
            let dir = match path {
                Some(p) => PathBuf::from(p),
                None => engine_dj::detect()?,
            };
            fingerprint(SourceKind::EngineDj, &dir)
        }
        SourceSpec::RekordboxXml { path } | SourceSpec::TraktorNml { path } => {
            let meta = std::fs::metadata(path).ok()?;
            let modified = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_nanos();
            Some(format!("xml:{}:{modified}", meta.len()))
        }
    }
}

/// A playlist tree with names and track counts only, for pickers in the UI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaylistOutline {
    pub name: String,
    pub is_folder: bool,
    pub track_count: usize,
    /// The playlist's audio files, in bytes (0 if unknown; see
    /// [`outline_sized`]).
    pub bytes: u64,
    pub children: Vec<PlaylistOutline>,
}

pub fn outline(nodes: &[PlaylistNode]) -> Vec<PlaylistOutline> {
    nodes
        .iter()
        .map(|n| match n {
            PlaylistNode::Folder { name, children } => PlaylistOutline {
                name: name.clone(),
                is_folder: true,
                track_count: 0,
                bytes: 0,
                children: outline(children),
            },
            PlaylistNode::Playlist { name, tracks } => PlaylistOutline {
                name: name.clone(),
                is_folder: false,
                track_count: tracks.len(),
                bytes: 0,
                children: Vec::new(),
            },
        })
        .collect()
}

/// [`outline`] with each playlist's size (its tracks' files), e.g. for
/// "how much goes on the stick".
pub fn outline_sized(lib: &ParsedLibrary) -> Vec<PlaylistOutline> {
    fn walk(nodes: &[PlaylistNode], out: &mut [PlaylistOutline], lib: &ParsedLibrary) {
        for (n, o) in nodes.iter().zip(out.iter_mut()) {
            match n {
                PlaylistNode::Folder { children, .. } => walk(children, &mut o.children, lib),
                PlaylistNode::Playlist { tracks, .. } => {
                    o.bytes = tracks
                        .iter()
                        .filter_map(|&i| lib.tracks[i].1.file_size_bytes)
                        .sum();
                }
            }
        }
    }
    let mut out = outline(&lib.playlists);
    walk(&lib.playlists, &mut out, lib);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_traktor_collection_is_checked_for_changes_but_an_xml_export_is_not() {
        use crate::model::SourceKind;
        let file = std::env::temp_dir().join(format!("krate-fp-{}.nml", std::process::id()));
        std::fs::write(&file, "one").unwrap();
        let before = fingerprint(SourceKind::TraktorNml, &file);
        std::fs::write(&file, "one and two").unwrap();
        let after = fingerprint(SourceKind::TraktorNml, &file);
        assert!(before.is_some());
        assert_ne!(before, after);
        assert_eq!(fingerprint(SourceKind::RekordboxXml, &file), None);
        let _ = std::fs::remove_file(&file);
    }
}
