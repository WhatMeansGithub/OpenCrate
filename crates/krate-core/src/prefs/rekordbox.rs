//! Rekordbox "My Settings" files (`PIONEER/*SETTING*.DAT`), read and
//! written byte for byte: only the bytes of a setting that was changed
//! differ, then the checksum is recalculated.
//!
//! Layout (little endian, from the `rbox` crate and pyrekordbox's notes):
//! a 104-byte header (length 96, three 32-byte texts: brand, software,
//! version; then the body's length), the body (one byte per setting, 0x80
//! plus the choice number), and a 4-byte footer (CRC16-XMODEM, 2 zero
//! bytes). The checksum covers the body, except in `DJMMYSETTING.DAT`
//! where it covers everything before it.
//!
//! The table of settings (`rekordbox_schema`) is generated from `rbox`.

use std::path::Path;

use serde::Serialize;

use super::rekordbox_schema::FILES;
use crate::{Error, Result};

/// One value a setting can have.
pub struct Choice {
    pub value: u8,
    pub label: &'static str,
}

/// One setting in a file's body.
pub struct Setting {
    pub key: &'static str,
    /// The name in Rekordbox's preferences ("QUANTIZE").
    pub label: &'static str,
    /// Where Rekordbox shows it ("PLAYER › DJ SETTING").
    pub group: &'static str,
    /// Position in the body.
    pub offset: usize,
    pub choices: &'static [Choice],
}

pub struct File {
    pub name: &'static str,
    pub body_len: usize,
    pub settings: &'static [Setting],
}

const HEADER: usize = 104;
const FOOTER: usize = 4;

/// CRC16-XMODEM (polynomial 0x1021, start 0).
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn checksum(file: &File, bytes: &[u8]) -> u16 {
    let start = if file.name == "DJMMYSETTING.DAT" {
        0
    } else {
        HEADER
    };
    crc16(&bytes[start..bytes.len() - FOOTER])
}

/// Check a file's layout and checksum; `Err` says what's wrong.
fn validate(file: &File, bytes: &[u8]) -> Result<()> {
    let bad = |why: &str| Error::Prefs(format!("{}: {why}", file.name));
    if bytes.len() != HEADER + file.body_len + FOOTER {
        return Err(bad("unexpected size"));
    }
    let word =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    if word(0) != 0x60 || word(100) as usize != file.body_len {
        return Err(bad("not a settings file this version understands"));
    }
    let at = bytes.len() - FOOTER;
    if u16::from_le_bytes([bytes[at], bytes[at + 1]]) != checksum(file, bytes) {
        return Err(bad("checksum doesn't match"));
    }
    Ok(())
}

/// Where Rekordbox keeps its own (computer-side) My Settings files, if it
/// is set up on this computer.
pub fn local_dir() -> Option<std::path::PathBuf> {
    let dir = rbox::RekordboxOptions::open().ok()?.settings_root;
    dir.is_dir().then_some(dir)
}

/// A setting with its current value, for showing.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SettingView {
    pub file: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    /// The current byte; not one of `choices` when the file holds
    /// something this table doesn't know.
    pub value: u8,
    pub choices: Vec<ChoiceView>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ChoiceView {
    pub value: u8,
    pub label: &'static str,
}

/// The settings files of one stick (or profile).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RekordboxPrefs {
    /// (index into `FILES`, the file's bytes), in `FILES` order.
    files: Vec<(usize, Vec<u8>)>,
}

impl RekordboxPrefs {
    /// Read the settings files in `dir` (a stick's `PIONEER` folder). Files
    /// that aren't there are left out; one that's there but damaged is an
    /// error (it's never silently replaced).
    pub fn load(dir: &Path) -> Result<Self> {
        let mut files = Vec::new();
        for (i, f) in FILES.iter().enumerate() {
            let path = dir.join(f.name);
            if !path.is_file() {
                continue;
            }
            let bytes = std::fs::read(&path)?;
            validate(f, &bytes)?;
            files.push((i, bytes));
        }
        Ok(Self { files })
    }

