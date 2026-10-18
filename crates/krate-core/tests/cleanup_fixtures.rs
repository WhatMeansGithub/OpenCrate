//! Runs every Smart Fix over the real Rekordbox library copy and prints a
//! few examples per fix, so false positives are easy to spot. Read-only.

use std::path::PathBuf;

use krate_core::cleanup::{self, Fix};
use krate_core::parsers::rekordbox_xml;

#[test]
fn smart_fixes_on_real_library() {
    let xml = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../test-libraries/rekordbox/library_2026-09-18.xml");
    if !xml.is_file() {
        return;
    }
    let lib = rekordbox_xml::parse_file(&xml).unwrap();
    let fixes = [
        Fix::FixCasing,
        Fix::ReplaceWithSpace { chars: vec!['_'] },
        Fix::FixEncoded,
        Fix::ExtractArtist,
        Fix::ExtractRemixer,
        Fix::RemoveGarbage,
        Fix::RemovePromo,
        Fix::RemoveNumberPrefix,
        Fix::RemoveUrls {
            whole_comment: false,
        },
        Fix::AddMixParentheses,
        Fix::TidySpacing,
    ];
    for fix in &fixes {
        let found = cleanup::scan(fix, &lib);
        eprintln!("{fix:?}: {} tracks", found.len());
        for f in found.iter().take(4) {
            for c in &f.changes {
                eprintln!("    {:?}: {:?} -> {:?}", c.field, c.before, c.after);
            }
        }
    }
    eprintln!(
        "genres: {}",
        cleanup::values(cleanup::Field::Genre, &lib).len()
    );
}
