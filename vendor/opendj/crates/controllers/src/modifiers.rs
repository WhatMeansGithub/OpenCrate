//! Version 2 mappings' typed modifiers ([`opendj_mapping::modifiers`]) and
//! conditions as a controller runs them, reading app state from the
//! control registry. Modifier values sit with the mapping's variables, so
//! openDJscript's `var` and version 1 layers read them too.

use std::collections::HashMap;

use opendj_control::ControlRegistry;
use opendj_mapping::{Condition, Lookup, Value};

pub use opendj_mapping::modifiers::{key, Def, Kind, Modifiers, Span};

/// The leading deck's tempo, for spans in beats and bars.
pub(crate) fn leading_bpm(registry: &ControlRegistry) -> f64 {
    let deck = (1..=4)
        .find(|d| {
            registry
                .get(&format!("[Channel{d}]"), "sync_leader")
                .is_some_and(|c| c.get() > 0.0)
        })
        .unwrap_or(1);
    registry
        .get(&format!("[Channel{deck}]"), "bpm")
        .map(|c| c.get())
        .unwrap_or(120.0)
}

/// A modifier as the mapping defines it, its controls as `(status, number)`
/// keys the way script rows key presses.
pub(crate) struct State<'a> {
    pub vars: &'a HashMap<String, f64>,
    pub defs: &'a [Def],
    pub registry: &'a ControlRegistry,
}

impl Lookup for State<'_> {
    fn value(&self, name: &str) -> Option<Value> {
        if name.starts_with('[') {
            let (group, key) = crate::format::split_control(name)?;
            return self
                .registry
                .get(&group, &key)
                .map(|c| Value::Number(c.get()));
        }
        if let Some(v) = self.vars.get(name) {
            return Some(match self.defs.iter().find(|d| d.name == name) {
                Some(d) => d.shown(*v),
                None => Value::Number(*v),
            });
        }
        if let Some(d) = self.defs.iter().find(|d| d.name == name) {
            return Some(d.shown(d.default));
        }
        let (deck, word) = name.strip_prefix("deck")?.split_once('.')?;
        let deck: u8 = deck.parse().ok().filter(|d| (1..=4).contains(d))?;
        let key = match word {
            "playing" => "play",
            "loaded" => "track_loaded",
            "loop" => "loop_enabled",
            "sync" => "sync_enabled",
            "master" => "sync_leader",
            "slip" => "slip_enabled",
            "keylock" => "keylock",
            _ => return None,
        };
        self.registry
            .get(&format!("[Channel{deck}]"), key)
            .map(|c| Value::Number(c.get()))
    }
}

/// Whether a condition holds now.
pub(crate) fn holds(
    c: &Condition,
    vars: &HashMap<String, f64>,
    defs: &[Def],
    registry: &ControlRegistry,
) -> bool {
    let state = State {
        vars,
        defs,
        registry,
    };
    c.eval(&state, &Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn defs() -> Vec<Def> {
        vec![
            Def::from_json("shift", &json!({ "type": "hold", "midi": "90 3F" })).unwrap(),
            Def::from_json(
                "mode",
                &json!({ "type": "cycle", "states": ["hotcues", "loops"], "next_midi": "90 42" }),
            )
            .unwrap(),
        ]
    }

    #[test]
    fn conditions_read_modifiers_and_app_state() {
        let reg = ControlRegistry::new();
        reg.toggle("[Channel1]", "play");
        let d = defs();
        let mut vars = HashMap::new();
        vars.insert("mode".to_string(), 1.0);
        let c = |t: &str| Condition::parse(t).unwrap();
        assert!(holds(&c("mode == loops"), &vars, &d, &reg));
        assert!(!holds(&c("deck1.playing"), &vars, &d, &reg));
        reg.get("[Channel1]", "play").unwrap().set(1.0);
        assert!(holds(&c("deck1.playing & !shift"), &vars, &d, &reg));
        assert!(holds(&c("[Channel1],play"), &vars, &d, &reg));
        assert!(!holds(&c("layout == jam"), &vars, &d, &reg));
    }
}