    /// Rekordbox's own defaults for all four files.
    pub fn defaults() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let make =
            |name: &str, build: fn(&Path) -> rbox::Result<rbox::settings::Setting>| -> Result<()> {
                let path = tmp.path().join(name);
                build(&path)
                    .and_then(|mut s| s.dump())
                    .map_err(|e| Error::Prefs(e.to_string()))
            };
        make("MYSETTING.DAT", |p| {
            rbox::settings::Setting::new_mysetting(p)
        })?;
        make("MYSETTING2.DAT", |p| {
            rbox::settings::Setting::new_mysetting2(p)
        })?;
        make("DJMMYSETTING.DAT", |p| {
            rbox::settings::Setting::new_djmmysetting(p)
        })?;
        make("DEVSETTING.DAT", |p| {
            rbox::settings::Setting::new_devsetting(p)
        })?;
        Self::load(tmp.path())
    }

    /// Whether a file of this name is held.
    pub fn has(&self, file: &str) -> bool {
        self.files.iter().any(|(i, _)| FILES[*i].name == file)
    }

    /// Names of the files not held (a stick may lack some).
    pub fn missing(&self) -> Vec<&'static str> {
        FILES
            .iter()
            .map(|f| f.name)
            .filter(|n| !self.has(n))
            .collect()
    }

    /// Every setting of the held files with its value.
    pub fn view(&self) -> Vec<SettingView> {
        let mut out = Vec::new();
        for (i, bytes) in &self.files {
            let f = &FILES[*i];
            for s in f.settings {
                out.push(SettingView {
                    file: f.name,
                    key: s.key,
                    label: s.label,
                    group: s.group,
                    value: bytes[HEADER + s.offset],
                    choices: s
                        .choices
                        .iter()
                        .map(|c| ChoiceView {
                            value: c.value,
                            label: c.label,
                        })
                        .collect(),
                });
            }
        }
        out
    }

    /// Change one setting to one of its choices.
    pub fn set(&mut self, file: &str, key: &str, value: u8) -> Result<()> {
        let (i, bytes) = self
            .files
            .iter_mut()
            .find(|(i, _)| FILES[*i].name == file)
            .ok_or_else(|| Error::Prefs(format!("{file} isn't there")))?;
        let setting = FILES[*i]
            .settings
            .iter()
            .find(|s| s.key == key)
            .ok_or_else(|| Error::Prefs(format!("{file} has no setting {key}")))?;
        if !setting.choices.iter().any(|c| c.value == value) {
            return Err(Error::Prefs(format!("{key}: 0x{value:02X} isn't a choice")));
        }
        bytes[HEADER + setting.offset] = value;
        Ok(())
    }

    /// Take over every held file of `other` (for "copy settings from"):
    /// files `other` lacks stay as they are.
    pub fn take_from(&mut self, other: &RekordboxPrefs) {
        for (i, bytes) in &other.files {
            match self.files.iter_mut().find(|(j, _)| j == i) {
                Some(slot) => slot.1 = bytes.clone(),
                None => {
                    self.files.push((*i, bytes.clone()));
                    self.files.sort_by_key(|(j, _)| *j);
                }
            }
        }
    }

    /// Write the held files into `dir`: each to a temporary file beside it,
    /// synced, then renamed over the old one.
    pub fn write(&self, dir: &Path) -> Result<()> {
        for (i, bytes) in &self.files {
            let f = &FILES[*i];
            let mut bytes = bytes.clone();
            let at = bytes.len() - FOOTER;
            let crc = checksum(f, &bytes).to_le_bytes();
            bytes[at..at + 2].copy_from_slice(&crc);
            let target = dir.join(f.name);
            let tmp = dir.join(format!("{}.opencrate-tmp", f.name));
            {
                use std::io::Write;
                let mut file = std::fs::File::create(&tmp)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
            }
            std::fs::rename(&tmp, &target)?;
            log::info!("player settings: wrote {}", target.display());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_fits_its_file_and_has_choices() {
        for f in FILES {
            for s in f.settings {
                assert!(s.offset < f.body_len, "{} {}", f.name, s.key);
                assert!(s.choices.len() >= 1, "{} {}", f.name, s.key);
            }
        }
    }

    #[test]
    fn rboxs_defaults_pass_our_checksum() {
        let prefs = RekordboxPrefs::defaults().unwrap();
        assert!(prefs.missing().is_empty());
        assert_eq!(prefs.view().len(), 46);
        // Each default is one of the setting's choices.
        for v in prefs.view() {
            assert!(
                v.choices.iter().any(|c| c.value == v.value),
                "{} {} = 0x{:02X}",
                v.file,
                v.key,
                v.value
            );
        }
    }

    #[test]
    fn a_change_is_one_byte_and_rbox_reads_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = RekordboxPrefs::defaults().unwrap();
        prefs.write(dir.path()).unwrap();
        let before = std::fs::read(dir.path().join("MYSETTING.DAT")).unwrap();

        let mut prefs = RekordboxPrefs::load(dir.path()).unwrap();
        // Tempo range: pick the last choice, whatever it is now.
        let range = prefs
            .view()
            .into_iter()
            .find(|v| v.key == "tempo_range")
            .unwrap();
        let other = range
            .choices
            .iter()
            .find(|c| c.value != range.value)
            .unwrap();
        prefs
            .set("MYSETTING.DAT", "tempo_range", other.value)
            .unwrap();
        prefs.write(dir.path()).unwrap();

        let after = std::fs::read(dir.path().join("MYSETTING.DAT")).unwrap();
        let changed: Vec<usize> = (0..before.len())
            .filter(|&i| before[i] != after[i])
            .collect();
        // The setting's byte and the checksum (2 bytes at most).
        assert!(changed.contains(&(HEADER + 36)));
        assert!(
            changed
                .iter()
                .all(|&i| i == HEADER + 36 || i >= after.len() - FOOTER)
        );
        // Written files pass again, and rbox reads the new value.
        RekordboxPrefs::load(dir.path()).unwrap();
        let new = rbox::settings::Setting::load(dir.path().join("MYSETTING.DAT")).unwrap();
        let old_dir = tempfile::tempdir().unwrap();
        RekordboxPrefs::defaults()
            .unwrap()
            .write(old_dir.path())
            .unwrap();
        let old = rbox::settings::Setting::load(old_dir.path().join("MYSETTING.DAT")).unwrap();
        assert_ne!(
            new.get_tempo_range().unwrap().to_string(),
            old.get_tempo_range().unwrap().to_string()
        );
    }

    #[test]
    fn a_wrong_checksum_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        RekordboxPrefs::defaults()
            .unwrap()
            .write(dir.path())
            .unwrap();
        let path = dir.path().join("MYSETTING2.DAT");
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[HEADER + 3] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert!(RekordboxPrefs::load(dir.path()).is_err());
    }

    #[test]
    fn a_value_that_isnt_a_choice_is_refused() {
        let mut prefs = RekordboxPrefs::defaults().unwrap();
        assert!(prefs.set("MYSETTING.DAT", "quantize", 0x7F).is_err());
        assert!(prefs.set("MYSETTING.DAT", "nonsense", 0x80).is_err());
    }
}
