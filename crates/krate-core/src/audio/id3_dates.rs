//! Broken dates in ID3v2 tags.
//!
//! lofty reads a date frame (TDRC/TYER and the other timestamp frames) with
//! its timestamp parser, and a value it can't parse, such as a year written
//! "25-08-2017", makes it reject the *whole* file. Rekordbox then shows
//! odd years (25), Krate can't read the file's cover and Tidy can't write
//! its tags. This module finds such frames by reading the tag's bytes
//! itself, and repairs them in place for the tag writer (`audio::tags`).
//!
//! The repair keeps every byte count the same: the frame's text becomes
//! the year it contains (e.g. "2017"), padded with zero bytes to its old
//! length, so no frame, tag, chunk or file size changes. The writer then
//! reads the file normally and writes the tag cleanly.
//!
//! Handles ID3v2.3/2.4 tags at the start of MP3s and in the `ID3 ` chunk
//! of AIFF and WAV files. Tags using unsynchronisation and compressed or
//! encrypted frames are left alone (their bytes can't be patched in place).

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use lofty::config::ParsingMode;
use lofty::tag::items::Timestamp;

use crate::Result;

/// The frames lofty reads as timestamps (v2.3 names are upgraded first).
const DATE_FRAMES: [&str; 7] = ["TDRC", "TYER", "TDOR", "TORY", "TDRL", "TDEN", "TDTG"];

/// A date frame lofty can't use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadDate {
    /// The frame, e.g. "TYER".
    pub frame: String,
    /// Its text as written, e.g. "25-08-2017".
    pub text: String,
    /// The year found in the text, if any (it becomes the frame's value).
    pub year: Option<u16>,
    /// Where the frame's body starts in the file, and its length.
    offset: u64,
    len: usize,
}

impl BadDate {
    /// True for the recording date (what apps show as the year).
    pub fn is_year(&self) -> bool {
        matches!(self.frame.as_str(), "TDRC" | "TYER")
    }
}

/// The broken date frames in `path`'s ID3v2 tag. Read-only; files without
/// such a tag (FLAC, M4A, ...) have none.
pub fn bad_dates(path: &Path) -> Result<Vec<BadDate>> {
    let mut file = File::open(path)?;
    let Some(tag_start) = find_tag(&mut file)? else {
        return Ok(Vec::new());
    };
    read_frames(&mut file, tag_start)
}

/// Rewrite every broken date frame in `path` as described in the module
/// docs. Returns what was repaired. Meant for the tag writer's temporary
/// copy, never the user's file directly.
pub fn repair(path: &Path) -> Result<Vec<BadDate>> {
    let bad = bad_dates(path)?;
    if bad.is_empty() {
        return Ok(bad);
    }
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    for b in &bad {
        file.seek(SeekFrom::Start(b.offset))?;
        let mut body = vec![0u8; b.len];
        file.read_exact(&mut body)?;
        let patched = patched_body(&body, b.year);
        file.seek(SeekFrom::Start(b.offset))?;
        file.write_all(&patched)?;
    }
    file.sync_all()?;
    Ok(bad)
}

/// The frame body with its text replaced by `year` (or nothing), padded
/// with zeros to the same length. The encoding byte stays.
fn patched_body(body: &[u8], year: Option<u16>) -> Vec<u8> {
    let mut out = vec![body[0]];
    if let Some(y) = year {
        let digits = y.to_string();
        match body[0] {
            // UTF-16 with a byte order mark: keep the file's own BOM.
            1 => {
                let little = body.get(1..3) != Some(&[0xFE, 0xFF][..]);
                out.extend(if little { [0xFF, 0xFE] } else { [0xFE, 0xFF] });
                for u in digits.encode_utf16() {
                    out.extend(if little {
                        u.to_le_bytes()
                    } else {
                        u.to_be_bytes()
                    });
                }
            }
            2 => digits
                .encode_utf16()
                .for_each(|u| out.extend(u.to_be_bytes())),
            _ => out.extend(digits.as_bytes()),
        }
    }
    out.resize(body.len(), 0);
    out
}

