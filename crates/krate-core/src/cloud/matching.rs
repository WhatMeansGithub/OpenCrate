//! Which of their songs and playlists are which of ours: by shared id once
//! linked, the first time by content (songs, `crate::songs`) or place and
//! name (playlists).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;

use super::snapshot::{Playlist, Snapshot, Song};
use crate::library::tags::name_key;
use crate::model::Track;
use crate::songs::{Certainty, SongIndex};

/// A song of ours that might be theirs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candidate {
    pub id: String,
    pub name: String,
}

/// A song of theirs that may be one we have, but not for certain: nothing is
/// done with it until the user says.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Uncertain {
    pub their_id: String,
    pub name: String,
    pub certainty: Certainty,
    pub candidates: Vec<Candidate>,
}

/// "Artist - Title", for lists shown to the user.
pub fn song_name(song: &Song) -> String {
    if song.info.artist.is_empty() {
        song.info.title.clone()
    } else {
        format!("{} - {}", song.info.artist, song.info.title)
    }
}

/// A song or playlist as far as ids go.
pub trait Linked {
    fn id(&self) -> &str;
    fn aliases(&self) -> &[String];

    /// The id and every earlier one.
    fn ids(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.id()).chain(self.aliases().iter().map(String::as_str))
    }
}

impl Linked for Song {
    fn id(&self) -> &str {
        &self.id
    }
    fn aliases(&self) -> &[String] {
        &self.aliases
    }
}

impl Linked for Playlist {
    fn id(&self) -> &str {
        &self.id
    }
    fn aliases(&self) -> &[String] {
        &self.aliases
    }
}

/// The ids a linked pair gets: the smallest of all they were known by, so
/// both computers arrive at the same one, and the rest as aliases. `taken`
/// are ids of our other items, which stay theirs.
pub fn shared_ids(
    ours: &impl Linked,
    theirs: &impl Linked,
    taken: &HashSet<&str>,
) -> (String, Vec<String>) {
    let mut all: BTreeSet<&str> = ours
        .ids()
        .chain(theirs.ids())
        .filter(|id| *id == ours.id() || !taken.contains(id))
        .collect();
    let first = all.pop_first().unwrap_or(ours.id()).to_string();
    (first, all.into_iter().map(str::to_string).collect())
}

/// Every id (and alias) of the items → the item's position.
fn by_id<T: Linked>(items: &[T]) -> HashMap<&str, usize> {
    let mut map = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        for alias in item.aliases() {
            map.entry(alias.as_str()).or_insert(i);
        }
    }
    // Current ids win over aliases.
    for (i, item) in items.iter().enumerate() {
        map.insert(item.id(), i);
    }
    map
}

/// What matching songs needs, in the shape `SongIndex` knows.
fn as_track(song: &Song) -> Track {
    Track {
        title: song.info.title.clone(),
        artist: song.info.artist.clone(),
        // The same place below the music folder counts as the same file.
        location: song
            .path
            .as_ref()
            .map(|p| p.as_str().to_string())
            .unwrap_or_default(),
        file_size_bytes: song.file.size_bytes,
        duration_ms: song.file.duration_ms,
        ..Track::default()
    }
}

/// Pairs of (our index, their index), and their songs the user must decide on.
#[derive(Debug, Default)]
pub struct SongMatches {
    pub pairs: Vec<(usize, usize)>,
    pub uncertain: Vec<Uncertain>,
}

