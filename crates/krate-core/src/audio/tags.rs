//! Writing text tags into audio files.
//!
//! Only the requested fields are touched, through each format's own tag
//! type (ID3v2 for MP3/WAV/AIFF, Vorbis comments for FLAC, `ilst` atoms for
//! M4A). Going through a format-neutral tag would drop frames it doesn't
//! know - including other DJ apps' cue/beatgrid data stored in tags.
//!
//! The file is edited as a copy next to the original, re-read to verify,
//! then atomically renamed over the original. ID3v2 keeps its version:
//! v2.4 stays v2.4 (v2.3 has no place for some v2.4 frames, e.g. release
//! date, so downgrading would lose data); v2.3 and old v2.2 tags are
//! written as v2.3, which every player reads.
//!
//! A year change first repairs the file's broken dates (`id3_dates`), which
//! otherwise make lofty refuse the whole file.

use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::path::Path;

use lofty::TextEncoding;
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType};
use lofty::id3::v2::{Frame, FrameId, Id3v2Tag, TextInformationFrame, TimestampFrame};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::ItemKey;
use lofty::tag::items::Timestamp;

use super::id3_dates;
use crate::cleanup::Field;
use crate::{Error, Result};

/// Set the given fields (an empty value removes the field) in `path`.
pub fn write_fields(path: &Path, changes: &[(Field, String)]) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    // A hidden temp file in the same folder, so the final rename is atomic.
    let tmp = tempfile::Builder::new()
        .prefix(".krate-")
        .suffix(&ext)
        .tempfile_in(dir)?;
    fs::copy(path, tmp.path())?;

    let repairs_dates = changes.iter().any(|(f, _)| *f == Field::Year);
    if repairs_dates {
        id3_dates::repair(tmp.path())?;
    }
    {
        let mut file = OpenOptions::new().read(true).write(true).open(tmp.path())?;
        if let Err(e) = edit(&mut file, tmp.path(), changes) {
            // Explain the commonest cause of "can't read this file".
            let bad = id3_dates::bad_dates(tmp.path()).unwrap_or_default();
            if let Some(b) = bad.first() {
                return Err(Error::Tags(format!(
                    "the file's date tag is broken ({:?}); tick \"Repair broken dates\" in Smart fixes to fix it",
                    b.text
                )));
            }
            return Err(e);
        }
        file.sync_all()?;
    }
    verify(tmp.path(), changes)?;
    if repairs_dates && !id3_dates::bad_dates(tmp.path())?.is_empty() {
        return Err(Error::Tags(
            "a broken date is still there after writing".into(),
        ));
    }

    // Keep the original's permissions (temp files are created private).
    fs::set_permissions(tmp.path(), fs::metadata(path)?.permissions())?;
    tmp.persist(path).map_err(|e| Error::Io(e.error))?;
    Ok(())
}

fn tag_error(e: impl std::fmt::Display) -> Error {
    Error::Tags(e.to_string())
}

