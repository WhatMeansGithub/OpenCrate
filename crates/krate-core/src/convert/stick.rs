//! Exporting playlists to a USB stick in Rekordbox's formats, readable by
//! CDJs and other players: `export.pdb` + analysis files (older players)
//! and OneLibrary (`exportLibrary.db`, newer players), with the audio
//! copied. Built on `baken-export` (MIT), which matched Rekordbox's own
//! export field for field (ROADMAP M6): OpenCrate writes its library as a
//! Rekordbox XML (`convert::rekordbox_xml`) for it and points it at
//! Rekordbox's analysis files.
//!
//! Rules (developer, 2026-10-21): only ever started by hand, always from
//! the library on the computer. The stick's database is rebuilt, so
//! playlists already on the stick that the computer's library also has
//! are exported again with the chosen ones; the others are listed in the
//! preview as leaving the stick's list (their audio stays). The stick's
//! database files are backed up first. Player settings on the stick are
//! left alone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::ParsedLibrary;
use crate::parsers::{rekordbox_pdb, rekordbox_usb};
use crate::sync::playlists::{SEP, snapshot};
use crate::{Error, Result};

/// What an export will do (or did), for the preview.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StickSummary {
    /// Playlists written to the stick (path "Folder / Name").
    pub playlists: Vec<String>,
    /// Of those, ones already on the stick, exported again.
    pub kept_from_stick: Vec<String>,
    /// Playlists on the stick that the computer's library doesn't have:
    /// they leave the stick's list (their audio stays on the stick).
    pub dropped_from_stick: Vec<String>,
    /// Playlists on the stick (kept, not chosen) with songs that aren't in
    /// the computer's library, and how many: the export rewrites them from
    /// the computer's copy, so those songs would leave them. Writing needs
    /// the user's say-so (their music stays on the stick).
    pub stick_only_songs: Vec<(String, usize)>,
    /// Tracks the export writes.
    pub tracks: usize,
    /// Tracks left out, with why (e.g. not analysed in Rekordbox).
    pub skipped: Vec<(String, String)>,
}

/// What an export did.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StickResult {
    pub summary: StickSummary,
    /// Audio files copied, and ones already on the stick unchanged.
    pub copied: usize,
    pub kept: usize,
    pub analysis_files: usize,
    /// The OneLibrary database (newer players) was written.
    pub onelibrary: bool,
    pub onelibrary_error: Option<String>,
    /// Where the stick's previous database files were backed up.
    pub backup_dir: Option<String>,
}

/// Playlist paths already in the stick's Rekordbox export (empty if none).
pub fn stick_playlists(stick: &Path) -> Vec<String> {
    let lib = rekordbox_usb::parse(stick).or_else(|_| rekordbox_pdb::parse(stick));
    lib.map(|l| {
        snapshot(&l)
            .into_iter()
            .filter(|(_, e)| !e.folder)
            .map(|(p, _)| p)
            .collect()
    })
    .unwrap_or_default()
}

/// The tracks of the playlists `paths` (as listed by an import, folders
/// included) of `lib`, each once.
pub fn tracks_in_playlists(lib: &ParsedLibrary, paths: &[String]) -> Vec<crate::model::Track> {
    track_indexes_in_playlists(lib, paths)
        .into_iter()
        .map(|i| lib.tracks[i].1.clone())
        .collect()
}

/// The same tracks as positions in `lib.tracks` (ascending, each once).
pub fn track_indexes_in_playlists(lib: &ParsedLibrary, paths: &[String]) -> Vec<usize> {
    let lists = playlist_tracks(lib);
    let mut seen = BTreeSet::new();
    for path in paths {
        let inside = format!("{path}{SEP}");
        for (name, tracks) in &lists {
            if name == path || name.starts_with(&inside) {
                seen.extend(tracks.iter().copied());
            }
        }
    }
    seen.into_iter().collect()
}

