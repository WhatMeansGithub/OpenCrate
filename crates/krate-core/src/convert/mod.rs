//! Writers: `model` → DJ app library, plus the mapping rules between apps
//! (cue colours, hot-cue slots, loop limits, beatgrid representation).
//!
//! Every writer MUST obtain a backup via `crate::backup` before touching a
//! DJ app's files, and should write to a temp file then atomically rename.
