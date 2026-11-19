//! Merging duplicate songs in OpenCrate's own library (ROADMAP item 5, step
//! 5): the same song added more than once (several copies of a file, the
//! same song from two sticks) becomes one track. Only OpenCrate's database
//! changes: audio files are never deleted, moved or touched.
//!
//! The kept track takes over everything the others had that it lacks:
//! playlist places, every version of cues, grids and info (`versions`),
//! choices, saved edits, its own cues and grid, tempo, key and previews.
//! Then the user's merge default (Settings) says whose cues and grid the
//! merged song uses.

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::Library;
use super::own::{entries, set_entries};
use crate::model::Track;
use crate::songs::{Certainty, SongIndex};
use crate::{Error, Result};

/// One of a song's copies in OpenCrate's library.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DuplicateTrack {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub location: String,
    pub file_size_bytes: Option<u64>,
    /// The file is there.
    pub exists: bool,
    /// How many playlists it is in.
    pub playlists: usize,
}

/// A song OpenCrate's library holds more than once.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DuplicateGroup {
    pub tracks: Vec<DuplicateTrack>,
    /// The copy to keep: a file that is there, then the one in most
    /// playlists, then the oldest.
    pub keep: i64,
    /// How sure it is that they are the same song: `Likely` ones (same
    /// artist and title, a clearly different file) should be looked at.
    pub certainty: Certainty,
}

/// Merge `remove` into `keep`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Merge {
    pub keep: i64,
    pub remove: Vec<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MergeReport {
    /// Songs merged.
    pub songs: usize,
    /// Tracks taken out of the library (their files stay where they are).
    pub removed: usize,
    /// Playlists that held a removed copy.
    pub playlists: usize,
}

impl Library {
    /// The songs OpenCrate's own library holds more than once.
    pub fn own_duplicates(&mut self) -> Result<Vec<DuplicateGroup>> {
        let own = self.own_source()?;
        let mut rows: Vec<(DuplicateTrack, Track)> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT t.id, t.title, t.artist, t.location, t.duration_ms, t.file_size_bytes,
                        (SELECT COUNT(*) FROM playlist_tracks p WHERE p.track_id = t.id)
                 FROM tracks t WHERE t.source_id = ?1 ORDER BY t.id",
            )?;
            let found = stmt.query_map([own.id], |r| {
                let location: String = r.get(3)?;
                let size = r.get::<_, Option<i64>>(5)?.map(|n| n as u64);
                Ok((
                    DuplicateTrack {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        artist: r.get(2)?,
                        exists: Path::new(&location).is_file(),
                        location: location.clone(),
                        file_size_bytes: size,
                        playlists: r.get::<_, i64>(6)? as usize,
                    },
                    Track {
                        title: r.get(1)?,
                        artist: r.get(2)?,
                        location,
                        duration_ms: r.get(4)?,
                        file_size_bytes: size,
                        ..Default::default()
                    },
                ))
            })?;
            for row in found {
                rows.push(row?);
            }
        }
        let index = SongIndex::new(rows.iter().map(|(_, t)| t));
        let mut out = Vec::new();
        for group in index.duplicates() {
            // Sure only when every copy is the same file by content.
            let certainty = group
                .iter()
                .filter_map(|&i| index.find_content(&rows[i].1))
                .map(|f| f.certainty)
                .min()
                .unwrap_or(Certainty::Likely)
                .max(Certainty::Likely);
            let tracks: Vec<DuplicateTrack> = group.iter().map(|&i| rows[i].0.clone()).collect();
            let keep = tracks
                .iter()
                .max_by_key(|t| (t.exists, t.playlists, std::cmp::Reverse(t.id)))
                .map(|t| t.id)
                .unwrap_or(tracks[0].id);
            out.push(DuplicateGroup {
                tracks,
                keep,
                certainty,
            });
        }
        Ok(out)
    }

    /// Merge duplicate songs, all or nothing. Every id must be a track of
    /// OpenCrate's own library. Afterwards each kept song follows the merge
    /// default for its cues and grid.
    pub fn merge_own_duplicates(&mut self, merges: &[Merge]) -> Result<MergeReport> {
        let own = self.own_source()?;
        let mut report = MergeReport::default();
        let tx = self.conn.transaction()?;
        for m in merges {
            let ids: BTreeSet<i64> = m.remove.iter().copied().chain([m.keep]).collect();
            if m.remove.is_empty() || ids.len() != m.remove.len() + 1 {
                return Err(Error::Unsupported(
                    "a merge needs a track to keep and other tracks to remove".into(),
                ));
            }
            for id in &ids {
                let ok: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM tracks WHERE id = ?1 AND source_id = ?2)",
                    params![id, own.id],
                    |r| r.get(0),
                )?;
                if !ok {
                    return Err(Error::Unsupported(
                        "only tracks in OpenCrate's own library can be merged".into(),
                    ));
                }
            }
            for &gone in &m.remove {
                report.playlists += fold_into(&tx, m.keep, gone)?;
                report.removed += 1;
            }
            report.songs += 1;
        }
        tx.commit()?;
        for m in merges {
            self.apply_merge_default(m.keep)?;
        }
        log::info!(
            "merged {} songs, {} duplicate tracks removed from OpenCrate's library",
            report.songs,
            report.removed
        );
        Ok(report)
    }
}

