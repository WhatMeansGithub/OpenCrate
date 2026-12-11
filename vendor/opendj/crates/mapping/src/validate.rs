//! Checks a device file or mapping against the spec, beyond what JSON
//! parsing catches: known kinds and types, MIDI messages that parse,
//! conditions that parse, controls that exist in the device file, modifiers
//! with the fields their type needs, and names a condition reads.

use std::collections::HashSet;

use crate::condition::Condition;
use crate::device::{is_control_name, Device, CATEGORIES, CONTROL_KINDS, ENCODINGS, LIGHT_TYPES};
use crate::mapping::{Mapping, MODIFIER_TYPES, TAKEOVERS, WHENS};
use crate::Midi;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Level {
    /// The file breaks the spec; apps may refuse it.
    Error,
    /// Allowed, but probably not what the author meant.
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub level: Level,
    /// Where: `rows/3`, `modifiers/padmode`, `controls/deck1.play`.
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let level = match self.level {
            Level::Error => "error",
            Level::Warning => "warning",
        };
        write!(f, "{level}: {}: {}", self.path, self.message)
    }
}

/// App-state words the spec lists. `deckN.` words take any deck number.
pub const APP_STATE_DECK_WORDS: &[&str] = &[
    "playing",
    "loaded",
    "loop",
    "sync",
    "master",
    "slip",
    "keylock",
    "instrument",
];
pub const APP_STATE_WORDS: &[&str] = &["layout", "browse.target"];

pub fn is_app_state_word(name: &str) -> bool {
    if APP_STATE_WORDS.contains(&name) || (name.starts_with('[') && name.contains("],")) {
        return true;
    }
    if let Some(rest) = name.strip_prefix("deck") {
        if let Some((n, word)) = rest.split_once('.') {
            return n.parse::<u8>().is_ok_and(|n| (1..=8).contains(&n))
                && APP_STATE_DECK_WORDS.contains(&word);
        }
    }
    false
}

struct Out(Vec<Issue>);

impl Out {
    fn err(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.0.push(Issue {
            level: Level::Error,
            path: path.into(),
            message: message.into(),
        });
    }
    fn warn(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.0.push(Issue {
            level: Level::Warning,
            path: path.into(),
            message: message.into(),
        });
    }
}

