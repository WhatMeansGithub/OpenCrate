//! How many tracks without an embedded cover could be filled from local
//! sources (album folder, other tracks of the album, Rekordbox, Engine DJ)?
//! (developer tool, not shipped; READ-ONLY, changes nothing)
//!
//! ```sh
//! cargo run --release -p krate-core --example local_art_probe
//! ```
//! Uses the Rekordbox and Engine DJ libraries detected on this computer.

use std::collections::BTreeMap;
use std::path::Path;

use krate_core::audio::artwork;
use krate_core::lookup::local::{self, EngineArtIndex, RekordboxArtIndex};
use krate_core::parsers::{self, SourceSpec};

fn main() -> krate_core::Result<()> {
    let library = parsers::load(&SourceSpec::RekordboxDb { path: None })?;
    let rekordbox = parsers::rekordbox_db::detect().and_then(|l| {
        let share = l.db_path.parent()?.join("share");
        RekordboxArtIndex::load(&l.db_path, &share).ok()
    });
    let engine = parsers::engine_dj::detect().and_then(|d| EngineArtIndex::load(&d).ok());
    println!(
        "Rekordbox index: {}, Engine index: {}",
        rekordbox.is_some(),
        engine.is_some()
    );
    let (mut checked, mut no_art, mut filled) = (0, 0, 0);
    let mut by_source: BTreeMap<String, usize> = BTreeMap::new();
    for (_, t) in &library.tracks {
        if !Path::new(&t.location).is_file() {
            continue;
        }
        checked += 1;
        if artwork::embedded(Path::new(&t.location)).is_some() {
            continue;
        }
        no_art += 1;
        let found = local::find_local(
            Path::new(&t.location),
            &t.album,
            rekordbox.as_ref(),
            engine.as_ref(),
        );
        if let Some(best) = found.first() {
            filled += 1;
            *by_source
                .entry(format!(
                    "{} ({:?}{})",
                    best.source,
                    best.confidence,
                    if best.low_resolution { ", low res" } else { "" }
                ))
                .or_default() += 1;
        }
    }
    println!(
        "{checked} files checked, {no_art} without an embedded cover, {filled} could be filled locally"
    );
    for (k, v) in by_source {
        println!("  {v:>4}  best source: {k}");
    }
    Ok(())
}
