//! Backs up the copy of a real Engine Library in `test-libraries/engine/`
//! into a temp folder. Skipped when absent.

use std::path::PathBuf;

use krate_core::backup::{self, Target};

#[test]
fn backs_up_real_engine_library() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-libraries/engine");
    if !dir.join("Database2/m.db").is_file() {
        eprintln!("no Engine fixture, skipping");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let target = Target::EngineDj {
        library_dir: dir.clone(),
    };
    let proof = backup::create(&target, tmp.path(), "fixture test").unwrap();
    let info = &backup::list(tmp.path()).unwrap()[0];
    // All seven Engine databases, each integrity-checked.
    assert!(info.manifest.files.len() >= 7, "{:?}", info.manifest.files);
    for f in &info.manifest.files {
        assert_eq!(
            std::fs::read(proof.dir().join(&f.path)).unwrap(),
            std::fs::read(dir.join(&f.path)).unwrap()
        );
    }
}
