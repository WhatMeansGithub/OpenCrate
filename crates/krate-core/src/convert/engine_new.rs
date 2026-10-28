//! Creating a brand-new Engine DJ library (on a stick that has none), for
//! computers where Engine DJ isn't installed to make one.
//!
//! The databases are empty ones with the schema Engine DJ itself writes
//! (version 3.0.2, copied from the `Database2` of a stick Engine DJ
//! exported: `engine_schema/*.sql`, tables, indexes, triggers and views
//! only, no data) and an `Information` row with a fresh id. `m.db` is the
//! library the players read; Engine DJ also keeps `hm.db` (history), `sm.db`
//! and `stm.db` (streaming) beside it, so they are made too.
//!
//! Nothing existing is touched: the library is built in a temporary folder
//! next to the final one and renamed into place, and an `Engine Library`
//! that is already there is never replaced.

use std::path::Path;

use rusqlite::Connection;

use crate::{Error, Result};

/// Engine's `PRAGMA user_version` for these databases.
const USER_VERSION: i64 = 4_194_305;

const DATABASES: [(&str, &str); 4] = [
    ("m.db", include_str!("engine_schema/m.sql")),
    ("hm.db", include_str!("engine_schema/hm.sql")),
    ("sm.db", include_str!("engine_schema/sm.sql")),
    ("stm.db", include_str!("engine_schema/stm.sql")),
];

/// Make one empty database at `path`.
fn create_database(path: &Path, schema: &str) -> Result<()> {
    let conn = Connection::open(path)?;
    conn.execute_batch(schema)?;
    conn.execute(
        "INSERT INTO Information (uuid, schemaVersionMajor, schemaVersionMinor, schemaVersionPatch,
                                  currentPlayedIndiciator)
         VALUES (?1, 3, 0, 2, ?2)",
        rusqlite::params![
            uuid::Uuid::new_v4().to_string(),
            // Engine fills this with a random number.
            i64::from_le_bytes(
                uuid::Uuid::new_v4().as_bytes()[..8]
                    .try_into()
                    .unwrap_or([0; 8])
            )
        ],
    )?;
    conn.pragma_update(None, "user_version", USER_VERSION)?;
    let ok: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return Err(Error::Unsupported(format!(
            "the new Engine DJ database {} failed its integrity check: {ok}",
            path.display()
        )));
    }
    Ok(())
}

/// Create an empty Engine DJ library at `library_dir` (the stick's
/// `Engine Library` folder). Refuses when the folder already exists.
pub fn create_library(library_dir: &Path) -> Result<()> {
    if library_dir.exists() {
        return Err(Error::Unsupported(format!(
            "{} already exists; not replacing it",
            library_dir.display()
        )));
    }
    let parent = library_dir
        .parent()
        .ok_or_else(|| Error::NotFound(library_dir.to_path_buf()))?;
    let work = tempfile::Builder::new()
        .prefix("Engine Library.krate-")
        .tempdir_in(parent)?;
    let db_dir = work.path().join("Database2");
    std::fs::create_dir_all(&db_dir)?;
    for (name, schema) in DATABASES {
        let path = db_dir.join(name);
        create_database(&path, schema)?;
        std::fs::File::open(&path)?.sync_all()?;
    }
    // Keep the folder (it's the new library now) and move it into place.
    let built = work.keep();
    if let Err(e) = std::fs::rename(&built, library_dir) {
        let _ = std::fs::remove_dir_all(&built);
        return Err(e.into());
    }
    log::info!(
        "created a new Engine DJ library at {}",
        library_dir.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_library_has_the_schema_and_is_refused_twice() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("Engine Library");
        create_library(&lib).unwrap();
        for (name, _) in DATABASES {
            assert!(lib.join("Database2").join(name).is_file(), "{name}");
        }
        let conn = Connection::open(lib.join("Database2/m.db")).unwrap();
        let (major, minor): (i64, i64) = conn
            .query_row(
                "SELECT schemaVersionMajor, schemaVersionMinor FROM Information",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((major, minor), (3, 0));
        let tracks: i64 = conn
            .query_row("SELECT count(*) FROM Track", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tracks, 0);
        // No temporary folder is left beside it.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(create_library(&lib).is_err());
        // The Engine reader and writer accept it.
        assert!(
            crate::parsers::engine_dj::parse(&lib)
                .unwrap()
                .tracks
                .is_empty()
        );
    }

    #[test]
    fn songs_and_playlists_can_be_synced_into_a_new_library() {
        use crate::backup::{self, Target};
        use crate::convert::{SyncOptions, engine_dj};
        use crate::model::{ParsedLibrary, PlaylistNode, Track};
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().join("Music");
        std::fs::create_dir_all(&music).unwrap();
        let file = music.join("One.flac");
        std::fs::write(&file, vec![0u8; 2000]).unwrap();
        let source = ParsedLibrary {
            tracks: vec![(
                "1".into(),
                Track {
                    title: "One".into(),
                    artist: "Artist".into(),
                    location: file.to_string_lossy().into_owned(),
                    file_size_bytes: Some(2000),
                    duration_ms: Some(200_000.0),
                    ..Track::default()
                },
            )],
            playlists: vec![PlaylistNode::Playlist {
                name: "Mix".into(),
                tracks: vec![0],
            }],
        };
        let lib = dir.path().join("stick/Engine Library");
        std::fs::create_dir_all(dir.path().join("stick")).unwrap();
        create_library(&lib).unwrap();
        let options = SyncOptions::default();
        let summary = engine_dj::plan(&source, &lib, &options).unwrap();
        assert_eq!(summary.tracks_added.len(), 1);
        let backups = dir.path().join("backups");
        let proof = backup::create(
            &Target::EngineDj {
                library_dir: lib.clone(),
            },
            &backups,
            "test",
        )
        .unwrap();
        let done = engine_dj::apply(&source, &lib, &options, &summary, &proof, &backups).unwrap();
        assert_eq!(done.playlists_created.len(), 1);
        let again = crate::parsers::engine_dj::parse(&lib).unwrap();
        assert_eq!(again.tracks.len(), 1);
    }
}
