//! Edit feature: change a track's info (title, artist, album, genre, label,
//! remixer, comment, year) by hand. The change goes where Tidy's fixes go:
//! into the audio file's tags, Engine DJ's library and (setting) Rekordbox's,
//! each backed up first and undoable from the Backups tab, and into
//! OpenCrate's own copy of the song.

use std::collections::HashSet;

use krate_core::cleanup::{Field, FieldChange, TrackFix};
use krate_core::library::TrackInfo;
use krate_core::model::SourceKind;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::state::*;
use crate::tag_apply::{self, Context};

/// The info of tracks, for the edit dialog.
#[tauri::command]
pub async fn track_edit_get(app: AppHandle, track_ids: Vec<i64>) -> CmdResult<Vec<TrackInfo>> {
    blocking(move || Ok(locked(&app.state::<AppState>())?.track_infos(&track_ids)?)).await
}

/// One field to set on every track being edited.
#[derive(Debug, Deserialize)]
pub struct InfoChange {
    pub field: Field,
    pub value: String,
}

/// What an edit did.
#[derive(Debug, Serialize)]
pub struct EditSaved {
    /// Tracks whose file now has the new info.
    pub changed: usize,
    /// Tracks that already had it.
    pub unchanged: usize,
    /// Tracks that couldn't be changed, with why.
    pub failed: Vec<String>,
}

fn current(info: &TrackInfo, field: Field) -> String {
    match field {
        Field::Title => info.title.clone(),
        Field::Artist => info.artist.clone(),
        Field::Album => info.album.clone(),
        Field::Genre => info.genre.clone(),
        Field::Label => info.label.clone(),
        Field::Remixer => info.remixer.clone(),
        Field::Comment => info.comment.clone(),
        Field::Year => info.year.map(|y| y.to_string()).unwrap_or_default(),
    }
}

/// Set `changes` on the tracks `track_ids` (all of them get the value; fields
/// the person didn't touch aren't in `changes`). Sticks and XML exports
/// aren't changed: they're copies, so the library on this computer is.
#[tauri::command]
pub async fn track_edit_save(
    app: AppHandle,
    track_ids: Vec<i64>,
    changes: Vec<InfoChange>,
) -> CmdResult<EditSaved> {
    blocking(move || {
        for c in &changes {
            if c.field == Field::Year && !c.value.is_empty() && c.value.parse::<u16>().is_err() {
                return Err(CommandError("The year has to be a number".into()));
            }
        }
        let infos = locked(&app.state::<AppState>())?.track_infos(&track_ids)?;
        for info in &infos {
            let kind = SourceKind::parse(&info.source_kind);
            if kind.is_none_or(|k| k.is_device() || matches!(k, SourceKind::RekordboxXml | SourceKind::TraktorNml)) {
                return Err(CommandError(
                    "Songs from a USB stick or a Rekordbox XML export or Traktor collection can't be edited: they're copies. Edit the song in the library on this computer, then export again".into(),
                ));
            }
        }
        // One song once, also when several libraries hold it.
        let mut seen = HashSet::new();
        let infos: Vec<TrackInfo> = infos
            .into_iter()
            .filter(|i| seen.insert(i.location.clone()))
            .collect();
        let mut unchanged = 0;
        let mut fixes = Vec::new();
        for info in &infos {
            let changed: Vec<FieldChange> = changes
                .iter()
                .filter(|c| current(info, c.field) != c.value)
                .map(|c| FieldChange {
                    field: c.field,
                    before: current(info, c.field),
                    after: c.value.clone(),
                    by: Vec::new(),
                    file_before: None,
                })
                .collect();
            if changed.is_empty() {
                unchanged += 1;
                continue;
            }
            fixes.push(TrackFix {
                location: info.location.clone(),
                display: if info.artist.is_empty() {
                    info.title.clone()
                } else {
                    format!("{} - {}", info.artist, info.title)
                },
                changes: changed,
            });
        }
        if fixes.is_empty() {
            return Ok(EditSaved {
                changed: 0,
                unchanged,
                failed: Vec::new(),
            });
        }
        let label = if fixes.len() == 1 {
            format!("Edited \"{}\"", fixes[0].display)
        } else {
            format!("Edited {} tracks", fixes.len())
        };
        let set = tag_apply::apply(
            &app,
            fixes,
            &label,
            Context {
                current: None,
                source_name: "the library",
                engine_dir: krate_core::parsers::engine_dj::detect(),
                rekordbox_db: krate_core::parsers::rekordbox_db::detect().map(|l| l.db_path),
            },
        )?;
        let (mut changed, mut failed) = (0, Vec::new());
        for entry in &set.entries {
            if let Some(why) = &entry.error {
                failed.push(format!("{}: {why}", entry.display));
                continue;
            }
            // The file has it: OpenCrate's own copy follows.
            let fields: Vec<(Field, String)> = entry
                .changes
                .iter()
                .map(|c| (c.field, c.after.clone()))
                .collect();
            locked(&app.state::<AppState>())?.own_set_info(&entry.location, &fields)?;
            changed += 1;
        }
        Ok(EditSaved {
            changed,
            unchanged,
            failed,
        })
    })
    .await
}
