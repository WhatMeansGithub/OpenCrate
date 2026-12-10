//! What one computer publishes of OpenCrate's own library
//! (`snapshot.json.gz`, docs/design/cloud-sync.md): songs and playlists, with
//! ids that are shared between computers once linked.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Write};

use serde::{Deserialize, Serialize};

use super::paths::RelativePath;
use crate::model::{BeatMarker, Cue, Loop};
use crate::{Error, Result};

/// The snapshot format this version writes. A higher number is refused.
pub const FORMAT: u32 = 1;

/// Largest snapshot accepted after unpacking (a damaged or hostile file must
/// not fill the memory).
const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// One computer's library.
///
/// `#[serde(default)]` lets a field be missing in the file, so later versions
/// can add fields without a new format number.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub format: u32,
    /// The computer that made it.
    pub device: String,
    /// Goes up with every snapshot this computer publishes (starting at 1).
    pub serial: u64,
    pub app_version: String,
    /// UTC, `YYYY-MM-DD HH:MM:SS`.
    pub created_at: String,
    pub songs: Vec<Song>,
    /// Siblings are in the order shown.
    pub playlists: Vec<Playlist>,
    /// Per other computer: the values this one has held in common with it
    /// (see [`Agreed`]).
    pub agreed: BTreeMap<String, Agreed>,
}

/// Song or playlist id -> group -> the last value both computers held.
pub type Agreed = BTreeMap<String, BTreeMap<Group, Mark>>;

/// "At that moment we both had this value." It tells a change made on top of
/// the other computer's value (take it) from two separate changes (ask).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// SHA-256 of the value (see `merge`).
    pub hash: String,
    /// Serial of the other computer's snapshot that was merged.
    pub theirs_serial: u64,
    /// Serial this computer's next snapshot had at that moment.
    pub own_serial: u64,
}

/// The parts of a song or playlist that are merged one by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Info,
    Rating,
    Tags,
    Cues,
    Loops,
    Grid,
    /// A playlist's name.
    Name,
    /// The folder a playlist is in.
    Folder,
    /// A playlist's songs, in order.
    Songs,
}

/// Facts about the audio file, to recognise it and to list a song that is new
/// on the other computer. Not merged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileFacts {
    pub size_bytes: Option<u64>,
    pub duration_ms: Option<f64>,
    pub kind: String,
    pub sample_rate_hz: Option<u32>,
    pub bitrate_kbps: Option<u32>,
    pub date_added: Option<String>,
}

/// Track info, merged as one group.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Info {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub remixer: String,
    pub comment: String,
    pub year: Option<i32>,
    pub musical_key: Option<String>,
}

/// Tempo and beatgrid belong together.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grid {
    pub bpm: Option<f64>,
    pub markers: Vec<BeatMarker>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    /// Shared id (a UUID made by the computer that added the song).
    pub id: String,
    /// Other ids this song has been known by (before it was linked).
    pub aliases: Vec<String>,
    /// `None`: the file is outside the music folder.
    pub path: Option<RelativePath>,
    pub file: FileFacts,
    pub info: Info,
    /// 1-5 stars.
    pub rating: Option<u8>,
    /// Names of the user's own tags.
    pub tags: Vec<String>,
    /// Positions on OpenCrate's timeline, as everywhere in its database.
    pub cues: Vec<Cue>,
    pub loops: Vec<Loop>,
    pub grid: Grid,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    pub id: String,
    pub aliases: Vec<String>,
    pub name: String,
    pub is_folder: bool,
    /// Id of the folder it is in; `None` = top level.
    pub parent: Option<String>,
    /// Song ids in order (empty for folders).
    pub songs: Vec<String>,
}

