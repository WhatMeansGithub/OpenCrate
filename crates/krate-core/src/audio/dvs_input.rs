//! Audio input for DVS: one stream per device, one stereo pair per deck.
//!
//! The input callback runs on a real-time thread: it only converts samples,
//! puts them in a ring per deck and wakes the thread that decodes them. It
//! neither blocks nor allocates.
//!
//! The [`Capture`] has to stay on the thread that opened it (some platforms
//! don't let a stream move between threads).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::Thread;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};

use crate::{Error, Result};

/// Frames a ring holds: more than a second at 48 kHz, so only a thread that
/// has stopped altogether loses any.
const RING_FRAMES: usize = 1 << 16;

/// A queue of stereo frames from one writer to one reader, without locks.
///
/// Rust note: each slot is an atomic number holding both samples' bits, which
/// lets two threads share the ring without `unsafe` code.
pub struct FrameRing {
    slots: Box<[AtomicU64]>,
    /// Frames ever written / read; their difference is what's waiting.
    written: AtomicUsize,
    read: AtomicUsize,
    /// Frames thrown away because the ring was full.
    dropped: AtomicU32,
}

impl FrameRing {
    /// Room for `capacity` frames (rounded up to a power of two).
    pub fn new(capacity: usize) -> FrameRing {
        FrameRing {
            slots: (0..capacity.next_power_of_two())
                .map(|_| AtomicU64::new(0))
                .collect(),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            dropped: AtomicU32::new(0),
        }
    }

    /// The writer's side.
    pub fn push(&self, [left, right]: [f32; 2]) {
        let written = self.written.load(Ordering::Relaxed);
        // `Acquire` pairs with the reader's `Release`: the slot it freed is
        // really free.
        if written.wrapping_sub(self.read.load(Ordering::Acquire)) >= self.slots.len() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let bits = u64::from(left.to_bits()) << 32 | u64::from(right.to_bits());
        self.slots[written & (self.slots.len() - 1)].store(bits, Ordering::Relaxed);
        self.written
            .store(written.wrapping_add(1), Ordering::Release);
    }

    /// The reader's side: move everything waiting to the end of `out`.
    pub fn drain_into(&self, out: &mut Vec<[f32; 2]>) {
        let written = self.written.load(Ordering::Acquire);
        let mut read = self.read.load(Ordering::Relaxed);
        while read != written {
            let bits = self.slots[read & (self.slots.len() - 1)].load(Ordering::Relaxed);
            out.push([
                f32::from_bits((bits >> 32) as u32),
                f32::from_bits(bits as u32),
            ]);
            read = read.wrapping_add(1);
        }
        self.read.store(read, Ordering::Release);
    }

    pub fn dropped(&self) -> u32 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// An audio input the user can choose.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct InputDevice {
    /// Stable id to save in settings.
    pub id: String,
    pub name: String,
    pub is_default: bool,
    /// Input channels (the most any mode of the device has).
    pub channels: u32,
}

/// The audio inputs on this computer. Listing them doesn't open any, so it
/// needs no microphone permission.
pub fn input_devices() -> Vec<InputDevice> {
    let host = cpal::default_host();
    let default_id = host
        .default_input_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string());
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let name = d.description().ok()?.name().to_string();
            let channels = d
                .supported_input_configs()
                .ok()?
                .map(|c| u32::from(c.channels()))
                .max()?;
            Some(InputDevice {
                is_default: Some(&id) == default_id.as_ref(),
                id,
                name,
                channels,
            })
        })
        .collect()
}

/// How the stream is doing.
#[derive(Default)]
struct Health {
    failed: AtomicBool,
    error: Mutex<String>,
}

/// An open input stream. Dropping it closes the input.
pub struct Capture {
    _stream: cpal::Stream,
    health: Arc<Health>,
    pub sample_rate: u32,
    pub channels: u32,
    /// Frames per callback, when OpenCrate could fix it.
    pub buffer: Option<u32>,
    /// One per entry asked for, in order; None when no pair was asked for, or
    /// the device doesn't have those channels.
    pub rings: Vec<Option<Arc<FrameRing>>>,
}

impl Capture {
    /// The error that ended the stream (the device was unplugged, say).
    pub fn error(&self) -> Option<String> {
        if !self.health.failed.load(Ordering::Relaxed) {
            return None;
        }
        self.health.error.lock().ok().map(|e| e.clone())
    }
}

fn input_error(e: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("audio input: {e}"))
}

