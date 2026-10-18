//! IPC commands, callable from TypeScript via `invoke("name", args)`.
//! Each one should do little more than call into `krate-core` and convert
//! the result into something serialisable.

/// Returns the core crate version (proves the shell ↔ core wiring works).
#[tauri::command]
pub fn core_version() -> &'static str {
    krate_core::VERSION
}
