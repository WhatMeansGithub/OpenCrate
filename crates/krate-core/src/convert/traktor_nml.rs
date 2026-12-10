//! Syncing a library into Traktor's `collection.nml`.
//!
//! - **Songs** the collection lacks are added (not analysed: no `AUDIO_ID`,
//!   Traktor analyses them when it wants to). Audio files are never touched.
//!   Songs leave the collection only on request (`remove_songs`, Rewrite of
//!   the whole library), and never those in `_LOOPS`, `_RECORDINGS` or
//!   "Preparation".
//! - **Playlists and folders**: Merge adds what's missing; Rewrite also
//!   removes playlists, folders and entries the source doesn't have (smart
//!   lists, `_LOOPS`, `_RECORDINGS` and "Preparation" always stay).
//! - **Songs Traktor already has**: empty track info and ratings are filled;
//!   cues, loops and a beatgrid are added where there's room. Replacing
//!   what's there is opt-in. Fade-in, fade-out and load markers (Traktor's
//!   own cue types) are never changed, and the grid of a locked song neither.
//!
//! Only the parts that change are rewritten ([`super::traktor_doc`]).
//!
//! Safety: a verified backup first (the caller's [`BackupProof`]), refuses
//! while Traktor runs (it rewrites the file when it quits), the result is
//! read back by the parser and planned again (nothing may be left to do)
//! before an atomic replace, and the backup is put back if the file on disk
//! isn't what was written.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::Path;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::traktor_doc::{self, Edits, Element, escape, with_newline};
use super::{
    CueSelection, GridChange, PlaylistChange, Skipped, SyncMode, SyncSummary, TrackChange, keys,
};
use crate::audio::mp3;
use crate::backup::{BackupProof, Target, write_atomically};
use crate::model::{ParsedLibrary, PlaylistNode, Track};
use crate::parsers::traktor_nml::{is_traktor_running, parse_str, path_of};
use crate::util::{now_unix, utc_from_unix};
use crate::{Error, Result};

/// How close two positions must be to count as the same cue.
const SAME_CUE_MS: f64 = 10.0;
/// How close a written position is to the one it was written from.
const EXACT_MS: f64 = 1.0;
/// Traktor's pads.
const PADS: u8 = 8;
/// Traktor's own playlists, which Rewrite leaves alone.
const OWN_LISTS: [&str; 3] = ["_LOOPS", "_RECORDINGS", "Preparation"];

const CUE: u32 = 0;
const GRID: u32 = 4;
const LOOP: u32 = 5;

/// Which timeline the source library's positions are on (see `audio::mp3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timeline {
    /// Rekordbox's, which OpenCrate's own library also uses.
    Rekordbox,
    Engine,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TraktorOptions {
    pub mode: SyncMode,
    /// Which cues and loops to copy (hot = on a pad).
    pub cues: CueSelection,
    /// Replace the cues, loops and grid of songs Traktor already has.
    pub overwrite_performance: bool,
    /// Replace the track info and rating of songs Traktor already has.
    pub overwrite_info: bool,
    /// Playlist paths (folders then name); empty = the whole library.
    pub playlists: Vec<Vec<String>>,
    /// Take songs the source doesn't have out of the collection. Only with
    /// Rewrite of the whole library; ignored otherwise.
    pub remove_songs: bool,
}

/// What syncing `source` into the collection would change. Read-only.
pub fn plan(
    nml_path: &Path,
    source: &ParsedLibrary,
    timeline: Timeline,
    options: &TraktorOptions,
) -> Result<SyncSummary> {
    let text = read(nml_path)?;
    Ok(work(split_bom(&text).1, source, timeline, options)?.1)
}

/// Make the changes the user previewed (`expected`); nothing is written if
/// the collection or the source changed since.
pub fn apply(
    nml_path: &Path,
    source: &ParsedLibrary,
    timeline: Timeline,
    options: &TraktorOptions,
    expected: &SyncSummary,
    proof: &BackupProof,
) -> Result<SyncSummary> {
    apply_unless(
        &is_traktor_running,
        nml_path,
        source,
        timeline,
        options,
        expected,
        proof,
    )
}

/// [`apply`], with the "is Traktor open?" check passed in (for tests).
#[allow(clippy::too_many_arguments)]
fn apply_unless(
    running: &dyn Fn() -> bool,
    nml_path: &Path,
    source: &ParsedLibrary,
    timeline: Timeline,
    options: &TraktorOptions,
    expected: &SyncSummary,
    proof: &BackupProof,
) -> Result<SyncSummary> {
    proof.covers(&Target::TraktorNml {
        nml_path: nml_path.to_path_buf(),
    })?;
    if running() {
        return Err(Error::AppRunning("Traktor".into()));
    }
    // Replacing a link would leave the real file as it was.
    if fs::symlink_metadata(nml_path)?.file_type().is_symlink() {
        return Err(Error::Unsupported(
            "the collection is a link; choose the file itself".into(),
        ));
    }
    let original = read(nml_path)?;
    let (bom, body) = split_bom(&original);
    let (edits, summary) = work(body, source, timeline, options)?;
    if &summary != expected {
        return Err(Error::Unsupported(
            "Traktor's collection or the source changed since the preview; preview again".into(),
        ));
    }
    if edits.is_empty() {
        return Ok(summary);
    }
    let output = edits.apply(body)?;
    verify(body, &output, &summary, source, timeline, options)?;
    let output = format!("{bom}{output}");

    // The backup must hold exactly what is about to be replaced.
    let name = nml_path
        .file_name()
        .ok_or_else(|| Error::NotFound(nml_path.to_path_buf()))?;
    let backup_copy = proof.dir().join(name);
    if fs::read(&backup_copy)? != original.as_bytes() || read(nml_path)? != original {
        return Err(Error::Unsupported(
            "Traktor's collection changed while syncing; preview again".into(),
        ));
    }
    if running() {
        return Err(Error::AppRunning("Traktor".into()));
    }
    let written = write_atomically(nml_path, output.as_bytes()).and_then(|()| {
        if fs::read(nml_path)? == output.as_bytes() {
            Ok(())
        } else {
            Err(Error::Unsupported(
                "the collection on disk isn't what was written".into(),
            ))
        }
    });
    if let Err(e) = written {
        log::error!("Traktor: writing failed, putting the backup back: {e}");
        write_atomically(nml_path, original.as_bytes())?;
        return Err(e);
    }
    log::info!(
        "Traktor: {} song(s) added, {} updated, {} removed, {} playlist(s) created, {} changed, {} removed in {}",
        summary.tracks_added.len(),
        summary.tracks_updated.len(),
        summary.tracks_removed.len(),
        summary.playlists_created.len(),
        summary.playlists_changed.len(),
        summary.playlists_removed.len(),
        nml_path.display()
    );
    Ok(summary)
}

fn read(path: &Path) -> Result<String> {
    if !path.is_file() {
        return Err(Error::NotFound(path.to_path_buf()));
    }
    String::from_utf8(fs::read(path)?)
        .map_err(|_| Error::Unsupported("the Traktor collection isn't UTF-8".into()))
}

