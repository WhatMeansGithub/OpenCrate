//! Writers: `model` → DJ app library, plus the mapping rules between apps
//! (cue colours, hot-cue slots, loop limits, beatgrid representation).
//!
//! Every writer MUST obtain a backup via `crate::backup` before touching a
//! DJ app's files: writing functions take a `&BackupProof`.
//!
//! Sync works in two steps so the user can review before anything changes:
//! `plan` (read-only) computes a [`SyncSummary`], and `apply` re-computes the
//! plan inside a write transaction, refuses if it no longer matches the
//! summary the user saw, and only then writes.

pub mod engine_dj;
pub mod engine_new;
pub mod engine_relink;
pub mod engine_remove;
pub mod keys;
pub mod playlist_push;
pub mod rekordbox_add;
pub mod rekordbox_anlz;
pub mod rekordbox_db;
pub mod rekordbox_playlists;
pub mod rekordbox_relink;
pub mod rekordbox_remove;
pub mod rekordbox_xml;
pub mod relink;
pub mod scan;
pub mod stick;
pub mod stick_combine;
pub mod switch_run;
mod traktor_doc;
pub mod traktor_nml;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    /// Add what's missing; never remove anything from the target.
    #[default]
    Merge,
    /// Make the synced playlists in the target match the source exactly.
    Rewrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CueSelection {
    #[default]
    HotOnly,
    MemoryOnly,
    Both,
}

impl CueSelection {
    /// From the "Library" setting `cue_types` ("hot", "memory", "both").
    /// Anything else means both, the setting's default.
    pub fn from_setting(value: &str) -> Self {
        match value {
            "hot" => Self::HotOnly,
            "memory" => Self::MemoryOnly,
            _ => Self::Both,
        }
    }

    /// Whether a cue is of a kind this selection copies (a cue with a slot
    /// is a hot cue, one without is a memory cue). Selection only decides
    /// what is *copied*; it never removes anything from a target.
    pub fn keeps(self, cue: &crate::model::Cue) -> bool {
        match self {
            Self::HotOnly => cue.slot.is_some(),
            Self::MemoryOnly => cue.slot.is_none(),
            Self::Both => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncOptions {
    pub mode: SyncMode,
    pub cues: CueSelection,
    /// Keep a cue even if the target already has one at the same position.
    pub keep_duplicate_cues: bool,
    /// Replace cues, loops and beatgrids on tracks that already exist in the
    /// target, instead of only filling gaps.
    pub overwrite_performance: bool,
    /// Lock beatgrids of tracks OpenCrate adds or changes, so the target app
    /// doesn't re-analyse them.
    pub lock_beatgrids: bool,
    /// Playlist paths (folder names then playlist name) to sync. Empty means
    /// the whole library; otherwise only these playlists and their tracks.
    pub playlists: Vec<Vec<String>>,
    /// The user's picks for conflicts listed in the preview.
    pub resolutions: Vec<crate::sync::merge::Resolution>,
    /// Also copy changes made in the target back into the source (when
    /// the source is Rekordbox's own library).
    pub two_way: bool,
    /// Make the tags (title, artist, ...) and rating of tracks the target
    /// already has follow the source's (a stick export: the stick is a copy
    /// of this computer's library).
    pub refresh_tags: bool,
    /// The sync memory's plan (`sync::merge::compare`), set by the app
    /// before planning; not part of what the window sends.
    #[serde(skip)]
    pub memory: crate::sync::merge::Memory,
}

/// A playlist edit made in OpenCrate, by path ("Folder / Name"), so the same
/// edit can go into any library (`engine_dj::apply_path_edits`,
/// `rekordbox_playlists::apply_path_edits`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PathEdit {
    /// A playlist or folder; its parent folder must exist. `after`: the
    /// sibling (path) to place it right below; otherwise first (Rekordbox)
    /// or last (Engine DJ, which only appends).
    Create {
        path: String,
        folder: bool,
        #[serde(default)]
        after: Option<String>,
    },
    Rename {
        path: String,
        name: String,
    },
    /// A playlist, or a folder with everything in it.
    Delete {
        path: String,
    },
    /// Append tracks (by file location) not in the playlist yet.
    AddTracks {
        path: String,
        locations: Vec<String>,
    },
    /// Move a playlist or folder into the folder `parent` ("" = top
    /// level), right below the sibling `after` (else first).
    Move {
        path: String,
        parent: String,
        #[serde(default)]
        after: Option<String>,
    },
    /// Move tracks inside a playlist to right before the track `before`
    /// (None = to the end), keeping their order.
    MoveTracks {
        path: String,
        locations: Vec<String>,
        #[serde(default)]
        before: Option<String>,
    },
    RemoveTracks {
        path: String,
        locations: Vec<String>,
    },
}

/// Move the items of `list` that are in `moving` (compared by `key`) to
/// right before `before` (or the end), in their current order.
pub fn move_before<T: Clone + PartialEq, K: PartialEq>(
    list: &mut Vec<T>,
    moving: &[T],
    before: Option<&T>,
    key: impl Fn(&T) -> K,
) {
    let moving_keys: Vec<K> = moving.iter().map(&key).collect();
    let (moved, mut rest): (Vec<T>, Vec<T>) =
        list.drain(..).partition(|x| moving_keys.contains(&key(x)));
    let at = before
        .and_then(|b| rest.iter().position(|x| key(x) == key(b)))
        .unwrap_or(rest.len());
    rest.splice(at..at, moved);
    *list = rest;
}

/// The parent folder of a playlist path ("" at the top) and its name.
pub fn split_path(path: &str) -> (&str, &str) {
    path.rsplit_once(" / ").unwrap_or(("", path))
}

/// What a sync will do (or did), for the preview and the result screen.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SyncSummary {
    pub tracks_added: Vec<String>,
    pub tracks_updated: Vec<TrackChange>,
    /// Songs taken out of the target's collection (their files stay).
    #[serde(default)]
    pub tracks_removed: Vec<String>,
    pub playlists_created: Vec<String>,
    pub playlists_changed: Vec<PlaylistChange>,
    pub playlists_removed: Vec<String>,
    pub skipped: Vec<Skipped>,
    /// Tracks whose MP3 cue/grid offset was estimated (see `audio::mp3`).
    pub mp3_offsets_estimated: usize,
    /// What changed where since the last sync, and conflicts.
    #[serde(default)]
    pub two_way: crate::sync::merge::TwoWayReport,
    /// Tracks already in the target that have no artwork there; the sync
    /// gives them their file's cover (Engine DJ).
    #[serde(default)]
    pub artwork_missing: usize,
    /// Tracks already in the target that Engine DJ hasn't made a waveform
    /// for (it would analyse them when loaded): they get one and count as
    /// analysed.
    #[serde(default)]
    pub waveforms_missing: usize,
}

impl SyncSummary {
    pub fn is_empty(&self) -> bool {
        self.tracks_added.is_empty()
            && self.tracks_updated.is_empty()
            && self.tracks_removed.is_empty()
            && self.playlists_created.is_empty()
            && self.playlists_changed.is_empty()
            && self.playlists_removed.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackChange {
    pub title: String,
    pub cues_added: usize,
    pub loops_added: usize,
    pub beatgrid: GridChange,
    /// Cues replaced by the source's changed ones (sync memory).
    #[serde(default)]
    pub cues_replaced: bool,
    /// Track info (title, artist, …) updated from the source.
    #[serde(default)]
    pub tags: bool,
    #[serde(default)]
    pub rating: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridChange {
    Unchanged,
    Added,
    Replaced,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistChange {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skipped {
    pub title: String,
    pub reason: String,
}
