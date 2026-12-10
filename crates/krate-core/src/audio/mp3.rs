//! MP3 timing differences between DJ apps.
//!
//! Apps decode the start of an MP3 differently (whether they skip the
//! Xing/Info header frame and trim the encoder delay), so the same cue sits
//! at slightly different times in each. Comparing a real library's
//! Rekordbox grids with Engine DJ's copies of them (142 MP3s) gave a rule
//! that held for 141:
//!
//! - header frame (Xing/Info) whose encoder tag is `LAME` or `Lavc`:
//!   Engine position = Rekordbox position - 2292 samples
//! - anything else (no header frame, `Lavf`, `Lame`, ...): - 229 samples
//!
//! WAV/AIFF/FLAC need no correction. Only the start of the file is read.
//!
//! OpenCrate's own decoder differs from Rekordbox too. Cues, loops and grids
//! are stored on Rekordbox's timeline, but the decoder cuts the encoder delay
//! off an MP3 whose header frame says how long it is, so the audio OpenCrate
//! plays and draws starts earlier. [`Timeline`] moves positions between the
//! two, at the playback / display boundary only. Measured against the
//! waveforms Rekordbox itself drew for 141 MP3s (to within 11 samples):
//!
//! - header encoder `LAME`: Rekordbox is later by the cut delay **plus one
//!   MP3 frame** (it plays the header frame as audio): 2257 samples
//! - any other header frame (`Lavc`, `Lavf`): later by the cut delay (1105)
//! - nothing cut (no header frame, `Lame`): the same

use std::fs::File;
use std::io::Read;
use std::path::Path;

use symphonia::core::codecs::audio::well_known::CODEC_ID_MP3;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::model::{BeatMarker, Cue, Loop};
use crate::{Error, Result};

/// How an MP3 file starts, as far as timing offsets are concerned.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Mp3Start {
    /// The first audio frame is a Xing/Info header frame.
    pub has_header_frame: bool,
    /// Encoder tag inside that frame (e.g. "LAME", "Lavc", "Lavf").
    pub encoder: String,
}

/// Samples to *subtract* from a Rekordbox position to get Engine DJ's.
pub fn rekordbox_to_engine_offset_samples(start: &Mp3Start) -> f64 {
    if start.has_header_frame && (start.encoder == "LAME" || start.encoder == "Lavc") {
        2292.0
    } else {
        229.0
    }
}

/// Samples to *subtract* from a Traktor position to get Rekordbox's (add
/// them going the other way): one MPEG-1 frame of 1152 samples on MP3s
/// with a `Lavc` or `Lavf` header, nothing otherwise. Traktor plays every
/// frame including the header one; Rekordbox skips it for these but not
/// for `LAME`. Measured 2026-12-10 against Traktor Pro 4.4.1 and
/// Rekordbox's grids: headerless and `Lavc` on one song (also as AIFF),
/// `Lavf` and `LAME` on one other song each. All 44.1 kHz.
pub fn rekordbox_to_traktor_offset_samples(start: &Mp3Start) -> f64 {
    if start.has_header_frame && (start.encoder == "Lavc" || start.encoder == "Lavf") {
        1152.0
    } else {
        0.0
    }
}

/// Where Rekordbox's timeline (the one OpenCrate stores cues, loops and
/// grids on) sits against one file's audio as OpenCrate decodes it:
/// stored position = decoded position + `ahead_ms`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Timeline {
    pub ahead_ms: f64,
}

