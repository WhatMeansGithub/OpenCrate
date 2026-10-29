//! Inspect embedded artwork images (format, size, encoding) without
//! decoding them. Used by Health checks, the player and, later, artwork
//! shrinking.

use std::path::Path;

use lofty::picture::PictureType;
use lofty::prelude::*;
use serde::Serialize;

/// The file's embedded cover (the front cover if it has several), or None.
/// Read-only.
pub fn embedded(path: &Path) -> Option<Vec<u8>> {
    use lofty::config::ParsingMode;
    // Tags only: skip measuring the audio, which can mean scanning the file.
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
    // One malformed frame (e.g. a year written "25-08-2017") makes lofty
    // reject the whole file; Relaxed skips it and still finds the cover.
    // Only for reading: the image is checked again when it's decoded.
    let file = read(ParsingMode::BestAttempt).or_else(|| read(ParsingMode::Relaxed))?;
    let pictures: Vec<_> = file.tags().iter().flat_map(|t| t.pictures()).collect();
    pictures
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.first())
        .map(|p| p.data().to_vec())
        .filter(|d| !d.is_empty())
}

/// A file's cover the way Engine DJ stores it: a 256×256 PNG (cropped to
/// fill the square) and the SHA-1 of those bytes (hex), as in the
/// `AlbumArt` rows Engine DJ writes. None without a readable cover.
pub fn engine_cover(path: &Path) -> Option<(String, Vec<u8>)> {
    engine_cover_sized(path, 256)
}

/// `engine_cover` at another size (`size` × `size` px).
pub fn engine_cover_sized(path: &Path, size: u32) -> Option<(String, Vec<u8>)> {
    use sha1::{Digest, Sha1};
    let data = embedded(path)?;
    let img = image::load_from_memory(&data).ok()?;
    let small = img.resize_to_fill(size, size, image::imageops::FilterType::Triangle);
    let mut png = Vec::new();
    small
        .to_rgb8()
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    let hash = Sha1::digest(&png)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Some((hash, png))
}

/// `engine_cover` kept on disk (`<dir>/<path hash>-<size and time hash>.png`,
/// `.none` for a file without a cover), so a player browsing a long list
/// doesn't make OpenCrate decode every cover again. Only a cache: deleting
/// it loses nothing. `None` also when the file can't be read.
pub fn engine_cover_cached(path: &Path, dir: &Path, size: u32) -> Option<Vec<u8>> {
    use sha2::{Digest, Sha256};
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let stem = format!(
        "{}-{size}-{}",
        hex(&Sha256::digest(path.to_string_lossy().as_bytes())[..10]),
        hex(&Sha256::digest(format!("{}:{modified}", meta.len()).as_bytes())[..4])
    );
    if dir.join(format!("{stem}.none")).is_file() {
        return None;
    }
    if let Ok(png) = std::fs::read(dir.join(format!("{stem}.png")))
        && !png.is_empty()
    {
        return Some(png);
    }
    let made = engine_cover_sized(path, size).map(|(_, png)| png);
    if std::fs::create_dir_all(dir).is_ok() {
        let (name, bytes) = match &made {
            Some(png) => (format!("{stem}.png"), png.as_slice()),
            None => (format!("{stem}.none"), &[][..]),
        };
        let tmp = dir.join(format!(".{name}.tmp"));
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join(name));
        }
    }
    made
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    Jpeg,
    Png,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageInfo {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    /// Progressive JPEG (some players can't decode these).
    pub progressive: bool,
    /// CMYK JPEG (print colour space; many decoders mishandle it).
    pub cmyk: bool,
}

/// Describe an image from its bytes. Unknown formats get zero dimensions.
pub fn inspect(data: &[u8]) -> ImageInfo {
    let mut info = ImageInfo {
        format: ImageFormat::Other,
        width: 0,
        height: 0,
        bytes: data.len(),
        progressive: false,
        cmyk: false,
    };
    if data.len() >= 24 && data.starts_with(b"\x89PNG\r\n\x1a\n") {
        info.format = ImageFormat::Png;
        info.width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        info.height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    } else if data.starts_with(&[0xFF, 0xD8]) {
        info.format = ImageFormat::Jpeg;
        // Walk JPEG segments to the frame header (SOFn).
        let mut i = 2;
        while i + 9 < data.len() {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
                info.progressive = matches!(marker, 0xC2 | 0xC6 | 0xCA | 0xCE);
                info.height = u32::from(u16::from_be_bytes([data[i + 5], data[i + 6]]));
                info.width = u32::from(u16::from_be_bytes([data[i + 7], data[i + 8]]));
                info.cmyk = data[i + 9] == 4;
                break;
            }
            if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                i += 2;
                continue;
            }
            let len = usize::from(u16::from_be_bytes([data[i + 2], data[i + 3]]));
            i += 2 + len.max(2);
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_png_and_jpeg_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(600u32.to_be_bytes());
        png.extend(500u32.to_be_bytes());
        let p = inspect(&png);
        assert_eq!((p.format, p.width, p.height), (ImageFormat::Png, 600, 500));

        // SOI, APP0 (len 4), SOF2 progressive 3 components 1000x800.
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC2, 0x00, 0x11, 0x08, 0x03,
            0x20, 0x03, 0xE8, 0x03, 0, 0, 0, 0,
        ];
        let j = inspect(&jpeg);
        assert_eq!(
            (j.format, j.width, j.height, j.progressive, j.cmyk),
            (ImageFormat::Jpeg, 1000, 800, true, false)
        );
    }

    /// An ID3v2.3 text frame (ISO-8859-1).
    fn id3_frame(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut f = id.to_vec();
        f.extend((body.len() as u32).to_be_bytes());
        f.extend([0, 0]);
        f.extend(body);
        f
    }

    #[test]
    fn finds_the_cover_despite_a_malformed_year() {
        // A real AIFF (on the developer's stick) had TYER "25-08-2017",
        // which made lofty reject the file, so its cover was never written.
        let mut png = Vec::new();
        image::RgbImage::new(4, 4)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut frames = id3_frame(b"TYER", b"\x0025-08-2017\x00");
        let mut apic = b"\x00image/png\x00\x03\x00".to_vec();
        apic.extend(&png);
        frames.extend(id3_frame(b"APIC", &apic));
        let mut id3 = b"ID3\x03\x00\x00".to_vec();
        let n = frames.len() as u32;
        id3.extend([
            (n >> 21) as u8 & 0x7f,
            (n >> 14) as u8 & 0x7f,
            (n >> 7) as u8 & 0x7f,
            n as u8 & 0x7f,
        ]);
        id3.extend(frames);
        if id3.len() % 2 == 1 {
            id3.push(0);
        }

        // COMM: 1 channel, 0 frames, 16-bit, 44100 Hz (80-bit float).
        let mut chunks = b"COMM\0\0\0\x12\0\x01\0\0\0\0\0\x10".to_vec();
        chunks.extend([0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]);
        chunks.extend(b"SSND\0\0\0\x08\0\0\0\0\0\0\0\0");
        chunks.extend(b"ID3 ");
        chunks.extend((id3.len() as u32).to_be_bytes());
        chunks.extend(id3);
        let mut aiff = b"FORM".to_vec();
        aiff.extend((chunks.len() as u32 + 4).to_be_bytes());
        aiff.extend(b"AIFF");
        aiff.extend(chunks);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad year.aiff");
        std::fs::write(&path, aiff).unwrap();
        assert_eq!(embedded(&path), Some(png));
        assert!(engine_cover(&path).is_some());
    }
}
