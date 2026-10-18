//! The playback engine: decks mixed in real time to the default audio
//! output (cpal).
//!
//! The audio callback runs on a real-time thread and must never block, so
//! it owns all playback state. The rest of the app talks to it through a
//! command channel and reads each deck's position from atomics that the
//! callback updates.
//!
//! Rust note: `Arc` is a thread-safe reference-counted pointer (like a
//! shared Python object); atomics are numbers several threads can read and
//! write without a lock.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};

use super::decode::TrackAudio;
use crate::{Error, Result};

/// Number of decks.
pub const DECKS: usize = 2;

/// What the UI can ask a deck to do.
#[derive(Debug)]
enum Command {
    Load(usize, Arc<TrackAudio>),
    Unload(usize),
    Play(usize),
    Pause(usize),
    /// Position in milliseconds of the track's timeline.
    Seek(usize, f64),
    Volume(usize, f32),
    /// Playback speed: 1.0 = normal, 1.08 = +8 %.
    Rate(usize, f64),
    /// Hand on the "record": the deck follows a target position (ms).
    ScratchStart(usize),
    ScratchMove(usize, f64),
    ScratchEnd(usize),
}

/// A deck's state as seen from outside the audio thread.
#[derive(Default)]
struct Shared {
    /// Position in ms, stored as f64 bits.
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    playing: AtomicBool,
    loaded: AtomicBool,
}

impl Shared {
    fn store(cell: &AtomicU64, v: f64) {
        cell.store(v.to_bits(), Ordering::Relaxed);
    }
    fn load(cell: &AtomicU64) -> f64 {
        f64::from_bits(cell.load(Ordering::Relaxed))
    }
}

/// A snapshot of one deck.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct DeckState {
    pub loaded: bool,
    pub playing: bool,
    pub position_ms: f64,
    pub duration_ms: f64,
}

/// Handle to the running engine. Dropping it stops playback.
pub struct Engine {
    commands: Sender<Command>,
    decks: Arc<[Shared; DECKS]>,
    /// Dropping this ends the thread that keeps the audio stream alive.
    _stop: Sender<()>,
}

impl Engine {
    /// Open the default audio output and start the (silent) mixer.
    pub fn start() -> Result<Engine> {
        let (commands, rx) = mpsc::channel::<Command>();
        let decks: Arc<[Shared; DECKS]> = Arc::new(Default::default());
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let shared = decks.clone();
        // Some platforms don't let an audio stream move between threads,
        // so one thread creates it and keeps it alive until `stop` drops.
        std::thread::Builder::new()
            .name("krate-audio".into())
            .spawn(move || match open_stream(rx, shared) {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    let _ = stop_rx.recv(); // blocks until the Engine is dropped
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })?;
        ready_rx
            .recv()
            .map_err(|_| Error::Unsupported("the audio thread didn't start".into()))??;
        Ok(Engine {
            commands,
            decks,
            _stop: stop_tx,
        })
    }

    fn send(&self, cmd: Command) -> Result<()> {
        self.commands
            .send(cmd)
            .map_err(|_| Error::Unsupported("audio output stopped".into()))
    }

    fn check(deck: usize) -> Result<()> {
        if deck < DECKS {
            Ok(())
        } else {
            Err(Error::Unsupported(format!("there is no deck {deck}")))
        }
    }

