//! Exporting playlists to a USB stick in Rekordbox's formats, readable by
//! CDJs and other players: `export.pdb` + analysis files (older players)
//! and OneLibrary (`exportLibrary.db`, newer players), with the audio
//! copied. Built on `baken-export` (MIT), which matched Rekordbox's own
//! export field for field (ROADMAP M6): Krate writes its library as a
//! Rekordbox XML (`convert::rekordbox_xml`) for it and points it at
//! Rekordbox's analysis files.
//!
//! Rules (developer, 2026-10-21): only ever started by hand, always from
//! the library on the computer. The stick's database is rebuilt, so
//! playlists already on the stick that the computer's library also has
//! are exported again with the chosen ones; the others are listed in the
//! preview as leaving the stick's list (their audio stays). The stick's
//! database files are backed up first. Player settings on the stick are
//! left alone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::ParsedLibrary;
use crate::parsers::{rekordbox_pdb, rekordbox_usb};
use crate::sync::playlists::{SEP, snapshot};
use crate::{Error, Result};

/// What an export will do (or did), for the preview.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StickSummary {
    /// Playlists written to the stick (path "Folder / Name").
    pub playlists: Vec<String>,
    /// Of those, ones already on the stick, exported again.
    pub kept_from_stick: Vec<String>,
    /// Playlists on the stick that the computer's library doesn't have:
    /// they leave the stick's list (their audio stays on the stick).
    pub dropped_from_stick: Vec<String>,
    /// Tracks the export writes.
    pub tracks: usize,
    /// Tracks left out, with why (e.g. not analysed in Rekordbox).
    pub skipped: Vec<(String, String)>,
}

/// What an export did.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StickResult {
    pub summary: StickSummary,
    /// Audio files copied, and ones already on the stick unchanged.
    pub copied: usize,
    pub kept: usize,
    pub analysis_files: usize,
    /// The OneLibrary database (newer players) was written.
    pub onelibrary: bool,
    pub onelibrary_error: Option<String>,
    /// Where the stick's previous database files were backed up.
    pub backup_dir: Option<String>,
}

/// Playlist paths already in the stick's Rekordbox export (empty if none).
pub fn stick_playlists(stick: &Path) -> Vec<String> {
    let lib = rekordbox_usb::parse(stick).or_else(|_| rekordbox_pdb::parse(stick));
    lib.map(|l| {
        snapshot(&l)
            .into_iter()
            .filter(|(_, e)| !e.folder)
            .map(|(p, _)| p)
            .collect()
    })
    .unwrap_or_default()
}

/// "Folder / Name" → baken's "Folder/Name".
fn baken_path(path: &str) -> String {
    path.split(SEP).collect::<Vec<_>>().join("/")
}

/// Everything an export needs, worked out without writing to the stick.
pub struct StickPlan {
    pub summary: StickSummary,
    plan: baken_export::Plan,
    /// Holds the temporary XML for as long as the plan lives.
    _work: tempfile::TempDir,
}

