//! What the tag services already said, kept so a second search only asks
//! about songs that are new (or whose artist, title or album changed).
//!
//! It is its own small SQLite file in the data folder, not part of the
//! library database: it can be deleted at any time and nothing is lost.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use super::Query;
use super::tags::TagInput;
use crate::Result;

/// "Nobody knows this song" is asked again after this long: the services
/// keep adding releases.
const NOTHING_FOUND_DAYS: i64 = 30;

pub struct TagCache {
    conn: Connection,
}

/// What a search asked for; an earlier answer only counts if it asked at
/// least this.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    /// The services switched on, e.g. "itunes,discogs".
    pub sources: &'a str,
    /// The wanted fields, one bit each.
    pub wants: u8,
}

fn key(q: &Query) -> String {
    let mix = q.mix.as_deref().unwrap_or_default();
    [&q.artist, &q.title, mix, &q.album]
        .join("\u{1f}")
        .to_lowercase()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl TagCache {
    pub fn open(path: &Path) -> Result<Self> {
        Self::with(Connection::open(path)?)
    }

    fn with(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS tag_lookups (
                query     TEXT PRIMARY KEY,
                sources   TEXT NOT NULL,
                wants     INTEGER NOT NULL,
                results   TEXT NOT NULL,
                looked_at INTEGER NOT NULL
            );",
        )?;
        Ok(Self { conn })
    }

    /// The earlier answer for this search, if it still counts.
    pub fn get(&self, q: &Query, asked: Asked<'_>) -> Result<Option<Vec<TagInput>>> {
        let row: Option<(String, u8, String, i64)> = self
            .conn
            .query_row(
                "SELECT sources, wants, results, looked_at FROM tag_lookups WHERE query = ?1",
                [key(q)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((sources, wants, results, looked_at)) = row else {
            return Ok(None);
        };
        if sources != asked.sources || wants & asked.wants != asked.wants {
            return Ok(None);
        }
        // An answer this version can't read is simply asked again.
        let Ok(results) = serde_json::from_str::<Vec<TagInput>>(&results) else {
            return Ok(None);
        };
        let stale = results.is_empty() && now() - looked_at > NOTHING_FOUND_DAYS * 24 * 60 * 60;
        Ok((!stale).then_some(results))
    }

    pub fn put(&self, q: &Query, asked: Asked<'_>, results: &[TagInput]) -> Result<()> {
        let json = serde_json::to_string(results).unwrap_or_else(|_| "[]".into());
        self.conn.execute(
            "INSERT INTO tag_lookups (query, sources, wants, results, looked_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(query) DO UPDATE SET sources = ?2, wants = ?3, results = ?4,
                looked_at = ?5",
            params![key(q), asked.sources, asked.wants, json, now()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lookup::{Confidence, build};

    #[test]
    fn answers_are_kept_until_more_is_asked() {
        let cache = TagCache::with(Connection::open_in_memory().unwrap()).unwrap();
        let q = build("Moderat", "A New Error", "");
        let asked = Asked {
            sources: "itunes",
            wants: 0b0011,
        };
        assert!(cache.get(&q, asked).unwrap().is_none());
        let found = vec![TagInput {
            source: "itunes".into(),
            confidence: Confidence::Exact,
            album: "Moderat".into(),
            year: Some(2009),
            label: String::new(),
            genre: "Electronic".into(),
        }];
        cache.put(&q, asked, &found).unwrap();
        assert_eq!(cache.get(&q, asked).unwrap().unwrap().len(), 1);
        // Fewer fields: still answered. More fields or other services: not.
        let fewer = Asked { wants: 1, ..asked };
        assert!(cache.get(&q, fewer).unwrap().is_some());
        let more = Asked {
            wants: 0b0111,
            ..asked
        };
        assert!(cache.get(&q, more).unwrap().is_none());
        let other = Asked {
            sources: "itunes,discogs",
            ..asked
        };
        assert!(cache.get(&q, other).unwrap().is_none());
    }

    #[test]
    fn nothing_found_is_asked_again_after_a_while() {
        let cache = TagCache::with(Connection::open_in_memory().unwrap()).unwrap();
        let q = build("Nobody", "Nothing", "");
        let asked = Asked {
            sources: "itunes",
            wants: 1,
        };
        cache.put(&q, asked, &[]).unwrap();
        assert!(cache.get(&q, asked).unwrap().unwrap().is_empty());
        cache
            .conn
            .execute("UPDATE tag_lookups SET looked_at = 0", [])
            .unwrap();
        assert!(cache.get(&q, asked).unwrap().is_none());
    }
}