    pub fn load(&self, deck: usize, audio: Arc<TrackAudio>) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Load(deck, audio))
    }
    pub fn unload(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Unload(deck))
    }
    pub fn play(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Play(deck))
    }
    pub fn pause(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Pause(deck))
    }
    pub fn seek(&self, deck: usize, position_ms: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Seek(deck, position_ms))
    }
    pub fn set_volume(&self, deck: usize, volume: f32) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Volume(deck, volume.clamp(0.0, 1.5)))
    }
    pub fn set_rate(&self, deck: usize, rate: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::Rate(deck, rate.clamp(0.5, 2.0)))
    }

    /// Start scratching: the deck stops following its own playback and
    /// follows `scratch_move` targets instead, audibly, in both directions.
    pub fn scratch_start(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::ScratchStart(deck))
    }
    pub fn scratch_move(&self, deck: usize, position_ms: f64) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::ScratchMove(deck, position_ms))
    }
    /// Let go: playback resumes from here if the deck was playing.
    pub fn scratch_end(&self, deck: usize) -> Result<()> {
        Self::check(deck)?;
        self.send(Command::ScratchEnd(deck))
    }

    pub fn state(&self, deck: usize) -> Result<DeckState> {
        Self::check(deck)?;
        let d = &self.decks[deck];
        Ok(DeckState {
            loaded: d.loaded.load(Ordering::Relaxed),
            playing: d.playing.load(Ordering::Relaxed),
            position_ms: Shared::load(&d.position_ms),
            duration_ms: Shared::load(&d.duration_ms),
        })
    }
}

/// Playback state owned by the audio callback.
struct Deck {
    audio: Option<Arc<TrackAudio>>,
    /// Position in frames of the track (fractional while resampling).
    position: f64,
    playing: bool,
    volume: f32,
    rate: f64,
    /// While scratching: the position (frames) the hand is at.
    scratch_target: Option<f64>,
}

impl Default for Deck {
    fn default() -> Self {
        Deck {
            audio: None,
            position: 0.0,
            playing: false,
            volume: 1.0,
            rate: 1.0,
            scratch_target: None,
        }
    }
}

/// The mixer: applies commands and renders stereo frames.
struct Mixer {
    decks: [Deck; DECKS],
    output_rate: f64,
    commands: Receiver<Command>,
    shared: Arc<[Shared; DECKS]>,
    /// Finished tracks go here to be freed off the audio thread.
    trash: Sender<Arc<TrackAudio>>,
}

impl Mixer {
    fn apply_commands(&mut self) {
        while let Ok(cmd) = self.commands.try_recv() {
            match cmd {
                Command::Load(i, audio) => {
                    let d = &mut self.decks[i];
                    Shared::store(&self.shared[i].duration_ms, audio.duration_ms());
                    if let Some(old) = d.audio.replace(audio) {
                        let _ = self.trash.send(old);
                    }
                    d.position = 0.0;
                    d.playing = false;
                    self.shared[i].loaded.store(true, Ordering::Relaxed);
                }
                Command::Unload(i) => {
                    let d = &mut self.decks[i];
                    if let Some(old) = d.audio.take() {
                        let _ = self.trash.send(old);
                    }
                    d.playing = false;
                    d.position = 0.0;
                    self.shared[i].loaded.store(false, Ordering::Relaxed);
                    Shared::store(&self.shared[i].duration_ms, 0.0);
                }
                Command::Play(i) => self.decks[i].playing = self.decks[i].audio.is_some(),
                Command::Pause(i) => self.decks[i].playing = false,
                Command::Seek(i, ms) => {
                    let d = &mut self.decks[i];
                    if let Some(a) = &d.audio {
                        d.position =
                            (ms / 1000.0 * a.sample_rate as f64).clamp(0.0, a.frames() as f64);
                    }
                }
                Command::Volume(i, v) => self.decks[i].volume = v,
                Command::Rate(i, r) => self.decks[i].rate = r,
                Command::ScratchStart(i) => {
                    let d = &mut self.decks[i];
                    if d.audio.is_some() {
                        d.scratch_target = Some(d.position);
                    }
                }
                Command::ScratchMove(i, ms) => {
                    let d = &mut self.decks[i];
                    if let (Some(a), Some(_)) = (&d.audio, d.scratch_target) {
                        let frames =
                            (ms / 1000.0 * a.sample_rate as f64).clamp(0.0, a.frames() as f64);
                        d.scratch_target = Some(frames);
                    }
                }
                Command::ScratchEnd(i) => self.decks[i].scratch_target = None,
            }
        }
    }

