use std::path::PathBuf;

use super::*;
use crate::backup::{self, BackupProof};
use crate::model::{BeatMarker, Cue, Loop};
use crate::parsers::traktor_nml::parse_file;

/// A collection in the shape Traktor 4.4 writes, with songs in a temp
/// folder.
struct Fixture {
    dir: tempfile::TempDir,
    nml: PathBuf,
}

/// The cues of song A: a locked grid, a fade-in on pad 2 and one hot cue.
const A_CUES: &str = r#"<CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="100.000000" LEN="0.000000" REPEATS="-1" HOTCUE="-1"><GRID BPM="120.000000"></GRID>
</CUE_V2>
<CUE_V2 NAME="n.n." DISPL_ORDER="0" TYPE="1" START="500.000000" LEN="1000.000000" REPEATS="-1" HOTCUE="2"></CUE_V2>
<CUE_V2 NAME="Intro" DISPL_ORDER="0" TYPE="0" START="2100.000000" LEN="0.000000" REPEATS="-1" HOTCUE="0"></CUE_V2>
"#;

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.wav", "b & c's.wav", "new.wav", "other.wav"] {
            fs::write(dir.path().join(name), vec![0u8; 4096]).unwrap();
        }
        let nml = dir.path().join("collection.nml");
        let f = Fixture { dir, nml };
        fs::write(&f.nml, f.text()).unwrap();
        f
    }

    fn path(&self, name: &str) -> String {
        self.dir
            .path()
            .join(name)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// `(VOLUME, DIR, FILE)` as the collection holds a file.
    fn location(&self, name: &str) -> (String, String, String) {
        location_of(&self.path(name), Some("Macintosh HD")).unwrap()
    }

    fn key(&self, name: &str) -> String {
        let (v, d, f) = self.location(name);
        escape(&format!("{v}{d}{f}"))
    }

    fn location_xml(&self, name: &str) -> String {
        let (v, d, f) = self.location(name);
        format!(
            "<LOCATION DIR=\"{}\" FILE=\"{}\" VOLUME=\"{v}\" VOLUMEID=\"{v}\"></LOCATION>",
            escape(&d),
            escape(&f)
        )
    }

    fn text(&self) -> String {
        let a = self.location_xml("a.wav");
        let b = self.location_xml("b & c's.wav");
        let (ka, kb) = (self.key("a.wav"), self.key("b & c's.wav"));
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="20"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor Pro 4"></HEAD>
<COLLECTION ENTRIES="2"><ENTRY MODIFIED_DATE="2026/12/10" MODIFIED_TIME="40791" LOCK="1" AUDIO_ID="AI1GRl/+==" TITLE="A" ARTIST="X &amp; Y">{a}
<ALBUM TITLE="Alb"></ALBUM>
<MODIFICATION_INFO AUTHOR_TYPE="user"></MODIFICATION_INFO>
<INFO BITRATE="320000" GENRE="House" COVERARTID="024/YY" PLAYTIME="142" RANKING="204" IMPORT_DATE="2024/6/18" FLAGS="28"></INFO>
<TEMPO BPM="120.000000" BPM_QUALITY="100.000000"></TEMPO>
<LOUDNESS PEAK_DB="0.698550" PERCEIVED_DB="-0.143524" ANALYZED_DB="-0.143524"></LOUDNESS>
<MUSICAL_KEY VALUE="15"></MUSICAL_KEY>
{A_CUES}</ENTRY>
<ENTRY MODIFIED_DATE="2026/12/10" MODIFIED_TIME="40791" TITLE="B">{b}
<INFO PLAYTIME="116"></INFO>
</ENTRY>
</COLLECTION>
<SETS ENTRIES="0"></SETS>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="5"><NODE TYPE="SMARTLIST" NAME="Top rated"><SMARTLIST UUID="1"><SEARCH_EXPRESSION VERSION="1" QUERY="$RATING == 5"></SEARCH_EXPRESSION>
</SMARTLIST>
</NODE>
<NODE TYPE="PLAYLIST" NAME="_LOOPS"><PLAYLIST ENTRIES="0" TYPE="LIST" UUID="2"></PLAYLIST>
</NODE>
<NODE TYPE="PLAYLIST" NAME="Preparation"><PLAYLIST ENTRIES="0" TYPE="LIST" UUID="3"></PLAYLIST>
</NODE>
<NODE TYPE="PLAYLIST" NAME="Set"><PLAYLIST ENTRIES="2" TYPE="LIST" UUID="4"><ENTRY><PRIMARYKEY TYPE="TRACK" KEY="{ka}"></PRIMARYKEY>
</ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="{kb}"></PRIMARYKEY>
</ENTRY>
</PLAYLIST>
</NODE>
<NODE TYPE="PLAYLIST" NAME="Old"><PLAYLIST ENTRIES="0" TYPE="LIST" UUID="5"/>
</NODE>
</SUBNODES>
</NODE>
</PLAYLISTS>
<INDEXING><SORTING_INFO PATH="$COLLECTION"></SORTING_INFO>
</INDEXING>
</NML>
"#
        )
    }

    fn read(&self) -> String {
        fs::read_to_string(&self.nml).unwrap()
    }

    fn backup(&self) -> BackupProof {
        backup::create(
            &Target::TraktorNml {
                nml_path: self.nml.clone(),
            },
            &self.dir.path().join("backups"),
            "test",
        )
        .unwrap()
    }

    fn track(&self, name: &str, title: &str) -> Track {
        Track {
            title: title.into(),
            location: self.path(name),
            ..Track::default()
        }
    }

    /// Preview, back up, apply.
    fn sync(&self, source: &ParsedLibrary, options: &TraktorOptions) -> SyncSummary {
        let planned = plan(&self.nml, source, Timeline::Rekordbox, options).unwrap();
        apply_unless(
            &|| false,
            &self.nml,
            source,
            Timeline::Rekordbox,
            options,
            &planned,
            &self.backup(),
        )
        .unwrap()
    }

    fn assert_nothing_left(&self, source: &ParsedLibrary, options: &TraktorOptions) {
        let again = plan(&self.nml, source, Timeline::Rekordbox, options).unwrap();
        assert!(again.is_empty(), "{again:?}");
    }
}

