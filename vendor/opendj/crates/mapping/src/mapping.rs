//! Mappings and overrides: what each control does.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::condition::Condition;

pub const MAPPING_FORMAT: &str = "opendj-mapping";
/// The newest version this crate reads and the one it writes.
pub const VERSION: u64 = 2;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mapping {
    pub format: String,
    pub version: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller: Option<Controller>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tested_with: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<ScriptFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decks: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_order: Option<[u8; 4]>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub modifiers: IndexMap<String, Modifier>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub layers: IndexMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lights: Vec<Light>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub sources: IndexMap<String, String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Controller {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptFile {
    pub file: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Modifier {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    #[serde(default, rename = "for", skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumes: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

pub const MODIFIER_TYPES: &[&str] = &[
    "hold", "toggle", "latch", "cycle", "radio", "timed", "chord", "value",
];
pub const WHENS: &[&str] = &["press", "release", "long", "tap", "double"];
pub const TAKEOVERS: &[&str] = &["jump", "pickup", "scale"];

/// What one control does on one condition.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Row {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, rename = "if", skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub js: Option<String>,
    /// The group a `js` function is called with, `[Channel1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub steps: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub by_position: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub off: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// What one control's light shows on one condition.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Light {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, rename = "if", skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_value: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_value: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub js: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<IndexMap<String, u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_notes: Option<bool>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub by_position: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub off: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The address a row or light is for: a control name, else its MIDI text.
pub(crate) fn target_key(control: &Option<String>, midi: &Option<String>) -> String {
    match (control, midi) {
        (Some(c), _) => c.clone(),
        (None, Some(m)) => crate::Midi::parse(m)
            .map(|m| m.to_string())
            .unwrap_or_else(|| m.clone()),
        (None, None) => String::new(),
    }
}

/// A condition as written, tidied so that `"shift&loops"` and `"shift & loops"`
/// count as the same.
pub(crate) fn condition_key(c: &Option<String>) -> String {
    match c {
        Some(t) => Condition::parse(t)
            .map(|c| c.to_string())
            .unwrap_or_else(|_| t.trim().to_string()),
        None => String::new(),
    }
}

impl Row {
    pub fn target(&self) -> String {
        target_key(&self.control, &self.midi)
    }

    pub fn when(&self) -> &str {
        self.when.as_deref().unwrap_or("press")
    }

    /// The key an override matches rows by: target, condition and `when`.
    pub fn key(&self) -> (String, String, String) {
        (
            self.target(),
            condition_key(&self.condition),
            self.when().to_string(),
        )
    }

    pub fn has_action(&self) -> bool {
        self.bind.is_some() || self.js.is_some() || self.script.is_some()
    }
}

impl Light {
    pub fn target(&self) -> String {
        target_key(&self.control, &self.midi)
    }

    pub fn key(&self) -> (String, String) {
        (self.target(), condition_key(&self.condition))
    }

    pub fn has_source(&self) -> bool {
        self.bind.is_some() || self.js.is_some() || self.script.is_some()
    }
}

impl Mapping {
    pub fn new(name: &str) -> Self {
        Self {
            format: MAPPING_FORMAT.into(),
            version: VERSION,
            name: name.into(),
            ..Default::default()
        }
    }

    /// Reads a version 2 or version 1 mapping. Version 1 is brought up to
    /// version 2 on the way in (see [`crate::upgrade`]).
    pub fn from_json(text: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        Self::from_value(v)
    }

    pub fn from_value(v: Value) -> Result<Self, String> {
        let Value::Object(o) = &v else {
            return Err("a mapping is a JSON object".into());
        };
        let format = o.get("format").and_then(Value::as_str);
        let version = o.get("version").and_then(Value::as_u64);
        match (format, version) {
            (Some(MAPPING_FORMAT), Some(2)) => serde_json::from_value(v).map_err(|e| e.to_string()),
            (Some(MAPPING_FORMAT), Some(n)) if n > VERSION => {
                Err(format!("version {n} is newer than this reader ({VERSION})"))
            }
            (Some(MAPPING_FORMAT), Some(1)) | (None, None) => crate::upgrade::from_v1(v),
            (Some(f), _) if f != MAPPING_FORMAT => {
                Err(format!("format is {f:?}, not {MAPPING_FORMAT:?}"))
            }
            _ => Err("missing or unknown version".into()),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a mapping always serialises") + "\n"
    }

    /// The layers, parsed. Layers that don't parse are left out (validation
    /// reports them).
    pub fn parsed_layers(&self) -> BTreeMap<String, Condition> {
        self.layers
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), Condition::parse(v).ok()?)))
            .collect()
    }

    /// Every row for one target and `when` whose condition holds, best first:
    /// the one with the most terms, and on a tie the one listed last.
    pub fn rows_for<'a>(
        &'a self,
        target: &str,
        when: &str,
        state: &dyn crate::condition::Lookup,
    ) -> Vec<&'a Row> {
        let layers = self.parsed_layers();
        let mut hits: Vec<(usize, usize, &Row)> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.target() == target && r.when() == when && !r.off)
            .filter_map(|(i, r)| match &r.condition {
                None => Some((0, i, r)),
                Some(c) => {
                    let c = Condition::parse(c).ok()?;
                    c.eval(state, &layers).then(|| (c.terms(&layers), i, r))
                }
            })
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        hits.into_iter().map(|(_, _, r)| r).collect()
    }
}
