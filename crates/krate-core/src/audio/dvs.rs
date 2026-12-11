//! DVS: timecode vinyl or CDs steering a deck.
//!
//! Two halves, neither tied to the playback engine or to an input device:
//!
//! - [`Timecode`] decodes the stereo timecode signal (xwax's decoder, the
//!   vendored `opendj-timecode`) into a [`Reading`]: speed, position, level.
//! - [`DvsDeck`] turns readings into a [`DeckCommand`] for one deck: the
//!   speed to play at and, now and then, a position to jump to. It holds the
//!   mode (absolute, relative, internal), the lead-in, needle drops and
//!   lifts.
//!
//! The rules follow openDJ's `vinyl.rs`, which follows Mixxx's vinyl
//! control (`docs/design/dvs.md`). Nothing here allocates once built, so
//! both halves can run in the audio callback.

use std::io::Write;
use std::sync::Arc;

use opendj_timecode::{Decoder, Generator, RecordSpeed, Settings};

use crate::{Error, Result};

/// The timecode formats, and the table of positions one needs. Building a
/// table (`Lookup::build`) takes up to about a second and some MB: do it
/// off the audio thread and share it through the `Arc`.
pub use opendj_timecode::{Format, Lookup};

/// Below this level (dB full scale) the needle counts as lifted. The decoder
/// reads nothing under it either.
const LIFT_DB: f64 = -45.0;
/// A dropout shorter than this (dust, a click) doesn't stop the deck.
const LIFT_HOLD_S: f64 = 0.015;
/// A position read longer ago than this is stale (left over from before a
/// needle lift, say).
const MAX_AGE_S: f64 = 0.25;
/// A position this far from where the record was heading (or, in absolute
/// mode, from the deck) means the needle landed somewhere else.
const JUMP_MS: f64 = 500.0;
/// In absolute mode a deck this far from the record jumps onto it...
const SKIP_MS: f64 = 150.0;
/// ...a deck slightly off it is pulled onto it over this long...
const PULL_MS: f64 = 500.0;
/// ...changing its speed by no more than this.
const MAX_PULL: f64 = 0.1;
/// The distance to the record is read from two clocks (the input's buffers
/// and the output's), so each reading is off by a few ms of timing noise.
/// Only what lasts longer than this moves the deck's speed.
const PULL_FILTER_S: f64 = 0.15;
/// Speeds at which the record counts as turning, and as stopped again.
const MOVING: f64 = 0.05;
const STOPPED: f64 = 0.02;
/// Time constant smoothing the speed while the record turns steadily.
const SMOOTH_S: f64 = 0.02;
/// A speed change bigger than this passes at once (a start, a scratch).
const SMOOTH_LIMIT: f64 = 0.05;
/// Internal mode keeps the last speed that held within this...
const STEADY_BAND: f64 = 0.01;
/// ...for this long, so braking the record doesn't leave a slow deck.
const STEADY_S: f64 = 0.5;

/// How the input signal is set up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignalSettings {
    /// The record turns at 45 rpm rather than 33⅓.
    pub rpm45: bool,
    /// Straight from a turntable, at phono level, not line level.
    pub phono: bool,
    /// Boost for quiet inputs (1.0 = none).
    pub gain: f32,
    /// Left and right are wired the wrong way round.
    pub swap: bool,
}

impl Default for SignalSettings {
    fn default() -> Self {
        SignalSettings {
            rpm45: false,
            phono: false,
            gain: 1.0,
            swap: false,
        }
    }
}

/// What the timecode says right now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// Speed relative to normal; negative backwards.
    pub speed: f64,
    /// Where the needle is on the record, in ms; None while the position
    /// bits don't check out (just landed, scratching, no signal).
    pub position_ms: Option<f64>,
    /// Signal level in dB full scale (`-inf` for silence).
    pub level_db: f64,
    /// The needle is up (or the input silent or far too quiet).
    pub lifted: bool,
    /// The record's speed is changing fast.
    pub scratching: bool,
    /// The last position before the record's label, in ms.
    pub safe_ms: f64,
}

