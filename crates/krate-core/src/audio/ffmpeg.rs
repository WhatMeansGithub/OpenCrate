//! Audio file conversion with FFmpeg (an LGPL static build bundled with
//! the app as a sidecar; an installed `ffmpeg` module is the fallback).
//!
//! Conversion always writes a **new** file (to a temporary name first,
//! then renamed into place); the original is never touched or removed here.
//! Updating the DJ libraries to the new path is done by the caller.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Module id in the catalogue and folder name under `modules/`.
pub const MODULE_ID: &str = "ffmpeg";

/// Output formats. Lossless ones keep every sample of a lossless source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Flac,
    Wav,
    Aiff,
    /// Apple Lossless in an `.m4a` container.
    Alac,
    /// AAC in an `.m4a` container (lossy).
    Aac,
    /// MP3 via LAME (lossy), constant 320 kbit/s.
    Mp3,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Flac => "flac",
            Format::Wav => "wav",
            Format::Aiff => "aiff",
            Format::Alac | Format::Aac => "m4a",
            Format::Mp3 => "mp3",
        }
    }

    pub fn is_lossy(self) -> bool {
        matches!(self, Format::Aac | Format::Mp3)
    }

    /// WAV and AIFF can't carry an attached picture the way players expect;
    /// artwork is kept for the others.
    fn keeps_artwork(self) -> bool {
        !matches!(self, Format::Wav | Format::Aiff)
    }

    /// FFmpeg's muxer name (`-f`), needed because the temporary file's
    /// name doesn't end in the real extension.
    fn muxer(self) -> &'static str {
        match self {
            Format::Flac => "flac",
            Format::Wav => "wav",
            Format::Aiff => "aiff",
            Format::Alac | Format::Aac => "ipod",
            Format::Mp3 => "mp3",
        }
    }

    /// Highest bit rate OpenCrate writes for a lossy format (kbit/s).
    fn max_kbps(self) -> Option<u32> {
        match self {
            Format::Aac => Some(256),
            Format::Mp3 => Some(320),
            _ => None,
        }
    }

    fn codec_args(self, plan: &Plan) -> Vec<String> {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let kbps = format!("{}k", plan.bitrate_kbps.unwrap_or(0));
        // Lossless targets keep the source's bit depth (never more, never less).
        let wide = plan.bit_depth.is_some_and(|d| d > 16);
        match self {
            Format::Flac | Format::Alac => {
                let codec = if self == Format::Flac { "flac" } else { "alac" };
                if wide {
                    s(&[
                        "-c:a",
                        codec,
                        "-sample_fmt",
                        "s32",
                        "-bits_per_raw_sample",
                        "24",
                    ])
                } else {
                    s(&["-c:a", codec, "-sample_fmt", "s16"])
                }
            }
            Format::Wav => s(&["-c:a", if wide { "pcm_s24le" } else { "pcm_s16le" }]),
            Format::Aiff => s(&["-c:a", if wide { "pcm_s24be" } else { "pcm_s16be" }]),
            Format::Aac => vec!["-c:a".into(), "aac".into(), "-b:a".into(), kbps],
            Format::Mp3 => vec!["-c:a".into(), "libmp3lame".into(), "-b:a".into(), kbps],
        }
    }
}

/// What the source file is, as far as quality goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub format: Option<Format>,
    pub lossless: bool,
    /// Audio bit rate in kbit/s (lossy sources).
    pub bitrate_kbps: Option<u32>,
    /// Bits per sample (lossless sources).
    pub bit_depth: Option<u8>,
}

