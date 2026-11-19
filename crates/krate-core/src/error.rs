//! One error type for the whole core crate.
//!
//! Functions return `krate_core::Result<T>`, and `?` converts lower-level
//! errors (I/O, SQLite, XML, ...) into `Error` via the `#[from]` variants.
//! Add variants here as modules gain real code.

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("file not found: {}", .0.display())]
    NotFound(PathBuf),

    #[error("unsupported library format: {0}")]
    Unsupported(String),

    /// Something the user typed or chose that can't be used (shown as is).
    #[error("{0}")]
    Invalid(String),

    #[error("XML error: {0}")]
    Xml(#[from] quick_xml::Error),

    #[error("Rekordbox database error: {0}")]
    Rekordbox(#[from] rbox::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("backup failed verification: {0}")]
    BackupVerification(String),

    #[error("the backup is for a different library than the one being written")]
    BackupMismatch,

    #[error("{0} is running; close it before OpenCrate writes to its library")]
    AppRunning(String),

    #[error("tag problem: {0}")]
    Tags(String),

    #[error("artwork problem: {0}")]
    Artwork(String),

    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("module: {0}")]
    Module(String),

    #[error("Rekordbox stick database (export.pdb): {0}")]
    Pdb(String),

    #[error("player settings: {0}")]
    Prefs(String),

    #[error("OpenCrate library database is newer (v{found}) than this app supports (v{supported})")]
    SchemaTooNew { found: i64, supported: i64 },
}

pub type Result<T> = std::result::Result<T, Error>;
