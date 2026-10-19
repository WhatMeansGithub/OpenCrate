// The Tidy feature: library cleanup, plus Check USB stick.
import type { FeatureUI } from "$lib/features/types";
import TidyTab from "./TidyTab.svelte";
import TidySettings from "./TidySettings.svelte";

const tidy: FeatureUI = {
  id: "tidy",
  tab: { label: "Tidy", order: 30, component: TidyTab },
  settingsPages: [{ id: "tidy", name: "Tidy & backups", hint: "Where changes go, file backups", order: 50, component: TidySettings }],
};
export default tidy;
