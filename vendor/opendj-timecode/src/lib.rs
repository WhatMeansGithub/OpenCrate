//! Timecode vinyl and CD decoding for DVS (digital vinyl systems).
//!
//! A control record or CD plays a stereo tone instead of music. This crate
//! decodes that tone into the record's speed, direction and absolute
//! position, so a deck can follow the turntable or CD player.
//!
//! It is a Rust port of the timecoder from xwax, as Mixxx ships and extends
//! it in `lib/xwax` (Mixxx commit 3eb7d1e): the 14 timecode
//! formats, the shift-register lookup, the rumble, derivative and
//! Savitzky-Golay filters, phase-difference speed detection, xwax's
//! alpha-beta and Mixxx's two-mode Kalman speed filters, and Mixxx's Traktor
//! Scratch MK2 decoder. The port keeps the C code's integer arithmetic, so it
//! decodes as Mixxx does; `oracle/` checks it against the C code.
//!
//! ```
//! use std::sync::Arc;
//! use opendj_timecode::{Decoder, Format, Generator, Lookup, Settings};
//!
//! // Build the lookup table once per format, away from the audio thread.
//! let lookup = Arc::new(Lookup::build(Format::SeratoA));
//! let mut decoder = Decoder::new(lookup.clone(), Settings::new(48_000));
//!
//! // A test signal one minute into the record, playing at +8 %.
//! let mut tone = Generator::new(lookup, 48_000);
//! tone.set_position_ms(60_000.0);
//! let mut block = vec![0.0f32; 2 * 48_000];
//! tone.render(1.08, &mut block);
//!
//! decoder.submit_f32(&block);
//! assert!((decoder.pitch() - 1.08).abs() < 0.01);
//! let position = decoder.position().expect("position");
//! assert!((position.ms - 61_080).abs() < 50);
//! ```
//!
//! # Licence
//!
//! xwax is Copyright (C) Mark Hills and licensed under the GNU General
//! Public License, version 3 only. Mixxx's additions to it (the filters,
//! Kalman filter, MK2 decoder and matrix maths) are Copyright (C) the Mixxx
//! Development Team. This crate is a derivative work and is licensed under
//! the GNU General Public License, version 3 only.

mod decoder;
mod filters;
mod format;
mod generator;
mod lut;
mod pitch;

pub use decoder::{Decoder, Position, RecordSpeed, Settings, SpeedFilter};
pub use format::Format;
pub use generator::Generator;
pub use lut::Lookup;
