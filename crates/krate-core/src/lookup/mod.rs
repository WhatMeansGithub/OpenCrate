//! Online lookup of missing artwork (and later tags).
//!
//! This module is pure logic: it builds search queries from a track's tags
//! (reusing Tidy's text cleaning, so "01 - Artist - Title [www.site.com]"
//! searches as "Artist" / "Title") and scores how well a result matches.
//! The network calls live in `src-tauri`; nothing here touches the network
//! or any file.

pub mod cache;
pub mod local;
pub mod matching;
pub mod query;
pub mod tags;

pub use matching::{Candidate, Confidence, judge, same_album};
pub use query::{Query, build};
