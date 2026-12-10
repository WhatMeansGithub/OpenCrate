//! The DJ apps OpenCrate knows about: what it can do with each, where their
//! libraries live by default, and how to recognise one the user points at.
//!
//! The UI builds its app pickers from [`all`], so supporting another DJ app
//! starts here.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::parsers::{engine_dj, rekordbox_db, traktor_nml};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppId {
    RekordboxDb,
    RekordboxXml,
    EngineDj,
    /// Traktor's `collection.nml`: imported from the Import menu (a view of
    /// its own) and a sync target.
    TraktorNml,
}

/// What the user picks when locating a library by hand.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Pick {
    File { extensions: Vec<String> },
    Folder,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppInfo {
    pub id: AppId,
    pub name: String,
    pub can_read: bool,
    /// OpenCrate can sync into this app.
    pub can_write: bool,
    /// The library found in its default location, if any.
    pub detected: Option<String>,
    pub pick: Pick,
    /// The folder the file dialog opens in when locating by hand.
    pub browse_from: Option<String>,
    /// Shown when locating by hand: what to look for and where.
    pub locate_hint: String,
}

/// All supported apps, with their default library detected.
pub fn all() -> Vec<AppInfo> {
    vec![
        AppInfo {
            id: AppId::RekordboxDb,
            name: "Rekordbox 6/7".into(),
            can_read: true,
            can_write: false,
            detected: rekordbox_db::detect().map(|l| l.db_path.to_string_lossy().into_owned()),
            pick: Pick::File {
                extensions: vec!["db".into()],
            },
            browse_from: None,
            locate_hint: if cfg!(windows) {
                "Choose Rekordbox's database file, master.db. It's normally in %APPDATA%\\Pioneer\\rekordbox (type that into the address bar of the file dialog)."
            } else {
                "Choose Rekordbox's database file, master.db. It's normally in your user folder under Library › Pioneer › rekordbox (press ⌘⇧G in the file dialog and type ~/Library/Pioneer/rekordbox)."
            }
            .into(),
        },
        AppInfo {
            id: AppId::RekordboxXml,
            name: "Rekordbox XML".into(),
            can_read: true,
            can_write: false,
            detected: None,
            pick: Pick::File {
                extensions: vec!["xml".into()],
            },
            browse_from: None,
            locate_hint: "Choose an XML file exported from Rekordbox (File › Export Collection in xml format).".into(),
        },
        AppInfo {
            id: AppId::EngineDj,
            name: "Engine DJ".into(),
            can_read: true,
            can_write: true,
            detected: engine_dj::detect().map(|p| p.to_string_lossy().into_owned()),
            pick: Pick::Folder,
            browse_from: None,
            locate_hint: "Choose the folder named “Engine Library” (it contains a Database2 folder with m.db). On this computer it's normally in your Music folder; on a USB drive it's at the top level of the drive.".into(),
        },
        AppInfo {
            id: AppId::TraktorNml,
            name: "Traktor".into(),
            can_read: false,
            can_write: true,
            detected: traktor_nml::detect().map(|p| p.to_string_lossy().into_owned()),
            pick: Pick::File {
                extensions: vec!["nml".into()],
            },
            browse_from: traktor_nml::default_folder().map(|p| p.to_string_lossy().into_owned()),
            locate_hint: "Choose Traktor's collection.nml, normally in Documents › Native Instruments › Traktor (your version).".into(),
        },
    ]
}

/// A library found in an app's default location on this computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoundLibrary {
    pub app: AppId,
    /// The app's name, for display.
    pub name: String,
    pub path: String,
}

/// Libraries in the supported apps' default locations, except those in
/// `skip` (already in OpenCrate, or ignored by the user). Only checks whether
/// the files exist; reads nothing from them.
pub fn found_libraries(skip: &[String]) -> Vec<FoundLibrary> {
    all()
        .into_iter()
        // Traktor isn't a sync source (`can_read`) but is imported like the others.
        .filter(|a| a.can_read || a.id == AppId::TraktorNml)
        .filter_map(|a| {
            let path = a.detected?;
            (!skip.iter().any(|s| same_path(s, &path))).then_some(FoundLibrary {
                app: a.id,
                name: a.name,
                path,
            })
        })
        .collect()
}

/// Whether two library paths name the same place: `/` or `\`, a trailing
/// separator and (as on the default macOS and Windows file systems) letter
/// case don't matter.
pub fn same_path(a: &str, b: &str) -> bool {
    let key = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_lowercase();
    key(a) == key(b)
}