/// The computer's playlists (not folders) by path, with their tracks.
fn playlist_tracks(lib: &ParsedLibrary) -> std::collections::BTreeMap<String, Vec<usize>> {
    use crate::model::PlaylistNode;
    fn walk(
        nodes: &[PlaylistNode],
        prefix: &str,
        out: &mut std::collections::BTreeMap<String, Vec<usize>>,
    ) {
        for n in nodes {
            match n {
                PlaylistNode::Folder { name, children } => {
                    walk(children, &format!("{prefix}{name}{SEP}"), out)
                }
                PlaylistNode::Playlist { name, tracks } => {
                    out.insert(format!("{prefix}{name}"), tracks.clone());
                }
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(&lib.playlists, "", &mut out);
    out
}

/// The computer's playlist a stick playlist is: the same path, else the
/// only one whose path ends with it ("DnB Jungle" on the stick ↔
/// "Imported Playlists / DnB Jungle" on the computer).
fn match_playlist(
    stick_path: &str,
    computer: &std::collections::BTreeMap<String, Vec<usize>>,
) -> Option<String> {
    // Spaces around names don't count (the stick may have them trimmed).
    let norm = |p: &str| p.split(SEP).map(str::trim).collect::<Vec<_>>().join(SEP);
    let stick_path = norm(stick_path);
    if let Some(c) = computer.keys().find(|c| norm(c) == stick_path) {
        return Some(c.clone());
    }
    let suffix = format!("{SEP}{stick_path}");
    let mut found = computer.keys().filter(|c| norm(c).ends_with(&suffix));
    match (found.next(), found.next()) {
        (Some(c), None) => Some(c.clone()),
        _ => None,
    }
}

/// A playlist tree from (path, tracks), folders made as needed.
fn tree_from<'a>(
    items: impl Iterator<Item = (&'a str, Vec<usize>)>,
) -> Vec<crate::model::PlaylistNode> {
    use crate::model::PlaylistNode;
    fn insert(nodes: &mut Vec<PlaylistNode>, parts: &[&str], tracks: Vec<usize>) {
        let [first, rest @ ..] = parts else { return };
        if rest.is_empty() {
            nodes.push(PlaylistNode::Playlist {
                name: first.to_string(),
                tracks,
            });
            return;
        }
        let at = nodes
            .iter()
            .position(|n| matches!(n, PlaylistNode::Folder { name, .. } if name == first))
            .unwrap_or_else(|| {
                nodes.push(PlaylistNode::Folder {
                    name: first.to_string(),
                    children: Vec::new(),
                });
                nodes.len() - 1
            });
        if let PlaylistNode::Folder { children, .. } = &mut nodes[at] {
            insert(children, rest, tracks);
        }
    }
    let mut out = Vec::new();
    for (path, tracks) in items {
        // Names are trimmed: baken-export trims the names it's asked for
        // but not the ones in the XML ("TrollKauk 3 " would never match).
        let parts: Vec<&str> = path.split(SEP).map(str::trim).collect();
        insert(&mut out, &parts, tracks);
    }
    out
}

/// "Folder / Name" → baken's "Folder/Name".
fn baken_path(path: &str) -> String {
    path.split(SEP).map(str::trim).collect::<Vec<_>>().join("/")
}

/// Where an export is, for the progress display: the track just
/// finished, the stick playlists it's in, and the bytes written so far
/// (for the transfer speed).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StickProgress {
    /// "rekordbox" or "engine".
    pub part: &'static str,
    pub done: usize,
    pub total: usize,
    /// File name of the track just finished.
    pub file: String,
    pub playlists: Vec<String>,
    /// Its audio was copied (rather than already on the stick).
    pub copied: bool,
    /// Audio bytes copied so far in this part.
    pub bytes: u64,
}

/// Everything an export needs, worked out without writing to the stick.
pub struct StickPlan {
    pub summary: StickSummary,
    plan: baken_export::Plan,
    /// Stick playlists of each track (by path key of its file).
    lists: std::collections::HashMap<String, Vec<String>>,
    /// Holds the temporary XML for as long as the plan lives.
    _work: tempfile::TempDir,
}

/// The export rebuilds the stick's Rekordbox database from the computer's
/// library, so a playlist already on the stick that isn't being exported is
/// rewritten from the computer's copy. A song only the stick has (e.g. a
/// playlist made on the stick or imported from it, whose songs aren't in the
/// computer's Rekordbox, or a song since removed from it) would silently
/// vanish from it, even leaving it empty (found 2026-10-27). Name those
/// playlists, with how many songs each would lose; the export then needs
/// the user's say-so (`StickSummary::stick_only_songs`).
fn stick_songs_at_risk(
    stick: &Path,
    targets: &std::collections::BTreeMap<String, String>,
    chosen: &[String],
    on_computer: &std::collections::BTreeMap<String, Vec<usize>>,
    computer: &ParsedLibrary,
) -> Vec<(String, usize)> {
    let Ok(on_stick_lib) = rekordbox_usb::parse(stick).or_else(|_| rekordbox_pdb::parse(stick))
    else {
        return Vec::new();
    };
    let on_stick = playlist_tracks(&on_stick_lib);
    let norm = |p: &str| p.split(SEP).map(str::trim).collect::<Vec<_>>().join(SEP);
    let matcher = Matcher::new(computer);
    let mut at_risk = Vec::new();
    for (target, c) in targets {
        // A chosen playlist is meant to become the computer's version.
        if chosen.contains(c) {
            continue;
        }
        let Some(stick_tracks) = on_stick
            .iter()
            .find(|(p, _)| norm(p) == norm(target))
            .map(|(_, t)| t)
        else {
            continue;
        };
        let kept: BTreeSet<usize> = on_computer[c].iter().copied().collect();
        let lost = stick_tracks
            .iter()
            .filter(|&&i| {
                !matcher
                    .find(&on_stick_lib.tracks[i].1, &kept)
                    .is_some_and(|m| kept.contains(&m))
            })
            .count();
        if lost > 0 {
            at_risk.push((norm(target), lost));
        }
    }
    at_risk
}

/// Plan exporting `chosen` playlists (paths) of `lib` (a Rekordbox
/// library whose analysis files are under `analysis_root`, its `share`
/// folder) to the stick mounted at `stick`. `lib` must have been read with
/// its analysis files: tracks are matched to them by file name and
/// beatgrid. `library_id` is the library's own id (`djmdProperty.DBID`):
/// written on the stick with each track's Rekordbox id, so Rekordbox knows
/// the stick and its tracks as its own.
pub fn plan(
    lib: &ParsedLibrary,
    analysis_root: &Path,
    stick: &Path,
    chosen: &[String],
    library_id: Option<u32>,
) -> Result<StickPlan> {
    if !stick.is_dir() {
        return Err(Error::NotFound(stick.to_path_buf()));
    }
    // The computer's playlists: path → tracks.
    let on_computer = playlist_tracks(lib);
    if let Some(missing) = chosen.iter().find(|p| !on_computer.contains_key(*p)) {
        return Err(Error::Unsupported(format!(
            "there's no playlist \"{missing}\" in this library"
        )));
    }
    // Where each playlist goes on the stick (target path → the computer's
    // playlist it's written from). A playlist already on the stick keeps
    // its place there, also when the stick's folders differ from the
    // computer's (e.g. a folder's playlists exported at the top level).
    let on_stick = stick_playlists(stick);
    let mut summary = StickSummary::default();
    let mut targets: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut placed: BTreeSet<String> = BTreeSet::new();
    for s in on_stick {
        match match_playlist(&s, &on_computer) {
            Some(c) => {
                if !chosen.contains(&c) {
                    summary.kept_from_stick.push(s.clone());
                }
                placed.insert(c.clone());
                targets.insert(s, c);
            }
            None => summary.dropped_from_stick.push(s),
        }
    }
    for c in chosen {
        if !placed.contains(c) {
            targets.insert(c.clone(), c.clone());
        }
    }
    summary.playlists = targets
        .keys()
        .map(|t| t.split(SEP).map(str::trim).collect::<Vec<_>>().join(SEP))
        .collect();
    let staged_source = lib;
    // The library as the stick will hold it: its tracks, in the stick's
    // playlist tree.
    let staged = ParsedLibrary {
        tracks: lib.tracks.clone(),
        playlists: tree_from(
            targets
                .iter()
                .map(|(t, c)| (t.as_str(), on_computer[c].clone())),
        ),
    };
    let mut lists: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for (target, c) in &targets {
        let name = target
            .split(SEP)
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(SEP);
        for &i in &on_computer[c] {
            let key = crate::sync::identity::path_key(&lib.tracks[i].1.location);
            let entry = lists.entry(key).or_default();
            if !entry.contains(&name) {
                entry.push(name.clone());
            }
        }
    }
    let lib = &staged;
    summary.stick_only_songs =
        stick_songs_at_risk(stick, &targets, chosen, &on_computer, staged_source);

    let work = tempfile::Builder::new().prefix("krate-stick-").tempdir()?;
    let xml = work.path().join("collection.xml");
    std::fs::write(
        &xml,
        crate::convert::rekordbox_xml::write(lib, Some(&summary.playlists)),
    )?;
    let options = baken_export::Options {
        xml,
        device: stick.to_path_buf(),
        playlists: summary.playlists.iter().map(|p| baken_path(p)).collect(),
        // baken looks for <root>/<xx>/<id>/ANLZ0000.DAT.
        anlz_roots: vec![{
            let usbanlz = analysis_root.join("PIONEER/USBANLZ");
            if usbanlz.is_dir() {
                usbanlz
            } else {
                analysis_root.to_path_buf()
            }
        }],
        no_settings: true,
        // A track whose Rekordbox analysis is missing or no longer fits its
        // grid (changed in OpenCrate, or the analysis of another file of
        // the same name) gets its analysis files made from the audio and
        // the grid, instead of being left out.
        generate_analysis: true,
        onelibrary: true,
        artwork: true,
        // Each file and playlist keeps its number from the stick's last
        // export: players' history and Rekordbox's records of the stick
        // stay right, and Engine DJ doesn't see new tracks.
        stick_ids: {
            let kept = rekordbox_pdb::stick_numbers(stick);
            let mut ids = baken_export::build::StickIds {
                tracks: kept.tracks,
                playlists: kept.playlists,
                ..Default::default()
            };
            if let Some(id) = library_id {
                ids.master_db_id = id;
            }
            ids
        },
        ..Default::default()
    };
    let plan = baken_export::plan(&options)
        .map_err(|e| Error::Unsupported(format!("stick export: {e}")))?;
    summary.tracks = plan.tracks.len();
    summary.skipped = plan
        .skipped
        .iter()
        .map(|s| (s.name.clone(), s.reason.clone()))
        .collect();
    Ok(StickPlan {
        summary,
        plan,
        lists,
        _work: work,
    })
}

impl StickPlan {
    /// Each exported track's file on the computer and its place on the
    /// stick (`/Contents/...`).
    pub fn music(&self) -> Vec<(PathBuf, String)> {
        self.plan
            .tracks
            .iter()
            .map(|t| (t.source.clone(), t.device.usb_path.clone()))
            .collect()
    }

    /// The stick playlists a track (its file on the computer) is in.
    fn lists_of(&self, source: &Path) -> Vec<String> {
        self.lists
            .get(&crate::sync::identity::path_key(&source.to_string_lossy()))
            .cloned()
            .unwrap_or_default()
    }
}

/// A file's name, for showing.
fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ---- Engine DJ on the stick ----
//
// The stick's `Engine Library` gets the same playlists through OpenCrate's
// Engine sync (Merge: nothing on the stick is removed; MP3 cue offset;
// grids locked), its tracks pointing at the music under `/Contents` on the
// stick: the files the Rekordbox export copied, or copied here when only
// Engine DJ is written. A stick without an Engine Library gets a new, empty
// one first (`engine_new`).

/// The stick's Engine DJ library folder.
pub fn engine_dir(stick: &Path) -> PathBuf {
    stick.join("Engine Library")
}

/// Whether the stick has an Engine DJ library to write into.
pub fn has_engine(stick: &Path) -> bool {
    crate::parsers::engine_dj::database_path(&engine_dir(stick)).is_file()
}

/// `lib` cut down to the playlists `paths` and their tracks, with each
/// track's location moved by `relocate` (path key → new location); tracks
/// not in it are left out.
fn subset(
    lib: &ParsedLibrary,
    paths: &[String],
    relocate: &std::collections::HashMap<String, String>,
) -> ParsedLibrary {
    use crate::model::PlaylistNode;
    use crate::sync::identity::path_key;
    let wanted: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let mut index: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut tracks = Vec::new();
    fn walk(
        nodes: &[PlaylistNode],
        prefix: &str,
        wanted: &BTreeSet<&str>,
        lib: &ParsedLibrary,
        relocate: &std::collections::HashMap<String, String>,
        index: &mut std::collections::HashMap<usize, usize>,
        tracks: &mut Vec<(String, crate::model::Track)>,
    ) -> Vec<PlaylistNode> {
        let mut out = Vec::new();
        for n in nodes {
            match n {
                PlaylistNode::Folder { name, children } => {
                    let kids = walk(
                        children,
                        &format!("{prefix}{name}{SEP}"),
                        wanted,
                        lib,
                        relocate,
                        index,
                        tracks,
                    );
                    if !kids.is_empty() {
                        out.push(PlaylistNode::Folder {
                            name: name.clone(),
                            children: kids,
                        });
                    }
                }
                PlaylistNode::Playlist { name, tracks: list }
                    if wanted.contains(format!("{prefix}{name}").as_str()) =>
                {
                    let mut mine = Vec::new();
                    for &i in list {
                        let (id, t) = &lib.tracks[i];
                        let Some(new) = relocate.get(&path_key(&t.location)) else {
                            continue;
                        };
                        let at = *index.entry(i).or_insert_with(|| {
                            let mut t = t.clone();
                            t.location = new.clone();
                            tracks.push((id.clone(), t));
                            tracks.len() - 1
                        });
                        mine.push(at);
                    }
                    out.push(PlaylistNode::Playlist {
                        name: name.clone(),
                        tracks: mine,
                    });
                }
                PlaylistNode::Playlist { .. } => {}
            }
        }
        out
    }
    let playlists = walk(
        &lib.playlists,
        "",
        &wanted,
        lib,
        relocate,
        &mut index,
        &mut tracks,
    );
    ParsedLibrary { tracks, playlists }
}

/// Copy `from` to `to` (a temporary file renamed into place), unless a file
/// of the same size is there already. Returns whether it copied.
fn copy_music(from: &Path, to: &Path) -> Result<bool> {
    let size = std::fs::metadata(from)?.len();
    if std::fs::metadata(to).is_ok_and(|m| m.len() == size) {
        return Ok(false);
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = to.with_extension("krate-copy");
    std::fs::copy(from, &tmp)?;
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, to)?;
    Ok(true)
}

/// Where each exported track's Engine DJ row on the stick should point,
/// by the source file's path key: its file under `/Contents`, unless Engine
/// DJ's library on the stick already has that song under another path (its
/// own export's copy in `Engine Library/Music`, or its import of the
/// stick's Rekordbox export): then that row is used, so the song isn't
/// added twice. Same song = the same file size (of the source or of its
/// copy on the stick), else the same title and artist (for Engine's import
/// rows, which have no artist, the same file type) with a size within
/// 1 MB (Engine writes its tags into the files it copies), else the only
/// track like that.
fn engine_locations(
    lib: &ParsedLibrary,
    plan: &StickPlan,
) -> std::collections::HashMap<String, String> {
    use crate::model::Track;
    use crate::sync::identity::path_key;
    use std::collections::HashMap;
    let stick = &plan.plan.device;
    let engine = crate::parsers::engine_dj::parse(&engine_dir(stick)).ok();
    let rows: Vec<&Track> = engine
        .iter()
        .flat_map(|l| l.tracks.iter().map(|(_, t)| t))
        .collect();
    let known: BTreeSet<String> = rows.iter().map(|t| path_key(&t.location)).collect();
    let lower = |s: &str| s.trim().to_lowercase();
    let extension = |p: &str| {
        Path::new(p)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let mut by_size: HashMap<u64, Vec<&Track>> = HashMap::new();
    let mut by_title: HashMap<String, Vec<&Track>> = HashMap::new();
    for &t in &rows {
        if let Some(size) = t.file_size_bytes.filter(|&s| s > 0) {
            by_size.entry(size).or_default().push(t);
        }
        by_title.entry(lower(&t.title)).or_default().push(t);
    }
    let sources: HashMap<String, &Track> = lib
        .tracks
        .iter()
        .map(|(_, t)| (path_key(&t.location), t))
        .collect();
    let mut out = HashMap::new();
    for (source, usb) in plan.music() {
        let key = path_key(&source.to_string_lossy());
        let on_stick = stick.join(usb.trim_start_matches('/'));
        let mut target = on_stick.to_string_lossy().into_owned();
        if !known.contains(&path_key(&target)) {
            let ours = sources.get(&key);
            let title = ours.map(|t| lower(&t.title)).unwrap_or_default();
            let artist = ours.map(|t| lower(&t.artist)).unwrap_or_default();
            let by_file_size = |size: u64| {
                by_size.get(&size).and_then(|c| match c.as_slice() {
                    [one] => Some(*one),
                    many => many.iter().copied().find(|t| lower(&t.title) == title),
                })
            };
            let sizes: Vec<u64> = [source.as_path(), on_stick.as_path()]
                .into_iter()
                .filter_map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
                .collect();
            // The same title, by the same artist (or, for Engine's import
            // rows, which have no artist, the same file type).
            let same_song = |t: &&Track| {
                let theirs = lower(&t.artist);
                if theirs.is_empty() {
                    extension(&t.location) == extension(&source.to_string_lossy())
                } else {
                    theirs == artist
                }
            };
            // Engine DJ writes its tags into the files it copies, so its
            // copy can be a little bigger: within 1 MB counts, the closest
            // first; of several equal copies (a library holding a song
            // twice), the first.
            let off = |t: &Track| {
                let theirs = t.file_size_bytes.unwrap_or(0);
                sizes
                    .iter()
                    .map(|s| s.abs_diff(theirs))
                    .min()
                    .unwrap_or(u64::MAX)
            };
            let twin = sizes.iter().find_map(|&s| by_file_size(s)).or_else(|| {
                let candidates: Vec<&Track> = by_title
                    .get(&title)
                    .filter(|_| !title.is_empty())
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|t| same_song(t))
                    .collect();
                let close = candidates
                    .iter()
                    .copied()
                    .filter(|t| off(t) <= 1 << 20)
                    .min_by_key(|t| off(t));
                close.or(match candidates.as_slice() {
                    [one] => Some(*one),
                    _ => None,
                })
            });
            if let Some(t) = twin {
                target = t.location.clone();
            }
        }
        out.insert(key, target);
    }
    out
}

/// What writing the stick's Engine DJ library would cover, for the
/// preview.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EnginePreview {
    /// The stick has an Engine Library to write into.
    pub has_library: bool,
    pub playlists: Vec<String>,
    pub tracks: usize,
    /// Of those, tracks Engine DJ's library on the stick doesn't have yet.
    pub new_tracks: usize,
    /// Their names ("Artist - Title"), for the preview's details.
    pub new_names: Vec<String>,
    /// Tracks already on the stick that get the waveform Engine DJ would
    /// otherwise make when loading them.
    #[serde(default)]
    pub waveforms: usize,
    /// Tracks already on the stick whose info (title, artist, ...) or rating
    /// changed on the computer; they're updated.
    #[serde(default)]
    pub updated: usize,
}

/// The Engine DJ part of an export of `chosen`, for the preview.
pub fn engine_preview(lib: &ParsedLibrary, plan: &StickPlan, chosen: &[String]) -> EnginePreview {
    let sub = subset(lib, chosen, &engine_locations(lib, plan));
    let dir = engine_dir(&plan.plan.device);
    let summary = crate::convert::engine_dj::plan(&sub, &dir, &engine_options()).ok();
    let waveforms = summary.as_ref().map_or(0, |s| s.waveforms_missing);
    let updated = summary.as_ref().map_or(0, |s| s.tracks_updated.len());
    let added = summary.map(|s| s.tracks_added);
    let new_tracks = added.as_ref().map_or(sub.tracks.len(), Vec::len);
    let new_names = added.unwrap_or_default();
    EnginePreview {
        has_library: has_engine(&plan.plan.device),
        playlists: chosen.to_vec(),
        tracks: sub.tracks.len(),
        new_tracks,
        new_names,
        waveforms,
        updated,
    }
}

fn engine_options() -> crate::convert::SyncOptions {
    crate::convert::SyncOptions {
        lock_beatgrids: true,
        // The stick is a copy: an edit made on the computer reaches it.
        refresh_tags: true,
        ..Default::default()
    }
}

/// Write the playlists `chosen` (of the planned export) into the stick's
/// Engine DJ library. With `copy`, the music is copied to the stick first
/// (when the Rekordbox export didn't just do it). The Engine database is
/// backed up first; Engine DJ must be closed.
///
/// Songs Engine needs a waveform for and that have none made yet are
/// decoded first (`part: "waveform"` progress); `save_overview(file,
/// overview)` is called for each, so the caller can keep it for next time.
pub fn export_engine(
    lib: &ParsedLibrary,
    plan: &StickPlan,
    chosen: &[String],
    backups_root: &Path,
    copy: bool,
    save_overview: &(dyn Fn(&str, &[u8]) + Sync),
    progress: impl Fn(&StickProgress),
) -> Result<crate::convert::SyncSummary> {
    use crate::backup::{self, Target};
    use crate::convert::engine_dj;
    let stick = plan.plan.device.clone();
    let dir = engine_dir(&stick);
    // A stick Engine DJ hasn't set up gets a new, empty library (also on
    // computers without Engine DJ).
    if !has_engine(&stick) {
        crate::convert::engine_new::create_library(&dir)?;
    }
    let music = plan.music();
    let relocate = engine_locations(lib, plan);
    let mut bytes = 0;
    for (n, (source, usb)) in music.iter().enumerate() {
        let on_stick = stick.join(usb.trim_start_matches('/'));
        // A song Engine DJ has under another path needs no copy.
        let elsewhere = relocate
            .get(&crate::sync::identity::path_key(&source.to_string_lossy()))
            .is_some_and(|t| {
                crate::sync::identity::path_key(t)
                    != crate::sync::identity::path_key(&on_stick.to_string_lossy())
            });
        if copy {
            let copied = !elsewhere && copy_music(source, &on_stick)?;
            if copied {
                bytes += std::fs::metadata(&on_stick).map(|m| m.len()).unwrap_or(0);
            }
            progress(&StickProgress {
                part: "engine",
                done: n + 1,
                total: music.len(),
                file: file_name(source),
                playlists: plan.lists_of(source),
                copied,
                bytes,
            });
        }
    }
    let mut sub = subset(lib, chosen, &relocate);
    let options = engine_options();
    // Waveforms Engine would otherwise make itself: decode the songs that
    // need one (their files on the computer), showing how far it is.
    let needed: BTreeSet<String> = engine_dj::overviews_needed(&sub, &dir, &options)?
        .iter()
        .map(|l| crate::sync::identity::path_key(l))
        .collect();
    let original: std::collections::HashMap<String, &str> = lib
        .tracks
        .iter()
        .filter_map(|(_, t)| {
            let key = crate::sync::identity::path_key(&t.location);
            relocate
                .get(&key)
                .map(|new| (crate::sync::identity::path_key(new), t.location.as_str()))
        })
        .collect();
    let todo: Vec<usize> = (0..sub.tracks.len())
        .filter(|&i| {
            let t = &sub.tracks[i].1;
            t.engine_overview.is_empty()
                && needed.contains(&crate::sync::identity::path_key(&t.location))
        })
        .collect();
    for (n, &i) in todo.iter().enumerate() {
        let key = crate::sync::identity::path_key(&sub.tracks[i].1.location);
        // The song's file on the computer, not the copy on the stick.
        let from = original
            .get(&key)
            .copied()
            .unwrap_or(&sub.tracks[i].1.location)
            .to_string();
        if let Ok(raw) = crate::audio::waveform::engine_overview_of_file(Path::new(&from))
            && !raw.is_empty()
        {
            save_overview(&from, &raw);
            sub.tracks[i].1.engine_overview = raw;
        }
        progress(&StickProgress {
            part: "waveform",
            done: n + 1,
            total: todo.len(),
            file: file_name(Path::new(&from)),
            playlists: Vec::new(),
            copied: false,
            bytes: 0,
        });
    }
    let summary = engine_dj::plan(&sub, &dir, &options)?;
    let proof = backup::create(
        &Target::EngineDj {
            library_dir: dir.clone(),
        },
        backups_root,
        "before stick export",
    )?;
    let done = engine_dj::apply(&sub, &dir, &options, &summary, &proof, backups_root)?;
    log::info!(
        "stick export to {} (Engine DJ): {} tracks added, {} playlists created",
        dir.display(),
        done.tracks_added.len(),
        done.playlists_created.len()
    );
    Ok(done)
}

/// Copy the stick's current database files into `backups_root/sticks/
/// <name>/<time>`, so a bad export can be put back.
fn backup_stick(stick: &Path, backups_root: &Path) -> Result<Option<PathBuf>> {
    let rb = stick.join("PIONEER/rekordbox");
    let files: Vec<PathBuf> = ["export.pdb", "exportExt.pdb", "exportLibrary.db"]
        .iter()
        .map(|f| rb.join(f))
        .filter(|p| p.is_file())
        .collect();
    if files.is_empty() {
        return Ok(None);
    }
    let name = stick
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "stick".into());
    let (y, mo, d, h, mi, s) = crate::util::utc_from_unix(crate::util::now_unix());
    let dir = backups_root
        .join("sticks")
        .join(name)
        .join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"));
    std::fs::create_dir_all(&dir)?;
    for f in &files {
        let to = dir.join(f.file_name().unwrap_or_default());
        std::fs::copy(f, &to)?;
        if std::fs::metadata(&to)?.len() != std::fs::metadata(f)?.len() {
            return Err(Error::BackupVerification(format!(
                "{} didn't copy completely",
                f.display()
            )));
        }
    }
    log::info!("stick backup: {}", dir.display());
    Ok(Some(dir))
}

