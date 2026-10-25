//! Track analysis: tempo, beatgrid, downbeats and key (ROADMAP M3).
//!
//! For now this holds the benchmark that measures an analyser against a
//! reference library (usually the user's Rekordbox library, a copy in
//! `test-libraries/`): [`bench`]. The analyser itself will be a
//! downloadable module; the benchmark decides which engine it uses and
//! tracks its accuracy as it improves.

pub mod analyse;
pub mod beats;
pub mod bench;
pub mod grid;
pub mod key;
pub mod onsets;
pub mod structure;
