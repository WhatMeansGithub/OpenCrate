//! The three-way merge between two computers' libraries
//! (docs/design/cloud-sync.md, step 2). Pure: it reads snapshots and returns
//! a [`Plan`]; nothing here touches a database or a file.
//!
//! - `base`: what this computer last took from the other one ([`Baseline`]).
//! - `ours`: this computer's library now.
//! - `theirs`: the snapshot the other computer published.
//!
//! The caller shows the plan, and after applying it keeps `plan.baseline` as
//! the next `base` and puts its `agreed` marks into the snapshots it
//! publishes. Merging again then changes nothing.
//!
//! Rules:
//! - each [`Group`] is merged on its own; changed only there: taken; only
//!   here: kept; on both: a [`Conflict`] until a [`Choices`] settles it;
//! - songs and playlists are never deleted, tags and playlist entries never
//!   removed, and a value that was emptied there (all cues, the rating, ...)
//!   is not emptied here;
//! - a song that may or may not be one of ours is left alone until the user
//!   says ([`Uncertain`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use super::matching::{Candidate, Uncertain};
use super::matching::{Linked, match_playlists, match_songs, parents_first, shared_ids, song_name};
use super::snapshot::{Agreed, Grid, Group, Info, Mark, Playlist, Snapshot, Song};
use crate::library::tags::name_key;
use crate::model::{Cue, Loop};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Ours,
    Theirs,
}

/// What the user decided in the preview.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    /// For every conflict not named in `conflicts`.
    pub all: Option<Side>,
    /// Song or playlist id → group → side.
    pub conflicts: BTreeMap<String, BTreeMap<Group, Side>>,
    /// Their song id → our song it is, or `None` for "not one of mine".
    pub links: BTreeMap<String, Option<String>>,
}

impl Choices {
    fn side(&self, id: &str, group: Group) -> Option<Side> {
        self.conflicts
            .get(id)
            .and_then(|groups| groups.get(&group))
            .copied()
            .or(self.all)
    }
}

/// What is kept per other computer between merges. The default is "never
/// merged with it".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Baseline {
    /// What was last taken from it (with the shared ids).
    pub snapshot: Snapshot,
    /// Groups in conflict from the start: there is no earlier value.
    pub unsettled: BTreeMap<String, BTreeSet<Group>>,
    /// Values both computers had at some merge; published to the other one.
    pub agreed: Agreed,
}

/// The value of one group of a song or playlist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "group", content = "value", rename_all = "snake_case")]
pub enum Value {
    Info(Info),
    Rating(Option<u8>),
    Cues(Vec<Cue>),
    Loops(Vec<Loop>),
    Grid(Grid),
    Name(String),
    Folder(Option<String>),
    Songs(Vec<String>),
}

/// Thousandths: far finer than anything audible, and equal after a trip
/// through JSON.
fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

impl Value {
    /// The same value written one way only (order of cues, 0 stars = none).
    fn normalised(&self) -> Value {
        match self.clone() {
            Value::Info(mut info) => {
                info.musical_key = info.musical_key.filter(|k| !k.is_empty());
                Value::Info(info)
            }
            Value::Rating(r) => Value::Rating(r.filter(|&r| r > 0)),
            Value::Cues(mut cues) => {
                for c in &mut cues {
                    c.position_ms = round(c.position_ms);
                }
                cues.sort_by(|a, b| {
                    (a.slot, &a.name)
                        .cmp(&(b.slot, &b.name))
                        .then(a.position_ms.total_cmp(&b.position_ms))
                });
                Value::Cues(cues)
            }
            Value::Loops(mut loops) => {
                for l in &mut loops {
                    l.start_ms = round(l.start_ms);
                    l.end_ms = round(l.end_ms);
                }
                loops.sort_by(|a, b| {
                    (a.slot, &a.name)
                        .cmp(&(b.slot, &b.name))
                        .then(a.start_ms.total_cmp(&b.start_ms))
                });
                Value::Loops(loops)
            }
            Value::Grid(mut grid) => {
                grid.bpm = grid.bpm.map(round).filter(|&b| b > 0.0);
                for m in &mut grid.markers {
                    m.position_ms = round(m.position_ms);
                    m.bpm = round(m.bpm);
                }
                grid.markers
                    .sort_by(|a, b| a.position_ms.total_cmp(&b.position_ms));
                Value::Grid(grid)
            }
            other => other,
        }
    }