fn edit(file: &mut File, path: &Path, changes: &[(Field, String)]) -> Result<()> {
    let file_type = Probe::open(path)
        .map_err(tag_error)?
        .guess_file_type()?
        .file_type()
        .ok_or_else(|| Error::Unsupported("not a recognised audio file".into()))?;
    let options = ParseOptions::new();
    // v2.4 stays v2.4; v2.2/v2.3 (or a new tag) are written as v2.3.
    let write_for = |tag: Option<&Id3v2Tag>| {
        let keep_v24 =
            tag.is_some_and(|t| t.original_version() == lofty::id3::v2::Id3v2Version::V4);
        WriteOptions::default().use_id3v23(!keep_v24)
    };
    let write = WriteOptions::default().use_id3v23(true);
    match file_type {
        FileType::Mpeg => {
            let mut f = lofty::mpeg::MpegFile::read_from(file, options).map_err(tag_error)?;
            let write = write_for(f.id3v2());
            if f.id3v2().is_none() {
                f.set_id3v2(Id3v2Tag::new());
            }
            apply_id3(f.id3v2_mut().expect("just set"), changes);
            f.save_to(file, write).map_err(tag_error)?;
        }
        FileType::Wav => {
            let mut f = lofty::iff::wav::WavFile::read_from(file, options).map_err(tag_error)?;
            let write = write_for(f.id3v2());
            if f.id3v2().is_none() {
                f.set_id3v2(Id3v2Tag::new());
            }
            apply_id3(f.id3v2_mut().expect("just set"), changes);
            // Rekordbox reads WAV tags only from RIFF INFO, ignoring ID3. So
            // keep an existing INFO list in step, and give a WAV without
            // one an INFO list copied from its (just updated) ID3 tag.
            if let Some(info) = f.riff_info_mut() {
                apply_accessor(info, changes);
            } else {
                let info = riff_info_from(f.id3v2().expect("just set"));
                if !info.is_empty() {
                    f.set_riff_info(info);
                }
            }
            f.save_to(file, write).map_err(tag_error)?;
        }
        FileType::Aiff => {
            let mut f = lofty::iff::aiff::AiffFile::read_from(file, options).map_err(tag_error)?;
            let write = write_for(f.id3v2());
            if f.id3v2().is_none() {
                f.set_id3v2(Id3v2Tag::new());
            }
            apply_id3(f.id3v2_mut().expect("just set"), changes);
            if let Some(text) = f.text_chunks_mut() {
                apply_accessor(text, changes);
            }
            f.save_to(file, write).map_err(tag_error)?;
        }
        FileType::Flac => {
            let mut f = lofty::flac::FlacFile::read_from(file, options).map_err(tag_error)?;
            if f.vorbis_comments().is_none() {
                f.set_vorbis_comments(lofty::ogg::tag::VorbisComments::default());
            }
            let vc = f.vorbis_comments_mut().expect("just set");
            apply_accessor(vc, changes);
            for (field, value) in changes {
                let key = match field {
                    Field::Label => "LABEL",
                    Field::Remixer => "REMIXER",
                    _ => continue,
                };
                let _ = vc.remove(key).count();
                if !value.is_empty() {
                    vc.insert(key.to_string(), value.clone());
                }
            }
            f.save_to(file, write).map_err(tag_error)?;
        }
        FileType::Mp4 => {
            let mut f = lofty::mp4::Mp4File::read_from(file, options).map_err(tag_error)?;
            if f.ilst().is_none() {
                f.set_ilst(lofty::mp4::Ilst::default());
            }
            let ilst = f.ilst_mut().expect("just set");
            apply_accessor(ilst, changes);
            for (field, value) in changes {
                let name = match field {
                    Field::Label => "LABEL",
                    Field::Remixer => "REMIXER",
                    _ => continue,
                };
                let ident = lofty::mp4::AtomIdent::Freeform {
                    mean: Cow::Borrowed("com.apple.iTunes"),
                    name: Cow::Borrowed(name),
                };
                let _ = ilst.remove(&ident).count();
                if !value.is_empty() {
                    ilst.insert(lofty::mp4::Atom::new(
                        lofty::mp4::AtomIdent::Freeform {
                            mean: Cow::Borrowed("com.apple.iTunes"),
                            name: Cow::Owned(name.to_string()),
                        },
                        lofty::mp4::AtomData::UTF8(value.clone()),
                    ));
                }
            }
            f.save_to(file, write).map_err(tag_error)?;
        }
        other => {
            return Err(Error::Unsupported(format!(
                "writing tags to {other:?} files isn't supported"
            )));
        }
    }
    Ok(())
}

