//! Writing OpenCrate's model as a Rekordbox `collection.xml` (the format
//! `parsers::rekordbox_xml` reads): tracks with their beatgrid anchors
//! (`TEMPO`), cues and loops (`POSITION_MARK`), and a playlist tree.
//! Used to hand a library to tools that read Rekordbox XML (the USB stick
//! export, `convert::stick`), and as a plain XML export.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use crate::model::{ParsedLibrary, PlaylistNode, Track};

/// Characters left as they are in a `Location` URL: unreserved ones and `/`.
const PATH_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Escape a value for an XML attribute.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Control characters aren't allowed in XML 1.0.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// A file path as Rekordbox's `Location` URL.
fn location(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    };
    format!("file://localhost{}", utf8_percent_encode(&path, PATH_SET))
}

/// The `Kind` Rekordbox writes ("MP3 File", "AIFF File", …).
fn kind(t: &Track) -> String {
    let ext = std::path::Path::new(&t.location)
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default();
    match ext.as_str() {
        "AIF" | "AIFF" => "AIFF File".into(),
        "M4A" | "MP4" | "AAC" => "M4A File".into(),
        "" => String::new(),
        e => format!("{e} File"),
    }
}

/// Seconds with millisecond precision, as Rekordbox writes them.
fn secs(ms: f64) -> String {
    format!("{:.3}", ms.max(0.0) / 1000.0)
}

