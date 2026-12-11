//! Writing Tidy changes into a COPY of a real Rekordbox `master.db`
//! (`test-libraries/rekordbox-db/master.db`, or the file named by
//! `KRATE_MASTER_DB`). Skipped when absent. Checks the result reads back
//! through rbox (the same way OpenCrate imports Rekordbox), that Rekordbox's
//! bookkeeping (change counter, TrackInfoUpdated, timestamps) is kept, and
//! that the database passes an integrity check.

use std::path::{Path, PathBuf};

use krate_core::backup::{self, Target};
use krate_core::cleanup::Field;
use krate_core::convert::engine_dj::MetadataUpdate;
use krate_core::convert::rekordbox_db as writer;
use krate_core::model::Track;
use krate_core::parsers::rekordbox_db::{self, Location};

fn fixture() -> Option<PathBuf> {
    let p = std::env::var_os("KRATE_MASTER_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../test-libraries/rekordbox-db/master.db")
        });
    p.is_file().then_some(p)
}

fn raw(db: &Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(db).unwrap();
    let key: String = "513ge593d49928d46ggb9ggc9d8e:4254c85:f8e426eg8b92843b2gg547195:8"
        .bytes()
        .map(|b| (b - 1) as char)
        .collect();
    conn.pragma_update(None, "key", &key).unwrap();
    conn
}

fn counter(db: &Path) -> i64 {
    raw(db)
        .query_row(
            "SELECT int_1 FROM agentRegistry WHERE registry_id = 'localUpdateCount'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn track<'a>(lib: &'a krate_core::model::ParsedLibrary, location: &str) -> &'a Track {
    &lib.tracks
        .iter()
        .find(|(_, t)| t.location == location)
        .unwrap()
        .1
}

#[test]
fn writes_tidy_changes_into_a_copy_of_master_db() {
    let Some(original) = fixture() else {
        eprintln!("no master.db fixture, skipping");
        return;
    };
    let original_bytes = std::fs::read(&original).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&original, &db).unwrap();

    let before = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    // Three tracks with different artists; the second has a genre, and no
    // other track shares any of their paths.
    let usable = |t: &&Track| {
        !t.location.is_empty()
            && !t.artist.is_empty()
            && !t.title.is_empty()
            && before
                .tracks
                .iter()
                .filter(|(_, o)| o.location.eq_ignore_ascii_case(&t.location))
                .count()
                == 1
    };
    let mut candidates = before.tracks.iter().map(|(_, t)| t).filter(usable);
    let a = candidates.next().unwrap().clone();
    let b = candidates
        .clone()
        .find(|t| t.artist != a.artist && !t.genre.is_empty())
        .unwrap()
        .clone();
    let c = candidates
        .find(|t| t.artist != a.artist && t.location != b.location)
        .unwrap()
        .clone();

    let updates = vec![
        MetadataUpdate {
            location: a.location.clone(),
            fields: vec![
                (Field::Title, format!("{} (OpenCrate)", a.title)),
                (Field::Comment, String::new()),
            ],
            file_bytes: None,
        },
        MetadataUpdate {
            location: b.location.clone(),
            // An artist that already exists, and clearing a reference.
            fields: vec![
                (Field::Artist, a.artist.clone()),
                (Field::Genre, String::new()),
            ],
            file_bytes: None,
        },
        MetadataUpdate {
            location: c.location.clone(),
            // Names that don't exist yet: new rows.
            fields: vec![
                (Field::Artist, "OpenCrate Test Artist 7f3a".into()),
                (Field::Album, "OpenCrate Test Album 7f3a".into()),
                (Field::Label, "OpenCrate Test Label 7f3a".into()),
                (Field::Remixer, "OpenCrate Test Remixer 7f3a".into()),
            ],
            file_bytes: None,
        },
    ];

    let backups = tmp.path().join("backups");
    let target = Target::RekordboxDb {
        db_path: db.clone(),
    };
    let proof = backup::create(&target, &backups, "test").unwrap();
    let counter_before = counter(&db);
    let info_before: String = raw(&db)
        .query_row(
            "SELECT COALESCE(TrackInfoUpdated, '0') FROM djmdContent WHERE FolderPath = ?1",
            [&a.location],
            |r| r.get(0),
        )
        .unwrap();

    let changed = writer::update_metadata(&db, &updates, &proof, &backups).unwrap();
    assert_eq!(changed, 3);

    // Rekordbox's bookkeeping: 3 tracks + 4 new rows (artist, album,
    // label, remixer-artist) each took one change number.
    assert_eq!(counter(&db), counter_before + 7);
    let conn = raw(&db);
    let (info_after, usn, updated): (String, i64, String) = conn
        .query_row(
            "SELECT TrackInfoUpdated, rb_local_usn, updated_at FROM djmdContent WHERE FolderPath = ?1",
            [&a.location],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        info_after.parse::<i64>().unwrap(),
        info_before.parse::<i64>().unwrap() + 1
    );
    assert!(usn > counter_before && usn <= counter_before + 7);
    let format = regex::Regex::new(r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3} \+00:00$").unwrap();
    assert!(format.is_match(&updated), "{updated}");
    let new_artists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM djmdArtist WHERE Name LIKE 'OpenCrate Test % 7f3a' AND UUID IS NOT NULL AND rb_local_usn > ?1",
            [counter_before],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(new_artists, 2);
    let check: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    drop(conn);

    // Reads back through rbox, as OpenCrate's importer (and Rekordbox) see it.
    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    assert_eq!(after.tracks.len(), before.tracks.len());
    let ta = track(&after, &a.location);
    assert_eq!(ta.title, format!("{} (OpenCrate)", a.title));
    assert_eq!(ta.comment, "");
    assert_eq!(ta.artist, a.artist);
    let tb = track(&after, &b.location);
    assert_eq!(tb.artist, a.artist);
    assert_eq!(tb.genre, "");
    assert_eq!(tb.title, b.title);
    let tc = track(&after, &c.location);
    assert_eq!(tc.artist, "OpenCrate Test Artist 7f3a");
    assert_eq!(tc.album, "OpenCrate Test Album 7f3a");
    assert_eq!(tc.label, "OpenCrate Test Label 7f3a");
    assert_eq!(tc.remixer, "OpenCrate Test Remixer 7f3a");
    assert_eq!(tc.title, c.title);
    // Everything else untouched: cues and the other tracks.
    for ((_, x), (_, y)) in before.tracks.iter().zip(&after.tracks) {
        assert_eq!(x.cues, y.cues);
        if ![&a.location, &b.location, &c.location].contains(&&x.location) {
            assert_eq!(x, y);
        }
    }

    // Writing the same again changes nothing and uses no change numbers.
    let proof = backup::create(&target, &backups, "test").unwrap();
    let counter_mid = counter(&db);
    assert_eq!(
        writer::update_metadata(&db, &updates, &proof, &backups).unwrap(),
        0
    );
    assert_eq!(counter(&db), counter_mid);

    // No SQLite side files left behind, and the original never touched.
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut side = db.clone().into_os_string();
        side.push(suffix);
        assert!(!PathBuf::from(side).exists(), "{suffix} left behind");
    }
    assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
}

