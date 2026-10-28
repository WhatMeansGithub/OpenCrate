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

/// What OpenCrate knows about one setting, read off Engine DJ's own
/// preferences window (2026-10-25, against a profile whose values were
/// known): its name there, the page it is on, and either the two names of
/// an on/off switch or the choices of a choice setting.
struct Meta {
    key: &'static str,
    label: &'static str,
    group: &'static str,
    /// For a toggle: what Engine calls it when off, and when on.
    off_on: Option<(&'static str, &'static str)>,
    choices: &'static [&'static str],
    /// Engine DJ shows it as a slider (the choices are its steps, or, for a
    /// number, the number is the position).
    slider: bool,
}

const fn toggle(
    key: &'static str,
    label: &'static str,
    group: &'static str,
    off: &'static str,
    on: &'static str,
) -> Meta {
    Meta {
        key,
        label,
        group,
        off_on: Some((off, on)),
        choices: &[],
        slider: false,
    }
}

const fn choice(
    key: &'static str,
    label: &'static str,
    group: &'static str,
    choices: &'static [&'static str],
) -> Meta {
    Meta {
        key,
        label,
        group,
        off_on: None,
        choices,
        slider: false,
    }
}

const fn slider(
    key: &'static str,
    label: &'static str,
    group: &'static str,
    choices: &'static [&'static str],
) -> Meta {
    Meta {
        slider: true,
        ..choice(key, label, group, choices)
    }
}

const fn plain(key: &'static str, label: &'static str, group: &'static str) -> Meta {
    choice(key, label, group, &[])
}

/// The pages of Engine DJ's profile window, in its order.
pub const GROUPS: [&str; 7] = [
    "Playback",
    "Cues/Loops",
    "Display",
    "Safety",
    "Library",
    "Deck colors",
    "Other",
];

/// The eight colours of Engine DJ's deck colour wheel (stored as
/// `#aarrggbb`), clockwise from the top right. Read off the wheel
/// 2026-10-25; four of them match values seen in real profiles exactly.
pub const PALETTE: [&str; 8] = [
    "#ffbc3cc3", // purple
    "#ffea2828", // red
    "#ffea8f32", // orange
    "#fff9ce19", // yellow
    "#ff86e012", // lime
    "#ff02c63e", // green
    "#ff1cd2e5", // cyan
    "#ff2b84ef", // blue
];

const LOOP_SIZES: &[&str] = &["None", "1", "2", "4", "8", "16", "32"];

