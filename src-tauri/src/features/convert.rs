//! Audio conversion feature: preview what converting songs to another
//! format would do, then run it with the FFmpeg module. Only new files are
//! created; the library and the original files are never changed here.
//! The rules (no upconverting, output names) are in `krate_core::audio::ffmpeg`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use krate_core::audio::ffmpeg::{self, Format};
use krate_core::convert::relink;
use krate_core::convert::switch_run::{self, DjTarget, SwitchSet, SwitchTargets};
use krate_core::convert::{engine_dj, rekordbox_db};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::features::settings::get_settings;
use crate::state::*;

#[derive(Serialize)]
pub struct ConvertStatus {
    pub installed: bool,
    pub module_id: &'static str,
    /// This computer's Rekordbox library exists and writing to it is on.
    pub rekordbox_found: bool,
    /// This computer's Engine DJ library exists and writing to it is on.
    pub engine_found: bool,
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
    /// The file was converted but couldn't be prepared for switching.
    pub switch_error: Option<String>,
}

#[derive(Serialize)]
pub struct SkippedRow {
    pub path: String,
    pub reason: String,
}

#[derive(Serialize)]
pub struct LibSummary {
    pub switched: usize,
    pub skipped: Vec<SkippedRow>,
    pub error: Option<String>,
    pub backup_dir: Option<String>,
}

#[derive(Serialize)]
pub struct SwitchSummary {
    /// The set folder's name.
    pub id: String,
    pub created_at: i64,
    pub label: String,
    pub count: usize,
    pub undone: bool,
    pub rekordbox: Option<LibSummary>,
    pub engine: Option<LibSummary>,
    pub own: Option<LibSummary>,
}

#[derive(Serialize)]
pub struct ConvertRunResult {
    pub rows: Vec<ResultRow>,
    pub switch: Option<SwitchSummary>,
    /// The user stopped the run; songs not yet converted are marked failed.
    pub cancelled: bool,
}

/// Set by `convert_cancel`; a run or scan clears it when it starts and
/// checks it between songs.
static CANCEL: AtomicBool = AtomicBool::new(false);

const FORMAT_KEY: &str = "convert_format";
const SWITCH_KEY: &str = "convert_switch_libraries";
const AUTO_KEY: &str = "convert_auto";

#[derive(Serialize, Deserialize)]
pub struct ConvertSettings {
    pub format: Format,
    pub switch_libraries: bool,
    /// Convert songs to the default format as they are added to OpenCrate.
    #[serde(default)]
    pub auto_convert: bool,
}

fn format_name(f: Format) -> String {
    serde_json::to_value(f)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "aiff".into())
}

/// Saved settings; anything missing or unreadable falls back to the
/// defaults (AIFF, switch libraries on).
fn read_convert_settings(lib: &krate_core::library::Library) -> ConvertSettings {
    let format = lib
        .setting(FORMAT_KEY)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(serde_json::Value::String(v)).ok())
        .unwrap_or(Format::Aiff);
    let switch_libraries = lib
        .setting(SWITCH_KEY)
        .ok()
        .flatten()
        .map(|v| v != "0")
        .unwrap_or(true);
    let auto_convert = lib
        .setting(AUTO_KEY)
        .ok()
        .flatten()
        .is_some_and(|v| v == "1");
    ConvertSettings {
        format,
        switch_libraries,
        auto_convert,
    }
}

/// Is "convert new songs as they're added" on?
pub fn auto_convert_enabled(app: &AppHandle) -> bool {
    locked(&app.state::<AppState>())
        .map(|l| read_convert_settings(&l).auto_convert)
        .unwrap_or(false)
}

/// File extension of the default format.
pub fn default_extension(app: &AppHandle) -> String {
    locked(&app.state::<AppState>())
        .map(|l| read_convert_settings(&l).format.extension().to_string())
        .unwrap_or_else(|_| "aiff".into())
}

