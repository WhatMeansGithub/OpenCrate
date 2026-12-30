//! Changes made in OpenCrate that wait to be written into another library on
//! this computer (Rekordbox, Engine DJ). A change is kept until it is
//! written (which needs that app closed, and a backup first), so none is
//! lost when the app is open or OpenCrate quits in between.

use rusqlite::params;
use serde::de::DeserializeOwned;

use super::{Library, Source};
use crate::Result;
use crate::model::SourceKind;
use crate::sync::LibraryRef;

/// One waiting change.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub id: i64,
    pub payload: String,
}

/// Waiting changes, read back from their stored form.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadBack<T> {
    /// The changes, oldest first.
    pub items: Vec<T>,
    /// The outbox entries `items` came from: done once those are written.
    pub ids: Vec<i64>,
    /// Entries that can't be read (say, from a newer OpenCrate). They were
    /// not written, so they must stay in the outbox.
    pub unreadable: Vec<i64>,
}

/// Read waiting changes back. Every entry holds a list of `T`. One that can't
/// be read is reported apart, so it's never taken for written.
pub fn read_back<T: DeserializeOwned>(waiting: &[Waiting]) -> ReadBack<T> {
    let mut out = ReadBack {
        items: Vec::new(),
        ids: Vec::new(),
        unreadable: Vec::new(),
    };
    for w in waiting {
        match serde_json::from_str::<Vec<T>>(&w.payload) {
            Ok(items) => {
                out.items.extend(items);
                out.ids.push(w.id);
            }
            Err(_) => out.unreadable.push(w.id),
        }
    }
    out
}

impl Library {
    /// The Rekordbox and Engine DJ libraries on this computer that were taken
    /// over (Sync → Main library), which get OpenCrate's changes. An error is
    /// passed up: it must not look like "there are none".
    pub fn taken_over_libraries(&mut self) -> Result<Vec<Source>> {
        let mut out = Vec::new();
        for s in self.sources()? {
            if !matches!(s.kind, SourceKind::RekordboxDb | SourceKind::EngineDj) {
                continue;
            }
            let reference = LibraryRef {
                kind: s.kind.as_str().to_string(),
                path: s.path.clone(),
            };
            if self.taken_over(&reference)?.is_some() {
                out.push(s);
            }
        }
        Ok(out)
    }

    /// Remember a change of kind `what` ("playlist") for the library at
    /// `target_path`.
    pub fn outbox_push(
        &mut self,
        target_kind: &str,
        target_path: &str,
        what: &str,
        payload: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO outbox (target_kind, target_path, what, payload) VALUES (?1, ?2, ?3, ?4)",
            params![target_kind, target_path, what, payload],
        )?;
        Ok(())
    }

    /// The waiting changes of a kind for a library, oldest first.
    pub fn outbox_waiting(
        &self,
        target_kind: &str,
        target_path: &str,
        what: &str,
    ) -> Result<Vec<Waiting>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, payload FROM outbox
             WHERE target_kind = ?1 AND target_path = ?2 AND what = ?3 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![target_kind, target_path, what], |r| {
            Ok(Waiting {
                id: r.get(0)?,
                payload: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// These changes were written: forget them.
    pub fn outbox_done(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Writing these failed: keep them, with the reason.
    pub fn outbox_failed(&mut self, ids: &[i64], error: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE outbox SET tries = tries + 1, last_error = ?2 WHERE id = ?1",
                params![id, error],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// How many changes wait in all, and the newest error among them.
    pub fn outbox_summary(&self) -> Result<(i64, Option<String>)> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get(0))?;
        let error = self
            .conn
            .query_row(
                "SELECT last_error FROM outbox WHERE last_error IS NOT NULL ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .ok();
        Ok((count, error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_wait_until_written() {
        let mut lib = Library::open_in_memory().unwrap();
        lib.outbox_push("rekordbox_db", "/rb/master.db", "playlist", "{\"a\":1}")
            .unwrap();
        lib.outbox_push("engine_dj", "/engine", "playlist", "{\"b\":2}")
            .unwrap();
        let waiting = lib
            .outbox_waiting("rekordbox_db", "/rb/master.db", "playlist")
            .unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(lib.outbox_summary().unwrap().0, 2);
        lib.outbox_failed(&[waiting[0].id], "Rekordbox has no playlist X")
            .unwrap();
        assert_eq!(
            lib.outbox_summary().unwrap().1.as_deref(),
            Some("Rekordbox has no playlist X")
        );
        lib.outbox_done(&[waiting[0].id]).unwrap();
        assert!(
            lib.outbox_waiting("rekordbox_db", "/rb/master.db", "playlist")
                .unwrap()
                .is_empty()
        );
        assert_eq!(lib.outbox_summary().unwrap().0, 1);
    }

    fn taken_over_engine(lib: &mut Library) {
        lib.conn
            .execute_batch(
                "INSERT INTO sources (kind, name, path, imported_at) VALUES
                    ('engine_dj', 'Engine DJ', '/engine', 0),
                    ('rekordbox_db', 'Rekordbox', '/rb/master.db', 0);
                 INSERT INTO sync_libraries (kind, path, taken_over_at)
                    VALUES ('engine_dj', '/engine', datetime('now'));",
            )
            .unwrap();
    }

    #[test]
    fn only_libraries_taken_over_get_changes() {
        let mut lib = Library::open_in_memory().unwrap();
        assert!(lib.taken_over_libraries().unwrap().is_empty());
        taken_over_engine(&mut lib);
        let got = lib.taken_over_libraries().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, SourceKind::EngineDj);
    }

    /// Used to look like "nobody gets changes", so the edit was lost.
    #[test]
    fn not_being_able_to_tell_who_gets_changes_is_an_error() {
        let mut lib = Library::open_in_memory().unwrap();
        taken_over_engine(&mut lib);
        lib.conn
            .execute_batch("ALTER TABLE sync_libraries RENAME TO gone;")
            .unwrap();
        assert!(lib.taken_over_libraries().is_err());
    }

    /// Used to be skipped and then marked as written.
    #[test]
    fn a_change_that_cant_be_read_stays_waiting() {
        let mut lib = Library::open_in_memory().unwrap();
        for payload in ["[\"a\",\"b\"]", "{broken", "[\"c\"]"] {
            lib.outbox_push("engine_dj", "/engine", "songs", payload)
                .unwrap();
        }
        let waiting = lib.outbox_waiting("engine_dj", "/engine", "songs").unwrap();
        let read = read_back::<String>(&waiting);
        assert_eq!(read.items, ["a", "b", "c"]);
        assert_eq!(read.ids, [waiting[0].id, waiting[2].id]);
        assert_eq!(read.unreadable, [waiting[1].id]);
        lib.outbox_done(&read.ids).unwrap();
        let left = lib.outbox_waiting("engine_dj", "/engine", "songs").unwrap();
        assert_eq!(left, [waiting[1].clone()]);
    }
}
