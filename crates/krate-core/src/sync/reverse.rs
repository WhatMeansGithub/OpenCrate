//! Two-way sync: copying changes made in the target (Engine DJ) back into
//! the source (Rekordbox's `master.db`), with Rekordbox's own writers
//! (track info, ratings, cues and grids), all covered by one backup.
//!
//! Times: Engine positions are converted back to Rekordbox's timeline
//! (the MP3 offset rule, see `audio::mp3`). Engine has no memory cues, so
//! Rekordbox's memory cues are kept when hot cues come back. Loops work the
//! same way (`loops_back`).

use std::collections::HashMap;
use std::path::Path;

use super::identity::path_key;
use super::merge::Memory;
use super::state::Group;
use crate::Result;
use crate::backup::BackupProof;
use crate::cleanup::Field;
use crate::convert::engine_dj::{MetadataUpdate, PerformanceEdit, mp3_offset_samples};
use crate::convert::rekordbox_db as writer;
use crate::convert::rekordbox_playlists::{PlaylistEdit, PlaylistRef};
use crate::model::{Loop, ParsedLibrary, Track};

/// What a two-way sync writes into Rekordbox.
#[derive(Debug, Clone, Default)]
pub struct ReverseWrites {
    pub metadata: Vec<MetadataUpdate>,
    pub ratings: Vec<(String, u8)>,
    pub edits: Vec<PerformanceEdit>,
    pub playlists: super::playlists::PlaylistPlan,
}

impl ReverseWrites {
    pub fn is_empty(&self) -> bool {
        self.metadata.is_empty()
            && self.ratings.is_empty()
            && self.edits.is_empty()
            && self.playlists.is_empty()
    }
}

/// Milliseconds to add to an Engine position for Rekordbox's timeline.
pub(crate) fn engine_to_rekordbox_ms(rb: &Track, en: &Track) -> f64 {
    let rate = rb
        .sample_rate_hz
        .or(en.sample_rate_hz)
        .map(f64::from)
        .unwrap_or(44_100.0);
    mp3_offset_samples(rb).map_or(0.0, |(samples, _)| samples / rate * 1000.0)
}

/// Loops this close (start and end) are the same loop.
const SAME_LOOP_MS: f64 = 10.0;

/// The loops Rekordbox should have after Engine's changed. Engine's saved
/// loops (positions moved by `shift` onto Rekordbox's timeline) become hot
/// loops on the same pad, except one that is the same loop as a Rekordbox
/// loop already, which keeps that loop's kind (a memory loop Rekordbox sent
/// to Engine stays a memory loop). Engine has no memory loops of its own, so
/// Rekordbox's memory loops that Engine doesn't hold are kept: a memory loop
/// deleted in Engine is not deleted in Rekordbox, as with memory cues.
pub(crate) fn loops_back(rb: &Track, en: &Track, shift: f64) -> Vec<Loop> {
    let same = |a: &Loop, b: &Loop| {
        (a.start_ms - b.start_ms).abs() <= SAME_LOOP_MS
            && (a.end_ms - b.end_ms).abs() <= SAME_LOOP_MS
    };
    let mut list: Vec<Loop> = en
        .loops
        .iter()
        .map(|l| {
            let mut l = l.clone();
            l.start_ms += shift;
            l.end_ms += shift;
            if let Some(kept) = rb.loops.iter().find(|r| same(r, &l)) {
                l.slot = kept.slot;
            }
            l
        })
        .collect();
    let kept: Vec<Loop> = rb
        .loops
        .iter()
        .filter(|r| r.slot.is_none() && !list.iter().any(|l| same(l, r)))
        .cloned()
        .collect();
    list.extend(kept);
    list
}

/// A field's name in the tags JSON (`state::Group::Tags`).
pub(crate) fn tag_name(f: Field) -> &'static str {
    match f {
        Field::Title => "title",
        Field::Artist => "artist",
        Field::Album => "album",
        Field::Genre => "genre",
        Field::Label => "label",
        Field::Remixer => "remixer",
        Field::Comment => "comment",
        Field::Year => "year",
    }
}