impl Snapshot {
    /// The gzipped JSON that goes to the destination.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let json = serde_json::to_vec(self)?;
        out.write_all(&json)?;
        Ok(out.finish()?)
    }

    /// Read and check a snapshot. One from a newer OpenCrate is refused.
    pub fn decode(bytes: &[u8]) -> Result<Snapshot> {
        let mut json = Vec::new();
        flate2::read::GzDecoder::new(bytes)
            .take(MAX_BYTES + 1)
            .read_to_end(&mut json)?;
        if json.len() as u64 > MAX_BYTES {
            return Err(Error::Invalid("the snapshot is too large".into()));
        }
        // Look at the version first: a newer format may not even fit `Snapshot`.
        #[derive(Deserialize)]
        struct Header {
            format: u32,
        }
        let header: Header = serde_json::from_slice(&json)?;
        if header.format > FORMAT {
            return Err(Error::Unsupported(format!(
                "this library was published by a newer OpenCrate (format {}); please update",
                header.format
            )));
        }
        let snapshot: Snapshot = serde_json::from_slice(&json)?;
        snapshot.check()?;
        Ok(snapshot)
    }

    /// Ids are unique, folders form a tree and ratings are in range.
    fn check(&self) -> Result<()> {
        let damaged = |what: &str| Err(Error::Invalid(format!("damaged snapshot: {what}")));
        let mut seen = HashSet::new();
        for song in &self.songs {
            if song.id.is_empty() || !seen.insert(song.id.as_str()) {
                return damaged("a song id is empty or used twice");
            }
            if song.rating.is_some_and(|r| r > 5) {
                return damaged("a rating above 5");
            }
        }
        let mut lists = BTreeMap::new();
        for list in &self.playlists {
            if list.id.is_empty() || lists.insert(list.id.as_str(), list).is_some() {
                return damaged("a playlist id is empty or used twice");
            }
        }
        for list in &self.playlists {
            let mut parent = list.parent.as_deref();
            let mut steps = 0;
            while let Some(id) = parent {
                let Some(folder) = lists.get(id).filter(|f| f.is_folder) else {
                    return damaged("a playlist is in a folder that isn't there");
                };
                steps += 1;
                if steps > self.playlists.len() {
                    return damaged("folders contain each other");
                }
                parent = folder.parent.as_deref();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gz(json: &str) -> Vec<u8> {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        out.write_all(json.as_bytes()).unwrap();
        out.finish().unwrap()
    }

    #[test]
    fn a_snapshot_survives_the_round_trip() {
        let snapshot = Snapshot {
            format: FORMAT,
            device: "a".into(),
            serial: 3,
            songs: vec![Song {
                id: "s".into(),
                path: Some(RelativePath::new("House/Ünïcode.mp3").unwrap()),
                rating: Some(4),
                ..Song::default()
            }],
            playlists: vec![Playlist {
                id: "p".into(),
                name: "Friday".into(),
                songs: vec!["s".into()],
                ..Playlist::default()
            }],
            ..Snapshot::default()
        };
        let back = Snapshot::decode(&snapshot.encode().unwrap()).unwrap();
        assert_eq!(back, snapshot);
    }

    #[test]
    fn newer_damaged_and_escaping_snapshots_are_refused() {
        let newer = gz(r#"{"format": 2, "songs": "something else"}"#);
        assert!(matches!(
            Snapshot::decode(&newer),
            Err(Error::Unsupported(_))
        ));
        for bad in [
            r#"{"format":1,"songs":[{"id":"a"},{"id":"a"}]}"#,
            r#"{"format":1,"songs":[{"id":"a","rating":9}]}"#,
            r#"{"format":1,"songs":[{"id":"a","path":"../../etc/passwd"}]}"#,
            r#"{"format":1,"playlists":[{"id":"a","is_folder":true,"parent":"a"}]}"#,
            r#"{"format":1,"playlists":[{"id":"a","parent":"gone"}]}"#,
        ] {
            assert!(Snapshot::decode(&gz(bad)).is_err(), "{bad}");
        }
        assert!(Snapshot::decode(b"not gzip").is_err());
    }
}
