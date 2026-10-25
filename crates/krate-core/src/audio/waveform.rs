//! Waveform data for the UI.
//!
//! **Previews** are tiny overview waveforms (`PREVIEW_LEN` values, 0-255)
//! drawn faintly behind track titles. They come from the analysis the DJ
//! apps already did, so importing doesn't have to decode audio:
//! Rekordbox's `PWAV` section (ANLZ `.DAT`) and Engine DJ's
//! `overviewWaveFormData`.

/// Number of values in a track-list preview waveform.
pub const PREVIEW_LEN: usize = 200;

/// Resample `values` (any length, any scale) to `PREVIEW_LEN` values,
/// taking the peak of each bucket and scaling the loudest to 255. Empty or
/// silent input gives an empty preview.
pub fn preview_from(values: &[f32]) -> Vec<u8> {
    let peak = values.iter().cloned().fold(0.0_f32, f32::max);
    if values.is_empty() || peak <= 0.0 {
        return Vec::new();
    }
    (0..PREVIEW_LEN)
        .map(|i| {
            // Each bucket covers [start, end) of the input; at least one value.
            let start = i * values.len() / PREVIEW_LEN;
            let end = ((i + 1) * values.len() / PREVIEW_LEN).max(start + 1);
            let bucket = values[start.min(values.len() - 1)..end.min(values.len())]
                .iter()
                .cloned()
                .fold(0.0_f32, f32::max);
            (bucket / peak * 255.0).round() as u8
        })
        .collect()
}

/// Averages of `PREVIEW_LEN` equal stretches of `values` (empty in, empty
/// out): a loud track's peaks would otherwise make a flat block.
fn stretch_means(values: &[f32]) -> Vec<f32> {
    if values.is_empty() {
        return Vec::new();
    }
    (0..PREVIEW_LEN)
        .map(|i| {
            let start = i * values.len() / PREVIEW_LEN;
            let end = ((i + 1) * values.len() / PREVIEW_LEN).max(start + 1);
            let part = &values[start.min(values.len() - 1)..end.min(values.len())];
            part.iter().sum::<f32>() / part.len() as f32
        })
        .collect()
}

/// The three frequency bands of the list preview, one after the other
/// (`3 * PREVIEW_LEN` bytes: low, mid, high), each stretch averaged. All
/// share one scale (the loudest value of any band = 255) so their balance
/// is kept. Empty if a band is missing or everything is silent.
pub fn bands_preview(low: &[f32], mid: &[f32], high: &[f32]) -> Vec<u8> {
    let bands = [stretch_means(low), stretch_means(mid), stretch_means(high)];
    let peak = bands.iter().flatten().cloned().fold(0.0_f32, f32::max);
    if bands.iter().any(Vec::is_empty) || peak <= 0.0 {
        return Vec::new();
    }
    bands
        .iter()
        .flatten()
        .map(|v| (v / peak * 255.0).round() as u8)
        .collect()
}

/// A track's list preview: its overall shape, and its low / mid / high
/// bands (for the Tri-band and RGB looks).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    /// `PREVIEW_LEN` values, or empty.
    pub heights: Vec<u8>,
    /// `3 * PREVIEW_LEN` values (low, mid, high), or empty.
    pub bands: Vec<u8>,
}

impl Preview {
    /// From audio OpenCrate decoded itself (the decoder's peak levels,
    /// overall and per band).
    pub fn from_decoded(audio: &super::decode::TrackAudio) -> Self {
        let floats = |v: &[u8]| v.iter().map(|&x| f32::from(x)).collect::<Vec<f32>>();
        let averages = stretch_means(&floats(&audio.detail));
        Self {
            heights: preview_from(&averages),
            bands: bands_preview(
                &floats(&audio.bands[0]),
                &floats(&audio.bands[1]),
                &floats(&audio.bands[2]),
            ),
        }
    }
}

/// Engine DJ's `overviewWaveFormData` (already uncompressed): u64 entry
/// count, u64 count again, f64 samples per entry (all big-endian), then one
/// (low, mid, high) byte triple per entry, then the three bands' maximums.
pub fn preview_from_engine_overview(data: &[u8]) -> Preview {
    let Some(triples) = engine_triples(data) else {
        return Preview::default();
    };
    let heights: Vec<f32> = triples
        .iter()
        .map(|[low, mid, high]| *low.max(mid).max(high) as f32)
        .collect();
    let band = |i: usize| {
        triples
            .iter()
            .map(|t| f32::from(t[i]))
            .collect::<Vec<f32>>()
    };
    Preview {
        heights: preview_from(&heights),
        bands: bands_preview(&band(0), &band(1), &band(2)),
    }
}

