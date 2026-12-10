//! Tests of the three-way merge (a separate file only for its length).

use super::*;
use crate::cloud::paths::RelativePath;
use crate::cloud::snapshot::{FORMAT, FileFacts};

fn song(id: &str, n: u64) -> Song {
    Song {
        id: id.into(),
        path: RelativePath::new(&format!("{n}.mp3")).ok(),
        file: FileFacts {
            size_bytes: Some(1_000_000 * n),
            duration_ms: Some(200_000.0),
            ..FileFacts::default()
        },
        info: Info {
            title: format!("Song {n}"),
            artist: "A".into(),
            ..Info::default()
        },
        ..Song::default()
    }
}

fn cue(ms: f64) -> Cue {
    Cue {
        slot: Some(0),
        position_ms: ms,
        name: String::new(),
        color: None,
    }
}

fn list(id: &str, name: &str, songs: &[&str]) -> Playlist {
    Playlist {
        id: id.into(),
        name: name.into(),
        songs: songs.iter().map(|s| s.to_string()).collect(),
        ..Playlist::default()
    }
}

/// A computer: its library and what it last took from the other one.
#[derive(Clone)]
struct Computer {
    library: Snapshot,
    base: Baseline,
}

impl Computer {
    fn new(device: &str, songs: Vec<Song>, playlists: Vec<Playlist>) -> Self {
        Computer {
            library: Snapshot {
                format: FORMAT,
                device: device.into(),
                serial: 1,
                songs,
                playlists,
                ..Snapshot::default()
            },
            base: Baseline::default(),
        }
    }

    /// What it would put in the cloud now (through the real encoding).
    fn publish(&mut self, to: &str) -> Snapshot {
        let mut out = self.library.clone();
        out.agreed.insert(to.into(), self.base.agreed.clone());
        self.library.serial += 1;
        Snapshot::decode(&out.encode().unwrap()).unwrap()
    }

    /// Merge and apply, checking that merging again changes nothing.
    fn take(&mut self, theirs: &Snapshot, choices: &Choices) -> Plan {
        let plan = merge(&self.base, &self.library, theirs, choices);
        assert_eq!(
            plan,
            merge(&self.base, &self.library, theirs, choices),
            "deterministic"
        );
        apply(&mut self.library, &plan.changes);
        self.base = plan.baseline.clone();
        let again = merge(&self.base, &self.library, theirs, choices);
        assert_eq!(again.changes, vec![], "applying twice");
        assert_eq!(again.conflicts, plan.conflicts);
        assert_eq!(again.uncertain, plan.uncertain);
        plan
    }

    fn song(&mut self, n: u64) -> &mut Song {
        let size = Some(1_000_000 * n);
        self.library
            .songs
            .iter_mut()
            .find(|s| s.file.size_bytes == size)
            .unwrap()
    }

    fn list(&mut self, name: &str) -> &mut Playlist {
        self.library
            .playlists
            .iter_mut()
            .find(|p| p.name == name)
            .unwrap()
    }
}

fn sync(from: &mut Computer, to: &mut Computer) -> Plan {
    let published = from.publish(&to.library.device);
    to.take(&published, &Choices::default())
}

/// Two computers with songs 1 and 2 and one playlist, linked both ways.
fn linked() -> (Computer, Computer) {
    let mut a = Computer::new(
        "A",
        vec![song("a1", 1), song("a2", 2)],
        vec![list("ap", "Set", &["a1", "a2"])],
    );
    let mut b = Computer::new(
        "B",
        vec![song("b1", 1), song("b2", 2)],
        vec![list("bp", "Set", &["b1", "b2"])],
    );
    sync(&mut a, &mut b);
    sync(&mut b, &mut a);
    (a, b)
}

