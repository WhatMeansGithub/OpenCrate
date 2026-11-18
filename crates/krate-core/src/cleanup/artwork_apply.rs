//! Applying cover changes (found online, or shrunk), and undoing them.
//!
//! Same idea as [`super::apply`], but the change is one embedded cover per
//! file instead of text fields: each audio file is backed up first (tags +
//! artwork, or the whole file, see `backup::files`), the new front cover is
//! written with `audio::artwork_write`, and Engine DJ's `AlbumArt` row is
//! re-derived from the file. Undo restores the files byte for byte and then
//! re-derives Engine's rows again, so the two can't drift apart.
//!
//! Layout: `<root>/artwork/<YYYYMMDD-HHMMSS>/{changes.json, 0.prefix, ...}`
//! (a sub-folder, so the text change sets' `list` never sees these).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::apply::{EngineOutcome, EngineTarget};
use crate::audio::artwork::{self, ImageFormat, ImageInfo};
use crate::audio::artwork_write;
use crate::backup::files::{self, FileSnapshot, Mode};
use crate::backup::{self, Target, write_atomically};
use crate::convert::engine_dj;
use crate::util::{now_unix, utc_from_unix};
use crate::{Error, Result};

/// A cover to put into one file. `jpeg` is already the final image (see
/// [`artwork_write::shrink_cover`]).
pub struct Job {
    pub location: String,
    pub display: String,
    pub jpeg: Vec<u8>,
    /// Short descriptions for the history ("1400x1400 JPEG, 1.2 MB").
    pub before: String,
    pub after: String,
}

/// Why a cover is on the shrink list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShrinkReason {
    /// More pixels or bytes than players need.
    TooBig,
    /// A CMYK JPEG: many players show nothing or wrong colours.
    Cmyk,
    /// Not a JPEG or PNG we know.
    UnknownFormat,
    /// A PNG of normal size: players mostly cope, JPEG is just smaller.
    Png,
    /// A progressive JPEG of normal size: only a few older players mind.
    Progressive,
}

/// What shrinking a cover would do, for the preview.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ShrinkPlan {
    pub reason: ShrinkReason,
    pub before_bytes: usize,
    pub after_bytes: usize,
    /// The cover isn't a plain baseline JPEG today (progressive, CMYK, PNG
    /// or unknown), so shrinking also makes it show on every player.
    pub fixes_compatibility: bool,
    /// Worth doing without asking: the result is smaller, or the cover is
    /// one players can't show. Re-encoding a JPEG is lossy, so a cover
    /// that is only progressive (or a small PNG) and wouldn't get smaller
    /// is left to the user.
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub location: String,
    pub display: String,
    pub before: String,
    pub after: String,
    /// `None` if backing up failed (then the file wasn't touched).
    pub snapshot: Option<FileSnapshot>,
    pub error: Option<String>,
}

