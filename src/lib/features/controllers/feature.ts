// The DJ controllers feature: its settings page, and what a controller does
// in the window (loading the selected track, moving through the library).
// Everything else a controller does goes straight to the decks in Rust.
import { listen } from "@tauri-apps/api/event";
import type { FeatureUI } from "$lib/features/types";
import { ui } from "$lib/ui.svelte";
import { flash } from "$lib/status.svelte";
import ControllersSettings from "./ControllersSettings.svelte";
import { controllerLoad, type Browse } from "./api";

async function load(deck: number | null, play: boolean) {
  if (ui.selectedTrackId === null) {
    flash("Select a track first, then load it from the controller", 6000);
    return;
  }
  try {
    await controllerLoad(deck, ui.selectedTrackId, play, ui.deckCount);
  } catch (e) {
    flash(String(e), 8000);
  }
}

function browse(b: Browse) {
  // With the sidebar hidden there's only the track list to move in.
  if (!document.querySelector("[data-oc-sidebar]")) ui.browseFocus = "tracks";
  if (b.kind === "back") ui.browseFocus = "playlists";
  else if (b.kind === "focus") ui.browseFocus = b.steps < 0 ? "playlists" : "tracks";
  else if (b.kind === "switch") ui.browseFocus = ui.browseFocus === "tracks" ? "playlists" : "tracks";
  else if (b.kind === "enter" && ui.browseFocus === "tracks") void load(null, false);
  else window.dispatchEvent(new CustomEvent("krate:browse", { detail: b }));
}

const controllers: FeatureUI = {
  id: "controllers",
  init() {
    void listen<{ deck: number | null; play: boolean }>("controller-load", (e) => void load(e.payload.deck, e.payload.play));
    void listen<{ port: string; mapped: boolean }>("controller-connected", ({ payload }) =>
      flash(
        payload.mapped ? `${payload.port} connected` : `${payload.port} connected: no mapping yet (Settings → Controllers)`,
        6000,
      ),
    );
    void listen<Browse>("controller-browse", (e) => browse(e.payload));
  },
  settingsPages: [{ id: "controllers", name: "Controllers", hint: "DJ hardware over MIDI and USB", order: 45, component: ControllersSettings }],
};
export default controllers;