/// Build the writes for `memory.reverse`.
pub fn plan(memory: &Memory, source: &ParsedLibrary, target: &ParsedLibrary) -> ReverseWrites {
    let sources: HashMap<String, &Track> = source
        .tracks
        .iter()
        .map(|(_, t)| (path_key(&t.location), t))
        .collect();
    let targets: HashMap<&String, &Track> = target.tracks.iter().map(|(id, t)| (id, t)).collect();
    let mut out = ReverseWrites {
        playlists: memory.playlists.clone(),
        ..ReverseWrites::default()
    };
    for (key, r) in &memory.reverse {
        let (Some(rb), Some(en)) = (sources.get(key), targets.get(&r.target_id)) else {
            continue;
        };
        let groups = &r.groups;
        if groups.contains(&Group::Tags) {
            // Only the fields Engine changed (year and key aren't written to
            // Rekordbox yet).
            let fields: Vec<(Field, String)> = Field::TEXT
                .iter()
                .filter(|f| r.tag_fields.iter().any(|n| n == tag_name(**f)))
                .map(|f| (*f, f.get(en).to_string()))
                .collect();
            if !fields.is_empty() {
                out.metadata.push(MetadataUpdate {
                    location: rb.location.clone(),
                    fields,
                    file_bytes: None,
                });
            }
        }
        if groups.contains(&Group::Rating) {
            out.ratings
                .push((rb.location.clone(), en.rating.unwrap_or(0)));
        }
        let cues = groups.contains(&Group::Cues);
        let loops = groups.contains(&Group::Loops);
        let grid = groups.contains(&Group::Grid);
        if cues || loops || grid {
            let shift = engine_to_rekordbox_ms(rb, en);
            out.edits.push(PerformanceEdit {
                location: rb.location.clone(),
                cues: cues.then(|| {
                    let mut list: Vec<_> = en
                        .cues
                        .iter()
                        .filter(|c| c.slot.is_some())
                        .map(|c| {
                            let mut c = c.clone();
                            c.position_ms += shift;
                            c
                        })
                        .collect();
                    // Engine has no memory cues: keep Rekordbox's.
                    list.extend(rb.cues.iter().filter(|c| c.slot.is_none()).cloned());
                    list
                }),
                loops: loops.then(|| loops_back(rb, en, shift)),
                beatgrid: grid.then(|| {
                    en.beatgrid
                        .iter()
                        .map(|m| {
                            let mut m = m.clone();
                            m.position_ms += shift;
                            m
                        })
                        .collect()
                }),
            });
        }
    }
    out
}

/// The playlist writer's edits for `plan`: renames, then new folders and
/// playlists (parents first), then tracks. Paths name existing playlists
/// (looked up in `db`) or ones created in the same batch.
fn playlist_edits(db: &Path, plan: &super::playlists::PlaylistPlan) -> Result<Vec<PlaylistEdit>> {
    use super::playlists::parent;
    let ids = crate::convert::rekordbox_playlists::ids_by_path(db)?;
    let mut renamed: HashMap<String, String> = HashMap::new();
    let mut edits = Vec::new();
    for (old, new) in &plan.rename {
        let Some(id) = ids.get(old) else { continue };
        let name = new.rsplit(super::playlists::SEP).next().unwrap_or(new);
        edits.push(PlaylistEdit::Rename {
            playlist: PlaylistRef::Id(id.clone()),
            name: name.to_string(),
        });
        renamed.insert(new.clone(), id.clone());
    }
    let reference = |path: &str| -> Option<PlaylistRef> {
        ids.get(path)
            .or_else(|| renamed.get(path))
            .map(|id| PlaylistRef::Id(id.clone()))
            .or_else(|| {
                plan.create
                    .iter()
                    .any(|(c, _)| c == path)
                    .then(|| PlaylistRef::New(path.to_string()))
            })
    };
    for (path, folder) in &plan.create {
        let p = parent(path);
        let parent_ref = if p.is_empty() {
            None
        } else {
            match reference(p) {
                Some(r) => Some(r),
                None => continue, // parent missing: skip rather than misplace
            }
        };
        let name = path.rsplit(super::playlists::SEP).next().unwrap_or(path);
        edits.push(PlaylistEdit::Create {
            key: path.clone(),
            parent: parent_ref,
            name: name.to_string(),
            folder: *folder,
            position: None,
            after: None,
        });
    }
    for (path, tracks) in &plan.set_tracks {
        if let Some(r) = reference(path) {
            edits.push(PlaylistEdit::SetTracks {
                playlist: r,
                locations: tracks.clone(),
            });
        }
    }
    Ok(edits)
}

