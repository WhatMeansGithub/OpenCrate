//! Backups of individual audio files before OpenCrate changes their tags.
//!
//! Two modes:
//! - **Tags** (default): store every byte of the file *except* the audio
//!   payload (MP3 frames, WAV `data`, AIFF `SSND`, FLAC frames), plus a
//!   checksum of the payload. Restoring puts the stored bytes back around
//!   the (unchanged) payload, recreating the original file byte-for-byte.
//!   Small: a typical backup is the size of the tags and artwork.
//! - **Full**: a complete copy. Used when chosen in settings, and always for
//!   formats where tags and audio layout are intertwined (e.g. M4A).
//!
//! Restores verify the result against the original file's checksum before
//! replacing anything.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::write_atomically;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Tags,
    Full,
}

/// What was stored for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSnapshot {
    /// The audio file this is a backup of.
    pub original: PathBuf,
    pub original_size: u64,
    pub original_sha256: String,
    pub stored: Stored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Stored {
    /// Bytes before and after the audio payload, in `prefix`/`suffix` files.
    Tags {
        prefix: PathBuf,
        suffix: PathBuf,
        payload_len: u64,
        payload_sha256: String,
    },
    /// A full copy.
    Full { copy: PathBuf },
}

/// Back up `file` into `dir` (files named `<name>.prefix` etc.). Falls back
/// to a full copy when the format isn't understood.
pub fn snapshot(file: &Path, dir: &Path, name: &str, mode: Mode) -> Result<FileSnapshot> {
    fs::create_dir_all(dir)?;
    let bytes = fs::read(file)?;
    let original_sha256 = hex(&Sha256::digest(&bytes));
    let split = if mode == Mode::Tags {
        payload_range(&bytes)
    } else {
        None
    };
    let stored = match split {
        Some((start, end)) => {
            let prefix = dir.join(format!("{name}.prefix"));
            let suffix = dir.join(format!("{name}.suffix"));
            write_atomically(&prefix, &bytes[..start])?;
            write_atomically(&suffix, &bytes[end..])?;
            Stored::Tags {
                prefix,
                suffix,
                payload_len: (end - start) as u64,
                payload_sha256: hex(&Sha256::digest(&bytes[start..end])),
            }
        }
        None => {
            let copy = dir.join(format!("{name}.full"));
            write_atomically(&copy, &bytes)?;
            Stored::Full { copy }
        }
    };
    let snap = FileSnapshot {
        original: file.to_path_buf(),
        original_size: bytes.len() as u64,
        original_sha256,
        stored,
    };
    // Prove the backup can recreate the file before anything changes it.
    // A direct byte comparison is enough here (and much cheaper than
    // hashing again): the stored parts plus the payload must equal `bytes`.
    let reproduces = match &snap.stored {
        Stored::Full { copy } => fs::read(copy)? == bytes,
        Stored::Tags {
            prefix,
            suffix,
            payload_len,
            ..
        } => {
            let (p, s) = (fs::read(prefix)?, fs::read(suffix)?);
            p.len() as u64 + payload_len + s.len() as u64 == bytes.len() as u64
                && bytes.starts_with(&p)
                && bytes.ends_with(&s)
        }
    };
    if !reproduces {
        return Err(Error::BackupVerification(format!(
            "backup of {} doesn't reproduce it",
            file.display()
        )));
    }
    Ok(snap)
}

/// Put the file back exactly as it was when the snapshot was taken.
pub fn restore(snap: &FileSnapshot) -> Result<()> {
    let current = fs::read(&snap.original)?;
    let rebuilt = rebuild(snap, &current)?;
    if hex(&Sha256::digest(&rebuilt)) != snap.original_sha256 {
        return Err(Error::BackupVerification(format!(
            "restoring {} wouldn't reproduce the original; not changing it",
            snap.original.display()
        )));
    }
    write_atomically(&snap.original, &rebuilt)
}