fn split_bom(text: &str) -> (&str, &str) {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => (&text[..'\u{feff}'.len_utf8()], rest),
        None => ("", text),
    }
}

/// Check the new text before it replaces the collection.
fn verify(
    before: &str,
    after: &str,
    summary: &SyncSummary,
    source: &ParsedLibrary,
    timeline: Timeline,
    options: &TraktorOptions,
) -> Result<()> {
    let failed = |what: &str| {
        Error::Unsupported(format!(
            "the new collection failed its check ({what}); nothing written"
        ))
    };
    let old = parse_str(before)?;
    let new = parse_str(after)?;
    if new.tracks.len() + summary.tracks_removed.len()
        != old.tracks.len() + summary.tracks_added.len()
    {
        return Err(failed("track count"));
    }
    let root = traktor_doc::parse(after)?;
    check_counts(after, &root).map_err(|e| failed(&e))?;
    // Planning again must find nothing left to do.
    let (again, rest) = work(after, source, timeline, options)?;
    if !rest.is_empty() || !again.is_empty() {
        return Err(failed("changes left over"));
    }
    Ok(())
}

/// Every `ENTRIES` / `COUNT` attribute must match what's inside.
fn check_counts(src: &str, el: &Element) -> std::result::Result<(), String> {
    let (attr, child) = match el.name(src) {
        "COLLECTION" | "PLAYLIST" => ("ENTRIES", "ENTRY"),
        "SUBNODES" => ("COUNT", "NODE"),
        _ => ("", ""),
    };
    if !attr.is_empty() {
        let declared = el.attr(src, attr).and_then(|v| v.parse::<usize>().ok());
        if declared != Some(el.children_named(src, child).count()) {
            return Err(format!("{} {attr}", el.name(src)));
        }
    }
    el.children.iter().try_for_each(|c| check_counts(src, c))
}

/// How a path is compared: composed characters, any case.
fn path_key(path: &str) -> String {
    path.replace('\\', "/")
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

/// A song already in the collection.
struct Existing<'d> {
    el: &'d Element,
    /// The `PRIMARYKEY KEY` playlists use for it.
    key: String,
}

/// The collection, as far as adding to it needs.
#[derive(Default)]
struct Collection<'d> {
    by_path: HashMap<String, Existing<'d>>,
    /// Every song with its path, in file order (`by_path` keeps one each).
    all: Vec<(String, Existing<'d>)>,
    /// Each volume's `VOLUMEID`.
    volume_ids: HashMap<String, String>,
    /// The startup disk's name on macOS, if an entry or the system says.
    startup_volume: Option<String>,
}

fn read_collection<'d>(src: &str, collection: &'d Element) -> Collection<'d> {
    let mut out = Collection::default();
    let mut roots: HashMap<String, String> = HashMap::new();
    for el in collection.children_named(src, "ENTRY") {
        let Some(location) = el.child(src, "LOCATION") else {
            continue;
        };
        let volume = location.attr(src, "VOLUME").unwrap_or_default();
        let dir = location.attr(src, "DIR").unwrap_or_default();
        let file = location.attr(src, "FILE").unwrap_or_default();
        // Asking the file system once per volume is enough.
        let root = roots
            .entry(volume.clone())
            .or_insert_with(|| path_of(&volume, "/:", ""))
            .clone();
        let folders = dir.replace("/:", "/");
        let path = format!("{}{folders}{file}", root.trim_end_matches('/'));
        if let Some(id) = location.attr(src, "VOLUMEID") {
            out.volume_ids.entry(volume.clone()).or_insert(id);
        }
        if root == "/" && !volume.is_empty() && out.startup_volume.is_none() {
            out.startup_volume = Some(volume.clone());
        }
        let key = format!("{volume}{dir}{file}");
        let path = path_key(&path);
        out.all.push((
            path.clone(),
            Existing {
                el,
                key: key.clone(),
            },
        ));
        out.by_path.entry(path).or_insert(Existing { el, key });
    }
    if out.startup_volume.is_none() {
        out.startup_volume = startup_volume_of_this_mac();
    }
    out
}

/// The startup disk appears in `/Volumes` as a link to `/`.
fn startup_volume_of_this_mac() -> Option<String> {
    fs::read_dir("/Volumes")
        .ok()?
        .flatten()
        .find(|e| e.path().canonicalize().is_ok_and(|p| p == Path::new("/")))
        .map(|e| e.file_name().to_string_lossy().into_owned())
}

/// `VOLUME`, `DIR`, `FILE` for an absolute path.
fn location_of(path: &str, startup: Option<&str>) -> Option<(String, String, String)> {
    let path = path.replace('\\', "/");
    let (volume, rest) = if let Some(external) = path.strip_prefix("/Volumes/") {
        let (volume, rest) = external.split_once('/')?;
        (volume.to_string(), rest)
    } else if path.as_bytes().get(1) == Some(&b':') {
        (path.get(..2)?.to_string(), path.get(3..)?)
    } else {
        (startup?.to_string(), path.strip_prefix('/')?)
    };
    let mut parts: Vec<&str> = rest.split('/').collect();
    let file = parts.pop().filter(|f| !f.is_empty())?.to_string();
    let mut dir = String::from("/:");
    for part in parts {
        dir.push_str(part);
        dir.push_str("/:");
    }
    Some((volume, dir, file))
}

/// Can Traktor play this kind of file?
fn supported(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    matches!(
        ext.as_deref(),
        Some("mp3" | "wav" | "aif" | "aiff" | "flac" | "m4a" | "mp4" | "ogg")
    )
}

/// Make a Traktor collection read as a sync **source**: cues, loops and
/// grids move onto Rekordbox's timeline (what the writers expect), and
/// sample rates, which `collection.nml` doesn't hold, are read from the
/// files (Engine DJ places cues in samples).
///
/// A song whose MP3 start can't be read keeps its track info but loses its
/// cues and grid: their positions couldn't be trusted. Returns how many.
pub fn onto_rekordbox_timeline(parsed: &mut ParsedLibrary) -> usize {
    use lofty::file::AudioFile;
    let mut dropped = 0;
    for (_, track) in &mut parsed.tracks {
        if track.sample_rate_hz.is_none_or(|r| r == 0) {
            // A missing or unreadable file leaves it unknown.
            track.sample_rate_hz = lofty::read_from_path(&track.location)
                .ok()
                .and_then(|f| f.properties().sample_rate());
        }
        if track.cues.is_empty() && track.loops.is_empty() && track.beatgrid.is_empty() {
            continue;
        }
        // From Rekordbox to Traktor is an addition; here it is undone.
        let Some(shift) = shift_ms(track, Timeline::Rekordbox).map(|ms| -ms) else {
            track.cues.clear();
            track.loops.clear();
            track.beatgrid.clear();
            dropped += 1;
            continue;
        };
        if shift != 0.0 {
            track.cues.iter_mut().for_each(|c| c.position_ms += shift);
            for l in &mut track.loops {
                l.start_ms += shift;
                l.end_ms += shift;
            }
            track
                .beatgrid
                .iter_mut()
                .for_each(|m| m.position_ms += shift);
        }
    }
    if dropped > 0 {
        log::warn!("Traktor: {dropped} song(s) without usable cue timing (MP3 unreadable)");
    }
    dropped
}

