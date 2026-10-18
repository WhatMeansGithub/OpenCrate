//! Backups of DJ app libraries, taken automatically before any write.
//!
//! Planned API shape: a function that copies the target library into a
//! timestamped folder, verifies the copy, and returns a proof-of-backup
//! value that writers in `convert` require as an argument - so writing
//! without a backup won't even compile.