    /// Fill `out` (interleaved, `channels` per frame) with the mix.
    fn render<T: Sample + FromSample<f32>>(&mut self, out: &mut [T], channels: usize) {
        self.apply_commands();
        for frame in out.chunks_mut(channels) {
            let (mut left, mut right) = (0.0f32, 0.0f32);
            for d in self.decks.iter_mut() {
                let Some(audio) = &d.audio else { continue };
                let frames = audio.frames();
                // Scratching: glide towards the hand's position (reaching it
                // in ~15 ms), which plays the audio at the hand's speed and
                // direction; stops when the hand stops.
                let step = if let Some(target) = d.scratch_target {
                    let max = 8.0 * audio.sample_rate as f64 / self.output_rate;
                    ((target - d.position) / (0.015 * self.output_rate)).clamp(-max, max)
                } else if d.playing {
                    audio.sample_rate as f64 / self.output_rate * d.rate
                } else {
                    continue;
                };
                if frames < 2 {
                    continue;
                }
                if d.position >= (frames - 1) as f64 && step >= 0.0 {
                    d.playing = false;
                    continue;
                }
                d.position = d.position.max(0.0);
                // Linear interpolation between neighbouring frames.
                let i = d.position as usize;
                let t = (d.position - i as f64) as f32;
                let s = &audio.samples;
                let l = s[2 * i] as f32 * (1.0 - t) + s[2 * i + 2] as f32 * t;
                let r = s[2 * i + 1] as f32 * (1.0 - t) + s[2 * i + 3] as f32 * t;
                left += l / 32768.0 * d.volume;
                right += r / 32768.0 * d.volume;
                d.position = (d.position + step).clamp(0.0, (frames - 1) as f64);
            }
            let (left, right) = (left.clamp(-1.0, 1.0), right.clamp(-1.0, 1.0));
            for (c, sample) in frame.iter_mut().enumerate() {
                *sample = T::from_sample(match c {
                    0 => left,
                    1 => right,
                    _ => 0.0,
                });
            }
        }
        for (d, s) in self.decks.iter().zip(self.shared.iter()) {
            let ms = d
                .audio
                .as_ref()
                .map(|a| d.position / a.sample_rate as f64 * 1000.0)
                .unwrap_or(0.0);
            Shared::store(&s.position_ms, ms);
            s.playing.store(d.playing, Ordering::Relaxed);
        }
    }
}

