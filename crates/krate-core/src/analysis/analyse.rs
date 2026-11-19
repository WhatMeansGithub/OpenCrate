//! Analysing a track: audio file → beatgrid and tempo.
//!
//! [`analyse`] decodes the file with OpenCrate's own decoder (whose MP3
//! timeline matches Rekordbox's), finds beats and downbeats with the Beat
//! This! model ([`super::beats`]), fits them to one straight grid
//! ([`super::grid`]) and applies [`BEAT_OFFSET_MS`]. The model runs in the
//! beat analysis module, a separate program ([`ModuleModel`]). The key
//! ([`super::key`]) and the list's waveform preview come from the same
//! decoded audio.

use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use super::beats::{self, BeatModel, Frame, N_MELS};
use super::grid;
use super::onsets;
use super::structure;
use crate::model::BeatMarker;
use crate::{Error, Result};

/// Moved onto every grid: Beat This! puts beats a little later than
/// Rekordbox does (median +5 ms on AIFF / WAV / other MP3s; measured on
/// the developer's 793 tracks, ROADMAP M3).
pub const BEAT_OFFSET_MS: f64 = -5.0;

/// Added for MP3s whose first frame is a Xing/Info header written by LAME or
/// Lavc: Rekordbox's timeline for them starts ~27 ms later than the
/// decoded audio's (the 1105-sample decoder delay), so beats found in the
/// audio sit that much early (median -22.8 ms against -3.8 ms for the
/// other MP3s).
pub const MP3_HEADER_OFFSET_MS: f64 = 27.0;

/// What analysing a track found.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    /// One marker (a straight grid), or none if no steady beat was found.
    pub beatgrid: Vec<BeatMarker>,
    pub bpm: Option<f64>,
    /// The key ("Am", "F#", ...), if the audio isn't silent.
    pub key: Option<String>,
    /// The track's list preview, from the audio decoded for the analysis.
    pub waveform: crate::audio::waveform::Preview,
    /// The raw detections the grid was fitted to (ms), for checking.
    pub detected: beats::Detected,
}

/// Analyse the audio file at `path` with `model`, leaving the tempo as the
/// model heard it.
pub fn analyse(path: &Path, model: &mut dyn BeatModel) -> Result<Analysis> {
    analyse_in_range(path, model, None)
}

/// [`analyse`], folding a half or double tempo into `bpm_range` (low, high;
/// the user's setting) when given.
pub fn analyse_in_range(
    path: &Path,
    model: &mut dyn BeatModel,
    bpm_range: Option<(f64, f64)>,
) -> Result<Analysis> {
    let audio = crate::audio::decode::decode(path)?;
    let key = super::key::detect(&audio.samples, audio.sample_rate);
    let waveform = crate::audio::waveform::Preview::from_decoded(&audio);
    let detected = beats::detect(model, &audio.samples, audio.sample_rate)?;
    let (beatgrid, bpm) = match grid::fit(&detected.beats) {
        Some(mut line) => {
            if let Some((lo, hi)) = bpm_range {
                line = line.folded_into(lo, hi);
            }
            line.offset_ms += BEAT_OFFSET_MS + format_offset_ms(path);
            // A grid clearly off the audio's own onsets (soft-attack kicks)
            // slides onto them.
            let mono = beats::mono_22050(&audio.samples, audio.sample_rate);
            line.offset_ms += onsets::shift_ms(&mono, line.at(line.first), line.step_ms);
            // Which beat (counted from the first) starts a bar.
            let phase = bar_start(&line, &detected.downbeats, &mono) as i64;
            // The grid runs from the start of the track: beats are carried
            // back through the intro (where the model found none), to the
            // first one at or after 0 (no negative marker). The bar count
            // moves with it.
            let start = ((-line.offset_ms) / line.step_ms).ceil() as i64;
            let phase = (phase - (start - line.first)).rem_euclid(4) as usize;
            line.first = start;
            (vec![line.marker(phase)], Some(line.bpm()))
        }
        None => (Vec::new(), None),
    };
    Ok(Analysis {
        beatgrid,
        bpm,
        key,
        waveform,
        detected,
    })
}

