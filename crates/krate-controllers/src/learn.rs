//! MIDI learn: move a control on the hardware, then it does the chosen
//! thing. The result is one of OpenCrate's own mapping files (JSON), laid
//! over the bundled mapping the device uses, which is never changed.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use opendj_controllers::learn::{Heard, enough, hear_for, learn, starts};
use opendj_controllers::{Mapping, MappingChoice, device_key, match_mapping, own};
use serde::Serialize;

/// A knob that sends fewer messages than the learner likes is taken as it is
/// after this long.
const SETTLE: Duration = Duration::from_millis(1200);

/// Something a hardware control can be given to do.
#[derive(Debug, Clone, Serialize)]
pub struct Function {
    /// The control, e.g. "[Channel1],play".
    pub control: String,
    /// "Deck A", "Mixer", "Library".
    pub group: String,
    pub label: String,
}

/// Everything that can be learned.
pub fn functions() -> Vec<Function> {
    let mut out = Vec::new();
    let mut add = |group: &str, control_group: &str, key: &str, label: &str| {
        out.push(Function {
            control: format!("{control_group},{key}"),
            group: group.into(),
            label: label.into(),
        });
    };
    for (deck, name) in [(1, "Deck A"), (2, "Deck B"), (3, "Deck C"), (4, "Deck D")] {
        let g = &format!("[Channel{deck}]");
        let eq = &format!("[EqualizerRack1_{g}_Effect1]");
        for (key, label) in [
            ("play", "Play / pause"),
            ("cue_default", "Cue"),
            ("beatsync", "Sync"),
            ("sync_leader", "Master"),
            ("keylock", "Keylock"),
            ("sync_key", "Key sync"),
            ("quantize", "Quantize"),
        ] {
            add(name, g, key, label);
        }
        for n in 1..=8 {
            add(
                name,
                g,
                &format!("hotcue_{n}_activate"),
                &format!("Hot cue {n}"),
            );
        }
        for n in 1..=8 {
            add(
                name,
                g,
                &format!("hotcue_{n}_clear"),
                &format!("Delete hot cue {n}"),
            );
        }
        for (key, label) in [
            ("loop_in", "Loop in"),
            ("loop_out", "Loop out"),
            ("reloop_toggle", "Reloop / exit"),
            ("loop_halve", "Halve loop"),
            ("loop_double", "Double loop"),
            ("beatloop_1_toggle", "Auto loop 1 beat"),
            ("beatloop_2_toggle", "Auto loop 2 beats"),
            ("beatloop_4_toggle", "Auto loop 4 beats"),
            ("beatloop_8_toggle", "Auto loop 8 beats"),
            ("beatloop_16_toggle", "Auto loop 16 beats"),
            ("beatjump_backward", "Beat jump back"),
            ("beatjump_forward", "Beat jump forward"),
            ("pfl", "Headphone cue"),
            ("volume", "Channel fader"),
            ("pregain", "Gain knob"),
        ] {
            add(name, g, key, label);
        }
        for (n, band) in [(3, "high"), (2, "mid"), (1, "low")] {
            add(name, eq, &format!("parameter{n}"), &format!("EQ {band}"));
        }
        for (n, band) in [(3, "high"), (2, "mid"), (1, "low")] {
            add(
                name,
                eq,
                &format!("button_parameter{n}"),
                &format!("Kill {band}"),
            );
        }
        for (key, label) in [
            ("rate", "Tempo fader"),
            ("rate_temp_down", "Nudge slower"),
            ("rate_temp_up", "Nudge faster"),
            ("jog", "Jog wheel (pitch bend)"),
            ("LoadSelectedTrack", "Load the selected track"),
        ] {
            add(name, g, key, label);
        }
    }
    for (key, label) in [
        ("crossfader", "Crossfader"),
        ("headMix", "Headphone cue / mix"),
        ("headGain", "Headphone volume"),
    ] {
        add("Mixer", "[Master]", key, label);
    }
    for (key, label) in [
        ("SelectTrackKnob", "Browse knob"),
        ("SelectPrevTrack", "Previous track"),
        ("SelectNextTrack", "Next track"),
        ("SelectPrevPlaylist", "Previous playlist"),
        ("SelectNextPlaylist", "Next playlist"),
        ("MoveFocusForward", "Switch between playlists and tracks"),
        ("GoToItem", "Open playlist / load track"),
    ] {
        add("Library", "[Playlist]", key, label);
    }
    out
}

