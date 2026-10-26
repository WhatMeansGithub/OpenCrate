//! Telling which tracks are the same song, by content and not by file name.
//!
//! Stick exports rename and shorten files, Rekordbox and Engine DJ keep their
//! own copies, and a library can hold one song several times. So a track is
//! recognised by what's in it: the same file size and length (the same
//! bytes), else the same artist, title and length. Import, merge and the
//! stick check all use this one matcher.
//!
//! File sizes are not exact: Rekordbox records a size that is often a few
//! hundred bytes off the file's real one (found 2026-10-26: 632 of 745
//! tracks), so a size within [`SIZE_TOLERANCE`] counts as the same file when
//! the artist, title and length agree too.
//!
//! Every answer says how sure it is. Only [`Certainty::Sure`] may be acted
//! on without asking; the rest is shown to the user.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::Result;
use crate::model::Track;

/// How far two sizes of the same file may be apart (bytes).
const SIZE_TOLERANCE: u64 = 16 * 1024;

/// Lengths of the same song differ a little between apps (MP3 delay, rounding).
const LENGTH_TOLERANCE_MS: f64 = 2000.0;

/// How sure a match is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// Only the title is alike (and only one track fits): shown, never applied.
    Unsure,
    /// The same artist, title and length but a clearly different file size:
    /// the same recording, re-tagged or encoded again. Confirm before applying.
    Likely,
    /// The same file: at the same place, or the same size (give or take
    /// [`SIZE_TOLERANCE`], see above) and length with the same artist and
    /// title. Confirm the bytes with [`same_audio`] when the files are at hand.
    Sure,
}

/// The tracks that are the same song as a given one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub certainty: Certainty,
    /// Indexes into the indexed list, never empty. More than one means the
    /// list holds that song several times.
    pub indexes: Vec<usize>,
}

/// Lowercase letters and digits only: "Ak-One" and "AK ONE" are alike.
fn plain(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfc()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Finds songs in a list of tracks.
pub struct SongIndex<'a> {
    tracks: Vec<&'a Track>,
    by_size: HashMap<u64, Vec<usize>>,
    by_place: HashMap<String, Vec<usize>>,
    by_name: HashMap<(String, String), Vec<usize>>,
    by_title: HashMap<String, Vec<usize>>,
}

impl<'a> SongIndex<'a> {
    pub fn new(tracks: impl IntoIterator<Item = &'a Track>) -> Self {
        let mut index = SongIndex {
            tracks: tracks.into_iter().collect(),
            by_size: HashMap::new(),
            by_place: HashMap::new(),
            by_name: HashMap::new(),
            by_title: HashMap::new(),
        };
        for (i, t) in index.tracks.iter().enumerate() {
            if let Some(size) = t.file_size_bytes.filter(|&s| s > 0) {
                index.by_size.entry(size).or_default().push(i);
            }
            if !t.location.is_empty() {
                index
                    .by_place
                    .entry(crate::sync::identity::path_key(&t.location))
                    .or_default()
                    .push(i);
            }
            let title = plain(&t.title);
            if !title.is_empty() {
                index
                    .by_name
                    .entry((plain(&t.artist), title.clone()))
                    .or_default()
                    .push(i);
                index.by_title.entry(title).or_default().push(i);
            }
        }
        index
    }

    fn close(&self, i: usize, t: &Track) -> bool {
        match (t.duration_ms, self.tracks[i].duration_ms) {
            (Some(a), Some(b)) => (a - b).abs() <= LENGTH_TOLERANCE_MS,
            _ => true,
        }
    }

    /// The song `t` is, if the list has it: the strongest way it matches.
    /// The very same file (same place) is always the song, whatever else a
    /// library says about it.
    pub fn find(&self, t: &Track) -> Option<Found> {
        let same_place = (!t.location.is_empty())
            .then(|| {
                self.by_place
                    .get(&crate::sync::identity::path_key(&t.location))
            })
            .flatten();
        let Some(same) = same_place else {
            return self.find_content(t);
        };
        let mut indexes = same.clone();
        if let Some(f) = self.find_content(t)
            && f.certainty == Certainty::Sure
        {
            for i in f.indexes {
                if !indexes.contains(&i) {
                    indexes.push(i);
                }
            }
        }
        indexes.sort_unstable();
        Some(Found {
            certainty: Certainty::Sure,
            indexes,
        })
    }