/// Milliseconds to add to a source position to get Traktor's; `None` when
/// an MP3's start can't be read, so the position can't be trusted.
fn shift_ms(track: &Track, timeline: Timeline) -> Option<f64> {
    if !track.location.to_lowercase().ends_with(".mp3") {
        return Some(0.0);
    }
    let path = Path::new(&track.location);
    let start = mp3::inspect(path).ok().flatten()?;
    let mut samples = mp3::rekordbox_to_traktor_offset_samples(&start);
    if timeline == Timeline::Engine {
        samples += mp3::rekordbox_to_engine_offset_samples(&start);
    }
    if samples == 0.0 {
        return Some(0.0);
    }
    let rate = track
        .sample_rate_hz
        .filter(|&r| r > 0)
        .or_else(|| mp3::sample_rate(path).ok().flatten())?;
    Some(samples / f64::from(rate) * 1000.0)
}

/// The source's grid as Traktor's one constant grid, if its tempo is
/// constant: `(a downbeat in ms, BPM)`.
fn constant_grid(track: &Track, shift: f64) -> Option<(f64, f64)> {
    let first = track.beatgrid.first()?;
    if first.bpm <= 0.0 {
        return None;
    }
    let beat = 60_000.0 / first.bpm;
    let steady = track.beatgrid.iter().all(|m| {
        let beats = (m.position_ms - first.position_ms) / beat;
        (m.bpm - first.bpm).abs() < 0.01 && (beats - beats.round()).abs() * beat < 5.0
    });
    if !steady {
        return None;
    }
    let per_bar = u32::from(first.beats_per_bar.max(1));
    let to_downbeat =
        (per_bar + 1 - u32::from(first.beat_number.clamp(1, first.beats_per_bar.max(1)))) % per_bar;
    let mut anchor = first.position_ms + f64::from(to_downbeat) * beat + shift;
    // Engine DJ's grids start before the audio; Traktor's can't.
    while anchor < 0.0 {
        anchor += f64::from(per_bar) * beat;
    }
    Some((anchor, first.bpm))
}

/// A cue or loop to write (or one to compare with what's there).
#[derive(Debug, Clone, PartialEq)]
struct Mark {
    kind: u32,
    pad: Option<u8>,
    start: f64,
    len: f64,
    name: String,
}

impl Mark {
    fn xml(&self) -> String {
        let name = if self.name.is_empty() {
            "n.n."
        } else {
            &self.name
        };
        let pad = self.pad.map_or(-1, i32::from);
        format!(
            "<CUE_V2 NAME=\"{}\" DISPL_ORDER=\"0\" TYPE=\"{}\" START=\"{:.6}\" LEN=\"{:.6}\" REPEATS=\"-1\" HOTCUE=\"{pad}\"></CUE_V2>\n",
            escape(name),
            self.kind,
            self.start,
            self.len
        )
    }

    fn same_as(&self, other: &Mark) -> bool {
        self.kind == other.kind
            && self.pad == other.pad
            && self.name == other.name
            && (self.start - other.start).abs() < EXACT_MS
            && (self.len - other.len).abs() < EXACT_MS
    }
}

fn grid_xml(start: f64, bpm: f64, pad: Option<u8>) -> String {
    let pad = pad.map_or(-1, i32::from);
    format!(
        "<CUE_V2 NAME=\"AutoGrid\" DISPL_ORDER=\"0\" TYPE=\"4\" START=\"{start:.6}\" LEN=\"0.000000\" REPEATS=\"-1\" HOTCUE=\"{pad}\"><GRID BPM=\"{bpm:.6}\"></GRID>\n</CUE_V2>\n"
    )
}

fn tempo_xml(bpm: f64) -> String {
    format!("<TEMPO BPM=\"{bpm:.6}\" BPM_QUALITY=\"100.000000\"></TEMPO>\n")
}

/// A `CUE_V2` already in a song.
struct OldMark<'d> {
    el: &'d Element,
    mark: Mark,
}

fn old_marks<'d>(src: &str, entry: &'d Element) -> Vec<OldMark<'d>> {
    entry
        .children_named(src, "CUE_V2")
        .map(|el| {
            let name = el.attr(src, "NAME").unwrap_or_default();
            OldMark {
                el,
                mark: Mark {
                    kind: el
                        .attr(src, "TYPE")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(CUE),
                    pad: el
                        .attr(src, "HOTCUE")
                        .and_then(|v| v.parse::<i32>().ok())
                        .and_then(|v| u8::try_from(v).ok()),
                    start: el.attr_f64(src, "START").unwrap_or(0.0),
                    len: el.attr_f64(src, "LEN").unwrap_or(0.0),
                    name: if name == "n.n." { String::new() } else { name },
                },
            }
        })
        .collect()
}

/// The cues and loops of `track` the options select, on Traktor's timeline,
/// those wanting a pad first.
fn wanted_marks(track: &Track, shift: f64, selection: CueSelection) -> Vec<Mark> {
    let on_pad = |slot: Option<u8>| match selection {
        CueSelection::HotOnly => slot.is_some(),
        CueSelection::MemoryOnly => slot.is_none(),
        CueSelection::Both => true,
    };
    let at = |ms: f64| (ms + shift).max(0.0);
    let mut out: Vec<Mark> = track
        .cues
        .iter()
        .filter(|c| on_pad(c.slot))
        .map(|c| Mark {
            kind: CUE,
            pad: c.slot,
            start: at(c.position_ms),
            len: 0.0,
            name: c.name.clone(),
        })
        .chain(
            track
                .loops
                .iter()
                .filter(|l| on_pad(l.slot) && l.end_ms > l.start_ms)
                .map(|l| Mark {
                    kind: LOOP,
                    pad: l.slot,
                    start: at(l.start_ms),
                    len: l.end_ms - l.start_ms,
                    name: l.name.clone(),
                }),
        )
        .collect();
    out.sort_by(|a, b| {
        (a.pad.is_none(), a.pad)
            .cmp(&(b.pad.is_none(), b.pad))
            .then(a.start.total_cmp(&b.start))
    });
    out
}

/// What happens to a song's cues and loops.
struct Placed {
    /// Indexes into the old marks that go (overwrite only).
    remove: Vec<usize>,
    add: Vec<Mark>,
    /// Hot cues and loops left out because all pads are taken.
    no_pad: usize,
}