#[tauri::command]
pub fn convert_settings(app: AppHandle) -> CmdResult<ConvertSettings> {
    let state = app.state::<AppState>();
    let lib = locked(&state)?;
    Ok(read_convert_settings(&lib))
}

#[tauri::command]
pub fn convert_settings_set(app: AppHandle, settings: ConvertSettings) -> CmdResult<()> {
    {
        let state = app.state::<AppState>();
        let mut lib = locked(&state)?;
        lib.set_setting(FORMAT_KEY, &format_name(settings.format))?;
        lib.set_setting(
            SWITCH_KEY,
            if settings.switch_libraries { "1" } else { "0" },
        )?;
        lib.set_setting(AUTO_KEY, if settings.auto_convert { "1" } else { "0" })?;
    }
    log::info!(
        "convert settings: {}, switch libraries {}, auto convert {}",
        settings.format.extension(),
        settings.switch_libraries,
        settings.auto_convert
    );
    Ok(())
}

/// Stop the running conversion or scan after the current song.
#[tauri::command]
pub fn convert_cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

#[derive(Deserialize)]
pub struct ScanScope {
    /// One imported library; `None` with no playlists means everything.
    pub source_id: Option<i64>,
    /// Only the songs in these playlists (wins over `source_id`).
    #[serde(default)]
    pub playlist_ids: Vec<i64>,
}

#[derive(Serialize)]
pub struct ScanCandidate {
    pub track_id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub source_format: Option<Format>,
    pub source_bitrate_kbps: Option<u32>,
    pub target_bitrate_kbps: Option<u32>,
    pub size_bytes: u64,
}

#[derive(Serialize)]
pub struct RefusedGroup {
    pub reason: String,
    pub count: usize,
}

#[derive(Serialize)]
pub struct ScanResult {
    pub scanned: usize,
    pub candidates: Vec<ScanCandidate>,
    pub already_target_format: usize,
    pub refused: Vec<RefusedGroup>,
    pub missing: usize,
    pub cancelled: bool,
    pub total_bytes: u64,
}