    /// Nothing there: never overwrites something.
    fn is_empty(&self) -> bool {
        match self {
            Value::Info(info) => {
                let mut info = info.clone();
                info.musical_key = info.musical_key.filter(|k| !k.is_empty());
                info == Info::default()
            }
            Value::Rating(r) => r.unwrap_or(0) == 0,
            Value::Cues(cues) => cues.is_empty(),
            Value::Loops(loops) => loops.is_empty(),
            Value::Grid(grid) => grid.markers.is_empty(),
            // Playlists: top level and "no songs" are real states.
            Value::Name(_) | Value::Folder(_) | Value::Songs(_) => false,
        }
    }

    /// Equal values have equal hashes, on every computer.
    fn hash(&self) -> String {
        // Writing plain data to a string can't fail.
        let json = serde_json::to_string(&self.normalised()).unwrap_or_default();
        Sha256::digest(json.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

/// The groups of a song that are merged as a whole (tags merge name by name).
const SONG_GROUPS: [Group; 5] = [
    Group::Info,
    Group::Rating,
    Group::Cues,
    Group::Loops,
    Group::Grid,
];

fn song_value(song: &Song, group: Group) -> Option<Value> {
    Some(match group {
        Group::Info => Value::Info(song.info.clone()),
        Group::Rating => Value::Rating(song.rating),
        Group::Cues => Value::Cues(song.cues.clone()),
        Group::Loops => Value::Loops(song.loops.clone()),
        Group::Grid => Value::Grid(song.grid.clone()),
        _ => return None,
    })
}

fn list_value(list: &Playlist, group: Group) -> Option<Value> {
    Some(match group {
        Group::Name => Value::Name(list.name.clone()),
        Group::Folder => Value::Folder(list.parent.clone()),
        Group::Songs => Value::Songs(list.songs.clone()),
        _ => return None,
    })
}

fn set_song(song: &mut Song, value: &Value) {
    match value.clone() {
        Value::Info(v) => song.info = v,
        Value::Rating(v) => song.rating = v,
        Value::Cues(v) => song.cues = v,
        Value::Loops(v) => song.loops = v,
        Value::Grid(v) => song.grid = v,
        Value::Name(_) | Value::Folder(_) | Value::Songs(_) => {}
    }
}

fn set_list(list: &mut Playlist, value: &Value) {
    match value.clone() {
        Value::Name(v) => list.name = v,
        Value::Folder(v) => list.parent = v,
        Value::Songs(v) => list.songs = v,
        _ => {}
    }
}

/// One step of a plan, to be applied in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    /// Our song gets the shared id.
    LinkSong {
        id: String,
        shared_id: String,
        aliases: Vec<String>,
    },
    LinkPlaylist {
        id: String,
        shared_id: String,
        aliases: Vec<String>,
    },
    /// A song only they have. `Box` keeps the large variant on the heap, so
    /// the other changes stay small.
    AddSong {
        song: Box<Song>,
    },
    AddPlaylist {
        playlist: Playlist,
    },
    /// One group of a song or playlist gets a new value.
    Set {
        id: String,
        value: Value,
    },
    AddTags {
        id: String,
        tags: Vec<String>,
    },
}

/// Changed on both computers. Nothing happens until a side is chosen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Conflict {
    pub id: String,
    pub name: String,
    pub group: Group,
    pub ours: Value,
    pub theirs: Value,
}

/// Something done there that is deliberately not done here (a removal).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kept {
    pub id: String,
    pub name: String,
    pub group: Group,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Plan {
    pub changes: Vec<Change>,
    pub conflicts: Vec<Conflict>,
    pub uncertain: Vec<Uncertain>,
    pub kept: Vec<Kept>,
    /// Names of their new songs that can't be added: their file is outside
    /// the other computer's music folder. Offered again once it is inside.
    pub no_path: Vec<String>,
    /// The next `base` for this computer pair, once the changes are applied.
    pub baseline: Baseline,
}

/// Apply a plan's changes to a library held as a snapshot.
pub fn apply(library: &mut Snapshot, changes: &[Change]) {
    let mut songs: HashMap<String, usize> = HashMap::new();
    for (i, s) in library.songs.iter().enumerate() {
        songs.insert(s.id.clone(), i);
    }
    let mut lists: HashMap<String, usize> = HashMap::new();
    for (i, p) in library.playlists.iter().enumerate() {
        lists.insert(p.id.clone(), i);
    }
    // Old id → new id, for the references; done in one pass at the end.
    let mut song_ids = HashMap::new();
    let mut list_ids = HashMap::new();
    for change in changes {
        match change {
            Change::LinkSong {
                id,
                shared_id,
                aliases,
            } => {
                if let Some(i) = songs.remove(id) {
                    library.songs[i].id = shared_id.clone();
                    library.songs[i].aliases = aliases.clone();
                    songs.insert(shared_id.clone(), i);
                    song_ids.insert(id.clone(), shared_id.clone());
                }
            }
            Change::LinkPlaylist {
                id,
                shared_id,
                aliases,
            } => {
                if let Some(i) = lists.remove(id) {
                    library.playlists[i].id = shared_id.clone();
                    library.playlists[i].aliases = aliases.clone();
                    lists.insert(shared_id.clone(), i);
                    list_ids.insert(id.clone(), shared_id.clone());
                }
            }
            Change::AddSong { song } => {
                if !songs.contains_key(&song.id) {
                    songs.insert(song.id.clone(), library.songs.len());
                    library.songs.push((**song).clone());
                }
            }
            Change::AddPlaylist { playlist } => {
                if !lists.contains_key(&playlist.id) {
                    lists.insert(playlist.id.clone(), library.playlists.len());
                    library.playlists.push(playlist.clone());
                }
            }
            Change::Set { id, value } => {
                // `Value` says whether it belongs to a song or a playlist.
                if matches!(value, Value::Name(_) | Value::Folder(_) | Value::Songs(_)) {
                    if let Some(&i) = lists.get(id) {
                        set_list(&mut library.playlists[i], value);
                    }
                } else if let Some(&i) = songs.get(id) {
                    set_song(&mut library.songs[i], value);
                }
            }
            Change::AddTags { id, tags } => {
                if let Some(&i) = songs.get(id) {
                    library.songs[i].tags.extend(tags.iter().cloned());
                }
            }
        }
    }
    rename_references(library, &song_ids, &list_ids);
}

fn renamed(id: &mut String, map: &HashMap<String, String>) {
    if let Some(new) = map.get(id) {
        id.clone_from(new);
    }
}

fn rename_references(
    library: &mut Snapshot,
    songs: &HashMap<String, String>,
    lists: &HashMap<String, String>,
) {
    for list in &mut library.playlists {
        list.songs.iter_mut().for_each(|id| renamed(id, songs));
        if let Some(parent) = &mut list.parent {
            renamed(parent, lists);
        }
    }
}

fn renamed_keys<V: Clone>(
    map: &BTreeMap<String, V>,
    ids: &HashMap<String, String>,
) -> BTreeMap<String, V> {
    map.iter()
        .map(|(id, value)| (ids.get(id).unwrap_or(id).clone(), value.clone()))
        .collect()
}

/// A song in a playlist: its id and which occurrence of it this is, so a song
/// listed twice stays two entries.
type Entry = (String, usize);

fn entries(songs: &[String]) -> Vec<Entry> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    songs
        .iter()
        .map(|id| {
            let n = seen.entry(id).or_default();
            *n += 1;
            (id.clone(), *n)
        })
        .collect()
}

