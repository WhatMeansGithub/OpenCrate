//! OpenCrate's features, one file each (the UI side lives in
//! `src/lib/features/<name>/`). A feature registers its commands in
//! `lib.rs`. Features don't use each other's code, so one can be changed
//! or removed on its own. (Big optional parts will be downloadable
//! modules - see ROADMAP M2.)

pub mod analysis;
pub mod app;
pub mod artwork;
pub mod backups;
pub mod cloud;
pub mod controllers;
pub mod convert;
pub mod dvs;
pub mod edit;
pub mod folders;
pub mod library;
pub mod modules;
pub mod mytags;
pub mod player;
pub mod prefs;
pub mod relocate;
pub mod remote;
pub mod settings;
pub mod smart;
pub mod sync;
pub mod tags;
pub mod tidy;
pub mod usb;
pub mod versions;
