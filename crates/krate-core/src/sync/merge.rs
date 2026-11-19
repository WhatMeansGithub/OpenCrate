//! Step 2 of the two-way design: what changed where since the last sync,
//! and what a sync should do about it. Compares each library with its
//! baseline per field group:
//!
//! - changed only in the source → written to the target (even in Merge
//!   mode: it's an edit, not a gap);
//! - changed only in the target → kept, and remembered (its baseline
//!   isn't updated) so a later sync the other way can carry it;
//! - changed in both, differently → a conflict, settled by the group's
//!   rule (Settings) or by the user in the preview;
//! - removed cues and loops are passed on only with automatic sync on.
//!
//! Reads OpenCrate's database only; nothing is written here.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::LibraryRef;
use super::identity::{self, Suggestion, path_key};
use super::state::{self, Group};
use crate::Result;
use crate::library::Library;
use crate::model::{Cue, Loop, ParsedLibrary, Track};

/// The groups a sync compares.
pub const SYNCED: [Group; 5] = [
    Group::Tags,
    Group::Rating,
    Group::Cues,
    Group::Loops,
    Group::Grid,
];

/// How a conflict in a group is settled (Settings → Sync).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// List it in the preview; nothing is written until the user picks.
    Ask,
    /// The library that changed the track most recently wins (asks when
    /// an app doesn't say when). The default: syncing needs no choices.
    #[default]
    Newest,
    /// The library synced from always wins.
    Source,
    /// The library synced into always wins.
    Target,
    /// Cues and loops: keep both sides' (the target's, plus the source's
    /// in free slots). Other groups ask instead.
    Combine,
}

/// One rule per group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub tags: Rule,
    pub rating: Rule,
    pub cues: Rule,
    pub loops: Rule,
    pub grid: Rule,
}

impl Rules {
    pub fn get(&self, g: Group) -> Rule {
        match g {
            Group::Tags => self.tags,
            Group::Rating => self.rating,
            Group::Cues => self.cues,
            Group::Loops => self.loops,
            Group::Grid | Group::File => self.grid,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Source,
    Target,
}

/// The user's pick for one conflict in the preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    /// The source track's location.
    pub location: String,
    pub group: Group,
    pub keep: Side,
}

/// A track and group changed differently in both libraries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conflict {
    pub location: String,
    pub title: String,
    pub group: Group,
    /// Short descriptions of each side's version.
    pub source: String,
    pub target: String,
    /// The user's pick so far, if any.
    pub choice: Option<Side>,
}

/// Groups a two-way sync can copy from the target back into the source.
/// Loops come back as hot loops on the same pad (Rekordbox's writer turns
/// one into a memory loop when a hot cue already sits on that pad); see
/// `reverse::loops_back`.
pub const REVERSIBLE: [Group; 5] = [
    Group::Tags,
    Group::Rating,
    Group::Cues,
    Group::Loops,
    Group::Grid,
];

/// What the sync memory found, for the preview.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TwoWayReport {
    /// Changes made in the source since the last sync, written now.
    pub source_changes: usize,
    /// Two-way: changes made in the target, copied back into the source
    /// ("Title · rating").
    pub copied_back: Vec<String>,
    /// Changes made in the target since the last sync, kept as they are.
    pub target_changes_kept: usize,
    /// Cue or loop removals in the source not passed on (automatic sync
    /// is off).
    pub removals_not_passed_on: usize,
    /// Conflicts settled by a rule from Settings.
    pub settled_by_rule: usize,
    /// Conflicts the user decides ("Ask me").
    pub conflicts: Vec<Conflict>,
    /// Two-way: playlist changes made in the target, copied into the source.
    pub playlists_copied_back: Vec<String>,
    /// Two-way: playlists changed in both libraries; the source's stays.
    pub playlists_kept: Vec<String>,
    /// Two-way: tracks in the target's playlists the source doesn't have.
    pub playlist_tracks_not_in_source: usize,
    /// Target tracks that look like moved copies of known songs.
    pub probably_moved: Vec<Suggestion>,
}

/// What to do with one source track's groups in the target.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackPlan {
    /// Write these from the source, replacing the target's.
    pub write: Vec<Group>,
    /// Leave these alone in the target.
    pub keep: Vec<Group>,
    /// With `Group::Tags` in `write`: the fields that changed (names as in
    /// the tags JSON: "title", "artist", …); only these are written.
    pub tag_fields: Vec<String>,
}

