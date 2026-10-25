//! Player settings feature: edit what a DJ player reads from a USB stick
//! (Rekordbox's My Settings files; Engine DJ's profile comes next). The
//! work is `krate_core::prefs`; this file adapts it to IPC and makes the
//! backup before every write.

use std::path::{Path, PathBuf};

use krate_core::prefs::rekordbox::{RekordboxPrefs, SettingView};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::state::*;

/// The files OpenCrate may change on a Rekordbox stick (below its root).
const REKORDBOX_FILES: [&str; 4] = [
    "PIONEER/MYSETTING.DAT",
    "PIONEER/MYSETTING2.DAT",
    "PIONEER/DJMMYSETTING.DAT",
    "PIONEER/DEVSETTING.DAT",
];

fn pioneer_dir(stick: &str) -> CmdResult<PathBuf> {
    let dir = Path::new(stick).join("PIONEER");
    if !dir.is_dir() {
        return Err(CommandError(
            "This stick has no Rekordbox export (no PIONEER folder).".into(),
        ));
    }
    Ok(dir)
}

#[derive(Debug, Serialize)]
pub struct RekordboxView {
    /// Settings files the stick doesn't have yet.
    pub missing: Vec<&'static str>,
    pub settings: Vec<SettingView>,
}

/// A stick's Rekordbox My Settings.
#[tauri::command]
pub async fn prefs_rekordbox_read(stick: String) -> CmdResult<RekordboxView> {
    blocking(move || {
        let prefs = RekordboxPrefs::load(&pioneer_dir(&stick)?)?;
        Ok(RekordboxView {
            missing: prefs.missing(),
            settings: prefs.view(),
        })
    })
    .await
}

#[derive(Debug, Deserialize)]
pub struct Change {
    pub file: String,
    pub key: String,
    pub value: u8,
}

/// Change settings on the stick (the old files are backed up first).
#[tauri::command]
pub async fn prefs_rekordbox_write(
    app: AppHandle,
    stick: String,
    changes: Vec<Change>,
) -> CmdResult<()> {
    let root = backups_root(&app)?;
    blocking(move || {
        let dir = pioneer_dir(&stick)?;
        let mut prefs = RekordboxPrefs::load(&dir)?;
        for c in &changes {
            prefs.set(&c.file, &c.key, c.value)?;
        }
        log::info!(
            "player settings: {} changes to the Rekordbox settings on {stick}",
            changes.len()
        );
        krate_core::prefs::backup(Path::new(&stick), &REKORDBOX_FILES, &root)?;
        prefs.write(&dir)?;
        Ok(())
    })
    .await
}

/// Where the settings come from for [`prefs_rekordbox_replace`].
#[derive(Debug, Deserialize)]
#[serde(tag = "from", content = "stick")]
pub enum Replacement {
    /// Rekordbox's own default values.
    Defaults,
    /// Another stick's settings files.
    Stick(String),
}

/// Replace the stick's settings with Rekordbox's defaults or another
/// stick's (files the other stick lacks stay as they are); creates files
/// the stick doesn't have. Backed up first.
#[tauri::command]
pub async fn prefs_rekordbox_replace(
    app: AppHandle,
    stick: String,
    replacement: Replacement,
) -> CmdResult<()> {
    let root = backups_root(&app)?;
    blocking(move || {
        let dir = pioneer_dir(&stick)?;
        let mut prefs = RekordboxPrefs::load(&dir)?;
        let new = match &replacement {
            Replacement::Defaults => RekordboxPrefs::defaults()?,
            Replacement::Stick(other) => RekordboxPrefs::load(&pioneer_dir(other)?)?,
        };
        prefs.take_from(&new);
        log::info!("player settings: replacing the Rekordbox settings on {stick}");
        krate_core::prefs::backup(Path::new(&stick), &REKORDBOX_FILES, &root)?;
        prefs.write(&dir)?;
        Ok(())
    })
    .await
}
