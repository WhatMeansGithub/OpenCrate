//! Baselines: what a library held for each linked track right after the
//! last sync, per field group, in that library's own terms (its parser's
//! output). A later sync compares the library with its baseline to find
//! what changed there.

use std::collections::HashMap;

use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::Result;
use crate::model::{ParsedLibrary, Track};

/// The field groups changes are tracked in (design: "Field groups").
/// `File` isn't synced: it's what moved-file matching compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Tags,
    Rating,
    Cues,
    Loops,
    Grid,
    File,
}

impl Group {
    pub const ALL: [Group; 6] = [
        Group::Tags,
        Group::Rating,
        Group::Cues,
        Group::Loops,
        Group::Grid,
        Group::File,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Group::Tags => "tags",
            Group::Rating => "rating",
            Group::Cues => "cues",
            Group::Loops => "loops",
            Group::Grid => "grid",
            Group::File => "file",
        }
    }

    /// This group's value for `t`, as stored (JSON).
    pub fn value(self, t: &Track) -> String {
        let v = match self {
            Group::Tags => json!({
                "title": t.title, "artist": t.artist, "album": t.album,
                "genre": t.genre, "label": t.label, "remixer": t.remixer,
                "comment": t.comment, "year": t.year, "key": t.musical_key,
            }),
            Group::Rating => json!(t.rating),
            Group::Cues => json!(t.cues),
            Group::Loops => json!(t.loops),
            Group::Grid => json!(t.beatgrid),
            Group::File => json!(FileFacts {
                size: t.file_size_bytes,
                duration_ms: t.duration_ms,
                name: super::identity::name_key(t),
            }),
        };
        v.to_string()
    }
}

/// What moved-file matching compares (the `file` group).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileFacts {
    pub size: Option<u64>,
    pub duration_ms: Option<f64>,
    pub name: String,
}

/// Record linked tracks' current values as the library's baseline: all
/// of them, or only the linked ids in `only`; groups in `skip` keep their
/// old baseline (a change there hasn't been synced yet).
pub fn record_baselines(
    tx: &Transaction,
    library_id: i64,
    links: &HashMap<String, i64>,
    parsed: &ParsedLibrary,
    only: Option<&std::collections::HashSet<i64>>,
    skip: &std::collections::HashSet<(i64, Group)>,
    run: Option<i64>,
) -> Result<()> {
    // For undo: the value each baseline had before this run (first change
    // in the run only).
    let mut old = tx.prepare(
        "SELECT value FROM baselines WHERE library_id = ?1 AND linked_id = ?2 AND field_group = ?3",
    )?;
    let mut keep_old = tx.prepare(
        "INSERT OR IGNORE INTO sync_run_baselines (run_id, library_id, linked_id, field_group, old_value)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut stmt = tx.prepare(
        "INSERT INTO baselines (library_id, linked_id, field_group, value) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (library_id, linked_id, field_group) DO UPDATE SET value = excluded.value",
    )?;
    for (track_id, t) in &parsed.tracks {
        let Some(&linked_id) = links.get(track_id) else {
            continue; // not linked yet (probably moved)
        };
        if only.is_some_and(|o| !o.contains(&linked_id)) {
            continue;
        }
        for g in Group::ALL {
            if skip.contains(&(linked_id, g)) {
                continue;
            }
            let value = g.value(t);
            if let Some(run) = run {
                use rusqlite::OptionalExtension;
                let before: Option<String> = old
                    .query_row(params![library_id, linked_id, g.name()], |r| r.get(0))
                    .optional()?;
                if before.as_deref() != Some(value.as_str()) {
                    keep_old.execute(params![run, library_id, linked_id, g.name(), before])?;
                }
            }
            stmt.execute(params![library_id, linked_id, g.name(), value])?;
        }
    }
    Ok(())
}

/// A library's baseline for one linked track and group, if recorded.
pub fn baseline(
    tx: &Transaction,
    library_id: i64,
    linked_id: i64,
    group: Group,
) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    Ok(tx
        .query_row(
            "SELECT value FROM baselines WHERE library_id = ?1 AND linked_id = ?2 AND field_group = ?3",
            params![library_id, linked_id, group.name()],
            |r| r.get(0),
        )
        .optional()?)
}

/// Every baseline as (library, linked track, group, value), sorted; for
/// checks and tests.
pub fn all_baselines(
    library: &mut crate::library::Library,
) -> Result<Vec<(i64, i64, String, String)>> {
    let conn = library.conn_mut();
    let mut stmt = conn.prepare(
        "SELECT library_id, linked_id, field_group, value FROM baselines ORDER BY 1, 2, 3",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}
