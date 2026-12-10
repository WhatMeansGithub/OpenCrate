//! What the last successful backups held, kept in `cloud-state.json` next to
//! OpenCrate's database, and the rules that follow from it: what an automatic
//! backup still has to do, and what may be shown as "backed up".
//!
//! It is a file of its own rather than settings in the database: writing it
//! there would itself count as a change to back up.

use std::fs;
use std::path::{Path, PathBuf};

use krate_core::cloud::Destination;
use krate_core::cloud::backup::{KEEP_NEWEST, Kind};
use serde::{Deserialize, Serialize};

/// Something ticked and present on this computer, as it is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub kind: Kind,
    /// Where it is ("" for music files, which are in many places).
    pub source: String,
    /// Changes when the content does.
    pub fingerprint: String,
}

/// One part as it last went to the destination.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub kind: Kind,
    pub source: String,
    pub fingerprint: String,
    /// Unix seconds.
    pub at: i64,
    pub backup_id: String,
    /// Backups made since that didn't hold this part. At [`KEEP_NEWEST`] the
    /// last one that did may have been removed from the destination.
    pub missed: usize,
    /// It was tried but isn't (all) there: not shown as backed up, and tried
    /// again at the next start or when it changes.
    pub incomplete: bool,
    /// The user deleted the backup holding it: not shown as backed up, and
    /// not sent again by itself until it changes.
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub destination: Destination,
    /// Music files are only part of automatic backups once the user has
    /// backed them up by hand: they can be many gigabytes.
    pub music_by_hand: bool,
    pub parts: Vec<Saved>,
    /// What the last backup warned about.
    #[serde(default)]
    pub warnings: Vec<String>,
}

fn path(db: &Path) -> PathBuf {
    db.with_file_name("cloud-state.json")
}

/// `None`: never backed up (or the file is unreadable, which is treated the
/// same, so nothing starts by itself).
pub fn load(db: &Path) -> Option<State> {
    serde_json::from_slice(&fs::read(path(db)).ok()?).ok()
}

pub fn save(db: &Path, state: &State) {
    let written = serde_json::to_vec_pretty(state)
        .map_err(krate_core::Error::from)
        .and_then(|bytes| krate_core::backup::write_atomically(&path(db), &bytes));
    if let Err(e) = written {
        log::warn!("couldn't remember the cloud backup: {e}");
    }
}

/// Forget what was backed up to `destination` (its account was disconnected
/// or changed). What is remembered about another destination stays.
pub fn forget_destination(db: &Path, destination: &Destination) {
    if load(db).is_some_and(|s| &s.destination == destination) {
        let _ = fs::remove_file(path(db));
    }
}

/// A finished backup, to be remembered.
pub struct Made<'a> {
    pub id: &'a str,
    /// Unix seconds.
    pub at: i64,
    /// What was handed to the backup.
    pub sent: &'a [Found],
    /// The parts the backup really holds.
    pub holds: &'a [Kind],
    pub warnings: Vec<String>,
    /// The user pressed the button.
    pub by_hand: bool,
}

pub fn record(previous: Option<State>, destination: &Destination, made: Made) -> State {
    let previous = previous.filter(|s| &s.destination == destination);
    let music_by_hand = if made.by_hand {
        made.sent.iter().any(|f| f.kind == Kind::Music)
    } else {
        previous.as_ref().is_some_and(|s| s.music_by_hand)
    };
    // The parts this backup wasn't asked to hold stay as they were, until
    // old backups holding them have been rotated away.
    let mut parts: Vec<Saved> = previous
        .map(|s| s.parts)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| !made.sent.iter().any(|f| f.kind == p.kind))
        .map(|mut p| {
            p.missed += 1;
            p
        })
        .filter(|p| p.missed < KEEP_NEWEST)
        .collect();
    parts.extend(made.sent.iter().map(|f| Saved {
        kind: f.kind,
        source: f.source.clone(),
        fingerprint: f.fingerprint.clone(),
        at: made.at,
        backup_id: made.id.to_string(),
        missed: 0,
        // A warning is about music that didn't (all) fit.
        incomplete: !made.holds.contains(&f.kind)
            || (f.kind == Kind::Music && !made.warnings.is_empty()),
        deleted: false,
    }));
    State {
        destination: destination.clone(),
        music_by_hand,
        parts,
        warnings: made.warnings,
    }
}

impl State {
    /// Nothing backed up to `destination` yet.
    pub fn new(destination: &Destination) -> State {
        State {
            destination: destination.clone(),
            music_by_hand: false,
            parts: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// The user asked for a backup with music: remembered before it starts,
    /// so quitting halfway doesn't forget it and the next start carries on.
    pub fn start_music(&mut self, music: &Found) {
        self.music_by_hand = true;
        self.parts.retain(|p| p.kind != Kind::Music);
        self.parts.push(Saved {
            kind: Kind::Music,
            source: music.source.clone(),
            fingerprint: music.fingerprint.clone(),
            at: 0,
            backup_id: String::new(),
            missed: 0,
            incomplete: true,
            deleted: false,
        });
    }

    pub fn saved(&self, kind: Kind) -> Option<&Saved> {
        self.parts.iter().find(|p| p.kind == kind)
    }

    /// The parts an automatic backup still has to send; at app start also
    /// those that didn't all get there last time.
    pub fn pending<'a>(&self, found: &'a [Found], at_start: bool) -> Vec<&'a Found> {
        found
            .iter()
            .filter(|f| f.kind != Kind::Music || self.music_by_hand)
            .filter(|f| {
                self.saved(f.kind).is_none_or(|s| {
                    s.fingerprint != f.fingerprint || (at_start && s.incomplete && !s.deleted)
                })
            })
            .collect()
    }

