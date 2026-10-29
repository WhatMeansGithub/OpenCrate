//! The messages Engine OS players and Engine DJ exchange, written down from
//! Wireshark captures of an SC6000 talking to Engine DJ 5.1.0 (see
//! docs/design/engine-remote-library.md). Only field numbers and types are
//! known, so the names are ours; fields never seen are left out (protobuf
//! readers skip them).
//!
//! `#[derive(prost::Message)]` turns a plain struct into a protobuf message;
//! the `tag` is the field number on the wire.

use prost::Message;

/// A message with no fields.
#[derive(Clone, PartialEq, Message)]
pub struct Empty {}

/// `NetworkTrustService/CreateTrust` request: a player asks to be trusted.
#[derive(Clone, PartialEq, Message)]
pub struct CreateTrustRequest {
    /// The player's id (a GUID it keeps across restarts).
    #[prost(string, tag = "1")]
    pub client_id: String,
    /// What it calls itself ("SC6000").
    #[prost(string, tag = "3")]
    pub name: String,
}

/// `CreateTrust` answer: one empty message.
#[derive(Clone, PartialEq, Message)]
pub struct CreateTrustResponse {
    #[prost(message, optional, tag = "1")]
    pub ok: Option<Empty>,
}

/// `GetLibrary` answer: the playlist tree.
#[derive(Clone, PartialEq, Message)]
pub struct LibraryResponse {
    #[prost(message, repeated, tag = "1")]
    pub playlists: Vec<Playlist>,
}

/// A playlist or folder; folders have children.
#[derive(Clone, PartialEq, Message)]
pub struct Playlist {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(message, repeated, tag = "4")]
    pub children: Vec<Playlist>,
    /// 1 on every entry Engine DJ sent (saved playlists, probably).
    #[prost(int32, tag = "5")]
    pub saved: i32,
}

/// `GetTracks` request: a playlist (none: the whole collection), how many
/// tracks per answer message, and the sort.
#[derive(Clone, PartialEq, Message)]
pub struct TracksRequest {
    #[prost(string, tag = "2")]
    pub playlist: String,
    #[prost(int32, tag = "3")]
    pub chunk: i32,
    #[prost(message, optional, tag = "4")]
    pub sort: Option<Sort>,
    #[prost(int32, tag = "5")]
    pub flag: i32,
}

