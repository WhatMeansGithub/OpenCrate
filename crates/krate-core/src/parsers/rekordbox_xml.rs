//! Rekordbox XML export (`rekordbox.xml`) reader.
//!
//! Format reference: <https://rekordbox.com/en/support/developer/> ("XML
//! format list"). Summary of what we read:
//!
//! ```text
//! DJ_PLAYLISTS
//! ├─ COLLECTION
//! │  └─ TRACK TrackID Name Artist ... Location="file://localhost/..."
//! │     ├─ TEMPO Inizio(s) Bpm Metro="4/4" Battito    (beatgrid anchor)
//! │     └─ POSITION_MARK Type Start(s) [End(s)] Num [Red Green Blue]
//! └─ PLAYLISTS
//!    └─ NODE Type=0 (folder, the first one is "ROOT")
//!       └─ NODE Type=1 (playlist) KeyType=0|1
//!          └─ TRACK Key   (a TrackID if KeyType=0, a Location if 1)
//! ```
//!
//! The file is streamed with `quick-xml` rather than loaded into a DOM, so
//! memory use stays proportional to the parsed result, not the XML size.
//! The file is only ever opened for reading.
//!
//! We parse with `quick-xml` directly rather than through `rbox`: XML is
//! simple enough, and `rbox` is GPL-3.0 (see CLAUDE.md, "Open decisions").

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::model::{BeatMarker, Cue, Loop, ParsedLibrary, PlaylistNode, Rgb, Track};
use crate::{Error, Result};

/// Parse a Rekordbox XML file.
pub fn parse_file(path: &Path) -> Result<ParsedLibrary> {
    if !path.is_file() {
        return Err(Error::NotFound(path.to_path_buf()));
    }
    // `File::open` opens read-only.
    let file = File::open(path)?;
    let reader = Reader::from_reader(BufReader::new(file));
    parse(reader)
}

/// Parse Rekordbox XML from a string (used by tests).
pub fn parse_str(xml: &str) -> Result<ParsedLibrary> {
    parse(Reader::from_str(xml))
}

/// A playlist tree node that is still being read. Playlists hold the raw
/// keys from the XML until the whole file is read; they're resolved to
/// track indexes at the end (PLAYLISTS normally comes after COLLECTION,
/// but nothing in the format guarantees that).
enum PendingNode {
    Folder {
        name: String,
        children: Vec<PendingNode>,
    },
    Playlist {
        name: String,
        keys_are_locations: bool,
        keys: Vec<String>,
    },
}

