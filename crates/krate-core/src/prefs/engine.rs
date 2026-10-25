//! Engine DJ player profiles (`Engine Library/user.profile` on a stick,
//! `<Name>.profile` in Engine DJ's `UserProfiles` folder on the computer).
//!
//! A profile is a JSON file: `data.User.children.<Setting>` objects with a
//! `type` (0 number, 1 on/off, 4 choice text, 8 text, 16 colour) and the
//! value in `value`, `state`, `string` or `color`, plus `childorder`, the
//! list Engine DJ shows them in. A stick holds one profile and leaves its
//! `Name` empty (Engine DJ shows the drive's name); the named profiles live
//! on the computer.
//!
//! The file is kept as parsed JSON, so settings OpenCrate doesn't know stay
//! as they were, and an unchanged profile writes back byte for byte (Engine
//! DJ's layout: 4-space indent, keys sorted, final newline).

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::{Error, Result};

/// Where a stick keeps its profile, below the stick's root.
pub const STICK_FILE: &str = "Engine Library/user.profile";

/// Engine DJ's folder of named profiles on this computer, if it exists.
pub fn local_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let base = PathBuf::from(std::env::var_os("APPDATA")?);
    #[cfg(not(target_os = "windows"))]
    let base = PathBuf::from(std::env::var_os("HOME")?)
        .join("Library")
        .join("Application Support");
    let dir = base
        .join("AIR Music Technology")
        .join("EnginePrime")
        .join("UserProfiles");
    dir.is_dir().then_some(dir)
}

/// What kind of value a setting holds (Engine's `type` numbers).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Number,
    Toggle,
    Choice,
    Text,
    Color,
}

impl Kind {
    fn from_type(t: i64) -> Option<Kind> {
        Some(match t {
            0 => Kind::Number,
            1 => Kind::Toggle,
            4 => Kind::Choice,
            8 => Kind::Text,
            16 => Kind::Color,
            _ => return None,
        })
    }

    /// The JSON field holding the value.
    fn field(self) -> &'static str {
        match self {
            Kind::Number => "value",
            Kind::Toggle => "state",
            Kind::Choice | Kind::Text => "string",
            Kind::Color => "color",
        }
    }
}

/// The choices OpenCrate knows for a choice setting (read off Engine DJ's
/// own preferences window). A choice setting not listed here is shown but
/// not changed: its other values aren't known.
fn known_choices(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "TrackSpeed" => &["33 RPM", "45 RPM"],
        "DefaultPlayBackPosition" => &["Cue Position", "Track Start"],
        "DefaultSpeedRange" => &["±4", "±8", "±10", "±20", "±50"],
        "SyncMode" => &["Bar", "Beat", "Tempo"],
        "SyncButtonAction" => &["Toggle", "Shift Disable"],
        "PitchBendAction" => &["Pitch Bend", "Range"],
        "PitchBendBehavior" => &["Fixed", "Progressive"],
        "KeySyncMode" => &["Fuzzy", "Strict"],
        _ => return None,
    })
}

/// A setting with its current value, for showing.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SettingView {
    pub key: String,
    pub kind: Kind,
    /// The value as JSON: a number, true / false, or text (colours as
    /// `#aarrggbb`).
    pub value: Value,
    /// For a choice: what it can be changed to. Empty when not known.
    pub choices: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineProfile {
    root: Value,
}

fn bad(why: impl Into<String>) -> Error {
    Error::Prefs(format!("Engine profile: {}", why.into()))
}

