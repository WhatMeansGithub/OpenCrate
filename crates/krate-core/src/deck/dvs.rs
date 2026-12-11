//! DVS on the decks: input frames in, deck movements out.
//!
//! A [`DvsChannel`] belongs to one deck. It decodes the deck's timecode
//! input (`audio::dvs`), asks the controller how the deck stands, and drives
//! it. Where the frames come from is the caller's business (`audio::dvs_input`
//! live, a generator in the tests). The user's choices are [`DvsConfig`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{DeckController, DeckEngine};
use crate::Result;
use crate::audio::dvs::{
    DeckInput, DvsDeck, Format, Lookup, Mode, Reading, SignalSettings, Status, Timecode,
};
use crate::audio::engine::DECKS;

/// Points kept for the signal scope.
const SCOPE_POINTS: usize = 192;
/// Every how many frames one goes to the scope.
const SCOPE_STEP: usize = 7;
/// After a needle jump, how long the engine may take to report it.
const JUMP_SETTLE: Duration = Duration::from_millis(100);
/// How quickly the signal quality figure follows.
const QUALITY_SECONDS: f64 = 1.0;
/// Input at exactly zero for this long isn't a quiet signal but none at all
/// (macOS hands out zeros when it refuses microphone access).
const ZERO_SECONDS: f64 = 2.0;

/// One deck's DVS settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DvsDeckConfig {
    pub enabled: bool,
    /// Input channel pair: 0 = 1/2, 1 = 3/4, ...
    pub pair: u32,
    /// A [`Format`] name.
    pub format: String,
    pub rpm45: bool,
    pub phono: bool,
    pub gain: f32,
    pub swap: bool,
    /// "absolute", "relative" or "internal".
    pub mode: String,
    /// Record before the track starts, in seconds.
    pub lead_in_s: f64,
}

impl Default for DvsDeckConfig {
    fn default() -> Self {
        DvsDeckConfig {
            enabled: true,
            pair: 0,
            format: Format::SeratoA.name().to_string(),
            rpm45: false,
            phono: false,
            gain: 1.0,
            swap: false,
            mode: Mode::Absolute.as_setting().to_string(),
            lead_in_s: 0.0,
        }
    }
}

impl DvsDeckConfig {
    pub fn format(&self) -> Format {
        Format::from_name(&self.format).unwrap_or(Format::SeratoA)
    }

    fn signal(&self) -> SignalSettings {
        SignalSettings {
            rpm45: self.rpm45,
            phono: self.phono,
            gain: self.gain,
            swap: self.swap,
        }
    }

    fn lead_in_ms(&self) -> f64 {
        self.lead_in_s * 1000.0
    }
}

/// All of DVS's settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DvsConfig {
    /// Off by default: no input is opened unless this is on.
    pub enabled: bool,
    /// Input device id ("" = none chosen).
    pub device: String,
    /// Input buffer in frames (0 = the device's own).
    pub buffer: u32,
    /// Where a needle drop takes a deck in relative mode: "none", "cue" or
    /// "hot".
    pub needle_drop: String,
    #[serde(deserialize_with = "stored_decks")]
    pub decks: [DvsDeckConfig; DECKS],
}

impl Default for DvsConfig {
    fn default() -> Self {
        DvsConfig {
            enabled: false,
            device: String::new(),
            buffer: 256,
            needle_drop: "none".to_string(),
            decks: default_decks(),
        }
    }
}

/// A and B on input pairs 1/2 and 3/4; C and D on the next two, off.
fn default_decks() -> [DvsDeckConfig; DECKS] {
    std::array::from_fn(|i| DvsDeckConfig {
        enabled: i < 2,
        pair: i as u32,
        ..Default::default()
    })
}

/// Settings saved with fewer decks (two, before) keep those, and get the
/// defaults for the rest.
fn stored_decks<'de, D>(from: D) -> std::result::Result<[DvsDeckConfig; DECKS], D::Error>
where
    D: serde::Deserializer<'de>,
{
    let stored = Vec::<DvsDeckConfig>::deserialize(from)?;
    let mut decks = default_decks();
    for (deck, stored) in decks.iter_mut().zip(stored) {
        *deck = stored;
    }
    Ok(decks)
}