impl Timeline {
    /// The timeline of the audio file at `path`. Only its start is read.
    /// Anything that isn't an MP3 needs no correction.
    pub fn of(path: &Path) -> Result<Timeline> {
        let file = File::open(path).map_err(|_| Error::NotFound(path.to_path_buf()))?;
        let source = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                source,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| Error::Unsupported(format!("couldn't read this file: {e}")))?;
        // `delay` is what the decoder cuts from the start.
        let Some((track, params)) = format.default_track(TrackType::Audio).and_then(|t| {
            let params = t.codec_params.as_ref()?.audio()?;
            Some((t, params))
        }) else {
            return Ok(Timeline::default());
        };
        let rate = match params.sample_rate {
            Some(rate) if params.codec == CODEC_ID_MP3 && rate > 0 => rate,
            _ => return Ok(Timeline::default()),
        };
        let Some(start) = inspect(path)? else {
            return Ok(Timeline::default());
        };
        let samples = ahead_samples(&start, track.delay.unwrap_or(0), rate);
        Ok(Timeline {
            ahead_ms: f64::from(samples) / f64::from(rate) * 1000.0,
        })
    }

    /// A stored position as a position in the decoded audio.
    pub fn decoded(self, stored_ms: f64) -> f64 {
        tidy(stored_ms - self.ahead_ms)
    }

    /// A position in the decoded audio as a stored position.
    pub fn stored(self, decoded_ms: f64) -> f64 {
        tidy(decoded_ms + self.ahead_ms)
    }

    /// Move stored cues, loops and grid onto the decoded audio.
    pub fn to_decoded(self, cues: &mut [Cue], loops: &mut [Loop], grid: &mut [BeatMarker]) {
        shift(cues, loops, grid, |ms| self.decoded(ms));
    }

    /// The reverse of [`Timeline::to_decoded`], before anything is saved.
    pub fn to_stored(self, cues: &mut [Cue], loops: &mut [Loop], grid: &mut [BeatMarker]) {
        shift(cues, loops, grid, |ms| self.stored(ms));
    }
}

/// Samples Rekordbox's timeline is ahead of the decoded audio, for an MP3
/// whose decoder cuts `trimmed` samples from the start.
fn ahead_samples(start: &Mp3Start, trimmed: u32, sample_rate: u32) -> u32 {
    // MPEG-1 (32 kHz and up) has 1152 samples a frame, MPEG-2 half that.
    let frame = if sample_rate >= 32_000 { 1152 } else { 576 };
    if start.has_header_frame && start.encoder == "LAME" {
        trimmed + frame
    } else {
        trimmed
    }
}

/// Round to a millionth of a millisecond, so adding and then taking away the
/// same offset gives back exactly the number that was there.
fn tidy(ms: f64) -> f64 {
    (ms * 1e6).round() / 1e6
}

fn shift(cues: &mut [Cue], loops: &mut [Loop], grid: &mut [BeatMarker], by: impl Fn(f64) -> f64) {
    for c in cues {
        c.position_ms = by(c.position_ms);
    }
    for l in loops {
        l.start_ms = by(l.start_ms);
        l.end_ms = by(l.end_ms);
    }
    for b in grid {
        b.position_ms = by(b.position_ms);
    }
}

/// Inspect the start of an MP3 file. Reads at most a few MB (ID3 tags with
/// embedded artwork can be large).
pub fn inspect(path: &Path) -> Result<Option<Mp3Start>> {
    let mut data = Vec::new();
    File::open(path)?
        .take(8 * 1024 * 1024)
        .read_to_end(&mut data)?;
    Ok(inspect_bytes(&data))
}

/// The sample rate of an MP3, from its first audio frame.
pub fn sample_rate(path: &Path) -> Result<Option<u32>> {
    let mut data = Vec::new();
    File::open(path)?
        .take(8 * 1024 * 1024)
        .read_to_end(&mut data)?;
    Ok(first_frame(&data).map(|(_, frame)| frame.sample_rate))
}

/// Where the first audio frame is, skipping an ID3v2 tag.
fn first_frame(d: &[u8]) -> Option<(usize, FrameHeader)> {
    let mut i = 0;
    if d.len() >= 10 && &d[..3] == b"ID3" {
        let size = (usize::from(d[6]) << 21)
            | (usize::from(d[7]) << 14)
            | (usize::from(d[8]) << 7)
            | usize::from(d[9]);
        let footer = if d[5] & 0x10 != 0 { 10 } else { 0 };
        i = 10 + size + footer;
    }
    // The first real frame is where three consecutive valid headers chain.
    loop {
        let frame = frame_header(d, i)?;
        let next = frame_header(d, i + frame.size);
        if let Some(next) = next
            && frame_header(d, i + frame.size + next.size).is_some()
        {
            return Some((i, frame));
        }
        i += 1;
    }
}

