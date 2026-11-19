//! Writing embedded artwork: shrinking a cover to a small baseline JPEG and
//! putting it into an audio file as the front cover.
//!
//! Same safety pattern as `tags::write_fields`: the edit happens on a hidden
//! copy next to the original, is read back and compared, and only then is the
//! copy renamed over the original. Audio data is never re-encoded; other
//! pictures and all other tag frames are kept (each format's own tag type is
//! used, so frames lofty doesn't know survive).

use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Seek};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, RgbImage};
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType};
use lofty::id3::v2::{Id3v2Tag, Id3v2Version};
use lofty::ogg::OggPictureStorage;
use lofty::picture::{MimeType, Picture, PictureInformation, PictureType};
use lofty::probe::Probe;

use super::artwork;
use crate::{Error, Result};

/// JPEG quality used for shrunk covers: small, and no visible loss at
/// player sizes.
const JPEG_QUALITY: u8 = 85;

fn art_error(e: impl std::error::Error) -> Error {
    // lofty's write errors say only "failed to write"; add the cause.
    match e.source() {
        Some(cause) => Error::Artwork(format!("{e}: {cause}")),
        None => Error::Artwork(e.to_string()),
    }
}

/// Decode `data` (JPEG or PNG), scale it down so its longer side is at most
/// `max_px` (never up), and encode it as a baseline (non-progressive) RGB
/// JPEG. Transparent areas are flattened onto white, as JPEG has no alpha.
pub fn shrink_cover(data: &[u8], max_px: u32) -> Result<Vec<u8>> {
    if max_px == 0 {
        return Err(Error::Artwork("the target size must be above 0".into()));
    }
    let mut img = image::load_from_memory(data).map_err(art_error)?;
    if img.width().max(img.height()) > max_px {
        // `resize` keeps the aspect ratio and fits inside max_px x max_px.
        img = img.resize(max_px, max_px, FilterType::Lanczos3);
    }

    // Blend each pixel with white by its alpha: out = c*a + 255*(1-a).
    let rgba = img.to_rgba8();
    let mut rgb = RgbImage::new(rgba.width(), rgba.height());
    for (src, dst) in rgba.pixels().zip(rgb.pixels_mut()) {
        let a = u32::from(src[3]);
        for i in 0..3 {
            // +127 rounds the integer division to nearest.
            dst[i] = ((u32::from(src[i]) * a + 255 * (255 - a) + 127) / 255) as u8;
        }
    }

    let mut out = Vec::new();
    // `JpegEncoder` always writes baseline JPEGs (it has no progressive mode).
    JpegEncoder::new_with_quality(&mut Cursor::new(&mut out), JPEG_QUALITY)
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(art_error)?;
    Ok(out)
}

