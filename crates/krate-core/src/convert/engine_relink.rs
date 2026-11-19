//! Switching tracks to a converted file (see [`super::relink`]) in an Engine
//! DJ library (`m.db`).
//!
//! Engine keeps a track's cues, loops and beatgrid in `PerformanceData` as
//! sample positions. Those stay with the track; what changes is the file the
//! `Track` row points at and the facts that describe it (`filename`,
//! `fileType`, `bitrate`, `fileBytes`). Two things depend on the file:
//!
//! - **MP3 timing.** Engine's position is Rekordbox's minus an offset that
//!   is 0 for non-MP3 files and depends on the start of an MP3 (see
//!   `audio::mp3`). A converted file has the same musical timeline, so every
//!   stored position moves by `old_offset - new_offset`.
//! - **Sample rate.** If the new file has another rate, positions (and the
//!   sample counts in `trackData` / `beatData`) are scaled by new / old.
//!
//! When neither changes, the performance blobs are not rewritten at all.
//! The overview waveform is left alone (it doesn't depend on either).

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use unicode_normalization::UnicodeNormalization;

use super::relink::{FileSwitch, SwitchReport};
use crate::audio::ffmpeg::Format;
use crate::audio::mp3;
use crate::backup::{self, BackupProof, Target};
use crate::parsers::engine_dj::blobs;
use crate::parsers::engine_dj::database_path;
use crate::util::now_unix;
use crate::{Error, Result};

/// The Engine schema version this writer has been checked against.
const SUPPORTED_SCHEMA: (i64, i64) = (3, 0);

