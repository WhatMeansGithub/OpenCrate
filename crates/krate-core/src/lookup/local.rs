//! Cover pictures that are already on this computer, found without any
//! network: other songs of the same album in the track's folder, a
//! `cover.jpg` next to it, and the covers Rekordbox and Engine DJ already
//! keep for the track. Everything here is read-only, and every failure
//! (unreadable folder, bad image, locked database) just means "no result".

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use lofty::prelude::*;
use rusqlite::{Connection, OpenFlags};
use unicode_normalization::UnicodeNormalization;

use super::Confidence;
use crate::Result;
use crate::audio::artwork;

/// One cover found locally.
#[derive(Debug, Clone)]
pub struct LocalArt {
    /// "folder" | "album" | "rekordbox" | "engine"
    pub source: &'static str,
    /// For the user, e.g. "cover.jpg in the track's folder".
    pub label: String,
    /// The picture bytes (JPEG or PNG).
    pub image: Vec<u8>,
    pub confidence: Confidence,
    /// Smaller than 500 px: usable, but a better one may be worth finding.
    pub low_resolution: bool,
}

const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "mp4", "wav", "aif", "aiff", "flac"];
const FOLDER_IMAGE_NAMES: &[&str] = &[
    "cover",
    "folder",
    "front",
    "album",
    "albumart",
    "albumartsmall",
    "artwork",
];
/// At most this many audio files of a folder are looked at.
const MAX_FILES: usize = 30;
const MIN_IMAGE_BYTES: u64 = 5 * 1024;
const MAX_IMAGE_BYTES: u64 = 15 * 1024 * 1024;
const MIN_FOLDER_IMAGE_PX: u32 = 300;
const GOOD_PX: u32 = 500;

/// Comparison key for paths: `/`-separated, lower case and Unicode NFC, so
/// macOS's decomposed (NFD) file names match composed ones.
fn key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase().nfc().collect()
}

/// Every local cover for the track at `location`, best source first.
/// `album_tag` is the track's album tag (may be empty). The indexes are
/// optional: pass them when Rekordbox / Engine DJ are set up.
pub fn find_local(
    location: &Path,
    album_tag: &str,
    rekordbox: Option<&RekordboxArtIndex>,
    engine: Option<&EngineArtIndex>,
) -> Vec<LocalArt> {
    let mut out = Vec::new();
    let album_tag = album_tag.trim();
    let siblings = sibling_audio_files(location);

    // 1. Another song of the same album that has a cover.
    if let Some(image) = album_cover(&siblings, album_tag) {
        out.push(LocalArt {
            source: "album",
            label: "another song of this album in the same folder".into(),
            low_resolution: px(&image) < GOOD_PX,
            image,
            confidence: Confidence::Exact,
        });
    }

    // 2. A cover.jpg-style file in the folder.
    if let Some((name, image)) = folder_image(location) {
        // One album when 2+ songs share the tag: the track itself plus
        // at least one sibling.
        let one_album = !album_tag.is_empty()
            && siblings
                .iter()
                .filter(|p| same_album_tag(p, album_tag))
                .count()
                >= 1;
        out.push(LocalArt {
            source: "folder",
            label: format!("{name} in the track's folder"),
            low_resolution: px(&image) < GOOD_PX,
            image,
            confidence: if one_album {
                Confidence::Exact
            } else {
                Confidence::Maybe
            },
        });
    }

    // 3. Rekordbox's own cover for this very file.
    if let Some(path) = rekordbox.and_then(|r| r.get(&location.to_string_lossy()))
        && let Some(image) = read_image(&path, 1)
    {
        out.push(LocalArt {
            source: "rekordbox",
            label: "the cover Rekordbox already has".into(),
            low_resolution: px(&image) < GOOD_PX,
            image,
            confidence: Confidence::Exact,
        });
    }

    // 4. Engine DJ's 256 px cover.
    if let Some(image) = engine.and_then(|e| e.get(&location.to_string_lossy())) {
        out.push(LocalArt {
            source: "engine",
            label: "the cover Engine DJ already has".into(),
            low_resolution: true,
            image,
            confidence: Confidence::Exact,
        });
    }
    out
}

/// The larger side of an image in pixels (0 if it isn't a JPEG/PNG).
fn px(image: &[u8]) -> u32 {
    let info = artwork::inspect(image);
    info.width.min(info.height)
}

