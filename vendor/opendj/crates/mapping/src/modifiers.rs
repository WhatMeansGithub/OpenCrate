//! Typed modifiers as a runtime runs them: SHIFT held, a pad mode cycled,
//! an FX unit picked, a two-bar throw, SHIFT + SYNC held together. Values
//! sit in a map of numbers by name (a cycle's or radio's state as its index
//! in `states`), which conditions read through [`Def::shown`].
//!
//! ```
//! use std::collections::HashMap;
//! use std::time::Instant;
//! use opendj_mapping::modifiers::{Def, Modifiers};
//!
//! let shift = Def::from_json("shift", &serde_json::json!({ "type": "hold", "midi": "90 3F" })).unwrap();
//! let mut mods = Modifiers::new(vec![shift]);
//! let mut vars = HashMap::new();
//! assert!(mods.message(&mut vars, 0x90, 0x3F, 127, Instant::now(), 120.0));
//! assert_eq!(vars["shift"], 1.0);
//! ```

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use crate::condition::Value;
use crate::midi::Midi;

/// Two presses within this make a double press (`latch`, `when: double`).
pub const DOUBLE_PRESS: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hold,
    Toggle,
    Latch,
    Cycle,
    Radio,
    Timed,
    Chord,
    Value,
}

/// How long a `timed` modifier stays on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Span {
    Time(Duration),
    /// Beats of the leading deck's tempo (a bar is four).
    Beats(f64),
}

