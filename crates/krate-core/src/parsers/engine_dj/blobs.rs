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
    /// Always 0 in observed data; preserved on round-trips.
    pub unknown: i32,
}

/// Everything in a `beatData` blob.
#[derive(Debug, Clone, PartialEq)]
pub struct BeatData {
    pub sample_rate: f64,
    /// Track length in whole seconds × sample rate.
    pub sample_count: f64,
    pub is_set: u8,
    pub default_grid: Vec<GridMarker>,
    pub adjusted_grid: Vec<GridMarker>,
    /// Flag after the grids: 3 on grids Engine imported from Rekordbox,
    /// 0 on grids it analysed itself. Followed by 8 zero bytes.
    pub source_flag: u8,
}

/// `beatData`: returns the user-adjusted grid (what Engine plays with).
pub fn beat_grid(beat_data: &[u8]) -> Result<Vec<GridMarker>> {
    Ok(beat_data_full(beat_data)?
        .map(|b| b.adjusted_grid)
        .unwrap_or_default())
}

pub fn beat_data_full(beat_data: &[u8]) -> Result<Option<BeatData>> {
    if beat_data.is_empty() {
        return Ok(None);
    }
    let mut r = Reader::new(beat_data);
    let sample_rate = r.f64_be()?;
    let sample_count = r.f64_be()?;
    let is_set = r.u8()?;
    let default_grid = read_markers(&mut r)?;
    let adjusted_grid = read_markers(&mut r)?;
    let source_flag = r.u8().unwrap_or(0);
    Ok(Some(BeatData {
        sample_rate,
        sample_count,
        is_set,
        default_grid,
        adjusted_grid,
        source_flag,
    }))
}

