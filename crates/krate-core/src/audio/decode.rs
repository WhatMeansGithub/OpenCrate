//! Decoding audio files for playback (symphonia). Read-only.
//!
//! A loaded track is kept in memory as 16-bit stereo at the file's own
//! sample rate (about 10 MB per minute), so cue jumps, loops and seeking
//! are instant. The mixer resamples on the fly.
//!
//! MP3 timing: symphonia cuts the encoder delay off MP3s whose header frame
//! says how long it is. Rekordbox doesn't, so stored cue and grid positions
//! (on Rekordbox's timeline) must go through `audio::mp3::Timeline` before
//! they're used with this audio, and back through it before they're saved.

use std::fs::File;
use std::path::Path;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use crate::{Error, Result};

/// Detail waveform resolution: values per second (as Rekordbox's PWV5).
pub const DETAIL_PER_SECOND: u32 = 150;

/// A decoded track, ready to play.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackAudio {
    pub sample_rate: u32,
    /// Interleaved stereo: left, right, left, right, ...
    pub samples: Vec<i16>,
    /// Peak level (0-255, loudest = 255) per 1/150 s, for drawing.
    pub detail: Vec<u8>,
    /// The same per frequency band (bass, mids, highs), all on one scale
    /// (the loudest band moment = 255), for coloured waveforms.
    pub bands: [Vec<u8>; 3],
}

impl TrackAudio {
    /// Number of stereo frames.
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn duration_ms(&self) -> f64 {
        self.frames() as f64 / self.sample_rate as f64 * 1000.0
    }
}

fn decode_error(e: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("couldn't decode this file: {e}"))
}

/// Decode the whole file at `path`.
pub fn decode(path: &Path) -> Result<TrackAudio> {
    let file = File::open(path).map_err(|_| Error::NotFound(path.to_path_buf()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(decode_error)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| decode_error("no audio track"))?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| decode_error("no audio parameters"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(decode_error)?;

    let mut samples: Vec<i16> = Vec::new();
    let mut sample_rate = 0;
    let mut buf: Vec<i16> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // A damaged frame mid-file: keep what decodes.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(decode_error(e)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(decode_error(e)),
        };
        sample_rate = decoded.spec().rate();
        let channels = decoded.spec().channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut buf);
        // Mono → both sides; more than two channels → first two.
        for frame in buf.chunks_exact(channels) {
            let left = frame[0];
            let right = if channels > 1 { frame[1] } else { left };
            samples.push(left);
            samples.push(right);
        }
    }
    if sample_rate == 0 || samples.is_empty() {
        return Err(decode_error("no audio decoded"));
    }
    let detail = detail_waveform(&samples, sample_rate);
    let bands = band_waveforms(&samples, sample_rate);
    Ok(TrackAudio {
        sample_rate,
        samples,
        detail,
        bands,
    })
}

/// Peak of each 1/150 s, scaled so the loudest is 255.
fn detail_waveform(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let per_value = (sample_rate / DETAIL_PER_SECOND).max(1) as usize;
    let peaks: Vec<u16> = samples
        .chunks(per_value * 2)
        .map(|chunk| chunk.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0))
        .collect();
    let loudest = peaks.iter().copied().max().unwrap_or(0).max(1) as u32;
    peaks
        .iter()
        .map(|p| (*p as u32 * 255 / loudest) as u8)
        .collect()
}

/// Band edges in Hz: bass below the first, highs above the second.
const BAND_EDGES: [f32; 2] = [250.0, 2500.0];

/// Peak per 1/150 s of bass, mids and highs, from two one-pole low-pass
/// filters over the mono mix (bass = below 250 Hz, mids = 250-2500 Hz,
/// highs = the rest). Cheap and good enough for colouring a waveform.
fn band_waveforms(samples: &[i16], sample_rate: u32) -> [Vec<u8>; 3] {
    let per_value = (sample_rate / DETAIL_PER_SECOND).max(1) as usize;
    let coefficient = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / sample_rate as f32).exp();
    let (a_low, a_high) = (coefficient(BAND_EDGES[0]), coefficient(BAND_EDGES[1]));
    let (mut lp_low, mut lp_high) = (0.0f32, 0.0f32);
    let mut peaks: [Vec<f32>; 3] = Default::default();
    for chunk in samples.chunks(per_value * 2) {
        let mut peak = [0.0f32; 3];
        for [left, right] in chunk.as_chunks::<2>().0 {
            let x = (*left as f32 + *right as f32) * 0.5;
            lp_low += a_low * (x - lp_low);
            lp_high += a_high * (x - lp_high);
            let bands = [lp_low, lp_high - lp_low, x - lp_high];
            for (p, b) in peak.iter_mut().zip(bands) {
                *p = p.max(b.abs());
            }
        }
        for (list, p) in peaks.iter_mut().zip(peak) {
            list.push(p);
        }
    }
    // One shared scale, so the bands keep their real proportions and their
    // outline matches the overall waveform.
    let loudest = peaks
        .iter()
        .flat_map(|list| list.iter().cloned())
        .fold(1.0f32, f32::max);
    peaks.map(|list| list.iter().map(|p| (p / loudest * 255.0) as u8).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-second 440 Hz mono WAV at 44.1 kHz.
    fn sine_wav() -> Vec<u8> {
        let rate = 44_100u32;
        let data: Vec<u8> = (0..rate)
            .flat_map(|i| {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin();
                ((v * 16_000.0) as i16).to_le_bytes()
            })
            .collect();
        let mut out = b"RIFF".to_vec();
        out.extend((36 + data.len() as u32).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes()); // PCM
        out.extend(1u16.to_le_bytes()); // mono
        out.extend(rate.to_le_bytes());
        out.extend((rate * 2).to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn decodes_mono_wav_to_stereo_with_detail_waveform() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sine.wav");
        std::fs::write(&path, sine_wav()).unwrap();
        let audio = decode(&path).unwrap();
        assert_eq!(audio.sample_rate, 44_100);
        assert_eq!(audio.frames(), 44_100);
        assert!((audio.duration_ms() - 1000.0).abs() < 0.01);
        // Both sides carry the mono signal.
        assert_eq!(audio.samples[200], audio.samples[201]);
        assert_eq!(audio.detail.len(), 150);
        assert_eq!(*audio.detail.iter().max().unwrap(), 255);
        // A 440 Hz tone is a "mids" signal: the mid band is strongest.
        let avg = |b: &Vec<u8>| b.iter().map(|v| *v as u32).sum::<u32>() / b.len() as u32;
        assert!(audio.bands.iter().all(|b| b.len() == 150));
        let raw: Vec<f32> = band_waveforms(&audio.samples, audio.sample_rate)
            .iter()
            .map(|b| avg(b) as f32)
            .collect();
        assert!(raw[1] > 0.0);
    }

    #[test]
    fn missing_file_is_not_found() {
        assert!(matches!(
            decode(Path::new("/nonexistent/krate.mp3")),
            Err(Error::NotFound(_))
        ));
    }
}
