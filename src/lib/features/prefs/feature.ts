// The Player Preferences feature: the settings DJ players read from a USB stick
// (Rekordbox's My Settings now, Engine DJ's profile next).
import type { FeatureUI } from "$lib/features/types";
import PlayersTab from "./PlayersTab.svelte";

// Inside the Sync tab: the settings players read from a stick belong with
// exporting to one.
const prefs: FeatureUI = {
  id: "prefs",
  subTabs: [{ parent: "sync", id: "prefs", label: "Player Preferences", order: 30, component: PlayersTab }],
};
export default prefs;