/// The songs of a scope as (id, location, title, artist), each file once.
fn scope_tracks(
    lib: &krate_core::library::Library,
    scope: &ScanScope,
) -> CmdResult<Vec<(i64, String, String, String)>> {
    let filters: Vec<(Option<i64>, Option<i64>)> = if scope.playlist_ids.is_empty() {
        vec![(scope.source_id, None)]
    } else {
        scope
            .playlist_ids
            .iter()
            .map(|p| (None, Some(*p)))
            .collect()
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (source_id, playlist_id) in filters {
        for row in lib.track_refs(source_id, playlist_id)? {
            if seen.insert(row.1.clone()) {
                out.push(row);
            }
        }
    }
    Ok(out)
}

/// Find every file in a scope that can be converted. Read-only.
#[tauri::command]
pub async fn convert_scan(
    app: AppHandle,
    scope: ScanScope,
    format: Option<Format>,
) -> CmdResult<ScanResult> {
    use krate_core::convert::scan::{self, Verdict};
    blocking(move || {
        CANCEL.store(false, Ordering::SeqCst);
        let (tracks, format) = {
            let state = app.state::<AppState>();
            let lib = locked(&state)?;
            let format = format.unwrap_or_else(|| read_convert_settings(&lib).format);
            (scope_tracks(&lib, &scope)?, format)
        };
        let total = tracks.len();
        let _ = app.emit(
            "convert-scan-progress",
            serde_json::json!({ "done": 0, "total": total }),
        );
        let last = std::sync::Mutex::new(Instant::now());
        let verdicts: Vec<Option<(Verdict, u64)>> = krate_core::parallel::map_parallel(
            &tracks,
            |(_, location, _, _)| {
                if CANCEL.load(Ordering::SeqCst) {
                    return None;
                }
                let path = Path::new(location);
                let exists = path.is_file();
                let probe = if exists {
                    ffmpeg::probe(path).map_err(|e| e.to_string())
                } else {
                    Err(String::new())
                };
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                Some((scan::classify(exists, probe, format), size))
            },
            |done| {
                if let Ok(mut t) = last.lock()
                    && (t.elapsed() >= Duration::from_millis(100) || done == total)
                {
                    *t = Instant::now();
                    let _ = app.emit(
                        "convert-scan-progress",
                        serde_json::json!({ "done": done, "total": total }),
                    );
                }
            },
        );
        let cancelled = CANCEL.load(Ordering::SeqCst);
        let mut result = ScanResult {
            scanned: 0,
            candidates: Vec::new(),
            already_target_format: 0,
            refused: Vec::new(),
            missing: 0,
            cancelled,
            total_bytes: 0,
        };
        let mut reasons = Vec::new();
        for ((id, location, title, artist), v) in tracks.into_iter().zip(verdicts) {
            let Some((verdict, size)) = v else { continue };
            result.scanned += 1;
            match verdict {
                Verdict::Candidate {
                    source_format,
                    source_bitrate_kbps,
                    target_bitrate_kbps,
                } => {
                    result.total_bytes += size;
                    result.candidates.push(ScanCandidate {
                        track_id: id,
                        path: location,
                        title,
                        artist,
                        source_format,
                        source_bitrate_kbps,
                        target_bitrate_kbps,
                        size_bytes: size,
                    });
                }
                Verdict::AlreadyTarget => result.already_target_format += 1,
                Verdict::Refused(r) => reasons.push(r),
                Verdict::Missing => result.missing += 1,
            }
        }
        result.refused = scan::group_reasons(&reasons)
            .into_iter()
            .map(|(reason, count)| RefusedGroup { reason, count })
            .collect();
        log::info!(
            "convert scan: {} scanned, {} can be converted to {}",
            result.scanned,
            result.candidates.len(),
            format.extension()
        );
        Ok(result)
    })
    .await
}

fn lib_summary(o: &Option<switch_run::LibraryOutcome>) -> Option<LibSummary> {
    o.as_ref().map(|o| LibSummary {
        switched: o.report.switched,
        skipped: o
            .report
            .skipped
            .iter()
            .map(|(path, reason)| SkippedRow {
                path: path.clone(),
                reason: reason.clone(),
            })
            .collect(),
        error: o.error.clone(),
        backup_dir: o
            .backup_dir
            .as_ref()
            .map(|d| d.to_string_lossy().into_owned()),
    })
}

fn summarize(set: &SwitchSet) -> SwitchSummary {
    SwitchSummary {
        id: set
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        created_at: set.created_at,
        label: set.label.clone(),
        count: set.forward.len(),
        undone: set.undone_at.is_some(),
        rekordbox: lib_summary(&set.rekordbox),
        engine: lib_summary(&set.engine),
        own: lib_summary(&set.own),
    }
}

fn switch_sets_root(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(data_dir(app)?.join("switch-sets"))
}

/// This computer's Rekordbox `master.db`, if it exists and writing to it is on.
fn enabled_rekordbox(app: &AppHandle) -> CmdResult<Option<PathBuf>> {
    let settings = get_settings(app.state::<AppState>())?;
    Ok(if settings.write_rekordbox_db {
        krate_core::parsers::rekordbox_db::detect().map(|l| l.db_path)
    } else {
        None
    })
}

/// This computer's Engine DJ library folder, if it exists and writing is on.
fn enabled_engine(app: &AppHandle) -> CmdResult<Option<PathBuf>> {
    let settings = get_settings(app.state::<AppState>())?;
    Ok(if settings.write_engine_db {
        krate_core::parsers::engine_dj::detect()
    } else {
        None
    })
}

fn modules_root(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(data_dir(app)?.join("modules"))
}

#[tauri::command]
pub fn convert_status(app: AppHandle) -> CmdResult<ConvertStatus> {
    Ok(ConvertStatus {
        installed: ffmpeg::find(&modules_root(&app)?).is_some(),
        module_id: ffmpeg::MODULE_ID,
        rekordbox_found: enabled_rekordbox(&app)?.is_some(),
        engine_found: enabled_engine(&app)?.is_some(),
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
    format: Option<Format>,
    switch_libraries: Option<bool>,
) -> CmdResult<ConvertRunResult> {
    blocking(move || {
        convert_blocking(
            &app,
            track_ids,
            format,
            switch_libraries,
            "convert-progress",
        )
    })
    .await
}

/// Convert these songs (and switch the libraries) on the calling thread.
/// Progress goes out as `progress_event`.
pub fn convert_blocking(
    app: &AppHandle,
    track_ids: Vec<i64>,
    format: Option<Format>,
    switch_libraries: Option<bool>,
    progress_event: &str,
) -> CmdResult<ConvertRunResult> {
    {
        CANCEL.store(false, Ordering::SeqCst);
        let (format, switch_libraries) = {
            let state = app.state::<AppState>();
            let saved = read_convert_settings(&*locked(&state)?);
            (
                format.unwrap_or(saved.format),
                switch_libraries.unwrap_or(saved.switch_libraries),
            )
        };
        let ffmpeg_exe = ffmpeg::find(&modules_root(app)?).ok_or_else(|| {
            CommandError("FFmpeg is missing from this installation; reinstall OpenCrate".into())
        })?;
        // Copy the locations out so the library lock isn't held while converting.
        let infos = locked(&app.state::<AppState>())?.track_infos(&track_ids)?;
        let backups = backups_root(app)?;
        let rekordbox_db_path = if switch_libraries {
            enabled_rekordbox(app)?
        } else {
            None
        };
        let engine_dir = if switch_libraries {
            enabled_engine(app)?
        } else {
            None
        };
        if switch_libraries {
            // Refuse before converting anything, so nothing is half done.
            let locations: Vec<String> = infos.iter().map(|t| t.location.clone()).collect();
            if let Some(db) = &rekordbox_db_path
                && rekordbox_db::count_tracks(db, &locations).unwrap_or(0) > 0
                && rbox_running()
            {
                return Err(CommandError(
                    "Rekordbox is open. Close it so OpenCrate can switch its tracks to the converted files, or untick 'Switch libraries'.".into(),
                ));
            }
            if let Some(dir) = &engine_dir
                && engine_dj::count_tracks(dir, &locations).unwrap_or(0) > 0
                && engine_dj::is_engine_running()
            {
                return Err(CommandError(
                    "Engine DJ is open. Close it so OpenCrate can switch its tracks to the converted files, or untick 'Switch libraries'.".into(),
                ));
            }
        }
        let total = track_ids.len();
        let mut out = Vec::with_capacity(total);
        let mut cancelled = false;
        for (i, id) in track_ids.iter().enumerate() {
            if CANCEL.load(Ordering::SeqCst) {
                cancelled = true;
            }
            if cancelled {
                out.push(ResultRow {
                    track_id: *id,
                    ok: false,
                    new_path: None,
                    error: Some("cancelled".into()),
                    switch_error: None,
                });
                continue;
            }
            let info = infos.iter().find(|t| t.id == *id);
            let current = info
                .map(|t| format!("{} - {}", t.artist, t.title))
                .unwrap_or_default();
            let _ = app.emit(
                progress_event,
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
                    switch_error: None,
                },
                Err(e) => {
                    log::warn!("conversion of track {id} failed: {e}");
                    ResultRow {
                        track_id: *id,
                        ok: false,
                        new_path: None,
                        error: Some(e),
                        switch_error: None,
                    }
                }
            });
        }
        let _ = app.emit(
            progress_event,
            serde_json::json!({ "done": total, "total": total, "current": "" }),
        );
        log::info!(
            "converted {} of {total} songs to {}",
            out.iter().filter(|r| r.ok).count(),
            format.extension()
        );
        let mut summary = None;
        if switch_libraries {
            let mut pairs = Vec::new();
            for (row, id) in out.iter_mut().zip(&track_ids) {
                let (true, Some(new), Some(info)) = (
                    row.ok,
                    row.new_path.as_deref(),
                    infos.iter().find(|t| t.id == *id),
                ) else {
                    continue;
                };
                match relink::pair(Path::new(&info.location), Path::new(new)) {
                    Ok(p) => pairs.push(p),
                    Err(e) => row.switch_error = Some(e.to_string()),
                }
            }
            if !pairs.is_empty() {
                let targets = SwitchTargets {
                    rekordbox: rekordbox_db_path.as_deref().map(|path| DjTarget {
                        path,
                        backups_root: &backups,
                    }),
                    engine: engine_dir.as_deref().map(|path| DjTarget {
                        path,
                        backups_root: &backups,
                    }),
                };
                // The files are already converted: a failure here must not
                // throw those results away. Say so on each row instead.
                let attempt = (|| -> CmdResult<_> {
                    let state = app.state::<AppState>();
                    let mut lib = locked(&state)?;
                    Ok(switch_run::run(
                        &switch_sets_root(app)?,
                        &format!("Convert to {}", format.extension()),
                        pairs,
                        targets,
                        Some(&mut *lib),
                    )?)
                })();
                match attempt {
                    Ok(set) => summary = Some(summarize(&set)),
                    Err(e) => {
                        log::warn!("switching to converted files failed: {}", e.0);
                        for row in out.iter_mut().filter(|r| r.ok && r.switch_error.is_none()) {
                            row.switch_error = Some(format!("not switched: {}", e.0));
                        }
                    }
                }
            }
        }
        Ok(ConvertRunResult {
            rows: out,
            switch: summary,
            cancelled,
        })
    }
}

#[tauri::command]
pub async fn switch_history(app: AppHandle) -> CmdResult<Vec<SwitchSummary>> {
    blocking(move || {
        let sets = switch_run::list(&switch_sets_root(&app)?)?;
        Ok(sets.iter().map(summarize).collect())
    })
    .await
}

#[tauri::command]
pub async fn switch_undo(app: AppHandle, id: String) -> CmdResult<SwitchSummary> {
    blocking(move || {
        let root = switch_sets_root(&app)?;
        let mut set = switch_run::list(&root)?
            .into_iter()
            .find(|s| s.dir.file_name().is_some_and(|n| n.to_string_lossy() == id))
            .ok_or_else(|| CommandError("that switch isn't in the history".into()))?;
        let touched = |o: &Option<switch_run::LibraryOutcome>| {
            o.as_ref().is_some_and(|o| o.report.switched > 0)
        };
        let rekordbox_db_path = enabled_rekordbox(&app)?;
        let engine_dir = enabled_engine(&app)?;
        if touched(&set.rekordbox) {
            if rekordbox_db_path.is_none() {
                return Err(CommandError(
                    "Rekordbox's library was switched but can't be found (or writing to it is off in Settings), so the switch can't be undone.".into(),
                ));
            }
            if rbox_running() {
                return Err(CommandError(
                    "Rekordbox is open. Close it so OpenCrate can undo the switch.".into(),
                ));
            }
        }
        if touched(&set.engine) {
            if engine_dir.is_none() {
                return Err(CommandError(
                    "Engine DJ's library was switched but can't be found (or writing to it is off in Settings), so the switch can't be undone.".into(),
                ));
            }
            if engine_dj::is_engine_running() {
                return Err(CommandError(
                    "Engine DJ is open. Close it so OpenCrate can undo the switch.".into(),
                ));
            }
        }
        let backups = backups_root(&app)?;
        let targets = SwitchTargets {
            rekordbox: rekordbox_db_path.as_deref().map(|path| DjTarget {
                path,
                backups_root: &backups,
            }),
            engine: engine_dir.as_deref().map(|path| DjTarget {
                path,
                backups_root: &backups,
            }),
        };
        let state = app.state::<AppState>();
        let mut lib = locked(&state)?;
        switch_run::undo(&mut set, targets, Some(&mut *lib))?;
        log::info!("undid the switch '{}'", set.label);
        Ok(summarize(&set))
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
