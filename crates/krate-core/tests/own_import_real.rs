//! Importing a real Rekordbox / Engine DJ library into a copy of a real
//! OpenCrate library (`KRATE_DB`, never the live one); the DJ libraries are
//! only read: `KRATE_DB=<copy> cargo test -p krate-core --test own_import_real
//! -- --ignored --nocapture`.

use std::path::PathBuf;

use krate_core::library::versions::VersionOrigin;
use krate_core::library::{Library, OwnImportOptions};
use krate_core::model::SourceKind;
use krate_core::parsers::{self, SourceSpec};

#[test]
#[ignore]
fn local_libraries_import_into_a_copy_of_the_own_library() {
    let Some(db) = std::env::var_os("KRATE_DB").map(PathBuf::from) else {
        return;
    };
    let mut lib = Library::open(&db).unwrap();
    let own_before = lib.own_parsed().unwrap().tracks.len();
    let mut matched: Vec<i64> = Vec::new();
    for (kind, spec) in [
        (
            SourceKind::RekordboxDb,
            SourceSpec::RekordboxDb { path: None },
        ),
        (SourceKind::EngineDj, SourceSpec::EngineDj { path: None }),
    ] {
        let parsed = match parsers::load(&spec) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{kind:?}: not read ({e})");
                continue;
            }
        };
        let options = OwnImportOptions {
            playlists: Vec::new(),
            info: true,
            sampler: false,
        };
        let preview = lib.own_import_preview(&parsed, &options).unwrap();
        eprintln!(
            "{kind:?}: {} songs, {} already, {} new, {} without file; {} playlists to add",
            preview.songs,
            preview.already,
            preview.new,
            preview.missing_files.len(),
            preview.plan.playlists.len()
        );
        let origin = VersionOrigin {
            kind,
            key: format!("test:{kind:?}"),
            label: format!("{kind:?} (test)"),
        };
        let out = lib.import_into_own(&parsed, &origin, &options).unwrap();
        eprintln!(
            "  imported: added {}, playlists {}, versions {}, filled {}",
            out.added, out.playlists_created, out.versions, out.filled
        );
        matched.extend(out.matched.iter().copied());
    }
    matched.sort();
    matched.dedup();
    let chosen = lib.apply_version_defaults(&matched, false).unwrap();
    eprintln!(
        "{} songs matched, {chosen} choices made from the defaults",
        matched.len()
    );
    let own_after = lib.own_parsed().unwrap().tracks.len();
    eprintln!("own library {own_before} -> {own_after} songs");
    let check: String = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
}