/// Read an image file if its size is plausible and it looks like a
/// JPEG/PNG; `min_px` is the least pixels on the short side.
fn read_image(path: &Path, min_px: u32) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    if len == 0 || len > MAX_IMAGE_BYTES {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    (px(&data) >= min_px).then_some(data)
}

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

/// The other audio files in the track's folder (sorted, at most
/// `MAX_FILES`, not the track itself).
fn sibling_audio_files(location: &Path) -> Vec<PathBuf> {
    let Some(dir) = location.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    // `flatten()` skips entries that failed to read (an Iterator of
    // Results becomes an Iterator of the Ok values).
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_audio(p) && p != location && !is_apple_double(p))
        .collect();
    files.sort();
    files.truncate(MAX_FILES);
    files
}

/// macOS `._name` sidecar files are not audio.
fn is_apple_double(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("._"))
}

/// The album tag of a file (tags only, relaxed parsing), or None.
fn album_tag(path: &Path) -> Option<String> {
    use lofty::config::ParsingMode;
    let read = |mode| {
        lofty::probe::Probe::open(path)
            .ok()?
            .options(
                lofty::config::ParseOptions::new()
                    .read_properties(false)
                    .parsing_mode(mode),
            )
            .guess_file_type()
            .ok()?
            .read()
            .ok()
    };
    let file = read(ParsingMode::BestAttempt).or_else(|| read(ParsingMode::Relaxed))?;
    let tag = file.primary_tag().or_else(|| file.first_tag())?;
    tag.album().map(|a| a.trim().to_string())
}

fn same_album_tag(path: &Path, wanted: &str) -> bool {
    album_tag(path).is_some_and(|a| a.to_lowercase() == wanted.to_lowercase())
}

/// The embedded cover most of the same-album siblings share.
fn album_cover(siblings: &[PathBuf], album: &str) -> Option<Vec<u8>> {
    if album.is_empty() {
        return None;
    }
    // Each distinct cover with how many songs carry it.
    let mut covers: Vec<(Vec<u8>, usize)> = Vec::new();
    for path in siblings {
        if !same_album_tag(path, album) {
            continue;
        }
        let Some(image) = artwork::embedded(path) else {
            continue;
        };
        match covers.iter_mut().find(|(c, _)| *c == image) {
            Some((_, n)) => *n += 1,
            None => covers.push((image, 1)),
        }
        // Two songs agreeing is plenty: stop reading more files.
        if covers.iter().any(|(_, n)| *n >= 2) {
            break;
        }
    }
    // max_by_key keeps the last of equal counts; reverse so the first
    // (alphabetically earliest file) wins ties.
    covers
        .into_iter()
        .rev()
        .max_by_key(|(_, n)| *n)
        .map(|(c, _)| c)
}

/// A `cover.jpg`-style image in the track's folder (its file name and bytes).
fn folder_image(location: &Path) -> Option<(String, Vec<u8>)> {
    let dir = location.parent()?;
    let mut candidates: Vec<(usize, String, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?.to_string();
            let lower = name.to_lowercase();
            let (stem, ext) = lower.rsplit_once('.')?;
            if !matches!(ext, "jpg" | "jpeg" | "png") {
                return None;
            }
            // Earlier in the list = more likely the front cover.
            let rank = FOLDER_IMAGE_NAMES.iter().position(|n| *n == stem)?;
            let len = e.metadata().ok()?.len();
            (MIN_IMAGE_BYTES..=MAX_IMAGE_BYTES)
                .contains(&len)
                .then_some((rank, name, path))
        })
        .collect();
    candidates.sort();
    candidates
        .into_iter()
        .find_map(|(_, name, path)| read_image(&path, MIN_FOLDER_IMAGE_PX).map(|data| (name, data)))
}

// ---------------------------------------------------------------------------
// Rekordbox
// ---------------------------------------------------------------------------

/// Which cover file Rekordbox has for each track, read once from
/// `master.db` (so the encrypted database isn't reopened per track).
#[derive(Debug, Default)]
pub struct RekordboxArtIndex {
    /// Path key -> cover file inside the `share` folder.
    covers: HashMap<String, PathBuf>,
}

