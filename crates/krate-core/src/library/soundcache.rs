//! Kept results of the lossless sound check (table `sound_checks`), so a
//! second Health run only decodes new or changed files.

use std::collections::HashMap;

use rusqlite::params;

use super::Library;
use crate::Result;
use crate::audio::spectrum::{SoundEntry, Verdict};

impl Library {
    /// Results from earlier runs, by path key.
    pub fn cached_sound(&self) -> Result<HashMap<String, SoundEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT path_key, size, mtime, algo, verdict, cutoff_hz, drop_db FROM sound_checks",
        )?;
        let rows = stmt.query_map([], |r| {
            let verdict: String = r.get(4)?;
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                verdict,
                r.get::<_, Option<f64>>(5)?,
                r.get::<_, f64>(6)?,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (path_key, size, mtime, algo, verdict, cutoff, drop) = row?;
            // An unknown verdict word (a newer version wrote it): skip, it is
            // simply worked out again.
            let Some(verdict) = Verdict::parse(&verdict) else {
                continue;
            };
            out.insert(
                path_key.clone(),
                SoundEntry {
                    path_key,
                    size: size as u64,
                    mtime,
                    algo,
                    verdict,
                    cutoff_hz: cutoff.map(|c| c as f32),
                    drop_db: drop as f32,
                },
            );
        }
        Ok(out)
    }

    /// Remember freshly worked-out results.
    pub fn store_sound(&mut self, entries: &[SoundEntry]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO sound_checks (path_key, size, mtime, algo, verdict, cutoff_hz, drop_db)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(path_key) DO UPDATE SET size = ?2, mtime = ?3, algo = ?4,
                    verdict = ?5, cutoff_hz = ?6, drop_db = ?7",
            )?;
            for e in entries {
                stmt.execute(params![
                    e.path_key,
                    e.size as i64,
                    e.mtime,
                    e.algo,
                    e.verdict.as_str(),
                    e.cutoff_hz.map(f64::from),
                    f64::from(e.drop_db),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_round_trip_and_update() {
        let mut lib = Library::open_in_memory().unwrap();
        let mut e = SoundEntry {
            path_key: "/m/a.flac".into(),
            size: 10,
            mtime: 5,
            algo: 1,
            verdict: Verdict::Likely,
            cutoff_hz: Some(16_600.0),
            drop_db: 57.0,
        };
        lib.store_sound(std::slice::from_ref(&e)).unwrap();
        assert_eq!(lib.cached_sound().unwrap()["/m/a.flac"], e);
        e.verdict = Verdict::Clean;
        e.cutoff_hz = None;
        lib.store_sound(&[e.clone()]).unwrap();
        assert_eq!(lib.cached_sound().unwrap()["/m/a.flac"], e);
    }
}