const META: &[Meta] = &[
    // Playback
    toggle(
        "PlatterMode",
        "Motorized Platter Start",
        "Playback",
        "Normal",
        "Instant",
    ),
    toggle(
        "MotorizedPlatterTorque",
        "Motor Torque",
        "Playback",
        "Low",
        "High",
    ),
    choice(
        "TrackSpeed",
        "Track Speed",
        "Playback",
        &["33 RPM", "45 RPM"],
    ),
    toggle("TurntableMode", "Turntable Mode", "Playback", "Off", "On"),
    choice(
        "DefaultPlayBackPosition",
        "Track Start Position",
        "Playback",
        &["Cue Position", "Track Start"],
    ),
    toggle(
        "MaintainPlayState",
        "Maintain Play State on Load",
        "Playback",
        "Off",
        "On",
    ),
    toggle(
        "CensorBehavior",
        "Censor Button Behavior",
        "Playback",
        "Censor",
        "Silent Cue",
    ),
    choice(
        "DefaultSpeedRange",
        "Default Speed Range",
        "Playback",
        &["±4", "±8", "±10", "±20", "±50"],
    ),
    slider(
        "NudgeSensitivity",
        "Nudge Sensitivity",
        "Playback",
        &["Min", "Low", "Mid", "High", "Max"],
    ),
    choice(
        "SyncMode",
        "Sync Mode",
        "Playback",
        &["Bar", "Beat", "Tempo"],
    ),
    choice(
        "SyncButtonAction",
        "Sync Button Action",
        "Playback",
        &["Toggle", "Shift Disable"],
    ),
    choice(
        "PitchBendAction",
        "Pitch Control Type",
        "Playback",
        &["Pitch Bend", "Range"],
    ),
    choice(
        "PitchBendBehavior",
        "Pitch Bend Behavior",
        "Playback",
        &["Fixed", "Progressive"],
    ),
    choice(
        "KeySyncMode",
        "Key Sync Mode",
        "Playback",
        &["Fuzzy", "Strict"],
    ),
    toggle(
        "StemFxBehavior",
        "Acapella/Instrumental FX",
        "Playback",
        "Primary",
        "Shift",
    ),
    // Cues/Loops
    choice(
        "QuantizeToGrid",
        "Cue/Loop Quantization",
        "Cues/Loops",
        &["1/8", "1/4", "1/2", "1", "4"],
    ),
    toggle(
        "PausedHotCueBehaviour",
        "Paused Hot Cue Behavior",
        "Cues/Loops",
        "Momentary",
        "Trigger",
    ),
    choice(
        "DefaultLoopSize",
        "Default Loop Size",
        "Cues/Loops",
        LOOP_SIZES,
    ),
    choice(
        "DefaultBeatJump",
        "Default Beat Jump Size",
        "Cues/Loops",
        LOOP_SIZES,
    ),
    choice("LoopOutMode", "Smart Loops", "Cues/Loops", &["Off", "On"]),
    toggle(
        "SavedLoopBehaviour",
        "Saved Loop Behavior",
        "Cues/Loops",
        "Disable",
        "Reloop",
    ),
    toggle(
        "PausedSavedLoopBehavior",
        "Paused Saved Loop Behavior",
        "Cues/Loops",
        "Enable",
        "Trigger",
    ),
    // Display
    toggle(
        "DisplayFileName",
        "Track Title",
        "Display",
        "Metadata",
        "Filename",
    ),
    toggle(
        "TimeDisplayMode",
        "Time Format",
        "Display",
        "Dynamic",
        "Static",
    ),
    slider("TrackEndWarningTime", "Track End Warning", "Display", &[]),
    toggle("OnAirMode", "On Air Mode", "Display", "Off", "On"),
    choice(
        "SyncIndicator",
        "Sync Indicator",
        "Display",
        &["Beat Phase", "Beat Keeper"],
    ),
    choice(
        "WaveformStyle",
        "Waveform Style",
        "Display",
        &["Tri-Band", "RGB"],
    ),
    // Safety
    choice(
        "LockPlayingDeck",
        "Lock Playing Deck",
        "Safety",
        &["Off", "On"],
    ),
    toggle("NeedleLock", "Needle Lock", "Safety", "Off", "On"),
    toggle("PadLock", "Pad Lock", "Safety", "Off", "On"),
    choice(
        "KeyAdjust",
        "Key Adjust",
        "Safety",
        &["Normal", "Long Press"],
    ),
    // Library
    toggle("ShowStemsList", "Stems List", "Library", "Off", "On"),
    choice(
        "KeyDisplayMode",
        "Key Notation",
        "Library",
        &["Sharps", "Flats", "Open Key", "Camelot"],
    ),
    choice(
        "KeyCompatibility",
        "Key Filter",
        "Library",
        &["Match", "Compatible"],
    ),
    choice(
        "BPMRange",
        "BPM Range",
        "Library",
        &["58-115", "68-135", "78-155", "88-175", "98-195"],
    ),
    choice(
        "BpmTolerance",
        "BPM Filter Tolerance",
        "Library",
        &["±0", "±1", "±2", "±3", "±5", "±10", "±15"],
    ),
    choice(
        "CollectionBrowseBehavior",
        "Collection Browse Behavior",
        "Library",
        &["Select", "Open"],
    ),
    // Deck colors: the device picks which colours are shown (Players: four
    // players with two layers; consoles: one colour per deck)
    choice(
        "Product",
        "Device",
        "Deck colors",
        &["Players", "2 Deck Consoles", "4 Deck Consoles"],
    ),
    plain("PlayerColor1A", "Player 1 · Layer A", "Deck colors"),
    plain("PlayerColor1B", "Player 1 · Layer B", "Deck colors"),
    plain("PlayerColor2A", "Player 2 · Layer A", "Deck colors"),
    plain("PlayerColor2B", "Player 2 · Layer B", "Deck colors"),
    plain("PlayerColor3A", "Player 3 · Layer A", "Deck colors"),
    plain("PlayerColor3B", "Player 3 · Layer B", "Deck colors"),
    plain("PlayerColor4A", "Player 4 · Layer A", "Deck colors"),
    plain("PlayerColor4B", "Player 4 · Layer B", "Deck colors"),
    plain("PlayerColor1", "Consoles · Deck 1", "Deck colors"),
    plain("PlayerColor2", "Consoles · Deck 2", "Deck colors"),
    plain("PlayerColor3", "Consoles · Deck 3", "Deck colors"),
    plain("PlayerColor4", "Consoles · Deck 4", "Deck colors"),
];