fn library(tracks: Vec<Track>, playlists: Vec<PlaylistNode>) -> ParsedLibrary {
    ParsedLibrary {
        tracks: tracks
            .into_iter()
            .map(|t| (t.location.clone(), t))
            .collect(),
        playlists,
    }
}

fn playlist(name: &str, tracks: &[usize]) -> PlaylistNode {
    PlaylistNode::Playlist {
        name: name.into(),
        tracks: tracks.to_vec(),
    }
}

fn folder(name: &str, children: Vec<PlaylistNode>) -> PlaylistNode {
    PlaylistNode::Folder {
        name: name.into(),
        children,
    }
}

fn cue(slot: Option<u8>, position_ms: f64, name: &str) -> Cue {
    Cue {
        slot,
        position_ms,
        name: name.into(),
        color: None,
    }
}

fn marker(position_ms: f64, bpm: f64) -> BeatMarker {
    BeatMarker {
        position_ms,
        bpm,
        beats_per_bar: 4,
        beat_number: 1,
    }
}

/// Every line of `before` that doesn't hold a count must still be there, in
/// order.
fn assert_lines_kept(before: &str, after: &str) {
    let mut rest = after.lines();
    for line in before.lines() {
        if line.contains("ENTRIES=") || line.contains("COUNT=") {
            continue;
        }
        assert!(rest.any(|l| l == line), "line changed or lost: {line}");
    }
}

