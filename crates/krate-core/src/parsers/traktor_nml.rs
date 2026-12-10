//! Traktor collection (`collection.nml`) reader.
//!
//! NML is XML. What we read (Traktor Pro 3 / 4):
//!
//! ```text
//! NML
//! ├─ COLLECTION
//! │  └─ ENTRY TITLE ARTIST
//! │     ├─ LOCATION VOLUME DIR FILE      (DIR uses "/:" between folders)
//! │     ├─ ALBUM TITLE
//! │     ├─ INFO BITRATE GENRE LABEL COMMENT REMIXER PLAYCOUNT PLAYTIME_FLOAT
//! │     │       RANKING(0-255) IMPORT_DATE FILESIZE(KB) KEY
//! │     ├─ TEMPO BPM
//! │     ├─ MUSICAL_KEY VALUE (0-23)
//! │     └─ CUE_V2 NAME TYPE START(ms) LEN(ms) HOTCUE(-1 = none)
//! └─ PLAYLISTS
//!    └─ NODE TYPE=FOLDER|PLAYLIST NAME   (the first one is "$ROOT")
//!       └─ SUBNODES → NODE ...  /  PLAYLIST → ENTRY → PRIMARYKEY KEY
//! ```
//!
//! A track's playlist key is its `VOLUME` + `DIR` + `FILE` written together,
//! so tracks are matched to playlist entries by that string.
//!
//! The file is streamed with `quick-xml` and only ever opened for reading.
//! Traktor has no memory cues, so a cue without a hot cue number becomes a
//! memory cue. Its grid is one constant tempo (the `AutoGrid` cue marks the
//! first beat). Cue colours (Traktor 4's `#RRGGBB`) are read; loops' on/off
//! state and Traktor's stripe data aren't.
//!
//! Not yet measured on real files: whether Traktor's MP3 cue positions need
//! the same offset as Rekordbox ↔ Engine DJ (`audio::mp3`). Positions are
//! stored as Traktor gives them.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::model::{BeatMarker, Cue, Loop, ParsedLibrary, PlaylistNode, Rgb, Track};
use crate::{Error, Result};

/// True if Traktor is running on this computer. Traktor rewrites
/// `collection.nml` when it quits, so OpenCrate never writes it then.
pub fn is_traktor_running() -> bool {
    crate::apps::running().traktor
}

/// The collection of the newest Traktor version on this computer
/// (`Documents/Native Instruments/Traktor x.y.z/collection.nml`).
pub fn detect() -> Option<PathBuf> {
    native_instruments_dirs()
        .iter()
        .filter_map(|dir| newest_collection(dir))
        // Two Documents folders (OneDrive): the one used last.
        .max_by_key(|nml| nml.metadata().and_then(|m| m.modified()).ok())
}

/// The folder a file dialog for a Traktor collection should open in: the
/// newest version's, else wherever Native Instruments would put it.
pub fn default_folder() -> Option<PathBuf> {
    if let Some(nml) = detect() {
        return nml.parent().map(Path::to_path_buf);
    }
    let dirs = native_instruments_dirs();
    let existing = dirs.iter().find(|d| d.is_dir()).cloned();
    existing.or_else(|| {
        let documents = dirs.first()?.parent()?;
        documents.is_dir().then(|| documents.to_path_buf())
    })
}

fn native_instruments_dirs() -> Vec<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let Some(home) = std::env::var_os(var).map(PathBuf::from) else {
        return Vec::new();
    };
    let mut dirs = vec![home.join("Documents/Native Instruments")];
    // Windows often moves Documents into OneDrive.
    if cfg!(windows) {
        dirs.push(home.join("OneDrive/Documents/Native Instruments"));
    }
    dirs
}

