//! Readers: DJ app library → `model`. Parsers are strictly read-only.

pub mod engine_dj;
pub mod rekordbox_db;
pub mod rekordbox_xml;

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

/// A playlist tree with names and track counts only, for pickers in the UI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaylistOutline {
    pub name: String,
    pub is_folder: bool,
    pub track_count: usize,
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
                children: outline(children),
            },
            PlaylistNode::Playlist { name, tracks } => PlaylistOutline {
                name: name.clone(),
                is_folder: false,
                track_count: tracks.len(),
                children: Vec::new(),
            },
        })
        .collect()
}
