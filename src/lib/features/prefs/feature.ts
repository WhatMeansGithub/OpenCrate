// The Players feature: the settings DJ players read from a USB stick
// (Rekordbox's My Settings now, Engine DJ's profile next).
import type { FeatureUI } from "$lib/features/types";
import PlayersTab from "./PlayersTab.svelte";

const prefs: FeatureUI = { id: "prefs", tab: { label: "Players", order: 35, component: PlayersTab } };
export default prefs;
