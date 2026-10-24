//! The unified library model: OpenCrate's app-neutral view of a DJ library.
//!
//! Every parser produces these types and every writer consumes them, so
//! converting Rekordbox → Engine DJ is "parse into model, write from model".
//!
//! Positions are stored in milliseconds (f64) in the model; each app's
//! quirks (Rekordbox seconds, Engine sample offsets) are handled at the
//! parser/writer boundary, never here.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Which DJ app a library came from.
///
/// `#[serde(rename_all = ...)]` makes this serialise as `"rekordbox_xml"`
/// etc., which is what the frontend and the database see.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    RekordboxXml,
    RekordboxDb,
    EngineDj,
    /// A Rekordbox export on a USB stick (OneLibrary or `export.pdb`),
    /// path = the stick's root. Read-only in OpenCrate; shown while plugged in.
    RekordboxUsb,
    /// An Engine DJ library on a USB stick, path = its `Engine Library`
    /// folder. Read-only in OpenCrate; shown while plugged in.
    EngineUsb,
    /// OpenCrate's own library: tracks added from files and folders, with
    /// playlists kept only in OpenCrate's database (never re-read from files).
    /// (Named explicitly: the automatic rule would make it "open_crate".)
    #[serde(rename = "opencrate")]
    OpenCrate,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::RekordboxXml => "rekordbox_xml",
            SourceKind::RekordboxDb => "rekordbox_db",
            SourceKind::EngineDj => "engine_dj",
            SourceKind::RekordboxUsb => "rekordbox_usb",
            SourceKind::EngineUsb => "engine_usb",
            SourceKind::OpenCrate => "opencrate",
        }
    }

    /// A library on a USB stick or other device (not on this computer).
    pub fn is_device(self) -> bool {
        matches!(self, SourceKind::RekordboxUsb | SourceKind::EngineUsb)
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "rekordbox_xml" => Some(SourceKind::RekordboxXml),
            "rekordbox_db" => Some(SourceKind::RekordboxDb),
            "engine_dj" => Some(SourceKind::EngineDj),
            "rekordbox_usb" => Some(SourceKind::RekordboxUsb),
            "engine_usb" => Some(SourceKind::EngineUsb),
            "opencrate" => Some(SourceKind::OpenCrate),
            _ => None,
        }
    }
}

/// A colour as 8-bit RGB. Apps use different palettes; mapping between
/// them is a writer concern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A cue point. `slot` is `Some(n)` for hot cue n (0-based), `None` for a
/// memory cue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub slot: Option<u8>,
    pub position_ms: f64,
    pub name: String,
    pub color: Option<Rgb>,
}

/// A saved loop. Same `slot` convention as [`Cue`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loop {
    pub slot: Option<u8>,
    pub start_ms: f64,
    pub end_ms: f64,
    pub name: String,
    pub color: Option<Rgb>,
}

/// One beatgrid anchor: from `position_ms` onwards the tempo is `bpm`.
/// A constant-tempo track has a single marker; tracks with tempo changes
/// have several.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeatMarker {
    pub position_ms: f64,
    pub bpm: f64,
    /// Beats per bar (the "4" in 4/4).
    pub beats_per_bar: u8,
    /// Which beat of the bar this marker sits on, 1-based.
    pub beat_number: u8,
}

/// A track as OpenCrate understands it.
///
/// `Option<T>` is Rust's "may be absent" type - like `T | None` in Python,
/// except the compiler forces you to handle the `None` case.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub remixer: String,
    pub comment: String,
    /// Absolute path of the audio file.
    pub location: String,
    pub file_kind: String,
    pub duration_ms: Option<f64>,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    pub year: Option<i32>,
    /// 0-5 stars.
    pub rating: Option<u8>,
    pub play_count: Option<u32>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub file_size_bytes: Option<u64>,
    /// ISO date (`YYYY-MM-DD`) as the source app reports it.
    pub date_added: Option<String>,
    pub cues: Vec<Cue>,
    pub loops: Vec<Loop>,
    pub beatgrid: Vec<BeatMarker>,
    /// Tiny overview waveform for the track list (`audio::waveform`); empty
    /// when the DJ app hasn't analysed the track.
    #[serde(default)]
    pub waveform: Vec<u8>,
    /// When the DJ app last changed this track (Unix seconds), if it says;
    /// for the "newest change" conflict rule.
    #[serde(default)]
    pub edited_at: Option<i64>,
}

/// A node in a playlist tree: either a folder of further nodes or a
/// playlist referencing tracks.
///
/// Rust enums can carry data per variant (like a tagged union), which
/// models "folder XOR playlist" exactly - there's no way to build a
/// folder that also has tracks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PlaylistNode {
    Folder {
        name: String,
        children: Vec<PlaylistNode>,
    },
    Playlist {
        name: String,
        /// Indexes into [`ParsedLibrary::tracks`], in playlist order.
        tracks: Vec<usize>,
    },
}

/// Everything a parser read from one DJ app library.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedLibrary {
    /// `(id in the source app, track)` pairs. The source id lets a
    /// re-import recognise the same track again.
    pub tracks: Vec<(String, Track)>,
    /// Top-level playlist nodes (the app's invisible root is dropped).
    pub playlists: Vec<PlaylistNode>,
}

impl ParsedLibrary {
    /// For each track (by index into `tracks`), the playlists it's in, as
    /// paths like "Folder › Sub › Playlist", in playlist-tree order.
    pub fn playlist_paths(&self) -> HashMap<usize, Vec<String>> {
        fn walk(nodes: &[PlaylistNode], prefix: &str, out: &mut HashMap<usize, Vec<String>>) {
            for node in nodes {
                match node {
                    PlaylistNode::Folder { name, children } => {
                        walk(children, &format!("{prefix}{name} › "), out)
                    }
                    PlaylistNode::Playlist { name, tracks } => {
                        let path = format!("{prefix}{name}");
                        for &i in tracks {
                            let paths = out.entry(i).or_default();
                            if !paths.contains(&path) {
                                paths.push(path.clone());
                            }
                        }
                    }
                }
            }
        }
        let mut out = HashMap::new();
        walk(&self.playlists, "", &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_source_kind_has_one_name_everywhere() {
        // The database stores `as_str`, the interface gets serde's name, and
        // `parse` reads the database's: all three must agree.
        for kind in [
            SourceKind::RekordboxXml,
            SourceKind::RekordboxDb,
            SourceKind::EngineDj,
            SourceKind::RekordboxUsb,
            SourceKind::EngineUsb,
            SourceKind::OpenCrate,
        ] {
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{}\"", kind.as_str()), "{kind:?}");
            assert_eq!(SourceKind::parse(kind.as_str()), Some(kind));
        }
    }

    #[test]
    fn playlist_paths_include_folders_and_skip_repeats() {
        let lib = ParsedLibrary {
            tracks: Vec::new(),
            playlists: vec![
                PlaylistNode::Folder {
                    name: "Gigs".into(),
                    children: vec![PlaylistNode::Playlist {
                        name: "Friday".into(),
                        tracks: vec![0, 1, 0],
                    }],
                },
                PlaylistNode::Playlist {
                    name: "New".into(),
                    tracks: vec![1],
                },
            ],
        };
        let paths = lib.playlist_paths();
        assert_eq!(paths[&0], vec!["Gigs › Friday"]);
        assert_eq!(paths[&1], vec!["Gigs › Friday", "New"]);
    }
}