fn read_markers(r: &mut Reader) -> Result<Vec<GridMarker>> {
    let n = r.i64_be()?;
    let n = r.count(n)?;
    let mut markers = Vec::with_capacity(n);
    for _ in 0..n {
        let sample_offset = r.f64_le()?;
        let beat_number = r.i64_le()?;
        let beats_to_next = r.i32_le()?;
        let unknown = r.i32_le()?;
        markers.push(GridMarker {
            sample_offset,
            beat_number,
            beats_to_next,
            unknown,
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
    /// Raw main-cue fields, kept so a blob can be re-encoded unchanged.
    pub raw_main: RawMainCue,
    /// Number of slots in the blob (8 in practice).
    pub slot_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RawMainCue {
    pub adjusted: f64,
    pub is_adjusted: u8,
    pub default: f64,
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
    let raw_main = RawMainCue {
        adjusted: r.f64_be()?,
        is_adjusted: r.u8()?,
        default: r.f64_be()?,
    };
    Ok(QuickCues {
        hot_cues,
        main_cue: (raw_main.is_adjusted != 0 && raw_main.adjusted >= 0.0)
            .then_some(raw_main.adjusted),
        raw_main,
        slot_count: n,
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

// ---- Encoders: the exact inverse of the decoders above. ----

/// Qt `qCompress`: big-endian uncompressed length + zlib stream.
pub fn compress(raw: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(raw)?;
    let mut out = (raw.len() as u32).to_be_bytes().to_vec();
    out.extend(enc.finish()?);
    Ok(out)
}

/// `trackData` (uncompressed): sample rate, sample count, key, 48 zero
/// bytes - the 68-byte layout Engine DJ 3+ writes.
pub fn encode_track_data(sample_rate: f64, sample_count: i64, key: Option<i32>) -> Vec<u8> {
    let mut out = Vec::with_capacity(68);
    out.extend(sample_rate.to_be_bytes());
    out.extend(sample_count.to_be_bytes());
    out.extend(key.unwrap_or(-1).to_be_bytes());
    out.resize(68, 0);
    out
}

/// `beatData` (uncompressed).
pub fn encode_beat_data(b: &BeatData) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(b.sample_rate.to_be_bytes());
    out.extend(b.sample_count.to_be_bytes());
    out.push(b.is_set);
    for grid in [&b.default_grid, &b.adjusted_grid] {
        out.extend((grid.len() as i64).to_be_bytes());
        for m in grid {
            out.extend(m.sample_offset.to_le_bytes());
            out.extend(m.beat_number.to_le_bytes());
            out.extend(m.beats_to_next.to_le_bytes());
            out.extend(m.unknown.to_le_bytes());
        }
    }
    out.push(b.source_flag);
    out.extend([0u8; 8]);
    out
}

/// `quickCues` (uncompressed). Slots without a cue are written unset
/// (offset -1, colour all zero including alpha).
pub fn encode_quick_cues(q: &QuickCues) -> Vec<u8> {
    let slots = q.slot_count.max(8);
    let mut out = (slots as i64).to_be_bytes().to_vec();
    for slot in 0..slots {
        match q.hot_cues.iter().find(|c| usize::from(c.slot) == slot) {
            Some(c) => {
                push_label(&mut out, &c.label);
                out.extend(c.sample_offset.to_be_bytes());
                out.extend([0xFF, c.color.0, c.color.1, c.color.2]);
            }
            None => {
                out.push(0);
                out.extend((-1.0f64).to_be_bytes());
                out.extend([0, 0, 0, 0]);
            }
        }
    }
    out.extend(q.raw_main.adjusted.to_be_bytes());
    out.push(q.raw_main.is_adjusted);
    out.extend(q.raw_main.default.to_be_bytes());
    out
}

/// `loops` (stored uncompressed). 8 slots; unset ones are all zero.
pub fn encode_loops(loops: &[SavedLoop]) -> Vec<u8> {
    let mut out = 8i64.to_le_bytes().to_vec();
    for slot in 0..8u8 {
        match loops.iter().find(|l| l.slot == slot) {
            Some(l) => {
                push_label(&mut out, &l.label);
                out.extend(l.start.to_le_bytes());
                out.extend(l.end.to_le_bytes());
                out.extend([1, 1, 0xFF, l.color.0, l.color.1, l.color.2]);
            }
            None => {
                out.push(0);
                out.extend((-1.0f64).to_le_bytes());
                out.extend((-1.0f64).to_le_bytes());
                out.extend([0, 0, 0, 0, 0, 0]);
            }
        }
    }
    out
}

fn push_label(out: &mut Vec<u8>, label: &str) {
    // A one-byte length prefix: cut over-long labels at a char boundary.
    let mut end = label.len().min(255);
    while !label.is_char_boundary(end) {
        end -= 1;
    }
    out.push(end as u8);
    out.extend(&label.as_bytes()[..end]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncompress_roundtrip_and_empty() {
        assert_eq!(uncompress(&compress(b"hello").unwrap()).unwrap(), b"hello");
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

    /// Decode and re-encode every blob in the real Engine library copy
    /// (`test-libraries/engine`, git ignored); the bytes must be identical.
    /// Skipped when the fixture is absent.
    #[test]
    fn real_blobs_roundtrip_byte_for_byte() {
        let db = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../test-libraries/engine/Database2/m.db");
        if !db.is_file() {
            return;
        }
        let conn =
            rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let mut stmt = conn
            .prepare("SELECT trackId, beatData, quickCues, loops FROM PerformanceData")
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<Vec<u8>>>(1)?,
                    r.get::<_, Option<Vec<u8>>>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                ))
            })
            .unwrap();
        let (mut grids, mut cues, mut loop_blobs) = (0, 0, 0);
        for row in rows {
            let (id, beat, quick, raw_loops) = row.unwrap();
            if let Some(b) = beat.filter(|b| !b.is_empty()) {
                let raw = uncompress(&b).unwrap();
                let decoded = beat_data_full(&raw).unwrap().unwrap();
                assert_eq!(encode_beat_data(&decoded), raw, "beatData of track {id}");
                grids += 1;
            }
            if let Some(q) = quick.filter(|q| !q.is_empty()) {
                let raw = uncompress(&q).unwrap();
                assert_eq!(
                    encode_quick_cues(&quick_cues(&raw).unwrap()),
                    raw,
                    "quickCues of track {id}"
                );
                cues += 1;
            }
            if let Some(l) = raw_loops.filter(|l| !l.is_empty()) {
                assert_eq!(encode_loops(&loops(&l).unwrap()), l, "loops of track {id}");
                loop_blobs += 1;
            }
        }
        assert!(grids > 0 && cues > 0 && loop_blobs > 0);
    }

    #[test]
    fn truncated_data_is_an_error_not_a_panic() {
        assert!(quick_cues(&[0, 0, 0, 0, 0, 0, 0, 3, 5]).is_err());
        assert!(loops(&[1]).is_err());
    }
}