/// Decodes one deck's timecode input.
pub struct Timecode {
    decoder: Decoder,
    gain: f32,
    swap: bool,
}

impl Timecode {
    /// Allocates; make it off the audio thread.
    pub fn new(lookup: Arc<Lookup>, sample_rate: u32, signal: SignalSettings) -> Timecode {
        let mut settings = Settings::new(sample_rate);
        settings.speed = if signal.rpm45 {
            RecordSpeed::Rpm45
        } else {
            RecordSpeed::Rpm33
        };
        settings.phono = signal.phono;
        Timecode {
            decoder: Decoder::new(lookup, settings),
            gain: signal.gain,
            swap: signal.swap,
        }
    }

    pub fn set_gain(&mut self, gain: f32) {
        self.gain = gain;
    }

    pub fn set_swap(&mut self, swap: bool) {
        self.swap = swap;
    }

    /// Feed every input frame, left and right, in order (none skipped).
    pub fn submit(&mut self, frames: &[[f32; 2]]) {
        for [left, right] in frames {
            let (left, right) = if self.swap {
                (right, left)
            } else {
                (left, right)
            };
            self.decoder
                .submit_frame(left * self.gain, right * self.gain);
        }
    }

    /// The state after the last frame submitted.
    pub fn reading(&self) -> Reading {
        let speed = self.decoder.pitch();
        let level_db = self.decoder.level_db();
        let lifted = level_db < LIFT_DB;
        let position_ms = self
            .decoder
            .position()
            .filter(|p| !lifted && p.age <= MAX_AGE_S)
            // The position was read `age` seconds ago.
            .map(|p| f64::from(p.ms) + speed * p.age * 1000.0);
        Reading {
            speed,
            position_ms,
            level_db,
            lifted,
            scratching: self.decoder.scratching(),
            safe_ms: f64::from(self.decoder.safe_ms()),
        }
    }
}

/// How the record steers the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// The deck plays where the needle is.
    #[default]
    Absolute,
    /// The deck follows the record's speed and direction only.
    Relative,
    /// The record is ignored: the deck keeps its last steady speed, and its
    /// own play button starts and stops it.
    Internal,
}

impl Mode {
    /// From the setting's value ("relative", "internal"); anything else is
    /// Absolute.
    pub fn from_setting(value: &str) -> Mode {
        match value {
            "relative" => Mode::Relative,
            "internal" => Mode::Internal,
            _ => Mode::Absolute,
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            Mode::Absolute => "absolute",
            Mode::Relative => "relative",
            Mode::Internal => "internal",
        }
    }
}

/// What to tell the DJ about a deck's timecode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    /// Nothing on the input: needle up, source stopped, or too quiet.
    #[default]
    NoSignal,
    /// Position and speed are being read.
    Position,
    /// Speed only.
    SpeedOnly,
    /// The needle is in the lead-in: the deck waits at the track's start.
    LeadIn,
    /// Internal mode, picked by the DJ.
    Internal,
    /// Internal mode because the needle neared the record's end; put it back
    /// near the start to carry on (in relative mode).
    RecordEnd,
}

/// The deck as it is at the start of a block.
#[derive(Debug, Clone, Copy)]
pub struct DeckInput<'a> {
    /// Position in the track, in ms.
    pub position_ms: f64,
    pub duration_ms: f64,
    /// Its play state (only internal mode reads it).
    pub playing: bool,
    /// A loop is active.
    pub looping: bool,
    /// Relative mode: where a needle drop may take the deck (the cue point,
    /// or the hot cues), in track ms; the one nearest the needle wins. Empty
    /// for no cueing. (A borrowed slice, so nothing is copied or allocated.)
    pub drop_targets_ms: &'a [f64],
}

/// What the deck should do for the coming block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeckCommand {
    /// Play speed: 1.0 normal, 0.0 stopped, negative backwards.
    pub speed: f64,
    /// Jump here (ms in the track) first. None: carry on from where it is.
    pub position_ms: Option<f64>,
    /// Whether the deck counts as playing, for the play button and sync.
    pub playing: bool,
}

