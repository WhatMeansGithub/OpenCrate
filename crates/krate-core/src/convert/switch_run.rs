//! Switching tracks to converted files in every connected library, as one
//! undoable step.
//!
//! Order: Rekordbox's `master.db`, Engine DJ, then OpenCrate's own library;
//! each with its own verified backup (the first two) or transaction (the
//! last). One library failing doesn't stop the others; the record says
//! which did what. The old audio files are never touched. Undo runs the
//! reverse switches through the same writers (each with a fresh backup),
//! so edits made in between survive.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::relink::{FileSwitch, SwitchReport};
use super::{engine_relink, rekordbox_relink};
use crate::backup::{self, Target};
use crate::library::{Library, OwnSwitchUndo};
use crate::util::{now_unix, utc_from_unix};
use crate::{Error, Result};

/// A DJ app library to switch tracks in, with where its backups go.
pub struct DjTarget<'a> {
    /// Engine Library folder, or Rekordbox's `master.db`.
    pub path: &'a Path,
    pub backups_root: &'a Path,
}

#[derive(Default)]
pub struct SwitchTargets<'a> {
    pub rekordbox: Option<DjTarget<'a>>,
    pub engine: Option<DjTarget<'a>>,
}

/// What happened in one library.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LibraryOutcome {
    pub report: SwitchReport,
    pub backup_dir: Option<PathBuf>,
    pub error: Option<String>,
}

/// Saved record of a switch, for the history and for undo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchSet {
    pub dir: PathBuf,
    pub created_at: i64,
    pub label: String,
    /// Forward switches and their reverses, in the same order.
    pub forward: Vec<FileSwitch>,
    pub reverse: Vec<FileSwitch>,
    pub rekordbox: Option<LibraryOutcome>,
    pub engine: Option<LibraryOutcome>,
    pub own: Option<LibraryOutcome>,
    #[serde(default)]
    pub own_undo: Vec<OwnSwitchUndo>,
    pub undone_at: Option<i64>,
}