/// Fit `wanted` into a song holding `old`. Without `overwrite` nothing is
/// removed. With it, the song's ordinary cues and loops of the selected
/// kinds are replaced - only if the source has some.
fn place(old: &[OldMark], wanted: &[Mark], overwrite: bool, selection: CueSelection) -> Placed {
    let selected = |m: &Mark| match selection {
        CueSelection::HotOnly => m.pad.is_some(),
        CueSelection::MemoryOnly => m.pad.is_none(),
        CueSelection::Both => true,
    };
    let removable: Vec<bool> = old
        .iter()
        .map(|o| {
            overwrite
                && !wanted.is_empty()
                && matches!(o.mark.kind, CUE | LOOP)
                && selected(&o.mark)
        })
        .collect();
    let stays: Vec<&Mark> = old
        .iter()
        .zip(&removable)
        .filter(|(_, r)| !**r)
        .map(|(o, _)| &o.mark)
        .collect();
    let mut used: HashSet<u8> = stays.iter().filter_map(|m| m.pad).collect();
    let mut add: Vec<Mark> = wanted
        .iter()
        .filter(|w| {
            !stays.iter().any(|m| {
                m.kind != GRID
                    && (m.start - w.start).abs() < SAME_CUE_MS
                    // A fade or load marker comes into OpenCrate as a hot
                    // cue: don't give it back as an ordinary one.
                    && if matches!(m.kind, CUE | LOOP) {
                        m.kind == w.kind && (w.pad.is_none() || m.pad.is_some())
                    } else {
                        w.kind == CUE
                    }
            })
        })
        .cloned()
        .collect();
    // Whoever's own pad is free gets it; only then the others move to what's
    // left.
    let moved: Vec<usize> = (0..add.len())
        .filter(|&i| add[i].pad.is_some_and(|p| p >= PADS || !used.insert(p)))
        .collect();
    let mut dropped = HashSet::new();
    for i in moved {
        match (0..PADS).find(|p| !used.contains(p)) {
            Some(free) => {
                used.insert(free);
                add[i].pad = Some(free);
            }
            None => {
                dropped.insert(i);
            }
        }
    }
    let no_pad = dropped.len();
    let mut at = 0;
    add.retain(|_| {
        at += 1;
        !dropped.contains(&(at - 1))
    });
    // What would be removed and written again unchanged simply stays.
    let mut remove: Vec<usize> = (0..old.len()).filter(|&i| removable[i]).collect();
    add.retain(
        |new| match remove.iter().position(|&i| old[i].mark.same_as(new)) {
            Some(at) => {
                remove.remove(at);
                false
            }
            None => true,
        },
    );
    Placed {
        remove,
        add,
        no_pad,
    }
}

/// Traktor's key number (0-11 major from C, 12-23 minor from C).
fn traktor_key(key: &str) -> Option<i32> {
    // `index` goes round the circle of fifths: even major, odd its minor.
    let index = keys::engine_key_index(key)?;
    let major = (index / 2 * 7) % 12;
    Some(if index % 2 == 0 {
        major
    } else {
        12 + (major + 9) % 12
    })
}

