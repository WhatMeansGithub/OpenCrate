//! The user's own tags ("peak time", "warm-up", ...), kept in OpenCrate's
//! database only (docs/design/custom-tags.md).
//!
//! A tag belongs to a **song**, told by its file: `track_tags.path_key` is
//! the file's location in a normal form ([`path_key`]: `/` separators,
//! Unicode NFC, lower case), so the same file in Rekordbox, Engine DJ or
//! OpenCrate's own library carries the same tags, and a library being read in
//! again (which replaces its track rows) loses none of them. SQLite can compute
//! the same key itself through the `tag_key()` function registered here.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, params, params_from_iter};
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::{Library, TrackRow};
use crate::{Error, Result};

/// A tag with the number of songs (present in some library) that have it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TagInfo {
    pub id: i64,
    pub name: String,
    pub count: i64,
}

/// The tags of one track.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrackTags {
    pub track_id: i64,
    pub tag_ids: Vec<i64>,
}

/// Longest tag name, in characters.
const MAX_NAME: usize = 60;

/// A file's location in the form tags are keyed by.
pub fn path_key(location: &str) -> String {
    location
        .replace('\\', "/")
        .nfc()
        .collect::<String>()
        .to_lowercase()
}

/// A tag's name in the form names are compared (and searched) by.
pub fn name_key(name: &str) -> String {
    name.trim().nfc().collect::<String>().to_lowercase()
}

/// SQL for one `#tag` search word (one bound `LIKE` pattern, see
/// `Library::query_tracks`): the track's song has a tag whose name starts
/// that way, with spaces in the name read as "-".
pub(super) const SEARCH_SQL: &str =
    "EXISTS (SELECT 1 FROM track_tags tt JOIN tags g ON g.id = tt.tag_id
         WHERE tt.path_key = tag_key(t.location)
           AND replace(g.name_key, ' ', '-') LIKE ? ESCAPE '\\')";

/// Make `tag_key(location)` available to SQL on this connection.
pub(super) fn register(conn: &Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags;
    conn.create_scalar_function(
        "tag_key",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(path_key(&ctx.get::<String>(0)?)),
    )?;
    Ok(())
}

/// A name the user typed, checked: trimmed, one line, 1-60 characters, no `#`
/// (that starts a search word).
fn clean_name(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(Error::Invalid("A tag needs a name".into()));
    }
    if name.chars().count() > MAX_NAME {
        return Err(Error::Invalid(format!(
            "A tag's name can have at most {MAX_NAME} characters"
        )));
    }
    if name.contains('#') {
        return Err(Error::Invalid("A tag's name can't contain #".into()));
    }
    Ok(name)
}

/// Re-key the tags of songs whose file moved, inside a transaction the caller
/// owns. `moves` are (old location, new location) pairs. Tags already on the
/// new path stay (INSERT OR IGNORE merges); pairs with equal keys or without
/// tags do nothing. Returns how many songs' tags moved.
pub(super) fn move_tags_in(
    tx: &rusqlite::Transaction,
    moves: &[(String, String)],
) -> Result<usize> {
    let mut moved = 0;
    for (old, new) in moves {
        let (old, new) = (path_key(old), path_key(new));
        if old == new {
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO track_tags (path_key, tag_id)
             SELECT ?1, tag_id FROM track_tags WHERE path_key = ?2",
            params![new, old],
        )?;
        // The number of deleted rows tells whether the old key had any tags.
        if tx.execute("DELETE FROM track_tags WHERE path_key = ?1", [&old])? > 0 {
            moved += 1;
        }
    }
    Ok(moved)
}

impl Library {
    /// Make tags follow files that changed location: `moves` are (old
    /// location, new location) pairs. One transaction. Returns how many
    /// songs' tags moved.
    pub fn move_tags(&mut self, moves: &[(String, String)]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let moved = move_tags_in(&tx, moves)?;
        tx.commit()?;
        if moved > 0 {
            log::info!("tags: {moved} song(s) kept their tags after their file moved");
        }
        Ok(moved)
    }