#[test]
fn nothing_to_do_leaves_the_file_byte_identical() {
    let f = Fixture::new();
    let before = f.read();
    let source = library(Vec::new(), Vec::new());
    let summary = f.sync(&source, &TraktorOptions::default());
    assert!(summary.is_empty());
    assert_eq!(f.read(), before);
}

#[test]
fn adds_songs_folders_and_playlists() {
    let f = Fixture::new();
    let before = f.read();
    let mut new = f.track("new.wav", "New <one>");
    new.artist = "Z & \"Co\"".into();
    new.musical_key = Some("Am".into());
    new.rating = Some(3);
    new.year = Some(2020);
    new.date_added = Some("2025-03-04".into());
    new.duration_ms = Some(60_500.0);
    let source = library(
        vec![f.track("a.wav", "A"), new],
        vec![
            playlist("Set", &[0, 1]),
            playlist("Old", &[0]),
            folder("Gigs", vec![playlist("Friday \"late\"", &[1, 1])]),
        ],
    );
    let options = TraktorOptions::default();
    let summary = f.sync(&source, &options);
    assert_eq!(summary.tracks_added, vec![f.path("new.wav")]);
    assert_eq!(
        summary.playlists_created,
        ["Gigs", "Gigs / Friday \"late\""]
    );
    assert_eq!(summary.playlists_changed.len(), 2);
    assert!(summary.playlists_removed.is_empty());

    let after = f.read();
    assert!(after.contains("<COLLECTION ENTRIES=\"3\">"));
    assert!(after.contains("TITLE=\"New &lt;one>\" ARTIST=\"Z &amp; &quot;Co&quot;\""));
    assert!(after.contains("RANKING=\"153\" IMPORT_DATE=\"2025/3/4\" RELEASE_DATE=\"2020/1/1\""));
    assert!(after.contains("FILESIZE=\"4\""));
    // A minor is Traktor's key 21.
    assert!(after.contains("<MUSICAL_KEY VALUE=\"21\">"));
    // The self-closing empty playlist got a body.
    assert!(after.contains("<PLAYLIST ENTRIES=\"1\" TYPE=\"LIST\" UUID=\"5\"><ENTRY>"));
    assert_lines_kept(&before, &after);

    let parsed = parse_file(&f.nml).unwrap();
    assert_eq!(parsed.tracks.len(), 3);
    let added = &parsed.tracks[2].1;
    assert_eq!(added.title, "New <one>");
    assert_eq!(added.location, f.path("new.wav"));
    assert_eq!(added.musical_key.as_deref(), Some("Am"));
    assert_eq!(added.rating, Some(3));
    assert!(parsed.playlists.contains(&playlist("Set", &[0, 1, 2])));
    assert!(parsed.playlists.contains(&playlist("Old", &[0])));
    // Merge adds a repeated song once.
    assert!(
        parsed
            .playlists
            .contains(&folder("Gigs", vec![playlist("Friday \"late\"", &[2])]))
    );
    f.assert_nothing_left(&source, &options);
}

#[test]
fn a_selection_limits_what_comes() {
    let f = Fixture::new();
    let source = library(
        vec![f.track("new.wav", "N"), f.track("other.wav", "O")],
        vec![folder(
            "Gigs",
            vec![playlist("One", &[0]), playlist("Two", &[1])],
        )],
    );
    let options = TraktorOptions {
        mode: SyncMode::Rewrite,
        playlists: vec![vec!["Gigs".into(), "One".into()]],
        ..Default::default()
    };
    let summary = f.sync(&source, &options);
    assert_eq!(summary.tracks_added, vec![f.path("new.wav")]);
    assert_eq!(summary.playlists_created, ["Gigs", "Gigs / One"]);
    // Rewriting a selection removes no other playlists.
    assert!(summary.playlists_removed.is_empty());
    assert!(f.read().contains("NAME=\"Old\""));
}

