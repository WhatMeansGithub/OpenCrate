// The Sync feature: Rekordbox → Engine DJ.
import type { FeatureUI } from "$lib/features/types";
import SyncTab from "./SyncTab.svelte";

const sync: FeatureUI = { id: "sync", tab: { label: "Sync", order: 20, component: SyncTab } };
export default sync;