/// The offset of the ID3v2 tag ("ID3" header) in the file, if it has one.
fn find_tag(file: &mut File) -> Result<Option<u64>> {
    let mut head = [0u8; 12];
    let n = read_up_to(file, &mut head)?;
    if n >= 3 && &head[..3] == b"ID3" {
        return Ok(Some(0));
    }
    if n < 12 {
        return Ok(None);
    }
    // AIFF (big-endian chunk sizes) or WAV (little-endian).
    let big_endian = match (&head[..4], &head[8..12]) {
        (b"FORM", b"AIFF" | b"AIFC") => true,
        (b"RIFF", b"WAVE") => false,
        _ => return Ok(None),
    };
    let len = file.metadata()?.len();
    let mut pos = 12u64;
    while pos + 8 <= len {
        file.seek(SeekFrom::Start(pos))?;
        let mut chunk = [0u8; 8];
        file.read_exact(&mut chunk)?;
        let size = [chunk[4], chunk[5], chunk[6], chunk[7]];
        let size = if big_endian {
            u32::from_be_bytes(size)
        } else {
            u32::from_le_bytes(size)
        } as u64;
        if chunk[..4].eq_ignore_ascii_case(b"ID3 ") {
            return Ok(Some(pos + 8));
        }
        pos += 8 + size + (size & 1);
    }
    Ok(None)
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn syncsafe(b: &[u8]) -> usize {
    b.iter().fold(0, |acc, &x| (acc << 7) | (x & 0x7F) as usize)
}

fn read_frames(file: &mut File, tag_start: u64) -> Result<Vec<BadDate>> {
    file.seek(SeekFrom::Start(tag_start))?;
    let mut header = [0u8; 10];
    if read_up_to(file, &mut header)? < 10 || &header[..3] != b"ID3" {
        return Ok(Vec::new());
    }
    let version = header[3];
    let flags = header[5];
    // v2.2 has 3-letter frames (and is rewritten as v2.3 by any tag edit);
    // unsynchronised tags can't be patched byte for byte.
    if !(version == 3 || version == 4) || flags & 0x80 != 0 {
        return Ok(Vec::new());
    }
    let mut tag = vec![0u8; syncsafe(&header[6..10])];
    let got = read_up_to(file, &mut tag)?;
    tag.truncate(got);

    let mut pos = 0;
    if flags & 0x40 != 0 {
        // Extended header: v2.3 gives its size without these 4 bytes,
        // v2.4 (syncsafe) including them.
        let Some(size) = tag.get(0..4) else {
            return Ok(Vec::new());
        };
        pos = if version == 3 {
            4 + u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize
        } else {
            syncsafe(size)
        };
    }

    let mut out = Vec::new();
    while pos + 10 <= tag.len() {
        let id = &tag[pos..pos + 4];
        if !id
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            break; // padding, or the end of what we can read
        }
        let size = if version == 4 {
            syncsafe(&tag[pos + 4..pos + 8])
        } else {
            u32::from_be_bytes([tag[pos + 4], tag[pos + 5], tag[pos + 6], tag[pos + 7]]) as usize
        };
        let format_flags = tag[pos + 9];
        let body_start = pos + 10;
        let Some(body) = tag.get(body_start..body_start + size) else {
            break;
        };
        // Compressed, encrypted, grouped (v2.3) or unsynchronised /
        // length-prefixed (v2.4) frames: their bytes aren't plain text.
        let plain = if version == 3 {
            format_flags & 0xE0 == 0
        } else {
            format_flags & 0x4F == 0
        };
        let id = String::from_utf8_lossy(id).into_owned();
        if plain && DATE_FRAMES.contains(&id.as_str()) && !body.is_empty() {
            let text = decode(body);
            let readable = Timestamp::parse(&mut text.as_bytes(), ParsingMode::BestAttempt)
                .is_ok_and(|t| t.is_some());
            if !text.trim().is_empty() && !readable {
                out.push(BadDate {
                    frame: id,
                    year: year_in(&text),
                    text,
                    offset: tag_start + 10 + body_start as u64,
                    len: size,
                });
            }
        }
        pos = body_start + size;
    }
    Ok(out)
}

