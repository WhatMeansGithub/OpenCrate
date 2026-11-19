//! Taking changes to a song's data made in Rekordbox or Engine DJ (star
//! rating, track info, cues, loops, beatgrid) back into OpenCrate.
//!
//! Each library keeps a baseline per song and field group: what the library
//! held when it was last in step with OpenCrate (`sync::state`). A group
//! that differs from its baseline was changed in the library since, and its
//! value is taken over. Songs the library gained since (no baseline) are
//! new. Nothing is taken for a song OpenCrate has changes waiting for
//! (`skip`): OpenCrate's own change goes out first and wins.
//!
//! The first time a library is looked at only the baselines are recorded;
//! only changes made after that count.

use std::collections::{HashMap, HashSet};

use super::LibraryRef;
use super::identity::{self, path_key};
use super::reverse::{engine_to_rekordbox_ms, tag_name};
use super::state::{self, Group};
use crate::Result;
use crate::cleanup::Field;
use crate::convert::engine_dj::MetadataUpdate;
use crate::library::{Library, TrackEdits};
use crate::model::{ParsedLibrary, Track};

/// What changed in a library since it was last in step.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    pub ratings: Vec<(String, u8)>,
    pub tags: Vec<MetadataUpdate>,
    /// Cues, loops and beatgrid to keep as OpenCrate's own, by location.
    pub edits: Vec<(String, TrackEdits)>,
    /// Songs the library gained that OpenCrate doesn't have.
    pub new_tracks: Vec<Track>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.ratings.is_empty()
            && self.tags.is_empty()
            && self.edits.is_empty()
            && self.new_tracks.is_empty()
    }

    pub fn count(&self) -> usize {
        self.ratings.len() + self.tags.len() + self.edits.len() + self.new_tracks.len()
    }
}

/// Does OpenCrate's own library have a song at this location?
fn own_has(lib: &Library, location: &str) -> Result<bool> {
    lib.own_has_location(location)
}

