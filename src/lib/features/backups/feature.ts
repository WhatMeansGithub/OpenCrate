// The Backups feature (always on): library backups and tag-change history.
import type { FeatureUI } from "$lib/features/types";
import BackupsTab from "./BackupsTab.svelte";

const backups: FeatureUI = { id: "backups", tab: { label: "Backups", order: 40, component: BackupsTab } };
export default backups;