/// `2020-01-02` → `2020/1/2`.
fn nml_date(iso: &str) -> Option<String> {
    let mut parts = iso.get(..10)?.split('-').map(|p| p.parse::<u32>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    Some(format!("{y}/{m}/{d}"))
}

/// The `INFO` attributes a track has values for (not for key or rating).
fn info_texts(t: &Track) -> [(&'static str, &str); 4] {
    [
        ("GENRE", &t.genre),
        ("LABEL", &t.label),
        ("COMMENT", &t.comment),
        ("REMIXER", &t.remixer),
    ]
}

fn stars(ranking: Option<String>) -> u8 {
    ranking
        .and_then(|r| r.parse::<u32>().ok())
        .map_or(0, |r| (f64::from(r.min(255)) / 51.0).round() as u8)
}

struct Now {
    date: String,
    time: String,
}

impl Now {
    /// Traktor writes the date and the seconds since midnight, in UTC.
    fn new() -> Self {
        let (y, mo, d, h, mi, s) = utc_from_unix(now_unix());
        Now {
            date: format!("{y}/{mo}/{d}"),
            time: (h * 3600 + mi * 60 + s).to_string(),
        }
    }
}

/// A new song's `ENTRY`. Returns it with the position shift it needed.
fn new_entry(
    track: &Track,
    location: &(String, String, String),
    volume_id: &str,
    marks: &[Mark],
    grid: Option<(f64, f64)>,
    now: &Now,
) -> String {
    let (volume, dir, file) = location;
    let attr = |name: &str, value: &str| {
        if value.is_empty() {
            String::new()
        } else {
            format!(" {name}=\"{}\"", escape(value))
        }
    };
    let stem = Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let title = if track.title.is_empty() {
        &stem
    } else {
        &track.title
    };
    let mut out = format!(
        "<ENTRY MODIFIED_DATE=\"{}\" MODIFIED_TIME=\"{}\"{}{}><LOCATION DIR=\"{}\" FILE=\"{}\" VOLUME=\"{}\" VOLUMEID=\"{}\"></LOCATION>\n",
        now.date,
        now.time,
        attr("TITLE", title),
        attr("ARTIST", &track.artist),
        escape(dir),
        escape(file),
        escape(volume),
        escape(volume_id),
    );
    if !track.album.is_empty() {
        out.push_str(&format!("<ALBUM{}></ALBUM>\n", attr("TITLE", &track.album)));
    }
    out.push_str("<MODIFICATION_INFO AUTHOR_TYPE=\"user\"></MODIFICATION_INFO>\n");
    let mut info = String::from("<INFO");
    if let Some(kbps) = track.bitrate_kbps {
        info.push_str(&attr("BITRATE", &(u64::from(kbps) * 1000).to_string()));
    }
    for (name, value) in info_texts(track) {
        info.push_str(&attr(name, value));
    }
    info.push_str(&attr(
        "KEY",
        track.musical_key.as_deref().unwrap_or_default(),
    ));
    if let Some(ms) = track.duration_ms {
        info.push_str(&attr("PLAYTIME", &format!("{:.0}", ms / 1000.0)));
        info.push_str(&attr("PLAYTIME_FLOAT", &format!("{:.6}", ms / 1000.0)));
    }
    if let Some(rating) = track.rating.filter(|r| *r > 0) {
        info.push_str(&attr(
            "RANKING",
            &(u32::from(rating.min(5)) * 51).to_string(),
        ));
    }
    let added = track.date_added.as_deref().and_then(nml_date);
    info.push_str(&attr("IMPORT_DATE", added.as_deref().unwrap_or(&now.date)));
    if let Some(year) = track.year.filter(|y| *y > 0) {
        info.push_str(&attr("RELEASE_DATE", &format!("{year}/1/1")));
    }
    // In units of 1024 bytes.
    if let Ok(meta) = fs::metadata(&track.location) {
        info.push_str(&attr("FILESIZE", &(meta.len() / 1024).to_string()));
    }
    out.push_str(&info);
    out.push_str("></INFO>\n");
    if let Some((_, bpm)) = grid {
        out.push_str(&tempo_xml(bpm));
    }
    if let Some(value) = track.musical_key.as_deref().and_then(traktor_key) {
        out.push_str(&format!("<MUSICAL_KEY VALUE=\"{value}\"></MUSICAL_KEY>\n"));
    }
    if let Some((start, bpm)) = grid {
        out.push_str(&grid_xml(start, bpm, None));
    }
    for mark in marks {
        out.push_str(&mark.xml());
    }
    out.push_str("</ENTRY>\n");
    out
}

fn name_of(t: &Track) -> String {
    match (t.artist.is_empty(), t.title.is_empty()) {
        (false, false) => format!("{} - {}", t.artist, t.title),
        (true, false) => t.title.clone(),
        _ => t.location.clone(),
    }
}

/// Fill (or, with `overwrite`, replace) a song's track info and rating.
/// Returns the new `ENTRY` attributes, and whether the info and the rating
/// change.
fn update_info(
    src: &str,
    entry: &Element,
    track: &Track,
    overwrite: bool,
    edits: &mut Edits,
) -> (Vec<(&'static str, String)>, bool, bool) {
    // May `new` take the place of `old`?
    let takes =
        |old: &str, new: &str| !new.is_empty() && old != new && (overwrite || old.is_empty());
    let mut tags = false;
    let mut rating = false;

    let mut entry_changes = Vec::new();
    for (name, value) in [("TITLE", &track.title), ("ARTIST", &track.artist)] {
        if takes(&entry.attr(src, name).unwrap_or_default(), value) {
            entry_changes.push((name, value.clone()));
            tags = true;
        }
    }

    // Where elements that don't exist yet go: after the one before them.
    let after = |names: &[&str]| {
        let end = names
            .iter()
            .find_map(|n| entry.child(src, n))
            .map_or(entry.tag.end, |e| e.end);
        with_newline(src, end)
    };

    match entry.child(src, "ALBUM") {
        Some(album) => {
            if takes(&album.attr(src, "TITLE").unwrap_or_default(), &track.album) {
                let tag = album.tag_with(src, &[("TITLE", track.album.clone())]);
                edits.replace(album.tag.clone(), tag);
                tags = true;
            }
        }
        None if !track.album.is_empty() => {
            edits.insert(
                after(&["LOCATION"]),
                format!("<ALBUM TITLE=\"{}\"></ALBUM>\n", escape(&track.album)),
            );
            tags = true;
        }
        None => {}
    }

    let info = entry.child(src, "INFO");
    let old = |name: &str| info.and_then(|i| i.attr(src, name)).unwrap_or_default();
    let mut changes: Vec<(&str, String)> = Vec::new();
    for (name, value) in info_texts(track) {
        if takes(&old(name), value) {
            changes.push((name, value.to_string()));
            tags = true;
        }
    }
    if let Some(year) = track.year.filter(|y| *y > 0) {
        let old = old("RELEASE_DATE");
        let old_year = old.split('/').next().and_then(|y| y.parse::<i32>().ok());
        if old_year != Some(year) && (overwrite || old_year.is_none_or(|y| y <= 0)) {
            changes.push(("RELEASE_DATE", format!("{year}/1/1")));
            tags = true;
        }
    }
    if let Some(wanted) = track.rating.filter(|r| (1..=5).contains(r)) {
        let have = stars(info.and_then(|i| i.attr(src, "RANKING")));
        if have != wanted && (overwrite || have == 0) {
            changes.push(("RANKING", (u32::from(wanted) * 51).to_string()));
            rating = true;
        }
    }
    // The key is both a text and Traktor's own number.
    let musical = entry.child(src, "MUSICAL_KEY");
    let mut new_musical = None;
    if let Some(text) = track.musical_key.as_deref()
        && let Some(value) = traktor_key(text)
    {
        let old_text = old("KEY");
        let old_value = musical
            .and_then(|m| m.attr(src, "VALUE"))
            .and_then(|v| v.parse::<i32>().ok())
            .or_else(|| traktor_key(&old_text));
        let empty = old_text.is_empty() && musical.is_none();
        if empty || (overwrite && old_value != Some(value)) {
            if old_text != text {
                changes.push(("KEY", text.to_string()));
            }
            new_musical = Some(value);
            tags = true;
        }
    }

    if !changes.is_empty() {
        match info {
            Some(info) => edits.replace(info.tag.clone(), info.tag_with(src, &changes)),
            None => {
                let attrs: String = changes
                    .iter()
                    .map(|(n, v)| format!(" {n}=\"{}\"", escape(v)))
                    .collect();
                edits.insert(
                    after(&["MODIFICATION_INFO", "ALBUM", "LOCATION"]),
                    format!("<INFO{attrs}></INFO>\n"),
                );
            }
        }
    }
    if let Some(value) = new_musical {
        match musical {
            Some(m) => {
                let tag = m.tag_with(src, &[("VALUE", value.to_string())]);
                edits.replace(m.tag.clone(), tag);
            }
            None => edits.insert(
                after(&[
                    "LOUDNESS",
                    "TEMPO",
                    "INFO",
                    "MODIFICATION_INFO",
                    "ALBUM",
                    "LOCATION",
                ]),
                format!("<MUSICAL_KEY VALUE=\"{value}\"></MUSICAL_KEY>\n"),
            ),
        }
    }
    (entry_changes, tags, rating)
}

/// Info, rating, cues, loops and grid of a song Traktor already has.
#[allow(clippy::too_many_arguments)]
fn update_entry(
    src: &str,
    entry: &Element,
    track: &Track,
    timeline: Timeline,
    options: &TraktorOptions,
    now: &Now,
    edits: &mut Edits,
    summary: &mut SyncSummary,
) {
    // `<ENTRY/>` holds nothing, not even a place; Traktor doesn't write it.
    if entry.self_closing {
        return;
    }
    let mut change = TrackChange {
        title: name_of(track),
        cues_added: 0,
        loops_added: 0,
        beatgrid: GridChange::Unchanged,
        cues_replaced: false,
        tags: false,
        rating: false,
    };
    // Info first: elements it inserts come before any new TEMPO.
    let mut info_edits = Edits::default();
    let (mut attrs, tags, rating) =
        update_info(src, entry, track, options.overwrite_info, &mut info_edits);
    change.tags = tags;
    change.rating = rating;

    let has_performance =
        !track.cues.is_empty() || !track.loops.is_empty() || !track.beatgrid.is_empty();
    let shift = if has_performance {
        shift_ms(track, timeline)
    } else {
        Some(0.0)
    };
    let mut cue_edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut tempo = None;
    match shift {
        None => summary.skipped.push(Skipped {
            title: name_of(track),
            reason: "cues and grid left alone: can't read how this MP3 starts".into(),
        }),
        Some(shift) if has_performance => {
            let old = old_marks(src, entry);
            // Grid.
            let locked = entry.attr(src, "LOCK").as_deref() == Some("1");
            let grids: Vec<&OldMark> = old.iter().filter(|o| o.mark.kind == GRID).collect();
            let mut new_grid = None;
            if !locked && (grids.is_empty() || options.overwrite_performance) {
                match constant_grid(track, shift) {
                    Some((start, bpm)) => {
                        let same = grids.len() == 1 && same_grid(src, entry, grids[0], start, bpm);
                        if !same {
                            let pad = grids.first().and_then(|g| g.mark.pad);
                            change.beatgrid = if grids.is_empty() {
                                GridChange::Added
                            } else {
                                GridChange::Replaced
                            };
                            for g in &grids {
                                cue_edits.push((
                                    g.el.tag.start..with_newline(src, g.el.end),
                                    String::new(),
                                ));
                            }
                            new_grid = Some(grid_xml(start, bpm, pad));
                            tempo = Some(bpm);
                        }
                    }
                    None if !track.beatgrid.is_empty() => summary.skipped.push(Skipped {
                        title: name_of(track),
                        reason: "beatgrid not copied: its tempo changes".into(),
                    }),
                    None => {}
                }
            }
            // Cues and loops.
            let wanted = wanted_marks(track, shift, options.cues);
            let placed = place(&old, &wanted, options.overwrite_performance, options.cues);
            if placed.no_pad > 0 {
                summary.skipped.push(Skipped {
                    title: name_of(track),
                    reason: format!("{} hot cue(s) not copied: no free pad", placed.no_pad),
                });
            }
            change.cues_replaced = !placed.remove.is_empty();
            change.cues_added = placed.add.iter().filter(|m| m.kind == CUE).count();
            change.loops_added = placed.add.iter().filter(|m| m.kind == LOOP).count();
            for &i in &placed.remove {
                let el = old[i].el;
                cue_edits.push((el.tag.start..with_newline(src, el.end), String::new()));
            }
            let added: String = new_grid
                .into_iter()
                .chain(placed.add.iter().map(Mark::xml))
                .collect();
            if !added.is_empty() {
                cue_edits.push((entry.close..entry.close, added));
            }
            if shift != 0.0
                && (change.cues_added + change.loops_added > 0
                    || change.beatgrid != GridChange::Unchanged)
            {
                summary.mp3_offsets_estimated += 1;
            }
        }
        Some(_) => {}
    }

    let changed = change.tags
        || change.rating
        || change.cues_replaced
        || change.cues_added + change.loops_added > 0
        || change.beatgrid != GridChange::Unchanged;
    if !changed {
        return;
    }
    attrs.push(("MODIFIED_DATE", now.date.clone()));
    attrs.push(("MODIFIED_TIME", now.time.clone()));
    edits.replace(entry.tag.clone(), entry.tag_with(src, &attrs));
    edits.append(info_edits);
    if let Some(bpm) = tempo {
        match entry.child(src, "TEMPO") {
            Some(t) => edits.replace(
                t.tag.clone(),
                t.tag_with(src, &[("BPM", format!("{bpm:.6}"))]),
            ),
            None => {
                let before = ["INFO", "MODIFICATION_INFO", "ALBUM", "LOCATION"]
                    .iter()
                    .find_map(|n| entry.child(src, n))
                    .map_or(entry.tag.end, |e| e.end);
                edits.insert(with_newline(src, before), tempo_xml(bpm));
            }
        }
    }
    for (range, text) in cue_edits {
        edits.replace(range, text);
    }
    summary.tracks_updated.push(change);
}

/// Is the grid there already the source's (the same tempo and bar lines)?
fn same_grid(src: &str, entry: &Element, old: &OldMark, start: f64, bpm: f64) -> bool {
    let old_bpm = old
        .el
        .child(src, "GRID")
        .and_then(|g| g.attr_f64(src, "BPM"))
        .or_else(|| {
            entry
                .child(src, "TEMPO")
                .and_then(|t| t.attr_f64(src, "BPM"))
        });
    let Some(old_bpm) = old_bpm else {
        return false;
    };
    let bar = 4.0 * 60_000.0 / bpm;
    let bars = (old.mark.start - start) / bar;
    (old_bpm - bpm).abs() < 0.001 && (bars - bars.round()).abs() * bar < EXACT_MS
}

/// The songs (by `PRIMARYKEY`, compared as paths) held by Traktor's own
/// lists, which stay: loops, recordings and the preparation list.
fn keys_in_own_lists(src: &str, node: &Element, out: &mut HashSet<String>) {
    let own = node.attr(src, "TYPE").as_deref() == Some("PLAYLIST")
        && node
            .attr(src, "NAME")
            .is_some_and(|n| OWN_LISTS.contains(&n.as_str()));
    if own && let Some(list) = node.child(src, "PLAYLIST") {
        out.extend(
            list.children_named(src, "ENTRY")
                .filter_map(|e| e.child(src, "PRIMARYKEY")?.attr(src, "KEY"))
                .map(|key| path_key(&key)),
        );
    }
    if let Some(subnodes) = node.child(src, "SUBNODES") {
        for child in subnodes.children_named(src, "NODE") {
            keys_in_own_lists(src, child, out);
        }
    }
}

/// Take out the songs `source` doesn't have, whether or not it could write
/// each of them (a file it can't find is still its song).
fn remove_songs(
    src: &str,
    collection_el: &Element,
    top: &Element,
    source: &ParsedLibrary,
    edits: &mut Edits,
    summary: &mut SyncSummary,
) -> Result<()> {
    if source.tracks.is_empty() {
        return Err(Error::Unsupported(
            "the source has no songs, so none are removed from Traktor".into(),
        ));
    }
    let wanted: HashSet<String> = source
        .tracks
        .iter()
        .map(|(_, t)| path_key(&t.location))
        .collect();
    let mut held = HashSet::new();
    keys_in_own_lists(src, top, &mut held);
    // The same paths `read_collection` matches songs by.
    for (path, entry) in read_collection(src, collection_el)
        .all
        .into_iter()
        .filter(|(path, _)| !wanted.contains(path))
    {
        if held.contains(&path_key(&entry.key)) {
            continue;
        }
        edits.replace(
            entry.el.tag.start..with_newline(src, entry.el.end),
            String::new(),
        );
        let title = entry.el.attr(src, "TITLE").unwrap_or_default();
        let artist = entry.el.attr(src, "ARTIST").unwrap_or_default();
        summary
            .tracks_removed
            .push(match (artist.as_str(), title.as_str()) {
                ("", "") => path,
                ("", _) => title,
                _ => format!("{artist} - {title}"),
            });
    }
    Ok(())
}

/// A playlist tree of the source, with Traktor's keys for the songs.
#[derive(Debug)]
enum Wanted {
    Folder(String, Vec<Wanted>),
    Playlist(String, Vec<String>),
}

/// The source tree limited to `selection` (empty: all of it).
fn wanted_tree(
    nodes: &[PlaylistNode],
    selection: &[Vec<String>],
    parents: &[String],
    keys: &HashMap<usize, String>,
) -> Vec<Wanted> {
    let mut out = Vec::new();
    for node in nodes {
        let (PlaylistNode::Folder { name, .. } | PlaylistNode::Playlist { name, .. }) = node;
        // Traktor's own lists are Traktor's.
        if name == "_LOOPS" || name == "_RECORDINGS" {
            continue;
        }
        let mut path = parents.to_vec();
        path.push(name.clone());
        let all = selection.is_empty() || selection.iter().any(|s| path.starts_with(s));
        let selection = if all { &[][..] } else { selection };
        match node {
            PlaylistNode::Folder { children, .. } => {
                if all || selection.iter().any(|s| s.starts_with(&path)) {
                    let children = wanted_tree(children, selection, &path, keys);
                    out.push(Wanted::Folder(name.clone(), children));
                }
            }
            PlaylistNode::Playlist { tracks, .. } if all => out.push(Wanted::Playlist(
                name.clone(),
                tracks.iter().filter_map(|i| keys.get(i).cloned()).collect(),
            )),
            PlaylistNode::Playlist { .. } => {}
        }
    }
    out
}

/// The source tracks the selection covers, in order.
fn tracks_in_scope(source: &ParsedLibrary, selection: &[Vec<String>]) -> Vec<usize> {
    if selection.is_empty() {
        return (0..source.tracks.len()).collect();
    }
    // The tree with each track's index as its "key".
    let all: HashMap<usize, String> = (0..source.tracks.len())
        .map(|i| (i, i.to_string()))
        .collect();
    fn collect(nodes: &[Wanted], seen: &mut HashSet<usize>, out: &mut Vec<usize>) {
        for node in nodes {
            match node {
                Wanted::Folder(_, children) => collect(children, seen, out),
                Wanted::Playlist(_, keys) => {
                    for i in keys.iter().filter_map(|k| k.parse::<usize>().ok()) {
                        if seen.insert(i) {
                            out.push(i);
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    collect(
        &wanted_tree(&source.playlists, selection, &[], &all),
        &mut HashSet::new(),
        &mut out,
    );
    out
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix} / {name}")
    }
}

fn entry_xml(key: &str) -> String {
    format!(
        "<ENTRY><PRIMARYKEY TYPE=\"TRACK\" KEY=\"{}\"></PRIMARYKEY>\n</ENTRY>\n",
        escape(key)
    )
}

/// Keys without repeats, first place kept.
fn unique(keys: &[String]) -> Vec<&String> {
    let mut seen = HashSet::new();
    keys.iter().filter(|k| seen.insert(path_key(k))).collect()
}

struct Playlists<'a> {
    src: &'a str,
    edits: &'a mut Edits,
    summary: &'a mut SyncSummary,
    mode: SyncMode,
    /// Remove playlists and folders the source doesn't have (Rewrite of the
    /// whole library).
    prune: bool,
}

impl Playlists<'_> {
    /// A new folder or playlist as XML.
    fn build(&mut self, wanted: &Wanted, prefix: &str) -> String {
        match wanted {
            Wanted::Folder(name, children) => {
                let path = join(prefix, name);
                self.summary.playlists_created.push(path.clone());
                let inside: String = children.iter().map(|c| self.build(c, &path)).collect();
                format!(
                    "<NODE TYPE=\"FOLDER\" NAME=\"{}\"><SUBNODES COUNT=\"{}\">{inside}</SUBNODES>\n</NODE>\n",
                    escape(name),
                    children.len()
                )
            }
            Wanted::Playlist(name, keys) => {
                self.summary.playlists_created.push(join(prefix, name));
                let keys = if self.mode == SyncMode::Merge {
                    unique(keys)
                } else {
                    keys.iter().collect()
                };
                let entries: String = keys.iter().map(|k| entry_xml(k)).collect();
                format!(
                    "<NODE TYPE=\"PLAYLIST\" NAME=\"{}\"><PLAYLIST ENTRIES=\"{}\" TYPE=\"LIST\" UUID=\"{}\">{entries}</PLAYLIST>\n</NODE>\n",
                    escape(name),
                    keys.len(),
                    uuid::Uuid::new_v4().simple()
                )
            }
        }
    }

    /// Set an element's count and add `appended` as its last content;
    /// `replaced` takes the place of everything inside it instead.
    fn fill(
        &mut self,
        el: &Element,
        count_attr: &str,
        count: usize,
        appended: String,
        replaced: Option<String>,
    ) {
        let name = el.name(self.src);
        let mut tag = el.tag_with(self.src, &[(count_attr, count.to_string())]);
        if el.self_closing {
            let inside = replaced.unwrap_or(appended);
            if !inside.is_empty() {
                tag.truncate(tag.len() - 2);
                tag = format!("{}>{inside}</{name}>", tag.trim_end());
            }
            self.edits.replace(el.tag.clone(), tag);
            return;
        }
        if tag != self.src[el.tag.clone()] {
            self.edits.replace(el.tag.clone(), tag);
        }
        match replaced {
            Some(inside) => self.edits.replace(el.tag.end..el.close, inside),
            None if !appended.is_empty() => self.edits.insert(el.close, appended),
            None => {}
        }
    }

    /// Does the node hold something Rewrite must keep?
    fn protected(&self, node: &Element) -> bool {
        let name = node.attr(self.src, "NAME").unwrap_or_default();
        match node.attr(self.src, "TYPE").as_deref() {
            Some("PLAYLIST") => OWN_LISTS.contains(&name.as_str()),
            Some("FOLDER") => node
                .child(self.src, "SUBNODES")
                .is_some_and(|s| s.children.iter().any(|c| self.protected(c))),
            // Smart lists and anything unknown.
            _ => true,
        }
    }

    fn folder(&mut self, node: &Element, wanted: &[Wanted], prefix: &str) -> Result<()> {
        let subnodes = node.child(self.src, "SUBNODES").ok_or_else(|| {
            Error::Unsupported("a Traktor playlist folder has no SUBNODES".into())
        })?;
        let nodes: Vec<&Element> = subnodes.children_named(self.src, "NODE").collect();
        let mut claimed = vec![false; nodes.len()];
        let mut appended = String::new();
        let mut added = 0;
        for w in wanted {
            let (kind, name) = match w {
                Wanted::Folder(name, _) => ("FOLDER", name),
                Wanted::Playlist(name, _) => ("PLAYLIST", name),
            };
            let found = (0..nodes.len()).find(|&i| {
                !claimed[i]
                    && nodes[i].attr(self.src, "TYPE").as_deref() == Some(kind)
                    && nodes[i].attr(self.src, "NAME").as_deref() == Some(name.as_str())
            });
            match (found, w) {
                (Some(i), Wanted::Folder(_, children)) => {
                    claimed[i] = true;
                    self.folder(nodes[i], children, &join(prefix, name))?;
                }
                (Some(i), Wanted::Playlist(_, keys)) => {
                    claimed[i] = true;
                    self.playlist(nodes[i], keys, &join(prefix, name))?;
                }
                (None, w) => {
                    appended.push_str(&self.build(w, prefix));
                    added += 1;
                }
            }
        }
        let mut removed = 0;
        if self.prune {
            for (i, &child) in nodes.iter().enumerate() {
                if claimed[i] {
                    continue;
                }
                let name = child.attr(self.src, "NAME").unwrap_or_default();
                if !self.protected(child) {
                    self.edits.replace(
                        child.tag.start..with_newline(self.src, child.end),
                        String::new(),
                    );
                    self.summary.playlists_removed.push(join(prefix, &name));
                    removed += 1;
                } else if child.attr(self.src, "TYPE").as_deref() == Some("FOLDER") {
                    self.folder(child, &[], &join(prefix, &name))?;
                }
            }
        }
        if added + removed > 0 {
            self.fill(
                subnodes,
                "COUNT",
                nodes.len() - removed + added,
                appended,
                None,
            );
        }
        Ok(())
    }

    fn playlist(&mut self, node: &Element, keys: &[String], path: &str) -> Result<()> {
        let list = node
            .child(self.src, "PLAYLIST")
            .ok_or_else(|| Error::Unsupported("a Traktor playlist has no PLAYLIST".into()))?;
        let entries: Vec<(String, &Element)> = list
            .children_named(self.src, "ENTRY")
            .map(|e| {
                let key = e
                    .child(self.src, "PRIMARYKEY")
                    .and_then(|p| p.attr(self.src, "KEY"))
                    .unwrap_or_default();
                (path_key(&key), e)
            })
            .collect();
        let have: Vec<&String> = entries.iter().map(|(k, _)| k).collect();
        if self.mode == SyncMode::Merge {
            let held: HashSet<&String> = have.iter().copied().collect();
            let new: Vec<&String> = unique(keys)
                .into_iter()
                .filter(|k| !held.contains(&path_key(k)))
                .collect();
            if new.is_empty() {
                return Ok(());
            }
            self.summary.playlists_changed.push(PlaylistChange {
                path: path.to_string(),
                added: new.len(),
                removed: 0,
            });
            let appended = new.iter().map(|k| entry_xml(k)).collect();
            self.fill(list, "ENTRIES", entries.len() + new.len(), appended, None);
            return Ok(());
        }
        let wanted: Vec<String> = keys.iter().map(|k| path_key(k)).collect();
        if have.iter().copied().eq(wanted.iter()) {
            return Ok(());
        }
        // How many of each go and come.
        let mut balance: HashMap<&String, i64> = HashMap::new();
        for k in &wanted {
            *balance.entry(k).or_default() += 1;
        }
        for k in &have {
            *balance.entry(k).or_default() -= 1;
        }
        self.summary.playlists_changed.push(PlaylistChange {
            path: path.to_string(),
            added: balance.values().filter(|n| **n > 0).sum::<i64>() as usize,
            removed: balance
                .values()
                .filter(|n| **n < 0)
                .map(|n| -n)
                .sum::<i64>() as usize,
        });
        // Entries that stay are copied as they are.
        let inside: String = keys
            .iter()
            .zip(&wanted)
            .map(
                |(key, norm)| match entries.iter().find(|(k, _)| k == norm) {
                    Some((_, e)) => {
                        let mut raw = self.src[e.tag.start..e.end].to_string();
                        raw.push('\n');
                        raw
                    }
                    None => entry_xml(key),
                },
            )
            .collect();
        self.fill(list, "ENTRIES", keys.len(), String::new(), Some(inside));
        Ok(())
    }
}

/// The changes to make and their summary.
fn work(
    src: &str,
    source: &ParsedLibrary,
    timeline: Timeline,
    options: &TraktorOptions,
) -> Result<(Edits, SyncSummary)> {
    let root = traktor_doc::parse(src)?;
    let version = root.attr(src, "VERSION").unwrap_or_default();
    // Traktor Pro 3 and 4.
    if version != "19" && version != "20" {
        return Err(Error::Unsupported(format!(
            "this collection's version ({version}) isn't one OpenCrate can write"
        )));
    }
    let missing = |what: &str| Error::Unsupported(format!("the Traktor collection has no {what}"));
    let collection_el = root
        .child(src, "COLLECTION")
        .ok_or_else(|| missing("COLLECTION"))?;
    let collection = read_collection(src, collection_el);
    let now = Now::new();
    let mut edits = Edits::default();
    let mut summary = SyncSummary::default();

    // 1. Songs.
    let mut keys: HashMap<usize, String> = HashMap::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut new_entries = String::new();
    let in_scope = tracks_in_scope(source, &options.playlists);
    for &i in &in_scope {
        let Some((_, track)) = source.tracks.get(i) else {
            continue;
        };
        let path = path_key(&track.location);
        // The same file listed twice is one song.
        if let Some(first) = seen.get(&path) {
            if let Some(key) = keys.get(first).cloned() {
                keys.insert(i, key);
            }
            continue;
        }
        seen.insert(path.clone(), i);
        if let Some(existing) = collection.by_path.get(&path) {
            keys.insert(i, existing.key.clone());
            update_entry(
                src,
                existing.el,
                track,
                timeline,
                options,
                &now,
                &mut edits,
                &mut summary,
            );
            continue;
        }
        let skip = |summary: &mut SyncSummary, reason: &str| {
            summary.skipped.push(Skipped {
                title: track.location.clone(),
                reason: reason.into(),
            });
        };
        if !supported(&track.location) {
            skip(&mut summary, "a format Traktor doesn't take");
            continue;
        }
        if !Path::new(&track.location).is_file() {
            skip(&mut summary, "file not found");
            continue;
        }
        let Some(location) = location_of(&track.location, collection.startup_volume.as_deref())
        else {
            skip(&mut summary, "can't tell how Traktor would write its path");
            continue;
        };
        let has_performance =
            !track.cues.is_empty() || !track.loops.is_empty() || !track.beatgrid.is_empty();
        let shift = if has_performance {
            shift_ms(track, timeline)
        } else {
            Some(0.0)
        };
        let (marks, grid) = match shift {
            Some(shift) => {
                let wanted = wanted_marks(track, shift, options.cues);
                let placed = place(&[], &wanted, false, options.cues);
                if placed.no_pad > 0 {
                    summary.skipped.push(Skipped {
                        title: name_of(track),
                        reason: format!("{} hot cue(s) not copied: no free pad", placed.no_pad),
                    });
                }
                let grid = constant_grid(track, shift);
                if grid.is_none() && !track.beatgrid.is_empty() {
                    summary.skipped.push(Skipped {
                        title: name_of(track),
                        reason: "beatgrid not copied: its tempo changes".into(),
                    });
                }
                if shift != 0.0 && (grid.is_some() || !placed.add.is_empty()) {
                    summary.mp3_offsets_estimated += 1;
                }
                (placed.add, grid)
            }
            None => {
                summary.skipped.push(Skipped {
                    title: name_of(track),
                    reason: "added without cues and grid: can't read how this MP3 starts".into(),
                });
                (Vec::new(), None)
            }
        };
        let volume_id = collection
            .volume_ids
            .get(&location.0)
            .unwrap_or(&location.0);
        new_entries.push_str(&new_entry(track, &location, volume_id, &marks, grid, &now));
        keys.insert(i, format!("{}{}{}", location.0, location.1, location.2));
        summary.tracks_added.push(track.location.clone());
    }
    let top = root
        .child(src, "PLAYLISTS")
        .and_then(|p| p.child(src, "NODE"))
        .ok_or_else(|| missing("playlist tree"))?;
    let whole_rewrite = options.mode == SyncMode::Rewrite && options.playlists.is_empty();
    if options.remove_songs && whole_rewrite {
        remove_songs(src, collection_el, top, source, &mut edits, &mut summary)?;
    }
    let mut playlists = Playlists {
        src,
        edits: &mut edits,
        summary: &mut summary,
        mode: options.mode,
        prune: whole_rewrite,
    };
    if !new_entries.is_empty() || !playlists.summary.tracks_removed.is_empty() {
        let count = collection_el.children_named(src, "ENTRY").count()
            + playlists.summary.tracks_added.len()
            - playlists.summary.tracks_removed.len();
        playlists.fill(collection_el, "ENTRIES", count, new_entries, None);
    }

    // 2. Playlists.
    let wanted = wanted_tree(&source.playlists, &options.playlists, &[], &keys);
    playlists.folder(top, &wanted, "")?;
    Ok((edits, summary))
}

#[cfg(test)]
mod tests;
