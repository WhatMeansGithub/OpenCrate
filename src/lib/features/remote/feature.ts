// The Remote library feature: Denon / Engine OS players on the network
// browse and play OpenCrate's own library (like Engine DJ's Engine Remote
// Library). A setting turns it on; the window asks before a player connects
// (`RemoteHost`).
import type { FeatureUI } from "$lib/features/types";
import RemoteHost from "./RemoteHost.svelte";
import RemoteSettings from "./RemoteSettings.svelte";

const remote: FeatureUI = {
  id: "remote",
  panel: RemoteHost,
  settingsPages: [{ id: "remote", name: "Remote library", hint: "Denon players browse OpenCrate", order: 50, component: RemoteSettings }],
};
export default remote;
