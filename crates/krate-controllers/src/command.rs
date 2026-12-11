//! What a controller asks of the app.

use krate_core::deck::DeckAction;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Something for the decks.
    Deck(DeckAction),
    /// Load the track selected in the library (the window knows which).
    /// `deck` None = the first deck that isn't playing.
    Load { deck: Option<usize>, play: bool },
    /// Move around the library (the window does it).
    Browse(Browse),
}

/// Sent to the window as `{"kind": "move", "steps": -1}` and so on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Browse {
    /// Up (negative) or down in whichever list the controller browses.
    Move { steps: i32 },
    /// Up or down among the playlists.
    Playlist { steps: i32 },
    /// To the playlists (negative) or the tracks (positive).
    Focus { steps: i32 },
    /// From the playlists to the tracks, or back.
    Switch,
    /// The knob pressed: open the playlist, or load the track.
    Enter,
    /// Back to the playlists.
    Back,
    /// Open or close the folder under the cursor.
    Toggle,
}