impl EngineProfile {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let root: Value =
            serde_json::from_slice(bytes).map_err(|e| bad(format!("not valid JSON ({e})")))?;
        let profile = EngineProfile { root };
        let user = profile.user()?;
        let order = user
            .get("childorder")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("no childorder"))?;
        let children = profile.children()?;
        for key in order.iter().filter_map(Value::as_str) {
            let child = children
                .get(key)
                .ok_or_else(|| bad(format!("{key} is listed but missing")))?;
            profile.kind_of(key, child)?;
        }
        Ok(profile)
    }

    /// Read a profile file. One that's damaged is an error, never replaced.
    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&std::fs::read(path)?)
    }

    fn user(&self) -> Result<&Value> {
        self.root
            .pointer("/data/User")
            .ok_or_else(|| bad("no data.User"))
    }

    fn children(&self) -> Result<&serde_json::Map<String, Value>> {
        self.user()?
            .get("children")
            .and_then(Value::as_object)
            .ok_or_else(|| bad("no children"))
    }

    fn kind_of(&self, key: &str, child: &Value) -> Result<Kind> {
        let t = child
            .get("type")
            .and_then(Value::as_i64)
            .ok_or_else(|| bad(format!("{key} has no type")))?;
        let kind = Kind::from_type(t).ok_or_else(|| bad(format!("{key}: unknown type {t}")))?;
        if child.get(kind.field()).is_none() {
            return Err(bad(format!("{key} has no {}", kind.field())));
        }
        Ok(kind)
    }

    /// The profile's name; empty on a stick.
    pub fn name(&self) -> String {
        self.get_str("Name").unwrap_or_default()
    }

    fn get_str(&self, key: &str) -> Option<String> {
        self.children()
            .ok()?
            .get(key)?
            .get("string")?
            .as_str()
            .map(str::to_owned)
    }

    /// Every setting except the name, in Engine DJ's order.
    pub fn view(&self) -> Vec<SettingView> {
        let (Ok(user), Ok(children)) = (self.user(), self.children()) else {
            return Vec::new();
        };
        let order = user["childorder"].as_array().into_iter().flatten();
        order
            .filter_map(Value::as_str)
            .filter(|k| *k != "Name")
            .filter_map(|key| {
                let child = children.get(key)?;
                let kind = self.kind_of(key, child).ok()?;
                Some(SettingView {
                    key: key.to_owned(),
                    kind,
                    value: child[kind.field()].clone(),
                    choices: if kind == Kind::Choice {
                        known_choices(key).unwrap_or(&[]).to_vec()
                    } else {
                        Vec::new()
                    },
                })
            })
            .collect()
    }

    /// Change one setting. The value must suit the setting's kind; a choice
    /// must be one OpenCrate knows, a colour `#aarrggbb`.
    pub fn set(&mut self, key: &str, value: Value) -> Result<()> {
        if key == "Name" {
            return Err(bad("use set_name for the name"));
        }
        let kind = {
            let child = self
                .children()?
                .get(key)
                .ok_or_else(|| bad(format!("no setting {key}")))?;
            self.kind_of(key, child)?
        };
        let ok = match (kind, &value) {
            (Kind::Number, Value::Number(n)) => n.is_i64(),
            (Kind::Toggle, Value::Bool(_)) => true,
            (Kind::Choice, Value::String(s)) => {
                known_choices(key).is_some_and(|c| c.contains(&s.as_str()))
            }
            (Kind::Color, Value::String(s)) => {
                s.len() == 9 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
            }
            _ => false,
        };
        if !ok {
            return Err(bad(format!("{value} isn't a value for {key}")));
        }
        self.root["data"]["User"]["children"][key][kind.field()] = value;
        Ok(())
    }

    pub fn set_name(&mut self, name: &str) -> Result<()> {
        self.children()?
            .get("Name")
            .ok_or_else(|| bad("no Name setting"))?;
        self.root["data"]["User"]["children"]["Name"]["string"] = Value::String(name.to_owned());
        Ok(())
    }

    /// Take another profile's settings (for "use this profile") but keep
    /// this one's name. Settings this profile lacks are added; ones the
    /// other lacks stay.
    pub fn take_from(&mut self, other: &EngineProfile) -> Result<()> {
        let name = self.name();
        let order: Vec<Value> = self.user()?["childorder"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut order = order;
        let theirs = other.children()?.clone();
        let user = &mut self.root["data"]["User"];
        let their_order = other.user()?["childorder"].as_array().cloned();
        for (key, child) in theirs {
            let listed = |list: &[Value]| list.iter().any(|k| k.as_str() == Some(&key));
            let new_here = !listed(&order) && their_order.as_deref().is_some_and(listed);
            user["children"][&key] = child;
            if new_here {
                order.push(Value::String(key));
            }
        }
        user["childorder"] = Value::Array(order);
        self.set_name(&name)
    }

    /// The file's bytes in Engine DJ's layout.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        use serde::Serialize;
        let mut out = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
        self.root
            .serialize(&mut ser)
            .map_err(|e| bad(format!("can't write ({e})")))?;
        out.push(b'\n');
        Ok(out)
    }

    /// Write to `path`: a temporary file beside it, synced, renamed over
    /// the old one. The result is read back and checked before the rename.
    pub fn write(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        let bytes = self.to_bytes()?;
        if EngineProfile::parse(&bytes)? != *self {
            return Err(bad("what would be written doesn't match; not writing"));
        }
        let tmp = path.with_extension("opencrate-tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
        }
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        log::info!("player settings: wrote {}", path.display());
        Ok(())
    }
}

/// The file of the computer profile called `name` in `dir`. A name that
/// could point outside the folder (or is empty) is refused.
pub fn local_path(dir: &Path, name: &str) -> Result<PathBuf> {
    let name = name.trim();
    let bad_char = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    if name.is_empty() || name.len() > 64 || name.starts_with('.') || name.contains(bad_char) {
        return Err(bad("that isn't a usable profile name"));
    }
    Ok(dir.join(format!("{name}.profile")))
}

