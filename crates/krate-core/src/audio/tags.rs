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

use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::path::Path;

use lofty::TextEncoding;
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType};
use lofty::id3::v2::{Frame, FrameId, Id3v2Tag, TextInformationFrame};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::ItemKey;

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

    {
        let mut file = OpenOptions::new().read(true).write(true).open(tmp.path())?;
        edit(&mut file, tmp.path(), changes)?;
        file.sync_all()?;
    }
    verify(tmp.path(), changes)?;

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
            // Keep an existing RIFF INFO list in step, so apps that read it
            // don't show stale values.
            if let Some(info) = f.riff_info_mut() {
                apply_accessor(info, changes);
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
        }
    }
}

fn apply_id3(tag: &mut Id3v2Tag, changes: &[(Field, String)]) {
    apply_accessor(tag, changes);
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
