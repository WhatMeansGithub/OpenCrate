// DVS: timecode vinyl or CDs drive the decks. Its settings page, and the
// status and mode switch on each deck.
import type { FeatureUI } from "$lib/features/types";
import { addDeckWidget } from "$lib/deckWidgets";
import DvsDeck from "./DvsDeck.svelte";
import DvsSettings from "./DvsSettings.svelte";
import { initDvs } from "./store.svelte";

const dvs: FeatureUI = {
  id: "dvs",
  settingsPages: [{ id: "dvs", name: "DVS", hint: "Timecode vinyl and CDs", order: 45, component: DvsSettings }],
  init() {
    addDeckWidget(DvsDeck);
    initDvs();
  },
};

export default dvs;