/// Write `writes` into Rekordbox's `master.db` (covered by `proof`). Each
/// writer checks its work and restores the backup if anything is off, so
/// a failure leaves Rekordbox as it was before the sync.
pub fn apply(
    db: &Path,
    writes: &ReverseWrites,
    proof: &BackupProof,
    backups_root: &Path,
) -> Result<()> {
    if !writes.metadata.is_empty() {
        writer::update_metadata(db, &writes.metadata, proof, backups_root)?;
    }
    if !writes.ratings.is_empty() {
        writer::update_ratings(db, &writes.ratings, proof, backups_root)?;
    }
    if !writes.edits.is_empty() {
        let plan = writer::plan_cue_edits(db, &writes.edits)?;
        let selected: Vec<String> = writes.edits.iter().map(|e| e.location.clone()).collect();
        writer::apply_cue_edits(db, &writes.edits, &selected, &plan, proof, backups_root)?;
    }
    if !writes.playlists.is_empty() {
        let edits = playlist_edits(db, &writes.playlists)?;
        crate::convert::rekordbox_playlists::apply_playlist_edits(db, &edits, proof, backups_root)?;
    }
    log::info!(
        "two-way sync into {}: {} track info, {} ratings, {} cue/loop/grid changes, {} playlist changes",
        db.display(),
        writes.metadata.len(),
        writes.ratings.len(),
        writes.edits.len(),
        writes.playlists.rename.len()
            + writes.playlists.create.len()
            + writes.playlists.set_tracks.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lp(slot: Option<u8>, start: f64, end: f64) -> Loop {
        Loop {
            slot,
            start_ms: start,
            end_ms: end,
            name: String::new(),
            color: None,
        }
    }

    fn with(loops: Vec<Loop>) -> Track {
        Track {
            loops,
            ..Track::default()
        }
    }

    #[test]
    fn engine_loops_become_hot_loops_and_rekordbox_memory_loops_stay() {
        let rb = with(vec![
            lp(Some(0), 1000.0, 2000.0), // hot loop, also in Engine
            lp(None, 5000.0, 6000.0),    // memory loop, not in Engine
            lp(None, 8000.0, 9000.0),    // memory loop Engine holds in slot 3
        ]);
        let en = with(vec![
            lp(Some(0), 1000.0, 2000.0),
            lp(Some(2), 3000.0, 3500.0), // new in Engine
            lp(Some(3), 8000.0, 9000.0),
        ]);
        let got = loops_back(&rb, &en, 0.0);
        assert_eq!(got.len(), 4);
        assert!(got.contains(&lp(Some(0), 1000.0, 2000.0)));
        assert!(
            got.contains(&lp(Some(2), 3000.0, 3500.0)),
            "new loop: its pad"
        );
        assert!(
            got.contains(&lp(None, 8000.0, 9000.0)),
            "a memory loop stays a memory loop"
        );
        assert!(got.contains(&lp(None, 5000.0, 6000.0)), "kept");
    }

    #[test]
    fn positions_move_onto_rekordboxs_timeline() {
        let rb = with(vec![]);
        let en = with(vec![lp(Some(1), 1000.0, 2000.0)]);
        let got = loops_back(&rb, &en, 52.0);
        assert_eq!(got, vec![lp(Some(1), 1052.0, 2052.0)]);
    }

    #[test]
    fn loops_deleted_in_engine_leave_rekordbox_but_memory_loops_stay() {
        let rb = with(vec![lp(Some(0), 1000.0, 2000.0), lp(None, 5000.0, 6000.0)]);
        let en = with(vec![]);
        assert_eq!(loops_back(&rb, &en, 0.0), vec![lp(None, 5000.0, 6000.0)]);
    }
}