impl SwitchSet {
    pub fn save(&self) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        backup::write_atomically(
            &self.dir.join("switch.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }

    pub fn switched(&self) -> usize {
        [&self.rekordbox, &self.engine, &self.own]
            .into_iter()
            .flatten()
            .map(|o| o.report.switched)
            .max()
            .unwrap_or(0)
    }
}

fn dj_step(
    target: &Target,
    backups_root: &Path,
    reason: &str,
    write: impl FnOnce(&backup::BackupProof) -> Result<SwitchReport>,
) -> LibraryOutcome {
    let mut out = LibraryOutcome::default();
    let result = (|| -> Result<()> {
        let proof = backup::create(target, backups_root, reason)?;
        out.backup_dir = Some(proof.dir().to_path_buf());
        out.report = write(&proof)?;
        Ok(())
    })();
    if let Err(e) = result {
        out.error = Some(e.to_string());
    }
    out
}

fn run_dj(
    switches: &[FileSwitch],
    targets: &SwitchTargets<'_>,
    reason: &str,
) -> (Option<LibraryOutcome>, Option<LibraryOutcome>) {
    let rekordbox = targets.rekordbox.as_ref().map(|t| {
        let target = Target::RekordboxDb {
            db_path: t.path.to_path_buf(),
        };
        dj_step(&target, t.backups_root, reason, |proof| {
            rekordbox_relink::switch_files(t.path, switches, proof, t.backups_root)
        })
    });
    let engine = targets.engine.as_ref().map(|t| {
        let target = Target::EngineDj {
            library_dir: t.path.to_path_buf(),
        };
        dj_step(&target, t.backups_root, reason, |proof| {
            engine_relink::switch_files(t.path, switches, proof, t.backups_root)
        })
    });
    (rekordbox, engine)
}

/// The `(from, to)` locations of switches a library actually made: it
/// reported no error, and didn't skip them.
fn changed(switches: &[FileSwitch], outcomes: &[&Option<LibraryOutcome>]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for o in outcomes.iter().copied().flatten() {
        if o.error.is_some() {
            continue;
        }
        for s in switches {
            let pair = (s.old_location.clone(), s.new_location.clone());
            if !o
                .report
                .skipped
                .iter()
                .any(|(old, _)| *old == s.old_location)
                && !out.contains(&pair)
            {
                out.push(pair);
            }
        }
    }
    out
}

/// Point the tracks at their new files in every given library.
/// `own` is OpenCrate's own library (None: leave it alone).
pub fn run(
    root: &Path,
    label: &str,
    pairs: Vec<(FileSwitch, FileSwitch)>,
    targets: SwitchTargets<'_>,
    own: Option<&mut Library>,
) -> Result<SwitchSet> {
    if pairs.is_empty() {
        return Err(Error::Unsupported("nothing to switch".into()));
    }
    let created_at = now_unix();
    let (y, mo, d, h, mi, s) = utc_from_unix(created_at);
    let mut dir = root.join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"));
    let mut n = 1;
    while dir.exists() {
        n += 1;
        dir = root.join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{n}"));
    }
    let (forward, reverse): (Vec<_>, Vec<_>) = pairs.into_iter().unzip();
    let mut set = SwitchSet {
        dir,
        created_at,
        label: label.to_string(),
        forward,
        reverse,
        rekordbox: None,
        engine: None,
        own: None,
        own_undo: Vec::new(),
        undone_at: None,
    };
    // Record intent first, so an interruption leaves something to undo from.
    set.save()?;
    log::info!(
        "switching {} track(s) to converted files ({label})",
        set.forward.len()
    );
    let (rekordbox, engine) = run_dj(
        &set.forward,
        &targets,
        "before switching to converted files",
    );
    set.rekordbox = rekordbox;
    set.engine = engine;
    set.save()?;
    if let Some(lib) = own {
        // Tags are keyed by file location: they follow the files the DJ
        // libraries switched (the own library moves its own, below).
        let moved = changed(&set.forward, &[&set.rekordbox, &set.engine]);
        if let Err(e) = lib.move_tags(&moved) {
            log::warn!("tags did not follow the switched files: {e}");
        }
        let mut out = LibraryOutcome::default();
        match lib.own_switch_files(&set.forward) {
            Ok((report, undo)) => {
                out.report = report;
                set.own_undo = undo;
            }
            Err(e) => out.error = Some(e.to_string()),
        }
        set.own = Some(out);
        set.save()?;
    }
    Ok(set)
}

/// Put every library back on the original files. The old files were never
/// touched, so this only changes the libraries.
pub fn undo(
    set: &mut SwitchSet,
    targets: SwitchTargets<'_>,
    own: Option<&mut Library>,
) -> Result<()> {
    if set.undone_at.is_some() {
        return Err(Error::Unsupported("this switch was already undone".into()));
    }
    let touched = |o: &Option<LibraryOutcome>| o.as_ref().is_some_and(|o| o.report.switched > 0);
    let targets = SwitchTargets {
        rekordbox: if touched(&set.rekordbox) {
            targets.rekordbox
        } else {
            None
        },
        engine: if touched(&set.engine) {
            targets.engine
        } else {
            None
        },
    };
    let (rekordbox, engine) = run_dj(
        &set.reverse,
        &targets,
        "before undoing the switch to converted files",
    );
    let failed = [&rekordbox, &engine]
        .into_iter()
        .flatten()
        .find_map(|o| o.error.clone());
    if let Some(e) = failed {
        return Err(Error::Module(format!("undo: {e}")));
    }
    if let Some(lib) = own {
        // Tags follow the files back (own library moves its own songs').
        let moved = changed(&set.reverse, &[&rekordbox, &engine]);
        if let Err(e) = lib.move_tags(&moved) {
            log::warn!("tags did not follow the files back: {e}");
        }
        if touched(&set.own) {
            lib.own_restore_switched(&set.own_undo)?;
        }
    }
    set.undone_at = Some(now_unix());
    set.save()
}

/// All saved switches, newest first.
pub fn list(root: &Path) -> Result<Vec<SwitchSet>> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(root) else {
        return Ok(out);
    };
    for e in rd.flatten() {
        if let Ok(bytes) = fs::read(e.path().join("switch.json"))
            && let Ok(set) = serde_json::from_slice::<SwitchSet>(&bytes)
        {
            out.push(set);
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.created_at));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::ffmpeg::Format;
    use crate::model::Track;

    fn pair(old: &str, new: &str) -> (FileSwitch, FileSwitch) {
        let fwd = FileSwitch {
            old_location: old.into(),
            new_location: new.into(),
            old_format: Some(Format::Wav),
            new_format: Format::Flac,
            bitrate_kbps: None,
            sample_rate_hz: Some(44100),
            bit_depth: Some(16),
            size_bytes: 10,
            old_mp3: None,
            new_mp3: None,
        };
        let back = FileSwitch {
            old_location: new.into(),
            new_location: old.into(),
            old_format: Some(Format::Flac),
            new_format: Format::Wav,
            ..fwd.clone()
        };
        (fwd, back)
    }

    #[test]
    fn own_library_switch_is_recorded_listed_and_undone() {
        let root = std::env::temp_dir().join(format!("oc-switch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut lib = Library::open_in_memory().unwrap();
        let t = Track {
            location: "/m/a.wav".into(),
            title: "T".into(),
            file_kind: "WAV".into(),
            ..Track::default()
        };
        lib.own_add(&[t], None).unwrap();

        let mut set = run(
            &root,
            "test",
            vec![pair("/m/a.wav", "/m/a.flac")],
            SwitchTargets::default(),
            Some(&mut lib),
        )
        .unwrap();
        assert_eq!(set.switched(), 1);
        assert!(lib.own_has_location("/m/a.flac").unwrap());
        assert!(!lib.own_has_location("/m/a.wav").unwrap());
        assert_eq!(list(&root).unwrap().len(), 1);

        undo(&mut set, SwitchTargets::default(), Some(&mut lib)).unwrap();
        assert!(lib.own_has_location("/m/a.wav").unwrap());
        assert!(undo(&mut set, SwitchTargets::default(), Some(&mut lib)).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn nothing_to_switch_is_an_error() {
        let root = std::env::temp_dir().join("oc-switch-empty");
        assert!(run(&root, "x", vec![], SwitchTargets::default(), None).is_err());
    }
}
