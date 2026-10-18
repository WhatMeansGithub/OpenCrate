//! The unified library model: Krate's app-neutral view of a DJ library.
//!
//! Every parser produces these types and every writer consumes them, so
//! converting Rekordbox → Engine DJ is "parse into model, write from model".
//!
//! Planned types: `Track`, `Playlist` (and folders), `CuePoint`, `Loop`,
//! `BeatGrid`. Positions are stored in milliseconds (f64) in the model;
//! each app's quirks (Rekordbox seconds, Engine sample offsets) are
//! handled at the parser/writer boundary, never here.
