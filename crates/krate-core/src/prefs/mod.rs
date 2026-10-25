//! Player settings: the preferences a DJ player reads from a USB stick.
//!
//! - Rekordbox sticks hold four small binary files in `PIONEER/`
//!   (`MYSETTING.DAT`, `MYSETTING2.DAT`, `DJMMYSETTING.DAT`,
//!   `DEVSETTING.DAT`), Rekordbox's "My Settings" ([`rekordbox`]).
//! - Engine DJ sticks hold a JSON file, `Engine Library/user.profile`
//!   (Drive Preferences / user profile; [`engine`]).
//!
//! Both are edited as lists of settings with named choices; every write
//! keeps the bytes OpenCrate doesn't understand as they were.

pub mod rekordbox;
mod rekordbox_schema;