    /// Every tag with its song count, by name.
    pub fn my_tags(&self) -> Result<Vec<TagInfo>> {
        // The subquery runs once: counts only songs that some library has.
        let mut stmt = self.conn.prepare(
            "SELECT g.id, g.name,
                    (SELECT COUNT(*) FROM track_tags tt
                      WHERE tt.tag_id = g.id
                        AND tt.path_key IN (SELECT tag_key(location) FROM tracks))
             FROM tags g ORDER BY g.name_key",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TagInfo {
                id: r.get(0)?,
                name: r.get(1)?,
                count: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Make a tag; if one with that name (any letter case) exists, that one.
    pub fn create_tag(&mut self, name: &str) -> Result<TagInfo> {
        let name = clean_name(name)?;
        let key = name_key(&name);
        self.conn.execute(
            "INSERT OR IGNORE INTO tags (name, name_key) VALUES (?1, ?2)",
            params![name, key],
        )?;
        let (id, name): (i64, String) = self.conn.query_row(
            "SELECT id, name FROM tags WHERE name_key = ?1",
            [&key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        log::info!("tags: tag {name:?} ready");
        Ok(TagInfo { id, name, count: 0 })
    }

    /// Rename a tag. Fails if another tag already has the name; changing
    /// only the letter case of its own name is fine.
    pub fn rename_tag(&mut self, id: i64, name: &str) -> Result<()> {
        let name = clean_name(name)?;
        let key = name_key(&name);
        let taken: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tags WHERE name_key = ?1 AND id <> ?2)",
            params![key, id],
            |r| r.get(0),
        )?;
        if taken {
            return Err(Error::Invalid(format!("There is already a tag {name:?}")));
        }
        self.conn.execute(
            "UPDATE tags SET name = ?1, name_key = ?2 WHERE id = ?3",
            params![name, key, id],
        )?;
        log::info!("tags: renamed tag {id} to {name:?}");
        Ok(())
    }

    /// Delete a tag from every song. Songs and files are untouched.
    pub fn delete_tag(&mut self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM tags WHERE id = ?1", [id])?;
        log::info!("tags: deleted tag {id}");
        Ok(())
    }

    /// Which tags each of these tracks has (tracks without any are left out).
    pub fn tags_for_tracks(&self, track_ids: &[i64]) -> Result<Vec<TrackTags>> {
        let keys = self.path_keys(track_ids)?;
        let mut by_key: HashMap<String, Vec<i64>> = HashMap::new();
        for chunk in keys.values().cloned().collect::<Vec<_>>().chunks(500) {
            let marks = vec!["?"; chunk.len()].join(",");
            let mut stmt = self.conn.prepare(&format!(
                "SELECT path_key, tag_id FROM track_tags WHERE path_key IN ({marks}) ORDER BY tag_id"
            ))?;
            let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (key, tag) = row?;
                by_key.entry(key).or_default().push(tag);
            }
        }
        Ok(track_ids
            .iter()
            .filter_map(|id| {
                let tag_ids = by_key.get(keys.get(id)?)?.clone();
                Some(TrackTags {
                    track_id: *id,
                    tag_ids,
                })
            })
            .collect())
    }

    /// Add and remove tags on the songs of these tracks (one transaction).
    /// Adding a tag a song already has, or removing one it lacks, is fine.
    pub fn set_tags(&mut self, track_ids: &[i64], add: &[i64], remove: &[i64]) -> Result<()> {
        let keys = self.path_keys(track_ids)?;
        let tx = self.conn.transaction()?;
        {
            let mut insert =
                tx.prepare("INSERT OR IGNORE INTO track_tags (path_key, tag_id) VALUES (?1, ?2)")?;
            let mut delete =
                tx.prepare("DELETE FROM track_tags WHERE path_key = ?1 AND tag_id = ?2")?;
            // Distinct songs only (several selected tracks may be one file).
            let mut songs: Vec<&String> = keys.values().collect();
            songs.sort();
            songs.dedup();
            for key in songs {
                for tag in add {
                    insert.execute(params![key, tag])?;
                }
                for tag in remove {
                    delete.execute(params![key, tag])?;
                }
            }
        }
        tx.commit()?;
        log::info!(
            "tags: {} tag(s) added, {} removed on {} track(s)",
            add.len(),
            remove.len(),
            track_ids.len()
        );
        Ok(())
    }

    /// Track id → [`path_key`] of its file (unknown ids are left out).
    fn path_keys(&self, track_ids: &[i64]) -> Result<BTreeMap<i64, String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT location FROM tracks WHERE id = ?1")?;
        let mut out = BTreeMap::new();
        for &id in track_ids {
            if let Ok(location) = stmt.query_row([id], |r| r.get::<_, String>(0)) {
                out.insert(id, path_key(&location));
            }
        }
        Ok(out)
    }