/// One deck's timecode control.
#[derive(Debug, Clone)]
pub struct DvsDeck {
    mode: Mode,
    lead_in_ms: f64,
    status: Status,
    /// Where the record should be next block, in track ms; None after a
    /// needle lift, so wherever it lands counts as a drop.
    expected_ms: Option<f64>,
    smoothed: f64,
    moving: bool,
    silent_s: f64,
    /// The last steady speed, for internal mode.
    cruise: f64,
    steady_speed: f64,
    steady_s: f64,
    /// Internal because the record ran out.
    at_end: bool,
    /// The deck's distance from the record (ms), with the timing noise
    /// filtered out; None until there is a reading to start from.
    pull_error_ms: Option<f64>,
}

impl DvsDeck {
    /// `lead_in_ms` is how much record comes before the track starts.
    pub fn new(mode: Mode, lead_in_ms: f64) -> DvsDeck {
        DvsDeck {
            mode,
            lead_in_ms: lead_in_ms.max(0.0),
            status: Status::NoSignal,
            expected_ms: None,
            smoothed: 0.0,
            moving: false,
            silent_s: 0.0,
            cruise: 1.0,
            steady_speed: 0.0,
            steady_s: 0.0,
            at_end: false,
            pull_error_ms: None,
        }
    }

    /// The mode now; it changes by itself on loops, jumps and at the
    /// record's end.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn status(&self) -> Status {
        self.status
    }

    /// Picked by the DJ.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.at_end = false;
        self.expected_ms = None;
        self.pull_error_ms = None;
    }

    pub fn set_lead_in_ms(&mut self, lead_in_ms: f64) {
        self.lead_in_ms = lead_in_ms.max(0.0);
        self.expected_ms = None;
    }

    /// The DJ jumped on the deck itself (seek, hot cue). The record can't
    /// follow that, so absolute mode turns relative while it plays.
    pub fn deck_moved(&mut self) {
        if self.mode == Mode::Absolute && self.moving {
            self.mode = Mode::Relative;
        }
    }

    /// Call once per block, before rendering it. `dt_s` is the block's
    /// length in seconds.
    pub fn update(&mut self, reading: &Reading, deck: &DeckInput, dt_s: f64) -> DeckCommand {
        if deck.looping && self.mode == Mode::Absolute {
            self.mode = Mode::Relative;
        }
        self.record_end(reading);
        if self.mode != Mode::Absolute {
            self.pull_error_ms = None;
        }
        if self.mode == Mode::Internal {
            self.status = if self.at_end {
                Status::RecordEnd
            } else {
                Status::Internal
            };
            self.expected_ms = None;
            return DeckCommand {
                speed: if deck.playing { self.cruise } else { 0.0 },
                position_ms: None,
                playing: deck.playing,
            };
        }
        if reading.lifted {
            self.pull_error_ms = None;
            return self.lifted(dt_s);
        }
        self.silent_s = 0.0;
        let speed = self.smooth(reading, dt_s);
        let turning = speed.abs();
        if turning > MOVING {
            self.moving = true;
        } else if turning < STOPPED {
            self.moving = false;
        }
        let mut command = DeckCommand {
            speed,
            position_ms: None,
            playing: self.moving,
        };
        let travel_ms = speed * dt_s * 1000.0;
        let Some(record_ms) = reading.position_ms else {
            self.status = Status::SpeedOnly;
            self.expected_ms = self.expected_ms.map(|e| e + travel_ms);
            return command;
        };
        let at = record_ms - self.lead_in_ms;
        let dropped = self.expected_ms.is_none_or(|e| (at - e).abs() > JUMP_MS);
        self.expected_ms = Some(at + travel_ms);

        if at < 0.0 {
            self.status = Status::LeadIn;
            return DeckCommand {
                speed: 0.0,
                position_ms: (deck.position_ms > 1.0).then_some(0.0),
                playing: false,
            };
        }
        self.status = Status::Position;
        if self.mode == Mode::Relative {
            if dropped {
                command.position_ms = deck
                    .drop_targets_ms
                    .iter()
                    .copied()
                    .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()));
            }
            return command;
        }
        // Absolute. Past the track's end the deck waits.
        if at >= deck.duration_ms {
            command.speed = 0.0;
            command.playing = false;
            return command;
        }
        let error = at - deck.position_ms;
        if error.abs() > SKIP_MS {
            command.position_ms = Some(at);
            self.pull_error_ms = None;
        } else if self.moving && !reading.scratching {
            // Each reading is a few ms off (see PULL_FILTER_S), and a ms
            // would be a 0.2 % change of speed: pull on the average.
            let filtered = match self.pull_error_ms {
                Some(f) => f + (error - f) * (1.0 - (-dt_s / PULL_FILTER_S).exp()),
                None => error,
            };
            self.pull_error_ms = Some(filtered);
            command.speed += (filtered / PULL_MS).clamp(-MAX_PULL, MAX_PULL);
        } else {
            // While scratching, the position lags the speed: follow the
            // speed alone and pull back once it settles.
            self.pull_error_ms = None;
        }
        command
    }

    /// Near the record's end, absolute mode keeps playing by itself, until
    /// the needle is put back (then relative).
    fn record_end(&mut self, reading: &Reading) {
        let Some(record_ms) = reading.position_ms else {
            return;
        };
        if self.mode == Mode::Absolute && self.moving && record_ms > reading.safe_ms {
            self.mode = Mode::Internal;
            self.at_end = true;
        } else if self.at_end && record_ms <= reading.safe_ms {
            self.mode = Mode::Relative;
            self.at_end = false;
            // Not a needle drop: the track carries on from where it is.
            self.expected_ms = Some(record_ms - self.lead_in_ms);
        }
    }

    fn lifted(&mut self, dt_s: f64) -> DeckCommand {
        self.silent_s += dt_s;
        if self.silent_s > LIFT_HOLD_S || self.expected_ms.is_none() {
            self.status = Status::NoSignal;
            self.expected_ms = None;
            self.smoothed = 0.0;
            self.moving = false;
        }
        DeckCommand {
            speed: self.smoothed,
            position_ms: None,
            playing: self.moving,
        }
    }

    /// Evens out the speed's small jitter, and notes the last steady speed.
    fn smooth(&mut self, reading: &Reading, dt_s: f64) -> f64 {
        let target = reading.speed;
        if reading.scratching || (target - self.smoothed).abs() > SMOOTH_LIMIT {
            self.smoothed = target;
        } else {
            self.smoothed += (target - self.smoothed) * (1.0 - (-dt_s / SMOOTH_S).exp());
        }
        if (self.smoothed - self.steady_speed).abs() < STEADY_BAND {
            self.steady_s += dt_s;
            if self.steady_s >= STEADY_S && self.smoothed > 0.5 {
                self.cruise = self.smoothed;
            }
        } else {
            self.steady_speed = self.smoothed;
            self.steady_s = 0.0;
        }
        self.smoothed
    }
}

