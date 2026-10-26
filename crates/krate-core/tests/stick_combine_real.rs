//! A real stick's libraries joined into one, read-only:
//! `KRATE_STICK=<root of a plugged-in stick> cargo test -p krate-core
//! --test stick_combine_real -- --ignored --nocapture`.

use std::path::PathBuf;

use krate_core::convert::{stick, stick_combine};
use krate_core::model::SourceKind;
use krate_core::parsers;

#[test]
#[ignore]
fn a_real_sticks_libraries_join_into_one() {
    let Some(root) = std::env::var_os("KRATE_STICK").map(PathBuf::from) else {
        eprintln!("set KRATE_STICK to a stick's root, skipping");
        return;
    };
    let mut libs = Vec::new();
    for (format, kind, path) in [
        ("rekordbox", SourceKind::RekordboxUsb, root.clone()),
        (
            "rekordbox_legacy",
            SourceKind::RekordboxUsbLegacy,
            root.clone(),
        ),
        ("engine", SourceKind::EngineUsb, stick::engine_dir(&root)),
    ] {
        match parsers::parse_source(kind, &path) {
            Ok(l) => {
                eprintln!("{format}: {} tracks", l.tracks.len());
                libs.push((format.to_string(), l));
            }
            Err(e) => eprintln!("{format}: not read ({e})"),
        }
    }
    let combined = stick_combine::combine(&libs);
    eprintln!(
        "joined: {} songs, {} playlists/folders with badges, {} songs held more than once",
        combined.library.tracks.len(),
        combined.badges.len(),
        combined.duplicates.len()
    );
    for d in combined.duplicates.iter().take(10) {
        eprintln!("  {} x{} in {:?}", d.name, d.copies, d.formats);
    }
    for b in combined
        .badges
        .iter()
        .filter(|b| b.formats.len() != libs.len())
        .take(10)
    {
        eprintln!("  only in {:?}: {}", b.formats, b.path.join(" / "));
    }
    let most = libs.iter().map(|(_, l)| l.tracks.len()).max().unwrap_or(0);
    assert!(combined.library.tracks.len() >= most.saturating_sub(combined.duplicates.len() * 4));
}

