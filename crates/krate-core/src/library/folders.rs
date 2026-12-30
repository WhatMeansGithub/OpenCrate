//! The user's music folders: places on disk they browse inside OpenCrate, to
//! drag songs from there into playlists.
//!
//! Only the list of folders is stored (a setting in OpenCrate's database).
//! What's in a folder is read from the disk when it's opened, so it's always
//! current and costs nothing at startup. Everything here is read-only on the
//! user's files: removing a folder only takes it off the list.

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::Library;
use super::tags::path_key;
use crate::apps::same_path;
use crate::audio::import;
use crate::cloud::music::online_only;
use crate::model::SourceKind;
use crate::{Error, Result};

/// The setting that holds the list (JSON array of paths).
const SETTING: &str = "music_folders";

/// A folder the user added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MusicFolder {
    pub path: String,
    pub name: String,
    /// False when it isn't there now (e.g. its drive is unplugged).
    pub available: bool,
}

/// A folder inside a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubFolder {
    pub path: String,
    pub name: String,
}

/// A music file in a folder, as the file system describes it. Its tags are
/// read separately ([`read_tags`]), for the rows on screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FolderFile {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub size: u64,
    /// Unix time in seconds.
    pub modified: Option<i64>,
    /// Its content is in the cloud only (iCloud, Dropbox...): reading its
    /// tags would download it, so they aren't read.
    pub online_only: bool,
    /// The song's id in OpenCrate's own library, if it's there.
    pub track_id: Option<i64>,
}

/// What's in a folder (or what a search in it found), in no special order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub folders: Vec<SubFolder>,
    pub files: Vec<FolderFile>,
    /// A search stopped at its limit: there's more than this.
    pub truncated: bool,
}

/// A file's tags, for the folder view.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileTags {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub duration_ms: Option<f64>,
}

/// The last part of a path; the whole path for a drive's root (`D:\`).
fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// One entry of a folder, or `None` for what isn't shown: hidden files, links
/// (as when adding music) and files that aren't music.
enum Entry {
    Folder(SubFolder),
    File(FolderFile),
}

fn entry(e: &std::fs::DirEntry) -> Option<Entry> {
    let path = e.path();
    let name = name_of(&path);
    // `DirEntry::metadata` doesn't follow links.
    let meta = e.metadata().ok()?;
    if name.starts_with('.') || meta.file_type().is_symlink() {
        return None;
    }
    let location = path.to_string_lossy().into_owned();
    if meta.is_dir() {
        return Some(Entry::Folder(SubFolder {
            path: location,
            name,
        }));
    }
    import::is_music(&path).then(|| {
        Entry::File(FolderFile {
            path: location,
            name,
            kind: import::kind_name(&path),
            size: meta.len(),
            modified: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64),
            online_only: online_only(&meta),
            track_id: None,
        })
    })
}

/// The folders and music files directly in `dir`.
pub fn list(dir: &Path) -> Result<Listing> {
    let mut out = Listing::default();
    for e in std::fs::read_dir(dir)?.flatten() {
        match entry(&e) {
            Some(Entry::Folder(f)) => out.folders.push(f),
            Some(Entry::File(f)) => out.files.push(f),
            None => {}
        }
    }
    Ok(out)
}

/// Folders and music files anywhere inside `dir` with every word of `text` in
/// their name (any case). Gives up after `limit` hits, or when `stop` says so
/// (the user typed on). Folders inside that can't be read are skipped.
pub fn search(dir: &Path, text: &str, limit: usize, stop: &dyn Fn() -> bool) -> Result<Listing> {
    let key = path_key(text);
    let words: Vec<&str> = key.split_whitespace().collect();
    let hit = |name: &str| {
        let name = path_key(name);
        words.iter().all(|w| name.contains(w))
    };
    let mut out = Listing::default();
    // The folder itself must be readable; what's inside it may not be.
    let mut waiting = vec![std::fs::read_dir(dir)?];
    while let Some(entries) = waiting.pop() {
        for e in entries.flatten() {
            if stop() {
                return Ok(out);
            }
            if out.folders.len() + out.files.len() >= limit {
                out.truncated = true;
                return Ok(out);
            }
            match entry(&e) {
                Some(Entry::Folder(f)) => {
                    waiting.extend(std::fs::read_dir(&f.path));
                    if hit(&f.name) {
                        out.folders.push(f);
                    }
                }
                Some(Entry::File(f)) if hit(&f.name) => out.files.push(f),
                _ => {}
            }
        }
    }
    Ok(out)
}