/// `primary` plus the entries of `other` it lacks, each after the one it
/// follows in `other` (and after anything only `primary` has there).
fn weave(primary: &[Entry], other: &[Entry]) -> Vec<Entry> {
    let in_other: HashSet<&Entry> = other.iter().collect();
    let mut have: HashSet<&Entry> = primary.iter().collect();
    let mut result: Vec<&Entry> = primary.iter().collect();
    for (i, entry) in other.iter().enumerate() {
        if have.contains(entry) {
            continue;
        }
        let before = other[..i].iter().rev().find(|e| have.contains(e));
        let mut at = before
            .and_then(|b| result.iter().position(|e| *e == b))
            .map_or(0, |p| p + 1);
        while at < result.len() && !in_other.contains(result[at]) {
            at += 1;
        }
        result.insert(at, entry);
        have.insert(entry);
    }
    result.into_iter().cloned().collect()
}

/// `list`, only the entries that are in `keep`.
fn restricted<'a>(list: &'a [Entry], keep: &HashSet<&Entry>) -> Vec<&'a Entry> {
    list.iter().filter(|e| keep.contains(e)).collect()
}

/// Merge two song orders. Additions from both are kept; entries removed there
/// stay; entries removed here stay removed. `true` = both reordered and no
/// side was chosen (our order is kept for now).
fn merge_songs(
    base: Option<&[String]>,
    ours: &[String],
    theirs: &[String],
    descends: bool,
    choice: Option<Side>,
) -> (Vec<String>, bool) {
    let ours = entries(ours);
    let base = base.map(entries);
    let mine: HashSet<&Entry> = ours.iter().collect();
    let old: HashSet<&Entry> = base.iter().flatten().collect();
    let theirs: Vec<Entry> = entries(theirs)
        .into_iter()
        .filter(|e| mine.contains(e) || !old.contains(e))
        .collect();
    let their_set: HashSet<&Entry> = theirs.iter().collect();
    let shared: HashSet<&Entry> = mine.intersection(&their_set).copied().collect();

    let mut conflict = false;
    let side = if restricted(&ours, &shared) == restricted(&theirs, &shared) {
        Side::Ours
    } else if descends {
        Side::Theirs
    } else {
        // Whose order of the songs known before has changed?
        let moved = |list: &[Entry], set: &HashSet<&Entry>| {
            base.as_ref().map(|base| {
                let known: HashSet<&Entry> = set.intersection(&old).copied().collect();
                restricted(list, &known) != restricted(base, &known)
            })
        };
        match (moved(&ours, &mine), moved(&theirs, &their_set)) {
            (Some(_), Some(false)) => Side::Ours,
            (Some(false), Some(true)) => Side::Theirs,
            _ => choice.unwrap_or_else(|| {
                conflict = true;
                Side::Ours
            }),
        }
    };
    let merged = match side {
        Side::Ours => weave(&ours, &theirs),
        Side::Theirs => weave(&theirs, &ours),
    };
    (merged.into_iter().map(|(id, _)| id).collect(), conflict)
}