/// The track info fields that differ between two tags values (JSON from
/// `Group::Tags`), e.g. `["title"]`.
pub fn changed_tag_fields(before: &str, after: &str) -> Vec<String> {
    let (Ok(serde_json::Value::Object(b)), Ok(serde_json::Value::Object(a))) =
        (serde_json::from_str(before), serde_json::from_str(after))
    else {
        return Vec::new();
    };
    a.iter()
        .filter(|(k, v)| b.get(*k) != Some(*v))
        .map(|(k, _)| k.clone())
        .collect()
}

/// One track's changes to copy back into the source.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reverse {
    /// The target track's id.
    pub target_id: String,
    pub groups: Vec<Group>,
    /// With `Group::Tags`: the fields the target changed.
    pub tag_fields: Vec<String>,
}

/// The sync memory's plan, handed to a writer (`SyncOptions::memory`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Memory {
    /// By the source track's location (`identity::path_key`).
    pub tracks: HashMap<String, TrackPlan>,
    pub report: TwoWayReport,
    /// Baselines to leave as they are after the sync, per library.
    pub skip_source: HashSet<(i64, Group)>,
    pub skip_target: HashSet<(i64, Group)>,
    /// Two-way: what to copy from the target track back into the source
    /// track, by the source track's location (`identity::path_key`).
    pub reverse: HashMap<String, Reverse>,
    /// Two-way: the target's playlist changes for the source.
    pub playlists: super::playlists::PlaylistPlan,
}

impl Memory {
    pub fn plan_for(&self, location: &str) -> Option<&TrackPlan> {
        self.tracks.get(&path_key(location))
    }
}

/// Removed cues or loops: an item in `before` with no item at the same
/// slot and position in `after` (a colour or name change isn't one).
fn has_removals(group: Group, before: &str, after: &str) -> bool {
    fn keys<T: serde::de::DeserializeOwned>(
        json: &str,
        key: impl Fn(&T) -> String,
    ) -> Option<HashSet<String>> {
        let items: Vec<T> = serde_json::from_str(json).ok()?;
        Some(items.iter().map(key).collect())
    }
    let (b, a) = match group {
        Group::Cues => {
            let k = |c: &Cue| format!("{:?}@{}", c.slot, c.position_ms.round());
            (keys(before, k), keys(after, k))
        }
        Group::Loops => {
            let k = |l: &Loop| format!("{:?}@{}-{}", l.slot, l.start_ms.round(), l.end_ms.round());
            (keys(before, k), keys(after, k))
        }
        _ => return false,
    };
    match (b, a) {
        (Some(b), Some(a)) => !b.is_subset(&a),
        _ => false,
    }
}

fn group_label(g: Group) -> &'static str {
    match g {
        Group::Tags => "info",
        Group::Rating => "rating",
        Group::Cues => "cues",
        Group::Loops => "loops",
        Group::Grid => "grid",
        Group::File => "file",
    }
}

/// "Artist – Title", or just the title.
fn name(t: &Track) -> String {
    if t.artist.trim().is_empty() {
        t.title.clone()
    } else {
        format!("{} – {}", t.artist, t.title)
    }
}

/// A short description of a track's version of a group.
pub fn describe(group: Group, t: &Track) -> String {
    match group {
        Group::Tags => {
            let mut s = name(t);
            for (label, v) in [
                ("album", &t.album),
                ("genre", &t.genre),
                ("label", &t.label),
            ] {
                if !v.is_empty() {
                    s.push_str(&format!(" · {label}: {v}"));
                }
            }
            s
        }
        Group::Rating => match t.rating {
            Some(r) if r > 0 => "★".repeat(usize::from(r.min(5))),
            _ => "no rating".into(),
        },
        Group::Cues => {
            let hot = t.cues.iter().filter(|c| c.slot.is_some()).count();
            let memory = t.cues.len() - hot;
            format!("{hot} hot cues, {memory} memory cues")
        }
        Group::Loops => format!("{} loops", t.loops.len()),
        Group::Grid => match t.beatgrid.first() {
            Some(m) => format!("{:.2} BPM from {:.3} s", m.bpm, m.position_ms / 1000.0),
            None => "no grid".into(),
        },
        Group::File => String::new(),
    }
}

fn library_id(tx: &rusqlite::Transaction, lib: &LibraryRef) -> Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    Ok(tx
        .query_row(
            "SELECT id FROM sync_libraries WHERE kind = ?1 AND path = ?2",
            rusqlite::params![lib.kind, lib.path],
            |r| r.get(0),
        )
        .optional()?)
}