/// The named profiles in `dir` (Engine DJ's `UserProfiles` folder): name
/// and path, by name. Files that don't parse are left out.
pub fn list_local(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("profile") {
            continue;
        }
        if let Ok(p) = EngineProfile::load(&path) {
            let name = match p.name() {
                n if n.is_empty() => path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                n => n,
            };
            out.push((name, path));
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"{
    "data": {
        "User": {
            "childorder": [
                "Name",
                "SyncMode",
                "NeedleLock",
                "TrackEndWarningTime",
                "PlayerColor1",
                "DefaultSpeedRange"
            ],
            "children": {
                "DefaultSpeedRange": {
                    "string": "±8",
                    "type": 4
                },
                "Name": {
                    "string": "",
                    "type": 8
                },
                "NeedleLock": {
                    "state": false,
                    "type": 1
                },
                "PlayerColor1": {
                    "color": "#ff2b84ef",
                    "type": 16
                },
                "SyncMode": {
                    "string": "Beat",
                    "type": 4
                },
                "TrackEndWarningTime": {
                    "type": 0,
                    "value": 30
                }
            }
        }
    }
}
"##;

    #[test]
    fn an_unchanged_profile_writes_back_identically() {
        let p = EngineProfile::parse(SAMPLE.as_bytes()).unwrap();
        assert_eq!(p.to_bytes().unwrap(), SAMPLE.as_bytes());
    }

    #[test]
    fn view_follows_childorder_without_the_name() {
        let p = EngineProfile::parse(SAMPLE.as_bytes()).unwrap();
        let keys: Vec<_> = p.view().into_iter().map(|v| v.key).collect();
        assert_eq!(
            keys,
            [
                "SyncMode",
                "NeedleLock",
                "TrackEndWarningTime",
                "PlayerColor1",
                "DefaultSpeedRange"
            ]
        );
    }

    #[test]
    fn a_change_touches_only_that_setting() {
        let mut p = EngineProfile::parse(SAMPLE.as_bytes()).unwrap();
        p.set("SyncMode", "Tempo".into()).unwrap();
        p.set("NeedleLock", true.into()).unwrap();
        p.set("TrackEndWarningTime", 45.into()).unwrap();
        p.set("PlayerColor1", "#ffea2828".into()).unwrap();
        let text = String::from_utf8(p.to_bytes().unwrap()).unwrap();
        let expected = SAMPLE
            .replace("\"Beat\"", "\"Tempo\"")
            .replace("\"state\": false", "\"state\": true")
            .replace("\"value\": 30", "\"value\": 45")
            .replace("#ff2b84ef", "#ffea2828");
        assert_eq!(text, expected);
    }

    #[test]
    fn values_that_dont_suit_the_setting_are_refused() {
        let mut p = EngineProfile::parse(SAMPLE.as_bytes()).unwrap();
        assert!(p.set("SyncMode", "Nonsense".into()).is_err());
        assert!(p.set("NeedleLock", "yes".into()).is_err());
        assert!(p.set("TrackEndWarningTime", 1.5.into()).is_err());
        assert!(p.set("PlayerColor1", "red".into()).is_err());
        assert!(p.set("Missing", true.into()).is_err());
        assert!(p.set("Name", "x".into()).is_err());
    }

    #[test]
    fn taking_a_profile_keeps_the_name() {
        let mut stick = EngineProfile::parse(SAMPLE.as_bytes()).unwrap();
        let mut other = EngineProfile::parse(SAMPLE.as_bytes()).unwrap();
        other.set_name("TEST Profile").unwrap();
        other.set("SyncMode", "Bar".into()).unwrap();
        stick.take_from(&other).unwrap();
        assert_eq!(stick.name(), "");
        let sync = stick.view().into_iter().find(|v| v.key == "SyncMode");
        assert_eq!(sync.unwrap().value, Value::from("Bar"));
    }

    #[test]
    fn a_damaged_profile_is_refused() {
        assert!(EngineProfile::parse(b"{").is_err());
        assert!(EngineProfile::parse(b"{}").is_err());
        let no_type = SAMPLE.replace("\"type\": 1", "\"type\": 99");
        assert!(EngineProfile::parse(no_type.as_bytes()).is_err());
    }

    #[test]
    fn profile_names_cannot_leave_the_folder() {
        let dir = Path::new("/profiles");
        assert!(local_path(dir, "Club A").is_ok());
        for name in ["", "  ", "../x", "a/b", "a\\b", ".hidden", "x:y"] {
            assert!(local_path(dir, name).is_err(), "{name}");
        }
    }

    #[test]
    fn write_replaces_the_file_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("user.profile");
        std::fs::write(&path, SAMPLE).unwrap();
        let mut p = EngineProfile::load(&path).unwrap();
        p.set("SyncMode", "Bar".into()).unwrap();
        p.write(&path).unwrap();
        assert_eq!(EngineProfile::load(&path).unwrap(), p);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// Real files, when around: every profile on the computer and a mounted
    /// stick's round-trips byte for byte.
    #[test]
    fn real_profiles_round_trip() {
        let mut paths: Vec<PathBuf> = local_dir()
            .and_then(|d| list_local(&d).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        if let Ok(vols) = std::fs::read_dir("/Volumes") {
            paths.extend(
                vols.flatten()
                    .map(|v| v.path().join(STICK_FILE))
                    .filter(|p| p.is_file()),
            );
        }
        for path in paths {
            let bytes = std::fs::read(&path).unwrap();
            let p = EngineProfile::parse(&bytes).unwrap();
            assert_eq!(p.to_bytes().unwrap(), bytes, "{}", path.display());
        }
    }
}