impl DvsConfig {
    /// Keep every value in range (the settings come from the window or the
    /// database).
    pub fn sanitised(mut self) -> DvsConfig {
        if ![0, 64, 128, 256, 512, 1024].contains(&self.buffer) {
            self.buffer = 256;
        }
        if !["none", "cue", "hot"].contains(&self.needle_drop.as_str()) {
            self.needle_drop = "none".to_string();
        }
        for d in &mut self.decks {
            d.pair = d.pair.min(31);
            d.gain = if d.gain.is_finite() {
                d.gain.clamp(1.0, 32.0)
            } else {
                1.0
            };
            d.lead_in_s = if d.lead_in_s.is_finite() {
                d.lead_in_s.clamp(0.0, 60.0)
            } else {
                0.0
            };
            d.format = d.format().name().to_string();
            d.mode = Mode::from_setting(&d.mode).as_setting().to_string();
        }
        self
    }
}

/// What a DVS deck's input and record look like right now.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DvsDeckStatus {
    /// "absolute", "relative" or "internal"; it can differ from the setting
    /// (a loop or a hot cue turns absolute into relative).
    pub mode: &'static str,
    /// "no_signal", "position", "speed_only", "lead_in", "internal" or
    /// "record_end".
    pub state: &'static str,
    /// Decoder level in dB full scale (-120 for silence).
    pub level_db: f64,
    /// Loudest raw input sample lately (1.0 = full scale).
    pub peak: f32,
    /// 1.0 = normal, negative = backwards.
    pub speed: f64,
    /// Where the needle is on the record.
    pub record_ms: Option<f64>,
    /// Share of the last second or so with a position, 0..1.
    pub quality: f64,
    /// Nothing but exact zeros arrives.
    pub silent: bool,
    /// Left/right sample pairs for the scope (only when asked for).
    pub scope: Vec<[f32; 2]>,
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::NoSignal => "no_signal",
        Status::Position => "position",
        Status::SpeedOnly => "speed_only",
        Status::LeadIn => "lead_in",
        Status::Internal => "internal",
        Status::RecordEnd => "record_end",
    }
}

/// How a deck stands, as DVS needs it.
struct DeckView {
    loaded: bool,
    loading: bool,
    /// Bumped by every load.
    version: u64,
    /// Bumped by every jump the DJ makes.
    moves: u64,
    duration_ms: f64,
    looping: bool,
    /// The deck's own play button.
    playing: bool,
    position_ms: f64,
}

impl DeckController {
    fn dvs_view(&mut self, now: Instant, deck: usize) -> DeckView {
        self.now = now;
        let position_ms = self.position(deck);
        let d = &self.decks[deck];
        DeckView {
            loaded: d.loaded.is_some(),
            loading: d.loading,
            version: d.version,
            moves: d.moves,
            duration_ms: d.loaded.as_ref().map_or(0.0, |l| l.duration_ms),
            looping: d.looping,
            playing: d.external_play,
            position_ms,
        }
    }

    /// Stop driving a deck from DVS; it carries on by itself.
    pub fn dvs_release(&mut self, e: &dyn DeckEngine, now: Instant, deck: usize) -> Result<()> {
        if !self.decks.get(deck).is_some_and(|d| d.external) {
            return Ok(());
        }
        // Without a running engine there is only the flag to clear (and
        // telling a lazy one would start it).
        if e.position_now(deck)?.is_some() {
            self.set_external(e, now, deck, false)
        } else {
            self.decks[deck].external = false;
            Ok(())
        }
    }

    /// Where a needle drop may take the deck, into `out` (which keeps its
    /// room from call to call).
    fn drop_targets(&self, deck: usize, kind: &str, out: &mut Vec<f64>) {
        out.clear();
        let d = &self.decks[deck];
        match kind {
            "cue" => out.push(d.cue_ms),
            "hot" => out.extend(
                d.loaded
                    .iter()
                    .flat_map(|l| &l.track.cues)
                    .filter(|c| c.slot.is_some())
                    .map(|c| c.position_ms),
            ),
            _ => {}
        }
    }

    /// The needle moved the deck: like a seek, but not one of the DJ's.
    fn needle_jump(
        &mut self,
        e: &dyn DeckEngine,
        now: Instant,
        deck: usize,
        position_ms: f64,
    ) -> Result<()> {
        self.now = now;
        self.seek_quietly(e, deck, position_ms)
    }
}

/// A jump the engine may not have taken yet.
struct Jump {
    to_ms: f64,
    speed: f64,
    at: Instant,
}

