fn main() {
    let p = std::env::args().nth(1).unwrap();
    let t = std::time::Instant::now();
    let l = krate_core::parsers::engine_dj::parse(std::path::Path::new(&p)).unwrap();
    println!("{} tracks, {:?}", l.tracks.len(), t.elapsed());
}