/// The (low, mid, high) byte triples of an Engine overview, if it parses.
fn engine_triples(data: &[u8]) -> Option<&[[u8; 3]]> {
    if data.len() < 24 {
        return None;
    }
    let count = u64::from_be_bytes(data[..8].try_into().unwrap_or_default()) as usize;
    let body = &data[24..];
    if count == 0 || body.len() < count.checked_mul(3)? {
        return None;
    }
    // `as_chunks` splits into fixed 3-byte arrays (plus an empty remainder).
    Some(body[..count * 3].as_chunks::<3>().0)
}

/// Rekordbox's colour preview (`PWV4`, from the `.EXT` file): per entry the
/// energy in the bottom, mid and top third of the frequencies.
pub fn preview_from_rekordbox_color(entries: &[(u8, u8, u8)]) -> Vec<u8> {
    let band = |i: usize| {
        entries
            .iter()
            .map(|e| f32::from([e.0, e.1, e.2][i]))
            .collect::<Vec<f32>>()
    };
    bands_preview(&band(0), &band(1), &band(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decoded_tracks_preview_averages_its_stretches() {
        // Quiet intro, loud rest; one peak must not flatten the shape.
        let mut detail = vec![10u8; 1000];
        detail.extend(vec![200u8; 3000]);
        detail[2000] = 255;
        let audio = crate::audio::decode::TrackAudio {
            sample_rate: 44100,
            samples: Vec::new(),
            bands: [detail.clone(), vec![0; 4000], detail.clone()],
            detail,
        };
        let p = Preview::from_decoded(&audio);
        assert_eq!(p.heights.len(), PREVIEW_LEN);
        assert!(p.heights[0] < 60 && p.heights[PREVIEW_LEN - 1] > 190);
        // Bands: low, mid, high one after the other, on one scale.
        assert_eq!(p.bands.len(), 3 * PREVIEW_LEN);
        assert!(
            p.bands[PREVIEW_LEN..2 * PREVIEW_LEN]
                .iter()
                .all(|&v| v == 0)
        );
        assert!(p.bands[3 * PREVIEW_LEN - 1] > 190);
        let silent = crate::audio::decode::TrackAudio {
            sample_rate: 44100,
            samples: Vec::new(),
            detail: vec![0; 50],
            bands: [vec![0; 50], vec![0; 50], vec![0; 50]],
        };
        assert_eq!(Preview::from_decoded(&silent), Preview::default());
    }

    #[test]
    fn resamples_to_fixed_length_and_scales_to_peak() {
        let input: Vec<f32> = (0..1000).map(|i| (i % 100) as f32).collect();
        let p = preview_from(&input);
        assert_eq!(p.len(), PREVIEW_LEN);
        assert_eq!(*p.iter().max().unwrap(), 255);
        // Shorter input than the preview still fills every value.
        assert_eq!(preview_from(&[1.0, 2.0, 4.0]).len(), PREVIEW_LEN);
        assert!(preview_from(&[]).is_empty());
        assert!(preview_from(&[0.0, 0.0]).is_empty());
    }

    #[test]
    fn reads_engine_overview_layout() {
        let mut data = Vec::new();
        data.extend(4u64.to_be_bytes());
        data.extend(4u64.to_be_bytes());
        data.extend(1000.0_f64.to_be_bytes());
        data.extend([10, 0, 0, 0, 20, 0, 0, 0, 40, 5, 5, 5]);
        data.extend([40, 20, 10]);
        let p = preview_from_engine_overview(&data);
        assert_eq!(p.heights.len(), PREVIEW_LEN);
        assert_eq!(p.heights[0], 64); // 10 of 40
        assert_eq!(*p.heights.last().unwrap(), 32); // 5 of 40
        // The bands keep their balance: the first entry's low band is 10 of 40.
        assert_eq!(p.bands.len(), 3 * PREVIEW_LEN);
        assert_eq!(p.bands[0], 64);
        assert_eq!(p.bands[PREVIEW_LEN], 0);
        assert_eq!(
            preview_from_engine_overview(&data[..20]),
            Preview::default()
        );
    }

    #[test]
    fn rekordbox_color_preview_becomes_three_bands() {
        let p = preview_from_rekordbox_color(&[(100, 50, 0), (200, 100, 0)]);
        assert_eq!(p.len(), 3 * PREVIEW_LEN);
        assert_eq!(p[0], 128); // 100 of the loudest, 200 (averaged over its half)
        assert!(preview_from_rekordbox_color(&[]).is_empty());
    }
}
