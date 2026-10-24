//! Small album art thumbnails kept on disk, so the track list and the
//! decks don't have to open every audio file and decode its full-size
//! cover again each time OpenCrate starts.
//!
//! The window makes the thumbnails (it already decodes images); this module
//! only stores and finds them. File names:
//! `<path hash>-<version hash>-<size>.jpg`, where the version hash covers
//! the audio file's size and modification time, so a changed file (e.g. new
//! artwork from Tidy) gets a new thumbnail. `.none` marks a file without
//! artwork. Everything here is only a cache: deleting it loses nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::Result;

/// Thumbnails are small JPEGs; anything bigger isn't one of ours.
pub const MAX_THUMB_BYTES: usize = 512 * 1024;

/// What the cache knows about a file's artwork at one size.
#[derive(Debug, Clone, PartialEq)]
pub enum Cached {
    /// A thumbnail (JPEG bytes).
    Image(Vec<u8>),
    /// The file has no artwork.
    NoArtwork,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize)]
pub struct CacheStats {
    pub files: usize,
    pub bytes: u64,
}

pub struct ArtworkCache {
    dir: PathBuf,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The part of a file name that identifies the audio file.
fn path_part(location: &str) -> String {
    hex(&Sha256::digest(location.as_bytes())[..10])
}

impl ArtworkCache {
    pub fn new(dir: PathBuf) -> Self {
        ArtworkCache { dir }
    }

    /// The file name stem for `location` at `size` px, or None if the audio
    /// file can't be read (missing: nothing to cache).
    fn stem(location: &str, size: u32) -> Option<String> {
        let meta = fs::metadata(location).ok()?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let version = Sha256::digest(format!("{}:{modified}", meta.len()).as_bytes());
        Some(format!(
            "{}-{}-{size}",
            path_part(location),
            hex(&version[..4])
        ))
    }

    pub fn get(&self, location: &str, size: u32) -> Option<Cached> {
        let stem = Self::stem(location, size)?;
        if self.dir.join(format!("{stem}.none")).is_file() {
            return Some(Cached::NoArtwork);
        }
        fs::read(self.dir.join(format!("{stem}.jpg")))
            .ok()
            .filter(|b| !b.is_empty())
            .map(Cached::Image)
    }

    /// Store a thumbnail (empty `jpeg` = the file has no artwork). Written
    /// to a temporary file and renamed, so a crash never leaves half a file.
    pub fn put(&self, location: &str, size: u32, jpeg: &[u8]) -> Result<()> {
        let Some(stem) = Self::stem(location, size) else {
            return Ok(()); // the audio file is gone: nothing to cache
        };
        let is_jpeg = jpeg.starts_with(&[0xFF, 0xD8]) && jpeg.len() <= MAX_THUMB_BYTES;
        if !jpeg.is_empty() && !is_jpeg {
            return Err(crate::Error::Unsupported(
                "not a thumbnail (expected a small JPEG)".into(),
            ));
        }
        fs::create_dir_all(&self.dir)?;
        let name = if jpeg.is_empty() {
            format!("{stem}.none")
        } else {
            format!("{stem}.jpg")
        };
        let tmp = self.dir.join(format!(".{name}.tmp"));
        fs::write(&tmp, jpeg)?;
        fs::rename(&tmp, self.dir.join(name))?;
        Ok(())
    }

    /// Remove the thumbnails of these audio files (all sizes and versions).
    /// Returns how many cache files were deleted.
    pub fn remove(&self, locations: &[String]) -> Result<usize> {
        let prefixes: std::collections::HashSet<String> =
            locations.iter().map(|l| path_part(l)).collect();
        self.remove_where(|name| name.split('-').next().is_some_and(|p| prefixes.contains(p)))
    }

    /// Empty the cache. Returns how many files were deleted.
    pub fn clear(&self) -> Result<usize> {
        self.remove_where(|_| true)
    }

    fn remove_where(&self, keep_not: impl Fn(&str) -> bool) -> Result<usize> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Ok(0);
        };
        let mut n = 0;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if ours(&name) && keep_not(&name) && fs::remove_file(e.path()).is_ok() {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Space used per audio file: bytes keyed by the file-name prefix
    /// [`ArtworkCache::usage_of`] looks up. One pass over the folder.
    pub fn usage(&self) -> std::collections::HashMap<String, u64> {
        let mut out = std::collections::HashMap::new();
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !ours(&name) {
                    continue;
                }
                if let Some(prefix) = name.split('-').next() {
                    *out.entry(prefix.to_string()).or_default() +=
                        e.metadata().map_or(0, |m| m.len());
                }
            }
        }
        out
    }

    /// Bytes the cache holds for these audio files, from [`ArtworkCache::usage`].
    pub fn usage_of(usage: &std::collections::HashMap<String, u64>, locations: &[String]) -> u64 {
        locations
            .iter()
            .filter_map(|l| usage.get(&path_part(l)))
            .sum()
    }

    pub fn stats(&self) -> CacheStats {
        let mut s = CacheStats::default();
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for e in entries.flatten() {
                if ours(&e.file_name().to_string_lossy()) {
                    s.files += 1;
                    s.bytes += e.metadata().map_or(0, |m| m.len());
                }
            }
        }
        s
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// Only ever touch files this cache made.
fn ours(name: &str) -> bool {
    !name.starts_with('.') && (name.ends_with(".jpg") || name.ends_with(".none"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_finds_and_clears_thumbnails() {
        let tmp = tempfile::tempdir().unwrap();
        let audio = tmp.path().join("a.mp3");
        fs::write(&audio, b"audio").unwrap();
        let other = tmp.path().join("b.mp3");
        fs::write(&other, b"audio").unwrap();
        let (a, b) = (
            audio.to_string_lossy().into_owned(),
            other.to_string_lossy().into_owned(),
        );
        let cache = ArtworkCache::new(tmp.path().join("cache"));
        assert_eq!(cache.get(&a, 48), None);

        let jpeg = [0xFF, 0xD8, 1, 2, 3];
        cache.put(&a, 48, &jpeg).unwrap();
        cache.put(&a, 360, &jpeg).unwrap();
        cache.put(&b, 48, &[]).unwrap();
        assert_eq!(cache.get(&a, 48), Some(Cached::Image(jpeg.to_vec())));
        assert_eq!(cache.get(&b, 48), Some(Cached::NoArtwork));
        assert!(cache.put(&a, 48, b"not a jpeg").is_err());
        assert_eq!(cache.stats().files, 3);

        // A changed audio file doesn't get the old thumbnail.
        fs::write(&audio, b"audio with new artwork").unwrap();
        assert_eq!(cache.get(&a, 48), None);

        // Space per file: a's two thumbnails (5 bytes each), b's marker.
        let usage = cache.usage();
        assert_eq!(ArtworkCache::usage_of(&usage, std::slice::from_ref(&a)), 10);
        assert_eq!(ArtworkCache::usage_of(&usage, &[a.clone(), b.clone()]), 10);

        // Removing a file's thumbnails takes every size and version.
        assert_eq!(cache.remove(std::slice::from_ref(&a)).unwrap(), 2);
        assert_eq!(cache.get(&b, 48), Some(Cached::NoArtwork));
        // Files that aren't ours are never touched.
        fs::write(cache.dir().join("notes.txt"), b"x").unwrap();
        assert_eq!(cache.clear().unwrap(), 1);
        assert!(cache.dir().join("notes.txt").is_file());
        assert_eq!(cache.stats(), CacheStats::default());
    }
}