/// Point Engine DJ tracks at their converted files. Tracks that aren't in
/// this library, or whose new location is already another Engine track, are
/// skipped with a reason. The old files are never touched.
///
/// Same safety as `engine_dj::update_metadata`: backup proof, Engine closed,
/// one immediate transaction, integrity check with automatic restore.
pub fn switch_files(
    library_dir: &Path,
    switches: &[FileSwitch],
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<SwitchReport> {
    proof.covers(&Target::EngineDj {
        library_dir: library_dir.to_path_buf(),
    })?;
    if super::engine_dj::is_engine_running() {
        return Err(Error::AppRunning("Engine DJ".into()));
    }
    let mut conn = Connection::open_with_flags(
        database_path(library_dir),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    check_schema(&conn)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut ids = track_ids_by_path(&tx, library_dir)?;
    let now = now_unix();
    let mut report = SwitchReport::default();
    for s in switches {
        match switch_one(&tx, library_dir, &mut ids, s, now)? {
            Ok(()) => report.switched += 1,
            Err(why) => report.skipped.push((s.old_location.clone(), why)),
        }
    }
    tx.commit()?;

    let check: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        drop(conn);
        let info = backup::list(backups_root)?
            .into_iter()
            .find(|b| b.dir == proof.dir())
            .ok_or_else(|| Error::BackupVerification("backup for restore not found".into()))?;
        backup::restore(&info, backups_root)?;
        return Err(Error::BackupVerification(format!(
            "integrity check failed after switching files ({check}); the backup was restored"
        )));
    }
    log::info!(
        "Engine DJ {}: {} tracks switched to converted files, {} skipped",
        library_dir.display(),
        report.switched,
        report.skipped.len()
    );
    Ok(report)
}

/// Switch one track. The outer `Result` is a database error (abort
/// everything); the inner `Err` is a reason to skip just this track, and
/// nothing has been written for it when it is returned.
fn switch_one(
    tx: &Transaction,
    library_dir: &Path,
    ids: &mut HashMap<String, i64>,
    s: &FileSwitch,
    now: i64,
) -> Result<std::result::Result<(), String>> {
    let old_key = path_key(&s.old_location);
    let new_key = path_key(&s.new_location);
    let Some(&id) = ids.get(&old_key) else {
        return Ok(Err("not in this Engine DJ library".into()));
    };
    if old_key == new_key {
        return Ok(Err("already points at this file".into()));
    }
    if ids.contains_key(&new_key) {
        return Ok(Err(
            "the converted file is already another track in Engine DJ".into(),
        ));
    }
    let Some(relative) = relative_to(library_dir, Path::new(&s.new_location)) else {
        return Ok(Err(
            "the converted file is on another drive than the Engine library".into(),
        ));
    };
    let file_name = Path::new(&s.new_location)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file_type = Path::new(&s.new_location)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let perf = match shifted_performance(tx, id, s) {
        Ok(p) => p,
        Err(why) => return Ok(Err(why)),
    };

    tx.execute(
        "UPDATE Track SET path = ?1, filename = ?2, fileType = ?3, bitrate = ?4,
                fileBytes = ?5, lastEditTime = ?6
         WHERE id = ?7",
        params![
            relative,
            file_name,
            file_type,
            s.bitrate_kbps.map(i64::from),
            i64::try_from(s.size_bytes).unwrap_or(i64::MAX),
            now,
            id
        ],
    )?;
    for (column, blob) in [
        ("trackData", &perf.track_data),
        ("quickCues", &perf.quick_cues),
        ("loops", &perf.loops),
        ("beatData", &perf.beat_data),
    ] {
        if let Some(b) = blob {
            // `column` is one of the fixed names above.
            tx.execute(
                &format!("UPDATE PerformanceData SET {column} = ?1 WHERE trackId = ?2"),
                params![b, id],
            )?;
        }
    }
    ids.remove(&old_key);
    ids.insert(new_key, id);
    log::info!(
        "Engine DJ: track {id} now points at {} (was {})",
        s.new_location,
        s.old_location
    );
    Ok(Ok(()))
}

/// New blobs for the changed parts of a track's performance data (`None` =
/// leave as is). `Err` is a reason the track can't be switched safely.
#[derive(Default)]
struct Shifted {
    track_data: Option<Vec<u8>>,
    quick_cues: Option<Vec<u8>>,
    loops: Option<Vec<u8>>,
    beat_data: Option<Vec<u8>>,
}

/// Samples to subtract from a Rekordbox position for this file (0 unless
/// it's an MP3). An MP3 whose start couldn't be read gets the common
/// offset, as `engine_dj::mp3_offset_samples` does.
fn offset_samples(format: Option<Format>, start: &Option<mp3::Mp3Start>) -> f64 {
    match (start, format) {
        (Some(start), _) => mp3::rekordbox_to_engine_offset_samples(start),
        (None, Some(Format::Mp3)) => 2292.0,
        (None, _) => 0.0,
    }
}

fn shifted_performance(
    tx: &Transaction,
    id: i64,
    s: &FileSwitch,
) -> std::result::Result<Shifted, String> {
    let db = |e: rusqlite::Error| format!("couldn't read the track's performance data: {e}");
    let row: Option<[Option<Vec<u8>>; 4]> = tx
        .query_row(
            "SELECT trackData, quickCues, loops, beatData FROM PerformanceData WHERE trackId = ?1",
            [id],
            |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]),
        )
        .optional()
        .map_err(db)?;
    let Some([track_data, quick_cues, loops, beat_data]) = row else {
        return Ok(Shifted::default());
    };

    let shift =
        offset_samples(s.old_format, &s.old_mp3) - offset_samples(Some(s.new_format), &s.new_mp3);
    // The rate the stored positions are in (from trackData), and the new one.
    let track_raw = track_data
        .as_deref()
        .map(|b| blobs::uncompress(b).map_err(|e| format!("unreadable trackData: {e}")))
        .transpose()?
        .unwrap_or_default();
    let old_rate = blobs::sample_rate(&track_raw).ok().flatten();
    let new_rate = s.sample_rate_hz.map(f64::from).filter(|r| *r > 0.0);
    let ratio = match (old_rate, new_rate) {
        (Some(o), Some(n)) if (o - n).abs() > 0.5 => n / o,
        _ => 1.0,
    };
    if shift == 0.0 && ratio == 1.0 {
        return Ok(Shifted::default());
    }
    // A position in the old file's samples -> the new file's. The Rekordbox
    // position is the old one plus its offset.
    let moved = |pos: f64| {
        (pos + offset_samples(s.old_format, &s.old_mp3)) * ratio
            - offset_samples(Some(s.new_format), &s.new_mp3)
    };
    let moved_cue = |pos: f64| moved(pos).max(0.0);
    let mut out = Shifted::default();

    if ratio != 1.0 && track_raw.len() >= 16 {
        // sampleRate (f64 BE), sampleCount (i64 BE), then the rest as it was.
        let mut raw = track_raw.clone();
        let count = i64::from_be_bytes(raw[8..16].try_into().map_err(|_| "short trackData")?);
        if let Some(n) = new_rate {
            raw[..8].copy_from_slice(&n.to_be_bytes());
            raw[8..16].copy_from_slice(&((count as f64 * ratio).round() as i64).to_be_bytes());
        }
        out.track_data = Some(blobs::compress(&raw).map_err(|e| e.to_string())?);
    }

    if let Some(blob) = quick_cues.as_deref().filter(|b| b.len() > 4) {
        let raw = blobs::uncompress(blob).map_err(|e| format!("unreadable quickCues: {e}"))?;
        let mut q = blobs::quick_cues(&raw).map_err(|e| format!("unreadable quickCues: {e}"))?;
        for c in &mut q.hot_cues {
            c.sample_offset = moved_cue(c.sample_offset);
        }
        // Unset main cues are -1 and stay so.
        for v in [&mut q.raw_main.adjusted, &mut q.raw_main.default] {
            if *v >= 0.0 {
                *v = moved_cue(*v);
            }
        }
        if let Some(m) = q.main_cue.as_mut() {
            *m = q.raw_main.adjusted;
        }
        out.quick_cues =
            Some(blobs::compress(&blobs::encode_quick_cues(&q)).map_err(|e| e.to_string())?);
    }

    if let Some(blob) = loops.as_deref().filter(|b| !b.is_empty()) {
        let mut l = blobs::loops(blob).map_err(|e| format!("unreadable loops: {e}"))?;
        for x in &mut l {
            x.start = moved_cue(x.start);
            x.end = moved_cue(x.end);
        }
        out.loops = Some(blobs::encode_loops(&l));
    }

    if let Some(blob) = beat_data.as_deref().filter(|b| b.len() > 4) {
        let raw = blobs::uncompress(blob).map_err(|e| format!("unreadable beatData: {e}"))?;
        if let Some(mut b) =
            blobs::beat_data_full(&raw).map_err(|e| format!("unreadable beatData: {e}"))?
        {
            for m in b.default_grid.iter_mut().chain(b.adjusted_grid.iter_mut()) {
                // Grid markers may legitimately sit before the first sample.
                m.sample_offset = moved(m.sample_offset);
            }
            if let Some(n) = new_rate {
                b.sample_rate = n;
            }
            b.sample_count = (b.sample_count * ratio).round();
            out.beat_data =
                Some(blobs::compress(&blobs::encode_beat_data(&b)).map_err(|e| e.to_string())?);
        }
    }
    Ok(out)
}

