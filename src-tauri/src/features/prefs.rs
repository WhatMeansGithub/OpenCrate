//! Player settings feature: edit what a DJ player reads from a USB stick
//! (Rekordbox's My Settings files; Engine DJ's profile comes next), and
//! Rekordbox's own copy of them on this computer. The work is
//! `krate_core::prefs`; this file adapts it to IPC and makes the backup
//! before every write.

use std::path::{Path, PathBuf};

use krate_core::prefs::engine::{self, EngineProfile};
use krate_core::prefs::library_menus::{self as menus, Menus};
use krate_core::prefs::rekordbox::{self, RekordboxPrefs, SettingView};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::state::*;

/// The files OpenCrate may change (names, in a stick's `PIONEER` folder or
/// Rekordbox's own settings folder).
const REKORDBOX_FILES: [&str; 4] = [
    "MYSETTING.DAT",
    "MYSETTING2.DAT",
    "DJMMYSETTING.DAT",
    "DEVSETTING.DAT",
];

/// Whose My Settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind")]
pub enum Target {
    /// A USB stick (its root).
    Stick { path: String },
    /// Rekordbox's own settings on this computer.
    Computer,
}

impl Target {
    /// The folder holding the settings files.
    fn dir(&self) -> CmdResult<PathBuf> {
        match self {
            Target::Stick { path } => {
                let dir = Path::new(path).join("PIONEER");
                if !dir.is_dir() {
                    return Err(CommandError(
                        "This stick has no Rekordbox export (no PIONEER folder).".into(),
                    ));
                }
                Ok(dir)
            }
            Target::Computer => rekordbox::local_dir()
                .ok_or_else(|| CommandError("Rekordbox isn't set up on this computer.".into())),
        }
    }

    /// Back up the files before changing them; Rekordbox's own copy
    /// is only changed while Rekordbox is closed (it would write over it).
    fn prepare_write(&self, backups: &Path) -> CmdResult<PathBuf> {
        let dir = self.dir()?;
        if matches!(self, Target::Computer)
            && krate_core::parsers::rekordbox_db::is_rekordbox_running()
        {
            return Err(CommandError(
                "Rekordbox is open. Quit it to change its own My Settings.".into(),
            ));
        }
        // `backup` names the copy after the folder holding the files.
        let holder = match self {
            Target::Stick { path } => Path::new(path).join("PIONEER"),
            Target::Computer => dir.clone(),
        };
        krate_core::prefs::backup(&holder, &REKORDBOX_FILES, backups)?;
        Ok(dir)
    }
}

#[derive(Debug, Serialize)]
pub struct RekordboxView {
    /// Settings files not there yet.
    pub missing: Vec<&'static str>,
    pub settings: Vec<SettingView>,
    /// For a stick: the settings (names) that differ from Rekordbox's own
    /// on this computer, when it has them.
    pub differs_from_computer: Option<Vec<String>>,
}

