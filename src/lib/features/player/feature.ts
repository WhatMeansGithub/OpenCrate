// The player feature: decks along the bottom of the window, its settings
// pages, and "Load to Deck" actions in the track list.
import { listen } from "@tauri-apps/api/event";
import type { FeatureUI } from "$lib/features/types";
import { addTrackActions, setPrimaryTrackAction } from "$lib/features/library/actions";
import Player from "./Player.svelte";
import PlayerSettings from "./PlayerSettings.svelte";
import SetupPlayer from "./SetupPlayer.svelte";
import AudioSettings from "./AudioSettings.svelte";
import { DECKS, deckCount, decks, initMixer, letter, loadAuto, loadInto, setLayout } from "./playback.svelte";
import { saveToLibrarySoon, saveWaiting } from "./libraryEdits";

const deckAction = (deck: number) => {
  const name = letter(deck);
  return {
    label: () => (decks[deck].playing ? `Load to Deck ${name} (playing)` : `Load to Deck ${name}`),
    hint: () => (deck === 1 && deckCount() === 1 ? "Switches the player to two decks" : undefined),
    // C and D are only offered while four decks are shown.
    shown: () => deck < 2 || deckCount() === 4,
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
    addTrackActions(...Array.from({ length: DECKS }, (_, deck) => deckAction(deck)));
    setPrimaryTrackAction((id) => void loadAuto(id));
    void initMixer();
    // Edits that waited for Rekordbox or Engine DJ to close.
    void saveWaiting();
    window.addEventListener("krate:app-closed", () => void saveWaiting());
    // Cues or a grid edited on a deck were saved in OpenCrate.
    void listen<number>("deck-edits-saved", (e) => saveToLibrarySoon(e.payload));
    // A DJ controller is loading a deck: show it if it's hidden.
    void listen<number>("controller-loading", (e) => {
      if (e.payload >= deckCount()) void setLayout(e.payload > 1 ? "quad" : "double");
    });
  },
};

export default player;