    /// The song `t` is by what's in it only (size, artist, title, length),
    /// not by where its file is.
    pub fn find_content(&self, t: &Track) -> Option<Found> {
        let fits = |c: Option<&Vec<usize>>| -> Vec<usize> {
            c.map(|v| v.iter().copied().filter(|&i| self.close(i, t)).collect())
                .unwrap_or_default()
        };
        let found = |certainty, indexes: Vec<usize>| {
            (!indexes.is_empty()).then_some(Found { certainty, indexes })
        };
        let title = plain(&t.title);
        if let Some(size) = t.file_size_bytes.filter(|&s| s > 0)
            && let Some(f) = found(Certainty::Sure, fits(self.by_size.get(&size)))
        {
            return Some(f);
        }
        if !title.is_empty() {
            let name = (plain(&t.artist), title.clone());
            let named = fits(self.by_name.get(&name));
            // The same recording; with a size that agrees it is the same file.
            let near = |i: &usize| match (t.file_size_bytes, self.tracks[*i].file_size_bytes) {
                (Some(a), Some(b)) => a.abs_diff(b) <= SIZE_TOLERANCE,
                _ => false,
            };
            let close: Vec<usize> = named.iter().copied().filter(near).collect();
            if let Some(f) = found(Certainty::Sure, close) {
                return Some(f);
            }
            if let Some(f) = found(Certainty::Likely, named) {
                return Some(f);
            }
            // A title alone proves little: only when exactly one track has it.
            let by_title = fits(self.by_title.get(&title));
            if by_title.len() == 1 {
                return found(Certainty::Unsure, by_title);
            }
        }
        None
    }