    /// A backup was deleted: what only it was known to hold isn't "backed up"
    /// any more.
    pub fn deleted(&mut self, id: &str) {
        for part in &mut self.parts {
            if part.backup_id == id {
                part.deleted = true;
            }
        }
    }
}

/// How a library stands, for the mark next to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// Backed up and unchanged since.
    Ok,
    /// Changed since (or only partly there).
    Waiting,
    Uploading,
    /// Copied into iCloud Drive, which hasn't uploaded it all yet.
    NotUploaded,
}

/// The mark of the library backed up as `kind`, or `None` for no mark: not
/// included, or never backed up. `found` is what is ticked and present now.
pub fn mark(
    state: Option<&State>,
    found: &[Found],
    kind: Kind,
    running: bool,
    not_uploaded: usize,
) -> Option<Mark> {
    if !found.iter().any(|f| f.kind == kind) {
        return None;
    }
    // A library is only "in the cloud" with what belongs to it: the music
    // files, and Rekordbox's beatgrids, when those are ticked.
    let also =
        |k: Kind| k == Kind::Music || (kind == Kind::RekordboxDb && k == Kind::RekordboxAnalysis);
    if state.and_then(|s| s.saved(kind)).is_none() {
        return running.then_some(Mark::Uploading);
    }
    let state = state?;
    let changed = found
        .iter()
        .filter(|f| f.kind == kind || also(f.kind))
        .any(|f| {
            state
                .saved(f.kind)
                .is_none_or(|s| s.incomplete || s.deleted || s.fingerprint != f.fingerprint)
        });
    Some(match (changed, running) {
        (true, true) => Mark::Uploading,
        (true, false) => Mark::Waiting,
        (false, _) if not_uploaded > 0 => Mark::NotUploaded,
        (false, _) => Mark::Ok,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destination() -> Destination {
        Destination::Rclone {
            remote: "dropbox".into(),
        }
    }

    fn found(kind: Kind, fingerprint: &str) -> Found {
        Found {
            kind,
            source: String::new(),
            fingerprint: fingerprint.into(),
        }
    }

    fn backed_up(previous: Option<State>, sent: &[Found], by_hand: bool) -> State {
        let holds: Vec<Kind> = sent.iter().map(|f| f.kind).collect();
        record(
            previous,
            &destination(),
            Made {
                id: "d/1",
                at: 1,
                sent,
                holds: &holds,
                warnings: Vec::new(),
                by_hand,
            },
        )
    }

    #[test]
    fn only_the_disconnected_account_is_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("krate.db");
        save(&db, &State::new(&destination()));
        let other = Destination::Rclone {
            remote: "sftp".into(),
        };
        forget_destination(&db, &other);
        assert!(load(&db).is_some());
        forget_destination(&db, &destination());
        assert!(load(&db).is_none());
    }

    #[test]
    fn only_changes_are_pending_and_music_waits_for_a_manual_backup() {
        let before = [found(Kind::Opencrate, "a")];
        let state = backed_up(None, &before, true);
        assert!(state.pending(&before, true).is_empty());

        let now = [found(Kind::Opencrate, "b"), found(Kind::Music, "m")];
        let pending: Vec<Kind> = state.pending(&now, false).iter().map(|f| f.kind).collect();
        assert_eq!(pending, [Kind::Opencrate]);

        let state = backed_up(Some(state), &now, true);
        let changed = [found(Kind::Music, "m2")];
        assert_eq!(state.pending(&changed, false).len(), 1);
    }

    #[test]
    fn music_that_was_started_is_carried_on_at_the_next_start() {
        let now = [found(Kind::Opencrate, "a"), found(Kind::Music, "m")];
        let mut state = State::new(&destination());
        // Without the button, music never goes by itself.
        assert_eq!(state.pending(&now, true).len(), 1);
        state.start_music(&now[1]);
        let kinds: Vec<Kind> = state.pending(&now, true).iter().map(|f| f.kind).collect();
        assert_eq!(kinds, [Kind::Opencrate, Kind::Music]);
    }

    #[test]
    fn the_checkmark_only_shows_when_it_is_true() {
        let now = [found(Kind::EngineDj, "a"), found(Kind::Music, "m")];
        assert_eq!(mark(None, &now, Kind::EngineDj, false, 0), None);
        let state = backed_up(None, &now, true);
        let of = |s: &State, f: &[Found], n| mark(Some(s), f, Kind::EngineDj, false, n);
        assert_eq!(of(&state, &now, 0), Some(Mark::Ok));
        assert_eq!(of(&state, &now, 3), Some(Mark::NotUploaded));
        // A changed song, or a deleted backup, takes the checkmark away.
        let changed = [found(Kind::EngineDj, "a"), found(Kind::Music, "m2")];
        assert_eq!(of(&state, &changed, 0), Some(Mark::Waiting));
        let mut deleted = state.clone();
        deleted.deleted("d/1");
        assert_eq!(of(&deleted, &now, 0), Some(Mark::Waiting));
        assert!(deleted.pending(&now, true).is_empty());
        // Not ticked: no mark.
        assert_eq!(mark(Some(&state), &now, Kind::Traktor, false, 0), None);
    }

    #[test]
    fn a_part_left_out_is_forgotten_once_its_backups_are_rotated_away() {
        let engine = [found(Kind::EngineDj, "a")];
        let own = [found(Kind::Opencrate, "b")];
        let mut state = backed_up(None, &engine, true);
        for _ in 0..KEEP_NEWEST - 1 {
            state = backed_up(Some(state), &own, false);
        }
        assert!(state.saved(Kind::EngineDj).is_some());
        state = backed_up(Some(state), &own, false);
        assert!(state.saved(Kind::EngineDj).is_none());
    }
}
