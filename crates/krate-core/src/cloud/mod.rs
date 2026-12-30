//! Cloud and multi-computer sync (docs/design/cloud-sync.md).
//!
//! Everything works through [`store::Store`], so a synced folder and rclone
//! look the same to the rest of the code.

pub mod backup;
pub mod matching;
pub mod merge;
pub(crate) mod music;
pub mod paths;
pub mod rclone;
pub mod services;
pub mod snapshot;
pub mod store;
pub mod transfer;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The folder OpenCrate makes inside the chosen destination.
pub const ROOT: &str = "OpenCrate";

/// Where the user keeps their cloud copies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Destination {
    /// A folder on disk that something else syncs (or a network share).
    Folder { path: PathBuf },
    /// A remote in OpenCrate's own rclone config, e.g. `dropbox`.
    Rclone { remote: String },
}
