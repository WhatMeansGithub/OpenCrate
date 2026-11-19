// The library's own settings page (Settings → Library).
import type { FeatureUI } from "$lib/features/types";
import LibrarySettings from "./LibrarySettings.svelte";

const library: FeatureUI = {
  id: "library",
  settingsPages: [{ id: "library", name: "Library", hint: "Cues shown and synced", order: 20, component: LibrarySettings }],
};
export default library;