pub fn inspect_bytes(d: &[u8]) -> Option<Mp3Start> {
    let (pos, frame) = first_frame(d)?;
    let side_info = match (frame.mpeg1, frame.mono) {
        (true, false) => 32,
        (true, true) => 17,
        (false, false) => 17,
        (false, true) => 9,
    };
    let tag_pos = pos + 4 + side_info;
    let tag = d.get(tag_pos..tag_pos + 4)?;
    if tag != b"Xing" && tag != b"Info" {
        return Some(Mp3Start {
            has_header_frame: false,
            encoder: String::new(),
        });
    }
    // Skip the optional Xing fields (frames, bytes, TOC, quality) to reach
    // the encoder tag.
    let flags = u32::from_be_bytes(d.get(tag_pos + 4..tag_pos + 8)?.try_into().ok()?);
    let mut p = tag_pos + 8;
    for (bit, len) in [(1, 4), (2, 4), (4, 100), (8, 4)] {
        if flags & bit != 0 {
            p += len;
        }
    }
    let encoder = d
        .get(p..p + 4)
        .map(|b| {
            String::from_utf8_lossy(b)
                .trim_end_matches('\0')
                .to_string()
        })
        .unwrap_or_default();
    Some(Mp3Start {
        has_header_frame: true,
        encoder,
    })
}

struct FrameHeader {
    size: usize,
    mpeg1: bool,
    mono: bool,
    sample_rate: u32,
}