pub fn device(d: &Device) -> Vec<Issue> {
    let mut o = Out(Vec::new());
    if d.format != crate::device::DEVICE_FORMAT {
        o.err(
            "format",
            format!("must be \"{}\"", crate::device::DEVICE_FORMAT),
        );
    }
    if d.version != 2 {
        o.err("version", "must be 2");
    }
    if d.name.trim().is_empty() {
        o.err("name", "is empty");
    }
    if let Some(c) = &d.category {
        if !CATEGORIES.contains(&c.as_str()) {
            o.err(
                "category",
                format!("{c:?} isn't one of {}", CATEGORIES.join(", ")),
            );
        }
    }
    if let Some(ch) = d.channel {
        if !(1..=16).contains(&ch) {
            o.err("channel", "must be 1 to 16");
        }
    }
    for u in &d.matches.usb {
        let ok = u.len() == 9
            && u.as_bytes()[4] == b':'
            && u.chars()
                .enumerate()
                .all(|(i, c)| i == 4 || c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
        if !ok {
            o.err(
                "match/usb",
                format!("{u:?} isn't vendor:product in lower-case hex"),
            );
        }
    }
    let mut seen = std::collections::HashMap::new();
    for (name, c) in &d.controls {
        let p = format!("controls/{name}");
        if !is_control_name(name) {
            o.err(&p, "isn't a control name (lower-case words joined by dots)");
        }
        if !CONTROL_KINDS.contains(&c.kind.as_str()) {
            o.err(
                &p,
                format!(
                    "kind {:?} isn't one of {}",
                    c.kind,
                    CONTROL_KINDS.join(", ")
                ),
            );
        }
        if let Some(of) = &c.of {
            if !d.controls.contains_key(of) {
                o.err(format!("{p}/of"), format!("no control {of:?} in this file"));
            }
        }
        let output_only = c.kind == "meter" || c.kind == "screen";
        if c.midi.is_none() && c.hid.is_none() && !output_only {
            o.err(&p, "has neither midi nor hid");
        }
        for (field, v) in [("midi", &c.midi), ("release", &c.release)] {
            if let Some(t) = v {
                match Midi::parse(t) {
                    Some(m) => {
                        if field == "midi" {
                            let key = (
                                m.status & 0xF0 | (m.status & 0x0F),
                                m.number,
                                m.status & 0xF0 == 0x80,
                            );
                            if let Some(other) = seen
                                .insert((key.0 | if key.2 { 0x10 } else { 0 }, key.1), name.clone())
                            {
                                o.warn(&p, format!("sends the same message as {other}"));
                            }
                        }
                    }
                    None => o.err(
                        format!("{p}/{field}"),
                        format!("{t:?} isn't a MIDI message"),
                    ),
                }
            }
        }
        if let Some(e) = &c.encoding {
            if !ENCODINGS.contains(&e.as_str()) {
                o.err(
                    format!("{p}/encoding"),
                    format!("{e:?} isn't one of {}", ENCODINGS.join(", ")),
                );
            }
        }
        if let Some(l) = &c.light {
            if let Some(t) = &l.midi {
                if Midi::parse(t).is_none() {
                    o.err(
                        format!("{p}/light/midi"),
                        format!("{t:?} isn't a MIDI message"),
                    );
                }
            }
            if let Some(k) = &l.kind {
                if !LIGHT_TYPES.contains(&k.as_str()) {
                    o.err(
                        format!("{p}/light/type"),
                        format!("{k:?} isn't one of {}", LIGHT_TYPES.join(", ")),
                    );
                }
                if k == "palette" && l.palette.is_none() {
                    o.err(format!("{p}/light"), "type palette needs a palette");
                }
            }
            if let Some(pal) = &l.palette {
                if !d.palettes.contains_key(pal) {
                    o.err(
                        format!("{p}/light/palette"),
                        format!("no palette {pal:?} in palettes"),
                    );
                }
            }
        }
    }
    if let Some(dr) = &d.drawing {
        if dr.width <= 0.0 || dr.height <= 0.0 {
            o.err("drawing", "width and height must be above 0");
        }
        for name in dr.parts.keys() {
            if !d.controls.contains_key(name) {
                o.err(
                    format!("drawing/parts/{name}"),
                    "isn't a control in this file",
                );
            }
        }
    }
    o.0
}

/// Checks a mapping, and with its device file, that every control it names
/// is there.
pub fn mapping(m: &Mapping, d: Option<&Device>) -> Vec<Issue> {
    let mut o = Out(Vec::new());
    if m.format != crate::mapping::MAPPING_FORMAT {
        o.err("format", "must be \"opendj-mapping\"");
    }
    if m.version != 2 {
        o.err("version", "must be 2");
    }
    if m.name.trim().is_empty() {
        o.err("name", "is empty");
    }
    if let Some(c) = &m.category {
        if !CATEGORIES.contains(&c.as_str()) {
            o.err(
                "category",
                format!("{c:?} isn't one of {}", CATEGORIES.join(", ")),
            );
        }
    }
    if let (Some(want), Some(d)) = (&m.device, d) {
        if want != &d.name && !want.ends_with(".opendj-device") {
            o.warn(
                "device",
                format!("names {want:?} but was checked against {:?}", d.name),
            );
        }
    }
    let check_control = |o: &mut Out, path: &str, c: &str| {
        if !is_control_name(c) {
            o.err(path, format!("{c:?} isn't a control name"));
        } else if let Some(d) = d {
            if !d.controls.contains_key(c) {
                o.err(path, format!("{c:?} isn't in device {:?}", d.name));
            }
        }
    };
    let check_midi = |o: &mut Out, path: &str, t: &str| {
        if Midi::parse(t).is_none() {
            o.err(path, format!("{t:?} isn't a MIDI message"));
        }
    };

    // Modifiers.
    let mut names: HashSet<String> = HashSet::new();
    for (name, md) in &m.modifiers {
        let p = format!("modifiers/{name}");
        names.insert(name.clone());
        if !valid_name(name) {
            o.err(&p, "names are lower-case letters, digits and _");
        }
        if !MODIFIER_TYPES.contains(&md.kind.as_str()) {
            o.err(
                &p,
                format!(
                    "type {:?} isn't one of {}",
                    md.kind,
                    MODIFIER_TYPES.join(", ")
                ),
            );
            continue;
        }
        let has_control = md.control.is_some() || md.midi.is_some();
        match md.kind.as_str() {
            "hold" | "toggle" | "latch" | "timed" if !has_control => o.err(
                &p,
                format!("a {} modifier needs control (or midi)", md.kind),
            ),
            "cycle" if md.states.len() < 2 => {
                o.err(&p, "a cycle modifier needs two or more states")
            }
            "cycle" if md.next.is_none() && md.prev.is_none() => {
                o.err(&p, "a cycle modifier needs next or prev")
            }
            "radio" if md.states.len() < 2 || md.controls.is_empty() => {
                o.err(&p, "a radio modifier needs states and controls")
            }
            "radio" if md.states.len() != md.controls.len() => {
                o.err(&p, "a radio modifier needs one control per state")
            }
            "chord" if md.controls.len() < 2 => {
                o.err(&p, "a chord modifier needs two or more controls")
            }
            _ => {}
        }
        if md.kind == "timed" {
            match &md.duration {
                None => o.err(&p, "a timed modifier needs for"),
                Some(f) if !valid_duration(f) => o.err(
                    format!("{p}/for"),
                    format!("{f:?} isn't like \"500 ms\" or \"2 bars\""),
                ),
                _ => {}
            }
        }
        for c in md
            .control
            .iter()
            .chain(&md.controls)
            .chain(&md.next)
            .chain(&md.prev)
        {
            check_control(&mut o, &p, c);
        }
        if let Some(t) = &md.midi {
            check_midi(&mut o, &format!("{p}/midi"), t);
        }
        if let Some(def) = &md.default {
            if !md.states.is_empty() && !md.states.contains(def) {
                o.warn(format!("{p}/default"), "isn't one of the states");
            }
        }
    }
    // Layers.
    for (name, text) in &m.layers {
        names.insert(name.clone());
        if let Err(e) = Condition::parse(text) {
            o.err(format!("layers/{name}"), e);
        }
    }
    let layers = m.parsed_layers();
    for name in layers.keys() {
        if reaches(name, name, &layers, 0) {
            o.err(format!("layers/{name}"), "refers to itself");
        }
    }
    let check_condition = |o: &mut Out, path: &str, text: &str| match Condition::parse(text) {
        Err(e) => o.err(path, e),
        Ok(c) => {
            for n in c.names() {
                if !names.contains(n) && !is_app_state_word(n) {
                    o.warn(
                        path,
                        format!("{n:?} isn't a modifier, layer or app-state word"),
                    );
                }
            }
        }
    };
    for (name, text) in &m.layers {
        if Condition::parse(text).is_ok() {
            check_condition(&mut o, &format!("layers/{name}"), text);
        }
    }

    // Rows.
    for (i, r) in m.rows.iter().enumerate() {
        let p = format!("rows/{i}");
        match (&r.control, &r.midi) {
            (None, None) => o.err(&p, "needs control or midi"),
            (Some(c), _) => check_control(&mut o, &p, c),
            (None, Some(t)) => check_midi(&mut o, &format!("{p}/midi"), t),
        }
        if !r.off && !r.remove && !r.has_action() {
            o.err(&p, "needs bind, js or script (or off or remove)");
        }
        if [r.bind.is_some(), r.js.is_some(), r.script.is_some()]
            .iter()
            .filter(|b| **b)
            .count()
            > 1
        {
            o.err(&p, "has more than one of bind, js and script");
        }
        if let Some(b) = &r.bind {
            if !valid_bind(b) {
                o.err(format!("{p}/bind"), format!("{b:?} isn't [Group],key"));
            }
        }
        if let Some(w) = &r.when {
            if !WHENS.contains(&w.as_str()) {
                o.err(
                    format!("{p}/when"),
                    format!("{w:?} isn't one of {}", WHENS.join(", ")),
                );
            }
        }
        if let Some(t) = &r.takeover {
            if !TAKEOVERS.contains(&t.as_str()) {
                o.err(
                    format!("{p}/takeover"),
                    format!("{t:?} isn't one of {}", TAKEOVERS.join(", ")),
                );
            }
        }
        if let Some([a, b]) = r.range {
            if !(0.0..=1.0).contains(&a) || !(0.0..=1.0).contains(&b) {
                o.err(format!("{p}/range"), "must be within 0 to 1");
            }
        }
        if let Some(c) = &r.condition {
            check_condition(&mut o, &format!("{p}/if"), c);
        }
        if r.remove && m.based_on.is_none() {
            o.warn(&p, "remove does nothing without based_on");
        }
    }
    // Lights.
    for (i, l) in m.lights.iter().enumerate() {
        let p = format!("lights/{i}");
        match (&l.control, &l.midi) {
            (None, None) => o.err(&p, "needs control or midi"),
            (Some(c), _) => {
                check_control(&mut o, &p, c);
                if let Some(ctl) = d.and_then(|d| d.controls.get(c)) {
                    if ctl.light.is_none() {
                        o.warn(&p, format!("{c:?} has no light in the device file"));
                    }
                }
            }
            (None, Some(t)) => check_midi(&mut o, &format!("{p}/midi"), t),
        }
        if !l.off && !l.remove && !l.has_source() {
            o.err(&p, "needs bind, js or script (or off or remove)");
        }
        if let Some(b) = &l.bind {
            if !valid_bind(b) {
                o.err(format!("{p}/bind"), format!("{b:?} isn't [Group],key"));
            }
        }
        if let Some(c) = &l.condition {
            check_condition(&mut o, &format!("{p}/if"), c);
        }
    }
    // Two rows that can never both act.
    let mut keys = HashSet::new();
    for (i, r) in m.rows.iter().enumerate() {
        if r.off || r.remove {
            continue;
        }
        if !keys.insert(r.key()) {
            o.warn(
                format!("rows/{i}"),
                "another row has the same control, if and when; the last one listed acts",
            );
        }
    }
    o.0
}

fn reaches(
    start: &str,
    at: &str,
    layers: &std::collections::BTreeMap<String, Condition>,
    depth: usize,
) -> bool {
    if depth > 16 {
        return true;
    }
    let Some(c) = layers.get(at) else {
        return false;
    };
    c.names()
        .into_iter()
        .any(|n| n == start || (layers.contains_key(n) && reaches(start, n, layers, depth + 1)))
}

fn valid_name(n: &str) -> bool {
    n.starts_with(|c: char| c.is_ascii_lowercase())
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn valid_bind(b: &str) -> bool {
    // [Group],key where the group's brackets balance and may nest
    // ([EqualizerRack1_[Channel1]_Effect1]) and the key may hold brackets too
    // (group_[Channel1]_enable).
    if !b.starts_with('[') {
        return false;
    }
    let mut depth = 0;
    for (i, c) in b.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    let group = &b[1..i];
                    let Some(key) = b[i + 1..].strip_prefix(',') else {
                        return false;
                    };
                    return !group.is_empty()
                        && !key.is_empty()
                        && !b.contains(char::is_whitespace)
                        && !key.contains(',');
                }
            }
            _ => {}
        }
    }
    false
}