/// Read the source's quality from the file.
pub fn probe(path: &Path) -> Result<Source> {
    use lofty::file::{AudioFile, FileType, TaggedFileExt};
    let file = lofty::read_from_path(path).map_err(|e| Error::Tags(e.to_string()))?;
    let (format, lossless) = match file.file_type() {
        FileType::Flac => (Some(Format::Flac), true),
        FileType::Wav => (Some(Format::Wav), true),
        FileType::Aiff => (Some(Format::Aiff), true),
        FileType::Mpeg => (Some(Format::Mp3), false),
        // .m4a: ALAC (lossless) or AAC; lofty tells us by the codec.
        FileType::Mp4 => {
            let alac = file.properties().bit_depth().is_some();
            (Some(if alac { Format::Alac } else { Format::Aac }), alac)
        }
        _ => (None, false),
    };
    let props = file.properties();
    Ok(Source {
        format,
        lossless,
        bitrate_kbps: props.audio_bitrate().filter(|b| *b > 0),
        bit_depth: props.bit_depth(),
    })
}

/// A conversion that has passed the quality check.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub format: Format,
    /// Bit rate to encode at (lossy targets): never above the source's.
    pub bitrate_kbps: Option<u32>,
    pub bit_depth: Option<u8>,
}

/// Quality rule: **no upconverting**. A lossy source can't become a
/// lossless file (nothing is gained), and a lossy file can't be written at
/// a higher bit rate than it has. Re-encoding lossy to the same lossy
/// format is only allowed at a strictly lower bit rate. Lossless to
/// anything is allowed; the bit depth is kept.
pub fn check(source: &Source, target: Format) -> Result<Plan> {
    if source.lossless {
        return Ok(Plan {
            format: target,
            bitrate_kbps: target.max_kbps(),
            bit_depth: source.bit_depth,
        });
    }
    let Some(src_kbps) = source.bitrate_kbps else {
        return Err(Error::Module(
            "can't tell this file's bit rate, so converting it could upconvert it".into(),
        ));
    };
    if !target.is_lossy() {
        return Err(Error::Module(format!(
            "this file is lossy ({src_kbps} kbit/s); converting it to {} would only make it bigger, not better",
            target.extension()
        )));
    }
    let max = target.max_kbps().unwrap_or(src_kbps);
    let kbps = src_kbps.min(max);
    if source.format == Some(target) && kbps >= src_kbps {
        return Err(Error::Module(format!(
            "already {} at {src_kbps} kbit/s; re-encoding can't improve it",
            target.extension()
        )));
    }
    Ok(Plan {
        format: target,
        bitrate_kbps: Some(kbps),
        bit_depth: None,
    })
}

/// The ffmpeg program: `KRATE_FFMPEG` (development and tests), else the
/// one bundled with the app (Tauri puts the sidecar next to the app's own
/// executable), else an installed `ffmpeg` module.
pub fn find(modules_root: &Path) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("KRATE_FFMPEG") {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        let bundled = dir.join(name);
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    let dir = crate::modules::module_dir(modules_root, MODULE_ID)?;
    let exe = dir.join(name);
    exe.is_file().then_some(exe)
}

/// Where the converted file goes: next to the original (or in `out_dir`),
/// same name with the new extension. If that name is taken (including the
/// original itself, e.g. converting `a.flac` to FLAC again) a number is
/// added: `a (2).flac`. Never returns an existing path.
pub fn plan_output(source: &Path, out_dir: Option<&Path>, format: Format) -> Result<PathBuf> {
    let dir = match out_dir {
        Some(d) => d.to_path_buf(),
        None => source
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| Error::NotFound(source.to_path_buf()))?,
    };
    let stem = source
        .file_stem()
        .ok_or_else(|| Error::NotFound(source.to_path_buf()))?
        .to_string_lossy()
        .into_owned();
    let ext = format.extension();
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return Ok(first);
    }
    for n in 2..10_000 {
        let candidate = dir.join(format!("{stem} ({n}).{ext}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(Error::Module(format!(
        "no free file name for {}",
        first.display()
    )))
}