/// What to do with one group.
enum Decision {
    Keep,
    Take,
    /// They emptied it: ours stays.
    Removed,
    Conflict,
}

/// What the decisions are based on, with shared ids throughout.
struct Context<'a> {
    base: Baseline,
    base_songs: HashMap<String, usize>,
    base_lists: HashMap<String, usize>,
    /// The values the other computer says both had.
    claimed: Agreed,
    choices: &'a Choices,
}

impl Context<'_> {
    fn old_value(&self, id: &str, group: Group) -> Option<Value> {
        if self
            .base
            .unsettled
            .get(id)
            .is_some_and(|g| g.contains(&group))
        {
            return None;
        }
        match self.base_songs.get(id) {
            Some(&i) => song_value(&self.base.snapshot.songs[i], group),
            None => self
                .base_lists
                .get(id)
                .and_then(|&i| list_value(&self.base.snapshot.playlists[i], group)),
        }
    }

    /// Whether their value was made on top of ours: they say they had exactly
    /// ours, more recently than anything we know we had in common.
    fn descends(&self, id: &str, group: Group, ours: &Value) -> bool {
        let Some(claim) = self.claimed.get(id).and_then(|g| g.get(&group)) else {
            return false;
        };
        let newer = self
            .base
            .agreed
            .get(id)
            .and_then(|g| g.get(&group))
            .is_none_or(|own| claim.theirs_serial >= own.own_serial);
        newer && claim.hash == ours.hash()
    }

    fn decide(&self, id: &str, group: Group, ours: &Value, theirs: &Value) -> Decision {
        let (mine, other) = (ours.hash(), theirs.hash());
        let old = self.old_value(id, group).map(|v| v.hash());
        // Checked before "unchanged there": they may have taken our value and
        // gone back to the one we last saw from them.
        let descends = self.descends(id, group, ours);
        if mine == other || (!descends && old.as_ref() == Some(&other)) {
            return Decision::Keep;
        }
        let only_there =
            descends || old.as_ref() == Some(&mine) || (old.is_none() && ours.is_empty());
        match (only_there, theirs.is_empty()) {
            (true, false) => Decision::Take,
            (true, true) => Decision::Removed,
            // Never merged and nothing there: a gap on their side.
            (false, true) if old.is_none() => Decision::Keep,
            _ => Decision::Conflict,
        }
    }

    /// [`Self::decide`], settling conflicts with the user's choices and
    /// noting what the preview must show. `true` = take their value.
    fn settle(
        &self,
        plan: &mut Plan,
        id: &str,
        name: &str,
        group: Group,
        ours: &Value,
        theirs: &Value,
    ) -> bool {
        match self.decide(id, group, ours, theirs) {
            Decision::Keep => false,
            Decision::Take => true,
            Decision::Removed => {
                plan.kept.push(Kept {
                    id: id.into(),
                    name: name.into(),
                    group,
                });
                false
            }
            Decision::Conflict => match self.choices.side(id, group) {
                Some(side) => side == Side::Theirs,
                None => {
                    plan.conflicts.push(Conflict {
                        id: id.into(),
                        name: name.into(),
                        group,
                        ours: ours.clone(),
                        theirs: theirs.clone(),
                    });
                    false
                }
            },
        }
    }
}