fn valid_duration(f: &str) -> bool {
    let f = f.trim();
    let split = f
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(f.len());
    let (n, unit) = f.split_at(split);
    n.parse::<f64>().is_ok() && ["ms", "s", "beat", "beats", "bar", "bars"].contains(&unit.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{Modifier, Row};

    #[test]
    fn catches_common_mistakes() {
        let mut m = Mapping::new("x");
        m.modifiers.insert(
            "padmode".into(),
            Modifier {
                kind: "cycle".into(),
                states: vec!["a".into(), "b".into()],
                ..Default::default()
            },
        );
        m.modifiers.insert(
            "throw".into(),
            Modifier {
                kind: "timed".into(),
                control: Some("fx.on".into()),
                duration: Some("2 parsecs".into()),
                ..Default::default()
            },
        );
        m.layers.insert("me".into(), "me & shift".into());
        m.rows.push(Row {
            midi: Some("90 0B".into()),
            ..Default::default()
        });
        m.rows.push(Row {
            midi: Some("90 0B".into()),
            bind: Some("Channel1.play".into()),
            when: Some("hold".into()),
            ..Default::default()
        });
        m.rows.push(Row {
            midi: Some("90 0C".into()),
            script: Some("x".into()),
            condition: Some("padmode == a & typo".into()),
            ..Default::default()
        });
        let issues = mapping(&m, None);
        let text: Vec<String> = issues.iter().map(|i| i.to_string()).collect();
        let has = |s: &str| text.iter().any(|t| t.contains(s));
        assert!(
            has("modifiers/padmode: a cycle modifier needs next or prev"),
            "{text:#?}"
        );
        assert!(has("modifiers/throw/for"));
        assert!(has("layers/me: refers to itself"));
        assert!(has("rows/0: needs bind, js or script"));
        assert!(has("rows/1/bind"));
        assert!(has("rows/1/when"));
        assert!(has("warning: rows/2/if: \"typo\""));
        assert!(!has("\"padmode\" isn't"));
    }

    #[test]
    fn app_state_words() {
        assert!(is_app_state_word("deck1.playing"));
        assert!(is_app_state_word("deck4.loop"));
        assert!(is_app_state_word("layout"));
        assert!(is_app_state_word("[Channel1],play"));
        assert!(valid_bind("[EqualizerRack1_[Channel1]_Effect1],parameter3"));
        assert!(valid_bind("[Channel1],play"));
        assert!(valid_bind(
            "[EffectRack1_EffectUnit1],group_[Channel1]_enable"
        ));
        assert!(!valid_bind("Channel1,play"));
        assert!(!valid_bind("[Channel1]play"));
        assert!(!is_app_state_word("deck9.playing"));
        assert!(!is_app_state_word("deck1.dancing"));
    }

    #[test]
    fn durations() {
        for ok in ["500 ms", "2 bars", "1 bar", "0.5 s", "4beats"] {
            assert!(valid_duration(ok), "{ok}");
        }
        for bad in ["soon", "2 parsecs", "ms"] {
            assert!(!valid_duration(bad), "{bad}");
        }
    }
}
