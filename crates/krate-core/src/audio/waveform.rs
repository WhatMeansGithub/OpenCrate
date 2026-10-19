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

/// Engine DJ's `overviewWaveFormData` (already uncompressed): u64 entry
/// count, u64 count again, f64 samples per entry (all big-endian), then one
/// (low, mid, high) byte triple per entry, then the three bands' maximums.
pub fn preview_from_engine_overview(data: &[u8]) -> Vec<u8> {
    if data.len() < 24 {
        return Vec::new();
    }
    let count = u64::from_be_bytes(data[..8].try_into().unwrap_or_default()) as usize;
    let body = &data[24..];
    if count == 0 || body.len() < count * 3 {
        return Vec::new();
    }
    // `as_chunks` splits into fixed 3-byte arrays (plus an empty remainder).
    let values: Vec<f32> = body[..count * 3]
        .as_chunks::<3>()
        .0
        .iter()
        .map(|[low, mid, high]| *low.max(mid).max(high) as f32)
        .collect();
    preview_from(&values)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(p.len(), PREVIEW_LEN);
        assert_eq!(p[0], 64); // 10 of 40
        assert_eq!(*p.last().unwrap(), 32); // 5 of 40
        assert!(preview_from_engine_overview(&data[..20]).is_empty());
    }
}
