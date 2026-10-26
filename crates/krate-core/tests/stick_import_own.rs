//! Importing a real stick's playlists into OpenCrate's own library: the
//! plan brings in the stick's tracks and they're known as device-only
//! files. Uses a copy of a real stick's databases
//! (`test-libraries/usb-teile`) made into a scratch stick; with
//! `KRATE_STICK=<root of a plugged-in stick>` it reads that stick instead
//! and also copies two of its tracks (into a temporary folder):
//! `cargo test -p krate-core --test stick_import_own -- --ignored`.

use std::path::PathBuf;

use krate_core::audio::import;
use krate_core::convert::{PathEdit, stick};
use krate_core::library::Library;
use krate_core::model::SourceKind;
use krate_core::parsers;

#[test]
#[ignore]
fn a_real_stick_imports_into_the_own_library() {
    let scratch = tempfile::tempdir().unwrap();
    let real = std::env::var_os("KRATE_STICK").map(PathBuf::from);
    let root = match &real {
        Some(r) => r.clone(),
        None => {
            let fixture =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/usb-teile");
            if !fixture.join("export.pdb").is_file() {
                eprintln!("no fixture, skipping");
                return;
            }
            let dir = scratch.path().join("PIONEER/rekordbox");
            std::fs::create_dir_all(&dir).unwrap();
            for f in ["export.pdb", "exportExt.pdb", "exportLibrary.db"] {
                std::fs::copy(fixture.join(f), dir.join(f)).unwrap();
            }
            scratch.path().to_path_buf()
        }
    };
    let from = parsers::parse_source(SourceKind::RekordboxUsb, &root).unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    lib.import(
        SourceKind::RekordboxUsb,
        &root.to_string_lossy(),
        "stick",
        &from,
        None,
    )
    .unwrap();
    let own = lib.own_parsed().unwrap();
    assert!(own.tracks.is_empty());

    let names: Vec<String> = parsers::outline_sized(&from)
        .into_iter()
        .flat_map(|o| {
            fn walk(o: &krate_core::parsers::PlaylistOutline, out: &mut Vec<String>, at: &str) {
                let path = if at.is_empty() {
                    o.name.clone()
                } else {
                    format!("{at} / {}", o.name)
                };
                if o.children.is_empty() && !o.is_folder {
                    out.push(path);
                } else {
                    for c in &o.children {
                        walk(c, out, &path);
                    }
                }
            }
            let mut v = Vec::new();
            walk(&o, &mut v, "");
            v
        })
        .take(3)
        .collect();
    assert!(!names.is_empty(), "the stick has playlists");
    let plan = stick::import_plan(&from, &own, &names, true).unwrap();
    let locations: Vec<String> = plan
        .edits
        .iter()
        .filter_map(|e| match e {
            PathEdit::AddTracks { locations, .. } => Some(locations.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!locations.is_empty());
    // Every one is a file only the stick has.
    let device_only = lib.device_only_locations(&locations).unwrap();
    assert_eq!(device_only.len(), locations.len(), "all are stick files");
    // Copy two of them and read them back as tracks (needs the audio).
    let dir = tempfile::tempdir().unwrap();
    for l in device_only
        .iter()
        .filter(|l| std::path::Path::new(l).is_file())
        .take(2)
    {
        let to = import::copy_into(std::path::Path::new(l), dir.path()).unwrap();
        let t = import::read_track(&to);
        assert_eq!(
            std::fs::metadata(&to).unwrap().len(),
            std::fs::metadata(l).unwrap().len()
        );
        assert!(!t.title.is_empty(), "{l}");
    }
}