/// `choices`: their id → our id the user confirmed, or `None` for "not one of
/// mine".
pub fn match_songs(
    ours: &Snapshot,
    theirs: &Snapshot,
    choices: &BTreeMap<String, Option<String>>,
) -> SongMatches {
    let mut out = SongMatches::default();
    let mine = by_id(&ours.songs);
    let mut claimed: HashSet<usize> = HashSet::new();
    // Their songs still to be placed, in id order so the result never depends
    // on the order of the file.
    let mut order: Vec<usize> = (0..theirs.songs.len()).collect();
    order.sort_by(|&a, &b| theirs.songs[a].id.cmp(&theirs.songs[b].id));

    let mut open = Vec::new();
    for &t in &order {
        let found = theirs.songs[t].ids().find_map(|id| mine.get(id).copied());
        match found {
            Some(o) if claimed.insert(o) => out.pairs.push((o, t)),
            _ => open.push(t),
        }
    }
    let mut unnamed = Vec::new();
    for t in open {
        match choices.get(&theirs.songs[t].id) {
            Some(Some(id)) => match mine.get(id.as_str()) {
                Some(&o) if claimed.insert(o) => out.pairs.push((o, t)),
                _ => unnamed.push(t),
            },
            // "Not one of mine".
            Some(None) => {}
            None => unnamed.push(t),
        }
    }

    // By content, among our songs not linked yet.
    let free: Vec<usize> = (0..ours.songs.len())
        .filter(|o| !claimed.contains(o))
        .collect();
    let tracks: Vec<Track> = free.iter().map(|&o| as_track(&ours.songs[o])).collect();
    let index = SongIndex::new(tracks.iter());
    // (their index, certainty, our candidates, the one it surely is)
    let mut found = Vec::new();
    for t in unnamed {
        let song = &theirs.songs[t];
        let Some(matches) = index.find(&as_track(song)) else {
            continue;
        };
        let candidates: Vec<usize> = matches.indexes.iter().map(|&i| free[i]).collect();
        let same_path: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|&o| song.path.is_some() && ours.songs[o].path == song.path)
            .collect();
        let sure = match (matches.certainty, &same_path[..], &candidates[..]) {
            (Certainty::Sure, [one], _) | (Certainty::Sure, [], [one]) => Some(*one),
            _ => None,
        };
        found.push((t, matches.certainty, candidates, sure));
    }
    // Two of theirs wanting the same song of ours is not certain, unless one
    // of them is at the same place.
    let mut wanted: HashMap<usize, Vec<usize>> = HashMap::new();
    for (t, _, _, sure) in &found {
        if let Some(o) = sure {
            wanted.entry(*o).or_default().push(*t);
        }
    }
    for (t, certainty, candidates, sure) in found {
        let song = &theirs.songs[t];
        let wins = sure.filter(|o| {
            let rivals = &wanted[o];
            let at_place = |t: usize| theirs.songs[t].path == ours.songs[*o].path;
            rivals.len() == 1
                || (song.path.is_some()
                    && at_place(t)
                    && rivals.iter().filter(|&&r| at_place(r)).count() == 1)
        });
        match wins {
            Some(o) => out.pairs.push((o, t)),
            None => out.uncertain.push(Uncertain {
                their_id: song.id.clone(),
                name: song_name(song),
                certainty,
                candidates: candidates
                    .iter()
                    .map(|&o| Candidate {
                        id: ours.songs[o].id.clone(),
                        name: song_name(&ours.songs[o]),
                    })
                    .collect(),
            }),
        }
    }
    out
}

/// How many folders a playlist is inside.
fn depth(list: &Playlist, lists: &[Playlist], index: &HashMap<&str, usize>) -> usize {
    let mut parent = list.parent.as_deref();
    let mut depth = 0;
    while let Some(&i) = parent.and_then(|id| index.get(id)) {
        depth += 1;
        if depth > lists.len() {
            break; // a loop; `Snapshot::decode` refuses those
        }
        parent = lists[i].parent.as_deref();
    }
    depth
}

/// Their playlists' positions, folders before what is in them.
pub fn parents_first(lists: &[Playlist]) -> Vec<usize> {
    let index = by_id(lists);
    let mut order: Vec<usize> = (0..lists.len()).collect();
    // A stable sort: siblings keep their order.
    order.sort_by_key(|&i| depth(&lists[i], lists, &index));
    order
}