/// The common fields, through lofty's `Accessor` trait (implemented by
/// every concrete tag type).
fn apply_accessor(tag: &mut impl Accessor, changes: &[(Field, String)]) {
    for (field, value) in changes {
        let v = value.clone();
        match (field, value.is_empty()) {
            (Field::Title, false) => tag.set_title(v),
            (Field::Title, true) => tag.remove_title(),
            (Field::Artist, false) => tag.set_artist(v),
            (Field::Artist, true) => tag.remove_artist(),
            (Field::Album, false) => tag.set_album(v),
            (Field::Album, true) => tag.remove_album(),
            (Field::Genre, false) => tag.set_genre(v),
            (Field::Genre, true) => tag.remove_genre(),
            (Field::Comment, false) => tag.set_comment(v),
            (Field::Comment, true) => tag.remove_comment(),
            // Label/remixer have no Accessor; handled per format.
            (Field::Label | Field::Remixer, _) => {}
            (Field::Year, _) => set_year(tag, value),
        }
    }
}

/// Make the tag's date say `year`. A date that already has that year is
/// kept as it is (with its month and day); an empty value changes nothing,
/// as the year change only ever repairs or corrects one.
fn set_year(tag: &mut impl Accessor, year: &str) {
    let Ok(year) = year.trim().parse::<u16>() else {
        return;
    };
    if tag.date().map(|d| d.year) != Some(year) {
        tag.set_date(Timestamp {
            year,
            ..Timestamp::default()
        });
    }
}

/// A RIFF INFO list with the common text fields of `id3`.
fn riff_info_from(id3: &Id3v2Tag) -> lofty::iff::wav::RiffInfoList {
    let mut info = lofty::iff::wav::RiffInfoList::default();
    // `title()` etc. return `Option<Cow<str>>`; `into_owned` gets a String.
    if let Some(v) = id3.title() {
        info.set_title(v.into_owned());
    }
    if let Some(v) = id3.artist() {
        info.set_artist(v.into_owned());
    }
    if let Some(v) = id3.album() {
        info.set_album(v.into_owned());
    }
    if let Some(v) = id3.genre() {
        info.set_genre(v.into_owned());
    }
    if let Some(v) = id3.comment() {
        info.set_comment(v.into_owned());
    }
    if let Some(v) = id3.date() {
        info.set_date(v);
    }
    info
}

fn apply_id3(tag: &mut Id3v2Tag, changes: &[(Field, String)]) {
    repair_languages(tag);
    let (years, others): (Vec<_>, Vec<_>) = changes
        .iter()
        .cloned()
        .partition(|(f, _)| *f == Field::Year);
    apply_accessor(tag, &others);
    for (_, value) in &years {
        set_id3_year(tag, value);
    }
    for (field, value) in changes {
        let id = match field {
            Field::Label => "TPUB",
            Field::Remixer => "TPE4",
            _ => continue,
        };
        let frame_id = FrameId::Valid(Cow::Borrowed(id));
        let _ = tag.remove(&frame_id).count();
        if !value.is_empty() {
            tag.insert(Frame::Text(TextInformationFrame::new(
                FrameId::Valid(Cow::Owned(id.to_string())),
                TextEncoding::UTF16,
                value.clone(),
            )));
        }
    }
}

/// Like [`set_year`], for ID3. lofty's own `set_date` stores TDRC as a
/// plain text frame, which its ID3v2.3 writer then drops; a timestamp
/// frame is written as TYER in v2.3 and TDRC in v2.4.
fn set_id3_year(tag: &mut Id3v2Tag, year: &str) {
    let Ok(year) = year.trim().parse::<u16>() else {
        return;
    };
    if tag.date().map(|d| d.year) == Some(year) {
        return;
    }
    let id = FrameId::Valid(Cow::Borrowed("TDRC"));
    let _ = tag.remove(&id).count();
    tag.insert(Frame::Timestamp(TimestampFrame::new(
        id,
        TextEncoding::Latin1,
        Timestamp {
            year,
            ..Timestamp::default()
        },
    )));
}