/// Compare `parsed` (library `t`, read now) with its baselines. `engine`:
/// positions are Engine's and are moved to Rekordbox's timeline (what
/// OpenCrate keeps). `skip`: path keys of songs OpenCrate has waiting
/// changes for. `Ok(None)`: no baselines yet (first time); `record` them.
pub fn detect(
    lib: &mut Library,
    t: &LibraryRef,
    parsed: &ParsedLibrary,
    engine: bool,
    skip: &HashSet<String>,
) -> Result<Option<Changes>> {
    let tx = lib.conn_mut().transaction()?;
    let (library_id, links, report) = identity::link(&tx, t, parsed)?;
    let any: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM baselines WHERE library_id = ?1)",
        [library_id],
        |r| r.get(0),
    )?;
    if !any {
        tx.commit()?;
        return Ok(None);
    }
    let mut out = Changes::default();
    let mut new_locations: Vec<&Track> = Vec::new();
    let mut moved: Vec<(&Track, bool, bool, bool)> = Vec::new(); // track, cues/loops, grid
    for (track_id, tr) in &parsed.tracks {
        let Some(&linked) = links.get(track_id) else {
            continue;
        };
        if skip.contains(&path_key(&tr.location)) {
            continue;
        }
        let none_yet = state::baseline(&tx, library_id, linked, Group::File)?.is_none();
        if none_yet {
            // A moved copy of a song OpenCrate has is not a new song.
            if !report.relinked.contains(track_id) {
                new_locations.push(tr);
            }
            continue;
        }
        let changed = |g: Group| -> Result<bool> {
            Ok(match state::baseline(&tx, library_id, linked, g)? {
                Some(base) => base != g.value(tr),
                None => false,
            })
        };
        if changed(Group::Rating)? {
            out.ratings
                .push((tr.location.clone(), tr.rating.unwrap_or(0)));
        }
        if changed(Group::Tags)? {
            let base: serde_json::Value = state::baseline(&tx, library_id, linked, Group::Tags)?
                .and_then(|b| serde_json::from_str(&b).ok())
                .unwrap_or_default();
            let fields: Vec<(Field, String)> = Field::TEXT
                .iter()
                .filter(|f| {
                    let was = base
                        .get(tag_name(**f))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    f.get(tr) != was
                })
                .map(|f| (*f, f.get(tr).to_string()))
                .collect();
            if !fields.is_empty() {
                out.tags.push(MetadataUpdate {
                    location: tr.location.clone(),
                    fields,
                    file_bytes: None,
                });
            }
        }
        let cues = changed(Group::Cues)? || changed(Group::Loops)?;
        let grid = changed(Group::Grid)?;
        if cues || grid {
            moved.push((tr, cues, grid, false));
        }
    }
    tx.commit()?;

    // OpenCrate's own cues, loops and grid for these songs: Engine has no
    // memory cues (they are kept when its hot cues come in), and a value
    // that is the same within rounding isn't a change (positions travel
    // between two timelines).
    type Own = (
        Vec<crate::model::Cue>,
        Vec<crate::model::Loop>,
        Vec<crate::model::BeatMarker>,
    );
    let own: HashMap<String, Own> = if moved.is_empty() {
        HashMap::new()
    } else {
        lib.own_export_library()?
            .tracks
            .into_iter()
            .map(|(_, t)| (path_key(&t.location), (t.cues, t.loops, t.beatgrid)))
            .collect()
    };
    for (tr, cues, grid, _) in moved {
        let shift = if engine {
            engine_to_rekordbox_ms(
                &Track {
                    location: tr.location.clone(),
                    sample_rate_hz: tr.sample_rate_hz,
                    ..Track::default()
                },
                tr,
            )
        } else {
            0.0
        };
        let mut edits = TrackEdits::default();
        if cues {
            let mut list: Vec<_> = tr
                .cues
                .iter()
                .map(|c| {
                    let mut c = c.clone();
                    c.position_ms += shift;
                    c
                })
                .collect();
            if engine && let Some((own, _, _)) = own.get(&path_key(&tr.location)) {
                list.extend(own.iter().filter(|c| c.slot.is_none()).cloned());
            }
            edits.cues = Some(list);
            edits.loops = Some(
                tr.loops
                    .iter()
                    .map(|l| {
                        let mut l = l.clone();
                        l.start_ms += shift;
                        l.end_ms += shift;
                        l
                    })
                    .collect(),
            );
        }
        if grid {
            edits.beatgrid = Some(
                tr.beatgrid
                    .iter()
                    .map(|m| {
                        let mut m = m.clone();
                        m.position_ms += shift;
                        m
                    })
                    .collect(),
            );
        }
        // Nothing new when OpenCrate already has the same (within rounding).
        if let Some((cues_own, loops_own, grid_own)) = own.get(&path_key(&tr.location)) {
            if edits.cues.as_ref().is_some_and(|c| same_cues(c, cues_own))
                && edits
                    .loops
                    .as_ref()
                    .is_none_or(|l| same_loops(l, loops_own))
            {
                edits.cues = None;
                edits.loops = None;
            }
            if edits
                .beatgrid
                .as_ref()
                .is_some_and(|g| same_grid(g, grid_own))
            {
                edits.beatgrid = None;
            }
            if edits.cues.is_none() && edits.loops.is_none() && edits.beatgrid.is_none() {
                continue;
            }
        }
        // Keep what OpenCrate already has for the groups that didn't change.
        let have = lib.track_edits(&tr.location)?;
        edits.cues = edits.cues.or(have.cues);
        edits.loops = edits.loops.or(have.loops);
        edits.beatgrid = edits.beatgrid.or(have.beatgrid);
        out.edits.push((tr.location.clone(), edits));
    }
    for tr in new_locations {
        if !own_has(lib, &tr.location)? && std::path::Path::new(&tr.location).is_file() {
            out.new_tracks.push(tr.clone());
        }
    }
    Ok(Some(out))
}

/// Remember the library's songs as they are now: it is in step with OpenCrate.
pub fn record(lib: &mut Library, t: &LibraryRef, parsed: &ParsedLibrary) -> Result<()> {
    let tx = lib.conn_mut().transaction()?;
    let (library_id, links, _) = identity::link(&tx, t, parsed)?;
    state::record_baselines(&tx, library_id, &links, parsed, None, &HashSet::new(), None)?;
    tx.commit()?;
    Ok(())
}

const TOLERANCE_MS: f64 = 2.0;

fn same_cues(a: &[crate::model::Cue], b: &[crate::model::Cue]) -> bool {
    let sort = |v: &[crate::model::Cue]| {
        let mut v = v.to_vec();
        v.sort_by(|x, y| x.position_ms.total_cmp(&y.position_ms));
        v
    };
    let (a, b) = (sort(a), sort(b));
    a.len() == b.len()
        && a.iter()
            .zip(&b)
            .all(|(x, y)| x.slot == y.slot && (x.position_ms - y.position_ms).abs() <= TOLERANCE_MS)
}