fn colour(out: &mut String, c: Option<crate::model::Rgb>) {
    if let Some(c) = c {
        let _ = write!(out, r#" Red="{}" Green="{}" Blue="{}""#, c.r, c.g, c.b);
    }
}

fn write_track(out: &mut String, id: usize, t: &Track) {
    let _ = write!(
        out,
        r#"    <TRACK TrackID="{id}" Name="{}" Artist="{}" Composer="" Album="{}" Grouping="" Genre="{}" Kind="{}" Size="{}" TotalTime="{}" DiscNumber="0" TrackNumber="0" Year="{}" AverageBpm="{:.2}" DateAdded="{}" BitRate="{}" SampleRate="{}" Comments="{}" PlayCount="{}" Rating="{}" Location="{}" Remixer="{}" Tonality="{}" Label="{}" Mix="">"#,
        esc(&t.title),
        esc(&t.artist),
        esc(&t.album),
        esc(&t.genre),
        esc(&kind(t)),
        t.file_size_bytes.unwrap_or(0),
        t.duration_ms
            .map(|d| (d / 1000.0).round() as u64)
            .unwrap_or(0),
        t.year.unwrap_or(0),
        t.bpm.unwrap_or(0.0),
        esc(t.date_added.as_deref().unwrap_or("")),
        t.bitrate_kbps.unwrap_or(0),
        t.sample_rate_hz.unwrap_or(0),
        esc(&t.comment),
        t.play_count.unwrap_or(0),
        u32::from(t.rating.unwrap_or(0).min(5)) * 51,
        esc(&location(&t.location)),
        esc(&t.remixer),
        esc(t.musical_key.as_deref().unwrap_or("")),
        esc(&t.label),
    );
    out.push('\n');
    for m in &t.beatgrid {
        let _ = writeln!(
            out,
            r#"      <TEMPO Inizio="{}" Bpm="{:.2}" Metro="{}/4" Battito="{}"/>"#,
            secs(m.position_ms),
            m.bpm,
            m.beats_per_bar.max(1),
            m.beat_number.max(1)
        );
    }
    let num = |slot: Option<u8>| slot.map_or(-1, i32::from);
    for c in &t.cues {
        let _ = write!(
            out,
            r#"      <POSITION_MARK Name="{}" Type="0" Start="{}" Num="{}""#,
            esc(&c.name),
            secs(c.position_ms),
            num(c.slot)
        );
        colour(out, c.color);
        out.push_str("/>\n");
    }
    for l in &t.loops {
        let _ = write!(
            out,
            r#"      <POSITION_MARK Name="{}" Type="4" Start="{}" End="{}" Num="{}""#,
            esc(&l.name),
            secs(l.start_ms),
            secs(l.end_ms),
            num(l.slot)
        );
        colour(out, l.color);
        out.push_str("/>\n");
    }
    out.push_str("    </TRACK>\n");
}

/// Write `lib` as Rekordbox XML. With `only` (playlist paths, "Folder /
/// Name"), just those playlists (with their folders) and their tracks.
pub fn write(lib: &ParsedLibrary, only: Option<&[String]>) -> String {
    fn keep(nodes: &[PlaylistNode], prefix: &str, only: &BTreeSet<&str>) -> Vec<PlaylistNode> {
        nodes
            .iter()
            .filter_map(|n| match n {
                PlaylistNode::Folder { name, children } => {
                    let path = format!("{prefix}{name}");
                    let kids = keep(children, &format!("{path} / "), only);
                    (!kids.is_empty()).then(|| PlaylistNode::Folder {
                        name: name.clone(),
                        children: kids,
                    })
                }
                PlaylistNode::Playlist { name, .. } => only
                    .contains(format!("{prefix}{name}").as_str())
                    .then(|| n.clone()),
            })
            .collect()
    }
    let playlists = match only {
        Some(paths) => keep(
            &lib.playlists,
            "",
            &paths.iter().map(String::as_str).collect(),
        ),
        None => lib.playlists.clone(),
    };
    // Tracks: all of them, or those in the kept playlists.
    let mut wanted: Vec<usize> = Vec::new();
    if only.is_some() {
        fn collect(nodes: &[PlaylistNode], out: &mut BTreeSet<usize>) {
            for n in nodes {
                match n {
                    PlaylistNode::Folder { children, .. } => collect(children, out),
                    PlaylistNode::Playlist { tracks, .. } => out.extend(tracks.iter().copied()),
                }
            }
        }
        let mut set = BTreeSet::new();
        collect(&playlists, &mut set);
        wanted.extend(set);
    } else {
        wanted.extend(0..lib.tracks.len());
    }
    // The library's own track ids when they're numbers (Rekordbox's
    // content ids): a stick export carries them, so Rekordbox recognises
    // its tracks there. Else (or if any repeat) numbered from 1.
    let own: Vec<Option<usize>> = wanted
        .iter()
        .map(|&i| lib.tracks[i].0.parse::<u32>().ok().map(|n| n as usize))
        .collect();
    let unique = own.iter().flatten().collect::<BTreeSet<_>>().len() == wanted.len();
    let ids: HashMap<usize, usize> = wanted
        .iter()
        .enumerate()
        .map(|(n, &i)| {
            (
                i,
                if unique {
                    own[n].unwrap_or(n + 1)
                } else {
                    n + 1
                },
            )
        })
        .collect();

    let mut out = String::new();
    out.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\n<DJ_PLAYLISTS Version=\"1.0.0\">\n",
    );
    let _ = writeln!(
        out,
        r#"  <PRODUCT Name="OpenCrate" Version="{}" Company="OpenCrate"/>"#,
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(out, r#"  <COLLECTION Entries="{}">"#, wanted.len());
    for &i in &wanted {
        write_track(&mut out, ids[&i], &lib.tracks[i].1);
    }
    out.push_str("  </COLLECTION>\n  <PLAYLISTS>\n");
    fn nodes(out: &mut String, list: &[PlaylistNode], ids: &HashMap<usize, usize>, depth: usize) {
        let pad = "  ".repeat(depth);
        for n in list {
            match n {
                PlaylistNode::Folder { name, children } => {
                    let _ = writeln!(
                        out,
                        r#"{pad}<NODE Type="0" Name="{}" Count="{}">"#,
                        esc(name),
                        children.len()
                    );
                    nodes(out, children, ids, depth + 1);
                    let _ = writeln!(out, "{pad}</NODE>");
                }
                PlaylistNode::Playlist { name, tracks } => {
                    let keys: Vec<usize> =
                        tracks.iter().filter_map(|i| ids.get(i).copied()).collect();
                    let _ = writeln!(
                        out,
                        r#"{pad}<NODE Name="{}" Type="1" KeyType="0" Entries="{}">"#,
                        esc(name),
                        keys.len()
                    );
                    for k in keys {
                        let _ = writeln!(out, r#"{pad}  <TRACK Key="{k}"/>"#);
                    }
                    let _ = writeln!(out, "{pad}</NODE>");
                }
            }
        }
    }
    let _ = writeln!(
        out,
        r#"    <NODE Type="0" Name="ROOT" Count="{}">"#,
        playlists.len()
    );
    nodes(&mut out, &playlists, &ids, 3);
    out.push_str("    </NODE>\n  </PLAYLISTS>\n</DJ_PLAYLISTS>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BeatMarker, Cue, Loop, Rgb};

    fn library() -> ParsedLibrary {
        let track = Track {
            title: "Tom & Jerry's \"Mix\"".into(),
            artist: "Café <Del Mar>".into(),
            location: "/Music/Ünïcode & Co/01 Track #1.aiff".into(),
            duration_ms: Some(205_000.0),
            bpm: Some(128.0),
            rating: Some(4),
            musical_key: Some("8A".into()),
            beatgrid: vec![BeatMarker {
                position_ms: 25.0,
                bpm: 128.0,
                beats_per_bar: 4,
                beat_number: 1,
            }],
            cues: vec![
                Cue {
                    slot: Some(0),
                    position_ms: 71_087.0,
                    name: "Drop".into(),
                    color: Some(Rgb {
                        r: 40,
                        g: 226,
                        b: 20,
                    }),
                },
                Cue {
                    slot: None,
                    position_ms: 10_000.0,
                    name: String::new(),
                    color: None,
                },
            ],
            loops: vec![Loop {
                slot: Some(1),
                start_ms: 1_000.0,
                end_ms: 3_000.0,
                name: String::new(),
                color: None,
            }],
            ..Track::default()
        };
        let other = Track {
            title: "Other".into(),
            location: "/Music/other.mp3".into(),
            ..Track::default()
        };
        ParsedLibrary {
            tracks: vec![("1".into(), track), ("2".into(), other)],
            playlists: vec![
                PlaylistNode::Folder {
                    name: "Gigs".into(),
                    children: vec![PlaylistNode::Playlist {
                        name: "Friday".into(),
                        tracks: vec![0],
                    }],
                },
                PlaylistNode::Playlist {
                    name: "Rest".into(),
                    tracks: vec![1],
                },
            ],
        }
    }

    #[test]
    fn round_trips_through_the_xml_reader() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("collection.xml");
        let lib = library();
        std::fs::write(&path, write(&lib, None)).unwrap();
        let back = crate::parsers::rekordbox_xml::parse_file(&path).unwrap();
        assert_eq!(back.tracks.len(), 2);
        let t = &back.tracks[0].1;
        let want = &lib.tracks[0].1;
        assert_eq!(
            (&t.title, &t.artist, &t.location),
            (&want.title, &want.artist, &want.location)
        );
        assert_eq!(
            (t.rating, t.bpm, t.duration_ms),
            (Some(4), Some(128.0), Some(205_000.0))
        );
        assert_eq!(t.musical_key.as_deref(), Some("8A"));
        assert_eq!(t.beatgrid, want.beatgrid);
        assert_eq!(t.cues, want.cues);
        assert_eq!(t.loops, want.loops);
        assert_eq!(back.playlists, lib.playlists);
    }

    #[test]
    fn only_the_chosen_playlists_and_their_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("collection.xml");
        std::fs::write(
            &path,
            write(&library(), Some(&["Gigs / Friday".to_string()])),
        )
        .unwrap();
        let back = crate::parsers::rekordbox_xml::parse_file(&path).unwrap();
        assert_eq!(back.tracks.len(), 1);
        assert_eq!(back.tracks[0].1.title, "Tom & Jerry's \"Mix\"");
        assert_eq!(
            back.playlists,
            vec![PlaylistNode::Folder {
                name: "Gigs".into(),
                children: vec![PlaylistNode::Playlist {
                    name: "Friday".into(),
                    tracks: vec![0],
                }],
            }]
        );
    }
}