/// Check that `path` holds a library of app `id` and return the canonical
/// location OpenCrate uses for it. Accepts reasonable nearby picks, e.g. the
/// Engine `Database2` folder or `m.db` instead of `Engine Library`.
pub fn resolve(id: AppId, path: &Path) -> Result<PathBuf> {
    let not_it =
        |what: &str| Error::Unsupported(format!("{} doesn't look like {what}", path.display()));
    match id {
        AppId::RekordboxDb => {
            let candidate = if path.is_dir() {
                path.join("master.db")
            } else {
                path.to_path_buf()
            };
            if candidate.is_file() && candidate.extension().is_some_and(|e| e == "db") {
                Ok(candidate)
            } else {
                Err(not_it("a Rekordbox master.db"))
            }
        }
        AppId::RekordboxXml => {
            let mut head = [0u8; 512];
            let n = std::fs::File::open(path)
                .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
                .map_err(|_| not_it("a Rekordbox XML export"))?;
            if String::from_utf8_lossy(&head[..n]).contains("DJ_PLAYLISTS") {
                Ok(path.to_path_buf())
            } else {
                Err(not_it("a Rekordbox XML export"))
            }
        }
        AppId::EngineDj => {
            // Accept the Engine Library folder itself, its Database2 folder,
            // m.db, or a folder (e.g. a USB drive) containing Engine Library.
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
            let dir = match name.as_deref() {
                Some("m.db") => path.parent().and_then(Path::parent),
                Some("database2") => path.parent(),
                _ => Some(path),
            };
            if let Some(dir) = dir {
                for candidate in [dir.to_path_buf(), dir.join("Engine Library")] {
                    if engine_dj::database_path(&candidate).is_file() {
                        return Ok(candidate);
                    }
                }
            }
            Err(not_it("an Engine Library folder"))
        }
        AppId::TraktorNml => {
            let candidate = if path.is_dir() {
                path.join("collection.nml")
            } else {
                path.to_path_buf()
            };
            let mut head = [0u8; 512];
            let n = std::fs::File::open(&candidate)
                .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
                .map_err(|_| not_it("a Traktor collection"))?;
            if String::from_utf8_lossy(&head[..n]).contains("<NML") {
                Ok(candidate)
            } else {
                Err(not_it("a Traktor collection"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_path_ignores_separators_case_and_trailing_slash() {
        assert!(same_path(
            "/Users/a/Music/Engine Library",
            "/users/a/music/engine library/"
        ));
        assert!(same_path("C:\\Users\\a\\master.db", "c:/users/a/master.db"));
        assert!(!same_path(
            "/Volumes/USB/Engine Library",
            "/Users/a/Music/Engine Library"
        ));
    }

    #[test]
    fn engine_library_is_found_from_nearby_picks() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("Engine Library");
        std::fs::create_dir_all(lib.join("Database2")).unwrap();
        std::fs::write(lib.join("Database2/m.db"), b"").unwrap();
        for pick in [
            lib.clone(),
            lib.join("Database2"),
            lib.join("Database2/m.db"),
            tmp.path().to_path_buf(),
        ] {
            assert_eq!(
                resolve(AppId::EngineDj, &pick).unwrap(),
                lib,
                "{}",
                pick.display()
            );
        }
        assert!(resolve(AppId::EngineDj, &tmp.path().join("nope")).is_err());
    }

    #[test]
    fn rekordbox_xml_is_checked_by_content() {
        let tmp = tempfile::tempdir().unwrap();
        let good = tmp.path().join("a.xml");
        std::fs::write(
            &good,
            r#"<?xml version="1.0"?><DJ_PLAYLISTS Version="1.0.0">"#,
        )
        .unwrap();
        let bad = tmp.path().join("b.xml");
        std::fs::write(&bad, "<rss/>").unwrap();
        assert!(resolve(AppId::RekordboxXml, &good).is_ok());
        assert!(resolve(AppId::RekordboxXml, &bad).is_err());
    }
}

/// Which DJ apps are running right now. OpenCrate never writes to an app's
/// library while that app is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct Running {
    pub rekordbox: bool,
    pub engine: bool,
    pub traktor: bool,
}

/// One cheap scan of process names (no CPU/memory details are loaded).
pub fn running() -> Running {
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};
    let sys = System::new_with_specifics(
        RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing()),
    );
    let mut out = Running::default();
    for p in sys.processes().values() {
        let name = p.name().to_string_lossy().to_lowercase();
        match name.trim_end_matches(".exe") {
            "rekordbox" => out.rekordbox = true,
            "engine dj" => out.engine = true,
            // "Traktor Pro 4", "Traktor Pro 3", "Traktor.exe", ...
            n if n.starts_with("traktor") => out.traktor = true,
            _ => {}
        }
    }
    out
}