#[test]
fn rewrite_matches_the_source_but_keeps_traktors_own_lists() {
    let f = Fixture::new();
    let source = library(
        vec![f.track("a.wav", "A"), f.track("b & c's.wav", "B")],
        vec![playlist("Set", &[1, 1, 0])],
    );
    // Merge: the order and "Old" stay; nothing to add.
    let merged = plan(
        &f.nml,
        &source,
        Timeline::Rekordbox,
        &TraktorOptions::default(),
    )
    .unwrap();
    assert!(merged.is_empty(), "{merged:?}");

    let options = TraktorOptions {
        mode: SyncMode::Rewrite,
        ..Default::default()
    };
    let summary = f.sync(&source, &options);
    assert_eq!(summary.playlists_removed, ["Old"]);
    assert_eq!(
        summary.playlists_changed,
        [PlaylistChange {
            path: "Set".into(),
            added: 1,
            removed: 0
        }]
    );
    let after = f.read();
    for kept in [
        "Top rated",
        "_LOOPS",
        "Preparation",
        "<SUBNODES COUNT=\"4\">",
    ] {
        assert!(after.contains(kept), "{kept}");
    }
    assert!(!after.contains("NAME=\"Old\""));
    let parsed = parse_file(&f.nml).unwrap();
    // Songs stay in the collection.
    assert_eq!(parsed.tracks.len(), 2);
    assert!(parsed.playlists.contains(&playlist("Set", &[1, 1, 0])));
    f.assert_nothing_left(&source, &options);
}

#[test]
fn rewrite_removes_other_songs_only_when_asked_and_only_for_the_whole_library() {
    let f = Fixture::new();
    let source = library(
        vec![Track {
            location: f.path("a.wav"),
            ..Default::default()
        }],
        vec![playlist("Mine", &[0])],
    );
    let mut options = TraktorOptions {
        mode: SyncMode::Rewrite,
        ..Default::default()
    };
    let plan_of = |o: &TraktorOptions| plan(&f.nml, &source, Timeline::Rekordbox, o).unwrap();
    assert!(plan_of(&options).tracks_removed.is_empty());
    options.remove_songs = true;
    let merge = TraktorOptions {
        mode: SyncMode::Merge,
        ..options.clone()
    };
    assert!(plan_of(&merge).tracks_removed.is_empty());
    let selected = TraktorOptions {
        playlists: vec![vec!["Mine".into()]],
        ..options.clone()
    };
    assert!(plan_of(&selected).tracks_removed.is_empty());
    // A source with nothing in it removes nothing.
    let empty = library(Vec::new(), Vec::new());
    assert!(plan(&f.nml, &empty, Timeline::Rekordbox, &options).is_err());

    // Everything the fixture's own lists hold stays.
    let mut held = HashSet::new();
    let text = fs::read_to_string(&f.nml).unwrap();
    let root = traktor_doc::parse(&text).unwrap();
    let top = root
        .child(&text, "PLAYLISTS")
        .and_then(|p| p.child(&text, "NODE"))
        .unwrap();
    keys_in_own_lists(&text, top, &mut held);
    let b_held = held.contains(&path_key(&format!(
        "{}{}{}",
        f.location("b & c's.wav").0,
        f.location("b & c's.wav").1,
        f.location("b & c's.wav").2
    )));

    let done = f.sync(&source, &options);
    let after = parse_file(&f.nml).unwrap();
    let has_b = after
        .tracks
        .iter()
        .any(|(_, t)| t.location.ends_with("b & c's.wav"));
    assert_eq!(done.tracks_removed.len(), usize::from(!b_held));
    assert_eq!(has_b, b_held);
    assert_eq!(after.tracks.len(), 1 + usize::from(b_held));
    // The files themselves are never touched.
    assert!(std::path::Path::new(&f.path("b & c's.wav")).is_file());
    assert!(plan_of(&options).is_empty());
}

