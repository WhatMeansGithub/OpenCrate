//! What a mapping changes compared with another, row by row: the mapping
//! directory shows it on a community mapping's page against the official
//! mapping. Rows match by the control they read (its MIDI message when the
//! device file or the row gives one, so a control name and its message are
//! the same control), their condition and `when`.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::mapping::{Mapping, Row};
use crate::{merge, Device, Midi};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    /// `added`, `removed` or `changed`.
    pub kind: &'static str,
    /// The control's name, or its MIDI message.
    pub control: String,
    /// Its MIDI message, when known (for marking it on a picture).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub midi: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub condition: String,
    pub when: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// The rows `other` changes compared with `base`. An override (`based_on`
/// set) is applied on top of `base` first.
pub fn rows(base: &Mapping, other: &Mapping, device: Option<&Device>) -> Vec<Change> {
    let merged;
    let other = if other.based_on.is_some() {
        merged = merge::apply(base, other);
        &merged
    } else {
        other
    };
    let a = table(base, device);
    let b = table(other, device);
    let mut out = Vec::new();
    for (key, (row, before)) in &a {
        match b.get(key) {
            None => out.push(change("removed", key, row, Some(before.clone()), None)),
            Some((_, after)) if after != before => out.push(change(
                "changed",
                key,
                row,
                Some(before.clone()),
                Some(after.clone()),
            )),
            _ => {}
        }
    }
    for (key, (row, after)) in &b {
        if !a.contains_key(key) {
            out.push(change("added", key, row, None, Some(after.clone())));
        }
    }
    out.sort_by(|x, y| {
        (&x.control, &x.condition, &x.when).cmp(&(&y.control, &y.condition, &y.when))
    });
    out
}

type Key = (String, String, String);

struct Target {
    name: String,
    midi: Option<String>,
}

fn table(m: &Mapping, device: Option<&Device>) -> BTreeMap<Key, (Target, String)> {
    let mut out = BTreeMap::new();
    for r in m.rows.iter().filter(|r| !r.remove) {
        let (_, condition, when) = r.key();
        let t = target(r, device);
        let key = (
            t.midi.clone().unwrap_or_else(|| t.name.clone()),
            condition,
            when,
        );
        let what = does(r);
        out.entry(key)
            .and_modify(|(_, w): &mut (Target, String)| {
                w.push_str("; ");
                w.push_str(&what);
            })
            .or_insert((t, what));
    }
    out
}

fn target(r: &Row, device: Option<&Device>) -> Target {
    let from_device = || {
        let name = r.control.as_ref()?;
        device?.controls.get(name)?.midi.clone()
    };
    let midi = r
        .midi
        .clone()
        .or_else(from_device)
        .map(|t| Midi::parse(&t).map(|m| m.to_string()).unwrap_or(t));
    let name = r
        .control
        .clone()
        .or_else(|| r.name.clone())
        .or_else(|| midi.clone())
        .unwrap_or_default();
    Target { name, midi }
}

/// What a row does, in one line.
fn does(r: &Row) -> String {
    let mut s = if r.off {
        "off".to_string()
    } else if let Some(b) = &r.bind {
        b.clone()
    } else if let Some(j) = &r.js {
        format!("script {j}")
    } else if let Some(s) = &r.script {
        s.clone()
    } else {
        String::new()
    };
    if !r.options.is_empty() {
        s.push_str(&format!(" ({})", r.options.join(", ")));
    }
    s
}

fn change(
    kind: &'static str,
    key: &Key,
    t: &Target,
    before: Option<String>,
    after: Option<String>,
) -> Change {
    Change {
        kind,
        control: t.name.clone(),
        midi: t.midi.clone(),
        condition: key.1.clone(),
        when: key.2.clone(),
        before,
        after,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(rows: &str) -> Mapping {
        Mapping::from_json(&format!(
            r#"{{"format":"opendj-mapping","version":2,"name":"T","rows":[{rows}]}}"#
        ))
        .unwrap()
    }

    #[test]
    fn finds_added_removed_and_changed_rows() {
        let base = m(r#"{"midi":"90 0B","bind":"[Channel1],play"},
                        {"midi":"90 0C","bind":"[Channel1],cue_default"}"#);
        let other = m(r#"{"midi":"90 0B","bind":"[Channel1],cue_default"},
                         {"midi":"90 0D","if":"shift","bind":"[Channel1],sync_enabled"}"#);
        let d = rows(&base, &other, None);
        let kinds: Vec<_> = d.iter().map(|c| (c.kind, c.control.as_str())).collect();
        assert_eq!(
            kinds,
            [
                ("changed", "90 0B"),
                ("removed", "90 0C"),
                ("added", "90 0D")
            ]
        );
        assert_eq!(d[0].before.as_deref(), Some("[Channel1],play"));
        assert_eq!(d[2].condition, "shift");
    }

    #[test]
    fn a_control_name_matches_its_message() {
        let device = Device::from_json(
            r#"{"format":"opendj-device","version":1,"name":"D",
                "controls":{"deck1.play":{"kind":"button","midi":"90 0B"}}}"#,
        )
        .unwrap();
        let base = m(r#"{"midi":"90 0B","bind":"[Channel1],play"}"#);
        let other = m(r#"{"control":"deck1.play","bind":"[Channel1],play"}"#);
        assert!(rows(&base, &other, Some(&device)).is_empty());
    }

    #[test]
    fn an_override_shows_only_its_changes() {
        let base = m(r#"{"midi":"90 0B","bind":"[Channel1],play"},
                        {"midi":"90 0C","bind":"[Channel1],cue_default"}"#);
        let mut over = m(r#"{"midi":"90 0C","bind":"[Channel1],sync_enabled"}"#);
        over.based_on = Some("Base".into());
        let d = rows(&base, &over, None);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].kind, "changed");
    }
}