/// A text frame body's first value (after the encoding byte).
fn decode(body: &[u8]) -> String {
    let bytes = &body[1..];
    let utf16 = |little: bool, b: &[u8]| {
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if little {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    let text = match body[0] {
        0 => bytes.iter().map(|&b| b as char).collect(),
        1 => match bytes.get(..2) {
            Some([0xFF, 0xFE]) => utf16(true, &bytes[2..]),
            Some([0xFE, 0xFF]) => utf16(false, &bytes[2..]),
            _ => utf16(true, bytes),
        },
        2 => utf16(false, bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    text.split('\0').next().unwrap_or_default().to_string()
}

/// A plausible four-digit year in the text ("25-08-2017" → 2017).
fn year_in(text: &str) -> Option<u16> {
    let digits: Vec<char> = text.chars().collect();
    digits
        .split(|c| !c.is_ascii_digit())
        .filter(|run| run.len() == 4)
        .filter_map(|run| run.iter().collect::<String>().parse::<u16>().ok())
        .find(|y| (1900..=2100).contains(y))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An ID3v2.3 frame.
    pub(crate) fn frame(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut f = id.to_vec();
        f.extend((body.len() as u32).to_be_bytes());
        f.extend([0, 0]);
        f.extend(body);
        f
    }

    /// An ID3v2.3 tag holding `frames`, with some padding.
    pub(crate) fn tag(frames: &[Vec<u8>]) -> Vec<u8> {
        let mut body: Vec<u8> = frames.concat();
        body.extend([0u8; 16]);
        let n = body.len() as u32;
        let mut t = b"ID3\x03\x00\x00".to_vec();
        t.extend([
            (n >> 21) as u8 & 0x7F,
            (n >> 14) as u8 & 0x7F,
            (n >> 7) as u8 & 0x7F,
            n as u8 & 0x7F,
        ]);
        t.extend(body);
        t
    }

    /// An MP3: `tag`, then a few MPEG frames.
    pub(crate) fn mp3(tag: Vec<u8>) -> Vec<u8> {
        let mut out = tag;
        for _ in 0..6 {
            let mut f = vec![0x55u8; 417];
            f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            out.extend(f);
        }
        out
    }

    /// An AIFF with silence and `tag` in its `ID3 ` chunk.
    pub(crate) fn aiff(mut tag: Vec<u8>) -> Vec<u8> {
        if tag.len() % 2 == 1 {
            tag.push(0);
        }
        // COMM: 1 channel, 4 frames, 16-bit, 44100 Hz (80-bit float).
        let mut chunks = b"COMM\0\0\0\x12\0\x01\0\0\0\x04\0\x10".to_vec();
        chunks.extend([0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]);
        chunks.extend(b"SSND\0\0\0\x10\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0");
        chunks.extend(b"ID3 ");
        chunks.extend((tag.len() as u32).to_be_bytes());
        chunks.extend(tag);
        let mut out = b"FORM".to_vec();
        out.extend((chunks.len() as u32 + 4).to_be_bytes());
        out.extend(b"AIFF");
        out.extend(chunks);
        out
    }

    fn utf16_body(text: &str) -> Vec<u8> {
        let mut b = vec![1, 0xFF, 0xFE];
        text.encode_utf16().for_each(|u| b.extend(u.to_le_bytes()));
        b.extend([0, 0]);
        b
    }

    #[test]
    fn finds_and_repairs_a_day_first_year_in_an_aiff() {
        let original = aiff(tag(&[
            frame(b"TIT2", b"\x00Lovelee Dae"),
            frame(b"TYER", b"\x0025-08-2017\x00"),
        ]));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.aiff");
        std::fs::write(&path, &original).unwrap();
        assert!(lofty::read_from_path(&path).is_err());

        let bad = bad_dates(&path).unwrap();
        assert_eq!(bad.len(), 1);
        assert_eq!(
            (bad[0].frame.as_str(), bad[0].text.as_str(), bad[0].year),
            ("TYER", "25-08-2017", Some(2017))
        );
        assert!(bad[0].is_year());

        repair(&path).unwrap();
        let repaired = std::fs::read(&path).unwrap();
        assert_eq!(repaired.len(), original.len(), "sizes stay the same");
        let differing = original
            .iter()
            .zip(&repaired)
            .filter(|(a, b)| a != b)
            .count();
        assert!(differing <= 10, "only the date's bytes change");
        let tagged = lofty::read_from_path(&path).unwrap();
        use lofty::prelude::*;
        let t = tagged.primary_tag().unwrap();
        assert_eq!(t.date().map(|d| d.year), Some(2017));
        assert_eq!(t.title().as_deref(), Some("Lovelee Dae"));
        assert!(bad_dates(&path).unwrap().is_empty());
    }

    #[test]
    fn utf16_dates_and_dates_without_a_year() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp3");
        std::fs::write(
            &path,
            mp3(tag(&[
                frame(b"TYER", &utf16_body("08/25/2017")),
                frame(b"TORY", b"\x00sometime"),
                // Valid dates are left alone.
                frame(b"TDRL", b"\x002017-08-25"),
            ])),
        )
        .unwrap();
        let bad = bad_dates(&path).unwrap();
        assert_eq!(
            bad.iter()
                .map(|b| (b.frame.as_str(), b.text.as_str(), b.year))
                .collect::<Vec<_>>(),
            [
                ("TYER", "08/25/2017", Some(2017)),
                ("TORY", "sometime", None)
            ]
        );
        repair(&path).unwrap();
        assert!(bad_dates(&path).unwrap().is_empty());
        let tagged = lofty::read_from_path(&path).unwrap();
        use lofty::prelude::*;
        assert_eq!(
            tagged.primary_tag().unwrap().date().map(|d| d.year),
            Some(2017)
        );
    }

    #[test]
    fn files_without_id3_have_no_bad_dates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.flac");
        std::fs::write(&path, b"fLaC\0\0\0\0").unwrap();
        assert!(bad_dates(&path).unwrap().is_empty());
        assert_eq!(year_in("25-08-2017"), Some(2017));
        assert_eq!(year_in("17"), None);
        assert_eq!(year_in("12345"), None);
    }
}