/// Make `jpeg` the front cover of the file at `path` (added if missing).
/// Other pictures stay. On any failure the original is left untouched.
pub fn set_front_cover(path: &Path, jpeg: &[u8]) -> Result<()> {
    if jpeg.is_empty() {
        return Err(Error::Artwork("the cover image is empty".into()));
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    // A hidden temp file in the same folder, so the final rename is atomic.
    // If we return early, dropping `tmp` deletes it.
    let tmp = tempfile::Builder::new()
        .prefix(".krate-")
        .suffix(&ext)
        .tempfile_in(dir)?;
    fs::copy(path, tmp.path())?;

    {
        let mut file = OpenOptions::new().read(true).write(true).open(tmp.path())?;
        edit(&mut file, tmp.path(), jpeg)?;
        file.sync_all()?;
    }

    // Read the copy back through the same function the rest of the app uses.
    match artwork::embedded(tmp.path()) {
        Some(found) if found == jpeg => {}
        _ => {
            return Err(Error::Artwork(
                "the cover doesn't read back correctly after writing".into(),
            ));
        }
    }

    // Keep the original's permissions (temp files are created private).
    fs::set_permissions(tmp.path(), fs::metadata(path)?.permissions())?;
    tmp.persist(path).map_err(|e| Error::Io(e.error))?;
    Ok(())
}

/// The new front cover as a lofty `Picture`.
fn cover_picture(jpeg: &[u8]) -> Picture {
    Picture::unchecked(jpeg.to_vec())
        .pic_type(PictureType::CoverFront)
        .mime_type(MimeType::Jpeg)
        .build()
}

/// Replace the front cover in an ID3v2 tag, keeping its other pictures.
fn set_id3_cover(tag: &mut Id3v2Tag, jpeg: &[u8]) {
    // Some tools write invalid language codes that lofty refuses to save
    // back (the same repair the text writer does; the text is untouched).
    super::tags::repair_languages(tag);
    tag.remove_picture_type(PictureType::CoverFront);
    tag.insert_picture(cover_picture(jpeg));
}

fn edit(file: &mut File, path: &Path, jpeg: &[u8]) -> Result<()> {
    let file_type = Probe::open(path)
        .map_err(art_error)?
        .guess_file_type()?
        .file_type()
        .ok_or_else(|| Error::Unsupported("not a recognised audio file".into()))?;
    let options = ParseOptions::new();
    // As in tags.rs: v2.4 stays v2.4; v2.2/v2.3 (or a new tag) become v2.3.
    let write_for = |tag: Option<&Id3v2Tag>| {
        let keep_v24 = tag.is_some_and(|t| t.original_version() == Id3v2Version::V4);
        WriteOptions::default().use_id3v23(!keep_v24)
    };
    match file_type {
        FileType::Mpeg => {
            let mut f = lofty::mpeg::MpegFile::read_from(file, options).map_err(art_error)?;
            let write = write_for(f.id3v2());
            if f.id3v2().is_none() {
                f.set_id3v2(Id3v2Tag::new());
            }
            if let Some(tag) = f.id3v2_mut() {
                set_id3_cover(tag, jpeg);
            }
            f.save_to(file, write).map_err(art_error)?;
        }
        // WAV artwork lives only in the ID3 chunk; RIFF INFO has no pictures,
        // so an existing INFO list is left as it is.
        FileType::Wav => {
            let mut f = lofty::iff::wav::WavFile::read_from(file, options).map_err(art_error)?;
            let write = write_for(f.id3v2());
            if f.id3v2().is_none() {
                f.set_id3v2(Id3v2Tag::new());
            }
            if let Some(tag) = f.id3v2_mut() {
                set_id3_cover(tag, jpeg);
            }
            f.save_to(file, write).map_err(art_error)?;
        }
        FileType::Aiff => {
            let mut f = lofty::iff::aiff::AiffFile::read_from(file, options).map_err(art_error)?;
            let write = write_for(f.id3v2());
            if f.id3v2().is_none() {
                f.set_id3v2(Id3v2Tag::new());
            }
            if let Some(tag) = f.id3v2_mut() {
                set_id3_cover(tag, jpeg);
            }
            f.save_to(file, write).map_err(art_error)?;
        }
        FileType::Flac => {
            let mut f = lofty::flac::FlacFile::read_from(file, options).map_err(art_error)?;
            // FLAC keeps pictures in the file itself (PICTURE blocks).
            f.remove_picture_type(PictureType::CoverFront);
            // The PICTURE block repeats the image's size and colour depth.
            let size = artwork::inspect(jpeg);
            let info = PictureInformation {
                width: size.width,
                height: size.height,
                color_depth: 24,
                num_colors: 0,
            };
            f.insert_picture(cover_picture(jpeg), Some(info))
                .map_err(art_error)?;
            // lofty probes the file again when saving, from the current position.
            file.rewind()?;
            f.save_to(file, WriteOptions::default())
                .map_err(art_error)?;
        }
        FileType::Mp4 => {
            let mut f = lofty::mp4::Mp4File::read_from(file, options).map_err(art_error)?;
            if f.ilst().is_none() {
                f.set_ilst(lofty::mp4::Ilst::default());
            }
            if let Some(ilst) = f.ilst_mut() {
                // `covr` pictures have no type, so the cover is the whole atom.
                ilst.remove_pictures();
                ilst.insert_picture(cover_picture(jpeg));
            }
            // lofty probes the file again when saving, from the current position.
            file.rewind()?;
            f.save_to(file, WriteOptions::default())
                .map_err(art_error)?;
        }
        other => {
            return Err(Error::Unsupported(format!(
                "writing artwork to {other:?} files isn't supported"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_with_alpha(w: u32, h: u32) -> Vec<u8> {
        let mut img = image::RgbaImage::new(w, h);
        for p in img.pixels_mut() {
            *p = image::Rgba([200, 30, 30, 255]);
        }
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn tiny_jpeg(colour: u8) -> Vec<u8> {
        let mut out = Vec::new();
        let img = RgbImage::from_pixel(8, 8, image::Rgb([colour, 10, 10]));
        JpegEncoder::new_with_quality(&mut Cursor::new(&mut out), 90)
            .encode(img.as_raw(), 8, 8, ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    #[test]
    fn shrinks_to_a_baseline_jpeg_within_the_limit() {
        let small = shrink_cover(&png_with_alpha(400, 200), 100).unwrap();
        let info = artwork::inspect(&small);
        assert_eq!(info.format, artwork::ImageFormat::Jpeg);
        assert_eq!((info.width, info.height), (100, 50));
        assert!(!info.progressive && !info.cmyk);
    }

    #[test]
    fn never_upscales_and_flattens_alpha_onto_white() {
        let mut img = image::RgbaImage::new(20, 10); // fully transparent
        for p in img.pixels_mut() {
            *p = image::Rgba([0, 0, 0, 0]);
        }
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let out = shrink_cover(&png, 500).unwrap();
        let info = artwork::inspect(&out);
        assert_eq!((info.width, info.height), (20, 10));
        let px = image::load_from_memory(&out).unwrap().to_rgb8();
        assert!(px.get_pixel(5, 5).0.iter().all(|&c| c > 245));
    }

    #[test]
    fn rejects_garbage_and_zero_size() {
        assert!(shrink_cover(b"not an image", 100).is_err());
        assert!(shrink_cover(&png_with_alpha(4, 4), 0).is_err());
    }

    /// An MP3: a few MPEG frames, no tag.
    fn mp3() -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..6 {
            let mut f = vec![0x55u8; 417];
            f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            out.extend(f);
        }
        out
    }

    /// A FLAC with only a STREAMINFO block (44.1 kHz, stereo, 16-bit).
    fn flac() -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        out.extend([0x00, 0, 0, 34]); // STREAMINFO, 34 bytes
        out.extend(4096u16.to_be_bytes()); // min block size
        out.extend(4096u16.to_be_bytes()); // max block size
        out.extend([0; 6]); // min/max frame size
        // 20 bits rate 44100, 3 bits channels-1, 5 bits bps-1, 36 bits samples
        out.extend([0x0A, 0xC4, 0x42, 0xF0, 0, 0, 0, 0]);
        out.extend([0; 16]); // MD5
        // An empty VORBIS_COMMENT block (last), as real files have one.
        out.extend([0x84, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0]);
        // Some stand-in audio frames after the metadata.
        out.extend([0xFF, 0xF8].iter().cycle().take(2000));
        out
    }

    /// An AIFF with an ID3 chunk holding the given frames' bytes.
    fn aiff() -> Vec<u8> {
        let mut chunks = b"COMM\0\0\0\x12\0\x01\0\0\0\0\0\x10".to_vec();
        chunks.extend([0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]);
        chunks.extend(b"SSND\0\0\0\x08\0\0\0\0\0\0\0\0");
        let mut aiff = b"FORM".to_vec();
        aiff.extend((chunks.len() as u32 + 4).to_be_bytes());
        aiff.extend(b"AIFF");
        aiff.extend(chunks);
        aiff
    }

    /// A minimal 8-bit mono WAV with no samples.
    fn wav() -> Vec<u8> {
        let mut fmt = b"fmt \x10\0\0\0\x01\0\x01\0".to_vec();
        fmt.extend(44100u32.to_be_bytes().iter().rev()); // little-endian rate
        fmt.extend(44100u32.to_le_bytes()); // byte rate
        fmt.extend([1, 0, 8, 0]);
        let mut body = b"WAVE".to_vec();
        body.extend(fmt);
        body.extend(b"data\x04\0\0\0\0\0\0\0");
        let mut out = b"RIFF".to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    fn round_trip(name: &str, bytes: Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();

        let first = tiny_jpeg(200);
        set_front_cover(&path, &first).unwrap();
        assert_eq!(artwork::embedded(&path), Some(first));

        // Replacing works, and no temp files are left behind.
        let second = tiny_jpeg(50);
        set_front_cover(&path, &second).unwrap();
        assert_eq!(artwork::embedded(&path), Some(second));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn sets_the_cover_in_mp3() {
        round_trip("a.mp3", mp3());
    }

    #[test]
    fn sets_the_cover_in_flac() {
        round_trip("a.flac", flac());
    }

    #[test]
    fn sets_the_cover_in_aiff() {
        round_trip("a.aiff", aiff());
    }

    #[test]
    fn sets_the_cover_in_wav() {
        round_trip("a.wav", wav());
    }

    #[test]
    fn keeps_other_pictures_and_leaves_bad_files_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.flac");
        fs::write(&path, flac()).unwrap();
        // Add a back cover by hand first.
        {
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            let mut f = lofty::flac::FlacFile::read_from(&mut file, ParseOptions::new()).unwrap();
            let back = Picture::unchecked(tiny_jpeg(100))
                .pic_type(PictureType::CoverBack)
                .mime_type(MimeType::Jpeg)
                .build();
            f.insert_picture(back, None).unwrap();
            file.rewind().unwrap();
            f.save_to(&mut file, WriteOptions::default()).unwrap();
        }
        set_front_cover(&path, &tiny_jpeg(200)).unwrap();
        let mut file = File::open(&path).unwrap();
        let f = lofty::flac::FlacFile::read_from(&mut file, ParseOptions::new()).unwrap();
        let types: Vec<_> = f.pictures().iter().map(|(p, _)| p.pic_type()).collect();
        assert!(types.contains(&PictureType::CoverBack));
        assert!(types.contains(&PictureType::CoverFront));

        // Not audio: error, original unchanged, no temp file left.
        let junk = dir.path().join("junk.mp3");
        fs::write(&junk, b"hello").unwrap();
        assert!(set_front_cover(&junk, &tiny_jpeg(1)).is_err());
        assert_eq!(fs::read(&junk).unwrap(), b"hello");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}

/// Try the writer on a real file: `KRATE_ART_FILE=/path/to/copy.aiff cargo test
/// -p krate-core --lib real_file -- --ignored --nocapture` (use a COPY).
#[cfg(test)]
mod real_file {
    use super::*;

    #[test]
    #[ignore = "needs KRATE_ART_FILE"]
    fn real_file() {
        let path = std::env::var("KRATE_ART_FILE").expect("KRATE_ART_FILE");
        let img = image::RgbImage::from_pixel(64, 64, image::Rgb([200, 30, 30]));
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        let r = set_front_cover(Path::new(&path), &jpeg);
        println!("result: {r:?}");
        r.unwrap();
    }
}