/// Progress of an export, from baken's "file done" calls. A track counts
/// as copied when its file on the stick isn't the one that was there
/// before the export (size or time changed, or new).
struct Progress<'a, F: Fn(&StickProgress) + Sync> {
    plan: &'a StickPlan,
    /// Source file → its file on the stick, and that file's (size, time)
    /// before the export.
    dest: std::collections::HashMap<PathBuf, (PathBuf, Option<FileStamp>)>,
    bytes: std::sync::atomic::AtomicU64,
    report: F,
}

type FileStamp = (u64, Option<std::time::SystemTime>);

fn stamp(path: &Path) -> Option<FileStamp> {
    std::fs::metadata(path)
        .ok()
        .map(|m| (m.len(), m.modified().ok()))
}

impl<F: Fn(&StickProgress) + Sync> baken_core::Progress for Progress<'_, F> {
    fn on_file_done(&self, done: usize, total: usize, file: &Path) {
        use std::sync::atomic::Ordering;
        let (copied, size) = match self.dest.get(file) {
            Some((dest, before)) => {
                let now = stamp(dest);
                (now.is_some() && now != *before, now.map_or(0, |s| s.0))
            }
            None => (false, 0),
        };
        let bytes = if copied {
            self.bytes.fetch_add(size, Ordering::Relaxed) + size
        } else {
            self.bytes.load(Ordering::Relaxed)
        };
        (self.report)(&StickProgress {
            part: "rekordbox",
            done,
            total,
            file: file_name(file),
            playlists: self.plan.lists_of(file),
            copied,
            bytes,
        });
    }
}