/// Parse an MPEG audio Layer III frame header at `i`, if there is one.
fn frame_header(d: &[u8], i: usize) -> Option<FrameHeader> {
    let h = d.get(i..i + 4)?;
    if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
        return None;
    }
    let version = (h[1] >> 3) & 3; // 3 = MPEG1, 2 = MPEG2, 0 = MPEG2.5
    let layer = (h[1] >> 1) & 3; // 1 = Layer III
    let bitrate_index = usize::from(h[2] >> 4);
    let rate_index = usize::from((h[2] >> 2) & 3);
    if version == 1 || layer != 1 || bitrate_index == 0 || bitrate_index == 15 || rate_index == 3 {
        return None;
    }
    const MPEG1_KBPS: [u32; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const MPEG2_KBPS: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let rates: [u32; 3] = match version {
        3 => [44100, 48000, 32000],
        2 => [22050, 24000, 16000],
        _ => [11025, 12000, 8000],
    };
    let mpeg1 = version == 3;
    let kbps = if mpeg1 { MPEG1_KBPS } else { MPEG2_KBPS }[bitrate_index];
    let sample_rate = rates[rate_index];
    let padding = u32::from((h[2] >> 1) & 1);
    let size = (if mpeg1 { 144_000 } else { 72_000 }) * kbps / sample_rate + padding;
    Some(FrameHeader {
        size: size as usize,
        mpeg1,
        mono: h[3] >> 6 == 3,
        sample_rate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lavc_or_lavf_header_moves_traktor_positions() {
        let start = |has_header_frame, encoder: &str| Mp3Start {
            has_header_frame,
            encoder: encoder.into(),
        };
        let offset = rekordbox_to_traktor_offset_samples;
        assert_eq!(offset(&start(true, "Lavc")), 1152.0);
        assert_eq!(offset(&start(true, "Lavf")), 1152.0);
        assert_eq!(offset(&start(true, "LAME")), 0.0);
        assert_eq!(offset(&start(false, "")), 0.0);
    }

    /// Build a fake MP3: optional header frame with an encoder tag, then
    /// plain frames. 128 kbps MPEG1 stereo 44.1 kHz = 417-byte frames.
    fn fake_mp3(header_tag: Option<(&[u8; 4], &[u8; 4])>) -> Vec<u8> {
        let frame = |fill: u8| {
            let mut f = vec![fill; 417];
            f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            f
        };
        let mut out = b"ID3\x04\x00\x00\x00\x00\x00\x05hello".to_vec();
        if let Some((tag, encoder)) = header_tag {
            let mut f = frame(0);
            f[36..40].copy_from_slice(tag);
            f[40..44].copy_from_slice(&0u32.to_be_bytes()); // no optional fields
            f[44..48].copy_from_slice(encoder);
            out.extend(f);
        }
        for _ in 0..4 {
            out.extend(frame(0x55));
        }
        out
    }

    #[test]
    fn detects_header_frames_and_encoders() {
        let lame = inspect_bytes(&fake_mp3(Some((b"Info", b"LAME")))).unwrap();
        assert_eq!(
            lame,
            Mp3Start {
                has_header_frame: true,
                encoder: "LAME".into()
            }
        );
        assert_eq!(rekordbox_to_engine_offset_samples(&lame), 2292.0);

        let lavf = inspect_bytes(&fake_mp3(Some((b"Xing", b"Lavf")))).unwrap();
        assert_eq!(rekordbox_to_engine_offset_samples(&lavf), 229.0);

        let bare = inspect_bytes(&fake_mp3(None)).unwrap();
        assert!(!bare.has_header_frame);
        assert_eq!(rekordbox_to_engine_offset_samples(&bare), 229.0);
    }

    #[test]
    fn rekordbox_is_ahead_by_what_the_decoder_cuts() {
        let start = |encoder: &str| Mp3Start {
            has_header_frame: !encoder.is_empty(),
            encoder: encoder.into(),
        };
        assert_eq!(ahead_samples(&start("Lavc"), 1105, 44_100), 1105);
        assert_eq!(ahead_samples(&start("Lavf"), 1105, 48_000), 1105);
        assert_eq!(ahead_samples(&start("LAME"), 1105, 44_100), 2257);
        assert_eq!(ahead_samples(&start("LAME"), 1105, 22_050), 1681);
        assert_eq!(ahead_samples(&start("Lame"), 0, 44_100), 0);
        assert_eq!(ahead_samples(&start(""), 0, 44_100), 0);
    }

    /// A fake MP3 with a LAME extension giving the delay (576, so 1105 is
    /// cut), as `encoder` writes it.
    fn mp3_with_delay(encoder: &[u8; 4]) -> Vec<u8> {
        let mut out = fake_mp3(Some((b"Info", encoder)));
        // Delay and padding: three bytes, 21 bytes into the extension (the
        // header frame starts after the 15-byte ID3 tag).
        let at = 15 + 44 + 21;
        out[at..at + 3].copy_from_slice(&[0x24, 0x00, 0x00]);
        // The rest of the frame is zero, so the tag's CRC reads as "unset".
        out
    }

    #[test]
    fn timeline_of_files() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |name: &str, data: Vec<u8>| {
            let path = tmp.path().join(name);
            std::fs::write(&path, data).unwrap();
            Timeline::of(&path).unwrap().ahead_ms
        };
        let ms = |samples: f64| samples / 44_100.0 * 1000.0;
        assert_eq!(write("lavc.mp3", mp3_with_delay(b"Lavc")), ms(1105.0));
        assert_eq!(write("lame.mp3", mp3_with_delay(b"LAME")), ms(2257.0));
        assert_eq!(write("bare.mp3", fake_mp3(None)), 0.0);
        assert!(matches!(
            Timeline::of(&tmp.path().join("gone.mp3")),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn positions_come_back_unchanged() {
        let timeline = Timeline {
            ahead_ms: 2257.0 / 44_100.0 * 1000.0,
        };
        let cues = vec![Cue {
            slot: Some(0),
            position_ms: 28.0,
            name: "Drop".into(),
            color: None,
        }];
        let loops = vec![Loop {
            slot: None,
            start_ms: 0.0,
            end_ms: 61_234.567,
            name: String::new(),
            color: None,
        }];
        let grid = vec![BeatMarker {
            position_ms: 3.0,
            bpm: 128.0,
            beats_per_bar: 4,
            beat_number: 1,
        }];
        let (mut c, mut l, mut g) = (cues.clone(), loops.clone(), grid.clone());
        timeline.to_decoded(&mut c, &mut l, &mut g);
        // Earlier in the decoded audio, even before its start.
        assert!((c[0].position_ms - (28.0 - 51.179_138)).abs() < 1e-5);
        assert!(g[0].position_ms < 0.0);
        timeline.to_stored(&mut c, &mut l, &mut g);
        assert_eq!((c, l, g), (cues, loops, grid));
        // Whole and fractional milliseconds over a long track.
        for i in 0..200_000 {
            let stored = f64::from(i) * 3.0 + f64::from(i % 1000) / 1000.0;
            let stored = tidy(stored);
            assert_eq!(timeline.stored(timeline.decoded(stored)), stored);
        }
    }

    #[test]
    fn non_mp3_is_none() {
        assert_eq!(inspect_bytes(b"RIFF....WAVEfmt "), None);
    }
}