/// The same stick's songs added to a scratch (in-memory) OpenCrate library,
/// then every library's versions kept and the defaults applied.
#[test]
#[ignore]
fn a_real_sticks_versions_are_kept_and_chosen() {
    use krate_core::library::Library;
    use krate_core::library::versions::{
        Place, Prefer, VersionDefaults, VersionKind, VersionOrigin,
    };
    let Some(root) = std::env::var_os("KRATE_STICK").map(PathBuf::from) else {
        return;
    };
    let mut libs = Vec::new();
    for (format, kind, path) in [
        ("rekordbox", SourceKind::RekordboxUsb, root.clone()),
        (
            "rekordbox_legacy",
            SourceKind::RekordboxUsbLegacy,
            root.clone(),
        ),
        ("engine", SourceKind::EngineUsb, stick::engine_dir(&root)),
    ] {
        if let Ok(l) = parsers::parse_source(kind, &path) {
            libs.push((format, kind, l));
        }
    }
    let joined = stick_combine::combine(
        &libs
            .iter()
            .map(|(f, _, l)| (f.to_string(), l.clone()))
            .collect::<Vec<_>>(),
    );
    let mut lib = Library::open_in_memory().unwrap();
    // The songs as OpenCrate would hold them (read from the stick's files).
    let songs: Vec<_> = joined
        .library
        .tracks
        .iter()
        .map(|(_, t)| {
            let mut t = t.clone();
            t.cues.clear();
            t.loops.clear();
            t.beatgrid.clear();
            t
        })
        .collect();
    lib.own_add(&songs, None).unwrap();
    lib.set_version_defaults(&VersionDefaults {
        cues: Prefer::Rekordbox,
        grid: Prefer::Engine,
        place: Place::Stick,
        merge: Prefer::Own,
    })
    .unwrap();
    let mut touched = Vec::new();
    for (format, kind, parsed) in &libs {
        let origin = VersionOrigin {
            kind: *kind,
            key: format!("stick:{format}"),
            label: format.to_string(),
        };
        let r = lib.capture_versions(&origin, parsed).unwrap();
        eprintln!(
            "{format}: stored {}, unchanged {}, not in library {}, uncertain {}, unusable {}",
            r.stored,
            r.unchanged,
            r.not_in_library,
            r.uncertain.len(),
            r.unusable.len()
        );
        for u in r.unusable.iter().take(3) {
            eprintln!("   {u}");
        }
        touched.extend(r.touched);
    }
    touched.sort();
    touched.dedup();
    let chosen = lib.apply_version_defaults(&touched, false).unwrap();
    eprintln!("{} songs touched, {chosen} choices made", touched.len());
    let with_cues = touched
        .iter()
        .filter(|&&id| lib.chosen_version(id, VersionKind::Cues).unwrap().is_some())
        .count();
    let with_grid = touched
        .iter()
        .filter(|&&id| lib.chosen_version(id, VersionKind::Grid).unwrap().is_some())
        .count();
    eprintln!("cues chosen for {with_cues} songs, grid for {with_grid}");
    // After Engine's positions are moved onto Rekordbox's timeline, the two
    // apps' first beats for the same song should agree.
    let mut diffs = Vec::new();
    for &id in &touched {
        let versions = lib.track_versions(id).unwrap();
        let first = |engine: bool| {
            versions
                .iter()
                .filter(|v| v.kind == VersionKind::Grid)
                .filter(|v| (v.origin.kind == SourceKind::EngineUsb) == engine)
                .find_map(|v| v.grid())
                .and_then(|g| g.first().map(|m| (m.position_ms, m.bpm)))
        };
        if let (Some((rb, bpm)), Some((en, _))) = (first(false), first(true)) {
            // The apps may anchor their grids on different beats: compare
            // the position within the beat.
            let beat = 60_000.0 / bpm;
            let d = (rb - en).rem_euclid(beat);
            diffs.push(d.min(beat - d));
        }
    }
    diffs.sort_by(|a, b| a.total_cmp(b));
    if let Some(median) = diffs.get(diffs.len() / 2) {
        eprintln!(
            "{} songs with both grids; first beat differs by median {median:.1} ms, 95th {:.1} ms, max {:.1} ms",
            diffs.len(),
            diffs[diffs.len() * 95 / 100],
            diffs[diffs.len() - 1]
        );
    }
    assert!(!touched.is_empty());
}

/// A copy of a real OpenCrate library (`KRATE_DB`) with a real stick
/// (`KRATE_STICK`): what keeping the stick's versions would do. The copy is
/// opened in a scratch folder; nothing real is written.
#[test]
#[ignore]
fn a_copy_of_a_real_library_keeps_the_sticks_versions() {
    use krate_core::library::Library;
    use krate_core::library::versions::VersionOrigin;
    let (Some(db), Some(root)) = (
        std::env::var_os("KRATE_DB").map(PathBuf::from),
        std::env::var_os("KRATE_STICK").map(PathBuf::from),
    ) else {
        return;
    };
    let mut lib = Library::open(&db).unwrap();
    for (format, kind, path) in [
        ("rekordbox", SourceKind::RekordboxUsb, root.clone()),
        (
            "rekordbox_legacy",
            SourceKind::RekordboxUsbLegacy,
            root.clone(),
        ),
        ("engine", SourceKind::EngineUsb, stick::engine_dir(&root)),
    ] {
        let parsed = parsers::parse_source(kind, &path).unwrap();
        let origin = VersionOrigin {
            kind,
            key: format!("test:{format}"),
            label: format.into(),
        };
        let r = lib.capture_versions(&origin, &parsed).unwrap();
        eprintln!(
            "{format}: {} matched, stored {}, uncertain {}, not in library {}, filled {}",
            r.matched.len(),
            r.stored,
            r.uncertain.len(),
            r.not_in_library,
            r.filled
        );
    }
}