/// Parse the "bpm_range" setting ("58-115", ...); "auto" and anything
/// unreadable give `None` (no folding).
pub fn parse_bpm_range(setting: &str) -> Option<(f64, f64)> {
    let (lo, hi) = setting.split_once('-')?;
    let (lo, hi) = (
        lo.trim().parse::<f64>().ok()?,
        hi.trim().parse::<f64>().ok()?,
    );
    (lo > 0.0 && hi >= lo * 1.5).then_some((lo, hi))
}

/// Just the key of the audio file at `path` (no beat model needed): for
/// tracks analysed before key detection existed.
pub fn detect_key(path: &Path) -> Result<Option<String>> {
    let audio = crate::audio::decode::decode(path)?;
    Ok(super::key::detect(&audio.samples, audio.sample_rate))
}

/// Which beat (counted from `line.first`) starts a bar: the model's
/// downbeats and where the sound changes (`structure`) vote together.
fn bar_start(line: &grid::Line, downbeats: &[f64], mono: &[f32]) -> usize {
    let model = grid::phase_votes(line, downbeats);
    let structure = structure::phase_scores(mono, line);
    let mut total = [0f64; 4];
    for scores in [model, structure].into_iter().flatten() {
        for (t, s) in total.iter_mut().zip(scores) {
            *t += s;
        }
    }
    (0..4)
        .max_by(|&a, &b| total[a].total_cmp(&total[b]))
        .unwrap_or(0)
}

/// Extra offset for this file's format (only MP3s with a LAME / Lavc
/// header frame need one, see [`MP3_HEADER_OFFSET_MS`]).
fn format_offset_ms(path: &Path) -> f64 {
    let is_mp3 = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
    match crate::audio::mp3::inspect(path) {
        Ok(Some(start))
            if is_mp3
                && start.has_header_frame
                && matches!(start.encoder.as_str(), "LAME" | "Lavc") =>
        {
            MP3_HEADER_OFFSET_MS
        }
        _ => 0.0,
    }
}

/// The model in the beat analysis module's program (`krate-beats`),
/// started once and fed chunk after chunk over its stdin / stdout.
pub struct ModuleModel {
    child: Child,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl ModuleModel {
    /// Start `program` (with `model`, if given, as its ONNX file).
    pub fn start(program: &Path, model: Option<&Path>) -> Result<Self> {
        let mut command = Command::new(program);
        if let Some(m) = model {
            command.arg("--model").arg(m);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| Error::Module(format!("couldn't start the beat analysis module: {e}")))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Error::Module("beat analysis module has no pipes".into()));
        };
        Ok(ModuleModel {
            child,
            input: BufWriter::new(stdin),
            output: BufReader::new(stdout),
        })
    }
}

impl BeatModel for ModuleModel {
    fn run(&mut self, chunk: &[Frame]) -> Result<(Vec<f32>, Vec<f32>)> {
        let failed =
            |e: std::io::Error| Error::Module(format!("beat analysis module stopped: {e}"));
        let n = chunk.len();
        self.input
            .write_all(&(n as u32).to_le_bytes())
            .map_err(failed)?;
        let mut bytes = Vec::with_capacity(n * N_MELS * 4);
        for frame in chunk {
            for v in frame {
                bytes.extend(v.to_le_bytes());
            }
        }
        self.input.write_all(&bytes).map_err(failed)?;
        self.input.flush().map_err(failed)?;
        let mut reply = vec![0u8; 2 * n * 4];
        self.output.read_exact(&mut reply).map_err(failed)?;
        let floats: Vec<f32> = reply
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let (beat, downbeat) = floats.split_at(n);
        Ok((beat.to_vec(), downbeat.to_vec()))
    }
}

impl Drop for ModuleModel {
    fn drop(&mut self) {
        // Closing stdin ends the program; don't leave it running.
        let _ = self.input.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod range_tests {
    use super::parse_bpm_range;

    #[test]
    fn the_bpm_range_setting_is_read() {
        assert_eq!(parse_bpm_range("78-155"), Some((78.0, 155.0)));
        assert_eq!(parse_bpm_range("auto"), None);
        assert_eq!(parse_bpm_range("100-120"), None);
    }
}