/// The tags of these files. Files that are gone, or only in the cloud, are
/// left out.
pub fn read_tags(paths: &[String]) -> Vec<FileTags> {
    paths
        .iter()
        .filter(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !online_only(&m)))
        .map(|p| {
            let t = import::read_track(Path::new(p));
            FileTags {
                path: p.clone(),
                title: t.title,
                artist: t.artist,
                album: t.album,
                genre: t.genre,
                duration_ms: t.duration_ms,
            }
        })
        .collect()
}

impl Library {
    fn music_folder_paths(&self) -> Result<Vec<String>> {
        // A damaged entry just means there are none.
        Ok(self
            .setting(SETTING)?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }

    fn save_music_folders(&mut self, paths: &[String]) -> Result<()> {
        // A list of strings always serialises.
        let json = serde_json::Value::from(paths.to_vec()).to_string();
        self.set_setting(SETTING, &json)
    }

    /// Put folders on the list (ones already there stay as they are).
    pub fn add_music_folders(&mut self, paths: &[String]) -> Result<()> {
        let mut list = self.music_folder_paths()?;
        for p in paths {
            if !list.iter().any(|l| same_path(l, p)) {
                log::info!("music folder added: {p}");
                list.push(p.clone());
            }
        }
        self.save_music_folders(&list)
    }

    /// Take a folder off the list. The folder and its files aren't touched.
    pub fn remove_music_folder(&mut self, path: &str) -> Result<()> {
        let mut list = self.music_folder_paths()?;
        list.retain(|l| !same_path(l, path));
        log::info!("music folder taken off the list (files untouched): {path}");
        self.save_music_folders(&list)
    }

    /// The user's folders in the order they were added. Call
    /// [`check_available`] on the result without holding the library: asking
    /// a sleeping network drive can take a while.
    pub fn music_folders(&self) -> Result<Vec<MusicFolder>> {
        Ok(self
            .music_folder_paths()?
            .into_iter()
            .map(|path| MusicFolder {
                name: name_of(Path::new(&path)),
                available: true,
                path,
            })
            .collect())
    }

    /// `path`, if it is one of the user's folders or inside one: the window
    /// can only look into folders the user chose.
    pub fn in_music_folders(&self, path: &str) -> Result<PathBuf> {
        let wanted = PathBuf::from(path);
        let plain = !wanted.components().any(|c| c == Component::ParentDir);
        let inside = |root: &String| wanted.starts_with(root) || same_path(root, path);
        if plain && self.music_folder_paths()?.iter().any(inside) {
            Ok(wanted)
        } else {
            Err(Error::Unsupported(format!(
                "{path} isn't in one of your folders in OpenCrate"
            )))
        }
    }

    /// Fill in which of `files` are songs in OpenCrate's own library.
    pub fn mark_own_files(&self, files: &mut [FolderFile]) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id FROM tracks t JOIN sources s ON s.id = t.source_id
             WHERE s.kind = ?1 AND t.source_track_id = ?2",
        )?;
        for f in files {
            f.track_id = stmt
                .query_row(
                    params![SourceKind::OpenCrate.as_str(), path_key(&f.path)],
                    |r| r.get(0),
                )
                .optional()?;
        }
        Ok(())
    }
}

