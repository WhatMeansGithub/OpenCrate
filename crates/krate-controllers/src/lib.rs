//! OpenCrate's side of controller support.
//!
//! Controller mappings write named controls (`[Channel1],play`) in a shared
//! [`ControlRegistry`]. [`Adapter`] turns those writes into [`Command`]s
//! (mostly `DeckAction`s, the same ones the window sends) and writes the
//! decks' state back, so the hardware's lights and meters follow.
//!
//! The MIDI itself (finding devices, running mappings) is the vendored
//! `opendj-controllers`, re-exported here.

mod adapter;
mod choice;
mod command;
pub mod learn;
mod mirror;

pub use adapter::Adapter;
pub use choice::{choice_from_text, choice_to_text, choices_from_json, choices_to_json};
pub use command::{Browse, Command};
pub use opendj_control::ControlRegistry;
pub use opendj_controllers::{
    ConnectedController, Controller, Controllers, Mapping, MappingChoice, Port, all_mappings,
    default_mappings_dir, device_key, match_mapping, own, set_mappings_dir,
};
