use krate_core::library::Library;
use krate_core::model::SourceKind;
use krate_core::parsers::rekordbox_db::{Location, parse};
use krate_core::sync::{LibraryRef, pull_data};
use std::time::Instant;
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let rb = parse(&Location::from_db_path(std::path::Path::new(&p))).unwrap();
    let en = krate_core::parsers::engine_dj::parse(std::path::Path::new("test-libraries/engine"))
        .unwrap();
    let t = Instant::now();
    lib.import(SourceKind::RekordboxDb, "/rb", "Rekordbox", &rb, None)
        .unwrap();
    lib.import(SourceKind::EngineDj, "/en", "Engine DJ", &en, None)
        .unwrap();
    println!("import both: {:?}", t.elapsed());
    for (name, parsed, engine) in [("rb", &rb, false), ("engine", &en, true)] {
        let r = LibraryRef::new(
            if engine { "engine_dj" } else { "rekordbox_db" },
            if engine { "/en" } else { "/rb" },
        );
        let t = Instant::now();
        pull_data::record(&mut lib, &r, parsed).unwrap();
        println!("{name} record: {:?}", t.elapsed());
        let t = Instant::now();
        let c = pull_data::detect(&mut lib, &r, parsed, engine, &Default::default())
            .unwrap()
            .unwrap();
        println!("{name} detect: {:?} ({} changes)", t.elapsed(), c.count());
    }
}