fn positions<'a, T: Linked + 'a>(items: impl Iterator<Item = &'a T>) -> HashMap<String, usize> {
    items
        .enumerate()
        .map(|(i, item)| (item.id().to_string(), i))
        .collect()
}

/// (our current id, the shared id, its aliases)
type Relink = (String, String, Vec<String>);

/// For linked pairs: every id either was known by → the shared id, and the
/// changes to our items.
fn link_ids<T: Linked>(
    ours: &[T],
    theirs: &[T],
    pairs: &[(usize, usize)],
) -> (HashMap<String, String>, Vec<Relink>) {
    let taken: HashSet<&str> = ours.iter().map(Linked::id).collect();
    let mut ids = HashMap::new();
    let mut links = Vec::new();
    for &(o, t) in pairs {
        let (a, b) = (&ours[o], &theirs[t]);
        let (shared, aliases) = shared_ids(a, b, &taken);
        for id in a.ids().chain(b.ids()) {
            if id == a.id() || !taken.contains(id) {
                ids.insert(id.to_string(), shared.clone());
            }
        }
        if a.id() != shared || a.aliases() != aliases {
            links.push((a.id().to_string(), shared, aliases));
        }
    }
    (ids, links)
}

/// Merge `theirs` into `ours`. Deterministic, and applying the result and
/// merging again (with `plan.baseline`) changes nothing.
pub fn merge(base: &Baseline, ours: &Snapshot, theirs: &Snapshot, choices: &Choices) -> Plan {
    let mut plan = Plan::default();
    // Working copies, all brought to the shared ids.
    let mut mine = ours.clone();
    let mut their = theirs.clone();
    let mut old = base.clone();

    // 1. Songs and playlists: which are which.
    let found = match_songs(ours, theirs, &choices.links);
    let (song_ids, links) = link_ids(&ours.songs, &theirs.songs, &found.pairs);
    plan.changes.extend(
        links
            .into_iter()
            .map(|(id, shared_id, aliases)| Change::LinkSong {
                id,
                shared_id,
                aliases,
            }),
    );
    let pairs = match_playlists(&ours.playlists, &theirs.playlists);
    let (list_ids, links) = link_ids(&ours.playlists, &theirs.playlists, &pairs);
    plan.changes.extend(
        links
            .into_iter()
            .map(|(id, shared_id, aliases)| Change::LinkPlaylist {
                id,
                shared_id,
                aliases,
            }),
    );
    apply(&mut mine, &plan.changes);
    for song in their.songs.iter_mut().chain(&mut old.snapshot.songs) {
        renamed(&mut song.id, &song_ids);
    }
    for list in their
        .playlists
        .iter_mut()
        .chain(&mut old.snapshot.playlists)
    {
        renamed(&mut list.id, &list_ids);
    }
    rename_references(&mut their, &song_ids, &list_ids);
    rename_references(&mut old.snapshot, &song_ids, &list_ids);

    // 2. Songs only they have. One we had from them before and no longer
    // have was removed here, and stays removed.
    // `left_out`: their songs that must not count as taken.
    let mut left_out: HashSet<String> =
        found.uncertain.iter().map(|u| u.their_id.clone()).collect();
    plan.uncertain = found.uncertain;
    let before: HashSet<&str> = base.snapshot.songs.iter().flat_map(Linked::ids).collect();
    let matched: HashSet<usize> = found.pairs.iter().map(|&(_, t)| t).collect();
    let mut new_songs: Vec<&Song> = (0..theirs.songs.len())
        .filter(|t| !matched.contains(t))
        .map(|t| &theirs.songs[t])
        .filter(|s| !left_out.contains(&s.id) && !s.ids().any(|id| before.contains(id)))
        .collect();
    new_songs.sort_by(|a, b| a.id.cmp(&b.id));
    new_songs.retain(|s| {
        if s.path.is_none() {
            left_out.insert(s.id.clone());
            plan.no_path.push(song_name(s));
        }
        s.path.is_some()
    });
    let added: Vec<Change> = new_songs
        .into_iter()
        .map(|s| Change::AddSong {
            song: Box::new(s.clone()),
        })
        .collect();
    apply(&mut mine, &added);
    plan.changes.extend(added);

    let all_ids: HashMap<String, String> = song_ids.into_iter().chain(list_ids).collect();
    old.unsettled = renamed_keys(&old.unsettled, &all_ids);
    old.agreed = renamed_keys(&old.agreed, &all_ids);
    let context = Context {
        base_songs: positions(old.snapshot.songs.iter()),
        base_lists: positions(old.snapshot.playlists.iter()),
        claimed: theirs
            .agreed
            .get(&ours.device)
            .map(|a| renamed_keys(a, &all_ids))
            .unwrap_or_default(),
        base: old,
        choices,
    };

    // 3. Groups of songs both have.
    merge_songs_data(&context, &mut mine, &their, &mut plan);
    // 4. Playlists, folders before their contents.
    merge_playlists(&context, &mut mine, &their, &mut plan);

    plan.baseline = next_baseline(
        context.base,
        ours.serial,
        &mine,
        their,
        &left_out,
        &plan.conflicts,
    );
    plan
}