#[test]
fn the_first_merge_links_adds_and_fills_gaps() {
    let mut a = Computer::new(
        "A",
        vec![song("a1", 1), song("a3", 3)],
        vec![
            list("ap", "Set", &["a1", "a3"]),
            list("aq", "Only A", &["a3"]),
        ],
    );
    a.song(1).cues = vec![cue(10.0)];
    a.song(1).tags = vec!["Peak".into()];
    let mut b = Computer::new(
        "B",
        vec![song("b1", 1), song("b2", 2)],
        vec![list("bp", "Set", &["b2", "b1"])],
    );
    b.song(1).rating = Some(3);
    b.song(1).tags = vec!["peak".into(), "Warm".into()];

    let plan = sync(&mut a, &mut b);
    assert_eq!(plan.uncertain, vec![]);
    assert_eq!(plan.conflicts, vec![]);
    assert_eq!(b.library.songs.len(), 3);
    assert_eq!(b.song(1).id, "a1");
    assert_eq!(b.song(1).aliases, vec!["b1".to_string()]);
    assert_eq!(b.song(1).cues, vec![cue(10.0)]);
    assert_eq!(b.song(1).rating, Some(3));
    assert_eq!(b.song(1).tags, vec!["peak", "Warm"]);
    assert_eq!(b.list("Set").songs, vec!["b2", "a1", "a3"]);
    assert_eq!(b.list("Only A").songs, vec!["a3"]);

    // Back the other way both end up with the same ids and songs.
    sync(&mut b, &mut a);
    assert_eq!(a.song(1).rating, Some(3));
    assert_eq!(a.song(2).id, "b2");
    assert_eq!(a.song(1).id, "a1");
    assert_eq!(a.library.songs.len(), 3);
}

#[test]
fn at_the_first_merge_two_values_or_two_orders_are_asked() {
    let mut a = Computer::new(
        "A",
        vec![song("a1", 1), song("a2", 2)],
        vec![list("ap", "Set", &["a1", "a2"])],
    );
    a.song(1).rating = Some(5);
    let mut b = Computer::new(
        "B",
        vec![song("b1", 1), song("b2", 2)],
        vec![list("bp", "Set", &["b2", "b1"])],
    );
    b.song(1).rating = Some(2);
    let published = a.publish("B");
    let plan = b.take(&published, &Choices::default());
    let groups: Vec<Group> = plan.conflicts.iter().map(|c| c.group).collect();
    assert_eq!(groups, vec![Group::Rating, Group::Songs]);
    assert_eq!(b.song(1).rating, Some(2));
    assert_eq!(b.list("Set").songs, vec!["a2", "a1"]);
    let theirs = Choices {
        all: Some(Side::Theirs),
        ..Choices::default()
    };
    b.take(&published, &theirs);
    assert_eq!(b.song(1).rating, Some(5));
    assert_eq!(b.list("Set").songs, vec!["a1", "a2"]);
}

#[test]
fn changes_go_back_and_forth_without_false_conflicts() {
    let (mut a, mut b) = linked();
    // The same group of the same song, edited in turn.
    for (round, rating) in [3, 4, 5].into_iter().enumerate() {
        a.song(1).rating = Some(rating);
        a.song(1).cues = vec![cue(round as f64)];
        let plan = sync(&mut a, &mut b);
        assert_eq!(plan.conflicts, vec![], "round {round}");
        assert_eq!(b.song(1).rating, Some(rating));
        b.song(1).rating = Some(1);
        b.library.playlists[0].name = format!("Set {round}");
        let plan = sync(&mut b, &mut a);
        assert_eq!(plan.conflicts, vec![], "round {round}");
        assert_eq!(a.song(1).rating, Some(1));
        assert_eq!(a.list(&format!("Set {round}")).songs, vec!["a1", "a2"]);
    }
}

#[test]
fn different_groups_of_one_song_merge_without_a_conflict() {
    let (mut a, mut b) = linked();
    a.song(1).cues = vec![cue(5.0)];
    b.song(1).info.genre = "House".into();
    assert_eq!(sync(&mut a, &mut b).conflicts, vec![]);
    assert_eq!(b.song(1).cues, vec![cue(5.0)]);
    assert_eq!(b.song(1).info.genre, "House");
    assert_eq!(sync(&mut b, &mut a).conflicts, vec![]);
    assert_eq!(a.song(1).info.genre, "House");
}