/// The ffmpeg arguments for one conversion (input and output paths
/// included). Tags are copied (`-map_metadata 0`); the first embedded
/// picture is kept as a still image where the format allows it.
pub fn build_args(input: &Path, output: &Path, plan: &Plan) -> Vec<OsString> {
    let format = plan.format;
    let mut before: Vec<String> = ["-nostdin", "-hide_banner", "-loglevel", "error", "-n", "-i"]
        .map(String::from)
        .to_vec();
    let mut after: Vec<String> = vec!["-map".into(), "0:a:0".into()];
    if format.keeps_artwork() {
        after.extend(
            [
                "-map",
                "0:v:0?",
                "-c:v",
                "copy",
                "-disposition:v:0",
                "attached_pic",
            ]
            .map(String::from),
        );
    }
    after.extend(["-map_metadata", "0"].map(String::from));
    after.extend(format.codec_args(plan));
    if format == Format::Mp3 {
        after.extend(["-id3v2_version", "3"].map(String::from));
    }
    after.extend(["-f".to_string(), format.muxer().to_string()]);

    let mut a: Vec<OsString> = before.drain(..).map(OsString::from).collect();
    a.push(input.into());
    a.extend(after.into_iter().map(OsString::from));
    a.push(output.into());
    a
}

/// Convert `input` into `output` (which must not exist). Writes to a
/// temporary file beside it and renames it into place, so an interrupted
/// conversion never leaves a half-written file under the final name.
/// The input is only read.
pub fn convert(ffmpeg: &Path, input: &Path, output: &Path, plan: &Plan) -> Result<()> {
    if !input.is_file() {
        return Err(Error::NotFound(input.to_path_buf()));
    }
    if output.exists() {
        return Err(Error::Module(format!(
            "{} already exists; not overwriting",
            output.display()
        )));
    }
    let mut tmp_name = output
        .file_name()
        .ok_or_else(|| Error::NotFound(output.to_path_buf()))?
        .to_os_string();
    tmp_name.push(".opencrate-tmp");
    let tmp = output.with_file_name(tmp_name);
    let _ = std::fs::remove_file(&tmp);

    log::info!(
        "converting {} to {} ({:?})",
        input.display(),
        output.display(),
        plan.format
    );
    let result = Command::new(ffmpeg)
        .args(build_args(input, &tmp, plan))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    let out = match result {
        Ok(o) => o,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(Error::Module(format!("couldn't start ffmpeg: {e}")));
        }
    };
    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp);
        let msg = String::from_utf8_lossy(&out.stderr);
        return Err(Error::Module(format!(
            "ffmpeg failed on {}: {}",
            input.display(),
            msg.trim().lines().last().unwrap_or("unknown error")
        )));
    }
    let size = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Module("ffmpeg wrote an empty file".into()));
    }
    std::fs::File::open(&tmp)?.sync_all()?;
    std::fs::rename(&tmp, output)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_name_never_collides() {
        let dir = std::env::temp_dir().join(format!("oc-ffmpeg-plan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("song.flac");
        std::fs::write(&src, b"x").unwrap();
        // Same format: must not pick the original's own name.
        let out = plan_output(&src, None, Format::Flac).unwrap();
        assert_eq!(out.file_name().unwrap(), "song (2).flac");
        let out = plan_output(&src, None, Format::Mp3).unwrap();
        assert_eq!(out.file_name().unwrap(), "song.mp3");
        std::fs::write(&out, b"y").unwrap();
        let out = plan_output(&src, None, Format::Mp3).unwrap();
        assert_eq!(out.file_name().unwrap(), "song (2).mp3");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn lossy(format: Format, kbps: u32) -> Source {
        Source {
            format: Some(format),
            lossless: false,
            bitrate_kbps: Some(kbps),
            bit_depth: None,
        }
    }

    const FLAC24: Source = Source {
        format: Some(Format::Flac),
        lossless: true,
        bitrate_kbps: None,
        bit_depth: Some(24),
    };

    #[test]
    fn lossy_never_becomes_lossless() {
        for f in [Format::Flac, Format::Wav, Format::Aiff, Format::Alac] {
            assert!(check(&lossy(Format::Mp3, 320), f).is_err(), "{f:?}");
        }
    }

    #[test]
    fn lossy_bitrate_never_goes_up() {
        // 192 kbit/s MP3 to AAC: capped at 192, not the default 256.
        let p = check(&lossy(Format::Mp3, 192), Format::Aac).unwrap();
        assert_eq!(p.bitrate_kbps, Some(192));
        // 320 MP3 to AAC: AAC's own ceiling (256) applies.
        let p = check(&lossy(Format::Mp3, 320), Format::Aac).unwrap();
        assert_eq!(p.bitrate_kbps, Some(256));
        // Same format at the same rate: refused.
        assert!(check(&lossy(Format::Mp3, 320), Format::Mp3).is_err());
        // Same format, 128 source: can't go lower than 128 either (cap = source).
        assert!(check(&lossy(Format::Mp3, 128), Format::Mp3).is_err());
        // Unknown bit rate: refused.
        let mut s = lossy(Format::Mp3, 0);
        s.bitrate_kbps = None;
        assert!(check(&s, Format::Aac).is_err());
    }

    #[test]
    fn lossless_converts_to_anything_keeping_depth() {
        let p = check(&FLAC24, Format::Mp3).unwrap();
        assert_eq!(p.bitrate_kbps, Some(320));
        let p = check(&FLAC24, Format::Wav).unwrap();
        let args = build_args(Path::new("i"), Path::new("o"), &p);
        assert!(args.iter().any(|a| a == "pcm_s24le"));
    }

    #[test]
    fn args_copy_tags_and_never_overwrite() {
        let mp3 = check(&FLAC24, Format::Mp3).unwrap();
        let args: Vec<String> = build_args(Path::new("in.flac"), Path::new("out.tmp"), &mp3)
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"-n".to_string()));
        assert!(args.windows(2).any(|w| w == ["-map_metadata", "0"]));
        assert!(args.contains(&"libmp3lame".to_string()));
        assert!(args.contains(&"attached_pic".to_string()));
        let wav = check(&FLAC24, Format::Wav).unwrap();
        let wav: Vec<String> = build_args(Path::new("in.flac"), Path::new("o.tmp"), &wav)
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(!wav.contains(&"attached_pic".to_string()));
    }

    #[test]
    fn missing_input_is_an_error_not_a_panic() {
        let plan = check(&FLAC24, Format::Mp3).unwrap();
        let r = convert(
            Path::new("/nonexistent/ffmpeg"),
            Path::new("/nonexistent/in.flac"),
            Path::new("/nonexistent/out.mp3"),
            &plan,
        );
        assert!(matches!(r, Err(Error::NotFound(_))));
    }

    /// Real conversion; runs only with `KRATE_FFMPEG` set.
    #[test]
    fn converts_with_real_ffmpeg() {
        let Some(ff) = std::env::var_os("KRATE_FFMPEG").map(PathBuf::from) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("oc-ffmpeg-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("tone.wav");
        let ok = Command::new(&ff)
            .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("sine=frequency=440:duration=1")
            .arg(&src)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let source = probe(&src).unwrap();
        assert!(source.lossless);
        for f in [
            Format::Flac,
            Format::Aiff,
            Format::Alac,
            Format::Aac,
            Format::Mp3,
        ] {
            let plan = check(&source, f).unwrap();
            let out = plan_output(&src, None, f).unwrap();
            convert(&ff, &src, &out, &plan).unwrap();
            assert!(out.metadata().unwrap().len() > 0, "{f:?}");
        }
        // The MP3 we just made must not convert up to FLAC.
        let mp3 = dir.join("tone.mp3");
        assert!(check(&probe(&mp3).unwrap(), Format::Flac).is_err());
        assert!(src.exists(), "original must stay");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