/// Back up the stick's database, then export. `progress` is called as
/// each track finishes.
pub fn export(
    plan: &StickPlan,
    backups_root: &Path,
    progress: impl Fn(&StickProgress) + Sync,
) -> Result<StickResult> {
    let backup_dir = backup_stick(&plan.plan.device, backups_root)?;
    let progress = Progress {
        plan,
        dest: plan
            .music()
            .into_iter()
            .map(|(source, usb)| {
                let dest = plan.plan.device.join(usb.trim_start_matches('/'));
                let before = stamp(&dest);
                (source, (dest, before))
            })
            .collect(),
        bytes: Default::default(),
        report: progress,
    };
    let report = baken_export::export(&plan.plan, &progress, &baken_core::CancelToken::new())
        .map_err(|e| Error::Unsupported(format!("stick export: {e}")))?;
    log::info!(
        "stick export to {}: {} playlists, {} tracks ({} copied, {} kept), OneLibrary {}",
        plan.plan.device.display(),
        plan.summary.playlists.len(),
        plan.summary.tracks,
        report.copied,
        report.kept,
        report.onelibrary_written
    );
    Ok(StickResult {
        summary: plan.summary.clone(),
        copied: report.copied,
        kept: report.kept,
        analysis_files: report.anlz_files,
        onelibrary: report.onelibrary_written,
        onelibrary_error: report.onelibrary_error,
        backup_dir: backup_dir.map(|d| d.to_string_lossy().into_owned()),
    })
}