fn newest_collection(native_instruments: &Path) -> Option<PathBuf> {
    std::fs::read_dir(native_instruments)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            // "Traktor 4.4.1" → [4, 4, 1], so 4.10 sorts after 4.9.
            let version: Vec<u32> = name
                .strip_prefix("Traktor ")?
                .split('.')
                .map(|part| part.parse().ok())
                .collect::<Option<_>>()?;
            let nml = entry.path().join("collection.nml");
            nml.is_file().then_some((version, nml))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, nml)| nml)
}

/// Parse a Traktor `collection.nml`.
pub fn parse_file(path: &Path) -> Result<ParsedLibrary> {
    if !path.is_file() {
        return Err(Error::NotFound(path.to_path_buf()));
    }
    let file = File::open(path)?;
    parse(Reader::from_reader(BufReader::new(file)))
}

/// Parse NML from a string (used by tests).
pub fn parse_str(xml: &str) -> Result<ParsedLibrary> {
    parse(Reader::from_str(xml))
}

/// A playlist tree node still being read; entries hold raw keys until the
/// whole file is read.
enum PendingNode {
    Folder {
        name: String,
        children: Vec<PendingNode>,
    },
    Playlist {
        name: String,
        keys: Vec<String>,
    },
    /// A smart list: only its search rule is stored, so it's left out.
    Smartlist,
}

/// The track being read, plus what only the end of the entry can settle.
struct OpenEntry {
    key: String,
    track: Track,
    /// Grid markers (grid cues): start in ms and the BPM given inside the
    /// cue (Traktor 4), if any.
    grid: Vec<(f64, Option<f64>)>,
    volume: String,
    dir: String,
    file: String,
}