#[test]
fn info_fills_gaps_and_overwrites_only_when_asked() {
    let f = Fixture::new();
    let mut a = f.track("a.wav", "Other title");
    a.genre = "Techno".into();
    a.label = "Lbl".into();
    a.rating = Some(1);
    a.musical_key = Some("Am".into());
    let mut b = f.track("b & c's.wav", "B");
    b.artist = "Artist".into();
    b.album = "Al".into();
    b.rating = Some(5);
    b.musical_key = Some("Am".into());
    let source = library(vec![a, b], Vec::new());

    let summary = f.sync(&source, &TraktorOptions::default());
    let [first, second] = summary.tracks_updated.as_slice() else {
        panic!("{summary:?}");
    };
    // A already has a genre, rating and key: only the label is new.
    assert!(first.tags && !first.rating);
    assert!(second.tags && second.rating);
    let parsed = parse_file(&f.nml).unwrap();
    let t = &parsed.tracks[0].1;
    assert_eq!((t.title.as_str(), t.genre.as_str()), ("A", "House"));
    assert_eq!(t.label, "Lbl");
    assert_eq!(t.rating, Some(4));
    assert_eq!(t.musical_key.as_deref(), Some("Ebm"));
    let t = &parsed.tracks[1].1;
    assert_eq!((t.artist.as_str(), t.album.as_str()), ("Artist", "Al"));
    assert_eq!(t.rating, Some(5));
    assert_eq!(t.musical_key.as_deref(), Some("Am"));
    // What Traktor keeps for itself is still there.
    let after = f.read();
    assert!(after.contains("AUDIO_ID=\"AI1GRl/+==\""));
    assert!(after.contains("COVERARTID=\"024/YY\""));
    assert!(after.contains("FLAGS=\"28\" LABEL=\"Lbl\"></INFO>"));
    f.assert_nothing_left(&source, &TraktorOptions::default());

    let options = TraktorOptions {
        overwrite_info: true,
        ..Default::default()
    };
    f.sync(&source, &options);
    let parsed = parse_file(&f.nml).unwrap();
    let t = &parsed.tracks[0].1;
    assert_eq!(
        (t.title.as_str(), t.genre.as_str()),
        ("Other title", "Techno")
    );
    assert_eq!(t.rating, Some(1));
    // The source has no artist for A: Traktor's isn't wiped.
    assert_eq!(t.artist, "X & Y");
    assert!(f.read().contains("<MUSICAL_KEY VALUE=\"21\">"));
    f.assert_nothing_left(&source, &options);
}

/// Cues, a loop and grids for both songs.
fn performance(f: &Fixture) -> ParsedLibrary {
    let mut a = f.track("a.wav", "A");
    a.cues = vec![
        // The fade-in as OpenCrate imported it.
        cue(Some(2), 500.0, "Fade in"),
        // Pad 0 is taken: moves to a free one.
        cue(Some(0), 8000.0, "Drop"),
        cue(None, 12_000.0, ""),
    ];
    a.loops = vec![Loop {
        slot: Some(1),
        start_ms: 16_000.0,
        end_ms: 18_000.0,
        name: "L".into(),
        color: None,
    }];
    a.beatgrid = vec![marker(250.0, 124.0)];
    let mut b = f.track("b & c's.wav", "B");
    b.beatgrid = vec![BeatMarker {
        beat_number: 3,
        ..marker(1000.0, 120.0)
    }];
    b.cues = vec![cue(Some(0), 1000.0, "One")];
    library(vec![a, b], Vec::new())
}

fn both() -> TraktorOptions {
    TraktorOptions {
        cues: CueSelection::Both,
        ..Default::default()
    }
}

