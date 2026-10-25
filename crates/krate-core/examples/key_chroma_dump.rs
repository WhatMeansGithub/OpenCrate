//! Developer tool: write every reference track's per-frame chromagram
//! (f32, 72 values per frame) to <dir>/<n>.bin plus <dir>/index.jsonl, so
//! key classifiers can be tried offline.
//!   key_chroma_dump <reference.jsonl> <dir>
use std::io::Write;
use std::sync::Mutex;

fn main() -> krate_core::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let reference = krate_core::analysis::bench::read_jsonl(std::io::BufReader::new(
        std::fs::File::open(&args[1])?,
    ))?;
    let dir = std::path::PathBuf::from(&args[2]);
    std::fs::create_dir_all(&dir)?;
    let todo: Vec<_> = reference
        .iter()
        .enumerate()
        .filter(|(_, a)| a.key.is_some())
        .collect();
    let next = Mutex::new(0usize);
    let index = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..5 {
            s.spawn(|| {
                loop {
                    let i = {
                        let mut n = next.lock().expect("lock");
                        *n += 1;
                        *n - 1
                    };
                    let Some((n, a)) = todo.get(i) else { break };
                    let Ok(audio) =
                        krate_core::audio::decode::decode(std::path::Path::new(&a.location))
                    else {
                        continue;
                    };
                    let Some(frames) = krate_core::analysis::key::chroma_frames_of(
                        &audio.samples,
                        audio.sample_rate,
                    ) else {
                        continue;
                    };
                    let mut bytes = Vec::new();
                    for f in &frames {
                        for v in f {
                            bytes.extend((*v as f32).to_le_bytes());
                        }
                    }
                    std::fs::write(dir.join(format!("{n}.bin")), bytes).expect("write");
                    index.lock().expect("lock").push(format!(
                        "{{\"n\":{n},\"location\":{:?},\"key\":{:?}}}",
                        a.location,
                        a.key.as_deref().unwrap_or("")
                    ));
                }
            });
        }
    });
    let mut f = std::fs::File::create(dir.join("index.jsonl"))?;
    for l in index.into_inner().expect("lock") {
        writeln!(f, "{l}")?;
    }
    Ok(())
}
