//! What a hardware surface (a MIDI controller) shows: the decks' state
//! without the track data and waveforms of a [`super::DeckSnapshot`], cheap
//! enough to read every few milliseconds.

use std::time::Instant;

use super::{DeckController, Level};
use crate::audio::engine::DECKS;
use crate::model::Cue;

/// Hot cue pads per deck (A-H).
pub const HOT_CUES: usize = 8;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeckSurface {
    /// A track is on the deck and no other one is being loaded.
    pub loaded: bool,
    pub loading: bool,
    pub playing: bool,
    /// CUE held at the cue point.
    pub previewing: bool,
    pub scratching: bool,
    /// Rises on every load.
    pub version: u64,
    pub position_ms: f64,
    pub duration_ms: f64,
    pub cue_ms: f64,
    pub tempo: f64,
    /// ± range of the tempo fader in percent.
    pub tempo_range: u32,
    /// The track's BPM (before the tempo fader).
    pub bpm: Option<f64>,
    pub volume: f32,
    /// Gain knob, -1..1.
    pub gain: f64,
    /// EQ knobs from the top band, -1..1.
    pub eq: [f64; 4],
    pub pfl: bool,
    pub keylock: bool,
    pub key_sync: bool,
    pub key_shift: f64,
    pub sync: bool,
    pub looping: bool,
    /// The auto loop size.
    pub loop_beats: f64,
    /// The cue on each hot cue pad.
    pub hot_cues: [Option<Cue>; HOT_CUES],
    /// The channel meter.
    pub level: Level,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Surface {
    pub master: Option<usize>,
    pub quantize: bool,
    pub crossfader: f32,
    pub cue_mix: f32,
    pub headphone_volume: f32,
    pub decks: [DeckSurface; DECKS],
}

impl DeckController {
    pub fn surface(&mut self, now: Instant) -> Surface {
        self.now = now;
        let decks = std::array::from_fn(|i| {
            let d = &self.decks[i];
            let mut hot_cues: [Option<Cue>; HOT_CUES] = Default::default();
            if let Some(loaded) = &d.loaded {
                for cue in &loaded.track.cues {
                    if let Some(pad) = cue.slot.and_then(|s| hot_cues.get_mut(usize::from(s))) {
                        *pad = Some(cue.clone());
                    }
                }
            }
            DeckSurface {
                loaded: d.loaded.is_some() && !d.loading,
                loading: d.loading,
                playing: d.playing,
                previewing: d.previewing,
                scratching: d.scratching,
                version: d.version,
                position_ms: self.position(i),
                duration_ms: d.loaded.as_ref().map_or(0.0, |l| l.duration_ms),
                cue_ms: d.cue_ms,
                tempo: d.tempo,
                tempo_range: d.tempo_range,
                bpm: d.loaded.as_ref().and_then(|l| l.track.bpm),
                volume: d.volume,
                gain: d.gain,
                eq: d.eq,
                pfl: d.pfl,
                keylock: d.keylock,
                key_sync: d.key_sync,
                key_shift: d.key_shift,
                sync: d.sync,
                looping: d.looping,
                loop_beats: d.loop_beats,
                hot_cues,
                // A stopped deck's last reading would stay lit.
                level: if d.playing || d.scratching {
                    d.meter
                } else {
                    Level::default()
                },
            }
        });
        Surface {
            master: self.master,
            quantize: self.quantize,
            crossfader: self.crossfader,
            cue_mix: self.cue_mix,
            headphone_volume: self.headphone_volume,
            decks,
        }
    }
}