/// Waiting for the hardware.
pub struct Session {
    pub port: String,
    pub control: String,
    pub label: String,
    messages: Vec<Vec<u8>>,
    first: Option<Instant>,
}

impl Session {
    /// None if `control` isn't one of [`functions`].
    pub fn new(port: &str, control: &str) -> Option<Session> {
        let f = functions().into_iter().find(|f| f.control == control)?;
        Some(Session {
            port: port.into(),
            control: f.control,
            label: format!("{} · {}", f.group, f.label),
            messages: Vec::new(),
            first: None,
        })
    }

    /// Take the messages watched since the last call (`(port, bytes)`).
    /// Returns what was heard once it says enough.
    pub fn hear(&mut self, monitored: Vec<(String, Vec<u8>)>, now: Instant) -> Option<Heard> {
        // Either port of a two-port device counts.
        let device = device_key(&self.port);
        for (port, msg) in monitored {
            if device_key(&port) != device || (self.messages.is_empty() && !starts(&msg)) {
                continue;
            }
            self.first.get_or_insert(now);
            self.messages.push(msg);
        }
        let waited = self
            .first
            .is_some_and(|at| now.saturating_duration_since(at) >= SETTLE);
        if enough(&self.messages) || waited {
            hear_for(&self.messages, &self.control)
        } else {
            None
        }
    }
}

/// What [`save`] did.
#[derive(Debug)]
pub struct Saved {
    /// The own mapping the device should use now.
    pub path: PathBuf,
    /// What the control did before ("Cue · Deck 1").
    pub before: Vec<String>,
}

/// Bind what was heard in an own mapping for this device: the one it uses
/// already, else a new one over its bundled mapping (or over nothing).
pub fn save(
    own_dir: &Path,
    mappings: &[(String, PathBuf)],
    choice: &MappingChoice,
    session: &Session,
    heard: &Heard,
) -> Result<Saved, String> {
    let current = match choice {
        MappingChoice::Own(path) => own::OwnMapping::read(path),
        _ => None,
    };
    let mut mine = match current {
        Some(mine) => mine,
        None => {
            // The bundled mapping underneath, if any, by file name.
            let based_on = match choice {
                MappingChoice::File(name) => Some(name.clone()),
                MappingChoice::Auto | MappingChoice::Own(_) => {
                    match_mapping(&session.port, mappings)
                        .and_then(|p| p.file_name())
                        .map(|f| f.to_string_lossy().into_owned())
                }
                MappingChoice::Off | MappingChoice::Instrument => None,
            }
            .unwrap_or_default();
            let name = format!("{} (own)", own_name(&session.port));
            match own::all(own_dir)
                .into_iter()
                .find(|m| m.name == name && m.based_on == based_on)
            {
                Some(mine) => mine,
                None => own::create(own_dir, &name, &based_on, None).map_err(|e| e.to_string())?,
            }
        }
    };
    let base = match mine.based_on.as_str() {
        "" => None,
        file => {
            let path = mappings
                .iter()
                .map(|(_, p)| p)
                .find(|p| p.file_name().is_some_and(|f| f == file))
                .ok_or_else(|| format!("the mapping {file} wasn't found"))?;
            Some(Mapping::load(path)?)
        }
    };
    let before = learn(
        &mut mine.mapping,
        base.as_ref(),
        heard,
        &session.control,
        &session.label,
        false,
    );
    own::save(own_dir, &mine).map_err(|e| e.to_string())?;
    Ok(Saved {
        path: own::path(own_dir, &mine.id),
        before,
    })
}

/// A port's name without the numbers that tell two ports of a device apart.
fn own_name(port: &str) -> &str {
    port.split(" Port ").next().unwrap_or(port)
}