#[test]
fn cues_fill_free_pads_and_leave_what_is_there() {
    let f = Fixture::new();
    let source = performance(&f);
    let summary = f.sync(&source, &both());
    let [first, second] = summary.tracks_updated.as_slice() else {
        panic!("{summary:?}");
    };
    assert_eq!((first.cues_added, first.loops_added), (2, 1));
    // Locked: the grid stays.
    assert_eq!(first.beatgrid, GridChange::Unchanged);
    assert_eq!(second.beatgrid, GridChange::Added);

    let after = f.read();
    // The existing markers, byte for byte, followed by the new ones.
    assert!(after.contains(&format!("{A_CUES}<CUE_V2 ")));
    assert_eq!(after.matches("START=\"500.000000\"").count(), 1);
    assert!(after.contains(
        "NAME=\"Drop\" DISPL_ORDER=\"0\" TYPE=\"0\" START=\"8000.000000\" LEN=\"0.000000\" REPEATS=\"-1\" HOTCUE=\"3\""
    ));
    assert!(after.contains(
        "TYPE=\"5\" START=\"16000.000000\" LEN=\"2000.000000\" REPEATS=\"-1\" HOTCUE=\"1\""
    ));
    assert!(after.contains("START=\"12000.000000\" LEN=\"0.000000\" REPEATS=\"-1\" HOTCUE=\"-1\""));
    // B's first marker is beat 3: the grid starts on the next downbeat.
    assert!(after.contains("TYPE=\"4\" START=\"2000.000000\""));
    assert!(after.contains("<TEMPO BPM=\"120.000000\" BPM_QUALITY=\"100.000000\">"));
    f.assert_nothing_left(&source, &both());
}

#[test]
fn hot_cues_only_adds_no_memory_cues() {
    let f = Fixture::new();
    let source = performance(&f);
    let options = TraktorOptions {
        cues: CueSelection::HotOnly,
        ..Default::default()
    };
    let summary = f.sync(&source, &options);
    assert_eq!(summary.tracks_updated[0].cues_added, 1);
    assert!(!f.read().contains("START=\"12000.000000\""));
}

#[test]
fn overwrite_replaces_ordinary_cues_only() {
    let f = Fixture::new();
    let source = performance(&f);
    let options = TraktorOptions {
        overwrite_performance: true,
        ..both()
    };
    let summary = f.sync(&source, &options);
    assert!(summary.tracks_updated[0].cues_replaced);
    let after = f.read();
    // The grid (locked) and the fade-in are untouched; "Intro" is replaced
    // and "Drop" takes its pad.
    let kept: String = A_CUES.lines().take(3).collect::<Vec<_>>().join("\n");
    assert!(after.contains(&kept));
    assert!(!after.contains("NAME=\"Intro\""));
    assert!(after.contains("NAME=\"Drop\" DISPL_ORDER=\"0\" TYPE=\"0\" START=\"8000.000000\" LEN=\"0.000000\" REPEATS=\"-1\" HOTCUE=\"0\""));
    assert!(!after.contains("Fade in"));
    f.assert_nothing_left(&source, &options);

    // A source without cues never wipes Traktor's.
    let bare = library(vec![f.track("a.wav", "A")], Vec::new());
    let summary = plan(&f.nml, &bare, Timeline::Rekordbox, &options).unwrap();
    assert!(summary.is_empty());
}

#[test]
fn an_unlocked_grid_is_replaced_only_when_overwriting() {
    let f = Fixture::new();
    fs::write(&f.nml, f.read().replace(" LOCK=\"1\"", "")).unwrap();
    let source = performance(&f);
    let merge = plan(&f.nml, &source, Timeline::Rekordbox, &both()).unwrap();
    assert_eq!(merge.tracks_updated[0].beatgrid, GridChange::Unchanged);
    let options = TraktorOptions {
        overwrite_performance: true,
        ..both()
    };
    let summary = f.sync(&source, &options);
    assert_eq!(summary.tracks_updated[0].beatgrid, GridChange::Replaced);
    let after = f.read();
    assert!(after.contains("<GRID BPM=\"124.000000\">"));
    assert!(after.contains("<TEMPO BPM=\"124.000000\""));
    assert!(!after.contains("START=\"100.000000\""));
    f.assert_nothing_left(&source, &options);
}

