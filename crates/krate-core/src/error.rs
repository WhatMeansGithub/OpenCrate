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
}

pub type Result<T> = std::result::Result<T, Error>;
