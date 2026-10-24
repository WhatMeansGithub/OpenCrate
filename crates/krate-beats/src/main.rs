//! OpenCrate's beat analysis module: runs the Beat This! model.
//!
//! ```text
//! krate-beats [--model <file.onnx>]      (default: beat_this.onnx next to this program)
//! ```
//!
//! Protocol (all little-endian), one request after another until stdin
//! closes: `u32` frame count n (1..=1500), then n × 128 `f32` (a log-mel
//! spectrogram chunk, see krate-core's `analysis::beats`). Reply: n `f32`
//! beat logits, then n `f32` downbeat logits. The model is loaded once.
//! On an error, a message goes to stderr and the program exits with 1.

use std::io::{BufReader, BufWriter, Read, Write};
use std::path::PathBuf;

use tract_onnx::prelude::*;

const N_MELS: usize = 128;
const CHUNK: usize = 1500;

fn model_path() -> PathBuf {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--model")
        && let Some(p) = args.get(i + 1)
    {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("beat_this.onnx")))
        .unwrap_or_else(|| PathBuf::from("beat_this.onnx"))
}

fn serve() -> TractResult<()> {
    let model = tract_onnx::onnx()
        .model_for_path(model_path())?
        .with_input_fact(0, f32::fact([1, CHUNK, N_MELS]).into())?
        .into_optimized()?
        .into_runnable()?;
    let mut input = BufReader::new(std::io::stdin().lock());
    let mut output = BufWriter::new(std::io::stdout().lock());
    let mut header = [0u8; 4];
    let mut bytes = vec![0u8; CHUNK * N_MELS * 4];
    loop {
        match input.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e.into()),
        }
        let n = u32::from_le_bytes(header) as usize;
        if n == 0 || n > CHUNK {
            let msg = format!("frame count {n} not in 1..={CHUNK}");
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, msg).into());
        }
        input.read_exact(&mut bytes[..n * N_MELS * 4])?;
        // Shorter chunks are zero-padded to the model's fixed length.
        let chunk: Tensor =
            tract_ndarray::Array3::from_shape_fn((1, CHUNK, N_MELS), |(_, t, m)| {
                if t < n {
                    let i = (t * N_MELS + m) * 4;
                    f32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]])
                } else {
                    0.0
                }
            })
            .into();
        let result = model.run(tvec!(chunk.into()))?;
        for out in &result[..2] {
            let view = out.to_plain_array_view::<f32>()?;
            for t in 0..n {
                output.write_all(&view[[0, t]].to_le_bytes())?;
            }
        }
        output.flush()?;
    }
}

fn main() {
    if let Err(e) = serve() {
        eprintln!("krate-beats: {e}");
        std::process::exit(1);
    }
}