    /// For each track, the number of its song: tracks that are the same song
    /// (sure or likely matches; a title alone never joins) share a number,
    /// which is the lowest index of the song. Numbers are indexes into the
    /// indexed list.
    pub fn song_ids(&self) -> Vec<usize> {
        // Union-find over "this track found that one".
        let mut parent: Vec<usize> = (0..self.tracks.len()).collect();
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        for (i, t) in self.tracks.iter().enumerate() {
            // The same place, and the same song by content (a title alone
            // never joins).
            let mut related: Vec<usize> = self
                .by_place
                .get(&crate::sync::identity::path_key(&t.location))
                .filter(|_| !t.location.is_empty())
                .cloned()
                .unwrap_or_default();
            if let Some(f) = self.find_content(t)
                && f.certainty != Certainty::Unsure
            {
                related.extend(f.indexes);
            }
            for j in related {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
        (0..self.tracks.len())
            .map(|i| root(&mut parent, i))
            .collect()
    }

    /// Songs the list holds more than once: groups of indexes (each of two
    /// or more, in list order, groups ordered by their first index). Only
    /// sure and likely matches group; a title alone never does.
    pub fn duplicates(&self) -> Vec<Vec<usize>> {
        let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for (i, r) in self.song_ids().into_iter().enumerate() {
            groups.entry(r).or_default().push(i);
        }
        groups.into_values().filter(|g| g.len() > 1).collect()
    }
}

/// The bytes that are the music: an MP3 without its ID3 tags (so a re-tagged
/// copy is still the same audio); any other file whole.
fn audio_range(data: &[u8]) -> &[u8] {
    let mut start = 0;
    if data.len() >= 10 && &data[..3] == b"ID3" {
        let size = (usize::from(data[6] & 0x7f) << 21)
            | (usize::from(data[7] & 0x7f) << 14)
            | (usize::from(data[8] & 0x7f) << 7)
            | usize::from(data[9] & 0x7f);
        let footer = if data[5] & 0x10 != 0 { 10 } else { 0 };
        start = (10 + size + footer).min(data.len());
    }
    let mut end = data.len();
    if end >= start + 128 && &data[end - 128..end - 125] == b"TAG" {
        end -= 128;
    }
    &data[start..end]
}

/// A hash of a file's audio data (see [`audio_range`]).
pub fn audio_hash(path: &Path) -> Result<[u8; 32]> {
    let mut data = Vec::new();
    File::open(path)?.read_to_end(&mut data)?;
    Ok(Sha256::digest(audio_range(&data)).into())
}

/// Whether two files hold the same audio, tags aside.
pub fn same_audio(a: &Path, b: &Path) -> Result<bool> {
    Ok(audio_hash(a)? == audio_hash(b)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(artist: &str, title: &str, size: u64, secs: f64) -> Track {
        Track {
            artist: artist.into(),
            title: title.into(),
            file_size_bytes: Some(size),
            duration_ms: Some(secs * 1000.0),
            ..Default::default()
        }
    }

    #[test]
    fn the_same_size_and_length_is_the_same_file_whatever_it_is_called() {
        let lib = [track("A", "Angophora", 9_000_000, 300.0)];
        let index = SongIndex::new(lib.iter());
        let mut stick = track("", "ANGOPH~1", 9_000_000, 301.0);
        stick.location = "/Contents/x/ANGOPH~1.mp3".into();
        let f = index.find(&stick).unwrap();
        assert_eq!(f.certainty, Certainty::Sure);
        assert_eq!(f.indexes, vec![0]);
    }

    #[test]
    fn a_retagged_copy_is_likely_not_sure() {
        let lib = [track("DJ Ak-One", "Empire State", 8_000_000, 200.0)];
        let index = SongIndex::new(lib.iter());
        let f = index
            .find(&track("DJ AK ONE", "Empire State", 8_500_000, 200.5))
            .unwrap();
        assert_eq!(f.certainty, Certainty::Likely);
    }

    #[test]
    fn a_title_alone_is_only_a_hint_and_only_when_unique() {
        let lib = [
            track("A", "Intro", 1_000_000, 60.0),
            track("B", "Intro", 2_000_000, 61.0),
        ];
        let index = SongIndex::new(lib.iter());
        assert!(index.find(&track("C", "Intro", 3_000_000, 60.0)).is_none());
        let one = [track("A", "Intro", 1_000_000, 60.0)];
        let index = SongIndex::new(one.iter());
        let f = index.find(&track("C", "Intro", 3_000_000, 60.0)).unwrap();
        assert_eq!(f.certainty, Certainty::Unsure);
    }

    #[test]
    fn a_size_a_few_hundred_bytes_off_is_still_the_same_file() {
        // Rekordbox records sizes slightly off the real ones.
        let lib = [track("A", "Crayons", 105_672_158, 599.0)];
        let index = SongIndex::new(lib.iter());
        let f = index
            .find(&track("A", "Crayons", 105_672_900, 599.0))
            .unwrap();
        assert_eq!(f.certainty, Certainty::Sure);
        // A far bigger file is the same recording, not for certain.
        let f = index
            .find(&track("A", "Crayons", 105_672_158 + 5_000_000, 599.0))
            .unwrap();
        assert_eq!(f.certainty, Certainty::Likely);
    }

    #[test]
    fn the_same_place_is_the_same_file() {
        let mut a = track("A", "Intro", 1000, 60.0);
        a.location = "/Users/me/Music/Intro.mp3".into();
        let lib = [a];
        let index = SongIndex::new(lib.iter());
        // Other size, other tags, other length: the file is the same.
        let mut b = track("", "intro (rekordbox)", 1234, 61.5);
        b.location = "/users/me/music/intro.mp3".into();
        let f = index.find(&b).unwrap();
        assert_eq!(f.certainty, Certainty::Sure);
        assert_eq!(f.indexes, vec![0]);
    }

    #[test]
    fn a_different_length_is_a_different_song() {
        let lib = [track("A", "Intro", 1_000_000, 60.0)];
        let index = SongIndex::new(lib.iter());
        assert!(index.find(&track("A", "Intro", 1_000_000, 90.0)).is_none());
    }

    #[test]
    fn copies_of_one_song_group_and_other_songs_stay_out() {
        let lib = [
            track("A", "Angophora", 9_000_000, 300.0),
            track("B", "Other", 5_000_000, 200.0),
            track("A", "Angophora", 9_000_000, 300.0),
            track("A", "Angophora", 9_000_000, 300.0),
            track("C", "Intro", 1_000_000, 60.0),
            track("D", "Intro", 2_000_000, 61.0),
        ];
        let index = SongIndex::new(lib.iter());
        assert_eq!(index.duplicates(), vec![vec![0, 2, 3]]);
    }

    #[test]
    fn tags_are_not_part_of_the_audio() {
        let audio = [0xff, 0xfb, 0x90, 0x00, 1, 2, 3, 4];
        let mut tagged = b"ID3\x03\x00\x00\x00\x00\x00\x05hello".to_vec();
        tagged.extend_from_slice(&audio);
        let mut id3v1 = audio.to_vec();
        id3v1.extend_from_slice(b"TAG");
        id3v1.extend_from_slice(&[0; 125]);
        assert_eq!(audio_range(&tagged), &audio);
        assert_eq!(audio_range(&id3v1), &audio);
        assert_eq!(audio_range(&audio), &audio);
    }

    #[test]
    fn files_compare_by_their_audio() {
        let dir = std::env::temp_dir().join(format!("krate-songs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b, c) = (dir.join("a.mp3"), dir.join("b.mp3"), dir.join("c.mp3"));
        std::fs::write(&a, [0xff, 0xfb, 1, 2, 3]).unwrap();
        let mut tagged = b"ID3\x03\x00\x00\x00\x00\x00\x02hi".to_vec();
        tagged.extend_from_slice(&[0xff, 0xfb, 1, 2, 3]);
        std::fs::write(&b, tagged).unwrap();
        std::fs::write(&c, [0xff, 0xfb, 9, 9, 9]).unwrap();
        assert!(same_audio(&a, &b).unwrap());
        assert!(!same_audio(&a, &c).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }
}
