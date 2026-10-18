//! Health check over the real Rekordbox library copy's tracks (the audio
//! files are read, never written). Prints issue counts and examples.

use std::path::PathBuf;

use krate_core::health;
use krate_core::parsers::rekordbox_xml;

#[test]
fn health_on_real_library() {
    let xml = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../test-libraries/rekordbox/library_2026-09-18.xml");
    if !xml.is_file() {
        return;
    }
    let lib = rekordbox_xml::parse_file(&xml).unwrap();
    let start = std::time::Instant::now();
    let report = health::check(&lib, |_, _| {});
    eprintln!(
        "scanned {} tracks in {:?}; {} with issues",
        report.scanned,
        start.elapsed(),
        report.tracks.len()
    );
    for (kind, n) in &report.counts {
        let example = report
            .tracks
            .iter()
            .flat_map(|t| t.issues.iter().map(move |i| (t, i)))
            .find(|(_, i)| i.kind == *kind);
        eprintln!(
            "  {kind:?}: {n}   e.g. {}",
            example
                .map(|(t, i)| format!("{} — {}", t.display, i.detail))
                .unwrap_or_default()
        );
    }
}
