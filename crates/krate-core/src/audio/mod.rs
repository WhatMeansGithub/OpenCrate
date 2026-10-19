//! Audio: waveform generation and file conversion.

pub mod artwork;
#[cfg(feature = "player")]
pub mod decode;
#[cfg(feature = "player")]
pub mod engine;
#[cfg(feature = "player")]
pub mod eq;
pub mod ffmpeg;
pub mod mp3;
pub mod tags;
pub mod waveform;