    /// Fill in the `tags` of listed rows with one query.
    pub(super) fn fill_tags(&self, rows: &mut [TrackRow]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let keys: Vec<String> = rows.iter().map(|r| path_key(&r.location)).collect();
        let mut names: HashMap<&str, Vec<String>> = HashMap::new();
        let mut found: Vec<(String, String)> = Vec::new();
        for chunk in keys.chunks(500) {
            let marks = vec!["?"; chunk.len()].join(",");
            let mut stmt = self.conn.prepare(&format!(
                "SELECT tt.path_key, g.name FROM track_tags tt JOIN tags g ON g.id = tt.tag_id
                 WHERE tt.path_key IN ({marks}) ORDER BY g.name_key"
            ))?;
            let part = stmt.query_map(params_from_iter(chunk.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in part {
                found.push(row?);
            }
        }
        for (key, name) in &found {
            names.entry(key.as_str()).or_default().push(name.clone());
        }
        for (row, key) in rows.iter_mut().zip(&keys) {
            if let Some(list) = names.get(key.as_str()) {
                row.tags = list.clone();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{SortColumn, TrackQuery};
    use crate::model::{ParsedLibrary, SourceKind, Track};

    fn track(location: &str, title: &str) -> Track {
        Track {
            title: title.into(),
            location: location.into(),
            ..Track::default()
        }
    }

    /// A library with two sources that both hold `/m/a.mp3` (one spelled in
    /// another case) and one other file.
    fn library() -> (Library, Vec<i64>) {
        let mut lib = Library::open_in_memory().unwrap();
        for (kind, path, tracks) in [
            (
                SourceKind::RekordboxXml,
                "/x/rb.xml",
                vec![("/m/a.mp3", "A"), ("/m/b.mp3", "B")],
            ),
            (
                SourceKind::RekordboxXml,
                "/x/other.xml",
                vec![("/M/A.mp3", "A again")],
            ),
        ] {
            let parsed = ParsedLibrary {
                tracks: tracks
                    .into_iter()
                    .enumerate()
                    .map(|(i, (loc, title))| (i.to_string(), track(loc, title)))
                    .collect(),
                ..ParsedLibrary::default()
            };
            lib.import(kind, path, "test", &parsed, None).unwrap();
        }
        let page = lib
            .query_tracks(&TrackQuery {
                sort: SortColumn::Title,
                limit: 100,
                ..TrackQuery::default()
            })
            .unwrap();
        let ids = page.rows.iter().map(|r| r.id).collect();
        (lib, ids)
    }

    #[test]
    fn names_are_checked_and_unique_ignoring_case() {
        let (mut lib, _) = library();
        let a = lib.create_tag("  Warm   up ").unwrap();
        assert_eq!(a.name, "Warm up");
        assert_eq!(lib.create_tag("WARM UP").unwrap().id, a.id);
        assert!(lib.create_tag("").is_err());
        assert!(lib.create_tag("#x").is_err());
        let b = lib.create_tag("Peak").unwrap();
        assert!(lib.rename_tag(b.id, "warm up").is_err());
        lib.rename_tag(a.id, "WARM UP").unwrap();
        assert_eq!(lib.my_tags().unwrap()[1].name, "WARM UP");
    }

    #[test]
    fn a_tag_follows_the_file_across_libraries() {
        let (mut lib, ids) = library();
        let tag = lib.create_tag("peak").unwrap();
        // Tag one copy of a.mp3; the other library's copy shows it too.
        let rows = lib
            .query_tracks(&TrackQuery {
                limit: 100,
                ..TrackQuery::default()
            })
            .unwrap()
            .rows;
        let a1 = rows.iter().find(|r| r.title == "A").unwrap().id;
        lib.set_tags(&[a1], &[tag.id], &[]).unwrap();
        let rows = lib
            .query_tracks(&TrackQuery {
                limit: 100,
                ..TrackQuery::default()
            })
            .unwrap()
            .rows;
        let tagged: Vec<_> = rows
            .iter()
            .filter(|r| !r.tags.is_empty())
            .map(|r| r.title.as_str())
            .collect();
        assert_eq!(tagged.len(), 2);
        assert!(tagged.contains(&"A") && tagged.contains(&"A again"));
        assert_eq!(lib.my_tags().unwrap()[0].count, 1);

        // The state of both copies, and of an unknown id.
        let t = lib.tags_for_tracks(&[a1, 987_654]).unwrap();
        assert_eq!(
            t,
            vec![TrackTags {
                track_id: a1,
                tag_ids: vec![tag.id]
            }]
        );
        assert_eq!(ids.len(), 3);

        // Removing works, and twice is fine.
        lib.set_tags(&[a1], &[], &[tag.id]).unwrap();
        lib.set_tags(&[a1], &[], &[tag.id]).unwrap();
        assert!(lib.tags_for_tracks(&[a1]).unwrap().is_empty());
    }

    #[test]
    fn hash_search_finds_tagged_songs_and_deleting_a_tag_clears_it() {
        let (mut lib, _) = library();
        let tag = lib.create_tag("Warm up").unwrap();
        let rows = lib
            .query_tracks(&TrackQuery {
                limit: 100,
                ..TrackQuery::default()
            })
            .unwrap()
            .rows;
        let b = rows.iter().find(|r| r.title == "B").unwrap().id;
        lib.set_tags(&[b], &[tag.id], &[]).unwrap();
        fn search(lib: &Library, s: &str) -> crate::library::TrackPage {
            lib.query_tracks(&TrackQuery {
                search: s.into(),
                limit: 100,
                ..TrackQuery::default()
            })
            .unwrap()
        }
        assert_eq!(search(&lib, "#warm-up").total, 1);
        assert_eq!(search(&lib, "#WARM").total, 1);
        assert_eq!(search(&lib, "#peak").total, 0);
        assert_eq!(
            search(&lib, "#warm B").rows[0].tags,
            vec!["Warm up".to_string()]
        );
        lib.delete_tag(tag.id).unwrap();
        assert_eq!(search(&lib, "#warm").total, 0);
        assert!(lib.tags_for_tracks(&[b]).unwrap().is_empty());
    }

    #[test]
    fn tags_move_with_their_file() {
        let (mut lib, _) = library();
        let a = lib.create_tag("a").unwrap().id;
        let b = lib.create_tag("b").unwrap().id;
        let keys = |lib: &Library, k: &str| -> Vec<i64> {
            let mut stmt = lib
                .conn
                .prepare("SELECT tag_id FROM track_tags WHERE path_key = ?1 ORDER BY tag_id")
                .unwrap();
            stmt.query_map([k], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let ins = |lib: &Library, k: &str, t: i64| {
            lib.conn
                .execute(
                    "INSERT INTO track_tags (path_key, tag_id) VALUES (?1, ?2)",
                    params![k, t],
                )
                .unwrap();
        };
        ins(&lib, "/m/a.mp3", a);
        ins(&lib, "/m/a.mp3", b);
        // Plain move.
        let n = lib
            .move_tags(&[("/m/a.mp3".into(), "/m/a.flac".into())])
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(keys(&lib, "/m/a.mp3"), Vec::<i64>::new());
        assert_eq!(keys(&lib, "/m/a.flac"), vec![a, b]);
        // Merge into a target that has its own tags.
        ins(&lib, "/m/c.flac", a);
        lib.move_tags(&[("/m/a.flac".into(), "/m/c.flac".into())])
            .unwrap();
        assert_eq!(keys(&lib, "/m/c.flac"), vec![a, b]);
        assert!(keys(&lib, "/m/a.flac").is_empty());
        // No-ops: no tags on the old path, and equal keys (case, separators, NFD).
        assert_eq!(
            lib.move_tags(&[("/m/none.mp3".into(), "/m/x.mp3".into())])
                .unwrap(),
            0
        );
        assert!(keys(&lib, "/m/x.mp3").is_empty());
        assert_eq!(
            lib.move_tags(&[("/M/C.flac".into(), "\\m\\c.flac".into())])
                .unwrap(),
            0
        );
        assert_eq!(
            lib.move_tags(&[("/m/e\u{301}.flac".into(), "/m/\u{e9}.flac".into())])
                .unwrap(),
            0
        );
        assert_eq!(keys(&lib, "/m/c.flac"), vec![a, b]);
        assert_eq!(lib.move_tags(&[]).unwrap(), 0);
    }
}