/// Note which folders are there right now.
pub fn check_available(folders: &mut [MusicFolder]) {
    for f in folders {
        f.available = Path::new(&f.path).is_dir();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("House/Deep")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join("One Song.mp3"), b"x").unwrap();
        std::fs::write(root.join("._One Song.mp3"), b"x").unwrap();
        std::fs::write(root.join("cover.jpg"), b"x").unwrap();
        std::fs::write(root.join("House/Deep/Late Song.FLAC"), b"xyz").unwrap();
        dir
    }

    fn names(l: &Listing) -> (Vec<&str>, Vec<&str>) {
        let mut a: Vec<_> = l.folders.iter().map(|f| f.name.as_str()).collect();
        let mut b: Vec<_> = l.files.iter().map(|f| f.name.as_str()).collect();
        a.sort();
        b.sort();
        (a, b)
    }

    #[test]
    fn a_folder_lists_its_folders_and_music_only() {
        let dir = folder();
        let l = list(dir.path()).unwrap();
        assert_eq!(names(&l), (vec!["House"], vec!["One Song.mp3"]));
        assert_eq!((l.files[0].size, l.files[0].kind.as_str()), (1, "MP3 File"));
        assert!(list(&dir.path().join("gone")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let dir = folder();
        // A link back up would make a search go round for ever.
        std::os::unix::fs::symlink(dir.path(), dir.path().join("House/loop")).unwrap();
        assert!(list(&dir.path().join("House")).unwrap().folders.len() == 1);
        let l = search(dir.path(), "song", 100, &|| false).unwrap();
        assert_eq!(l.files.len(), 2);
    }

    #[test]
    fn search_looks_in_all_folders_inside() {
        let dir = folder();
        let find = |text, limit| search(dir.path(), text, limit, &|| false).unwrap();
        assert_eq!(
            names(&find("song", 100)),
            (vec![], vec!["Late Song.FLAC", "One Song.mp3"])
        );
        // Every word counts, in any order and case.
        assert_eq!(
            names(&find("SONG late", 100)),
            (vec![], vec!["Late Song.FLAC"])
        );
        assert_eq!(names(&find("deep", 100)), (vec!["Deep"], vec![]));
        let some = find("song", 1);
        assert!(some.truncated && some.files.len() == 1);
        let stopped = search(dir.path(), "song", 100, &|| true).unwrap();
        assert!(stopped.files.is_empty());
    }

    #[test]
    fn tags_are_read_and_missing_files_left_out() {
        let dir = folder();
        let song = dir
            .path()
            .join("One Song.mp3")
            .to_string_lossy()
            .into_owned();
        let gone = dir.path().join("gone.mp3").to_string_lossy().into_owned();
        let tags = read_tags(&[song.clone(), gone]);
        assert_eq!(tags.len(), 1);
        assert_eq!((&tags[0].path, tags[0].title.as_str()), (&song, "One Song"));
    }

    #[test]
    fn the_list_is_kept_and_removing_leaves_the_files() {
        let dir = folder();
        let root = dir.path().to_string_lossy().into_owned();
        let mut lib = Library::open_in_memory().unwrap();
        assert!(lib.music_folders().unwrap().is_empty());
        let missing = format!("{root}/unplugged");
        lib.add_music_folders(&[root.clone(), missing.clone()])
            .unwrap();
        lib.add_music_folders(&[format!("{root}/")]).unwrap();
        let mut folders = lib.music_folders().unwrap();
        check_available(&mut folders);
        let shown: Vec<_> = folders
            .iter()
            .map(|f| (f.path.clone(), f.available))
            .collect();
        assert_eq!(shown, [(root.clone(), true), (missing.clone(), false)]);
        lib.remove_music_folder(&root).unwrap();
        assert_eq!(lib.music_folders().unwrap().len(), 1);
        assert!(dir.path().join("One Song.mp3").exists());
    }

    #[test]
    fn only_the_users_folders_can_be_opened() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.add_music_folders(&["/music/sets".into()]).unwrap();
        assert!(lib.in_music_folders("/music/sets").is_ok());
        assert!(lib.in_music_folders("/music/sets/2026").is_ok());
        for outside in ["/music", "/music/sets2", "/music/sets/../private", "/"] {
            assert!(lib.in_music_folders(outside).is_err(), "{outside}");
        }
    }

    #[test]
    fn songs_already_in_opencrate_are_marked() {
        let dir = folder();
        let mut lib = Library::open_in_memory().unwrap();
        let song = import::read_track(&dir.path().join("One Song.mp3"));
        let id = lib.own_add(&[song], None).unwrap().new_ids[0];
        let mut l = search(dir.path(), "song", 100, &|| false).unwrap();
        lib.mark_own_files(&mut l.files).unwrap();
        let ids: HashMap<_, _> = l
            .files
            .iter()
            .map(|f| (f.name.as_str(), f.track_id))
            .collect();
        assert_eq!(ids["One Song.mp3"], Some(id));
        assert_eq!(ids["Late Song.FLAC"], None);
    }
}