// ---- Importing playlists from a stick ----
//
// By hand only (developer, 2026-10-21): playlists on a stick (made on
// another computer, or on the players) go into a library on this
// computer. The stick's tracks are copies, so they're matched to the
// computer's own files; nothing is copied from the stick. Like Merge, it
// only adds: missing playlists and folders are created, existing ones get
// the tracks they lack, in the stick's order.

/// One stick playlist in an import.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportPlaylist {
    /// Its path on the stick.
    pub stick_path: String,
    /// Where it goes in the computer's library.
    pub path: String,
    /// The computer's library has it already (it gets the missing tracks).
    pub exists: bool,
    /// Its tracks found on the computer, and how many of them it gains.
    pub matched: usize,
    pub added: usize,
    /// Tracks the computer's library doesn't have ("Artist - Title"): left
    /// out, or (with `bring_in`) listed in `brought` instead.
    pub missing: Vec<String>,
    /// Tracks only the stick has, that this import copies to the computer
    /// ("Artist - Title").
    #[serde(default)]
    pub brought: Vec<String>,
}

/// What an import from a stick will do: per playlist, and the edits.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportPlan {
    pub playlists: Vec<ImportPlaylist>,
    pub edits: Vec<crate::convert::PathEdit>,
}

/// Finds the computer's track a stick track is a copy of, by content
/// (`songs::SongIndex`; file names can't be used: Rekordbox shortens them
/// on sticks).
struct Matcher<'a> {
    index: crate::songs::SongIndex<'a>,
}

