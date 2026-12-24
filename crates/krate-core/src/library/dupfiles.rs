//! Exact duplicate audio files: byte-for-byte identical copies that sit at
//! different paths (docs/design/duplicate-files.md, step 1: finding only,
//! nothing here changes a library or a file).
//!
//! Work is split so the slow part (reading every candidate file) can run
//! without the library lock:
//! 1. [`Library::dup_files`]: one row per distinct file path across all
//!    libraries, with what each library holds on it;
//! 2. [`hash_files`]: size, then SHA-256 of files that share a size (cached
//!    in `file_hashes` while size and modified time are unchanged);
//! 3. [`Library::store_hashes`] keeps the new hashes;
//! 4. [`groups`] puts identical files together and proposes which to keep.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Library;
use super::tags::path_key;
use crate::{Error, Result};

/// One audio file (a distinct path) and what the libraries know about it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DupFile {
    pub path: String,
    pub path_key: String,
    /// Kinds of the libraries that list it ("rekordbox_db", "engine_dj", ...).
    pub sources: Vec<String>,
    pub playlists: i64,
    pub cues: i64,
    pub rating: i64,
    pub date_added: String,
    pub size: u64,
    pub sha256: String,
}

/// Files with identical content; `files[keep]` is the proposed keeper.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DupGroup {
    pub sha256: String,
    pub size: u64,
    pub files: Vec<DupFile>,
    pub keep: usize,
}

/// A cached or fresh hash of one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Hashed {
    pub path_key: String,
    pub size: u64,
    pub mtime: i64,
    pub sha256: String,
}

/// What [`hash_files`] reports back.
#[derive(Debug, Default)]
pub struct HashRun {
    /// Hashes for every file that has a duplicate candidate (cached + new).
    pub hashes: Vec<Hashed>,
    /// Only the ones read just now (to store).
    pub fresh: Vec<Hashed>,
    /// True if stopped before every file was done.
    pub stopped: bool,
}

impl Library {
    /// Every distinct file path in any library on this computer, with its
    /// DJ data counts. Rows whose file is missing keep `size` 0 (skipped later).
    pub fn dup_files(&self) -> Result<Vec<DupFile>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.location, s.kind, COALESCE(t.rating, 0), COALESCE(t.date_added, ''),
                    (SELECT COUNT(*) FROM playlist_tracks p WHERE p.track_id = t.id),
                    (SELECT COUNT(*) FROM cues c WHERE c.track_id = t.id)
             FROM tracks t JOIN sources s ON s.id = t.source_id
             WHERE s.kind NOT LIKE '%usb%' AND s.kind NOT LIKE '%xml%'",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?;
        let mut by_key: HashMap<String, DupFile> = HashMap::new();
        for row in rows {
            let (location, kind, rating, added, playlists, cues) = row?;
            let key = path_key(&location);
            let f = by_key.entry(key.clone()).or_insert_with(|| DupFile {
                path: location.clone(),
                path_key: key,
                sources: Vec::new(),
                playlists: 0,
                cues: 0,
                rating: 0,
                date_added: String::new(),
                size: 0,
                sha256: String::new(),
            });
            if !f.sources.contains(&kind) {
                f.sources.push(kind);
            }
            f.playlists += playlists;
            f.cues += cues;
            f.rating = f.rating.max(rating);
            if f.date_added.is_empty() || (!added.is_empty() && added < f.date_added) {
                f.date_added = added;
            }
        }
        let mut files: Vec<DupFile> = by_key.into_values().collect();
        files.sort_by(|a, b| a.path_key.cmp(&b.path_key));
        Ok(files)
    }

    /// Hashes kept from earlier runs.
    pub fn cached_hashes(&self) -> Result<HashMap<String, Hashed>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path_key, size, mtime, sha256 FROM file_hashes")?;
        let rows = stmt.query_map([], |r| {
            Ok(Hashed {
                path_key: r.get(0)?,
                size: r.get::<_, i64>(1)? as u64,
                mtime: r.get(2)?,
                sha256: r.get(3)?,
            })
        })?;
        let mut out = HashMap::new();
        for h in rows {
            let h = h?;
            out.insert(h.path_key.clone(), h);
        }
        Ok(out)
    }

    /// Remember freshly read hashes.
    pub fn store_hashes(&mut self, hashes: &[Hashed]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO file_hashes (path_key, size, mtime, sha256) VALUES (?1,?2,?3,?4)
                 ON CONFLICT(path_key) DO UPDATE SET size = ?2, mtime = ?3, sha256 = ?4",
            )?;
            for h in hashes {
                stmt.execute(params![h.path_key, h.size as i64, h.mtime, h.sha256])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

/// Keep `keep_path`'s file, drop the other identical files (`remove_paths`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DupRemoval {
    pub keep_path: String,
    pub remove_paths: Vec<String>,
}