/// Move what `gone` has into `keep`, then delete `gone` (the foreign keys
/// cascade what is left). Returns how many playlists held `gone`.
pub(super) fn fold_into(tx: &Transaction, keep: i64, gone: i64) -> Result<usize> {
    // Playlists: `gone`'s place becomes `keep`'s, or goes when `keep` is
    // already there.
    let lists: Vec<i64> = {
        let mut stmt =
            tx.prepare("SELECT DISTINCT playlist_id FROM playlist_tracks WHERE track_id = ?1")?;
        stmt.query_map([gone], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for &list in &lists {
        let mut seen = false;
        let mut merged = Vec::new();
        for id in entries(tx, list)? {
            let id = if id == gone { keep } else { id };
            if id == keep {
                if seen {
                    continue;
                }
                seen = true;
            }
            merged.push(id);
        }
        set_entries(tx, list, &merged)?;
    }
    // Every version of cues, grids and info, and the choices `keep` lacks.
    tx.execute(
        "UPDATE track_versions SET track_id = ?1 WHERE track_id = ?2",
        params![keep, gone],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO version_choice (track_id, kind, origin_kind, origin_key)
         SELECT ?1, kind, origin_kind, origin_key FROM version_choice WHERE track_id = ?2",
        params![keep, gone],
    )?;
    // OpenCrate's own cues, loops and grid, where `keep` has none.
    for table in ["cues", "loops", "beatgrid"] {
        let has: bool = tx.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE track_id = ?1)"),
            [keep],
            |r| r.get(0),
        )?;
        if !has {
            tx.execute(
                &format!("UPDATE {table} SET track_id = ?1 WHERE track_id = ?2"),
                params![keep, gone],
            )?;
        }
    }
    // Saved edits are per file: `keep`'s file takes the other's if it has none.
    let edits: Option<(Option<String>, Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT e.cues, e.loops, e.beatgrid FROM track_edits e
             JOIN tracks t ON t.location = e.location WHERE t.id = ?1",
            [gone],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((cues, loops, grid)) = edits {
        tx.execute(
            "INSERT OR IGNORE INTO track_edits (location, cues, loops, beatgrid, updated_at)
             SELECT t.location, ?2, ?3, ?4, datetime('now') FROM tracks t WHERE t.id = ?1",
            params![keep, cues, loops, grid],
        )?;
    }
    // Tags follow the song: the kept file gets the other file's tags too.
    tx.execute(
        "INSERT OR IGNORE INTO track_tags (path_key, tag_id)
         SELECT tag_key((SELECT location FROM tracks WHERE id = ?1)), tag_id
         FROM track_tags WHERE path_key = tag_key((SELECT location FROM tracks WHERE id = ?2))",
        params![keep, gone],
    )?;
    // Tempo, key, rating and previews the kept track lacks.
    tx.execute(
        "UPDATE tracks SET
           rating = CASE WHEN rating IS NULL OR rating = 0
                         THEN (SELECT rating FROM tracks WHERE id = ?2) ELSE rating END,
           bpm = COALESCE(bpm, (SELECT bpm FROM tracks WHERE id = ?2)),
           musical_key = CASE WHEN musical_key IS NULL OR musical_key = ''
                              THEN (SELECT musical_key FROM tracks WHERE id = ?2) ELSE musical_key END,
           waveform = CASE WHEN waveform IS NULL OR length(waveform) = 0
                           THEN (SELECT waveform FROM tracks WHERE id = ?2) ELSE waveform END,
           waveform_bands = CASE WHEN waveform_bands IS NULL OR length(waveform_bands) = 0
                                 THEN (SELECT waveform_bands FROM tracks WHERE id = ?2) ELSE waveform_bands END
         WHERE id = ?1",
        params![keep, gone],
    )?;
    tx.execute("DELETE FROM tracks WHERE id = ?1", [gone])?;
    Ok(lists.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::versions::{VersionKind, VersionOrigin};
    use crate::model::{Cue, ParsedLibrary, SourceKind};
    use std::collections::BTreeMap;

    fn song(title: &str, size: u64, loc: &str) -> Track {
        Track {
            title: title.into(),
            artist: "A".into(),
            location: loc.into(),
            duration_ms: Some(200_000.0),
            file_size_bytes: Some(size),
            sample_rate_hz: Some(44_100),
            ..Default::default()
        }
    }

    /// Track ids by title, in id order.
    fn ids_by_title(lib: &Library) -> BTreeMap<String, Vec<i64>> {
        let mut stmt = lib
            .conn
            .prepare("SELECT title, id FROM tracks ORDER BY id")
            .unwrap();
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .unwrap();
        let mut out: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for row in rows {
            let (t, id) = row.unwrap();
            out.entry(t).or_default().push(id);
        }
        out
    }

    #[test]
    fn copies_of_a_song_are_found_and_the_best_one_is_kept() {
        let mut lib = Library::open_in_memory().unwrap();
        let dir = std::env::temp_dir().join(format!("krate-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let there = dir.join("Angophora.flac");
        std::fs::write(&there, b"x").unwrap();
        lib.own_add(
            &[
                song("Angophora", 9_000, "/gone/Angophora.flac"),
                song("Angophora", 9_000, &there.to_string_lossy()),
                song("Other", 5_000, "/music/other.flac"),
            ],
            Some("Mix"),
        )
        .unwrap();
        let groups = lib.own_duplicates().unwrap();
        assert_eq!(groups.len(), 1);
        let g = &groups[0];
        assert_eq!(g.tracks.len(), 2);
        assert_eq!(g.certainty, Certainty::Sure);
        // The file that exists wins over the older track that has none.
        let ids = ids_by_title(&lib);
        assert_eq!(g.keep, ids["Angophora"][1]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_merge_keeps_one_track_with_everything_the_copies_had() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(
            &[
                song("Empire State", 8_000, "/a/Empire State.flac"),
                song("Empire State", 8_000, "/b/Empire State.flac"),
                song("Other", 5_000, "/a/other.flac"),
            ],
            Some("Mix"),
        )
        .unwrap();
        let ids = ids_by_title(&lib);
        let (keep, gone) = (ids["Empire State"][0], ids["Empire State"][1]);
        // The copy to remove is also in a second playlist.
        lib.own_add(
            &[song("Empire State", 8_000, "/b/Empire State.flac")],
            Some("Second"),
        )
        .unwrap();
        // A version captured for the song (Rekordbox's cues).
        let mut with_cue = song("Empire State", 8_000, "/b/Empire State.flac");
        with_cue.cues = vec![Cue {
            slot: Some(0),
            position_ms: 1500.0,
            name: String::new(),
            color: None,
        }];
        let rb = VersionOrigin {
            kind: SourceKind::RekordboxDb,
            key: "rb".into(),
            label: "Rekordbox".into(),
        };
        lib.capture_versions(
            &rb,
            &ParsedLibrary {
                tracks: vec![("1".into(), with_cue)],
                playlists: vec![],
            },
        )
        .unwrap();

        let r = lib
            .merge_own_duplicates(&[Merge {
                keep,
                remove: vec![gone],
            }])
            .unwrap();
        assert_eq!((r.songs, r.removed), (1, 1));
        let ids = ids_by_title(&lib);
        assert_eq!(ids["Empire State"], vec![keep]);
        // Both playlists now hold the kept track, once each.
        let in_lists: i64 = lib
            .conn
            .query_row(
                "SELECT COUNT(*) FROM playlist_tracks WHERE track_id = ?1",
                [keep],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(in_lists, 2);
        // The version is still there, and nothing else is a duplicate.
        assert!(
            lib.track_versions(keep)
                .unwrap()
                .iter()
                .any(|v| v.kind == VersionKind::Cues)
        );
        assert!(lib.own_duplicates().unwrap().is_empty());
    }

    #[test]
    fn a_merge_outside_the_own_library_or_without_a_partner_is_refused() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[song("One", 1_000, "/a/one.flac")], None)
            .unwrap();
        let ids = ids_by_title(&lib);
        assert!(
            lib.merge_own_duplicates(&[Merge {
                keep: ids["One"][0],
                remove: vec![999],
            }])
            .is_err()
        );
        assert!(
            lib.merge_own_duplicates(&[Merge {
                keep: ids["One"][0],
                remove: vec![],
            }])
            .is_err()
        );
    }
}