/// `R: BufRead` is a generic parameter: this function works with any
/// buffered reader (a file, or an in-memory string for tests), and the
/// compiler generates a specialised copy for each - no runtime cost.
fn parse<R: std::io::BufRead>(mut reader: Reader<R>) -> Result<ParsedLibrary> {
    let mut tracks: Vec<(String, Track)> = Vec::new();
    // Stack of open NODE elements; index 0 is ROOT once we're inside it.
    let mut node_stack: Vec<PendingNode> = Vec::new();
    let mut roots: Vec<PendingNode> = Vec::new();
    let mut in_collection = false;
    let mut in_playlists = false;
    let mut saw_root_element = false;
    // The collection TRACK we're currently inside (it has child elements).
    let mut open_track: Option<(String, Track)> = None;

    let mut buf = Vec::new();
    loop {
        // `read_event_into` reuses `buf` for each event, so we don't
        // allocate per element.
        let event = reader.read_event_into(&mut buf)?;
        // `Empty` is a self-closing tag like `<TRACK .../>`; it has no
        // matching `End` event, so we track that to know when to "close".
        let (element, self_closing) = match &event {
            Event::Start(e) => (Some(e), false),
            Event::Empty(e) => (Some(e), true),
            _ => (None, false),
        };

        if let Some(e) = element {
            match e.name().as_ref() {
                "DJ_PLAYLISTS" => saw_root_element = true,
                "COLLECTION" => in_collection = !self_closing,
                "PLAYLISTS" => in_playlists = !self_closing,
                "TRACK" if in_collection => {
                    let parsed = read_collection_track(e)?;
                    if self_closing {
                        tracks.push(parsed);
                    } else {
                        open_track = Some(parsed);
                    }
                }
                "TEMPO" => {
                    if let Some((_, track)) = open_track.as_mut()
                        && let Some(marker) = read_tempo(e)?
                    {
                        track.beatgrid.push(marker);
                    }
                }
                "POSITION_MARK" => {
                    if let Some((_, track)) = open_track.as_mut() {
                        read_position_mark(e, track)?;
                    }
                }
                "NODE" if in_playlists => {
                    let node = read_node(e)?;
                    if self_closing {
                        attach_node(node, &mut node_stack, &mut roots);
                    } else {
                        node_stack.push(node);
                    }
                }
                "TRACK" if in_playlists => {
                    if let Some(PendingNode::Playlist { keys, .. }) = node_stack.last_mut()
                        && let Some(key) = attr(e, "Key")?
                    {
                        keys.push(key);
                    }
                }
                _ => {}
            }
        }

        match &event {
            Event::End(e) => match e.name().as_ref() {
                "COLLECTION" => in_collection = false,
                "PLAYLISTS" => in_playlists = false,
                "TRACK" => {
                    if let Some(mut t) = open_track.take() {
                        crate::model::fit_marker_tempos(&mut t.1.beatgrid);
                        tracks.push(t);
                    }
                }
                "NODE" => {
                    if let Some(node) = node_stack.pop() {
                        attach_node(node, &mut node_stack, &mut roots);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    if !saw_root_element {
        return Err(Error::Unsupported(
            "not a Rekordbox XML file (no DJ_PLAYLISTS element)".into(),
        ));
    }

    // Build lookup tables from both key styles to track index.
    let by_id: HashMap<&str, usize> = tracks
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (id.as_str(), i))
        .collect();
    let by_location: HashMap<&str, usize> = tracks
        .iter()
        .enumerate()
        .map(|(i, (_, t))| (t.location.as_str(), i))
        .collect();

    // Rekordbox wraps everything in a single folder named ROOT; drop it.
    let top_level = match roots.pop() {
        Some(PendingNode::Folder { children, .. }) if roots.is_empty() => children,
        Some(other) => {
            roots.push(other);
            roots
        }
        None => Vec::new(),
    };
    let playlists = top_level
        .into_iter()
        .map(|n| resolve_node(n, &by_id, &by_location))
        .collect();

    Ok(ParsedLibrary { tracks, playlists })
}

/// Put a finished node into its parent folder, or into `roots`.
fn attach_node(node: PendingNode, stack: &mut [PendingNode], roots: &mut Vec<PendingNode>) {
    match stack.last_mut() {
        Some(PendingNode::Folder { children, .. }) => children.push(node),
        // A NODE nested inside a playlist isn't valid; keep it at top level
        // rather than silently losing it.
        Some(PendingNode::Playlist { .. }) | None => roots.push(node),
    }
}

/// Turn raw keys into track indexes. Keys that point at no track (which
/// Rekordbox exports occasionally contain) are skipped.
fn resolve_node(
    node: PendingNode,
    by_id: &HashMap<&str, usize>,
    by_location: &HashMap<&str, usize>,
) -> PlaylistNode {
    match node {
        PendingNode::Folder { name, children } => PlaylistNode::Folder {
            name,
            children: children
                .into_iter()
                .map(|c| resolve_node(c, by_id, by_location))
                .collect(),
        },
        PendingNode::Playlist {
            name,
            keys_are_locations,
            keys,
        } => {
            let tracks = keys
                .iter()
                .filter_map(|k| {
                    if keys_are_locations {
                        by_location.get(location_to_path(k).as_str()).copied()
                    } else {
                        by_id.get(k.as_str()).copied()
                    }
                })
                .collect();
            PlaylistNode::Playlist { name, tracks }
        }
    }
}

fn read_collection_track(e: &BytesStart) -> Result<(String, Track)> {
    let mut id = String::new();
    let mut t = Track::default();
    for a in e.attributes() {
        let a = a.map_err(quick_xml::Error::from)?;
        let value = a.normalized_value(XmlVersion::Explicit1_0)?.into_owned();
        match a.key.as_ref() {
            "TrackID" => id = value,
            "Name" => t.title = value,
            "Artist" => t.artist = value,
            "Album" => t.album = value,
            "Genre" => t.genre = value,
            "Label" => t.label = value,
            "Remixer" => t.remixer = value,
            "Comments" => t.comment = value,
            "Kind" => t.file_kind = value,
            "Location" => t.location = location_to_path(&value),
            // TotalTime is whole seconds.
            "TotalTime" => t.duration_ms = positive(&value).map(|s| s * 1000.0),
            "AverageBpm" => t.bpm = positive(&value),
            "Tonality" => t.musical_key = non_empty(value),
            "Year" => t.year = value.parse().ok().filter(|y| *y > 0),
            // 0, 51, 102, 153, 204, 255 → 0..=5 stars.
            "Rating" => {
                t.rating = value
                    .parse::<u32>()
                    .ok()
                    .map(|r| (r.min(255) as f64 / 51.0).round() as u8)
            }
            "PlayCount" => t.play_count = value.parse().ok(),
            "BitRate" => t.bitrate_kbps = value.parse().ok().filter(|b| *b > 0),
            "SampleRate" => t.sample_rate_hz = value.parse().ok().filter(|s| *s > 0),
            "Size" => t.file_size_bytes = value.parse().ok().filter(|s| *s > 0),
            "DateAdded" => t.date_added = non_empty(value),
            _ => {}
        }
    }
    if id.is_empty() {
        return Err(Error::Unsupported("TRACK without TrackID".into()));
    }
    Ok((id, t))
}

fn read_tempo(e: &BytesStart) -> Result<Option<BeatMarker>> {
    let (Some(start), Some(bpm)) = (attr_f64(e, "Inizio")?, attr_f64(e, "Bpm")?) else {
        return Ok(None);
    };
    // "4/4" → 4. Anything unparsable falls back to 4/4, which is what
    // virtually all DJ music uses.
    let beats_per_bar = attr(e, "Metro")?
        .and_then(|m| m.split('/').next().and_then(|n| n.parse().ok()))
        .unwrap_or(4);
    let beat_number = attr(e, "Battito")?
        .and_then(|b| b.parse().ok())
        .unwrap_or(1);
    Ok(Some(BeatMarker {
        position_ms: start * 1000.0,
        bpm,
        beats_per_bar,
        beat_number,
    }))
}

fn read_position_mark(e: &BytesStart, track: &mut Track) -> Result<()> {
    let Some(start) = attr_f64(e, "Start")? else {
        return Ok(());
    };
    let name = attr(e, "Name")?.unwrap_or_default();
    // Num = -1 → memory cue/loop; 0..7 → hot cue A..H.
    let slot = attr(e, "Num")?
        .and_then(|n| n.parse::<i32>().ok())
        .and_then(|n| u8::try_from(n).ok());
    let color = match (
        attr(e, "Red")?.and_then(|v| v.parse().ok()),
        attr(e, "Green")?.and_then(|v| v.parse().ok()),
        attr(e, "Blue")?.and_then(|v| v.parse().ok()),
    ) {
        (Some(r), Some(g), Some(b)) => Some(Rgb { r, g, b }),
        _ => None,
    };
    // Type: 0 cue, 1 fade-in, 2 fade-out, 3 load, 4 loop.
    let is_loop = attr(e, "Type")?.as_deref() == Some("4");
    match (is_loop, attr_f64(e, "End")?) {
        (true, Some(end)) => track.loops.push(Loop {
            slot,
            start_ms: start * 1000.0,
            end_ms: end * 1000.0,
            name,
            color,
        }),
        _ => track.cues.push(Cue {
            slot,
            position_ms: start * 1000.0,
            name,
            color,
        }),
    }
    Ok(())
}

fn read_node(e: &BytesStart) -> Result<PendingNode> {
    let name = attr(e, "Name")?.unwrap_or_default();
    Ok(if attr(e, "Type")?.as_deref() == Some("1") {
        PendingNode::Playlist {
            name,
            keys_are_locations: attr(e, "KeyType")?.as_deref() == Some("1"),
            keys: Vec::new(),
        }
    } else {
        PendingNode::Folder {
            name,
            children: Vec::new(),
        }
    })
}

/// Read one attribute, unescaping XML entities (`&amp;` → `&`).
fn attr(e: &BytesStart, key: &str) -> Result<Option<String>> {
    match e.try_get_attribute(key).map_err(quick_xml::Error::from)? {
        Some(a) => Ok(Some(
            a.normalized_value(XmlVersion::Explicit1_0)?.into_owned(),
        )),
        None => Ok(None),
    }
}

fn attr_f64(e: &BytesStart, key: &str) -> Result<Option<f64>> {
    Ok(attr(e, key)?.and_then(|v| v.parse().ok()))
}

fn positive(s: &str) -> Option<f64> {
    s.parse::<f64>().ok().filter(|v| *v > 0.0)
}

fn non_empty(s: String) -> Option<String> {
    if s.is_empty() { None } else { Some(s) }
}

/// `file://localhost/Users/me/My%20Track.mp3` → `/Users/me/My Track.mp3`
/// `file://localhost/C:/Music/x.mp3`         → `C:/Music/x.mp3`
fn location_to_path(url: &str) -> String {
    let rest = url
        .strip_prefix("file://localhost")
        .or_else(|| url.strip_prefix("file://"))
        .unwrap_or(url);
    let decoded = percent_encoding::percent_decode_str(rest)
        .decode_utf8_lossy()
        .into_owned();
    // Windows paths come through as "/C:/..."; drop the leading slash.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        decoded[1..].to_string()
    } else {
        decoded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0">
  <PRODUCT Name="rekordbox" Version="6.8.7" Company="AlphaTheta"/>
  <COLLECTION Entries="2">
    <TRACK TrackID="1" Name="Rock &amp; Roll" Artist="A" TotalTime="300"
           AverageBpm="0.00" Rating="204" Year="0" Tonality="8A"
           Location="file://localhost/Users/me/My%20Music/r%26r.mp3"/>
    <TRACK TrackID="2" Name="Two" AverageBpm="128.00" TotalTime="200"
           Location="file://localhost/C:/Music/two.wav">
      <TEMPO Inizio="0.025" Bpm="128.00" Metro="4/4" Battito="1"/>
      <POSITION_MARK Name="Drop" Type="0" Start="71.087" Num="0" Red="40" Green="226" Blue="20"/>
      <POSITION_MARK Name="" Type="0" Start="10" Num="-1"/>
      <POSITION_MARK Name="L" Type="4" Start="1.5" End="3.5" Num="-1"/>
    </TRACK>
  </COLLECTION>
  <PLAYLISTS>
    <NODE Type="0" Name="ROOT" Count="2">
      <NODE Name="Set" Type="1" KeyType="0" Entries="3">
        <TRACK Key="2"/>
        <TRACK Key="1"/>
        <TRACK Key="999"/>
      </NODE>
      <NODE Name="Folder" Type="0" Count="1">
        <NODE Name="ByPath" Type="1" KeyType="1" Entries="1">
          <TRACK Key="file://localhost/C:/Music/two.wav"/>
        </NODE>
      </NODE>
    </NODE>
  </PLAYLISTS>
</DJ_PLAYLISTS>"#;

    #[test]
    fn parses_tracks() {
        let lib = parse_str(SAMPLE).unwrap();
        assert_eq!(lib.tracks.len(), 2);

        let (id, t) = &lib.tracks[0];
        assert_eq!(id, "1");
        assert_eq!(t.title, "Rock & Roll");
        assert_eq!(t.location, "/Users/me/My Music/r&r.mp3");
        assert_eq!(t.duration_ms, Some(300_000.0));
        assert_eq!(t.bpm, None, "0.00 BPM means not analysed");
        assert_eq!(t.rating, Some(4));
        assert_eq!(t.year, None);
        assert_eq!(t.musical_key.as_deref(), Some("8A"));

        let (_, t) = &lib.tracks[1];
        assert_eq!(t.location, "C:/Music/two.wav");
        assert_eq!(t.bpm, Some(128.0));
    }

    #[test]
    fn parses_cues_loops_and_beatgrid() {
        let lib = parse_str(SAMPLE).unwrap();
        let t = &lib.tracks[1].1;

        assert_eq!(t.beatgrid.len(), 1);
        assert_eq!(t.beatgrid[0].position_ms, 25.0);
        assert_eq!(t.beatgrid[0].beats_per_bar, 4);

        assert_eq!(t.cues.len(), 2);
        assert_eq!(t.cues[0].slot, Some(0));
        assert_eq!(t.cues[0].name, "Drop");
        assert_eq!(
            t.cues[0].color,
            Some(Rgb {
                r: 40,
                g: 226,
                b: 20
            })
        );
        assert_eq!(t.cues[1].slot, None);

        assert_eq!(t.loops.len(), 1);
        assert_eq!((t.loops[0].start_ms, t.loops[0].end_ms), (1500.0, 3500.0));
    }

    #[test]
    fn parses_playlist_tree_and_skips_dangling_keys() {
        let lib = parse_str(SAMPLE).unwrap();
        assert_eq!(
            lib.playlists,
            vec![
                PlaylistNode::Playlist {
                    name: "Set".into(),
                    tracks: vec![1, 0],
                },
                PlaylistNode::Folder {
                    name: "Folder".into(),
                    children: vec![PlaylistNode::Playlist {
                        name: "ByPath".into(),
                        tracks: vec![1],
                    }],
                },
            ]
        );
    }

    #[test]
    fn rejects_non_rekordbox_xml() {
        assert!(matches!(parse_str("<foo/>"), Err(Error::Unsupported(_))));
    }
}