/// The original file's bytes, using `current` (the file as it is now) for
/// the audio payload in tags mode.
fn rebuild(snap: &FileSnapshot, current: &[u8]) -> Result<Vec<u8>> {
    match &snap.stored {
        Stored::Full { copy } => Ok(fs::read(copy)?),
        Stored::Tags {
            prefix,
            suffix,
            payload_len,
            payload_sha256,
        } => {
            let (start, end) = payload_range(current).ok_or_else(|| {
                Error::BackupVerification(format!(
                    "can't find the audio in {}",
                    snap.original.display()
                ))
            })?;
            let payload = &current[start..end];
            if payload.len() as u64 != *payload_len
                || hex(&Sha256::digest(payload)) != *payload_sha256
            {
                return Err(Error::BackupVerification(format!(
                    "the audio in {} changed since the backup",
                    snap.original.display()
                )));
            }
            let mut out = fs::read(prefix)?;
            out.extend_from_slice(payload);
            out.extend(fs::read(suffix)?);
            Ok(out)
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Byte range of the audio payload, or `None` if the format isn't one we
/// can split safely.
pub fn payload_range(d: &[u8]) -> Option<(usize, usize)> {
    if d.len() >= 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WAVE" {
        return chunk_payload(d, false, b"data");
    }
    if d.len() >= 12 && &d[..4] == b"FORM" && (&d[8..12] == b"AIFF" || &d[8..12] == b"AIFC") {
        return chunk_payload(d, true, b"SSND");
    }
    if d.len() >= 4 && &d[..4] == b"fLaC" {
        return flac_payload(d);
    }
    mp3_payload(d)
}

/// The content of the first chunk named `id` in a RIFF (little-endian) or
/// IFF (big-endian) file.
fn chunk_payload(d: &[u8], big_endian: bool, id: &[u8; 4]) -> Option<(usize, usize)> {
    let mut i = 12;
    while i + 8 <= d.len() {
        let size_bytes: [u8; 4] = d[i + 4..i + 8].try_into().ok()?;
        let size = if big_endian {
            u32::from_be_bytes(size_bytes)
        } else {
            u32::from_le_bytes(size_bytes)
        } as usize;
        if &d[i..i + 4] == id {
            let end = (i + 8).checked_add(size)?;
            return (end <= d.len()).then_some((i + 8, end));
        }
        i = i.checked_add(8 + size + (size & 1))?;
    }
    None
}

/// FLAC: audio frames start after the last metadata block.
fn flac_payload(d: &[u8]) -> Option<(usize, usize)> {
    let mut i = 4;
    loop {
        let header = d.get(i..i + 4)?;
        let last = header[0] & 0x80 != 0;
        let len =
            (usize::from(header[1]) << 16) | (usize::from(header[2]) << 8) | usize::from(header[3]);
        i = i.checked_add(4 + len)?;
        if last {
            break;
        }
    }
    // An ID3v1 tag can trail the frames.
    let end = if d.len() >= 128 && &d[d.len() - 128..d.len() - 125] == b"TAG" {
        d.len() - 128
    } else {
        d.len()
    };
    (i < end).then_some((i, end))
}

/// MP3: audio sits between a leading ID3v2 tag and trailing ID3v1 / APE
/// tags.
fn mp3_payload(d: &[u8]) -> Option<(usize, usize)> {
    let mut start = 0;
    if d.len() >= 10 && &d[..3] == b"ID3" {
        let size = (usize::from(d[6]) << 21)
            | (usize::from(d[7]) << 14)
            | (usize::from(d[8]) << 7)
            | usize::from(d[9]);
        let footer = if d[5] & 0x10 != 0 { 10 } else { 0 };
        start = 10 + size + footer;
    }
    // Must actually look like MPEG audio from here.
    let sync = d.get(start..start + 2)?;
    if sync[0] != 0xFF || sync[1] & 0xE0 != 0xE0 {
        return None;
    }
    let mut end = d.len();
    if end >= 128 && &d[end - 128..end - 125] == b"TAG" {
        end -= 128;
    }
    // APEv2 footer: "APETAGEX", version, size (incl. footer), items, flags.
    if end >= 32 && &d[end - 32..end - 24] == b"APETAGEX" {
        let size = u32::from_le_bytes(d[end - 20..end - 16].try_into().ok()?) as usize;
        let flags = u32::from_le_bytes(d[end - 12..end - 8].try_into().ok()?);
        let header = if flags & 0x8000_0000 != 0 { 32 } else { 0 };
        end = end.checked_sub(size + header)?;
    }
    (start < end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(tag: &[u8]) -> Vec<u8> {
        let mut data = b"WAVEfmt \x10\0\0\0".to_vec();
        data.extend([1, 0, 2, 0, 0x44, 0xAC, 0, 0, 0x10, 0xB1, 2, 0, 4, 0, 16, 0]);
        data.extend(b"data\x08\0\0\0audio123");
        data.extend(b"id3 ");
        data.extend((tag.len() as u32).to_le_bytes());
        data.extend(tag);
        if tag.len() % 2 == 1 {
            data.push(0);
        }
        let mut out = b"RIFF".to_vec();
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn tags_backup_restores_byte_for_byte_after_tag_change() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("song.wav");
        let original = wav(b"OLD TAGS");
        fs::write(&file, &original).unwrap();

        let snap = snapshot(&file, &tmp.path().join("bk"), "0", Mode::Tags).unwrap();
        assert!(matches!(snap.stored, Stored::Tags { .. }));

        // Simulate a tag edit that changes the file's length.
        fs::write(&file, wav(b"NEW, LONGER TAGS")).unwrap();
        restore(&snap).unwrap();
        assert_eq!(fs::read(&file).unwrap(), original);
    }

    #[test]
    fn refuses_restore_when_audio_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("song.wav");
        fs::write(&file, wav(b"TAGS")).unwrap();
        let snap = snapshot(&file, &tmp.path().join("bk"), "0", Mode::Tags).unwrap();
        let mut changed = wav(b"TAGS");
        let pos = changed.windows(8).position(|w| w == b"audio123").unwrap();
        changed[pos] = b'X';
        fs::write(&file, &changed).unwrap();
        assert!(matches!(restore(&snap), Err(Error::BackupVerification(_))));
        assert_eq!(fs::read(&file).unwrap(), changed, "file left untouched");
    }

    #[test]
    fn unknown_format_falls_back_to_full_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("song.m4a");
        fs::write(&file, b"\0\0\0\x20ftypM4A something").unwrap();
        let snap = snapshot(&file, &tmp.path().join("bk"), "0", Mode::Tags).unwrap();
        assert!(matches!(snap.stored, Stored::Full { .. }));
        fs::write(&file, b"changed").unwrap();
        restore(&snap).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"\0\0\0\x20ftypM4A something");
    }

    #[test]
    fn mp3_payload_skips_id3v2_and_id3v1() {
        let mut d = b"ID3\x03\0\0\0\0\0\x04TAGS".to_vec();
        d.extend([0xFF, 0xFB, 0x90, 0x00, 1, 2, 3]);
        d.extend(b"TAG");
        d.extend(vec![0u8; 125]);
        let (s, e) = payload_range(&d).unwrap();
        assert_eq!(&d[s..e], &[0xFF, 0xFB, 0x90, 0x00, 1, 2, 3]);
    }
}