#[test]
fn tidy_apply_and_undo_with_rekordbox_target() {
    use krate_core::backup::files::Mode;
    use krate_core::cleanup::apply::{self, RekordboxTarget, Targets};
    use krate_core::cleanup::{FieldChange, TrackFix};

    let Some(original) = fixture() else {
        eprintln!("no master.db fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&original, &db).unwrap();
    let lib = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    // An MP3 that exists; work on a copy of it, never the real file.
    let (id, t) = lib
        .tracks
        .iter()
        .find(|(_, t)| {
            t.location.to_lowercase().ends_with(".mp3")
                && Path::new(&t.location).is_file()
                && !t.title.is_empty()
        })
        .unwrap();
    let copy = tmp.path().join("copy.mp3");
    std::fs::copy(&t.location, &copy).unwrap();
    let copy_str = copy.to_string_lossy().into_owned();
    raw(&db)
        .execute(
            "UPDATE djmdContent SET FolderPath = ?1 WHERE ID = ?2",
            [&copy_str, id],
        )
        .unwrap();
    let file_before = std::fs::read(&copy).unwrap();
    let new_year = if t.year == Some(1999) { 1998 } else { 1999 };

    let fixes = vec![TrackFix {
        location: copy_str.clone(),
        display: t.title.clone(),
        changes: vec![
            FieldChange {
                field: Field::Title,
                before: t.title.clone(),
                after: format!("{} (Tidied)", t.title),
                by: vec![],
                file_before: None,
            },
            FieldChange {
                field: Field::Genre,
                before: t.genre.clone(),
                after: "OpenCrate Genre 7f3a".into(),
                by: vec![],
                file_before: None,
            },
            FieldChange {
                field: Field::Year,
                before: t.year.map(|y| y.to_string()).unwrap_or_default(),
                after: new_year.to_string(),
                by: vec![],
                file_before: None,
            },
        ],
    }];
    let root = tmp.path().join("tag-backups");
    let backups = tmp.path().join("backups");
    let targets = || Targets {
        engine: None,
        rekordbox: Some(RekordboxTarget {
            db_path: &db,
            backups_root: &backups,
        }),
    };
    let set = apply::apply(
        &fixes,
        "test",
        Mode::Tags,
        &root,
        targets(),
        |_, _| {},
        || false,
    )
    .unwrap();
    assert_eq!(set.applied_count(), 1, "{:?}", set.entries[0].error);
    let outcome = set.rekordbox.as_ref().unwrap();
    assert_eq!(outcome.tracks_updated, 1, "{outcome:?}");
    assert!(outcome.backup_dir.is_some());

    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let ta = track(&after, &copy_str);
    assert_eq!(ta.title, format!("{} (Tidied)", t.title));
    assert_eq!(ta.genre, "OpenCrate Genre 7f3a");
    assert_eq!(ta.year, Some(new_year));
    // Rekordbox now matches the file, so nothing waits for Reload Tag.
    assert!(apply::pending(&root, &after).unwrap().is_empty());

    // Applied without Rekordbox (setting off): it waits for Reload Tag;
    // pushing the pending change writes it and records it for undo.
    let undone = apply::undo(&apply::list(&root).unwrap()[0], targets()).unwrap();
    assert_eq!(undone.rekordbox.as_ref().unwrap().tracks_updated, 1);
    let back = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    assert_eq!(track(&back, &copy_str).year, t.year);
    let set = apply::apply(
        &fixes,
        "files only",
        Mode::Tags,
        &root,
        Targets::default(),
        |_, _| {},
        || false,
    )
    .unwrap();
    assert!(set.rekordbox.is_none());
    let stale = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let pending = apply::pending(&root, &stale).unwrap();
    assert_eq!(pending.len(), 1);
    let target = RekordboxTarget {
        db_path: &db,
        backups_root: &backups,
    };
    let pushed = apply::push_pending_to_rekordbox(&root, &pending, &target).unwrap();
    assert_eq!(pushed.tracks_updated, 1, "{pushed:?}");
    let now = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    assert!(apply::pending(&root, &now).unwrap().is_empty());
    assert_eq!(
        track(&now, &copy_str).title,
        format!("{} (Tidied)", t.title)
    );
    let latest = apply::list(&root)
        .unwrap()
        .into_iter()
        .find(|s| s.label == "files only")
        .unwrap();
    assert_eq!(latest.rekordbox.as_ref().unwrap().tracks_updated, 1);

    let undone = apply::undo(&latest, targets()).unwrap();
    assert_eq!(undone.files_restored, 1);
    assert_eq!(undone.rekordbox.as_ref().unwrap().tracks_updated, 1);
    assert_eq!(std::fs::read(&copy).unwrap(), file_before);
    let restored = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let tr = track(&restored, &copy_str);
    assert_eq!(tr.title, t.title);
    assert_eq!(tr.genre, t.genre);
}

/// The newest copy of the real library (with the most cue data), else the
/// older fixture.
fn cue_fixture() -> Option<PathBuf> {
    let current = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../test-libraries/rekordbox-db-current/master.db");
    if std::env::var_os("KRATE_MASTER_DB").is_none() && current.is_file() {
        return Some(current);
    }
    fixture()
}

#[test]
fn saves_krate_cue_edits_into_a_copy_of_master_db() {
    use krate_core::convert::engine_dj::PerformanceEdit;
    use krate_core::model::{BeatMarker, Cue, Loop, Rgb};
    let Some(original) = cue_fixture() else {
        eprintln!("no master.db fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&original, &db).unwrap();
    let before = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let unique = |t: &&Track| {
        !t.location.is_empty()
            && before
                .tracks
                .iter()
                .filter(|(_, o)| o.location.eq_ignore_ascii_case(&t.location))
                .count()
                == 1
    };
    let tracks: Vec<&Track> = before
        .tracks
        .iter()
        .map(|(_, t)| t)
        .filter(unique)
        .collect();
    // A: has hot cues (some get moved / removed); B: no cues at all.
    let a = (*tracks
        .iter()
        .find(|t| t.cues.iter().filter(|c| c.slot.is_some()).count() >= 1)
        .expect("a track with hot cues"))
    .clone();
    // B also needs analysis files (for the grid); only B's are copied
    // next to the database copy.
    let fixture_share = original.parent().unwrap().join("share");
    let analysis = |t: &Track| -> Option<String> {
        raw(&db)
            .query_row(
                "SELECT AnalysisDataPath FROM djmdContent WHERE FolderPath = ?1",
                [&t.location],
                |r| r.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .filter(|p| fixture_share.join(p.trim_start_matches('/')).is_file())
    };
    let b = (*tracks
        .iter()
        .find(|t| t.cues.is_empty() && t.loops.is_empty() && analysis(t).is_some())
        .unwrap())
    .clone();
    let b_dat_rel = analysis(&b).unwrap();
    let b_dat = tmp
        .path()
        .join("share")
        .join(b_dat_rel.trim_start_matches('/'));
    let b_dir = b_dat.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&b_dir).unwrap();
    for f in std::fs::read_dir(
        fixture_share
            .join(b_dat_rel.trim_start_matches('/'))
            .parent()
            .unwrap(),
    )
    .unwrap()
    {
        let f = f.unwrap().path();
        std::fs::copy(&f, b_dir.join(f.file_name().unwrap())).unwrap();
    }
    let b_dat_before = std::fs::read(&b_dat).unwrap();
    let b_ext = b_dat.with_extension("EXT");
    let b_ext_before = std::fs::read(&b_ext).ok();
    let analysis_updated = |db: &Path| -> i64 {
        raw(db)
            .query_row(
                "SELECT CAST(COALESCE(AnalysisUpdated, '0') AS INTEGER) FROM djmdContent WHERE FolderPath = ?1",
                [&b.location],
                |r| r.get(0),
            )
            .unwrap()
    };
    let b_analysis_before = analysis_updated(&db);
    let untouched = tracks
        .iter()
        .find(|t| t.location != a.location && !t.cues.is_empty())
        .map(|t| (*t).clone());

    let cue = |slot: Option<u8>, ms: f64, name: &str, color: Option<Rgb>| Cue {
        slot,
        position_ms: ms,
        name: name.into(),
        color,
    };
    let green = Rgb {
        r: 40,
        g: 226,
        b: 20,
    };
    let first_hot = a
        .cues
        .iter()
        .find(|c| c.slot.is_some())
        .unwrap()
        .position_ms;
    let edits = vec![
        PerformanceEdit {
            location: a.location.clone(),
            cues: Some(vec![
                cue(Some(0), first_hot + 500.0, "", Some(green)),
                cue(
                    Some(4),
                    2000.0,
                    "krate test",
                    Some(Rgb {
                        r: 255,
                        g: 140,
                        b: 0,
                    }),
                ),
                cue(None, 3000.0, "", None),
                cue(None, 4000.0, "", None),
                cue(None, 4000.0, "", None), // a duplicate is written once
            ]),
            loops: None,
            beatgrid: None,
        },
        PerformanceEdit {
            location: b.location.clone(),
            cues: Some(vec![
                cue(
                    Some(1),
                    1234.0,
                    "",
                    Some(Rgb {
                        r: 230,
                        g: 40,
                        b: 40,
                    }),
                ),
                cue(None, 5000.0, "", None),
            ]),
            // A hot loop on pad C and a memory loop.
            loops: Some(vec![
                Loop {
                    slot: Some(2),
                    start_ms: 6000.0,
                    end_ms: 8000.0,
                    name: "krate loop".into(),
                    color: None,
                },
                Loop {
                    slot: None,
                    start_ms: 10000.0,
                    end_ms: 12000.0,
                    name: String::new(),
                    color: None,
                },
            ]),
            beatgrid: Some(vec![BeatMarker {
                position_ms: 50.0,
                bpm: 124.0,
                beats_per_bar: 4,
                beat_number: 1,
            }]),
        },
        PerformanceEdit {
            location: "/not/in/rekordbox.wav".into(),
            cues: Some(vec![cue(Some(0), 1.0, "", None)]),
            loops: None,
            beatgrid: None,
        },
    ];

    let plan = writer::plan_cue_edits(&db, &edits).unwrap();
    assert_eq!(plan.not_in_library, ["/not/in/rekordbox.wav"]);
    assert!(
        plan.grids_not_saved.is_empty(),
        "{:?}",
        plan.grids_not_saved
    );
    assert_eq!(
        plan.colors_approximated, 1,
        "red isn't exactly one of Rekordbox's colours"
    );
    assert!(!plan.cloud_sync);
    assert_eq!(plan.tracks.len(), 2);
    let pa = plan
        .tracks
        .iter()
        .find(|t| t.location == a.location)
        .unwrap();
    assert_eq!((pa.hot_cues_after, pa.memory_cues_after), (2, 2));
    let pb = plan
        .tracks
        .iter()
        .find(|t| t.location == b.location)
        .unwrap();
    assert_eq!((pb.loops_before, pb.loops_after), (0, 2));
    assert_eq!(pb.beatgrid, krate_core::convert::GridChange::Replaced);

    let backups = tmp.path().join("backups");
    let target = Target::RekordboxDb {
        db_path: db.clone(),
    };
    let proof = backup::create(&target, &backups, "test").unwrap();
    let counter_before = counter(&db);
    let deleted_before: i64 = raw(&db)
        .query_row(
            "SELECT COUNT(*) FROM djmdCue WHERE rb_local_deleted = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let all: Vec<String> = edits.iter().map(|e| e.location.clone()).collect();
    let mut stale = plan.clone();
    stale.colors_approximated = 9;
    assert!(writer::apply_cue_edits(&db, &edits, &all, &stale, &proof, &backups).is_err());

    // Only A is ticked; B waits.
    let done = writer::apply_cue_edits(
        &db,
        &edits,
        std::slice::from_ref(&a.location),
        &plan,
        &proof,
        &backups,
    )
    .unwrap();
    assert_eq!(done.tracks.len(), 1);
    let mid = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    assert_eq!(
        track(&mid, &b.location).cues,
        b.cues,
        "unticked track untouched"
    );
    let again = writer::plan_cue_edits(&db, &edits).unwrap();
    assert_eq!(again.tracks.len(), 1, "A is up to date now");
    writer::apply_cue_edits(&db, &edits, &all, &again, &proof, &backups).unwrap();
    assert!(
        writer::plan_cue_edits(&db, &edits)
            .unwrap()
            .tracks
            .is_empty()
    );

    // Read back the way OpenCrate imports Rekordbox.
    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let ta = track(&after, &a.location);
    let mut hot: Vec<(u8, i64, &str)> = ta
        .cues
        .iter()
        .filter_map(|c| c.slot.map(|s| (s, c.position_ms as i64, c.name.as_str())))
        .collect();
    hot.sort();
    assert_eq!(
        hot,
        [
            (0, (first_hot + 500.0).round() as i64, ""),
            (4, 2000, "krate test")
        ]
    );
    let hot_e = ta.cues.iter().find(|c| c.slot == Some(4)).unwrap();
    assert_eq!(
        hot_e.color,
        Some(Rgb {
            r: 255,
            g: 140,
            b: 0
        })
    );
    let memory: Vec<i64> = ta
        .cues
        .iter()
        .filter(|c| c.slot.is_none())
        .map(|c| c.position_ms as i64)
        .collect();
    assert_eq!(memory, [3000, 4000]);
    // A's loops stay, except a hot loop in slot A or E.
    let kept_loops: Vec<_> = a
        .loops
        .iter()
        .filter(|l| !matches!(l.slot, Some(0) | Some(4)))
        .cloned()
        .collect();
    assert_eq!(ta.loops, kept_loops);

    let tb = track(&after, &b.location);
    assert_eq!(tb.cues.len(), 2);
    let hot_b = tb.cues.iter().find(|c| c.slot == Some(1)).unwrap();
    assert_eq!(hot_b.position_ms, 1234.0);
    assert_eq!(
        hot_b.color,
        Some(Rgb {
            r: 255,
            g: 0,
            b: 69
        }),
        "red (230, 40, 40) saved as the nearest Rekordbox colour, 45"
    );

    let mut loops_b = tb.loops.clone();
    loops_b.sort_by(|x, y| x.start_ms.total_cmp(&y.start_ms));
    assert_eq!(
        loops_b,
        [
            Loop {
                slot: Some(2),
                start_ms: 6000.0,
                end_ms: 8000.0,
                name: "krate loop".into(),
                // Rekordbox's default hot loop colour (orange).
                color: Some(Rgb {
                    r: 255,
                    g: 140,
                    b: 0
                }),
            },
            Loop {
                slot: None,
                start_ms: 10000.0,
                end_ms: 12000.0,
                name: String::new(),
                color: None,
            },
        ]
    );

    if let Some(u) = untouched {
        assert_eq!(track(&after, &u.location).cues, u.cues);
    }
    assert_eq!(after.tracks.len(), before.tracks.len());

    // Bookkeeping: counter moved on, removed cues are marked deleted, the
    // tracks' CueUpdated went up, and the database is intact.
    assert!(counter(&db) > counter_before);
    let conn = raw(&db);
    let deleted_after: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM djmdCue WHERE rb_local_deleted = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let removed_hot = a
        .cues
        .iter()
        .filter(|c| c.slot.is_some())
        .count()
        .saturating_sub(1);
    assert!(deleted_after >= deleted_before + removed_hot as i64);
    let cue_updated: String = conn
        .query_row(
            "SELECT CueUpdated FROM djmdContent WHERE FolderPath = ?1",
            [&b.location],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cue_updated, "1");
    let max_usn: i64 = conn
        .query_row("SELECT MAX(rb_local_usn) FROM djmdCue", [], |r| r.get(0))
        .unwrap();
    assert!(max_usn <= counter(&db));
    let check: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");

    // B's grid: in its analysis file, read back the way OpenCrate imports
    // Rekordbox; the extended grid emptied; checksums and counts updated.
    let grid = &track(&after, &b.location).beatgrid;
    assert!((grid[0].bpm - 124.0).abs() < 0.001, "{grid:?}");
    assert!(
        grid.iter().all(|m| (m.bpm - 124.0).abs() < 0.001),
        "steady grid"
    );
    let first = krate_core::convert::rekordbox_anlz::read_grid(&std::fs::read(&b_dat).unwrap())
        .unwrap()
        .unwrap()
        .1[0];
    assert_eq!((first.time, first.tempo, first.beat_number), (50, 12400, 1));
    let dat_now = std::fs::read(&b_dat).unwrap();
    let md5: String = {
        use md5::{Digest, Md5};
        Md5::digest(&dat_now)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let (hash, size): (String, i64) = conn
        .query_row(
            "SELECT Hash, Size FROM contentFile WHERE Path = ?1",
            [&b_dat_rel],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((hash, size), (md5, dat_now.len() as i64));
    let files_changed = 1 + i64::from(
        b_ext_before
            .as_ref()
            .is_some_and(|e| std::fs::read(&b_ext).unwrap() != *e),
    );
    assert_eq!(analysis_updated(&db), b_analysis_before + files_changed);
    if let Some(ext0) = &b_ext_before {
        let ext1 = std::fs::read(&b_ext).unwrap();
        assert!(ext1.len() <= ext0.len());
    }
    drop(conn);

    // Restoring the backup puts the analysis files back too.
    let info = backup::list(&backups)
        .unwrap()
        .into_iter()
        .find(|i| i.dir == proof.dir())
        .unwrap();
    backup::restore(&info, &backups).unwrap();
    assert_eq!(std::fs::read(&b_dat).unwrap(), b_dat_before);
    if let Some(ext0) = &b_ext_before {
        assert_eq!(&std::fs::read(&b_ext).unwrap(), ext0);
    }
}

/// Star ratings into a copy of master.db: the value, the change counter
/// and `rb_local_usn`, as a track info edit is written.
#[test]
fn saves_ratings_into_a_copy_of_master_db() {
    let Some(src) = fixture() else {
        eprintln!("no fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&src, &db).unwrap();
    let backups = tmp.path().join("backups");
    let lib = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let t = &lib
        .tracks
        .iter()
        .find(|(_, t)| !t.location.is_empty())
        .unwrap()
        .1;
    let stars = if t.rating == Some(4) { 2 } else { 4 };
    let before = counter(&db);
    let proof = backup::create(
        &Target::RekordboxDb {
            db_path: db.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    let n = writer::update_ratings(&db, &[(t.location.clone(), stars)], &proof, &backups).unwrap();
    assert_eq!(n, 1);
    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    assert_eq!(track(&after, &t.location).rating, Some(stars));
    assert_eq!(counter(&db), before + 1);
    // Saving the same rating again changes nothing.
    let n = writer::update_ratings(&db, &[(t.location.clone(), stars)], &proof, &backups).unwrap();
    assert_eq!(n, 0);
    assert_eq!(counter(&db), before + 1);
}

/// The playlist writer, replaying the developer's edits in Rekordbox 7
/// (`test-libraries/rekordbox-playlist-edit`, made before the rename, so
/// its playlists say "Krate": create "Krate test A", add
/// tracks, reorder, remove one, folder with "Krate test B", rename to
/// "Krate test A2", create + delete "Krate test C") on the "before" copy:
/// the result matches Rekordbox's own "after" copy.
#[test]
fn playlist_writer_matches_rekordbox() {
    use krate_core::convert::rekordbox_playlists::{
        PlaylistEdit as E, PlaylistRef as R, apply_playlist_edits,
    };
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../test-libraries/rekordbox-playlist-edit");
    if !dir.join("before/master.db").is_file() {
        eprintln!("no fixture, skipping");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(dir.join("before/master.db"), &db).unwrap();
    // The "before" playlist file: Rekordbox's "after" one without the test
    // playlists (it wasn't saved before the edits).
    let after_xml = std::fs::read_to_string(dir.join("after/masterPlaylists6.xml")).unwrap();
    let new_nodes = ["DB7C636C", "958DF64E", "87CC942F", "97FE7DAA"];
    let before_xml: String = after_xml
        .lines()
        .filter(|l| !new_nodes.iter().any(|n| l.contains(&format!("Id=\"{n}\""))))
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(tmp.path().join("masterPlaylists6.xml"), &before_xml).unwrap();
    let backups = tmp.path().join("backups");

    let lib = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let loc = |content: &str| {
        lib.tracks
            .iter()
            .find(|(id, _)| id == content)
            .unwrap()
            .1
            .location
            .clone()
    };
    let before_count = counter(&db);
    let edits = vec![
        E::Create {
            key: "a".into(),
            parent: None,
            name: "Krate test A".into(),
            folder: false,
            position: None,
            after: None,
        },
        E::Create {
            key: "f".into(),
            parent: None,
            name: "Krate folder".into(),
            folder: true,
            position: Some(2),
            after: None,
        },
        E::Create {
            key: "b".into(),
            parent: Some(R::New("f".into())),
            name: "Krate test B".into(),
            folder: false,
            position: None,
            after: None,
        },
        E::SetTracks {
            playlist: R::New("b".into()),
            locations: vec![loc("166851673")],
        },
        E::SetTracks {
            playlist: R::New("a".into()),
            locations: vec![loc("259184467"), loc("71576033")],
        },
        E::Rename {
            playlist: R::New("a".into()),
            name: "Krate test A2".into(),
        },
        E::Create {
            key: "c".into(),
            parent: None,
            name: "Krate test C".into(),
            folder: false,
            position: None,
            after: None,
        },
        E::Delete {
            playlist: R::New("c".into()),
        },
    ];
    let proof = backup::create(
        &Target::RekordboxDb {
            db_path: db.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    let done = apply_playlist_edits(&db, &edits, &proof, &backups).unwrap();
    assert!(done.not_in_collection.is_empty());

    // Same tree and entries as Rekordbox's own edit.
    let tree = |db: &Path| -> Vec<(String, String, i64, i64)> {
        let c = raw(db);
        let mut s = c
            .prepare(
                "SELECT p.Name, COALESCE(q.Name, 'root'), p.Seq, p.Attribute FROM djmdPlaylist p
                 LEFT JOIN djmdPlaylist q ON q.ID = p.ParentID ORDER BY 2, p.Seq",
            )
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    let rekordbox_after = tmp.path().join("rb-after.db");
    std::fs::copy(dir.join("after/master.db"), &rekordbox_after).unwrap();
    assert_eq!(tree(&db), tree(&rekordbox_after));
    let entries = |db: &Path, name: &str| -> Vec<(String, i64)> {
        let c = raw(db);
        let mut s = c
            .prepare(
                "SELECT e.ContentID, e.TrackNo FROM djmdSongPlaylist e JOIN djmdPlaylist p ON p.ID = e.PlaylistID
                 WHERE p.Name = ?1 ORDER BY e.TrackNo",
            )
            .unwrap();
        s.query_map([name], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    for name in ["Krate test A2", "Krate test B"] {
        assert_eq!(
            entries(&db, name),
            entries(&rekordbox_after, name),
            "{name}"
        );
    }
    assert!(counter(&db) > before_count);
    // Rows look like Rekordbox's: numeric 32-bit IDs, UUIDs.
    let c = raw(&db);
    let (id, uuid): (String, String) = c
        .query_row(
            "SELECT ID, UUID FROM djmdPlaylist WHERE Name = 'Krate test A2'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(id.parse::<u32>().is_ok());
    assert_eq!(uuid.len(), 36);

    // The playlist file: the new playlists, the folder as B's parent, and
    // the deleted one still listed.
    let xml = std::fs::read_to_string(tmp.path().join("masterPlaylists6.xml")).unwrap();
    let hex = |name: &str| -> String {
        let id: String = c
            .query_row("SELECT ID FROM djmdPlaylist WHERE Name = ?1", [name], |r| {
                r.get(0)
            })
            .unwrap();
        format!("{:X}", id.parse::<u64>().unwrap())
    };
    let (a, f, b) = (
        hex("Krate test A2"),
        hex("Krate folder"),
        hex("Krate test B"),
    );
    assert!(xml.contains(&format!("<NODE Id=\"{a}\" ParentId=\"0\" Attribute=\"0\" ")));
    assert!(xml.contains(&format!("<NODE Id=\"{f}\" ParentId=\"0\" Attribute=\"1\" ")));
    assert!(xml.contains(&format!(
        "<NODE Id=\"{b}\" ParentId=\"{f}\" Attribute=\"0\" "
    )));
    assert_eq!(
        xml.matches("<NODE").count(),
        before_xml.matches("<NODE").count() + 4,
        "C stays listed"
    );
}

/// Playlist edits made in OpenCrate (by path), into a copy of master.db.
#[test]
fn playlist_path_edits_into_master_db_copy() {
    use krate_core::convert::PathEdit as P;
    use krate_core::convert::rekordbox_playlists::{apply_path_edits, ids_by_path};
    use krate_core::model::PlaylistNode;
    let Some(src) = fixture() else {
        eprintln!("no fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&src, &db).unwrap();
    let backups = tmp.path().join("backups");
    let lib = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let mut seen = std::collections::HashSet::new();
    let locs: Vec<String> = lib
        .tracks
        .iter()
        .map(|(_, t)| t.location.clone())
        .filter(|l| !l.is_empty() && seen.insert(l.to_lowercase()))
        .take(2)
        .collect();
    let edit = |edits: Vec<P>| {
        let proof = backup::create(
            &Target::RekordboxDb {
                db_path: db.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        apply_path_edits(&db, &edits, &proof, &backups).unwrap();
        rekordbox_db::parse(&Location::from_db_path(&db)).unwrap()
    };
    let tracks_of =
        |l: &krate_core::model::ParsedLibrary, folder: &str, name: &str| -> Vec<String> {
            l.playlists
                .iter()
                .find_map(|n| match n {
                    PlaylistNode::Folder { name: f, children } if f == folder => {
                        children.iter().find_map(|c| match c {
                            PlaylistNode::Playlist { name: p, tracks } if p == name => Some(
                                tracks
                                    .iter()
                                    .map(|&i| l.tracks[i].1.location.clone())
                                    .collect(),
                            ),
                            _ => None,
                        })
                    }
                    _ => None,
                })
                .unwrap()
        };
    let after = edit(vec![
        P::Create {
            path: "OpenCrate".into(),
            folder: true,
            after: None,
        },
        P::Create {
            path: "OpenCrate / Set".into(),
            folder: false,
            after: None,
        },
        P::AddTracks {
            path: "OpenCrate / Set".into(),
            locations: locs.clone(),
        },
    ]);
    assert_eq!(tracks_of(&after, "OpenCrate", "Set"), locs);
    let after = edit(vec![
        P::RemoveTracks {
            path: "OpenCrate / Set".into(),
            locations: vec![locs[0].clone()],
        },
        P::Rename {
            path: "OpenCrate / Set".into(),
            name: "Peak".into(),
        },
    ]);
    assert_eq!(tracks_of(&after, "OpenCrate", "Peak"), [locs[1].clone()]);
    // Right below a sibling, not first.
    let after = edit(vec![
        P::Create {
            path: "OpenCrate / First".into(),
            folder: false,
            after: None,
        },
        P::Create {
            path: "OpenCrate / Below Peak".into(),
            folder: false,
            after: Some("OpenCrate / Peak".into()),
        },
    ]);
    let order: Vec<String> = after
        .playlists
        .iter()
        .find_map(|n| match n {
            PlaylistNode::Folder { name, children } if name == "OpenCrate" => Some(
                children
                    .iter()
                    .map(|c| match c {
                        PlaylistNode::Playlist { name, .. } | PlaylistNode::Folder { name, .. } => {
                            name.clone()
                        }
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap();
    assert_eq!(order, ["First", "Peak", "Below Peak"]);
    // Drag to reorganise: move a playlist and reorder tracks.
    let after = edit(vec![
        P::Move {
            path: "OpenCrate / First".into(),
            parent: "OpenCrate".into(),
            after: Some("OpenCrate / Below Peak".into()),
        },
        P::AddTracks {
            path: "OpenCrate / Peak".into(),
            locations: vec![locs[0].clone()],
        },
        P::MoveTracks {
            path: "OpenCrate / Peak".into(),
            locations: vec![locs[0].clone()],
            before: Some(locs[1].clone()),
        },
    ]);
    assert_eq!(tracks_of(&after, "OpenCrate", "Peak"), locs);
    let names: Vec<String> = after
        .playlists
        .iter()
        .find_map(|n| match n {
            PlaylistNode::Folder { name, children } if name == "OpenCrate" => Some(
                children
                    .iter()
                    .map(|c| match c {
                        PlaylistNode::Playlist { name, .. } | PlaylistNode::Folder { name, .. } => {
                            name.clone()
                        }
                    })
                    .collect::<Vec<String>>(),
            ),
            _ => None,
        })
        .unwrap();
    assert_eq!(names, ["Peak", "Below Peak", "First"]);
    edit(vec![P::Delete {
        path: "OpenCrate".into(),
    }]);
    assert!(
        !ids_by_path(&db)
            .unwrap()
            .keys()
            .any(|p| p.starts_with("OpenCrate"))
    );
}

/// OpenCrate's playlist edits fitted to what Rekordbox really has: a playlist
/// OpenCrate made earlier (Rekordbox never heard of it) is created, then filled.
#[test]
fn fitted_playlist_edits_create_what_rekordbox_lacks() {
    use krate_core::convert::rekordbox_playlists::apply_path_edits;
    use krate_core::convert::{PathEdit as P, playlist_push};
    use krate_core::model::PlaylistNode;
    use std::collections::HashSet;
    let Some(src) = fixture() else {
        eprintln!("no fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&src, &db).unwrap();
    let backups = tmp.path().join("backups");
    let lib = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let track = lib
        .tracks
        .iter()
        .map(|(_, t)| t.location.clone())
        .find(|l| !l.is_empty())
        .unwrap();
    fn collect(nodes: &[PlaylistNode], prefix: &str, out: &mut HashSet<String>) {
        for n in nodes {
            let (name, kids) = match n {
                PlaylistNode::Folder { name, children } => (name, Some(children)),
                PlaylistNode::Playlist { name, .. } => (name, None),
            };
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix} / {name}")
            };
            out.insert(path.clone());
            if let Some(k) = kids {
                collect(k, &path, out);
            }
        }
    }
    let mut existing = HashSet::new();
    collect(&lib.playlists, "", &mut existing);
    assert!(!existing.contains("Made in OpenCrate / Warm up"));
    let fitted = playlist_push::fit(
        &[P::AddTracks {
            path: "Made in OpenCrate / Warm up".into(),
            locations: vec![track.clone()],
        }],
        &existing,
    );
    assert_eq!(fitted.edits.len(), 3, "folder, playlist, tracks");
    let proof = backup::create(
        &Target::RekordboxDb {
            db_path: db.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    apply_path_edits(&db, &fitted.edits, &proof, &backups).unwrap();
    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let got = after.playlists.iter().find_map(|n| match n {
        PlaylistNode::Folder { name, children } if name == "Made in OpenCrate" => {
            children.iter().find_map(|c| match c {
                PlaylistNode::Playlist { name, tracks } if name == "Warm up" => Some(
                    tracks
                        .iter()
                        .map(|&i| after.tracks[i].1.location.clone())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
        }
        _ => None,
    });
    assert_eq!(got, Some(vec![track]));
}

/// OpenCrate's own library synced into Rekordbox: songs Rekordbox lacks are
/// added (not analysed), playlists merged, and a second run has nothing to do.
#[test]
fn syncs_opencrate_songs_and_playlists_into_rekordbox() {
    use krate_core::convert::rekordbox_add;
    use krate_core::model::{ParsedLibrary, PlaylistNode, Track};
    let Some(src) = fixture() else {
        eprintln!("no fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&src, &db).unwrap();
    let backups = tmp.path().join("backups");
    let before = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let known = before
        .tracks
        .iter()
        .find(|(_, t)| !t.location.is_empty())
        .unwrap()
        .1
        .clone();
    let file = tmp.path().join("Brand New Song.mp3");
    std::fs::write(&file, b"not really audio").unwrap();
    let new_track = Track {
        title: "Brand New".into(),
        artist: "OC Test Artist".into(),
        album: "OC Test Album".into(),
        genre: "OC Test Genre".into(),
        location: file.to_string_lossy().into_owned(),
        bpm: Some(128.0),
        rating: Some(4),
        duration_ms: Some(180_000.0),
        year: Some(2024),
        ..Default::default()
    };
    let gone = Track {
        location: tmp.path().join("gone.mp3").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let own = ParsedLibrary {
        tracks: vec![
            ("1".into(), new_track.clone()),
            ("2".into(), known.clone()),
            ("3".into(), gone),
        ],
        playlists: vec![PlaylistNode::Folder {
            name: "From OpenCrate".into(),
            children: vec![PlaylistNode::Playlist {
                name: "Mixed".into(),
                tracks: vec![0, 1, 2],
            }],
        }],
    };
    let plan = rekordbox_add::plan(&db, &own, false).unwrap();
    assert_eq!(plan.tracks_added, vec![new_track.location.clone()]);
    assert_eq!(plan.skipped.len(), 1);
    assert_eq!(
        plan.playlists_created,
        vec!["From OpenCrate", "From OpenCrate / Mixed"]
    );
    assert_eq!(plan.playlists_changed.len(), 1);
    assert_eq!(plan.playlists_changed[0].added, 2);

    let proof = backup::create(
        &Target::RekordboxDb {
            db_path: db.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    rekordbox_add::apply(&db, &own, false, &plan, &proof, &backups).unwrap();

    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    assert_eq!(after.tracks.len(), before.tracks.len() + 1);
    let added = after
        .tracks
        .iter()
        .map(|(_, t)| t)
        .find(|t| t.location == new_track.location)
        .expect("song added");
    assert_eq!(added.title, "Brand New");
    assert_eq!(added.artist, "OC Test Artist");
    assert_eq!(added.album, "OC Test Album");
    assert_eq!(added.genre, "OC Test Genre");
    assert_eq!(added.rating, Some(4));
    assert_eq!(added.bpm.map(|b| b.round()), Some(128.0));
    let mixed = after
        .playlists
        .iter()
        .find_map(|n| match n {
            PlaylistNode::Folder { name, children } if name == "From OpenCrate" => {
                children.iter().find_map(|c| match c {
                    PlaylistNode::Playlist { name, tracks } if name == "Mixed" => {
                        Some(tracks.clone())
                    }
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("playlist made");
    assert_eq!(mixed.len(), 2);
    // Settled: nothing more to do, and the old songs are untouched.
    let again = rekordbox_add::plan(&db, &own, false).unwrap();
    assert!(
        again.tracks_added.is_empty()
            && again.playlists_created.is_empty()
            && again.playlists_changed.is_empty(),
        "{again:?}"
    );
}

/// Rewrite (mirror): what OpenCrate lacks leaves Rekordbox's playlists, songs stay.
#[test]
fn mirroring_removes_playlists_and_entries_opencrate_lacks() {
    use krate_core::convert::rekordbox_add;
    use krate_core::model::{ParsedLibrary, PlaylistNode};
    let Some(src) = fixture() else {
        eprintln!("no fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&src, &db).unwrap();
    let backups = tmp.path().join("backups");
    let before = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    // OpenCrate's copy: all songs, one playlist with a single song.
    let mut own = ParsedLibrary {
        tracks: before.tracks.clone(),
        playlists: vec![],
    };
    own.playlists.push(PlaylistNode::Playlist {
        name: "Only this".into(),
        tracks: vec![0],
    });
    let plan = rekordbox_add::plan(&db, &own, true).unwrap();
    assert!(plan.tracks_added.is_empty());
    assert!(
        !plan.playlists_removed.is_empty(),
        "Rekordbox's other playlists go"
    );
    let proof = backup::create(
        &Target::RekordboxDb {
            db_path: db.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    rekordbox_add::apply(&db, &own, true, &plan, &proof, &backups).unwrap();
    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    assert_eq!(after.tracks.len(), before.tracks.len(), "songs stay");
    assert_eq!(after.playlists.len(), 1);
    match &after.playlists[0] {
        PlaylistNode::Playlist { name, tracks } => {
            assert_eq!(name, "Only this");
            assert_eq!(tracks.len(), 1);
        }
        other => panic!("{other:?}"),
    }
    let again = rekordbox_add::plan(&db, &own, true).unwrap();
    assert!(again.is_empty(), "{again:?}");
}

/// The light playlist snapshot agrees with the full reader's.
#[test]
fn light_playlist_snapshot_matches_the_full_reader() {
    use krate_core::convert::rekordbox_playlists::snapshot;
    let Some(src) = fixture() else {
        eprintln!("no fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&src, &db).unwrap();
    let full = krate_core::sync::playlists::snapshot(
        &rekordbox_db::parse(&Location::from_db_path(&db)).unwrap(),
    );
    let light = snapshot(&db).unwrap();
    assert_eq!(
        light.keys().collect::<Vec<_>>(),
        full.keys().collect::<Vec<_>>()
    );
    for (path, entry) in &full {
        assert_eq!(light[path].folder, entry.folder, "{path}");
        assert_eq!(light[path].tracks.len(), entry.tracks.len(), "{path}");
    }
}

/// A playlist deleted in Rekordbox shows up as a deletion for OpenCrate.
#[test]
fn a_playlist_deleted_in_rekordbox_becomes_an_edit_for_opencrate() {
    use krate_core::convert::PathEdit;
    use krate_core::convert::rekordbox_playlists::{apply_path_edits, snapshot};
    let Some(src) = fixture() else {
        eprintln!("no fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&src, &db).unwrap();
    let backups = tmp.path().join("backups");
    let before = snapshot(&db).unwrap();
    let victim = before
        .iter()
        .find(|(_, e)| !e.folder && !e.tracks.is_empty())
        .map(|(p, _)| p.clone())
        .unwrap();
    let proof = backup::create(
        &Target::RekordboxDb {
            db_path: db.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    apply_path_edits(
        &db,
        &[PathEdit::Delete {
            path: victim.clone(),
        }],
        &proof,
        &backups,
    )
    .unwrap();
    let after = snapshot(&db).unwrap();
    assert!(!after.contains_key(&victim));
    let edits = krate_core::sync::pull::plan(&before, &after, true);
    assert_eq!(edits, vec![PathEdit::Delete { path: victim }]);
    assert!(krate_core::sync::pull::plan(&before, &after, false).is_empty());
}

/// Two-way sync: loops that came back from Engine are written into a copy of
/// master.db (`sync::reverse::apply`), read back, and the database is sound.
#[test]
fn loops_from_engine_come_back_into_a_copy_of_master_db() {
    use krate_core::convert::engine_dj::PerformanceEdit;
    use krate_core::model::Loop;
    use krate_core::sync::reverse::{self, ReverseWrites};
    let Some(original) = cue_fixture() else {
        eprintln!("no master.db fixture, skipping");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("master.db");
    std::fs::copy(&original, &db).unwrap();
    let before = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let t = before
        .tracks
        .iter()
        .map(|(_, t)| t)
        .find(|t| {
            t.loops.is_empty()
                && !t.location.is_empty()
                && before
                    .tracks
                    .iter()
                    .filter(|(_, o)| o.location.eq_ignore_ascii_case(&t.location))
                    .count()
                    == 1
        })
        .expect("a track without loops")
        .clone();
    let lp = |slot, start, end| Loop {
        slot,
        start_ms: start,
        end_ms: end,
        name: String::new(),
        color: None,
    };
    let writes = ReverseWrites {
        edits: vec![PerformanceEdit {
            location: t.location.clone(),
            cues: None,
            loops: Some(vec![
                lp(Some(5), 30_000.0, 32_000.0),
                lp(None, 40_000.0, 41_000.0),
            ]),
            beatgrid: None,
        }],
        ..ReverseWrites::default()
    };
    let backups = tmp.path().join("backups");
    let proof = backup::create(
        &Target::RekordboxDb {
            db_path: db.clone(),
        },
        &backups,
        "test",
    )
    .unwrap();
    reverse::apply(&db, &writes, &proof, &backups).unwrap();

    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    let got = track(&after, &t.location);
    assert_eq!(got.loops.len(), 2, "{:?}", got.loops);
    assert!(
        got.loops
            .iter()
            .any(|l| l.slot == Some(5) && (l.start_ms - 30_000.0).abs() < 2.0)
    );
    assert!(
        got.loops
            .iter()
            .any(|l| l.slot.is_none() && (l.end_ms - 41_000.0).abs() < 2.0)
    );
    // Its cues are untouched.
    assert_eq!(got.cues, t.cues);
    let ok: String = raw(&db)
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
}
