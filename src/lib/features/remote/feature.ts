// The Remote library feature: Denon / Engine OS players on the network
// browse and play OpenCrate's own library (like Engine DJ's Engine Remote
// Library). A setting turns it on; the window asks before a player connects
// (`RemoteHost`).
import { listen } from "@tauri-apps/api/event";
import type { FeatureUI } from "$lib/features/types";
import RemoteHost from "./RemoteHost.svelte";
import RemoteSettings from "./RemoteSettings.svelte";

const remote: FeatureUI = {
  id: "remote",
  panel: RemoteHost,
  // Cues set on a player are now the song's cues: the lists and the player read them again.
  init: () => {
    void listen("remote-cues-stored", () => window.dispatchEvent(new Event("krate:tracks-changed")));
  },
  settingsPages: [{ id: "remote", name: "Remote library", hint: "Denon players browse OpenCrate", order: 50, component: RemoteSettings }],
};
export default remote;