/// How a sync runs, for [`compare`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mode {
    /// Pass removed cues and loops on (automatic sync only).
    pub allow_removals: bool,
    /// Also copy the target's changes back into the source.
    pub two_way: bool,
}

/// Compare both libraries with their baselines and plan the sync from
/// `source` into `target` (and back, with `mode.two_way`). Read-only:
/// linking runs in a transaction that's rolled back (the real links are
/// recorded after the sync).
#[allow(clippy::too_many_arguments)]
pub fn compare(
    library: &mut Library,
    from: &LibraryRef,
    source: &ParsedLibrary,
    to: &LibraryRef,
    target: &ParsedLibrary,
    rules: &Rules,
    resolutions: &[Resolution],
    mode: Mode,
) -> Result<Memory> {
    let allow_removals = mode.allow_removals;
    let back = |g: Group| mode.two_way && REVERSIBLE.contains(&g);
    let mut memory = Memory::default();
    let tx = library.conn_mut().transaction()?;
    // Only libraries synced before have baselines to compare with.
    let known = (library_id(&tx, from)?, library_id(&tx, to)?);
    let (_, source_links, _) = identity::link(&tx, from, source)?;
    let (_, target_links, target_report) = identity::link(&tx, to, target)?;
    memory.report.probably_moved = target_report.probably_moved;
    let (Some(source_lib), Some(target_lib)) = known else {
        return Ok(memory); // first sync between these: nothing to compare
    };

    let mut target_by_linked: HashMap<i64, (&String, &Track)> = HashMap::new();
    for (id, t) in &target.tracks {
        if let Some(&l) = target_links.get(id) {
            target_by_linked.insert(l, (id, t));
        }
    }
    if mode.two_way
        && let (Some(sb), Some(tb)) = (
            super::playlists::load(&tx, source_lib)?,
            super::playlists::load(&tx, target_lib)?,
        )
    {
        use super::playlists::{plan, snapshot};
        let have: HashSet<String> = source
            .tracks
            .iter()
            .map(|(_, t)| path_key(&t.location))
            .collect();
        let p = plan(&snapshot(source), &sb, &snapshot(target), &tb, &|l| {
            have.contains(&path_key(l))
        });
        memory.report.playlists_copied_back = p.report.clone();
        memory.report.playlists_kept = p.kept_both_changed.clone();
        memory.report.playlist_tracks_not_in_source = p.tracks_not_in_source;
        memory.playlists = p;
    }
    let picked: HashMap<(String, Group), Side> = resolutions
        .iter()
        .map(|r| ((path_key(&r.location), r.group), r.keep))
        .collect();

    for (id, s) in &source.tracks {
        let Some(&linked) = source_links.get(id) else {
            continue;
        };
        let Some(&(target_id, t)) = target_by_linked.get(&linked) else {
            continue;
        };
        let key = path_key(&s.location);
        let mut plan = TrackPlan::default();
        let mut reverse = Vec::new();
        let mut reverse_fields = Vec::new();
        for g in SYNCED {
            let (Some(sb), Some(tb)) = (
                state::baseline(&tx, source_lib, linked, g)?,
                state::baseline(&tx, target_lib, linked, g)?,
            ) else {
                continue; // never synced: today's rules (fill gaps)
            };
            let (sv, tv) = (g.value(s), g.value(t));
            let (source_changed, target_changed) = (sv != sb, tv != tb);
            match (source_changed, target_changed) {
                (false, false) => {}
                (true, false) => {
                    if !allow_removals && has_removals(g, &sb, &sv) {
                        // The source's baseline records the removal; the
                        // target keeps the item (and gets any additions).
                        memory.report.removals_not_passed_on += 1;
                    } else {
                        plan.write.push(g);
                        if g == Group::Tags {
                            plan.tag_fields = changed_tag_fields(&sb, &sv);
                        }
                        memory.report.source_changes += 1;
                    }
                }
                (false, true) => {
                    plan.keep.push(g);
                    if back(g) {
                        reverse.push(g);
                        if g == Group::Tags {
                            reverse_fields = changed_tag_fields(&tb, &tv);
                        }
                    } else {
                        memory.skip_target.insert((linked, g));
                        memory.report.target_changes_kept += 1;
                    }
                }
                (true, true) if sv == tv => {} // both made the same change
                (true, true) => {
                    let rule = match rules.get(g) {
                        Rule::Combine if !matches!(g, Group::Cues | Group::Loops) => Rule::Ask,
                        Rule::Newest => match (s.edited_at, t.edited_at) {
                            (Some(a), Some(b)) if a != b => {
                                if a > b {
                                    Rule::Source
                                } else {
                                    Rule::Target
                                }
                            }
                            _ => Rule::Ask,
                        },
                        r => r,
                    };
                    let choice = match rule {
                        Rule::Ask => picked.get(&(key.clone(), g)).copied(),
                        Rule::Source => Some(Side::Source),
                        Rule::Target => Some(Side::Target),
                        Rule::Combine | Rule::Newest => None,
                    };
                    if rule == Rule::Ask {
                        memory.report.conflicts.push(Conflict {
                            location: s.location.clone(),
                            title: name(s),
                            group: g,
                            source: describe(g, s),
                            target: describe(g, t),
                            choice,
                        });
                    } else {
                        memory.report.settled_by_rule += 1;
                    }
                    match (rule, choice) {
                        (Rule::Combine, _) => {}
                        (_, Some(Side::Source)) => {
                            plan.write.push(g);
                            if g == Group::Tags {
                                plan.tag_fields = changed_tag_fields(&sb, &sv);
                            }
                        }
                        (_, Some(Side::Target)) => {
                            // The target's version stays; two-way copies it
                            // into the source, else it's still to be carried
                            // the other way.
                            plan.keep.push(g);
                            if back(g) {
                                reverse.push(g);
                                if g == Group::Tags {
                                    reverse_fields = changed_tag_fields(&tb, &tv);
                                }
                            } else {
                                memory.skip_target.insert((linked, g));
                            }
                        }
                        (_, None) => {
                            // Undecided: nothing is written, and both changes
                            // are seen again next time.
                            plan.keep.push(g);
                            memory.skip_source.insert((linked, g));
                            memory.skip_target.insert((linked, g));
                        }
                    }
                }
            }
        }
        if !reverse.is_empty() {
            let what: Vec<&str> = reverse.iter().map(|g| group_label(*g)).collect();
            memory
                .report
                .copied_back
                .push(format!("{} · {}", name(t), what.join(", ")));
            memory.reverse.insert(
                key.clone(),
                Reverse {
                    target_id: target_id.clone(),
                    groups: reverse,
                    tag_fields: reverse_fields,
                },
            );
        }
        if plan != TrackPlan::default() {
            memory.tracks.insert(key, plan);
        }
    }
    drop(tx); // rolls back the trial links
    Ok(memory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::{LibraryRef, Side as RecordSide, record_after_sync};

    fn track(location: &str) -> Track {
        Track {
            title: "Song".into(),
            artist: "Artist".into(),
            location: location.into(),
            rating: Some(3),
            cues: vec![Cue {
                slot: Some(0),
                position_ms: 1000.0,
                name: String::new(),
                color: None,
            }],
            ..Track::default()
        }
    }

    fn lib(t: Track) -> ParsedLibrary {
        ParsedLibrary {
            tracks: vec![("1".into(), t)],
            playlists: Vec::new(),
        }
    }

    struct Setup {
        library: Library,
        rb: LibraryRef,
        en: LibraryRef,
    }

    /// Two libraries holding the same track, synced once.
    fn synced() -> Setup {
        let mut library = Library::open_in_memory().unwrap();
        let rb = LibraryRef::new("rekordbox_db", "/rb/master.db");
        let en = LibraryRef::new("engine_dj", "/Engine Library");
        let (a, b) = (lib(track("/Music/a.mp3")), lib(track("/Music/a.mp3")));
        record_after_sync(
            &mut library,
            RecordSide::new(&rb, &a),
            RecordSide::new(&en, &b),
            None,
        )
        .unwrap();
        Setup { library, rb, en }
    }

    const ASK: Rules = Rules {
        tags: Rule::Ask,
        rating: Rule::Ask,
        cues: Rule::Ask,
        loops: Rule::Ask,
        grid: Rule::Ask,
    };

    fn run(
        s: &mut Setup,
        a: &Track,
        b: &Track,
        rules: Rules,
        picks: &[Resolution],
        removals: bool,
    ) -> Memory {
        compare(
            &mut s.library,
            &s.rb,
            &lib(a.clone()),
            &s.en,
            &lib(b.clone()),
            &rules,
            picks,
            Mode {
                allow_removals: removals,
                two_way: false,
            },
        )
        .unwrap()
    }

    #[test]
    fn first_sync_has_nothing_to_compare() {
        let mut library = Library::open_in_memory().unwrap();
        let (rb, en) = (
            LibraryRef::new("rekordbox_db", "/x"),
            LibraryRef::new("engine_dj", "/y"),
        );
        let a = lib(track("/Music/a.mp3"));
        let m = compare(
            &mut library,
            &rb,
            &a,
            &en,
            &a,
            &Rules::default(),
            &[],
            Mode::default(),
        )
        .unwrap();
        assert_eq!(m, Memory::default());
        // And nothing was linked for real.
        let n: i64 = library
            .conn_mut()
            .query_row("SELECT count(*) FROM track_links", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn one_sided_changes_are_written_or_kept() {
        let mut s = synced();
        let mut a = track("/Music/a.mp3");
        a.rating = Some(5); // changed in Rekordbox
        let mut b = track("/Music/a.mp3");
        b.title = "Song (Edit)".into(); // changed in Engine
        let m = run(&mut s, &a, &b, ASK, &[], false);
        let plan = m.plan_for("/music/A.mp3").unwrap();
        assert_eq!(plan.write, [Group::Rating]);
        assert_eq!(plan.keep, [Group::Tags]);
        assert_eq!(
            (m.report.source_changes, m.report.target_changes_kept),
            (1, 1)
        );
        assert!(m.report.conflicts.is_empty());
        assert_eq!(
            m.skip_target.len(),
            1,
            "Engine's title change is remembered"
        );
    }

    #[test]
    fn conflicts_follow_the_rule_or_the_users_pick() {
        let mut s = synced();
        let mut a = track("/Music/a.mp3");
        a.rating = Some(5);
        a.edited_at = Some(200);
        let mut b = track("/Music/a.mp3");
        b.rating = Some(1);
        b.edited_at = Some(100);

        // Ask: listed, nothing written, both remembered.
        let m = run(&mut s, &a, &b, ASK, &[], false);
        assert_eq!(m.report.conflicts.len(), 1);
        assert_eq!(m.report.conflicts[0].source, "★★★★★");
        assert_eq!(m.plan_for("/Music/a.mp3").unwrap().keep, [Group::Rating]);
        assert_eq!((m.skip_source.len(), m.skip_target.len()), (1, 1));

        // The user picks Rekordbox's.
        let pick = Resolution {
            location: "/Music/a.mp3".into(),
            group: Group::Rating,
            keep: Side::Source,
        };
        let m = run(&mut s, &a, &b, ASK, &[pick], false);
        assert_eq!(m.report.conflicts[0].choice, Some(Side::Source));
        assert_eq!(m.plan_for("/Music/a.mp3").unwrap().write, [Group::Rating]);

        // Newest (the default): Rekordbox edited it later.
        let m = run(&mut s, &a, &b, Rules::default(), &[], false);
        assert!(m.report.conflicts.is_empty());
        assert_eq!(m.report.settled_by_rule, 1);
        assert_eq!(m.plan_for("/Music/a.mp3").unwrap().write, [Group::Rating]);
    }

    #[test]
    fn removed_cues_pass_on_only_with_automatic_sync() {
        let mut s = synced();
        let mut a = track("/Music/a.mp3");
        a.cues.clear(); // removed in Rekordbox
        let b = track("/Music/a.mp3");
        let m = run(&mut s, &a, &b, ASK, &[], false);
        assert!(m.plan_for("/Music/a.mp3").is_none());
        assert_eq!(m.report.removals_not_passed_on, 1);
        let m = run(&mut s, &a, &b, ASK, &[], true);
        assert_eq!(m.plan_for("/Music/a.mp3").unwrap().write, [Group::Cues]);
    }

    #[test]
    fn two_way_copies_target_changes_back() {
        let mut s = synced();
        let a = track("/Music/a.mp3");
        let mut b = track("/Music/a.mp3");
        b.title = "Song (Edit)".into(); // changed in Engine
        b.loops.push(Loop {
            slot: Some(0),
            start_ms: 0.0,
            end_ms: 1000.0,
            name: String::new(),
            color: None,
        });
        let mode = Mode {
            allow_removals: false,
            two_way: true,
        };
        let m = compare(
            &mut s.library,
            &s.rb,
            &lib(a),
            &s.en,
            &lib(b),
            &Rules::default(),
            &[],
            mode,
        )
        .unwrap();
        let r = &m.reverse[&path_key("/Music/a.mp3")];
        assert_eq!(r.groups, [Group::Tags, Group::Loops]);
        assert_eq!(r.tag_fields, ["title"], "only the changed field");
        assert_eq!(m.report.copied_back, ["Artist – Song (Edit) · info, loops"]);
        // Everything Engine changed came back: nothing is left to remember.
        assert_eq!(m.report.target_changes_kept, 0);
        assert!(m.skip_target.is_empty());
    }
}
