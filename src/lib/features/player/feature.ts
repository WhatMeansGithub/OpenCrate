// The player feature: decks along the bottom of the window, its settings
// pages, and "Load to Deck" actions in the track list.
import { listen } from "@tauri-apps/api/event";
import type { FeatureUI } from "$lib/features/types";
import { addTrackActions, setPrimaryTrackAction } from "$lib/features/library/actions";
import Player from "./Player.svelte";
import PlayerSettings from "./PlayerSettings.svelte";
import SetupPlayer from "./SetupPlayer.svelte";
import AudioSettings from "./AudioSettings.svelte";
import { decks, initMixer, loadAuto, loadInto, setCuesFromOutside, view } from "./playback.svelte";
import type { BeatMarker, Cue, Loop } from "./api";
import { saveWaiting } from "./libraryEdits";

const deckAction = (deck: number) => {
  const name = String.fromCharCode(65 + deck);
  return {
    label: () => (decks[deck].playing ? `Load to Deck ${name} (playing)` : `Load to Deck ${name}`),
    hint: () => (deck === 1 && view.layout !== "double" ? "Switches the player to two decks" : undefined),
    run: (trackId: number) => void loadInto(deck, trackId),
  };
};

const player: FeatureUI = {
  id: "player",
  panel: Player,
  setupSteps: [{ id: "player", title: "Player", blurb: "How many decks, and what you see at the start.", order: 35, component: SetupPlayer }],
  settingsPages: [
    { id: "player", name: "Player & mixer", hint: "Start-up, waveforms, EQ, mixer model", order: 30, component: PlayerSettings },
    { id: "audio", name: "Audio", hint: "Output device", order: 40, component: AudioSettings },
  ],
  init() {
    addTrackActions(deckAction(0), deckAction(1));
    setPrimaryTrackAction((id) => void loadAuto(id));
    void initMixer();
    // Edits that waited for Rekordbox or Engine DJ to close.
    void saveWaiting();
    window.addEventListener("krate:app-closed", () => void saveWaiting());
    // A player on the network changed a song's cues: a deck showing it follows.
    void listen<{ track_id: number; cues: Cue[]; loops: Loop[]; beatgrid: BeatMarker[] }>("track-cues-changed", (e) =>
      setCuesFromOutside(e.payload.track_id, e.payload.cues, e.payload.loops, e.payload.beatgrid),
    );
  },
};

export default player;