fn merge_songs_data(context: &Context, mine: &mut Snapshot, their: &Snapshot, plan: &mut Plan) {
    let index = positions(mine.songs.iter());
    let mut their_songs: Vec<&Song> = their.songs.iter().collect();
    their_songs.sort_by(|a, b| a.id.cmp(&b.id));
    for theirs in their_songs {
        let Some(&i) = index.get(&theirs.id) else {
            continue;
        };
        let id = &theirs.id;
        let name = song_name(&mine.songs[i]);
        for group in SONG_GROUPS {
            let (Some(a), Some(b)) = (song_value(&mine.songs[i], group), song_value(theirs, group))
            else {
                continue;
            };
            if context.settle(plan, id, &name, group, &a, &b) {
                set_song(&mut mine.songs[i], &b);
                plan.changes.push(Change::Set {
                    id: id.clone(),
                    value: b,
                });
            }
        }
        // Tags: each name on its own; theirs that are new are added.
        let known: HashSet<String> = context
            .base_songs
            .get(id)
            .map(|&b| &context.base.snapshot.songs[b].tags)
            .into_iter()
            .flatten()
            .chain(&mine.songs[i].tags)
            .map(|t| name_key(t))
            .collect();
        let mut tags: Vec<String> = theirs
            .tags
            .iter()
            .filter(|t| !known.contains(&name_key(t)))
            .cloned()
            .collect();
        tags.sort_by_key(|t| (name_key(t), t.clone()));
        tags.dedup_by_key(|t| name_key(t));
        if !tags.is_empty() {
            mine.songs[i].tags.extend(tags.iter().cloned());
            plan.changes.push(Change::AddTags {
                id: id.clone(),
                tags,
            });
        }
    }
}

