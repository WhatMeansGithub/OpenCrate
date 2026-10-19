//! Krate's features, one file each (the UI side lives in
//! `src/lib/features/<name>/`). A feature registers its commands in
//! `lib.rs`; optional ones sit behind a Cargo feature of the same name, so
//! a build can leave them out. `registry` describes them for the UI
//! (Settings → Features).

pub mod app;
pub mod backups;
pub mod library;
#[cfg(feature = "player")]
pub mod player;
pub mod settings;
#[cfg(feature = "sync")]
pub mod sync;
#[cfg(feature = "tidy")]
pub mod tidy;
#[cfg(feature = "usb")]
pub mod usb;