/// `SearchTracks` request: text to look for, which fields (`01 02`), how
/// many tracks per answer message and the sort.
#[derive(Clone, PartialEq, Message)]
pub struct SearchRequest {
    #[prost(string, tag = "2")]
    pub text: String,
    #[prost(bytes = "vec", tag = "3")]
    pub fields: Vec<u8>,
    #[prost(int32, tag = "5")]
    pub chunk: i32,
    #[prost(message, optional, tag = "6")]
    pub sort: Option<Sort>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Sort {
    #[prost(int32, tag = "1")]
    pub field: i32,
    #[prost(int32, tag = "2")]
    pub direction: i32,
}

/// One answer message of `GetTracks` / `SearchTracks`: up to `chunk` tracks
/// with their artwork.
#[derive(Clone, PartialEq, Message)]
pub struct TracksResponse {
    #[prost(message, repeated, tag = "1")]
    pub tracks: Vec<TrackWithArtwork>,
}

#[derive(Clone, PartialEq, Message)]
pub struct TrackWithArtwork {
    #[prost(message, optional, tag = "1")]
    pub track: Option<Track>,
    /// The cover as a PNG (the players show it as it is).
    #[prost(bytes = "vec", tag = "4")]
    pub artwork: Vec<u8>,
}

/// A track's info. `id` is `"<track id> <library id>"`.
#[derive(Clone, PartialEq, Message)]
pub struct Track {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(string, tag = "3")]
    pub title: String,
    #[prost(string, tag = "4")]
    pub artist: String,
    #[prost(string, tag = "5")]
    pub album: String,
    #[prost(double, tag = "6")]
    pub bpm: f64,
    /// Musical key as the players show it ("8A").
    #[prost(string, tag = "7")]
    pub key: String,
    /// 0-100 in steps of 20 (Engine's rating).
    #[prost(int32, tag = "8")]
    pub rating: i32,
    #[prost(int32, tag = "9")]
    pub year: i32,
    #[prost(string, tag = "10")]
    pub genre: String,
    /// Seen once, with "4-Floor / Breaks Kit (A-2)": the comment.
    #[prost(string, tag = "11")]
    pub comment: String,
    #[prost(string, tag = "12")]
    pub label: String,
    /// Length in seconds.
    #[prost(int32, tag = "13")]
    pub seconds: i32,
    #[prost(message, optional, tag = "16")]
    pub added: Option<Timestamp>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Timestamp {
    /// Unix seconds.
    #[prost(int64, tag = "1")]
    pub seconds: i64,
}

/// `GetTrack` request.
#[derive(Clone, PartialEq, Message)]
pub struct TrackRequest {
    #[prost(string, tag = "2")]
    pub id: String,
}

/// `GetTrack` answer: where the file is, how it was analysed, its info.
#[derive(Clone, PartialEq, Message)]
pub struct TrackResponse {
    #[prost(message, optional, tag = "1")]
    pub files: Option<Files>,
    #[prost(message, optional, tag = "2")]
    pub performance: Option<Performance>,
    #[prost(message, optional, tag = "3")]
    pub track: Option<Track>,
}

/// The files of a track. The file sits one message deeper than it first
/// looked (`1 { 1 { path, size } }` on the wire): written as a plain
/// `FileRef` at the first level, a player skipped the download without a word.
#[derive(Clone, PartialEq, Message)]
pub struct Files {
    #[prost(message, repeated, tag = "1")]
    pub files: Vec<FileRef>,
}

/// The file as the player downloads it: `path` in angle brackets (`</Users/..>`).
#[derive(Clone, PartialEq, Message)]
pub struct FileRef {
    #[prost(string, tag = "1")]
    pub path: String,
    #[prost(int64, tag = "2")]
    pub size: i64,
}

/// What a player needs to play a track, partly as blobs in Qt's `qCompress`
/// form (4 length bytes, then zlib). Which blob is which was worked out from
/// the captures: the 138-byte one in field 3 is `beatData` (the player sends
/// its edited version back in the same field), fields 7 and 10 are both
/// 3099 bytes, the overview waveform and the coloured one.
#[derive(Clone, PartialEq, Message)]
pub struct Performance {
    /// `beatData`.
    #[prost(bytes = "vec", tag = "3")]
    pub beat_data: Vec<u8>,
    #[prost(message, repeated, tag = "4")]
    pub hot_cues: Vec<HotCueSlot>,
    #[prost(message, repeated, tag = "5")]
    pub loops: Vec<LoopSlot>,
    /// The main cue (always present, empty, in Engine DJ's answers).
    #[prost(message, optional, tag = "6")]
    pub main_cue: Option<MainCue>,
    /// `overviewWaveFormData`.
    #[prost(bytes = "vec", tag = "7")]
    pub overview: Vec<u8>,
    #[prost(double, tag = "9")]
    pub bpm: f64,
    /// The coloured overview (what Engine keeps in `OverviewData/*.rgb`).
    #[prost(bytes = "vec", tag = "10")]
    pub rgb_overview: Vec<u8>,
}

/// The main cue point as Engine's `quickCues` keeps it: where the player
/// moved it to and the default (samples).
#[derive(Clone, PartialEq, Message)]
pub struct MainCue {
    #[prost(double, tag = "1")]
    pub adjusted: f64,
    #[prost(double, tag = "3")]
    pub default: f64,
}

#[derive(Clone, PartialEq, Message)]
pub struct HotCueSlot {
    #[prost(int32, tag = "1")]
    pub slot: i32,
    #[prost(message, optional, tag = "2")]
    pub cue: Option<HotCue>,
}

#[derive(Clone, PartialEq, Message)]
pub struct HotCue {
    #[prost(string, tag = "1")]
    pub name: String,
    /// In samples.
    #[prost(double, tag = "2")]
    pub position: f64,
    #[prost(message, optional, tag = "3")]
    pub color: Option<Color>,
}

#[derive(Clone, PartialEq, Message)]
pub struct LoopSlot {
    #[prost(int32, tag = "1")]
    pub slot: i32,
    #[prost(message, optional, tag = "2")]
    pub saved_loop: Option<SavedLoop>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SavedLoop {
    #[prost(string, tag = "1")]
    pub name: String,
    /// In samples.
    #[prost(double, tag = "2")]
    pub start: f64,
    #[prost(double, tag = "3")]
    pub end: f64,
    #[prost(message, optional, tag = "4")]
    pub color: Option<Color>,
}

/// Fields 1-4 are red, green, blue, alpha (a field that is 0 is left out).
#[derive(Clone, PartialEq, Message)]
pub struct Color {
    #[prost(int32, tag = "1")]
    pub red: i32,
    #[prost(int32, tag = "2")]
    pub green: i32,
    #[prost(int32, tag = "3")]
    pub blue: i32,
    #[prost(int32, tag = "4")]
    pub alpha: i32,
}

/// `EventStream` request: who is listening.
#[derive(Clone, PartialEq, Message)]
pub struct EventStreamRequest {
    #[prost(string, tag = "3")]
    pub client_id: String,
}

/// `EventStream` answer message: what changed on the computer.
#[derive(Clone, PartialEq, Message)]
pub struct EventsMessage {
    #[prost(message, repeated, tag = "1")]
    pub events: Vec<Event>,
}

/// One event; exactly one of the four is set. An empty message (`{}`) in
/// `library_changed` / the first message of the stream is a signal.
#[derive(Clone, PartialEq, Message)]
pub struct Event {
    /// 3: the playlist tree changed (the player reads it again).
    #[prost(message, optional, tag = "3")]
    pub library_changed: Option<Empty>,
    /// 4: a playlist's contents changed.
    #[prost(message, optional, tag = "4")]
    pub playlist_changed: Option<PlaylistChanged>,
    /// 5: a track's info changed.
    #[prost(message, optional, tag = "5")]
    pub track_changed: Option<TrackWithArtwork>,
    /// 6: a track's cues, loops or grid changed.
    #[prost(message, optional, tag = "6")]
    pub performance_changed: Option<PerformanceEvent>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PlaylistChanged {
    /// The playlist id (and, when a track was added, the track's number).
    #[prost(string, repeated, tag = "1")]
    pub ids: Vec<String>,
}

/// A track's performance data, in an event or in `PutEvents`.
#[derive(Clone, PartialEq, Message)]
pub struct PerformanceEvent {
    #[prost(message, optional, tag = "1")]
    pub entry: Option<PerformanceEntry>,
}

/// A track's performance data in an event or in `PutEvents`: the same as
/// [`Performance`] with the track's id in front.
#[derive(Clone, PartialEq, Message)]
pub struct PerformanceEntry {
    #[prost(string, tag = "1")]
    pub id: String,
    /// `beatData`.
    #[prost(bytes = "vec", tag = "3")]
    pub beat_data: Vec<u8>,
    #[prost(message, repeated, tag = "4")]
    pub hot_cues: Vec<HotCueSlot>,
    #[prost(message, repeated, tag = "5")]
    pub loops: Vec<LoopSlot>,
    #[prost(message, optional, tag = "6")]
    pub main_cue: Option<MainCue>,
    #[prost(bytes = "vec", tag = "7")]
    pub overview: Vec<u8>,
    #[prost(double, tag = "9")]
    pub bpm: f64,
    #[prost(bytes = "vec", tag = "10")]
    pub rgb_overview: Vec<u8>,
}

/// A track's BPM and key as the player has them (`PutEvents`, after a cue edit).
#[derive(Clone, PartialEq, Message)]
pub struct InfoEvent {
    #[prost(message, optional, tag = "1")]
    pub entry: Option<InfoEntry>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InfoEntry {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(double, tag = "6")]
    pub bpm: f64,
    #[prost(string, tag = "7")]
    pub key: String,
}

/// `PutEvents` request: what the player changed.
#[derive(Clone, PartialEq, Message)]
pub struct PutEventsRequest {
    #[prost(message, optional, tag = "2")]
    pub from: Option<PlayerEvents>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PlayerEvents {
    /// The player's id.
    #[prost(string, tag = "2")]
    pub client_id: String,
    /// A track's cues, loops and grid (a hot cue was added or deleted).
    #[prost(message, optional, tag = "6")]
    pub performance: Option<PerformanceEvent>,
    /// A track's BPM and key.
    #[prost(message, optional, tag = "5")]
    pub info: Option<InfoEvent>,
}

/// `GetSearchFilters` request: the same text and fields as a search.
#[derive(Clone, PartialEq, Message)]
pub struct SearchFiltersRequest {
    #[prost(string, tag = "2")]
    pub text: String,
    #[prost(bytes = "vec", tag = "3")]
    pub fields: Vec<u8>,
}

/// `GetSearchFilters` answer: what a search for the text would find, to
/// narrow it down by.
#[derive(Clone, PartialEq, Message)]
pub struct SearchFiltersResponse {
    #[prost(message, optional, tag = "1")]
    pub filters: Option<Filters>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Filters {
    /// The first entry is empty ("all"), as Engine DJ sends it.
    #[prost(message, repeated, tag = "1")]
    pub genres: Vec<FilterEntry>,
    #[prost(message, repeated, tag = "2")]
    pub artists: Vec<FilterEntry>,
    #[prost(message, repeated, tag = "3")]
    pub albums: Vec<FilterEntry>,
    #[prost(message, repeated, tag = "4")]
    pub bpms: Vec<FilterEntry>,
    #[prost(message, repeated, tag = "5")]
    pub keys: Vec<FilterEntry>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FilterEntry {
    #[prost(string, tag = "1")]
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file is nested twice, as in Engine DJ's answers: the first bytes of
    /// an answer are `0a <len> 0a <len> 0a <len> "<..."`.
    #[test]
    fn the_file_is_nested_as_engine_djs_answers_have_it() {
        let answer = TrackResponse {
            files: Some(Files {
                files: vec![FileRef {
                    path: "</a.mp3>".into(),
                    size: 7,
                }],
            }),
            ..TrackResponse::default()
        };
        let bytes = answer.encode_to_vec();
        // field 1 (message) { field 1 (message) { field 1 (string) "</a.mp3>", field 2 (varint) 7 } }
        assert_eq!(
            bytes,
            [
                &[0x0a, 0x0e, 0x0a, 0x0c, 0x0a, 0x08][..],
                b"</a.mp3>",
                &[0x10, 0x07]
            ]
            .concat()
        );
    }
}
