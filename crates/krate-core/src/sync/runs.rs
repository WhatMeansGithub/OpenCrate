//! Sync runs, so a whole sync can be undone as one (design: "Undo a whole
//! sync"). Each run records the backups it made (one per library it wrote)
//! and the baselines it replaced. Undo restores those backups (each
//! keeping a safety backup of the current state, as any restore does) and
//! puts the baselines back, so the next sync sees the libraries as they
//! were before the run.
//!
//! Runs live in OpenCrate's database, not in the backups: a backup can be
//! shared by several runs when nothing changed in between.

use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::backup::{self, Target};
use crate::library::Library;
use crate::{Error, Result};

/// A run as Sync lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunInfo {
    pub id: i64,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// "running", "done", "failed" or "undone".
    pub status: String,
    /// What the sync did (its summary, JSON), when it finished.
    pub summary: Option<serde_json::Value>,
    /// The libraries it backed up and wrote ("Engine DJ", "Rekordbox").
    pub libraries: Vec<String>,
    /// Only the newest finished run can be undone, so undoing never skips
    /// over a later sync.
    pub undoable: bool,
}

/// Start a run; returns its id.
pub fn start(library: &mut Library, kind: &str) -> Result<i64> {
    let conn = library.conn_mut();
    conn.execute(
        "INSERT INTO sync_runs (started_at, kind, status) VALUES (?1, ?2, 'running')",
        params![crate::util::now_unix().to_string(), kind],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Note a backup the run made before writing `label` ("Engine DJ", …).
pub fn add_backup(library: &mut Library, run: i64, label: &str, dir: &Path) -> Result<()> {
    library.conn_mut().execute(
        "INSERT INTO sync_run_backups (run_id, library, backup_dir) VALUES (?1, ?2, ?3)",
        params![run, label, dir.to_string_lossy()],
    )?;
    Ok(())
}

/// Finish a run as "done" (with its summary) or "failed".
pub fn finish(
    library: &mut Library,
    run: i64,
    done: bool,
    summary: Option<&impl Serialize>,
) -> Result<()> {
    let summary = summary.map(serde_json::to_string).transpose()?;
    library.conn_mut().execute(
        "UPDATE sync_runs SET finished_at = ?1, status = ?2, summary = ?3 WHERE id = ?4",
        params![
            crate::util::now_unix().to_string(),
            if done { "done" } else { "failed" },
            summary,
            run
        ],
    )?;
    Ok(())
}

/// id, started_at, finished_at, status, summary.
type RunRow = (i64, String, Option<String>, String, Option<String>);

/// The most recent runs, newest first.
pub fn list(library: &mut Library, limit: usize) -> Result<Vec<RunInfo>> {
    let conn = library.conn_mut();
    let newest_done: Option<i64> = conn
        .query_row(
            "SELECT max(id) FROM sync_runs WHERE status = 'done'",
            [],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let mut stmt = conn.prepare(
        "SELECT id, started_at, finished_at, status, summary FROM sync_runs ORDER BY id DESC LIMIT ?1",
    )?;
    let rows: Vec<RunRow> = stmt
        .query_map([limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut out = Vec::new();
    for (id, started, finished, status, summary) in rows {
        let mut libs =
            conn.prepare("SELECT library FROM sync_run_backups WHERE run_id = ?1 ORDER BY rowid")?;
        let libraries = libs
            .query_map([id], |r| r.get(0))?
            .collect::<std::result::Result<Vec<String>, _>>()?;
        out.push(RunInfo {
            id,
            started_at: started.parse().unwrap_or(0),
            finished_at: finished.and_then(|f| f.parse().ok()),
            undoable: status == "done" && Some(id) == newest_done && !libraries.is_empty(),
            status,
            summary: summary.and_then(|s| serde_json::from_str(&s).ok()),
            libraries,
        });
    }
    Ok(out)
}

/// Undo run `run`: restore every library it wrote from the backup made
/// just before, then put the sync memory back. The DJ apps must be closed.
pub fn undo(library: &mut Library, run: i64, backups_root: &Path) -> Result<()> {
    let info = list(library, 50)?
        .into_iter()
        .find(|r| r.id == run)
        .ok_or_else(|| Error::Unsupported("that sync wasn't found".into()))?;
    if !info.undoable {
        return Err(Error::Unsupported(
            "only the most recent sync can be undone".into(),
        ));
    }
    let dirs: Vec<PathBuf> = {
        let conn = library.conn_mut();
        let mut stmt = conn.prepare("SELECT backup_dir FROM sync_run_backups WHERE run_id = ?1")?;
        stmt.query_map([run], |r| r.get::<_, String>(0))?
            .map(|d| d.map(PathBuf::from))
            .collect::<std::result::Result<_, _>>()?
    };
    let all = backup::list(backups_root)?;
    let backups: Vec<_> = dirs
        .iter()
        .map(|d| {
            all.iter().find(|b| &b.dir == d).cloned().ok_or_else(|| {
                Error::BackupVerification(format!("backup {} is missing", d.display()))
            })
        })
        .collect::<Result<_>>()?;
    // Check every app first, so the undo isn't left half done.
    for b in &backups {
        match &b.manifest.target {
            Target::EngineDj { .. } if crate::convert::engine_dj::is_engine_running() => {
                return Err(Error::AppRunning("Engine DJ".into()));
            }
            Target::RekordboxDb { .. } if crate::parsers::rekordbox_db::is_rekordbox_running() => {
                return Err(Error::AppRunning("Rekordbox".into()));
            }
            Target::TraktorNml { .. } if crate::parsers::traktor_nml::is_traktor_running() => {
                return Err(Error::AppRunning("Traktor".into()));
            }
            _ => {}
        }
    }
    for b in &backups {
        // A library the run didn't actually change is already as it was.
        if backup::holds_state(b, &backup::current_state(&b.manifest.target)?) {
            continue;
        }
        backup::restore(b, backups_root)?;
        log::info!("undo sync {run}: restored {}", b.dir.display());
    }

    let tx = library.conn_mut().transaction()?;
    let olds: Vec<(i64, i64, String, Option<String>)> = {
        let mut stmt = tx.prepare(
            "SELECT library_id, linked_id, field_group, old_value FROM sync_run_baselines WHERE run_id = ?1",
        )?;
        stmt.query_map([run], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<std::result::Result<_, _>>()?
    };
    for (lib, linked, group, old) in olds {
        match old {
            Some(v) => tx.execute(
                "INSERT INTO baselines (library_id, linked_id, field_group, value) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (library_id, linked_id, field_group) DO UPDATE SET value = excluded.value",
                params![lib, linked, group, v],
            )?,
            None => tx.execute(
                "DELETE FROM baselines WHERE library_id = ?1 AND linked_id = ?2 AND field_group = ?3",
                params![lib, linked, group],
            )?,
        };
    }
    tx.execute(
        "UPDATE sync_runs SET status = 'undone' WHERE id = ?1",
        [run],
    )?;
    tx.commit()?;
    log::info!("undo sync {run}: done");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ParsedLibrary, Track};
    use crate::sync::{LibraryRef, Side, record_run};

    fn lib(title: &str) -> ParsedLibrary {
        ParsedLibrary {
            tracks: vec![(
                "1".into(),
                Track {
                    title: title.into(),
                    location: "/Music/a.mp3".into(),
                    ..Track::default()
                },
            )],
            playlists: Vec::new(),
        }
    }

    fn tags(library: &mut Library) -> Vec<String> {
        let mut stmt = library
            .conn_mut()
            .prepare("SELECT value FROM baselines WHERE field_group = 'tags' ORDER BY library_id")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(|v| v.unwrap())
            .collect()
    }

    #[test]
    fn undo_puts_the_memory_back() {
        let mut library = Library::open_in_memory().unwrap();
        let (rb, en) = (
            LibraryRef::new("rekordbox_db", "/rb"),
            LibraryRef::new("engine_dj", "/en"),
        );
        let (a, b) = (lib("One"), lib("One"));
        record_run(
            &mut library,
            Side::new(&rb, &a),
            Side::new(&en, &b),
            None,
            None,
        )
        .unwrap();
        let before = tags(&mut library);

        let run = start(&mut library, "rekordbox → engine").unwrap();
        let (a2, b2) = (lib("Two"), lib("Two"));
        record_run(
            &mut library,
            Side::new(&rb, &a2),
            Side::new(&en, &b2),
            None,
            Some(run),
        )
        .unwrap();
        // No backups: nothing to restore, so it can't be undone through Sync.
        finish(&mut library, run, true, Some(&"summary")).unwrap();
        assert!(!list(&mut library, 5).unwrap()[0].undoable);

        // With a (fake) backup noted, only the newest done run is undoable.
        let dir = tempfile::tempdir().unwrap();
        add_backup(&mut library, run, "Engine DJ", dir.path()).unwrap();
        let runs = list(&mut library, 5).unwrap();
        assert!(runs[0].undoable);
        assert_eq!(runs[0].libraries, ["Engine DJ"]);
        assert_ne!(tags(&mut library), before);

        // The backup folder isn't a real backup, so undo stops before
        // touching anything.
        assert!(undo(&mut library, run, dir.path()).is_err());
        assert_ne!(tags(&mut library), before);
    }
}
