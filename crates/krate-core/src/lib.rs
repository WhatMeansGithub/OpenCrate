//! OpenCrate core: everything that isn't UI.
//!
//! Data flows like this:
//!
//! ```text
//! DJ app library ──parsers──▶ model ──convert──▶ DJ app library
//!                                │                  ▲
//!                             library            backup (always runs first)
//!                       (OpenCrate's own SQLite)
//! ```

pub mod analysis;
pub mod apps;
pub mod audio;
pub mod backup;
pub mod cleanup;
pub mod cloud;
pub mod convert;
pub mod datadir;
pub mod deck;
pub mod diff;
pub mod error;
pub mod hardware;
pub mod health;
pub mod library;
pub mod logging;
pub mod lookup;
pub mod model;
pub mod modules;
pub mod parallel;
pub mod parsers;
pub mod power;
pub mod prefs;
pub mod relocate;
pub mod songs;
pub mod sync;
pub mod usb;
pub mod util;

pub use error::{Error, Result};

/// Version of the core crate, handy for diagnostics and bug reports.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