impl RekordboxArtIndex {
    /// `share_dir` is the `share` folder next to `master.db`
    /// (e.g. `~/Library/Pioneer/rekordbox/share`). Opens read-only.
    pub fn load(db_path: &Path, share_dir: &Path) -> Result<Self> {
        let conn = crate::convert::rekordbox_db::open(db_path, false)?;
        let mut stmt = conn.prepare(
            "SELECT FolderPath, ImagePath FROM djmdContent
              WHERE FolderPath IS NOT NULL AND ImagePath IS NOT NULL AND ImagePath <> ''",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut covers = HashMap::new();
        for row in rows {
            let (folder_path, image_path) = row?;
            // The stored value starts with '/', which would make `join`
            // replace the whole base path, so strip it.
            let rel = image_path.trim_start_matches(['/', '\\']);
            covers.insert(key(&folder_path), share_dir.join(rel));
        }
        Ok(Self { covers })
    }

    /// The cover file for the track at `location`, if Rekordbox has one.
    pub fn get(&self, location: &str) -> Option<PathBuf> {
        self.covers.get(&key(location)).cloned()
    }
}

// ---------------------------------------------------------------------------
// Engine DJ
// ---------------------------------------------------------------------------

/// Which `AlbumArt` row Engine DJ has for each track. The pictures
/// themselves are fetched one at a time (a short read-only open of
/// `m.db`), so the index stays small.
#[derive(Debug)]
pub struct EngineArtIndex {
    db_path: PathBuf,
    /// Path key -> AlbumArt id.
    art_ids: HashMap<String, i64>,
}

impl EngineArtIndex {
    /// `engine_dir` is the `Engine Library` folder. Opens read-only.
    pub fn load(engine_dir: &Path) -> Result<Self> {
        let db_path = crate::parsers::engine_dj::database_path(engine_dir);
        let conn = open_engine(&db_path)?;
        let mut stmt =
            conn.prepare("SELECT path, albumArtId FROM Track WHERE albumArtId IS NOT NULL")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut art_ids = HashMap::new();
        for row in rows {
            let (Some(relative), id) = row? else { continue };
            art_ids.insert(key(&resolve(engine_dir, &relative)), id);
        }
        Ok(Self { db_path, art_ids })
    }