fn parse<R: std::io::BufRead>(mut reader: Reader<R>) -> Result<ParsedLibrary> {
    let mut tracks: Vec<(String, Track)> = Vec::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut in_collection = false;
    let mut in_playlists = false;
    let mut saw_root_element = false;
    let mut open: Option<OpenEntry> = None;
    // Open NODE elements, and whether each one's children are playlist
    // entries (`PLAYLIST` seen) or sub-nodes.
    let mut node_stack: Vec<PendingNode> = Vec::new();
    let mut roots: Vec<PendingNode> = Vec::new();
    // Entries nested inside a playlist's PLAYLIST element.
    let mut in_playlist_body = false;

    let mut buf = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buf)?;
        let (element, self_closing) = match &event {
            Event::Start(e) => (Some(e), false),
            Event::Empty(e) => (Some(e), true),
            _ => (None, false),
        };

        if let Some(e) = element {
            match e.name().as_ref() {
                "NML" => saw_root_element = true,
                "COLLECTION" => in_collection = !self_closing,
                "PLAYLISTS" => in_playlists = !self_closing,
                "ENTRY" if in_collection => {
                    let entry = read_entry(e)?;
                    if self_closing {
                        finish_entry(entry, &mut tracks, &mut by_key);
                    } else {
                        open = Some(entry);
                    }
                }
                "LOCATION" if open.is_some() => {
                    if let Some(o) = open.as_mut() {
                        o.volume = attr(e, "VOLUME")?.unwrap_or_default();
                        o.dir = attr(e, "DIR")?.unwrap_or_default();
                        o.file = attr(e, "FILE")?.unwrap_or_default();
                    }
                }
                "ALBUM" if open.is_some() => {
                    if let Some(o) = open.as_mut() {
                        o.track.album = attr(e, "TITLE")?.unwrap_or_default();
                    }
                }
                "INFO" if open.is_some() => {
                    if let Some(o) = open.as_mut() {
                        read_info(e, &mut o.track)?;
                    }
                }
                "TEMPO" if open.is_some() => {
                    if let Some(o) = open.as_mut() {
                        o.track.bpm = attr_f64(e, "BPM")?.filter(|b| *b > 0.0);
                    }
                }
                "MUSICAL_KEY" if open.is_some() => {
                    if let Some(o) = open.as_mut() {
                        o.track.musical_key = attr(e, "VALUE")?
                            .and_then(|v| v.parse::<usize>().ok())
                            .and_then(key_name);
                    }
                }
                // Traktor 4 puts a grid marker's BPM inside its cue.
                "GRID" if open.is_some() => {
                    if let Some(marker) = open.as_mut().and_then(|o| o.grid.last_mut()) {
                        marker.1 = attr_f64(e, "BPM")?.filter(|b| *b > 0.0);
                    }
                }
                "CUE_V2" if open.is_some() => {
                    if let Some(o) = open.as_mut() {
                        read_cue(e, o)?;
                    }
                }
                "NODE" if in_playlists => {
                    let node = read_node(e)?;
                    in_playlist_body = false;
                    if self_closing {
                        attach_node(node, &mut node_stack, &mut roots);
                    } else {
                        node_stack.push(node);
                    }
                }
                "PLAYLIST" if in_playlists => in_playlist_body = !self_closing,
                "PRIMARYKEY" if in_playlists && in_playlist_body => {
                    if let Some(PendingNode::Playlist { keys, .. }) = node_stack.last_mut()
                        && let Some(key) = attr(e, "KEY")?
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
                "PLAYLIST" => in_playlist_body = false,
                "ENTRY" => {
                    if let Some(entry) = open.take() {
                        finish_entry(entry, &mut tracks, &mut by_key);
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
            "not a Traktor collection (no NML element)".into(),
        ));
    }

    // Traktor wraps everything in a folder called "$ROOT"; drop it.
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
        .filter_map(|n| resolve_node(n, &by_key))
        .collect();

    Ok(ParsedLibrary { tracks, playlists })
}

/// Settle a finished collection entry: path, grid, then store it.
fn finish_entry(
    mut entry: OpenEntry,
    tracks: &mut Vec<(String, Track)>,
    by_key: &mut HashMap<String, usize>,
) {
    entry.track.location = path_of(&entry.volume, &entry.dir, &entry.file);
    entry.grid.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (start, own_bpm) in &entry.grid {
        if let Some(bpm) = own_bpm.or(entry.track.bpm) {
            entry.track.beatgrid.push(BeatMarker {
                position_ms: *start,
                bpm,
                beats_per_bar: 4,
                beat_number: 1,
            });
        }
    }
    // A collection without TEMPO elements: take the grid's tempo.
    if entry.track.bpm.is_none() {
        entry.track.bpm = entry.track.beatgrid.first().map(|m| m.bpm);
    }
    // The playlist key is volume + dir + file, concatenated.
    entry.key = format!("{}{}{}", entry.volume, entry.dir, entry.file);
    let index = tracks.len();
    by_key.insert(entry.key.clone(), index);
    // Traktor has no track ids; the key is the identity a re-import sees.
    tracks.push((entry.key, entry.track));
}

fn read_entry(e: &BytesStart) -> Result<OpenEntry> {
    let track = Track {
        title: attr(e, "TITLE")?.unwrap_or_default(),
        artist: attr(e, "ARTIST")?.unwrap_or_default(),
        ..Track::default()
    };
    Ok(OpenEntry {
        key: String::new(),
        track,
        grid: Vec::new(),
        volume: String::new(),
        dir: String::new(),
        file: String::new(),
    })
}

fn read_info(e: &BytesStart, t: &mut Track) -> Result<()> {
    let text = |k: &str| attr(e, k).map(|v| v.unwrap_or_default());
    t.genre = text("GENRE")?;
    t.label = text("LABEL")?;
    t.comment = text("COMMENT")?;
    t.remixer = text("REMIXER")?;
    // 0, 51, 102, 153, 204, 255 → 0..=5 stars.
    t.rating = attr(e, "RANKING")?
        .and_then(|r| r.parse::<u32>().ok())
        .map(|r| (r.min(255) as f64 / 51.0).round() as u8)
        .filter(|r| *r > 0);
    t.play_count = attr(e, "PLAYCOUNT")?.and_then(|v| v.parse().ok());
    // BITRATE is bits per second.
    t.bitrate_kbps = attr(e, "BITRATE")?
        .and_then(|v| v.parse::<u32>().ok())
        .map(|b| b / 1000)
        .filter(|b| *b > 0);
    // FILESIZE is in units of 1024 bytes.
    t.file_size_bytes = attr(e, "FILESIZE")?
        .and_then(|v| v.parse::<u64>().ok())
        .map(|kb| kb * 1024)
        .filter(|b| *b > 0);
    t.duration_ms = attr_f64(e, "PLAYTIME_FLOAT")?
        .or(attr_f64(e, "PLAYTIME")?)
        .filter(|s| *s > 0.0)
        .map(|s| s * 1000.0);
    t.date_added = attr(e, "IMPORT_DATE")?.and_then(|d| iso_date(&d));
    t.year = attr(e, "RELEASE_DATE")?
        .and_then(|d| d.split('/').next().and_then(|y| y.parse::<i32>().ok()))
        .filter(|y| *y > 0);
    // Without MUSICAL_KEY, fall back to the text key (only if it's there).
    if t.musical_key.is_none() {
        t.musical_key = attr(e, "KEY")?.filter(|k| !k.is_empty());
    }
    Ok(())
}

/// A `CUE_V2`: type 0 cue, 1 fade-in, 2 fade-out, 3 load, 4 grid, 5 loop.
/// `HOTCUE` is -1 for a cue that isn't on a pad.
fn read_cue(e: &BytesStart, o: &mut OpenEntry) -> Result<()> {
    let Some(start) = attr_f64(e, "START")? else {
        return Ok(());
    };
    let kind = attr(e, "TYPE")?.unwrap_or_default();
    let mut name = attr(e, "NAME")?.unwrap_or_default();
    // Traktor's placeholder for a cue without a name.
    if name == "n.n." {
        name.clear();
    }
    let slot = attr(e, "HOTCUE")?
        .and_then(|n| n.parse::<i32>().ok())
        .and_then(|n| u8::try_from(n).ok());
    let color = attr(e, "COLOR")?.and_then(|c| hex_color(&c));
    match kind.as_str() {
        // The grid's first beat; not a cue the DJ made.
        "4" => o.grid.push((start, None)),
        // Fade-in, fade-out and load markers are Traktor's own cue types.
        // On a pad the DJ put them there, so they come in as hot cues named
        // after their type; off a pad they are left out.
        "1" | "2" | "3" => {
            if slot.is_some() {
                if name.is_empty() {
                    name = match kind.as_str() {
                        "1" => "Fade in",
                        "2" => "Fade out",
                        _ => "Load",
                    }
                    .into();
                }
                o.track.cues.push(Cue {
                    slot,
                    position_ms: start,
                    name,
                    color,
                });
            }
        }
        "5" => {
            let len = attr_f64(e, "LEN")?.unwrap_or(0.0);
            if len > 0.0 {
                o.track.loops.push(Loop {
                    slot,
                    start_ms: start,
                    end_ms: start + len,
                    name,
                    color,
                });
            }
        }
        _ => o.track.cues.push(Cue {
            slot,
            position_ms: start,
            name,
            color,
        }),
    }
    Ok(())
}

fn read_node(e: &BytesStart) -> Result<PendingNode> {
    let name = attr(e, "NAME")?.unwrap_or_default();
    Ok(match attr(e, "TYPE")?.as_deref() {
        Some("PLAYLIST") => PendingNode::Playlist {
            name,
            keys: Vec::new(),
        },
        Some("SMARTLIST") => PendingNode::Smartlist,
        _ => PendingNode::Folder {
            name,
            children: Vec::new(),
        },
    })
}

fn attach_node(node: PendingNode, stack: &mut [PendingNode], roots: &mut Vec<PendingNode>) {
    match stack.last_mut() {
        Some(PendingNode::Folder { children, .. }) => children.push(node),
        Some(PendingNode::Playlist { .. } | PendingNode::Smartlist) | None => roots.push(node),
    }
}

/// Keys that match no track are skipped (Traktor lists tracks that were
/// removed from the collection). Traktor's own `_LOOPS` and `_RECORDINGS`
/// lists are left out.
fn resolve_node(node: PendingNode, by_key: &HashMap<String, usize>) -> Option<PlaylistNode> {
    match node {
        PendingNode::Folder { name, children } => Some(PlaylistNode::Folder {
            name,
            children: children
                .into_iter()
                .filter_map(|c| resolve_node(c, by_key))
                .collect(),
        }),
        PendingNode::Playlist { name, keys } => {
            if name == "_LOOPS" || name == "_RECORDINGS" {
                return None;
            }
            let tracks = keys.iter().filter_map(|k| by_key.get(k).copied()).collect();
            Some(PlaylistNode::Playlist { name, tracks })
        }
        PendingNode::Smartlist => None,
    }
}

/// Traktor's path pieces → a normal path. `DIR` separates folders with
/// "/:". A Windows volume is a drive ("C:"); on a Mac the volume is the
/// disk's name: an external disk lives under `/Volumes`, the startup disk
/// is the root.
pub(crate) fn path_of(volume: &str, dir: &str, file: &str) -> String {
    let folders = dir.replace("/:", "/");
    let is_drive = volume.len() == 2 && volume.ends_with(':');
    if is_drive {
        return format!("{volume}{folders}{file}");
    }
    // On a Mac the startup disk also shows up in /Volumes, as a link to "/".
    let mounted = Path::new("/Volumes").join(volume);
    let on_external_disk = !volume.is_empty()
        && mounted
            .canonicalize()
            .is_ok_and(|real| real != Path::new("/"));
    if on_external_disk {
        format!("/Volumes/{volume}{folders}{file}")
    } else {
        format!("{folders}{file}")
    }
}

/// Traktor's key number: 0-11 major from C, 12-23 minor from C.
fn key_name(value: usize) -> Option<String> {
    const MAJOR: [&str; 12] = [
        "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
    ];
    const MINOR: [&str; 12] = [
        "Cm", "C#m", "Dm", "Ebm", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "Bbm", "Bm",
    ];
    match value {
        0..=11 => Some(MAJOR[value].to_string()),
        12..=23 => Some(MINOR[value - 12].to_string()),
        _ => None,
    }
}

/// Traktor 4's `#RRGGBB`.
fn hex_color(s: &str) -> Option<Rgb> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(Rgb {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    })
}