/// Comment and lyrics frames carry a 3-letter language code. Some tools
/// write three zero bytes there, which lofty refuses to write back, failing
/// the whole save. Replace invalid codes with "XXX", ID3's own code for
/// "unknown language"; the text itself is untouched.
pub(crate) fn repair_languages(tag: &mut Id3v2Tag) {
    let valid = |lang: &[u8; 3]| lang.iter().all(|b| b.is_ascii_alphabetic());
    tag.retain_mut(|frame| {
        match frame {
            Frame::Comment(c) if !valid(&c.language) => c.language = *b"XXX",
            Frame::UnsynchronizedText(u) if !valid(&u.language) => u.language = *b"XXX",
            _ => {}
        }
        true
    });
}

/// Re-read the edited copy and check every field has its new value.
fn verify(path: &Path, changes: &[(Field, String)]) -> Result<()> {
    let tagged = lofty::read_from_path(path).map_err(tag_error)?;
    let tag = tagged
        .primary_tag()
        .or_else(|| tagged.first_tag())
        .ok_or_else(|| Error::Tags("tags missing after writing".into()))?;
    for (field, expected) in changes {
        let actual: Option<Cow<'_, str>> = match field {
            Field::Title => tag.title(),
            Field::Artist => tag.artist(),
            Field::Album => tag.album(),
            Field::Genre => tag.genre(),
            Field::Comment => tag.comment(),
            // ID3's TPUB reads back as Publisher in lofty's generic view.
            Field::Label => tag
                .get_string(ItemKey::Label)
                .or_else(|| tag.get_string(ItemKey::Publisher))
                .map(Cow::Borrowed),
            Field::Remixer => tag.get_string(ItemKey::Remixer).map(Cow::Borrowed),
            // An empty year changes nothing (see `set_year`).
            Field::Year if expected.is_empty() => continue,
            Field::Year => tag.date().map(|d| Cow::Owned(d.year.to_string())),
        };
        let actual = actual.map(|c| c.into_owned()).unwrap_or_default();
        if actual != *expected {
            return Err(Error::Tags(format!(
                "after writing, {field:?} reads back as {actual:?} instead of {expected:?}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An MP3 whose ID3v2.3 COMM frame has an all-zero language code (as
    /// written by some converters), followed by a few MPEG frames.
    fn mp3_with_bad_comment_language() -> Vec<u8> {
        let mut comm = vec![0u8]; // Latin-1
        comm.extend([0, 0, 0]); // invalid language
        comm.push(0); // empty description
        comm.extend(b"a comment");
        let mut frame = b"COMM".to_vec();
        frame.extend((comm.len() as u32).to_be_bytes());
        frame.extend([0, 0]);
        frame.extend(&comm);
        let size = frame.len() as u32;
        let syncsafe = [
            (size >> 21) as u8 & 0x7F,
            (size >> 14) as u8 & 0x7F,
            (size >> 7) as u8 & 0x7F,
            size as u8 & 0x7F,
        ];
        let mut out = b"ID3\x03\x00\x00".to_vec();
        out.extend(syncsafe);
        out.extend(frame);
        for _ in 0..6 {
            let mut f = vec![0x55u8; 417];
            f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            out.extend(f);
        }
        out
    }

    #[test]
    fn writes_despite_invalid_comment_language_and_keeps_the_comment() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bad.mp3");
        fs::write(&path, mp3_with_bad_comment_language()).unwrap();
        write_fields(&path, &[(Field::Title, "New Title".into())]).unwrap();
        let tagged = lofty::read_from_path(&path).unwrap();
        let tag = tagged.primary_tag().unwrap();
        assert_eq!(tag.title().as_deref(), Some("New Title"));
        assert_eq!(tag.comment().as_deref(), Some("a comment"));
    }

    /// A tiny PCM WAV with no tags.
    fn bare_wav() -> Vec<u8> {
        let data = vec![0u8; 4410 * 4];
        let mut fmt = Vec::new();
        fmt.extend(1u16.to_le_bytes()); // PCM
        fmt.extend(2u16.to_le_bytes()); // channels
        fmt.extend(44100u32.to_le_bytes());
        fmt.extend((44100u32 * 4).to_le_bytes());
        fmt.extend(4u16.to_le_bytes());
        fmt.extend(16u16.to_le_bytes());
        let mut body = b"WAVE".to_vec();
        for (id, chunk) in [(b"fmt ", &fmt), (b"data", &data)] {
            body.extend(id);
            body.extend((chunk.len() as u32).to_le_bytes());
            body.extend(chunk);
        }
        let mut out = b"RIFF".to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn wav_without_riff_info_gets_one_for_rekordbox() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.wav");
        fs::write(&path, bare_wav()).unwrap();
        write_fields(&path, &[(Field::Artist, "Someone".into())]).unwrap();
        write_fields(&path, &[(Field::Title, "A Title".into())]).unwrap();

        let mut file = File::open(&path).unwrap();
        let wav = lofty::iff::wav::WavFile::read_from(&mut file, ParseOptions::new()).unwrap();
        // The second write keeps the INFO list made by the first in step.
        let info = wav.riff_info().expect("RIFF INFO written");
        assert_eq!(info.title().as_deref(), Some("A Title"));
        assert_eq!(info.artist().as_deref(), Some("Someone"));
        assert_eq!(wav.id3v2().unwrap().title().as_deref(), Some("A Title"));
    }
}

#[cfg(test)]
mod year_tests {
    use super::*;
    use crate::audio::id3_dates::tests::{aiff, frame, mp3, tag};

    #[test]
    fn writes_a_year_into_mp3_v23_and_v24() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp3");
        fs::write(&path, mp3(tag(&[frame(b"TIT2", b"\x00Song")]))).unwrap();
        write_fields(&path, &[(Field::Year, "1999".into())]).unwrap();
        let read = |p: &Path| {
            let t = lofty::read_from_path(p).unwrap();
            let tag = t.primary_tag().unwrap();
            (
                tag.date().map(|d| d.year),
                tag.title().map(|t| t.into_owned()),
            )
        };
        assert_eq!(read(&path), (Some(1999), Some("Song".into())));
        let raw = fs::read(&path).unwrap();
        assert_eq!(raw[3], 3, "stays ID3v2.3");
        assert!(raw.windows(4).any(|w| w == b"TYER"));

        // v2.4 keeps v2.4 and writes TDRC.
        let mut v24 = tag(&[frame(b"TIT2", b"\x00Song")]);
        v24[3] = 4;
        fs::write(&path, mp3(v24)).unwrap();
        write_fields(&path, &[(Field::Year, "2001".into())]).unwrap();
        assert_eq!(read(&path), (Some(2001), Some("Song".into())));
        assert!(fs::read(&path).unwrap().windows(4).any(|w| w == b"TDRC"));
    }

    #[test]
    fn repairs_a_broken_date_and_keeps_everything_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.aiff");
        fs::write(
            &path,
            aiff(tag(&[
                frame(b"TIT2", b"\x00Lovelee Dae"),
                frame(b"TPE1", b"\x00Blaze"),
                frame(b"TYER", b"\x0025-08-2017\x00"),
                frame(b"TXXX", b"\x00SERATO_MARKERS\x00abc"),
            ])),
        )
        .unwrap();
        // Other fixes explain what's wrong instead of failing obscurely.
        let err = write_fields(&path, &[(Field::Title, "X".into())]).unwrap_err();
        assert!(err.to_string().contains("Repair broken dates"), "{err}");

        write_fields(&path, &[(Field::Year, "2017".into())]).unwrap();
        let t = lofty::read_from_path(&path).unwrap();
        let tag = t.primary_tag().unwrap();
        assert_eq!(tag.date().map(|d| d.year), Some(2017));
        assert_eq!(tag.title().as_deref(), Some("Lovelee Dae"));
        assert_eq!(tag.artist().as_deref(), Some("Blaze"));
        let raw = fs::read(&path).unwrap();
        assert!(
            raw.windows(14).any(|w| w == b"SERATO_MARKERS"),
            "other apps' data stays"
        );
        assert!(
            crate::audio::id3_dates::bad_dates(&path)
                .unwrap()
                .is_empty()
        );
    }
}
