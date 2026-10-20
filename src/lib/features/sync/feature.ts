// The Sync feature: Rekordbox → Engine DJ.
import type { FeatureUI } from "$lib/features/types";
import SyncSettings from "./SyncSettings.svelte";
import SyncTab from "./SyncTab.svelte";

const sync: FeatureUI = {
  id: "sync",
  tab: { label: "Sync", order: 20, component: SyncTab },
  settingsPages: [{ id: "sync", name: "Sync", hint: "Changes made in both libraries", order: 45, component: SyncSettings }],
};
export default sync;