/// Whether putting `list` into `folder` would make a folder contain itself.
fn makes_loop(
    lists: &[Playlist],
    index: &HashMap<String, usize>,
    list: &str,
    folder: &str,
) -> bool {
    let mut at = Some(folder);
    for _ in 0..=lists.len() {
        match at {
            Some(id) if id == list => return true,
            Some(id) => at = index.get(id).and_then(|&i| lists[i].parent.as_deref()),
            None => return false,
        }
    }
    true
}

fn merge_playlists(context: &Context, mine: &mut Snapshot, their: &Snapshot, plan: &mut Plan) {
    let songs: HashSet<String> = mine.songs.iter().map(|s| s.id.clone()).collect();
    let present = |list: &[String]| -> Vec<String> {
        list.iter()
            .filter(|id| songs.contains(*id))
            .cloned()
            .collect()
    };
    let mut index = positions(mine.playlists.iter());
    let their_index = positions(their.playlists.iter());
    for t in parents_first(&their.playlists) {
        let theirs = &their.playlists[t];
        let id = &theirs.id;
        let Some(&i) = index.get(id) else {
            if context.base_lists.contains_key(id) {
                continue; // removed here
            }
            // Into their folder, or the nearest one above it that we have.
            let mut parent = theirs.parent.clone();
            while let Some(p) = parent.as_ref().filter(|p| !index.contains_key(*p)) {
                parent = their_index
                    .get(p)
                    .and_then(|&i| their.playlists[i].parent.clone());
            }
            let playlist = Playlist {
                parent,
                songs: present(&theirs.songs),
                ..theirs.clone()
            };
            index.insert(id.clone(), mine.playlists.len());
            mine.playlists.push(playlist.clone());
            plan.changes.push(Change::AddPlaylist { playlist });
            continue;
        };
        let name = mine.playlists[i].name.clone();
        for group in [Group::Name, Group::Folder] {
            let (Some(a), Some(b)) = (
                list_value(&mine.playlists[i], group),
                list_value(theirs, group),
            ) else {
                continue;
            };
            if !context.settle(plan, id, &name, group, &a, &b) {
                continue;
            }
            // Not into a folder we removed, nor into itself.
            if let Value::Folder(Some(folder)) = &b
                && (!index.contains_key(folder) || makes_loop(&mine.playlists, &index, id, folder))
            {
                plan.kept.push(Kept {
                    id: id.clone(),
                    name: name.clone(),
                    group,
                });
                continue;
            }
            set_list(&mut mine.playlists[i], &b);
            plan.changes.push(Change::Set {
                id: id.clone(),
                value: b,
            });
        }
        if theirs.is_folder {
            continue;
        }
        let old = match context.old_value(id, Group::Songs) {
            Some(Value::Songs(list)) => Some(present(&list)),
            _ => None,
        };
        let ours = mine.playlists[i].songs.clone();
        let theirs_songs = present(&theirs.songs);
        let descends = context.descends(id, Group::Songs, &Value::Songs(ours.clone()));
        if !descends && old.as_ref() == Some(&theirs_songs) {
            continue; // unchanged there
        }
        let (merged, conflict) = merge_songs(
            old.as_deref(),
            &ours,
            &theirs_songs,
            descends,
            context.choices.side(id, Group::Songs),
        );
        if conflict {
            plan.conflicts.push(Conflict {
                id: id.clone(),
                name,
                group: Group::Songs,
                ours: Value::Songs(ours.clone()),
                theirs: Value::Songs(theirs_songs),
            });
        }
        if merged != ours {
            mine.playlists[i].songs = merged.clone();
            plan.changes.push(Change::Set {
                id: id.clone(),
                value: Value::Songs(merged),
            });
        }
    }
}