impl<'a> Matcher<'a> {
    fn new(lib: &'a ParsedLibrary) -> Self {
        Matcher {
            index: crate::songs::SongIndex::new(lib.tracks.iter().map(|(_, t)| t)),
        }
    }

    /// `prefer`: tracks to take when several fit (e.g. the ones already
    /// in the playlist); else the first, since a library can hold the same
    /// song twice.
    fn find(&self, t: &crate::model::Track, prefer: &BTreeSet<usize>) -> Option<usize> {
        let found = self.index.find(t)?;
        // A title alone is no proof: that song is treated as not there.
        if found.certainty == crate::songs::Certainty::Unsure {
            return None;
        }
        match found.indexes.as_slice() {
            [i] => Some(*i),
            many => many
                .iter()
                .find(|i| prefer.contains(i))
                .or(many.first())
                .copied(),
        }
    }
}

/// Plan importing the playlists `chosen` (paths) of the stick library
/// `stick` into the computer's library `computer`. A stick playlist goes
/// where the computer has it (same path, else the only one ending with its
/// path), else to the same path, its folders created.
///
/// With `bring_in`, a track the computer's library lacks is not left out:
/// the plan adds it by its place on the stick, and saving the plan into
/// OpenCrate's own library copies its audio to the import folder
/// (`features::library::bring_in_from_devices`).
pub fn import_plan(
    stick: &ParsedLibrary,
    computer: &ParsedLibrary,
    chosen: &[String],
    bring_in: bool,
) -> Result<ImportPlan> {
    use crate::convert::PathEdit;
    let on_stick = playlist_tracks(stick);
    let on_computer = playlist_tracks(computer);
    // Folders the computer has (and ones the plan creates).
    let mut folders: BTreeSet<String> = snapshot(computer)
        .into_iter()
        .filter(|(_, e)| e.folder)
        .map(|(p, _)| p)
        .collect();
    let matcher = Matcher::new(computer);
    let mut plan = ImportPlan::default();
    for stick_path in chosen {
        let Some(tracks) = on_stick.get(stick_path) else {
            return Err(Error::Unsupported(format!(
                "there's no playlist \"{stick_path}\" on the stick"
            )));
        };
        let existing = match_playlist(stick_path, &on_computer);
        let path = existing.clone().unwrap_or_else(|| {
            let parts: Vec<&str> = stick_path.split(SEP).map(str::trim).collect();
            let (name, parent) = parts.split_last().unwrap_or((&"", &[]));
            // Into the computer's folder of that name, if it has one
            // ("VanKost" ↔ "Imported Playlists / VanKost").
            let as_map: std::collections::BTreeMap<String, Vec<usize>> =
                folders.iter().map(|f| (f.clone(), Vec::new())).collect();
            match parent.is_empty() {
                true => name.to_string(),
                false => {
                    let parent = parent.join(SEP);
                    let parent = match_playlist(&parent, &as_map).unwrap_or(parent);
                    format!("{parent}{SEP}{name}")
                }
            }
        });
        let has: BTreeSet<usize> = existing
            .as_ref()
            .map(|p| on_computer[p].iter().copied().collect())
            .unwrap_or_default();
        let mut item = ImportPlaylist {
            stick_path: stick_path.clone(),
            path: path.clone(),
            exists: existing.is_some(),
            ..Default::default()
        };
        let mut add = Vec::new();
        for &i in tracks {
            let t = &stick.tracks[i].1;
            match matcher.find(t, &has) {
                Some(c) => {
                    item.matched += 1;
                    let location = &computer.tracks[c].1.location;
                    if !has.contains(&c) && !add.contains(location) {
                        add.push(location.clone());
                    }
                }
                None => {
                    let name = if t.artist.is_empty() {
                        t.title.clone()
                    } else {
                        format!("{} - {}", t.artist, t.title)
                    };
                    if bring_in {
                        if !add.contains(&t.location) {
                            add.push(t.location.clone());
                        }
                        item.brought.push(name);
                    } else {
                        item.missing.push(name);
                    }
                }
            }
        }
        item.added = add.len();
        if existing.is_none() {
            // Its folders first, outermost first.
            let parts: Vec<&str> = path.split(SEP).collect();
            for n in 1..parts.len() {
                let folder = parts[..n].join(SEP);
                if folders.insert(folder.clone()) {
                    plan.edits.push(PathEdit::Create {
                        path: folder,
                        folder: true,
                        after: None,
                    });
                }
            }
            plan.edits.push(PathEdit::Create {
                path: path.clone(),
                folder: false,
                after: None,
            });
        }
        if !add.is_empty() {
            plan.edits.push(PathEdit::AddTracks {
                path,
                locations: add,
            });
        }
        plan.playlists.push(item);
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(
        title: &str,
        artist: &str,
        location: &str,
        size: u64,
        secs: f64,
    ) -> (String, crate::model::Track) {
        (
            location.to_string(),
            crate::model::Track {
                title: title.into(),
                artist: artist.into(),
                location: location.into(),
                file_size_bytes: Some(size),
                duration_ms: Some(secs * 1000.0),
                ..Default::default()
            },
        )
    }

    #[test]
    fn stick_playlists_import_by_matching_tracks() {
        use crate::convert::PathEdit;
        use crate::model::PlaylistNode as N;
        let computer = ParsedLibrary {
            tracks: vec![
                track("Scenic Route", "Ak-One", "/m/a.aiff", 100, 300.0),
                track("Bushcraft", "Ak-One", "/m/b.aiff", 200, 310.0),
                track("Sunbeam", "ANNĒ", "/m/c.aiff", 300, 320.0),
            ],
            playlists: vec![N::Folder {
                name: "Imported Playlists".into(),
                children: vec![
                    N::Playlist {
                        name: "House".into(),
                        tracks: vec![0],
                    },
                    N::Folder {
                        name: "Old".into(),
                        children: vec![],
                    },
                ],
            }],
        };
        let stick = ParsedLibrary {
            tracks: vec![
                // Same file (size), shortened name.
                track(
                    "Scenic Route",
                    "AK-ONE",
                    "/s/Contents/AK-ONE/x/02 Scen.aiff",
                    100,
                    300.0,
                ),
                // Tags changed since (size differs): artist + title.
                track("Bushcraft", "AK ONE", "/s/Contents/b.aiff", 201, 310.5),
                track("Sunbeam", "ANNĒ", "/s/Contents/c.aiff", 999, 320.0),
                track("Not Here", "Nobody", "/s/Contents/d.aiff", 400, 200.0),
            ],
            playlists: vec![
                N::Playlist {
                    name: "House".into(),
                    tracks: vec![0, 1],
                },
                N::Folder {
                    name: "Gigs".into(),
                    children: vec![N::Playlist {
                        name: "Friday".into(),
                        tracks: vec![2, 3],
                    }],
                },
                N::Folder {
                    name: "Old".into(),
                    children: vec![N::Playlist {
                        name: "Empty".into(),
                        tracks: vec![],
                    }],
                },
            ],
        };
        let plan = import_plan(
            &stick,
            &computer,
            &[
                "House".to_string(),
                "Gigs / Friday".to_string(),
                "Old / Empty".to_string(),
            ],
            false,
        )
        .unwrap();
        let house = &plan.playlists[0];
        assert_eq!(house.path, "Imported Playlists / House");
        assert!(house.exists);
        assert_eq!((house.matched, house.added), (2, 1));
        let friday = &plan.playlists[1];
        assert!(!friday.exists);
        assert_eq!((friday.matched, friday.added), (1, 1));
        assert_eq!(friday.missing, ["Nobody - Not Here"]);
        assert_eq!(
            plan.edits,
            vec![
                PathEdit::AddTracks {
                    path: "Imported Playlists / House".into(),
                    locations: vec!["/m/b.aiff".into()],
                },
                PathEdit::Create {
                    path: "Gigs".into(),
                    folder: true,
                    after: None,
                },
                PathEdit::Create {
                    path: "Gigs / Friday".into(),
                    folder: false,
                    after: None,
                },
                PathEdit::AddTracks {
                    path: "Gigs / Friday".into(),
                    locations: vec!["/m/c.aiff".into()],
                },
                // Into the computer's folder of that name.
                PathEdit::Create {
                    path: "Imported Playlists / Old / Empty".into(),
                    folder: false,
                    after: None,
                },
            ]
        );
    }

    #[test]
    fn bringing_in_adds_tracks_the_computer_lacks_by_their_place_on_the_stick() {
        use crate::convert::PathEdit;
        use crate::model::PlaylistNode as N;
        let computer = ParsedLibrary {
            tracks: vec![track("Have", "A", "/m/have.mp3", 100, 200.0)],
            playlists: vec![],
        };
        let stick = ParsedLibrary {
            tracks: vec![
                track("Have", "A", "/Volumes/S/Contents/x.mp3", 100, 200.0),
                track("New", "B", "/Volumes/S/Contents/new.mp3", 555, 180.0),
            ],
            playlists: vec![N::Playlist {
                name: "Set".into(),
                tracks: vec![0, 1],
            }],
        };
        let plan = import_plan(&stick, &computer, &["Set".to_string()], true).unwrap();
        let set = &plan.playlists[0];
        assert_eq!((set.matched, set.added), (1, 2));
        assert_eq!(set.brought, ["B - New"]);
        assert!(set.missing.is_empty());
        assert!(plan.edits.contains(&PathEdit::AddTracks {
            path: "Set".into(),
            locations: vec!["/m/have.mp3".into(), "/Volumes/S/Contents/new.mp3".into()],
        }));
        // Without it the new one is left out, as before.
        let plan = import_plan(&stick, &computer, &["Set".to_string()], false).unwrap();
        assert_eq!(plan.playlists[0].missing, ["B - New"]);
    }

    #[test]
    fn stick_playlists_match_by_path_end() {
        let computer: std::collections::BTreeMap<String, Vec<usize>> = [
            ("Imported Playlists / DnB Jungle", vec![0]),
            ("Imported Playlists / VanKost / Housy", vec![1]),
            ("A / Techno", vec![2]),
            ("B / Techno", vec![3]),
            ("Levi Dry", vec![4]),
        ]
        .into_iter()
        .map(|(p, t)| (p.to_string(), t))
        .collect();
        assert_eq!(
            match_playlist("Levi Dry", &computer).as_deref(),
            Some("Levi Dry")
        );
        assert_eq!(
            match_playlist("DnB Jungle", &computer).as_deref(),
            Some("Imported Playlists / DnB Jungle")
        );
        assert_eq!(
            match_playlist("VanKost / Housy", &computer).as_deref(),
            Some("Imported Playlists / VanKost / Housy")
        );
        assert_eq!(
            match_playlist("Techno", &computer),
            None,
            "two candidates: not a match"
        );
        assert_eq!(match_playlist("Gone", &computer), None);
    }

    #[test]
    fn trees_are_built_from_paths() {
        use crate::model::PlaylistNode as N;
        let t = tree_from([("A / X", vec![1]), ("A / Y", vec![2]), ("Z", vec![3])].into_iter());
        assert_eq!(
            t,
            vec![
                N::Folder {
                    name: "A".into(),
                    children: vec![
                        N::Playlist {
                            name: "X".into(),
                            tracks: vec![1]
                        },
                        N::Playlist {
                            name: "Y".into(),
                            tracks: vec![2]
                        },
                    ],
                },
                N::Playlist {
                    name: "Z".into(),
                    tracks: vec![3]
                },
            ]
        );
    }

    #[test]
    fn paths_become_bakens() {
        assert_eq!(
            baken_path("Imported Playlists / House"),
            "Imported Playlists/House"
        );
        assert_eq!(baken_path("Top"), "Top");
    }
}