fn open_stream(commands: Receiver<Command>, shared: Arc<[Shared; DECKS]>) -> Result<cpal::Stream> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| Error::Unsupported("no audio output device found".into()))?;
    let config = device
        .default_output_config()
        .map_err(|e| Error::Unsupported(format!("audio output: {e}")))?;
    let (trash, trash_rx) = mpsc::channel::<Arc<TrackAudio>>();
    // Frees unloaded tracks (tens of MB) away from the audio thread.
    std::thread::Builder::new()
        .name("krate-audio-free".into())
        .spawn(move || while trash_rx.recv().is_ok() {})?;
    let mixer = Mixer {
        decks: Default::default(),
        output_rate: config.sample_rate() as f64,
        commands,
        shared,
        trash,
    };
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, config.into(), mixer),
        cpal::SampleFormat::I16 => build::<i16>(&device, config.into(), mixer),
        cpal::SampleFormat::I32 => build::<i32>(&device, config.into(), mixer),
        cpal::SampleFormat::U16 => build::<u16>(&device, config.into(), mixer),
        other => Err(Error::Unsupported(format!(
            "audio output format {other} isn't supported"
        ))),
    }?;
    stream
        .play()
        .map_err(|e| Error::Unsupported(format!("audio output: {e}")))?;
    Ok(stream)
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut mixer: Mixer,
) -> Result<cpal::Stream> {
    let channels = config.channels as usize;
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| mixer.render(data, channels),
            |e| eprintln!("audio output error: {e}"),
            None,
        )
        .map_err(|e| Error::Unsupported(format!("audio output: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer_with(audio: TrackAudio) -> (Mixer, Sender<Command>) {
        let (tx, rx) = mpsc::channel();
        let (trash, _trash_rx) = mpsc::channel();
        let mut m = Mixer {
            decks: Default::default(),
            output_rate: 44_100.0,
            commands: rx,
            shared: Arc::new(Default::default()),
            trash,
        };
        tx.send(Command::Load(0, Arc::new(audio))).unwrap();
        m.apply_commands();
        (m, tx)
    }

    fn ramp(frames: usize) -> TrackAudio {
        TrackAudio {
            sample_rate: 44_100,
            samples: (0..frames)
                .flat_map(|i| [(i % 1000) as i16, -((i % 1000) as i16)])
                .collect(),
            detail: Vec::new(),
            bands: Default::default(),
        }
    }

    #[test]
    fn plays_seeks_pauses_and_reports_position() {
        let (mut m, tx) = mixer_with(ramp(44_100));
        let mut out = vec![0.0f32; 2 * 441];
        m.render(&mut out, 2);
        assert!(out.iter().all(|s| *s == 0.0), "silent until play");

        tx.send(Command::Play(0)).unwrap();
        m.render(&mut out, 2);
        assert!((out[2] - 1.0 / 32768.0).abs() < 1e-7);
        assert!((out[3] + 1.0 / 32768.0).abs() < 1e-7);
        let state = |m: &Mixer| Shared::load(&m.shared[0].position_ms);
        assert!((state(&m) - 10.0).abs() < 0.01); // 441 frames = 10 ms

        tx.send(Command::Seek(0, 500.0)).unwrap();
        tx.send(Command::Pause(0)).unwrap();
        m.render(&mut out, 2);
        assert!((state(&m) - 500.0).abs() < 0.01);
        assert!(!m.shared[0].playing.load(Ordering::Relaxed));
    }

    #[test]
    fn rate_changes_speed_and_track_end_stops() {
        let (mut m, tx) = mixer_with(ramp(1000));
        tx.send(Command::Rate(0, 2.0)).unwrap();
        tx.send(Command::Play(0)).unwrap();
        let mut out = vec![0.0f32; 2 * 100];
        m.render(&mut out, 2);
        assert!((m.decks[0].position - 200.0).abs() < 1e-9);
        let mut long = vec![0.0f32; 2 * 1000];
        m.render(&mut long, 2);
        assert!(!m.decks[0].playing, "stops at the end");
    }

    #[test]
    fn scratching_follows_the_hand_both_ways_then_resumes() {
        let (mut m, tx) = mixer_with(ramp(44_100));
        tx.send(Command::Seek(0, 500.0)).unwrap();
        tx.send(Command::Play(0)).unwrap();
        tx.send(Command::ScratchStart(0)).unwrap();
        let mut out = vec![0.0f32; 2 * 4410];
        m.render(&mut out, 2);
        // Hand still: position stays put although the deck is "playing".
        let pos = |m: &Mixer| m.decks[0].position / 44.1;
        assert!((pos(&m) - 500.0).abs() < 1.0);
        // Drag back 100 ms: it gets there (audibly, backwards).
        tx.send(Command::ScratchMove(0, 400.0)).unwrap();
        m.render(&mut out, 2);
        assert!((pos(&m) - 400.0).abs() < 1.0, "{}", pos(&m));
        assert!(out.iter().any(|s| *s != 0.0));
        // Let go: normal playback resumes from there.
        tx.send(Command::ScratchEnd(0)).unwrap();
        m.render(&mut out, 2);
        assert!((pos(&m) - 500.0).abs() < 1.0, "{}", pos(&m));
    }
}