fn meta(key: &str) -> Option<&'static Meta> {
    META.iter().find(|m| m.key == key)
}

/// A setting with its current value, for showing.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SettingView {
    pub key: String,
    /// Its name in Engine DJ's window (the key when OpenCrate doesn't
    /// know it).
    pub label: String,
    /// The page it is on in Engine DJ's window (one of [`GROUPS`]).
    pub group: &'static str,
    pub kind: Kind,
    /// The value as JSON: a number, true / false, or text (colours as
    /// `#aarrggbb`).
    pub value: Value,
    /// For a toggle: the names of off and on.
    pub off_on: Option<(&'static str, &'static str)>,
    /// For a choice: what it can be changed to. Empty when not known.
    pub choices: Vec<&'static str>,
    /// Shown as a slider (a number, or the steps of `choices`).
    pub slider: bool,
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
                let known = meta(key);
                Some(SettingView {
                    key: key.to_owned(),
                    label: known.map_or(key, |m| m.label).to_owned(),
                    group: known.map_or("Other", |m| m.group),
                    kind,
                    value: child[kind.field()].clone(),
                    off_on: known.and_then(|m| m.off_on),
                    slider: known.is_some_and(|m| m.slider),
                    choices: if kind == Kind::Choice {
                        known.map_or(&[][..], |m| m.choices).to_vec()
                    } else {
                        Vec::new()
                    },
                })
            })
            .collect()
    }

    /// Change one setting. The value must suit the setting's kind; a choice
    /// must be one OpenCrate knows, a colour one of [`PALETTE`].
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
            (Kind::Number, Value::Number(n)) => n.as_i64().is_some_and(|n| (0..=3600).contains(&n)),
            (Kind::Toggle, Value::Bool(_)) => true,
            (Kind::Choice, Value::String(s)) => {
                meta(key).is_some_and(|m| m.choices.contains(&s.as_str()))
            }
            (Kind::Color, Value::String(s)) => PALETTE.contains(&s.as_str()),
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

    /// Whether `other` holds the same settings, whatever its name.
    pub fn same_settings(&self, other: &EngineProfile) -> bool {
        let strip = |p: &EngineProfile| {
            let mut children = p.children().cloned().unwrap_or_default();
            children.remove("Name");
            children
        };
        strip(self) == strip(other)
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

/// Put the settings of the computer's profile `name` onto the stick's own
/// profile (`Engine Library/user.profile`): the stick's name for it stays,
/// settings the computer profile lacks stay, and the old file is backed up
/// first. A stick without a profile gets the computer's settings with an
/// empty name (Engine DJ shows the drive's name). The stick's `Engine
/// Library` folder must exist.
pub fn put_on_stick(stick: &Path, name: &str, backups_root: &Path) -> Result<()> {
    let dir = local_dir().ok_or_else(|| bad("Engine DJ has no profiles on this computer"))?;
    put_on_stick_from(&dir, stick, name, backups_root)
}

/// `put_on_stick` with the folder of profiles given.
fn put_on_stick_from(dir: &Path, stick: &Path, name: &str, backups_root: &Path) -> Result<()> {
    let theirs = EngineProfile::load(&local_path(dir, name)?)?;
    let file = stick.join(STICK_FILE);
    if !file.parent().is_some_and(Path::is_dir) {
        return Err(Error::NotFound(stick.join("Engine Library")));
    }
    let mut mine = if file.is_file() {
        let mut mine = EngineProfile::load(&file)?;
        mine.take_from(&theirs)?;
        mine
    } else {
        let mut fresh = theirs;
        fresh.set_name("")?;
        fresh
    };
    super::backup(stick, &[STICK_FILE], backups_root)?;
    mine.write(&file)?;
    log::info!(
        "player settings: put profile \"{name}\" on {}",
        stick.display()
    );
    Ok(())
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
        assert!(p.set("PlayerColor1", "#ff123456".into()).is_err());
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
    fn every_known_setting_is_on_a_page_and_fits_its_kind() {
        for m in META {
            assert!(GROUPS.contains(&m.group), "{}", m.key);
            assert!(m.off_on.is_none() || m.choices.is_empty(), "{}", m.key);
        }
    }

    /// Real files, when around: the table matches what's in them (kinds
    /// and the current value being one of the choices).
    #[test]
    fn the_table_fits_real_profiles() {
        let mut paths: Vec<PathBuf> = local_dir()
            .and_then(|d| list_local(&d).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        paths.extend(
            std::fs::read_dir("/Volumes")
                .into_iter()
                .flatten()
                .flatten()
                .map(|v| v.path().join(STICK_FILE))
                .filter(|p| p.is_file()),
        );
        for path in paths {
            for v in EngineProfile::load(&path).unwrap().view() {
                let Some(m) = meta(&v.key) else { continue };
                match v.kind {
                    Kind::Toggle => assert!(m.off_on.is_some(), "{} toggle", v.key),
                    Kind::Choice if !m.choices.is_empty() => assert!(
                        m.choices.contains(&v.value.as_str().unwrap()),
                        "{} = {} in {}",
                        v.key,
                        v.value,
                        path.display()
                    ),
                    Kind::Color => assert!(
                        PALETTE.contains(&v.value.as_str().unwrap()),
                        "{} = {}",
                        v.key,
                        v.value
                    ),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn the_name_doesnt_make_profiles_differ() {
        let mut a = EngineProfile::parse(SAMPLE.as_bytes()).unwrap();
        let mut b = a.clone();
        b.set_name("Club").unwrap();
        assert!(a.same_settings(&b));
        a.set("SyncMode", "Bar".into()).unwrap();
        assert!(!a.same_settings(&b));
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

    #[test]
    fn a_computer_profile_goes_onto_the_stick_and_the_old_one_is_backed_up() {
        let tmp = tempfile::tempdir().unwrap();
        let profiles = tmp.path().join("UserProfiles");
        std::fs::create_dir_all(&profiles).unwrap();
        // A computer profile with another needle lock, named "Mine".
        let mine = SAMPLE.replace("\"state\": false", "\"state\": true");
        std::fs::write(profiles.join("Mine.profile"), &mine).unwrap();
        let stick = tmp.path().join("STICK");
        std::fs::create_dir_all(stick.join("Engine Library")).unwrap();
        let backups = tmp.path().join("backups");

        // No profile on the stick yet: it gets the settings, with no name.
        put_on_stick_from(&profiles, &stick, "Mine", &backups).unwrap();
        let on_stick = EngineProfile::load(&stick.join(STICK_FILE)).unwrap();
        assert_eq!(on_stick.name(), "");
        assert!(on_stick.same_settings(&EngineProfile::parse(mine.as_bytes()).unwrap()));

        // A profile the player made keeps its name; its settings follow.
        let player = SAMPLE.replace(
            "\"Name\": {\n                    \"string\": \"\"",
            "\"Name\": {\n                    \"string\": \"SC6000\"",
        );
        std::fs::write(stick.join(STICK_FILE), &player).unwrap();
        put_on_stick_from(&profiles, &stick, "Mine", &backups).unwrap();
        let after = EngineProfile::load(&stick.join(STICK_FILE)).unwrap();
        assert_eq!(after.name(), "SC6000");
        assert!(after.same_settings(&on_stick));
        assert!(
            backups.join("player-settings").join("STICK").is_dir(),
            "the old file is backed up"
        );

        // A profile that isn't there, or a stick without Engine Library, is refused.
        assert!(put_on_stick_from(&profiles, &stick, "Nope", &backups).is_err());
        let bare = tmp.path().join("BARE");
        std::fs::create_dir_all(&bare).unwrap();
        assert!(put_on_stick_from(&profiles, &bare, "Mine", &backups).is_err());
    }
}