impl Entry {
    pub fn applied(&self) -> bool {
        self.snapshot.is_some() && self.error.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtworkSet {
    pub dir: PathBuf,
    pub created_at: i64,
    pub mode: Mode,
    /// Where the covers came from, e.g. "Missing artwork" or "Shrink artwork".
    pub label: String,
    pub entries: Vec<Entry>,
    pub engine: Option<EngineOutcome>,
    pub undone_at: Option<i64>,
    pub stopped: bool,
}

impl ArtworkSet {
    fn save(&self) -> Result<()> {
        write_atomically(
            &self.dir.join("changes.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
    pub fn applied_count(&self) -> usize {
        self.entries.iter().filter(|e| e.applied()).count()
    }
}

/// Longest side of a cover we write: sharp on a player's screen, small in
/// the file (a baseline JPEG this size is typically 50-150 KB).
pub const COVER_PX: u32 = 800;

/// Same limits as Health's artwork checks.
const LARGE_BYTES: usize = 1024 * 1024;
const LARGE_PIXELS: u32 = 1500;

/// "1400x1400 JPEG, 1.2 MB" - for previews and the history.
pub fn describe(info: &ImageInfo) -> String {
    let format = match info.format {
        ImageFormat::Jpeg if info.progressive => "progressive JPEG",
        ImageFormat::Jpeg if info.cmyk => "CMYK JPEG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Png => "PNG",
        ImageFormat::Other => "unknown format",
    };
    let size = if info.bytes >= 1024 * 1024 {
        format!("{:.1} MB", info.bytes as f64 / 1_048_576.0)
    } else {
        format!("{} KB", info.bytes / 1024)
    };
    format!("{}x{} {format}, {size}", info.width, info.height)
}

/// Whether a cover is one of the things Health flags: too big, not a
/// plain JPEG, or a progressive one.
pub fn needs_shrink(info: &ImageInfo) -> bool {
    info.bytes > LARGE_BYTES
        || info.width > LARGE_PIXELS
        || info.height > LARGE_PIXELS
        || info.format != ImageFormat::Jpeg
        || info.progressive
        || info.cmyk
}

/// A cover as a small `data:` URL for the screen (a baseline JPEG, longest
/// side `max_px`), for pictures that are files or database rows rather than
/// web addresses. `None` if the image can't be decoded.
pub fn preview_data_url(image: &[u8], max_px: u32) -> Option<String> {
    use base64::Engine as _;
    let jpeg = artwork_write::shrink_cover(image, max_px).ok()?;
    Some(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(jpeg)
    ))
}

/// Why `info` needs shrinking, most serious first. `None` if it doesn't.
pub fn shrink_reason(info: &ImageInfo) -> Option<ShrinkReason> {
    if !needs_shrink(info) {
        return None;
    }
    Some(if info.cmyk {
        ShrinkReason::Cmyk
    } else if info.format == ImageFormat::Other {
        ShrinkReason::UnknownFormat
    } else if info.bytes > LARGE_BYTES || info.width > LARGE_PIXELS || info.height > LARGE_PIXELS {
        ShrinkReason::TooBig
    } else if info.format == ImageFormat::Png {
        ShrinkReason::Png
    } else {
        ShrinkReason::Progressive
    })
}

/// [`shrink_job`] plus what the preview needs to say whether it's worth it.
pub fn shrink_plan(location: &str, display: &str) -> Result<Option<(Job, ShrinkPlan)>> {
    let Some(current) = artwork::embedded(Path::new(location)) else {
        return Ok(None);
    };
    let info = artwork::inspect(&current);
    let Some(reason) = shrink_reason(&info) else {
        return Ok(None);
    };
    let jpeg = artwork_write::shrink_cover(&current, COVER_PX)?;
    let after_bytes = jpeg.len();
    let recommended = match reason {
        // Players can't show these properly: always worth fixing.
        ShrinkReason::Cmyk | ShrinkReason::UnknownFormat => true,
        ShrinkReason::TooBig => after_bytes < info.bytes,
        // Re-encoding a JPEG is lossy, so only when it clearly pays off
        // (resized, at least 20% smaller). Same size and a few KB more, as
        // for most progressive JPEGs, is left to the user.
        ShrinkReason::Png | ShrinkReason::Progressive => after_bytes * 5 < info.bytes * 4,
    };
    let job = Job {
        location: location.to_string(),
        display: display.to_string(),
        before: describe(&info),
        after: describe(&artwork::inspect(&jpeg)),
        jpeg,
    };
    Ok(Some((
        job,
        ShrinkPlan {
            reason,
            before_bytes: info.bytes,
            after_bytes,
            fixes_compatibility: info.format != ImageFormat::Jpeg || info.progressive || info.cmyk,
            recommended,
        },
    )))
}

/// The job that repairs `location`'s embedded cover, or `None` when it
/// has none or needs nothing. Reads the file; changes nothing.
pub fn shrink_job(location: &str, display: &str) -> Result<Option<Job>> {
    let Some(current) = artwork::embedded(Path::new(location)) else {
        return Ok(None);
    };
    let info = artwork::inspect(&current);
    if !needs_shrink(&info) {
        return Ok(None);
    }
    let jpeg = artwork_write::shrink_cover(&current, COVER_PX)?;
    let after = describe(&artwork::inspect(&jpeg));
    Ok(Some(Job {
        location: location.to_string(),
        display: display.to_string(),
        jpeg,
        before: describe(&info),
        after,
    }))
}

/// The job that gives `location` a cover downloaded from `image` (any
/// JPEG or PNG; it is shrunk to [`COVER_PX`] first).
pub fn new_cover_job(location: &str, display: &str, image: &[u8]) -> Result<Job> {
    let before = match artwork::embedded(Path::new(location)) {
        Some(c) => describe(&artwork::inspect(&c)),
        None => "no artwork".to_string(),
    };
    let jpeg = artwork_write::shrink_cover(image, COVER_PX)?;
    let after = describe(&artwork::inspect(&jpeg));
    Ok(Job {
        location: location.to_string(),
        display: display.to_string(),
        jpeg,
        before,
        after,
    })
}

fn root_of(tag_backups_root: &Path) -> PathBuf {
    tag_backups_root.join("artwork")
}

/// Write each job's cover into its file, then update Engine DJ (if given).
/// `progress(done, total)` after each file; `should_stop()` before each.
/// A file that fails is reported in its entry and left untouched.
pub fn apply(
    jobs: &[Job],
    label: &str,
    mode: Mode,
    tag_backups_root: &Path,
    engine: Option<EngineTarget<'_>>,
    mut progress: impl FnMut(usize, usize),
    should_stop: impl Fn() -> bool,
) -> Result<ArtworkSet> {
    let root = root_of(tag_backups_root);
    let created_at = now_unix();
    let (y, mo, d, h, mi, s) = utc_from_unix(created_at);
    let stamp = format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}");
    let mut dir = root.join(&stamp);
    let mut n = 1;
    while dir.exists() {
        n += 1;
        dir = root.join(format!("{stamp}-{n}"));
    }
    fs::create_dir_all(&dir)?;
    let mut set = ArtworkSet {
        dir: dir.clone(),
        created_at,
        mode,
        label: label.to_string(),
        entries: Vec::new(),
        engine: None,
        undone_at: None,
        stopped: false,
    };

    for (i, job) in jobs.iter().enumerate() {
        if should_stop() {
            set.stopped = true;
            set.save()?;
            break;
        }
        let path = Path::new(&job.location);
        let mut entry = Entry {
            location: job.location.clone(),
            display: job.display.clone(),
            before: job.before.clone(),
            after: job.after.clone(),
            snapshot: None,
            error: None,
        };
        match files::snapshot(path, &dir, &i.to_string(), mode) {
            Err(e) => entry.error = Some(format!("couldn't back up the file: {e}")),
            Ok(snap) => {
                entry.snapshot = Some(snap);
                // Record the backup before touching the file, so an
                // interruption here can still be undone.
                set.entries.push(entry.clone());
                set.save()?;
                set.entries.pop();
                // The writer works on a copy, so on failure the file is unchanged.
                if let Err(e) = artwork_write::set_front_cover(path, &job.jpeg) {
                    entry.error = Some(e.to_string());
                }
            }
        }
        set.entries.push(entry);
        set.save()?;
        progress(i + 1, jobs.len());
    }

    if let Some(engine) = &engine {
        let files: Vec<String> = set
            .entries
            .iter()
            .filter(|e| e.applied())
            .map(|e| e.location.clone())
            .collect();
        set.engine = Some(update_engine(engine, &files, "before artwork"));
        set.save()?;
    }
    log::info!(
        "Artwork \"{label}\": {} of {} files changed",
        set.applied_count(),
        jobs.len()
    );
    Ok(set)
}

fn update_engine(engine: &EngineTarget<'_>, files: &[String], reason: &str) -> EngineOutcome {
    let mut outcome = EngineOutcome {
        library_dir: engine.library_dir.to_path_buf(),
        tracks_updated: 0,
        backup_dir: None,
        error: None,
    };
    let result = (|| -> Result<()> {
        // Only back up and write if Engine actually has some of these tracks.
        if files.is_empty() || engine_dj::count_tracks(engine.library_dir, files)? == 0 {
            return Ok(());
        }
        let target = Target::EngineDj {
            library_dir: engine.library_dir.to_path_buf(),
        };
        let proof = backup::create(&target, engine.backups_root, reason)?;
        outcome.backup_dir = Some(proof.dir().to_path_buf());
        outcome.tracks_updated =
            engine_dj::update_covers(engine.library_dir, files, &proof, engine.backups_root)?;
        Ok(())
    })();
    if let Err(e) = result {
        outcome.error = Some(e.to_string());
    }
    outcome
}

/// All artwork change sets, newest first.
pub fn list(tag_backups_root: &Path) -> Result<Vec<ArtworkSet>> {
    let mut out = Vec::new();
    let Ok(dirs) = fs::read_dir(root_of(tag_backups_root)) else {
        return Ok(out);
    };
    for d in dirs.flatten() {
        if let Ok(bytes) = fs::read(d.path().join("changes.json"))
            && let Ok(mut set) = serde_json::from_slice::<ArtworkSet>(&bytes)
        {
            set.dir = d.path();
            out.push(set);
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.created_at));
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Undone {
    pub files_restored: usize,
    /// Files that couldn't be restored, with the reason.
    pub failed: Vec<(String, String)>,
    pub engine: Option<EngineOutcome>,
}

/// Restore every file byte for byte, then point Engine DJ at the restored
/// covers.
pub fn undo(set: &ArtworkSet, engine: Option<EngineTarget<'_>>) -> Result<Undone> {
    if set.undone_at.is_some() {
        return Err(Error::Unsupported(
            "this change set was already undone".into(),
        ));
    }
    let mut result = Undone {
        files_restored: 0,
        failed: Vec::new(),
        engine: None,
    };
    let mut restored = Vec::new();
    for entry in &set.entries {
        // Includes entries whose write failed: restoring an unchanged file
        // is a harmless no-op, and covers interrupted runs.
        let Some(snap) = &entry.snapshot else {
            continue;
        };
        match files::restore(snap) {
            Ok(()) => {
                result.files_restored += 1;
                if entry.applied() {
                    restored.push(entry.location.clone());
                }
            }
            Err(e) => result.failed.push((entry.display.clone(), e.to_string())),
        }
    }
    let touched = set.engine.as_ref().is_some_and(|o| o.tracks_updated > 0);
    if let (Some(engine), true) = (&engine, touched) {
        result.engine = Some(update_engine(engine, &restored, "before undoing artwork"));
    }
    let mut marked = set.clone();
    marked.undone_at = Some(now_unix());
    marked.save()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(
        format: ImageFormat,
        px: u32,
        bytes: usize,
        progressive: bool,
        cmyk: bool,
    ) -> ImageInfo {
        ImageInfo {
            format,
            width: px,
            height: px,
            bytes,
            progressive,
            cmyk,
        }
    }

    #[test]
    fn shrink_reasons() {
        let big = info(ImageFormat::Jpeg, 1600, 300_000, false, false);
        assert_eq!(shrink_reason(&big), Some(ShrinkReason::TooBig));
        let prog = info(ImageFormat::Jpeg, 600, 50_000, true, false);
        assert_eq!(shrink_reason(&prog), Some(ShrinkReason::Progressive));
        let png = info(ImageFormat::Png, 225, 3_000, false, false);
        assert_eq!(shrink_reason(&png), Some(ShrinkReason::Png));
        let cmyk = info(ImageFormat::Jpeg, 600, 50_000, false, true);
        assert_eq!(shrink_reason(&cmyk), Some(ShrinkReason::Cmyk));
        let fine = info(ImageFormat::Jpeg, 600, 50_000, false, false);
        assert_eq!(shrink_reason(&fine), None);
    }

    #[test]
    fn failed_write_leaves_file_and_can_be_undone() {
        let tmp = tempfile::tempdir().unwrap();
        // Not audio: the cover writer refuses, the file must stay identical.
        let file = tmp.path().join("a.mp3");
        fs::write(&file, b"not really audio").unwrap();
        let jobs = [Job {
            location: file.to_string_lossy().into_owned(),
            display: "A".into(),
            jpeg: vec![0xFF, 0xD8, 0xFF, 0xD9],
            before: "none".into(),
            after: "new".into(),
        }];
        let set = apply(
            &jobs,
            "test",
            Mode::Full,
            tmp.path(),
            None,
            |_, _| {},
            || false,
        )
        .unwrap();
        assert_eq!(set.entries.len(), 1);
        assert!(set.entries[0].error.is_some());
        assert_eq!(fs::read(&file).unwrap(), b"not really audio");
        assert_eq!(list(tmp.path()).unwrap().len(), 1);
        let undone = undo(&set, None).unwrap();
        assert_eq!(undone.files_restored, 1);
        assert!(list(tmp.path()).unwrap()[0].undone_at.is_some());
    }
}
