//! Writing Tidy changes into a COPY of a real Rekordbox `master.db`
//! (`test-libraries/rekordbox-db/master.db`, or the file named by
//! `KRATE_MASTER_DB`). Skipped when absent. Checks the result reads back
//! through rbox (the same way Krate imports Rekordbox), that Rekordbox's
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
                (Field::Title, format!("{} (Krate)", a.title)),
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
                (Field::Artist, "Krate Test Artist 7f3a".into()),
                (Field::Album, "Krate Test Album 7f3a".into()),
                (Field::Label, "Krate Test Label 7f3a".into()),
                (Field::Remixer, "Krate Test Remixer 7f3a".into()),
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
            "SELECT COUNT(*) FROM djmdArtist WHERE Name LIKE 'Krate Test % 7f3a' AND UUID IS NOT NULL AND rb_local_usn > ?1",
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

    // Reads back through rbox, as Krate's importer (and Rekordbox) see it.
    let after = rekordbox_db::parse(&Location::from_db_path(&db)).unwrap();
    assert_eq!(after.tracks.len(), before.tracks.len());
    let ta = track(&after, &a.location);
    assert_eq!(ta.title, format!("{} (Krate)", a.title));
    assert_eq!(ta.comment, "");
    assert_eq!(ta.artist, a.artist);
    let tb = track(&after, &b.location);
    assert_eq!(tb.artist, a.artist);
    assert_eq!(tb.genre, "");
    assert_eq!(tb.title, b.title);
    let tc = track(&after, &c.location);
    assert_eq!(tc.artist, "Krate Test Artist 7f3a");
    assert_eq!(tc.album, "Krate Test Album 7f3a");
    assert_eq!(tc.label, "Krate Test Label 7f3a");
    assert_eq!(tc.remixer, "Krate Test Remixer 7f3a");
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

    let fixes = vec![TrackFix {
        location: copy_str.clone(),
        display: t.title.clone(),
        changes: vec![
            FieldChange {
                field: Field::Title,
                before: t.title.clone(),
                after: format!("{} (Tidied)", t.title),
                by: vec![],
            },
            FieldChange {
                field: Field::Genre,
                before: t.genre.clone(),
                after: "Krate Genre 7f3a".into(),
                by: vec![],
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
    assert_eq!(ta.genre, "Krate Genre 7f3a");
    // Rekordbox now matches the file, so nothing waits for Reload Tag.
    assert!(apply::pending(&root, &after).unwrap().is_empty());

    // Applied without Rekordbox (setting off): it waits for Reload Tag;
    // pushing the pending change writes it and records it for undo.
    let undone = apply::undo(&apply::list(&root).unwrap()[0], targets()).unwrap();
    assert_eq!(undone.rekordbox.as_ref().unwrap().tracks_updated, 1);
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
