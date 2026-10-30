//! Changes made in OpenCrate that wait to be written into another library on
//! this computer (Rekordbox, Engine DJ). A change is kept until it is
//! written (which needs that app closed, and a backup first), so none is
//! lost when the app is open or OpenCrate quits in between.

use rusqlite::params;

use super::Library;
use crate::Result;

/// One waiting change.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub id: i64,
    pub payload: String,
}

impl Library {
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
}
