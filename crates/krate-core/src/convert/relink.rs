//! Switching tracks to a converted file: shared types.
//!
//! After `audio::ffmpeg` converts a track, the DJ libraries can be pointed
//! at the new file instead of the old one. Each library has its own writer
//! (`own_relink`, `rekordbox_relink`, `engine_relink`); all take the same
//! [`FileSwitch`] list and return a [`SwitchReport`]. The old file is never
//! touched here. Cues, loops, beatgrids, ratings and playlist entries stay
//! with the track; only the file it points at (and the file facts that
//! describe it: type, bit rate, size, ...) change.

use serde::{Deserialize, Serialize};

use crate::audio::ffmpeg::Format;
use std::path::Path;

use crate::audio::mp3::{self, Mp3Start};
use crate::{Error, Result};

/// One track to point at a new file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSwitch {
    /// The track's current location, exactly as the library stores it
    /// (`model::Track::location` style: absolute path of the old file).
    pub old_location: String,
    /// Absolute path of the converted file.
    pub new_location: String,
    pub old_format: Option<Format>,
    pub new_format: Format,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub size_bytes: u64,
    /// How the old / new file starts, when it is an MP3 (for the MP3
    /// timing offset rule between Rekordbox and Engine DJ, see `audio::mp3`).
    pub old_mp3: Option<Mp3Start>,
    pub new_mp3: Option<Mp3Start>,
}

/// What a writer did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SwitchReport {
    pub switched: usize,
    /// `(old_location, why)` for tracks the library doesn't have, or that
    /// were left alone on purpose.
    pub skipped: Vec<(String, String)>,
}

/// The facts about an audio file that libraries store.
#[derive(Debug, Clone)]
pub struct FileFacts {
    pub format: Option<Format>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub size_bytes: u64,
    pub mp3: Option<Mp3Start>,
}

/// Read a file's facts (format, rates, size, MP3 start).
pub fn file_facts(path: &Path) -> Result<FileFacts> {
    use lofty::file::AudioFile;
    let source = crate::audio::ffmpeg::probe(path)?;
    let file = lofty::read_from_path(path).map_err(|e| Error::Tags(e.to_string()))?;
    let props = file.properties();
    let mp3 = if source.format == Some(Format::Mp3) {
        mp3::inspect(path)?
    } else {
        None
    };
    Ok(FileFacts {
        format: source.format,
        bitrate_kbps: source.bitrate_kbps,
        sample_rate_hz: props.sample_rate(),
        bit_depth: props.bit_depth(),
        size_bytes: std::fs::metadata(path)?.len(),
        mp3,
    })
}

/// The switch from `old` to `new` (both files exist), and its reverse.
pub fn pair(old: &Path, new: &Path) -> Result<(FileSwitch, FileSwitch)> {
    let o = file_facts(old)?;
    let n = file_facts(new)?;
    let new_format = n
        .format
        .ok_or_else(|| Error::Unsupported(format!("unknown format: {}", new.display())))?;
    let old_format = o
        .format
        .ok_or_else(|| Error::Unsupported(format!("unknown format: {}", old.display())))?;
    let old_s = old.to_string_lossy().into_owned();
    let new_s = new.to_string_lossy().into_owned();
    let forward = FileSwitch {
        old_location: old_s.clone(),
        new_location: new_s.clone(),
        old_format: Some(old_format),
        new_format,
        bitrate_kbps: n.bitrate_kbps,
        sample_rate_hz: n.sample_rate_hz,
        bit_depth: n.bit_depth,
        size_bytes: n.size_bytes,
        old_mp3: o.mp3.clone(),
        new_mp3: n.mp3.clone(),
    };
    let back = FileSwitch {
        old_location: new_s,
        new_location: old_s,
        old_format: Some(new_format),
        new_format: old_format,
        bitrate_kbps: o.bitrate_kbps,
        sample_rate_hz: o.sample_rate_hz,
        bit_depth: o.bit_depth,
        size_bytes: o.size_bytes,
        old_mp3: n.mp3,
        new_mp3: o.mp3,
    };
    Ok((forward, back))
}
