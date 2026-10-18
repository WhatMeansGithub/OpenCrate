//! Decoders for the binary blobs in Engine DJ's `PerformanceData` table.
//!
//! Most blobs are compressed with Qt's `qCompress`: a 4-byte big-endian
//! uncompressed length followed by a zlib stream. `loops` is stored raw.
//! Byte order is mixed (big-endian headers, little-endian beatgrid
//! markers and loops) - that's how Engine writes them. Layouts follow the
//! open-source libdjinterop project, verified against a real library.
//!
//! All positions are in samples; the caller converts with the sample rate.

use std::io::Read;

use crate::{Error, Result};

/// A cursor over a byte slice with typed big/little-endian reads. Every
/// read is bounds-checked and returns an error instead of panicking on a
/// truncated blob.
struct Reader<'a> {
    // `'a` is a lifetime: it says this struct borrows a byte slice that
    // must outlive it, so the compiler can prove we never read freed memory.
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let end = self.pos + N;
        let bytes = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| Error::Unsupported("truncated Engine DJ performance data".into()))?;
        self.pos = end;
        // `try_into` converts the slice into a fixed-size array; it can't
        // fail here because the slice is exactly N long.
        Ok(bytes.try_into().expect("slice has length N"))
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos + n;
        let bytes = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| Error::Unsupported("truncated Engine DJ performance data".into()))?;
        self.pos = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take::<1>()?[0])
    }
    fn i32_le(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take()?))
    }
    fn i64_be(&mut self) -> Result<i64> {
        Ok(i64::from_be_bytes(self.take()?))
    }
    fn i64_le(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.take()?))
    }
    fn f64_be(&mut self) -> Result<f64> {
        Ok(f64::from_be_bytes(self.take()?))
    }
    fn f64_le(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take()?))
    }
    fn label(&mut self) -> Result<String> {
        let len = self.u8()? as usize;
        Ok(String::from_utf8_lossy(self.bytes(len)?).into_owned())
    }
    /// A count prefix, rejecting absurd values from corrupt data.
    fn count(&mut self, value: i64) -> Result<usize> {
        usize::try_from(value)
            .ok()
            .filter(|n| *n <= 10_000)
            .ok_or_else(|| Error::Unsupported(format!("bad item count {value} in Engine DJ data")))
    }
}

/// Undo `qCompress`. Empty input means "no data".
pub fn uncompress(blob: &[u8]) -> Result<Vec<u8>> {
    if blob.len() <= 4 {
        return Ok(Vec::new());
    }
    let expected = u32::from_be_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
    let mut out = Vec::with_capacity(expected.min(16 * 1024 * 1024));
    flate2::read::ZlibDecoder::new(&blob[4..]).read_to_end(&mut out)?;
    Ok(out)
}

/// `trackData`: the track's sample rate is all we need from it.
pub fn sample_rate(track_data: &[u8]) -> Result<Option<f64>> {
    if track_data.is_empty() {
        return Ok(None);
    }
    let rate = Reader::new(track_data).f64_be()?;
    Ok((rate > 0.0).then_some(rate))
}

#[derive(Debug, Clone, PartialEq)]
pub struct GridMarker {
    pub sample_offset: f64,
    /// Beat index relative to the track's first downbeat (can be negative).
    pub beat_number: i64,
    /// Beats until the next marker.
    pub beats_to_next: i32,
}

/// `beatData`: returns the user-adjusted grid (what Engine plays with).
pub fn beat_grid(beat_data: &[u8]) -> Result<Vec<GridMarker>> {
    if beat_data.is_empty() {
        return Ok(Vec::new());
    }
    let mut r = Reader::new(beat_data);
    let _sample_rate = r.f64_be()?;
    let _sample_count = r.f64_be()?;
    let _is_set = r.u8()?;
    let _default = read_markers(&mut r)?;
    read_markers(&mut r)
}

fn read_markers(r: &mut Reader) -> Result<Vec<GridMarker>> {
    let n = r.i64_be()?;
    let n = r.count(n)?;
    let mut markers = Vec::with_capacity(n);
    for _ in 0..n {
        let sample_offset = r.f64_le()?;
        let beat_number = r.i64_le()?;
        let beats_to_next = r.i32_le()?;
        let _unknown = r.i32_le()?;
        markers.push(GridMarker {
            sample_offset,
            beat_number,
            beats_to_next,
        });
    }
    Ok(markers)
}