fn same_loops(a: &[crate::model::Loop], b: &[crate::model::Loop]) -> bool {
    let sort = |v: &[crate::model::Loop]| {
        let mut v = v.to_vec();
        v.sort_by(|x, y| x.start_ms.total_cmp(&y.start_ms));
        v
    };
    let (a, b) = (sort(a), sort(b));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(x, y)| {
            x.slot == y.slot
                && (x.start_ms - y.start_ms).abs() <= TOLERANCE_MS
                && (x.end_ms - y.end_ms).abs() <= TOLERANCE_MS
        })
}

fn same_grid(a: &[crate::model::BeatMarker], b: &[crate::model::BeatMarker]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            (x.position_ms - y.position_ms).abs() <= TOLERANCE_MS && (x.bpm - y.bpm).abs() < 0.01
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Cue;

    fn cue(slot: u8, ms: f64) -> Cue {
        Cue {
            slot: Some(slot),
            position_ms: ms,
            name: String::new(),
            color: None,
        }
    }

    fn track(dir: &std::path::Path, name: &str) -> Track {
        let path = dir.join(format!("{name}.mp3"));
        std::fs::write(&path, b"x").unwrap();
        Track {
            title: name.into(),
            artist: "A".into(),
            location: path.to_string_lossy().into_owned(),
            rating: Some(2),
            ..Track::default()
        }
    }

    #[test]
    fn what_changed_in_a_library_since_the_baseline_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let mut parsed = ParsedLibrary {
            tracks: vec![
                ("1".into(), track(dir.path(), "one")),
                ("2".into(), track(dir.path(), "two")),
            ],
            playlists: vec![],
        };
        lib.import(
            crate::model::SourceKind::RekordboxDb,
            "/rb",
            "Rekordbox",
            &parsed,
            None,
        )
        .unwrap();
        let reference = LibraryRef::new("rekordbox_db", "/rb");
        let none = HashSet::new();
        // First look: nothing to compare with yet.
        assert!(
            detect(&mut lib, &reference, &parsed, false, &none)
                .unwrap()
                .is_none()
        );
        record(&mut lib, &reference, &parsed).unwrap();
        assert!(
            detect(&mut lib, &reference, &parsed, false, &none)
                .unwrap()
                .unwrap()
                .is_empty()
        );

        // Rekordbox changes: a rating, a title, a cue, and a song is added.
        parsed.tracks[0].1.rating = Some(5);
        parsed.tracks[1].1.title = "Two (edit)".into();
        parsed.tracks[1].1.cues.push(Cue {
            slot: Some(0),
            position_ms: 5000.0,
            name: String::new(),
            color: None,
        });
        parsed.tracks.push(("3".into(), track(dir.path(), "three")));
        let got = detect(&mut lib, &reference, &parsed, false, &none)
            .unwrap()
            .unwrap();
        assert_eq!(got.ratings, vec![(parsed.tracks[0].1.location.clone(), 5)]);
        assert_eq!(got.tags.len(), 1);
        assert_eq!(
            got.tags[0].fields,
            vec![(Field::Title, "Two (edit)".to_string())]
        );
        assert_eq!(got.edits.len(), 1);
        assert_eq!(got.edits[0].1.cues.as_ref().unwrap().len(), 1);
        assert_eq!(got.new_tracks.len(), 1);

        // A song OpenCrate has changes waiting for is left alone.
        let waiting: HashSet<String> = [path_key(&parsed.tracks[0].1.location)].into();
        let got = detect(&mut lib, &reference, &parsed, false, &waiting)
            .unwrap()
            .unwrap();
        assert!(got.ratings.is_empty());

        // Once recorded, it's in step again.
        record(&mut lib, &reference, &parsed).unwrap();
        assert!(
            detect(&mut lib, &reference, &parsed, false, &none)
                .unwrap()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn cues_equal_within_rounding_are_the_same() {
        assert!(same_cues(&[cue(0, 1000.0)], &[cue(0, 1001.0)]));
        assert!(!same_cues(&[cue(0, 1000.0)], &[cue(0, 1010.0)]));
        assert!(!same_cues(&[cue(0, 1000.0)], &[cue(1, 1000.0)]));
        assert!(!same_cues(&[cue(0, 1000.0)], &[]));
    }
}