/// Plan exporting `chosen` playlists (paths) of `lib` (a Rekordbox
/// library whose analysis files are under `analysis_root`, its `share`
/// folder) to the stick mounted at `stick`. `lib` must have been read with
/// its analysis files: tracks are matched to them by file name and
/// beatgrid.
pub fn plan(
    lib: &ParsedLibrary,
    analysis_root: &Path,
    stick: &Path,
    chosen: &[String],
) -> Result<StickPlan> {
    if !stick.is_dir() {
        return Err(Error::NotFound(stick.to_path_buf()));
    }
    let on_computer: BTreeSet<String> = snapshot(lib)
        .into_iter()
        .filter(|(_, e)| !e.folder)
        .map(|(p, _)| p)
        .collect();
    let chosen: BTreeSet<String> = chosen.iter().cloned().collect();
    if let Some(missing) = chosen.iter().find(|p| !on_computer.contains(*p)) {
        return Err(Error::Unsupported(format!(
            "there's no playlist \"{missing}\" in this library"
        )));
    }
    let on_stick = stick_playlists(stick);
    let mut summary = StickSummary::default();
    let mut write: BTreeSet<String> = chosen.clone();
    for p in on_stick {
        if on_computer.contains(&p) {
            if !chosen.contains(&p) {
                summary.kept_from_stick.push(p.clone());
            }
            write.insert(p);
        } else {
            summary.dropped_from_stick.push(p);
        }
    }
    summary.playlists = write.iter().cloned().collect();

    let work = tempfile::Builder::new().prefix("krate-stick-").tempdir()?;
    let xml = work.path().join("collection.xml");
    std::fs::write(
        &xml,
        crate::convert::rekordbox_xml::write(lib, Some(&summary.playlists)),
    )?;
    let options = baken_export::Options {
        xml,
        device: stick.to_path_buf(),
        playlists: summary.playlists.iter().map(|p| baken_path(p)).collect(),
        // baken looks for <root>/<xx>/<id>/ANLZ0000.DAT.
        anlz_roots: vec![{
            let usbanlz = analysis_root.join("PIONEER/USBANLZ");
            if usbanlz.is_dir() {
                usbanlz
            } else {
                analysis_root.to_path_buf()
            }
        }],
        no_settings: true,
        onelibrary: true,
        artwork: true,
        ..Default::default()
    };
    let plan = baken_export::plan(&options)
        .map_err(|e| Error::Unsupported(format!("stick export: {e}")))?;
    summary.tracks = plan.tracks.len();
    summary.skipped = plan
        .skipped
        .iter()
        .map(|s| (s.name.clone(), s.reason.clone()))
        .collect();
    Ok(StickPlan {
        summary,
        plan,
        _work: work,
    })
}

/// Copy the stick's current database files into `backups_root/sticks/
/// <name>/<time>`, so a bad export can be put back.
fn backup_stick(stick: &Path, backups_root: &Path) -> Result<Option<PathBuf>> {
    let rb = stick.join("PIONEER/rekordbox");
    let files: Vec<PathBuf> = ["export.pdb", "exportExt.pdb", "exportLibrary.db"]
        .iter()
        .map(|f| rb.join(f))
        .filter(|p| p.is_file())
        .collect();
    if files.is_empty() {
        return Ok(None);
    }
    let name = stick
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "stick".into());
    let (y, mo, d, h, mi, s) = crate::util::utc_from_unix(crate::util::now_unix());
    let dir = backups_root
        .join("sticks")
        .join(name)
        .join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"));
    std::fs::create_dir_all(&dir)?;
    for f in &files {
        let to = dir.join(f.file_name().unwrap_or_default());
        std::fs::copy(f, &to)?;
        if std::fs::metadata(&to)?.len() != std::fs::metadata(f)?.len() {
            return Err(Error::BackupVerification(format!(
                "{} didn't copy completely",
                f.display()
            )));
        }
    }
    log::info!("stick backup: {}", dir.display());
    Ok(Some(dir))
}

/// Progress of an export: (files done, total).
struct Progress<F: Fn(usize, usize) + Sync>(F);

impl<F: Fn(usize, usize) + Sync> baken_core::Progress for Progress<F> {
    fn on_file_done(&self, done: usize, total: usize, _file: &Path) {
        (self.0)(done, total);
    }
}

/// Back up the stick's database, then export. `progress(done, total)` is
/// called from worker threads as files finish.
pub fn export(
    plan: StickPlan,
    backups_root: &Path,
    progress: impl Fn(usize, usize) + Sync,
) -> Result<StickResult> {
    let backup_dir = backup_stick(&plan.plan.device, backups_root)?;
    let report = baken_export::export(
        &plan.plan,
        &Progress(progress),
        &baken_core::CancelToken::new(),
    )
    .map_err(|e| Error::Unsupported(format!("stick export: {e}")))?;
    log::info!(
        "stick export to {}: {} playlists, {} tracks ({} copied, {} kept), OneLibrary {}",
        plan.plan.device.display(),
        plan.summary.playlists.len(),
        plan.summary.tracks,
        report.copied,
        report.kept,
        report.onelibrary_written
    );
    Ok(StickResult {
        summary: plan.summary,
        copied: report.copied,
        kept: report.kept,
        analysis_files: report.anlz_files,
        onelibrary: report.onelibrary_written,
        onelibrary_error: report.onelibrary_error,
        backup_dir: backup_dir.map(|d| d.to_string_lossy().into_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_become_bakens() {
        assert_eq!(
            baken_path("Imported Playlists / House"),
            "Imported Playlists/House"
        );
        assert_eq!(baken_path("Top"), "Top");
    }
}
