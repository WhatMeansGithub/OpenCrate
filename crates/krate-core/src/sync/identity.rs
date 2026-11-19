//! Which tracks in different libraries are the same song. Matching, in
//! order: the same file (NFC/NFD- and case-insensitive path), then (as a
//! suggestion only) a moved file with the same size, duration and
//! artist/title. Audio fingerprints come with the M7 module.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::{LibraryRef, LinkReport};
use crate::Result;
use crate::model::{ParsedLibrary, Track};

/// A file path as a matching key: composed (NFC), `/` separators, lower
/// case (the default macOS and Windows file systems ignore case).
pub fn path_key(path: &str) -> String {
    path.replace('\\', "/")
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

/// A track that looks like a moved copy of a song OpenCrate knows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub library_track_id: String,
    pub location: String,
    pub linked_id: i64,
    /// Where OpenCrate knows the song from.
    pub known_location: String,
}

fn library_id(tx: &Transaction, lib: &LibraryRef) -> Result<i64> {
    tx.execute(
        "INSERT OR IGNORE INTO sync_libraries (kind, path) VALUES (?1, ?2)",
        params![lib.kind, lib.path],
    )?;
    Ok(tx.query_row(
        "SELECT id FROM sync_libraries WHERE kind = ?1 AND path = ?2",
        params![lib.kind, lib.path],
        |r| r.get(0),
    )?)
}

/// "artist|title", case-insensitive, for the moved-file check.
pub(crate) fn name_key(t: &Track) -> String {
    format!("{}|{}", t.artist.trim(), t.title.trim())
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

/// A known song, for moved-file suggestions.
struct Known {
    linked_id: i64,
    location: String,
    size: Option<u64>,
    duration_ms: Option<f64>,
    name: String,
}

fn same_song(t: &Track, k: &Known) -> bool {
    let size = matches!((t.file_size_bytes, k.size), (Some(a), Some(b)) if a == b);
    let duration =
        matches!((t.duration_ms, k.duration_ms), (Some(a), Some(b)) if (a - b).abs() <= 1000.0);
    size && duration && name_key(t) == k.name && !k.name.trim_matches('|').is_empty()
}

/// Link every track of `parsed` (library `lib`) to OpenCrate's tracks. Returns
/// the library's row id, its track id → linked id map, and a report.
pub fn link(
    tx: &Transaction,
    lib: &LibraryRef,
    parsed: &ParsedLibrary,
) -> Result<(i64, HashMap<String, i64>, LinkReport)> {
    let library_id = library_id(tx, lib)?;
    let mut report = LinkReport::default();

    // Files OpenCrate knows from any library, by path key.
    let mut by_path: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = tx.prepare("SELECT linked_id, location FROM track_links")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (id, location) = row?;
            by_path.insert(path_key(&location), id);
        }
    }

    let mut links = HashMap::with_capacity(parsed.tracks.len());
    let mut unmatched = Vec::new();
    for (track_id, t) in &parsed.tracks {
        let existing: Option<i64> = tx
            .query_row(
                "SELECT linked_id FROM track_links WHERE library_id = ?1 AND library_track_id = ?2",
                params![library_id, track_id],
                |r| r.get(0),
            )
            .optional()?;
        let linked_id = match existing {
            Some(id) => Some(id),
            None => by_path.get(&path_key(&t.location)).copied(),
        };
        match linked_id {
            Some(id) => {
                tx.execute(
                    "INSERT INTO track_links (linked_id, library_id, library_track_id, location, matched_by)
                     VALUES (?1, ?2, ?3, ?4, 'path')
                     ON CONFLICT (library_id, library_track_id) DO UPDATE SET location = excluded.location",
                    params![id, library_id, track_id, t.location],
                )?;
                if existing.is_none() {
                    report.linked += 1;
                }
                links.insert(track_id.clone(), id);
            }
            None => unmatched.push((track_id, t)),
        }
    }

    // Songs this library has no link to yet, as candidates for moved files.
    let known: Vec<Known> = if unmatched.is_empty() {
        Vec::new()
    } else {
        let linked_here: std::collections::HashSet<i64> = links.values().copied().collect();
        let mut stmt = tx.prepare(
            "SELECT linked_id, location FROM track_links WHERE library_id != ?1 GROUP BY linked_id",
        )?;
        let rows = stmt.query_map([library_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (linked_id, location) = row?;
            if linked_here.contains(&linked_id) {
                continue;
            }
            // Size, duration and names come from the baselines of the
            // library OpenCrate knows the song from.
            let tags: Option<String> = tx
                .query_row(
                    "SELECT value FROM baselines WHERE linked_id = ?1 AND field_group = 'file' LIMIT 1",
                    [linked_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(file) =
                tags.and_then(|v| serde_json::from_str::<super::state::FileFacts>(&v).ok())
            {
                out.push(Known {
                    linked_id,
                    location,
                    size: file.size,
                    duration_ms: file.duration_ms,
                    name: file.name,
                });
            }
        }
        out
    };

    let now = crate::util::now_unix().to_string();
    // A moved copy is linked by itself only when it is certain: exactly
    // one known song fits it (same size, duration within a second, same
    // artist and title) and no other track of this library fits that song.
    // Anything less is a suggestion for the user to confirm.
    let candidates: Vec<Vec<usize>> = unmatched
        .iter()
        .map(|(_, t)| {
            known
                .iter()
                .enumerate()
                .filter(|(_, k)| same_song(t, k))
                .map(|(i, _)| i)
                .collect()
        })
        .collect();
    let mut claimed = vec![0usize; known.len()];
    for c in &candidates {
        for &i in c {
            claimed[i] += 1;
        }
    }
    for ((track_id, t), found) in unmatched.into_iter().zip(candidates) {
        if let Some(&i) = found.first() {
            let k = &known[i];
            if found.len() == 1 && claimed[i] == 1 {
                tx.execute(
                    "INSERT INTO track_links (linked_id, library_id, library_track_id, location, matched_by)
                     VALUES (?1, ?2, ?3, ?4, 'moved')",
                    params![k.linked_id, library_id, track_id, t.location],
                )?;
                by_path.insert(path_key(&t.location), k.linked_id);
                links.insert(track_id.clone(), k.linked_id);
                report.relinked.push(track_id.clone());
                continue;
            }
            report.probably_moved.push(Suggestion {
                library_track_id: track_id.clone(),
                location: t.location.clone(),
                linked_id: k.linked_id,
                known_location: k.location.clone(),
            });
            continue;
        }
        tx.execute("INSERT INTO linked_tracks (created_at) VALUES (?1)", [&now])?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO track_links (linked_id, library_id, library_track_id, location, matched_by)
             VALUES (?1, ?2, ?3, ?4, 'new')",
            params![id, library_id, track_id, t.location],
        )?;
        by_path.insert(path_key(&t.location), id);
        links.insert(track_id.clone(), id);
        report.new += 1;
    }
    Ok((library_id, links, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_keys_ignore_composition_case_and_separators() {
        let composed = "/Music/Caf\u{e9}/Track.mp3";
        let decomposed = "/music/cafe\u{301}/track.MP3";
        assert_eq!(path_key(composed), path_key(decomposed));
        assert_eq!(path_key(r"C:\Music\a.mp3"), path_key("c:/music/A.mp3"));
        assert_ne!(path_key("/Music/a.mp3"), path_key("/Music/b.mp3"));
    }
}
