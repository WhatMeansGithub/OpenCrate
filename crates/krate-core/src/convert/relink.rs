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
use crate::audio::mp3::Mp3Start;

/// One track to point at a new file.
#[derive(Debug, Clone)]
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
