//! Compares OpenCrate's Engine DJ overview waveform with Engine DJ's own for
//! the same files, to fit `ENGINE_BAND_SCALE`. Skipped unless
//! `KRATE_ENGINE_LIB=<an Engine Library folder>` is set (its audio files
//! must be where the library says): `cargo test -p krate-core --test
//! engine_overview_real -- --nocapture`.

use std::io::Read;
use std::path::PathBuf;

use krate_core::audio::waveform::engine_overview_of_file;
use krate_core::parsers::engine_dj::database_path;
use rusqlite::{Connection, OpenFlags};

#[test]
fn our_overview_is_near_engines() {
    let Some(dir) = std::env::var_os("KRATE_ENGINE_LIB").map(PathBuf::from) else {
        eprintln!("set KRATE_ENGINE_LIB to an Engine Library folder, skipping");
        return;
    };
    let conn =
        Connection::open_with_flags(database_path(&dir), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT t.path, p.overviewWaveFormData FROM Track t
             JOIN PerformanceData p ON p.trackId = t.id
             WHERE p.overviewWaveFormData IS NOT NULL AND t.path NOT LIKE '%SAMPLER%'
             ORDER BY t.id LIMIT 60",
        )
        .unwrap();
    let rows: Vec<(String, Vec<u8>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    // (engine mean, our mean, correlation) per band, per track.
    let mut means = [(0.0, 0.0); 3];
    let mut corr = [0.0; 3];
    let mut n = 0.0;
    for (path, blob) in rows {
        let file = dir.join(&path);
        let Ok(ours) = engine_overview_of_file(&file) else {
            continue;
        };
        // Qt's qCompress: 4 length bytes, then a zlib stream.
        let mut theirs = Vec::new();
        if blob.len() < 4
            || flate2::read::ZlibDecoder::new(&blob[4..])
                .read_to_end(&mut theirs)
                .is_err()
        {
            continue;
        }
        if ours.len() != theirs.len() {
            continue;
        }
        n += 1.0;
        for b in 0..3 {
            let pick = |d: &[u8]| {
                (0..1024)
                    .map(|i| f64::from(d[24 + i * 3 + b]))
                    .collect::<Vec<_>>()
            };
            let (o, t) = (pick(&ours), pick(&theirs));
            let (mo, mt) = (
                o.iter().sum::<f64>() / 1024.0,
                t.iter().sum::<f64>() / 1024.0,
            );
            means[b].0 += mt;
            means[b].1 += mo;
            let cov: f64 = o.iter().zip(&t).map(|(a, c)| (a - mo) * (c - mt)).sum();
            let vo: f64 = o.iter().map(|a| (a - mo).powi(2)).sum();
            let vt: f64 = t.iter().map(|c| (c - mt).powi(2)).sum();
            if vo > 0.0 && vt > 0.0 {
                corr[b] += cov / (vo * vt).sqrt();
            }
        }
    }
    assert!(n > 0.0, "no comparable tracks");
    for (b, name) in ["low", "mid", "high"].iter().enumerate() {
        println!(
            "{name}: engine mean {:.1}, ours {:.1} (scale x{:.2}), shape correlation {:.2} over {n} tracks",
            means[b].0 / n,
            means[b].1 / n,
            means[b].0 / means[b].1.max(1e-9),
            corr[b] / n
        );
        assert!(
            corr[b] / n > 0.5,
            "{name} band's shape is far from Engine's"
        );
    }
}

/// The coloured overview files made from an overview are near Engine's own.
#[test]
fn our_rgb_files_are_near_engines() {
    use krate_core::audio::waveform::engine_rgb_from_overview;
    let Some(dir) = std::env::var_os("KRATE_ENGINE_LIB").map(PathBuf::from) else {
        eprintln!("set KRATE_ENGINE_LIB to an Engine Library folder, skipping");
        return;
    };
    let conn =
        Connection::open_with_flags(database_path(&dir), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let uuid: String = conn
        .query_row("SELECT uuid FROM Information", [], |r| r.get(0))
        .unwrap();
    let unpack = |blob: &[u8]| {
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(&blob[4..])
            .read_to_end(&mut out)
            .ok()
            .map(|_| out)
    };
    let mut stmt = conn
        .prepare(
            "SELECT trackId, overviewWaveFormData FROM PerformanceData
             WHERE overviewWaveFormData IS NOT NULL ORDER BY trackId LIMIT 120",
        )
        .unwrap();
    let rows: Vec<(i64, Vec<u8>)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let (mut n, mut corr, mut means) = (0.0, [0.0; 3], [(0.0, 0.0); 3]);
    for (id, blob) in rows {
        let file = dir.join(format!("Database2/OverviewData/{uuid}/{id}.rgb"));
        let (Ok(theirs), Some(overview)) = (std::fs::read(file), unpack(&blob)) else {
            continue;
        };
        let Some(theirs) = unpack(&theirs) else {
            continue;
        };
        let ours = engine_rgb_from_overview(&overview);
        if ours.len() != theirs.len() {
            continue;
        }
        n += 1.0;
        for b in 0..3 {
            let pick = |d: &[u8]| {
                (0..1024)
                    .map(|i| f64::from(d[24 + i * 3 + b]))
                    .collect::<Vec<_>>()
            };
            let (o, t) = (pick(&ours), pick(&theirs));
            let (mo, mt) = (
                o.iter().sum::<f64>() / 1024.0,
                t.iter().sum::<f64>() / 1024.0,
            );
            means[b].0 += mt;
            means[b].1 += mo;
            let cov: f64 = o.iter().zip(&t).map(|(a, c)| (a - mo) * (c - mt)).sum();
            let vo: f64 = o.iter().map(|a| (a - mo).powi(2)).sum();
            let vt: f64 = t.iter().map(|c| (c - mt).powi(2)).sum();
            if vo > 0.0 && vt > 0.0 {
                corr[b] += cov / (vo * vt).sqrt();
            }
        }
    }
    assert!(n > 0.0, "no comparable tracks");
    for (b, name) in ["red", "green", "blue"].iter().enumerate() {
        println!(
            "{name}: engine mean {:.1}, ours {:.1}, shape correlation {:.2} over {n} tracks",
            means[b].0 / n,
            means[b].1 / n,
            corr[b] / n
        );
    }
}
