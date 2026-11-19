//! Audio conversion feature: preview what converting songs to another
//! format would do, then run it with the FFmpeg module. Only new files are
//! created; the library and the original files are never changed here.
//! The rules (no upconverting, output names) are in `krate_core::audio::ffmpeg`.

use std::path::{Path, PathBuf};

use krate_core::audio::ffmpeg::{self, Format};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::*;

#[derive(Serialize)]
pub struct ConvertStatus {
    pub installed: bool,
    pub module_id: &'static str,
}

#[derive(Serialize)]
pub struct PreviewRow {
    pub track_id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub source_format: Option<Format>,
    pub lossless: bool,
    pub source_bitrate_kbps: Option<u32>,
    pub allowed: bool,
    pub reason: Option<String>,
    pub target_path: Option<String>,
    pub target_bitrate_kbps: Option<u32>,
}

#[derive(Serialize)]
pub struct ResultRow {
    pub track_id: i64,
    pub ok: bool,
    pub new_path: Option<String>,
    pub error: Option<String>,
}

fn modules_root(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(data_dir(app)?.join("modules"))
}

#[tauri::command]
pub fn convert_status(app: AppHandle) -> CmdResult<ConvertStatus> {
    Ok(ConvertStatus {
        installed: ffmpeg::find(&modules_root(&app)?).is_some(),
        module_id: ffmpeg::MODULE_ID,
    })
}

/// Check one file against the quality rule and pick its output name.
fn preview_one(info: &krate_core::library::TrackInfo, format: Format) -> PreviewRow {
    let mut row = PreviewRow {
        track_id: info.id,
        path: info.location.clone(),
        title: info.title.clone(),
        artist: info.artist.clone(),
        source_format: None,
        lossless: false,
        source_bitrate_kbps: None,
        allowed: false,
        reason: None,
        target_path: None,
        target_bitrate_kbps: None,
    };
    let path = Path::new(&info.location);
    if !path.is_file() {
        row.reason = Some("the file is missing".into());
        return row;
    }
    let source = match ffmpeg::probe(path) {
        Ok(s) => s,
        Err(e) => {
            row.reason = Some(format!("can't read the file: {e}"));
            return row;
        }
    };
    row.source_format = source.format;
    row.lossless = source.lossless;
    row.source_bitrate_kbps = source.bitrate_kbps;
    match ffmpeg::check(&source, format) {
        Ok(plan) => match ffmpeg::plan_output(path, None, format) {
            Ok(target) => {
                row.allowed = true;
                row.target_bitrate_kbps = plan.bitrate_kbps;
                row.target_path = Some(target.to_string_lossy().into_owned());
            }
            Err(e) => row.reason = Some(e.to_string()),
        },
        Err(e) => row.reason = Some(e.to_string()),
    }
    row
}

/// Two tracks in one batch can plan the same output name (the disk check
/// can't see files that don't exist yet). Number the later ones the way
/// `plan_output` will when it runs: `name (2).ext`.
fn dedupe_targets(rows: &mut [PreviewRow]) {
    let mut taken = std::collections::HashSet::new();
    for row in rows.iter_mut() {
        let Some(target) = row.target_path.clone() else {
            continue;
        };
        let path = Path::new(&target);
        let mut candidate = target.clone();
        let mut n = 2;
        while !taken.insert(candidate.clone()) {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let ext = path
                .extension()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            // Same folder, numbered name.
            candidate = path
                .with_file_name(format!("{stem} ({n}).{ext}"))
                .to_string_lossy()
                .into_owned();
            n += 1;
        }
        row.target_path = Some(candidate);
    }
}

#[tauri::command]
pub async fn convert_preview(
    app: AppHandle,
    track_ids: Vec<i64>,
    format: Format,
) -> CmdResult<Vec<PreviewRow>> {
    blocking(move || {
        let infos = locked(&app.state::<AppState>())?.track_infos(&track_ids)?;
        let mut rows: Vec<PreviewRow> = infos.iter().map(|i| preview_one(i, format)).collect();
        dedupe_targets(&mut rows);
        Ok(rows)
    })
    .await
}

#[tauri::command]
pub async fn convert_run(
    app: AppHandle,
    track_ids: Vec<i64>,
    format: Format,
) -> CmdResult<Vec<ResultRow>> {
    blocking(move || {
        let ffmpeg_exe = ffmpeg::find(&modules_root(&app)?).ok_or_else(|| {
            CommandError("FFmpeg is missing from this installation; reinstall OpenCrate".into())
        })?;
        // Copy the locations out so the library lock isn't held while converting.
        let infos = locked(&app.state::<AppState>())?.track_infos(&track_ids)?;
        let total = track_ids.len();
        let mut out = Vec::with_capacity(total);
        for (i, id) in track_ids.iter().enumerate() {
            let info = infos.iter().find(|t| t.id == *id);
            let current = info
                .map(|t| format!("{} - {}", t.artist, t.title))
                .unwrap_or_default();
            let _ = app.emit(
                "convert-progress",
                serde_json::json!({ "done": i, "total": total, "current": current }),
            );
            let result = match info {
                None => Err("the song isn't in the library".to_string()),
                Some(t) => convert_one(&ffmpeg_exe, &t.location, format),
            };
            out.push(match result {
                Ok(p) => ResultRow {
                    track_id: *id,
                    ok: true,
                    new_path: Some(p),
                    error: None,
                },
                Err(e) => {
                    log::warn!("conversion of track {id} failed: {e}");
                    ResultRow {
                        track_id: *id,
                        ok: false,
                        new_path: None,
                        error: Some(e),
                    }
                }
            });
        }
        let _ = app.emit(
            "convert-progress",
            serde_json::json!({ "done": total, "total": total, "current": "" }),
        );
        log::info!(
            "converted {} of {total} songs to {}",
            out.iter().filter(|r| r.ok).count(),
            format.extension()
        );
        Ok(out)
    })
    .await
}

/// Re-check and convert one file (never trusts the preview).
fn convert_one(ffmpeg_exe: &Path, location: &str, format: Format) -> Result<String, String> {
    let input = Path::new(location);
    if !input.is_file() {
        return Err("the file is missing".into());
    }
    let source = ffmpeg::probe(input).map_err(|e| e.to_string())?;
    let plan = ffmpeg::check(&source, format).map_err(|e| e.to_string())?;
    let output = ffmpeg::plan_output(input, None, format).map_err(|e| e.to_string())?;
    ffmpeg::convert(ffmpeg_exe, input, &output, &plan).map_err(|e| e.to_string())?;
    Ok(output.to_string_lossy().into_owned())
}