/// Write a timecode signal as a WAV file (44.1 kHz, 16-bit stereo, 0 %
/// pitch), to play from a media player in place of a control record. It is
/// written next to `path` first, so a failure leaves no half file there.
pub fn write_timecode_wav(path: &std::path::Path, format: Format, seconds: u32) -> Result<()> {
    const RATE: u32 = 44_100;
    const HEADER: u32 = 44;
    if format.is_traktor_mk2() {
        return Err(Error::Invalid(
            "Traktor Scratch MK2 timecode can't be generated".into(),
        ));
    }
    let longest = format.length() / format.resolution();
    if !(1..=longest).contains(&seconds) {
        return Err(Error::Invalid(format!(
            "{} holds at most {:.1} minutes",
            format.name(),
            f64::from(longest) / 60.0
        )));
    }
    let data = seconds * RATE * 4;
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let file = tempfile::NamedTempFile::new_in(folder)?;
    let mut out = std::io::BufWriter::new(file);
    out.write_all(b"RIFF")?;
    out.write_all(&(HEADER - 8 + data).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?; // PCM
    out.write_all(&2u16.to_le_bytes())?; // channels
    out.write_all(&RATE.to_le_bytes())?;
    out.write_all(&(RATE * 4).to_le_bytes())?; // bytes per second
    out.write_all(&4u16.to_le_bytes())?; // bytes per frame
    out.write_all(&16u16.to_le_bytes())?; // bits
    out.write_all(b"data")?;
    out.write_all(&data.to_le_bytes())?;

    let mut tone = Generator::new(Arc::new(Lookup::build(format)), RATE);
    let mut second = vec![0i16; 2 * RATE as usize];
    let mut bytes = vec![0u8; second.len() * 2];
    for _ in 0..seconds {
        tone.render_i16(1.0, &mut second);
        for (b, s) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(&second) {
            *b = s.to_le_bytes();
        }
        out.write_all(&bytes)?;
    }
    let file = out.into_inner().map_err(std::io::Error::from)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(std::io::Error::from)?;
    log::info!("wrote {} timecode to {}", format.name(), path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::*;

    const RATE: u32 = 44_100;
    const BLOCK: usize = 256;
    const DT: f64 = BLOCK as f64 / RATE as f64;

    fn lookup() -> Arc<Lookup> {
        // One table for all tests.
        static TABLE: OnceLock<Arc<Lookup>> = OnceLock::new();
        TABLE
            .get_or_init(|| Arc::new(Lookup::build(Format::SeratoA)))
            .clone()
    }

    /// A record, its decoder, the deck logic and a pretend deck that does
    /// what it is told.
    struct Rig {
        tone: Generator,
        timecode: Timecode,
        dvs: DvsDeck,
        position_ms: f64,
        duration_ms: f64,
        playing: bool,
        looping: bool,
        targets: Vec<f64>,
        last: DeckCommand,
        jumps: Vec<f64>,
        /// Timing noise on the deck's reported position (ms, a sawtooth).
        noise_ms: f64,
        blocks: usize,
    }

    impl Rig {
        fn new(mode: Mode) -> Rig {
            let mut tone = Generator::new(lookup(), RATE);
            tone.set_position_ms(60_000.0);
            Rig {
                tone,
                timecode: Timecode::new(lookup(), RATE, SignalSettings::default()),
                dvs: DvsDeck::new(mode, 0.0),
                position_ms: 0.0,
                duration_ms: 400_000.0,
                playing: false,
                looping: false,
                targets: Vec::new(),
                last: DeckCommand {
                    speed: 0.0,
                    position_ms: None,
                    playing: false,
                },
                jumps: Vec::new(),
                noise_ms: 0.0,
                blocks: 0,
            }
        }

        fn play(&mut self, speed: f64, seconds: f64) {
            let mut samples = [0.0f32; 2 * BLOCK];
            for _ in 0..(seconds / DT).round() as usize {
                self.tone.render(speed, &mut samples);
                self.timecode.submit(samples.as_chunks::<2>().0);
                let reading = self.timecode.reading();
                // The needle is at the end of what was just decoded, and the
                // pretend deck's position is moved to the same moment.
                self.blocks += 1;
                let noise = self.noise_ms * ((self.blocks % 7) as f64 / 3.0 - 1.0);
                let input = DeckInput {
                    position_ms: self.position_ms + noise,
                    duration_ms: self.duration_ms,
                    playing: self.playing,
                    looping: self.looping,
                    drop_targets_ms: &self.targets,
                };
                self.last = self.dvs.update(&reading, &input, DT);
                if let Some(to) = self.last.position_ms {
                    self.position_ms = to;
                    self.jumps.push(to);
                }
                self.playing = self.last.playing;
                self.position_ms =
                    (self.position_ms + self.last.speed * DT * 1000.0).clamp(0.0, self.duration_ms);
            }
        }

        fn off_by_ms(&self) -> f64 {
            self.position_ms - self.tone.position_ms()
        }
    }

    #[test]
    fn absolute_mode_plays_where_the_needle_is() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.play(1.0, 2.0);
        assert_eq!(rig.dvs.status(), Status::Position);
        assert!(rig.last.playing);
        assert!((rig.last.speed - 1.0).abs() < 0.01, "{}", rig.last.speed);
        assert!(rig.off_by_ms().abs() < 10.0, "{}", rig.off_by_ms());
        assert_eq!(rig.jumps.len(), 1, "{:?}", rig.jumps);
        rig.play(1.08, 2.0);
        assert!((rig.last.speed - 1.08).abs() < 0.01, "{}", rig.last.speed);
        assert!(rig.off_by_ms().abs() < 10.0, "{}", rig.off_by_ms());
        rig.play(-1.0, 1.0);
        assert!((rig.last.speed + 1.0).abs() < 0.02, "{}", rig.last.speed);
        assert!(rig.off_by_ms().abs() < 15.0, "{}", rig.off_by_ms());
    }

    #[test]
    fn timing_noise_does_not_make_the_speed_wobble() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.noise_ms = 3.0;
        rig.play(1.0, 2.0);
        // A steady record: the deck's speed stays put to well under 0.1 %.
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for _ in 0..200 {
            rig.play(1.0, DT);
            low = low.min(rig.last.speed);
            high = high.max(rig.last.speed);
        }
        assert!(high - low < 0.002, "{low} .. {high}");
        assert!(rig.off_by_ms().abs() < 10.0, "{}", rig.off_by_ms());
        assert_eq!(rig.jumps.len(), 1, "{:?}", rig.jumps);
    }

    #[test]
    fn a_deck_a_little_off_catches_up_gently() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.play(1.0, 1.0);
        // 100 ms behind: closer than a jump, so it speeds up a little...
        rig.position_ms -= 100.0;
        rig.play(1.0, 0.1);
        assert!(
            rig.last.speed > 1.0 && rig.last.speed < 1.11,
            "{}",
            rig.last.speed
        );
        // ...and is back on the record a few seconds later, without a jump.
        rig.play(1.0, 4.0);
        assert!(rig.off_by_ms().abs() < 10.0, "{}", rig.off_by_ms());
        assert_eq!(rig.jumps.len(), 1, "{:?}", rig.jumps);
    }

    #[test]
    fn absolute_mode_follows_a_needle_drop() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.play(1.0, 1.0);
        rig.tone.set_position_ms(200_000.0);
        rig.play(1.0, 0.5);
        assert!(rig.off_by_ms().abs() < 20.0, "{}", rig.off_by_ms());
        assert_eq!(rig.jumps.len(), 2, "{:?}", rig.jumps);
    }

    #[test]
    fn past_the_track_end_the_deck_waits() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.duration_ms = 30_000.0;
        rig.play(1.0, 1.0);
        assert_eq!(rig.last.speed, 0.0);
        assert!(!rig.last.playing);
    }

    #[test]
    fn the_lead_in_holds_the_deck_at_the_start() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.dvs.set_lead_in_ms(10_000.0);
        rig.tone.set_position_ms(9_000.0);
        rig.position_ms = 5_000.0;
        rig.play(1.0, 0.5);
        assert_eq!(rig.dvs.status(), Status::LeadIn);
        assert_eq!(rig.position_ms, 0.0);
        assert_eq!(rig.last.speed, 0.0);
        rig.play(1.0, 1.5);
        assert_eq!(rig.dvs.status(), Status::Position);
        let off = rig.position_ms - (rig.tone.position_ms() - 10_000.0);
        assert!(off.abs() < 15.0, "{off}");
    }

    #[test]
    fn lifting_the_needle_stops_the_deck_where_it_is() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.play(1.0, 1.0);
        rig.tone.level = 0.0;
        rig.play(1.0, 0.3);
        assert_eq!(rig.dvs.status(), Status::NoSignal);
        assert_eq!(rig.last.speed, 0.0);
        assert!(!rig.last.playing);
        let stopped_at = rig.position_ms;
        rig.play(1.0, 0.5);
        assert_eq!(rig.position_ms, stopped_at);
    }

    #[test]
    fn a_short_dropout_does_not_stop_the_deck() {
        let mut dvs = DvsDeck::new(Mode::Relative, 0.0);
        let good = Reading {
            speed: 1.0,
            position_ms: Some(1_000.0),
            level_db: -6.0,
            lifted: false,
            scratching: false,
            safe_ms: 600_000.0,
        };
        let deck = DeckInput {
            position_ms: 0.0,
            duration_ms: 300_000.0,
            playing: true,
            looping: false,
            drop_targets_ms: &[],
        };
        dvs.update(&good, &deck, 0.005);
        let gone = Reading {
            speed: 0.0,
            position_ms: None,
            lifted: true,
            ..good
        };
        assert_eq!(dvs.update(&gone, &deck, 0.005).speed, 1.0);
        assert_eq!(dvs.update(&gone, &deck, 0.005).speed, 1.0);
        dvs.update(&gone, &deck, 0.005);
        assert_eq!(dvs.update(&gone, &deck, 0.005).speed, 0.0);
    }

    #[test]
    fn relative_mode_follows_speed_but_not_position() {
        let mut rig = Rig::new(Mode::Relative);
        rig.position_ms = 20_000.0;
        rig.play(1.04, 2.0);
        assert!(rig.jumps.is_empty(), "{:?}", rig.jumps);
        let moved = rig.position_ms - 20_000.0;
        assert!((moved - 2_080.0).abs() < 100.0, "{moved}");
        rig.tone.set_position_ms(200_000.0);
        rig.play(1.0, 0.5);
        assert!(rig.jumps.is_empty(), "{:?}", rig.jumps);
    }

    #[test]
    fn relative_mode_drops_to_the_nearest_cue() {
        let mut rig = Rig::new(Mode::Relative);
        rig.targets = vec![1_000.0, 62_000.0, 190_000.0];
        rig.play(1.0, 1.0);
        assert_eq!(rig.jumps, [62_000.0]);
        rig.tone.set_position_ms(180_000.0);
        rig.play(1.0, 0.5);
        assert_eq!(rig.jumps, [62_000.0, 190_000.0]);
        // Lifting and putting back down is a drop too.
        rig.tone.level = 0.0;
        rig.play(1.0, 0.5);
        rig.tone.level = 0.5;
        rig.play(1.0, 0.5);
        assert_eq!(rig.jumps.len(), 3, "{:?}", rig.jumps);
    }

    #[test]
    fn scratching_is_not_a_needle_drop() {
        let mut rig = Rig::new(Mode::Relative);
        rig.targets = vec![1_000.0];
        rig.play(1.0, 1.0);
        for i in 0..500 {
            let t = f64::from(i) * DT;
            rig.play(3.0 * (t * std::f64::consts::TAU * 3.0).sin(), DT);
        }
        rig.play(1.0, 1.0);
        assert_eq!(rig.jumps, [1_000.0]);
    }

    #[test]
    fn loops_and_jumps_turn_absolute_into_relative() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.play(1.0, 1.0);
        rig.looping = true;
        rig.play(1.0, 0.1);
        assert_eq!(rig.dvs.mode(), Mode::Relative);

        let mut rig = Rig::new(Mode::Absolute);
        // Stopped: a jump on the deck changes nothing.
        rig.dvs.deck_moved();
        assert_eq!(rig.dvs.mode(), Mode::Absolute);
        rig.play(1.0, 1.0);
        rig.dvs.deck_moved();
        assert_eq!(rig.dvs.mode(), Mode::Relative);
    }

    #[test]
    fn internal_mode_keeps_the_last_steady_speed() {
        let mut rig = Rig::new(Mode::Absolute);
        rig.play(1.04, 2.0);
        // Brake the record to a stop, then switch.
        for i in 0..100 {
            rig.play(1.04 * (1.0 - f64::from(i) / 100.0), DT);
        }
        rig.dvs.set_mode(Mode::Internal);
        rig.playing = true;
        rig.tone.level = 0.0;
        rig.play(0.0, 1.0);
        assert_eq!(rig.dvs.status(), Status::Internal);
        assert!((rig.last.speed - 1.04).abs() < 0.01, "{}", rig.last.speed);
        rig.playing = false;
        rig.play(0.0, DT);
        assert_eq!(rig.last.speed, 0.0);
    }

    #[test]
    fn the_record_end_goes_internal_and_comes_back_relative() {
        let mut rig = Rig::new(Mode::Absolute);
        let safe_ms = rig.timecode.reading().safe_ms;
        rig.duration_ms = safe_ms + 60_000.0;
        rig.tone.set_position_ms(safe_ms - 1_000.0);
        rig.play(1.0, 2.0);
        assert_eq!(rig.dvs.mode(), Mode::Internal);
        assert_eq!(rig.dvs.status(), Status::RecordEnd);
        assert!(rig.last.playing);
        assert!((rig.last.speed - 1.0).abs() < 0.01);
        let before = rig.position_ms;
        let jumps = rig.jumps.len();
        rig.targets = vec![0.0];
        rig.tone.level = 0.0;
        rig.play(1.0, 0.5);
        rig.tone.level = 0.5;
        rig.tone.set_position_ms(5_000.0);
        rig.play(1.0, 0.5);
        assert_eq!(rig.dvs.mode(), Mode::Relative);
        assert!(rig.position_ms > before);
        assert_eq!(rig.jumps.len(), jumps, "{:?}", rig.jumps);
    }

    /// Signals as they come back through players, mixers and phono wiring:
    /// quiet, hot, noisy, lopsided, with hum and rumble.
    #[test]
    fn decodes_through_level_noise_and_phono_variations() {
        struct Case {
            name: &'static str,
            level: f32,
            noise: f32,
            /// Level of mains hum (50 Hz) and rumble (12 Hz) added.
            hum: f32,
            rumble: f32,
            left: f32,
            signal: SignalSettings,
        }
        let clean = SignalSettings::default();
        let phono = SignalSettings {
            phono: true,
            ..clean
        };
        let case = |name, level, signal| Case {
            name,
            level,
            noise: 0.0,
            hum: 0.0,
            rumble: 0.0,
            left: 1.0,
            signal,
        };
        let cases = [
            case("hot", 0.95, clean),
            case("quiet line", 0.03, clean),
            case("phono level", 0.01, phono),
            case(
                "unamplified cartridge, boosted",
                0.0025,
                SignalSettings { gain: 8.0, ..phono },
            ),
            Case {
                noise: 0.03,
                ..case("noisy", 0.3, clean)
            },
            Case {
                hum: 0.03,
                rumble: 0.05,
                ..case("hum and rumble", 0.3, clean)
            },
            Case {
                left: 0.5,
                ..case("channels 6 dB apart", 0.5, clean)
            },
        ];
        for c in cases {
            for speed in [1.0, -1.0, 0.92] {
                let mut tone = Generator::new(lookup(), RATE);
                tone.set_position_ms(100_000.0);
                tone.level = c.level;
                tone.noise = c.noise;
                let mut samples = vec![0.0f32; 2 * RATE as usize];
                tone.render(speed, &mut samples);
                for (i, [l, r]) in samples.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let t = i as f32 / RATE as f32 * std::f32::consts::TAU;
                    let add = c.hum * (50.0 * t).sin() + c.rumble * (12.0 * t).sin();
                    *l = *l * c.left + add;
                    *r += add;
                }
                let mut timecode = Timecode::new(lookup(), RATE, c.signal);
                timecode.submit(samples.as_chunks::<2>().0);
                let reading = timecode.reading();
                assert!(
                    (reading.speed - speed).abs() < 0.01,
                    "{} at {speed}: speed {}",
                    c.name,
                    reading.speed
                );
                let got = reading
                    .position_ms
                    .unwrap_or_else(|| panic!("{} at {speed}: no position", c.name));
                let want = tone.position_ms();
                // Backwards, xwax reports the other end of the 20 bits it
                // reads positions from: 19 ms ahead of the needle here.
                let ahead = if speed < 0.0 { 19.0 } else { 0.0 };
                assert!(
                    (got - want - ahead).abs() < 5.0,
                    "{} at {speed}: at {got}, needle at {want}",
                    c.name
                );
            }
        }
    }

    #[test]
    fn mode_settings_round_trip() {
        for mode in [Mode::Absolute, Mode::Relative, Mode::Internal] {
            assert_eq!(Mode::from_setting(mode.as_setting()), mode);
        }
    }
}