/// `2020/1/2` → `2020-01-02`.
fn iso_date(s: &str) -> Option<String> {
    let mut parts = s.split('/');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    (y > 0 && (1..=12).contains(&m) && (1..=31).contains(&d))
        .then(|| format!("{y:04}-{m:02}-{d:02}"))
}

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

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="19"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor"></HEAD>
<COLLECTION ENTRIES="2">
<ENTRY MODIFIED_DATE="2024/5/1" TITLE="Rock &amp; Roll" ARTIST="A">
<LOCATION DIR="/:Users/:me/:Music/:" FILE="r.mp3" VOLUME="C:" VOLUMEID="x"></LOCATION>
<ALBUM TITLE="Alb"></ALBUM>
<INFO BITRATE="320000" GENRE="House" LABEL="L" COMMENT="hi" REMIXER="R" PLAYCOUNT="3" PLAYTIME_FLOAT="300.5" RANKING="204" IMPORT_DATE="2020/1/2" RELEASE_DATE="2019/3/4" FILESIZE="7000"></INFO>
<TEMPO BPM="128.000000" BPM_QUALITY="100.000000"></TEMPO>
<MUSICAL_KEY VALUE="21"></MUSICAL_KEY>
<CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="25.5" LEN="0" REPEATS="-1" HOTCUE="0"></CUE_V2>
<CUE_V2 NAME="Drop" DISPL_ORDER="0" TYPE="0" START="71087.5" LEN="0" REPEATS="-1" HOTCUE="1" COLOR="#FF8000"></CUE_V2>
<CUE_V2 NAME="n.n." DISPL_ORDER="0" TYPE="0" START="10000" LEN="0" REPEATS="-1" HOTCUE="-1"></CUE_V2>
<CUE_V2 NAME="L" DISPL_ORDER="0" TYPE="5" START="1500" LEN="2000" REPEATS="-1" HOTCUE="2"></CUE_V2>
<CUE_V2 NAME="Load" DISPL_ORDER="0" TYPE="3" START="0" LEN="0" REPEATS="-1" HOTCUE="-1"></CUE_V2>
</ENTRY>
<ENTRY TITLE="Two" ARTIST="B">
<LOCATION DIR="/:Users/:me/:Music/:" FILE="two.wav" VOLUME="C:"></LOCATION>
<INFO RANKING="0" PLAYTIME="200"></INFO>
</ENTRY>
</COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="3">
<NODE TYPE="PLAYLIST" NAME="Set"><PLAYLIST ENTRIES="3" TYPE="LIST" UUID="u">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:Users/:me/:Music/:two.wav"></PRIMARYKEY></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:Users/:me/:Music/:r.mp3"></PRIMARYKEY></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:gone.mp3"></PRIMARYKEY></ENTRY>
</PLAYLIST></NODE>
<NODE TYPE="FOLDER" NAME="Folder"><SUBNODES COUNT="1">
<NODE TYPE="PLAYLIST" NAME="Inner"><PLAYLIST ENTRIES="1" TYPE="LIST" UUID="v">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:Users/:me/:Music/:r.mp3"></PRIMARYKEY></ENTRY>
</PLAYLIST></NODE></SUBNODES></NODE>
<NODE TYPE="PLAYLIST" NAME="_LOOPS"><PLAYLIST ENTRIES="0" TYPE="LIST" UUID="w"></PLAYLIST></NODE>
</SUBNODES></NODE></PLAYLISTS>
</NML>"##;

    /// As Traktor 4.4 saves it: no TEMPO element, the BPM inside the grid
    /// cue, and smart lists among the playlists.
    #[test]
    fn reads_the_bpm_inside_a_grid_cue_and_skips_smart_lists() {
        let lib = parse_str(
            r#"<NML VERSION="20"><COLLECTION ENTRIES="1"><ENTRY>
<LOCATION DIR="/:Music/:" FILE="a.mp3" VOLUME=""></LOCATION>
<CUE_V2 NAME="AutoGrid" TYPE="4" START="1836.3" LEN="0" HOTCUE="-1"><GRID BPM="136.000000"></GRID></CUE_V2>
</ENTRY></COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1">
<NODE TYPE="SMARTLIST" NAME="Top rated"><SMARTLIST></SMARTLIST></NODE>
</SUBNODES></NODE></PLAYLISTS></NML>"#,
        )
        .unwrap();
        let t = &lib.tracks[0].1;
        assert_eq!(t.bpm, Some(136.0));
        assert_eq!(t.beatgrid.len(), 1);
        assert_eq!(t.beatgrid[0].bpm, 136.0);
        assert!(t.cues.is_empty());
        assert!(lib.playlists.is_empty());
    }

    #[test]
    fn keeps_traktors_own_cue_types_when_they_are_on_a_pad() {
        let cue = |kind: u8, slot: i8| {
            format!(
                r#"<CUE_V2 NAME="n.n." TYPE="{kind}" START="{kind}000" LEN="0" HOTCUE="{slot}"></CUE_V2>"#
            )
        };
        let lib = parse_str(&format!(
            r#"<NML VERSION="20"><COLLECTION ENTRIES="1"><ENTRY>
<LOCATION DIR="/:Music/:" FILE="a.mp3" VOLUME=""></LOCATION>
{}{}{}{}</ENTRY></COLLECTION></NML>"#,
            cue(1, 2),
            cue(2, 3),
            cue(3, 4),
            cue(3, -1),
        ))
        .unwrap();
        let cues = &lib.tracks[0].1.cues;
        let got: Vec<_> = cues.iter().map(|c| (c.slot, c.name.as_str())).collect();
        assert_eq!(
            got,
            [
                (Some(2), "Fade in"),
                (Some(3), "Fade out"),
                (Some(4), "Load")
            ]
        );
    }

    #[test]
    fn reads_tracks_cues_grid_and_playlists() {
        let lib = parse_str(SAMPLE).unwrap();
        assert_eq!(lib.tracks.len(), 2);
        let t = &lib.tracks[0].1;
        assert_eq!(t.title, "Rock & Roll");
        assert_eq!(t.location, "C:/Users/me/Music/r.mp3");
        assert_eq!(t.album, "Alb");
        assert_eq!(t.genre, "House");
        assert_eq!(t.rating, Some(4));
        assert_eq!(t.bitrate_kbps, Some(320));
        assert_eq!(t.file_size_bytes, Some(7_168_000));
        assert_eq!(t.duration_ms, Some(300_500.0));
        assert_eq!(t.date_added.as_deref(), Some("2020-01-02"));
        assert_eq!(t.year, Some(2019));
        assert_eq!(t.bpm, Some(128.0));
        assert_eq!(t.musical_key.as_deref(), Some("Am"));
        // Grid from the AutoGrid cue; load and grid cues aren't cues.
        assert_eq!(t.beatgrid.len(), 1);
        assert_eq!(t.beatgrid[0].position_ms, 25.5);
        assert_eq!(t.cues.len(), 2);
        assert_eq!(t.cues[0].slot, Some(1));
        assert_eq!(
            t.cues[0].color,
            Some(Rgb {
                r: 255,
                g: 128,
                b: 0
            })
        );
        assert_eq!(t.cues[1].slot, None);
        assert_eq!(t.loops.len(), 1);
        assert_eq!(t.loops[0].end_ms, 3500.0);
        let two = &lib.tracks[1].1;
        assert_eq!(two.rating, None);
        assert_eq!(two.duration_ms, Some(200_000.0));
        assert!(two.beatgrid.is_empty());

        // "_LOOPS" is dropped; the unknown key is skipped.
        assert_eq!(lib.playlists.len(), 2);
        assert_eq!(
            lib.playlists[0],
            PlaylistNode::Playlist {
                name: "Set".into(),
                tracks: vec![1, 0]
            }
        );
        let PlaylistNode::Folder { children, .. } = &lib.playlists[1] else {
            panic!("folder expected");
        };
        assert_eq!(
            children[0],
            PlaylistNode::Playlist {
                name: "Inner".into(),
                tracks: vec![0]
            }
        );
    }

    #[test]
    fn detects_the_newest_traktor_version() {
        let tmp = tempfile::tempdir().unwrap();
        for v in ["Traktor 3.11.0", "Traktor 4.9.0", "Traktor 4.10.0"] {
            std::fs::create_dir_all(tmp.path().join(v)).unwrap();
            std::fs::write(tmp.path().join(v).join("collection.nml"), "x").unwrap();
        }
        // A newer folder without a collection, and other NI folders.
        std::fs::create_dir_all(tmp.path().join("Traktor 5.0.0")).unwrap();
        std::fs::create_dir_all(tmp.path().join("Maschine 2")).unwrap();
        assert_eq!(
            newest_collection(tmp.path()),
            Some(tmp.path().join("Traktor 4.10.0/collection.nml"))
        );
    }

    #[test]
    fn rejects_other_xml() {
        assert!(parse_str("<DJ_PLAYLISTS/>").is_err());
    }

    #[test]
    fn mac_paths() {
        assert_eq!(
            path_of("Macintosh HD", "/:Users/:me/:", "a.mp3"),
            "/Users/me/a.mp3"
        );
        assert_eq!(path_of("D:", "/:Music/:", "a.mp3"), "D:/Music/a.mp3");
    }
}