fn check_schema(conn: &Connection) -> Result<()> {
    let (major, minor): (i64, i64) = conn.query_row(
        "SELECT schemaVersionMajor, schemaVersionMinor FROM Information",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if (major, minor) != SUPPORTED_SCHEMA {
        return Err(Error::Unsupported(format!(
            "Engine DJ database schema {major}.{minor} hasn't been tested with OpenCrate; not writing to it"
        )));
    }
    Ok(())
}

/// Engine track ids by absolute path (Engine stores paths relative to the
/// library folder).
pub(super) fn track_ids_by_path(
    conn: &Connection,
    library_dir: &Path,
) -> Result<HashMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT id, path FROM Track WHERE path IS NOT NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = HashMap::new();
    let mut seen = HashSet::new();
    for row in rows {
        let (id, rel) = row?;
        let key = path_key(&resolve(library_dir, &rel));
        // Two rows for one file: leave both alone rather than guess.
        if !seen.insert(key.clone()) {
            out.remove(&key);
            continue;
        }
        out.insert(key, id);
    }
    Ok(out)
}

#[cfg(test)]
pub(super) fn resolve_for_tests(library_dir: &Path, relative: &str) -> String {
    resolve(library_dir, relative)
}

fn resolve(library_dir: &Path, relative: &str) -> String {
    let mut out = PathBuf::new();
    for part in library_dir.join(relative).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

/// Comparison key: `/`-separated, Unicode NFC (macOS file names are NFD),
/// case-insensitive (default on macOS and Windows).
pub(super) fn path_key(path: &str) -> String {
    path.replace('\\', "/")
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

/// `file` relative to `base`, `/`-separated, or `None` on different roots.
pub(super) fn relative_to(base: &Path, file: &Path) -> Option<String> {
    let base: Vec<Component> = base.components().collect();
    let file: Vec<Component> = file.components().collect();
    if base.first() != file.first() {
        return None;
    }
    let common = base.iter().zip(&file).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> =
        std::iter::repeat_n("..".to_string(), base.len() - common).collect();
    parts.extend(
        file[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::engine_new::create_library;
    use crate::parsers::engine_dj::blobs::{BeatData, GridMarker, HotCue, QuickCues, SavedLoop};

    fn mp3_lame() -> mp3::Mp3Start {
        mp3::Mp3Start {
            has_header_frame: true,
            encoder: "LAME".into(),
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        lib: PathBuf,
        music: PathBuf,
        backups: PathBuf,
    }

    /// An Engine library with one track `Music/a.mp3` (cue at 10000, loop
    /// 20000-30000, grid marker at 5000, 44.1 kHz) and a second `Music/b.flac`.
    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("Engine Library");
        create_library(&lib).unwrap();
        let music = dir.path().join("Music");
        std::fs::create_dir_all(&music).unwrap();
        let conn = Connection::open(database_path(&lib)).unwrap();
        for (name, ty) in [("a.mp3", "mp3"), ("b.flac", "flac")] {
            conn.execute(
                "INSERT INTO Track (path, filename, fileType, bitrate, fileBytes, length)
                 VALUES (?1, ?2, ?3, 320, 1000, 200)",
                params![format!("../Music/{name}"), name, ty],
            )
            .unwrap();
        }
        let q = QuickCues {
            hot_cues: vec![HotCue {
                slot: 0,
                label: "In".into(),
                sample_offset: 10_000.0,
                color: (1, 2, 3),
            }],
            main_cue: None,
            raw_main: blobs::RawMainCue {
                adjusted: 0.0,
                is_adjusted: 0,
                default: 4_000.0,
            },
            slot_count: 8,
        };
        let l = vec![SavedLoop {
            slot: 0,
            label: "L".into(),
            start: 20_000.0,
            end: 30_000.0,
            color: (1, 2, 3),
        }];
        let marker = |o: f64| GridMarker {
            sample_offset: o,
            beat_number: 0,
            beats_to_next: 100,
            unknown: 0,
        };
        let b = BeatData {
            sample_rate: 44_100.0,
            sample_count: 8_820_000.0,
            is_set: 1,
            default_grid: vec![marker(5_000.0)],
            adjusted_grid: vec![marker(5_000.0)],
            source_flag: 3,
        };
        conn.execute(
            "UPDATE PerformanceData SET trackData = ?1, quickCues = ?2, loops = ?3, beatData = ?4
             WHERE trackId = 1",
            params![
                blobs::compress(&blobs::encode_track_data(44_100.0, 8_820_000, Some(3))).unwrap(),
                blobs::compress(&blobs::encode_quick_cues(&q)).unwrap(),
                blobs::encode_loops(&l),
                blobs::compress(&blobs::encode_beat_data(&b)).unwrap(),
            ],
        )
        .unwrap();
        Fixture {
            backups: dir.path().join("backups"),
            _dir: dir,
            lib,
            music,
        }
    }

    fn proof(f: &Fixture) -> BackupProof {
        backup::create(
            &Target::EngineDj {
                library_dir: f.lib.clone(),
            },
            &f.backups,
            "test",
        )
        .unwrap()
    }

    fn switch(f: &Fixture, old: &str, new: &str, new_format: Format, new_mp3: bool) -> FileSwitch {
        FileSwitch {
            old_location: f.music.join(old).to_string_lossy().into_owned(),
            new_location: f.music.join(new).to_string_lossy().into_owned(),
            old_format: Some(Format::Mp3),
            new_format,
            bitrate_kbps: Some(1411),
            sample_rate_hz: Some(44_100),
            bit_depth: Some(16),
            size_bytes: 5555,
            old_mp3: Some(mp3_lame()),
            new_mp3: new_mp3.then(mp3_lame),
        }
    }

    fn perf(f: &Fixture, id: i64) -> (QuickCues, Vec<SavedLoop>, BeatData, Vec<u8>) {
        let c = Connection::open(database_path(&f.lib)).unwrap();
        let (t, q, l, b): (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) = c
            .query_row(
                "SELECT trackData, quickCues, loops, beatData FROM PerformanceData WHERE trackId = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        (
            blobs::quick_cues(&blobs::uncompress(&q).unwrap()).unwrap(),
            blobs::loops(&l).unwrap(),
            blobs::beat_data_full(&blobs::uncompress(&b).unwrap())
                .unwrap()
                .unwrap(),
            blobs::uncompress(&t).unwrap(),
        )
    }

    #[test]
    fn mp3_to_flac_moves_the_file_and_shifts_positions() {
        if super::super::engine_dj::is_engine_running() {
            return;
        }
        let f = fixture();
        let p = proof(&f);
        let s = switch(&f, "a.mp3", "a.flac", Format::Flac, false);
        let r = switch_files(&f.lib, &[s], &p, &f.backups).unwrap();
        assert_eq!((r.switched, r.skipped.len()), (1, 0));
        let c = Connection::open(database_path(&f.lib)).unwrap();
        let row: (String, String, String, i64, i64) = c
            .query_row(
                "SELECT path, filename, fileType, bitrate, fileBytes FROM Track WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            row,
            (
                "../Music/a.flac".into(),
                "a.flac".into(),
                "flac".into(),
                1411,
                5555
            )
        );
        // LAME MP3 -> FLAC: Engine positions move 2292 samples later.
        let (q, l, b, t) = perf(&f, 1);
        assert_eq!(q.hot_cues[0].sample_offset, 12_292.0);
        assert_eq!(q.hot_cues[0].label, "In");
        assert_eq!(q.raw_main.default, 6_292.0);
        assert_eq!((l[0].start, l[0].end), (22_292.0, 32_292.0));
        assert_eq!(b.adjusted_grid[0].sample_offset, 7_292.0);
        assert_eq!(b.default_grid[0].sample_offset, 7_292.0);
        // Rate unchanged: trackData kept as it was (key included).
        assert_eq!(t.len(), 68);
        // The other track is untouched.
        let other: String = c
            .query_row("SELECT path FROM Track WHERE id = 2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(other, "../Music/b.flac");
    }

    #[test]
    fn no_shift_leaves_the_blobs_alone() {
        if super::super::engine_dj::is_engine_running() {
            return;
        }
        let f = fixture();
        let p = proof(&f);
        let before = {
            let c = Connection::open(database_path(&f.lib)).unwrap();
            c.query_row(
                "SELECT quickCues, beatData, loops FROM PerformanceData WHERE trackId = 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, Vec<u8>>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        // MP3 (LAME) -> MP3 (LAME): same offset.
        let s = switch(&f, "a.mp3", "a-320.mp3", Format::Mp3, true);
        let r = switch_files(&f.lib, &[s], &p, &f.backups).unwrap();
        assert_eq!(r.switched, 1);
        let c = Connection::open(database_path(&f.lib)).unwrap();
        let after = c
            .query_row(
                "SELECT quickCues, beatData, loops FROM PerformanceData WHERE trackId = 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, Vec<u8>>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn a_new_sample_rate_scales_positions_and_counts() {
        if super::super::engine_dj::is_engine_running() {
            return;
        }
        let f = fixture();
        let p = proof(&f);
        let mut s = switch(&f, "a.mp3", "a.flac", Format::Flac, false);
        s.old_format = Some(Format::Flac);
        s.old_mp3 = None;
        s.sample_rate_hz = Some(88_200);
        switch_files(&f.lib, &[s], &p, &f.backups).unwrap();
        let (q, _, b, t) = perf(&f, 1);
        assert_eq!(q.hot_cues[0].sample_offset, 20_000.0);
        assert_eq!(b.sample_rate, 88_200.0);
        assert_eq!(b.sample_count, 17_640_000.0);
        assert_eq!(&t[..8], &88_200.0f64.to_be_bytes());
        assert_eq!(&t[8..16], &17_640_000i64.to_be_bytes());
    }

    #[test]
    fn skips_unknown_tracks_and_taken_locations() {
        if super::super::engine_dj::is_engine_running() {
            return;
        }
        let f = fixture();
        let p = proof(&f);
        let unknown = switch(&f, "nope.mp3", "nope.flac", Format::Flac, false);
        // a.mp3 -> b.flac: already another Engine track.
        let taken = switch(&f, "a.mp3", "b.flac", Format::Flac, false);
        let r = switch_files(&f.lib, &[unknown, taken], &p, &f.backups).unwrap();
        assert_eq!(r.switched, 0);
        assert_eq!(r.skipped.len(), 2);
        let c = Connection::open(database_path(&f.lib)).unwrap();
        let path: String = c
            .query_row("SELECT path FROM Track WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(path, "../Music/a.mp3");
    }

    #[test]
    fn nfd_and_nfc_paths_match() {
        assert_eq!(path_key("/m/Caf\u{e9}.mp3"), path_key("/m/Cafe\u{301}.MP3"));
    }

    /// Needs a copy of a real Engine library: run with `--ignored`. Works on
    /// a temporary copy; the fixture itself is never written.
    #[test]
    #[ignore]
    fn switches_a_track_in_a_copy_of_a_real_library() {
        if super::super::engine_dj::is_engine_running() {
            return;
        }
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/engine");
        if !database_path(&src).is_file() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("Engine Library");
        std::fs::create_dir_all(lib.join("Database2")).unwrap();
        for e in std::fs::read_dir(src.join("Database2")).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "db") {
                std::fs::copy(&p, lib.join("Database2").join(p.file_name().unwrap())).unwrap();
            }
        }
        let conn = Connection::open(database_path(&lib)).unwrap();
        let (rel, size): (String, i64) = conn
            .query_row(
                "SELECT path, COALESCE(fileBytes, 0) FROM Track WHERE path IS NOT NULL LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        drop(conn);
        let old = resolve(&lib, &rel);
        let new = format!("{old}.converted.flac");
        let backups = tmp.path().join("backups");
        let p = backup::create(
            &Target::EngineDj {
                library_dir: lib.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        let s = FileSwitch {
            old_location: old.clone(),
            new_location: new,
            old_format: None,
            new_format: Format::Flac,
            bitrate_kbps: Some(1000),
            sample_rate_hz: None,
            bit_depth: Some(16),
            size_bytes: size as u64,
            old_mp3: None,
            new_mp3: None,
        };
        let r = switch_files(&lib, &[s], &p, &backups).unwrap();
        assert_eq!(r.switched, 1, "{:?}", r.skipped);
        let conn = Connection::open(database_path(&lib)).unwrap();
        let ok: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
    }
}