/// What [`Library::remove_duplicates_in_own`] did.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DupRemoveReport {
    /// OpenCrate entries removed (merged into the kept song).
    pub entries_removed: usize,
    /// OpenCrate entries pointed at the kept file instead (nothing to merge into).
    pub entries_repointed: usize,
    /// Playlists that held a removed entry.
    pub playlists: usize,
    /// Extra files no library lists any more: safe to move to the Trash.
    pub unused: Vec<String>,
    /// Extra files another library (Rekordbox, Engine DJ) still lists: left alone.
    pub still_listed: Vec<String>,
}

impl Library {
    /// Step 2 of docs/design/duplicate-files.md: in OpenCrate's own library
    /// only, fold each extra file's entry into the kept file's entry
    /// (playlists, cues, rating, tags, versions) or, when the keeper has
    /// none, point the entry at the kept file. One transaction. Files are
    /// not touched: the report says which are now unused.
    pub fn remove_duplicates_in_own(&mut self, items: &[DupRemoval]) -> Result<DupRemoveReport> {
        let own = self.own_source()?;
        let mut report = DupRemoveReport::default();
        let tx = self.conn.transaction()?;
        let find = |tx: &rusqlite::Transaction, path: &str| -> Result<Vec<(i64, String)>> {
            let mut stmt = tx.prepare(
                "SELECT id, location FROM tracks WHERE source_id = ?1 AND tag_key(location) = ?2
                 ORDER BY id",
            )?;
            let rows = stmt
                .query_map(params![own.id, path_key(path)], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        };
        for item in items {
            let keep_key = path_key(&item.keep_path);
            let mut keeper = find(&tx, &item.keep_path)?.first().map(|(id, _)| *id);
            for extra in &item.remove_paths {
                if path_key(extra) == keep_key {
                    continue; // never "remove" the kept file itself
                }
                for (id, location) in find(&tx, extra)? {
                    match keeper {
                        Some(k) => {
                            report.playlists += super::merge::fold_into(&tx, k, id)?;
                            report.entries_removed += 1;
                        }
                        None => {
                            tx.execute(
                                "UPDATE tracks SET location = ?1 WHERE id = ?2",
                                params![item.keep_path, id],
                            )?;
                            tx.execute(
                                "INSERT OR IGNORE INTO track_edits (location, cues, beatgrid, updated_at, loops)
                                 SELECT ?1, cues, beatgrid, updated_at, loops FROM track_edits WHERE location = ?2",
                                params![item.keep_path, location],
                            )?;
                            super::tags::move_tags_in(
                                &tx,
                                &[(location.clone(), item.keep_path.clone())],
                            )?;
                            report.entries_repointed += 1;
                            keeper = Some(id);
                        }
                    }
                }
                let listed: bool = tx
                    .query_row(
                        "SELECT EXISTS (SELECT 1 FROM tracks WHERE tag_key(location) = ?1)",
                        [path_key(extra)],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(false);
                if listed {
                    report.still_listed.push(extra.clone());
                } else {
                    report.unused.push(extra.clone());
                }
            }
        }
        super::own::refresh_keys(&tx)?;
        tx.commit()?;
        log::info!(
            "duplicate files: {} entries merged, {} re-pointed in OpenCrate's library",
            report.entries_removed,
            report.entries_repointed
        );
        for item in items {
            if let Some(k) = self.own_track_at(&item.keep_path)? {
                self.apply_merge_default(k)?;
            }
        }
        Ok(report)
    }

    fn own_track_at(&self, path: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT t.id FROM tracks t JOIN sources s ON s.id = t.source_id
                 WHERE s.kind = 'opencrate' AND tag_key(t.location) = ?1 LIMIT 1",
                [path_key(path)],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Take the tracks of the libraries of `kind` ("engine_dj", ...) at these
    /// file paths out of OpenCrate's copy of them (after the DJ app's own
    /// library was changed), so they no longer count as listing the file.
    /// The next import of that library brings the real state.
    pub fn forget_in_source(&mut self, kind: &str, paths: &[String]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut n = 0;
        {
            let mut stmt = tx.prepare(
                "DELETE FROM tracks WHERE tag_key(location) = ?1
                   AND source_id IN (SELECT id FROM sources WHERE kind = ?2)",
            )?;
            for p in paths {
                n += stmt.execute(params![path_key(p), kind])?;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// A fingerprint of what a duplicate removal touches (tracks, playlists,
    /// tags, cues), to tell whether the library changed since.
    pub fn removal_signature(&self) -> Result<String> {
        let mut h = Sha256::new();
        for sql in [
            "SELECT id, source_id, location, COALESCE(rating,0), title, artist FROM tracks ORDER BY id",
            "SELECT playlist_id, position, track_id FROM playlist_tracks ORDER BY playlist_id, position",
            "SELECT path_key, tag_id FROM track_tags ORDER BY path_key, tag_id",
            "SELECT track_id, COALESCE(slot,-1), position_ms FROM cues ORDER BY id",
        ] {
            let mut stmt = self.conn.prepare(sql)?;
            let n = stmt.column_count();
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                for i in 0..n {
                    let v: rusqlite::types::Value = r.get(i)?;
                    h.update(format!("{v:?}|").as_bytes());
                }
                h.update(b"\n");
            }
            h.update(b"--");
        }
        Ok(format!("{:x}", h.finalize()))
    }

    /// Put the database back to a snapshot made by [`Library::snapshot_to`]
    /// (the open connection stays valid).
    pub fn restore_snapshot(&mut self, snapshot: &Path) -> Result<()> {
        let src = rusqlite::Connection::open_with_flags(
            snapshot,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let backup = rusqlite::backup::Backup::new(&src, &mut self.conn)?;
        backup.run_to_completion(500, std::time::Duration::from_millis(0), None)?;
        drop(backup); // it borrows the connection mutably
        super::own::refresh_keys(&self.conn)?;
        Ok(())
    }

    /// Copy the database to `dest` (a consistent snapshot, safe while open).
    pub fn snapshot_to(&self, dest: &Path) -> Result<()> {
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir)?;
        }
        self.conn
            .execute("VACUUM INTO ?1", [dest.to_string_lossy().as_ref()])?;
        Ok(())
    }
}

/// True if both files exist and hold the same bytes (re-checked right before
/// a file goes to the Trash).
pub fn same_content(a: &str, b: &str) -> bool {
    let stop = AtomicBool::new(false);
    let (ma, mb) = match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) if x.is_file() && y.is_file() => (x, y),
        _ => return false,
    };
    if ma.len() != mb.len() || ma.len() == 0 {
        return false;
    }
    matches!(
        (sha256_file(Path::new(a), &stop), sha256_file(Path::new(b), &stop)),
        (Ok(Some(x)), Ok(Some(y))) if x == y
    )
}

/// Move a file to the Trash / Recycle Bin (never a permanent delete).
pub fn trash_file(path: &str) -> Result<()> {
    trash::delete(path)
        .map_err(|e| Error::Invalid(format!("couldn't move {path} to the Trash: {e}")))
}

pub(crate) fn mtime_of(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// SHA-256 of a whole file, streamed (no memory spike). `None` if stopped.
fn sha256_file(path: &Path, stop: &AtomicBool) -> std::io::Result<Option<String>> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(Some(format!("{:x}", hasher.finalize())))
}

/// Fill in `size` for every file that exists (missing files and the DJ apps'
/// `._` files are dropped), then hash only files whose size is shared with
/// another. `progress(done, total)` counts files to hash.
pub fn hash_files(
    files: &mut Vec<DupFile>,
    cache: &HashMap<String, Hashed>,
    stop: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> HashRun {
    let mut mtimes: HashMap<String, i64> = HashMap::new();
    files.retain_mut(|f| {
        let name = Path::new(&f.path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        if name.starts_with("._") {
            return false;
        }
        match std::fs::metadata(&f.path) {
            Ok(m) if m.is_file() && m.len() > 0 => {
                f.size = m.len();
                mtimes.insert(f.path_key.clone(), mtime_of(&m));
                true
            }
            _ => false,
        }
    });
    let mut by_size: HashMap<u64, usize> = HashMap::new();
    for f in files.iter() {
        *by_size.entry(f.size).or_default() += 1;
    }
    let total = files.iter().filter(|f| by_size[&f.size] > 1).count();
    let mut run = HashRun::default();
    let mut done = 0;
    for f in files.iter_mut() {
        if by_size[&f.size] < 2 {
            continue;
        }
        let mtime = mtimes[&f.path_key];
        if let Some(c) = cache.get(&f.path_key)
            && c.size == f.size
            && c.mtime == mtime
        {
            f.sha256 = c.sha256.clone();
        } else {
            match sha256_file(Path::new(&f.path), stop) {
                Ok(Some(h)) => {
                    f.sha256 = h.clone();
                    run.fresh.push(Hashed {
                        path_key: f.path_key.clone(),
                        size: f.size,
                        mtime,
                        sha256: h,
                    });
                }
                Ok(None) => {
                    run.stopped = true;
                    break;
                }
                Err(_) => {} // unreadable: left out of every group
            }
        }
        done += 1;
        progress(done, total);
    }
    run.hashes = files
        .iter()
        .filter(|f| !f.sha256.is_empty())
        .map(|f| Hashed {
            path_key: f.path_key.clone(),
            size: f.size,
            mtime: mtimes[&f.path_key],
            sha256: f.sha256.clone(),
        })
        .collect();
    run
}

/// True if the file name carries a copy suffix: `-1`, ` (1)`, ` copy`.
fn has_copy_suffix(path: &str) -> bool {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    if stem.ends_with(" copy") || stem.contains(" copy ") {
        return true;
    }
    if stem.ends_with(')')
        && let Some(i) = stem.rfind(" (")
        && stem[i + 2..stem.len() - 1]
            .chars()
            .all(|c| c.is_ascii_digit())
        && stem.len() > i + 3
    {
        return true;
    }
    if let Some(i) = stem.rfind('-') {
        let n = &stem[i + 1..];
        return !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit()) && i > 0;
    }
    false
}

/// Index of the copy to keep (design §2): no copy suffix, then more DJ data
/// (playlists, cues, rating), then earliest added, then shorter path.
pub fn pick_keeper(files: &[DupFile]) -> usize {
    let mut best = 0;
    for i in 1..files.len() {
        if better(&files[i], &files[best]) {
            best = i;
        }
    }
    best
}

fn better(a: &DupFile, b: &DupFile) -> bool {
    let key = |f: &DupFile| {
        // Missing dates sort last.
        let date = if f.date_added.is_empty() {
            "\u{10ffff}".to_string()
        } else {
            f.date_added.clone()
        };
        (
            has_copy_suffix(&f.path),
            std::cmp::Reverse(f.playlists),
            std::cmp::Reverse(f.cues),
            std::cmp::Reverse(f.rating),
            date,
            f.path.len(),
            f.path.clone(),
        )
    };
    key(a) < key(b)
}

/// Group hashed files by content; groups of one are dropped. Biggest first.
pub fn groups(files: Vec<DupFile>) -> Vec<DupGroup> {
    let mut by_hash: HashMap<String, Vec<DupFile>> = HashMap::new();
    for f in files {
        if !f.sha256.is_empty() {
            by_hash.entry(f.sha256.clone()).or_default().push(f);
        }
    }
    let mut out: Vec<DupGroup> = by_hash
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(sha256, mut files)| {
            files.sort_by(|a, b| a.path_key.cmp(&b.path_key));
            let keep = pick_keeper(&files);
            DupGroup {
                sha256,
                size: files[0].size,
                files,
                keep,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        let wasted = |g: &DupGroup| g.size * (g.files.len() as u64 - 1);
        wasted(b)
            .cmp(&wasted(a))
            .then_with(|| a.files[0].path_key.cmp(&b.files[0].path_key))
    });
    out
}

/// Set of distinct sources over a group (for the summary line).
pub fn sources_of(group: &DupGroup) -> BTreeSet<String> {
    group
        .files
        .iter()
        .flat_map(|f| f.sources.iter().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, playlists: i64, added: &str) -> DupFile {
        DupFile {
            path: path.into(),
            path_key: path_key(path),
            sources: vec!["rekordbox_db".into()],
            playlists,
            cues: 0,
            rating: 0,
            date_added: added.into(),
            size: 10,
            sha256: "x".into(),
        }
    }

    #[test]
    fn copy_suffixes_are_recognised() {
        assert!(has_copy_suffix("/m/1-02 Airacobra-1.aiff"));
        assert!(has_copy_suffix("/m/Song (2).mp3"));
        assert!(has_copy_suffix("/m/Song copy.mp3"));
        assert!(!has_copy_suffix("/m/1-02 Airacobra.aiff"));
        assert!(!has_copy_suffix("/m/Artist - Title.mp3"));
        assert!(!has_copy_suffix("/m/Song (Original Mix).mp3"));
    }

    #[test]
    fn keeper_prefers_plain_name_then_more_data_then_earlier() {
        let a = file("/m/A.aiff", 0, "2025-07-06");
        let b = file("/m/A-1.aiff", 5, "2025-01-01");
        assert_eq!(pick_keeper(&[b.clone(), a.clone()]), 1); // suffix loses even with more data
        let c = file("/m/C.aiff", 3, "2025-05-01");
        let d = file("/m/D.aiff", 1, "2025-01-01");
        assert_eq!(pick_keeper(&[d.clone(), c.clone()]), 1); // more playlists
        let e = file("/m/E.aiff", 1, "2025-09-01");
        assert_eq!(pick_keeper(&[e, d]), 1); // earlier added
    }

    #[test]
    fn identical_files_group_and_different_ones_dont() {
        let dir = std::env::temp_dir().join(format!("oc-dup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = |n: &str, c: &[u8]| {
            let p = dir.join(n);
            std::fs::write(&p, c).unwrap();
            p.to_string_lossy().to_string()
        };
        let a = w("a.aiff", b"same bytes");
        let b = w("a-1.aiff", b"same bytes");
        let c = w("c.aiff", b"other byte"); // same size, different content
        let d = w("d.aiff", b"unique, longer");
        let mut files = vec![
            file(&a, 0, ""),
            file(&b, 0, ""),
            file(&c, 0, ""),
            file(&d, 0, ""),
            file(&dir.join("gone.aiff").to_string_lossy(), 0, ""),
            file(&dir.join("._a.aiff").to_string_lossy(), 0, ""),
        ];
        for f in &mut files {
            f.size = 0;
            f.sha256.clear();
        }
        let stop = AtomicBool::new(false);
        let run = hash_files(&mut files, &HashMap::new(), &stop, |_, _| {});
        assert!(!run.stopped);
        assert_eq!(run.fresh.len(), 3); // a, b, c (d has a unique size)
        let g = groups(files);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].files.len(), 2);
        assert_eq!(g[0].files[g[0].keep].path, a); // no "-1"
        // A second run with the cache reads nothing.
        let cache: HashMap<_, _> = run
            .fresh
            .iter()
            .map(|h| (h.path_key.clone(), h.clone()))
            .collect();
        let mut again = vec![file(&a, 0, ""), file(&b, 0, "")];
        let run2 = hash_files(&mut again, &cache, &stop, |_, _| {});
        assert!(run2.fresh.is_empty());
        assert_eq!(groups(again).len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod remove_tests {
    use super::*;
    use crate::model::{ParsedLibrary, SourceKind, Track};

    fn track(loc: &str) -> Track {
        Track {
            title: loc.into(),
            artist: "A".into(),
            location: loc.into(),
            duration_ms: Some(200_000.0),
            ..Default::default()
        }
    }

    fn lib_with(kind: SourceKind, name: &str, locs: &[&str]) -> ParsedLibrary {
        let _ = (kind, name);
        ParsedLibrary {
            tracks: locs
                .iter()
                .enumerate()
                .map(|(i, l)| (i.to_string(), track(l)))
                .collect(),
            ..Default::default()
        }
    }

    fn count(lib: &Library, sql: &str) -> i64 {
        lib.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn extra_entry_folds_into_keeper_and_repoints_when_keeper_missing() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(
            &[
                track("/m/a.aiff"),
                track("/m/a-1.aiff"),
                track("/m/b-1.aiff"),
            ],
            None,
        )
        .unwrap();
        // a-1 carries a rating and a tag; keeper a has none.
        lib.conn
            .execute(
                "UPDATE tracks SET rating = 4 WHERE location = '/m/a-1.aiff'",
                [],
            )
            .unwrap();
        let tag = lib.create_tag("peak").unwrap();
        lib.conn
            .execute(
                "INSERT INTO track_tags (path_key, tag_id) VALUES ('/m/a-1.aiff', ?1)",
                [tag.id],
            )
            .unwrap();
        let r = lib
            .remove_duplicates_in_own(&[
                DupRemoval {
                    keep_path: "/m/a.aiff".into(),
                    remove_paths: vec!["/m/a-1.aiff".into()],
                },
                // keeper not in OpenCrate: the entry is pointed at it
                DupRemoval {
                    keep_path: "/m/b.aiff".into(),
                    remove_paths: vec!["/m/b-1.aiff".into()],
                },
            ])
            .unwrap();
        assert_eq!((r.entries_removed, r.entries_repointed), (1, 1));
        assert_eq!(r.unused.len(), 2);
        assert_eq!(count(&lib, "SELECT COUNT(*) FROM tracks"), 2);
        assert_eq!(
            count(
                &lib,
                "SELECT rating FROM tracks WHERE location = '/m/a.aiff'"
            ),
            4
        );
        assert_eq!(
            count(
                &lib,
                "SELECT COUNT(*) FROM track_tags WHERE path_key = '/m/a.aiff'"
            ),
            1
        );
        assert_eq!(
            count(
                &lib,
                "SELECT COUNT(*) FROM tracks WHERE location = '/m/b.aiff'"
            ),
            1
        );
        let _ = lib_with(SourceKind::OpenCrate, "x", &[]);
    }

    #[test]
    fn a_file_another_library_lists_stays() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.own_add(&[track("/m/a.aiff"), track("/m/a-1.aiff")], None)
            .unwrap();
        let other = lib_with(SourceKind::EngineDj, "e", &["/m/a-1.aiff"]);
        lib.import(SourceKind::EngineDj, "/e", "e", &other, None)
            .unwrap();
        let r = lib
            .remove_duplicates_in_own(&[DupRemoval {
                keep_path: "/m/a.aiff".into(),
                remove_paths: vec!["/m/a-1.aiff".into()],
            }])
            .unwrap();
        assert!(r.unused.is_empty());
        assert_eq!(r.still_listed, vec!["/m/a-1.aiff".to_string()]);
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use crate::model::Track;

    #[test]
    fn snapshot_restores_and_signature_tracks_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let t = |l: &str| Track {
            title: l.into(),
            artist: "A".into(),
            location: l.into(),
            ..Default::default()
        };
        lib.own_add(&[t("/m/a.aiff"), t("/m/a-1.aiff")], None)
            .unwrap();
        let snap = dir.path().join("before.db");
        lib.snapshot_to(&snap).unwrap();
        let before = lib.removal_signature().unwrap();
        lib.remove_duplicates_in_own(&[DupRemoval {
            keep_path: "/m/a.aiff".into(),
            remove_paths: vec!["/m/a-1.aiff".into()],
        }])
        .unwrap();
        let after = lib.removal_signature().unwrap();
        assert_ne!(before, after);
        assert_eq!(after, lib.removal_signature().unwrap()); // stable
        lib.restore_snapshot(&snap).unwrap();
        assert_eq!(lib.removal_signature().unwrap(), before);
    }
}