#[test]
fn both_changed_is_asked_until_a_side_is_chosen() {
    for side in [Side::Ours, Side::Theirs] {
        let (mut a, mut b) = linked();
        a.song(1).cues = vec![cue(1.0)];
        b.song(1).cues = vec![cue(2.0)];
        let published = a.publish("B");
        let plan = b.take(&published, &Choices::default());
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(plan.conflicts[0].ours, Value::Cues(vec![cue(2.0)]));
        assert_eq!(plan.conflicts[0].theirs, Value::Cues(vec![cue(1.0)]));
        assert_eq!(b.song(1).cues, vec![cue(2.0)], "nothing overwritten");
        // Still asked next time, and not settled by publishing in between.
        let back = b.publish("A");
        assert_eq!(a.take(&back, &Choices::default()).conflicts.len(), 1);
        assert_eq!(a.song(1).cues, vec![cue(1.0)]);
        assert_eq!(b.take(&published, &Choices::default()).conflicts.len(), 1);

        let id = plan.conflicts[0].id.clone();
        let choices = Choices {
            conflicts: BTreeMap::from([(id, BTreeMap::from([(Group::Cues, side)]))]),
            ..Choices::default()
        };
        assert_eq!(b.take(&published, &choices).conflicts, vec![]);
        let expected = if side == Side::Ours { 2.0 } else { 1.0 };
        assert_eq!(b.song(1).cues, vec![cue(expected)]);
        // Once settled, it isn't asked again.
        assert_eq!(b.take(&published, &Choices::default()).conflicts, vec![]);
    }
}

#[test]
fn keeping_mine_is_never_taken_as_agreement() {
    let (mut a, mut b) = linked();
    a.song(1).rating = Some(4);
    b.song(1).rating = Some(2);
    let published = a.publish("B");
    let keep = Choices {
        all: Some(Side::Ours),
        ..Choices::default()
    };
    b.take(&published, &keep);
    // A is asked too: B never had A's 4.
    let plan = sync(&mut b, &mut a);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(a.song(1).rating, Some(4));
}

#[test]
fn going_back_to_an_earlier_value_is_not_overwritten() {
    let (mut a, mut b) = linked();
    a.song(1).rating = Some(4);
    sync(&mut a, &mut b);
    b.song(1).rating = Some(5);
    sync(&mut b, &mut a);
    assert_eq!(a.song(1).rating, Some(5));
    // A goes back to 4, B (without having seen that) changes again.
    a.song(1).rating = Some(4);
    b.song(1).rating = Some(1);
    let plan = sync(&mut b, &mut a);
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(a.song(1).rating, Some(4));
}

#[test]
fn removals_are_not_carried_over() {
    let (mut a, mut b) = linked();
    a.song(1).cues = vec![cue(1.0)];
    a.song(1).tags = vec!["x".into()];
    sync(&mut a, &mut b);
    sync(&mut b, &mut a);
    b.song(1).cues.clear();
    b.song(1).tags.clear();
    b.list("Set").songs.pop();
    b.library.songs.pop();
    let plan = sync(&mut b, &mut a);
    assert_eq!(a.song(1).cues, vec![cue(1.0)]);
    assert_eq!(a.song(1).tags, vec!["x"]);
    assert_eq!(a.list("Set").songs, vec!["a1", "a2"]);
    assert_eq!(a.library.songs.len(), 2);
    assert_eq!(plan.kept.len(), 1);
    assert_eq!(plan.kept[0].group, Group::Cues);
    // And what B removed isn't put back there.
    sync(&mut a, &mut b);
    assert_eq!(b.library.songs.len(), 1);
    assert_eq!(b.list("Set").songs, vec!["a1"]);
    assert!(b.song(1).tags.is_empty());
}

#[test]
fn a_playlist_removed_here_stays_removed() {
    let (mut a, mut b) = linked();
    b.library.playlists.clear();
    a.list("Set").songs.reverse();
    let plan = sync(&mut a, &mut b);
    assert_eq!(plan.changes, vec![]);
    assert!(b.library.playlists.is_empty());
}

#[test]
fn additions_from_both_sides_are_combined_in_the_same_order() {
    let (mut a, mut b) = linked();
    for (computer, id, n) in [(&mut a, "a3", 3), (&mut b, "b4", 4)] {
        computer.library.songs.push(song(id, n));
        computer.list("Set").songs.push(id.into());
    }
    assert_eq!(sync(&mut a, &mut b).conflicts, vec![]);
    assert_eq!(sync(&mut b, &mut a).conflicts, vec![]);
    let order = a.list("Set").songs.clone();
    assert_eq!(order, b.list("Set").songs);
    assert_eq!(order.len(), 4);
}