    /// Engine's picture for the track at `location`; None when it has none
    /// (no row, or the empty "no artwork" row) or the database is busy.
    pub fn get(&self, location: &str) -> Option<Vec<u8>> {
        let id = *self.art_ids.get(&key(location))?;
        let conn = open_engine(&self.db_path).ok()?;
        let blob: Option<Vec<u8>> = conn
            .query_row("SELECT albumArt FROM AlbumArt WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .ok()?;
        blob.filter(|b| !b.is_empty() && px(b) > 0)
    }
}

fn open_engine(db_path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(3))?;
    Ok(conn)
}

/// Engine stores track paths relative to the library folder; join and
/// tidy `..` without touching the file system.
fn resolve(engine_dir: &Path, relative: &str) -> String {
    let mut out = PathBuf::new();
    for part in engine_dir.join(relative).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::jpeg::JpegEncoder;
    use image::{ExtendedColorType, RgbImage};
    use std::fs;
    use std::io::Cursor;

    /// A noisy JPEG (noise keeps the file above the 5 KB minimum).
    fn jpeg(side: u32, seed: u8) -> Vec<u8> {
        let mut img = RgbImage::new(side, side);
        for (x, y, p) in img.enumerate_pixels_mut() {
            let n = (x.wrapping_mul(7919) ^ y.wrapping_mul(104729)) as u8;
            *p = image::Rgb([seed, n, n.wrapping_add(seed)]);
        }
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut Cursor::new(&mut out), 90)
            .encode(img.as_raw(), side, side, ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    /// A FLAC with only STREAMINFO and an empty comment block.
    fn flac() -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        out.extend([0x00, 0, 0, 34]);
        out.extend(4096u16.to_be_bytes());
        out.extend(4096u16.to_be_bytes());
        out.extend([0; 6]);
        out.extend([0x0A, 0xC4, 0x42, 0xF0, 0, 0, 0, 0]);
        out.extend([0; 16]);
        out.extend([0x84, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend([0xFF, 0xF8].iter().cycle().take(2000));
        out
    }

    /// Write a FLAC with an album tag and (optionally) a cover.
    fn song(dir: &Path, name: &str, album: &str, cover: Option<&[u8]>) -> PathBuf {
        use lofty::config::WriteOptions;
        use lofty::picture::{MimeType, Picture, PictureType};
        use lofty::tag::{Tag, TagType};
        let path = dir.join(name);
        fs::write(&path, flac()).unwrap();
        let mut tag = Tag::new(TagType::VorbisComments);
        tag.set_album(album.to_string());
        if let Some(c) = cover {
            tag.push_picture(
                Picture::unchecked(c.to_vec())
                    .pic_type(PictureType::CoverFront)
                    .mime_type(MimeType::Jpeg)
                    .build(),
            );
        }
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        path
    }

    #[test]
    fn album_cover_from_a_sibling_song() {
        let dir = tempfile::tempdir().unwrap();
        let cover = jpeg(64, 10);
        let me = song(dir.path(), "a.flac", "Night Moves", None);
        song(dir.path(), "b.flac", "Night Moves", Some(&cover));
        song(dir.path(), "c.flac", "Other Album", Some(&jpeg(64, 99)));
        let found = find_local(&me, "Night Moves", None, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, "album");
        assert_eq!(found[0].confidence, Confidence::Exact);
        assert_eq!(found[0].image, cover);
        assert!(found[0].low_resolution);
        // No album tag: nothing to compare.
        assert!(find_local(&me, "", None, None).is_empty());
    }

    #[test]
    fn folder_image_is_exact_for_one_album_else_maybe() {
        let dir = tempfile::tempdir().unwrap();
        let me = song(dir.path(), "a.flac", "Night Moves", None);
        fs::write(dir.path().join("Cover.JPG"), jpeg(320, 5)).unwrap();
        // Too small an image and a wrong name are ignored.
        fs::write(dir.path().join("front.png"), b"junk").unwrap();
        fs::write(dir.path().join("holiday.jpg"), jpeg(320, 6)).unwrap();

        let found = find_local(&me, "Night Moves", None, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, "folder");
        assert_eq!(found[0].confidence, Confidence::Maybe); // only one song

        song(dir.path(), "b.flac", "Night Moves", None);
        let found = find_local(&me, "Night Moves", None, None);
        assert_eq!(found[0].confidence, Confidence::Exact);
        assert!(found[0].label.starts_with("Cover.JPG"));
    }

    #[test]
    fn small_folder_images_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let me = song(dir.path(), "a.flac", "X", None);
        fs::write(dir.path().join("cover.jpg"), jpeg(100, 5)).unwrap();
        assert!(find_local(&me, "X", None, None).is_empty());
    }

    #[test]
    fn engine_cover_from_a_fixture_database() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("Engine Library");
        fs::create_dir_all(lib.join("Database2")).unwrap();
        let conn = Connection::open(lib.join("Database2").join("m.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE Track (id INTEGER PRIMARY KEY, path TEXT, albumArtId INTEGER);
             CREATE TABLE AlbumArt (id INTEGER PRIMARY KEY, hash TEXT, albumArt BLOB);
             INSERT INTO AlbumArt (id, hash, albumArt) VALUES (1, NULL, NULL);",
        )
        .unwrap();
        let png = {
            let mut out = Vec::new();
            image::RgbaImage::new(256, 256)
                .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        conn.execute("INSERT INTO AlbumArt VALUES (2, 'h', ?1)", [&png])
            .unwrap();
        conn.execute_batch(
            "INSERT INTO Track VALUES (1, '../Music/a.mp3', 2);
             INSERT INTO Track VALUES (2, '../Music/b.mp3', 1);",
        )
        .unwrap();
        drop(conn);

        let index = EngineArtIndex::load(&lib).unwrap();
        let a = dir.path().join("Music").join("a.mp3");
        let b = dir.path().join("Music").join("b.mp3");
        assert_eq!(index.get(&a.to_string_lossy()), Some(png.clone()));
        assert_eq!(index.get(&b.to_string_lossy()), None); // empty row
        let found = find_local(&a, "", None, Some(&index));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, "engine");
        assert!(found[0].low_resolution);
    }

    /// Manual: `KRATE_MASTER_DB=/path/to/master.db KRATE_SHARE_DIR=/path/to/share`
    /// (copies of a real library, never the live one).
    #[test]
    #[ignore]
    fn rekordbox_index_reads_a_real_library() {
        let (Ok(db), Ok(share)) = (
            std::env::var("KRATE_MASTER_DB"),
            std::env::var("KRATE_SHARE_DIR"),
        ) else {
            return;
        };
        let index = RekordboxArtIndex::load(Path::new(&db), Path::new(&share)).unwrap();
        println!("{} tracks with Rekordbox art", index.covers.len());
        assert!(!index.covers.is_empty());
    }
}