#[test]
fn a_lavc_mp3_is_written_a_frame_later() {
    let f = Fixture::new();
    // Frames as in `audio::mp3`'s tests: a Lavc header frame, then audio.
    let frame = |fill: u8| {
        let mut data = vec![fill; 417];
        data[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        data
    };
    let mut header = frame(0);
    header[36..40].copy_from_slice(b"Info");
    header[40..44].copy_from_slice(&0u32.to_be_bytes());
    header[44..48].copy_from_slice(b"Lavc");
    let mut data = header;
    for _ in 0..4 {
        data.extend(frame(0x55));
    }
    fs::write(f.dir.path().join("m.mp3"), data).unwrap();
    let mut t = f.track("m.mp3", "M");
    t.cues = vec![cue(Some(0), 1000.0, "")];
    let source = library(vec![t], Vec::new());

    let summary = f.sync(&source, &TraktorOptions::default());
    assert_eq!(summary.mp3_offsets_estimated, 1);
    // 1000 ms + 1152 samples at 44.1 kHz.
    assert!(f.read().contains("START=\"1026.122449\""));
    f.assert_nothing_left(&source, &TraktorOptions::default());

    // From Engine DJ the 2292 samples to Rekordbox's timeline come first.
    let shift = shift_ms(&source.tracks[0].1, Timeline::Engine).unwrap();
    assert!((shift - (2292.0 + 1152.0) / 44.1).abs() < 1e-9);
}

#[test]
fn refuses_when_traktor_runs_or_something_changed() {
    let f = Fixture::new();
    let before = f.read();
    let source = library(vec![f.track("new.wav", "N")], Vec::new());
    let options = TraktorOptions::default();
    let planned = plan(&f.nml, &source, Timeline::Rekordbox, &options).unwrap();
    let run = |running: bool, expected: &SyncSummary, proof: &BackupProof| {
        apply_unless(
            &move || running,
            &f.nml,
            &source,
            Timeline::Rekordbox,
            &options,
            expected,
            proof,
        )
    };

    let proof = f.backup();
    assert!(matches!(
        run(true, &planned, &proof),
        Err(Error::AppRunning(_))
    ));
    assert!(run(false, &SyncSummary::default(), &proof).is_err());
    assert_eq!(f.read(), before);

    // Changed after the backup was made.
    fs::write(&f.nml, before.replace("TITLE=\"B\"", "TITLE=\"Bee\"")).unwrap();
    assert!(run(false, &planned, &proof).is_err());
    assert!(f.read().contains("TITLE=\"Bee\""));
    assert!(!f.read().contains("new.wav"));

    // A backup of another file proves nothing.
    let other = Fixture::new();
    assert!(matches!(
        run(false, &planned, &other.backup()),
        Err(Error::BackupMismatch)
    ));
}

#[test]
fn the_backup_restores_the_original() {
    let f = Fixture::new();
    let before = f.read();
    let source = library(vec![f.track("new.wav", "N")], vec![playlist("P", &[0])]);
    f.sync(&source, &TraktorOptions::default());
    assert_ne!(f.read(), before);
    let root = f.dir.path().join("backups");
    let saved = backup::list(&root).unwrap().remove(0);
    let diff = crate::diff::since_backup(&saved).unwrap();
    assert_eq!(diff.tracks_added, ["N"]);
    assert_eq!(diff.playlists_added, ["P"]);
    backup::restore(&saved, &root).unwrap();
    assert_eq!(f.read(), before);
}

#[test]
fn keeps_a_byte_order_mark_crlf_and_permissions() {
    let f = Fixture::new();
    let text = format!("\u{feff}{}", f.read().replace('\n', "\r\n"));
    fs::write(&f.nml, &text).unwrap();
    let mode = fs::metadata(&f.nml).unwrap().permissions();
    let source = library(vec![f.track("new.wav", "N")], vec![playlist("P", &[0])]);
    f.sync(&source, &TraktorOptions::default());
    let after = f.read();
    assert!(after.starts_with("\u{feff}<?xml"));
    assert_lines_kept(&text, &after);
    assert_eq!(fs::metadata(&f.nml).unwrap().permissions(), mode);
}

/// Against a copy of a real collection:
/// `KRATE_TRAKTOR_NML=/path/to/collection.nml cargo test -p krate-core real_collection -- --ignored`
#[test]
#[ignore = "needs a real collection.nml"]
fn real_collection() {
    let given = std::env::var("KRATE_TRAKTOR_NML").expect("set KRATE_TRAKTOR_NML");
    let dir = tempfile::tempdir().unwrap();
    let nml = dir.path().join("collection.nml");
    fs::copy(given, &nml).unwrap();
    let before = fs::read_to_string(&nml).unwrap();
    // The tree splices back to the same bytes.
    traktor_doc::parse(&before).unwrap();
    assert_eq!(Edits::default().apply(&before).unwrap(), before);

    // What the collection holds, moved to Rekordbox's timeline, is already
    // there: nothing to do.
    let mut source = parse_file(&nml).unwrap();
    for (_, t) in &mut source.tracks {
        let shift = shift_ms(t, Timeline::Rekordbox).unwrap_or(0.0);
        for c in &mut t.cues {
            c.position_ms -= shift;
        }
        for l in &mut t.loops {
            l.start_ms -= shift;
            l.end_ms -= shift;
        }
        for m in &mut t.beatgrid {
            m.position_ms -= shift;
        }
    }
    let options = both();
    let same = plan(&nml, &source, Timeline::Rekordbox, &options).unwrap();
    println!("{} songs; {same:#?}", source.tracks.len());
    assert!(same.is_empty());

    // Add a song and a playlist: every old line stays.
    let song = dir.path().join("new.wav");
    fs::write(&song, vec![0u8; 4096]).unwrap();
    let mut track = Track {
        title: "OpenCrate test".into(),
        location: song.to_string_lossy().into_owned(),
        ..Track::default()
    };
    track.cues = vec![cue(Some(0), 1000.0, "Test")];
    let added = library(vec![track], vec![playlist("OpenCrate test", &[0])]);
    let planned = plan(&nml, &added, Timeline::Rekordbox, &options).unwrap();
    let proof = backup::create(
        &Target::TraktorNml {
            nml_path: nml.clone(),
        },
        &dir.path().join("backups"),
        "test",
    )
    .unwrap();
    apply_unless(
        &|| false,
        &nml,
        &added,
        Timeline::Rekordbox,
        &options,
        &planned,
        &proof,
    )
    .unwrap();
    let after = fs::read_to_string(&nml).unwrap();
    assert_lines_kept(&before, &after);
    assert_eq!(
        parse_file(&nml).unwrap().tracks.len(),
        source.tracks.len() + 1
    );
}

#[test]
fn a_traktor_source_keeps_cues_and_drops_what_cannot_be_timed() {
    let song = |location: &str| crate::model::Track {
        location: location.into(),
        cues: vec![crate::model::Cue {
            slot: Some(0),
            position_ms: 500.0,
            name: String::new(),
            color: None,
        }],
        ..Default::default()
    };
    let mut parsed = ParsedLibrary {
        tracks: vec![
            ("1".into(), song("/nowhere/a.aif")),
            ("2".into(), song("/nowhere/b.mp3")),
        ],
        playlists: Vec::new(),
    };
    // Only the MP3 depends on how its file starts.
    assert_eq!(onto_rekordbox_timeline(&mut parsed), 1);
    assert_eq!(parsed.tracks[0].1.cues[0].position_ms, 500.0);
    assert!(parsed.tracks[1].1.cues.is_empty());
}