impl Span {
    /// `"500 ms"`, `"2 s"`, `"4 beats"`, `"2 bars"`.
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim();
        let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
        let n: f64 = t[..split].trim().parse().ok()?;
        match t[split..].trim() {
            "ms" => Some(Span::Time(Duration::from_secs_f64(n / 1000.0))),
            "s" => Some(Span::Time(Duration::from_secs_f64(n))),
            "beat" | "beats" => Some(Span::Beats(n)),
            "bar" | "bars" => Some(Span::Beats(n * 4.0)),
            _ => None,
        }
    }

    /// How long, at `bpm` (120 when it's not a tempo).
    pub fn duration(self, bpm: f64) -> Duration {
        match self {
            Span::Time(d) => d,
            Span::Beats(b) => {
                let bpm = if bpm > 20.0 { bpm } else { 120.0 };
                Duration::from_secs_f64(b * 60.0 / bpm)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Def {
    pub name: String,
    pub kind: Kind,
    /// `hold`, `toggle`, `latch`, `timed`: its control; `radio`, `chord`:
    /// each of its controls in order.
    pub keys: Vec<(u8, u8)>,
    pub next: Option<(u8, u8)>,
    pub prev: Option<(u8, u8)>,
    pub states: Vec<Value>,
    pub wrap: bool,
    pub span: Option<Span>,
    /// Its controls do nothing else.
    pub consumes: bool,
    /// The starting value: an index into `states` for `cycle` and `radio`.
    pub default: f64,
}

/// The key script rows use for a message: its channel with a note-on
/// status, so a Note On and its Note Off (and a CC button's press and let
/// go) meet.
pub fn key(status: u8, number: u8) -> (u8, u8) {
    (status & 0x0F | 0x90, number)
}

fn midi_key(text: &str) -> Option<(u8, u8)> {
    let m = Midi::parse(text)?;
    Some(key(m.status, m.number))
}

fn value_of(v: &Json) -> Option<Value> {
    match v {
        Json::Number(n) => n.as_f64().map(Value::Number),
        Json::String(s) => Some(Value::Text(s.clone())),
        Json::Bool(b) => Some(Value::Number(f64::from(u8::from(*b)))),
        _ => None,
    }
}

impl Def {
    /// Reads one entry of a mapping's `modifiers` as a runtime gets them
    /// (MIDI given in `midi`, `midis`, `next_midi`, `prev_midi`).
    pub fn from_json(name: &str, v: &Json) -> Option<Self> {
        let kind = match v["type"].as_str()? {
            "hold" => Kind::Hold,
            "toggle" => Kind::Toggle,
            "latch" => Kind::Latch,
            "cycle" => Kind::Cycle,
            "radio" => Kind::Radio,
            "timed" => Kind::Timed,
            "chord" => Kind::Chord,
            "value" => Kind::Value,
            _ => return None,
        };
        let mut keys: Vec<(u8, u8)> = v["midi"].as_str().and_then(midi_key).into_iter().collect();
        if let Some(a) = v["midis"].as_array() {
            keys.extend(a.iter().filter_map(|m| m.as_str().and_then(midi_key)));
        }
        let states: Vec<Value> = v["states"]
            .as_array()
            .map(|a| a.iter().filter_map(value_of).collect())
            .unwrap_or_default();
        let default = match v.get("default").and_then(value_of) {
            Some(Value::Number(n)) if matches!(kind, Kind::Cycle | Kind::Radio) => states
                .iter()
                .position(|s| *s == Value::Number(n))
                .map(|i| i as f64)
                .unwrap_or(0.0),
            Some(Value::Number(n)) => n,
            Some(t @ Value::Text(_)) => states.iter().position(|s| *s == t).unwrap_or(0) as f64,
            None => 0.0,
        };
        Some(Self {
            name: name.to_string(),
            kind,
            keys,
            next: v["next_midi"].as_str().and_then(midi_key),
            prev: v["prev_midi"].as_str().and_then(midi_key),
            states,
            wrap: v["wrap"].as_bool().unwrap_or(true),
            span: v["for"]
                .as_str()
                .or(v["duration"].as_str())
                .and_then(Span::parse),
            // A chord's buttons keep their own actions unless it says so.
            consumes: v["consumes"].as_bool().unwrap_or(kind != Kind::Chord),
            default,
        })
    }

    pub fn listens_to(&self, k: (u8, u8)) -> bool {
        self.keys.contains(&k) || self.next == Some(k) || self.prev == Some(k)
    }

    /// The value as conditions see it: a cycle's or radio's state.
    pub fn shown(&self, v: f64) -> Value {
        match self.states.get(v.max(0.0) as usize) {
            Some(s) if matches!(self.kind, Kind::Cycle | Kind::Radio) => s.clone(),
            _ => Value::Number(v),
        }
    }
}

/// What the modifiers need between messages.
#[derive(Default)]
pub struct Modifiers {
    pub defs: Vec<Def>,
    held: HashSet<(u8, u8)>,
    latched: HashSet<String>,
    last_press: HashMap<String, Instant>,
    /// `timed` modifiers going back to 0: when, which.
    timers: Vec<(Instant, String)>,
}

impl Modifiers {
    pub fn new(defs: Vec<Def>) -> Self {
        Self {
            defs,
            ..Default::default()
        }
    }

    /// One message: sets the modifiers it drives in `vars`. True when a
    /// modifier takes it, so the message's rows don't act.
    /// `bpm` times spans given in beats or bars.
    pub fn message(
        &mut self,
        vars: &mut HashMap<String, f64>,
        status: u8,
        number: u8,
        value: u8,
        now: Instant,
        bpm: f64,
    ) -> bool {
        if self.defs.is_empty() {
            return false;
        }
        let k = key(status, number);
        let pressed = status & 0xF0 != 0x80 && value > 0;
        if pressed {
            self.held.insert(k);
        } else {
            self.held.remove(&k);
        }
        let mut consumed = false;
        for d in &self.defs {
            if !d.listens_to(k) {
                continue;
            }
            consumed |= d.consumes;
            let var = vars.entry(d.name.clone()).or_insert(d.default);
            match d.kind {
                Kind::Hold => *var = f64::from(u8::from(pressed)),
                Kind::Toggle if pressed => *var = if *var > 0.0 { 0.0 } else { 1.0 },
                Kind::Latch if pressed => {
                    let quick = self
                        .last_press
                        .get(&d.name)
                        .is_some_and(|t| now.duration_since(*t) <= DOUBLE_PRESS);
                    if self.latched.remove(&d.name) {
                        // The press after a latch lets it go on release.
                    } else if quick {
                        self.latched.insert(d.name.clone());
                    }
                    self.last_press.insert(d.name.clone(), now);
                    *var = 1.0;
                }
                Kind::Latch if !self.latched.contains(&d.name) => *var = 0.0,
                Kind::Cycle if pressed => {
                    let n = d.states.len().max(1) as f64;
                    let step = if d.next == Some(k) { 1.0 } else { -1.0 };
                    let mut v = *var + step;
                    if d.wrap {
                        v = v.rem_euclid(n);
                    } else {
                        v = v.clamp(0.0, n - 1.0);
                    }
                    *var = v;
                }
                Kind::Radio if pressed => {
                    if let Some(i) = d.keys.iter().position(|x| *x == k) {
                        *var = i as f64;
                    }
                }
                Kind::Timed if pressed => {
                    *var = 1.0;
                    let span = d.span.unwrap_or(Span::Time(Duration::from_millis(500)));
                    self.timers.retain(|(_, n)| n != &d.name);
                    self.timers.push((now + span.duration(bpm), d.name.clone()));
                }
                Kind::Chord => {
                    let all = !d.keys.is_empty() && d.keys.iter().all(|x| self.held.contains(x));
                    *var = f64::from(u8::from(all));
                }
                _ => {}
            }
        }
        consumed
    }

    /// Lets `timed` modifiers that ran out go back to 0.
    pub fn poll(&mut self, vars: &mut HashMap<String, f64>, now: Instant) {
        let (due, wait): (Vec<_>, Vec<_>) = self.timers.drain(..).partition(|(t, _)| *t <= now);
        self.timers = wait;
        for (_, name) in due {
            vars.insert(name, 0.0);
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.timers.iter().map(|(t, _)| *t).min()
    }

    /// `{name}` in a line replaced by the modifier's value.
    pub fn substitute(&self, line: &str, vars: &HashMap<String, f64>) -> String {
        if !line.contains('{') {
            return line.to_string();
        }
        let mut out = line.to_string();
        for d in &self.defs {
            let pat = format!("{{{}}}", d.name);
            if out.contains(&pat) {
                let v = vars.get(&d.name).copied().unwrap_or(d.default);
                out = out.replace(&pat, &d.shown(v).to_string());
            }
        }
        out
    }
}

/// What conditions read: modifiers and variables, app controls written
/// `[Group],key`, and the spec's app-state words.
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn defs() -> Vec<Def> {
        let all = json!({
            "shift": { "type": "hold", "midi": "90 3F" },
            "lock": { "type": "toggle", "midi": "90 40" },
            "latch": { "type": "latch", "midi": "90 41" },
            "mode": { "type": "cycle", "states": ["hotcues", "loops", "rolls"],
                      "next_midi": "90 42", "prev_midi": "90 43" },
            "unit": { "type": "radio", "states": [1, 2], "midis": ["90 44", "90 45"] },
            "throw": { "type": "timed", "for": "200 ms", "midi": "90 46" },
            "both": { "type": "chord", "midis": ["90 3F", "90 47"] }
        });
        all.as_object()
            .unwrap()
            .iter()
            .map(|(n, v)| Def::from_json(n, v).unwrap())
            .collect()
    }

    #[test]
    fn each_type_sets_its_value() {
        let mut m = Modifiers::new(defs());
        let mut vars = HashMap::new();
        let t = Instant::now();
        let send = |m: &mut Modifiers, vars: &mut HashMap<String, f64>, n: u8, v: u8, t| {
            m.message(vars, 0x90, n, v, t, 120.0)
        };
        // Hold.
        assert!(send(&mut m, &mut vars, 0x3F, 127, t));
        assert_eq!(vars["shift"], 1.0);
        // Chord: SHIFT and 47 together; the chord's own button still acts.
        assert!(!send(&mut m, &mut vars, 0x47, 127, t));
        assert_eq!(vars["both"], 1.0);
        send(&mut m, &mut vars, 0x3F, 0, t);
        assert_eq!((vars["shift"], vars["both"]), (0.0, 0.0));
        // Toggle.
        send(&mut m, &mut vars, 0x40, 127, t);
        send(&mut m, &mut vars, 0x40, 0, t);
        assert_eq!(vars["lock"], 1.0);
        // Latch: a double press keeps it on after release, the next press ends it.
        send(&mut m, &mut vars, 0x41, 127, t);
        send(&mut m, &mut vars, 0x41, 0, t);
        assert_eq!(vars["latch"], 0.0);
        let t2 = t + Duration::from_millis(100);
        send(&mut m, &mut vars, 0x41, 127, t2);
        send(&mut m, &mut vars, 0x41, 0, t2);
        assert_eq!(vars["latch"], 1.0);
        let t3 = t + Duration::from_secs(2);
        send(&mut m, &mut vars, 0x41, 127, t3);
        send(&mut m, &mut vars, 0x41, 0, t3);
        assert_eq!(vars["latch"], 0.0);
        // Cycle, wrapping both ways.
        send(&mut m, &mut vars, 0x43, 127, t);
        let def = |m: &Modifiers, n: &str| m.defs.iter().find(|d| d.name == n).unwrap().clone();
        assert_eq!(
            def(&m, "mode").shown(vars["mode"]),
            Value::Text("rolls".into())
        );
        send(&mut m, &mut vars, 0x42, 127, t);
        assert_eq!(vars["mode"], 0.0);
        // Radio.
        send(&mut m, &mut vars, 0x45, 127, t);
        assert_eq!(def(&m, "unit").shown(vars["unit"]), Value::Number(2.0));
        // Timed.
        send(&mut m, &mut vars, 0x46, 127, t);
        assert_eq!(vars["throw"], 1.0);
        m.poll(&mut vars, t + Duration::from_millis(100));
        assert_eq!(vars["throw"], 1.0);
        m.poll(&mut vars, t + Duration::from_millis(250));
        assert_eq!(vars["throw"], 0.0);
        // Substitution.
        assert_eq!(m.substitute("fx {unit} on", &vars), "fx 2 on");
    }

    #[test]
    fn spans_read() {
        assert_eq!(
            Span::parse("500 ms"),
            Some(Span::Time(Duration::from_millis(500)))
        );
        assert_eq!(Span::parse("2 bars"), Some(Span::Beats(8.0)));
        assert_eq!(
            Span::parse("1.5 s"),
            Some(Span::Time(Duration::from_millis(1500)))
        );
        assert_eq!(Span::parse("soon"), None);
    }
}