/// Pairs of (our index, their index): by id, else the same name and kind in
/// the same folder.
pub fn match_playlists(ours: &[Playlist], theirs: &[Playlist]) -> Vec<(usize, usize)> {
    let mine = by_id(ours);
    let order = parents_first(theirs);
    let mut claimed: HashSet<usize> = HashSet::new();
    let mut matched: HashMap<usize, usize> = HashMap::new();
    for &t in &order {
        if let Some(o) = theirs[t].ids().find_map(|id| mine.get(id).copied())
            && ours[o].is_folder == theirs[t].is_folder
            && claimed.insert(o)
        {
            matched.insert(t, o);
        }
    }
    let their_ids = by_id(theirs);
    for &t in &order {
        if matched.contains_key(&t) {
            continue;
        }
        let list = &theirs[t];
        // Our folder matching theirs (`None` inside: not matched, so nothing
        // of ours can be in it).
        let folder: Option<Option<&str>> = match &list.parent {
            None => Some(None),
            Some(p) => their_ids
                .get(p.as_str())
                .and_then(|i| matched.get(i))
                .map(|&o| Some(ours[o].id.as_str())),
        };
        let Some(folder) = folder else { continue };
        let found = (0..ours.len()).find(|&o| {
            !claimed.contains(&o)
                && ours[o].is_folder == list.is_folder
                && ours[o].parent.as_deref() == folder
                && name_key(&ours[o].name) == name_key(&list.name)
        });
        if let Some(o) = found {
            claimed.insert(o);
            matched.insert(t, o);
        }
    }
    order
        .into_iter()
        .filter_map(|t| matched.get(&t).map(|&o| (o, t)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::paths::RelativePath;
    use crate::cloud::snapshot::{FileFacts, Info};

    fn song(id: &str, title: &str, size: u64, path: &str) -> Song {
        Song {
            id: id.into(),
            path: RelativePath::new(path).ok(),
            file: FileFacts {
                size_bytes: Some(size),
                duration_ms: Some(200_000.0),
                ..FileFacts::default()
            },
            info: Info {
                artist: "A".into(),
                title: title.into(),
                ..Info::default()
            },
            ..Song::default()
        }
    }

    fn library(songs: Vec<Song>) -> Snapshot {
        Snapshot {
            songs,
            ..Snapshot::default()
        }
    }

    #[test]
    fn ids_size_and_name_link_and_doubt_is_asked() {
        let mut linked = song("o1", "Renamed Here", 1, "x/1.mp3");
        linked.aliases = vec!["t1".into()];
        let ours = library(vec![
            linked,
            song("o2", "By Size", 5_000_000, "x/2.mp3"),
            song("o3", "Re-encoded", 6_000_000, "x/3.mp3"),
            song("o4", "Twice", 7_000_000, "x/4.mp3"),
            song("o5", "Twice", 7_000_000, "x/5.mp3"),
        ]);
        let theirs = library(vec![
            song("t1", "Anything", 2, "y/1.mp3"),
            song("t2", "Other Title", 5_000_000, "y/2.mp3"),
            song("t3", "Re-encoded", 9_000_000, "y/3.mp3"),
            song("t4", "Twice", 7_000_000, "y/4.mp3"),
            song("t6", "New", 8_000_000, "y/6.mp3"),
        ]);
        let found = match_songs(&ours, &theirs, &BTreeMap::new());
        assert_eq!(found.pairs, vec![(0, 0), (1, 1)]);
        let doubts: Vec<(&str, usize)> = found
            .uncertain
            .iter()
            .map(|u| (u.their_id.as_str(), u.candidates.len()))
            .collect();
        assert_eq!(doubts, vec![("t3", 1), ("t4", 2)]);
        // The user decides.
        let choices = BTreeMap::from([
            ("t3".to_string(), Some("o3".to_string())),
            ("t4".to_string(), None),
        ]);
        let found = match_songs(&ours, &theirs, &choices);
        assert_eq!(found.pairs, vec![(0, 0), (2, 2), (1, 1)]);
        assert!(found.uncertain.is_empty());
    }

    #[test]
    fn of_two_copies_the_one_at_the_same_place_wins() {
        let ours = library(vec![
            song("o1", "Twice", 7_000_000, "a.mp3"),
            song("o2", "Twice", 7_000_000, "b.mp3"),
        ]);
        let theirs = library(vec![song("t1", "Twice", 7_000_000, "b.mp3")]);
        assert_eq!(
            match_songs(&ours, &theirs, &BTreeMap::new()).pairs,
            vec![(1, 0)]
        );
        // Two of theirs for one of ours: neither is certain.
        let ours = library(vec![song("o1", "One", 7_000_000, "a.mp3")]);
        let theirs = library(vec![
            song("t1", "One", 7_000_000, "c.mp3"),
            song("t2", "One", 7_000_000, "d.mp3"),
        ]);
        let found = match_songs(&ours, &theirs, &BTreeMap::new());
        assert!(found.pairs.is_empty());
        assert_eq!(found.uncertain.len(), 2);
    }

    #[test]
    fn playlists_link_by_name_in_the_linked_folder() {
        let list = |id: &str, name: &str, folder: bool, parent: Option<&str>| Playlist {
            id: id.into(),
            name: name.into(),
            is_folder: folder,
            parent: parent.map(str::to_string),
            ..Playlist::default()
        };
        let ours = [
            list("o1", "Gigs", true, None),
            list("o2", "Friday", false, Some("o1")),
            list("o3", "Friday", false, None),
        ];
        let theirs = [
            list("t2", "friday", false, Some("t1")),
            list("t1", "Gigs", true, None),
            list("t3", "Friday", false, Some("t4")),
            list("t4", "New", true, None),
        ];
        assert_eq!(match_playlists(&ours, &theirs), vec![(0, 1), (1, 0)]);
    }
}