/// Open the input `device` (an id from [`input_devices`]) and hand out the
/// channel `pairs` (0 = channels 1/2; None = an unused deck, which costs
/// nothing). `wanted_rate` (0 = the device's own)
/// is used when the device can; a `buffer` of 0 leaves the device's own.
/// `wake` is unparked whenever frames arrive.
///
/// There is deliberately no fall back to another device: the built-in
/// microphone is never a timecode input.
pub fn open(
    device: &str,
    pairs: &[Option<u32>],
    wanted_rate: u32,
    buffer: u32,
    wake: Thread,
) -> Result<Capture> {
    let host = cpal::default_host();
    let device = device
        .parse::<cpal::DeviceId>()
        .ok()
        .and_then(|id| host.device_by_id(&id))
        .ok_or_else(|| Error::Unsupported("the audio input isn't connected".into()))?;
    let default = device.default_input_config().map_err(input_error)?;
    // All the device's channels (the pairs are picked out of them), at the
    // wanted rate if there is such a mode.
    let config = Some(wanted_rate)
        .filter(|r| *r > 0 && *r != default.sample_rate())
        .and_then(|rate| {
            device
                .supported_input_configs()
                .ok()?
                .find(|c| {
                    c.channels() == default.channels()
                        && c.sample_format() == default.sample_format()
                        && c.contains_rate(rate)
                })?
                .try_with_sample_rate(rate)
        })
        .unwrap_or(default);
    let channels = config.channels();
    let fits = match config.buffer_size() {
        cpal::SupportedBufferSize::Range { min, max } => (*min..=*max).contains(&buffer),
        cpal::SupportedBufferSize::Unknown => true,
    };
    let rings: Vec<Option<Arc<FrameRing>>> = pairs
        .iter()
        .map(|p| {
            p.is_some_and(|p| 2 * p + 2 <= u32::from(channels))
                .then(|| Arc::new(FrameRing::new(RING_FRAMES)))
        })
        .collect();
    let taps: Vec<(usize, Arc<FrameRing>)> = pairs
        .iter()
        .zip(&rings)
        .filter_map(|(pair, ring)| Some((2 * (*pair)? as usize, ring.clone()?)))
        .collect();
    let health = Arc::new(Health::default());

    // A fixed buffer first (it's what keeps the delay low), else the device's.
    let sizes = [
        (buffer > 0 && fits).then_some(cpal::BufferSize::Fixed(buffer)),
        Some(cpal::BufferSize::Default),
    ];
    let mut failure = None;
    for size in sizes.into_iter().flatten() {
        let mut stream_config = config.config();
        stream_config.buffer_size = size;
        let (taps, wake) = (taps.clone(), wake.clone());
        let build = match config.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>,
            cpal::SampleFormat::I16 => build::<i16>,
            cpal::SampleFormat::I32 => build::<i32>,
            cpal::SampleFormat::U16 => build::<u16>,
            other => return Err(input_error(format!("format {other} isn't supported"))),
        };
        let result = build(&device, stream_config, taps, wake, &health)
            .and_then(|s| s.play().map(|()| s).map_err(input_error));
        match result {
            Ok(stream) => {
                return Ok(Capture {
                    _stream: stream,
                    health,
                    sample_rate: config.sample_rate(),
                    channels: u32::from(channels),
                    buffer: match size {
                        cpal::BufferSize::Fixed(n) => Some(n),
                        cpal::BufferSize::Default => None,
                    },
                    rings,
                });
            }
            Err(e) => failure = Some(e),
        }
    }
    Err(failure.unwrap_or_else(|| input_error("no mode worked")))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    taps: Vec<(usize, Arc<FrameRing>)>,
    wake: Thread,
    health: &Arc<Health>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let health = health.clone();
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                for frame in data.chunks_exact(channels) {
                    for (first, ring) in &taps {
                        ring.push([
                            f32::from_sample(frame[*first]),
                            f32::from_sample(frame[*first + 1]),
                        ]);
                    }
                }
                wake.unpark();
            },
            move |e| {
                if let Ok(mut last) = health.error.lock() {
                    *last = e.to_string();
                }
                health.failed.store(true, Ordering::Relaxed);
            },
            None,
        )
        .map_err(input_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_order_and_counts_what_it_drops() {
        let ring = FrameRing::new(4);
        let mut out = Vec::new();
        for round in 0..3 {
            for i in 0..3 {
                ring.push([i as f32, round as f32]);
            }
            out.clear();
            ring.drain_into(&mut out);
            let want: Vec<[f32; 2]> = (0..3).map(|i| [i as f32, round as f32]).collect();
            assert_eq!(out, want);
        }
        for i in 0..6 {
            ring.push([i as f32, -0.5]);
        }
        assert_eq!(ring.dropped(), 2);
        out.clear();
        ring.drain_into(&mut out);
        assert_eq!(out.len(), 4);
        assert_eq!(out[3], [3.0, -0.5]);
    }

    #[test]
    fn two_threads_lose_nothing() {
        let ring = Arc::new(FrameRing::new(1 << 12));
        let writer = ring.clone();
        let thread = std::thread::spawn(move || {
            for i in 0..2_000 {
                writer.push([i as f32, -(i as f32)]);
            }
        });
        let mut out = Vec::new();
        while out.len() < 2_000 {
            ring.drain_into(&mut out);
        }
        assert!(thread.join().is_ok());
        assert!(
            out.iter()
                .enumerate()
                .all(|(i, f)| *f == [i as f32, -(i as f32)])
        );
    }
}