#[test]
fn an_order_changed_on_one_side_is_taken_and_on_both_is_asked() {
    let (mut a, mut b) = linked();
    a.list("Set").songs.reverse();
    assert_eq!(sync(&mut a, &mut b).conflicts, vec![]);
    assert_eq!(b.list("Set").songs, vec!["a2", "a1"]);

    let (mut a, mut b) = linked();
    for (computer, id, n) in [(&mut a, "a3", 3), (&mut b, "a3", 3)] {
        computer.library.songs.push(song(id, n));
        computer.list("Set").songs.push(id.into());
    }
    sync(&mut a, &mut b);
    sync(&mut b, &mut a);
    a.list("Set").songs = vec!["a2".into(), "a1".into(), "a3".into()];
    b.list("Set").songs = vec!["a1".into(), "a3".into(), "a2".into()];
    let published = a.publish("B");
    let plan = b.take(&published, &Choices::default());
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(b.list("Set").songs, vec!["a1", "a3", "a2"]);
    let theirs = Choices {
        all: Some(Side::Theirs),
        ..Choices::default()
    };
    b.take(&published, &theirs);
    assert_eq!(b.list("Set").songs, vec!["a2", "a1", "a3"]);
}

#[test]
fn a_song_listed_twice_stays_listed_twice() {
    let (mut a, mut b) = linked();
    a.list("Set").songs.push("a1".into());
    sync(&mut a, &mut b);
    assert_eq!(b.list("Set").songs, vec!["a1", "a2", "a1"]);
}

#[test]
fn an_uncertain_song_waits_for_the_user() {
    let mut a = Computer::new("A", vec![song("a1", 1)], vec![list("ap", "Set", &["a1"])]);
    // The same name and length, a clearly different file.
    let mut other = song("b1", 1);
    other.file.size_bytes = Some(9_000_000);
    other.path = None;
    other.cues = vec![cue(3.0)];
    let mut b = Computer::new("B", vec![other], vec![]);
    let published = a.publish("B");
    let plan = b.take(&published, &Choices::default());
    assert_eq!(plan.uncertain.len(), 1);
    assert_eq!(b.library.songs.len(), 1);
    assert!(b.list("Set").songs.is_empty());
    // Confirmed: linked, and it takes its place in the playlist.
    let choices = Choices {
        links: BTreeMap::from([("a1".to_string(), Some("b1".to_string()))]),
        ..Choices::default()
    };
    let plan = b.take(&published, &choices);
    assert_eq!(plan.uncertain, vec![]);
    assert_eq!(b.library.songs.len(), 1);
    assert_eq!(b.library.songs[0].id, "a1");
    assert_eq!(b.list("Set").songs, vec!["a1"]);
}

#[test]
fn a_song_without_a_path_is_added_once_it_has_one() {
    let mut outside = song("a1", 1);
    outside.path = None;
    let mut a = Computer::new("A", vec![outside], vec![list("ap", "Set", &["a1"])]);
    let mut b = Computer::new("B", vec![], vec![]);
    let plan = sync(&mut a, &mut b);
    assert_eq!(plan.no_path, vec!["A - Song 1".to_string()]);
    assert!(b.library.songs.is_empty());
    assert!(b.list("Set").songs.is_empty());
    a.song(1).path = RelativePath::new("1.mp3").ok();
    sync(&mut a, &mut b);
    assert_eq!(b.library.songs.len(), 1);
    assert_eq!(b.list("Set").songs, vec!["a1"]);
}

#[test]
fn folders_never_end_up_inside_each_other() {
    let folder = |id: &str, name: &str| Playlist {
        is_folder: true,
        ..list(id, name, &[])
    };
    let mut a = Computer::new("A", vec![], vec![folder("x", "X"), folder("y", "Y")]);
    let mut b = Computer::new("B", vec![], vec![]);
    sync(&mut a, &mut b);
    sync(&mut b, &mut a);
    a.list("X").parent = Some("y".into());
    b.list("Y").parent = Some("x".into());
    sync(&mut a, &mut b);
    assert_eq!(b.list("X").parent, None);
    assert_eq!(b.list("Y").parent.as_deref(), Some("x"));
}

#[test]
fn tiny_differences_in_times_are_not_changes() {
    let (mut a, mut b) = linked();
    a.song(1).cues = vec![cue(100.0)];
    sync(&mut a, &mut b);
    b.song(1).cues = vec![cue(100.000_000_001)];
    let plan = sync(&mut b, &mut a);
    assert_eq!(plan.changes, vec![]);
    assert_eq!(plan.conflicts, vec![]);
}