/// Rekordbox My Settings of a stick, or of Rekordbox on this computer.
#[tauri::command]
pub async fn prefs_rekordbox_read(target: Target) -> CmdResult<RekordboxView> {
    blocking(move || {
        let prefs = RekordboxPrefs::load(&target.dir()?)?;
        let settings = prefs.view();
        let differs_from_computer = match (&target, rekordbox::local_dir()) {
            (Target::Stick { .. }, Some(local)) => RekordboxPrefs::load(&local).ok().map(|l| {
                let local = l.view();
                settings
                    .iter()
                    .filter(|s| {
                        local
                            .iter()
                            .find(|o| o.key == s.key)
                            .is_some_and(|o| o.value != s.value)
                    })
                    .map(|s| s.label.to_string())
                    .collect()
            }),
            _ => None,
        };
        Ok(RekordboxView {
            missing: prefs.missing(),
            settings,
            differs_from_computer,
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

/// Change settings (the old files are backed up first).
#[tauri::command]
pub async fn prefs_rekordbox_write(
    app: AppHandle,
    target: Target,
    changes: Vec<Change>,
) -> CmdResult<()> {
    let root = backups_root(&app)?;
    blocking(move || {
        let dir = target.dir()?;
        let mut prefs = RekordboxPrefs::load(&dir)?;
        for c in &changes {
            prefs.set(&c.file, &c.key, c.value)?;
        }
        log::info!(
            "player settings: {} changes to the Rekordbox settings ({target:?})",
            changes.len()
        );
        target.prepare_write(&root)?;
        prefs.write(&dir)?;
        Ok(())
    })
    .await
}

/// Where the settings come from for [`prefs_rekordbox_replace`].
#[derive(Debug, Deserialize)]
#[serde(tag = "from")]
pub enum Source {
    /// Rekordbox's own default values.
    Defaults,
    /// Another stick's settings files.
    Stick { path: String },
    /// Rekordbox's settings on this computer.
    Computer,
}

/// Replace the target's settings with Rekordbox's defaults, a stick's or
/// Rekordbox's own on this computer (files the source lacks stay as they
/// are); creates files the target doesn't have. Backed up first.
#[tauri::command]
pub async fn prefs_rekordbox_replace(
    app: AppHandle,
    target: Target,
    source: Source,
) -> CmdResult<()> {
    let root = backups_root(&app)?;
    blocking(move || {
        let dir = target.dir()?;
        let mut prefs = RekordboxPrefs::load(&dir)?;
        let new = match &source {
            Source::Defaults => RekordboxPrefs::defaults()?,
            Source::Stick { path } => {
                RekordboxPrefs::load(&Target::Stick { path: path.clone() }.dir()?)?
            }
            Source::Computer => RekordboxPrefs::load(&Target::Computer.dir()?)?,
        };
        prefs.take_from(&new);
        log::info!(
            "player settings: replacing the Rekordbox settings ({target:?}) from {source:?}"
        );
        target.prepare_write(&root)?;
        prefs.write(&dir)?;
        Ok(())
    })
    .await
}

/// Whether saving settings to a stick also puts them into Rekordbox's own
/// My Settings on this computer (so Rekordbox doesn't ask to update the
/// device). On unless turned off.
const SYNC_KEY: &str = "prefs_sync_rekordbox";

#[tauri::command]
pub fn prefs_get_sync(app: AppHandle) -> CmdResult<bool> {
    use tauri::Manager;
    let state = app.state::<AppState>();
    let lib = locked(&state)?;
    Ok(lib.setting(SYNC_KEY)?.as_deref() != Some("0"))
}

#[tauri::command]
pub fn prefs_set_sync(app: AppHandle, on: bool) -> CmdResult<()> {
    use tauri::Manager;
    let state = app.state::<AppState>();
    let mut lib = locked(&state)?;
    lib.set_setting(SYNC_KEY, if on { "1" } else { "0" })?;
    Ok(())
}

/// The browse menus of a stick: categories, sort options, default column
/// and colour names (Rekordbox's Category / Sort / Column / Color pages).
#[tauri::command]
pub async fn prefs_menus_read(stick: String) -> CmdResult<Menus> {
    blocking(move || Ok(menus::read(Path::new(&stick))?)).await
}

/// Write them to the stick, both of its formats. Rekordbox must be closed;
/// the stick's databases are backed up first.
#[tauri::command]
pub async fn prefs_menus_write(app: AppHandle, stick: String, menus: Menus) -> CmdResult<()> {
    let root = backups_root(&app)?;
    blocking(move || {
        if krate_core::parsers::rekordbox_db::is_rekordbox_running() {
            return Err(CommandError(
                "Rekordbox is open. Quit it before changing a stick's menus.".into(),
            ));
        }
        let stick = Path::new(&stick);
        krate_core::prefs::backup(
            stick,
            &[
                "PIONEER/rekordbox/export.pdb",
                "PIONEER/rekordbox/exportLibrary.db",
                "PIONEER/rekordbox/exportLibrary.db-wal",
            ],
            &root,
        )?;
        menus::write(stick, &menus)?;
        Ok(())
    })
    .await
}

// --- Engine DJ profile -------------------------------------------------

/// Whose profile: the one on a stick, or a named one of Engine DJ's on
/// this computer.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind")]
pub enum EngineTarget {
    Stick { path: String },
    Profile { name: String },
}

impl EngineTarget {
    fn file(&self) -> CmdResult<PathBuf> {
        match self {
            EngineTarget::Stick { path } => Ok(Path::new(path).join(engine::STICK_FILE)),
            EngineTarget::Profile { name } => {
                let dir = engine::local_dir().ok_or_else(|| {
                    CommandError("Engine DJ has no profiles on this computer.".into())
                })?;
                Ok(engine::local_path(&dir, name)?)
            }
        }
    }

    /// Back the file up before it's changed (named after the stick, or
    /// the profile's folder).
    fn backup(&self, root: &Path) -> CmdResult<()> {
        match self {
            EngineTarget::Stick { path } => {
                krate_core::prefs::backup(Path::new(path), &[engine::STICK_FILE], root)?;
            }
            EngineTarget::Profile { name } => {
                let file = self.file()?;
                if let Some(dir) = file.parent() {
                    let leaf = format!("{name}.profile");
                    krate_core::prefs::backup(dir, &[leaf.as_str()], root)?;
                }
            }
        }
        Ok(())
    }
}

/// A profile and the choices around it.
#[derive(Debug, Serialize)]
pub struct EngineView {
    pub settings: Vec<engine::SettingView>,
    /// Names of Engine DJ's profiles on this computer.
    pub computer_profiles: Vec<String>,
    /// The colours Engine DJ's colour wheel offers (`#aarrggbb`).
    pub palette: Vec<&'static str>,
    /// For a stick: the computer profile whose settings the stick holds
    /// now, if any.
    pub matching_profile: Option<String>,
}

fn refuse_if_engine_open(what: &str) -> CmdResult<()> {
    if krate_core::convert::engine_dj::is_engine_running() {
        return Err(CommandError(format!(
            "Engine DJ is open. Quit it before {what}."
        )));
    }
    Ok(())
}

fn computer_profiles() -> Vec<String> {
    engine::local_dir()
        .and_then(|d| engine::list_local(&d).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// The names of Engine DJ's profiles on this computer, to pick from before
/// a profile is opened.
#[tauri::command]
pub async fn prefs_engine_profiles() -> CmdResult<Vec<String>> {
    blocking(|| Ok(computer_profiles())).await
}

/// A profile (a stick's `Engine Library/user.profile`, or a named one on
/// this computer).
#[tauri::command]
pub async fn prefs_engine_read(target: EngineTarget) -> CmdResult<EngineView> {
    blocking(move || {
        let file = target.file()?;
        if !file.is_file() {
            return Err(CommandError(
                "There is no Engine DJ profile there (no user.profile).".into(),
            ));
        }
        let profile = EngineProfile::load(&file)?;
        let matching_profile = match (&target, engine::local_dir()) {
            (EngineTarget::Stick { .. }, Some(dir)) => engine::list_local(&dir)
                .unwrap_or_default()
                .into_iter()
                .find(|(_, path)| {
                    EngineProfile::load(path).is_ok_and(|p| p.same_settings(&profile))
                })
                .map(|(name, _)| name),
            _ => None,
        };
        Ok(EngineView {
            settings: profile.view(),
            computer_profiles: computer_profiles(),
            palette: engine::PALETTE.to_vec(),
            matching_profile,
        })
    })
    .await
}

#[derive(Debug, Deserialize)]
pub struct EngineChange {
    pub key: String,
    pub value: serde_json::Value,
}

/// Change settings of a profile (the old file is backed up first).
#[tauri::command]
pub async fn prefs_engine_write(
    app: AppHandle,
    target: EngineTarget,
    changes: Vec<EngineChange>,
) -> CmdResult<()> {
    let root = backups_root(&app)?;
    blocking(move || {
        refuse_if_engine_open("changing a profile")?;
        let file = target.file()?;
        let mut profile = EngineProfile::load(&file)?;
        for c in changes {
            profile.set(&c.key, c.value)?;
        }
        target.backup(&root)?;
        profile.write(&file)?;
        log::info!("player settings: changed the Engine DJ profile {target:?}");
        Ok(())
    })
    .await
}

/// Put the settings of one of the computer's profiles onto the stick (its
/// name stays empty; the old file is backed up first).
#[tauri::command]
pub async fn prefs_engine_use(app: AppHandle, stick: String, profile: String) -> CmdResult<()> {
    let root = backups_root(&app)?;
    blocking(move || {
        refuse_if_engine_open("changing a stick's profile")?;
        let from = EngineTarget::Profile { name: profile };
        let theirs = EngineProfile::load(&from.file()?)?;
        let to = EngineTarget::Stick { path: stick };
        let file = to.file()?;
        let mut mine = EngineProfile::load(&file)?;
        mine.take_from(&theirs)?;
        to.backup(&root)?;
        mine.write(&file)?;
        log::info!("player settings: put {from:?} on {to:?}");
        Ok(())
    })
    .await
}

/// Save the stick's profile as a new named profile on this computer. An
/// existing profile of that name is never overwritten.
#[tauri::command]
pub async fn prefs_engine_save_as(stick: String, name: String) -> CmdResult<()> {
    blocking(move || {
        refuse_if_engine_open("adding a profile")?;
        let path = EngineTarget::Profile {
            name: name.trim().to_owned(),
        }
        .file()?;
        if path.exists() {
            return Err(CommandError(format!(
                "A profile called {name} already exists."
            )));
        }
        let from = EngineTarget::Stick { path: stick };
        let mut profile = EngineProfile::load(&from.file()?)?;
        profile.set_name(name.trim())?;
        profile.write(&path)?;
        log::info!("player settings: saved {from:?} as '{name}'");
        Ok(())
    })
    .await
}