/// One deck's timecode input and control.
pub struct DvsChannel {
    deck: usize,
    sample_rate: u32,
    config: DvsDeckConfig,
    needle_drop: String,
    timecode: Timecode,
    dvs: DvsDeck,
    version: u64,
    moves: u64,
    jump: Option<Jump>,
    targets: Vec<f64>,
    reading: Option<Reading>,
    peak: f32,
    quality: f64,
    zero_s: f64,
    scope: [[f32; 2]; SCOPE_POINTS],
    scope_at: usize,
    scope_skip: usize,
    /// For finding why a deck doesn't follow well; see [`Trace`].
    trace: Option<Trace>,
}

/// A log of what the decoder read and what the deck was told, one line per
/// block, for diagnosing a setup. Only written when the environment variable
/// `KRATE_DVS_TRACE` names a folder; nothing is recorded otherwise.
struct Trace {
    out: std::io::BufWriter<std::fs::File>,
    started: Option<Instant>,
    lines: u32,
}

impl Trace {
    fn open(deck: usize) -> Option<Trace> {
        use std::io::Write;
        let folder = std::env::var_os("KRATE_DVS_TRACE").filter(|f| !f.is_empty())?;
        let path = std::path::Path::new(&folder).join(format!("dvs-deck-{}.csv", deck + 1));
        let file = std::fs::File::create(&path).ok()?;
        let mut out = std::io::BufWriter::new(file);
        writeln!(
            out,
            "seconds,frames,reading_speed,record_ms,deck_ms,error_ms,command_speed,jump,level_db"
        )
        .ok()?;
        log::info!("DVS trace: {}", path.display());
        Some(Trace {
            out,
            started: None,
            lines: 0,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn line(
        &mut self,
        now: Instant,
        frames: usize,
        reading: &Reading,
        deck_ms: f64,
        command: &crate::audio::dvs::DeckCommand,
    ) {
        use std::io::Write;
        let started = *self.started.get_or_insert(now);
        let record = reading.position_ms;
        let _ = writeln!(
            self.out,
            "{:.4},{},{:.5},{},{:.3},{},{:.5},{},{:.1}",
            now.saturating_duration_since(started).as_secs_f64(),
            frames,
            reading.speed,
            record.map_or(String::new(), |r| format!("{r:.3}")),
            deck_ms,
            record.map_or(String::new(), |r| format!("{:.3}", r - deck_ms)),
            command.speed,
            u8::from(command.position_ms.is_some()),
            reading.level_db,
        );
        self.lines += 1;
        if self.lines.is_multiple_of(200) {
            let _ = self.out.flush();
        }
    }
}

impl DvsChannel {
    /// Allocates; make the `lookup` (for `config.format()`) off any
    /// real-time thread.
    pub fn new(
        deck: usize,
        lookup: Arc<Lookup>,
        sample_rate: u32,
        config: DvsDeckConfig,
        needle_drop: String,
    ) -> DvsChannel {
        DvsChannel {
            deck,
            sample_rate,
            timecode: Timecode::new(lookup, sample_rate, config.signal()),
            dvs: DvsDeck::new(Mode::from_setting(&config.mode), config.lead_in_ms()),
            config,
            needle_drop,
            // 0 = never loaded, so the first track counts as a change.
            version: 0,
            moves: 0,
            jump: None,
            targets: Vec::with_capacity(16),
            reading: None,
            peak: 0.0,
            quality: 0.0,
            zero_s: 0.0,
            scope: [[0.0; 2]; SCOPE_POINTS],
            scope_at: 0,
            scope_skip: 0,
            trace: Trace::open(deck),
        }
    }

    pub fn deck(&self) -> usize {
        self.deck
    }

    /// Take changed settings that don't need a new decoder. False if this
    /// channel has to be made again (format, speed or level changed).
    pub fn reconfigure(&mut self, config: &DvsDeckConfig, needle_drop: &str) -> bool {
        let old = &self.config;
        if old.format() != config.format() || old.rpm45 != config.rpm45 || old.phono != config.phono
        {
            return false;
        }
        self.timecode.set_gain(config.gain);
        self.timecode.set_swap(config.swap);
        if old.lead_in_s != config.lead_in_s {
            self.dvs.set_lead_in_ms(config.lead_in_ms());
        }
        if old.mode != config.mode {
            self.dvs.set_mode(Mode::from_setting(&config.mode));
        }
        self.config = config.clone();
        self.needle_drop = needle_drop.to_string();
        true
    }

    /// The mode the DJ picks on the deck.
    pub fn set_mode(&mut self, mode: Mode) {
        self.config.mode = mode.as_setting().to_string();
        self.dvs.set_mode(mode);
    }

    /// Decode the next input frames (in order, none skipped) and drive the
    /// deck from them. Call often: the deck gets one speed per call.
    pub fn process(
        &mut self,
        controller: &mut DeckController,
        e: &dyn DeckEngine,
        now: Instant,
        frames: &[[f32; 2]],
    ) -> Result<()> {
        if frames.is_empty() {
            return Ok(());
        }
        let dt = frames.len() as f64 / f64::from(self.sample_rate);
        self.timecode.submit(frames);
        let reading = self.timecode.reading();
        self.meter(&reading, frames, dt);

        let deck = self.deck;
        let view = controller.dvs_view(now, deck);
        if !view.loaded || view.loading {
            return Ok(());
        }
        // None: no engine is running. DVS never starts one.
        let Some(mut position) = e.position_now(deck)? else {
            return Ok(());
        };
        if !e.is_external(deck)? {
            controller.set_external(e, now, deck, true)?;
        }
        if view.version != self.version {
            // A new track: back to the mode the DJ picked.
            self.version = view.version;
            self.moves = view.moves;
            self.jump = None;
            self.dvs.set_mode(Mode::from_setting(&self.config.mode));
            position = view.position_ms;
        } else if view.moves != self.moves {
            self.moves = view.moves;
            self.jump = None;
            self.dvs.deck_moved();
            position = view.position_ms;
        }
        // Until the engine reports a jump, count from where it went, or the
        // deck would be told to jump again.
        if let Some(j) = &self.jump {
            let since = now.saturating_duration_since(j.at);
            let expected = j.to_ms + j.speed * since.as_secs_f64() * 1000.0;
            if since < JUMP_SETTLE && (position - expected).abs() > 50.0 {
                position = expected;
            } else {
                self.jump = None;
            }
        }

        controller.drop_targets(deck, &self.needle_drop, &mut self.targets);
        let command = self.dvs.update(
            &reading,
            &DeckInput {
                position_ms: position,
                duration_ms: view.duration_ms,
                playing: view.playing,
                looping: view.looping,
                drop_targets_ms: &self.targets,
            },
            dt,
        );
        if let Some(trace) = self.trace.as_mut() {
            trace.line(now, frames.len(), &reading, position, &command);
        }
        if let Some(to_ms) = command.position_ms {
            controller.needle_jump(e, now, deck, to_ms)?;
            self.jump = Some(Jump {
                to_ms,
                speed: command.speed,
                at: now,
            });
        }
        controller.external_move(e, now, deck, command.speed, None)?;
        if self.dvs.mode() != Mode::Internal {
            // Switching to internal later keeps what the record was doing.
            controller.decks[deck].external_play = command.playing;
        }
        Ok(())
    }

    fn meter(&mut self, reading: &Reading, frames: &[[f32; 2]], dt: f64) {
        let loudest = frames
            .iter()
            .fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()));
        // Falls back over about a third of a second.
        self.peak = loudest.max(self.peak * (-dt / 0.3).exp() as f32);
        self.zero_s = if loudest == 0.0 {
            self.zero_s + dt
        } else {
            0.0
        };
        let has = f64::from(u8::from(reading.position_ms.is_some()));
        self.quality += (has - self.quality) * (1.0 - (-dt / QUALITY_SECONDS).exp());
        for frame in frames {
            if self.scope_skip == 0 {
                self.scope[self.scope_at] = *frame;
                self.scope_at = (self.scope_at + 1) % SCOPE_POINTS;
            }
            self.scope_skip = (self.scope_skip + 1) % SCOPE_STEP;
        }
        self.reading = Some(*reading);
    }

    pub fn status(&self, scope: bool) -> DvsDeckStatus {
        let reading = self.reading;
        DvsDeckStatus {
            mode: self.dvs.mode().as_setting(),
            state: status_name(self.dvs.status()),
            level_db: reading.map_or(-120.0, |r| r.level_db.max(-120.0)),
            peak: self.peak,
            speed: reading.map_or(0.0, |r| r.speed),
            record_ms: reading.and_then(|r| r.position_ms),
            quality: self.quality,
            silent: self.zero_s >= ZERO_SECONDS,
            scope: if scope {
                self.scope.to_vec()
            } else {
                Vec::new()
            },
        }
    }
}

#[cfg(test)]
mod tests;