/// Note in `agreed` every group whose value `result` and `theirs` share.
fn note_agreed(
    agreed: &mut Agreed,
    id: &str,
    result: Option<Value>,
    theirs: Option<Value>,
    serials: (u64, u64),
    group: Group,
) {
    let (Some(result), Some(theirs)) = (result, theirs) else {
        return;
    };
    let hash = theirs.hash();
    if result.hash() == hash {
        agreed.entry(id.to_string()).or_default().insert(
            group,
            Mark {
                hash,
                theirs_serial: serials.0,
                own_serial: serials.1,
            },
        );
    }
}

/// The base for next time: what they have now, except where a conflict is
/// still open, and without the songs left out.
fn next_baseline(
    old: Baseline,
    own_serial: u64,
    result: &Snapshot,
    their: Snapshot,
    left_out: &HashSet<String>,
    open: &[Conflict],
) -> Baseline {
    let serials = (their.serial, own_serial);
    let mut agreed = old.agreed;
    let songs = positions(result.songs.iter());
    for theirs in &their.songs {
        let Some(&i) = songs.get(&theirs.id) else {
            continue;
        };
        for group in SONG_GROUPS {
            note_agreed(
                &mut agreed,
                &theirs.id,
                song_value(&result.songs[i], group),
                song_value(theirs, group),
                serials,
                group,
            );
        }
    }
    let lists = positions(result.playlists.iter());
    for theirs in &their.playlists {
        let Some(&i) = lists.get(&theirs.id) else {
            continue;
        };
        for group in [Group::Name, Group::Folder, Group::Songs] {
            note_agreed(
                &mut agreed,
                &theirs.id,
                list_value(&result.playlists[i], group),
                list_value(theirs, group),
                serials,
                group,
            );
        }
    }

    let mut next = their;
    next.agreed.clear();
    next.songs.retain(|s| !left_out.contains(&s.id));
    // Out of their lists too, so they are added once the song is placed.
    for list in &mut next.playlists {
        list.songs.retain(|id| !left_out.contains(id));
    }
    // Keep what they no longer have, so it isn't taken for new later.
    let have = positions(next.songs.iter());
    next.songs.extend(
        old.snapshot
            .songs
            .iter()
            .filter(|s| !have.contains_key(&s.id))
            .cloned(),
    );
    let have = positions(next.playlists.iter());
    next.playlists.extend(
        old.snapshot
            .playlists
            .iter()
            .filter(|p| !have.contains_key(&p.id))
            .cloned(),
    );

    // Open conflicts keep their old base value, so they come up again.
    let mut unsettled: BTreeMap<String, BTreeSet<Group>> = BTreeMap::new();
    let old_songs = positions(old.snapshot.songs.iter());
    let old_lists = positions(old.snapshot.playlists.iter());
    let songs = positions(next.songs.iter());
    let lists = positions(next.playlists.iter());
    for Conflict { id, group, .. } in open {
        let known = !old.unsettled.get(id).is_some_and(|g| g.contains(group));
        if known && let (Some(&from), Some(&to)) = (old_songs.get(id), songs.get(id)) {
            if let Some(value) = song_value(&old.snapshot.songs[from], *group) {
                set_song(&mut next.songs[to], &value);
            }
        } else if known && let (Some(&from), Some(&to)) = (old_lists.get(id), lists.get(id)) {
            let before = &old.snapshot.playlists[from];
            if *group == Group::Songs {
                // Their additions are in ours now: note them as known too.
                let woven = weave(&entries(&before.songs), &entries(&next.playlists[to].songs));
                next.playlists[to].songs = woven.into_iter().map(|(id, _)| id).collect();
            } else if let Some(value) = list_value(before, *group) {
                set_list(&mut next.playlists[to], &value);
            }
        } else {
            unsettled.entry(id.clone()).or_default().insert(*group);
        }
    }
    Baseline {
        snapshot: next,
        unsettled,
        agreed,
    }
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
