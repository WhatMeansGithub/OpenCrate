//! Schema migrations for OpenCrate's database.
//!
//! SQLite's built-in `user_version` pragma records how many migrations
//! have run. To change the schema, append a new entry to `MIGRATIONS` -
//! never edit one that has shipped, because existing databases already
//! ran it.

use rusqlite::Connection;

use crate::{Error, Result};

const MIGRATIONS: &[&str] = &[
    // 1: initial schema
    "CREATE TABLE sources (
        id          INTEGER PRIMARY KEY,
        kind        TEXT NOT NULL,
        path        TEXT NOT NULL,
        name        TEXT NOT NULL,
        imported_at INTEGER NOT NULL,
        UNIQUE (kind, path)
    );

    CREATE TABLE tracks (
        id              INTEGER PRIMARY KEY,
        source_id       INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
        source_track_id TEXT NOT NULL,
        title           TEXT NOT NULL DEFAULT '',
        artist          TEXT NOT NULL DEFAULT '',
        album           TEXT NOT NULL DEFAULT '',
        genre           TEXT NOT NULL DEFAULT '',
        label           TEXT NOT NULL DEFAULT '',
        remixer         TEXT NOT NULL DEFAULT '',
        comment         TEXT NOT NULL DEFAULT '',
        location        TEXT NOT NULL,
        file_kind       TEXT NOT NULL DEFAULT '',
        duration_ms     REAL,
        bpm             REAL,
        musical_key     TEXT,
        year            INTEGER,
        rating          INTEGER,
        play_count      INTEGER,
        bitrate_kbps    INTEGER,
        sample_rate_hz  INTEGER,
        file_size_bytes INTEGER,
        date_added      TEXT,
        UNIQUE (source_id, source_track_id)
    );
    CREATE INDEX tracks_location ON tracks(location);

    -- slot NULL = memory cue/loop, 0.. = hot cue slot. color = 0xRRGGBB.
    CREATE TABLE cues (
        id          INTEGER PRIMARY KEY,
        track_id    INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        slot        INTEGER,
        position_ms REAL NOT NULL,
        name        TEXT NOT NULL DEFAULT '',
        color       INTEGER
    );
    CREATE INDEX cues_track ON cues(track_id);

    CREATE TABLE loops (
        id       INTEGER PRIMARY KEY,
        track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        slot     INTEGER,
        start_ms REAL NOT NULL,
        end_ms   REAL NOT NULL,
        name     TEXT NOT NULL DEFAULT '',
        color    INTEGER
    );
    CREATE INDEX loops_track ON loops(track_id);

    CREATE TABLE beatgrid (
        id            INTEGER PRIMARY KEY,
        track_id      INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        position_ms   REAL NOT NULL,
        bpm           REAL NOT NULL,
        beats_per_bar INTEGER NOT NULL DEFAULT 4,
        beat_number   INTEGER NOT NULL DEFAULT 1
    );
    CREATE INDEX beatgrid_track ON beatgrid(track_id);

    CREATE TABLE playlists (
        id        INTEGER PRIMARY KEY,
        source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
        parent_id INTEGER REFERENCES playlists(id) ON DELETE CASCADE,
        name      TEXT NOT NULL,
        is_folder INTEGER NOT NULL,
        position  INTEGER NOT NULL
    );
    CREATE INDEX playlists_source ON playlists(source_id);

    CREATE TABLE playlist_tracks (
        playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        position    INTEGER NOT NULL,
        track_id    INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        PRIMARY KEY (playlist_id, position)
    );
    CREATE INDEX playlist_tracks_track ON playlist_tracks(track_id);",
    // 2: fingerprint of the source files, to re-import when they change
    "ALTER TABLE sources ADD COLUMN fingerprint TEXT;",
    // 3: app settings
    "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    // 4: tiny overview waveform per track (audio::waveform::PREVIEW_LEN
    // bytes); clearing the fingerprints re-imports database libraries once
    // so existing tracks get theirs.
    "ALTER TABLE tracks ADD COLUMN waveform BLOB;
     UPDATE sources SET fingerprint = NULL;",
    // 5: cues and beatgrids edited in OpenCrate's player, per audio file (so
    // they survive re-imports and apply to the file in every library).
    // JSON on OpenCrate's timeline (as decoded = Rekordbox's); NULL = the DJ
    // library's own data is used.
    "CREATE TABLE track_edits (
        location   TEXT PRIMARY KEY,
        cues       TEXT,
        beatgrid   TEXT,
        updated_at TEXT NOT NULL
    );",
    // 6: saved loops edited in OpenCrate's player (JSON like `cues`).
    "ALTER TABLE track_edits ADD COLUMN loops TEXT;",
    // 7: two-way sync groundwork (docs/design/two-way-sync.md): libraries
    // that take part in syncs, which of their tracks are the same song,
    // the agreed state and what each library held after the last sync.
    "CREATE TABLE sync_libraries (
        id   INTEGER PRIMARY KEY,
        kind TEXT NOT NULL,
        path TEXT NOT NULL,
        UNIQUE (kind, path)
    );
    CREATE TABLE linked_tracks (
        id         INTEGER PRIMARY KEY,
        created_at TEXT NOT NULL
    );
    CREATE TABLE track_links (
        linked_id        INTEGER NOT NULL REFERENCES linked_tracks(id) ON DELETE CASCADE,
        library_id       INTEGER NOT NULL REFERENCES sync_libraries(id) ON DELETE CASCADE,
        library_track_id TEXT NOT NULL,
        location         TEXT NOT NULL,
        matched_by       TEXT NOT NULL,
        PRIMARY KEY (library_id, library_track_id)
    );
    CREATE INDEX track_links_linked ON track_links(linked_id);
    CREATE TABLE agreed_state (
        linked_id   INTEGER NOT NULL REFERENCES linked_tracks(id) ON DELETE CASCADE,
        field_group TEXT NOT NULL,
        value       TEXT NOT NULL,
        changed_at  TEXT NOT NULL,
        changed_by  TEXT NOT NULL,
        PRIMARY KEY (linked_id, field_group)
    );
    CREATE TABLE baselines (
        library_id  INTEGER NOT NULL REFERENCES sync_libraries(id) ON DELETE CASCADE,
        linked_id   INTEGER NOT NULL REFERENCES linked_tracks(id) ON DELETE CASCADE,
        field_group TEXT NOT NULL,
        value       TEXT NOT NULL,
        PRIMARY KEY (library_id, linked_id, field_group)
    );
    CREATE TABLE sync_runs (
        id          INTEGER PRIMARY KEY,
        started_at  TEXT NOT NULL,
        finished_at TEXT,
        kind        TEXT NOT NULL,
        status      TEXT NOT NULL
    );",
    // 8: undo a whole sync: each run's backups, its summary, and the
    // baselines it replaced (old_value NULL = there was none).
    "ALTER TABLE sync_runs ADD COLUMN summary TEXT;
    CREATE TABLE sync_run_backups (
        run_id     INTEGER NOT NULL REFERENCES sync_runs(id) ON DELETE CASCADE,
        library    TEXT NOT NULL,
        backup_dir TEXT NOT NULL
    );
    CREATE TABLE sync_run_baselines (
        run_id      INTEGER NOT NULL REFERENCES sync_runs(id) ON DELETE CASCADE,
        library_id  INTEGER NOT NULL,
        linked_id   INTEGER NOT NULL,
        field_group TEXT NOT NULL,
        old_value   TEXT,
        PRIMARY KEY (run_id, library_id, linked_id, field_group)
    );",
    // 9: playlists in two-way sync: each library's playlists after its
    // last sync (JSON, sync::playlists::Snapshot), and the snapshot a run
    // replaced, for undo.
    "CREATE TABLE playlist_baselines (
        library_id INTEGER PRIMARY KEY REFERENCES sync_libraries(id) ON DELETE CASCADE,
        snapshot   TEXT NOT NULL
    );
    CREATE TABLE sync_run_playlists (
        run_id       INTEGER NOT NULL REFERENCES sync_runs(id) ON DELETE CASCADE,
        library_id   INTEGER NOT NULL,
        old_snapshot TEXT,
        PRIMARY KEY (run_id, library_id)
    );",
    // 10: OpenCrate's own analysis of tracks in its own library: which
    // tracks have been looked at (error NULL = a grid was found, else why
    // not), so a track is analysed once and not retried over and over.
    "CREATE TABLE own_analysis (
        track_id    INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
        analysed_at INTEGER NOT NULL,
        error       TEXT
    );",
    // 11: the list preview in three frequency bands (3 * PREVIEW_LEN bytes:
    // low, mid, high) for the Tri-band and RGB looks; clearing the
    // fingerprints re-imports database libraries once so existing tracks
    // get theirs.
    "ALTER TABLE tracks ADD COLUMN waveform_bands BLOB;
     UPDATE sources SET fingerprint = NULL;",
    // 12: sticks now give list previews too (from their analysis files);
    // re-import the libraries once so the ones already known get them.
    "UPDATE sources SET fingerprint = NULL;",
    // 13: every version of a song's DJ data (library::versions): what each
    // library (Rekordbox, Engine DJ, a stick) holds for a song of
    // OpenCrate's own library, and which origin's version the song uses.
    // Versions are only ever added; a song's data is not touched here.
    "CREATE TABLE track_versions (
        id           INTEGER PRIMARY KEY,
        track_id     INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        kind         TEXT NOT NULL,
        origin_kind  TEXT NOT NULL,
        origin_key   TEXT NOT NULL,
        origin_label TEXT NOT NULL,
        data         TEXT NOT NULL,
        captured_at  TEXT NOT NULL
    );
    CREATE INDEX track_versions_track ON track_versions(track_id, kind);
    CREATE TABLE version_choice (
        track_id    INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        kind        TEXT NOT NULL,
        origin_kind TEXT NOT NULL,
        origin_key  TEXT NOT NULL,
        PRIMARY KEY (track_id, kind)
    );",
    // 14: OpenCrate as the main library (docs/design/takeover.md): which
    // song of OpenCrate's own library each linked track is, and each
    // library's own identity (Rekordbox's DBID, Engine DJ's uuid) and when
    // it was taken over. Nothing here is written to any other library.
    "ALTER TABLE sync_libraries ADD COLUMN identity TEXT;
    ALTER TABLE sync_libraries ADD COLUMN taken_over_at TEXT;
    ALTER TABLE linked_tracks ADD COLUMN own_track_id INTEGER REFERENCES tracks(id) ON DELETE SET NULL;
    CREATE INDEX linked_tracks_own ON linked_tracks(own_track_id);",
    // 15: Engine DJ's overview waveform of OpenCrate's own songs, made
    // when they're analysed, so an Engine export needn't decode them again.
    "ALTER TABLE tracks ADD COLUMN engine_overview BLOB;",
    // 16: small, steady track numbers for the remote library. OpenCrate's
    // own track ids run into the hundred thousands; the players only ever saw
    // ids of Engine DJ's databases (a few thousand at most) and refused to
    // load tracks with ids this large.
    "CREATE TABLE remote_ids (
        remote_id INTEGER PRIMARY KEY AUTOINCREMENT,
        track_id  INTEGER NOT NULL UNIQUE REFERENCES tracks(id) ON DELETE CASCADE
    );",
    // 17: changes made in OpenCrate that still have to reach another
    // library on this computer (Rekordbox, Engine DJ): kept until that app is
    // closed and the change is written, with a backup.
    "CREATE TABLE outbox (
        id          INTEGER PRIMARY KEY,
        target_kind TEXT NOT NULL,
        target_path TEXT NOT NULL,
        what        TEXT NOT NULL,
        payload     TEXT NOT NULL,
        created_at  TEXT NOT NULL DEFAULT (datetime('now')),
        tries       INTEGER NOT NULL DEFAULT 0,
        last_error  TEXT
    );
    CREATE INDEX outbox_target ON outbox(target_kind, target_path, what);",
    // 18: the user's own tags (library::tags). A tag belongs to a song, told
    // by its file (`path_key`, see `tags::path_key`), not to one library's
    // copy: it shows in every library that has the file, and survives a
    // library being read in again (which replaces the track rows).
    "CREATE TABLE tags (
        id       INTEGER PRIMARY KEY,
        name     TEXT NOT NULL,
        name_key TEXT NOT NULL UNIQUE
    );
    CREATE TABLE track_tags (
        path_key TEXT NOT NULL,
        tag_id   INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
        PRIMARY KEY (path_key, tag_id)
    );
    CREATE INDEX track_tags_tag ON track_tags(tag_id);",
    // 19: smart playlists (saved rules, evaluated live)
    "CREATE TABLE smart_playlists (
        id        INTEGER PRIMARY KEY,
        source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
        name      TEXT NOT NULL,
        match_all INTEGER NOT NULL DEFAULT 1,
        rules     TEXT NOT NULL,
        position  INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX smart_playlists_source ON smart_playlists(source_id);",
    // 20: content hashes of audio files (duplicate finder); a hash is reused
    // while the file's size and modified time are the same
    "CREATE TABLE file_hashes (
        path_key TEXT PRIMARY KEY,
        size     INTEGER NOT NULL,
        mtime    INTEGER NOT NULL,
        sha256   TEXT NOT NULL
    );",
    // 21: results of the lossless sound check (Tidy -> Health); reused while
    // the file's size and modified time are the same and `algo` matches the
    // detector's version (audio::spectrum::ALGORITHM)
    "CREATE TABLE sound_checks (
        path_key  TEXT PRIMARY KEY,
        size      INTEGER NOT NULL,
        mtime     INTEGER NOT NULL,
        algo      INTEGER NOT NULL,
        verdict   TEXT NOT NULL,
        cutoff_hz REAL,
        drop_db   REAL NOT NULL
    );",
];

/// Bring the database schema up to date. Each migration runs in its own
/// transaction together with the version bump, so a failure leaves the
/// database at the previous version rather than half-migrated.
pub fn run(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let latest = MIGRATIONS.len() as i64;
    if current > latest {
        // Opened by a newer OpenCrate; touching it could lose data.
        return Err(Error::SchemaTooNew {
            found: current,
            supported: latest,
        });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_from_scratch_and_is_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        run(&mut conn).unwrap();
        run(&mut conn).unwrap();
        let v: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, MIGRATIONS.len() as i64);
    }

    #[test]
    fn refuses_newer_schema() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
        assert!(matches!(run(&mut conn), Err(Error::SchemaTooNew { .. })));
    }
}
