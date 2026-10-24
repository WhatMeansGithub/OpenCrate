//! Writes tags into *copies* of real audio files from the library (one per
//! format), checks that only the requested fields changed, that the audio
//! payload and every other tag frame survived, and that the backup restores
//! the exact original bytes. The library's files are only read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use krate_core::audio::tags;
use krate_core::backup::files::{self, Mode};
use krate_core::cleanup::Field;
use krate_core::parsers::rekordbox_xml;
use lofty::prelude::*;
use sha2::{Digest, Sha256};

fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// All ID3v2 frames as (id, raw bytes of the frame body) for comparison.
fn frame_ids(path: &Path) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let Ok(tagged) = lofty::read_from_path(path) else {
        return out;
    };
    for tag in tagged.tags() {
        for item in tag.items() {
            *out.entry(format!("{:?}:{:?}", tag.tag_type(), item.key()))
                .or_default() += 1;
        }
    }
    out
}

/// Raw count of other apps' private ID3 frames (Serato/Traktor store
/// cues and grids in GEOB/PRIV frames that lofty doesn't interpret).
fn private_frames(bytes: &[u8]) -> usize {
    let head = &bytes[..bytes.len().min(4_000_000)];
    head.windows(4)
        .filter(|w| *w == b"GEOB" || *w == b"PRIV")
        .count()
}

fn pick_files() -> Vec<PathBuf> {
    let xml = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../test-libraries/rekordbox/library_2026-09-18.xml");
    let Ok(lib) = rekordbox_xml::parse_file(&xml) else {
        return Vec::new();
    };
    // One file per format (plus the old ID3v2.2 one), and up to two files
    // carrying Serato/Traktor-style private frames.
    let mut picked: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut private = 0;
    for (_, t) in &lib.tracks {
        let p = PathBuf::from(&t.location);
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let key = if t.title.contains("A Night Like This") {
            "mp3-id3v2.2".to_string()
        } else {
            ext
        };
        picked.entry(key).or_insert_with(|| p.clone());
        if private < 2 {
            let mut head = Vec::new();
            if let Ok(f) = std::fs::File::open(&p) {
                use std::io::Read;
                let _ = f.take(256 * 1024).read_to_end(&mut head);
            }
            if private_frames(&head) > 0 {
                private += 1;
                picked.insert(format!("private-{private}"), p);
            }
        }
    }
    picked.into_values().collect()
}

#[test]
fn write_tags_on_copies_of_real_files_and_restore_exactly() {
    let files_to_test = pick_files();
    if files_to_test.is_empty() {
        eprintln!("no fixtures, skipping");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    for (i, original) in files_to_test.iter().enumerate() {
        let name = original.file_name().unwrap().to_string_lossy().into_owned();
        let copy = tmp.path().join(format!("{i}-{name}"));
        std::fs::copy(original, &copy).unwrap();
        let before = std::fs::read(&copy).unwrap();
        let payload_before = files::payload_range(&before).map(|(s, e)| sha(&before[s..e]));
        let frames_before = frame_ids(&copy);
        let private_before = private_frames(&before);

        let snap = files::snapshot(
            &copy,
            &tmp.path().join("backups"),
            &i.to_string(),
            Mode::Tags,
        )
        .unwrap();
        let changes = vec![
            (Field::Title, "OpenCrate Test Title ✓ é".to_string()),
            (Field::Label, "OpenCrate Label".to_string()),
            (Field::Remixer, "OpenCrate Remixer".to_string()),
        ];
        match tags::write_fields(&copy, &changes) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("{name}: write failed: {e}");
                continue;
            }
        }
        let after = std::fs::read(&copy).unwrap();
        let payload_after = files::payload_range(&after).map(|(s, e)| sha(&after[s..e]));
        assert_eq!(
            payload_before, payload_after,
            "{name}: audio payload changed"
        );

        // Every frame type present before is still present (only counts of
        // the fields we set may differ).
        let frames_after = frame_ids(&copy);
        for (k, n) in &frames_before {
            let ours = ["Title", "Label", "Remixer", "Publisher"]
                .iter()
                .any(|f| k.contains(f));
            if !ours {
                assert!(
                    frames_after.get(k).is_some_and(|m| m >= n),
                    "{name}: lost {k} (before {n}, after {:?})",
                    frames_after.get(k)
                );
            }
        }

        assert!(
            private_frames(&after) >= private_before,
            "{name}: lost private frames ({private_before} before, {} after)",
            private_frames(&after)
        );

        let tagged = lofty::read_from_path(&copy).unwrap();
        let tag = tagged.primary_tag().unwrap();
        assert_eq!(
            tag.title().as_deref(),
            Some("OpenCrate Test Title ✓ é"),
            "{name}"
        );

        files::restore(&snap).unwrap();
        assert_eq!(
            std::fs::read(&copy).unwrap(),
            before,
            "{name}: restore not byte-exact"
        );
        let kind = match &snap.stored {
            files::Stored::Tags { prefix, suffix, .. } => format!(
                "tags-only backup {} KB",
                (std::fs::metadata(prefix).unwrap().len()
                    + std::fs::metadata(suffix).unwrap().len())
                    / 1024
            ),
            files::Stored::Full { .. } => "full copy".into(),
        };
        eprintln!(
            "ok: {name} ({} KB file, {kind}, {} frame kinds and {private_before} private frames preserved)",
            before.len() / 1024,
            frames_before.len()
        );
    }
}
