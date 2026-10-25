//! Player settings: the preferences a DJ player reads from a USB stick.
//!
//! - Rekordbox sticks hold four small binary files in `PIONEER/`
//!   (`MYSETTING.DAT`, `MYSETTING2.DAT`, `DJMMYSETTING.DAT`,
//!   `DEVSETTING.DAT`), Rekordbox's "My Settings" ([`rekordbox`]).
//! - Engine DJ sticks hold a JSON file, `Engine Library/user.profile`
//!   (Drive Preferences / user profile; [`engine`]).
//!
//! Both are edited as lists of settings with named choices; every write
//! keeps the bytes OpenCrate doesn't understand as they were.

pub mod engine;
pub mod library_menus;
pub mod rekordbox;
mod rekordbox_schema;

use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// Copy the stick's settings `files` (paths below the stick's root) that
/// exist into `backups_root/player-settings/<stick>/<time>`, and check the
/// copies, so a change can be undone. `None` when there was nothing to
/// copy.
pub fn backup(stick: &Path, files: &[&str], backups_root: &Path) -> Result<Option<PathBuf>> {
    let existing: Vec<PathBuf> = files
        .iter()
        .map(|f| stick.join(f))
        .filter(|p| p.is_file())
        .collect();
    if existing.is_empty() {
        return Ok(None);
    }
    let name = stick
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "stick".into());
    let (y, mo, d, h, mi, s) = crate::util::utc_from_unix(crate::util::now_unix());
    let dir = backups_root
        .join("player-settings")
        .join(name)
        .join(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"));
    std::fs::create_dir_all(&dir)?;
    for from in &existing {
        let to = dir.join(from.file_name().unwrap_or_default());
        std::fs::copy(from, &to)?;
        if std::fs::read(from)? != std::fs::read(&to)? {
            return Err(Error::BackupVerification(format!(
                "{} didn't copy correctly",
                from.display()
            )));
        }
    }
    log::info!(
        "player settings backup: {} files → {}",
        existing.len(),
        dir.display()
    );
    Ok(Some(dir))
}
