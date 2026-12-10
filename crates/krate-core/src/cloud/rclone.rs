//! Cloud destinations through the rclone module (a separate program).
//!
//! The signatures here are what the app calls; the bodies are being written.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::store::{Entry, Store};
use crate::{Error, Result};

/// The module's id in the module catalogue.
pub const MODULE_ID: &str = "rclone";

fn todo_error() -> Error {
    Error::Module("rclone support isn't built yet".into())
}

/// The rclone program: the installed module's (or, in debug builds,
/// `KRATE_RCLONE`). None when it isn't installed.
pub fn binary_in(_modules_root: &Path) -> Option<PathBuf> {
    None
}

/// Is `remote` set up in OpenCrate's rclone config file?
pub fn is_connected(_config: &Path, _remote: &str) -> bool {
    false
}

/// Sign in to Dropbox in the browser and save the result as `remote`.
pub fn connect_dropbox(
    _binary: &Path,
    _config: &Path,
    _remote: &str,
    _cancel: &AtomicBool,
) -> Result<()> {
    Err(todo_error())
}

/// Forget the sign-in.
pub fn disconnect(_config: &Path, _remote: &str) -> Result<()> {
    Err(todo_error())
}

pub struct RcloneStore;

impl RcloneStore {
    pub fn new(_binary: &Path, _config: &Path, _remote: &str) -> Result<Self> {
        Err(todo_error())
    }
}

impl Store for RcloneStore {
    fn list(&self, _dir: &str) -> Result<Vec<Entry>> {
        Err(todo_error())
    }
    fn upload(&self, _from: &Path, _to: &str, _cancel: &AtomicBool) -> Result<()> {
        Err(todo_error())
    }
    fn download(&self, _from: &str, _to: &Path, _cancel: &AtomicBool) -> Result<()> {
        Err(todo_error())
    }
    fn delete(&self, _path: &str) -> Result<()> {
        Err(todo_error())
    }
}