#[derive(Debug, Clone, PartialEq)]
pub struct HotCue {
    pub slot: u8,
    pub label: String,
    pub sample_offset: f64,
    /// (r, g, b); Engine stores ARGB but alpha is always opaque.
    pub color: (u8, u8, u8),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuickCues {
    pub hot_cues: Vec<HotCue>,
    /// The main CUE point, if the user moved it from the default.
    pub main_cue: Option<f64>,
}

/// `quickCues`: up to 8 hot cues (unset slots have offset -1) and the main cue.
pub fn quick_cues(data: &[u8]) -> Result<QuickCues> {
    if data.is_empty() {
        return Ok(QuickCues::default());
    }
    let mut r = Reader::new(data);
    let n = r.i64_be()?;
    let n = r.count(n)?;
    let mut hot_cues = Vec::new();
    for slot in 0..n {
        let label = r.label()?;
        let sample_offset = r.f64_be()?;
        let [_a, red, green, blue] = r.take::<4>()?;
        if sample_offset >= 0.0 {
            hot_cues.push(HotCue {
                slot: slot as u8,
                label,
                sample_offset,
                color: (red, green, blue),
            });
        }
    }
    let adjusted_main = r.f64_be()?;
    let is_adjusted = r.u8()? != 0;
    Ok(QuickCues {
        hot_cues,
        main_cue: (is_adjusted && adjusted_main >= 0.0).then_some(adjusted_main),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct SavedLoop {
    pub slot: u8,
    pub label: String,
    pub start: f64,
    pub end: f64,
    pub color: (u8, u8, u8),
}

/// `loops` (uncompressed): up to 8 loop slots; unset ones are skipped.
pub fn loops(data: &[u8]) -> Result<Vec<SavedLoop>> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let mut r = Reader::new(data);
    let n = r.i64_le()?;
    let n = r.count(n)?;
    let mut out = Vec::new();
    for slot in 0..n {
        let label = r.label()?;
        let start = r.f64_le()?;
        let end = r.f64_le()?;
        let start_set = r.u8()? != 0;
        let end_set = r.u8()? != 0;
        let [_a, red, green, blue] = r.take::<4>()?;
        if start_set && end_set && end > start {
            out.push(SavedLoop {
                slot: slot as u8,
                label,
                start,
                end,
                color: (red, green, blue),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q_compress(raw: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(raw).unwrap();
        let mut out = (raw.len() as u32).to_be_bytes().to_vec();
        out.extend(enc.finish().unwrap());
        out
    }

    #[test]
    fn uncompress_roundtrip_and_empty() {
        assert_eq!(uncompress(&q_compress(b"hello")).unwrap(), b"hello");
        assert!(uncompress(&[]).unwrap().is_empty());
    }

    #[test]
    fn decodes_quick_cues() {
        let mut raw = 2i64.to_be_bytes().to_vec();
        // Slot 0: "Drop" at 44100 samples, green.
        raw.push(4);
        raw.extend(b"Drop");
        raw.extend(44100.0f64.to_be_bytes());
        raw.extend([255, 40, 226, 20]);
        // Slot 1: unset.
        raw.push(0);
        raw.extend((-1.0f64).to_be_bytes());
        raw.extend([255, 0, 0, 0]);
        raw.extend(1000.0f64.to_be_bytes());
        raw.push(1);
        raw.extend(0.0f64.to_be_bytes());

        let cues = quick_cues(&raw).unwrap();
        assert_eq!(cues.hot_cues.len(), 1);
        assert_eq!(cues.hot_cues[0].label, "Drop");
        assert_eq!(cues.hot_cues[0].color, (40, 226, 20));
        assert_eq!(cues.main_cue, Some(1000.0));
    }

    #[test]
    fn truncated_data_is_an_error_not_a_panic() {
        assert!(quick_cues(&[0, 0, 0, 0, 0, 0, 0, 3, 5]).is_err());
        assert!(loops(&[1]).is_err());
    }
}
